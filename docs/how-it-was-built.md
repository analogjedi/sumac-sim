# How it was built

Sumac was built by an army of AI agents, driven by one engineer. This page says how that works, what went wrong on the
way, and where it falls short.

## Who does what

I, D. Jamie Haas, have been an analog and mixed-signal design engineer since 1997, and I am still going strong. The
goals, the priorities, the final word and the blame are mine. (Blame, not warranty. The license is clear about that.)
The typing is not: AI agents wrote the code, the tests and most of these words.

## The pattern

The part worth stealing is how the army is organized.

1. **Say what "right" means first, in writing,** and attack that text before anybody relies on it. Most of our newest 27
   families of hard circuits come from an attack on the rules for the engine's next version.
2. **One agent writes a piece. For most pieces a second one, with no loyalty to the first, has one job: break it.**
3. **"It works" does not count as an answer.** A command and its output do.
4. **What the attack finds is fixed, or it goes on the public list of [wrong answers](../README.md#the-record).** Most
   of that list is the attackers' work.
5. **Outsiders get a vote.** The agents come from one family of models, so their blind spots may too. That is why
   ngspice, Xyce and the textbook sit on the jury.

## Four things that happened

**The shortcut.** An early version of the engine accepted a point without evaluating the devices there, as long as it
had evaluated them close by, within 2.5 mV. That saves work. On an exponential of 0.2 mV per e-fold it is also a factor
of 268,000 in the current, with exit code 0. The shortcut is gone, and the second clause of
[the contract](architecture.md#the-engines-contract) is there so that it stays gone.

**Who judges the judges?** Every family of hard circuits has a judge, a piece of code that says right or wrong. We took
the comparisons out of the judges, one at a time, and ran the tests of the judges again. In 82 of 231 cases nobody
noticed. So now a judge gets a wrong record for each thing it looks at, and has to catch every one of them.

**The day the number doubled.** On December 24, 2026 the count of known wrong answers went from 184 to 375, for one and
the same build of the program. The judges had become stricter and the attackers had brought 27 more families. The engine
was no worse than in the morning. We only knew it better. A day later the step control had been rewritten and the same
list had 53. Expect it to go up again: a count of wrong answers that only ever falls is one that nobody is attacking.

**The emulator that got its numbers wrong.** On a Mac with Apple silicon, programs for x86-64 can run under Rosetta.
There, on macOS 26.0, a voltage regulator came out with 447 rows instead of 8,328 and its output 55 mV too high, with
exit code 0. Under QEMU the same program gives the arm64 result to the last bit, so the fault was not in our code. It
would have been our waveform all the same. Now Sumac does a small calculation when it starts, and where that comes out
wrong it refuses to run.

## Where the code comes from

An agent has read a great deal of code, so its promise not to have copied any is worth little. We compared every run of
six words in the repository with the sources of ngspice and Xyce and with the files of the SkyWater kit, and wrote down
what they share. [THIRD-PARTY.md](../THIRD-PARTY.md) lists every part that translates, follows or quotes the work of
others, with its terms, and a test fails when a notice goes missing.

How far copyright reaches code written by agents is unsettled in many countries. We publish all of it under the MPL and
ask you to treat it that way.

## Where it falls short

- 53 wrong answers are known. The ones nobody has found yet are not in that number.
- Judges are typed by agents too. They have been wrong in both directions, and some of the 1,706 verdicts may still be.
- ngspice, Xyce and the textbook can catch a wrong result. They cannot catch a wrong idea of what a designer needs. For
  that we need you: [CONTRIBUTING.md](../CONTRIBUTING.md) says how.
