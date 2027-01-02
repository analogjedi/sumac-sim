/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* C interface to the Sumac circuit simulator.
 *
 * Link with libsumac_capi (shared or static). A static link also needs the
 * system libraries the Rust standard library uses; on Linux add
 * -lpthread -ldl -lm.
 *
 * Objects and ownership
 *   sumac_circuit   a circuit and its settings: read from a netlist, or built
 *                   element by element.
 *   sumac_result    the results of one run. Independent of the circuit.
 *   sumac_outcome   everything a netlist asks for: the results of each step of
 *                   its sweep. Independent of the circuit.
 *   sumac_sim       a simulation stepped by hand. Independent of the circuit.
 *   sumac_cancel    a flag that stops a run or a simulation from outside.
 * Free each with its _free function; freeing NULL does nothing. Nor does freeing
 * a circuit, result or simulation while a call on it is running, as from a
 * callback of its run: free it when that call has returned.
 *
 * Errors
 *   Functions return SUMAC_OK or an error status. The message of the last
 *   failed call on a handle is given by the handle's _error function and stays
 *   valid until the next call on that handle. A null handle gives
 *   SUMAC_ERR_ARGUMENT. After SUMAC_ERR_INTERNAL (a bug in the simulator) the
 *   handle can only be freed; later calls return SUMAC_ERR_STATE.
 *
 * Threads
 *   Different handles may be used from different threads at the same time. One
 *   handle must be used by one thread at a time, but may be passed from thread
 *   to thread. A call on a handle that is in use, from another thread, from a
 *   signal handler or from a callback of its run, is refused with
 *   SUMAC_ERR_STATE and does not disturb the call under way. Until that one
 *   returns, _error says that the object is in use.
 *   Arrays and strings obtained from a sumac_result may be read by any number
 *   of threads until the result is freed. A sumac_outcome may be used by any
 *   number of threads at once: nothing but _free changes it. The simulator may
 *   start worker threads of its own (option "threads"). sumac_cancel is the
 *   exception: all its functions but _free may be called at any time from any
 *   thread.
 *
 * Strings are UTF-8 and end in a zero byte. Names of nodes and devices ignore
 * case; a name with white space or control
 * characters is refused when the circuit is used. All quantities are in SI
 * units, temperatures in Celsius.
 *
 * Versioning
 *   sumac_api_version() is major * 1000 + minor. A new major number may break
 *   callers; a new minor number only adds. While the major number is 0, a new
 *   minor number may also break callers.
 */
#ifndef SUMAC_H
#define SUMAC_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SUMAC_API_VERSION_MAJOR 0
#define SUMAC_API_VERSION_MINOR 7

/* Status of a call. */
#define SUMAC_OK 0
#define SUMAC_ERR_ARGUMENT 1    /* a value that makes no sense */
#define SUMAC_ERR_NETLIST 2     /* the netlist could not be read */
#define SUMAC_ERR_BUILD 3       /* the circuit cannot be turned into equations */
#define SUMAC_ERR_SOLVE 4       /* an analysis failed */
#define SUMAC_ERR_IO 5          /* a file could not be read or written */
#define SUMAC_ERR_STATE 6       /* the call is not allowed at this point */
#define SUMAC_ERR_UNSUPPORTED 7 /* not done by the simulator yet */
#define SUMAC_ERR_INTERNAL 8    /* a bug in the simulator */
#define SUMAC_ERR_CANCELLED 9   /* stopped by sumac_cancel_request */

typedef struct sumac_circuit sumac_circuit;
typedef struct sumac_result sumac_result;
typedef struct sumac_outcome sumac_outcome;
typedef struct sumac_sim sumac_sim;
typedef struct sumac_cancel sumac_cancel;

uint32_t sumac_api_version(void);

/* ---- Circuits ----------------------------------------------------------- */

/* Rule that picks a transistor's model bin when it has several fingers. */
#define SUMAC_BIN_PER_FINGER 0 /* as foundry kits expect (default) */
#define SUMAC_BIN_TOTAL 1      /* as ngspice does unless told otherwise */

/* Device kinds. Node order is that of SPICE; see sumac_circuit_add_device. */
#define SUMAC_RESISTOR 0   /* p n; params r tc1 tc2 */
#define SUMAC_CAPACITOR 1  /* p n; params c tc1 tc2 ic */
#define SUMAC_INDUCTOR 2   /* p n; params l tc1 tc2 ic */
#define SUMAC_MUTUAL 3     /* no nodes; two different inductors as controls; param k */
#define SUMAC_VSOURCE 4    /* p n */
#define SUMAC_ISOURCE 5    /* p n; current flows from p through the source to n */
#define SUMAC_VCVS 6       /* p n cp cn; param gain */
#define SUMAC_VCCS 7       /* p n cp cn; param gain */
#define SUMAC_CCCS 8       /* p n; a voltage source as control; param gain */
#define SUMAC_CCVS 9       /* p n; a voltage source as control; param gain */
#define SUMAC_DIODE 10     /* anode cathode */
#define SUMAC_BJT 11       /* c b e [s [dt]]; s left out is ground; dt, for VBIC only, is the rise of its temperature */
#define SUMAC_MOSFET 12    /* d g s b; d g s for a VDMOS */
#define SUMAC_SWITCH 13    /* p n cp cn, or p n with a voltage source as control */

