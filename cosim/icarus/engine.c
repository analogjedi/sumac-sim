/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* The C interface of Sumac on top of a Verilog simulator in another process.
 *
 * Every engine is a `vvp` of its own with the module sumac_vpi loaded, and the
 * two talk over a socket (docs/spec/cosim.md, sections 3 and 5). The simulator
 * cannot say when it will next do something, so the engine has no lookahead.
 *
 * SUMAC_VVP (the simulator) and SUMAC_DIR (with dut.vvp, sumac_vpi.vpi and
 * ports.txt) are given at compile time. Arguments of an engine:
 *   +anything    passed to the simulator as a plusarg
 *   timeout=S    seconds to wait for an answer, or for the end (default 60)
 */
#ifdef __linux__
#define _GNU_SOURCE /* for posix_spawn_file_actions_addclosefrom_np */
#endif

#include "sumac_cosim.h"
#include "wire.h"

#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <sys/wait.h>
#include <time.h>

extern char **environ;

#define CHILD_FD 3

#ifdef SOCK_CLOEXEC
#define CLOSE_ON_EXEC SOCK_CLOEXEC
#else
#define CLOSE_ON_EXEC 0
#endif

typedef struct {
    int fd;
    pid_t child; /* 0 once it has been waited for */
    int timeout_ms;
    wire_buffer in, out;
    fc_port *ports;
    uint32_t n_ports, n_signals;
    uint64_t unit;
    fc_change *changes;
    int finished;
    char error[400];
} engine;

static int fail(engine *e, int code, const char *why) {
    snprintf(e->error, sizeof e->error, "%s", why);
    return code;
}

static int too_slow(engine *e, const char *what) {
    snprintf(e->error, sizeof e->error, "the simulator did not %s within %g s (timeout=); a loop without delay in the model?",
             what, e->timeout_ms / 1000.0);
    return FC_EMODEL;
}

static double seconds(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + 1e-9 * (double)t.tv_nsec;
}

/* Wait for the simulator to exit; returns its status, or -1 if it had to be
 * killed. */
static int reap(engine *e, int force) {
    int status = 0;
    /* By the clock: how long a sleep of 1 ms really takes is up to the system. */
    double end = seconds() + e->timeout_ms / 1000.0;
    if (e->child <= 0) return -1;
    while (!force) {
        if (waitpid(e->child, &status, WNOHANG) == e->child) {
            e->child = 0;
            return status;
        }
        if (seconds() >= end) break;
        usleep(1000);
    }
    kill(e->child, SIGKILL);
    while (waitpid(e->child, &status, 0) < 0 && errno == EINTR) {}
    e->child = 0;
    return force ? status : -1;
}

/* The connection broke: say how the simulator ended. */
static int lost(engine *e) {
    int status = reap(e, 0);
    if (status >= 0 && WIFEXITED(status))
        snprintf(e->error, sizeof e->error, "the simulator exited with status %d", WEXITSTATUS(status));
    else if (status >= 0 && WIFSIGNALED(status))
        snprintf(e->error, sizeof e->error, "the simulator was ended by signal %d", WTERMSIG(status));
    else
        snprintf(e->error, sizeof e->error, "the connection to the simulator broke");
    return FC_EMODEL;
}

static int read_all(engine *e, void *to, size_t n) {
    size_t done = 0;
    while (done < n) {
        struct pollfd p = {e->fd, POLLIN, 0};
        int ready = poll(&p, 1, e->timeout_ms);
        ssize_t got;
        if (ready < 0 && errno == EINTR) continue;
        if (ready == 0) {
            reap(e, 1);
            return too_slow(e, "answer");
        }
        got = recv(e->fd, (char *)to + done, n - done, 0);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) return lost(e);
        done += (size_t)got;
    }
    return FC_OK;
}

