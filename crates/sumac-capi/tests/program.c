/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* A client of the C interface, compiled and run by the tests. Exits 0 if all
 * is well and prints what was not. */
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "sumac.h"

static int failures;

#define CHECK(x)                                                        \
    do {                                                                \
        if (!(x)) {                                                     \
            fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #x);     \
            failures++;                                                 \
        }                                                               \
    } while (0)

#define OK(h, call, message)                                            \
    do {                                                                \
        int status_ = (call);                                           \
        if (status_ != SUMAC_OK) {                                      \
            fprintf(stderr, "%s:%d: %s: status %d: %s\n", __FILE__,     \
                    __LINE__, #call, status_, message(h));              \
            exit(1);                                                    \
        }                                                               \
    } while (0)

#define COK(call) OK(c, call, sumac_circuit_error)
#define ROK(call) OK(r, call, sumac_result_error)
#define SOK(call) OK(s, call, sumac_sim_error)

/* in - r1 - out, out - c1 - ground, fed by a step. */
static sumac_circuit *low_pass(void) {
    sumac_circuit *c = NULL;
    uint32_t in, out, v1, r1, c1, nodes[2];
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_set_title(c, "low pass"));
    COK(sumac_circuit_node(c, "in", &in));
    COK(sumac_circuit_node(c, "out", &out));
    nodes[0] = in;
    nodes[1] = 0;
    COK(sumac_circuit_add_device(c, "v1", SUMAC_VSOURCE, nodes, 2, &v1));
    COK(sumac_circuit_source_pulse(c, v1, 0.0, 1.0, 0.0, 1e-12, 1e-12, 1.0, 2.0, 0.0));
    COK(sumac_circuit_source_ac(c, v1, 1.0, 0.0));
    nodes[1] = out;
    COK(sumac_circuit_add_device(c, "r1", SUMAC_RESISTOR, nodes, 2, &r1));
    COK(sumac_circuit_device_param(c, r1, "r", 1e3));
    nodes[0] = out;
    nodes[1] = 0;
    COK(sumac_circuit_add_device(c, "c1", SUMAC_CAPACITOR, nodes, 2, &c1));
    COK(sumac_circuit_device_param(c, c1, "c", 1e-9));
    COK(sumac_circuit_set_option(c, "reltol", 1e-5));
    return c;
}

static void run(const char *raw_path) {
    sumac_circuit *c = low_pass();
    sumac_result *r = NULL;
    size_t plots, signals, points, k, time_k, out_k;
    int is_complex;
    const char *name, *unit, *error, *json;
    const double *time, *out;

    COK(sumac_circuit_add_ac(c, SUMAC_SWEEP_DECADE, 2, 1e3, 1e6));
    COK(sumac_circuit_add_tran(c, 5e-8, 5e-6, 0.0, 2e-8, 0));
    COK(sumac_circuit_run(c, raw_path, SUMAC_RAW_BINARY, &r));
    ROK(sumac_result_plot_count(r, &plots));
    CHECK(plots == 2);

    ROK(sumac_result_plot_name(r, 0, &name));
    CHECK(strcmp(name, "AC Analysis") == 0);
    ROK(sumac_result_plot_analysis(r, 1, &k));
    CHECK(k == 1);
    CHECK(sumac_result_plot_analysis(r, 2, &k) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_result_plot_analysis(r, 1, NULL) == SUMAC_ERR_ARGUMENT);
    ROK(sumac_result_plot_shape(r, 0, &signals, &points, &is_complex));
    CHECK(is_complex && points == 7 && signals == 4);
    ROK(sumac_result_find(r, 0, "v(out)", &out_k));
    ROK(sumac_result_data(r, 0, 0, &time));
    ROK(sumac_result_data(r, 0, out_k, &out));
    for (k = 0; k < points; k++) {
        double wrc = 2.0 * 3.14159265358979323846 * time[2 * k] * 1e-6;
        CHECK(fabs(out[2 * k] - 1.0 / (1.0 + wrc * wrc)) < 1e-12);
        CHECK(fabs(out[2 * k + 1] + wrc / (1.0 + wrc * wrc)) < 1e-12);
    }

    ROK(sumac_result_plot_shape(r, 1, &signals, &points, &is_complex));
    CHECK(!is_complex && points > 100);
    ROK(sumac_result_find(r, 1, "time", &time_k));
    ROK(sumac_result_find(r, 1, "out", &out_k));
    ROK(sumac_result_signal(r, 1, out_k, &name, &unit));
    CHECK(strcmp(name, "v(out)") == 0 && strcmp(unit, "V") == 0);
    ROK(sumac_result_data(r, 1, time_k, &time));
    ROK(sumac_result_data(r, 1, out_k, &out));
    CHECK(time[points - 1] == 5e-6);
    CHECK(fabs(out[points - 1] - (1.0 - exp(-5.0))) < 2e-4);
    ROK(sumac_result_plot_error(r, 1, &error));
    CHECK(error[0] == '\0');
    ROK(sumac_result_stats_json(r, &json));
    CHECK(strstr(json, "\"unknowns\":3") != NULL);

    CHECK(sumac_result_data(r, 1, 99, &out) == SUMAC_ERR_ARGUMENT);
    CHECK(strstr(sumac_result_error(r), "99") != NULL);
    CHECK(sumac_result_plot_name(r, 7, &name) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_result_data(r, 1, 0, NULL) == SUMAC_ERR_ARGUMENT);

    /* The result does not depend on the circuit. */
    sumac_circuit_free(c);
    CHECK(out[points - 1] > 0.99);
    sumac_result_free(r);
}

