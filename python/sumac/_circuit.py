# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Circuits: read from a netlist or built element by element."""

import ctypes
import math
import operator
import os

from ._control import Progress, run_interruptible
from ._cycle import EDGES, Cycle
from ._errors import ArgumentError, BY_STATUS, SumacError, InternalError, StateError
from ._handle import Handle, doubles, encode
from ._lib import CYCLE, PROGRESS, lib
from ._outcome import Outcome
from ._result import Result
from ._sim import Simulation

_R, _C, _L, _K, _V, _I, _E, _G, _F, _H, _D, _Q, _M, _S = range(14)
_MODELS = {"r": 0, "c": 1, "d": 2, "npn": 3, "pnp": 4, "nmos": 5, "pmos": 6, "sw": 7, "csw": 8}
_SCALES = {"lin": 0, "dec": 1, "oct": 2}
_BINS = {"per-finger": 0, "total": 1}
NUMERIC_STRICT = 0
NUMERIC_CERTIFIED = 1
PRESET_GOLDEN = 0
PRESET_ACCURATE = 1
PRESET_FAST = 2
_NUMERICS = {"strict": NUMERIC_STRICT, "certified": NUMERIC_CERTIFIED}
_PRESETS = {"golden": PRESET_GOLDEN, "accurate": PRESET_ACCURATE, "fast": PRESET_FAST}


def _count(value, what):
    """For an unsigned parameter of C: ctypes would wrap a negative number."""
    value = int(value)
    if not 0 <= value < 2**63:
        raise ValueError(f"{what} must not be negative: {value}")
    return value


def _whole(value, what):
    """For an unsigned whole-number parameter: rejects booleans and non-integers."""
    if isinstance(value, bool):
        raise TypeError(f"{what} must be a whole number, not {value!r}")
    value = operator.index(value)
    if not 0 <= value < 2**63:
        raise ValueError(f"{what} must not be negative: {value}")
    return value


def _numbers(name, params):
    """Parameters as C takes them. A value that is no number is refused here."""
    for key, value in params.items():
        try:
            ctypes.c_double(value)
        except TypeError:
            raise TypeError(f"'{name}': {key} is a number, not {value!r}") from None
    return [(encode(key), value) for key, value in params.items()]


