/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* A module inside the Verilog simulator that takes its orders from Sumac.
 *
 * The simulator owns the main loop, so this waits for the next command inside a
 * callback and returns to let time pass (docs/spec/cosim.md, section 3.4). The
 * design is inside a module `sumac_wrap` with one variable per input and one
 * net per output, named like the ports.
 *
 * Plusargs: +sumac_fd=N, the socket to talk over, and +sumac_ports=FILE with a
 * line "dir kind width phase name" for every port.
 */
#include "sumac_cosim.h"
#include "vpi_ieee1364.h"
#include "wire.h"

#include <stdio.h>

typedef struct {
    char name[256];
    uint32_t dir, kind, width, phase, first_id;
    vpiHandle handle;
    s_vpi_vecval *bits; /* inputs: value to put; outputs: value last reported */
    double real;
    int dirty;
} port;

enum { IDLE, STARTING, RUNNING, JUMPING, SETTLING, CLOSING };

static port *ports;
static uint32_t n_ports, n_signals;
static char *watched;
static int fd = -1, mode = IDLE;
static uint64_t unit = 1; /* fs per unit of the simulator */
static uint64_t limit;    /* RUNNING: stop there; JUMPING: put the inputs there */
static vpiHandle timer;   /* the one timer, if it is pending, */
static uint64_t timer_at; /* and when it fires */
static int sync_pending;
static wire_buffer in, out;
static fc_change *changes;
static uint32_t n_changes;

static PLI_INT32 on_sync(s_cb_data *data);
static PLI_INT32 on_time(s_cb_data *data);
static void command_loop(void);

static void give_up(const char *why) {
    if (fd >= 0) {
        wire_begin(&out, W_ERROR);
        wire_put(&out, why, strlen(why));
        wire_send(fd, &out);
    }
    vpi_printf("sumac_vpi: %s\n", why);
    mode = CLOSING;
    vpi_control(vpiFinish, 1);
}

static uint64_t now(void) {
    s_vpi_time t;
    t.type = vpiSimTime;
    vpi_get_time(NULL, &t);
    return (((uint64_t)t.high << 32) | t.low) * unit;
}

static vpiHandle call_at(PLI_INT32 reason, uint64_t time_fs, PLI_INT32 (*call)(s_cb_data *)) {
    s_vpi_time t = {0};
    s_cb_data cb = {0};
    uint64_t n = time_fs / unit;
    t.type = vpiSimTime;
    t.high = (PLI_UINT32)(n >> 32);
    t.low = (PLI_UINT32)n;
    cb.reason = reason;
    cb.cb_rtn = call;
    cb.time = &t;
    return vpi_register_cb(&cb);
}

/* Have on_time called at time t, before the model does anything there. With
 * cbAfterDelay it would come after some of the model's own events and before
 * others, and a model that reads an input at that very time could still see the
 * value before.
 *
 * A timer that already points there is kept: a removed one stays in the
 * simulator's queue until its time, and a model with many output changes before a
 * distant limit would pile them up. */
static void stop_at(uint64_t t) {
    if (timer && timer_at == t) return;
    if (timer) vpi_remove_cb(timer);
    timer = call_at(cbAtStartOfSimTime, t, on_time);
    timer_at = t;
}

static void want_sync(void) {
    if (!sync_pending) {
        sync_pending = 1;
        call_at(cbReadWriteSynch, 0, on_sync);
    }
}

static uint32_t words(const port *p) { return (p->width + 31) / 32; }

