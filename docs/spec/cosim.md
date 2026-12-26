# Sumac co-simulation contract

Status: sections 4 (except 4.11), 9.1 and 9.2 are implemented in `crates/sumac-cosim`, and adapters for Verilator, Icarus, Python and SystemC in `cosim`. The one for SystemC has only been compiled against stand-in declarations. Date: 2026-12-23. The numbers about the solver in 4.5 were measured on 2026-12-22, with an engine whose transient analysis has been rebuilt since; they have not been measured again. 9.1 says what has changed.
Scope: the boundary between Sumac's analog time-stepper and external Verilog, SystemVerilog, SystemC and Python models.

Tags used below:

- **[V]** verified: read in source, quoted from documentation, or observed by running it.
- **[T]** implemented, and checked by a test in `crates/sumac-cosim` or `cosim/host`.
- **[D]** design decision of this spec.
- **[U]** unverified belief or estimate. Check before relying on it.

Versions checked: ngspice 47 and the Xyce tree (local copies), Verilator 5.054 (Homebrew), Icarus Verilog 13.0 (Homebrew), SystemC `main` branch header version 3.0.3 (read only, not built), cocotb `master` makefiles (read only). Apple M3 Max, macOS.

---

## 0. Summary

- Digital engines cannot rewind. The kernel grants them time only up to the end of an analog step that is solved but not yet committed.
- One protocol for all engines: `advance(limit)` (run time slots strictly before `limit`, stop after the first slot that changes an output) and `exchange(t, inputs)` (apply inputs at `t`, settle slot `t`).
- Engines that can report their next event time (Verilator, SystemC, Python) are "lookahead" engines. Engines that cannot (Icarus, generic VPI) are "blind". **At most one blind engine per simulation** is exact.
- Analog-to-digital (A2D) crossings are located to a time tolerance (10 fs by default) by solving the step again until it ends there. Neither ngspice `adc_bridge` nor the Xyce `YADC` does this.
- Digital-to-analog (D2A) edges are finite ramps, continuous at their start point. This breaks analog/digital zero-delay loops.
- Icarus runs as a subprocess. The Homebrew Icarus 13 has no `libvvp`, and libvvp supports one instance per load.

---

## 1. Prior art

Paths are relative to `src/` in the sources of ngspice 47, and to the sources of Xyce. Neither is part of this repository.

### 1.1 ngspice `d_cosim` [V]

Files: `xspice/icm/digital/d_cosim/cfunc.mod` (called `cfunc` below), `include/ngspice/cosim.h`, `xspice/verilog/`, `xspice/vhdl/`.

**Interface** (`cosim.h`): the shared library exports `Cosim_setup(struct co_info*)`, which fills port counts, `step`, `in_fn`, `cleanup` and `method` (`Normal`, `After_input`, `Both`). The host supplies `out_fn` and `vtime`. `step` runs the engine towards `vtime`; on output the engine stops and writes the output time back into `vtime`.

**Sequence:**

1. During the Newton iteration the instance receives EVENT calls when a digital input changes. `check_input` queues `{when=TIME, bit, value}` (`cfunc:424-454`, `678-712`). Nothing is sent to the engine yet.
2. If the analog step is retried, entries later than the new `TIME` are dropped (`cfunc:671-676`).
3. After the step has passed the truncation-error test, `dctran.c` calls all "hybrid" instances (`EVTcall_hybrids`), which get `STEP_PENDING` if they declared `cm_irreversible` (`xspice/evt/evtload.c:152-155`).
4. `run()` replays the queue: for each input time, set `vtime`, step (`Normal`/`Both`), apply all inputs with that timestamp, step (`After_input`/`Both`), then advance to `TIME` (`cfunc:344-418`).
5. If the engine produced output at `vtime` and `TIME - vtime > delay`, the model calls `cm_analog_set_temp_bkpt(vtime + delay/3)`, which makes `dctran.c` retract the step (`cfunc:277-338`; `extra = delay/3` at `cfunc:592`). The rest of the queue is discarded (`cfunc:335`).
6. The pending output is emitted on the next call with `delay_left = delay - (TIME - vtime)`, forced to 1 ps with a warning if not positive (`cfunc:229-234`).

So ngspice grants the engine time **before the step is committed** and then cuts the analog step back to the engine's output. That ordering is correct and this spec keeps it.

**Limitations:**

| Limitation | Evidence |
|---|---|
| Output delay `delay` (default 1 ns, minimum 1 ps) is mandatory. Truncation lands at `vtime + delay/3` | `ifspec.ifs`, `cfunc:306`, `592` |
| Fixed input queue (default 128). Overflow forces a shorter step | `cfunc:434-449` |
| Recovery loop with "client simulator requested output in the past" | `cfunc:308-330` |
| Multiple irreversible instances need a manual priority. The hybrid loop stops at the first instance that rejects the step, so earlier ones have already run | `xspice/cm/cm.c:734-739`, `xspice/evt/evtcall_hybrids.c:78-84` |
| A2D has no crossing localization: `adc_bridge` queues an event at the current analog time point | `xspice/icm/digital/adc_bridge/cfunc.mod:188`, `240` |
| Verilator shim: X inputs are silently ignored (two-state) | `xspice/verilog/verilator_shim.cpp:69-70` |
| Verilator shim: `VerilatedContext` is a local `unique_ptr` in `Cosim_setup`, destroyed on return while the model still references it (use after free by C++ rules; not run) | `verilator_shim.cpp:205-209` |
| Verilator shim: multi-bit inout set uses `\|` instead of `\|=` | `verilator_shim.cpp:83` |
| Verilator shim: `previous_output[]` is a file-scope static, so instances of one library share it | `verilator_shim.cpp:37` |

**Shared library API (`sharedsync`).** With `ngSpice_Init_Sync`, the callback `GetSyncData` can edit `CKTdelta` and ask for a redo, and `GetVSRCData` supplies external source values (`include/ngspice/sharedspice.h:299-330`, `sharedspice.c` `sharedsync`). This is step control by the host, not an event protocol.

**Icarus route.** `icarus_shim.c` loads `libvvp`, runs `vvp_run` on its own thread and hands control back and forth with a mutex and two condition variables (`coroutine_shim.h`); `vpi.c` is the VPI side. Windows uses fibers. `coroutine.h` itself notes `setcontext()` would be cheaper. The VHDL/GHDL route uses the same scheme.

### 1.2 Xyce [V]

**C interface** (`utils/XyceCInterface/N_CIR_XyceCInterface.h`): the external program is the master.

- `xyce_open`, `xyce_initialize`, `xyce_simulateUntil(t, &reached)`, `xyce_simulationComplete`, `xyce_close`.
- D2A: `xyce_updateTimeVoltagePairs(dacName, n, t[], v[])`. ADC data: `xyce_getTimeVoltagePairsADC...`, `xyce_getTimeStatePairsADC...`.
- `simulateUntil` sets a pause time and resumes the transient; a request at or before the current time is a fatal user error (`src/CircuitPKG/N_CIR_Xyce.C:1976-2030`). There is no way to go back.
- `YDAC` merges new pairs into a time-voltage list with `tr`/`tf` ramps and publishes each time as a breakpoint (`src/DeviceModelPKG/OpenModels/N_DEV_DAC.C:337-480`, `608-630`).
- `YADC` quantizes after each accepted step and records `(t_accept + settlingTime, V)` when the code changes. The comment says it sets a breakpoint, but `getInstanceBreakPoints` pushes none, so the crossing is not localized (`N_DEV_ADC.C:439-520`).
- Consequence: the caller learns of an A2D change only after `simulateUntil` returns. Latency is bounded by the caller's sync interval, not by the circuit.
- The VPI example calls `simulateUntil` in a fixed loop from one `$task` and notes a DAC bug at time zero (`VPIExamples/runXyceWithDAC/runXyceWithDAC.c`).

**C++ mixed-signal API** (not exposed in the C interface): `provisionalStep(maxStep, &step, adcPairs)`, `acceptProvisionalStep()`, `rejectProvisionalStep()` (`src/CircuitPKG/N_CIR_MixedSignalSimulator.C:73-145`, `src/AnalysisPKG/N_ANP_MixedSignalManager.C:54-190`). The host can veto a converged step. This propose/commit shape is what Sumac needs internally.

---

## 2. Verilator 5

### 2.1 Build

```
verilator --cc --timing --timescale-override /1fs -CFLAGS -fPIC \
          --top-module <top> --prefix Vfx <sources>
# then compile Vfx__ALL.a + verilated.o + verilated_timing.o + verilated_threads.o + the Sumac shim
# into one shared library.
```

- `--timing` needs C++20 coroutines. Without `--timing` or `--no-timing`, timing controls are an error. `--no-timing` ignores delays. [V]
- `--lib-create <name>` emits a DPI wrapper library (`lib<name>.a`/`.so`); the docs advise `--timescale-override /1fs` with it. Useful for commercial simulators, not needed for Sumac's own shim. [V]
- `--threads 1` (default) gives a single-threaded model that may run inside a multithreaded host. [V]
- `--savable` and `--timing` are **mutually exclusive** (`%Error: Unsupported: --timing and --savable not supported together`, observed). [V]
- Build every model library with `-fvisibility=hidden` and load with `RTLD_LOCAL`, or link all models and one runtime into a single library, so runtime copies do not interpose on each other. [U]
- License of the runtime (`verilated*.cpp/h`): `LGPL-3.0-only OR Artistic-2.0` (SPDX headers). [V] It is linked into the user's model library, not into the Sumac kernel. [D]

### 2.2 Calls

