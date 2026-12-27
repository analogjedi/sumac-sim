# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Results of a run. Signal values are read where the library keeps them."""

import ctypes
import json

from ._handle import Handle, encode
from ._lib import lib

try:
    import numpy
except ImportError:
    numpy = None

#: What a row is: see ``Plot.marks``.
POINT, AFTER, WITHIN = 0, 1, 2

_KINDS = {
    "Operating Point": "op",
    "DC transfer characteristic": "dc",
    "AC Analysis": "ac",
    "Transient Analysis": "tran",
    "Noise Spectral Density Curves": "noise",
    "Integrated Noise": "noise_total",
    "Transfer Function": "tf",
    "Sensitivity Analysis": "sens",
    "Pole-Zero Analysis": "pz",
}


class ComplexView:
    """Complex values over alternating real and imaginary parts, without a
    copy. Used when numpy is not installed."""

    def __init__(self, parts):
        self.parts = parts

    def __len__(self):
        return len(self.parts) // 2

    def __getitem__(self, k):
        if isinstance(k, slice):
            return [self[i] for i in range(len(self))[k]]
        k = range(len(self))[k]
        return complex(self.parts[2 * k], self.parts[2 * k + 1])


class Plot:
    """The signals of one analysis. ``plot["v(out)"]`` or ``plot["out"]``."""

    def __init__(self, handle, index):
        self._handle = handle
        self._index = index
        text = ctypes.c_char_p()
        handle.call(lib.sumac_result_plot_name, index, text)
        self.name = text.value.decode()
        #: "op", "dc", "ac", "tran", "noise", "noise_total", "tf", "sens" or "pz"
        self.kind = _KINDS.get(self.name, self.name)
        handle.call(lib.sumac_result_plot_error, index, text)
        #: Why the data is incomplete, or None.
        self.error = text.value.decode() or None
        analysis = ctypes.c_size_t()
        handle.call(lib.sumac_result_plot_analysis, index, analysis)
        #: Position of the analysis this plot is from, counted from 0 in the order
        #: of the analysis cards, as in ``Progress.analysis`` and in the list
        #: ``result.stats["analyses"]``.
        self.analysis = analysis.value
        signals, points, is_complex = ctypes.c_size_t(), ctypes.c_size_t(), ctypes.c_int()
        handle.call(lib.sumac_result_plot_shape, index, signals, points, is_complex)
        self.points = points.value
        self.complex = bool(is_complex.value)
        #: Signal names, the independent variable first.
        self.signals = []
        self.units = {}
        for k in range(signals.value):
            name, unit = ctypes.c_char_p(), ctypes.c_char_p()
            handle.call(lib.sumac_result_signal, index, k, name, unit)
            self.signals.append(name.value.decode())
            self.units[self.signals[-1]] = unit.value.decode()

    def __len__(self):
        return self.points

    def __contains__(self, name):
        try:
            self._find(name)
        except ValueError:
            return False
        return True

    def _find(self, name):
        k = ctypes.c_size_t()
        self._handle.call(lib.sumac_result_find, self._index, encode(name), k)
        return k.value

    def __getitem__(self, name):
        k = name if isinstance(name, int) else self._find(name)
        data = ctypes.POINTER(ctypes.c_double)()
        self._handle.call(lib.sumac_result_data, self._index, k, data)
        count = self.points * (2 if self.complex else 1)
        if count:
            address = ctypes.addressof(data.contents)
            values = (ctypes.c_double * count).from_address(address)
            values._owner = self._handle  # the memory is the result's
        else:
            values = (ctypes.c_double * 0)()
        if numpy is not None:
            array = numpy.frombuffer(values, dtype=numpy.complex128 if self.complex else numpy.float64)
            array.flags.writeable = False
            return array
        view = memoryview(values).cast("B").cast("d").toreadonly()
        return ComplexView(view) if self.complex else view

    @property
    def marks(self):
        """What each row is, as ``bytes``: ``POINT`` where the circuit was solved,
        ``AFTER`` for what is there just after a corner of a source, ``WITHIN`` for a
        row between two points that holds a charge and no value. Only a transient
        analysis has rows of the last two. Charges and averages take all rows, a
        peak or a level only the points."""
        data = ctypes.POINTER(ctypes.c_uint8)()
        self._handle.call(lib.sumac_result_marks, self._index, data)
        return ctypes.string_at(data, self.points) if self.points else b""

    @property
    def scale(self):
        """The independent variable: time, frequency or the swept value."""
        if self.kind in ("op", "noise_total", "tf", "pz") or self.kind == "sens" and not self.complex:
            raise ValueError(f"a '{self.kind}' plot has no independent variable")
        values = self[0]
        if self.complex:
            return values.real if numpy is not None else values.parts[0::2]
        return values


class Result:
    """All plots of a run, in the order of the analysis cards of the netlist, or
    in the order in which the analyses were added.

    Find a plot by its kind, not by its number: ``result["tran"]`` is the first
    plot of that kind. Two analyses of one kind give two plots with one name and
    kind; ``plot.analysis`` tells them apart. A noise analysis gives two plots,
    and one that failed before its first point gives none."""

    def __init__(self, pointer, owner=None):
        self._handle = Handle(pointer, "result", owner)
        count = ctypes.c_size_t()
        self._handle.call(lib.sumac_result_plot_count, count)
        self.plots = [Plot(self._handle, k) for k in range(count.value)]

    def __len__(self):
        return len(self.plots)

    def __iter__(self):
        return iter(self.plots)

    def __getitem__(self, key):
        if isinstance(key, int):
            return self.plots[key]
        for plot in self.plots:
            if plot.kind == key:
                return plot
        raise KeyError(f"there is no '{key}' plot; there are {[p.kind for p in self.plots]}")

    @property
    def stats(self):
        """Sizes, times and work done."""
        text = ctypes.c_char_p()
        self._handle.call(lib.sumac_result_stats_json, text)
        return json.loads(text.value.decode())

    @property
    def cancelled(self):
        """Whether the run was stopped before its end."""
        flag = ctypes.c_int()
        self._handle.call(lib.sumac_result_cancelled, flag)
        return bool(flag.value)

    def write_raw(self, path, ascii=False):
        """Write all plots to a SPICE3 raw file. Without a plot there is nothing
        to write: that is a :class:`sumac.StateError`, and there is no file."""
        self._handle.call(lib.sumac_result_write_raw, encode(path), int(ascii))