/* Note the outputs that are not what was last reported. */
static void collect(int all) {
    uint32_t k, bit;
    n_changes = 0;
    for (k = 0; k < n_ports; k++) {
        port *p = &ports[k];
        s_vpi_value v;
        if (p->dir != FC_OUT || !(all || p->dirty)) continue;
        p->dirty = 0;
        v.format = p->kind == FC_REAL ? vpiRealVal : vpiVectorVal;
        vpi_get_value(p->handle, &v);
        if (p->kind == FC_REAL) {
            if (all || (watched[p->first_id] && memcmp(&v.value.real, &p->real, sizeof p->real) != 0)) {
                fc_change c = {p->first_id, 0, v.value.real};
                changes[n_changes++] = c;
                p->real = v.value.real;
            }
            continue;
        }
        for (bit = p->width; bit-- > 0;) {
            uint32_t id = p->first_id + (p->width - 1 - bit), w = bit / 32, mask = 1u << (bit % 32);
            uint32_t a = (v.value.vector[w].aval & mask) != 0, b = (v.value.vector[w].bval & mask) != 0;
            uint32_t was = ((p->bits[w].aval & mask) != 0) | ((uint32_t)((p->bits[w].bval & mask) != 0) << 1);
            uint32_t is = a | b << 1; /* 0, 1, Z, X as fc_change codes them */
            if (all || (watched[id] && is != was)) {
                fc_change c = {id, is, 0.0};
                changes[n_changes++] = c;
                p->bits[w].aval = (p->bits[w].aval & ~mask) | (a ? mask : 0);
                p->bits[w].bval = (p->bits[w].bval & ~mask) | (b ? mask : 0);
            }
        }
    }
}

static void reply(uint32_t status) {
    wire_begin(&out, W_RESULT);
    wire_u32(&out, status);
    wire_u64(&out, now());
    wire_u64(&out, FC_NEVER);
    wire_u32(&out, n_changes);
    wire_put(&out, changes, n_changes * sizeof *changes);
    n_changes = 0;
    if (wire_send(fd, &out) != 0) _exit(1);
}

static port *port_of(uint32_t id) {
    uint32_t k;
    for (k = 0; k < n_ports; k++)
        if (id >= ports[k].first_id && id - ports[k].first_id < ports[k].width) return &ports[k];
    return NULL;
}

/* Store the changes of a command; put_inputs hands them to the design. */
static int read_inputs(wire_buffer *b) {
    uint32_t n = wire_get_u32(b), k;
    for (k = 0; k < n; k++) {
        const void *from = wire_take(b, sizeof(fc_change));
        fc_change c;
        port *p;
        if (!from) return -1;
        memcpy(&c, from, sizeof c);
        p = port_of(c.id);
        if (!p || p->dir != FC_IN) return -1;
        if (p->kind == FC_REAL) {
            p->real = c.real;
        } else {
            uint32_t bit = p->width - 1 - (c.id - p->first_id), w = bit / 32, mask = 1u << (bit % 32);
            p->bits[w].aval = (p->bits[w].aval & ~mask) | ((c.logic & 1) ? mask : 0);
            p->bits[w].bval = (p->bits[w].bval & ~mask) | ((c.logic & 2) ? mask : 0);
        }
        p->dirty = 1;
    }
    return b->bad ? -1 : 0;
}

static void put_inputs(void) {
    uint32_t k;
    for (k = 0; k < n_ports; k++) {
        port *p = &ports[k];
        s_vpi_value v;
        if (p->dir != FC_IN || !p->dirty) continue;
        p->dirty = 0;
        if (p->kind == FC_REAL) {
            v.format = vpiRealVal;
            v.value.real = p->real;
        } else {
            v.format = vpiVectorVal;
            v.value.vector = p->bits;
        }
        vpi_put_value(p->handle, &v, NULL, vpiNoDelay);
    }
}

static int read_all(void *to, size_t n) {
    size_t done = 0;
    while (done < n) {
        ssize_t got = recv(fd, (char *)to + done, n - done, 0);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) return -1;
        done += (size_t)got;
    }
    return 0;
}

static int receive(uint16_t *type) {
    unsigned char header[WIRE_HEADER];
    uint32_t magic, length;
    uint16_t version;
    if (read_all(header, sizeof header) != 0) return -1;
    memcpy(&magic, header, 4);
    memcpy(&version, header + 4, 2);
    memcpy(type, header + 6, 2);
    memcpy(&length, header + 8, 4);
    if (magic != WIRE_MAGIC || version != WIRE_VERSION || length > WIRE_MAX) return -1;
    if (length > in.room) {
        unsigned char *data = realloc(in.data, length);
        if (!data) return -1;
        in.data = data;
        in.room = length;
    }
    in.size = length;
    in.at = 0;
    in.bad = 0;
    return read_all(in.data, length);
}

