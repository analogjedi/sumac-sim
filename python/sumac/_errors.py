# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Failures of the simulator, carrying its own message."""


class SumacError(RuntimeError):
    #: Results obtained before the failure, if any.
    result = None


class ArgumentError(SumacError, ValueError):
    pass


class NetlistError(SumacError):
    pass


class BuildError(SumacError):
    pass


class SolveError(SumacError):
    pass


class FileError(SumacError, OSError):
    pass


class StateError(SumacError):
    pass


class UnsupportedError(SumacError):
    pass


class InternalError(SumacError):
    pass


class Cancelled(SumacError):
    """Stopped by :class:`sumac.Cancel`."""


BY_STATUS = {
    1: ArgumentError,
    2: NetlistError,
    3: BuildError,
    4: SolveError,
    5: FileError,
    6: StateError,
    7: UnsupportedError,
    8: InternalError,
    9: Cancelled,
}
