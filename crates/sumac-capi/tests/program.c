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

/* A .tran card with the stop time alone comes with a step to start with. */
static void without_a_step(void) {
    const char *deck = "stop time\nv1 a 0 1\nr1 a 0 1k\n.tran 5n\n.end\n";
    double step, stop, start, max_step;
    int uic;
    sumac_circuit *c = NULL;
    sumac_sim *s = NULL;

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, deck, "stop.cir"));
    COK(sumac_sim_create(c, &s));
    sumac_circuit_free(c);
    SOK(sumac_sim_tran(s, 0, &step, &stop, &start, &max_step, &uic));
    CHECK(step == 5e-9 / 50 && stop == 5e-9 && start == 0.0 && max_step == 0.0 && uic == 0);
    SOK(sumac_sim_start(s, step, stop, max_step, uic));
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
    const char *open = "t\n.disto dec 10 1 1g\n.subckt s a\nr1 a 0 1\n.end\n";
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
    noticed(c, "'.disto'");
    COK(sumac_circuit_load_string(c, fine, "fine.cir"));
    COK(sumac_circuit_warning_count(c, &count));
    CHECK(count == 0);
    COK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r));
    sumac_result_free(r);
    sumac_circuit_free(c);
}

/* An answer that rests on an imagined past comes with a warning, not with a note that stays behind. */
static void warned(void) {
    const char *integrator = "t\nv1 in 0 5\ncc in m 1u\nrm m 0 1meg\ng1 0 out m 0 1m\nc1 out 0 1n\n.op\n.end\n";
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, integrator, "integrator.cir"));
    COK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r));
    noticed(c, "no direct current fixes the level v(out) = 5 MV");
    sumac_result_free(r);
    sumac_circuit_free(c);
}

/* A tank of 1 nH, 1 pF and 1 kohm with a transconductance that outweighs the loss. */
static void unstable(void) {
    const char *tank = "t\nl1 a 0 1n\nc1 a 0 1p\nr1 a 0 1k\ng1 a 0 a 0 -5m\n.op\n.end\n";
    sumac_circuit *c = NULL;
    sumac_sim *s = NULL;
    const char *nodes[3];
    double frequency, rate;
    size_t modes;
    int verdict;

    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, tank, "tank.cir"));
    COK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, NULL));
    noticed(c, "the operating point is not stable: v(a) would oscillate at");
    COK(sumac_sim_create(c, &s));
    CHECK(sumac_sim_growing(s, 0, &frequency, &rate, nodes) == SUMAC_ERR_ARGUMENT);
    SOK(sumac_sim_stability(s, &verdict, &modes));
    CHECK(verdict == SUMAC_UNSTABLE && modes == 1);
    SOK(sumac_sim_growing(s, 0, &frequency, &rate, nodes));
    CHECK(fabs(rate - 2e9) < 1e3);
    CHECK(fabs(frequency - sqrt(1e21 - 4e18) / (2.0 * acos(-1.0))) < 1e3);
    CHECK(strcmp(nodes[0], "v(a)") == 0 && nodes[1] == NULL && nodes[2] == NULL);
    sumac_sim_free(s);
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

/* One value, of a node or a current, in the only row of a plot. */
static double only(sumac_result *r, size_t plot, const char *name) {
    size_t signal;
    const double *data;
    ROK(sumac_result_find(r, plot, name, &signal));
    ROK(sumac_result_data(r, plot, signal, &data));
    return data[0];
}

