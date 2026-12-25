# Sumac: keeping the GPU path open

Status: design study of 2026-12-22, written before the engine was built. No simulator GPU code exists or is to be written yet.

What was built since then follows decisions 1, 2 and 4 below, and 5 for `exp`, `ln` and powers (sines and some other functions still come from the system's library). The IR of decision 3 was not built. Models are written in Rust, generic over the number type (`crates/sumac-num`): the same source gives scalar code, four transistors at a time, and exact derivatives, and a number type that records operations could still turn it into the IR. Where sections 7 and 8 speak of the IR, its interpreter or its printers, they describe a plan. [architecture.md](../architecture.md) describes the engine as it is.

Evidence tags used throughout:

- **[V]** verified: read in source or a primary document, or measured on an Apple M3 Max.
- **[R]** reported: a third party's published or web result that was not reproduced.
- **[B]** belief: background knowledge, not checked.
- **[E]** estimate derived from [V]/[R] numbers; the arithmetic is shown.

## 0. Decisions

1. **The kernel is CPU-first and f64. Nothing in the simulator requires a GPU.** The CPU result is the reference.
2. **Do not plan on Apple GPUs for device evaluation or linear solves.** MSL has no `double` [V], and the estimate in section 4.5 says emulation loses to the CPU cores. The first real GPU target is Linux with a native-f64 GPU (CUDA first, HIP second).
3. **One model description, lowered to a small IR owned by Sumac; AD on the IR; printers for Rust (CPU) now and MSL/CUDA C++/HIP C++ later.** No third-party GPU DSL appears in model source.
4. **Device evaluation is a pure function over a chunk of instances held in (AoSoA) arrays, followed by deterministic gather-list assembly.** Section 7.
5. **Floating-point policy is fixed now**: no fast math, no implicit contraction, Sumac's own elementary functions, fixed reduction order. Retrofitting this would change every golden waveform.

## 1. Hard constraints

| Fact | Evidence |
|---|---|
| Metal has no `double` | [V] MSL spec 4.1 (2026-06-04), section 2.1: "Metal does not support the double, long long, ..." |
| Metal compiles with **fast math by default** (reassociation, no NaN/Inf, contraction across statements) | [V] same, section 1.6.3 |
| Metal **safe** math mode still sets FP contract to **on** (fuses within a statement) | [V] same. Needs `#pragma METAL fp contract(off)` |
| SPIR-V `GLSL.std.450` `Exp`, `Log`, `Pow` accept only 16/32-bit floats. `Sqrt`, `Fma` accept f64 | [V] https://registry.khronos.org/SPIR-V/specs/unified1/GLSL.std.450.html. So any Vulkan path (wgpu, rust-gpu, CubeCL-Vulkan) needs software f64 `exp`/`log`/`pow` |
| WGSL: "An implementation may reassociate operations" | [V] https://www.w3.org/TR/WGSL/ section 15.7.5. No f64 type in core WGSL |
| NVRTC/nvcc contract to FMA by default (`--fmad=true`) | [V] https://docs.nvidia.com/cuda/nvrtc/index.html and the CUDA programming guide, floating-point appendix |
| clang defaults to `-ffp-contract=on` for C/C++, `fast` for CUDA/HIP when `-fno-fast-math` | [V] https://clang.llvm.org/docs/UsersManual.html. So ngspice/Xyce built with clang on arm64 contain FMAs; never expect bit-equality with them |
| Apple M3 Max: unified memory, 40 GPU cores, SIMD width 32, page size 16384, cache line 128 | [V] `system_profiler`, `sysctl`, probe |

## 2. Toolchain options

### 2.1 Summary

Versions and dates are from crates.io / GitHub APIs on 2026-12-22 [V].

| Option | Latest release | Licence | f64: CUDA / HIP / Metal / Vulkan | Maturity (own words or evidence) |
|---|---|---|---|---|
| CubeCL (tracel-ai) | 0.11.4, 2026-11-09; 0.12.0-pre.4, 2026-12-21 | MIT OR Apache-2.0 | yes / yes / no / yes if `shader_float64` | README: "currently in alpha" |
| rust-gpu | `spirv-std` 0.11.0, 2026-10-13 | MIT OR Apache-2.0 | n/a / n/a / no (only via SPIR-V translation) / arithmetic yes, no f64 exp/log in GLSL.std.450 | README: "not yet production-ready"; nightly toolchain |
| Rust-CUDA (Rust-GPU org) | `cust` 0.3.2 2022-02-16, `cuda_std` 0.2.2 2022-02-07; repo commits to 2026-09-30, no new release | MIT OR Apache-2.0 | yes [B] / no / no / no | README: "early development ... things that don't work" |
| cuda-oxide (NVIDIA/cuda-rust) | v0.5.0, 2026-12-01 | Apache-2.0 | not determined (presumably yes) / no / no / no | README: "early-stage research project" |
| wgpu / WGSL (naga) | 31.0.1, 2026-12-05 | MIT OR Apache-2.0 | n/a / n/a / **no** / `SHADER_F64` Vulkan only, native only | Mature for graphics |
| objc2-metal | 0.3.2, 2025-10-04 | Zlib OR Apache-2.0 OR MIT | Metal only, no f64 | Recommended successor to `metal` |
| `metal` (metal-rs) | 0.33.0, 2025-12-17 | MIT OR Apache-2.0 | Metal only | **Deprecated** by its own README |
| Hand-written MSL / CUDA / HIP | vendor toolchains | vendor | yes / yes / no / - | Most control, three copies of the physics |
| Own IR + printers | - | ours | what each target has | We build it; section 7.1 |

Runtime bindings for the own-IR route: `cudarc` 0.19.10 (2026-09-24, MIT OR Apache-2.0), `cubecl-hip-sys` (2026-11-18, MIT OR Apache-2.0), `objc2-metal` [V].

### 2.2 FP control, math accuracy, expressiveness, compile time, debugging

**CubeCL.**
- FMA: in 0.11.4 the C++-dialect backends (`cubecl-cpp`: CUDA, HIP, MSL) run an `InstCombine` pass that rewrites single-use `a*b+c`, `a*b-c`, `c-a*b` into `fma` with **no flag to disable it** [V] `cubecl-opt-0.11.4/src/passes/inst_combine.rs`, `cubecl-cpp-0.11.4/src/shared/base.rs:289`. In 0.12.0-pre.4 it is allowed by default and can be turned off per kernel (`#[cube(no_contraction)]`), which passes `--fmad=false` to NVRTC [V] `cubecl-ir-0.12.0-pre.4/src/settings.rs:100-121`.
- Fast math: a per-scope `FastMath` set exists (NotNaN, NotInf, AllowContraction, AllowReassociation, ReducedPrecision, ...) [V] `cubecl-ir/src/properties.rs`.
- Metal: 0.11.4 goes through wgpu's MSL passthrough, which sets no math mode, hence Apple's fast default [V] `wgpu-hal-31.0.1/src/metal/device.rs:1489-1494`. The native `cubecl-metal` runtime (pre-release only, first published 2026-10-28) sets `MathMode::Safe` + precise functions [V] `cubecl-metal-0.12.0-pre.4/src/compute/artifact.rs:181-188`, and registers no F64 type [V] `cubecl-cpp-0.12.0-pre.4/src/metal/properties.rs:29-48`.
- Math functions are the backend's own, so accuracy and results differ per vendor.
- Expressiveness: Rust subset with `if`/loops/structs/traits; comptime specialisation fits model flags. No kernel-level AD was found [B].
- Compile: JIT at first run through the vendor compiler; not measured.
- Debugging: a CPU runtime runs kernels under `cargo test` [R, README]; generated source can be inspected.

**rust-gpu.** SPIR-V only. The SPIR-V `NoContraction` decoration exists, but whether rust-gpu exposes it was not determined. No f64 transcendentals (section 1). Metal only by translating SPIR-V, which keeps the no-f64 limit. Debugging is Vulkan tooling. Not suitable.

**Rust-CUDA / cuda-oxide.** Nvidia only. Real Rust kernels, so the 1500-line model is easy to express. FMA and fast-math control in either backend: not determined. cuda-oxide was announced in 2026 and is moving fast (0.1 to 0.5 within the year [R/V releases]). Revisit when the CUDA port starts; a printed CUDA C++ kernel does not depend on it.

**wgpu / WGSL.** Disqualified for physics: reassociation is permitted by the language, naga emits no `NoContraction` [V, grep of naga 31.0.1], Metal gets fast math (no math-mode option is set anywhere in `wgpu-hal/src/metal`) [V], and there is no f64 on Metal. Reassociation also destroys double-single arithmetic (section 6.3).

**Metal bindings + hand-written or generated MSL.**
- FP: `MTLCompileOptions.mathMode = .safe`, `mathFloatingPointFunctions = .precise`, plus `#pragma METAL fp contract(off)` in source.
- Expressiveness: C++14-like [B]; branches are fine.
- Compile time [V, M3 Max]: a synthetic 1500-line kernel (arithmetic, ~15% transcendental/sqrt, ~8% branch lines) took 75-115 ms for `newLibraryWithSource` and up to 166 ms for first pipeline creation.
- Debugging: Xcode GPU capture, shader validation [B].

**Hand-written CUDA / HIP.** Full control (`fma()` explicit, `--fmad=false`, `-ffp-contract=off`), best debuggers (cuda-gdb, Compute Sanitizer, rocgdb) [B], best performance ceiling. Cost: BSIM4 load code is 5623 lines in ngspice's `b4ld.c` with 361 lines containing `if` [V]; maintaining three hand copies with derivatives is how simulators acquire vendor-specific bugs.

**Own IR with AD.** Same FP operation sequence on every target; derivatives generated once; printers are small (a straight-line SSA printer with structured `if` is a few hundred lines per dialect [E]). Costs: we own the compiler, and debugging generated code is unpleasant unless the printer keeps source names and emits `#line` mappings. Prior art: VAJAX lowers Verilog-A through OpenVAF to JAX (Apache-2.0) [V, README]; OpenVAF-Reloaded is **GPL-3.0** [V, its LICENSE], so do not link or vendor it: Sumac is under the MPL 2.0.

**Rust `std::autodiff` / `std::offload`.** Autodiff is nightly-only [V, std docs]; offload was not finished upstream [R]. Do not depend on either.

### 2.3 Elementary function accuracy

Maximum error in ULP. CUDA and HIP rows are f64; Metal rows are **f32**.

| Function | CUDA f64 [V] | HIP f64 [V] (tested range) | Metal f32 safe/precise [V] | Metal f32 **fast** [V] |
|---|---|---|---|---|
| exp | 1 | 1 (x in [-10,10]) | 4 | **3 + floor(\|2x\|)** (63 at x = -30) |
| log | 1 | 1 ([1e-6,1e6]) | 4 | 3 (abs 2^-21 in [0.5,2]) |
| log1p | 1 | 1 ([-0.9,10]) | not listed | not listed |
| expm1 | 1 | 1 ([-10,10]) | not listed | not listed |
| pow | 2 | 1 (x in [-4,4], y in [-2,2]) | 16 | computed as exp2(y*log2 x) |
| sqrt | IEEE [B] | 1 ([0,100]) | correctly rounded | x*rsqrt(x) |
| fma | IEEE [B] | 0 | correctly rounded | correctly rounded |

HIP's figures come from narrow test ranges [V https://rocm.docs.amd.com/projects/HIP/en/latest/reference/math_api.html]. Different libraries do not return identical bits, so **vendor math libraries make cross-backend bit-reproducibility impossible**; hence rule R6.

## 3. Published GPU circuit-simulation results

### 3.1 Device evaluation

| Work | Hardware / precision | Model | Result | Conditions |
|---|---|---|---|---|
| Gulati et al., ASP-DAC 2009, https://www.aspdac.com/aspdac2009/archive/pdf/4C-6s.pdf | GeForce 8800 GTX (single precision [B]) | BSIM3 | eval 32.3x (1M evals: 277.7 ms vs 8975.6 ms), 40.8x (2M), transfer included; **whole simulation 2.36x average, 3.07x max** | circuits of 324-2000 transistors; model eval ~75% of runtime; "as few as about 1000 transistors" approaches the Amdahl limit [V] |
| Lannutti et al. (CUSPICE), MOS-AK 2014, https://mos-ak.org/venice_2014/publications/T_2_Lannutti_MOS-AK_2014.pdf | Tesla C2070/K20 vs **one** core of Xeon X5690 | BSIM4v7 | eval up to 6.67x; overall up to 3.74x (excluding parse/setup), 8.89x transient only | ISCAS85 (digital). Assembly moved to GPU with a sparse topology matrix, the same idea as our gather list [V] |
| Kapre and DeHon, FPL 2009, https://ic.ese.upenn.edu/pdf/spice_fpl2009.pdf | GeForce 9600 GT, f32 eval + f64 solve | several Verilog-AMS | eval 3-131x | see 6.1 for the accuracy cost [V] |
| VAJAX README, https://github.com/ChipFlow/vajax | CUDA f64, JAX | PSP103 | GPU vs its own CPU: ~5000 nodes (c6288, ~86k transistors) 4.4x (19.8 vs 88.1 ms/step); ~133k nodes 12.8x; **47 nodes 0.3x; 4 nodes 0.05x** | its auto threshold is 500 nodes; vs a C++ CPU simulator only 2.9x at c6288 [V] |

### 3.2 Batched and Monte Carlo

- TinySPICE (Han, Zhao, Feng, DAC 2013): up to 138x versus its CPU version for SRAM yield; table-based device models and many small circuits resident on the GPU [R, abstract only]. The abstract compares against its own CPU version on 2013 hardware; thread count was not checked, so do not read it as a gain over a 16-core run.
- No published study was found of GPU Monte Carlo for **transient** analog circuits with independent adaptive timesteps. That is the hard case for us (lockstep lanes diverge in timestep count).

### 3.3 Sparse LU

- GLU3.0, https://arxiv.org/pdf/1908.00204: GTX TITAN X, **single precision**, numerical factorisation only, circuit matrices of 1.9k to 1.6M rows. Geometric mean 6.7x over GLU2.0 and **2.81x over NICSLU** (a parallel CPU solver); per-matrix 0.98x-10.5x against NICSLU [V, Table I]. CPU-side preprocessing time is not in those factor numbers.
- Lee, Bang, Yi, arXiv 2612.34057 (2026-12-21), power-flow matrices, batched with one sparsity pattern: cuDSS reaches about 4.9% of the DRAM-bandwidth bound at batch 1024; their solver is 13.38x (factor) and 9.13x (solve) faster than cuDSS at batch 256 in FP32. **With the whole Newton pipeline in FP32 no run at batch 256 converged within 30 updates; FP64 residual with FP32 Jacobian and solve converged** [V]. Not circuit matrices.
- cuDSS 1.0 (NVIDIA, late 2026): vendor claims 5.9x factorisation and 151x triangular solve geometric mean versus Intel MKL on a B200 [R]. Proprietary [B].

### 3.4 Commercial claims [R, vendor-published]

- Synopsys PrimeSim blog (2026-06-10): 200M-device post-layout PLL, >95% RC; with 4 GPUs about 3x on transient and about 2x overall versus the same tool without GPUs.
- Cadence/NVIDIA (March 2026): Spectre X "up to 5x" with NVIDIA GPUs.

Read together: GPU acceleration pays on **large** (thousands of devices and up, post-layout) or **massively batched** problems. Most ADC/PLL/regulator blocks being designed interactively are below that.

## 4. Latency, transfer and break-even

### 4.1 Apple command-buffer latency, measured

M3 Max, macOS 26.0, throwaway Objective-C probe, **machine heavily loaded (load average 18-45)**, so treat as indicative and re-measure on an idle machine [V].

| Case | p50 |
|---|---|
| encode + commit + `waitUntilCompleted`, one trivial kernel (64 to 16384 threads) | 160-167 us |
| same, CPU spins on an `MTLSharedEvent` | 139-142 us |
| same after a 5 ms idle gap (GPU power state) | **514-520 us** |
| commit to GPU start | ~85 us |
| GPU busy, one trivial dispatch | ~7 us |
| trivial dispatches chained in one command buffer | 10: 38 us busy; 100: 338 us; 1000: 1109 us (**~1.1-3.8 us per dispatch**) |

Third-party figures are the same order: ~38 us minimum per commit+wait on M4; completion notification "some tens of microseconds" to ~150 us late [R, https://gist.github.com/ParkWardRR/c80800ce5f3a7042b2c211ee79de0ee5 and assorted project PRs].

**Consequence:** a Newton iteration on a small circuit has a budget of a few microseconds. One CPU-to-GPU round trip is 30-100 times that. Per-iteration offload is impossible for small circuits; only a GPU-resident loop (many iterations per command buffer, CPU not consulted) or a large batch can work.

### 4.2 CUDA/HIP latency [R]

Community measurements: empty kernel launch ~2-3 us on A100/RTX 5090, 3-7 us cited in a 2026 paper; small PCIe round trip ~10-20 us. Not measured by us; no AMD figure found.

### 4.3 Unified memory

`hasUnifiedMemory` is true [V]. `storageModeShared` buffers are visible to CPU and GPU without copies; wrapping existing host memory (`newBufferWithBytesNoCopy`) needs page-aligned pointer and length [B; page size 16384 V]. So "transfer" on Apple is synchronisation cost only (4.1). On discrete GPUs, 10k instances x 4 branch voltages x 8 B = 320 kB per iteration up and several MB of stamps down unless assembly stays on the device [E]; therefore on discrete GPUs **assembly and preferably the solve must be on the device**, or transfer dominates.

### 4.4 CPU cost of BSIM4, measured

ngspice-46 (Homebrew), KLU, one thread, level=54 default model cards (not SKY130), inverter arrays of 100 and 2000 MOSFETs, 1905 Newton iterations: `load time` 83.8 ms and 1.68 s, i.e. **~0.44 us per MOSFET evaluation including stamping** (includes the few sources and capacitors), at both sizes [V, loaded machine]. SKY130 binned parameters may cost more.

### 4.5 Break-even

Model:

```
T_cpu(N) = N * c / (P * eta)
T_gpu(N) = L + max(t_floor, N * t_inst)
```

Apple measurements with the synthetic 1500-line **f32** kernel (a proxy, not BSIM4; no stamps) [V]:

| Mode | floor (GPU time, N <= 16k) | saturated ns/instance (N = 65536) | wall at N = 16384 |
|---|---|---|---|
| safe + precise | ~212 us | 5-8 | 0.40-0.56 ms |
| fast | ~77 us | ~3 | 0.32-0.36 ms |

The floor shows that a single SIMD-group runs a long kernel slowly in serial terms; its cause was not investigated.

With c = 0.44 us, P = 12 performance cores, eta = 0.75 (assumed): c/(P eta) = 49 ns. In f32, safe mode, L + t_floor ~ 0.37 ms, so **N\* ~ 840 versus one core and ~7,600 versus 12 cores** [E]. After an idle gap add ~0.35 ms.

In f64 by emulation: reported emulated-f64 throughput on Apple GPUs is 1/32 to 1/68 of f32 [R, philipturner/metal-float64 (unfinished) and metal-benchmarks]; double-single is cheaper, at least ~10x the f32 flop count plus software `exp`/`log`. Taking a 20x factor, t_inst ~ 100-160 ns > 49 ns: **no break-even at any size** [E]. Even a 10x factor (50-80 ns) only ties. This is why decision 2.

On CUDA, L is ~15 us [R] and f64 is native, so break-even is plausibly hundreds to a few thousand MOSFETs [E]. But FP64 throughput on consumer Nvidia cards is 1/32-1/64 of FP32 [R/B], with data-centre parts far better [B]; do not extrapolate from A100 papers to a desktop RTX. AMD consumer FP64 ratios: not checked.

Parallelism first available on CPU that competes with the GPU: corners and Monte Carlo are one independent run per core, with no lockstep penalty.

## 5. Linear solves

- Keep the sparse solver on the CPU. For our sizes (10^2 to 10^4 unknowns for most blocks; larger post-layout) no evidence shows a GPU winning a **single** f64 factorisation.
- Note for matrix sizing: SKY130 `nfet_01v8` cards set `rbodymod = 1` (all 1323 occurrences under `cells/nfet_01v8`) [V], and BSIM4 then creates three internal nodes per device (`dbody`, `body`, `sbody`) [V `b4set.c:2543-2575`] unless overridden per instance. Unknown counts grow accordingly.
- The GPU candidate later is **batched refactorisation**: one symbolic analysis, B numeric value sets. Keep these separable now:
  - `analyze(pattern) -> Symbolic` (CPU, once): ordering, fill pattern, level schedule.
  - `refactor(values[nnz][B]) -> status[B]` and `solve(rhs[n][B])`: fixed pivot order, no allocation, no pattern change.
  - Residual check in f64; on failure re-pivot **on the CPU** and rebuild `Symbolic`.
- cuDSS can be an optional backend behind the same trait; it cannot be a dependency (proprietary, Nvidia only).

## 6. Precision: where 32 bits break

### 6.1 Literature

Kapre and DeHon, f32 BSIM3 eval with f64 solve in spice3f5 [V, section 5.1 and Table 8]: to converge, `abstol` had to be relaxed from 1e-12 to **1e-11**, `vntol` from 1e-6 to up to **1e-3**, `reltol` from 1e-3 to up to **1e-2** (their largest circuit), with about 10% more iterations. Their authors call this possibly acceptable; for ADC/PLL work it is not.

No study of BSIM4 subthreshold or charge conservation in f32 was found.

### 6.2 Measured failure mechanisms

C program, `-ffp-contract=off`, comparing f32 to f64 [V]. n*Vt = 1.3 * 25.852 mV.

| Mechanism | Result |
|---|---|
| `log(1.0 + exp(x))` (BSIM4 `Vgsteff` numerator, as written in `b4ld.c`) | f32 rel. error 4e-4 at x=-10, **17% at x=-15, returns exactly 0 for x < -16.64** (Vgs-Vth < -0.56 V): subthreshold current vanishes. `log1pf(expf(x))`: <5e-8 everywhere |
| same in **f64** | 1e-3 at x=-30, 3.6% at x=-34. Use `log1p` in f64 too |
| `Vds = vd - vs` from f32 node voltages, vs = 1.8 V | rel. error 7e-5 at 1 mV, 1% at 10 uV, 100% at 0.1 uV. f64: 6e-10 at 0.1 uV |
| `dQ = Q(V+dV) - Q(V)`, C = 10 fF, V = 1.8 V | f32 rel. error 5e-4 at dV=10 uV, 1.6% at 1 uV, 69% at 0.1 uV |
| charge quantum / timestep | ulp(18 fC) in f32 = 1.7e-21 C; at h = 1 ps that is **1.7 nA** of current noise, ~1700x `abstol` = 1 pA. f64: 3e-18 A |
| `Vdseff = Vdsat - 0.5*(T1 + sqrt(T1^2 + 4 d Vdsat))`, naive | f32 rel. error 10% at Vds=0.1 uV. ngspice already uses a rationalised form for `T1 < 0` [V `b4ld.c:1731-1741`]; keep it |
| range | `FLT_MAX` 3.4e38, so BSIM4 `MAX_EXPL = 2.688e43` becomes **inf**; `MIN_EXPL = 3.7e-44` is subnormal and Metal may flush it; `Charge_q^2` = 2.6e-38 is near `FLT_MIN` |

Charge conservation: terminal charges are conserved when they are built so that the source charge is **defined** as the negated sum of the others and the same stored q is used for both ends of a timestep. That is exact in any precision. The f32 problem is the noise in `q_n - q_{n-1}`, which drives LTE-based step control to shrink h, which amplifies the noise by 1/h [B reasoning].

### 6.3 Double-single (double-word f32)

Value = `hi + lo`, |lo| <= ulp(hi)/2. u = 2^-24. Requires correctly rounded `+ - *` and `fma`, **no reassociation, no contraction** (Metal: safe mode plus `fp contract(off)`; impossible to guarantee in WGSL). Algorithms from Joldes, Muller, Popescu, ACM TOMS 44(2), 2017, https://hal.science/hal-01351529v3 [V]:

```
TwoSum(a,b):      s=a+b; a1=s-b; b1=s-a1; t=(a-a1)+(b-b1)        -> (s,t)   6 flops
FastTwoSum(a,b):  s=a+b; z=s-a;  t=b-z            (needs |a|>=|b|) -> (s,t)   3 flops
TwoProd(a,b):     p=a*b; e=fma(a,b,-p)                             -> (p,e)   2 flops
Add (accurate):   (sh,sl)=TwoSum(xh,yh); (th,tl)=TwoSum(xl,yl); c=sl+th;
                  (vh,vl)=FastTwoSum(sh,c); w=tl+vl; (zh,zl)=FastTwoSum(vh,w)
                  20 flops, rel. error <= 3u^2/(1-4u)
Mul:              (ch,c1)=TwoProd(xh,yh); t0=xl*yl; t1=fma(xh,yl,t0);
                  c2=fma(xl,yh,t1); c3=c1+c2; (zh,zl)=FastTwoSum(ch,c3)
                  9 flops, rel. error <= 5u^2
```

About 48 significant bits (short of f64's 53) with f32's exponent range: the overflow and flush problems above remain, and `lo` goes subnormal for |x| below about 1e-31 [E]. Transcendentals need their own implementations.

### 6.4 Policy

- State, node voltages, branch voltage differences, charges, residual and matrix values: **f64**.
- A possible later optimisation: f32 **Jacobian** (and factorisation) with f64 residual and charges. Newton still converges to the root of the f64 residual; only the rate changes. It needs separate residual and Jacobian code paths, so keep Jacobian outputs separately typed in the IR. Do not build it before a measurement asks for it.
- Never pure f32 for transient.

## 7. Architecture rules

### 7.1 Model description

```
model source (Rust builder API over `Real`; later a Verilog-A front end)
   -> Sumac IR (SSA, f64 and bool; structured If; explicit Fma; Exp, Ln, Ln1p, Expm1, Sqrt, Div, Select)
   -> passes: constant fold by variant, forward-mode AD w.r.t. branch voltages, CSE, DCE
   -> printers: Rust scalar, Rust W-lane; later CUDA C++, HIP C++, MSL (f32 experiments only)
```

- The front end is ordinary Rust generic over a `Real` trait with combinators (`r.select(c,a,b)`, `r.if_else(c, then, else)`), instantiated with a tracing type that records IR. A plain Rust `if` on a traced value must not type-check (`Real` has no `PartialOrd`; comparisons return `R::Bool`).
- Generated Rust is produced by an `xtask`, committed, and diffed in CI, so normal builds need no code generator. Watch LLVM compile time on very large functions; split at structured-`If` boundaries [B].
- Model-card flags (`capmod`, `mobmod`, ...) select a **variant** at generation or setup time; they are not runtime branches per instance. First target: the SKY130 `nfet_01v8` set, version 4.5, level 54, `capmod=2 mobmod=0 igcmod=0 rdsmod=0 rbodymod=1 rgatemod=0 trnqsmod=0 acnqsmod=0 diomod=1 geomod=0` [V]. Other SKY130 devices must be surveyed.
- An IR interpreter is required: it is the oracle for every printer and the debugger for model code.
- CubeCL remains a possible **runtime** (allocation, launch) later; adopting it is reversible because nothing in model source mentions it.

### 7.2 Device interface

```rust
/// Uniform for one evaluation call. Everything that is not per instance.
pub struct EvalUniform { pub temp_k: f64, pub gmin: f64, pub time: f64, pub ag0: f64, pub mode: ModeBits }

/// Fixed for a (model, variant) pair.
pub struct Shape {
    pub n_branch_v: u32,   // independent branch voltages read
    pub n_iparam: u32,     // per-instance derived parameters
    pub n_sparam: u32,     // per size-bin derived parameters (shared)
    pub n_state: u32,      // limiting/history state carried between Newton iterations
    pub n_res: u32,        // current contributions
    pub n_q: u32,          // charge contributions
    pub n_g: u32,          // dI/dV entries
    pub n_c: u32,          // dQ/dV entries
}

pub struct ChunkIn<'a>  { pub v: Lanes<'a>, pub ip: Lanes<'a>, pub sp: &'a ParamTable,
                          pub sp_index: &'a [u32], pub state_old: Lanes<'a> }
pub struct ChunkOut<'a> { pub state_new: LanesMut<'a>, pub i: LanesMut<'a>, pub q: LanesMut<'a>,
                          pub g: LanesMut<'a>, pub c: LanesMut<'a>, pub status: &'a mut u32 }

pub trait DeviceKernel: Sync {
    fn shape(&self) -> Shape;
    /// Pure: outputs depend only on the arguments. One call per chunk, never per instance.
    fn eval(&self, u: &EvalUniform, inp: &ChunkIn<'_>, out: &mut ChunkOut<'_>);
}
```

`ngspice`'s BSIM4 size-dependent parameter struct has about 410 doubles [V `bsim4def.h`]. Expanding it per instance costs ~33 MB per 10k instances; instead keep one table of unique (model bin, W, L, NF, ..., T) rows and a `u32` index per instance. Sort instances by (variant, row) so a chunk usually sees one row and the CPU can broadcast it. Parameter and temperature processing (`b4temp.c` equivalent) stays scalar f64 CPU code.

### 7.3 Rules

| # | Rule |
|---|---|
| R1 | **AoSoA with block width W.** Element (field f, instance i) of an array with F fields is at `(i / W) * F * W + f * W + (i % W)`. W is a layout parameter: 16 on CPU (16 f64 = one 128-B line; 8 NEON vectors), 32 on GPU (Metal SIMD width 32 [V]; CUDA warp 32 [B]). Plain SoA is the case W >= N. Code takes `Lanes { base, f_count, w }`, never a struct per instance. Pad the last block by repeating a valid instance (never zeros: avoids 0/0) and give padded lanes no gather entries. |
| R2 | **The kernel reads branch voltage differences, not node voltages.** A gather step computes `v[f,i] = x[n_plus[f,i]] - x[n_minus[f,i]]` in f64 with `x[0] = 0.0` as ground. Polarity (PMOS sign) is applied there too. |
| R3 | **No per-instance callbacks, trait objects, pointers, allocation, locks, I/O or panics inside evaluation.** All cross-references are `u32` indices. Failures set bits in `status`; the host inspects them after the call. |
| R4 | **No hidden state.** Junction/FET limiting reads `state_old`, writes `state_new` (double-buffered) and sets a "limited" status bit. No `static`, no caches in instance objects, no dependence on evaluation order. Device bypass, if added, is a host-built list of active instances, not an internal branch. |
| R5 | **Device code is analysis-independent**: it outputs i, q, G = di/dv, C = dq/dv. Integration is applied at assembly: `J = G + ag0*C`, `f = i + ag0*q + history`. AC and noise reuse the same kernel. |
| R6 | **Own elementary functions** (`fm_exp, fm_ln, fm_ln1p, fm_expm1, fm_pow`), expressed in IR ops with fixed polynomial and table constants, identical on every backend. `sqrt`, `/`, `fma` use IEEE hardware. No libm calls in kernels. |
| R7 | **No implicit contraction, no fast math.** `Fma` is an explicit IR op. Printers emit one operation per statement and also set: CUDA `--fmad=false`; HIP `-ffp-contract=off`; MSL safe + precise + `#pragma METAL fp contract(off)`. Rust does not contract by default [B]; CI checks a contraction-sensitive canary on every backend. |
| R8 | **Deterministic assembly by gather lists.** See 7.4. No atomics on floating point, no thread-order-dependent sums. |
| R9 | **Chunked evaluation.** Work unit = contiguous run of blocks of one variant, fixed size (start with 4 blocks of 16 = 64 instances on CPU; tune). Results must not depend on chunk size or thread count. CI runs 1 thread vs 16 and two chunk sizes and compares bits. |
| R10 | **Branches are structured and visible in IR.** Short arms become `Select` (both sides computed, so every arm must be NaN-free: guard divisors and arguments explicitly, as BSIM4's `MIN_EXP` clamps do). Long arms stay as `If`; the CPU lane backend tests "all lanes agree" and otherwise computes both and blends. Sort instances to make lanes agree. |
| R11 | **All kernel arrays are page-aligned flat buffers from one arena**, lengths a multiple of 16384 B, allocated at setup, never resized during a run. Allocation goes through a `Device` trait (host heap today; `MTLBuffer`, `cudaMalloc` later). |
| R12 | **Batch dimension reserved.** Value arrays (voltages, state, outputs, matrix values) take a lane-independent sample count B; connectivity, gather lists and symbolic data are shared across samples. B = 1 today. |

### 7.4 Assembly, exactly

Each device kind writes a flat f64 output buffer `O`. At setup build, once, for the matrix pattern with `nnz` entries:

```
gptr : [u32; nnz + 1]          // CSR over destinations
gsrc : [u32; gptr[nnz]]        // bit 31 = negate, bits 0..30 = offset into O
for k in 0..nnz:
    acc = 0.0
    for j in gptr[k] .. gptr[k+1]:
        v = O[gsrc[j] & 0x7FFF_FFFF]
        acc += if gsrc[j] >> 31 == 1 { -v } else { v }
    A[k] = acc
```

- Order inside a destination is ascending (device-kind ordinal, netlist instance index, stamp slot). Sorting instances for layout (7.2) must not change this order.
- Ground rows and columns are dropped when building the lists. Multiplicity `m` is applied inside evaluation so that assembly is a pure signed sum.
- Residual, charge and capacitance use their own lists of the same form.
- Supply and ground-return nets have thousands of contributors. Define the sum as: sequential sums over segments of exactly S = 64 entries, then a sequential sum of the partials in order. Use this definition on CPU as well, so splitting across GPU threads later gives identical bits.
- Parallelise by destination ranges. Each `A[k]` has one writer.
- Linear constant stamps (R, fixed C, source rows) go into a precomputed base array added first: `A[k] = base_g[k] + ag0*base_c[k] + acc`.

For the BSIM4 count of distinct outputs per instance: not derived here (`BSIM4LoadRhsMat` has 206 lines referencing matrix pointers, including branches that SKY130 does not take [V]); the IR pipeline will report it.

### 7.5 What each rule costs on the CPU

| Rule | CPU cost | Notes |
|---|---|---|
| R1 AoSoA | None to positive when vectorised; index arithmetic hurts naive scalar code | required for NEON/AVX anyway |
| R2 branch voltages | one small gather pass; positive for accuracy | |
| R3 indices, no callbacks | positive | |
| R4 explicit state | extra state copy per iteration, negligible [E]; losing per-instance bypass heuristics can cost a lot on latent circuits | add bypass as an active list |
| R5 separate G, C, q | **yes**: extra stores (n_g + n_c rather than the merged matrix) and a combine in assembly | DC mode variant omits q and C |
| R6 own math | usually positive (vectorisable, unlike libm calls) but it is work to write and test to ~1 ulp | port from a permissively licensed source, check licence |
| R7 no implicit contraction | **yes**, lost FMA opportunities, perhaps 5-20% of arithmetic throughput [B]. Recover by writing `Fma` in IR where it is safe | measure |
| R8 gather assembly | **probably yes on one thread**: stamps are written then re-read through an index list instead of added in place. Estimate under 10% of BSIM4 load [E, unmeasured]. Positive for multicore: no colouring or atomics | measure early. In-place stamping is **not** bit-identical to 7.4 (instance sorting changes the order; long rows are segmented), so keep one path and use a direct-stamping prototype only as the benchmark baseline |
| R9 chunking | negligible | |
| R10 select/blend | **yes**: both arms evaluated when lanes diverge | the largest risk for BSIM4; measure lane-agreement rate |
| R11 arenas | none; slight memory padding | |
| R12 batch axis | none at B = 1 if the stride is constant-folded | |

Rules worth a benchmark before being frozen: R1 (W), R7, R8, R10.

## 8. Staging and gates

1. **Now:** IR, AD, interpreter, scalar Rust printer; R2-R9, R11, R12.
2. **Next:** W-lane printer; benchmark R1, R8, R10 against a direct-stamping scalar baseline.
3. **GPU entry gate:** a profile of real target circuits where device load is the dominant cost *and* instance count x batch exceeds ~5k on all CPU cores. If users' circuits do not look like that, stop here.
4. **First GPU step:** CUDA printer, device eval **and** assembly on device, results bit-compared with CPU (R6/R7 make this a fair test).
5. **Then:** GPU-resident Newton loop and batched refactorisation for Monte Carlo; HIP printer.
6. **Apple:** re-evaluate only if Metal gains native f64 or a measured mixed-precision scheme beats the CPU.

## 9. Not determined

- FMA/fast-math control and f64 math behaviour of cuda-oxide and Rust-CUDA; whether rust-gpu exposes `NoContraction`.
- Runtime compile times for NVRTC/hipRTC on a BSIM4-sized kernel.
- Any GPU measurement with a real BSIM4 kernel. The Apple numbers above use a synthetic proxy on a loaded machine.
- Apple latency on an idle machine, and with `MTLIndirectCommandBuffer` or a long-running GPU-resident loop (including any watchdog limit).
- CUDA/HIP launch latency and FP64 ratios on the actual future Linux cards.
- Published results for f32 BSIM4 subthreshold/charge accuracy; none found.
- CPU cost of R8 and R10.

## Appendix: reproducing the measurements

The programs were throwaway code and are not in the repository. What they did:

- `probe/lat.m`, `probe/lat2.m`: command-buffer latency (4.1). Trivial kernel `b[i] += 1` on a shared buffer; 300 (resp. 200) repetitions after 20 warm-ups; threadgroup 64.
- `probe/big.metal`, `probe/big.m`, `probe/big2.m`: synthetic 1500-line f32 kernel, 48 inputs and 24 outputs per instance (4.5).
- `cpu/inv50.cir`, `cpu/inv1000.cir`: ngspice load-time runs (4.4).
- `prec/p.c`, `prec/q.c`: precision table (6.2).