static void step(void) {
    sumac_circuit *c = low_pass();
    sumac_sim *s = NULL;
    size_t out, count;
    double t = 0.0, now, v, mid;
    const double *values;
    uint64_t accepted, rejected, diverged, evaluations;

    COK(sumac_sim_create(c, &s));
    sumac_circuit_free(c);
    SOK(sumac_sim_signal_index(s, "out", &out));
    CHECK(sumac_sim_time(s, &t) == SUMAC_ERR_STATE);
    CHECK(sumac_sim_commit(s, 0) == SUMAC_ERR_STATE);
    SOK(sumac_sim_control(s, "v1", 0.0));
    SOK(sumac_sim_start(s, 1e-8, 20e-6, 2e-8, 0));
    SOK(sumac_sim_set_source(s, "v1", 1.0, 1e-9));
    SOK(sumac_sim_propose(s, 1e-6, &t));
    CHECK(t > 0.0 && t <= 1e-6);
    SOK(sumac_sim_time(s, &now));
    CHECK(now == 0.0);
    SOK(sumac_sim_interpolate(s, out, 0.5 * t, &mid));
    SOK(sumac_sim_commit(s, 0));
    while (t < 2e-6) {
        SOK(sumac_sim_propose(s, 2e-6, &t));
        SOK(sumac_sim_commit(s, 0));
    }
    SOK(sumac_sim_value(s, out, &v));
    CHECK(fabs(v - (1.0 - exp(-(2e-6 - 0.5e-9) / 1e-6))) < 2e-4);
    SOK(sumac_sim_values(s, &values, &count));
    CHECK(out < count && values[out] == v);
    SOK(sumac_sim_counts(s, &accepted, &rejected, &diverged, &evaluations));
    CHECK(accepted > 0 && evaluations >= accepted && diverged == 0);
    CHECK(sumac_sim_set_source(s, "r1", 1.0, 1e-9) == SUMAC_ERR_ARGUMENT);
    CHECK(strstr(sumac_sim_error(s), "r1") != NULL);
    CHECK(sumac_sim_set_source(s, "v1", 1.0, 0.0) != SUMAC_OK);
    sumac_sim_free(s);
}

