#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Turn a model into a shared library that Sumac can load.

    build.py verilator --top sar -o libsar.dylib sar.v
    build.py icarus    --top sar -o libsar.dylib sar.v
    build.py python    --class Pwm -o libpwm.dylib pwm.py
    build.py check verilator icarus python

The last form says what is missing on this machine for each of the languages
named, one line each, and exits with 1 if there is anything. It exits with 3 if
a simulator is installed and does not say which version it is: that one is not
missing, it does not work.

All libraries export the interface of crates/sumac-cosim/include/sumac_cosim.h.
Intermediate files go to <output>.build, which is removed first. The Icarus and
Python libraries refer to files by absolute path, so they cannot be moved alone.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import sysconfig

HERE = os.path.dirname(os.path.abspath(__file__))
INCLUDE = os.path.join(HERE, "..", "crates", "sumac-cosim", "include")
IN, OUT = 0, 1
LOGIC, REAL = 0, 1

# The oldest versions that will do. Verilator: --sched-zero-delay is from 5.046.
VERILATOR = (5, 46)
ICARUS = (13, 0)


class Refused(Exception):
    """Something this tool cannot translate faithfully."""


class Unusable(Refused):
    """A program that is installed and does not work, which is not the same as one
    that is missing: tests that need it fail, and are not skipped."""


def run(command, **kw):
    done = subprocess.run(command, capture_output=True, text=True, **kw)
    if done.returncode != 0:
        name = os.path.basename(command[0])
        raise Refused("%s failed\n%s%s" % (name, done.stdout, done.stderr))
    return done


def cc():
    return os.environ.get("CC", "cc")


def shared_flags():
    return ["-shared", "-fPIC", "-fvisibility=hidden", "-O2", "-Wall", "-Wextra", "-Werror", "-I" + INCLUDE]


def c_string(text):
    return '"%s"' % text.replace("\\", "\\\\").replace('"', '\\"')


def found(variable, usual):
    """The full path of a program, or None."""
    return shutil.which(os.environ.get(variable, usual))


def version(command, pattern):
    """The version a program reports, as (major, minor)."""
    try:
        done = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    except OSError as problem:
        raise Unusable("%s cannot be run: %s" % (command[0], problem))
    said = re.search(pattern, done.stdout + done.stderr)
    if not said:
        # What it says instead is usually the reason: iverilog -V, for one, needs
        # a TMPDIR that it can write to.
        lines = (done.stdout + done.stderr).strip().splitlines()
        raise Unusable("%s does not say which version it is%s" % (command[0], ", but: " + lines[0] if lines else ""))
    return int(said.group(1)), int(said.group(2))


def lacking(language):
    """Why libraries of this language cannot be built here, or None."""
    if not found("CC", "cc"):
        return "a C compiler was not found"
    if language == "verilator":
        program = found("VERILATOR", "verilator")
        if not program:
            return "Verilator was not found; %d.%03d or later is needed" % VERILATOR
        have = version([program, "--version"], r"Verilator (\d+)\.(\d+)")
        if have < VERILATOR:
            return "Verilator %d.%03d or later is needed, and this is %d.%03d" % (*VERILATOR, *have)
        for what, variable, usual in (("a C++ compiler", "CXX", "c++"), ("make", "MAKE", "make")):
            if not found(variable, usual):
                return "%s was not found, which Verilator needs" % what
    elif language == "icarus":
        program = found("IVERILOG", "iverilog")
        if not program or not found("VVP", "vvp"):
            return "Icarus Verilog was not found; %d.%d or later is needed" % ICARUS
        have = version([program, "-V"], r"Icarus Verilog version (\d+)\.(\d+)")
        if have < ICARUS:
            return "Icarus Verilog %d.%d or later is needed, and this is %d.%d" % (*ICARUS, *have)
    else:
        library, header = python_library(), os.path.join(sysconfig.get_path("include"), "Python.h")
        for place in (library, header):
            if not os.path.exists(place):
                return "this Python (%s) has no %s; Debian has it in the package python3-dev" % (sys.executable, place)
    return None


def phases(options, ports):
    """Apply --phase NAME=N to the list of ports."""
    for item in options.phase:
        name, _, number = item.partition("=")
        found = [p for p in ports if p["name"] == name and p["dir"] == IN]
        if not found or not number.isdigit():
            raise Refused("--phase %s: it takes INPUT=NUMBER, and there is no such input or number" % item)
        found[0]["phase"] = int(number)


