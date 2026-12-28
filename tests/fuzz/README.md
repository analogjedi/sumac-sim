# A fuzzer for the simulator

`fuzz.py` makes random circuits and finds wrong results without knowing the right ones. It runs each circuit in several
ways and checks relations that must hold between the runs, or within one of them, whatever the answer is. Only of linear
circuits does it know the answer, which it computes itself. A finding is a candidate: a person reads the shrunk deck and
decides. It needs Python 3.9 or later and a program to test, nothing else.

```text
fuzz.py run --exe PROGRAM --seeds 1:500 --out FOLDER        a campaign; the same call goes on with one that was cut off
        [--motifs LIST] [--relations LIST] [--kit] [--ngspice] [--jobs 3] [--timeout 60] [--quiet]
fuzz.py show FOLDER                                         findings by relation, motif and kind, and the worst of each
fuzz.py compare FOLDER [--write]                            a campaign against what the engine did when the list was written
fuzz.py shrink FOLDER SEED RELATION [--budget 600]          the smallest deck that still fails, in FOLDER/shrunk
fuzz.py replay DECK|SEED --exe PROGRAM --relation NAME      one relation on one deck
fuzz.py deck SEED [--motifs LIST] [--kit]                   the deck of a seed
```

`run`, `shrink` and `replay` exit with 1 if a finding proves a wrong result, and with 0 if there is none or only weak
ones (see "What a finding proves"). `--kit` puts SkyWater 130 transistors into every circuit; it finds the kit through
`SUMAC_SKY130` or `SUMAC_REFEREE_ROOT`, and ngspice through the latter. Nothing is written outside the folder given,
except by `replay`, which uses a temporary folder and removes it. Every program runs in a process group of its own and
is ended with all that it started when its time is up, and when `fuzz.py` is told to end: by Ctrl-C (exit code 130) or
by the signals TERM and HUP (143). A campaign that was ended so goes on with the same call. One that was begun under
other rules than today's does not go on: numbers of two sets of rules are not to be mixed.

| File | Holds |
|---|---|
| `generate.py` | the motifs, and how they are joined; `random.Random(seed).random()` is the only source of chance |
| `deck.py` | the small netlist that can be taken apart; `*!` lines hold what `replay` needs |
| `distance.py` | how far two records are apart, and whether one balances |
| `relations.py` | the runs, and the relations |
| `exact.py` | the exact answer of a linear circuit, and how far a record is from it (R8) |
| `laws.py` | what the elements' equations say about the rows of a record (R10) |
| `kinds.py` | which known kind of wrong result a finding looks like |
| `shrink.py` | the shrinker |
| `found/` | a shrunk deck for each known kind that the fuzzer met |
| `seeds/` | the fixed campaign of `tools/check`, and what the engine did with 1000 seeds when the list was written |
| `test_fuzz.py` | planted defects; `SUMAC_FUZZ_EXE=PROGRAM python3 -B tests/fuzz/test_fuzz.py` |

## Tolerances

One tolerance of a quantity is `reltol` times its largest magnitude in the reference, plus 1 uV or 1 pA. The limit is 20,
as in `tests/families`, and 2 where only rounding may differ. Three distances are taken for every recorded quantity:

* **end**: the last rows.
* **area**: the areas under the two lines, against `reltol` times the area under the magnitude.
* **tube**: every row of one run against the other's line, within 20 `reltol` of the row's time, and the same with the
  two exchanged, so that a pulse that one run stepped over shows. A time in the first hundredth of the run gets the
  slack that the end of that hundredth has, as the engine's resolution of time does: 20 `reltol` of nothing is nothing.
  Rows less than the slack before the end of the run are not judged by the tube, because what one run shows there the
  other may show after its end. The end and the area judge them.

The engine also writes rows at which nothing was solved: with them the straight lines hold the charge that a source has
delivered ("Rows of a transient analysis" in docs/manual.md). What a current is there is no value. So every circuit runs
once more with `--points-only`, which tells one kind of row from the other. The end and the tube look at points, the area
at all rows. A program that does not know this option is taken to have no other rows.

Conditions that are part of the check:

* Between rows, the line or the cubic through the rows counts, whichever is nearer, as in `tests/referee/measure.py`. A
  long step on a smooth curve is no mistake.