/* A netlist with sources left to the program. */
static void drive(void) {
    const char *deck = "driven\nv1 a 0 external\nx1 b cell\n.subckt cell p\nv2 p 0 1 external\n.ends\n"
                       "r1 a b 1k\n.save v(nowhere)\n.tran 0.1n 5n 0 0.2n\n.end\n";
    const char *names[2], *warning;
    const double targets[2] = {1.0, 0.0}, ramps[2] = {1e-9, 1e-9};
    double first[2], step, stop, start, max_step, t = 0.0, a, b;
    size_t count, ka, kb;
    int uic;
    sumac_circuit *c = NULL;
    sumac_sim *s = NULL;

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, deck, "driven.cir"));
    COK(sumac_sim_create(c, &s));
    sumac_circuit_free(c);
    SOK(sumac_sim_external_count(s, &count));
    CHECK(count == 2);
    SOK(sumac_sim_external(s, 0, &names[0], &first[0]));
    SOK(sumac_sim_external(s, 1, &names[1], &first[1]));
    CHECK(strcmp(names[0], "v1") == 0 && strcmp(names[1], "x1.v2") == 0);
    CHECK(first[0] == 0.0 && first[1] == 1.0);
    CHECK(sumac_sim_external(s, 2, &names[0], &first[0]) == SUMAC_ERR_ARGUMENT);
    SOK(sumac_sim_tran_count(s, &count));
    CHECK(count == 1);
    SOK(sumac_sim_tran(s, 0, &step, &stop, &start, &max_step, &uic));
    CHECK(step == 0.1e-9 && stop == 5e-9 && start == 0.0 && max_step == 0.2e-9 && uic == 0);
    CHECK(sumac_sim_tran(s, 1, &step, &stop, &start, &max_step, &uic) == SUMAC_ERR_ARGUMENT);
    SOK(sumac_sim_warning_count(s, &count));
    CHECK(count == 1);
    SOK(sumac_sim_warning(s, 0, &warning));
    CHECK(strstr(warning, "nowhere") != NULL);

    SOK(sumac_sim_signal_index(s, "a", &ka));
    SOK(sumac_sim_signal_index(s, "b", &kb));
    SOK(sumac_sim_start(s, step, stop, max_step, uic));
    {
        /* What makes no sense is refused by name, and nothing moves. */
        const char *twice[2] = {"v1", "V1"};
        const double never[2] = {1e-9, INFINITY}, unknown[2] = {NAN, 1e-9};
        CHECK(sumac_sim_set_sources(s, 2, names, targets, never) == SUMAC_ERR_ARGUMENT);
        CHECK(strstr(sumac_sim_error(s), "x1.v2") != NULL);
        CHECK(sumac_sim_set_sources(s, 2, names, targets, unknown) == SUMAC_ERR_ARGUMENT);
        CHECK(strstr(sumac_sim_error(s), "v1") != NULL);
        CHECK(sumac_sim_set_sources(s, 2, twice, targets, ramps) == SUMAC_ERR_ARGUMENT);
        CHECK(strstr(sumac_sim_error(s), "twice") != NULL);
        CHECK(sumac_sim_set_source(s, "v1", 1.0, INFINITY) == SUMAC_ERR_ARGUMENT);
    }
    SOK(sumac_sim_set_sources(s, 2, names, targets, ramps));
    while (t < stop) {
        SOK(sumac_sim_propose(s, stop, &t));
        SOK(sumac_sim_commit(s, 0));
        SOK(sumac_sim_value(s, ka, &a));
        SOK(sumac_sim_value(s, kb, &b));
        CHECK(fabs(a + b - 1.0) < 1e-9 && fabs(a - fmin(t / 1e-9, 1.0)) < 1e-9);
    }
    sumac_sim_free(s);
}