static int receive(engine *e, uint16_t expected) {
    unsigned char header[WIRE_HEADER];
    uint32_t magic, length;
    uint16_t version, type;
    int status = read_all(e, header, sizeof header);
    if (status != FC_OK) return status;
    memcpy(&magic, header, 4);
    memcpy(&version, header + 4, 2);
    memcpy(&type, header + 6, 2);
    memcpy(&length, header + 8, 4);
    if (magic != WIRE_MAGIC || version != WIRE_VERSION || length > WIRE_MAX)
        return fail(e, FC_EMODEL, "the simulator sent something that is not a message");
    if (length > e->in.room) {
        unsigned char *data = realloc(e->in.data, length);
        if (!data) return fail(e, FC_EMODEL, "out of memory");
        e->in.data = data;
        e->in.room = length;
    }
    e->in.size = length;
    e->in.at = 0;
    e->in.bad = 0;
    status = read_all(e, e->in.data, length);
    if (status != FC_OK) return status;
    if (type == W_ERROR) {
        snprintf(e->error, sizeof e->error, "in the simulator: %.*s", (int)length, (const char *)e->in.data);
        return FC_EMODEL;
    }
    if (type != expected) return fail(e, FC_EMODEL, "the simulator sent an unexpected message");
    return FC_OK;
}

/* Send the command in e->out and take the result. */
static int command(engine *e, fc_result *r) {
    uint32_t status, n;
    const void *from;
    int code;
    if (e->child <= 0 || e->finished) return fail(e, FC_EUSAGE, "the simulator has ended");
    if (wire_send(e->fd, &e->out) != 0) return lost(e);
    code = receive(e, W_RESULT);
    if (code != FC_OK) return code;
    status = wire_get_u32(&e->in);
    r->tick = wire_get_u64(&e->in);
    r->next_event = wire_get_u64(&e->in);
    n = wire_get_u32(&e->in);
    if (n > e->n_signals) return fail(e, FC_EMODEL, "the simulator reported more changes than there are signals");
    from = wire_take(&e->in, n * sizeof(fc_change));
    if (e->in.bad) return fail(e, FC_EMODEL, "a result was cut short");
    if (n) memcpy(e->changes, from, n * sizeof(fc_change));
    r->n_changes = n;
    r->changes = e->changes;
    if (status == FC_FINISHED) {
        /* $finish ends with status 0; $stop and $fatal do not. */
        int exit_status = reap(e, 0);
        e->finished = 1;
        if (exit_status < 0) return too_slow(e, "end");
        if (!WIFEXITED(exit_status) || WEXITSTATUS(exit_status) != 0)
            return fail(e, FC_EMODEL, "the model called $stop or $fatal");
    }
    return (int)status;
}

static void destroy(void *p) {
    engine *e = p;
    uint32_t k;
    /* No final blocks here: they are for finish. */
    reap(e, 1);
    if (e->fd >= 0) close(e->fd);
    for (k = 0; k < e->n_ports; k++) free((char *)e->ports[k].name);
    free(e->ports);
    free(e->changes);
    free(e->in.data);
    free(e->out.data);
    free(e);
}

static int hello(engine *e) {
    uint32_t abi, k, n;
    int code = receive(e, W_HELLO);
    if (code != FC_OK) return code;
    abi = wire_get_u32(&e->in);
    (void)wire_get_u32(&e->in); /* capabilities are fixed by this library */
    e->unit = wire_get_u64(&e->in);
    n = wire_get_u32(&e->in);
    if (abi != FC_ABI_VERSION || n > (1u << 20)) return fail(e, FC_EMODEL, "the simulator speaks another version");
    e->ports = calloc(n ? n : 1, sizeof *e->ports);
    if (!e->ports) return fail(e, FC_EMODEL, "out of memory");
    for (k = 0; k < n; k++) {
        fc_port *port = &e->ports[k];
        uint32_t length;
        const void *name;
        char *copy;
        port->dir = wire_get_u32(&e->in);
        port->kind = wire_get_u32(&e->in);
        port->width = wire_get_u32(&e->in);
        port->phase = wire_get_u32(&e->in);
        length = wire_get_u32(&e->in);
        name = wire_take(&e->in, length);
        copy = name ? calloc(length + 1, 1) : NULL;
        if (!copy) return fail(e, FC_EMODEL, "the list of ports is damaged");
        memcpy(copy, name, length);
        port->name = copy;
        e->n_ports = k + 1;
        e->n_signals += port->width;
    }
    e->changes = calloc(e->n_signals + 1, sizeof *e->changes);
    return e->changes ? FC_OK : fail(e, FC_EMODEL, "out of memory");
}