* If an edge falls into the last 20 `reltol` of the run, the end and the area get the same slack in time as the tube. An
  oscillator that is a little late may stand on the other side of its last edge. An edge is a change by more than 40
  tolerances there, or by more than 20 in a quarter of that time: what drifts evenly over the run changes by 20 at most.
* A current that may contain a charge moved in no time (its source is in a loop of capacitors, diodes, transistors and
  sources, one of them behavioural or controlled, and something jumps) has no tube: the height of such a spike is the
  charge over the length of whatever step was taken. Its area and end are judged.
* The current of a source at a large capacitor contains the rounding of the voltage over the step. That much is allowed.
* The tube of a current begins with the end of the first step. The row at time 0 is the state at rest.
* If a run starts with `uic` and a capacitor has another voltage in the first row than it was given (by more than 20
  tolerances), charge has moved in no time. Where it goes through a diode, it goes on by the same part of a volt in every
  decade of time, and the record holds as much of it as its second row is early. So there the tube and the area of all
  currents begin at the end of the first window of the tube, 20 `reltol` of a hundredth of the run.

## Relations

| | What must hold | When it says nothing |
|---|---|---|
| R0 run | the run ends within the time limit and before its record has 512 MB, which covers the run and holds only numbers; or with an exit code above 0 and a message | an honest stop is counted apart; so is a record of more than 60,000 rows |
| R1 refine | the run at `reltol` is within 20 tolerances of those at `reltol`/10 and /100 | the two tight runs differ by more than 20 tolerances of the looser; or, with given voltages, a start one tolerance off changes as much |
| R2 print step | print step /7 and x5 change nothing beyond 20 tolerances | as R1 |
| R3 order and names | shuffled lines and renamed nodes change nothing beyond 2 tolerances | as R1 |
| R4 record balances | at every node where all currents are known: charge from the sources = charge of the capacitors + charge through the resistors, within 20 `reltol` of all that moved in the stretch, over the run and every stretch of a tenth of it or more | a node has an element whose current is not known |
| R5 ammeter | 0 V in series with one element: voltages within 20 tolerances, and the ammeter reads the element's current | voltages: as R1; the readings: at a row that holds a charge, see "Corners and jumps" |
| R6 linear scaling | sources times k give results times k within 2 tolerances | an element is not linear |
| R7 second simulator | the run is within 20 tolerances of ngspice with tight tolerances (`--ngspice`) | a switch or something that jumps; the two references disagree (counted apart) |
| R8 exact answer | linear circuits: no step adds more than 20 tolerances to the row that it began with, in the runs at `reltol`, /10 and /100; and the lines of every current at `reltol` hold the charge that moved, within 20 `reltol` of all of it | an element that `exact.py` does not know: a switch, a diode, a transistor, a behavioural source that is no list of jumps |
| R9 flux balances | for every coil: the area under its voltage = the change of its flux, that of coupled coils included, within 20 `reltol` as in R4; in the run at `reltol` and, if that is looser, in the tight run at 1e-4 | there is no coil |
| R10 device laws | at every row every source has the voltage that its line in the deck gives it; and at nodes where nothing stores charge the currents add up to nothing, each by the element's own equation from the recorded voltages; within 20 tolerances, in the runs at `reltol`, /10 and /100 | sources: a behavioural one that looks at a voltage. Nodes: an element whose current is neither recorded nor known by an equation; a row that holds a charge |

R0 looks at the run at `reltol` only. If another run crashes, has no end or leaves a record that is not one, that is a
finding of the relation that asked for it, and of R1 for the two tight runs.

## What a finding proves

A run is right if it is within 20 of its own tolerances of the truth. That is the limit of the circuit families, and it
leaves room between two runs that are both right. A relation can therefore be violated without a wrong result. Such a
finding is **weak**: `seeds.jsonl` keeps it under `weak` and not under `findings`, `show` counts it apart, and it does
not change the exit code. The limits themselves are the same for both.

