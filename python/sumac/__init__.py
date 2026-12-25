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

``Circuit.warnings`` has the warnings of the last run. When a netlist cannot be
read or run, the exception has in ``warnings`` what had been noticed until then:
the cause is often there.

Ctrl-C stops a run; the KeyboardInterrupt carries what was computed until then
in ``result``. See ``Circuit.run`` for progress reports and cancelling.
"""

from ._circuit import Circuit, load, loads
from ._control import Cancel, Progress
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
from ._result import ComplexView, Plot, Result
from ._sim import Simulation

__all__ = [
    "Circuit",
    "load",
    "loads",
    "Result",
    "Plot",
    "ComplexView",
    "Simulation",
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