class Circuit:
    """A circuit and the settings chosen for it.

    Elements are added with the SPICE letters; each returns the number of the
    new device. Keyword arguments become device parameters.
    """

    def __init__(self, title=None):
        pointer = ctypes.c_void_p()
        status = lib.sumac_circuit_create(pointer)
        if status:
            # Without a circuit the library says what is wrong with the processor.
            why = lib.sumac_circuit_error(None).decode("utf-8", "replace")
            raise BY_STATUS.get(status, SumacError)(why)
        self._handle = Handle(pointer, "circuit")
        #: Warnings of the last run.
        self.warnings = []
        #: How many models it has. Their numbers begin at 0.
        self._models = 0
        #: The names of the elements that were added here.
        self._names = set()
        if title is not None:
            self._call(lib.sumac_circuit_set_title, encode(title))

    def _call(self, function, *args):
        self._handle.call(function, *args)

    def _read(self, function, *args):
        """A call that reads the netlist: its error comes with the warnings."""
        try:
            self._call(function, *args)
        except SumacError as error:
            # A circuit that is broken or in use does not answer this either.
            if not isinstance(error, (InternalError, StateError)):
                error._noticed(self._warnings())
            raise

    # ---- settings

    def temp(self, celsius):
        self._call(lib.sumac_circuit_set_temp, celsius)

    def seed(self, seed):
        self._call(lib.sumac_circuit_set_seed, _count(seed, "seed"))

    def param(self, name, value):
        """A top-level netlist parameter."""
        self._call(lib.sumac_circuit_set_param, encode(name), value)

    def option(self, name, value):
        """A solver setting such as reltol, method, numeric ('strict' or
        'certified'; in this version 'certified' runs 'strict' with a warning),
        preset ('golden', 'accurate' or 'fast'; 'fast' is a preview and less accurate,
        see docs/modes.md; in this version 'accurate' runs 'golden' with a warning) or threads."""
        key = str(name).lower()
        if value is None or (isinstance(value, bool) and key in ("numeric", "preset")):
            raise TypeError(f"option '{name}' needs a number or mode name, not {value!r}")
        if isinstance(value, str):
            low = value.lower()
            if key == "numeric":
                if low not in _NUMERICS:
                    raise ArgumentError(f"option 'numeric' is 'strict' or 'certified', not {value!r}")
                value = _NUMERICS[low]
            elif key == "preset":
                if low not in _PRESETS:
                    raise ArgumentError(f"option 'preset' is 'golden', 'accurate' or 'fast', not {value!r}")
                value = _PRESETS[low]
        self._call(lib.sumac_circuit_set_option, encode(name), value)

    def alter(self, target, value):
        """A number in the place of the one in the netlist, for all later runs: ``"r1"`` and
        ``"x1.c2"`` are the value of a device, ``"m1[w]"`` is a parameter of one, ``"rm(tc1)"`` a
        parameter of a model. The next run refuses a name that does not exist."""
        self._call(lib.sumac_circuit_alter, encode(target), value)

    def external(self, source, initial=None):
        """The program will drive this source, starting at ``initial``."""
        value = math.nan if initial is None else float(initial)
        self._call(lib.sumac_circuit_source_external, encode(source), value)

    # ---- elements

    def node(self, name):
        if name is None:
            raise ValueError("None is no name of a node")
        n = ctypes.c_uint32()
        self._call(lib.sumac_circuit_node, encode(name), n)
        return n.value

    def device(self, name):
        d = ctypes.c_uint32()
        self._call(lib.sumac_circuit_find_device, encode(name), d)
        return d.value

    def model(self, name, kind, **params):
        m = ctypes.c_uint32()
        if kind not in _MODELS:
            raise ValueError(f"unknown model kind '{kind}'; known: {', '.join(_MODELS)}")
        params = _numbers(name, params)
        self._call(lib.sumac_circuit_add_model, encode(name), _MODELS[kind], m)
        for key, value in params:
            self._call(lib.sumac_circuit_model_param, m.value, key, value)
        self._models = m.value + 1
        return m.value

    def _add(self, name, kind, nodes, params, model=None, controls=()):
        """The library cannot take an element out again. So all that it could refuse of this one
        after the first call is looked at before."""
        if None in nodes:
            raise ValueError(f"'{name}': None is no name of a node (node {nodes.index(None) + 1} of {len(nodes)})")
        params = _numbers(name, params)
        numbers = [self.device(c) for c in controls]
        if kind == _K and numbers[0] == numbers[1]:
            raise ArgumentError(f"'{name}' couples '{controls[0]}' with itself".lower())
        if model is not None and not 0 <= operator.index(model) < self._models:
            raise ArgumentError(f"there is no model number {model}")
        if str(name).lower() in self._names:
            # The library says so below, and makes no nodes for it.
            nodes = ["0"] * len(nodes)
        ids = (ctypes.c_uint32 * len(nodes))(*[self.node(n) for n in nodes])
        d = ctypes.c_uint32()
        self._call(lib.sumac_circuit_add_device, encode(name), kind, ids, len(nodes), d)
        self._names.add(str(name).lower())
        for key, value in params:
            self._call(lib.sumac_circuit_device_param, d.value, key, value)
        if model is not None:
            self._call(lib.sumac_circuit_device_model, d.value, model)
        for c in numbers:
            self._call(lib.sumac_circuit_device_control, d.value, c)
        return d.value

    def R(self, name, p, n, r, **params):
        return self._add(name, _R, [p, n], dict(params, r=r))

    def C(self, name, p, n, c, **params):
        return self._add(name, _C, [p, n], dict(params, c=c))

    def L(self, name, p, n, l, **params):
        return self._add(name, _L, [p, n], dict(params, l=l))

    def K(self, name, inductor1, inductor2, k):
        return self._add(name, _K, [], {"k": k}, controls=[inductor1, inductor2])

    def E(self, name, p, n, cp, cn, gain):
        return self._add(name, _E, [p, n, cp, cn], {"gain": gain})

    def G(self, name, p, n, cp, cn, gain):
        return self._add(name, _G, [p, n, cp, cn], {"gain": gain})

    def F(self, name, p, n, vsource, gain):
        return self._add(name, _F, [p, n], {"gain": gain}, controls=[vsource])

    def H(self, name, p, n, vsource, gain):
        return self._add(name, _H, [p, n], {"gain": gain}, controls=[vsource])

    def Diode(self, name, anode, cathode, model, **params):
        return self._add(name, _D, [anode, cathode], params, model=model)

    def BJT(self, name, c, b, e, model, substrate=None, thermal=None, **params):
        """A ``substrate`` that is left out, or None, is ground. ``thermal`` is the node whose value
        is the rise of the temperature, for a VBIC model."""
        nodes = [c, b, e] if substrate is None else [c, b, e, substrate]
        if thermal is not None:
            nodes = [c, b, e, "0" if substrate is None else substrate, thermal]
        return self._add(name, _Q, nodes, params, model=model)

    def MOSFET(self, name, d, g, s, b, model, **params):
        return self._add(name, _M, [d, g, s, b], params, model=model)

    def Switch(self, name, p, n, cp, cn, model, **params):
        return self._add(name, _S, [p, n, cp, cn], params, model=model)

    def V(self, name, p, n, dc=None, **source):
        """A voltage source; see ``I`` for the keywords."""
        return self._source(name, _V, [p, n], dc, **source)

    def I(self, name, p, n, dc=None, ac=None, pulse=None, sin=None, exp=None, pwl=None):
        """A current source. ``ac`` is a magnitude or (magnitude, degrees);
        ``pulse`` is (v1, v2, delay, rise, fall, width, period[, cycles]);
        ``sin`` is (offset, amplitude, frequency[, delay, damping, degrees]);
        ``exp`` is (v1, v2, rise_delay, rise_tau, fall_delay, fall_tau);
        ``pwl`` is a list of (time, value)."""
        return self._source(name, _I, [p, n], dc, ac, pulse, sin, exp, pwl)

    def _source(self, name, kind, nodes, dc=None, ac=None, pulse=None, sin=None, exp=None, pwl=None):
        if sum(w is not None for w in (pulse, sin, exp, pwl)) > 1:
            raise ValueError("a source has one waveform")
        calls = []
        if pulse is not None:
            calls.append((lib.sumac_circuit_source_pulse, *pulse, *(0.0,) * (8 - len(pulse))))
        if sin is not None:
            calls.append((lib.sumac_circuit_source_sin, *sin, *(0.0,) * (6 - len(sin))))
        if exp is not None:
            calls.append((lib.sumac_circuit_source_exp, *exp))
        if pwl is not None:
            times, n = doubles(t for t, _ in pwl)
            values, _ = doubles(v for _, v in pwl)
            calls.append((lib.sumac_circuit_source_pwl, times, values, n, 0.0))
        if dc is not None:
            calls.append((lib.sumac_circuit_source_dc, dc))
        if ac is not None:
            magnitude, phase = ac if isinstance(ac, (tuple, list)) else (ac, 0.0)
            calls.append((lib.sumac_circuit_source_ac, magnitude, phase))
        # First in a circuit that is thrown away: what the library refuses is then not in this one.
        for circuit in (Circuit(), self):
            d = circuit._add(name, kind, nodes, {})
            for function, *values in calls:
                circuit._call(function, d, *values)
        return d

    def ic(self, node, volts):
        self._call(lib.sumac_circuit_set_ic, self.node(node), volts)

    def nodeset(self, node, volts):
        self._call(lib.sumac_circuit_set_nodeset, self.node(node), volts)

    # ---- analyses

    def op(self):
        self._call(lib.sumac_circuit_add_op)

    def dc(self, target, start, stop, step, *outer):
        """Sweep a source or "temp". Further groups of four are outer loops."""
        sweeps = [(target, start, stop, step)]
        if len(outer) % 4:
            raise ValueError("outer sweeps come as (target, start, stop, step)")
        sweeps += [outer[k : k + 4] for k in range(0, len(outer), 4)]
        n = len(sweeps)
        targets = (ctypes.c_char_p * n)(*[encode(s[0]) for s in sweeps])
        columns = [doubles(s[k] for s in sweeps)[0] for k in (1, 2, 3)]
        self._call(lib.sumac_circuit_add_dc, n, targets, *columns)

    def ac(self, scale, points, start, stop):
        if scale not in _SCALES:
            raise ValueError("scale is 'lin', 'dec' or 'oct'")
        self._call(lib.sumac_circuit_add_ac, _SCALES[scale], _count(points, "points"), start, stop)

    def noise(self, output, source, scale, points, start, stop, reference="0"):
        """Noise at ``output`` (against ``reference``), referred to the input
        ``source``. Gives a "noise" plot and a "noise_total" plot."""
        if scale not in _SCALES:
            raise ValueError("scale is 'lin', 'dec' or 'oct'")
        nodes = self.node(output), self.node(reference)
        points = _count(points, "points")
        self._call(lib.sumac_circuit_add_noise, *nodes, encode(source), _SCALES[scale], points, start, stop)

    def tran(self, step, stop, start=0.0, max_step=None, uic=False):
        if max_step is not None and not max_step > 0:
            raise ValueError("max_step must be positive")
        self._call(lib.sumac_circuit_add_tran, step, stop, start, max_step or 0.0, int(uic))

    def save(self, *what):
        for item in what:
            self._call(lib.sumac_circuit_save, encode(item))

    # ---- running

    def run(self, raw=None, ascii=False, keep=True, progress=None, interval=0.1, cancel=None):
        """Run every analysis. ``raw`` names a SPICE3 raw file written while
        running; with ``keep=False`` nothing is held in memory and None is
        returned. A failed analysis raises; the exception's ``result`` holds
        what was computed.

        ``progress`` is called with a :class:`sumac.Progress` about every
        ``interval`` seconds and at the end of an analysis, on the thread that
        called ``run``, while the simulation goes on. It may do anything but use
        this circuit, which raises :class:`sumac.StateError`. An exception in
        it stops the run and is raised here.

        Ctrl-C stops the run and raises KeyboardInterrupt. ``cancel``, a
        :class:`sumac.Cancel`, stops it from elsewhere and raises
        :class:`sumac.Cancelled`. Both exceptions carry in ``result`` the
        waveforms up to the last accepted point, and the raw file is valid, its
        last plot marked as incomplete. A run that computed nothing leaves no raw
        file, not even an older one; one that is refused does not touch it.

        ``cancel`` is only ever read: Ctrl-C or an exception in ``progress``
        stops this run and none other that watches the same flag."""
        pointer = ctypes.c_void_p()
        path = None if raw is None else encode(os.fspath(raw))

        def start():
            self._call(lib.sumac_circuit_run, path, int(ascii), ctypes.byref(pointer) if keep else None)

        error = self._watched(start, progress, interval, cancel)
        result = Result(pointer) if pointer.value else None
        if error is not None:
            error.result = result
            raise error
        return result

    def cycles(
        self,
        signals,
        *,
        receive=None,
        period=None,
        source=None,
        trigger=None,
        level=None,
        edge=None,
        origin=None,
        holdoff=None,
        periods=1,
        max_rows=0,
        progress=None,
        interval=0.1,
        cancel=None,
    ):
        """Summarise each cycle of the circuit's one transient analysis without
        keeping the waveform.

        ``signals`` is an iterable of recorded signal names (``"v(out)"``, ``"i(vdd)"``).
        Give one of ``period`` (seconds), ``source`` (name of a repeating ``PULSE``,
        undamped ``SIN`` or repeating ``PWL`` source), or ``trigger`` with ``level``
        (a recorded signal and threshold; ``edge`` is ``"rise"`` by default, ``"fall"``
        or ``"cross"``, and ``holdoff`` defaults to ``0.0``). ``origin`` is when cycles
        or crossing searches begin; ``None`` starts at the first recorded time of the
        transient analysis, or with ``source`` at the source's delay (for ``PWL``,
        delay plus the start of the repeated part).

        When ``receive`` is given, it is called on this thread with each
        :class:`sumac.Cycle` as soon as the cycle ends, keeping constant memory
        however many cycles run, and ``None`` is returned. Returning ``False`` from
        ``receive`` stops the run and raises :class:`sumac.Cancelled`; an exception
        in ``receive`` stops the run and is raised here. When ``receive`` is omitted,
        a list of all :class:`sumac.Cycle` objects is returned (and attached as
        ``cycles`` to any :class:`sumac.SumacError` or ``KeyboardInterrupt``, up to
        those handed over before the run stopped)."""
        if isinstance(signals, (str, bytes)):
            raise TypeError("signals must be a sequence of signal names, not a single string")
        names = tuple(str(s) for s in signals)
        if not names:
            raise ValueError("signals must name at least one recorded signal")
        modes = (period is not None) + (source is not None) + (trigger is not None)
        if modes != 1:
            raise ValueError("give exactly one of period, source or trigger")
        if trigger is not None:
            raw_trigger = str(trigger)
            if raw_trigger.startswith("@") and "[" not in raw_trigger:
                raise ValueError(
                    f"'{raw_trigger}' names a source, not a recorded signal; use source= or '@device[quantity]'"
                )
            if level is None:
                raise ValueError("trigger requires level")
            edge_in = "rise" if edge is None else edge
            if edge_in in EDGES:
                edge_code = EDGES[edge_in]
            elif not isinstance(edge_in, bool) and isinstance(edge_in, int) and edge_in in (0, 1, 2):
                edge_code = int(edge_in)
            else:
                raise ValueError("edge is 'rise', 'fall' or 'cross'")
            trig_arg = encode(raw_trigger)
            period_val = 0.0
            level_val = float(level)
            holdoff_val = 0.0 if holdoff is None else float(holdoff)
            if not math.isfinite(holdoff_val) or holdoff_val < 0.0:
                raise ValueError("holdoff must be finite and not negative")
        elif source is not None:
            if level is not None or edge is not None or holdoff is not None:
                raise ValueError("level, edge and holdoff apply only with trigger")
            raw_source = str(source)
            if "[" in raw_source:
                raise ValueError(f"'{raw_source}' is a device quantity, not an independent source")
            trig_arg = encode(raw_source if raw_source.startswith("@") else "@" + raw_source)
            edge_code = 0
            period_val = 0.0
            level_val = 0.0
            holdoff_val = 0.0
        else:
            if level is not None or edge is not None or holdoff is not None:
                raise ValueError("level, edge and holdoff apply only with trigger")
            trig_arg = None
            edge_code = 0
            period_val = float(period)
            level_val = 0.0
            holdoff_val = 0.0

        periods_val = _whole(periods, "periods")
        if periods_val == 0:
            raise ValueError("periods must be at least 1")
        max_rows_val = _whole(max_rows, "max_rows")
        origin_val = math.nan if origin is None else float(origin)

        c_names = (ctypes.c_char_p * len(names))(*[encode(n) for n in names])
        count = len(names)

        collected = [] if receive is None else None
        consumer = collected.append if receive is None else receive

        def run_native(mailbox, stop):
            def on_cycle(_, index, start, end, points, complete, n_sig, values_ptr):
                if mailbox.closed or stop.requested:
                    return 1
                copied = tuple(values_ptr[k] for k in range(10 * n_sig))
                item = Cycle(int(index), float(start), float(end), int(points), bool(complete), names, copied)
                return 0 if mailbox.send(item, stop) else 1

            cb = CYCLE(on_cycle)
            self._call(
                lib.sumac_circuit_tran_cycles,
                max_rows_val,
                count,
                c_names,
                origin_val,
                period_val,
                periods_val,
                trig_arg,
                level_val,
                edge_code,
                holdoff_val,
                cb,
                None,
            )

        error = self._watched_stream(run_native, progress, interval, cancel, consumer)
        if error is not None:
            if collected is not None:
                error.cycles = collected
            raise error
        return collected

    def simulate(self, *, raw=None, ascii=False, progress=None, interval=0.5, cancel=None, write_outside=False):
        """Everything the netlist asks for, as a :class:`sumac.Outcome`: one step for each
        value of ``.step`` and of a ``.temp`` list, or a single one. Each step is the run that
        :meth:`param`, :meth:`temp` and :meth:`alter` give with its values, to the last bit.

        The steps run side by side on as many threads as the option ``threads`` says, or as the
        machine has; the numbers do not depend on it. All results are kept in memory. ``raw``
        names a SPICE3 raw file for the plots of all steps, written when they have ended.

        A step that fails does not stop the others. Then the first failure is raised, as
        :meth:`run` does, and the exception's ``outcome`` has all steps: ``step.error`` says
        which of them failed. ``outcome`` is None if no step could begin.

        ``progress``, ``interval`` and ``cancel`` are those of :meth:`run`. For a sweep the
        progress counts steps: ``reached`` is how many have ended, ``end`` how many there are.
        Ctrl-C and ``cancel`` stop all steps, and the exception carries in ``outcome`` how far
        they came.

        ``write_outside`` lets the netlist write files outside the current folder."""
        pointer = ctypes.c_void_p()
        path = None if raw is None else os.fspath(raw)

        def start():
            self._call(lib.sumac_circuit_write_outside, int(write_outside))
            self._call(lib.sumac_circuit_simulate, None, ctypes.byref(pointer))

        error = self._watched(start, progress, interval, cancel)
        outcome = Outcome(pointer, self.warnings) if pointer.value else None
        if path is not None and outcome is not None:
            try:
                outcome.write_raw(path, ascii)
            except SumacError as failed:
                error = error or failed
        if error is not None:
            error.outcome = outcome
            raise error
        return outcome

    def steps(self):
        """The values of each step that :meth:`simulate` would run, without running anything:
        ``[{"rx": 1000.0}, {"rx": 2000.0}]``. A netlist that sweeps nothing gives ``[{}]``."""
        pointer = ctypes.c_void_p()
        self._read(lib.sumac_circuit_steps, pointer)
        return [step.values for step in Outcome(pointer)]

    def _watched(self, start, progress, interval, cancel):
        return self._watched_stream(lambda _mailbox, _stop: start(), progress, interval, cancel, None)

    def _watched_stream(self, start, progress, interval, cancel, on_item):
        """Call ``start(mailbox, stop)`` on another thread, stopped by ``cancel`` or Ctrl-C,
        while its progress and streamed items are reported on this one. Returns the exception
        to raise, if there is one."""

        def work(mailbox, stop):
            def report(_, *numbers):
                mailbox.put(Progress(*numbers))

            each = PROGRESS(report) if progress else PROGRESS()
            with self._handle.alone():
                self._call(lib.sumac_circuit_set_progress, each, None, interval)
                self._call(lib.sumac_circuit_set_cancel, stop.pointer)
                try:
                    start(mailbox, stop)
                finally:
                    # The library must not keep a function that is about to go.
                    lib.sumac_circuit_set_progress(self._handle.pointer, PROGRESS(), None, 0.0)
                    lib.sumac_circuit_set_cancel(self._handle.pointer, None)

        error, interrupt = run_interruptible(self._handle, cancel, work, progress, on_item)
        if error is not None and not isinstance(error, SumacError):
            raise error
        # After an internal error the circuit answers nothing but that it is broken.
        if not isinstance(error, InternalError):
            self.warnings = self._warnings()
            if error is not None:
                error._noticed(self.warnings)
            if interrupt is not None and isinstance(interrupt, SumacError):
                interrupt._noticed(self.warnings)
        return interrupt or error

    def _warnings(self):
        count = ctypes.c_size_t()
        self._call(lib.sumac_circuit_warning_count, count)
        found = []
        for k in range(count.value):
            text = ctypes.c_char_p()
            self._call(lib.sumac_circuit_warning, k, text)
            found.append(text.value.decode("utf-8", "replace"))
        return found

    def simulation(self):
        """A simulation to step by hand."""
        pointer = ctypes.c_void_p()
        self._read(lib.sumac_sim_create, pointer)
        return Simulation(pointer)