| | Violated beyond | Proves that a run is wrong beyond | Why |
|---|---|---|---|
| R0, and any run without an end | | always | rule 3 of the engine's contract. On a busy machine repeat a finding "within 60 s" with a larger `--timeout` |
| R1 | 20 | 22 | 20 for the run, and 20 of a tenth for the run at `reltol`/10. If the tight runs of a linear circuit disagree, one of them is wrong; see "Adds up" |
| R2, R5 | 20 | 40 | both runs have 20. An ammeter that does not read the current behind it is wrong beyond 20: that is one record, and one node |
| R3, R6 | 2 | 40 | the same. Below that the result depends on the order of the lines, or does not scale, and may be right all the same |
| R4 | 20 of the charge in the stretch | 20 of all the charge that moved at the node in the run | a record that is exact at every row leaves out a triangle after a corner, and in a stretch where little moves that is much |
| R7 | 20 | 20.2 and the distance of ngspice from the run at `reltol`/100 | ngspice is no better than that distance |
| R8 | 20 added by a step, or 20 of the charge | 20, if the row is as far from the truth too; 20 of the charge that is left with slack in time | the reference is exact |
| R9 | 20 of the flux in the stretch | 20 of all the flux that moved in the run | as R4 |
| R10 | 20 | 20 | rule 1 of the contract: a row is a point where every element was evaluated, and the currents balance there. The engine takes a balance to 7 tolerances (`trtol`) for exact |

R1, R3, R5, R6 and R7 take the runs at `reltol`/10 and /100 for right where they agree. That is assumed and not proven.

**Peaks.** The tube looks both ways, so it differs also where one run shows a peak lower than the other, or not at all.
That alone proves nothing. The rules for the record that the engine is to get promise that every row is right and that the
lines of a current hold the charge, and nothing else between two rows. The height of the current in the row of a jump is
even said to depend on the print step: it is the charge over the length of the crossing. So R1, R2, R3, R5, R6 and R7 ask
the finest run of the circuit, that with a seventh of the print step at `reltol`/100 (R7: ngspice), about every
quantity whose tube differs. The finding proves something if one of the runs

* records a value that the finest run does not go through within the slack in time, by more than 22 tolerances. In a
  current, a row that comes no later after another than the crossing of a jump takes counts only between two others that
  are as wrong. A row does not count at all while the finest run goes over what happens in one step or two and says
  nothing of it. That is so in an edge of a source that is as short as the crossing of a jump, and after every jump if no
  tight run with the short print step has a result, for then the finest needs longer to get over a jump than another; or
* shows a peak that the finest run does not, or leaves one out, and there is too much in it: the charge under the two lines
  of a current differs there by more than 20 tolerances times the longest step, where the rules allow 1; or a peak of a
  voltage is missing that lasts longer than the crossing of a jump.

If a capacitor has another voltage in the first row of the finest run than it was given, that row shows what the first step
has made of the start. The finest run then says nothing of what a voltage is before its second row.

Otherwise the finding is weak and says "only the height of a peak differs". Where several quantities differ, the first
that proves something is the one that is reported.

**What that is worth.** The seeds 20001 to 23200 give 1005 findings with version 0.0.1, as it was on 24 December 2026, 298
of them of R1, R2, R3 and R5. Each of these 298 was held against something else, with the questions from above: is a
recorded value or a charge wrong by more than the limit, or is a peak left out that has too much in it? The answer was yes
every time: for 261 by ngspice, with steep edges in place of the jumps; for 28 by runs of the same program at a hundredth of
the tolerance and a thousandth of the print step, and again with another integration method; and for 9 by a formula, by the
charge that the recorded voltages ask for, or because a run had no end. Of 40 findings drawn at random from those of all
relations, all 40 were real.

The rules were not always that good: 11 of 469 such findings were false with an early set, and one of 299 with a later one.
They are the reason for most of the section "When there is no verdict". And an engine of another make brings out others.
Two experimental ones had one false finding each with the rules that all 298 above had passed. One of them writes its
currents so that the lines between the rows hold the charge, and of the other no tight run with the short print step had
a result there. With the rules of now all their 559 findings of these relations have stood the same test, from the seeds
1 to 1000 and 20001 to 23200. So hold the first findings of a new engine against something else before you believe the rest.

**R4 against the whole run.** The notes of R4 in `seeds.jsonl` have three more numbers. `whole` is the largest imbalance
of any stretch against all the charge that moved at the node in the run, which is how the families judge charges.
`lasting` is what is left of it when each end of a stretch may move by the slack in time of the tube, as a charge that
comes a step before or after its voltage is not missing; the end of the run does not move. It decides whether the
finding is weak. `strict` is described below. A finding that is weak in a long run may show a real defect when the run
is shortened to the edge it names: the whole run dilutes one edge among many.

