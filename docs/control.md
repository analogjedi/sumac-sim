# Commands in the netlist: the `.control` block

Between `.control` and `.endc` a netlist says what is to be done with the circuit: run an analysis, change a value, run
it again, work out a number, write a file. The language is that of ngspice, and a block that `ngspice -b` carries out
does the same here. What is different stands [at the end](#what-is-different).

A block is one of three ways, and not always the shortest. For the same runs with other values there is the `.step`
card, which uses all cores ([sweeps.md](sweeps.md)). For a number out of a waveform there is `.meas`
([measure.md](measure.md)). A block is for what these two cannot say: an analysis whose values depend on the one before,
a condition, a loop that ends when something is good enough, a table in a form of your own.

## One example

A low-pass is measured for three resistors, and the numbers go into a file:

```sh
cat > "$W/low.cir" <<'END'
a low-pass for three resistors
v1 in 0 ac 1 pulse(0 1 0 1n 1n 1 2)
r1 in out 1k
c1 out 0 1n

.control
echo "R/Ohm corner/Hz rise/s product" > corners.txt
foreach r 1k 2k 5k
  alter r1 = $r
  ac dec 100 1k 10meg
  meas ac corner when vdb(out)=-3.0103
  set corner = $&corner
  tran 10n 25u
  meas tran rise trig v(out) val=0.1 rise=1 targ v(out) val=0.9 rise=1
  let product = $corner*rise
  echo $r $corner $&rise $&product >> corners.txt
end
wrdata last.txt v(out)
.endc
.end
END
(cd "$W" && "$F" run low.cir && cat corners.txt)
```

```text
R/Ohm corner/Hz rise/s product
1k 159155 2.19723E-06 0.3497
2k 79577.5 4.39445E-06 0.3497
5k 31831 1.09861E-05 0.349699
```

Pencil and paper say 1 / (2 pi R C) = 159,155 Hz for the first corner, R C ln 9 = 2.19722 us for the first rise time,
and ln 9 / (2 pi) = 0.349699 for their product, whatever the resistor. `last.txt` has the last step response in two
columns, time and voltage.

## Variables, vectors and plots

There are two kinds of names, and mixing them up is the usual mistake.

- **A vector** is a row of numbers that belongs to the results: `v(out)`, `time`, or your own with
  `let gain = vdb(out)-vdb(in)`. Vectors take part in expressions by their name.
- **A variable** is a word of the block: `set r = 5k`. `$r` puts it into any line, as if you had typed it there.
- `$&gain` turns the value of a vector into a word, with six digits. That is how a number gets into an `echo` or into the
  line of another command.

A vector of a `tran` also has elements at which [nothing was solved](manual.md#rows-of-a-transient-analysis): they hold
the charge that has flowed. `length`, `integ` and `x[k]` count them, `write` and `wrdata` write them. `print` leaves them
out, so the numbers of its rows have gaps, and so do `vecmax`, `vecmin`, `mean` and all that asks what a signal was.

**Every analysis makes a new plot**, the set of its vectors, and makes it the current one. The plots are called `op1`,
`tran1`, `ac2` and so on; `echo $curplot $plots` shows where you are. In the example `corner` belongs to the plot of the
`ac`, so after the `tran` it is out of sight. `set corner = $&corner` carries it over. The other ways are its full name
`ac1.corner`, or `setplot ac1` to go back. What you make with `let` before the first analysis lies in the plot `const`,
which is always in sight. That is the place for a counter.

| You write | You get |
|---|---|
| `$name` | the value of the variable |
| `$name[2]`, `$#name`, `$?name` | the second word of a list, the number of its words, 1 or 0 for whether there is such a variable |
| `$&name`, `$&v(out)`, `$&tran1.x` | the value of a vector; all its values if it has several |
| `{$name}k`, `out_{$name}.txt` | braces say where the name ends. Dots and digits belong to a name: `$name.txt` looks for `name.txt` |
| `"two words"`, `'two words'` | one word. A `$` counts inside both |
| `set vdd = 1.80`, `set vdd = "1.80"` | the number 1.8, the text 1.80. Only double quotes keep a text from becoming a number |
| `(a b c)` behind `set list =` | a list |

These variables are there without your doing: `curplot`, `curplotname`, `curplottitle`, `plots`, and `inputdir`, the
folder of the netlist. Below the folder in which you started `sumac` it is the way from there, so that
`$inputdir/out.txt` is a file that a block may write.

**What goes on inside a device** has the names `@m1[gm]`, or `@m.x1.m1[gm]` for the transistor `m1` of the subcircuit
`x1`. It is one number, the one at the end of the last analysis, unless `save @m1[gm]` stands before that analysis and
keeps them all. Variables may stand in the name, in braces, and in the brackets. So this prints the operating point of
three transistors:

```text
op
foreach dev m1 m2 m3
  foreach what id gm gds vth
    print @{$dev}[$what]
  end
end
```

A line that begins with `*` or `#` is a remark, and `;`, `//` or ` $ ` begin one behind a command. `+` at the start of a
line continues the one before. Names and commands are read without regard to case; file names and the words of `echo`
keep theirs; `set` and `foreach` make small what is typed there, but not what a variable puts in, and `setcs` is a `set`
that keeps all. Several blocks, those of included files too, are one block in the order in which they are read.

## Decisions and loops

This looks for the resistor `r1` that leaves 1 V at `out`:

```text
let tries = 0
while tries < 20
  let tries = tries + 1
  op
  if abs(v(out)-1) < 1m
    break
  else
    let better = @r1[resistance]*v(out)
    alter r1 = better
  end
end
```

| Statement | It carries out the lines up to its `end` |
|---|---|
| `if X` ... `else` ... `end` | if X holds, or else the others |
| `while X`, `dowhile X` | as long as X holds; the second at least once |
| `repeat 10`, `foreach name a b c` | ten times; once for each word, which is then in `$name` |

`break` leaves a loop, `continue` goes on with its next round, `label here` and `goto here` jump. X is an expression, and
holds if any of its values is not 0. A loop that has gone round a million times in all is stopped together with the
block, because that is a mistake as a rule. `set looplimit = 1e8` allows more. So is one whose rounds have left more than
4 GB of plots, variables and output in memory: `destroy all` in the loop lets go of the plots that are done with, `save`
takes fewer signals, and `set memlimit = 3e10` allows 30 GB. Ctrl-C ends a block after the command that it is at, and an
analysis at once; a second Ctrl-C ends the program there and then.

## The commands

| Command | What it does |
|---|---|
| `op`, `dc ...`, `ac ...`, `tran ...`, `noise ...`, `tf ...`, `sens ...`, `pz ...` | the analysis, with the words of its card. The plots of the last three are called `tf1`, `sens1`, `pz1` and so on |
| `run` | the analyses that stand as cards in the netlist, with their `.meas` |
| `print X ...` | numbers; for longer vectors a table. `print all` shows everything in the plot. `set numdgt = 12` gives more digits |
| `let x = EXPRESSION`, `let x[3] = ...`, `unlet x` | makes a vector or changes one |
| `set x = WORDS`, `unset x`, `strcmp x A B` | makes a variable. `strcmp` makes it 0 if the two texts are the same |
| `echo WORDS`, `echo -n WORDS` | prints them, the second without ending the line |
| `meas tran NAME ...` | [measures](measure.md#meas) in the current plot. The result is printed and is a vector of that name. A measurement that finds nothing says why, makes no vector, and is no error |
| `alter r1 = 3k`, `alter v1 dc = 2`, `alter m1 w = 2u`, `alter @m1[w] = 2u` | replaces a value of a device from the next analysis on |
| `altermod npn1 bf = 80` | the same on a model card |
| `alterparam rl = 3k` | replaces a `.param` of the netlist. It counts after a `reset`, as in ngspice |
| `option reltol = 1e-5`, `set temp = 85` | the option of the netlist, from the next analysis on |
| `save v(out) i(v1)`, `save all` | what the next analyses record |
| `reset` | the netlist anew: takes back `alter`, `altermod`, `option` and `save`, puts `alterparam` in force, draws new random numbers, for `trnoise` and `trrandom` too |
| `write FILE X ...` | a raw file of these vectors, or of the whole plot. `set filetype = ascii` writes text, `set appendwrite` adds to the file |
| `wrdata FILE X ...` | columns of numbers, for each vector its scale and its values. `set wr_singlescale` writes the scale once, `set wr_vecnames` a line of names on top |
| `linearize X ...` | a new plot of a transient on even steps |
| `fft X ...` | the spectrum of the current plot, as a new plot. `set specwindow = blackman` chooses the window |
| `fourier 1k X ...` | harmonics and distortion over the last period, like `.four` |
| `setplot NAME`, `setplot new`, `destroy NAME`, `destroy all` | chooses a plot, makes an empty one, throws one away |
| `display`, `listing`, `version`, `rusage` | the vectors of the plot, the netlist, the program, the time used |
| `compose x values 1 2 5`, `compose x start=0 stop=1 step=0.1` | a vector from numbers |
| `define gain(a,b) db(a)-db(b)`, `undefine gain` | a function for expressions |
| `settype`, `setscale`, `setseed` | the unit of a vector, the scale of a plot, the seed of the random numbers |
| `quit`, `quit 1` | ends the block, and nothing after it is run. Any number but 0 makes the exit code 1 |

Expressions are those of [measure.md](measure.md#expressions) without the quotes, and have `vector(n)`, `length(x)`,
`x[3]`, `x[1,5]`, `minimum(x)`, `maximum(x)` and the random functions `sgauss(0)`, `sunif(0)`, `rnd(x)`, `poisson(x)` and
`exponential(x)` besides.

**A trap that comes with the language:** in `echo` and `print` a `>` sends the output to a file, so `print a > 2` writes
`a` into a file with the name `2`. Write `gt` there, or do the comparison in a `let`.

**Changing one value.** `alter r1 = 3k` replaces the number that the netlist has, before any analysis begins, and the
circuit is worked out anew from it. So the result has the same bits as a run in which you typed the value. `alter` also
takes `x1.r2` for a device in a subcircuit, or `r.x1.r2`, as ngspice writes it. What cannot be replaced is refused at
once, by name.

## After the block

Then come the cards: every analysis that stands in the netlist outside the block, with its `.meas`, `.print` and `.four`.
If a `run` in the block has done them and nothing was altered since, its results are used. A netlist without such a
card ends with the block, and so does one whose block ends with `quit`.

With a `.step` card or several temperatures the block runs once for each step, with the values of that step, one step
after the other. A file that every step writes under one name holds the last one in the end, and a warning says so. Give
the number to the block, and the name can have it:

```text
.csparam rl={rl}
.step param rl list 1k 2k
.control
tran 1u 1m
write out_{$&rl}.raw v(out)
.endc
```

## What a block may not do

A netlist may come from anywhere. So a block

- **starts no other program**: `shell`, `system`, backquotes and the like are refused,
- **writes files only in the folder in which `sumac` was started, or below it**: an absolute path, one with `..`, one
  that leads out by a link, a file that has a second name somewhere (a hard link), and hidden files are refused.
  `--write-outside` allows them, if you know the netlist,
- **never writes over a file that the run reads**, the netlist and its includes, nor over the file of `--raw`, whatever
  is allowed.

## When something goes wrong

A command that fails prints a line with its place, `error: low.cir:9: there is no element 'r9'`, and the block goes on
with the next one, as in ngspice. The exit code is then 1, so a script that calls `sumac` notices, which ngspice does
not tell it. A circuit that cannot be simulated at all ends the block at the first analysis.

What a block asks for and this program does not do is told once. `plot`, `gnuplot` and `hardcopy` draw nothing; the
warning names the `write` line that puts the same vectors into a file. `osdi` and `pre_osdi` load no compiled models;
the warning leaves circuits of built-in models to run.

## From Python, C and Rust

`simulate()` carries out the block, as the command does. Nothing is printed: the lines are in the step.

```python
import sumac

step = sumac.load("low.cir").simulate()[0]
for is_error, line in step.output:
    print("error:" if is_error else "      ", line)
print(step.measures["rise"].value)                 # the last measurement of that name
plots = dict(zip(step.plot_names, step.result.plots))
print(plots["tran3"]["v(out)"][-1], plots["tran3[1]"]["product"][0])
print(step.quit)                                   # the number of a 'quit', or None
```

Every plot that the block leaves is there under its name. Numbers that the block has put beside the waveforms of
`tran3`, with `let` or `meas`, are the plot `tran3[1]`, because they have one value and the waveforms have many.

If a command of the block has failed, `simulate()` raises an exception, as it does for an analysis that failed. All that
was made is in its `outcome`: `error.outcome[0].output` has the lines.

In C it is `sumac_circuit_simulate`, and then `sumac_outcome_output` and `sumac_outcome_quit`; the functions stand in
`sumac.h` under "What a block says". In Rust the lines are in `Step::output`, and `Control::on_line` hears them as they
come. `run()` does not carry out a block, and says so.

## What is different

Compared with ngspice 47 in batch mode, on the same netlists:

| What | ngspice 47 | Here |
|---|---|---|
| a command that fails | the exit code stays 0 | the exit code is 1 |
| the cards after the block | run once more, always | run once: results of a `run` are used if nothing has changed |
| `continue` within an `if` in a loop within a loop | goes on with the outer loop | goes on with the loop that it stands in |
| `repeat $n` within a loop | keeps the number of the first time | takes the number that `n` has each time |
| `goto` to a label further down | is not found | jumps there |
| a text that begins like a number, `set f = 2n3904.raw` | becomes the number, 2e-09, and the rest is lost | stays the text |
| `echo "values: $l"` with a list `l` | prints the quotes as well | prints what stands between them |
| `echo $&a $&b >> t.txt` where a failed `meas` has left no `a` | writes the line without it, so that `b` stands in the column of `a` | writes no line, and the exit code is 1 |
| `echo $dir/Out.TXT` | makes small letters of what is typed behind the variable | leaves it as it is typed |
| `x[7]` of a vector with five values | gives the last one | is an error |
| `x ? a : b` where `x` is a vector | is an error | chooses for each value |
| `let z = 2,3` without parentheses | takes the 2 and drops the rest | 2 + 3j, which is what `(2,3)` gives in both |
| `define vm(x) ...`, a name that belongs to signals | takes the name over, in `vm(out)` too | is an error |
| comparing in an AC plot, `frequency gt 1k` | wants the imaginary parts in order as well, so this holds nowhere | compares real numbers, and is an error for complex ones |
| `alter m1 w = 2`, where the model has a card for each range of sizes, as in the SkyWater kit | keeps the card of the old width, with the message "no model available" | takes the card for the new width, as if you had typed it |
| the phase of a negative real number, the imaginary part of any | 0, the number itself | pi, 0 |
| `linearize` | takes the step of the last `tran` command | takes the step of the plot that it works on |
| `fft` | fills up with zeros to a power of two, which moves the frequencies; takes uneven steps as they are | uses the rows that are there; refuses uneven steps and says `linearize` |
| `inoise_total` | 6.17 uV for two resistors of 1 kOhm from 1 Hz to 1 MHz | 5.76 uV, which is 4kTR times the band |
| vectors of different length in one `write` | shorter ones are filled up with zeros | each length gets a plot of its own in the file |
| `write` of a vector `x` made by `let` | is called `v(x)` or `i(x)` if it has that unit | is called `x` |
| points of an `ac dec` | stretched so that the last one is the stop frequency | exactly N for each decade |
| random numbers | its own | others, with the same distribution. In both every run draws the same ones, until `setseed N` or `.option seed=N` asks for others. The exception are `trnoise` and `trrandom`: here two runs draw the same, in ngspice not |
| a current without a source, `@r1[i]` | is there | is measured by a source of 0 V in series |
| `savecurrents` | records the currents of all devices | records those that the block names |

**Not built**, and told as an error of the block: the analyses `sp`, `disto` and `pss`; `stop`, `step`
and `resume`; `source` and `load`; `reshape`, `transpose` and vectors of several dimensions; `psd`, `spec`, `cutout`,
`wrs2p`; the digital `eprint`, `eprvcd` and `edisplay`; lists as in `alter @v1[pulse] = [ 0 5 ... ]`; `alterparam` with
the name of a subcircuit.
