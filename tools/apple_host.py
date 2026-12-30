# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Mac benchmark conditions and per-process performance-core accounting.

Observe the scheduler's choice without setting affinity or sampling other
processes. Time on the P cores is a share of CPU time over the child process
and all its threads, including start-up, input and output. It says nothing
about the number of cores used at any one time. A child of this process
would have its own counters, so pass the executable directly without a shell.
"""
import ctypes
import ctypes.util
import datetime
import errno
import os
import platform
import re
import select
import subprocess
import sys
import time
from contextlib import closing


def _read(*command):
    try:
        return subprocess.check_output(command, env=dict(os.environ, LC_ALL="C"),
                                       stderr=subprocess.DEVNULL, text=True, timeout=5).strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def _power(source, settings):
    match = re.search(r"^Now drawing from '(AC|Battery) Power'", source, re.M)
    if not match:
        return None, None
    name = match.group(1)
    profile = re.search(r"^" + name + r" Power:\s*\n((?:[ \t]+[^\n]*\n?)*)", settings, re.M)
    if profile:
        mode = re.search(r"^\s*(lowpowermode|powermode)\s+(\d+)\s*$", profile[1], re.M)
        if mode:
            modes = {"0": "automatic", "1": "low"}
            if mode[1] == "powermode":
                modes["2"] = "high"
            return name == "AC", modes.get(mode[2])
    return name == "AC", None


def _thermal():
    # Foundation reports nominal also when a sensor is unavailable.
    # This is the OS state, never proof of a particular clock frequency.
    try:
        path = ctypes.util.find_library("Foundation")
        if not path:
            return None
        lib = ctypes.CDLL(path)
        ptr = ctypes.c_void_p
        for f in (lib.objc_getClass, lib.sel_registerName):
            f.argtypes = (ctypes.c_char_p,)
            f.restype = ptr
        send = lib.objc_msgSend
        send.argtypes = (ptr, ptr)
        send.restype = ptr
        info = send(lib.objc_getClass(b"NSProcessInfo"), lib.sel_registerName(b"processInfo"))
        if info:
            send.restype = ctypes.c_long
            value = send(info, lib.sel_registerName(b"thermalState"))
            return {0: "nominal", 1: "fair", 2: "serious", 3: "critical"}.get(value)
    except (OSError, AttributeError):
        pass
    return None


def _load_sample():
    try:
        loads = os.getloadavg()
    except (AttributeError, OSError):
        loads = (None, None, None)
    return dict(utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                load1=loads[0], load5=loads[1], load15=loads[2])


def cpu_ticks():
    """Mach HOST_CPU_LOAD_INFO totals, in user, system, idle and nice order."""
    if sys.platform != "darwin":
        return None
    try:
        lib = ctypes.CDLL(None)
        u32 = ctypes.c_uint32
        task = u32.in_dll(lib, "mach_task_self_")
        lib.mach_host_self.restype = u32
        lib.mach_port_deallocate.argtypes = (u32, u32)
        lib.host_statistics.argtypes = (u32, ctypes.c_int, ctypes.POINTER(u32), ctypes.POINTER(u32))
        ticks, count = (u32 * 4)(), u32(4)
        host = lib.mach_host_self()
        if host:
            try:
                if lib.host_statistics(host, 3, ticks, ctypes.byref(count)) == 0 and count.value == 4:
                    return tuple(ticks)
            finally:
                lib.mach_port_deallocate(task, host)
    except (AttributeError, OSError, ValueError):
        pass
    return None


def idle_window(seconds=10):
    """System idle share over a quiet interval with end-of-window load averages."""
    before = cpu_ticks()
    start = time.monotonic()
    time.sleep(seconds)
    after = cpu_ticks()
    elapsed = time.monotonic() - start
    percent = None
    if before is not None and after is not None:
        # The four unsigned 32-bit tick counters can wrap independently.
        delta = [(b - a) % (1 << 32) for a, b in zip(before, after)]
        if sum(delta) and max(delta) < (1 << 31):
            percent = 100 * delta[2] / sum(delta)
    return dict(idle_percent=percent, elapsed_s=elapsed, **_load_sample())


def snapshot():
    """Whitelisted fields only. None means this reading could not be taken."""
    host = dict(arch=platform.machine(), model=None, macos=None, p_cores=None, e_cores=None,
                ac=None, low_power=None, power_mode=None, thermal=None, **_load_sample())
    if sys.platform == "darwin":
        ac, mode = _power(_read("pmset", "-g", "batt"), _read("pmset", "-g", "custom"))
        host.update(model=_read("sysctl", "-n", "machdep.cpu.brand_string") or None,
                    macos=_read("sw_vers", "-productVersion") or None,
                    ac=ac, power_mode=mode, low_power=None if mode is None else mode == "low",
                    thermal=_thermal())
        for i in range(2):
            key = "hw.perflevel%d." % i
            field = {"Performance": "p_cores", "Efficiency": "e_cores"}.get(_read("sysctl", "-n", key + "name"))
            n = _read("sysctl", "-n", key + "physicalcpu")
            if field and n.isdigit():
                host[field] = int(n)
    return host


def _unavailable(reason):
    return dict(available=False, reason=reason, cpu_ticks=None, p_ticks=None, e_ticks=None,
                user_ticks=None, system_ticks=None, user_p_ticks=None, system_p_ticks=None,
                p_percent=None)


def _split(user, system, user_p, system_p):
    if not (0 <= user_p <= user and 0 <= system_p <= system and user + system > 0):
        return _unavailable("inconsistent CPU time counters")
    total = user + system
    perf = user_p + system_p
    return dict(available=True, reason=None, cpu_ticks=total, p_ticks=perf, e_ticks=total-perf,
                user_ticks=user, system_ticks=system, user_p_ticks=user_p, system_p_ticks=system_p,
                p_percent=100 * perf / total)


def _usage(pid):
    # Darwin sys/resource.h, rusage_info_v6. A 16-byte UUID followed by
    # 56 uint64_t fields. Use absolute-time ticks directly in both parts
    # of the fraction, without assuming a tick is a nanosecond.
    counters = (ctypes.c_uint64 * 58)()
    read_usage = ctypes.CDLL(None, use_errno=True).proc_pid_rusage
    read_usage.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p)
    read_usage.restype = ctypes.c_int
    if read_usage(pid, 6, ctypes.byref(counters)):
        return _unavailable("proc_pid_rusage errno %d" % ctypes.get_errno())
    if not counters[11]:  # ri_proc_exit_abstime
        return _unavailable("missing final process counters")
    # ri_user_time, ri_system_time, ri_user_ptime and ri_system_ptime.
    return _split(counters[2], counters[3], counters[38], counters[39])


def _after_exit(proc, timeout):
    if sys.platform != "darwin" or platform.machine() != "arm64":
        return _unavailable("requires native Apple silicon")
    if proc.returncode is not None:
        return _unavailable("child already reaped")
    # kqueue blocks without polling, and unlike waitpid it leaves the
    # child's final counters in the kernel until we have read them.
    with closing(select.kqueue()) as queue:
        event = select.kevent(proc.pid, filter=select.KQ_FILTER_PROC,
                              flags=select.KQ_EV_ADD | select.KQ_EV_ONESHOT,
                              fflags=select.KQ_NOTE_EXIT)
        ready = queue.control([event], 1, timeout)
    if not ready:
        raise subprocess.TimeoutExpired(proc.args, timeout)
    # ESRCH occurs if a short-lived process exited before registration.
    if ready[0].flags & select.KQ_EV_ERROR and ready[0].data != errno.ESRCH:
        return _unavailable("kqueue errno %d" % ready[0].data)
    return _usage(proc.pid)


# The driver can give all the measured children, including the worker pools,
# a single wall-clock budget. In a separate interpreter it defaults to none.
deadline = None


class EndOfWindow(Exception):
    pass


def require_time(seconds=0):
    if deadline is not None and time.monotonic()+seconds >= deadline:
        raise EndOfWindow("measurement window ended")


def wait_usage(proc, timeout):
    """Wait for a Popen child with file or null output. Do not poll it first.

    A timeout kills and reaps the child and raises subprocess.TimeoutExpired.
    Exit status is independent of whether macOS provided CPU counters.
    """
    limit = time.monotonic() + timeout if timeout is not None else None
    try:
        if deadline is not None:
            require_time()
            limit = min(deadline, limit) if limit is not None else deadline
            timeout = max(0, limit-time.monotonic())
        try:
            usage = _after_exit(proc, timeout)
        except (AttributeError, OSError):
            usage = _unavailable("process counters unavailable")
        remaining = None if limit is None else max(0, limit - time.monotonic())
        usage["returncode"] = proc.wait(timeout=remaining)
        return usage
    except BaseException:
        proc.kill()
        proc.wait()
        require_time()
        raise


def observe(command, cwd, timeout):
    """Optional separate replay. Pass a direct command, without a shell."""
    proc = subprocess.Popen(command, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL)
    return wait_usage(proc, timeout)


def render(data):
    status = "exit %d" % data["returncode"]
    if not data["available"]:
        return "Core use unavailable (%s, %s)" % (data["reason"], status)
    return ("Whole process CPU time, %.2f%% P and %.2f%% E (%d of %d ticks on P, %s)"
            % (data["p_percent"], 100 - data["p_percent"], data["p_ticks"], data["cpu_ticks"], status))