## The exact answer

Between two corners of its sources a linear circuit has a matrix exponential for an answer. `exact.py` writes the
equations with rational numbers, eliminates them exactly down to the few unknowns that are true states, and carries these
from row to row of a record. The docstring there has the steps. Currents have their exact charge as well, also where a
source jumps and the charge moves in no time.

Its own digits are checked in `test_fuzz.py` against formulas: 40 digits for a ramp into a resistor and a capacitor, 10
to 12 in the double precision that judges a record. Put back into the equations of 296 random circuits, the answers leave
no more than 1.4e-7 of the largest term, and that only in edges that last a few of the engine's instants, 3e-12 of the
time. There the rounding of all times to 2^-64 of the run makes that much; where no edge is shorter than a picosecond it
is 3e-10.

**What is judged.** The engine promises a budget for the error of each step, and none for their sum. By its own estimate a
step may be off by 1.75 tolerances, and by up to 5.3 where it cannot know better. So the answer is carried on from
every recorded row, as it is recorded, to the next, and what the step has added must be below 20 tolerances. That is the
limit of the families, and it leaves the engine's estimate room for a factor of four. The run at `reltol`/100 shows best
what does not fall with the tolerance, such as a time scale that is a little off.

**Adds up.** A coil and a capacitor that ring for a thousand periods with 0.1 % too long a period are a thousand
tolerances off in the end, while no step is off by one. The verdict is then `adds up`: the result is beyond the limit, no
step is to blame, and what grew is the length of the run. It is counted apart like a weak finding and does not change
the exit code. No linear circuit amplifies errors, so where its tight runs disagree one of them is wrong, and R1 asks R8
which it is. If R8 finds a step to blame, that is a finding; if it finds none, the errors add up; and if it has no answer,
as for a behavioural source with a smooth step, the finding is weak. R1 and R7 also ask R8 before they call the run at
`reltol` of a linear circuit wrong.

**Corners and jumps.** A row within one instant of a corner (4096 units of rounding of the time, twice) may show either
side of it. A jump that the engine has to look for is crossed within a millionth of the longest step or 8 instants, and a
row that close may show either side too. Where several sources have events that near, each may be before or after its own.
A current that carries a charge moved in no time is judged by the charge alone
until the row after the jump. Later than that a jump is late, and the voltage of its source says so. R8 and R10 allow no
other slack in time, while the tube would forgive 20 `reltol` of it: the contract lets a jump be late only as long as no
unknown moves by more than its tolerance.

**Rows that hold a charge.** The rules for the record that the engine is to get write two rows whose currents are not
those of a solved point: the row that ends the crossing of a jump, and a second one right after a corner. They are written
so that the lines hold the charge that moved. So the currents of a row that comes no later after another than a crossing
takes are judged by their charge only (R8), or not at all (R5, R10). Its voltages are judged as everywhere. And two rows less
than 64 units of rounding apart have no step between them whose rounding could excuse a current.

A circuit that starts from given values (`uic`, `.ic`, `ic=` of a capacitor or a coil) is carried on from what its record
has at time 0, and that must be what was given. Where given voltages contradict each other or a source, charge moves in no
time and nothing is asked of time 0.

## When there is no verdict

**A circuit without an answer.** If the tight runs disagree on a voltage, the circuit amplifies errors, and a difference in
R1, R2, R3, R5, R6 or R7 counts as `no verdict`. If they disagree on a current only, that current alone is left out, and
the finding says so. R4 needs no reference: it is a statement about one record.

**A latch that is let go near its balance** may have tight runs that agree, both on one side by a hair. So where a circuit
starts from given node voltages (`.ic`) and R1, R2, R3, R5 or R7 is about to say `violated`, the run at `reltol`/10 is made
twice more, with every such voltage one tolerance of `reltol` higher or lower in turns. If the two differ by more than 20
tolerances in a voltage, a run at `reltol` may end in either state: there is no verdict, whatever the finding was about. If
they differ in currents alone, those are left out. A latch without a capacitor may take any of its solutions, as nothing in
the deck says which; for the two runs it gets one that is loaded in a millionth of the run, and then the start decides.
This has a price. With version 0.0.1 it took 32 findings of 3200 seeds away. 9 were false. The other 23 are errors that far
tighter runs confirm, in circuits that make more than 20 tolerances of one at the start.