/* Take commands until one needs the simulator to run. */
static void command_loop(void) {
    mode = IDLE;
    for (;;) {
        uint16_t type;
        uint64_t t;
        /* The other end has gone, or talks nonsense: nothing more to do, and the
         * model's final blocks are not wanted. */
        if (receive(&type) != 0) _exit(1);
        switch (type) {
        case W_WATCH: {
            uint32_t n = wire_get_u32(&in), k;
            memset(watched, 0, n_signals);
            for (k = 0; k < n; k++) {
                uint32_t id = wire_get_u32(&in);
                if (id < n_signals) watched[id] = 1;
            }
            break;
        }
        case W_START:
            if (read_inputs(&in) != 0) {
                give_up("a command could not be read");
                return;
            }
            put_inputs();
            mode = STARTING;
            want_sync();
            return;
        case W_ADVANCE:
            limit = wire_get_u64(&in);
            if (limit <= now()) {
                reply(FC_OK);
                break;
            }
            mode = RUNNING;
            stop_at(limit);
            return;
        case W_EXCHANGE:
            t = wire_get_u64(&in);
            if (read_inputs(&in) != 0 || t < now()) {
                give_up("inputs for a time that has passed, or a command that could not be read");
                return;
            }
            if (t > now()) {
                mode = JUMPING;
                limit = t;
                stop_at(t);
                return;
            }
            put_inputs();
            mode = SETTLING;
            want_sync();
            return;
        case W_FINISH:
            n_changes = 0;
            reply(FC_OK);
            mode = CLOSING;
            vpi_control(vpiFinish, 0); /* final blocks run now */
            return;
        default:
            give_up("an unknown command");
            return;
        }
    }
}

static PLI_INT32 on_sync(s_cb_data *data) {
    (void)data;
    sync_pending = 0;
    if (mode == CLOSING || mode == IDLE) return 0;
    if (mode == JUMPING) return 0;
    collect(mode == STARTING);
    /* A pulse that took itself back is no change: keep running. */
    if (mode == RUNNING && n_changes == 0 && now() < limit) return 0;
    reply(FC_OK);
    command_loop();
    return 0;
}

static PLI_INT32 on_time(s_cb_data *data) {
    (void)data;
    timer = NULL;
    if (mode == JUMPING) {
        uint32_t k;
        /* The kernel promises that nothing happens before this time. */
        for (k = 0; k < n_ports; k++)
            if (ports[k].dir == FC_OUT && ports[k].dirty) {
                give_up("an output changed before the time of the inputs");
                return 0;
            }
        put_inputs();
        mode = SETTLING;
        want_sync();
    } else if (mode == RUNNING) {
        n_changes = 0;
        reply(FC_OK);
        command_loop();
    }
    return 0;
}

static PLI_INT32 on_change(s_cb_data *data) {
    port *p = (port *)(void *)data->user_data;
    p->dirty = 1;
    if (mode == RUNNING) want_sync();
    return 0;
}

static const char *plusarg(const char *name) {
    s_vpi_vlog_info info;
    int k;
    size_t n = strlen(name);
    if (!vpi_get_vlog_info(&info)) return NULL;
    for (k = 0; k < info.argc; k++)
        if (strncmp(info.argv[k], name, n) == 0) return info.argv[k] + n;
    return NULL;
}

static int read_ports(const char *path) {
    FILE *f = fopen(path, "r");
    port p;
    if (!f) return -1;
    memset(&p, 0, sizeof p);
    while (fscanf(f, "%u %u %u %u %255s", &p.dir, &p.kind, &p.width, &p.phase, p.name) == 5) {
        port *grown = realloc(ports, (n_ports + 1) * sizeof *ports);
        if (!grown || p.width == 0 || p.width > (1u << 20)) break;
        ports = grown;
        p.first_id = n_signals;
        n_signals += p.width;
        ports[n_ports++] = p;
    }
    if (!feof(f)) {
        fclose(f);
        return -1;
    }
    fclose(f);
    return 0;
}