```cpp
auto ctx = std::make_unique<VerilatedContext>();   // must outlive the model
ctx->threads(1);
ctx->commandArgs(argc, argv);                      // plusargs
ctx->fatalOnError(false);                          // $stop/$fatal must not abort the host
auto top = std::make_unique<Vfx>(ctx.get(), "TOP");

double tick_s = pow(10.0, ctx->timeprecision());   // timeprecision() is e.g. -15
uint64_t now  = ctx->time();                       // units of timeprecision
ctx->time(t);                                      // host sets time
top->eval();                                       // settle current time
bool p     = top->eventsPending();                 // any delayed process?
uint64_t n = top->nextTimeSlot();                  // only if eventsPending()
top->final();                                      // once, at end
```

Behavior, observed with 5.054 [V]:

- `eventsPending()` is **false before the first `eval()`**. `initial` blocks run in that first `eval()`.
- Changing inputs and calling `eval()` at a time **between** slots is legal and runs the sensitive logic; pending delays are unaffected.
- `#0` and delays that round to 0 ticks complete inside the same `eval()`. (`--sched-zero-delay` is selected automatically when the source has `#0`.)
- After `$finish`, `eventsPending()` is false and `ctx->gotFinish()` is true.
- Skipping a slot is fatal: `VlDelayScheduler::resume` aborts with "Missed a time slot?" (`include/verilated_timing.cpp:147`). Always step through every slot in order.
- **`$finish`/`$stop` are recorded on `Verilated::threadContextp()`, not on the model's context** (`verilated.cpp:176`). With two contexts on one thread, `$finish` in model A set `gotFinish` on context B. The shim **must** call `Verilated::threadContextp(ctx)` before every `eval()`/`final()`.
- Simultaneous change of `d` and `clk_in` in one `eval()`: the flop sampled the new `d`.

The generated `--main` loop is `eval(); if (!eventsPending()) break; time(nextTimeSlot());` (`V3EmitCMain.cpp`). [V]

Shim core [D]:

```cpp
void advance(uint64_t limit, Result& r) {            // slots strictly < limit
  Verilated::threadContextp(ctx);
  while (!ctx->gotFinish() && top->eventsPending()) {
    uint64_t t = top->nextTimeSlot();
    if (t >= limit) break;
    ctx->time(t); top->eval();
    if (collect_output_changes(r)) { r.tick = t; return; }
  }
  r.tick = limit;                                    // do NOT move ctx->time to limit
}
void exchange(uint64_t t, Changes in, Result& r) {   // requires ctx->time() <= t, no slot < t
  Verilated::threadContextp(ctx);
  ctx->time(t); apply(in); top->eval();
  while (!ctx->gotFinish() && top->eventsPending() && top->nextTimeSlot() == t) top->eval();
  collect_output_changes(r); r.tick = t;
}
```

`next_event` is `eventsPending() ? nextTimeSlot() : NEVER`. It is exact: with no new input nothing happens earlier.

`start` sets the inputs before the first `eval()`, so that they are initial values, and reports every output. `finish` calls `top->final()`. Destroying the model must not, because the search for the initial state creates and destroys engines (4.10).

### 2.3 Instances, contexts, threads

- One `VerilatedContext` per Sumac engine instance, so each has its own time. [D] Several models may share a context; then they share time, and multiple models in a context are evaluated with `eval_step()` on each followed by `eval_end_step()` on each. [V]
- Do not use the static `Verilated::` methods with multiple contexts. [V]
- Construct all models at time 0; adding a model to a context with nonzero time warns/errors (`verilated.cpp`, `addModel`). [V]
- A context/model pair is used by one thread at a time. Different pairs may run on different threads. [U] (no explicit statement in the guide). The model may call DPI imports from worker threads when built with `--threads N`. [V]
- `fork()`: the guide provides `prepareClone()`/`atClone()` for `pthread_atfork`. [V]

### 2.4 SystemVerilog subset that matters

- Mostly **two-state**. `x` in source becomes a constant (`--x-assign`), uninitialized state defaults to a random-capable value (`--x-initial unique`); `=== 'x` never fires. [V] Sumac sets `--x-assign 0 --x-initial 0` by default for reproducibility and exposes `+verilator+rand+reset` for reset-bug hunting. [D]
- All timing controls are supported with `--timing`. Rise/fall/turn-off delays are unsupported; min/typ/max uses typ. [V]
- Tristate: only simple structures, converted to two-state; MOS/tristate gate primitives and specify blocks are unsupported or ignored. [V] Pad-level `inout` with strengths must be modeled in the analog netlist or in the bridge. [D]
- Latches work but disable optimizations. [V]
- `real` ports: supported as C++ `double` members. [U]

### 2.5 DPI and VPI hooks

- DPI-C import/export is supported (SystemVerilog form only); context imports carry scope. [V]
- Sumac provides [D]:

```systemverilog
import "DPI-C" context function int  sumac_probe_open(input string node);
import "DPI-C" context function real sumac_probe_read(input int id);   // committed value
```

  `sumac_probe_read` returns the analog value at the last committed time. It equals the value "now" only if the engine runs in breakpoint sync mode (section 4.5). Sumac requires that mode for any model that imports it; the library says so with `FC_CAP_PROBES`.
- VPI (`--vpi`) is a limited subset on public signals; the host must call `VerilatedVpi::callValueCbs()` etc. and `eval()` after `vpi_put_value`. [V] Sumac does **not** use VPI for Verilator; it uses the generated port members. [D]

---

## 3. Icarus Verilog

### 3.1 Library or subprocess

`libvvp` (`configure --enable-libvvp`): `vvp_init(log, argc, argv)`, `vpip_add_module_path`, `vpip_load_module`, `vvp_no_signals`, `vvp_set_stop_is_finish`, `vvp_run(path)` (`vvp/libvvp.h`). [V] The documentation says vvp was not designed for this use and, because of static variables, only one run of one instance is expected to work; copies of the library under different names are the workaround for parallel runs. [V] `schedule.cc` installs `SIGINT`/`SIGTERM`/`SIGHUP` handlers unless disabled. [V] The Homebrew 13.0 package on this machine ships no `libvvp`. [V]

**Decision [D]: run `vvp` as a subprocess** with a Sumac VPI module. Reasons: availability, isolation from aborts, unlimited instances, restartability (needed for DC and checkpoint), and no linking of GPL code into Sumac (`vpi_user.h` and `sv_vpi_user.h` in Icarus 13 carry GPL-2-or-later headers [V]). An in-process `libvvp` adapter can be added later behind the same trait.

The module is built without Icarus's `vpi_user.h`: `cosim/icarus/vpi_ieee1364.h` declares the interface from the IEEE standard. It runs inside `vvp`, which is a process of its own, and nothing of Icarus is in this repository. Whoever passes the two on together has the GPL to follow as well. Do not copy code from ngspice's shims (`vpi.c` is GPL-2-or-later) or Xyce (GPL-3) into Sumac: its license, the MPL 2.0, does not allow it.

```
iverilog -g2012 -o dut.vvp sumac_wrap.v <sources>
vvp -N -M <dir> -m sumac_vpi dut.vvp +sumac_fd=<inherited socket> +sumac_ports=<list of ports>
```

### 3.2 The main-loop problem

`vvp_run` / `vvp` owns the loop. The VPI module regains control only in callbacks, so it **blocks inside a callback** waiting for the next kernel command:

- Subprocess: block on `read()` of the socket. No extra threads.
- In-process: run `vvp_run` on a dedicated thread and use a two-party rendezvous (channel or condition variables), or a stackful coroutine with its own stack (at least 1 MiB, the size ngspice uses for its Windows fiber [V]). Block `SIGINT`, `SIGFPE` and friends on that thread as `cr_safety()` does.

### 3.3 Callbacks

| Callback | Use |
|---|---|
| `cbStartOfSimulation` | handshake, look up ports, register value-change callbacks |
| `cbAtStartOfSimTime` | "stop at time `limit`": fires when time has reached `limit`, before anything else happens there |
| `cbAfterDelay` | not used: it fires among the model's own events of that moment. A model that reads an input at the very time at which it is handed over could still see the value before [T] |
| `cbReadWriteSynch` | after the slot's active, inactive and nonblocking queues are empty (`vvp/schedule.cc`, `schedule_simulate`) [V]; report outputs and accept inputs here |
| `cbValueChange` | detect output changes; with `vpiVectorVal` |
| `cbReadOnlySynch` | never block here: writing at the current time is not allowed |
| `cbNextSimTime` | fires on entry to a new slot before its events [V]. Not used: time has already moved, so an earlier input could not be inserted |
| `cbEndOfSimulation` | report `$finish` |

There is **no next-event query**: Icarus 13 `vpi_user.h` does not define `vpiTimeQueue` [V]. Icarus is therefore a blind engine.

Observed [V] (pipe-driven VPI module, Icarus 13): `vpi_put_value(..., vpiNoDelay)` in a `cbAfterDelay` callback does not show dependent logic updated on return; the result of a nonblocking assignment is visible at the following `cbReadWriteSynch`. `cbValueChange` fires at time 0 for initialization. `vpi_get_time(vpiSimTime)` counts precision units; `vpi_get(vpiTimeUnit, NULL)` returns the precision (-12 with `timescale 1ns/1ps`), while `vpi_get(vpiTimeUnit, top)` returns -9. Use `vpiTimePrecision` with a `NULL` handle.

### 3.4 State machine of `sumac_vpi` [D]

Blocking points are only in `cbStartOfSimulation`, `cbAtStartOfSimTime` and `cbReadWriteSynch`.

