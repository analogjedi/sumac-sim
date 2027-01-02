# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Finds the C library and declares its functions."""

import ctypes
import os
import sys
from ctypes import CFUNCTYPE, POINTER, c_char_p, c_double, c_int, c_size_t, c_uint8, c_uint32, c_uint64, c_void_p

API_VERSION = 7  # major * 1000 + minor of the header this file follows

_NAME = {"darwin": "libsumac_capi.dylib", "win32": "sumac_capi.dll"}.get(sys.platform, "libsumac_capi.so")


def _candidates():
    if os.environ.get("SUMAC_LIBRARY"):
        yield os.environ["SUMAC_LIBRARY"]
        return
    here = os.path.dirname(os.path.abspath(__file__))
    yield os.path.join(here, _NAME)
    targets = [os.environ.get("CARGO_TARGET_DIR"), os.path.join(here, "..", "..", "target")]
    for target in filter(None, targets):
        for profile in ("release", "debug"):
            yield os.path.join(target, profile, _NAME)


def _open():
    tried = []
    for path in _candidates():
        if os.path.exists(path):
            return ctypes.CDLL(path)
        tried.append(path)
    raise ImportError(
        "cannot find the Sumac library; build it with 'cargo build --release -p sumac-capi' "
        "or set SUMAC_LIBRARY to its path. Looked at: " + ", ".join(tried)
    )


def _check_version(library):
    """An older library lacks functions that are declared below, so this comes
    before anything else is asked of it."""

    def words(version):
        return f"{version // 1000}.{version % 1000}"

    try:
        version = library.sumac_api_version
    except AttributeError:
        raise ImportError(f"{library._name} is not a Sumac library: it does not say its version") from None
    version.argtypes, version.restype = [], c_uint32
    found = version()
    if found != API_VERSION:
        raise ImportError(
            f"{library._name} has version {words(found)} of the Sumac interface, this package needs "
            f"{words(API_VERSION)}; build both from one revision, or set SUMAC_LIBRARY to another library"
        )


lib = _open()
_check_version(lib)

_H = c_void_p
_STR = c_char_p
_D = c_double
_PD = POINTER(c_double)
_PP = POINTER(c_void_p)
_PSTR = POINTER(c_char_p)
_PSIZE = POINTER(c_size_t)
_PU32 = POINTER(c_uint32)
_PU64 = POINTER(c_uint64)
_PINT = POINTER(c_int)

#: Called with user, analysis, reached, end, steps.
PROGRESS = CFUNCTYPE(None, c_void_p, c_size_t, c_double, c_double, c_uint64)
#: Called with user, index, start, end, points, complete, count, values.
CYCLE = CFUNCTYPE(c_int, c_void_p, c_uint64, c_double, c_double, c_uint64, c_int, c_size_t, _PD)