#define SUMAC_MODEL_R 0
#define SUMAC_MODEL_C 1
#define SUMAC_MODEL_D 2
#define SUMAC_MODEL_NPN 3
#define SUMAC_MODEL_PNP 4
#define SUMAC_MODEL_NMOS 5
#define SUMAC_MODEL_PMOS 6
#define SUMAC_MODEL_SW 7
#define SUMAC_MODEL_CSW 8
#define SUMAC_MODEL_VDMOSN 9
#define SUMAC_MODEL_VDMOSP 10

#define SUMAC_SWEEP_LINEAR 0 /* points in all */
#define SUMAC_SWEEP_DECADE 1 /* points per factor of ten */
#define SUMAC_SWEEP_OCTAVE 2 /* points per factor of two */

#define SUMAC_RAW_BINARY 0
#define SUMAC_RAW_ASCII 1

/* Numeric modes and transient accuracy/speed presets (see docs/modes.md).
 * In this version SUMAC_NUMERIC_CERTIFIED runs the strict path and
 * SUMAC_PRESET_ACCURATE runs the golden path, each with a warning. */
#define SUMAC_NUMERIC_STRICT 0
#define SUMAC_NUMERIC_CERTIFIED 1 /* today the same as strict */

#define SUMAC_PRESET_GOLDEN 0
#define SUMAC_PRESET_ACCURATE 1 /* today the same as golden */
#define SUMAC_PRESET_FAST 2 /* a preview, less accurate: read docs/modes.md */

/* Make an empty circuit. On an x86-64 processor without fused multiply-add and
 * AVX2 (or without AVX, if the library was built for older ones), and under an
 * emulator that computes wrong numbers as Rosetta does, this gives
 * SUMAC_ERR_UNSUPPORTED and a null pointer, for which sumac_circuit_error says
 * why. */
int sumac_circuit_create(sumac_circuit **out);
void sumac_circuit_free(sumac_circuit *circuit);
const char *sumac_circuit_error(const sumac_circuit *circuit);

/* Reading a netlist. Set these before loading. */
int sumac_circuit_set_bin_width(sumac_circuit *circuit, int bin_width);
int sumac_circuit_add_include_dir(sumac_circuit *circuit, const char *dir);
/* Load into an empty circuit. The elements of a loaded circuit cannot be
 * edited, but its settings below can. */
int sumac_circuit_load_file(sumac_circuit *circuit, const char *path);
/* name is used in messages; relative includes are looked for in its folder. */
int sumac_circuit_load_string(sumac_circuit *circuit, const char *netlist, const char *name);

/* Settings, before or after loading. They override the netlist. */
int sumac_circuit_set_temp(sumac_circuit *circuit, double celsius);
int sumac_circuit_set_seed(sumac_circuit *circuit, uint64_t seed);
/* A top-level netlist parameter. A circuit built by hand has none: it fails
 * when the circuit is used. */
int sumac_circuit_set_param(sumac_circuit *circuit, const char *name, double value);
/* reltol vntol abstol chgtol gmin trtol tnom itl1 itl2 itl4 threads method
 * (0 trapezoidal, 1 Gear, 2 TR-BDF2), numeric (SUMAC_NUMERIC_STRICT = 0,
 * SUMAC_NUMERIC_CERTIFIED = 1), preset (SUMAC_PRESET_GOLDEN = 0,
 * SUMAC_PRESET_ACCURATE = 1, SUMAC_PRESET_FAST = 2), stability (0, 1 or 2,
 * as in a netlist), temp, seed. At most 256 threads. */
int sumac_circuit_set_option(sumac_circuit *circuit, const char *name, double value);
/* After loading: a number in the place of the one in the netlist. "r1", "v1" and
 * "x1.c2" are the value of a device, "m1[w]" is a parameter of one, "rm(tc1)" a
 * parameter of a model. The next run works the whole circuit out anew, as if the
 * number had been written there, and refuses a name that does not exist. */
int sumac_circuit_alter(sumac_circuit *circuit, const char *target, double value);
/* The program will drive this independent source. It starts at initial, or,
 * if initial is NaN, at its DC value. */
int sumac_circuit_source_external(sumac_circuit *circuit, const char *source, double initial);

/* Building by hand. Node 0 is ground; the names "0" and "gnd" give it. */
int sumac_circuit_set_title(sumac_circuit *circuit, const char *title);
int sumac_circuit_node(sumac_circuit *circuit, const char *name, uint32_t *node);
int sumac_circuit_add_model(sumac_circuit *circuit, const char *name, int model_type, uint32_t *model);
int sumac_circuit_model_param(sumac_circuit *circuit, uint32_t model, const char *name, double value);
int sumac_circuit_add_device(sumac_circuit *circuit, const char *name, int device_type,
                             const uint32_t *nodes, size_t n_nodes, uint32_t *device);
/* Parameters a device does not know are reported when the circuit is used. */
int sumac_circuit_device_param(sumac_circuit *circuit, uint32_t device, const char *name, double value);
int sumac_circuit_device_model(sumac_circuit *circuit, uint32_t device, uint32_t model);
int sumac_circuit_device_control(sumac_circuit *circuit, uint32_t device, uint32_t control);
/* Works for a circuit read from a netlist too. */
int sumac_circuit_find_device(sumac_circuit *circuit, const char *name, uint32_t *device);