def plain_name(name):
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_$]*", name) or "__" in name:
        raise Refused("port '%s': only plain names without a double underscore are supported" % name)


def plain_range(name, msb, lsb):
    # Signals are called name[width-1] down to name[0]. With any other range the
    # names would mean other bits than in the source.
    if lsb != 0 or msb < 0:
        raise Refused("port '%s' is declared [%d:%d]; only ranges [N:0] are supported" % (name, msb, lsb))


# ---------------------------------------------------------------- Verilator


def walk(node, path=()):
    """Every node of Verilator's syntax tree, with the keys that lead to it."""
    if isinstance(node, dict):
        yield node, path
        for key, value in node.items():
            if isinstance(value, (list, dict)):
                yield from walk(value, path + ((node.get("type"), key),))
    elif isinstance(node, list):
        for value in node:
            yield from walk(value, path)


def verilator_ports(tree, header, top):
    """Ports of the top module: directions and types from the syntax tree, widths
    from the C++ header that Verilator wrote."""
    nodes = {n["addr"]: n for n, _ in walk(tree) if "addr" in n}
    module = next((m for m in tree["modulesp"] if m.get("origName") == top), None)
    if module is None:
        raise Refused("there is no module '%s'" % top)
    widths = {}
    for name, msb, lsb in re.findall(r"VL_(?:IN|OUT)(?:8|16|64|W)?\(&(\w+),(\d+),(\d+)", header):
        widths[name] = int(msb) - int(lsb) + 1
    reals = set(re.findall(r"^\s*double\s*&(\w+);", header, re.M))
    ports = []
    for var in module["stmtsp"]:
        if var["type"] != "VAR" or not var.get("isPrimaryIO"):
            continue
        name = var["origName"]
        plain_name(name)
        if var["direction"] not in ("INPUT", "OUTPUT"):
            raise Refused("port '%s' is %s; only inputs and outputs are supported" % (name, var["direction"].lower()))
        dtype = nodes[var["dtypep"]]
        while dtype["type"] in ("REFDTYPE", "ENUMDTYPE"):
            dtype = nodes[dtype["refDTypep"]]
        if dtype["type"] == "UNPACKARRAYDTYPE":
            raise Refused("port '%s' is an unpacked array; pack it or split it" % name)
        declared = dtype.get("range") or dtype.get("declRange", "").strip("[]")
        if declared:
            plain_range(name, *map(int, declared.split(":")))
        real = dtype.get("keyword") in ("real", "realtime", "shortreal")
        if real and name in reals:
            width = 1
        elif not real and name in widths:
            width = widths[name]
        else:
            raise Refused("port '%s' has a type that is not supported" % name)
        direction = IN if var["direction"] == "INPUT" else OUT
        ports.append({"name": name, "dir": direction, "kind": REAL if real else LOGIC, "width": width, "phase": 0})
    return ports


def z_values(tree, files):
    """Places where the source assigns Z. Patterns of casez and ==? do not count."""
    places = []
    for node, path in walk(tree):
        if node.get("type") != "CONST" or "z" not in node["name"].partition("'")[2]:
            continue
        if ("CASEITEM", "condsp") in path or any(t in ("EQWILD", "NEQWILD") and k == "rhsp" for t, k in path):
            continue
        letter, _, rest = node["loc"].partition(",")
        name = files.get(letter, {}).get("filename", "?")
        places.append("%s:%s" % (name, rest.partition(":")[0]))
    return sorted(set(places))


def generate_verilator_header(ports, path):
    put, get = [], []
    for k, p in enumerate(ports):
        member = "t." + p["name"]
        if p["kind"] == REAL:
            if p["dir"] == IN:
                put.append("    case %d: %s = c.real; break;" % (k, member))
            else:
                get.append("    case %d: c.real = %s; break;" % (k, member))
        elif p["dir"] == IN:
            put.append("    case %d: set_bit(%s, bit, c.logic == FC_L1); break;" % (k, member))
        else:
            get.append("    case %d: c.logic = get_bit(%s, bit); break;" % (k, member))
    rows = ",\n".join("    {%s, %d, %d, %d, %d}" % (c_string(p["name"]), p["dir"], p["kind"], p["width"], p["phase"])
                      for p in ports)
    text = """static const fc_port PORTS[] = {
%s
};

static void put_port(Vfx &t, uint32_t port, uint32_t bit, const fc_change &c) {
    (void)t; (void)bit; (void)c;
    switch (port) {
%s
    default: break;
    }
}

static void get_port(Vfx &t, uint32_t port, uint32_t bit, fc_change &c) {
    (void)t; (void)bit; (void)c;
    switch (port) {
%s
    default: break;
    }
}
""" % (rows, "\n".join(put), "\n".join(get))
    with open(path, "w") as f:
        f.write(text)


