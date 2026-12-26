# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""A small netlist that a program can take apart and change.

It reads and writes the part of the dialect that the generator uses: one element
per line, no continuation lines, no parameters, no subcircuits of its own.  What
the tool knows about a deck (the seed, the tolerance, the relation that fails)
stands in lines that begin with `*!`, so a deck is all that `replay` needs.
"""
import re

# How many of the words after the name are nodes a current flows through, and
# how many after these are nodes that are only looked at.
TERMINALS = {"R": 2, "C": 2, "L": 2, "V": 2, "I": 2, "D": 2, "B": 2, "F": 2, "H": 2, "E": 2, "G": 2, "S": 2, "W": 2, "Q": 3, "M": 4,
             "K": 0}
CONTROLS = {"E": 2, "G": 2, "S": 2}
MODEL = {"D": 0, "S": 0, "Q": 0, "M": 0, "W": 1}        # the word of the tail that names it
NUMBER = re.compile(r"(?<![\w.])\d+\.?\d*(?:e[-+]?\d+)?(?![\w.])", re.I)
VOLTAGE = re.compile(r"\bv\(([^()]*)\)")
CURRENT = re.compile(r"\bi\((\w+)\)")
JUMP = re.compile(r"[?<>]|\bu\(|\bfloor\(")
GIVEN = re.compile(r"\bic=(\S+)")


class Element:
    """`nodes` carry its current, `controls` are only looked at, `tail` is the rest of the line."""

    def __init__(self, name, nodes, controls, tail):
        self.name, self.nodes, self.controls, self.tail = name, tuple(nodes), tuple(controls), tail

    @property
    def kind(self):
        return self.name[0].upper()

    @property
    def is_voltage(self):
        """Whether it fixes the voltage between its nodes."""
        return self.kind in "VEH" or self.kind == "B" and self.tail.lower().startswith("v")

    @property
    def recorded(self):
        """Whether its current is in the record, as i(name)."""
        return self.is_voltage or self.kind == "L"

    @property
    def jumps(self):
        return self.kind == "B" and bool(JUMP.search(self.tail))

    @property
    def is_switch(self):
        return self.kind in "SW"

    @property
    def is_transistor(self):
        """One of the kit, or one with a model card of its own."""
        return self.kind in "XQM"

    def value(self):
        return float(self.tail.split()[0])

    def given(self):
        """What a capacitor or a coil starts with, by its `ic=`, or None."""
        found = GIVEN.search(self.tail) if self.kind in "CL" else None
        return float(found.group(1)) if found else None

    def sources(self):
        """Names of the elements that it refers to."""
        if self.kind in "FHW":
            return [self.tail.split()[0].lower()]
        if self.kind == "K":
            return [w.lower() for w in self.tail.split()[:2]]
        return [w.lower() for w in CURRENT.findall(self.tail)] if self.kind == "B" else []

    def watched(self):
        """Nodes whose voltage it looks at."""
        found = list(self.controls)
        if self.kind == "B":
            found += [n.strip() for m in VOLTAGE.findall(self.tail) for n in m.split(",")]
        return found

    def model(self):
        return self.tail.split()[MODEL[self.kind]] if self.kind in MODEL else None

    def renamed(self, names):
        """The same element with nodes under the names that the dict gives."""
        def new(n):
            return names.get(n, n)
        tail = self.tail
        if self.kind == "B":
            tail = VOLTAGE.sub(lambda m: "v(" + ",".join(new(n.strip()) for n in m.group(1).split(",")) + ")", tail)
        return Element(self.name, map(new, self.nodes), map(new, self.controls), tail)

    def with_tail(self, tail):
        return Element(self.name, self.nodes, self.controls, tail)

    def line(self):
        return " ".join([self.name, *self.nodes, *self.controls, self.tail])


class Deck:
    """Elements, models (name -> text after it), initial voltages (node -> volts),
    options (name -> value), the analysis and the notes of the `*!` lines."""

    def __init__(self, elements=(), models=None, initial=None, options=None, step=1e-6, stop=1e-3, uic=False, notes=None):
        self.elements, self.models = list(elements), dict(models or {})
        self.initial, self.options = dict(initial or {}), dict(options or {})
        self.step, self.stop, self.uic, self.notes = step, stop, uic, dict(notes or {})

    def copy(self, **changes):
        d = Deck(self.elements, self.models, self.initial, self.options, self.step, self.stop, self.uic, self.notes)
        for name, value in changes.items():
            setattr(d, name, value)
        return d

    @property
    def reltol(self):
        return float(self.notes["reltol"])

    @property
    def kit(self):
        return any(e.kind == "X" for e in self.elements)

    def nodes(self):
        """All nodes but ground, in the order in which they appear."""
        return [n for n in dict.fromkeys(n for e in self.elements for n in e.nodes) if n != "0"]

    def find(self, name):
        return next((e for e in self.elements if e.name.lower() == name.lower()), None)

    def at(self, node):
        return [e for e in self.elements if node in e.nodes]

    def saves(self):
        return self.nodes() + [f"i({e.name.lower()})" for e in self.elements if e.recorded]

    def renamed(self, names):
        return self.copy(elements=[e.renamed(names) for e in self.elements],
                         initial={names.get(n, n): v for n, v in self.initial.items()})

    def cards(self):
        """The circuit without its analysis."""
        lines = [e.line() for e in self.elements]
        lines += [f".model {name} {text}" for name, text in self.models.items()]
        if self.initial:
            lines.append(".ic " + " ".join(f"v({n})={v!r}" for n, v in self.initial.items()))
        return lines

    def analysis(self):
        return f"tran {self.step!r} {self.stop!r}" + (" uic" if self.uic else "")

    def text(self, comments=()):
        lines = [f"* {self.notes.get('title', 'circuit')}"] + [f"* {c}".rstrip() for c in comments]
        lines += [f"*! {k}={v}" for k, v in self.notes.items() if k != "title"]
        if self.kit:
            lines.append('.lib "${SUMAC_SKY130}" tt')
        lines += self.cards()
        if self.options:
            lines.append(".options " + " ".join(f"{k}={v}" for k, v in self.options.items()))
        lines.append("." + self.analysis())
        lines.append(".save " + " ".join(s if s.startswith("i(") else f"v({s})" for s in self.saves()))
        return "\n".join(lines + [".end"]) + "\n"


def parse(text):
    """The deck that `text` holds.  What it does not know is an error: a check of
    a circuit that was not fully understood would be worth nothing."""
    d = Deck()
    lines = text.splitlines()
    d.notes["title"] = lines[0].lstrip("* ")
    for number, line in enumerate(lines[1:], 2):
        words = line.split()
        if line.startswith("*!"):
            key, _, value = line[2:].strip().partition("=")
            d.notes[key] = value
        elif not words or line.startswith("*"):
            continue
        elif words[0][0] != ".":
            kind = words[0][0].upper()
            if kind == "X":
                cut = next(k for k, w in enumerate(words) if w.startswith("sky130"))
                d.elements.append(Element(words[0], words[1:cut], (), " ".join(words[cut:])))
                continue
            if kind not in TERMINALS:
                raise ValueError(f"line {number}: element not known here: {line}")
            a = 1 + TERMINALS[kind]
            b = a + CONTROLS.get(kind, 0)
            if len(words) <= b:
                raise ValueError(f"line {number}: too few words: {line}")
            d.elements.append(Element(words[0], words[1:a], words[a:b], " ".join(words[b:])))
        elif words[0] == ".model":
            d.models[words[1]] = " ".join(words[2:])
        elif words[0] == ".ic":
            d.initial.update((n, float(v)) for n, v in re.findall(r"v\((\w+)\)=(\S+)", line))
        elif words[0] == ".options":
            d.options.update(w.split("=", 1) for w in words[1:])
        elif words[0] == ".tran":
            d.step, d.stop, d.uic = float(words[1]), float(words[2]), "uic" in words[3:]
        elif words[0] not in (".save", ".end", ".lib"):
            raise ValueError(f"line {number}: card not known here: {line}")
    if "reltol" not in d.notes:
        d.notes["reltol"] = d.options.get("reltol", "0.001")
    return d


class Groups:
    """Which nodes hang together."""

    def __init__(self):
        self.up = {}

    def find(self, n):
        while n in self.up:
            n = self.up[n]
        return n

    def join(self, a, b):
        """False if they were together before."""
        a, b = self.find(a), self.find(b)
        if a == b:
            return False
        self.up[a] = b
        return True


def card(deck, e):
    """The parameters of an element's model that are numbers."""
    pairs = (w.split("=") for w in deck.models[e.model()].partition("(")[2].rstrip(") ").split())
    return {k.lower(): float(v) for k, v in pairs}