/* Values of independent sources. A waveform replaces the DC value by its own
 * value at time 0; set the DC value afterwards to have both. */
int sumac_circuit_source_dc(sumac_circuit *circuit, uint32_t device, double value);
int sumac_circuit_source_ac(sumac_circuit *circuit, uint32_t device, double magnitude, double phase_deg);
/* cycles 0 repeats for ever. */
int sumac_circuit_source_pulse(sumac_circuit *circuit, uint32_t device, double v1, double v2,
                               double delay, double rise, double fall, double width,
                               double period, double cycles);
int sumac_circuit_source_sin(sumac_circuit *circuit, uint32_t device, double offset,
                             double amplitude, double frequency, double delay,
                             double damping, double phase_deg);
int sumac_circuit_source_exp(sumac_circuit *circuit, uint32_t device, double v1, double v2,
                             double rise_delay, double rise_tau, double fall_delay,
                             double fall_tau);
int sumac_circuit_source_pwl(sumac_circuit *circuit, uint32_t device, const double *times,
                             const double *values, size_t n, double delay);

/* Initial conditions (.ic) and starting guesses (.nodeset). */
int sumac_circuit_set_ic(sumac_circuit *circuit, uint32_t node, double volts);
int sumac_circuit_set_nodeset(sumac_circuit *circuit, uint32_t node, double volts);

/* Analyses of a circuit built by hand, run in the order added. */
int sumac_circuit_add_op(sumac_circuit *circuit);
/* Sweep n things, the first fastest. A target is the name of an independent
 * source, or "temp". */
int sumac_circuit_add_dc(sumac_circuit *circuit, size_t n, const char *const *targets,
                         const double *start, const double *stop, const double *step);
int sumac_circuit_add_ac(sumac_circuit *circuit, int scale, size_t points, double start, double stop);
/* Noise at v(output) - v(reference), also referred to the independent source
 * input. Gives two plots, as ngspice: densities per square root of a hertz
 * over frequency, then the totals over the whole range as RMS values. */
int sumac_circuit_add_noise(sumac_circuit *circuit, uint32_t output, uint32_t reference,
                            const char *input, int scale, size_t points, double start, double stop);
/* step 0 means none is given; max_step 0 means the default, which is step or a
 * fiftieth of the time recorded, whichever is shorter. Nothing before start is
 * recorded. */
int sumac_circuit_add_tran(sumac_circuit *circuit, double step, double stop, double start,
                           double max_step, int uic);
/* "all", "v(node)" or "i(device)". Without any, everything is recorded. */
int sumac_circuit_save(sumac_circuit *circuit, const char *what);

/* Warnings of the last run, and what it found out about states that the circuit
 * does not stay in, such as an oscillator at rest. When a netlist cannot be
 * loaded, or a circuit cannot be run or stepped, they are what had been noticed
 * until then: the cause is often there. The strings live until the next call that loads, runs or makes a
 * sumac_sim. */
int sumac_circuit_warning_count(sumac_circuit *circuit, size_t *count);
int sumac_circuit_warning(sumac_circuit *circuit, size_t index, const char **warning);

/* Run every analysis of the circuit.
 *
 * If raw_path is not NULL, a SPICE3 raw file is written there while running.
 * The file is made, or an older one replaced, only once there is something to
 * write. A run that is refused (*result is NULL) leaves no file and does not
 * touch an older one. One that ran and has no plot leaves none, not even an older
 * one, whose results would look like its own. The point count in the file is kept up to date, so that a killed run can still
 * be read by ngspice. The Date line of a plot ends in "INCOMPLETE: stopped
 * before the end of the analysis" until the analysis has succeeded. The
 * netlist and the files it includes are never overwritten: raw_path leading to
 * one of them, under whatever name, is SUMAC_ERR_ARGUMENT.
 * If result is not NULL, the results are also kept in memory and *result is
 * set; pass NULL with a raw_path for runs too large to keep.
 *
 * If an analysis fails, the others still run, the call returns the status of
 * the first failure and *result is still set: ask each plot whether it is
 * complete. An analysis that fails before producing data has no plot; its
 * error is in the statistics. If nothing could be run, *result is NULL. */
int sumac_circuit_run(sumac_circuit *circuit, const char *raw_path, int format, sumac_result **result);

/* ---- A long transient analysis in little memory -------------------------- */

/* What a row of a transient analysis is, one byte for each row. */
#define SUMAC_ROW_POINT 0  /* the circuit was solved at this moment */
#define SUMAC_ROW_AFTER 1  /* what is there just after a corner of a source */
#define SUMAC_ROW_WITHIN 2 /* between two points, where nothing was solved: with it the
                             * straight lines between all rows hold the charge that has
                             * flowed. It does not say what flows at this moment. */

/* The next three functions do the one transient analysis of a circuit. A circuit
 * that asks for anything else as well, or for none, is SUMAC_ERR_ARGUMENT.
 * Steps, rows, numbers, warnings, progress and cancelling are those of
 * sumac_circuit_run, to the last bit. No row is left out: a run that has more
 * than a limit allows ends there with SUMAC_ERR_SOLVE.
 *
 * The limits count what the rows take, 8 bytes for each number and 1 for the
 * mark, so 8 * signals + 1 for a row, time being one of the signals. The
 * circuit, the matrix and what the allocator adds are not in it.
 *
 * Keep the results in memory, but no more than max_rows rows and max_bytes
 * bytes. 0 means no limit; one of the two must be given. *result is set as by
 * sumac_circuit_run: after a run that failed, was cancelled or came to its
 * limit it holds the rows until then, and the error of the plot says why it is
 * incomplete. */
