# Digital models for Sumac

Each tool here turns a model into a shared library with the C interface of
`crates/sumac-cosim/include/sumac_cosim.h`. The kernel loads any of them with
`Library::open`; `docs/spec/cosim.md` describes the protocol.

```
python3 cosim/build.py verilator --top sar -o libsar.dylib cosim/examples/sar.v
python3 cosim/build.py icarus    --top sar -o libsar.dylib cosim/examples/sar.v
python3 cosim/build.py python    --class Pwm -o libpwm.dylib cosim/examples/pwm.py
```

`-G NAME=VALUE` sets a parameter of the top module, `--phase clk=1` applies an
input after the others that change at the same moment, `-D`, `-I` and
`--pass=FLAG` go to the compiler. On Linux the names end in `.so`.

`python3 cosim/build.py check` says what is missing here. Verilog needs Verilator
5.046 or Icarus 13.0, and up to 26.04 the packages of Ubuntu are older: the manual says
[how to get them](../docs/manual.md#getting-verilator-and-icarus). A Python model
runs in the Python of an activated virtual environment, of uv or of the system, and
never in conda's by itself:
[which one, and how it gets its packages](../docs/manual.md#which-python-a-model-runs-in).

## Examples

| Example | Files | What to expect |
|---|---|---|
| SAR ADC controller, DAC is an R-2R ladder | `examples/sar.v` | code = floor(vin / 1.8 V x 256) |
| PLL divider and phase detector, charge pump and filter | `examples/pll.sv` | locks to 80 MHz at 0.8 V |
| Digital PWM of a buck converter | `examples/pwm.py`, `pwm.v` | 3.3 V to 1.8 V |

The circuits are in `host/src/lib.rs`. To run one, and all tests:

```
cargo run --release --manifest-path cosim/host/Cargo.toml -- pll verilator
cargo test --release --manifest-path cosim/host/Cargo.toml -- --test-threads=4
cargo run --release --manifest-path cosim/host/Cargo.toml --example cost
```

## Which to use

|  | Verilator | Icarus | Python |
|---|---|---|---|
| Values | 0 and 1 | 0, 1, X, Z | 0 and 1 |
| Says when it acts next | yes | no | yes |
| Several in one simulation | any number | one, or set `Settings::quantum` | any number |
| Real inputs | read when needed | need `Setup::sample` | read when needed |
| Cost of an event | 50 to 90 ns | 7 to 9 us | 1 to 3 us |

The same Verilog gives the same waveforms, to the femtosecond, with Verilator and
Icarus (`host/tests/adapters.rs`), with these exceptions:

* **X and Z.** Verilator has neither. `build.py` refuses a source that assigns Z
  (`--allow-z` if it stays inside) and an output that nobody drives. An X, or an
  uninitialized register, silently is 0 there and X with Icarus: initialize
  everything.
* **`always @*`** does not run for values that inputs have had since time 0 with
  Icarus; Verilator evaluates it anyway. Use `always_comb`.
* **Delays finer than the module's precision** are rounded by Icarus, as the
  language says, and not by Verilator, which counts in femtoseconds here. Write
  delays that the `timescale` of their module can express.
* **Races** in the source (two processes, one time, no defined order) may come
  out differently. That includes inputs that change together and pass through
  logic before a flip-flop: say with `--phase` which is first.

## Things to know

* An output is only reported if it is connected, or if `Setup::watch` asks for
  it.
* Vectors must be declared `[N:0]`; inouts and unpacked arrays are refused.
* Real values cross at the times the engine runs. For Icarus, sample at the times
  at which the model reads them: what is handed over at a moment is there before
  the model does anything at that moment.
* `$finish` ends the simulation; `$stop`, `$fatal` and failed assertions are
  errors.
* A Verilator model whose logic does not converge is an error like any other. One
  that loops without delay within a process hangs the program, because nothing
  can interrupt it. With Icarus a loop is reported after `timeout=` seconds
  (default 60). The end of the simulation, with all `final` blocks, may take as
  long. This is an argument of `LibraryOptions`; all other arguments of HDL
  models are plusargs.
* `LibraryOptions::seed` seeds `$random` with Verilator. Icarus does not use it.
* A Verilator model may read any node with the DPI functions
  `sumac_probe_open` and `sumac_probe_read` (see `host/tests/models/probe.sv`).
* Libraries made by the Icarus and Python paths refer to files by absolute path.
* A Python model runs in the Python for which it was built. If another version is in
  the process already, it is refused.
* Nothing here can save and restore its state.
* Sumac computes the same bits on every platform ("Determinism" in
  `docs/architecture.md`), and a model does so as long as it only adds,
  multiplies, divides and takes square roots: `build.py` forbids the compiler of a
  Verilator model to fuse a product and a sum, which it would do on arm64 and not
  on x86-64. What a model takes from the mathematics of its system, `$sin` or
  `math.exp`, has other last bits elsewhere.

## SystemC

`systemc/sumac_sc.h` puts `sc_module`s behind the same interface; its comment
shows how. **It is untested**: SystemC is not installed here, and the header and
`examples/pll_sc.cpp` have only been compiled against the declarations in
`systemc/standin/`.

## Licenses

Everything here is under the Mozilla Public License 2.0, like the rest of Sumac:
see `LICENSE` and `COPYRIGHT` at the root of the repository, and `THIRD-PARTY.md`
there for what follows the work of others. `icarus/vpi_ieee1364.h` declares the VPI
from the IEEE standard; no header of Icarus is used.

The VPI module runs inside `vvp` (GPL), and a Verilator model library contains
the Verilator runtime (LGPL-3.0 or Artistic-2.0). Neither program is in this
repository: `build.py` brings them together on your machine. Whoever passes the
result on has their terms to follow as well as ours, and section 3.3 of the MPL
allows the combination.