/* Each step of a sweep is the run with its values, to the last bit. */
static void sweep(const char *raw_path) {
    const char *deck = "divider\nv1 in 0 1\nr1 in out {rx}\nr2 out 0 rmod 1k\n.model rmod r(tc1=1m)\n.param rx=1k\n"
                       ".step param rx list 1k 3k\n.temp 27 127\n.step rmod(tc1) 1m 2m 1m\n.op\n.end\n";
    const char *names[3] = {"rx", "rmod(tc1)", "temp"}, *name;
    const double first[2] = {1e3, 3e3}, second[2] = {1e-3, 2e-3}, third[2] = {27.0, 127.0};
    char path[4096];
    sumac_circuit *c = NULL;
    sumac_outcome *o = NULL, *values = NULL;
    size_t k, i;
    double value;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, deck, "divider.cir"));
    CHECK(sumac_circuit_simulate(c, NULL, NULL) == SUMAC_ERR_ARGUMENT);
    COK(sumac_circuit_steps(c, &values));
    COK(sumac_circuit_simulate(c, NULL, &o));
    sumac_circuit_free(c);
    CHECK(sumac_outcome_step_count(o) == 8 && sumac_outcome_step_count(values) == 8);
    for (k = 0; k < 8; k++) {
        const double given[3] = {first[k % 2], second[k / 2 % 2], third[k / 4]};
        sumac_result *r = NULL;
        CHECK(sumac_outcome_value_count(o, k) == 3 && sumac_outcome_value_count(values, k) == 3);
        for (i = 0; i < 3; i++) {
            CHECK(sumac_outcome_value(o, k, i, &name, &value) == SUMAC_OK);
            CHECK(strcmp(name, names[i]) == 0 && value == given[i]);
            CHECK(sumac_outcome_value(values, k, i, &name, &value) == SUMAC_OK);
            CHECK(strcmp(name, names[i]) == 0 && value == given[i]);
        }
        CHECK(sumac_outcome_result(values, k) == NULL && sumac_outcome_plot_name(values, k, 0) == NULL);
        CHECK(strcmp(sumac_outcome_plot_name(o, k, 0), "op1") == 0 && sumac_outcome_plot_name(o, k, 1) == NULL);
        CHECK(sumac_outcome_error(o, k) == NULL);

        CHECK(sumac_circuit_create(&c) == SUMAC_OK);
        COK(sumac_circuit_load_string(c, deck, "divider.cir"));
        CHECK(sumac_circuit_run(c, NULL, 0, &r) == SUMAC_ERR_NETLIST && r == NULL);
        CHECK(strstr(sumac_circuit_error(c), "asks for one run for each value") != NULL);
        COK(sumac_circuit_set_param(c, "rx", given[0]));
        COK(sumac_circuit_alter(c, "rmod(tc1)", given[1]));
        COK(sumac_circuit_set_temp(c, given[2]));
        COK(sumac_circuit_run(c, NULL, 0, &r));
        value = only(r, 0, "v(out)");
        CHECK(only(sumac_outcome_result(o, k), 0, "v(out)") == value);
        /* It stays, for it belongs to the outcome. */
        sumac_result_free(sumac_outcome_result(o, k));
        CHECK(only(sumac_outcome_result(o, k), 0, "v(out)") == value);
        sumac_result_free(r);
        sumac_circuit_free(c);
    }
    /* r2 = 1k (1 + 2m * 100) against 3k. */
    value = only(sumac_outcome_result(o, 7), 0, "v(out)");
    CHECK(value > 1200.0 / 4200.0 - 1e-9 && value < 1200.0 / 4200.0 + 1e-9);

    /* What does not exist, and what cannot be written. */
    CHECK(sumac_outcome_value_count(o, 8) == 0 && sumac_outcome_result(o, 8) == NULL);
    CHECK(sumac_outcome_error(o, 8) == NULL && sumac_outcome_step_count(NULL) == 0);
    CHECK(sumac_outcome_value(o, 0, 3, &name, &value) == SUMAC_ERR_ARGUMENT);
    CHECK(strcmp(sumac_outcome_message(o), "there is no value number 3") == 0);
    CHECK(sumac_outcome_value(NULL, 0, 0, &name, &value) == SUMAC_ERR_ARGUMENT);
    CHECK(snprintf(path, sizeof path, "%s.steps", raw_path) < (int)sizeof path);
    CHECK(sumac_outcome_write_raw(values, path, SUMAC_RAW_BINARY) == SUMAC_ERR_STATE);
    CHECK(access(path, F_OK) != 0);
    CHECK(sumac_outcome_write_raw(o, path, SUMAC_RAW_BINARY) == SUMAC_OK);
    sumac_outcome_free(values);
    sumac_outcome_free(o);
    sumac_outcome_free(NULL);
}