static void mistakes(void) {
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;
    uint32_t a, v, nodes[2];
    int status;

    CHECK(sumac_api_version() == SUMAC_API_VERSION_MAJOR * 1000 + SUMAC_API_VERSION_MINOR);
    CHECK(sumac_circuit_create(NULL) == SUMAC_ERR_ARGUMENT);
    {
        /* A length of -1 converted to size_t. */
        const char *target = "v1";
        double x = 1.0;
        CHECK(sumac_circuit_create(&c) == SUMAC_OK);
        CHECK(sumac_circuit_add_dc(c, (size_t)-1, &target, &x, &x, &x) == SUMAC_ERR_ARGUMENT);
        sumac_circuit_free(c);
        c = NULL;
    }
    CHECK(sumac_circuit_add_op(NULL) == SUMAC_ERR_ARGUMENT);
    CHECK(strcmp(sumac_circuit_error(NULL), "null handle") == 0);
    sumac_circuit_free(NULL);
    sumac_result_free(NULL);
    sumac_sim_free(NULL);

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    CHECK(sumac_circuit_node(c, NULL, &a) == SUMAC_ERR_ARGUMENT);
    COK(sumac_circuit_node(c, "a", &a));
    nodes[0] = a;
    nodes[1] = 7;
    CHECK(sumac_circuit_add_device(c, "v1", SUMAC_VSOURCE, nodes, 2, &v) == SUMAC_ERR_ARGUMENT);
    nodes[1] = 0;
    CHECK(sumac_circuit_add_device(c, "v1", 99, nodes, 2, &v) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_add_device(c, "v1", SUMAC_VSOURCE, nodes, 1, &v) == SUMAC_ERR_ARGUMENT);
    COK(sumac_circuit_add_device(c, "v1", SUMAC_VSOURCE, nodes, 2, &v));
    COK(sumac_circuit_source_dc(c, v, 1.0));
    COK(sumac_circuit_add_op(c));
    /* A second source across the first has no solution: say so, by name. */
    COK(sumac_circuit_add_device(c, "v2", SUMAC_VSOURCE, nodes, 2, &v));
    COK(sumac_circuit_source_dc(c, v, 2.0));
    status = sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r);
    CHECK(status == SUMAC_ERR_SOLVE);
    CHECK(strstr(sumac_circuit_error(c), "v") != NULL);
    CHECK(r != NULL);
    sumac_result_free(r);
    CHECK(sumac_circuit_load_file(c, "x.cir") == SUMAC_ERR_STATE);
    sumac_circuit_free(c);

    /* Whatever happens while reading, the call returns and says why. */
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    status = sumac_circuit_load_file(c, "/nonexistent/deck.cir");
    CHECK(status != SUMAC_OK);
    CHECK(sumac_circuit_error(c)[0] != '\0');
    if (status == SUMAC_ERR_INTERNAL) {
        CHECK(sumac_circuit_add_op(c) == SUMAC_ERR_STATE);
    }
    sumac_circuit_free(c);
}

/* The one warning that a call that failed has left behind. */
static void noticed(sumac_circuit *c, const char *what) {
    size_t count = 0;
    const char *warning = "";
    COK(sumac_circuit_warning_count(c, &count));
    CHECK(count == 1);
    COK(sumac_circuit_warning(c, 0, &warning));
    CHECK(strstr(warning, what) != NULL);
}

/* The cause of an error is often a card that was skipped or taken for the title. */
static void explained(void) {
    const char *title = ".model dd d\nv1 a 0 1\nd1 a 0 dd\n.op\n.end\n";
    const char *open = "t\n.meas op x find v(a)\n.subckt s a\nr1 a 0 1\n.end\n";
    const char *fine = "t\nv1 a 0 1\nr1 a 0 1k\n.op\n.end\n";
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;
    sumac_sim *s = NULL;
    size_t count;

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, title, "title.cir"));
    CHECK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r) == SUMAC_ERR_NETLIST && r == NULL);
    noticed(c, "the first line is the title");
    sumac_circuit_free(c);

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, title, "title.cir"));
    CHECK(sumac_sim_create(c, &s) == SUMAC_ERR_NETLIST && s == NULL);
    noticed(c, "the first line is the title");
    sumac_circuit_free(c);

    /* What cannot be read leaves the circuit empty, and the next one starts afresh. */
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    CHECK(sumac_circuit_load_string(c, open, "open.cir") == SUMAC_ERR_NETLIST);
    noticed(c, "'.meas'");
    COK(sumac_circuit_load_string(c, fine, "fine.cir"));
    COK(sumac_circuit_warning_count(c, &count));
    CHECK(count == 0);
    COK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r));
    sumac_result_free(r);
    sumac_circuit_free(c);
}

/* A run that would take hours, stopped by a signal, a thread or its callback. */
static sumac_cancel *cancel;

static void on_signal(int number) {
    (void)number;
    sumac_cancel_request(cancel);
}