int sumac_circuit_tran_bounded(sumac_circuit *circuit, size_t max_rows, size_t max_bytes,
                               sumac_result **result);

/* Receives rows as they are found. values holds rows * columns numbers, one row
 * after the other: the time, then the signals asked for, in that order. marks
 * holds one SUMAC_ROW_ for each row. Both belong to the library and are valid
 * until the function returns. Time grows from row to row, and from one call to
 * the next.
 *
 * It is called on the thread that called sumac_circuit_tran_stream, which waits
 * for it, and the same holds for it as for sumac_progress: other handles may be
 * used, this circuit refuses every call, no longjmp and no C++ exception.
 * Return 0 to go on. After any other number it is not called again, and the run
 * ends with SUMAC_ERR_CANCELLED. */
typedef int (*sumac_chunk)(void *user, size_t rows, size_t columns, const double *values,
                           const uint8_t *marks);

/* Keep nothing, and hand the rows to receive in blocks of at most chunk_bytes
 * bytes and 65536 rows. Every block but the last is full. signals are count
 * names as for sumac_result_find, of signals that the circuit records, each
 * once and without time; NULL if count is 0. A name that does not exist is
 * refused before the first step. max_rows 0 means no limit.
 *
 * SUMAC_OK says that receive has had every row up to the stop time. Whatever else
 * ends the run, a step that fails, sumac_cancel_request or max_rows, receive has
 * had every row until then; only if receive itself asked to stop are the rest not
 * handed out. */
int sumac_circuit_tran_stream(sumac_circuit *circuit, size_t max_rows, size_t chunk_bytes,
                              size_t count, const char *const *signals, sumac_chunk receive,
                              void *user);

/* Which crossings of a level start a cycle. */
#define SUMAC_EDGE_CROSS 0
#define SUMAC_EDGE_RISE 1
#define SUMAC_EDGE_FALL 2

/* The ten numbers of each signal in a cycle, in their order in values. */
#define SUMAC_CYCLE_INTEG 0  /* integral over the cycle, from all rows */
#define SUMAC_CYCLE_AVG 1    /* mean over the cycle, from all rows */
#define SUMAC_CYCLE_RMS 2    /* root-mean-square over the cycle, from all rows */
#define SUMAC_CYCLE_MIN 3    /* smallest value at the solved rows */
#define SUMAC_CYCLE_MIN_AT 4 /* time of the first place where min is reached */
#define SUMAC_CYCLE_MAX 5    /* largest value at the solved rows */
#define SUMAC_CYCLE_MAX_AT 6 /* time of the first place where max is reached */
#define SUMAC_CYCLE_PP 7     /* max - min */
#define SUMAC_CYCLE_FIRST 8  /* value at start, from the solved rows */
#define SUMAC_CYCLE_LAST 9   /* value at end, from the solved rows */

/* Receives one cycle as soon as its end is passed. index counts from 0, start
 * and end are its times in seconds (end > start), points is the number of
 * solved rows in (start, end], and complete is 1 for a whole cycle and 0 for
 * one that the end of the run, the end of the last pulse of a PULSE with a
 * count, a limit, cancelling or a failure cut short. values holds 10 * count
 * numbers, ten SUMAC_CYCLE_ values for each signal in the order asked for,
 * valid until the function returns.
 *
 * It is called on the thread that called sumac_circuit_tran_cycles, which
 * waits for it: other handles may be used, this circuit refuses every call with
 * SUMAC_ERR_STATE, no longjmp and no C++ exception. Return 0 to go on. After
 * any other number, or after sumac_cancel_request, it is not called again and
 * the run ends with SUMAC_ERR_CANCELLED without handing out an open cycle.
 * When a step failure or max_rows stops the run inside an open cycle, one
 * trailing partial cycle (complete 0) is handed out before the non-zero status
 * is returned. */
typedef int (*sumac_cycle_fn)(void *user, uint64_t index, double start, double end,
                              uint64_t points, int complete, size_t count,
                              const double *values);

