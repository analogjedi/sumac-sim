# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Stopping and watching what takes long."""

import _thread
import contextlib
import ctypes
import threading
import weakref
from collections import namedtuple

from ._errors import SumacError, StateError
from ._lib import lib

#: ``analysis`` is the position of the analysis in the circuit, ``reached`` the
#: simulated time and ``end`` the stop time. In analyses other than a transient
#: both count points, as ``steps`` does.
Progress = namedtuple("Progress", "analysis reached end steps")


class Cancel:
    """Stops runs and simulations from another thread or a signal handler.

        cancel = sumac.Cancel()
        threading.Timer(60, cancel.request).start()
        circuit.run(cancel=cancel)  # raises sumac.Cancelled

    A request stands until :meth:`reset`. Nothing but these two methods, called
    by you, changes it. :meth:`request` tells a run in progress at once; a
    request that other code makes through the pointer is seen by the run within
    a tenth of a second."""

    def __init__(self):
        self.pointer = ctypes.c_void_p()
        # The flags of the calls that watch this one, by identity. Every use of
        # it is one step for the interpreter, since `request` may be called by a
        # signal handler in the middle of anything.
        self._watching = {}
        status = lib.sumac_cancel_create(self.pointer)
        if status:
            raise SumacError(f"cannot create a cancel flag (status {status})")
        weakref.finalize(self, lib.sumac_cancel_free, self.pointer)

    def request(self):
        lib.sumac_cancel_request(self.pointer)
        for own in list(self._watching.values()):
            own.request()

    def reset(self):
        lib.sumac_cancel_reset(self.pointer)

    @property
    def requested(self):
        return bool(lib.sumac_cancel_requested(self.pointer))


@contextlib.contextmanager
def own_flag(callers):
    """A flag for one call, which is also requested when ``callers`` is."""
    own = Cancel()
    if callers is None:
        yield own
        return
    callers._watching[id(own)] = own
    try:
        # After the entry, so that no request falls between the two.
        if callers.requested:
            own.request()
        yield own
    finally:
        del callers._watching[id(own)]


class Mailbox:
    """The latest progress, from the thread that computes to the one that waits."""

    def __init__(self):
        self.latest = None
        self.wake = threading.Event()

    def put(self, progress):
        self.latest = progress
        self.wake.set()


def run_interruptible(handle, cancel, work, on_progress=None):
    """Call ``work(mailbox, stop)`` on another thread and wait for it. Python runs
    signal handlers only on the main thread and only between its own
    instructions, so that a thread inside the library would not notice Ctrl-C.

    ``stop`` is the flag that ``work`` has to watch. It is requested together
    with ``cancel``, the caller's flag or None, and by what a signal handler or
    ``on_progress`` raises here. The work is still waited for then. Returns the
    exceptions of ``work`` and of the wait."""
    with own_flag(cancel) as stop:
        return _wait(handle, cancel, stop, work, on_progress)


def _wait(handle, cancel, stop, work, on_progress):
    mailbox = Mailbox()
    finished = []  # what `work` raised, or None
    ticket = [None]  # whoever takes it decides whether the work begins

    def body():
        try:
            ticket.pop()
        except IndexError:
            return
        error = None
        try:
            work(mailbox, stop)
        except BaseException as e:
            error = e
        finished.append(error)
        mailbox.wake.set()

    interrupt = None

    def hand_over():
        progress, mailbox.latest = mailbox.latest, None
        if progress is not None and on_progress is not None and interrupt is None:
            on_progress(progress)

    me = threading.get_ident()
    if me in handle.waiting:
        # From a progress callback or a signal handler of a call that waits here
        # already. The new work would wait until the other has ended, and Ctrl-C
        # would stop neither: the loop that passes it on stands still meanwhile.
        raise StateError("this object cannot be used while it is running")
    handle.waiting.add(me)
    try:
        try:
            _thread.start_new_thread(body, ())
        except BaseException as e:
            try:
                ticket.pop()
            except IndexError:
                interrupt = e  # a signal arrived when the thread had just started
            else:
                raise
        while not finished:
            try:
                # The caller's flag tells `stop` only when its method is used:
                # code that holds its pointer requests it without a word.
                if interrupt is not None or (cancel is not None and cancel.requested):
                    stop.request()
                # Windows does not interrupt a wait: look now and then.
                mailbox.wake.wait(0.1)
                mailbox.wake.clear()
                hand_over()
            except BaseException as e:
                interrupt = interrupt or e
        # The work may end while an earlier report is handed over. The last one
        # says that the analysis has ended, and the caller was promised it.
        try:
            hand_over()
        except BaseException as e:
            interrupt = interrupt or e
    finally:
        handle.waiting.discard(me)
    return finished[0], interrupt