```
command loop (runs inside whichever callback is current, at sim time `now`):
  START(inputs):                          # in cbStartOfSimulation
      as EXCHANGE at time 0, but the reply gives the value of every output
  ADVANCE(limit):
      if limit <= now: reply RESULT(tick=now, no changes); continue
      mode = RUNNING; register cbAtStartOfSimTime(limit); return
  EXCHANGE(t, inputs):                    # t >= now
      if t > now: mode = JUMPING; remember inputs; register cbAtStartOfSimTime(t); return
      put inputs; register cbReadWriteSynch(0); mode = SETTLING; return

cbValueChange(output):
      record {bit, value}; if mode == RUNNING and no rwsync pending: register cbReadWriteSynch(0)
cbAtStartOfSimTime:
      if mode == RUNNING: reply RESULT(tick=now, changes=[]); command loop
      if mode == JUMPING: put inputs; register cbReadWriteSynch(0); mode = SETTLING
cbReadWriteSynch:
      if mode == RUNNING and changes empty: return
      reply RESULT(tick=now, changes); clear; command loop
```

Rules [D]:

- A second `cbValueChange` after the read-write callback re-registers it; iterate until quiet.
- Do not write DUT ports directly. Generate a wrapper `sumac_wrap.v` with a `reg` per input and a `wire` per output, so a put is never overridden by a driver. (ngspice's shim writes the port's same-named object and calls that an assumption, `vpi.c:302-307`.)
- `$stop` must not enter the interactive prompt: run `vvp -N`, which also makes it a failure.
- Only one `cbAtStartOfSimTime` is pending at a time. If the next command asks for the same moment, it stays: a removed callback remains in the queue of `vvp` until its time, and a model with many output changes before a distant limit would pile them up.

---

## 4. Synchronization protocol

Implemented in `crates/sumac-cosim`, except for 4.11. Section 4.12 lists what building it has changed in this protocol, and why.

### 4.1 Time

- `Tick = u64`, 1 tick = 1 fs, `NEVER = u64::MAX`. [D]
- Analog time is `f64` seconds. `seconds(t) = t as f64 / 1e15`; `tick_at(x)` is the tick **nearest** to `x`. The two are exact inverses up to 8 s. [T] Beyond 8 s neighboring femtoseconds are the same `f64`, so longer runs are refused.
- Do not multiply by `1e-15`: that constant is not exactly a femtosecond. With `t * 1e-15` one way and `ceil(x * 1e15 - 1e-3)` the other, 8 % of the ticks up to 8 s come back as a different one, the first at 8.3 ms. [V]
- An analog time counts as the same moment as the nearest tick. That is wrong by 0.5 fs at most. Rounding up looks safer but is not: `3 * 1e-9` lies slightly above `3e-9` in double precision, and an engine that counts picoseconds would hear of it a whole picosecond late.
- The solver may take steps shorter than a femtosecond, so several committed steps can lie within one tick. To the engines they are one moment, at which they may be called several times.
- Each engine declares its unit of time `tau` in ticks. All times it is given or returns are multiples of `tau`; inputs and limits are rounded **up** to one. Warn if `tau > ttol`.

### 4.2 Engines and slots

An engine works through *slots*: the moments at which something happens in it. Within a slot it settles completely. Its time never decreases.

| Class | Capability | Engines |
|---|---|---|
| Lookahead | `next_event` is the next slot still to be executed if no input changes. It may be too early, never too late | Verilator, SystemC, Python |
| Blind | cannot say; must be run to find out | Icarus, generic VPI (see section 5) |

`next_event` is returned with every call result. It may only decrease because of an input, and never below that input's time.

Primitives:

- `start(inputs)`: execute the slot at time 0 with these values on all inputs. They have been there all along, so this is not a signal edge. Returns the value of **every** output.
- `advance(limit)`: execute slots `< limit`, in order; stop **after** the first one in which an output changed. Returns the tick of that slot, or `limit`, and the changes. A blind engine may stop within the slot at `limit` itself and report changes there. Our VPI module does not need this any more (3.3), others may.
- `exchange(t, inputs)`: precondition `now <= t` and no unexecuted slot `< t`. Apply inputs at `t` and execute slot `t` completely, including what the model itself had planned for it. Returns the changes. Callable repeatedly at the same `t` (delta cycles).
- `finish()`: the simulation is over.

The kernel checks every result: the tick lies within the request and is a multiple of `tau`; so is `next_event`, which is not over; an engine that has announced an event changes no output before it, and does not end the simulation before it; only existing outputs change, to values of their kind; after `start` every connected output is known; nothing stops without a cause; no engine reports more than 1000 changes in a row without its time moving on. A violation ends the simulation with the name of the engine and the time. [T]

### 4.3 A2D: thresholds, hysteresis, tolerance

Per digital input bit: `v_il <= v_ih`, state `s` in `{0, 1, X}`, `v = v(node) - v(ref)`. Thresholds count from a low rail (0) to a high rail (1). Rails may be circuit nodes, so thresholds such as `0.3` and `0.7` follow the supply even within a step.

```
over_high = v - (low + v_ih (high - low))      over_low = v - (low + v_il (high - low))

s = 1         if over_high >= 0 and over_low > 0
s = 0         if over_low <= 0 and over_high < 0
s unchanged   otherwise
```

Usually the second condition of each line answers itself. It decides when `v_il == v_ih` and the voltage is exactly there, and while the supply is zero or reversed, as before power-up: the input keeps its state instead of toggling at every step. [T] `v_il == v_ih` is allowed, but chatters; warn. `X` exists only before the first crossing and only for engines that know it.

**Where a step ends.** An engine can be told of a crossing only at a committed time. So a step that changes a comparator has to end at the crossing, late by `ttol` at most. Default 10 fs, minimum 1 fs. [D]

The search solves the step again, always from the committed time `T`:

```
clear  = T        # a step that ends here contains no crossing
beyond = none     # a step that ends here does
repeat:
    for each comparator that the step [T, t1] changes:
        t*       = first root of its course within the step, but not before `clear`
        earliest = t* - (t1 - t*) / 4
        landed   if t1 - earliest <= ttol, or if its engine has no unit of time in [earliest, t1)
        else aim at t* + min(ttol/2, ttol - tau), rounded up to a multiple of tau; beyond = t1
    for each comparator whose voltage passes a threshold by more than `vntol` and comes back within the step:
        aim at the furthest point
    for each comparator whose supply changes its sign within the step:
        aim at that moment, and leave its thresholds for later
    if nothing has an aim: accept the step
    if a step that was asked for ends short of its crossing: clear = t1, aim at where the course will get there
    if the solver itself chose to end the step earlier, before any crossing: accept it, the next step goes on
    of several aims, take the one with the earliest t*
    after 8 attempts, or if the aim is not between `clear` and `beyond`: halve that interval instead
    if no tick is left in between: end at `beyond`
```

- The *course* is the parabola through both ends of the step and a third point. That is the end of an earlier attempt at the same step, which lies on the same curve and usually close to the crossing; or, in the first attempt and if the earlier one ended so close to this one that rounding would decide about the curvature, the middle of the integrator's interpolant.
- A near miss is **not** committed. It would leave two points femtoseconds apart in the history of the integrator, whose difference is mostly rounding error.
- `t*` is an estimate; only the voltage at `t1` is known. `earliest` allows the estimate to be wrong by a quarter of its distance from `t1`. Without it, steps were accepted that ended later than `ttol` after the true crossing. [V]
- **Every** comparator has to agree with the end of the step. Engines have different units: a step that is good enough for a coarse one may be picoseconds too long for another. [V]
- When a supply changes its sign, the thresholds that follow it meet and change places. A voltage that is between them before and after may have passed both in between, and the input has changed. So the step ends at that moment first. Up to there, one of the two decides alone. Without this rule the change was lost if the step was long enough. [T] A supply that dips through zero and is back before the end of the step has no rule of its own.
- The interval between `clear` and `beyond` consists of whole ticks and shrinks, so the search ends.
- Because an analog time counts as the nearest tick, a step may end half a femtosecond later than `ttol` allows.

All comparators past their threshold at the accepted `t1` change at the same tick. For an engine with a coarse unit the step may have ended long after the crossings. It is told of them in the order in which they happened, in successive calls; closer to each other than `ttol` they are one moment. [T] Without that, a flip-flop in an engine that counts nanoseconds sampled data that came 0.3 ns after the clock. [V]

Measured on 195 crossings of a sine source of 97 MHz, whose voltage is known exactly [V]:

| `ttol` | steps of 1/100 period: late by | repeated solutions | steps of 1/12 period: late by | repeated solutions |
|---|---|---|---|---|
| 1 fs | 0 to 1.0 fs | 2.5 | 0 to 1.0 fs | 3.3 to 3.4 |
| 10 fs | 4.5 to 5.5 fs | 2.0 | 4.6 to 5.7 fs | 3.0 |
| 100 fs | 62 to 74 fs | 1.0 | 42 to 51 fs | 3.0 |
| 1 ps | 512 to 525 fs | 1.0 | 253 to 596 fs | 2.0 |

For the jitter of a PLL only the spread of the delay counts. At the default of 10 fs that is about one tick. With coarse tolerances and long, uneven steps it can be half of `ttol`: with an RC load at the same source, 0.2 to 51 fs at 100 fs. The error of the solver comes on top: it moves the crossing by the voltage error divided by the slope.

A pulse that the parabola does not show is still missed; `hmax` and breakpoints on known sources are the protection.

### 4.4 D2A: finite edges

A digital output never produces a step discontinuity. Position `alpha` between the rails; at change tick `ts`, plus an optional delay:

```
alpha_a = alpha(ts)                                  # current value, possibly mid-ramp
alpha_b = 1 (logic 1), 0 (logic 0), 0.5 (X), or the value of a real output
T       = max(T_min, T_edge * |alpha_b - alpha_a|)   # logic: constant slope; T_edge = t_rise or t_fall
T       = max(T_min, T_edge)                         # real: constant time
alpha(t) = alpha_a + (alpha_b - alpha_a) * clamp((t - ts)/T, 0, 1)
v_src(t) = v_low(t) + alpha(t) * (v_high(t) - v_low(t))         # behind r_on
```

- `T_min = 1 ps` default, never 0.
- `v_high` and `v_low` may be circuit nodes. The load current then comes from them: `alpha i` from the high one, the rest from the low one. Nothing flows from rail to rail. [T]
- `Z` needs an off resistance `r_off`. The resistance moves between `r_on` and `r_off` within `max(t_rise, t_fall)`, evenly on a **logarithmic** scale. An output that is released has no edge to show, so it takes a new level at once, long before it takes hold. With a conductance that moves in a straight line it took hold with the old level and pulled a bus from 1.0 V to 0.89 V against 10 kohm. [V]
- With `r_on = 0` and constant rails the output is an ideal voltage source. In all other cases the output resistance has thermal noise.
- Of several changes of one output at one tick only the last counts. If it takes the others back, an edge already under way goes on as if nothing had happened. This has to hold across requests too: an engine without lookahead may report the second change after the edge for the first one has been started. [T]
- Breakpoints at `ts` and `ts + T`. After each the solver starts afresh, as after any corner of a source.
- A change during a ramp starts a new ramp from the present `alpha`, with the same slope. The old one never gets to its end, so there is no breakpoint any more. [T] As long as the kernel counted on a fresh start of the solver there, which did not come, the steps after it were far too long: up to 10 V across a diode, with no message. [V]

Because `alpha` is continuous at `ts`, the solution already committed at `ts` stays valid: no re-solve at `ts`.

### 4.5 The step algorithm [D]

Sync mode per engine:

- **Speculative** (default): the engine's internal events do not constrain the analog step. The engine is run after the candidate solve.
- **Breakpoint**: the engine's `next_event` is an analog breakpoint. Mandatory for engines with `real` inputs or analog probes (values must be those at the event time). Lookahead engines only.

Blind engines with `real` inputs require a declared sampling schedule, which the kernel turns into breakpoints.

*Effects* are output changes on their way to a D2A: tick of the change plus delay. *Wake* of an engine is the earliest of its `next_event`, the inputs waiting for it, and its next sample. `T` is the committed time, `event` the earliest of all effects, the wakes of the engines that need the analog side (breakpoint mode or samples), and the end of the simulation.

```
loop until T is the end:
  solve a step from T that ends at `event` or before     # error control and corners of sources are the solver's own
  shorten it to the first crossing (4.3); t1 = its end

  kd = run_digital(tick(t1))                             # 4.6; engines only ever see this
  if kd < tick(t1):                                      # something concerns the analog side earlier
      discard the step
      settle(T); start the edges due at T                # a blind engine shows only now what it does at T itself
      continue                                           # `event` is now kd, or later by the delay of the output
  commit t1; T = t1
  comparators look at the committed solution; what changes is handed over at tick(T)
  settle(T)                                              # 4.7
  start the edges due at T
```

After a discarded step the engines are ahead of `T`, by less than the step that was discarded. The solver may need several steps to follow; each is an ordinary step. An input that an engine should have had before the time it has already reached is handed over as soon as possible, and counted: `late_events += 1`, `max_lateness`. With at most one blind engine this can occur only if the shorter solution crosses a threshold earlier than the longer one did. Report it, never hide it: the first one also gives a warning. [T] It did not occur in 640 000 random simulations with 12.6 million crossings, nor in 700 000 others with an independent set of engines. [V] It takes a signal that the first solution shows completely wrong. The wave of an analog source is no cause of that: no step is longer than the wave allows (`Drive::straight`), so a threshold that it passes by more than a part of its amplitude (2.4 % at `reltol` 1e-3) is seen in the step in which it happens. A wave that the circuit makes can be. A behavioural source that made one of 1 GHz out of a ramp, in steps of 10 ns, was late by 217 ps. [V]

**Steps of very different length.** The solver predicts each step from the last three points and judges it by how well that went. Steps that others have ended upset this, so the kernel follows three rules: [T]

- If one of the last two steps is shorter than a hundredth of the step that probably follows, the solver starts afresh, as after a corner. What it would see between two points femtoseconds apart is mostly what its iteration has left unfinished, and a step of ordinary length magnifies that. Without this rule, crossings 20 fs apart turned 0.6 V across a diode into 5 V, with no message. [V]
- The first step after such a start is at most a quarter of an ordinary one. So is the first step after a corner, if the steps before it were ended from outside. Corners are the starts and ends of edges, and those in the waveforms of analog sources. Nobody controls the error of that step. The solver takes a tenth of what it thinks possible, but that grows 2.5-fold with every step that is ended from outside. Where the next corner is near, as at the start of an edge, its own first step is a tenth of the way there and needs no limit.
- After any other step that was ended from outside, the next one is at most 2.5 times as long, which is what the solver allows itself. Without this rule it followed the slope of the last short step a thousand times as far: up to 8 V across a diode, with no message. [V]

An event and a corner in the same tick are one moment, and the step ends at the corner. To the solver two corners are one moment if they are closer together than 9e-13 of the time that has passed (in the first hundredth of a run: of that hundredth): after a second, the start and the end of an edge of 0.5 ps. So the kernel ends a step at every corner it knows of, and has the solver start afresh there. [T] A solver that nobody interferes with takes the same steps as alone, bit for bit. [T]

What this was worth with the engine of 2026-12-22, at the default tolerance and compared to that engine alone [V]:

| Circuits | with the rules | without |
|---|---|---|
| 1509 random ones with diodes, comparators only watch: went wrong | 27 | 85 |
| the same with bursts of samples: went wrong | 29 | 163 |
| 1599 driven by a digital output instead of an equal analog source: went wrong | 8 | 16 |
| RC with a diode, 3780 patterns of samples around an edge: worst error | 40 mV | 5.3 V |
| the same without the diode: worst error | 7 mV | 128 mV |

"Wrong" is a run that fails, or whose error is more than 20 mV and three times that of the engine alone. If nothing but the longest step is changed, by 3 %, 21 of the first 1509 go wrong, so little is left that co-simulation adds. At a tolerance of 1e-4 it was 1 run of 8000. In the last two rows the engine alone is wrong by 17 mV and 3 mV. The rules are no gain everywhere: with the diode, one pattern in ten has more than 1.7 times the error of the engine alone, and without the rules more than 1.2 times.

If the solver cannot reach a time that has been granted, **abort**. There is no recovery: the digital side cannot go back. The message says how far the engines are.

### 4.6 `run_digital(limit)`: interleaving engines

```
run_digital(limit) -> tick:
  loop:
    target = min(limit, event)
    t = min wake of the engines that do not need the analog side     # NEVER if none
    if the blind engine B stands before min(t, target):
        B.advance(min(t, target)); pass on what changed; continue
    if t >= target: return target
    until = min(target, wake of all other engines, place of B)
    if one engine alone has its own event at t, no input before `until`, and until > t:
        E.advance(until); pass on what changed
    else:
        settle(t), without the engines that need the analog side,
                   and only until a change concerns the circuit at t     # 4.7
```

Passing on a change turns it into an effect, or into an input of another engine at the same tick. Only effects and engines that need the analog side end the step; a change on a net between two speculative engines does not concern the solver.

No engine is ever run past a time at which another one may still change something. This is why a lookahead engine may not advance beyond the place of a blind one: the blind engine has not finished the slot in which it stands.

With **two or more blind engines** this is impossible: each would have to run first. Options, in order of preference [D]:

1. Merge their sources into one `vvp` process.
2. Accept a quantum `Q`: blind engines may run ahead of each other by up to `Q`. Inputs can then be late by up to `Q` plus one unit of the engine, which is counted. [T] Inputs that wait for one engine can then be due at different times, so each keeps its own.

Refuse to run with two blind engines unless `Q` is set.

### 4.7 Simultaneous events and delta cycles

What an engine has planned for a tick itself, it does before it hears of what **other engines** change at this very tick. This holds for all engines, whatever their kind: first all of them execute their own events with the inputs they had before, then they see each other's changes. So a shift register that is spread over two engines with their own clocks works like one in a single engine. [T] Crossings, readings, and changes that a coarse unit has held up are no answer to anything that happens at that tick either, so they come first too. [T]

What an engine does at a tick is often known before that: a blind one stops behind its change, and in speculative mode all are ahead of the circuit. Such a change waits until everything that comes first is done. And as soon as a change concerns the circuit, the rounds at that tick stop until the analog step to it has been taken, because that may bring a crossing. Without this, data that followed a crossing through another engine came to a flip-flop after a clock of the same tick in speculative mode, but together with it in breakpoint mode. [T]

One case remains. If the circuit is concerned only by a later round, by an answer, the engines have acted before the crossing is known, and it comes after them. That is within what a crossing may be late (4.3): one that is less than the tolerance away from an event may count before it or after it. [V]

A blind engine cannot say whether it has planned something. If it is wired to other engines, it is asked by an `exchange` without inputs. Without this rule it heard of the others in the same call, and the shift register lost a stage as soon as one of its engines was blind. [V]

All changes that reach an engine at one tick, and in one round, are delivered in **one** `exchange`. If the unit of the engine is so coarse that they happened at different times, they are delivered in successive calls, in their order; so are two changes of one input. [T]

Because a digital model cannot infer setup/hold order from an equal timestamp, each input port has a `phase` (default 0): phases are applied as successive `exchange` calls at the same tick, lowest first. Put data in phase 0 and clocks in phase 1 for "data wins"; reverse for "clock samples old data". Emit a diagnostic when ports of different phases change at the same tick. A reading is no event, so one that comes with a clock is no race. [T]

