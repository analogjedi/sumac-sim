# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Per-cycle summaries of a transient analysis."""

from collections import namedtuple
from types import MappingProxyType

EDGE_CROSS, EDGE_RISE, EDGE_FALL = 0, 1, 2
EDGES = {"cross": EDGE_CROSS, "rise": EDGE_RISE, "fall": EDGE_FALL}

#: The ten measurements of one signal over one cycle, matching ``.meas``:
#: ``integ``, ``avg`` and ``rms`` over all rows; ``min``, ``min_at``, ``max``,
#: ``max_at``, ``pp``, ``first`` and ``last`` over solved rows.
CycleSignal = namedtuple("CycleSignal", "integ avg rms min min_at max max_at pp first last")


class Cycle:
    """One cycle of a transient analysis, from ``start`` to ``end`` seconds.

    ``signals[name]`` (or ``cycle[name]``) gives the :class:`CycleSignal` of each
    requested signal. ``complete`` is ``True`` for a whole cycle and ``False`` for
    one cut short at the end of the run.
    """

    __slots__ = ("index", "start", "end", "points", "complete", "signals", "_lookup")

    def __init__(self, index, start, end, points, complete, names, values):
        object.__setattr__(self, "index", index)
        object.__setattr__(self, "start", start)
        object.__setattr__(self, "end", end)
        object.__setattr__(self, "points", points)
        object.__setattr__(self, "complete", complete)
        by_name = {}
        lookup = {}
        for k, name in enumerate(names):
            base = 10 * k
            sig = CycleSignal(*values[base : base + 10])
            by_name[name] = sig
            lower = name.lower()
            lookup[lower] = sig
            if lower.startswith("v(") and lower.endswith(")"):
                lookup.setdefault(lower[2:-1], sig)
            elif "(" not in lower and not lower.startswith("@"):
                lookup.setdefault(f"v({lower})", sig)
        object.__setattr__(self, "signals", MappingProxyType(by_name))
        object.__setattr__(self, "_lookup", lookup)

    @property
    def duration(self):
        return self.end - self.start

    def __getitem__(self, name):
        if name in self.signals:
            return self.signals[name]
        lower = name.lower()
        if lower in self._lookup:
            return self._lookup[lower]
        raise KeyError(name)

    def __setattr__(self, name, value):
        raise AttributeError("Cycle objects are immutable")

    def __eq__(self, other):
        if not isinstance(other, Cycle):
            return NotImplemented
        return (
            self.index == other.index
            and self.start == other.start
            and self.end == other.end
            and self.points == other.points
            and self.complete == other.complete
            and dict(self.signals) == dict(other.signals)
        )

    def __reduce__(self):
        names = tuple(self.signals.keys())
        values = tuple(x for sig in self.signals.values() for x in sig)
        return (Cycle, (self.index, self.start, self.end, self.points, self.complete, names, values))

    def __repr__(self):
        state = "complete" if self.complete else "partial"
        return (
            f"Cycle(index={self.index}, start={self.start!r}, end={self.end!r}, "
            f"points={self.points}, {state}, signals={dict(self.signals)!r})"
        )