static void *send_signal(void *arg) {
    struct timespec wait = {0, 200000000};
    nanosleep(&wait, NULL);
    kill(getpid(), SIGUSR1);
    return arg;
}

static void *request(void *arg) {
    struct timespec wait = {0, 200000000};
    nanosleep(&wait, NULL);
    sumac_cancel_request(cancel);
    return arg;
}

struct seen {
    int calls, stop_after;
    double reached;
};

static void progress(void *user, size_t analysis, double reached, double end, uint64_t steps) {
    struct seen *seen = user;
    CHECK(analysis == 0 && end == 1.0 && steps > 0 && reached > seen->reached);
    seen->reached = reached;
    if (++seen->calls == seen->stop_after) {
        sumac_cancel_request(cancel);
    }
}

static void stop(void) {
    void *(*const ways[3])(void *) = {send_signal, request, NULL};
    struct sigaction action;
    int way;
    CHECK(sumac_cancel_create(NULL) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_cancel_create(&cancel) == SUMAC_OK);
    memset(&action, 0, sizeof action);
    action.sa_handler = on_signal;
    CHECK(sigaction(SIGUSR1, &action, NULL) == 0);
    for (way = 0; way < 3; way++) {
        sumac_circuit *c = low_pass();
        sumac_result *r = NULL;
        struct seen seen = {0, 0, 0.0};
        pthread_t thread;
        const char *error;
        const double *time;
        size_t signals, points;
        int is_complex, cancelled = 0;
        seen.stop_after = way == 2 ? 3 : 0;
        COK(sumac_circuit_add_tran(c, 1e-9, 1.0, 0.0, 1e-9, 0));
        COK(sumac_circuit_set_cancel(c, cancel));
        CHECK(sumac_circuit_set_progress(c, progress, &seen, -1.0) == SUMAC_ERR_ARGUMENT);
        COK(sumac_circuit_set_progress(c, progress, &seen, 0.01));
        if (ways[way]) {
            CHECK(pthread_create(&thread, NULL, ways[way], NULL) == 0);
        }
        CHECK(sumac_circuit_run(c, NULL, 0, &r) == SUMAC_ERR_CANCELLED);
        if (ways[way]) {
            CHECK(pthread_join(thread, NULL) == 0);
        }
        CHECK(strstr(sumac_circuit_error(c), "cancelled at t = ") != NULL);
        CHECK(seen.calls > 0 && r != NULL);
        ROK(sumac_result_cancelled(r, &cancelled));
        CHECK(cancelled == 1);
        ROK(sumac_result_plot_error(r, 0, &error));
        CHECK(strstr(error, "cancelled") != NULL);
        ROK(sumac_result_plot_shape(r, 0, &signals, &points, &is_complex));
        ROK(sumac_result_data(r, 0, 0, &time));
        CHECK(points > 1 && time[points - 1] >= seen.reached);
        sumac_result_free(r);
        /* It stands until it is taken back. */
        CHECK(sumac_cancel_requested(cancel) == 1);
        CHECK(sumac_circuit_run(c, NULL, 0, NULL) == SUMAC_ERR_CANCELLED);
        sumac_cancel_reset(cancel);
        CHECK(sumac_cancel_requested(cancel) == 0);
        sumac_circuit_free(c);
    }
    sumac_cancel_request(NULL);
    sumac_cancel_free(cancel);
}

/* Everything a callback may try with the circuit that is running. */
struct intruder {
    sumac_circuit *circuit;
    int calls;
};

static void *intrude(void *user) {
    struct intruder *in = user;
    sumac_circuit *c = in->circuit;
    sumac_result *r = NULL;
    sumac_sim *s = NULL;
    size_t count;
    in->calls++;
    CHECK(sumac_circuit_set_temp(c, 100.0) == SUMAC_ERR_STATE);
    CHECK(sumac_circuit_warning_count(c, &count) == SUMAC_ERR_STATE);
    CHECK(sumac_circuit_add_op(c) == SUMAC_ERR_STATE);
    CHECK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r) == SUMAC_ERR_STATE && r == NULL);
    CHECK(sumac_sim_create(c, &s) == SUMAC_ERR_STATE && s == NULL);
    CHECK(sumac_circuit_set_progress(c, NULL, NULL, 0.0) == SUMAC_ERR_STATE);
    CHECK(strstr(sumac_circuit_error(c), "running") != NULL);
    sumac_circuit_free(c);
    return NULL;
}

