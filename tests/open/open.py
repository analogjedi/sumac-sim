#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Judge what the simulator says about circuits whose DC equations leave something open:
islands that no direct current reaches, and rings of coils and voltage sources.

    tests/open/open.py [--count N] [--seed N] [--jobs N] [--keep DIR] SUMAC

Random linear circuits with small numbers as values, each written down in two orders, are
solved by the program and in exact fractions (exact.py).  The program must find the same
voltages and currents, name the same nodes and coils, warn of levels that rest on what
controlled sources have passed on, and refuse what has no answer for the reason that it has
none, or coils that nobody can couple like that.  Every 25th deck has many circuits side by
side, each of which must have the answer that it has alone.  Exit status 1 if one answer is
wrong.
"""
import argparse
import concurrent.futures
import random
import re
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import exact  # noqa: E402
import rawfile  # noqa: E402

# A solution of the program is right if it is as exact as numbers with 16 digits allow in
# these small circuits, relative to the largest voltage or current.
EXACT = 1e-9


def random_circuit(r):
    """A list of elements.  Few of each kind, so that islands and rings are frequent."""
    nodes = [f"n{k}" for k in range(1, r.randint(2, 8) + 1)]
    # Ohms, farads and henries: of one size, or as on a chip.
    ohm, farad, henry = r.choice([(1.0, 1.0, 1.0), (1e3, 1e-12, 1e-6), (1e3, 1e-15, 1e-9), (1.0, 1e-6, 1e-3)])
    if ohm == 1.0:
        henry *= r.choice([1.0, 2.0 ** -20])
    value = lambda: r.choice([1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 0.5, 0.25])
    level = lambda zero: 0.0 if r.random() < zero else r.choice([1.0, 2.0, 3.0, -1.0, 0.5, 5.0])
    pair = lambda: tuple(r.sample(nodes + ["0"] * r.randint(1, 2), 2))

    def ends():
        while True:
            a, b = pair()
            if a != b:
                return a, b

    found = []

    tidy = lambda x: float(f"{x:.15g}")

    def put(kind, count, *rest):
        for _ in range(count):
            a, b = ends()
            found.append([f"{kind}{len(found) + 1}", a, b, *(tidy(f()) for f in rest)])

    put("c", r.randint(1, len(nodes) + 2), lambda: value() * farad)
    put("r", r.randint(0, len(nodes)), lambda: value() * ohm)
    put("v", r.randint(0, 3), lambda: level(0.4))
    put("i", r.choice([0, 0, 1, 1, 2]), lambda: level(0.4) / ohm)
    if r.random() < 0.5:
        put("l", r.randint(1, 4), lambda: value() * henry)
        coils = [e[0] for e in found if e[0][0] == "l"]
        for _ in range(r.choice([0, 0, 1, 2])):
            a, b = r.sample(coils, 2) if len(coils) > 1 else (None, None)
            if a and not any(e[0][0] == "k" and {a, b} == set(e[2:4]) for e in found):
                found.append([f"k{len(found) + 1}", r.choice([0.5, 0.9, -0.5, 0.25]), a, b])
    if r.random() < 0.4:
        for _ in range(r.randint(1, 3)):
            kind = r.choice("eggfh")
            sources = [e[0] for e in found if e[0][0] == "v"]
            a, b = ends()
            name = f"{kind}{len(found) + 1}"
            if kind in "eg":
                found.append([name, a, b, tidy(level(0.0) / (ohm if kind == "g" else 1.0)), *ends()])
            elif sources:
                found.append([name, a, b, tidy(level(0.0) * (ohm if kind == "h" else 1.0)), r.choice(sources)])
    return found


def shuffled(elements, r):
    """The same circuit written down in another order: names of nodes stay."""
    other = elements[:]
    r.shuffle(other)
    # A coupling and a source that follows a current need not stand after what they name.
    return other


def field(elements):
    """What the least energy of currents in coils is that are coupled like this: 1 if it is
    above zero, 0 if some currents need none, and -1 if they give energy away. There are no
    such coils: two couplings of 0.9 with one coil contradict each other."""
    coils = [e[0] for e in elements if e[0][0] == "l"]
    coupled = {frozenset(e[2:4]): Fraction(repr(e[1])) for e in elements if e[0][0] == "k"}
    rows = [[Fraction(1) if a == b else coupled.get(frozenset((a, b)), Fraction(0)) for b in coils] for a in coils]
    least = 1
    for k, p in enumerate(rows):
        if p[k] < 0 or p[k] == 0 and any(p[k:]):
            return -1
        if p[k] == 0:
            least = 0
            continue
        for i in range(k + 1, len(rows)):
            factor = rows[i][k] / p[k]
            rows[i] = [x - factor * y for x, y in zip(rows[i], p)]
    return least


def expected(circuit):
    if field(circuit.elements) < 0:
        return "impossible", None
    try:
        return "solved", circuit.solve()
    except exact.Unsteady:
        return "unsteady", None
    except exact.Refused as e:
        return "refused", e.args


def names_in(notes):
    """Nodes that notes name, and how many they count; `None` if not all are named."""
    text = " ".join(re.split(", so | leave ", note)[0] for note in notes)
    if re.search(r" and \d+ more", text):
        return None, None
    nodes = re.findall(r"v\((\w+)\)", text)
    return set(nodes), len(nodes) + sum(int(k) for k in re.findall(r"with (\d+) more", text))


def value(number, prefix):
    """5e6 for `5` and `M`."""
    return float(number) * 1000.0 ** ("afpnum kMG".index(prefix or " ") - 6)


def passed_on(warnings):
    """Nodes and coils for which charges and fluxes elsewhere count, with the levels that are
    said to have come out, and the sources that are said to pass them on; `None` if not all
    are named."""
    text = " ".join(warnings)
    if re.search(r" and \d+ more", text):
        return None, None
    levels = re.findall(r"[vi]\((\w+)\) = (-?[\d.e+-]+) ([munpfakMG]?)[AV]\b", text)
    sources = " and ".join(re.findall("(?:charge|flux) that (.*?) would pass on", text))
    return {name: value(*level) for name, *level in levels}, set(re.split(", | and ", sources)) - {""}


def run(program, elements, folder, tag):
    """What the program does with a deck: how it ends, what it says, and all values if any."""
    deck, raw = folder / f"{tag}.cir", folder / f"{tag}.raw"
    deck.write_text(exact.deck(elements, ".op"))
    raw.unlink(missing_ok=True)
    done = subprocess.run([str(program), "run", str(deck), "--raw", str(raw), "--threads", "1"], capture_output=True, text=True,
                          timeout=60)
    return done, done.stderr, rawfile.read(str(raw))[0].data if done.returncode == 0 else None


def difference(circuit, x, data):
    """A value of the program that is not that of the exact solution `x`, if there is one."""
    unknowns = [n for n in circuit.nodes] + [f"i({b})" for b in circuit.branches]
    n = len(circuit.nodes)
    for group in (range(n), range(n, len(unknowns))):
        largest = max([abs(float(x[k])) for k in group], default=0.0)
        for k in group:
            got = float(data[unknowns[k]][0])
            if abs(got - float(x[k])) > EXACT * largest + 1e-12:
                return f"{unknowns[k]} = {got!r} instead of {float(x[k])!r}"
    return None


def judge(program, circuit, folder, tag):
    """One of `right`, `refused` for a circuit that has an answer by the rule or perhaps
    without it, or `WRONG`, and what is the matter."""
    kind, answer = expected(circuit)
    done, said, data = run(program, circuit.elements, folder, tag)
    singular, unsteady = "no unique solution" in said, "no steady state" in said
    if done.returncode not in (0, 1):
        return kind, "WRONG", f"status {done.returncode}: {said}"
    if kind == "impossible":
        refused = done.returncode == 1 and "cannot be coupled like this" in said
        return kind, "right" if refused else "WRONG", said
    if (done.returncode == 1) != (singular or unsteady):
        return kind, "WRONG", f"status {done.returncode}: {said}"
    if kind == "refused":
        return kind, "right" if singular or unsteady and answer[1] else "WRONG", f"{answer}: {said}"
    if singular:
        return kind, "refused", said
    if kind == "unsteady":
        if not unsteady:
            return kind, "WRONG", said
        # The program names one of them, and how much is left over in it.
        what = re.split(": (the|a|some)", said)[0]
        members = set(re.findall(r"v\((\w+)\)", what)) or set(re.findall(r"\bl\d+\b", what))
        amount = value(*re.search(r" (\S+) ([munpfakMG]?)[AV]\b", what).groups())
        silent = {e[0] for e in circuit.elements if e[0][0] in "iv" and not e[3]}
        if silent & set(re.findall(r"\b[iv]\d+\b", what)):
            return kind, "WRONG", f"{sorted(silent)} are zero: {said}"
        if "whatever the" in what:
            taken = circuit.movement()
            fits = any(abs(amount - abs(taken[circuit.place[m]])) <= 1e-3 * amount for m in members)
            return kind, "right" if members and members <= circuit.open_things()[1] and fits else "WRONG", said
        if not members:
            return kind, "right" if "form a ring" in what else "WRONG", said
        left = circuit.takes(members)
        fits = lambda l: abs(amount - abs(l)) <= 1e-3 * abs(l) and (" v(" not in what or (" into v(" in what) == (l < 0))
        if not any(map(fits, left)):
            return kind, "WRONG", f"{list(map(float, left))} is left over: {said}"
        return kind, "right", said
    if done.returncode:
        return kind, "WRONG", said

    wrong = difference(circuit, answer, data)
    if wrong:
        return kind, "WRONG", f"{wrong}\n{said}"
    # What it says about laws and grounds.
    notes = [l for l in said.splitlines() if l.startswith(("note: ", "warning: "))]
    about = lambda words: [l for l in notes if words in l]
    coils_in = lambda words: set(re.findall(r"\bl\d+\b", " ".join(about(words))))
    nothing, laws = circuit.open_things()
    nodes, count = names_in(about("no direct current reaches"))
    fed, _ = names_in(about("the direct currents into"))
    coils, fed_coils = coils_in("no resistance limits"), coils_in("the direct voltages across")
    levels, sources = passed_on(about("warning: no direct current fixes") + about("warning: no direct voltage fixes"))
    if levels:
        allowed = lambda x: 1e-4 * abs(x) + EXACT * max(map(abs, map(float, answer))) + 1e-12
        far = {n: got for n, got in levels.items() if abs(got - answer[circuit.place[n]]) > allowed(answer[circuit.place[n]])}
        # Where a law stands behind another one, no source feeds it directly, and none is named.
        known = {e[0] for e in circuit.elements if e[0][0] in "efgh"} | {"controlled sources"}
        if far or not sources or not sources <= known:
            return kind, "WRONG", f"{far} by {sorted(sources)}: {said}"
    if None not in (nodes, fed, levels):
        more = fed | fed_coils | set(levels)
        whole = lambda found, kind: found == len([n for n in nothing if n[0] == kind]) or more
        if not (nodes | coils <= nothing and whole(count, "n") and whole(len(coils), "l")):
            return kind, "WRONG", f"nothing reaches {sorted(nothing)}: {said}"
        if not more <= laws or len(circuit.combined) > sum(not r[2] for r in circuit.regions) and not more:
            return kind, "WRONG", f"open are {sorted(laws)}: {said}"
    words = "note: nothing links", "warning: nothing links", "because nothing links this circuit"
    said_so, others = [names_in(about(w))[0] for w in words], set(circuit.ties) - circuit.noticed
    wanted = [set(), circuit.noticed, others] if circuit.everywhere else [others, circuit.noticed, set()]
    if None not in said_so and said_so != wanted:
        return kind, "WRONG", f"loose are {circuit.ties}, and {sorted(circuit.noticed)} matter: {said}"
    return kind, "right", said


def side_by_side(program, r, folder, tag):
    """Many circuits that have nothing but ground in common, in one deck."""
    parts, count = [], r.choice([4, 24, 60])
    while len(parts) < count:
        rename = lambda x: x + f"u{len(parts)}" if isinstance(x, str) and x != "0" else x
        circuit = exact.Circuit([[rename(x) for x in e] for e in random_circuit(r)])
        kind, answer = expected(circuit)
        if kind == "solved":
            parts.append((circuit, answer))
    # The cards of each stay in their order, because its first node may count.
    turns = [k for k, (circuit, _) in enumerate(parts) for _ in circuit.elements]
    r.shuffle(turns)
    cards = [iter(circuit.elements) for circuit, _ in parts]
    done, said, data = run(program, [next(cards[k]) for k in turns], folder, tag)
    if data is None:
        return "many", "refused" if done.returncode == 1 and "no unique solution" in said else "WRONG", said
    wrong = next(filter(None, (difference(circuit, answer, data) for circuit, answer in parts)), None)
    return "many", "WRONG" if wrong else "right", f"{wrong}\n{said}"


def one(program, seed, folder):
    r = random.Random(seed)
    if seed % 25 == 0:
        return [(str(seed), *side_by_side(program, r, folder, str(seed)))]
    elements = random_circuit(r)
    results = []
    for order in range(2):
        circuit = exact.Circuit(elements if order == 0 else shuffled(elements, r))
        if circuit.nodes:
            results.append((f"{seed}.{order}", *judge(program, circuit, folder, f"{seed}.{order}")))
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--count", type=int, default=3000, help="number of circuits")
    parser.add_argument("--seed", type=int, default=1, help="that of the first; the others follow")
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--keep", type=Path, help="where to leave the decks")
    parser.add_argument("sumac", type=Path)
    args = parser.parse_args()
    table, bad = {}, []
    with tempfile.TemporaryDirectory() as scratch:
        folder = args.keep or Path(scratch)
        folder.mkdir(parents=True, exist_ok=True)
        with concurrent.futures.ProcessPoolExecutor(args.jobs) as pool:
            seeds = range(args.seed, args.seed + args.count)
            for results in pool.map(one, [args.sumac] * args.count, seeds, [folder] * args.count, chunksize=20):
                for tag, kind, verdict, why in results:
                    table[kind, verdict] = table.get((kind, verdict), 0) + 1
                    if verdict != "right":
                        bad.append((verdict, tag, kind, why))
    bad.sort()
    for verdict, tag, kind, why in [b for b in bad if b[0] == "WRONG"][:20] + [b for b in bad if b[0] != "WRONG"][:10]:
        print(f"{verdict} {tag} ({kind}): {why.strip()[:600]}")
    for (kind, verdict), count in sorted(table.items()):
        print(f"{kind:10} {verdict:8} {count:6}")
    wrong = sum(b[0] == "WRONG" for b in bad)
    print(f"{args.count} circuits, {sum(table.values())} decks, {wrong} wrong")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