static int spawn(engine *e, const fc_config *config) {
    int pair[2], child, k, status;
    uint32_t a, n = 0;
    char **argv, fd_arg[32], ports_arg[1200], design[1200], seed[48];
    posix_spawn_file_actions_t actions;
    posix_spawnattr_t attributes;

    if (socketpair(AF_UNIX, SOCK_STREAM | CLOSE_ON_EXEC, 0, pair) != 0) return fail(e, FC_EMODEL, "no socket");
    /* Neither end may leak into the simulator of another engine, or the end of
     * one would go unnoticed. The high number keeps clear of CHILD_FD. */
    child = fcntl(pair[1], F_DUPFD_CLOEXEC, 16);
    close(pair[1]);
    fcntl(pair[0], F_SETFD, FD_CLOEXEC);
    e->fd = pair[0];
    if (child < 0) return fail(e, FC_EMODEL, "no file descriptor");
#ifdef SO_NOSIGPIPE
    {
        int on = 1;
        setsockopt(e->fd, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
    }
#endif
    snprintf(fd_arg, sizeof fd_arg, "+sumac_fd=%d", CHILD_FD);
    snprintf(ports_arg, sizeof ports_arg, "+sumac_ports=%s/ports.txt", SUMAC_DIR);
    snprintf(design, sizeof design, "%s/dut.vvp", SUMAC_DIR);
    snprintf(seed, sizeof seed, "+sumac_seed=%llu", (unsigned long long)config->seed);
    argv = calloc(config->argc + 16, sizeof *argv);
    if (!argv) {
        close(child);
        return fail(e, FC_EMODEL, "out of memory");
    }
    argv[n++] = (char *)SUMAC_VVP;
    argv[n++] = (char *)"-N"; /* never prompt; $stop is a failure */
    argv[n++] = (char *)"-M";
    argv[n++] = (char *)SUMAC_DIR;
    argv[n++] = (char *)"-m";
    argv[n++] = (char *)"sumac_vpi";
    argv[n++] = design;
    argv[n++] = fd_arg;
    argv[n++] = ports_arg;
    argv[n++] = seed;
    for (a = 0; a < config->argc; a++)
        if (config->argv[a][0] == '+') argv[n++] = (char *)config->argv[a];

    posix_spawn_file_actions_init(&actions);
    posix_spawnattr_init(&attributes);
    posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDONLY, 0);
    posix_spawn_file_actions_adddup2(&actions, child, CHILD_FD);
#ifdef POSIX_SPAWN_CLOEXEC_DEFAULT
    /* macOS cannot create a socket that is closed in new processes from the start,
     * so another thread may start one in between. There it is up to them. */
    posix_spawnattr_setflags(&attributes, POSIX_SPAWN_CLOEXEC_DEFAULT);
    posix_spawn_file_actions_addinherit_np(&actions, 1);
    posix_spawn_file_actions_addinherit_np(&actions, 2);
#elif defined(__GLIBC__)
#if __GLIBC_PREREQ(2, 34)
    /* Our own descriptors are closed in new processes, but those of the program
     * around us need not be. An older C library cannot do this. */
    posix_spawn_file_actions_addclosefrom_np(&actions, CHILD_FD + 1);
#endif
#endif
    status = posix_spawn(&e->child, SUMAC_VVP, &actions, &attributes, argv, environ);
    posix_spawnattr_destroy(&attributes);
    posix_spawn_file_actions_destroy(&actions);
    free(argv);
    k = close(child);
    (void)k;
    if (status != 0) {
        e->child = 0;
        snprintf(e->error, sizeof e->error, "cannot run %s: %s", SUMAC_VVP, strerror(status));
        return FC_EMODEL;
    }
    return hello(e);
}

