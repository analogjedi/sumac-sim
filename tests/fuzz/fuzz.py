#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Finds wrong results of a circuit simulator without knowing the right ones.

    fuzz.py run --exe PROGRAM --seeds 1:500 --out FOLDER [--motifs LIST] [--relations LIST]
                [--kit] [--ngspice] [--jobs 3] [--timeout 60]
    fuzz.py show FOLDER
    fuzz.py compare FOLDER [--write]
    fuzz.py shrink FOLDER SEED RELATION [--exe PROGRAM] [--budget 600]
    fuzz.py replay DECK|SEED --exe PROGRAM --relation NAME
    fuzz.py deck SEED [--motifs LIST] [--kit]

`run` makes a random circuit from every seed, runs it in several ways and writes
one line of JSON per seed to FOLDER/seeds.jsonl, in the order of the seeds.  The
same campaign gives the same file.  One that was cut off goes on where it was.
Decks with a finding are kept in FOLDER/decks, shrunk ones in FOLDER/shrunk.
`run` exits with 1 if there is a finding, and so do `shrink` and `replay` if the
relation is violated.  A finding that right runs may show as well is weak: it is
recorded and counted apart, and does not change the exit code.  So is a result that
is wrong although no step is: the errors of right steps add up, and the engine
promises nothing for their sum.

`compare` holds a campaign against seeds/expected.txt, which says what each seed
of the fixed campaign did with the engine of the trunk, and exits with 1 if a
seed that passed does not any more.  With --write it writes that file.

