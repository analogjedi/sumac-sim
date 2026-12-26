# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Derive the values-only BSIM4 code (values_*.rs) from the code with derivatives.

Every dual number loses its derivatives; the value expressions stay letter for
letter the same, so results are bit-identical (check_batch verifies that).

Usage: python3 make_values.py src
"""
import re, sys
from pathlib import Path
src = Path(sys.argv[1])
def cut_d(s):
    """`d: <expr>` inside a Dual/Gdb literal is replaced by an empty array."""
    out, i = "", 0
    for m in re.finditer(r"\bd: (?=\[|std::array)", s):
        if m.start() < i: continue
        out += s[i:m.start()] + "d: std::array::from_fn(|_| L::splat(0.0)) "
        k, depth = m.end(), 0
        while True:
            ch = s[k]
            if ch in "([{": depth += 1
            if ch in ")]}":
                if depth == 0: break
                depth -= 1
            if ch == "," and depth == 0: break
            k += 1
        i = k
    return out + s[i:]
head = ("// Generated from {} by make_values.py: the same without derivatives.\n"
        "// Like that file, part of the translation of Berkeley BSIM4 code: see LICENSE-BSIM4.\n"
        "#![allow(dead_code, unused, clippy::all)]\n")
def common(s):
    s = re.sub(r"Dual(::)?<(L|Self), [123]>", r"Dual\1<\2, 0>", s)
    s = re.sub(r"^//!.*\n", "", s, flags=re.M)
    return cut_d(s)
e = common((src / "equations.rs").read_text())
a, b = e.index("/// A lane that combines"), e.index("/// A function of `Vgs`, `Vds`")
e = e[:a] + "pub(crate) use crate::equations::Real;\n\n" + e[b:]
e = e.replace("impl<L: Lane> Widen<L> for Dual<L, 0>", "impl<L: Lane> Widen<L> for Dual<L, 0>", 1)
i = e.index("/// Function of `Vds` and `Vbs`.\nimpl"); j = e.index("/// `f(x)`, given `f`"); e = e[:i] + e[j:]
e = e.replace("x.chain(f.v, f.d[0])", "x.chain(f.v, f.v)")
(src / "values_equations.rs").write_text(head.format("equations.rs") + e)
t = common((src / "stamp.rs").read_text())
t = t.replace("crate::batch::{Nodes, Shape, State, MAX_LOCAL}", "crate::batch::{Nodes, Shape, MAX_LOCAL};\nuse crate::values_batch::State").replace("crate::equations::", "crate::values_equations::")
i = t.index("/// The matrix entries that a transistor"); j = t.index("/// Currents or charges flowing into"); t = t[:i] + "pub(crate) use crate::stamp::{Pattern, Place};\n\n" + t[j:]
i = t.index("    by: [[L; 4]; 4],"); t = t.replace("    by: [[L; 4]; 4],\n", "", 1)
i = t.index("        // Only differences between voltages count."); j = t.index("        Pins {", i); t = t[:i] + t[j:]
i = t.index("            by: std::array::from_fn(|r| {"); j = t.index("            }),\n", i) + len("            }),\n"); t = t[:i] + t[j:]
t = t.replace("        let [g] = x.d;\n", "")
t = re.sub(r"        self\.by\[[pn]\]\[[pn]\] [+-]= g;\n", "", t)
t = re.sub(r"        self\.add_slope\([pn], [pn], -?g\);\n", "", t)
i = t.index("        let (among_pins"); j = t.index("        for (node, x) in nodes.pins()", i); t = t[:i] + t[j:]
i = t.index("    #[inline(always)]\n    fn add_slope"); j = t.index("    /// Add an element between two nodes", i); t = t[:i] + t[j:]
i = t.index("    /// The device was evaluated at other"); j = t.index("    /// Write the sums", i); t = t[:i] + t[j:]
i = t.index("            let (by_gate, by_body)"); j = t.index("            sums.add_between(outer, end", i); t = t[:i] + t[j:]
i = t.index("            for (row, sign) in [(outer"); j = t.index("        }\n    }\n    if shape.gate_network", i); t = t[:i] + t[j:]
i = t.index("        let slopes = Pins::new"); j = t.index("    }\n}\n", i); t = t[:i] + t[j:]
t = t.replace("    /// Derivatives in the order of the pattern.\n    by: &'a mut [f64],\n", "    by: std::marker::PhantomData<&'a ()>,\n")
t = t.replace("pub fn new(place: Place<'a, L>, by: &'a mut [f64])", "pub fn new(place: Place<'a, L>)").replace("MAX_LOCAL], by, pattern", "MAX_LOCAL], by: std::marker::PhantomData, pattern")
(src / "values_stamp.rs").write_text(head.format("stamp.rs") + t)
b = common((src / "batch.rs").read_text())
i = b.index("/// Everything a transistor does at one bias"); j = b.index("impl<L: Real> Batch<L> {\n    /// Currents and charges alone")
b = b[i:j]
b = re.sub(r"    let \[by_field, by_body\] = \w+\.d;\n", "", b)
b = re.sub(r"    let by_gate = .*\n", "", b)
use = """use crate::batch::{Nodes, Shape, MAX_LOCAL};
use crate::setup::{Channel, Edges};
use crate::values_equations::{
    self as equations, breakdown_current, charges, external_conductance, gate_induced_leakage, junction_charge,
    junction_current, overlap_charge, poly_depletion, Bias, Charges, Core, Gdb, Real,
};
use sumac_num::{Dual, Lane, MaskOps};

"""
(src / "values_batch.rs").write_text(head.format("batch.rs") + use + b)
