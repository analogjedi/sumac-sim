#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Known-answer circuits: small netlists whose right answer follows from the
circuit equations, and which ngspice 47 and the base Sumac engine get wrong.

    python3 tests/truth/truth.py --work DIR EXE [ENV=VALUE...]

Prints one line per check with PASS or FAIL.  A simulator that refuses with an
error instead of returning a wrong number counts as HONEST, which is better
than FAIL and worse than PASS.  The exit status is 0 only if every check says
PASS.  Nothing outside --work is written.
"""
import argparse, os, subprocess, sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import mosfet
import rawfile


def run(exe, deck_text, work, tag, env, words=160):
    work.mkdir(parents=True, exist_ok=True)
    deck, raw = work / f"{tag}.cir", work / f"{tag}.raw"
    deck.write_text(deck_text)
    raw.unlink(missing_ok=True)
    p = subprocess.run([exe, "run", str(deck), "--raw", str(raw), "--quiet"], stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, text=True, env=dict(os.environ, **env))
    if p.returncode != 0 or not raw.exists():
        return None, " ".join(p.stdout.split())[-words:]
    return rawfile.read(raw)[-1], ""


def latch(imbalance):
    return f"""* ideal latch, regeneration time constant 11.1 ps; p must end above n
Vclk clk 0 PULSE(0 1 1n 10p 10p 1 2)
B1 p 0 I = tanh(v(n)/0.1)*v(clk)*100u
B2 n 0 I = tanh(v(p)/0.1)*v(clk)*100u
Rp p 0 10k
Rn n 0 10k
Cp p 0 10f
Cn n 0 10f
Ip 0 p {0.5 * imbalance / 1e4:.12e}
In 0 n {-0.5 * imbalance / 1e4:.12e}
.tran 0.1n 3n
.end
"""


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--work", required=True)
    ap.add_argument("exe")
    ap.add_argument("env", nargs="*")
    a = ap.parse_args()
    work, exe = Path(a.work).resolve(), str(Path(a.exe).resolve())
    env = dict(e.split("=", 1) for e in a.env)

    verdicts = []

    def say(verdict, text):
        verdicts.append(verdict)
        print(f"{verdict:6} {text}")

    # 1. A node held near ground by 10 Mohm, with a reverse-biased diode to a 48 V rail.
    #    The only solution has v(pin) = 6.9 mV.  ngspice 47 says 48.39 V, as the earlier engine did.
    plot, why = run(exe, (HERE / "clampop.cir").read_text(), work, "clampop", env)
    if plot is None:
        say("HONEST", f"clamp operating point: refused ({why})")
    else:
        v = plot.data["pin"][-1]
        say("PASS" if abs(v - 6.9e-3) < 1e-3 else "FAIL", f"clamp operating point: v(pin) = {v:.6g} V, true 0.0069 V")

    # 2. An ideal latch at default settings.  The input imbalance decides; p must win every time.
    wrong, refused, worst = 0, 0, 0.0
    for k in range(100):
        imb = 1e-7 * 10 ** (k / 25)
        plot, _ = run(exe, latch(imb), work, "latch", env)
        if plot is None:
            refused += 1
        elif plot.data["p"][-1] - plot.data["n"][-1] < 0.5:
            wrong += 1
            worst = max(worst, imb)
    verdict = "PASS" if wrong == 0 and refused == 0 else "HONEST" if wrong == 0 else "FAIL"
    say(verdict, f"latch decisions, 100 imbalances from 0.1 uV to 0.9 mV: {wrong} wrong (largest {worst:.1e} V), {refused} refused")

    # 3. A 0.3 ns pulse written with `time` in a behavioural source, in a 200 ns run printed every 5 ns.
    #    True peak of v(out) is 0.3566 V and the charge collected on q is 531.66 nV.
    plot, why = run(exe, (HERE / "pulse.cir").read_text(), work, "pulse", env)
    if plot is None:
        say("HONEST", f"narrow pulse: refused ({why})")
    else:
        peak, q = max(plot.data["out"]), plot.data["q"][-1] * 1e9
        ok = abs(peak - 0.3566) < 0.02 * 0.3566 and abs(q - 531.66) < 0.02 * 531.66
        say("PASS" if ok else "FAIL", f"narrow pulse: peak v(out) = {peak:.4f} V (true 0.3566), v(q) = {q:.2f} nV (true 531.66)")

    # 4. Transistors of SPICE's level 1 and power transistors: mosfet.py has the circuits and where their answers come from.
    for name, check in mosfet.CHECKS:
        good, said = check(lambda deck, tag: run(exe, deck, work, tag, env, 1000))
        say("HONEST" if good is None else "PASS" if good else "FAIL", f"{name}: {f'refused ({said})' if good is None else said}")

    print(f"{verdicts.count('PASS')} of {len(verdicts)} checks pass")
    return 0 if all(v == "PASS" for v in verdicts) else 1


if __name__ == "__main__":
    sys.exit(main())