The relations are described in README.md; R0 is the run itself: it ends within
the time limit, and with a record that covers it or with a message.
"""
import argparse
import json
import multiprocessing
import os
import re
import shutil
import signal
import sys
import tempfile
from collections import Counter, defaultdict
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate  # noqa: E402
import kinds  # noqa: E402
from deck import parse  # noqa: E402
from relations import LIMIT, RELATIONS, ROUNDED, STRAIGHT, TITLES, Runner, check, missing, told_to_end  # noqa: E402
from shrink import shrink  # noqa: E402


REPEAT = ("shuffle", "meter", "factor")     # notes of a verdict that a deck keeps, so that the check can be repeated
RULES = 10          # another number for other rules, so that no campaign goes on under other rules than it began with
DEFAULT = "R0,R1,R2,R3,R4,R5,R6,R8,R9,R10"
EXPECTED = Path(__file__).resolve().parent / "seeds/expected.txt"


HEAD = """\
# What the seeds of the fixed campaign did with the engine that was the trunk's when this was written.  tools/check runs
# those that are not listed: they are right, with half of every limit to spare.
#
#   R2:caploop   the relation R2 is violated, and the finding looks like the known kind caploop (kinds.py)
#   stop         the run ended with a message
#   near         no finding, but a weak one, or errors that add up, or no verdict, or more than half a limit
#
# Another engine: fuzz.py run --exe PROGRAM --seeds 1:{last} --out FOLDER, and then fuzz.py compare FOLDER.
# seeds 1:{last}, generator {made}, rules {rules}
"""


def options_of(folder):
    path = Path(folder) / "campaign.json"
    if not path.exists():
        sys.exit(f"fuzz.py: {path} is not there: no campaign was run into this folder")
    return json.loads(path.read_text())


def lines_of(folder):
    return [{"weak": [], "adds up": [], "looks": {}, **json.loads(x)} for x in (Path(folder) / "seeds.jsonl").read_text().splitlines()]


def one_seed(job):
    """Everything there is to say about one seed, as a dict, and its deck."""
    seed, o, out = job
    deck = generate.circuit(seed, o["motifs"], o["kit"])
    line = {"seed": seed, "motifs": deck.notes["motifs"].split(","), "reltol": deck.reltol, "nodes": len(deck.nodes()),
            "elements": len(deck.elements)}
    with tempfile.TemporaryDirectory(dir=Path(out) / "work") as folder:
        runner = Runner(o["exe"], folder, o["timeout"], o["ngspice"])
        first = check(runner, deck, "R0")
        verdicts = {"R0": first}
        if first.word == "holds":
            for name in o["relations"]:
                if name != "R0":
                    verdicts[name] = check(runner, deck, name)
        elif first.word == "stop":
            line["stop"] = first.what
            if "R1" in o["relations"]:
                # Two tight runs that complete show that the circuit can be run.
                tight = [check(runner, deck.copy(notes={**deck.notes, "reltol": f"{deck.reltol / k:g}"}), "R0").word for k in (10, 100)]
                line["needless"] = tight == ["holds", "holds"]
        line["runs"] = runner.count
    line["relations"] = {n: {"verdict": v.word, "off": None if v.off is None else float(f"{v.off:.4g}"), "what": v.what,
                             **({"notes": v.notes} if v.notes else {})}
                         for n, v in verdicts.items() if v.word != "does not apply"}
    line["findings"] = [n for n, v in verdicts.items() if v.word == "violated" and v.proves]
    line["weak"] = [n for n, v in verdicts.items() if not v.proves]
    line["adds up"] = [n for n, v in verdicts.items() if v.word == "adds up"]
    line["looks"] = {n: kinds.kind(deck, verdicts[n].what) for n in line["findings"]}
    return line, (deck.text() if line["findings"] or line["weak"] or line["adds up"] or line.get("needless") else None)


def interrupted(_):
    raise KeyboardInterrupt


def ends_what_it_started(worker=False):
    """Told to end, this process first ends the program that it runs.  The campaign
    then leaves through its `finally` clauses; a worker of it leaves at once and
    says nothing, also on Ctrl-C, which the campaign reports."""
    leave = os._exit if worker else sys.exit
    for sign, how in ((signal.SIGTERM, leave), (signal.SIGHUP, leave), (signal.SIGINT, leave if worker else interrupted)):
        # What is ignored stays so: nohup, or a job in the background of a script.
        if signal.getsignal(sign) is not signal.SIG_IGN:
            signal.signal(sign, told_to_end(how))


def seeds_of(text):
    """1:500, or 7, or 1:10,40."""
    found = []
    for part in text.split(","):
        a, _, b = part.partition(":")
        found += range(int(a), int(b or a) + 1)
    return found


def names_in(text, known, what):
    names = [n for n in text.split(",") if n]
    wrong = [n for n in names if n not in known]
    if wrong or not names:
        sys.exit(f"fuzz.py: {what} not known: {', '.join(wrong) or 'none given'} (there are {', '.join(known)})")
    return names


def command_run(a):
    exe = Path(a.exe).resolve()
    if not exe.is_file():
        sys.exit(f"fuzz.py: there is no program {a.exe}")
    lack = missing(a.kit or bool(a.motifs and set(a.motifs.split(",")) & set(generate.KIT)), a.ngspice)
    if lack:
        sys.exit(f"fuzz.py: {lack}")
    out = Path(a.out).resolve()
    (out / "decks").mkdir(parents=True, exist_ok=True)
    o = {"rules": RULES, "exe": str(exe), "motifs": names_in(a.motifs, {**generate.MOTIFS, **generate.KIT}, "motif") if a.motifs else None,
         "relations": names_in(a.relations, RELATIONS, "relation"), "kit": a.kit, "ngspice": a.ngspice, "timeout": a.timeout}
    if a.ngspice and "R7" not in o["relations"]:
        o["relations"].append("R7")
    settings, record = out / "campaign.json", out / "seeds.jsonl"
    if settings.exists() and json.loads(settings.read_text()) != o:
        sys.exit(f"fuzz.py: {out} holds a campaign with other settings or rules; choose another folder")
    settings.write_text(json.dumps(o, indent=1) + "\n")
    # A line that was cut off by the end of an earlier run is made again.
    text = record.read_text() if record.exists() else ""
    record.write_text(text[:text.rfind("\n") + 1])
    done = {json.loads(line)["seed"] for line in record.read_text().splitlines()}
    todo = [s for s in seeds_of(a.seeds) if s not in done]
    shutil.rmtree(out / "work", ignore_errors=True)
    (out / "work").mkdir()
    count = weak = written = 0
    # Ended from outside, the campaign takes its workers with it, and they their programs.
    try:
        with multiprocessing.get_context("spawn").Pool(a.jobs, ends_what_it_started, (True,)) as pool, record.open("a") as f:
            for line, deck in pool.imap(one_seed, ((s, o, str(out)) for s in todo)):
                if deck:
                    (out / "decks" / f"{line['seed']}.cir").write_text(deck)
                f.write(json.dumps(line) + "\n")
                f.flush()
                written += 1
                count += bool(line["findings"])
                weak += bool(line["weak"] and not line["findings"])
                if line["findings"] and not a.quiet:
                    worst = line["relations"][line["findings"][0]]
                    print(f"seed {line['seed']} ({' + '.join(line['motifs'])}, {line['reltol']:g}): {', '.join(line['findings'])}: {worst['what']}", flush=True)
    except KeyboardInterrupt:
        print(f"fuzz.py: interrupted after {written} of {len(todo)} seeds; the same call goes on from there", file=sys.stderr)
        return 130
    finally:
        shutil.rmtree(out / "work", ignore_errors=True)
    print(f"{len(todo)} seeds run, {len(done)} were there before, {count} with a finding, {weak} with weak ones only; 'fuzz.py show' has the table")
    return 1 if count else 0


def command_show(a):
    options_of(a.folder)
    lines = lines_of(a.folder)
    motifs = sorted({m for line in lines for m in line["motifs"]})
    table = defaultdict(lambda: defaultdict(int))
    words = defaultdict(lambda: defaultdict(int))
    worst = {}
    for line in lines:
        for r, v in line["relations"].items():
            weak = r in line["weak"]
            words[r]["weak" if weak else v["verdict"]] += 1
            if v["verdict"] == "violated":
                size = float("inf") if v["off"] is None else v["off"]
                for m in set(line["motifs"]):
                    table[r, weak][m] += 1
                    if not weak and size > worst.get((r, m), (0,))[0]:
                        worst[r, m] = (size, line["seed"], v["what"])
    bad = sum(bool(line["findings"]) for line in lines)
    sums = sum(bool(line["adds up"]) for line in lines)
    only = sum(bool(line["weak"] and not line["findings"]) for line in lines)
    print(f"{len(lines)} seeds, {bad} with a finding, {only} with weak ones only, {sum('stop' in line for line in lines)} stops, "
          f"{sum(line['runs'] for line in lines)} runs; errors add up in {sums}")
    print("\nVerdicts by relation (weak: violated, but no more than right runs may violate it;\n"
          "adds up: beyond the limit, though no step of the run is)")
    said = ("holds", "violated", "weak", "adds up", "no verdict", "stop")
    print(f"  {'':20}" + "".join(f"{w:>12}" for w in said))
    for r in RELATIONS:
        if r in words:
            print(f"  {r + ' ' + TITLES[r]:20}" + "".join(f"{words[r][w]:12}" for w in said))
    if not table:
        print("\nNo finding.")
    else:
        print("\nFindings by motif and relation, and the weak ones behind a + (a circuit of two motifs counts for both)")
        used = [r for r in RELATIONS if (r, True) in table or (r, False) in table]
        total = {m: sum(m in line["motifs"] for line in lines) for m in motifs}
        print(f"  {'motif':12}{'seeds':>7}" + "".join(f"{r:>9}" for r in used))
        for m in motifs:
            cells = [f"{table[r, False][m] or '.'}" + (f"+{table[r, True][m]}" if table[r, True][m] else "") for r in used]
            print(f"  {m:12}{total[m]:7}" + "".join(f"{c:>9}" for c in cells))
        print("\nFindings by the kind that they look like (kinds.py) and relation")
        looks = Counter((k, r) for line in lines for r, k in line["looks"].items())
        print(f"  {'kind':12}{'seeds':>7}" + "".join(f"{r:>9}" for r in used))
        for k in kinds.KINDS:
            seeds = sum(k in line["looks"].values() for line in lines)
            if seeds:
                print(f"  {k:12}{seeds:7}" + "".join(f"{looks[k, r] or '.':>9}" for r in used))
        print("\nThe worst of each")
        for (r, m), (_, seed, what) in sorted(worst.items()):
            print(f"  {r} {m:12} seed {seed:<6} {what}")
    needless = [line for line in lines if line.get("needless")]
    if needless:
        print("\nStops where the tight runs complete (candidates for needless stops)")
        for line in needless:
            print(f"  seed {line['seed']} ({' + '.join(line['motifs'])}, {line['reltol']:g}): {line['stop'][:160]}")
    return 0


def outcome(line):
    """What a seed did, as expected.txt has it: the relations that are violated, each
    with the kind that the finding looks like, or `stop`, or `near` where a small
    change of the engine may lead to either, or `right`."""
    if line["findings"]:
        return " ".join(f"{r}:{line['looks'][r]}" for r in line["findings"])
    if "stop" in line:
        return "stop"
    far = all(v["verdict"] == "holds" and v["off"] <= (ROUNDED if r in ("R3", "R6") else LIMIT) / 2
              for r, v in line["relations"].items())
    return "right" if far else "near"


def expected():
    """The number of seeds in expected.txt, and the outcome of those that are not `right`."""
    text = EXPECTED.read_text()
    last, made, rules = re.search(r"^# seeds 1:(\d+), generator (\w+), rules (\d+)$", text, re.M).groups()
    if (made, int(rules)) != (generate.digest(), RULES):
        sys.exit(f"fuzz.py: {EXPECTED} was written for another generator or other rules.  Run its seeds, 1:{last}, with the "
                 "engine of the trunk, look at what is new, and write it again with 'fuzz.py compare FOLDER --write'")
    return int(last), {int(seed): what for seed, what in (x.split(None, 1) for x in text.splitlines() if x[:1].isdigit())}


def command_compare(a):
    o, found = options_of(a.folder), {line["seed"]: outcome(line) for line in lines_of(a.folder)}
    if o["rules"] != RULES or o["motifs"] or o["kit"] or ",".join(o["relations"]) != DEFAULT:
        sys.exit("fuzz.py: only a campaign with today's rules, all motifs and the default relations can be compared")
    if a.write:
        if sorted(found) != list(range(1, len(found) + 1)):
            sys.exit("fuzz.py: the fixed campaign begins with seed 1 and leaves none out")
        EXPECTED.write_text(HEAD.format(last=len(found), made=generate.digest(), rules=RULES)
                            + "".join(f"{s:<5} {found[s]}\n" for s in sorted(found) if found[s] != "right"))
        print(f"{EXPECTED}: {len(found)} seeds, {sum(v == 'right' for v in found.values())} of them right")
        return 0
    last, known = expected()
    seeds = [s for s in found if s <= last]
    was = {s: known.get(s, "right") for s in seeds}
    worse = [s for s in seeds if ":" in found[s] and ":" not in was[s] or found[s] == "stop" and was[s] in ("right", "near")]
    better = [s for s in seeds if ":" in was[s] and ":" not in found[s] or was[s] == "stop" and found[s] in ("right", "near")]
    for s in worse:
        print(f"WORSE than expected ({was[s]}): seed {s}: {found[s]}")
        print(f"  {again(o['exe'], s, found[s].partition(':')[0])}")
    count = Counter((k, r in found[s]) for s in seeds for r, _, k in (x.partition(":") for x in was[s].split()) if k)
    if count:
        print(f"{'kind':12}{'expected':>10}{'still':>10}{'gone':>10}   (findings, by the kind that they looked like)")
        for k in kinds.KINDS:
            if count[k, True] + count[k, False]:
                print(f"{k:12}{count[k, True] + count[k, False]:10}{count[k, True]:10}{count[k, False]:10}")
    print(f"{len(seeds)} seeds: {len(worse)} worse, {len(better)} better, {len(seeds) - len(worse) - len(better)} as expected")
    return 1 if worse else 0


def again(exe, seed, relation):
    """The command that shows a finding of the fixed campaign again."""
    return f"python3 -B tests/fuzz/fuzz.py replay {seed} --relation {relation if relation in RELATIONS else 'R0'} --exe {exe}"


def report(verdict, relation):
    word = verdict.word if verdict.proves else "weakly violated"
    print(f"{relation} {TITLES[relation]}: {word}{': ' + verdict.what if verdict.what else ''}")
    return 1 if verdict.word == "violated" and verdict.proves else 0


def explained(deck, relation, verdict, seed):
    """What stands at the head of a shrunk deck."""
    base = f"sumac run DECK --raw out.raw --threads 1 --quiet --reltol {deck.reltol:g}"
    show = {"R0": [base], "R1": [base] + [f"sumac run DECK --raw tight{k}.raw --threads 1 --quiet --reltol {deck.reltol / k:g}" for k in (10, 100)],
            "R2": [base, f"the same with .tran {deck.step / 7!r} and with .tran {min(5 * deck.step, deck.stop)!r} in place of {deck.step!r}"],
            "R3": [base, "the same with the lines shuffled and the nodes renamed, as replay does it"],
            "R4": [base + ", and nothing else: the record contradicts itself"],
            "R5": [base, f"the same with a source of 0 V between {verdict.notes.get('meter')} and its first node"],
            "R6": [base, f"the same with all sources times {verdict.notes.get('factor')}"],
            "R7": [base, "ngspice with tight tolerances"],
            "R8": [base, "the exact answer, which tests/fuzz/exact.py computes; the same at reltol / 10 and / 100"],
            "R9": [base + f", or with --reltol {STRAIGHT:g}: the record contradicts itself"],
            "R10": [base + ", or with a tighter reltol: the record contradicts the elements' own equations"]}[relation]
    return [f"{relation} ({TITLES[relation]}) is violated: {verdict.what}" if verdict.word == "violated" else
            f"{relation} ({TITLES[relation]}): the errors of right steps add up: {verdict.what}",
            f"The limit is {2 if relation in ('R3', 'R6') else LIMIT:g} tolerances.  Shrunk from seed {seed}.", "To see it, compare:"] + \
           [f"  {s}" for s in show] + [f"or: tests/fuzz/fuzz.py replay DECK --exe sumac --relation {relation}"]


def command_shrink(a):
    o, folder = options_of(a.folder), Path(a.folder).resolve()
    if a.relation not in RELATIONS:
        sys.exit(f"fuzz.py: relation not known: {a.relation}")
    exe = str(Path(a.exe).resolve()) if a.exe else o["exe"]
    kept = folder / "decks" / f"{a.seed}.cir"
    deck = parse(kept.read_text()) if kept.exists() else generate.circuit(a.seed, o["motifs"], o["kit"])
    (folder / "shrunk").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=folder) as work:
        runner = Runner(exe, work, a.timeout or o["timeout"], o["ngspice"] or a.relation == "R7")
        verdict = check(runner, deck, a.relation)
        if verdict.word not in ("violated", "adds up"):
            print("nothing to shrink")
            return report(verdict, a.relation)
        print(f"{len(deck.elements)} elements: {verdict.what}")
        deck.notes.update({k: v for k, v in verdict.notes.items() if k in REPEAT})
        # The time limit need not be waited for again and again.
        hangs = verdict.off is None and "no end" in verdict.what
        runner.seconds = min(runner.seconds, 5.0) if hangs else runner.seconds
        same = re.split(r"[:,]", verdict.what)[0] if verdict.off is None else None

        # Rounding a frequency must not lead to millions of steps.
        lengths = [len(r) for r in runner.kept.values() if hasattr(r, "t")]
        runner.rows = 2 * max(lengths) + 1000 if lengths else runner.rows
        looks = kinds.kind(deck, verdict.what)

        def fails(other):
            runner.forget()
            v = check(runner, other, a.relation)
            # A crash is to stay a crash, a number a number, a proof a proof, and a kind that kind.
            return v.word == verdict.word and v.proves >= verdict.proves and (v.off is None) == (verdict.off is None) \
                and (same is None or v.what.startswith(same)) and kinds.kind(other, v.what) == looks

        small, tried = shrink(deck, fails, a.budget)
        runner.forget()
        last = check(runner, small, a.relation)
    small.notes["title"] = f"fuzz seed {a.seed} ({deck.notes.get('motifs', '')}), shrunk for {a.relation}"
    small.notes["relation"] = a.relation
    path = folder / "shrunk" / f"{a.seed}-{a.relation}.cir"
    path.write_text(small.text(explained(small, a.relation, last, a.seed)))
    print(f"{len(small.elements)} elements after {tried} trials: {last.what}\n{path}")
    return 1 if last.word == "violated" and last.proves else 0


def command_replay(a):
    deck = generate.circuit(int(a.deck)) if a.deck.isdigit() else parse(Path(a.deck).read_text())
    relation = a.relation or deck.notes.get("relation")
    if relation not in RELATIONS:
        sys.exit(f"fuzz.py: relation not known: {relation}")
    if not Path(a.exe).is_file():
        sys.exit(f"fuzz.py: there is no program {a.exe}")
    lack = missing(deck.kit, relation == "R7")
    if lack:
        sys.exit(f"fuzz.py: {lack}")
    with tempfile.TemporaryDirectory() as work:
        return report(check(Runner(Path(a.exe).resolve(), work, a.timeout, relation == "R7"), deck, relation), relation)


def main(words=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    p = sub.add_parser("run", help="a campaign")
    p.add_argument("--exe", required=True)
    p.add_argument("--seeds", required=True, help="1:500, or 3,7,20:30")
    p.add_argument("--out", required=True)
    p.add_argument("--motifs", help=", ".join([*generate.MOTIFS, *generate.KIT]))
    p.add_argument("--relations", default=DEFAULT)
    p.add_argument("--kit", action="store_true", help="a motif with SkyWater 130 transistors in every circuit")
    p.add_argument("--ngspice", action="store_true", help="also R7, with ngspice as a second reference")
    p.add_argument("--jobs", type=int, default=3)
    p.add_argument("--timeout", type=float, default=60.0, help="seconds for one run of the program")
    p.add_argument("--quiet", action="store_true", help="no line per finding")
    p = sub.add_parser("show", help="the table of a campaign")
    p.add_argument("folder")
    p = sub.add_parser("compare", help="a campaign of the default motifs against seeds/expected.txt")
    p.add_argument("folder")
    p.add_argument("--write", action="store_true", help="write that file from the campaign, whose seeds are 1:N")
    p = sub.add_parser("shrink", help="make the deck of a finding small")
    p.add_argument("folder")
    p.add_argument("seed", type=int)
    p.add_argument("relation")
    p.add_argument("--exe", help="another program than that of the campaign")
    p.add_argument("--budget", type=int, default=600, help="decks to try at most")
    p.add_argument("--timeout", type=float)
    p = sub.add_parser("replay", help="check one relation on one deck")
    p.add_argument("deck", help="a file, or the number of a seed")
    p.add_argument("--exe", required=True)
    p.add_argument("--relation")
    p.add_argument("--timeout", type=float, default=60.0)
    p = sub.add_parser("deck", help="print the deck of a seed")
    p.add_argument("seed", type=int)
    p.add_argument("--motifs")
    p.add_argument("--kit", action="store_true")
    a = ap.parse_args(words)
    ends_what_it_started()
    if a.command == "deck":
        print(generate.circuit(a.seed, a.motifs.split(",") if a.motifs else None, a.kit).text(), end="")
        return 0
    try:
        return {"run": command_run, "show": command_show, "compare": command_compare, "shrink": command_shrink, "replay": command_replay}[a.command](a)
    except KeyboardInterrupt:
        print("fuzz.py: interrupted", file=sys.stderr)
        return 130


if __name__ == "__main__":
    sys.exit(main())