def verilator(options, build):
    verilator = os.environ.get("VERILATOR", "verilator")
    sources = [os.path.abspath(s) for s in options.sources]
    # --sched-zero-delay: a computed delay may turn out to be #0, and then it has
    # to behave like one.
    common = ["--timing", "--sched-zero-delay", "--timescale", "1ns/1fs", "--x-assign", "0", "--x-initial", "0",
              "--top-module", options.top, "--prefix", "Vfx"]
    common += ["-D" + d for d in options.define] + ["-I" + os.path.abspath(i) for i in options.include]
    common += ["-G" + p for p in options.param] + options.pass_on

    # Undriven signals are asked for because an output nobody drives would
    # silently be 0.
    lint = run([verilator, "--lint-only", "-Wwarn-UNDRIVEN", "-Wno-fatal"] + common + sources)
    # A first pass for the list of ports.
    tree_dir = os.path.join(build, "tree")
    run([verilator, "--json-only", "-Wno-fatal", "--Mdir", tree_dir] + common + sources)
    with open(os.path.join(tree_dir, "Vfx.tree.json")) as f:
        tree = json.load(f)
    with open(os.path.join(tree_dir, "Vfx.tree.meta.json")) as f:
        files = json.load(f)["files"]
    obj = os.path.join(build, "obj")
    run([verilator, "--cc", "-Wno-fatal", "--Mdir", obj] + common + sources)
    with open(os.path.join(obj, "Vfx.h")) as f:
        header = f.read()
    ports = verilator_ports(tree, header, options.top)
    outputs = {p["name"] for p in ports if p["dir"] == OUT}
    undriven = outputs & set(re.findall(r"%Warning-UNDRIVEN:[^\n]*'(\w+)'", lint.stderr))
    if undriven:
        raise Refused("output '%s' is not (completely) driven; Verilator would give 0" % sorted(undriven)[0])
    places = z_values(tree, files)
    if places and not options.allow_z:
        raise Refused("Z is assigned at %s. Verilator knows only 0 and 1, so a released output would read 0. "
                      "Use the Icarus path, or pass --allow-z if no Z reaches an output port" % ", ".join(places))
    phases(options, ports)
    generate_verilator_header(ports, os.path.join(build, "sumac_ports.h"))

    # A makefile cannot hold a path with a blank in it. So whatever Verilator's
    # compiles goes into the build folder, make runs there with nothing but
    # relative paths, and the finished library is moved to its place.
    split = [s for s in sources if not s.endswith((".v", ".sv", ".vh", ".svh", ".vlt")) and re.search(r"\s", s)]
    if split:
        raise Refused("%s: make cannot compile or link a file whose path contains a blank" % split[0])
    shutil.copy(os.path.join(INCLUDE, "sumac_cosim.h"), build)

    # Without -ffp-contract=off the compiler merges a*b+c into one operation,
    # and real values differ in the last bit from what Verilog defines.
    cflags = ["-fPIC", "-ffp-contract=off", "-fvisibility=hidden", "-I..", "-DVL_USER_STOP", "-DVL_USER_FATAL"]
    dpi = os.path.join(obj, "Vfx__Dpi.h")
    if os.path.exists(dpi):
        with open(dpi) as f:
            if "sumac_probe_" in f.read():
                cflags.append("-DSUMAC_PROBES")
    shutil.rmtree(obj)
    lint = run([verilator, "--cc", "--exe", "--Mdir", obj] + common + sources
               + ["sumac_shim.cpp", "-CFLAGS", " ".join(cflags), "-LDFLAGS", "-shared", "-o", "model"])
    shutil.copy(os.path.join(HERE, "verilator", "shim.cpp"), os.path.join(obj, "sumac_shim.cpp"))
    # Its rules refuse a folder with a blank by looking at CURDIR, which nothing
    # else uses.
    run([os.environ.get("MAKE", "make"), "-f", "Vfx.mk", "-j", str(options.jobs), "CURDIR=."], cwd=obj)
    os.replace(os.path.join(obj, "model"), options.output)
    for line in lint.stderr.splitlines():
        if line.startswith(("%Warning", "%Error")):
            print(line, file=sys.stderr)


