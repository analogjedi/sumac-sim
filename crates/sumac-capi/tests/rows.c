/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* The rows of one transient analysis by one of three ways, as a line to compare:
 *
 *   rows stream|keep|raw DECK THREADS [FILE] [--total]
 *
 * stream: sumac_circuit_tran_stream in blocks of 64 KiB, nothing is kept.
 * keep:   sumac_circuit_run, all rows in memory.
 * raw:    sumac_circuit_run into the raw file FILE, which is read back.
 *
 * On standard output: how many numbers, a checksum over their bits row by row, and one over the marks
 * (0 for a raw file, which has none).  On standard error: how far the peak of the memory grew behind the
 * first block, in bytes. --total picks model bins by the total width. */
#define _DEFAULT_SOURCE
#define _DARWIN_C_SOURCE
#include "sumac.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>

#define BLOCK 65536

struct sum {
    uint64_t numbers, bits, marks;
    long first;
};

static void add(uint64_t *hash, const void *data, size_t bytes) {
    const unsigned char *p = data;
    size_t k;
    for (k = 0; k < bytes; k++) *hash = (*hash ^ p[k]) * 1099511628211u; /* FNV-1a */
}

static long peak(void) {
    struct rusage u;
    getrusage(RUSAGE_SELF, &u);
#ifdef __APPLE__
    return u.ru_maxrss;
#else
    return u.ru_maxrss * 1024;
#endif
}

static int take(void *user, size_t rows, size_t columns, const double *values, const uint8_t *marks) {
    struct sum *s = user;
    if (rows * (8 * columns + 1) > BLOCK) return 1;
    add(&s->bits, values, rows * columns * sizeof(double));
    add(&s->marks, marks, rows);
    s->numbers += rows * columns;
    if (s->first == 0) s->first = peak();
    return 0;
}

static int fail(const char *what) {
    fprintf(stderr, "%s\n", what);
    return 1;
}

int main(int argc, char **argv) {
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;
    struct sum s = {0, 14695981039346656037u, 14695981039346656037u, 0};
    size_t signals = 0, rows = 0, j, k;
    int is_complex, way, total = argc > 4 && strcmp(argv[argc - 1], "--total") == 0;
    if (argc < 4) return fail("usage: rows stream|keep|raw DECK THREADS [FILE] [--total]");
    way = argv[1][0];
    if (sumac_circuit_create(&c) != SUMAC_OK) return fail(sumac_circuit_error(c));
    if ((total && sumac_circuit_set_bin_width(c, SUMAC_BIN_TOTAL)) || sumac_circuit_load_file(c, argv[2]) ||
        sumac_circuit_set_option(c, "threads", atof(argv[3])))
        return fail(sumac_circuit_error(c));
    if (way == 'r') {
        static char line[1 << 16];
        FILE *f;
        if (sumac_circuit_run(c, argv[4], SUMAC_RAW_BINARY, NULL)) return fail(sumac_circuit_error(c));
        if ((f = fopen(argv[4], "rb")) == NULL) return fail("no raw file");
        while (fgets(line, sizeof line, f) && strcmp(line, "Binary:\n") != 0) {}
        while ((k = fread(line, 1, sizeof line, f)) > 0) {
            add(&s.bits, line, k);
            s.numbers += k / sizeof(double);
        }
        fclose(f);
        s.marks = 0;
    } else {
        const double **columns;
        const char **names;
        const uint8_t *marks;
        /* The names come from a result: with a limit of one row that is all the run there is. */
        int status = way == 's' ? sumac_circuit_tran_bounded(c, 1, 0, &r) : sumac_circuit_run(c, NULL, 0, &r);
        if (status != SUMAC_OK && way != 's') return fail(sumac_circuit_error(c));
        if (sumac_result_plot_shape(r, 0, &signals, &rows, &is_complex)) return fail(sumac_circuit_error(c));
        columns = calloc(signals, sizeof *columns);
        names = calloc(signals, sizeof *names);
        for (j = 0; j < signals; j++) {
            const char *unit;
            if (sumac_result_signal(r, 0, j, &names[j], &unit) || sumac_result_data(r, 0, j, &columns[j]))
                return fail(sumac_result_error(r));
        }
        if (sumac_result_marks(r, 0, &marks)) return fail(sumac_result_error(r));
        if (way == 's') {
            if (sumac_circuit_tran_stream(c, 0, BLOCK, signals - 1, names + 1, take, &s)) return fail(sumac_circuit_error(c));
            fprintf(stderr, "%ld\n", peak() - s.first);
        } else {
            for (k = 0; k < rows; k++)
                for (j = 0; j < signals; j++) add(&s.bits, &columns[j][k], sizeof(double));
            add(&s.marks, marks, rows);
            s.numbers = (uint64_t)signals * rows;
        }
        free(columns);
        free(names);
        sumac_result_free(r);
    }
    printf("%llu %016llx %016llx\n", (unsigned long long)s.numbers, (unsigned long long)s.bits, (unsigned long long)s.marks);
    sumac_circuit_free(c);
    return 0;
}
