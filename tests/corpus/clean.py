# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Turns a downloaded testbench into a deck that is safe to give a simulator.

A netlist is untrusted input: ngspice runs shell commands found in it.  So
nothing is passed through.  Every card is read, classified and either emitted,
dropped (output requests, `.control` blocks) or refused with the reason.
Comments are dropped, because ngspice executes some of them (`*#`).  Includes
are pasted in after the same treatment; model libraries are replaced by the
ones of the local kit.
"""
import re
from pathlib import Path

ELEMENTS = set("abcdefghijklmoqrstuvwx")
# Model types that cannot name a file or load code.
MODELS = {"nmos", "pmos", "npn", "pnp", "d", "r", "res", "c", "l", "sw", "csw", "urc", "ltra",
          "adc_bridge", "dac_bridge", "d_buffer", "d_inverter", "d_and", "d_nand", "d_or",
          "d_nor", "d_xor", "d_xnor", "d_dff", "d_dlatch", "d_jkff", "d_tff", "d_srff",
          "d_srlatch", "d_pullup", "d_pulldown", "d_tristate", "d_osc", "d_fdiv"}
KEPT = {".subckt", ".ends", ".model", ".param", ".params", ".parameter", ".options", ".option", ".opt", ".temp",
        ".global", ".ic", ".nodeset", ".func", ".if", ".else", ".elseif", ".endif"}
OUTPUT = {".save", ".probe", ".print", ".plot", ".meas", ".measure", ".four", ".width"}
ANALYSES = {"tran", "ac", "dc", "op", "noise"}
FORBIDDEN = re.compile(r"(?i)`|\$\(|\bfile\s*=|filesource|d_cosim|d_state|d_source|input_file|"
                       r"state_file|\bsimulation\s*=|\bcodemodel\b|\bosdi\b")


class Refused(Exception):
    pass


def neutral(name):
    """A path without the name of the person in whose home folder it lies."""
    return re.sub(r"^/(home|Users)/[^/]+/", r"/\1/someone/", name)


def logical_lines(text):
    """Cards with continuations joined and comments removed."""
    out = []
    for raw in text.replace("\r", "").split("\n"):
        line = raw.strip()
        if not line or line.startswith("*") or line.startswith("//") or line.startswith("$"):
            continue
        line = re.split(r"\s;|\s\$\s|\s//", line)[0].rstrip()
        if line.startswith("+"):
            if out:
                out[-1] += " " + line[1:].strip()
        elif line:
            out.append(line)
    return out


class Deck:
    """A testbench for the SkyWater 130 kit.  What another kit does otherwise is in a class below."""

    def __init__(self, design_root, kit, includes=None, substitute=None, cells=None):
        self.root = Path(design_root).resolve()
        self.kit = Path(kit)              # .../sky130A
        # Name in the netlist -> path in the download.  A name below somebody's home
        # folder is written with /home/someone/ in testbenches.json.
        self.includes = {neutral(name): path for name, path in (includes or {}).items()}
        self.substitute = substitute or {}
        self.cells = cells                # folder of the netlists stdcells.py wrote
        self.roots = [self.root]
        for value in self.includes.values():
            if value.startswith("@"):     # "@OTHER_DOWNLOAD/path": a dependency
                self.roots.append(self.root.parent / value[1:].split("/")[0])
        self.cards = []
        self.analyses = []
        self.outputs = []                 # text of the output requests
        self.notes = []
        self._names = None                # file name -> paths in the download
        self._depth = 0

    def add(self, card, path):
        """A card the testbench's runner would have supplied."""
        self._card(card, card.split()[0].lower(), Path(path).resolve())

    def read(self, path, title=True, section=None):
        path = Path(path).resolve()
        if not any(path.is_relative_to(r) for r in self.roots):
            raise Refused(f"{path.name}: outside the download")
        self._depth += 1
        if self._depth > 12:
            raise Refused("includes nested too deeply")
        text = path.read_text(errors="replace")
        for key, value in self.substitute.items():
            text = text.replace(key, value)
        if title:                         # the first line of a deck is its title
            text = text.split("\n", 1)[1] if "\n" in text else ""
        lines = logical_lines(text)
        if section:
            lines = self._section(lines, section, path)
        control = False
        for line in lines:
            word = line.split()[0].lower()
            if control:
                if word == ".endc":
                    control = False
                elif word == ".include":
                    self._script(line.split(None, 1)[1].strip().strip("\"'"), path)
                else:
                    self._control(line)
                continue
            if word == ".control":
                control = True
                continue
            self._card(line, word, path)
        self._depth -= 1

    def _section(self, lines, section, path):
        inside, out = False, []
        for line in lines:
            f = line.split()
            word = f[0].lower()
            if word == ".lib" and len(f) == 2:
                inside = f[1].lower() == section.lower()
            elif word == ".endl":
                inside = False
            elif inside:
                out.append(line)
        if not out:
            raise Refused(f"{path.name}: no library section '{section}'")
        return out

    def _script(self, name, from_path):
        """A file of control commands included inside `.control`.  Like the
        block itself it only says which analyses to run and what to look at."""
        own = self._find(name, from_path)
        if not own or not own.resolve().is_relative_to(self.root):
            self.notes.append(f"control script not found: {name}")
            return
        for line in logical_lines(own.read_text(errors="replace")):
            self._control(line)

    def _control(self, line):
        f = line.split()
        word = f[0].lower()
        if word == "run":
            return
        if word in ANALYSES:
            if "$" in line or "{" in line:
                self.notes.append(f"analysis with a script variable not expressed: {line}")
            else:
                self.analyses.append(" ".join(f).lower())
        elif word in ("plot", "print", "wrdata", "meas", "write", "let", "gnuplot", "hardcopy"):
            self.outputs.append(line)
        elif word in ("alter", "altermod", "alterparam", "dowhile", "foreach", "repeat", "while"):
            self.notes.append(f"control statement dropped: {line}")

    def _card(self, line, word, path):
        if word in OUTPUT:
            self.outputs.append(line)
            return
        if FORBIDDEN.search(line):
            raise Refused(f"forbidden construct: {line[:80]}")
        if word in (".include", ".inc", ".incl"):
            self._include(line.split(None, 1)[1].strip().strip("\"'"), path)
        elif word == ".lib":
            f = line.split()
            if len(f) != 3:
                raise Refused(f".lib card not understood: {line}")
            self._library(f[1].strip("\"'"), f[2], path)
        elif word[0] == ".":
            name = word[1:]
            if name in ANALYSES:
                self.analyses.append(line[1:].lower())
            elif word == ".step":         # ngspice ignores it as well
                self.notes.append(f"card dropped: {line}")
            elif word in (".end", ".title", ".csparam"):
                pass
            elif word in KEPT:
                if word == ".model":
                    self._model(line)
                self.cards.append(line)
            else:
                raise Refused(f"unknown card: {line[:80]}")
        elif word[0] in ELEMENTS:
            self.cards.append(line)
        else:
            raise Refused(f"line cannot be classified: {line[:80]}")

    def _model(self, line):
        m = re.match(r"(?i)\.model\s+\S+\s+([a-z_0-9]+)", line)
        if not m or m.group(1).lower() not in MODELS:
            raise Refused(f"model type not allowed: {line[:80]}")

    def _find(self, name, from_path):
        """A file of the download named by an include, or None."""
        if neutral(name) in self.includes:
            value = self.includes[neutral(name)]
            return self.root.parent / value[1:] if value.startswith("@") else self.root / value
        near = from_path.parent / name
        if not name.startswith(("/", "~", "$")) and near.is_file():
            return near
        if self._names is None:
            self._names = {}
            for p in self.root.rglob("*"):
                self._names.setdefault(p.name, []).append(p)
        parts = [p for p in re.split(r"[\\/]", name) if p not in ("", ".", "..", "~")]
        # The longest tail of the named path that exists once in the download.
        for n in range(len(parts), 0, -1):
            tail = "/".join(parts[-n:])
            hits = [p for p in self._names.get(parts[-1], [])
                    if p.is_file() and p.as_posix().endswith("/" + tail)]
            if hits:
                # Of several, the one in the nearest folder around the netlist.
                def shared(h):
                    n = 0
                    for a, b in zip(h.parts, from_path.parts):
                        if a != b:
                            break
                        n += 1
                    return n
                nearest = max(map(shared, hits))
                hits = [h for h in hits if shared(h) == nearest]
                if len({h.read_bytes() for h in hits}) > 1:
                    raise Refused(f"include '{name}': {len(hits)} different files match")
                return hits[0]
        return None

    def _kit_file(self, name):
        """The file of the local kit that a path into somebody's kit means."""
        parts = re.split(r"[\\/]", name)
        base = parts[-1]
        if not re.search(r"(?i)sky130|pdk|corners|r\+c|skywater", name):
            return None
        for folder in ("libs.tech/combined", "libs.tech/ngspice"):
            if folder.split("/")[-1] in parts:
                tail = self.kit / folder / "/".join(parts[parts.index(folder.split("/")[-1]) + 1:])
                if tail.is_file():
                    return tail
        # A path into the bare device library: open_pdks' copy of the same file is
        # the one ngspice can read.
        if "models" in parts and ".." not in parts:
            rest = parts[len(parts) - 1 - parts[::-1].index("models") + 1:]
            tail = self.kit / "libs.tech/ngspice" / "/".join(rest)
            if rest and tail.is_file():
                return tail
        if "cells" in parts:
            tail = self.kit / "libs.ref/sky130_fd_pr/spice" / base
            if tail.is_file():
                return tail
        hits = sorted(self.kit.rglob(base))
        if len(parts) > 1:
            same = [h for h in hits if h.parent.name == parts[-2]]
            hits = same or hits
        return hits[0] if len(hits) >= 1 and base.startswith(("sky130", "res_", "tt", "ss", "ff")) else None

    def _include(self, name, from_path):
        base = re.split(r"[\\/]", name)[-1]
        if self.cells and re.fullmatch(r"sky130_fd_sc_\w+\.spice", base) and (self.cells / base).is_file():
            card = f'.include "{self.cells / base}"'
            if card not in self.cards:
                self.cards.append(card)
            return
        own = self._find(name, from_path) if "libs.tech" not in name and "libs.ref" not in name else None
        if own and not re.match(r"sky130_fd_(pr|sc)", own.name):
            self.read(own, title=False)
            return
        kit = self._kit_file(name)
        if kit:
            self.cards.append(f'.include "{kit}"')
            return
        if own:
            self.read(own, title=False)
            return
        raise Refused(f"include not found: {name}")

    def _library(self, name, section, from_path):
        base = re.split(r"[\\/]", name)[-1]
        if re.fullmatch(r"sky130\.lib(\.spice)?", base):
            flavour = "combined" if "combined" in name else "ngspice"
            card = f'.lib "{self.kit}/libs.tech/{flavour}/sky130.lib.spice" {section}'
            if card not in self.cards:
                self.cards.append(card)
            return
        own = self._find(name, from_path)
        if not own:
            raise Refused(f"library not found: {name}")
        self.read(own, title=False, section=section)


