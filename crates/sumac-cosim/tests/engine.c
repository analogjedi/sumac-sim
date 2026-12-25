/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* A complete small engine for the interface in include/sumac_cosim.h.
 *
 * While `run` is 1, an internal clock ticks about once per nanosecond. At every
 * third tick `code` counts up if `x` is above one half and down otherwise, `y`
 * becomes code/16, and `busy` toggles.
 *
 * The tests build it in several variants and compare it with the same model
 * written in Rust. Options, given as arguments:
 *   stop=N    the model ends the simulation at its N-th tick
 *   fail=X    provoke an error: create, tick, logic or null
 *   node=X    with PROBES: y is the voltage of this node
 *   quiet=1   do not report outputs that are not connected
 */
#include "sumac_cosim.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { RUN, X, CODE, Y = CODE + 4, BUSY, SIGNALS };

#define UNIT 1000u /* 1 ps */

static const fc_port port_list[] = {
    {"run", FC_IN, FC_LOGIC, 1, 0},  {"x", FC_IN, FC_REAL, 1, 0},     {"code", FC_OUT, FC_LOGIC, 4, 0},
    {"y", FC_OUT, FC_REAL, 1, 0},    {"busy", FC_OUT, FC_LOGIC, 1, 0},
};

/* Everything that changes during a simulation. */
typedef struct state {
    fc_tick now, next;
    uint32_t run, ticks, code, busy, random;
    double x, y;
} state;

typedef struct engine {
    const fc_host *host;
    state s;
    unsigned long stop;
    int probe;
    int quiet;
    char watched[SIGNALS];
    char fail[16];
    char error[120];
    fc_change changes[SIGNALS];
} engine;

/* The value of "name=value" among the arguments, or NULL. */
static const char *option(const fc_config *c, const char *name) {
    size_t n = strlen(name);
    uint32_t k;
    for (k = 0; k < c->argc; k++)
        if (strncmp(c->argv[k], name, n) == 0 && c->argv[k][n] == '=') return c->argv[k] + n + 1;
    return NULL;
}

static void *create(const fc_host *host, const fc_config *config) {
    const char *stop = option(config, "stop"), *fail = option(config, "fail"), *node = option(config, "node");
    engine *e = calloc(1, sizeof *e);
    if (!e) {
        host->log(host->ctx, FC_ERROR, "out of memory");
        return NULL;
    }
    e->host = host;
    e->s.next = FC_NEVER;
    e->s.random = (uint32_t)config->seed | 1u;
    e->stop = stop ? strtoul(stop, NULL, 10) : 0;
    e->quiet = option(config, "quiet") != NULL;
    e->probe = node ? host->probe_open(host->ctx, node) : -1;
    if (fail) strncpy(e->fail, fail, sizeof e->fail - 1);
    if (strcmp(e->fail, "create") == 0) {
        host->log(host->ctx, FC_ERROR, "the model is in a bad mood");
        free(e);
        return NULL;
    }
    return e;
}

static void destroy(void *engine_) { free(engine_); }

static int ports(void *engine_, const fc_port **list, uint32_t *count) {
    (void)engine_;
    *list = port_list;
    *count = sizeof port_list / sizeof port_list[0];
    return FC_OK;
}

static fc_tick precision(void *engine_) {
    (void)engine_;
    return UNIT;
}

/* Until the next tick of the clock: 1 ns, or a few picoseconds more. */
static fc_tick clock_period(engine *e) {
    uint32_t r = e->s.random;
    r ^= r << 13;
    r ^= r >> 17;
    r ^= r << 5;
    e->s.random = r;
    return (fc_tick)(1000 + r % 8) * UNIT;
}

static void note(engine *e, fc_result *r, uint32_t id, uint32_t logic, double real) {
    fc_change *c;
    if (e->quiet && !e->watched[id]) return;
    c = &e->changes[r->n_changes++];
    c->id = id;
    c->logic = logic;
    c->real = real;
}

/* Execute the slot at t, in which the inputs are already up to date. `before` is
 * the state before any of that; without it, report everything. */
