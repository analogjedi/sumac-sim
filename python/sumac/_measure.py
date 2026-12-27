# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""What a netlist measures and prints, for each step."""

import ctypes
import json
import math

from ._lib import lib


class _Numbers(ctypes.Structure):
    """``sumac_measure`` of the header."""

    _fields_ = [(name, ctypes.c_char_p) for name in ("name", "analysis", "form", "why")]
    _fields_ += [("ok", ctypes.c_int)]
    _fields_ += [(name, ctypes.c_double) for name in ("value", "at", "start", "stop", "trig", "targ")]


class Measure:
    """What a ``.meas`` card found. ``float(m)`` is the value, and a :class:`ValueError` that says
    why if there is none. A number that does not apply is None."""

    def __init__(self, found):
        def number(x):
            return None if math.isnan(x) else x

        #: In lower case.
        self.name = found.name.decode()
        #: "tran", "ac", "dc", "noise" or "spectrum".
        self.analysis = found.analysis.decode()
        #: "trig-targ", "when", "find-at", "max", "param" and so on.
        self.form = found.form.decode()
        #: In SI units; None if the measurement failed.
        self.value = number(found.value)
        #: The place on the scale: for find, deriv, min and max.
        self.at = number(found.at)
        #: The window that was used, as far as there are data.
        self.start, self.stop = number(found.start), number(found.stop)
        #: The two places whose distance a "trig-targ" gives.
        self.trig, self.targ = number(found.trig), number(found.targ)
        #: Why it failed, or None.
        self.why = found.why and found.why.decode("utf-8", "replace")

    def __float__(self):
        if self.value is None:
            raise ValueError(f"the measurement '{self.name}' failed: {self.why}")
        return self.value

    def __repr__(self):
        return f"<Measure {self.name} {f'failed: {self.why}' if self.value is None else f'= {self.value:.10g}'}>"


class Table:
    """What a ``.print`` card asks for, on the grid of the analysis card."""

    def __init__(self, handle, step, index):
        self._handle = handle
        self._place = step, index
        self._rows, columns = ctypes.c_size_t(), ctypes.c_size_t()
        handle.call(lib.sumac_outcome_table_shape, step, index, self._rows, columns)

        def words(function):
            return [function(handle.pointer, step, index, k).decode() for k in range(columns.value)]

        #: "op", "dc", "ac", "tran", "noise", "noise_total", "tf", "sens", "pz" or "spectrum".
        self.analysis = lib.sumac_outcome_table_analysis(handle.pointer, step, index).decode()
        #: Headings: a signal, or an expression as it is written. The first is the time, the
        #: frequency or the swept value; an operating point has none.
        self.columns = words(lib.sumac_outcome_table_column)
        #: "V", "A", "s", "Hz"; "" if none is known.
        self.units = words(lib.sumac_outcome_table_unit)

    def __len__(self):
        return self._rows.value

    def column(self, name_or_index):
        """The numbers of one column, by its heading or its place, as a list."""
        k = name_or_index
        if isinstance(k, str):
            names = [name.lower() for name in self.columns]
            if k.lower() not in names:
                raise ValueError(f"there is no column '{k}'; there are {', '.join(self.columns)}")
            k = names.index(k.lower())
        place = (self._handle.pointer, *self._place, range(len(self.columns))[k])
        data = lib.sumac_outcome_table_data(*place)
        if not lib.sumac_outcome_table_complex(*place):
            return data[: len(self)]
        parts = data[: 2 * len(self)]
        return [complex(re, im) for re, im in zip(parts[::2], parts[1::2])]

    def __repr__(self):
        return f"<Table {self.analysis}: {', '.join(self.columns)}; {len(self)} rows>"


def measures(handle, step):
    """All measurements of a step by name. Of several with one name the last, as in ngspice."""
    found = {}
    for k in range(lib.sumac_outcome_measure_count(handle.pointer, step)):
        numbers = _Numbers()
        handle.call(lib.sumac_outcome_measure, step, k, ctypes.byref(numbers))
        m = Measure(numbers)
        found[m.name] = m
    return found


def tables(handle, step):
    return [Table(handle, step, k) for k in range(lib.sumac_outcome_table_count(handle.pointer, step))]


def fourier(handle, step):
    """From the JSON of the outcome, which is read once for all steps."""
    if not hasattr(handle, "fourier"):
        steps = json.loads(lib.sumac_outcome_json(handle.pointer))["steps"]
        handle.fourier = [step["fourier"] for step in steps]
    return handle.fourier[step]