/* Summarise each cycle of the one transient analysis of a circuit without
 * keeping the waveform. Steps, rows, warnings, progress and cancelling are
 * those of sumac_circuit_run, to the last bit. signals are count >= 1 names of
 * recorded signals, each once and without time. max_rows 0 means no limit. A
 * program that steps by hand with sumac_sim gets no cycle summaries.
 *
 * Three ways to mark the cycles:
 *   - fixed period: trigger is NULL, period > 0 is the length of a cycle in
 *     seconds, periods >= 1 multiplies it (level, edge and holdoff are
 *     ignored);
 *   - repeating source: trigger begins with '@' and has no '[' ("@vclk"),
 *     naming an independent PULSE, undamped SIN or repeating PWL source, and
 *     periods >= 1 is how many of its periods make one cycle (period, level,
 *     edge and holdoff are ignored; for a PULSE with a finite pulse count, no
 *     cycle is started after its last pulse);
 *   - crossing of a recorded signal: trigger names a recorded signal ("v(clk)",
 *     "i(vdd)", "@m1[id]"), level is the threshold, edge is SUMAC_EDGE_,
 *     holdoff >= 0 is the dead time after a crossing, and periods >= 1 is how
 *     many crossings make one cycle (period is ignored). A crossing counts only
 *     after the signal has moved away from level by more than vntol (for a
 *     voltage) or abstol (for a current; other units have no floor). Signals
 *     that swing less than that around level give no cycles, and a decaying one
 *     stops starting cycles once its swing falls below it, with a warning
 *     naming the count and option; lower vntol or abstol to count smaller
 *     swings. If resting noise is larger than that before the signal starts,
 *     set origin after the quiet part or pick a level away from rest.
 * origin >= 0 is when cycles or crossing searches begin; NaN means the first
 * recorded time of the transient analysis, or with a repeating source its delay
 * (for repeating PWL, delay plus the start of the repeated part).
 *
 * INTEG, AVG and RMS integrate the straight lines through all rows (POINT,
 * AFTER, WITHIN), whereas MIN, MAX, PP, FIRST and LAST look at solved rows
 * (POINT, AFTER) only, as .meas does. A peak between two solved points is not
 * in MIN, MAX or PP, and a conduction pulse narrower than a step that moves no
 * stored charge leaves no trace unless TMAX resolves it; on a step where a
 * switch jumps, RMS of a source current integrates the jump-crossing step. */
int sumac_circuit_tran_cycles(sumac_circuit *circuit, size_t max_rows, size_t count,
                              const char *const *signals, double origin, double period,
                              uint64_t periods, const char *trigger, double level,
                              int edge, double holdoff, sumac_cycle_fn receive,
                              void *user);

/* ---- Everything a netlist asks for -------------------------------------- */

/* sumac_circuit_run does the analyses, once. sumac_circuit_simulate does all
 * that the netlist asks for: .step, and .temp with several values, ask for one
 * run with each set of values. Each of these steps is the run that you get by
 * giving the values with sumac_circuit_set_param, _set_temp or _alter, to the
 * last bit. A netlist without a sweep has one step, without values.
 *
 * The steps run side by side on as many threads as the option "threads" says, or
 * as the machine has; the numbers do not depend on it. All results are kept in
 * memory. For a sweep, progress counts steps: reached is how many have ended, end
 * how many there are, analysis is 0.
 *
 * A step that fails does not stop the others. The call then returns the status of
 * the first that failed, its message says which one, and *outcome is still set.
 * If no step could begin, *outcome is NULL. cancel stops all steps, which gives
 * SUMAC_ERR_CANCELLED with the steps as far as they came; NULL means the flag
 * given to sumac_circuit_set_cancel, if any. Warnings are those of
 * sumac_circuit_warning, each once, however many steps gave it. */
int sumac_circuit_simulate(sumac_circuit *circuit, const sumac_cancel *cancel,
                           sumac_outcome **outcome);
/* The same steps with their values and nothing else: nothing is run. */
int sumac_circuit_steps(sumac_circuit *circuit, sumac_outcome **outcome);
/* Whether the netlist may write files outside the current folder: 1 or 0, which
 * it is from the start. */
int sumac_circuit_write_outside(sumac_circuit *circuit, int allow);

/* Steps, values and plots are counted from 0. Functions that return no status
 * give 0 or NULL for what does not exist. */
void sumac_outcome_free(sumac_outcome *outcome);
/* The message of the last call that returned an error status, valid until the
 * next one that does. */
const char *sumac_outcome_message(const sumac_outcome *outcome);
size_t sumac_outcome_step_count(const sumac_outcome *outcome);
/* What a step ran with, the innermost loop first: "rx", "temp", "r1", "rm(tc1)". */
size_t sumac_outcome_value_count(const sumac_outcome *outcome, size_t step);
int sumac_outcome_value(const sumac_outcome *outcome, size_t step, size_t index, const char **name,
                        double *value);
/* The plots of a step, for all functions of a sumac_result. It belongs to the
 * outcome and goes with it: freeing it does nothing. NULL if the circuit could not
 * be built with these values. */
sumac_result *sumac_outcome_result(const sumac_outcome *outcome, size_t step);
/* The name ngspice gives to a plot: "op1", "tran1", "noise1", "noise2". */
const char *sumac_outcome_plot_name(const sumac_outcome *outcome, size_t step, size_t plot);
/* Why the step ended early. NULL if it did not. */
const char *sumac_outcome_error(const sumac_outcome *outcome, size_t step);
/* One raw file with the plots of all steps, step after step. In a sweep the title
 * of each plot ends in the step, "[step 2 of 6: rx=2000 temp=85]". As for
 * sumac_result_write_raw, the files the netlist was read from are not
 * overwritten, and without any plot there is no file. */
int sumac_outcome_write_raw(const sumac_outcome *outcome, const char *path, int format);

/* ---- Measurements and tables --------------------------------------------- */

/* What a .meas card found. Numbers are in SI units, and one that does not apply is
 * NaN. If the measurement failed, ok is 0, why says why, and all numbers are NaN;
 * otherwise why is NULL. All strings and arrays here belong to the outcome. */