static int slot(engine *e, fc_tick t, const state *before, fc_result *r) {
    state *s = &e->s;
    uint32_t k;
    int code = FC_OK;
    s->now = t;
    if (s->next == t) {
        s->next = t + clock_period(e);
        s->ticks++;
        if (s->ticks % 3 == 0) {
            s->code = (s->x > 0.5 ? s->code + 1 : s->code - 1) & 15u;
            s->busy = !s->busy;
            s->y = s->code / 16.0;
        }
        if (e->probe >= 0 && e->host->probe_read(e->host->ctx, e->probe, &s->y) != FC_OK) {
            strcpy(e->error, "the voltage is not known");
            return FC_EMODEL;
        }
        if (strcmp(e->fail, "tick") == 0 && s->ticks == 5) {
            sprintf(e->error, "tick %lu went wrong", (unsigned long)s->ticks);
            return FC_EMODEL;
        }
        if (e->stop && s->ticks == e->stop) code = FC_FINISHED;
    }
    r->tick = t;
    r->next_event = s->next;
    r->n_changes = 0;
    r->changes = e->changes;
    for (k = 0; k < 4; k++) {
        uint32_t bit = s->code >> (3 - k) & 1u;
        if (!before || bit != (before->code >> (3 - k) & 1u)) note(e, r, CODE + k, bit, 0.0);
    }
    if (!before || s->y != before->y) note(e, r, Y, 0, s->y);
    if (!before || s->busy != before->busy) note(e, r, BUSY, s->busy, 0.0);
    if (r->n_changes > 0 && s->ticks > 0) {
        if (strcmp(e->fail, "logic") == 0) e->changes[0].logic = 9;
        if (strcmp(e->fail, "null") == 0) r->changes = NULL;
    }
    return code;
}

static void apply(engine *e, fc_tick t, const fc_change *inputs, uint32_t count) {
    uint32_t k;
    for (k = 0; k < count; k++) {
        if (inputs[k].id == X) {
            e->s.x = inputs[k].real;
        } else {
            uint32_t run = inputs[k].logic == FC_L1;
            if (run != e->s.run) e->s.next = run ? t + clock_period(e) : FC_NEVER;
            e->s.run = run;
        }
    }
}

static void watch(void *engine_, const uint32_t *ids, uint32_t count) {
    engine *e = engine_;
    uint32_t k;
    for (k = 0; k < count; k++) e->watched[ids[k]] = 1;
}

static int start(void *engine_, const fc_change *inputs, uint32_t count, fc_result *r) {
    engine *e = engine_;
    apply(e, 0, inputs, count);
    return slot(e, 0, NULL, r);
}

static int advance(void *engine_, fc_tick limit, fc_result *r) {
    engine *e = engine_;
    while (e->s.next < limit) {
        state before = e->s;
        int code = slot(e, e->s.next, &before, r);
        if (code != FC_OK || r->n_changes > 0) return code;
    }
    e->s.now = limit;
    r->tick = limit;
    r->next_event = e->s.next;
    return FC_OK;
}

static int exchange(void *engine_, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *r) {
    engine *e = engine_;
    state before = e->s;
    fc_tick own = e->s.next;
    apply(e, t, inputs, count);
    /* An input at the same moment must not swallow a tick that was due. */
    if (own == t && e->s.run) e->s.next = t;
    return slot(e, t, &before, r);
}

static const char *last_error(void *engine_) { return ((engine *)engine_)->error; }

static int finish(void *engine_) {
    engine *e = engine_;
    char text[60];
    sprintf(text, "%lu ticks", (unsigned long)e->s.ticks);
    e->host->log(e->host->ctx, FC_INFO, text);
    return FC_OK;
}

static int save(void *engine_, void *buffer, size_t *size) {
    engine *e = engine_;
    if (buffer && *size < sizeof e->s) return FC_EUSAGE;
    if (buffer) memcpy(buffer, &e->s, sizeof e->s);
    *size = sizeof e->s;
    return FC_OK;
}

static int restore(void *engine_, const void *buffer, size_t size) {
    engine *e = engine_;
    if (size != sizeof e->s) {
        strcpy(e->error, "this is not a state of this model");
        return FC_EUSAGE;
    }
    memcpy(&e->s, buffer, size);
    return FC_OK;
}

#ifndef VERSION
#define VERSION FC_ABI_VERSION
#endif
#ifdef PROBES
#define CAPS (FC_CAP_LOOKAHEAD | FC_CAP_RESETTABLE | FC_CAP_FOUR_STATE | FC_CAP_PROBES)
#else
#define CAPS (FC_CAP_LOOKAHEAD | FC_CAP_RESETTABLE | FC_CAP_FOUR_STATE)
#endif
#ifdef INCOMPLETE
#define ADVANCE NULL
#else
#define ADVANCE advance
#endif
#ifndef ENTRY
#define ENTRY sumac_cosim_entry
#endif

FC_EXPORT const fc_engine_vtbl *ENTRY(uint32_t host_abi);
const fc_engine_vtbl *ENTRY(uint32_t host_abi) {
    static const fc_engine_vtbl table = {
        VERSION, sizeof table, CAPS, 0,          create, destroy, ports, precision,
        start,   ADVANCE,      exchange, last_error, finish, watch,   save,  restore,
    };
    (void)advance;
    return host_abi == FC_ABI_VERSION ? &table : NULL;
}