def farads(deck, e):
    """The capacitance of a capacitor or of a diode at 0 V; 0 for anything else."""
    return e.value() if e.kind == "C" else card(deck, e).get("cjo", 0.0) if e.kind == "D" else 0.0


def is_charged(deck, e):
    """Whether it is a diode that stores charge, in its junction or in transit."""
    return e.kind == "D" and bool({"cjo", "tt"} & set(card(deck, e)))


def held(deck):
    """The nodes in groups within which sources fix every voltage."""
    groups = Groups()
    for e in deck.elements:
        if e.is_voltage:
            groups.join(*e.nodes)
    return groups


def capacitor_across_sources(deck):
    """Whether a capacitor lies between nodes that sources hold: its current shows
    in the sources' currents only, and in no voltage."""
    groups = held(deck)
    return any(e.kind == "C" and groups.find(e.nodes[0]) == groups.find(e.nodes[1]) for e in deck.elements)


def ill_posed(deck):
    """Why the deck is no proper circuit, or None: a loop of sources of voltage
    (coils count, as they carry any current at rest), a node without a path for
    direct current to ground, or something that refers to what is not there."""
    names = {e.name.lower() for e in deck.elements}
    if len(names) < len(deck.elements):
        return "two elements of one name"
    fixed, paths = Groups(), Groups()
    for e in deck.elements:
        if not set(e.sources()) <= names:
            return f"{e.name} refers to an element that is not there"
        if e.model() and e.model() not in deck.models:
            return f"{e.name} has no model"
        if e.is_voltage or e.kind == "L":
            if not fixed.join(*e.nodes):
                return f"{e.name} closes a loop of voltage sources and coils"
        if e.kind not in "CIGFK" and not (e.kind == "B" and not e.is_voltage):
            # Nothing flows into the gate of a transistor.
            ends = (e.nodes[0], *e.nodes[2:]) if e.kind in "XM" else e.nodes
            for n in ends[1:]:
                paths.join(ends[0], n)
    known = set(deck.nodes()) | {"0"}
    for n in deck.nodes():
        if paths.find(n) != paths.find("0"):
            return f"node {n} has no path to ground"
    for e in deck.elements:
        if not set(e.watched()) <= known:
            return f"{e.name} looks at a node that is not there"
    return None
