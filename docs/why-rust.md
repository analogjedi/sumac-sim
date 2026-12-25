# Why the hell did we go with Rust instead of C/C++?!

Fair question. The field runs on C and C++, excellent simulators are written in both, and nobody was ever fired for
choosing them. Also, "the C-colored SPICE" does not work on a T-shirt. The serious reasons, in order:

- **The worst bug in a simulator is a plausible number.** In C, reading one element past the end of an array is
  undefined, and what you usually get is a number. The number gives you a waveform, and the waveform gives you a mask
  set. In safe Rust the same slip stops the run with exit code 3: our bug, sorry. (The innermost matrix loops are the
  exception: their indices are checked once, when the plan is made.) That is one clause of the contract that the
  language enforces for us. The others are our job.
- **Floating point stays where we put it.** GCC, left to its defaults, fuses multiplies and adds wherever the target has
  the instruction, and a fused operation rounds differently. A flag turns that off, if everybody remembers it. Rust
  fuses only where the source says so. "The same bits every time" is hard enough without a compiler that improvises.
- **Threads without folklore.** Safe Rust with a data race does not compile. The few places where our threads share an
  array are marked `unsafe`, so you know where to look. With this many cores to feed, that is the difference between a
  parallel simulator and a random number generator.
- **Same metal.** Rust compiles through LLVM, as Clang does. No garbage collector, no interpreter, nothing to apologize
  for.
- **One source per model.** Generics turn one transistor model into vector code with exact derivatives, and a small
  script derives the version without them. C++ templates can do most of that too. We have read the error messages.
- **It embeds politely.** No state of a simulation lives in a global variable, so one process can hold as many as you
  like. When the kernel trips over a bug of its own and notices, the C interface returns an error code instead of taking
  your program down with it.
- **An army needs a strict sergeant.** This code was typed by [agents, at machine speed](how-it-was-built.md). A
  compiler that rejects data races and dangling pointers in safe code, before the first test runs, is the cheapest
  reviewer we have, and it cannot be talked into anything.

## What it costs us

A compiler that takes its time, fewer EDA engineers who speak the language, and a borrow checker with opinions.

Nor is Rust magic. It will happily compile a wrong equation: every one of the 375 wrong answers in
[our own table](../README.md#the-record) comes from code that compiled. That is what the tests are for.

And it has an escape hatch called `unsafe`. We use it to talk to C and to other simulators, for the threads, and in the
hottest inner loops. Seven of the thirteen crates, every device model and the netlist reader among them, contain none,
and the compiler holds them to it. The first command lists the seven, the second tells you where to look first:

```sh
grep -rl 'forbid(unsafe_code)' crates/*/src/lib.rs
grep -rlw 'unsafe' crates/*/src
```

Allergic to Rust? Call Sumac from C, Python or Swift, or from C++ through the C header, and we will never speak of this
again.