static void *create(const fc_host *host, const fc_config *config) {
    engine *e = calloc(1, sizeof *e);
    uint32_t a;
    if (!e) {
        host->log(host->ctx, FC_ERROR, "out of memory");
        return NULL;
    }
    e->fd = -1;
    e->timeout_ms = 60000;
    for (a = 0; a < config->argc; a++) {
        const char *arg = config->argv[a];
        if (strncmp(arg, "timeout=", 8) == 0 && atof(arg + 8) > 0) {
            e->timeout_ms = (int)(1000 * atof(arg + 8));
        } else if (arg[0] != '+') {
            snprintf(e->error, sizeof e->error, "unknown argument '%s'", arg);
            host->log(host->ctx, FC_ERROR, e->error);
            destroy(e);
            return NULL;
        }
    }
    if (spawn(e, config) != FC_OK) {
        host->log(host->ctx, FC_ERROR, e->error);
        destroy(e);
        return NULL;
    }
    return e;
}

static int ports(void *p, const fc_port **list, uint32_t *count) {
    engine *e = p;
    *list = e->ports;
    *count = e->n_ports;
    return FC_OK;
}

static fc_tick precision(void *p) { return ((engine *)p)->unit; }

static void put_changes(engine *e, const fc_change *inputs, uint32_t count) {
    wire_u32(&e->out, count);
    wire_put(&e->out, inputs, count * sizeof *inputs);
}

static int start(void *p, const fc_change *inputs, uint32_t count, fc_result *r) {
    engine *e = p;
    wire_begin(&e->out, W_START);
    put_changes(e, inputs, count);
    return command(e, r);
}

static int advance(void *p, fc_tick limit, fc_result *r) {
    engine *e = p;
    wire_begin(&e->out, W_ADVANCE);
    wire_u64(&e->out, limit);
    return command(e, r);
}

static int exchange(void *p, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *r) {
    engine *e = p;
    wire_begin(&e->out, W_EXCHANGE);
    wire_u64(&e->out, t);
    put_changes(e, inputs, count);
    return command(e, r);
}

static const char *last_error(void *p) { return ((engine *)p)->error; }

static int finish(void *p) {
    engine *e = p;
    fc_result r = {0};
    int code, status;
    if (e->finished || e->child <= 0) return FC_OK;
    wire_begin(&e->out, W_FINISH);
    code = command(e, &r);
    if (code != FC_OK) return code;
    e->finished = 1;
    status = reap(e, 0); /* lets final blocks and waveform files complete */
    if (status < 0) return too_slow(e, "end");
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0)
        return fail(e, FC_EMODEL, "the simulator failed while finishing");
    return FC_OK;
}

static void watch(void *p, const uint32_t *ids, uint32_t count) {
    engine *e = p;
    uint32_t k;
    wire_begin(&e->out, W_WATCH);
    wire_u32(&e->out, count);
    for (k = 0; k < count; k++) wire_u32(&e->out, ids[k]);
    /* A dead peer shows with the next command. */
    if (e->child > 0) (void)wire_send(e->fd, &e->out);
}

FC_EXPORT const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi) {
    static const fc_engine_vtbl table = {
        FC_ABI_VERSION, sizeof table, FC_CAP_RESETTABLE | FC_CAP_FOUR_STATE,
        0,              create,       destroy,
        ports,          precision,    start,
        advance,        exchange,     last_error,
        finish,         watch,        NULL,
        NULL,
    };
    return host_abi == FC_ABI_VERSION ? &table : NULL;
}