static void intruding(void *user, size_t analysis, double reached, double end, uint64_t steps) {
    pthread_t thread;
    (void)analysis;
    (void)reached;
    (void)end;
    (void)steps;
    intrude(user);
    /* And from another thread. */
    CHECK(pthread_create(&thread, NULL, intrude, user) == 0);
    CHECK(pthread_join(thread, NULL) == 0);
}

static void in_use(void) {
    sumac_circuit *c = low_pass();
    sumac_result *r = NULL;
    struct intruder in = {c, 0};
    size_t plots;
    COK(sumac_circuit_add_op(c));
    COK(sumac_circuit_add_tran(c, 5e-8, 1e-6, 0.0, 0.0, 0));
    COK(sumac_circuit_set_progress(c, intruding, &in, 0.0));
    COK(sumac_circuit_run(c, NULL, 0, &r));
    CHECK(in.calls > 2);
    ROK(sumac_result_plot_count(r, &plots));
    CHECK(plots == 2);
    sumac_result_free(r);
    /* Then it is as usable as before. */
    CHECK(sumac_circuit_set_option(c, "frobnicate", 1.0) == SUMAC_ERR_ARGUMENT);
    CHECK(strstr(sumac_circuit_error(c), "frobnicate") != NULL);
    COK(sumac_circuit_set_progress(c, NULL, NULL, 0.0));
    COK(sumac_circuit_run(c, NULL, 0, NULL));
    sumac_circuit_free(c);
}

/* A run without results leaves no file. An older one survives a run that is
 * refused, but not one that ran. */
static void no_results(const char *raw_path) {
    char path[4096];
    int older;
    CHECK(snprintf(path, sizeof path, "%s.none", raw_path) < (int)sizeof path);
    for (older = 0; older < 2; older++) {
        sumac_circuit *c = low_pass();
        sumac_result *r = NULL;
        sumac_cancel *flag = NULL;
        if (older) {
            FILE *f = fopen(path, "w");
            CHECK(f != NULL && fputs("older", f) >= 0 && fclose(f) == 0);
        }
        /* Refused: there is no analysis. */
        CHECK(sumac_circuit_run(c, path, SUMAC_RAW_BINARY, &r) == SUMAC_ERR_ARGUMENT && r == NULL);
        CHECK((access(path, F_OK) == 0) == older);
        /* Stopped before the first plot. */
        COK(sumac_circuit_add_op(c));
        CHECK(sumac_cancel_create(&flag) == SUMAC_OK);
        sumac_cancel_request(flag);
        COK(sumac_circuit_set_cancel(c, flag));
        CHECK(sumac_circuit_run(c, path, SUMAC_RAW_BINARY, &r) == SUMAC_ERR_CANCELLED && r != NULL);
        CHECK(access(path, F_OK) != 0);
        CHECK(sumac_result_write_raw(r, path, SUMAC_RAW_ASCII) == SUMAC_ERR_STATE);
        CHECK(access(path, F_OK) != 0);
        sumac_result_free(r);
        sumac_cancel_free(flag);
        sumac_circuit_free(c);
    }
}

/* Different handles may be used from different threads at once. */
static void *worker(void *arg) {
    int k;
    (void)arg;
    for (k = 0; k < 10; k++) {
        step();
        drive();
    }
    return NULL;
}

int main(int argc, char **argv) {
    pthread_t threads[4];
    int k;
    if (argc != 2) {
        fprintf(stderr, "usage: program raw-file\n");
        return 2;
    }
    run(argv[1]);
    step();
    mistakes();
    explained();
    stop();
    in_use();
    no_results(argv[1]);
    for (k = 0; k < 4; k++) {
        CHECK(pthread_create(&threads[k], NULL, worker, NULL) == 0);
    }
    for (k = 0; k < 4; k++) {
        CHECK(pthread_join(threads[k], NULL) == 0);
    }
    return failures != 0;
}