**R4 at nodes that no source holds.** The charge of a capacitor is computed from a voltage that is known to one tolerance
only, so the charge of one tolerance of that voltage is added to the tolerance. A step over which a resistor's
voltage changes by less than one tolerance adds that change over the step. While the engine crosses a jump, that voltage
may fall from 4 V to 2 V between two rows, and the line between them has an area that never flowed: half the change times
the step is taken off the imbalance, as the jump may have come anywhere in the step. (R9 does not do that: a coil whose
current is cut off has all its flux in such a line.) Between nodes held by sources nothing is added: their voltages are
exact. The number without these allowances stands in `seeds.jsonl` as `strict`. The sum of a current over the run is known
to 1e-12 of itself, which matters where diodes lie between ideal sources and 1e58 A flow.

**R6** multiplies `vntol`, `abstol` and `chgtol` by k as well. They are what does not scale otherwise.

## Circuits

One to three motifs, joined at a node, through a resistor, a capacitor or a controlled source: `ladder`, `clamp`, `zener`,
`twoswitch`, `relax`, `caploop`, `pump`, `rectifier`, `converter`, `coupled`, `latch`, `chain`, `microstep`, `steer`,
`breaker`, `precharged`, `together`, `dropper`, `pair`, `stage`, and with `--kit` `inverter`, `gate`, `kitlatch`. The
docstring of each function in `generate.py` says what it is. Every deck has at most 12
nodes, no loop of voltage sources and coils, and a path to ground from every node (a diode or an open switch counts as
one). Where a node has a capacitor and elements whose current is not recorded, ammeters are often put in, so that R4 can
be checked there.

A test counts what the first 1000 circuits contain: every kind of element, `ic=`, steady and behavioural currents, diodes
with a junction capacitance and a transit time, both kinds of bipolar transistor, MOS transistors of BSIM3 and BSIM4 with
model cards of their own, 400 V and more beside a diode, and two events within ten instants, each in at least one circuit
of a hundred. Another test gives ngspice one small deck for each of the newer elements and compares the answers.

## The fixed campaign

`tools/check` runs the tests of the fuzzer and 240 seeds that the engine passes. A seed that fails there prints the command
that shows the finding again. `seeds/expected.txt` lists what an engine of 25 December 2026, between the versions 0.0.2 and
0.0.5, did with the seeds 1 to 1000: 31 with a finding, each with the kind that it looks like, 3 that stopped, and 242 that
came near a limit. Of the 31 findings 25 are among the 177 circuits that ask for `gear` or `trbdf2`, whose rows do not hold
the charge, and 6 among the other 823. (With version 0.0.1, before the steps were drawn, 199 had a finding and 19 stopped.)
What is not listed is right with half of every limit to spare, so that another processor or system library does not change
it; the 240 are the first of these. Another engine is held against the list with

```text
fuzz.py run --exe PROGRAM --seeds 1:1000 --out FOLDER
fuzz.py compare FOLDER
```

which names every seed that got worse, with the command that shows it, and counts by kind which of the expected
findings are still there. It exits with 1 if a seed got worse.

The list belongs to the generator and to the rules it was written with, and `compare` and the fixed campaign refuse it after
a change of either. Then run the seeds again with the engine before your change, look at what is new, and write the list
with `fuzz.py compare FOLDER --write`. The same is due when a better engine has been taken in: a finding that is gone stays
allowed as long as it is listed.

**Kinds.** `kinds.py` guesses from the elements around the quantity that a finding names; its table says what the names
mean. The guess sorts hundreds of findings, so that those which look like none of the known kinds, marked `?`, stand
out. It proves nothing: a new defect at a capacitor across a source would be called `held`.

## Reading a shrunk deck

The head says which relation fails, by how much and where, and which runs show it. The shrinker keeps the relation and
the kind that the finding looks like, not the defect: with several defects in a circuit it may end at another one than
the first. A finding that proves a wrong result goes on proving one, though it may prove less. The shrinker does not
take a step that makes the circuit ill-posed, that puts a capacitor straight across a source where there was none, or
that joins a controlled source to the node that it looks at, which would make it a resistance. When a shrunk deck
looks harmless, read the original in `decks/` before calling the finding a false alarm: of 20 drawn at random, 5 had
slid to a weaker effect while the original showed a real mistake. (That was before the shrinker looked at the kind.)