def _configure(circuit, temp, params, seed, options):
    if temp is not None:
        circuit.temp(temp)
    if seed is not None:
        circuit.seed(seed)
    for name, value in (params or {}).items():
        circuit.param(name, value)
    for name, value in options.items():
        circuit.option(name, value)


def _reader(bin_width, include_dirs):
    circuit = Circuit()
    if bin_width not in _BINS:
        raise ValueError("bin_width is 'per-finger' or 'total'")
    circuit._call(lib.sumac_circuit_set_bin_width, _BINS[bin_width])
    for directory in include_dirs:
        circuit._call(lib.sumac_circuit_add_include_dir, encode(os.fspath(directory)))
    return circuit


def load(path, temp=None, params=None, seed=None, bin_width="per-finger", include_dirs=(), **options):
    """Read a netlist file. Extra keywords are solver settings (reltol=1e-4,
    method='gear'; for numeric and preset see docs/modes.md: preset='fast' is a
    preview, and in this version numeric='certified' and preset='accurate' run
    'strict' and 'golden')."""
    circuit = _reader(bin_width, include_dirs)
    circuit._read(lib.sumac_circuit_load_file, encode(os.fspath(path)))
    _configure(circuit, temp, params, seed, options)
    return circuit


def loads(netlist, name="netlist", temp=None, params=None, seed=None, bin_width="per-finger", include_dirs=(), **options):
    """Read a netlist from a string. Extra keywords are solver settings, as in :func:`load`."""
    circuit = _reader(bin_width, include_dirs)
    circuit._read(lib.sumac_circuit_load_string, encode(netlist), encode(name))
    _configure(circuit, temp, params, seed, options)
    return circuit
