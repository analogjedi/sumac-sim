/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* Interface between Sumac and a digital simulator, or any other program that
 * runs alongside a circuit, in a shared library.
 *
 * The library exports one function, sumac_cosim_entry. It returns a table of
 * functions that create engines and run them. A complete small engine is in
 * ../tests/engine.c. The prefix fc_ comes from an earlier name of the project.
 *
 * Time never goes backwards. The analog side can try a time step and take it
 * back, but it never asks an engine to do so. An engine works through slots: the
 * moments at which something happens in it. Within a slot it settles completely.
 *
 * General rules:
 *  - All calls for one engine come from one thread. The functions in fc_host may
 *    only be called during such a call and from the same thread.
 *  - A library can be asked for several engines, so everything that belongs to
 *    one of them must be kept in what create returns, not in static variables.
 *  - No C++ exception may leave a function. Catch it and return FC_EMODEL.
 *  - Text is UTF-8.
 */
#ifndef SUMAC_COSIM_H
#define SUMAC_COSIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FC_ABI_VERSION 1u

/* Time in femtoseconds. */
typedef uint64_t fc_tick;
#define FC_NEVER UINT64_MAX

/* What functions return. Negative values are errors: the simulation ends with
 * the text that last_error gives. */
enum {
    FC_OK = 0,
    FC_FINISHED = 1,      /* done as asked, and the model ends the simulation */
    FC_EUNSUPPORTED = -1, /* the engine cannot do this */
    FC_EMODEL = -2,       /* the model failed */
    FC_EUSAGE = -3        /* the call made no sense */
};

enum { FC_IN = 0, FC_OUT = 1, FC_INOUT = 2 };
enum { FC_LOGIC = 0, FC_REAL = 1 };

/* Logic values, coded as in the Verilog programming interface: aval is the low
 * bit, bval the high one. */
enum { FC_L0 = 0, FC_L1 = 1, FC_Z = 2, FC_X = 3 };

/* Properties of an engine. */
enum {
    /* It can say when it will next do something by itself: see next_event.
     * Without this it has to be run to find out, so that only one such engine
     * can take part in an exact simulation. */
    FC_CAP_LOOKAHEAD = 1,
    /* After destroy, create works again and gives an engine in its first state. */
    FC_CAP_RESETTABLE = 2,
    /* Inputs may be FC_X or FC_Z. */
    FC_CAP_FOUR_STATE = 4,
    /* It reads node voltages by itself with probe_open and probe_read. */
    FC_CAP_PROBES = 8
};

/* Severity of a message. */
enum { FC_INFO = 0, FC_WARNING = 1, FC_ERROR = 2 };

/* A port of width 1 has one signal, called name. A wider one has the signals
 * name[width-1] down to name[0]. */
typedef struct fc_port {
    const char *name;
    uint32_t dir;   /* FC_IN, FC_OUT or FC_INOUT */
    uint32_t kind;  /* FC_LOGIC, or FC_REAL with a width of 1 */
    uint32_t width;
    /* Inputs that change at the same moment are applied in the order of their
     * phases, lowest first. With data in phase 0 and the clock in phase 1, a
     * flip-flop samples the new data; the other way round, the old. */
    uint32_t phase;
} fc_port;

/* A new value of one signal. */
typedef struct fc_change {
    /* Counts the signals of all ports, logic and real together, in the order in
     * which ports lists them, starting with the highest bit of each. */
    uint32_t id;
    uint32_t logic; /* for FC_LOGIC */
    double real;    /* for FC_REAL */
} fc_change;

/* Where a call left the engine. All zero before the call. */
typedef struct fc_result {
    /* Every slot before this has been executed, and none after it. */
    fc_tick tick;
    /* The next slot still to be executed if no input changes, or FC_NEVER. May
     * be too early, never too late: a change before this time is an error. A
     * multiple of precision. Ignored without FC_CAP_LOOKAHEAD. */
    fc_tick next_event;
    /* Outputs that changed in the slot at tick. The array belongs to the engine
     * and has to stay as it is until the next call for this engine. */
    uint32_t n_changes;
    const fc_change *changes;
} fc_result;

