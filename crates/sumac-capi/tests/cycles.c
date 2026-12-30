/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* Exercises `sumac_circuit_tran_cycles` across C interface 0.6:
 *   cycles check
 *       verifies charge balance, partial trailing cycles, callback stop, max_rows,
 *       re-entrancy refusal and argument validation.
 *   cycles stream DECK THREADS PERIOD
 *       hashes every emitted cycle bit-for-bit and prints peak RSS growth behind the
 *       first cycle on stderr, so `capi.rs` can verify bit-identity across 1, 4, 16
 *       threads and O(1) memory on multi-thousand-cycle runs. */
#define _DEFAULT_SOURCE
#define _DARWIN_C_SOURCE
#include "sumac.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>

struct digest {
    uint64_t cycles, bits;
    long first_rss;
};

static void fnv1a(uint64_t *hash, const void *data, size_t bytes) {
    const unsigned char *p = data;
    size_t k;
    for (k = 0; k < bytes; k++) *hash = (*hash ^ p[k]) * 1099511628211u;
}

static long peak_rss(void) {
    struct rusage u;
    getrusage(RUSAGE_SELF, &u);
#ifdef __APPLE__
    return u.ru_maxrss;
#else
    return u.ru_maxrss * 1024;
#endif
}

static int hash_cycle(void *user, uint64_t index, double start, double end, uint64_t points,
                      int complete, size_t count, const double *values) {
    struct digest *d = user;
    if (index != d->cycles || !(end > start)) return 1;
    fnv1a(&d->bits, &index, sizeof index);
    fnv1a(&d->bits, &start, sizeof start);
    fnv1a(&d->bits, &end, sizeof end);
    fnv1a(&d->bits, &points, sizeof points);
    fnv1a(&d->bits, &complete, sizeof complete);
    fnv1a(&d->bits, values, 10 * count * sizeof(double));
    d->cycles++;
    if (d->first_rss == 0) d->first_rss = peak_rss();
    return 0;
}

struct recorded {
    sumac_circuit *reenter;
    sumac_cancel *cancel_on;
    int reenter_status;
    size_t stop_after;
    size_t cancel_after;
    size_t count;
    int complete[16];
    double start[16], end[16];
    double v_first[16], v_last[16], v_pp[16], i_integ[16], i_avg[16], i_rms[16];
};

static int collect_cycle(void *user, uint64_t index, double start, double end, uint64_t points,
                         int complete, size_t count, const double *values) {
    struct recorded *r = user;
    (void)points;
    if (count != 2 || index != r->count || r->count >= 16) return 1;
    if (r->reenter && index == 0) {
        size_t w = 0;
        r->reenter_status = sumac_circuit_warning_count(r->reenter, &w);
    }
    r->complete[index] = complete;
    r->start[index] = start;
    r->end[index] = end;
    r->v_first[index] = values[SUMAC_CYCLE_FIRST];
    r->v_last[index] = values[SUMAC_CYCLE_LAST];
    r->v_pp[index] = values[SUMAC_CYCLE_PP];
    r->i_integ[index] = values[10 + SUMAC_CYCLE_INTEG];
    r->i_avg[index] = values[10 + SUMAC_CYCLE_AVG];
    r->i_rms[index] = values[10 + SUMAC_CYCLE_RMS];
    r->count++;
    if (r->cancel_on && r->cancel_after && r->count >= r->cancel_after) {
        sumac_cancel_request(r->cancel_on);
        return 0;
    }
    if (r->stop_after && r->count >= r->stop_after) return 7;
    return 0;
}

static int fail(const char *msg) {
    fprintf(stderr, "%s\n", msg);
    return 1;
}