```
settle(t):
  for n in 0 .. 1000 + number of wires between engines:
      own events: an engine has one at t, or may have one:
          a blind engine that has not executed the slot at t and is wired to others, or t is the end
      first = there are own events, or inputs due that are not changes by engines at t
      for each engine with an own event, or with inputs due:
          changes += E.exchange(t, the inputs due; if `first`, without those that engines have changed at t)
      if there was none: return
      pass on all changes                       # to effects, and to inputs for the next round
      if the solution at t is not known yet, and a change concerns the circuit at t: return
  error "never settle at t", list the nets that still change
```

Without a loop a change takes one round per wire at most to get everywhere, so only loops reach the limit. A limit of 1000 alone refused longer chains. [T]

**The end.** The slot at the stop time belongs to the simulation. A lookahead engine has announced what it does there; a blind one stands before it and has to be asked. [T] The same holds if an engine ends the simulation: what others do at that very tick still counts, what they have done beyond it, with a coarse unit or a quantum, does not. [T]

Edges start once, after the loop, so that a glitch of zero width has no effect on the circuit. 4.4 says what happens if the loop runs a second time at the same tick.

Loops **inside** an engine are the engine's job. Verilator settles in `eval()` and gives up after a number of iterations. By default that ends the whole process; the shim turns it into an error of the engine. [T]

Loops **through analog** cannot be zero-delay: a D2A change at `ts` leaves the solution at `ts` unchanged, so any crossing it causes is at `t > ts`. A loop that is nearly so (Zeno-like) turns round as fast as crossings can be told apart. Error if a comparator changes more than 100 times in a row at intervals that average less than `max(2 ttol, T_min/10)`: by default 0.1 ps, a tenth of the fastest edge. [T]

### 4.8 No D2A event lands in the analog past

Assumptions, each checked at run time as far as a result can show it:

- **A1** An engine's time never decreases, and it reports changes with the tick at which they happen.
- **A2** For a lookahead engine nothing happens before `next_event` without an input, and an input at `t` causes nothing before `t`. An output that changes before the announced event is noticed and refused. [T]
- **A3** The kernel commits a step that ends at tick `T1` only if `run_digital(T1)` has returned `T1`.

**Invariant I(T)**: when a step that ends at tick `T` has been committed, every effect not yet applied, and every change any engine will ever report, has a tick `>= T`.

- Base: `T = 0`, trivially true.
- `run_digital(T1)` returns `T1` only with `target = T1` and `t >= target`. By the definition of `target` and `t`:
  - every effect lies at `T1` or later;
  - every lookahead engine has its wake at `T1` or later, whether it needs the analog side (part of `event`) or not (part of `t`). The wake covers its own events and the inputs waiting for it, so by A2 all its changes will be at `T1` or later;
  - every blind engine stands at `T1` or later, or the loop would have gone on, so by A1 its changes will be at `T1` or later. This holds with a quantum too, because the loop ends only when all have arrived.
- Inputs that arise later come from crossings, which are handed over at the committed tick, or from changes of other engines, which lie at `T1` or later as just shown. By A2 they cause nothing before `T1`.
- Units: an engine with `tau > 1` is run to the next multiple of `tau`, `T1'`. Between `T1` and there it has no slot. A blind engine that stops within slots may have executed the one at `T1'` already. What it has changed there has the tick `T1'`, which is not before `T1`; an input that arises at `T1` reaches it at `T1'` too, in a further call.
- The end: an engine that ends the simulation at `t` moves the end of it to `t`, which is part of `event`. So a step that goes further is discarded like any other. By A1 and A2, `t` is not before the committed time.

An effect at tick `ts` starts its ramp at the committed time if that lies in tick `ts`, and otherwise ends a later step there exactly (4.5). The ramp changes the circuit only after its start, and none of that is committed. QED.

The proof covers D2A only. A2D lateness has three sources: `max(ttol, tau)` from the search (4.3), and the two that are counted (4.5 shorter solution, 4.6 quantum).

The invariant says nothing about corners of the circuit's waveforms: that the solver starts afresh where a ramp starts or ends is a duty of its own (4.4, 4.5).

The kernel asserts `ts >= T` for every change, in release builds too, and stops if it is violated. The tests run random circuits against engines with adversarial schedules (blind and lookahead, coarse and fine units, early `next_event`, bursts within one tick, changes taken back at the same tick, silent slots) and recompute every edge, every crossing and every handed-over value independently. A second set (`tests/reference.rs`) works the other way round: a small simulator of its own computes from the rules above, for circuits of straight lines, what every signal has to do, and all kinds of engines have to do just that. [T]

### 4.9 Digital-only stretches

Speculative mode already fast-forwards: digital events that change no output run inside one analog step, however many there are, with no analog solve. The analog result with 15 such events between any two output changes is the same, bit for bit, as without them. [T] A purely digital run still takes the largest steps the solver is allowed, with one `advance` for each if one engine is alone. Clocks generated inside HDL never become analog breakpoints unless they change a bridged output.

The cost of speculation is one discarded analog solve per digital output change that was not predicted. Two ways to avoid it:

- For an engine whose every event changes an output (a clock generator), breakpoint mode. Make it selectable; default speculative. [D]
- A delay on the output. If it is longer than the analog step, the change is known before the solver gets there, and nothing is discarded. [T]

### 4.10 Initialization and DC operating point

1. `start()` every engine with each input's `initial` value (`0` by default; engines supporting X may get `X`). This runs `initial` blocks.
2. Let the engines settle among themselves. Give the D2A sources the values of the outputs as if they had always had them: no ramps, and delays do not count.
3. Solve DC. With `UIC` take the initial conditions instead.
4. Evaluate comparators; between the thresholds **keep the previous value**. A `real` input changes only if it differs by more than the tolerance of the solver.
5. If an input changed, go to 2. End when no input or no output changes any more.
6. Limit: one turn per comparator plus 20, or plus 100 if `real` inputs or probes are involved. In a chain without feedback every turn settles at least one more comparator, so only loops use the rest; loops through real numbers approach their solution step by step.
7. If that is not enough, the same number of turns again, in which only one comparator changes at a time. The two halves of a latch that always change together never agree; one after the other, the first decides for both. [T] Then error, with the list of what still changes, and a hint at `UIC` (a ring through the bridge has no DC solution). [T]

Engines that are wired to each other may never settle in step 2 because what they know of the analog side is still wrong. Then the ones in the loop are started afresh one after the other, each with its present inputs, which settles a latch. If that does not help either, the search goes on all the same. It ends with "never settle at 0" only when nothing new comes from the analog side. [T]

An engine may also end the simulation because of a wrong guess. Only one that still does so when it is started with its final inputs counts. [T]

The search takes one state of a latch and does not go back. If something behind it has no state with that one, or if a loop has a state that alternating does not lead to, the circuit is refused although it has a state.

With `UIC` the solver's first point is the state just after time 0: capacitors and coils have what was given, and a supply has its voltage (`architecture.md`, "The engine's contract"). The digital side starts from there, so that an input that rests at 1 sees no edge. [T]

**Hazard**: each turn at time 0 is a real edge to the digital model; a flip-flop can be clocked by the search. Therefore restart each resettable engine that has seen one, with the values found as its initial values. If that changes its outputs, search on from there. Other engines may see edges by this, so repeat until none has seen an edge since it was started. Once is not enough: in a ripple counter, restarting the first stage clocks the second. [T] The limit is the number of turns plus the number of engines, because a counter of directly wired stages, listed from the last to the first, puts only one right each time. [T] Races and warnings of the search do not count. [T]

An engine that cannot be restarted (SystemC in process), or whose outputs never agree with the inputs they lead to, keeps its state, and a warning names it. [T]

Outputs that differ from the operating point by less than the solver's tolerance start as ordinary edges at time 0.

ngspice does the same alternation (`EVTop`, `xspice/evt/evtop.c`) without the reset. [V]

### 4.11 Checkpoint and restart

**Not implemented.** It needs an analog engine that can save and restore the middle of a transient analysis. What exists is the part of the digital engines: `save` and `restore` in both interfaces, which the loader passes on. [T]

| Engine | Native save/restore |
|---|---|
| Verilator without `--timing` | `--savable` [V] |
| Verilator with `--timing` | none (option conflict) [V] |
| Icarus subprocess | none usable [U] |
| SystemC | none [U] |
| Python | only if the model implements `save`/`restore` |

Portable method [D]: the kernel logs every `exchange` as `(tick, phase, changes)`. Restart = recreate the engine and replay the log, ignoring outputs except to compare them. This is deterministic only if the model is (fixed random seed, no wall-clock or file-state dependence). Cost is pure digital simulation time. A checkpoint is valid only at a committed time that no engine has passed. The same mechanism serves parameter sweeps that share a prefix.

### 4.12 What building it has changed

The first version of this section had these gaps. They are listed because each of them looks right at first.