/* A step that fails, or a request to stop, leaves what the other steps gave. */
static void sweep_with_failures(void) {
    const char *deck = "t\nv1 a 0 1\nr1 a b {1k/n}\nr2 b 0 1k\n.op\n.step param n 0 2 1\n.end\n";
    sumac_circuit *c = NULL;
    sumac_outcome *o = NULL;
    sumac_cancel *flag = NULL;
    size_t k;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    CHECK(sumac_circuit_alter(c, "r1", 1.0) == SUMAC_ERR_STATE);
    COK(sumac_circuit_load_string(c, deck, "fails.cir"));
    CHECK(sumac_circuit_simulate(c, NULL, &o) == SUMAC_ERR_NETLIST && o != NULL);
    CHECK(strcmp(sumac_circuit_error(c), "step 1 of 3 (n=0): fails.cir:3: division by zero in '{1k/n}'") == 0);
    CHECK(strcmp(sumac_outcome_error(o, 0), "fails.cir:3: division by zero in '{1k/n}'") == 0);
    CHECK(sumac_outcome_result(o, 0) == NULL && sumac_outcome_error(o, 1) == NULL);
    CHECK(only(sumac_outcome_result(o, 1), 0, "v(b)") == 0.5);
    sumac_outcome_free(o);

    /* The flag of the call, or that of the circuit. */
    CHECK(sumac_cancel_create(&flag) == SUMAC_OK);
    sumac_cancel_request(flag);
    CHECK(sumac_circuit_simulate(c, flag, &o) == SUMAC_ERR_CANCELLED && o == NULL);
    COK(sumac_circuit_set_cancel(c, flag));
    CHECK(sumac_circuit_simulate(c, NULL, &o) == SUMAC_ERR_CANCELLED && o == NULL);
    sumac_cancel_reset(flag);
    sumac_cancel_free(flag);
    COK(sumac_circuit_set_param(c, "n", 2.0));
    COK(sumac_circuit_simulate(c, NULL, &o));
    CHECK(sumac_outcome_step_count(o) == 1 && sumac_outcome_value_count(o, 0) == 0);
    sumac_outcome_free(o);
    sumac_circuit_free(c);

    /* A circuit built by hand has one step. */
    c = low_pass();
    COK(sumac_circuit_add_op(c));
    COK(sumac_circuit_simulate(c, NULL, &o));
    CHECK(sumac_outcome_step_count(o) == 1);
    for (k = 0; k < 2; k++) {
        CHECK((sumac_outcome_plot_name(o, 0, k) != NULL) == (k == 0));
    }
    sumac_outcome_free(o);
    sumac_circuit_free(c);
}

/* A ramp of 2 V in 1 ms behind a divider by 2, then by 4/3: what is measured, and
 * what is printed. */
static void measured(void) {
    const char *deck = "ramp\n.param rb=1k\nv1 in 0 pwl(0 0 1m 2) ac 1\nr1 in out 1k\nr2 out 0 {rb}\n"
                       ".step param rb list 1k 3k\n.tran 0.5m 1m\n.ac lin 1 1k 1k\n"
                       ".print tran v(out) v(in)\n.print ac v(out)\n"
                       ".meas tran Late when v(out)=1.25\n.meas tran top max v(out)\n.end\n";
    const char *headings[3] = {"time", "v(out)", "v(in)"}, *units[3] = {"s", "V", "V"};
    const double expected[3][3] = {{0.0, 5e-4, 1e-3}, {0.0, 0.75, 1.5}, {0.0, 1.0, 2.0}};
    sumac_circuit *c = NULL;
    sumac_outcome *o = NULL;
    sumac_measure m;
    const double *data;
    size_t rows, columns, i, k;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, deck, "ramp.cir"));
    COK(sumac_circuit_simulate(c, NULL, &o));
    sumac_circuit_free(c);
    CHECK(sumac_outcome_measure_count(o, 0) == 2 && sumac_outcome_measure_count(o, 1) == 2);

    CHECK(sumac_outcome_measure(o, 0, 0, &m) == SUMAC_OK);
    CHECK(strcmp(m.name, "late") == 0 && strcmp(m.analysis, "tran") == 0 && strcmp(m.form, "when") == 0);
    CHECK(!m.ok && m.value != m.value && m.at != m.at && m.from != m.from && m.trig != m.trig);
    CHECK(strcmp(m.why, "v(out) never reaches 1.25 between 0 s and 1 ms") == 0);
    CHECK(sumac_outcome_measure_find(o, 1, "LATE", &m) == SUMAC_OK);
    CHECK(m.ok && m.why == NULL && m.value > 1.0 / 1200 - 1e-9 && m.value < 1.0 / 1200 + 1e-9);
    CHECK(sumac_outcome_measure(o, 1, 1, &m) == SUMAC_OK);
    CHECK(strcmp(m.form, "max") == 0 && m.value > 1.5 - 1e-9 && m.value < 1.5 + 1e-9);
    CHECK(m.at == 1e-3 && m.from == 0.0 && m.to == 1e-3 && m.trig != m.trig && m.targ != m.targ);

    CHECK(sumac_outcome_table_count(o, 1) == 2);
    CHECK(sumac_outcome_table_shape(o, 1, 0, &rows, &columns) == SUMAC_OK && rows == 3 && columns == 3);
    CHECK(strcmp(sumac_outcome_table_analysis(o, 1, 0), "tran") == 0);
    for (k = 0; k < 3; k++) {
        CHECK(strcmp(sumac_outcome_table_column(o, 1, 0, k), headings[k]) == 0);
        CHECK(strcmp(sumac_outcome_table_unit(o, 1, 0, k), units[k]) == 0);
        CHECK(!sumac_outcome_table_complex(o, 1, 0, k));
        data = sumac_outcome_table_data(o, 1, 0, k);
        for (i = 0; i < 3; i++) {
            CHECK(data[i] > expected[k][i] - 1e-9 && data[i] < expected[k][i] + 1e-9);
        }
    }
    CHECK(sumac_outcome_table_shape(o, 1, 1, &rows, &columns) == SUMAC_OK && rows == 1 && columns == 2);
    CHECK(strcmp(sumac_outcome_table_analysis(o, 1, 1), "ac") == 0 && sumac_outcome_table_complex(o, 1, 1, 1));
    data = sumac_outcome_table_data(o, 1, 1, 1);
    CHECK(data[0] > 0.75 - 1e-9 && data[0] < 0.75 + 1e-9 && data[1] == 0.0);

    /* What does not exist. */
    CHECK(sumac_outcome_measure_count(o, 2) == 0 && sumac_outcome_table_count(NULL, 0) == 0);
    CHECK(sumac_outcome_measure(o, 1, 2, &m) == SUMAC_ERR_ARGUMENT);
    CHECK(strcmp(sumac_outcome_message(o), "there is no measurement number 2") == 0);
    CHECK(sumac_outcome_measure_find(o, 1, "early", &m) == SUMAC_ERR_ARGUMENT);
    CHECK(strcmp(sumac_outcome_message(o), "there is no measurement 'early'") == 0);
    CHECK(sumac_outcome_measure(o, 0, 0, NULL) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_outcome_table_shape(o, 1, 2, &rows, &columns) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_outcome_table_data(o, 1, 0, 3) == NULL && sumac_outcome_table_column(o, 2, 0, 0) == NULL);

    CHECK(strstr(sumac_outcome_json(o), "\"deck\": \"ramp.cir\", \"title\": \"ramp\", \"exit\": 0") != NULL);
    CHECK(strstr(sumac_outcome_text(o), "step 2 of 2: rb=3000\n") != NULL);
    CHECK(strstr(sumac_outcome_text(o), "--raw") == NULL);
    CHECK(sumac_outcome_text(o) == sumac_outcome_text(o) && sumac_outcome_json(NULL) == NULL);
    sumac_outcome_free(o);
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
    without_a_step();
    }
    return NULL;
}