static PLI_INT32 on_start(s_cb_data *data) {
    const char *socket_number = plusarg("+sumac_fd="), *table = plusarg("+sumac_ports=");
    PLI_INT32 precision;
    uint32_t k;
    int e;
    (void)data;
    if (!socket_number || !table) {
        vpi_printf("sumac_vpi: it needs +sumac_fd= and +sumac_ports=\n");
        vpi_control(vpiFinish, 1);
        return 0;
    }
    fd = atoi(socket_number);
    precision = vpi_get(vpiTimePrecision, NULL);
    if (precision < -15 || precision > 0) {
        give_up("the design counts time more finely than 1 fs, or more coarsely than 1 s");
        return 0;
    }
    for (e = -15; e < precision; e++) unit *= 10;
    if (read_ports(table) != 0) {
        give_up("the list of ports cannot be read");
        return 0;
    }
    watched = malloc(n_signals + 1);
    changes = malloc((n_signals + 1) * sizeof *changes);
    if (!watched || !changes) {
        give_up("out of memory");
        return 0;
    }
    memset(watched, 1, n_signals);

    for (k = 0; k < n_ports; k++) {
        port *p = &ports[k];
        char full[300];
        snprintf(full, sizeof full, "sumac_wrap.%s", p->name);
        p->handle = vpi_handle_by_name(full, NULL);
        p->bits = calloc(words(p), sizeof *p->bits);
        if (!p->handle || !p->bits || (p->kind == FC_LOGIC && vpi_get(vpiSize, p->handle) != (PLI_INT32)p->width)) {
            give_up("the design does not have the ports of the list");
            return 0;
        }
        if (p->dir == FC_OUT) {
            static s_vpi_time t = {vpiSuppressTime, 0, 0, 0};
            static s_vpi_value v = {vpiSuppressVal, {0}};
            s_cb_data cb = {0};
            cb.reason = cbValueChange;
            cb.cb_rtn = on_change;
            cb.obj = p->handle;
            cb.time = &t;
            cb.value = &v;
            cb.user_data = (PLI_BYTE8 *)(void *)p;
            vpi_register_cb(&cb);
        }
    }

    wire_begin(&out, W_HELLO);
    wire_u32(&out, FC_ABI_VERSION);
    wire_u32(&out, FC_CAP_RESETTABLE | FC_CAP_FOUR_STATE);
    wire_u64(&out, unit);
    wire_u32(&out, n_ports);
    for (k = 0; k < n_ports; k++) {
        const port *p = &ports[k];
        wire_u32(&out, p->dir);
        wire_u32(&out, p->kind);
        wire_u32(&out, p->width);
        wire_u32(&out, p->phase);
        wire_u32(&out, (uint32_t)strlen(p->name));
        wire_put(&out, p->name, strlen(p->name));
    }
    if (wire_send(fd, &out) != 0) _exit(1);
    command_loop();
    return 0;
}

/* $finish, $stop or $fatal in the design. Which of them is told apart by the
 * exit status of the simulator. */
static PLI_INT32 on_end(s_cb_data *data) {
    (void)data;
    if (fd >= 0 && mode != CLOSING) {
        collect(mode == STARTING);
        reply(FC_FINISHED);
        mode = CLOSING;
    }
    return 0;
}

static void install(void) {
    s_cb_data cb = {0};
    cb.reason = cbStartOfSimulation;
    cb.cb_rtn = on_start;
    vpi_register_cb(&cb);
    cb.reason = cbEndOfSimulation;
    cb.cb_rtn = on_end;
    vpi_register_cb(&cb);
}

/* The name the simulator looks for. */
void (*vlog_startup_routines[])(void) = {install, 0};