class Gf180(Deck):
    """A testbench for GF180MCU; `kit` is the folder with the foundry's model files.  A netlist names these files as
    they are published or as open_pdks installed them until 2025, below any folder or none, and some designs carry a
    copy of their own.  The base name says which file of the local kit is meant."""

    MODEL = re.compile(r"(?i)(design|sm141064|sm141064_mim|smbb000149)\.(spice|ngspice)")
    SECTIONS = ("typical", "res_typical", "bjt_typical", "diode_typical", "moscap_typical", "mimcap_typical")

    def models(self):
        """The cards by which a testbench's own runner takes the kit in, where the netlist does not."""
        self._include("design.spice", self.root)
        for section in self.SECTIONS:
            self._library("sm141064.spice", section, self.root)

    def _of_kit(self, name):
        m = self.MODEL.fullmatch(re.split(r"[\\/]", name)[-1])
        return self.kit / f"{m.group(1).lower()}.spice" if m else None

    def _once(self, card):
        if card not in self.cards:
            self.cards.append(card)

    def _include(self, name, from_path):
        kit = self._of_kit(name)
        if kit:
            self._once(f'.include "{kit}"')
            return
        own = self._find(name, from_path)
        if not own:
            raise Refused(f"include not found: {name}")
        self.read(own, title=False)

    def _library(self, name, section, from_path):
        kit = self._of_kit(name)
        if kit:
            self._once(f'.lib "{kit}" {section}')
            return
        own = self._find(name, from_path)
        if not own:
            raise Refused(f"library not found: {name}")
        self.read(own, title=False, section=section)