typedef struct sumac_measure {
    const char *name;     /* in lower case */
    const char *analysis; /* "tran", "ac", "dc", "noise", "spectrum" */
    /* "trig-targ", "when", "find-at", "find-when", "deriv-at", "deriv-when", "avg",
     * "rms", "integ", "min", "max", "pp", "min_at", "max_at", "param" */
    const char *form;
    const char *why;
    int ok;
    double value;
    double at;       /* the place on the scale: for find, deriv, min and max */
    double from, to; /* the window that was used, as far as there are data */
    double trig;     /* the two places whose distance trig-targ gives */
    double targ;
} sumac_measure;
size_t sumac_outcome_measure_count(const sumac_outcome *outcome, size_t step);
int sumac_outcome_measure(const sumac_outcome *outcome, size_t step, size_t index,
                          sumac_measure *measure);
/* By name, in either case. If a netlist has two analyses of one kind there are two
 * results of each name, and this is the last. */
int sumac_outcome_measure_find(const sumac_outcome *outcome, size_t step, const char *name,
                               sumac_measure *measure);

/* What a .print card asks for, on the grid of the analysis card. The first column
 * is time, frequency or the swept value; an operating point has none. */
size_t sumac_outcome_table_count(const sumac_outcome *outcome, size_t step);
int sumac_outcome_table_shape(const sumac_outcome *outcome, size_t step, size_t table, size_t *rows,
                              size_t *columns);
const char *sumac_outcome_table_analysis(const sumac_outcome *outcome, size_t step, size_t table);
/* The heading of a column: a signal, or an expression as it is written. */
const char *sumac_outcome_table_column(const sumac_outcome *outcome, size_t step, size_t table,
                                       size_t column);
/* "V", "A", "s", "Hz"; empty if none is known. */
const char *sumac_outcome_table_unit(const sumac_outcome *outcome, size_t step, size_t table,
                                     size_t column);
int sumac_outcome_table_complex(const sumac_outcome *outcome, size_t step, size_t table, size_t column);
/* As many numbers as the table has rows, twice as many if the column is complex:
 * real and imaginary parts in turn. */
const double *sumac_outcome_table_data(const sumac_outcome *outcome, size_t step, size_t table,
                                       size_t column);

/* Everything but the waveforms: what the command prints with --json, and what it
 * prints without. The Fourier analyses of .four are in both. */
const char *sumac_outcome_json(const sumac_outcome *outcome);
const char *sumac_outcome_text(const sumac_outcome *outcome);

/* ---- What a block says -------------------------------------------------- */

/* sumac_circuit_simulate carries out the .control block of a netlist, once for
 * each step. What the block prints comes line by line, in its order. is_error, which
 * may be NULL, is set to 1 for a line that says what a command could not do, as
 * "rc.cir:12: there is no vector 'x'", and to 0 for the others. The block goes on
 * after such a line; the step then has an error. */
size_t sumac_outcome_output_count(const sumac_outcome *outcome, size_t step);
const char *sumac_outcome_output(const sumac_outcome *outcome, size_t step, size_t index, int *is_error);
/* The number after "quit", 0 if there is none. SUMAC_ERR_STATE if the block did
 * not end with it. A number other than 0 is no error of the step: what it means
 * is up to the netlist. */
int sumac_outcome_quit(const sumac_outcome *outcome, size_t step, int *code);

/* ---- Watching and stopping ---------------------------------------------- */

/* One flag may serve any number of runs and simulations. They keep what they
 * need of it, so it may be freed while they are in use, but not while another
 * thread or a signal handler may still call a function on it. The library only
 * reads the flag: nothing but your calls of _request and _reset changes it. */
int sumac_cancel_create(sumac_cancel **cancel);
void sumac_cancel_free(sumac_cancel *cancel);
/* Ask everything that uses the flag to stop. Only stores to an atomic
 * variable: safe from any thread and from a signal handler. It takes effect
 * before the next Newton iteration, time step, frequency or sweep point, and
 * stands until it is reset: a run started before that ends at once. */
void sumac_cancel_request(const sumac_cancel *cancel);
void sumac_cancel_reset(const sumac_cancel *cancel);
/* 1 or 0. */
int sumac_cancel_requested(const sumac_cancel *cancel);

/* How far a run has come. analysis is its position in the circuit's list,
 * steps the number of time steps taken. reached is the simulated time and end
 * the stop time; in other analyses both count points, as steps does.
 *
 * It is called on the thread that called sumac_circuit_run or _simulate, which
 * waits for it. It may call the sumac_cancel functions, and any function on other
 * handles. The circuit that is running refuses every call with
 * SUMAC_ERR_STATE. The callback must return normally: no longjmp and no C++
 * exception. To stop the run, call sumac_cancel_request. */
typedef void (*sumac_progress)(void *user, size_t analysis, double reached, double end, uint64_t steps);

/* Settings for later calls of sumac_circuit_run and sumac_circuit_simulate.
 *
 * Let the flag stop them. NULL detaches the circuit from its flag. A cancelled
 * run returns SUMAC_ERR_CANCELLED. *result is set, and holds the waveform up
 * to the last accepted point; the error of that plot says where it was
 * cancelled. The raw file is valid and its last plot marked as incomplete.
 * Analyses that had not begun have no plot. If none had, there is no raw file. */
