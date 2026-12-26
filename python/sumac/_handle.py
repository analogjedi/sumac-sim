# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Ownership of a C object."""

import ctypes
import threading
import weakref

from ._errors import BY_STATUS, SumacError, StateError
from ._lib import lib


class Handle:
    """Frees the object with the Python one. The lock is there because the
    library wants one thread at a time per object, and ctypes releases the
    interpreter lock during a call. An object that is part of another one lives as
    long as its ``owner``, which is kept, and is not freed here."""

    def __init__(self, pointer, kind, owner=None):
        self.pointer = pointer
        self._owner = owner
        self._lock = threading.RLock()
        #: Threads in `run_interruptible` for this object.
        self.waiting = set()
        # An outcome has an error for each step, so its function has another name.
        self._error = getattr(lib, f"sumac_{kind}_message" if kind == "outcome" else f"sumac_{kind}_error")
        if owner is None:
            self._finalizer = weakref.finalize(self, getattr(lib, f"sumac_{kind}_free"), pointer)

    def alone(self):
        """The lock, for use in a ``with`` statement that keeps other threads out
        for one or several calls."""
        if threading.get_ident() in self.waiting:
            # From a progress callback or a signal handler: it would wait for the
            # end of the call that it holds up.
            raise StateError("this object cannot be used while it is running")
        return self._lock

    def call(self, function, *args):
        with self.alone():
            status = function(self.pointer, *args)
            if status:
                message = self._error(self.pointer).decode("utf-8", "replace")
                raise BY_STATUS.get(status, SumacError)(message)


def encode(text):
    data = str(text).encode("utf-8")
    if b"\0" in data:
        raise ValueError("a string for the simulator cannot contain a zero byte")
    return data


def doubles(values):
    values = [float(v) for v in values]
    return (ctypes.c_double * len(values))(*values), len(values)