| First version | What was wrong | Now |
|---|---|---|
| `t * 1e-15` and `ceil(x*1e15 - 1e-3)`, range 18 446 s | from 8 ms on, some ticks change on the way there and back, which for a coarse engine is a whole unit; femtoseconds merge beyond 8 s | 4.1 |
| A step that just misses the crossing is committed | leaves points femtoseconds apart in the integrator's history | search from `T` (4.3) |
| Landed if `t1 - t* <= ttol`, for the earliest crossing | `t*` is only an estimate; other comparators were not asked. A random test found a crossing 1.7 ps late | `earliest`, and all must agree (4.3) |
| D2A ramps start at `T` when something changes "at T" | with `tau > 1` the change lies after `T` | effects have a tick of their own (4.5) |
| Inputs are delivered at `max(T, now_E)` in one `exchange` | with a quantum, two inputs can be due at different times | each waits by itself (4.6) |
| `run_digital` returns whenever anything changes | changes on purely digital nets cut the analog step for nothing | only what concerns the solver ends a step (4.6) |
| `exchange(t, [])` for every event of a lookahead engine | one call per event, against rule 2 in 8.2 | `advance` when an engine is alone (4.6) |
| The conductance of a `Z` output moves in a straight line | the output takes hold with the old level | logarithmic resistance (4.4) |
| `start` returns changes like any other call | the kernel cannot know an output that did not change | all outputs (4.2) |
| 20 turns for the initial state, then one restart | a chain of more than 20 comparators needs more; a ripple counter is clocked by the restart | 4.10 |
| Chatter: 100 changes within `1000 ttol` | at `ttol = 1 ps` an honest 100 GHz clock was an error | tied to the edges as well (4.7) |
| Nothing said about what steps of very different length do to the solver | it extrapolates from points femtoseconds apart, or a short step a thousandfold; 5 V and 8 V across a diode, silently | three rules for the step that follows (4.5) |
| "A glitch of zero width has no effect", because edges start after the loop | an engine without lookahead can take a change back in a second loop at the same tick; the edge under way began anew and ended late | only the last change of a tick counts, across loops (4.4) |
| Nothing said about supplies at zero, ties, `Z` into a two-state engine, endless changes at one tick | | 4.2, 4.3; a two-state engine must be told what to see instead of `X` and `Z` |
| The end of every ramp is a breakpoint | a ramp that is interrupted has no end; 10 V across a diode, silently | 4.4 |
| `cbAfterDelay` stops the Verilog simulator at `limit` | it fires among the events of that moment, so the model may read an input before it is there; Icarus and Verilator gave different results | `cbAtStartOfSimTime` (3.3) |
| In each round every engine gets what is waiting for it | whether it heard of a change before or after its own event or a crossing at that tick depended on the kinds of the engines, and on what others were doing | what is no answer to that tick comes first (4.7) |
| Inputs that are due in one unit of an engine arrive together | a clock and data 0.3 ns after it became one moment for an engine that counts nanoseconds | in their order (4.3, 4.7) |
| The simulation is over when the analog side has got there | a blind engine was never asked for its slot at the end | 4.7 |
| Two thresholds, two crossings | where a supply changes its sign, a voltage can pass both between two moments that look alike | the step ends there (4.3) |
| The search at time 0 only has to find a state | on the way there, an engine may end the simulation, or a loop of engines never settle; two halves of a latch may change together for ever | 4.10 |

---

## 5. Commercial simulators through VPI

One generic VPI module (`sumac_vpi`, the same state machine as 3.4) plus a transport. It exists for Icarus, in `cosim/icarus`, with a socket. No commercial simulator has been tried.

