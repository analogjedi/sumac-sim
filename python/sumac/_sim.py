# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Stepping a simulation by hand."""

import array
import ctypes
import math

from ._control import Cancel, run_interruptible
from ._handle import Handle, encode
from ._lib import lib


class Simulation:
    """A transient step is first proposed, then committed or replaced by a
    shorter one. Committed time never goes back.

        sim.control("v1", 0.0)
        sim.start(step=1e-6, stop=1e-3)
        while sim.time < sim.stop:
            sim.advance(sim.time + 1e-6)
            sim.set("v1", controller(sim["v(out)"]), ramp=10e-9)

    Ctrl-C stops ``op`` and ``start`` at once, and ``propose`` and ``advance``
    at the end of the step being solved. What was committed stays valid.
    """

    def __init__(self, pointer):
        self._handle = Handle(pointer, "sim")
        count = ctypes.c_size_t()
        self._handle.call(lib.sumac_sim_signal_count, count)
        #: Names of all signals; number 0 is ground.
        self.signals = []
        for k in range(count.value):
            name = ctypes.c_char_p()
            self._handle.call(lib.sumac_sim_signal_name, k, name)
            self.signals.append(name.value.decode())
        self._index = {}
        #: A :class:`sumac.Cancel` that stops ``op``, ``start``, ``propose`` and
        #: ``advance`` from another thread; they raise :class:`sumac.Cancelled`
        #: until it is reset.
        self.cancel = Cancel()
        self._handle.call(lib.sumac_sim_set_cancel, self.cancel.pointer)
        #: Stop time of the transient analysis, once started.
        self.stop = None

    def _call_long(self, function, *args):
        def work(_, stop):
            with self._handle.alone():
                self._handle.call(lib.sumac_sim_set_cancel, stop.pointer)
                try:
                    self._handle.call(function, *args)
                finally:
                    lib.sumac_sim_set_cancel(self._handle.pointer, self.cancel.pointer)

        error, interrupt = run_interruptible(self._handle, self.cancel, work)
        if interrupt or error:
            raise interrupt or error

    def index(self, name):
        """Number of a signal; look it up once for use in a tight loop."""
        if isinstance(name, int):
            return name
        if name not in self._index:
            k = ctypes.c_size_t()
            self._handle.call(lib.sumac_sim_signal_index, encode(name), k)
            self._index[name] = k.value
        return self._index[name]

    def op(self):
        """Solve the operating point."""
        self.stop = None
        self._call_long(lib.sumac_sim_op)

    def start(self, step, stop, max_step=None, uic=False):
        if max_step is not None and not max_step > 0:
            raise ValueError("max_step must be positive")
        self.stop = None
        self._call_long(lib.sumac_sim_start, step, stop, max_step or 0.0, int(uic))
        self.stop = float(stop)

    @property
    def time(self):
        t = ctypes.c_double()
        self._handle.call(lib.sumac_sim_time, t)
        return t.value

    def __getitem__(self, name):
        """A signal at the committed time, or at the operating point."""
        v = ctypes.c_double()
        self._handle.call(lib.sumac_sim_value, self.index(name), v)
        return v.value

    def values(self):
        """A copy of all signals at the committed time."""
        data, count = ctypes.POINTER(ctypes.c_double)(), ctypes.c_size_t()
        with self._handle.alone():
            self._handle.call(lib.sumac_sim_values, data, count)
            return array.array("d", data[: count.value])

    def propose(self, limit):
        """Solve a step ending at ``limit`` or earlier, without committing it.
        Returns the time it reaches."""
        t = ctypes.c_double()
        self._handle.call(lib.sumac_sim_propose, limit, t)
        return t.value

    def proposed(self):
        """End of the proposed step and a copy of all signals there."""
        t, data, count = ctypes.c_double(), ctypes.POINTER(ctypes.c_double)(), ctypes.c_size_t()
        with self._handle.alone():
            self._handle.call(lib.sumac_sim_proposed_values, t, data, count)
            return t.value, array.array("d", data[: count.value])

    def interpolate(self, name, t):
        """A signal at time ``t`` within the proposed step."""
        v = ctypes.c_double()
        self._handle.call(lib.sumac_sim_interpolate, self.index(name), t, v)
        return v.value

    def commit(self, corner=False):
        self._handle.call(lib.sumac_sim_commit, int(corner))

    def advance(self, until):
        """Propose and commit steps up to exactly ``until`` (or the stop time)."""
        if math.isnan(until):
            raise ValueError("until is not a number")
        if self.stop is not None:
            until = min(until, self.stop)
        now = self.time
        while now < until:
            now = self.propose(until)
            self.commit()
        return now

    def control(self, source, initial=None):
        """Take control of an independent source, before starting."""
        value = math.nan if initial is None else float(initial)
        if initial is not None and math.isnan(value):
            raise ValueError("initial is not a number")
        self._handle.call(lib.sumac_sim_control, encode(source), value)
        self.stop = None

    def set(self, source, value, ramp):
        """Move a controlled source to ``value`` along a ramp of ``ramp``
        seconds starting now. Discards a proposed step."""
        self._handle.call(lib.sumac_sim_set_source, encode(source), value, ramp)

    @property
    def counts(self):
        """Work done since the last start."""
        c = [ctypes.c_uint64() for _ in range(4)]
        self._handle.call(lib.sumac_sim_counts, *c)
        return dict(zip(("accepted", "rejected", "diverged", "evaluations"), (x.value for x in c)))