/* What the simulator offers to an engine. Valid until destroy returns. */
typedef struct fc_host {
    uint32_t struct_size; /* later versions may add members at the end */
    void *ctx;            /* first argument of the functions below */
    void (*log)(void *ctx, int severity, const char *message);
    /* A number for the voltage of a node of the circuit, or a negative value for
     * engines without FC_CAP_PROBES. If there is no such node, the simulation
     * ends with an error after the present call. */
    int (*probe_open)(void *ctx, const char *node);
    /* The voltage at the present time of the engine; before the first operating
     * point 0. Fails, and leaves value alone, if there is no such probe or if it
     * was opened after start and the analog side has not moved on since. */
    int (*probe_read)(void *ctx, int probe, double *value);
} fc_host;

/* Valid during create only: copy what is needed later. */
typedef struct fc_config {
    uint32_t struct_size;
    uint32_t argc;
    const char *const *argv; /* options for the model, such as plusargs */
    uint64_t seed;           /* for random numbers of the model */
} fc_config;

typedef struct fc_engine_vtbl {
    uint32_t abi_version; /* FC_ABI_VERSION */
    uint32_t struct_size; /* sizeof(fc_engine_vtbl) */
    uint32_t caps;        /* sum of FC_CAP_... */
    uint32_t reserved;    /* 0 */

    /* A new engine, passed to all functions below, or NULL after saying why with
     * log and FC_ERROR. */
    void *(*create)(const fc_host *host, const fc_config *config);
    /* Free it, however far it has come. Do not run what the model does at the end
     * of a simulation: that is for finish. */
    void (*destroy)(void *engine);
    /* The ports. The array stays valid and unchanged until destroy. */
    int (*ports)(void *engine, const fc_port **ports, uint32_t *count);
    /* The engine's own unit of time in femtoseconds, at least 1. All times it is
     * given and all it returns are multiples of this. */
    fc_tick (*precision)(void *engine);

    /* Execute the slot at time 0 with these values on all inputs. They have been
     * there all along: this is not a signal edge. Report the value of every
     * output. */
    int (*start)(void *engine, const fc_change *inputs, uint32_t count, fc_result *result);
    /* Execute slots before limit, in order. Stop after the first one in which an
     * output changes and return its time; otherwise return limit. An engine
     * without lookahead may stop within the slot at limit and report changes
     * there. */
    int (*advance)(void *engine, fc_tick limit, fc_result *result);
    /* Apply inputs at time t and execute the slot at t completely, including what
     * the model itself had planned for it. There is no unexecuted slot before t.
     * count may be 0, and there may be several calls for the same t. */
    int (*exchange)(void *engine, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *result);

    /* The reason for the last error, or NULL. */
    const char *(*last_error)(void *engine);

    /* Any of the following may be NULL. */

    /* The simulation is over, or something else in it has failed: do what the
     * model does last. */
    int (*finish)(void *engine);
    /* Only these outputs are connected to anything. The engine need not stop for
     * the others, nor report them. Called before start. */
    void (*watch)(void *engine, const uint32_t *ids, uint32_t count);
    /* Write the complete state to buffer, which has room for size bytes, and set
     * size to what was used. With buffer NULL, only set size to what is needed. */
    int (*save)(void *engine, void *buffer, size_t *size);
    /* Go back to a saved state. */
    int (*restore)(void *engine, const void *buffer, size_t size);
} fc_engine_vtbl;

#if defined(__GNUC__)
#define FC_EXPORT __attribute__((visibility("default")))
#else
#define FC_EXPORT
#endif

/* The one function a library exports. The table must stay valid. Return NULL if
 * the library cannot work with version host_abi of this interface. */
FC_EXPORT const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi);

#ifdef __cplusplus
}
#endif
#endif
