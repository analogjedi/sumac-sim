# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Makes the deck of a finding small while the same relation stays violated."""
import math
import re

from deck import NUMBER, capacitor_across_sources, ill_posed

SPARE = re.compile(r"\s(?:cjo|vj|m|tt|bv|ibv|nbv|vaf|cje|cjc|tf)=[^\s)]+")    # parameters that a model can do without


def tidied(deck):
    """Without models, initial voltages and couplings that refer to nothing."""
    names = {e.name.lower() for e in deck.elements}
    elements = [e for e in deck.elements if e.kind != "K" or set(e.sources()) <= names]
    used, nodes = {e.model() for e in elements}, deck.nodes()
    return deck.copy(elements=elements, models={m: t for m, t in deck.models.items() if m in used},
                     initial={n: v for n, v in deck.initial.items() if n in nodes})


def without(deck, gone):
    """The deck without some elements, and without those that refer to them."""
    gone = {e.name.lower() for e in gone}
    kept = [e for e in deck.elements if e.name.lower() not in gone and not (e.kind != "K" and set(e.sources()) & gone)]
    return tidied(deck.copy(elements=kept))


def own_nodes_watched(deck):
    """The elements that look at a node of their own.  A controlled source does so
    after its node and the node that it looks at were joined: it has become a
    resistance, and with the wrong sign a negative one."""
    return {e.name.lower() for e in deck.elements if set(e.watched()) & set(e.nodes) - {"0"}}


def joined(deck, a, b):
    """The deck with node b joined to a; elements that this shorts are gone."""
    other = deck.renamed({b: a})
    return tidied(other.copy(elements=[e for e in other.elements if e.kind in "KX" or len(set(e.nodes)) > 1]))


def digit(x):
    """x with one digit."""
    return float(f"{x:.0e}")


def rounded(text):
    """Texts in which one more of the numbers is simpler."""
    for m in NUMBER.finditer(text):
        x = float(m.group())
        for simple in dict.fromkeys((digit(x), 10.0 ** round(math.log10(x)) if x else 0.0)):
            if simple != x and len(f"{simple:g}") <= len(m.group()):
                yield text[:m.start()] + f"{simple:g}" + text[m.end():]


def simpler_sources(tail):
    """Shorter forms of a source: a steady value, or a line with fewer corners."""
    form, bracket, inside = tail.partition("(")
    if not bracket or form.strip().lower() not in ("pwl", "pulse", "sin", "exp"):
        return
    words = inside.rstrip(") ").split()
    yield words[1] if form.strip().lower() != "sin" else words[0]
    if form.strip().lower() == "pwl":
        for k in range(len(words) - 2, -1, -2):
            if len(words) > 4:
                yield f"pwl({' '.join(words[:k] + words[k + 2:])})"
    if form.strip().lower() == "exp" and len(words) == 6:
        yield f"exp({' '.join(words[:4])})"


def candidates(deck, shortest):
    """Smaller decks, the boldest steps first; no run shorter than `shortest`."""
    count = len(deck.elements)
    size = count // 2
    while size > 1:
        for k in range(0, count, size):
            yield without(deck, deck.elements[k:k + size])
        size //= 2
    # Every element alone, taken out or replaced by a wire.
    for e in reversed(deck.elements):
        yield without(deck, [e])
        if len(e.nodes) == 2:
            a, b = e.nodes
            yield joined(deck, *((a, b) if b != "0" else (b, a)))
    nodes = ["0"] + deck.nodes()
    for k, a in enumerate(nodes):
        for b in nodes[k + 1:]:
            yield joined(deck, a, b)
    # A shorter run, with the print step in the same proportion or as it was.
    for part in (0.1, 0.3, 0.5, 0.8):
        stop = float(f"{deck.stop * part:.1e}")
        if shortest <= stop < deck.stop:
            yield deck.copy(stop=stop, step=min(deck.step, stop))
            yield deck.copy(stop=stop, step=float(f"{deck.step * part:.1e}"))
    if deck.uic:
        yield deck.copy(uic=False)
    if deck.options:
        yield deck.copy(options={})
    for n in deck.initial:
        yield deck.copy(initial={m: v for m, v in deck.initial.items() if m != n})
    for k, e in enumerate(deck.elements):
        for tail in simpler_sources(e.tail) if e.kind in "VI" else [e.tail.split()[0]] if e.given() is not None else ():
            yield deck.copy(elements=deck.elements[:k] + [e.with_tail(tail)] + deck.elements[k + 1:])
    # A model with fewer parameters.
    for name, text in deck.models.items():
        for m in SPARE.finditer(text):
            yield deck.copy(models={**deck.models, name: text[:m.start()] + text[m.end():]})


def roundings(deck, _):
    """The same deck with one value simpler."""
    for step in (deck.stop / 100, digit(deck.step)):
        if digit(step) != deck.step:
            yield deck.copy(step=digit(step))
    if digit(deck.stop) != deck.stop:
        yield deck.copy(stop=digit(deck.stop), step=min(deck.step, digit(deck.stop)))
    for k, e in enumerate(deck.elements):
        for tail in rounded(e.tail):
            yield deck.copy(elements=deck.elements[:k] + [e.with_tail(tail)] + deck.elements[k + 1:])
    for name, text in deck.models.items():
        for other in rounded(text):
            yield deck.copy(models={**deck.models, name: other})
    for n, v in deck.initial.items():
        if digit(v) != v:
            yield deck.copy(initial={**deck.initial, n: digit(v)})


def renumbered(deck):
    """Nodes and elements numbered from 1 again."""
    deck = deck.renamed({n: f"n{k}" for k, n in enumerate(deck.nodes(), 1)} if all(re.fullmatch(r"n\d+", n) for n in deck.nodes()) else {})
    return deck


def shrink(deck, fails, budget=600):
    """The smallest deck found for which `fails(deck)` still holds, and how many
    decks were tried.  A step that leads to a circuit that is no proper one is not
    taken: it would fail for another reason.  Nor is one that puts a capacitor
    straight across a source where there was none, or that makes an element look
    at a node of its own, for the same reason."""
    was_ill, was_across, were_own = ill_posed(deck) is not None, capacitor_across_sources(deck), own_nodes_watched(deck)
    tried, seen, shortest = 0, {deck.text()}, deck.stop / 1000

    def first(source):
        nonlocal tried
        for other in source:
            text = other.text()
            if text in seen or not other.nodes() or (ill_posed(other) and not was_ill) \
                    or (capacitor_across_sources(other) and not was_across) or own_nodes_watched(other) - were_own:
                continue
            seen.add(text)
            if tried >= budget:
                return None
            tried += 1
            if fails(other):
                return other
        return None

    for steps in (candidates, roundings, candidates):
        while True:
            smaller = first(steps(deck, shortest))
            if smaller is None:
                break
            deck = smaller
    last = renumbered(deck)
    return (last if fails(last) else deck), tried
