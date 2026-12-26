# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Everything a netlist asks for: one step for each set of values it is to be run with."""

import ctypes
import os

from . import _measure
from ._handle import Handle, encode
from ._lib import lib
from ._result import Result


class Step:
    """One run of the netlist with fixed values."""

    def __init__(self, handle, index):
        self._handle = handle
        #: Its place among the steps, counted from 0.
        self.index = index
        #: What it ran with, the innermost loop first: ``{"rx": 2000.0, "temp": 85.0}``. Empty
        #: if the netlist sweeps nothing.
        self.values = {}
        name, value = ctypes.c_char_p(), ctypes.c_double()
        for k in range(lib.sumac_outcome_value_count(handle.pointer, index)):
            handle.call(lib.sumac_outcome_value, index, k, name, value)
            self.values[name.value.decode()] = value.value
        error = lib.sumac_outcome_error(handle.pointer, index)
        #: Why the step ended early, or None. What it computed until then is in ``result``.
        self.error = error and error.decode("utf-8", "replace")
        #: The names ngspice gives to the plots: "op1", "tran1", "noise1", "noise2".
        self.plot_names = []
        while plot := lib.sumac_outcome_plot_name(handle.pointer, index, len(self.plot_names)):
            self.plot_names.append(plot.decode())
        code = ctypes.c_int()
        #: The number after ``quit`` in the ``.control`` block, 0 if there is none. None if no
        #: block ended with it.
        self.quit = None
        if lib.sumac_outcome_quit(handle.pointer, index, code) == 0:
            self.quit = code.value
        self._result = None
        self._measures = None

    @property
    def output(self):
        """What the ``.control`` block printed, a pair for each line: whether it says what went
        wrong, and the text. ``[(False, "vmax = 5.000000e+00"), (True, "rc.cir:12: ...")]``"""
        error, lines = ctypes.c_int(), []
        for k in range(lib.sumac_outcome_output_count(self._handle.pointer, self.index)):
            text = lib.sumac_outcome_output(self._handle.pointer, self.index, k, error)
            lines.append((bool(error.value), text.decode("utf-8", "replace")))
        return lines

    @property
    def result(self):
        """The plots, a :class:`sumac.Result`. None if the circuit could not be built with
        these values."""
        if self._result is None:
            pointer = lib.sumac_outcome_result(self._handle.pointer, self.index)
            if pointer:
                self._result = Result(pointer, self._handle)
        return self._result

    @property
    def measures(self):
        """What the ``.meas`` cards found, a :class:`sumac.Measure` for each name."""
        if self._measures is None:
            self._measures = _measure.measures(self._handle, self.index)
        return self._measures

    @property
    def tables(self):
        """What the ``.print`` cards ask for, a :class:`sumac.Table` for each card and plot."""
        return _measure.tables(self._handle, self.index)

    @property
    def fourier(self):
        """What the ``.four`` cards found: for each signal a dictionary with ``signal``,
        ``fundamental``, ``thd`` in percent and the list ``harmonics``."""
        return _measure.fourier(self._handle, self.index)

    def __repr__(self):
        values = " ".join(f"{name}={value:.15g}" for name, value in self.values.items())
        return f"<Step {self.index}{': ' if values else ''}{values}{' failed' if self.error else ''}>"


class Outcome:
    """What :meth:`sumac.Circuit.simulate` gives: the steps, in their order.

    ``len(outcome)``, ``outcome[k]`` and iteration give the steps. A netlist that sweeps nothing
    has one, without values."""

    def __init__(self, pointer, warnings=()):
        self._handle = Handle(pointer, "outcome")
        self.steps = [Step(self._handle, k) for k in range(lib.sumac_outcome_step_count(pointer))]
        #: What was noticed about the netlist, each sentence once.
        self.warnings = list(warnings)

    def __len__(self):
        return len(self.steps)

    def __iter__(self):
        return iter(self.steps)

    def __getitem__(self, key):
        return self.steps[key]

    def measure(self, name):
        """The value of a ``.meas`` card in each step; None where it failed."""
        name = name.lower()
        found = [step.measures.get(name) for step in self.steps]
        if self.steps and not any(found):
            known = sorted({known for step in self.steps for known in step.measures})
            raise ValueError(f"there is no measurement '{name}'; there are {', '.join(known) or 'none'}")
        return [m and m.value for m in found]

    def json(self):
        """Everything but the waveforms, as the command prints it with ``--json``."""
        return lib.sumac_outcome_json(self._handle.pointer).decode()

    def text(self):
        """The results as the command shows them."""
        return lib.sumac_outcome_text(self._handle.pointer).decode()

    def write_raw(self, path, ascii=False):
        """Write the plots of all steps to one SPICE3 raw file, step after step. In a sweep the
        title of each plot ends in the step, ``[step 2 of 6: rx=2000 temp=85]``. Without a plot
        there is nothing to write: that is a :class:`sumac.StateError`, and there is no file."""
        self._handle.call(lib.sumac_outcome_write_raw, encode(os.fspath(path)), int(ascii))
