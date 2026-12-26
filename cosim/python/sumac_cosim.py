# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Digital models written in Python, running inside the simulator's process.

A model says which edges and timers wake it, and is not called for anything else:

    from sumac_cosim import AIn, In, Model, Out, Rising, Timer

    class Divider(Model):
        ports = [In("clk"), Out("q")]
        triggers = [Rising("clk")]

        def on_start(self, inp, out):
            self.n = 0

        def on_event(self, t, inp, out):
            self.n += 1
            out.q = self.n // 4 % 2

Build it with `build.py python --class Divider -o libdiv.dylib divider.py`.

Times are integers in femtoseconds. `inp.name` is an int (a vector reads as an
unsigned number) or, for AIn, a float in volts; `inp.rose(name)` and
`inp.fell(name)` say which edge has woken the model. `out.name = value` drives an
output. `on_event` and `on_start` may return a time at which to be called next; it
replaces the one before. There is no X or Z here: a model that receives one, or
drives one, ends the simulation.
"""

import ctypes as C
import itertools
import os
import runpy
import sys
import traceback

NEVER = 2 ** 64 - 1
ABI = 1
OK, FINISHED, EUNSUPPORTED, EMODEL, EUSAGE = 0, 1, -1, -2, -3
_IN, _OUT, _LOGIC, _REAL = 0, 1, 0, 1
_CAPS = 1 | 2  # lookahead, resettable
_WARNING, _ERROR = 1, 2


def femtoseconds(seconds):
    return int(round(seconds * 1e15))


class _Port:
    def __init__(self, name, direction, kind, width, phase):
        if not name.isidentifier() or width < 1 or (kind == _REAL and width != 1):
            raise ValueError("port %r: a name and a width of at least 1 are needed" % name)
        self.name, self.dir, self.kind, self.width, self.phase = name, direction, kind, width, phase


def In(name, width=1, phase=0):
    return _Port(name, _IN, _LOGIC, width, phase)


def Out(name, width=1):
    return _Port(name, _OUT, _LOGIC, width, 0)


def AIn(name, phase=0):
    """A voltage. The analog side then waits for the model at each of its events."""
    return _Port(name, _IN, _REAL, 1, phase)


def AOut(name):
    return _Port(name, _OUT, _REAL, 1, 0)


class Rising:
    def __init__(self, name):
        self.name = name

    def fires(self, before, after):
        return before == 0 and after == 1


class Falling(Rising):
    def fires(self, before, after):
        return before == 1 and after == 0


class Edge(Rising):
    def fires(self, before, after):
        return before != after


class Timer:
    """Every `period` seconds, the first time at `first` (default: one period)."""

    def __init__(self, period, first=None):
        self.period = femtoseconds(period)
        self.first = self.period if first is None else femtoseconds(first)
        if self.period <= 0 or self.first <= 0:
            raise ValueError("a timer needs a positive period and first time")


class Model:
    """Base class. `args` and `seed` are those the library was opened with."""

    ports = []
    triggers = []

    def __init__(self, args=(), seed=0):
        self.args, self.seed = list(args), seed

    def on_start(self, inp, out):
        """At time 0. The inputs have their initial values; no edge has happened."""

    def on_event(self, t, inp, out):
        raise NotImplementedError("a model with triggers or wake times needs on_event")

    def on_finish(self):
        """At the end of the simulation."""

    def finish(self):
        """End the whole simulation now, as $finish does."""
        self._finished = True


class _Inputs:
    def __init__(self, ports):
        object.__setattr__(self, "_values", {p.name: 0.0 if p.kind == _REAL else 0 for p in ports if p.dir == _IN})
        object.__setattr__(self, "_before", dict(self._values))

    def __getattr__(self, name):
        try:
            return self._values[name]
        except KeyError:
            raise AttributeError("there is no input %r" % name) from None

    def __setattr__(self, name, value):
        raise AttributeError("inputs cannot be assigned")

    def rose(self, name):
        return self._before[name] == 0 and self._values[name] == 1

    def fell(self, name):
        return self._before[name] == 1 and self._values[name] == 0


class _Outputs:
    def __init__(self, ports):
        object.__setattr__(self, "_ports", {p.name: p for p in ports if p.dir == _OUT})
        object.__setattr__(self, "_values", {p.name: 0.0 if p.kind == _REAL else 0 for p in self._ports.values()})

    def __getattr__(self, name):
        try:
            return self._values[name]
        except KeyError:
            raise AttributeError("there is no output %r" % name) from None

    def __setattr__(self, name, value):
        port = self._ports.get(name)
        if port is None:
            raise AttributeError("there is no output %r" % name)
        if port.kind == _REAL:
            value = float(value)
        else:
            whole = int(value)
            if whole != value or not 0 <= whole < 1 << port.width:
                raise ValueError("output %s is %d bits wide and was set to %r" % (name, port.width, value))
            value = whole
        self._values[name] = value


class _Runner:
    """One instance of a model, with the bookkeeping the interface asks for."""

    def __init__(self, cls, args, seed):
        self.model = cls(args, seed)
        self.model._finished = False
        ports = list(cls.ports)
        if len({p.name for p in ports}) != len(ports):
            raise ValueError("two ports have the same name")
        self.ports = ports
        self.signals = [(p, bit) for p in ports for bit in range(p.width - 1, -1, -1)]
        self.inp, self.out = _Inputs(ports), _Outputs(ports)
        inputs = {p.name for p in ports if p.dir == _IN and p.kind == _LOGIC}
        self.edges = [t for t in cls.triggers if isinstance(t, Rising)]
        self.timers = [[t.first, t.period] for t in cls.triggers if isinstance(t, Timer)]
        if len(self.edges) + len(self.timers) != len(cls.triggers):
            raise ValueError("triggers are Rising, Falling, Edge and Timer")
        for t in self.edges:
            if t.name not in inputs:
                raise ValueError("trigger on %r, which is not a digital input" % t.name)
        self.wish = NEVER
        self.now = 0
        self.watched = None
        self.reported = [None] * len(self.signals)

    def wake(self):
        return min([self.wish] + [t[0] for t in self.timers])

    def apply(self, changes):
        values = self.inp._values
        for ident, logic, real in changes:
            port, bit = self.signals[ident]
            if port.kind == _REAL:
                values[port.name] = real
            elif logic > 1:
                raise ValueError("input %s became X or Z, which Python models do not know" % port.name)
            else:
                values[port.name] = values[port.name] & ~(1 << bit) | logic << bit

    def ask(self, t, again):
        """The model wants to be called again at the time `again`."""
        if again is not None:
            if not isinstance(again, int) or not t < again <= NEVER:
                raise ValueError("at %d fs the model asked to be woken at %r" % (t, again))
            self.wish = again

    def collect(self, everything):
        found = []
        for ident, (port, bit) in enumerate(self.signals):
            if port.dir != _OUT or not (everything or self.watched is None or ident in self.watched):
                continue
            value = self.out._values[port.name]
            value = (0, value) if port.kind == _REAL else (value >> bit & 1, 0.0)
            if everything or value != self.reported[ident]:
                self.reported[ident] = value
                found.append((ident,) + value)
        return found

    def start(self, changes):
        self.apply(changes)
        self.inp._before.update(self.inp._values)
        self.ask(0, self.model.on_start(self.inp, self.out))
        return self.collect(True)

    def slot(self, t, changes):
        """One moment: apply inputs, call the model if a trigger or time says so."""
        self.now = t
        self.inp._before.update(self.inp._values)
        self.apply(changes)
        due = self.wish <= t
        if due:
            self.wish = NEVER
        for timer in self.timers:
            if timer[0] <= t:
                due = True
                timer[0] += timer[1]
        values, before = self.inp._values, self.inp._before
        if due or any(e.fires(before[e.name], values[e.name]) for e in self.edges):
            self.ask(t, self.model.on_event(t, self.inp, self.out))
        return self.collect(False)


# ------------------------------------------------------------------ C side


class _CPort(C.Structure):
    _fields_ = [("name", C.c_char_p), ("dir", C.c_uint32), ("kind", C.c_uint32), ("width", C.c_uint32),
                ("phase", C.c_uint32)]


class _CChange(C.Structure):
    _fields_ = [("id", C.c_uint32), ("logic", C.c_uint32), ("real", C.c_double)]


class _CResult(C.Structure):
    _fields_ = [("tick", C.c_uint64), ("next_event", C.c_uint64), ("n_changes", C.c_uint32),
                ("changes", C.POINTER(_CChange))]


_LOG = C.CFUNCTYPE(None, C.c_void_p, C.c_int, C.c_char_p)


class _CHost(C.Structure):
    _fields_ = [("struct_size", C.c_uint32), ("ctx", C.c_void_p), ("log", _LOG), ("probe_open", C.c_void_p),
                ("probe_read", C.c_void_p)]


class _CConfig(C.Structure):
    _fields_ = [("struct_size", C.c_uint32), ("argc", C.c_uint32), ("argv", C.POINTER(C.c_char_p)),
                ("seed", C.c_uint64)]


_P = C.c_void_p
_R = C.POINTER(_CResult)
_CH = C.POINTER(_CChange)
_CREATE = C.CFUNCTYPE(_P, C.POINTER(_CHost), C.POINTER(_CConfig))
_DESTROY = C.CFUNCTYPE(None, _P)
_PORTS = C.CFUNCTYPE(C.c_int, _P, C.POINTER(C.POINTER(_CPort)), C.POINTER(C.c_uint32))
_PRECISION = C.CFUNCTYPE(C.c_uint64, _P)
_START = C.CFUNCTYPE(C.c_int, _P, _CH, C.c_uint32, _R)
_ADVANCE = C.CFUNCTYPE(C.c_int, _P, C.c_uint64, _R)
_EXCHANGE = C.CFUNCTYPE(C.c_int, _P, C.c_uint64, _CH, C.c_uint32, _R)
_LASTERROR = C.CFUNCTYPE(_P, _P)
_FINISH = C.CFUNCTYPE(C.c_int, _P)
_WATCH = C.CFUNCTYPE(None, _P, C.POINTER(C.c_uint32), C.c_uint32)


class _CTable(C.Structure):
    _fields_ = [("abi_version", C.c_uint32), ("struct_size", C.c_uint32), ("caps", C.c_uint32),
                ("reserved", C.c_uint32), ("create", _CREATE), ("destroy", _DESTROY), ("ports", _PORTS),
                ("precision", _PRECISION), ("start", _START), ("advance", _ADVANCE), ("exchange", _EXCHANGE),
                ("last_error", _LASTERROR), ("finish", _FINISH), ("watch", _WATCH), ("save", _P),
                ("restore", _P)]


class _Engine:
    def __init__(self, runner):
        self.runner = runner
        self.error = C.create_string_buffer(b"")
        names = [p.name.encode() for p in runner.ports]
        self.ports = (_CPort * len(runner.ports))(
            *[_CPort(n, p.dir, p.kind, p.width, p.phase) for n, p in zip(names, runner.ports)])
        self.changes = (_CChange * len(runner.signals))()

    def report(self, result, tick, found):
        for k, change in enumerate(found):
            self.changes[k] = _CChange(*change)
        r = result[0]
        r.tick, r.next_event = tick, self.runner.wake()
        r.n_changes, r.changes = len(found), C.cast(self.changes, _CH)
        return FINISHED if self.runner.model._finished else OK


_engines = {}
_handles = itertools.count(1)
_tables = []


def _guard(body):
    """An exception must not get lost: ctypes would print it and return 0, which
    means success."""

    def call(handle, *arguments):
        engine = _engines[handle]
        try:
            return body(engine, *arguments)
        except BaseException:
            engine.error = C.create_string_buffer(traceback.format_exc().encode(errors="replace"))
            return EMODEL

    return call


def _inputs(pointer, count):
    return [(c.id, c.logic, c.real) for c in pointer[:count]]


def table_address(model_file, class_name, prefix):
    """The address of a table of functions for this class. Called by the library, which was built for the
    packages of the Python at `prefix`."""
    loaded = []

    def model_class():
        if not loaded:
            loaded.append(runpy.run_path(model_file)[class_name])
        return loaded[0]

    def create(host, config):
        try:
            if not loaded and os.path.realpath(sys.prefix) != os.path.realpath(prefix):
                # The first model of the process has started another one of the same version.
                host[0].log(host[0].ctx, _WARNING, ("%s was built for the Python in %s and gets its packages from %s, which "
                                                    "this process had started before" % (model_file, prefix, sys.prefix))
                            .encode(errors="replace"))
            c = config[0]
            args = [c.argv[k].decode() for k in range(c.argc)]
            engine = _Engine(_Runner(model_class(), args, c.seed))
            handle = next(_handles)
            _engines[handle] = engine
            return handle
        except BaseException:
            host[0].log(host[0].ctx, _ERROR, traceback.format_exc().encode(errors="replace"))
            return None

    def destroy(handle):
        _engines.pop(handle, None)

    @_guard
    def ports(engine, out, count):
        out[0] = C.cast(engine.ports, C.POINTER(_CPort))
        count[0] = len(engine.ports)
        return OK

    @_guard
    def start(engine, inputs, count, result):
        return engine.report(result, 0, engine.runner.start(_inputs(inputs, count)))

    @_guard
    def advance(engine, limit, result):
        runner = engine.runner
        while runner.wake() < limit and not runner.model._finished:
            t = runner.wake()
            found = runner.slot(t, [])
            if found or runner.model._finished:
                return engine.report(result, t, found)
        return engine.report(result, limit, [])

    @_guard
    def exchange(engine, t, inputs, count, result):
        if t < engine.runner.now or engine.runner.wake() < t:
            raise ValueError("inputs were given for a time the model has passed or not reached")
        return engine.report(result, t, engine.runner.slot(t, _inputs(inputs, count)))

    @_guard
    def finish(engine):
        engine.runner.model.on_finish()
        return OK

    def last_error(handle):
        return C.addressof(_engines[handle].error)

    def watch(handle, ids, count):
        _engines[handle].runner.watched = set(ids[:count])

    table = _CTable(ABI, C.sizeof(_CTable), _CAPS, 0, _CREATE(create), _DESTROY(destroy), _PORTS(ports),
                    _PRECISION(lambda handle: 1), _START(start), _ADVANCE(advance), _EXCHANGE(exchange),
                    _LASTERROR(last_error), _FINISH(finish), _WATCH(watch), None, None)
    _tables.append(table)
    return C.addressof(table)