# ------------------------------------------------------------------- Icarus


def icarus_ports(listing, top):
    """Ports of the top module, read from the compiled design."""
    scopes = re.split(r"^(?=S_\S+ \.scope )", listing, flags=re.M)
    scope = next((s for s in scopes if re.match(r'S_\S+ \.scope module, "%s" "%s"' % (top, top), s)), None)
    if scope is None:
        raise Refused("there is no module '%s'" % top)
    signals = {}
    for kind, name, msb, lsb in re.findall(
            r'^v\S+ \.(?:net|var)(/\S+)? \*?"([^"]+)", (-?\d+) (-?\d+)', scope, re.M):
        signals[name] = ("real" in kind, int(msb), int(lsb))
    arrays = set(re.findall(r'^v\S+ \.array\S* "([^"]+)"', scope, re.M))
    ports = []
    for _, direction, width, name in re.findall(r'\.port_info (\d+) /(\w+) (\d+) "([^"]*)";', scope):
        plain_name(name)
        if direction not in ("INPUT", "OUTPUT"):
            raise Refused("port '%s' is %s; only inputs and outputs are supported" % (name, direction.lower()))
        if name in arrays:
            raise Refused("port '%s' is an unpacked array; pack it or split it" % name)
        if name not in signals:
            raise Refused("port '%s': its declaration was not found in the compiled design" % name)
        real, msb, lsb = signals[name]
        width = 1 if real else int(width)
        if not real:
            plain_range(name, msb, lsb)
            if msb + 1 != width:
                raise Refused("port '%s' has a shape that is not supported" % name)
        ports.append({"name": name, "dir": IN if direction == "INPUT" else OUT, "kind": REAL if real else LOGIC,
                      "width": width, "phase": 0})
    return ports


def wrapper(options, ports):
    """A module with a variable per input and a net per output around the model,
    so that what the simulator puts is never overridden by another driver."""
    lines = ["`timescale 1ns/1fs", "module sumac_wrap;"]
    for p in ports:
        size = "" if p["width"] == 1 else "[%d:0] " % (p["width"] - 1)
        if p["kind"] == REAL:
            kind = "real" if p["dir"] == IN else "wire real"
        else:
            kind = "reg" if p["dir"] == IN else "wire"
        lines.append("    %s %s%s;" % (kind, size, p["name"]))
    params = ", ".join(".%s(%s)" % tuple(p.split("=", 1)) for p in options.param)
    links = ", ".join(".%s(%s)" % (p["name"], p["name"]) for p in ports)
    lines.append("    %s %ssumac_dut(%s);" % (options.top, "#(%s) " % params if params else "", links))
    lines.append("endmodule")
    return "\n".join(lines) + "\n"


def icarus(options, build):
    iverilog = os.environ.get("IVERILOG", "iverilog")
    vvp = found("VVP", "vvp")
    if options.allow_z:
        raise Refused("--allow-z is for Verilator")
    prelude = os.path.join(build, "sumac_timescale.v")
    with open(prelude, "w") as f:
        f.write("`timescale 1ns/1fs\n")
    common = [iverilog, "-g2012"]
    common += ["-D" + d for d in options.define] + ["-I" + os.path.abspath(i) for i in options.include]
    common += options.pass_on
    sources = [prelude] + [os.path.abspath(s) for s in options.sources]
    probe = os.path.join(build, "ports.vvp")
    params = ["-P%s.%s" % (options.top, p) for p in options.param]
    run(common + params + ["-s", options.top, "-o", probe] + sources)
    with open(probe) as f:
        ports = icarus_ports(f.read(), options.top)
    phases(options, ports)
    wrap = os.path.join(build, "sumac_wrap.v")
    with open(wrap, "w") as f:
        f.write(wrapper(options, ports))
    design = os.path.join(build, "dut.vvp")
    done = run(common + ["-s", "sumac_wrap", "-o", design] + sources + [wrap])
    sys.stderr.write(done.stderr)
    table = os.path.join(build, "ports.txt")
    with open(table, "w") as f:
        for p in ports:
            f.write("%d %d %d %d %s\n" % (p["dir"], p["kind"], p["width"], p["phase"], p["name"]))

    source = os.path.join(HERE, "icarus")
    # The module's calls into the simulator are resolved when vvp loads it.
    loose = ["-bundle", "-undefined", "dynamic_lookup"] if sys.platform == "darwin" else ["-shared"]
    run([cc()] + loose + ["-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-I" + INCLUDE,
                          "-o", os.path.join(build, "sumac_vpi.vpi"), os.path.join(source, "sumac_vpi.c")])
    defines = {"SUMAC_VVP": vvp, "SUMAC_DIR": build}
    run([cc()] + shared_flags() + ["-D%s=%s" % (k, c_string(v)) for k, v in defines.items()]
        + ["-o", options.output, os.path.join(source, "engine.c")])