# Every function returns a status unless listed in _OTHER.
_STATUS = {
    "circuit_create": [_PP],
    "circuit_set_bin_width": [_H, c_int],
    "circuit_add_include_dir": [_H, _STR],
    "circuit_load_file": [_H, _STR],
    "circuit_load_string": [_H, _STR, _STR],
    "circuit_set_temp": [_H, _D],
    "circuit_set_seed": [_H, c_uint64],
    "circuit_set_param": [_H, _STR, _D],
    "circuit_set_option": [_H, _STR, _D],
    "circuit_alter": [_H, _STR, _D],
    "circuit_source_external": [_H, _STR, _D],
    "circuit_set_title": [_H, _STR],
    "circuit_node": [_H, _STR, _PU32],
    "circuit_add_model": [_H, _STR, c_int, _PU32],
    "circuit_model_param": [_H, c_uint32, _STR, _D],
    "circuit_add_device": [_H, _STR, c_int, _PU32, c_size_t, _PU32],
    "circuit_device_param": [_H, c_uint32, _STR, _D],
    "circuit_device_model": [_H, c_uint32, c_uint32],
    "circuit_device_control": [_H, c_uint32, c_uint32],
    "circuit_find_device": [_H, _STR, _PU32],
    "circuit_source_dc": [_H, c_uint32, _D],
    "circuit_source_ac": [_H, c_uint32, _D, _D],
    "circuit_source_pulse": [_H, c_uint32] + [_D] * 8,
    "circuit_source_sin": [_H, c_uint32] + [_D] * 6,
    "circuit_source_exp": [_H, c_uint32] + [_D] * 6,
    "circuit_source_pwl": [_H, c_uint32, _PD, _PD, c_size_t, _D],
    "circuit_set_ic": [_H, c_uint32, _D],
    "circuit_set_nodeset": [_H, c_uint32, _D],
    "circuit_add_op": [_H],
    "circuit_add_dc": [_H, c_size_t, _PSTR, _PD, _PD, _PD],
    "circuit_add_ac": [_H, c_int, c_size_t, _D, _D],
    "circuit_add_noise": [_H, c_uint32, c_uint32, _STR, c_int, c_size_t, _D, _D],
    "circuit_add_tran": [_H, _D, _D, _D, _D, c_int],
    "circuit_save": [_H, _STR],
    "circuit_warning_count": [_H, _PSIZE],
    "circuit_warning": [_H, c_size_t, _PSTR],
    "circuit_run": [_H, _STR, c_int, _PP],
    "circuit_tran_cycles": [_H, c_size_t, c_size_t, _PSTR, _D, _D, c_uint64, _STR, _D, c_int, _D, CYCLE, c_void_p],
    "circuit_simulate": [_H, _H, _PP],
    "circuit_steps": [_H, _PP],
    "circuit_write_outside": [_H, c_int],
    "outcome_value": [_H, c_size_t, c_size_t, _PSTR, _PD],
    "outcome_write_raw": [_H, _STR, c_int],
    "outcome_measure": [_H, c_size_t, c_size_t, c_void_p],
    "outcome_measure_find": [_H, c_size_t, _STR, c_void_p],
    "outcome_table_shape": [_H, c_size_t, c_size_t, _PSIZE, _PSIZE],
    "outcome_quit": [_H, c_size_t, _PINT],
    "cancel_create": [_PP],
    "circuit_set_cancel": [_H, _H],
    "circuit_set_progress": [_H, PROGRESS, c_void_p, _D],
    "sim_set_cancel": [_H, _H],
    "result_cancelled": [_H, _PINT],
    "result_plot_count": [_H, _PSIZE],
    "result_plot_name": [_H, c_size_t, _PSTR],
    "result_plot_error": [_H, c_size_t, _PSTR],
    "result_plot_analysis": [_H, c_size_t, _PSIZE],
    "result_plot_shape": [_H, c_size_t, _PSIZE, _PSIZE, _PINT],
    "result_signal": [_H, c_size_t, c_size_t, _PSTR, _PSTR],
    "result_find": [_H, c_size_t, _STR, _PSIZE],
    "result_data": [_H, c_size_t, c_size_t, POINTER(_PD)],
    "result_marks": [_H, c_size_t, POINTER(POINTER(c_uint8))],
    "result_stats_json": [_H, _PSTR],
    "result_write_raw": [_H, _STR, c_int],
    "sim_create": [_H, _PP],
    "sim_signal_count": [_H, _PSIZE],
    "sim_signal_name": [_H, c_size_t, _PSTR],
    "sim_signal_index": [_H, _STR, _PSIZE],
    "sim_op": [_H],
    "sim_start": [_H, _D, _D, _D, c_int],
    "sim_time": [_H, _PD],
    "sim_values": [_H, POINTER(_PD), _PSIZE],
    "sim_value": [_H, c_size_t, _PD],
    "sim_propose": [_H, _D, _PD],
    "sim_proposed_values": [_H, _PD, POINTER(_PD), _PSIZE],
    "sim_interpolate": [_H, c_size_t, _D, _PD],
    "sim_commit": [_H, c_int],
    "sim_control": [_H, _STR, _D],
    "sim_set_source": [_H, _STR, _D, _D],
    "sim_set_sources": [_H, c_size_t, _PSTR, _PD, _PD],
    "sim_external_count": [_H, _PSIZE],
    "sim_external": [_H, c_size_t, _PSTR, _PD],
    "sim_tran_count": [_H, _PSIZE],
    "sim_tran": [_H, c_size_t, _PD, _PD, _PD, _PD, _PINT],
    "sim_warning_count": [_H, _PSIZE],
    "sim_warning": [_H, c_size_t, _PSTR],
    "sim_stability": [_H, _PINT, _PSIZE],
    "sim_growing": [_H, c_size_t, _PD, _PD, _PSTR],
    "sim_counts": [_H, _PU64, _PU64, _PU64, _PU64],
}

_OTHER = {
    "cancel_free": ([_H], None),
    "cancel_request": ([_H], None),
    "cancel_reset": ([_H], None),
    "cancel_requested": ([_H], c_int),
    "circuit_free": ([_H], None),
    "circuit_error": ([_H], _STR),
    "outcome_free": ([_H], None),
    "outcome_message": ([_H], _STR),
    "outcome_step_count": ([_H], c_size_t),
    "outcome_value_count": ([_H, c_size_t], c_size_t),
    "outcome_result": ([_H, c_size_t], c_void_p),
    "outcome_plot_name": ([_H, c_size_t, c_size_t], _STR),
    "outcome_error": ([_H, c_size_t], _STR),
    "outcome_measure_count": ([_H, c_size_t], c_size_t),
    "outcome_table_count": ([_H, c_size_t], c_size_t),
    "outcome_table_analysis": ([_H, c_size_t, c_size_t], _STR),
    "outcome_table_column": ([_H] + [c_size_t] * 3, _STR),
    "outcome_table_unit": ([_H] + [c_size_t] * 3, _STR),
    "outcome_table_complex": ([_H] + [c_size_t] * 3, c_int),
    "outcome_table_data": ([_H] + [c_size_t] * 3, _PD),
    "outcome_output_count": ([_H, c_size_t], c_size_t),
    "outcome_output": ([_H, c_size_t, c_size_t, _PINT], _STR),
    "outcome_json": ([_H], _STR),
    "outcome_text": ([_H], _STR),
    "result_free": ([_H], None),
    "result_error": ([_H], _STR),
    "sim_free": ([_H], None),
    "sim_error": ([_H], _STR),
}

for _name, _args in _STATUS.items():
    _f = getattr(lib, "sumac_" + _name)
    _f.argtypes, _f.restype = _args, c_int
for _name, (_args, _result) in _OTHER.items():
    _f = getattr(lib, "sumac_" + _name)
    _f.argtypes, _f.restype = _args, _result