**Loading** (from cocotb's makefiles and docs): Xcelium `-loadvpi` / `-loadvpisim` with `-access +rwc`; VCS `+vpi -load <lib>:<entry>` with `-debug_access+all` or a `-P pli.tab` granting `rw,wn`; Riviera `-pli`; Questa `-pli`. [V for the flags as cocotb uses them; not tested against any commercial tool]
Vivado XSIM: drive it through its XSI C API instead; whether it supports VPI was not determined. [U]

**The module needs:**

- `vlog_startup_routines[]`, and a named bootstrap entry for tools that take `lib:entry`.
- Only IEEE-standard calls: `vpi_register_cb` with the reasons in 3.3, `vpi_remove_cb`, `vpi_handle_by_name`, `vpi_iterate(vpiPort)`, `vpi_get`, `vpi_get_str`, `vpi_get_time(vpiSimTime)`, `vpi_get_value`/`vpi_put_value` (`vpiVectorVal`, `vpiRealVal`, `vpiNoDelay`), `vpi_control(vpiFinish)`, `vpi_free_object`.
- Access enabled on the wrapper signals (tools optimize signals away otherwise).
- Time: `vpi_get(vpiTimePrecision, NULL)`; convert to fs; reject precision finer than 1 fs.
- Do not assume `cbReadWriteSynch` fires once per slot: commercial schedulers may run further deltas after it; the re-register loop handles this. [U]
- Optionally use `vpi_iterate(vpiTimeQueue, NULL)` (IEEE 1364) to obtain the next event time and upgrade to lookahead. Probe at start-up; support varies and was not tested. [U]
- Build against the simulator's own `vpi_user.h`, not Icarus's GPL copy. [D]
- cocotb may be loaded next to `sumac_vpi` to supply a Python testbench in the same simulator. [U]

**Transport [D]**: Unix domain socket by default (works for any tool, and for remote hosts over TCP); shared memory ring as an option.

Wire format, little endian:

```
header: u32 magic 'FCS1', u16 version, u16 type, u32 payload_len
HELLO    (sim->kernel)  abi, precision_fs u64, caps u32, ports[]{name, dir, kind, width, phase}
WATCH    (k->s)         n u32, ids[n]u32                 # no reply
START    (k->s)         n u32, changes[n]                # slot 0; the RESULT gives every output
ADVANCE  (k->s)         limit u64
EXCHANGE (k->s)         t u64, n u32, changes[n]{id u32, value u32, real f64}
RESULT   (s->k)         status u32, tick u64, next_event u64, n u32, changes[n]
FINISH   (k->s)
ERROR    (either)       utf-8 message
```

Each command but `WATCH` gets exactly one `RESULT`. A dead peer (EOF) or a configurable timeout is a simulation error.

---

## 6. SystemC

`cosim/systemc/sumac_sc.h` follows this section, but nobody has had SystemC installed for it. The header has been compiled against stand-in declarations, and never run.

**Facts [V]** (source of `accellera-official/systemc`, `src/sysc/kernel/`):

- License: Apache-2.0 (`LICENSE`).
- `sc_start(d, SC_RUN_TO_TIME)` runs and then sets time to `entry + d`, unless paused or stopped. `SC_RUN_TO_TIME` is the default.
- Events **at** the end time are triggered but their processes are not run ("hold off on the delta for the until_t time", `sc_simcontext::simulate`). `sc_pending_activity_at_current_time()` is then true; `sc_start(SC_ZERO_TIME)` runs **one** delta cycle.
- `sc_time_to_pending_activity(ctx)` returns a **relative** time: 0 if activity now, else `next - sc_time_stamp()`; with nothing pending it is `sc_time::max() - now`.
- `sc_pause()` returns control after the current delta cycle; time is not advanced to the end.
- One global simulation context (`sc_curr_simcontext`, not thread-local). After `sc_stop()` a further `sc_start` is an error. Not thread-safe (Verilator's guide states the same).

Mapping [D]:

```cpp
next_event(): auto d = sc_time_to_pending_activity(sc_get_curr_simcontext());
              return d == sc_max_time() - sc_time_stamp() ? NEVER : now + d;
advance(limit): while (next_event() < limit) {
                   t = next_event();
                   sc_start(t - now, SC_RUN_TO_TIME);          // events triggered, not run
                   while (sc_pending_activity_at_current_time()) sc_start(SC_ZERO_TIME);
                   if (outputs_changed()) return t;
                 }
                 return limit;                                  // leave sc time where it is
exchange(t, in): if (t > now) sc_start(t - now, SC_RUN_TO_TIME);
                 write sc_signals;
                 do sc_start(SC_ZERO_TIME); while (sc_pending_activity_at_current_time());
```

The `sc_start` at the current time when nothing is pending may emit the "no activity" warning; suppress that report id.

- **One kernel per process**: all SystemC instances are elaborated into the same kernel before the first `sc_start`, and the shim presents them as **one** engine with a merged port list. No dynamic re-elaboration, so no in-process reset: the DC reset (4.10), sweeps and replay need a subprocess (same wire protocol as section 5). [D]
- All SystemC calls come from one thread.
- The user's model is compiled with a Sumac shim providing `extern "C" void sumac_sc_build(fc_builder*)`; there is no `sc_main`. The shim must provide whatever `sc_main`/`sc_elab_and_sim` symbols the SystemC library requires at link. [U]
- Set `sc_set_time_resolution(1, SC_FS)` before any time object is created; `sc_time` is a 64-bit count, so about 5 hours of range. [U]
- Verilator `--sc` output is just another SystemC module; prefer `--cc` for Sumac. [D]

---

## 7. Python

`cosim/python` runs models within the process, with `ctypes` on top of the C interface instead of PyO3. Arrays and the subprocess do not exist yet.

**In-process** (PyO3 embedding, or Sumac itself imported as a Python module):

- The kernel releases the GIL for the whole run and reacquires it per callback. [D]
- A Python model is a lookahead engine by construction: it declares what wakes it.

```python
class Model(sumac.CosimModel):
    ports = [In("cmp"), Out("sar", width=10), AIn("vin")]
    triggers = [Rising("clk"), Timer(10e-9)]       # no other calls happen
    def on_event(self, t_fs, inp, out) -> int | None:
        ...                                        # returns next wake tick or None
```

- Never call Python per Newton iteration or per time step. Calls happen only on declared edges and timers.
- A model with analog inputs runs in breakpoint mode.
- Exceptions abort the run with the traceback and the tick.

**NumPy exchange** [D]: allocate the input and output buffers once in the kernel; expose them once as NumPy views (PyO3 `numpy`, or the buffer protocol); reuse them on every call. Do not wrap raw pointers per call. The views are valid only during the callback; document that models must copy what they keep. For block processing (decimation filters, SAR logic post-processing) collect N samples in the kernel and call once with arrays.

**GIL**: multiple Python engines serialize on it. Free-threaded CPython exists from 3.13; importing a C extension not marked safe re-enables the GIL; single-thread overhead about 1% on macOS aarch64 and 8% on x86-64 Linux (CPython free-threading HOWTO). [V] Do not depend on it.

**Subprocess**: same wire protocol as section 5; `multiprocessing.shared_memory` for large arrays. Use for isolation, a different interpreter/venv, or heavy ML models. Cost is a process round trip per event instead of a function call.

**cocotb** [V]: cocotb is a VPI/VHPI library running **inside** an HDL simulator; its triggers (`Timer`, `ValueChange`, `ReadWrite`, `ReadOnly`, `NextTimeStep`) are simulator callbacks. It is not an engine Sumac can embed. License: BSD-style (`LICENSE`). Relation [D]: (a) run cocotb testbenches unchanged inside the Icarus/commercial process next to `sumac_vpi` [U]; (b) model Sumac's Python trigger names on cocotb's so users can move across.

---

## 8. Performance

### 8.1 Measured here [V]

Apple M3 Max, microbenchmarks that are not in the repository. **The machine was busy (load average 9 to 20 on 16 cores). Treat as order of magnitude and re-measure.**

| Operation | Cost |
|---|---|
| Verilator, trivial model: change inputs + `eval()` | 32 ns |
| Verilator, trivial model: step one timed slot + `eval()` | 79 ns |
| Thread hand-off round trip, pthread mutex + condvar | 3.6 us |
| Two processes, shared memory, busy spin, round trip | 0.15 us |
| `vvp` subprocess, pipes, one command + reply (Python driver on the kernel side, two VPI callbacks) | 7.0 us |
| ctypes callback into an empty Python function | 200 ns |
| Plain Python function call, in a loop | 42 ns |

Not measured: SystemC, any commercial simulator, sockets, PyO3, NumPy. Estimates [U]: PyO3 callback 50 to 150 ns plus model code; SystemC `sc_start` entry/exit 0.1 to 1 us.

Real model cost scales with activity and dominates for large designs. For comparison, one analog step of a few-hundred-transistor BSIM4 block costs on the order of 100 us or more [U], so even the 7 us path matters only when events greatly outnumber analog steps.

### 8.2 Batching rules [D]

1. No call at all while a lookahead engine's cached `next_event > t1` and it has no input change. Every result carries `next_event`, so no extra query.
2. `advance(limit)` runs any number of internal slots on the engine side. While no other engine has anything to do, that is one message per analog step at most.
3. Messages carry all changes of a tick and a phase; never one message per bit.
4. Remote engines: spin for about 20 us on shared memory, then sleep; never spin more engines than there are spare performance cores.
5. Keep clocks, dividers, DEM and digital filters inside HDL. Only bridge signals the analog circuit uses.
6. `watch` tells an engine which outputs are connected; the others need not stop `advance`.
7. Independent sweeps and corners: one engine instance per analog instance (contexts for Verilator, processes for others).
8. The counters per engine (requests, changes, discarded solves, late inputs) show whether breakpoint mode or an output delay would pay (4.9).

### 8.3 Cost of the kernel itself [V]

`cargo run --release -p sumac-cosim --example cost`, on the same machine, with engines written in Rust and a circuit of one resistor and one capacitor. Shortest of 9 runs each, and its range over seven repetitions at a load average of 8. Most rows are the difference of two runs with and without the item.

| Operation | Cost |
|---|---|
| Event inside an engine that changes no output | 6 ns |
| Change passed from one engine to another | 77 to 81 ns |
| Comparator that does not change, per analog step | 17 ns |
| Blind engine that does nothing, per analog step | 30 to 50 ns |
| Output edge: more than the same edge from an analog source | 0.1 to 0.7 us, median 0.2 us |
| Threshold crossing, with two repeated solutions and the steps it adds | 1.7 to 2.7 us |
| Analog step: more than in the analog engine's own loop, with no engine connected | 0.07 us |
| For comparison: one analog step of this circuit | 0.24 us |

An edge takes 23 analog steps, whether it comes from an engine or from an analog source. In a real circuit these steps are the cost of a digital event, not the protocol.

To find the next event the kernel looks at all engines. That does not matter for a few of them, but it does for hundreds. With clocks that tick one after the other, each in an engine of its own, an event costs 0.1 us if there are 10, 0.36 us if there are 100, and 6 us if there are 1000 (load average 8). A change that goes through all of them one after the other costs 0.11, 0.43 and 7 us for each it passes. A queue ordered by wake times would avoid this. Until then, put many small digital blocks into one engine.

---

## 9. Interfaces

### 9.1 Rust

Implemented in `crates/sumac-cosim`; its documentation is the reference. The part every engine implements:

```rust
pub type Tick = u64;                        // fs
pub const NEVER: Tick = u64::MAX;

#[repr(u32)] pub enum Logic { L0 = 0, L1 = 1, Z = 2, X = 3 }   // VPI aval | bval<<1
pub enum Value { Logic(Logic), Real(f64) }
pub enum Dir { In, Out, InOut }
pub enum Kind { Logic, Real }
pub struct Port { pub name: String, pub dir: Dir, pub kind: Kind, pub width: u32, pub phase: u32 }

/// `id` = flat index over the signals of all ports, logic and real together,
/// in declaration order, MSB first.
pub struct Change { pub id: u32, pub value: Value }

pub struct EngineInfo {
    pub ports: Vec<Port>,
    pub precision: Tick,                    // the engine's unit of time
    pub lookahead: bool, pub resettable: bool, pub four_state: bool,
}

pub struct Outcome {
    pub tick: Tick,          // every slot before it has been executed, none after it
    pub next_event: Tick,    // the next slot to execute, or NEVER; ignored without lookahead
    pub finished: bool,      // $finish / sc_stop
}

pub trait CosimEngine {
    fn info(&self) -> &EngineInfo;
    /// Execute slot 0 with these initial values. Report every output.
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError>;
    /// Run slots < limit; stop after the first slot with an output change.
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError>;
    /// Apply inputs at t and execute slot t. Requires now <= t and no slot < t.
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError>;

    // These have defaults: do nothing, or "not supported".
    fn watch(&mut self, outputs: &[u32]);                      // only these are connected
    fn reset(&mut self) -> Result<(), EngineError>;            // back to before `start`
    fn save(&mut self, to: &mut dyn Write) -> Result<(), EngineError>;
    fn restore(&mut self, from: &mut dyn Read) -> Result<(), EngineError>;
    fn finish(&mut self) -> Result<(), EngineError>;           // run final blocks
    fn probes(&self) -> Option<Rc<Probes>>;                    // node voltages it reads by itself
}
```

An engine is called from one thread. Small blocks can be written in Rust as a `Model`, which only says what it does when it is woken; `Native` turns it into an engine.

Connecting and running:

```rust
let mut s = Setup::new(circuit);
let dut = s.engine("dut", Library::open("libdut.dylib", options)?)?;
let supply = Rails::nodes(GROUND, vdd);
s.input(dut, "cmp", A2d::ratio(comparator, supply, 0.3, 0.7))?;
s.real_input(dut, "vin", p, n)?;                               // makes it run in breakpoint mode
s.tie(dut, "mode", Value::Logic(Logic::L0))?;
s.output(dut, "trim[3]", D2a::new(gate, supply).edges(50e-12, 50e-12).resistance(200.0))?;
s.wire((dut, "clk_out"), (filter, "clk"), None)?;              // digital to digital
let mut sim = s.build(&builders)?;
sim.run(&tran_spec, |t, x| waveforms.add(t, x))?;
sim.counters();  sim.engine_counters(dut);  sim.warnings();
```

An input without a source, or with two, is an error, and so is an output that may be `X` or `Z` wired to an engine that knows only 0 and 1 without saying what that engine is to see. If an engine that claims to know only 0 and 1 sends an `X` to such an input all the same, the run ends with an error that names both. [T]

An output that is connected to nothing need not be reported. So `Cosim::value` refuses it, unless `Setup::watch` has asked for it. [T] `Setup::sample` takes any interval that is at least one unit of the engine, and keeps the rate even if it is no multiple of the unit. [T] `Cosim::events` lists an input when it is handed over, not when it happens. [T]

What the kernel needs from `sumac_engine::Simulator`, besides `propose`, `proposed`, `interpolate`, `commit` and the names of the circuit:

- `set_externals(&[(source, value, ramp)])`: several sources at the same moment. With one `set_external` call after the other, each shortened the next step tenfold again: eight outputs that switched together started with a step of 2e-18 s. [V]
- `preset_external(source, value)`: the value for the operating point. `set_external` starts a ramp, which the operating point does not see. [V]

`set_externals` with an empty list is what makes the solver start afresh (4.5). The rules there do from outside what the solver could do better itself: leave out points that are too close to each other, and not lengthen its step after one that was cut short.

Two weaknesses of the solver show in co-simulation, although they are there without it: [V]

- A sine that starts after a delay may be stepped over in a circuit that stores nothing: the first row comes up to four periods late. The period of a source should limit the step.
- A switch or a comparator in the circuit acts late, by up to the time in which no voltage moves by more than its tolerance: 1 ns for a control voltage that passes 1 V with 1 V/us at a `reltol` of 1e-3. Two events of one ramp closer together than that can count as one, and what happens between them is lost. (Crossings that the kernel looks for itself, 4.3, are not concerned.)

An earlier version of this document named three causes of trouble that the engine no longer has. The first step after a corner has an error estimate now: an RC low-pass of 1 ns behind an edge of 200 ps is right to 0.05 mV there at the default tolerance and to 0.01 mV at 1e-5, where it was off by 0.25 mV at any. The shortest step depends on the time and no longer on the longest step. And a solution is accepted only where the devices were evaluated, at that point; it used to be accepted on a guess about their curvature, which was behind most of what went wrong in the table of 4.5. [V]

### 9.2 C ABI

The reference is `crates/sumac-cosim/include/sumac_cosim.h`, which explains every member. `crates/sumac-cosim/tests/engine.c` is a complete small engine. In short:

```c
#define FC_ABI_VERSION 1u
typedef uint64_t fc_tick;
#define FC_NEVER UINT64_MAX

enum { FC_OK = 0, FC_FINISHED = 1, FC_EUNSUPPORTED = -1, FC_EMODEL = -2, FC_EUSAGE = -3 };
enum { FC_IN = 0, FC_OUT = 1, FC_INOUT = 2 };
enum { FC_LOGIC = 0, FC_REAL = 1 };
enum { FC_L0 = 0, FC_L1 = 1, FC_Z = 2, FC_X = 3 };
enum { FC_CAP_LOOKAHEAD = 1, FC_CAP_RESETTABLE = 2, FC_CAP_FOUR_STATE = 4, FC_CAP_PROBES = 8 };
enum { FC_INFO = 0, FC_WARNING = 1, FC_ERROR = 2 };

typedef struct { const char *name; uint32_t dir, kind, width, phase; } fc_port;
typedef struct { uint32_t id; uint32_t logic; double real; } fc_change;

typedef struct {
    fc_tick tick, next_event;
    uint32_t n_changes;
    const fc_change *changes;      /* engine-owned, valid until the next call */
} fc_result;

typedef struct {
    uint32_t struct_size;
    void *ctx;
    void (*log)(void *ctx, int severity, const char *message);
    int  (*probe_open)(void *ctx, const char *node);              /* < 0 on error */
    int  (*probe_read)(void *ctx, int probe, double *value);      /* committed value */
} fc_host;

typedef struct {
    uint32_t struct_size;
    uint32_t argc; const char *const *argv;                       /* plusargs etc. */
    uint64_t seed;
} fc_config;

typedef struct {
    uint32_t abi_version, struct_size, caps, reserved;
    void *(*create)(const fc_host *, const fc_config *);          /* NULL on failure */
    void  (*destroy)(void *);
    int   (*ports)(void *, const fc_port **, uint32_t *count);
    fc_tick (*precision)(void *);                                 /* fs per engine unit */
    int   (*start)(void *, const fc_change *, uint32_t count, fc_result *);
    int   (*advance)(void *, fc_tick limit, fc_result *);
    int   (*exchange)(void *, fc_tick t, const fc_change *, uint32_t count, fc_result *);
    const char *(*last_error)(void *);
    /* any of these may be NULL */
    int   (*finish)(void *);                                      /* runs final blocks */
    void  (*watch)(void *, const uint32_t *ids, uint32_t count);
    int   (*save)(void *, void *buffer, size_t *size);
    int   (*restore)(void *, const void *buffer, size_t size);
} fc_engine_vtbl;

const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi);       /* the one exported symbol */
```

Rules:

- No C++ exception or Rust panic crosses the ABI (catch and return `FC_EMODEL`); strings are UTF-8; the vtable is static.
- `reset` is `destroy` + `create`. The search for the initial state does this (4.10), so `destroy` only frees; final blocks run in `finish`.
- `create` gives the reason for a failure through `log`, because there is no engine yet that `last_error` could be asked about.
- `FC_CAP_PROBES` has to be known before the engine starts: it decides about the sync mode. `probe_read` returns a status, so that a probe without a value is not taken for 0 V.
- What may be missing stands at the end of the table, and `struct_size` says how much of it a library knows. So later versions can add members.
- The loader opens the library by its full path with `RTLD_NOW | RTLD_LOCAL` and never unloads it: nobody can tell whether it still has threads or exit handlers. [D]

Adapters:

| Language | Adapter |
|---|---|
| Verilog/SV (Verilator) | generated C++ shim exporting the vtable: `cosim/verilator` |
| Verilog/SV (Icarus, commercial) | C library that starts the simulator and talks to the `sumac_vpi` module in it, wire protocol of section 5: `cosim/icarus` |
| SystemC | C++ shim exporting the vtable (or behind the wire protocol): `cosim/systemc`, untested |
| Python | C library that embeds the interpreter: `cosim/python`; or wire protocol |

`cosim/build.py` makes all of them, `cosim/README.md` says how to use them.

### 9.3 Sequence diagrams

Accepted step, lookahead engine, no events in range:

```
Kernel                                 Engine E (next_event = 42 ns)
  |  T = 10 ns, h = 2 ns, t1 = 12 ns
  |  solve [10, 12]     converged, error ok, no comparator passed
  |  run_digital(12 ns): next_event 42 >= 12  ->  no call
  |  commit T = 12 ns
```

Same with a blind engine:

```
  |  solve, error ok, no crossing
  |-- advance(12 ns) ------------------->|  runs slots < 12 ns, no output change
  |<------------- {tick=12, []} ---------|
  |  commit T = 12 ns
```

Rejected step. A step the solver rejects for its error never reaches the engines:

```
Kernel                                 Engine E
  |  solve [12, 20]     error too large  -> h = 3 ns            (no calls)
  |  solve [12, 15]     ok
  |  run_digital(15 ns)
  |-- advance(15) ---------------------->|  ...
  |<------------- {tick=15, []} ---------|
  |  commit T = 15 ns
```

Rejection caused by a digital output (step cut after the grant):

```
Kernel                                 Engine E
  |  T = 15, solve [15, 21] ok
  |-- advance(21) ---------------------->|  slot 16: nothing bridged changes
  |                                      |  slot 18: q 0->1, stop
  |<--------- {tick=18, [q=1]} ----------|
  |  effect: q at 18; discard the step, discarded += 1
  |  solve [15, 18], landing exactly; comparators checked (a crossing here would be late)
  |  commit T = 18
  |  D2A ramp q starts at 18; breakpoint at its end; order = 1
  |  solve [18, ...]
```

Crossing:

```
Kernel                                 Engine E
  |  T = 30, s(cmp) = 0, v0 = 0.20 V, v_ih = 1.26 V
  |  solve [30, 34]     v = 2.00 V: beyond the threshold, t* = 32.36 ns, t1 - t* > ttol
  |  solve [30, t* + ttol/2]    v slightly below: too short; clear = here
  |  solve [30, t**]            landed: late by ttol at most, by a cautious estimate
  |-- advance(t1) ---------------------->|  slots < t1 (none change outputs)
  |<------------- {tick=t1, []} ---------|
  |  commit T = t1 ; s(cmp) = 1
  |-- exchange(t1, [cmp=1]) ------------>|  execute slot t1
  |<---- {tick=t1, [sar=...], next} -----|
  |  repeat with all engines until quiet
  |  D2A ramps start at t1; breakpoints; order = 1
```

If `advance(t1)` had stopped at `kd < t1`, the kernel would discard the step, solve up to `kd` as above, and find the crossing again on a later step.

---

## 10. Implementation order [D]

1. `CosimEngine` trait, step algorithm, comparators, ramps, against pure-Rust mock engines with adversarial schedules; C ABI and loader. **Done**: `crates/sumac-cosim`.
2. Verilator adapter (generated shim). **Done**.
3. `sumac_vpi` and the library that talks to it, tested with Icarus; differential test Icarus against Verilator on the same bridge testbench. **Done**.
4. Python adapter. **Done**, without arrays.
5. SystemC adapter. Written, never run.
6. Commercial simulator qualification.
7. Checkpoints (4.11), once the analog engine offers them.
8. Small-signal and noise analysis with the digital side held still. So far there is only transient analysis.

Acceptance circuits, with the digital part in HDL: SAR ADC loop, charge-pump PLL with divider (check jitter against `ttol`), digitally controlled buck with PWM. They run in `cosim/host`; the jitter of the PLL has not been checked. As tests with the digital part in Rust there are an 8-bit SAR loop, a delay-locked loop with a charge pump, a hysteretic buck converter, a triangle and an RC oscillator closed through an inverter, chains of diodes and low-passes, a loop without delay (Zeno detection) and a DC loop with no solution (error path).

---

## 11. Not determined

- Behavior of any commercial simulator; `vpiTimeQueue` support; XSIM VPI.
- SystemC was not built or run; linking requirements without `sc_main`.
- Several Verilator model libraries in one process, and models that run in different threads: this works on macOS and, since December 2026, on Linux (Debian, arm64), where the tests do it. With other Linux systems it is untested (symbol interposition).
- cocotb co-loaded with `sumac_vpi`.
- Linux: performance.

## 12. Web sources

- https://verilator.org/guide/latest/connecting.html , https://verilator.org/guide/latest/languages.html , https://verilator.org/guide/latest/exe_verilator.html
- https://github.com/verilator/verilator (tag v5.054: `docs/guide/*.rst`, `src/V3EmitCMain.cpp`; master: `src/V3EmitCModel.cpp`)
- https://steveicarus.github.io/iverilog/usage/vvp_library.html ; https://github.com/steveicarus/iverilog (`vvp/libvvp.h`, `vvp/schedule.cc`, `vvp/vpi_callback.cc`, `vvp/vpi_priv.cc`)
- https://github.com/accellera-official/systemc (`src/sysc/kernel/`, `LICENSE`)
- https://docs.cocotb.org/en/stable/timing_model.html ; https://docs.cocotb.org/en/stable/simulator_support.html ; https://github.com/cocotb/cocotb (`src/cocotb_tools/makefiles/simulators/`, `LICENSE`)
- https://docs.python.org/3/howto/free-threading-python.html
