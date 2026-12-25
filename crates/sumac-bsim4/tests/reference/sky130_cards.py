# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Read the BSIM4 cards of one SKY130 library section as plain numbers.

The cards are written as expressions such as
`{0.519+MC_MM_SWITCH*AGAUSS(0,1.0,1)*(slope/sqrt(l*w*mult))}`. In a nominal
section the switches are zero, so every card reduces to constants. Library text
is parsed here, never executed.
"""

import math
import os
import re

SUFFIX = {"t": 1e12, "g": 1e9, "meg": 1e6, "k": 1e3, "m": 1e-3, "u": 1e-6,
          "n": 1e-9, "p": 1e-12, "f": 1e-15, "a": 1e-18}
TOKEN = re.compile(
    r"\s*(?:(?P<num>(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(?P<unit>[a-z]*)"
    r"|(?P<name>[a-z_][a-z0-9_.]*)|(?P<op>\*\*|[-+*/^(),?:<>]))")
FUNCTIONS = {
    "sqrt": math.sqrt, "abs": abs, "exp": math.exp, "log": math.log,
    "cosh": math.cosh, "tanh": math.tanh, "floor": math.floor,
    "min": min, "max": max, "pow": pow, "pwr": lambda x, y: abs(x) ** y,
    # Nominal value of a random draw.
    "agauss": lambda nom, *_: nom, "gauss": lambda nom, *_: nom,
}


class Undefined(Exception):
    pass


def _tokens(text):
    text = text.lower().replace("{", "(").replace("}", ")").replace("'", " ").replace('"', " ")
    at, out = 0, []
    while text[at:].strip():
        m = TOKEN.match(text, at)
        if not m:
            raise ValueError(f"cannot read '{text[at:at + 30]}'")
        at = m.end()
        if m["num"]:
            unit = m["unit"]
            scale = SUFFIX["meg"] if unit.startswith("meg") else SUFFIX.get(unit[:1], 1.0)
            out.append(("num", float(m["num"]) * scale if scale != 1.0 else float(m["num"])))
        elif m["name"]:
            out.append(("name", m["name"]))
        else:
            out.append(("op", m["op"]))
    out.append(("end", None))
    return out


class _Parser:
    """Precedence climbing over the operators the library uses."""

    def __init__(self, text, lookup):
        self.toks, self.i, self.lookup = _tokens(text), 0, lookup

    def peek(self):
        return self.toks[self.i][1] if self.toks[self.i][0] == "op" else None

    def take(self):
        self.i += 1
        return self.toks[self.i - 1]

    def expect(self, op):
        if self.take() != ("op", op):
            raise ValueError(f"expected '{op}'")

    def whole(self):
        v = self.choice()
        if self.toks[self.i][0] != "end":
            raise ValueError("trailing text")
        return v

    def choice(self):
        c = self.compare()
        if self.peek() != "?":
            return c
        self.take()
        a = self.choice()
        self.expect(":")
        b = self.choice()
        return a if c else b

    def compare(self):
        v = self.sum()
        while self.peek() in ("<", ">"):
            op, o = self.take()[1], self.sum()
            v = float(v < o if op == "<" else v > o)
        return v

    def sum(self):
        v = self.product()
        while self.peek() in ("+", "-"):
            op, o = self.take()[1], self.product()
            v = v + o if op == "+" else v - o
        return v

    def product(self):
        v = self.power()
        while self.peek() in ("*", "/"):
            op, o = self.take()[1], self.power()
            v = v * o if op == "*" else v / o
        return v

    def power(self):
        v = self.unary()
        while self.peek() in ("^", "**"):
            self.take()
            v = abs(v) ** self.unary()
        return v

    def unary(self):
        if self.peek() in ("+", "-"):
            sign = -1.0 if self.take()[1] == "-" else 1.0
            return sign * self.unary()
        kind, v = self.take()
        if kind == "num":
            return v
        if kind == "name":
            if self.peek() == "(":
                self.take()
                args = [self.choice()]
                while self.peek() == ",":
                    self.take()
                    args.append(self.choice())
                self.expect(")")
                return float(FUNCTIONS[v](*args))
            return self.lookup(v)
        if (kind, v) == ("op", "("):
            v = self.choice()
            self.expect(")")
            return v
        raise ValueError(f"unexpected {v}")


def evaluate(text, lookup):
    return _Parser(text, lookup).whole()


def _logical_lines(path):
    """Statements of one file, continuation lines joined, comments dropped."""
    line = None
    with open(path, encoding="latin-1") as f:
        for raw in f:
            raw = raw.strip()
            if not raw or raw[0] in "*$#":
                continue
            raw = re.split(r"(?<=[\s,])\$|;", raw)[0].rstrip()
            if raw.startswith("+"):
                line = (line or "") + " " + raw[1:]
            else:
                if line:
                    yield line
                line = raw
    if line:
        yield line


def _statements(path, section=None):
    active = section is None
    for line in _logical_lines(path):
        word = line.split(None, 1)[0].lower()
        if section is not None:
            if word == ".lib":
                active = line.split()[1].lower() == section
                continue
            if word == ".endl":
                active = False
                continue
        if not active:
            continue
        if word in (".include", ".inc"):
            target = line.split(None, 1)[1].strip().strip("\"'")
            yield from _statements(os.path.join(os.path.dirname(path), target))
        else:
            yield line


ASSIGN = re.compile(r"([a-z_][a-z0-9_]*)\s*=\s*", re.I)


def assignments(text):
    """`a = 1 b={c + 1}` as an ordered dictionary of strings."""
    # An '=' inside braces or quotes does not start an assignment; the library
    # has none, so the plain pattern is enough.
    found = list(ASSIGN.finditer(text))
    out = {}
    for k, m in enumerate(found):
        end = found[k + 1].start() if k + 1 < len(found) else len(text)
        out[m[1].lower()] = text[m.end():end].strip()
    return out


class Library:
    """All parameters and BSIM4 cards of a library section."""

    def __init__(self, path, section):
        self.params, self.subckts, self._cache = {}, {}, {}
        sub = None
        for line in _statements(path, section):
            word, _, rest = line.partition(" ")
            word = word.lower()
            if word == ".subckt":
                name = rest.split()[0].lower()
                sub = {"params": {}, "cards": {}, "fets": []}
                self.subckts[name] = sub
            elif word == ".ends":
                sub = None
            if word in (".param", ".subckt"):
                (sub["params"] if sub else self.params).update(assignments(rest))
            elif word == ".model" and sub is not None:
                name, kind, body = (rest.split(None, 2) + [""])[:3]
                if kind.lower() in ("nmos", "pmos"):
                    sub["cards"][name.lower()] = (kind.lower(), assignments(body))
            elif word[0] == "m" and sub is not None:
                sub["fets"].append(line)

    def _global(self, name):
        if name not in self._cache:
            if name not in self.params:
                raise Undefined(name)
            self._cache[name] = evaluate(self.params[name], self._global)
        return self._cache[name]

    def card(self, subckt, name, **actual):
        """One card as `(kind, {parameter: number})` for an instance whose
        subcircuit parameters are `actual`."""
        sub = self.subckts[subckt]
        cache = dict(actual)

        def lookup(n):
            if n not in cache:
                cache[n] = evaluate(sub["params"][n], lookup) if n in sub["params"] else self._global(n)
            return cache[n]

        kind, body = sub["cards"][name]
        return kind, {k: evaluate(v, lookup) for k, v in body.items()}
