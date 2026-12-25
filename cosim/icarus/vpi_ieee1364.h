/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* The small part of the Verilog procedural interface that Sumac uses, declared
 * from IEEE 1364-2005 (clause 27 and annex G). The header that comes with Icarus
 * is under the GPL, so it is not included here. A commercial simulator's own
 * header declares the same things. */
#ifndef SUMAC_VPI_IEEE1364_H
#define SUMAC_VPI_IEEE1364_H

#include <stdint.h>

typedef int32_t PLI_INT32;
typedef uint32_t PLI_UINT32;
typedef char PLI_BYTE8;
typedef PLI_UINT32 *vpiHandle;

typedef struct t_vpi_time {
    PLI_INT32 type;
    PLI_UINT32 high, low;
    double real;
} s_vpi_time;

typedef struct t_vpi_vecval {
    PLI_UINT32 aval, bval;
} s_vpi_vecval;

typedef struct t_vpi_value {
    PLI_INT32 format;
    union {
        PLI_BYTE8 *str;
        PLI_INT32 scalar;
        PLI_INT32 integer;
        double real;
        struct t_vpi_time *time;
        struct t_vpi_vecval *vector;
        struct t_vpi_strengthval *strength;
        PLI_BYTE8 *misc;
    } value;
} s_vpi_value;

typedef struct t_cb_data {
    PLI_INT32 reason;
    PLI_INT32 (*cb_rtn)(struct t_cb_data *);
    vpiHandle obj;
    s_vpi_time *time;
    s_vpi_value *value;
    PLI_INT32 index;
    PLI_BYTE8 *user_data;
} s_cb_data;

enum { vpiSize = 4, vpiTimePrecision = 12 };
enum { vpiVectorVal = 9, vpiRealVal = 7, vpiSuppressVal = 13 };
enum { vpiSimTime = 2, vpiSuppressTime = 3 };
enum { vpiNoDelay = 1 };
enum { vpiFinish = 67 };
enum {
    cbValueChange = 1,
    cbAtStartOfSimTime = 5,
    cbReadWriteSynch = 6,
    cbStartOfSimulation = 11,
    cbEndOfSimulation = 12
};

extern vpiHandle vpi_register_cb(s_cb_data *data);
extern PLI_INT32 vpi_remove_cb(vpiHandle callback);
extern vpiHandle vpi_handle_by_name(PLI_BYTE8 *name, vpiHandle scope);
extern PLI_INT32 vpi_get(PLI_INT32 property, vpiHandle object);
extern void vpi_get_time(vpiHandle object, s_vpi_time *time);
extern void vpi_get_value(vpiHandle object, s_vpi_value *value);
extern vpiHandle vpi_put_value(vpiHandle object, s_vpi_value *value, s_vpi_time *time, PLI_INT32 flags);
extern PLI_INT32 vpi_control(PLI_INT32 operation, ...);
extern PLI_INT32 vpi_printf(PLI_BYTE8 *format, ...);

typedef struct t_vpi_vlog_info {
    PLI_INT32 argc;
    PLI_BYTE8 **argv;
    PLI_BYTE8 *product;
    PLI_BYTE8 *version;
} s_vpi_vlog_info;
extern PLI_INT32 vpi_get_vlog_info(s_vpi_vlog_info *info);

#endif