/* 2 V behind two equal resistors, and what a block says of it. */
static void block(void) {
    const char *deck = "block\nv1 in 0 2\nr1 in out 1k\nr2 out 0 1k\n.control\nop\nprint out\nprint nosuch\n"
                       "echo done\nquit 3\n.endc\n";
    const char *lines[3] = {"out = 1.000000e+00", "block.cir:8: there is no signal, parameter or constant 'nosuch'",
                            "done"};
    sumac_circuit *c = NULL;
    sumac_outcome *o = NULL;
    int error, code = -1;
    size_t k;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, deck, "block.cir"));
    CHECK(sumac_circuit_simulate(c, NULL, &o) == SUMAC_ERR_NETLIST && o != NULL);
    CHECK(sumac_outcome_output_count(o, 0) == 3 && sumac_outcome_output_count(o, 1) == 0);
    for (k = 0; k < 3; k++) {
        CHECK(strcmp(sumac_outcome_output(o, 0, k, &error), lines[k]) == 0 && error == (k == 1));
    }
    CHECK(sumac_outcome_output(o, 0, 2, NULL) == sumac_outcome_output(o, 0, 2, &error));
    CHECK(sumac_outcome_output(o, 0, 3, &error) == NULL && sumac_outcome_output(NULL, 0, 0, &error) == NULL);
    CHECK(sumac_outcome_quit(o, 0, &code) == SUMAC_OK && code == 3);
    CHECK(sumac_outcome_quit(o, 1, &code) == SUMAC_ERR_ARGUMENT);
    CHECK(only(sumac_outcome_result(o, 0), 0, "v(out)") == 1.0);
    CHECK(strcmp(sumac_outcome_text(o), "block\nout = 1.000000e+00\ndone\n") == 0);
    sumac_outcome_free(o);
    sumac_circuit_free(c);
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_load_string(c, "none\nv1 a 0 1\nr1 a 0 1\n.op\n", "none.cir"));
    COK(sumac_circuit_simulate(c, NULL, &o));
    CHECK(sumac_outcome_quit(o, 0, &code) == SUMAC_ERR_STATE && sumac_outcome_output_count(o, 0) == 0);
    sumac_outcome_free(o);
    sumac_circuit_free(c);
}

/* What the two calls for one transient analysis give is what sumac_circuit_run gives. */
struct scan {
    sumac_circuit *c;
    /* time, i(v1), v(out) of the run that kept everything */
    const double *want[3];
    const uint8_t *marks;
    size_t rows, next, calls, full, short_calls, stop_after;
    sumac_cancel *cancel;
};

