# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Python interface to the Sumac circuit simulator.

    import sumac

    c = sumac.Circuit("low pass")
    c.V("v1", "in", "0", pulse=(0, 1, 0, 1e-9, 1e-9, 1, 2))
    c.R("r1", "in", "out", 1e3)
    c.C("c1", "out", "0", 1e-9)
    c.tran(1e-8, 5e-6)
    plot = c.run()["tran"]
    print(plot["time"][-1], plot["out"][-1])

``sumac.load(path)`` reads a netlist instead. Signal values are numpy arrays
when numpy is installed, memoryviews otherwise; neither is a copy.

``Circuit.run`` does the analyses, once. ``Circuit.simulate`` does all that a
netlist asks for, one step for each value of ``.step`` and of a ``.temp`` list::

    for step in sumac.load("filter.cir").simulate():
        print(step.values, step.result["tran"]["out"][-1])

Its ``.meas`` cards are in ``step.measures``, what its ``.print`` cards ask for in
``step.tables``, and ``outcome.measure("rise")`` is one number for each step.

``Circuit.warnings`` has the warnings of the last run, and what it found out about
states that the circuit does not stay in; ``Simulation.warnings`` has those of a
simulation at present. When a netlist cannot be read or run, the exception
has in ``warnings`` what had been noticed until then: the cause is often there.

Ctrl-C stops a run; the KeyboardInterrupt carries what was computed until then
in ``result``, or in ``outcome`` if it was ``simulate``. See ``Circuit.run`` for
progress reports and cancelling.
"""

from ._circuit import (
    NUMERIC_CERTIFIED,
    NUMERIC_STRICT,
    PRESET_ACCURATE,
    PRESET_FAST,
    PRESET_GOLDEN,
    Circuit,
    load,
    loads,
)
from ._control import Cancel, Progress
from ._cycle import EDGE_CROSS, EDGE_FALL, EDGE_RISE, Cycle, CycleSignal
from ._errors import (
    ArgumentError,
    BuildError,
    Cancelled,
    FileError,
    SumacError,
    InternalError,
    NetlistError,
    SolveError,
    StateError,
    UnsupportedError,
)
from ._measure import Measure, Table
from ._outcome import Outcome, Step
from ._result import AFTER, POINT, WITHIN, ComplexView, Plot, Result
from ._sim import Growing, Simulation

__all__ = [
    "Circuit",
    "load",
    "loads",
    "Outcome",
    "Step",
    "Measure",
    "Table",
    "Result",
    "Plot",
    "ComplexView",
    "POINT",
    "AFTER",
    "WITHIN",
    "Cycle",
    "CycleSignal",
    "EDGE_CROSS",
    "EDGE_RISE",
    "EDGE_FALL",
    "NUMERIC_STRICT",
    "NUMERIC_CERTIFIED",
    "PRESET_GOLDEN",
    "PRESET_ACCURATE",
    "PRESET_FAST",
    "Simulation",
    "Growing",
    "Cancel",
    "Progress",
    "SumacError",
    "ArgumentError",
    "NetlistError",
    "BuildError",
    "SolveError",
    "FileError",
    "StateError",
    "UnsupportedError",
    "InternalError",
    "Cancelled",
]