static int self_check(void) {
    static const char pulsed[] =
        "Pulsed load\n"
        "Vdd supply 0 1.8\n"
        "Rfeed supply out 1k\n"
        "Cout out 0 100p\n"
        "Iload out 0 pulse(10u 110u 100n 20n 20n 380n 1u)\n"
        ".options method=trap reltol=1e-6\n"
        ".save v(out) i(vdd)\n"
        ".tran 7n 4.4u\n"
        ".end\n";
    const char *signals[] = {"v(out)", "i(vdd)"};
    sumac_circuit *c = NULL;
    struct recorded rec;
    double total_q = 0.0, expected_q = 0.0;
    size_t j;

    if (sumac_api_version() != 6) return fail("expected C interface 0.6");
    if (sumac_circuit_create(&c) != SUMAC_OK) return fail("create failed");
    if (sumac_circuit_load_string(c, pulsed, "load.cir") != SUMAC_OK)
        return fail(sumac_circuit_error(c));

    /* 1. Fixed 1 us period over 4.4 us: 4 complete cycles + 1 partial [4.0u, 4.4u]. */
    memset(&rec, 0, sizeof rec);
    rec.reenter = c;
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, 1e-6, 1, NULL, 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_OK)
        return fail(sumac_circuit_error(c));
    if (rec.reenter_status != SUMAC_ERR_STATE) return fail("re-entry was not refused");
    if (rec.count != 5) return fail("expected 5 cycles (4 complete + 1 partial)");
    for (j = 0; j < 4; j++) {
        if (rec.complete[j] != 1) return fail("expected complete == 1");
        total_q += -rec.i_integ[j];
    }
    if (rec.complete[4] != 0 || fabs(rec.start[4] - 4e-6) > 1e-18 || fabs(rec.end[4] - 4.4e-6) > 1e-18)
        return fail("expected trailing partial cycle [4u, 4.4u] with complete == 0");
    expected_q = 4.0 * 50e-12 + 100e-12 * (rec.v_last[3] - rec.v_first[0]);
    if (fabs(total_q - expected_q) > 1e-4 * expected_q) return fail("charge conservation mismatch");

    /* 2. Source-triggered "@iload" starts at delay = 100 ns, 4 complete + 1 partial [4.1u, 4.4u]. */
    memset(&rec, 0, sizeof rec);
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, NAN, 0.0, 1, "@iload", 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_OK)
        return fail(sumac_circuit_error(c));
    if (rec.count != 5 || fabs(rec.start[0] - 100e-9) > 1e-18 || rec.complete[3] != 1 || rec.complete[4] != 0)
        return fail("source trigger @iload mismatch");

    /* 3. Callback returning non-zero stops immediately with SUMAC_ERR_CANCELLED and no extra call. */
    memset(&rec, 0, sizeof rec);
    rec.stop_after = 2;
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, 1e-6, 1, NULL, 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_ERR_CANCELLED)
        return fail("expected SUMAC_ERR_CANCELLED on non-zero callback return");
    if (rec.count != 2) return fail("callback called after asking to stop");

    /* 4. max_rows limit stops with SUMAC_ERR_SOLVE and flushes partial cycle with complete == 0. */
    memset(&rec, 0, sizeof rec);
    if (sumac_circuit_tran_cycles(c, 40, 2, signals, 0.0, 1e-6, 1, NULL, 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_ERR_SOLVE)
        return fail("expected SUMAC_ERR_SOLVE on max_rows");
    if (rec.count == 0 || rec.complete[rec.count - 1] != 0)
        return fail("expected trailing partial cycle with complete == 0 on max_rows");

    /* 4b. Crossing trigger on v(out) falling across 1.74 V finds 4 complete cycles
     * (pulses at 0.1u, 1.1u, 2.1u, 3.1u, 4.1u) + 1 trailing partial cycle to 4.4u,
     * and sumac_cancel_request inside a multi-cycle step stops before the next hand-over. */
    memset(&rec, 0, sizeof rec);
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, 0.0, 1, "v(out)", 1.74,
            SUMAC_EDGE_FALL, 100e-9, collect_cycle, &rec) != SUMAC_OK)
        return fail(sumac_circuit_error(c));
    if (rec.count != 5 || rec.complete[0] != 1 || rec.complete[3] != 1 || rec.complete[4] != 0)
        return fail("crossing trigger in C mismatch");

    {
        sumac_cancel *flag = NULL;
        if (sumac_cancel_create(&flag) != SUMAC_OK) return fail("cancel create failed");
        if (sumac_circuit_set_cancel(c, flag) != SUMAC_OK) return fail("set_cancel failed");
        memset(&rec, 0, sizeof rec);
        rec.cancel_on = flag;
        rec.cancel_after = 3;
        if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, 1e-10, 1, NULL, 0.0,
                SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_ERR_CANCELLED)
            return fail("expected SUMAC_ERR_CANCELLED on mid-step cancel request");
        if (rec.count != 3) return fail("mid-step cancel did not stop before next hand-over");
        sumac_circuit_set_cancel(c, NULL);
        sumac_cancel_free(flag);
    }

    /* 5. Argument validation before step 1. */
    if (sumac_circuit_tran_cycles(c, 0, 0, NULL, 0.0, 1e-6, 1, NULL, 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_ERR_ARGUMENT)
        return fail("count 0 must fail");
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, -1.0, 1, NULL, 0.0,
            SUMAC_EDGE_RISE, 0.0, collect_cycle, &rec) != SUMAC_ERR_ARGUMENT)
        return fail("negative period must fail");
    if (sumac_circuit_tran_cycles(c, 0, 2, signals, 0.0, 0.0, 1, "v(out)", 1.75,
            99, 0.0, collect_cycle, &rec) != SUMAC_ERR_ARGUMENT)
        return fail("bad edge code must fail");

    sumac_circuit_free(c);
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "check") == 0) return self_check();
    if (argc == 5 && strcmp(argv[1], "stream") == 0) {
        sumac_circuit *c = NULL;
        sumac_result *r = NULL;
        const char **names = NULL;
        size_t signals = 0, rows = 0, j;
        int is_complex = 0;
        struct digest d = {0, 14695981039346656037u, 0};
        double period = atof(argv[4]);

        if (sumac_circuit_create(&c) != SUMAC_OK) return fail(sumac_circuit_error(c));
        if (sumac_circuit_load_file(c, argv[2]) ||
            sumac_circuit_set_option(c, "threads", atof(argv[3])))
            return fail(sumac_circuit_error(c));
        if (sumac_circuit_tran_bounded(c, 1, 0, &r) == SUMAC_ERR_ARGUMENT)
            return fail(sumac_circuit_error(c));
        if (sumac_result_plot_shape(r, 0, &signals, &rows, &is_complex))
            return fail(sumac_result_error(r));
        names = calloc(signals, sizeof *names);
        for (j = 0; j < signals; j++) {
            const char *unit;
            if (sumac_result_signal(r, 0, j, &names[j], &unit)) return fail(sumac_result_error(r));
        }
        if (sumac_circuit_tran_cycles(c, 0, signals - 1, names + 1, 0.0, period, 1, NULL, 0.0,
                SUMAC_EDGE_RISE, 0.0, hash_cycle, &d) != SUMAC_OK)
            return fail(sumac_circuit_error(c));
        fprintf(stderr, "%ld\n", peak_rss() - d.first_rss);
        printf("%llu %016llx\n", (unsigned long long)d.cycles, (unsigned long long)d.bits);
        free(names);
        sumac_result_free(r);
        sumac_circuit_free(c);
        return 0;
    }
    return fail("usage: cycles check | cycles stream DECK THREADS PERIOD");
}