def top_level(cards):
    """(nodes, voltage source names) of the circuit outside subcircuits."""
    nodes, sources, depth = [], [], 0
    for line in cards:
        f = line.lower().replace("(", " ").replace(")", " ").replace(",", " ").split()
        if f[0] == ".subckt":
            depth += 1
        elif f[0] == ".ends":
            depth -= 1
        if depth or f[0][0] == ".":
            continue
        kind = f[0][0]
        if kind == "x":
            plain = []
            for t in f[1:]:
                if "=" in t or t == "params:":
                    break
                plain.append(t)
            used = plain[:-1]
        elif kind in "rclvidbw":
            used = f[1:3]
        elif kind in "ms":
            used = f[1:5]
        elif kind in "qj":
            used = f[1:4]
        elif kind in "eg":
            used = f[1:3]
        else:
            used = []
        if kind == "v":
            sources.append(f[0])
        for n in used:
            if n not in ("0", "gnd") and n not in nodes and "=" not in n:
                nodes.append(n)
    return nodes, sources


def held(cards):
    """The top-level nodes that voltage sources alone tie to ground, directly or
    through one another.  No simulator computes their voltage."""
    pairs, depth = [], 0
    for line in cards:
        f = line.lower().replace("(", " ").replace(")", " ").replace(",", " ").split()
        if f[0] == ".subckt":
            depth += 1
        elif f[0] == ".ends":
            depth -= 1
        elif not depth and f[0][0] == "v" and len(f) > 2:
            pairs.append(f[1:3])
    ground = {"0", "gnd"}
    tied, grew = set(ground), True
    while grew:
        grew = False
        for a, b in pairs:
            if (a in tied) != (b in tied):
                tied.update((a, b))
                grew = True
    return tied - ground


def plotted(outputs, nodes):
    """The top-level nodes that the testbench looks at."""
    text = " ".join(outputs).lower()
    named = set()
    for a, b in re.findall(r"\bv\(\s*([^(),\s]+)\s*(?:,\s*([^(),\s]+)\s*)?\)", text):
        named.update((a, b))
    named.update(re.split(r"[\s{}+*=-]+", text))
    return [n for n in nodes if n in named]