static int chunk(void *user, size_t rows, size_t columns, const double *values, const uint8_t *marks) {
    struct scan *a = user;
    size_t k, j, ignored;
    CHECK(sumac_circuit_warning_count(a->c, &ignored) == SUMAC_ERR_STATE);
    sumac_circuit_free(a->c); /* does nothing: it is in use */
    CHECK(columns == 3 && rows > 0 && rows <= a->full && a->next + rows <= a->rows);
    if (columns != 3 || a->next + rows > a->rows) return 1;
    CHECK(a->short_calls == 0); /* only the last block may be shorter */
    a->short_calls += rows < a->full;
    a->calls++;
    for (k = 0; k < rows; k++, a->next++) {
        for (j = 0; j < 3; j++) CHECK(memcmp(&values[3 * k + j], &a->want[j][a->next], sizeof(double)) == 0);
        CHECK(marks[k] == a->marks[a->next]);
    }
    if (a->cancel) sumac_cancel_request(a->cancel);
    return a->calls == a->stop_after;
}

/* So many rows in blocks of at most so many bytes, compared with those of the whole run. */
static int stream(struct scan *a, size_t max_rows, size_t bytes, size_t stop_after) {
    static const char *const names[] = {"i(v1)", "OUT"};
    a->next = a->calls = a->short_calls = 0;
    a->full = bytes / 25 < 65536 ? bytes / 25 : 65536;
    if (max_rows && max_rows < a->full) a->full = max_rows;
    a->stop_after = stop_after;
    return sumac_circuit_tran_stream(a->c, max_rows, bytes, 2, names, chunk, a);
}

static int count_rows(void *user, size_t rows, size_t columns, const double *values, const uint8_t *marks) {
    (void)values, (void)marks;
    *(size_t *)user += rows * (columns == 1);
    return 0;
}

/* The plot of a run with a limit: its rows are the first `rows` of the whole run. */
static void begins_as(sumac_result *part, sumac_result *whole, size_t rows, const char *why) {
    sumac_result *r = part;
    size_t signals, n, k;
    int is_complex;
    const char *error;
    const double *x, *y;
    CHECK(part != NULL);
    if (part == NULL) return;
    ROK(sumac_result_plot_shape(part, 0, &signals, &n, &is_complex));
    CHECK(n == rows);
    ROK(sumac_result_plot_error(part, 0, &error));
    CHECK(why ? strstr(error, why) != NULL : !*error);
    for (k = 0; k < signals && n == rows; k++) {
        ROK(sumac_result_data(part, 0, k, &x));
        ROK(sumac_result_data(whole, 0, k, &y));
        CHECK(memcmp(x, y, n * sizeof(double)) == 0);
    }
    sumac_result_free(part);
}