int sumac_circuit_set_cancel(sumac_circuit *circuit, const sumac_cancel *cancel);
/* Call progress after a step or point when `interval` seconds (0 or more) have
 * passed since the last call, and at the end of every analysis that succeeds.
 * user is handed to it. NULL as progress ends the reports. */
int sumac_circuit_set_progress(sumac_circuit *circuit, sumac_progress progress, void *user,
                               double interval);
/* 1 if the run was cancelled, 0 if not. */
int sumac_result_cancelled(sumac_result *result, int *cancelled);
/* Let the flag stop sumac_sim_op, _start and _propose, which then return
 * SUMAC_ERR_CANCELLED. NULL detaches the simulation from its flag. A cancelled
 * proposal leaves the committed time and values as they were; reset the flag
 * and propose again to go on. */
int sumac_sim_set_cancel(sumac_sim *sim, const sumac_cancel *cancel);

/* ---- Results ------------------------------------------------------------ */

/* A result holds plots, one per analysis (two for noise; none for an analysis
 * that failed before its first point). They come in the order of the analysis
 * cards of the netlist, or of the sumac_circuit_add_ calls, so plot 0 may be
 * anything: find a plot by its name. Two analyses of one kind give two plots
 * with one name; sumac_result_plot_analysis tells them apart.
 *
 * A plot holds signals, all with the same number of points. Except for an
 * operating point and integrated noise, signal 0 is the independent variable.
 * Signal names are those of ngspice: v(out), i(v1), time, frequency. */
void sumac_result_free(sumac_result *result);
const char *sumac_result_error(const sumac_result *result);
int sumac_result_plot_count(sumac_result *result, size_t *count);
/* "Operating Point", "DC transfer characteristic", "AC Analysis",
 * "Transient Analysis", "Noise Spectral Density Curves", "Integrated Noise",
 * "Transfer Function", "Sensitivity Analysis", "Pole-Zero Analysis". */
int sumac_result_plot_name(sumac_result *result, size_t plot, const char **name);
/* The analysis the plot is from: its position among the analysis cards, counted
 * from 0, as in sumac_progress and in the list "analyses" of the statistics. */
int sumac_result_plot_analysis(sumac_result *result, size_t plot, size_t *analysis);
/* The empty string if the plot is complete. */
int sumac_result_plot_error(sumac_result *result, size_t plot, const char **error);
int sumac_result_plot_shape(sumac_result *result, size_t plot, size_t *signals, size_t *points,
                            int *is_complex);
/* unit is "V", "A", "s", "Hz", "degC", "V/sqrt(Hz)", "A/sqrt(Hz)", "Ohm", "S",
 * "rad/s" or "". */
int sumac_result_signal(sumac_result *result, size_t plot, size_t signal, const char **name,
                        const char **unit);
int sumac_result_find(sumac_result *result, size_t plot, const char *name, size_t *signal);
/* The signal's values, not copied: points doubles, or 2 * points alternating
 * real and imaginary parts for a complex plot. Lives as long as the result. */
int sumac_result_data(sumac_result *result, size_t plot, size_t signal, const double **data);
/* What each row of the plot is: one byte for each point, SUMAC_ROW_POINT,
 * SUMAC_ROW_AFTER or SUMAC_ROW_WITHIN. Only a transient analysis has rows of
 * the last two. Lives as long as the result. */
int sumac_result_marks(sumac_result *result, size_t plot, const uint8_t **marks);
/* Sizes, times and work done, as JSON (including "numeric", "preset", and for
 * whole transient runs with recorded source currents, "source_charges"; a
 * program that steps by hand with sumac_sim gets the preset=fast warning via
 * sumac_sim_warning, without source_charges). */
int sumac_result_stats_json(sumac_result *result, const char **json);
/* Plots that are not complete are marked as in sumac_circuit_run, and the
 * files the circuit was read from are not overwritten either. A result without
 * plots is not written: SUMAC_ERR_STATE, and no file. */
int sumac_result_write_raw(sumac_result *result, const char *path, int format);

/* ---- Stepping by hand --------------------------------------------------- */

/* A transient step is first proposed: solved, but not yet part of the result.
 * The caller may look at it, propose a shorter one instead, or commit it.
 * Committed time never goes back, so anything that cannot rewind (a digital
 * simulator, a controller) must only be told about committed time.
 *
 *     sumac_sim_control(sim, "v1", 0.0);
 *     sumac_sim_start(sim, 1e-6, 1e-3, 0.0, 0);
 *     while (t < 1e-3) {
 *         sumac_sim_propose(sim, next_event, &t);
 *         ... look with sumac_sim_interpolate; propose less if needed ...
 *         sumac_sim_commit(sim, 0);
 *         sumac_sim_set_source(sim, "v1", new_value, ramp);
 *     }
 *
 * Signals are numbered like the unknowns: 0 is ground, then the nodes, then
 * internal nodes and branch currents. Errors of sumac_sim_create are reported
 * on the circuit. */
int sumac_sim_create(sumac_circuit *circuit, sumac_sim **sim);
void sumac_sim_free(sumac_sim *sim);
const char *sumac_sim_error(const sumac_sim *sim);

int sumac_sim_signal_count(sumac_sim *sim, size_t *count);
/* The name lives as long as the simulation. */
int sumac_sim_signal_name(sumac_sim *sim, size_t signal, const char **name);
int sumac_sim_signal_index(sumac_sim *sim, const char *name, size_t *signal);