`found/` holds decks that the fuzzer found with version 0.0.1, one for each known kind of defect, shrunk by the shrinker or
by hand. The head of each has the right answer. `replay` shows whether a program still has the defect. `ringphase.cir`
alone shows none by the engine's contract: the errors of right steps add up there. The seeds that the heads name are
those of the generator with its first thirteen motifs, `ladder` to `microstep`, except in the decks `creep*.cir`. These are
runs without an end, each for a reason of its own: a relay whose coil carries exactly the current at which it switches,
a ring that dies by formula and not in the engine (`creep-ring.cir`), and the rounding of a capacitor's charge that passes
for a current (`creep-noise.cir`); and three that version 0.0.1 passes, `creep-record.cir`, `creep-meter.cir` and
`creep-accept.cir`, for the two experiments with new rules that were built on it.

## What it cannot tell

* **A scale that is a few per cent off and that no equation here has.** All runs of a program share it, and ngspice does
  not help, because the tube forgives 20 `reltol` of the time. R8, R9 and R10 know the equations of the linear elements,
  of switches, and of diodes without charge. They do not know transistors, and a diode with junction capacitance or
  transit time leaves its nodes without a verdict. A capacitor in a circuit that is not linear is checked by R4 only, and
  only where all other currents of its node are known.
  What is seen: each of these was planted in a copy of the engine, which then ran the circuits of the seeds 10001 to
  10500. 126 of them have a coil and 98 a sine source. New findings came up in 68 for coils 3 % too large (64 by R9,
  and 53 more of R9 are weak, where the unchanged engine has one), in 76 for capacitors 3 % too small (39 by R4, 40 by
  R8), in 96 for sine sources 1 % too fast, in 120 for a switch threshold 5 % too high and in 142 for a thermal
  voltage of diodes 3 % too high (the last three by R10, but for one seed). R1, which compares runs, saw the coils in
  one seed and the sines in none.
* **A defect that the tight runs share or that spreads them, in a circuit that is not linear.** Where the runs at
  `reltol`/10 and /100 disagree on a voltage, the rule is `no verdict`: the circuit may amplify errors. That hides a latch
  of SKY130 inverters let go near its balance, which decides 100 to 250 `reltol` too early. A high count of `no verdict` in
  `show` deserves a look.
* **What every run misses.** Two switches that are closed together for 0.22 ps charge a node to 1.93 V. Version 0.0.1
  steps over that at every tolerance and every print step and leaves the node at 25 mV, so all relations hold (seeds 23194
  and 21160). R7 is no help, as it leaves out circuits with switches. An engine that does follow such an event may even
  get a finding for the last per cent that it is wrong, where the one that misses it gets none.
* **A spike in a single row.** A row that follows another as closely as the end of a jump may hold a charge, so its current
  is not judged by itself. Where nothing jumps it may be the rounding of a capacitor's charge, and of any size: one of the
  experiments has 0.14 A in a row 9e-18 s after the last, where 0.31 mA is right (seed 21721). Such a finding is weak.
* **What adds up.** Whether an oscillation that is out of phase in the end is acceptable is for a person to say. The
  fuzzer only says that no step was wrong.
* **What the generator never makes**: a series resistance in a diode or a transistor, model parameters of MOS transistors
  other than the version, transmission lines, subcircuits, `sffm` and `am` sources, parameters and expressions, `table()`,
  a temperature other than 27 C, `m=`, a largest step or a start time of `.tran`.
* **The last part of a run.** 20 `reltol` of the time before its end only the end and the area are judged: a fifth of the
  run at `reltol` 1e-2.
* **Linear circuits are not free of findings.** A source at a capacitor, or a node that settles faster than the first step
  after a corner, has right voltages at every row, and yet the straight lines of the record carry the wrong charge. R4
  says so, and a finding that is not weak is one that the circuit families would call wrong as well.

A change of the generator changes what every seed means. The test of the generator holds a digest of its decks and fails
then, so that it does not happen unnoticed; campaigns keep the decks of their findings.