static void little_memory(void) {
    static const char *const twice[] = {"out", "v(out)"}, *const time[] = {"time"}, *const missing[] = {"v(bogus)"};
    sumac_circuit *c = low_pass();
    sumac_result *r = NULL, *part = NULL;
    struct scan a = {.c = c};
    size_t signals, k, bytes, rows = 0;
    int is_complex;
    sumac_cancel *cancel = NULL;

    CHECK(sumac_circuit_tran_bounded(c, 9, 0, &part) == SUMAC_ERR_ARGUMENT && !part);
    CHECK(strstr(sumac_circuit_error(c), "asks for: none") != NULL);
    /* The first microsecond is not recorded. */
    COK(sumac_circuit_add_tran(c, 1e-8, 1e-5, 1e-6, 0, 0));
    COK(sumac_circuit_run(c, NULL, 0, &r));
    ROK(sumac_result_plot_shape(r, 0, &signals, &a.rows, &is_complex));
    CHECK(!is_complex && a.rows > 600);
    ROK(sumac_result_data(r, 0, 0, &a.want[0]));
    ROK(sumac_result_marks(r, 0, &a.marks));
    CHECK(a.marks[a.rows - 1] == SUMAC_ROW_POINT);
    CHECK(sumac_result_marks(r, 1, &a.marks) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_result_marks(r, 0, NULL) == SUMAC_ERR_ARGUMENT);
    ROK(sumac_result_find(r, 0, "i(v1)", &k));
    ROK(sumac_result_data(r, 0, k, &a.want[1]));
    ROK(sumac_result_find(r, 0, "out", &k));
    ROK(sumac_result_data(r, 0, k, &a.want[2]));

    /* A limit that is just enough, and one that is just not. */
    bytes = (8 * signals + 1) * a.rows;
    COK(sumac_circuit_tran_bounded(c, a.rows, bytes, &part));
    begins_as(part, r, a.rows, NULL);
    CHECK(sumac_circuit_tran_bounded(c, a.rows - 1, 0, &part) == SUMAC_ERR_SOLVE);
    CHECK(strstr(sumac_circuit_error(c), "limit") != NULL);
    begins_as(part, r, a.rows - 1, "limit");
    CHECK(sumac_circuit_tran_bounded(c, 0, bytes - 1, &part) == SUMAC_ERR_SOLVE);
    begins_as(part, r, a.rows - 1, "limit");
    CHECK(sumac_circuit_tran_bounded(c, 0, 0, &part) == SUMAC_ERR_ARGUMENT && !part);
    CHECK(sumac_circuit_tran_bounded(c, 1, 0, NULL) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_bounded(c, 0, 8 * signals, &part) == SUMAC_ERR_ARGUMENT);
    sumac_result_free(part);

    /* Mistakes, before any step. */
    CHECK(stream(&a, 0, 24, 0) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_stream(c, 0, 999, 2, twice, chunk, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_stream(c, 0, 999, 1, time, chunk, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_stream(c, 0, 999, 1, missing, chunk, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(strstr(sumac_circuit_error(c), "v(bogus)") != NULL);
    CHECK(sumac_circuit_tran_stream(c, 0, 999, 2, NULL, chunk, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_stream(c, 0, 999, 1, twice, NULL, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_tran_stream(NULL, 0, 999, 0, NULL, chunk, &a) == SUMAC_ERR_ARGUMENT);
    CHECK(a.calls == 0);

    /* One row at a time, seven, all at once. */
    COK(stream(&a, 0, 25, 0));
    CHECK(a.calls == a.rows && a.next == a.rows);
    COK(stream(&a, a.rows, 7 * 25 + 24, 0));
    CHECK(a.calls == (a.rows + 6) / 7 && a.next == a.rows);
    COK(stream(&a, 0, (size_t)-1, 0));
    CHECK(a.calls == 1 && a.next == a.rows);
    COK(sumac_circuit_tran_stream(c, 0, 90, 0, NULL, count_rows, &rows));
    CHECK(rows == a.rows);

    /* What there is before the end is handed out, however the run ends... */
    CHECK(stream(&a, 10, 7 * 25, 0) == SUMAC_ERR_SOLVE);
    CHECK(a.calls == 2 && a.next == 10);
    COK(sumac_cancel_create(&cancel));
    COK(sumac_circuit_set_cancel(c, cancel));
    a.cancel = cancel;
    CHECK(stream(&a, 0, 7 * 25, 0) == SUMAC_ERR_CANCELLED);
    CHECK(a.next >= 7 && a.next < 21);
    /* ...unless the receiver itself has had enough. */
    a.cancel = NULL;
    sumac_cancel_reset(cancel);
    CHECK(stream(&a, 0, 7 * 25, 2) == SUMAC_ERR_CANCELLED);
    CHECK(a.calls == 2 && a.next == 14);
    CHECK(stream(&a, 10, 7 * 25, 2) == SUMAC_ERR_SOLVE && a.calls == 2);
    /* Nothing of that stays behind. */
    COK(stream(&a, 0, 7 * 25, 0));
    CHECK(a.next == a.rows);

    sumac_cancel_request(cancel);
    CHECK(sumac_circuit_tran_bounded(c, 9, 0, &part) == SUMAC_ERR_CANCELLED && part);
    sumac_result_free(part);
    sumac_circuit_set_cancel(c, NULL);
    COK(sumac_circuit_add_op(c));
    CHECK(stream(&a, 0, 999, 0) == SUMAC_ERR_ARGUMENT && a.calls == 0);
    CHECK(strstr(sumac_circuit_error(c), "tran, op") != NULL);
    sumac_cancel_free(cancel);
    sumac_result_free(r);
    sumac_circuit_free(c);
}

/* A coil has no coupling with itself, and it is refused where it is given. */
static void coupled_with_itself(void) {
    sumac_circuit *c = NULL;
    uint32_t nodes[2], l1, l2, k1;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_node(c, "a", &nodes[0]));
    nodes[1] = 0;
    COK(sumac_circuit_add_device(c, "l1", SUMAC_INDUCTOR, nodes, 2, &l1));
    COK(sumac_circuit_add_device(c, "l2", SUMAC_INDUCTOR, nodes, 2, &l2));
    COK(sumac_circuit_add_device(c, "k1", SUMAC_MUTUAL, NULL, 0, &k1));
    COK(sumac_circuit_device_control(c, k1, l1));
    CHECK(sumac_circuit_device_control(c, k1, l1) == SUMAC_ERR_ARGUMENT);
    CHECK(strcmp(sumac_circuit_error(c), "'k1' couples 'l1' with itself") == 0);
    COK(sumac_circuit_device_control(c, k1, l2));
    sumac_circuit_free(c);
}

/* The current of the collector's source, from an operating point. */
static double collector(double level, size_t n) {
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;
    uint32_t nodes[4] = {0, 0, 0, 0}, pair[2] = {0, 0}, v, q, m;
    size_t k;
    const double *data = NULL;
    double current;
    CHECK(sumac_circuit_create(&c) == SUMAC_OK);
    COK(sumac_circuit_node(c, "c", &nodes[0]));
    COK(sumac_circuit_node(c, "b", &nodes[1]));
    pair[0] = nodes[0];
    COK(sumac_circuit_add_device(c, "v1", SUMAC_VSOURCE, pair, 2, &v));
    COK(sumac_circuit_source_dc(c, v, 1.0));
    pair[0] = nodes[1];
    COK(sumac_circuit_add_device(c, "v2", SUMAC_VSOURCE, pair, 2, &v));
    COK(sumac_circuit_source_dc(c, v, 0.6));
    COK(sumac_circuit_add_model(c, "q", SUMAC_MODEL_NPN, &m));
    COK(sumac_circuit_model_param(c, m, "level", level));
    COK(sumac_circuit_add_device(c, "q1", SUMAC_BJT, nodes, n, &q));
    COK(sumac_circuit_device_model(c, q, m));
    COK(sumac_circuit_add_op(c));
    COK(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r));
    ROK(sumac_result_find(r, 0, "i(v1)", &k));
    ROK(sumac_result_data(r, 0, k, &data));
    current = data[0];
    sumac_result_free(r);
    sumac_circuit_free(c);
    return current;
}

/* The substrate that is left out is ground, for both kinds of model. */
static void three_nodes(void) {
    CHECK(collector(1.0, 3) < -1e-7);
    CHECK(collector(1.0, 3) == collector(1.0, 4));
    CHECK(collector(4.0, 3) < -1e-7);
    CHECK(collector(4.0, 3) == collector(4.0, 4));
}

static void modes_and_presets(void) {
    const char *deck =
        "modes\n"
        "v1 in 0 pulse(0 1 1u 10n 10n 5u 12u)\n"
        "r1 in out 1k\n"
        "c1 out 0 1n\n"
        "c2 in 0 10p\n"
        ".tran 2u 24u\n"
        ".end\n";
    sumac_circuit *c_def = NULL, *c_sg = NULL, *c_acc = NULL, *c_fast = NULL;
    sumac_result *r_def = NULL, *r_sg = NULL, *r_acc = NULL, *r_fast = NULL;
    size_t sig_def, pts_def, sig_sg, pts_sg, sig_acc, pts_acc, sig_fast, pts_fast, k;
    int cx;
    const double *d_def, *d_sg, *d_acc;
    const uint8_t *m_fast;
    const char *json;

    CHECK(sumac_circuit_create(&c_def) == SUMAC_OK);
    CHECK(sumac_circuit_load_string(c_def, deck, "modes.cir") == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_def, "numeric", 2.0) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_set_option(c_def, "preset", 3.0) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_set_option(c_def, "preset", 0.5) == SUMAC_ERR_ARGUMENT);
    CHECK(sumac_circuit_run(c_def, NULL, SUMAC_RAW_BINARY, &r_def) == SUMAC_OK);

    CHECK(sumac_circuit_create(&c_sg) == SUMAC_OK);
    CHECK(sumac_circuit_load_string(c_sg, deck, "modes.cir") == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_sg, "numeric", SUMAC_NUMERIC_STRICT) == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_sg, "preset", SUMAC_PRESET_GOLDEN) == SUMAC_OK);
    CHECK(sumac_circuit_run(c_sg, NULL, SUMAC_RAW_BINARY, &r_sg) == SUMAC_OK);

    CHECK(sumac_circuit_create(&c_acc) == SUMAC_OK);
    CHECK(sumac_circuit_load_string(c_acc, deck, "modes.cir") == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_acc, "preset", SUMAC_PRESET_ACCURATE) == SUMAC_OK);
    CHECK(sumac_circuit_run(c_acc, NULL, SUMAC_RAW_BINARY, &r_acc) == SUMAC_OK);

    CHECK(sumac_result_plot_shape(r_def, 0, &sig_def, &pts_def, &cx) == SUMAC_OK);
    CHECK(sumac_result_plot_shape(r_sg, 0, &sig_sg, &pts_sg, &cx) == SUMAC_OK);
    CHECK(sumac_result_plot_shape(r_acc, 0, &sig_acc, &pts_acc, &cx) == SUMAC_OK);
    CHECK(sig_def == sig_sg && sig_def == sig_acc);
    CHECK(pts_def == pts_sg && pts_def == pts_acc);
    for (k = 0; k < sig_def; k++) {
        CHECK(sumac_result_data(r_def, 0, k, &d_def) == SUMAC_OK);
        CHECK(sumac_result_data(r_sg, 0, k, &d_sg) == SUMAC_OK);
        CHECK(sumac_result_data(r_acc, 0, k, &d_acc) == SUMAC_OK);
        CHECK(memcmp(d_def, d_sg, pts_def * sizeof(double)) == 0);
        CHECK(memcmp(d_def, d_acc, pts_def * sizeof(double)) == 0);
    }

    CHECK(sumac_circuit_create(&c_fast) == SUMAC_OK);
    CHECK(sumac_circuit_load_string(c_fast, deck, "modes.cir") == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_fast, "numeric", SUMAC_NUMERIC_CERTIFIED) == SUMAC_OK);
    CHECK(sumac_circuit_set_option(c_fast, "preset", SUMAC_PRESET_FAST) == SUMAC_OK);
    CHECK(sumac_circuit_run(c_fast, NULL, SUMAC_RAW_BINARY, &r_fast) == SUMAC_OK);
    CHECK(sumac_result_plot_shape(r_fast, 0, &sig_fast, &pts_fast, &cx) == SUMAC_OK);
    CHECK(SUMAC_API_VERSION_MINOR == 7);
    CHECK(sumac_api_version() == SUMAC_API_VERSION_MAJOR * 1000 + SUMAC_API_VERSION_MINOR);
    CHECK(pts_fast < pts_def);
    CHECK(sumac_result_marks(r_fast, 0, &m_fast) == SUMAC_OK);
    for (k = 0; k < pts_fast; k++) {
        CHECK(m_fast[k] <= SUMAC_ROW_WITHIN);
    }
    CHECK(sumac_result_stats_json(r_fast, &json) == SUMAC_OK);
    CHECK(strstr(json, "\"numeric\":\"strict\",\"numeric_asked\":\"certified\",\"preset\":\"fast\"") != NULL);
    CHECK(strstr(json, "\"undrawn_sources\":true") != NULL);
    CHECK(strstr(json, "\"source_charges\":") != NULL);
    {
        size_t nw = 0;
        const char *w = NULL;
        int saw_cert = 0, saw_fast = 0, saw_sim_fast = 0;
        sumac_sim *sim_fast = NULL;
        CHECK(sumac_circuit_warning_count(c_fast, &nw) == SUMAC_OK);
        for (k = 0; k < nw; k++) {
            CHECK(sumac_circuit_warning(c_fast, k, &w) == SUMAC_OK);
            if (strstr(w, "numeric=certified runs the strict path") != NULL) saw_cert = 1;
            if (strstr(w, "preset=fast uses plain second-order") != NULL) saw_fast = 1;
        }
        CHECK(saw_cert && saw_fast);

        CHECK(sumac_sim_create(c_fast, &sim_fast) == SUMAC_OK);
        CHECK(sumac_sim_start(sim_fast, 2e-6, 24e-6, 0.0, 0) == SUMAC_OK);
        CHECK(sumac_sim_warning_count(sim_fast, &nw) == SUMAC_OK);
        for (k = 0; k < nw; k++) {
            CHECK(sumac_sim_warning(sim_fast, k, &w) == SUMAC_OK);
            if (strstr(w, "preset=fast uses plain second-order") != NULL) saw_sim_fast = 1;
        }
        CHECK(saw_sim_fast);
        sumac_sim_free(sim_fast);
    }

    sumac_result_free(r_def);
    sumac_result_free(r_sg);
    sumac_result_free(r_acc);
    sumac_result_free(r_fast);
    sumac_circuit_free(c_def);
    sumac_circuit_free(c_sg);
    sumac_circuit_free(c_acc);
    sumac_circuit_free(c_fast);
}

int main(int argc, char **argv) {
    pthread_t threads[4];
    int k;
    if (argc != 2) {
        fprintf(stderr, "usage: program raw-file\n");
        return 2;
    }
    run(argv[1]);
    little_memory();
    step();
    mistakes();
    coupled_with_itself();
    three_nodes();
    modes_and_presets();
    explained();
    warned();
    unstable();
    stop();
    in_use();
    no_results(argv[1]);
    sweep(argv[1]);
    sweep_with_failures();
    measured();
    block();
    for (k = 0; k < 4; k++) {
        CHECK(pthread_create(&threads[k], NULL, worker, NULL) == 0);
    }
    for (k = 0; k < 4; k++) {
        CHECK(pthread_join(threads[k], NULL) == 0);
    }
    return failures != 0;
}