# ------------------------------------------------------------------- Python


def python_library():
    var = sysconfig.get_config_var
    return os.path.join(var("PYTHONFRAMEWORKPREFIX") or var("LIBDIR"), var("LDLIBRARY"))


def python(options, build):
    if len(options.sources) != 1 or not options.cls:
        raise Refused("a Python library takes one file and --class NAME")
    if options.param or options.phase or options.define or options.include or options.allow_z:
        raise Refused("-D, -I, -G, --phase and --allow-z are for HDL sources; set these in the model")
    model = os.path.abspath(options.sources[0])
    with open(model) as f:
        compile(f.read(), model, "exec")
    library = python_library()
    defines = {"SUMAC_PY_DIR": os.path.join(HERE, "python"), "SUMAC_PY_MODEL": model,
               "SUMAC_PY_CLASS": options.cls, "SUMAC_PY_LIBRARY": library}
    run([cc()] + shared_flags() + ["-D%s=%s" % (k, c_string(v)) for k, v in defines.items()]
        + ["-I" + sysconfig.get_path("include"), "-o", options.output,
           os.path.join(HERE, "python", "embed.c"), library, "-Wl,-rpath," + os.path.dirname(library)]
        + (["-ldl"] if sys.platform != "darwin" else []))


LANGUAGES = {"verilator": verilator, "icarus": icarus, "python": python}


def check(languages):
    status = 0
    for language in languages:
        if language not in LANGUAGES:
            print("build.py: check takes %s, not '%s'" % (", ".join(LANGUAGES), language), file=sys.stderr)
            return 2
        try:
            why = lacking(language)
        except Unusable as problem:
            why, status = str(problem), 3
        if why:
            print("%s: %s" % (language, why))
            status = max(status, 1)
    return status


def main(arguments=None):
    arguments = sys.argv[1:] if arguments is None else arguments
    if arguments[:1] == ["check"]:
        return check(arguments[1:] or list(LANGUAGES))
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("language", choices=list(LANGUAGES))
    parser.add_argument("sources", nargs="+")
    parser.add_argument("-o", "--output", required=True)
    parser.add_argument("--top", help="top module (HDL)")
    parser.add_argument("--class", dest="cls", help="model class (Python)")
    parser.add_argument("-D", dest="define", action="append", default=[])
    parser.add_argument("-I", dest="include", action="append", default=[])
    parser.add_argument("-G", dest="param", action="append", default=[], metavar="NAME=VALUE",
                        help="parameter of the top module")
    parser.add_argument("--phase", action="append", default=[], metavar="INPUT=N",
                        help="order of inputs that change together: lowest first (default 0)")
    parser.add_argument("--allow-z", action="store_true", help="Verilator: the Z in the sources stays inside")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--pass", dest="pass_on", action="append", default=[], metavar="FLAG",
                        help="extra flag for the HDL compiler, as --pass=-Wno-WIDTH")
    options = parser.parse_args(arguments)
    if options.language != "python" and not options.top:
        parser.error("--top is required")
    options.output = os.path.abspath(options.output)
    build = options.output + ".build"
    shutil.rmtree(build, ignore_errors=True)
    os.makedirs(build)
    try:
        why = lacking(options.language)
        if why:
            raise Refused(why)
        LANGUAGES[options.language](options, build)
    except (Refused, OSError, SyntaxError) as problem:
        print("build.py: %s" % problem, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
