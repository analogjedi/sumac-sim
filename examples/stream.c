/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* A pulsed load on a decoupled supply: ripple, peak current, charge and energy of each cycle, measured
 * while the analysis runs. No waveform is kept and no file is written; the rows come in blocks of 4 KiB.
 * The manual, under "C interface", says how to build it.
 *
 * Look for: 50 pC in each settled cycle, 10 uA for 1 us and 100 uA more for 400 ns. In all, the supply
 * delivers what the load takes and what the capacitor has gained. The program compares the two. */
#include "sumac.h"
#include <math.h>
#include <stdio.h>

static const char netlist[] =
    "Pulsed load on a decoupled supply\n"
    "Vdd supply 0 1.8\n"
    "Rfeed supply out 1k\n"
    "Cout out 0 100p\n"
    "Iload out 0 pulse(10u 110u 100n 20n 20n 380n 1u)\n"
    ".options method=trap reltol=1e-6\n"
    ".save v(out) i(vdd) v(supply)\n"
    ".tran 7n 4u\n"
    ".end\n";

enum { cycles = 4 };
static const double period = 1e-6, supply = 1.8;

struct cycle {
    double low, high, peak, charge;
};

struct meter {
    struct cycle cycle[cycles];
    size_t rows;
    double time, current, initial_v, last_v;
};

/* The last row of a block is kept for the line to the first of the next. A line that crosses from one
 * cycle into the next gives each its part. */
static int measure(void *user, size_t n, size_t width, const double *values, const uint8_t *marks) {
    struct meter *m = user;
    if (width != 3) return 1;
    for (size_t k = 0; k < n; ++k) {
        const double t = values[3*k], v = values[3*k+1], i = -values[3*k+2];
        if (!isfinite(t) || !isfinite(i) || !isfinite(v) || (m->rows && t <= m->time)) return 1;
        if (!m->rows) m->initial_v = v;
        for (int j = 0; j < cycles; ++j) {
            const double start = j*period, stop = (j+1)*period;
            struct cycle *c = &m->cycle[j];
            /* What a signal was: only where the circuit was solved. */
            if (marks[k] == SUMAC_ROW_POINT && t >= start && t <= stop) {
                c->low = fmin(v, c->low);
                c->high = fmax(v, c->high);
                c->peak = fmax(fabs(i), c->peak);
            }
            /* How much has flowed: the area under the lines between all rows. */
            const double a = fmax(start, m->time), b = fmin(stop, t);
            if (m->rows && b > a) {
                const double fraction = ((a-m->time) + (b-m->time)) / (2*(t-m->time));
                c->charge += (b-a)*(m->current + fraction*(i-m->current));
            }
        }
        m->time = t;
        m->current = i;
        m->last_v = v;
        m->rows++;
    }
    return 0;
}

int main(void) {
    sumac_circuit *c = NULL;
    struct meter m = {0};
    const char *names[] = {"v(out)", "i(vdd)"};
    for (int j = 0; j < cycles; ++j) m.cycle[j].low = INFINITY;
    if (sumac_circuit_create(&c)) return 1;
    size_t warnings;
    if (sumac_circuit_load_string(c, netlist, "load.cir") ||
        sumac_circuit_tran_stream(c, 0, 4096, 2, names, measure, &m) ||
        sumac_circuit_warning_count(c, &warnings)) {
        fprintf(stderr, "%s\n", sumac_circuit_error(c));
        sumac_circuit_free(c);
        return 1;
    }
    for (size_t j = 0; j < warnings; ++j) {
        const char *message;
        if (!sumac_circuit_warning(c, j, &message)) fprintf(stderr, "%s\n", message);
    }
    sumac_circuit_free(c);
    if (warnings || m.time != cycles*period) return 1;

    double expected = cycles*50e-12 + 100e-12*(m.last_v-m.initial_v), total = 0;
    for (int j = 0; j < cycles; ++j) {
        if (!isfinite(m.cycle[j].low)) return 1;
        total += m.cycle[j].charge;
    }
    if (!isfinite(total) || fabs(total-expected) > 1e-4*expected) return 1;
    puts("cycle   ripple_mV   peak_uA   charge_pC   energy_pJ");
    for (int j = 0; j < cycles; ++j) {
        const struct cycle *r = &m.cycle[j];
        printf("%5d %11.5f %9.5f %11.5f %11.5f\n", j+1, (r->high-r->low)*1e3,
               r->peak*1e6, r->charge*1e12, supply*r->charge*1e12);
    }
    printf("%zu rows, charge %.7f pC, expected %.7f pC\n", m.rows, total*1e12, expected*1e12);
    return 0;
}
