# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Guesses which known kind of wrong result a finding is.

A guess looks at one thing: the elements around the quantity that the finding
names.  It is there to sort hundreds of findings, so that those which look like
none of the known kinds stand out.  It does not prove anything: a new defect at
a node with a capacitor to a source would be called `held`.
"""
import re

from deck import held, is_charged

# Those of tests/families bear the same names there.
KINDS = {
    "held": "the current of a capacitor between two nodes that sources hold",
    "unseen": "the same where a source moves by microvolts, which no tolerance of a voltage notices",
    "caploop": "the current of a source into capacitors in a loop, when it jumps or at a short edge",
    "pump": "the current of a source with an edge into a capacitor with a diode behind it, or through a diode into a capacitor; the node between them",
    "bridgeonset": "the same for a source without an edge: a diode begins to conduct into a capacitor",
    "tgate": "the current of a source into the charges of a transistor",
    "through": "a clamp while another current passes through its node",
    "floor": "a switch that opens or closes within the shortest step",
    "drop": "the current of a source through a resistor into a capacitor: a small difference of two large voltages",
    "wavestart": "the line between two rows of a node where nothing stores charge: the start of a wave, a kink, a behavioural source",
    "icstart": "the row at time 0, or the first after it",
    "late": "a jump of a behavioural source that is taken later than its time",
    "crossing": "what a node does while the engine crosses a jump, which it does in a step as long as a millionth of the longest",
    "coilstop": "the current or the flux of a coil, and its node where a diode or a switch ends the current",
    "law": "an element that does not obey its own equation at a row",
    "creep": "a run without an end: a switch at its threshold, a ring that never dies, rounding that passes for a current, one step again and again",
    "crash": "a run that ends without a message, or with a record that is no record",
    "?": "none of these",
}
TINY = 2e-5         # volts: a step that is a few tolerances or less, at vntol = 1 uV
NAMED = re.compile(r"\b([iv])\((\w+)\) (?:end|area|tube|step|row|start)|charge at node (\w+)")
WHEN = re.compile(r" at ([\d.e+-]+) s")


def side(deck, x):
    """The nodes on one side of source x, whose currents x carries: those that other
    sources join to one end of it, and not to ground.  Of two such sides the smaller:
    an ammeter in the leg of an element has only that element behind it."""
    groups = held(deck.copy(elements=[e for e in deck.elements if e is not x]))
    sides = [{n for n in deck.nodes() if groups.find(n) == groups.find(end)} for end in x.nodes if groups.find(end) != groups.find("0")]
    return min(sides, key=lambda s: sum(bool(set(e.nodes) & s) for e in deck.elements), default=set(x.nodes) - {"0"})


def height(tail):
    """The largest value of a source that makes a small step, or None."""
    step = re.match(r"v = ([\d.e+-]+)\*\([^()]*tanh\(\(time", tail)
    if step:
        return abs(float(step.group(1)))
    return max(abs(float(w)) for w in tail[4:].rstrip(") ").split()[1::2]) if tail.startswith("pwl(") else None


def place(what):
    """The time that a finding names.  A tube without one is at time 0."""
    named = NAMED.search(what)
    when = WHEN.search(what[named.end():])
    return float(when.group(1)) if when else 0.0 if named.group().endswith("tube") else None


def of_a_current(deck, nodes, what):
    """The kind of a wrong current or charge at some nodes: by the elements that leave them."""
    groups = held(deck)

    def together(*ends):
        return {n for n in [*deck.nodes(), "0"] if groups.find(n) in {groups.find(end) for end in ends}}

    def waves(ends):
        return [e.tail.lower() for e in deck.elements if (e.is_voltage or e.kind == "I") and set(e.nodes) & together(*ends) - {"0"}]

    found = set()
    for e in deck.elements:
        far = [n for n in e.nodes if n not in nodes]
        if e.is_voltage or e.kind == "K" or not far or len(far) == len(e.nodes):
            continue
        # What hangs on its ends that no source holds, also behind an ammeter.
        loose = together(*far[:1], *nodes) - together("0")
        others = [x for x in deck.elements if x is not e and not x.is_voltage and set(x.nodes) & loose]
        # A diode that stores charge is a capacitor as well.
        beside = [k for x in others for k in x.kind + "C" * is_charged(deck, x)]
        if e.is_transistor or e.kind in "CD" and set("XQM") & set(beside):
            found.add("tgate")
        elif (e.kind == "C" or is_charged(deck, e)) and groups.find(far[0]) == groups.find(next(iter(nodes))):
            small = [h for h in map(height, waves(e.nodes)) if h]
            found.add("unseen" if small and min(small) <= TINY else "held")
        elif e.kind == "D" and beside.count("G") > 1:
            found.add("through")
        elif e.kind == "D" and ("C" in beside or is_charged(deck, e)):
            around = waves([n for x in (e, *others) for n in x.nodes])
            found.add("bridgeonset" if all(w.startswith("sin") or w[:1] in "-0123456789" for w in around) else "pump")
        elif e.kind == "C":
            found.add("pump" if "D" in beside else "caploop")
        elif e.is_switch:
            found.add("floor")
        elif e.kind == "R":
            found.add("crossing" if "jump is crossed" in what else "drop" if "C" in beside else "wavestart")
    if not found:
        # What a controlled source delivers is as wrong as the voltage that it looks at.
        found = {of_a_voltage(deck, e.controls[0], place(what), what) for e in deck.elements if e.kind == "G" and set(e.nodes) & nodes} - {"?"}
    return next((k for k in KINDS if k in found), "crossing" if "jump is crossed" in what else "?")


def of_a_voltage(deck, node, when, what):
    """The kind of a wrong voltage."""
    if any(e.jumps and e.is_voltage and node in e.nodes for e in deck.elements):
        return "late"
    groups = held(deck)
    if groups.find(node) == groups.find("0"):
        return "wavestart"      # of the source that holds it
    reached, todo = set(), [node]
    while todo:
        n = todo.pop()
        if n in reached or n == "0":
            continue
        reached.add(n)
        todo += [m for e in deck.at(n) if e.kind in "RSWL" for m in e.nodes]
    near = [[e.kind for e in deck.at(n)] for n in reached if n == node or any(n in e.nodes for e in deck.at(node))]
    if any(kinds.count("G") > 1 and "D" in kinds for kinds in near):
        return "through"
    # With uic what is wrong at time 0 still is at the first row after it.
    if when is not None and when <= (1e-3 if deck.uic else 1e-6) * deck.step or deck.uic and "in the first step" in what:
        return "icstart"
    if any(sum(e.is_switch for e in deck.at(n)) > 1 for n in reached):
        return "floor"
    if "jump is crossed" in what:
        return "crossing"
    # What hangs on it, also behind an ammeter.
    joined = {n for n in deck.nodes() if groups.find(n) == groups.find(node)}
    here = {k for e in deck.elements if joined & set(e.nodes) for k in e.kind + "C" * is_charged(deck, e)}
    if "L" in here and ("area" in what or here & set("DS")):
        return "coilstop"       # an area is the flux of the coil
    if {"C", "D"} <= here:
        return "pump"
    return "?" if here & set("CLXQM") else "wavestart"


def kind(deck, what):
    """The kind that a finding looks like, by the words of its verdict."""
    what = what.rpartition("in a linear circuit; ")[2]
    if "flux of" in what:
        return "coilstop"
    if "currents at node" in what or "voltage of" in what:
        jumping = [e.name.lower() for e in deck.elements if e.jumps]
        return "late" if re.search(rf"voltage of ({'|'.join(jumping) or ' '})\b", what) else "law"
    named = NAMED.search(what)
    if not named:
        return "creep" if "no end" in what else "?" if "does not read" in what else "crash"
    letter, name, node = named.groups()
    if node:
        return of_a_current(deck, {node}, what)
    if named.group().endswith("start"):
        return "icstart"
    if letter == "v":
        return of_a_voltage(deck, name, place(what), what)
    x = deck.find(name)
    if x is None:
        return "?"
    return "coilstop" if x.kind == "L" else of_a_current(deck, side(deck, x), what)