/* Solve the operating point. Ends a transient analysis. */
int sumac_sim_op(sumac_sim *sim);
/* Start a transient analysis at time 0, afresh each time. step is the interval
 * of interest, as in .tran; max_step 0 means the default. */
int sumac_sim_start(sumac_sim *sim, double step, double stop, double max_step, int uic);
int sumac_sim_time(sumac_sim *sim, double *time);

/* All signals at the committed time, or at the operating point. Not copied:
 * valid until the next call that changes the simulation (op, start, propose,
 * commit, control, set_source). */
int sumac_sim_values(sumac_sim *sim, const double **values, size_t *count);
int sumac_sim_value(sumac_sim *sim, size_t signal, double *value);

/* Solve a step ending at limit or earlier, never past the stop time. Replaces
 * an earlier proposal, of which nothing remains but the counts of the
 * statistics. A limit so close that a jump that begins here cannot be over by
 * then is reached with the circuit as it is. *time is where it ends. */
int sumac_sim_propose(sumac_sim *sim, double limit, double *time);
/* End of the proposed step and all signals there; valid as for values. */
int sumac_sim_proposed_values(sumac_sim *sim, double *time, const double **values, size_t *count);
/* A signal at a time between the committed time and the proposed one. */
int sumac_sim_interpolate(sumac_sim *sim, size_t signal, double time, double *value);
/* Make the proposed step final. corner: something outside the circuit changes
 * abruptly at its end. */
int sumac_sim_commit(sumac_sim *sim, int corner);

/* Take control of an independent source, before the transient analysis starts
 * or after it has reached its stop time. initial NaN means its DC value. */
int sumac_sim_control(sumac_sim *sim, const char *source, double initial);
/* Move a controlled source to value along a ramp of `ramp` seconds (> 0 and
 * finite) that starts at the committed time. Discards a proposed step. Before a
 * transient analysis, value is where the source starts at the next operating
 * point or start, and ramp is not used but still has to be finite. A later start begins from the values that were
 * given this way or to sumac_sim_control, not from those set while running. */
int sumac_sim_set_source(sumac_sim *sim, const char *source, double value, double ramp);

/* The same for n sources that begin to move at the same moment. Better than one
 * call for each: the simulator restarts once. A source may be given only once.
 * If one is refused, none moves. */
int sumac_sim_set_sources(sumac_sim *sim, size_t n, const char *const *sources, const double *values,
                          const double *ramps);

/* What the netlist leaves to the program. A source written
 *     vname p n [value] external
 * takes its values from the program that steps the simulation, as in the shared
 * library of ngspice. It is under control from the start, at its value or 0; no
 * call of sumac_sim_control is needed. sumac_circuit_run refuses a transient
 * analysis with such a source unless sumac_circuit_source_external has given
 * it a value to hold. The names live as long as the simulation. */
int sumac_sim_external_count(sumac_sim *sim, size_t *count);
int sumac_sim_external(sumac_sim *sim, size_t index, const char **name, double *initial);
/* The transient analyses (.tran) the netlist asks for, to be handed to
 * sumac_sim_start. max_step is 0 if none is given. Stepping by hand always
 * begins at time 0; what comes before start is not meant to be recorded. */
int sumac_sim_tran_count(sumac_sim *sim, size_t *count);
int sumac_sim_tran(sumac_sim *sim, size_t index, double *step, double *stop, double *start, double *max_step, int *uic);
/* Warnings about the netlist, and after them those about the present operating
 * point or transient analysis, with what there is to say about a state that the
 * circuit does not stay in: ask for their number again after an operating
 * point, a start or a step. The strings about the netlist live as long as the
 * simulation, the others until their number is asked for again. */
int sumac_sim_warning_count(sumac_sim *sim, size_t *count);
int sumac_sim_warning(sumac_sim *sim, size_t index, const char **warning);

/* Whether the circuit can stay in the state that it is in: at the committed
 * time, or at the operating point, which is solved if nothing has been. A state
 * that satisfies all equations need not last: an oscillator at rest leaves it at
 * the smallest disturbance. verdict is one of the three below, and modes the
 * number of small deviations that grow and have been found; 0 unless it is
 * SUMAC_UNSTABLE. Undecided means that the question took more work than it may;
 * option "stability" set to 2 allows 50 times as much. */
#define SUMAC_STABLE 0
#define SUMAC_UNSTABLE 1
#define SUMAC_UNDECIDED 2
int sumac_sim_stability(sumac_sim *sim, int *verdict, size_t *modes);
/* One of them, the fastest first: its frequency in Hz, or 0 if it does not
 * oscillate, and its rate in 1/s: it grows by a factor of e in 1 / rate. nodes
 * points to 3 strings, which receive the signals that move most, or NULL where
 * there are fewer. The names live until sumac_sim_stability is called again. */
int sumac_sim_growing(sumac_sim *sim, size_t index, double *frequency, double *rate,
                      const char **nodes);

/* Work done since the last start or operating point. evaluations counts every
 * evaluation of all devices, with or without derivatives. */
int sumac_sim_counts(sumac_sim *sim, uint64_t *accepted, uint64_t *rejected, uint64_t *diverged,
                     uint64_t *evaluations);

#ifdef __cplusplus
}
#endif

#endif /* SUMAC_H */
