/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Checks every device batch must pass. Call [`check_batch`] from the tests of
//! any new model, at many bias points, and [`check_bend`] if it declares how fast it
//! bends.

use crate::system::Unknown;
use crate::batch::{DeviceBatch, EvalCx, EvalFlags, EvalOut, Limiting, Topology};
use std::ops::Range;

/// Results of evaluating a whole batch.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluated {
    pub f: Vec<f64>,
    pub q: Vec<f64>,
    pub j: Vec<f64>,
    pub jc: Vec<f64>,
    pub limit: Vec<f64>,
    pub memory: Vec<f64>,
    pub flags: EvalFlags,
}

/// Evaluate every instance, `step` blocks per call, with no memory of the past.
pub fn eval_all(b: &dyn DeviceBatch, cx: &EvalCx<'_>, limit: &[f64], step: usize) -> Evaluated {
    let t = b.topology();
    eval_with_memory(b, cx, limit, &vec![0.0; t.memory_layout().len(t.n_blocks())], step)
}

/// Evaluate every instance in the state that `memory` names.
fn eval_held(b: &dyn DeviceBatch, cx: &EvalCx<'_>, limit: &[f64], memory: &[f64]) -> Evaluated {
    evaluate(b, limit, memory, usize::MAX, |blocks, out| b.eval_held(cx, blocks, out))
}

/// Evaluate every instance, `step` blocks per call.
pub fn eval_with_memory(b: &dyn DeviceBatch, cx: &EvalCx<'_>, limit: &[f64], memory: &[f64], step: usize) -> Evaluated {
    evaluate(b, limit, memory, step, |blocks, out| b.eval(cx, blocks, out))
}

fn evaluate(
    b: &dyn DeviceBatch,
    limit: &[f64],
    memory: &[f64],
    step: usize,
    eval: impl Fn(Range<usize>, EvalOut<'_>) -> EvalFlags,
) -> Evaluated {
    let t = b.topology();
    let (n, rl, jl, ll) = (t.n_blocks(), t.residual_layout(), t.jacobian_layout(), t.limit_layout());
    let ml = t.memory_layout();
    let mut r = Evaluated {
        f: vec![f64::NAN; rl.len(n)],
        q: vec![f64::NAN; rl.len(n)],
        j: vec![f64::NAN; jl.len(n)],
        jc: vec![f64::NAN; jl.len(n)],
        limit: limit.to_vec(),
        memory: vec![f64::NAN; ml.len(n)],
        flags: EvalFlags::default(),
    };
    let mut lo = 0;
    while lo < n {
        let hi = lo.saturating_add(step).min(n);
        let out = EvalOut {
            f: &mut r.f[rl.len(lo)..rl.len(hi)],
            q: &mut r.q[rl.len(lo)..rl.len(hi)],
            j: &mut r.j[jl.len(lo)..jl.len(hi)],
            jc: &mut r.jc[jl.len(lo)..jl.len(hi)],
            limit: &mut r.limit[ll.len(lo)..ll.len(hi)],
            memory: &memory[ml.len(lo)..ml.len(hi)],
            new_memory: &mut r.memory[ml.len(lo)..ml.len(hi)],
        };
        r.flags = r.flags.merge(eval(lo..hi, out));
        lo = hi;
    }
    r
}

/// What to check and how strictly.
#[derive(Clone, Copy, Debug)]
pub struct Checks {
    /// Relative tolerance on derivatives.
    pub derivative_tol: f64,
    /// Finite-difference step for the unknowns.
    pub step: f64,
    /// Differences in `f` (amperes) below this are noise, not a wrong slope.
    pub f_floor: f64,
    /// The same for `q` (coulombs).
    pub q_floor: f64,
    /// Currents and charges into the device must sum to zero.
    pub conserves: bool,
}

impl Default for Checks {
    fn default() -> Self {
        Checks { derivative_tol: 1e-4, step: 1e-5, f_floor: 1e-13, q_floor: 1e-24, conserves: true }
    }
}

/// Verify a batch at the point `x`:
///
/// * every result is finite and every array is written completely;
/// * splitting the work differently changes nothing, not even the last bit;
/// * currents do not depend on whether charges are requested, nor values on
///   whether derivatives are;
/// * adopting a point and then limiting at the same point changes nothing;
/// * derivatives agree with finite differences of the values;
/// * no dependence on an unknown is missing from the declared pattern;
/// * current and charge are conserved.
///
/// Returns a description of the first violation. Where a model has a genuine
/// kink the caller should avoid sitting exactly on it.
pub fn check_batch(b: &dyn DeviceBatch, x: &[f64], gmin: f64, c: &Checks) -> Result<(), String> {
    check_batch_from(b, x, x, gmin, c)
}

/// The same for a batch that counts its charges along the way from the place `from`: see
/// [`DeviceBatch::counts_along`].
pub fn check_batch_from(b: &dyn DeviceBatch, x: &[f64], from: &[f64], gmin: f64, c: &Checks) -> Result<(), String> {
    let t = b.topology();
    validate_topology(t, x.len())?;
    let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
    let base = EvalCx { x, from, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
    let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
    let r = eval_all(b, &base, &state, usize::MAX);
    if r.limit != state {
        return Err("limiting state was modified although limiting is off".into());
    }
    if let Some(k) = r.memory.iter().position(|v| !v.is_finite()) {
        return Err(format!("new_memory[{k}] was not written"));
    }
    // Compare padding too, but by bits: a lane past the end may hold anything.
    let again = eval_all(b, &base, &state, 1);
    let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
    if !(same(&r.f, &again.f) && same(&r.q, &again.q) && same(&r.j, &again.j) && same(&r.jc, &again.jc))
        || r.flags != again.flags
    {
        return Err("results depend on how the work is split".into());
    }

    for i in 0..t.n_inst() {
        let who = |k: usize| format!("instance {i}, local unknown {k}");
        for k in 0..t.n_local {
            let (f, q) = (r.f[rl.at(i, k)], r.q[rl.at(i, k)]);
            if !f.is_finite() || !q.is_finite() {
                return Err(format!("{}: f = {f}, q = {q}", who(k)));
            }
        }
        for (e, &(row, col)) in t.jacobian.iter().enumerate() {
            let (g, cc) = (r.j[jl.at(i, e)], r.jc[jl.at(i, e)]);
            if !g.is_finite() || !cc.is_finite() {
                return Err(format!("instance {i}: d/dx({row},{col}) = {g}, {cc}"));
            }
        }
        if c.conserves {
            for (v, what, floor) in [(&r.f, "current", c.f_floor), (&r.q, "charge", c.q_floor)] {
                let all = (0..t.n_local).map(|k| v[rl.at(i, k)]);
                let (sum, size) = all.fold((0.0, 0.0f64), |(s, m), a| (s + a, m.max(a.abs())));
                if sum.abs() > 1e-12 * size + floor * 1e-3 {
                    return Err(format!("instance {i}: {what} not conserved, sum {sum:e} of terms up to {size:e}"));
                }
            }
        }
    }
    if b.counts_along() {
        let still = eval_all(b, &EvalCx { x: from, ..base }, &state, usize::MAX);
        if still.q.iter().any(|q| *q != 0.0) {
            return Err("a batch that counts along the way has a charge where it counts from".into());
        }
    }

    // Leaving out the charges must not change the currents.
    let dc = eval_all(b, &EvalCx { charges: false, ..base }, &state, 3);
    if !(same(&dc.f, &r.f) && same(&dc.j, &r.j)) {
        return Err("currents change when charges are not requested".into());
    }
    if dc.q.iter().chain(&dc.jc).any(|v| !v.is_nan()) {
        return Err("charges were written although not requested".into());
    }
    let values = eval_all(b, &EvalCx { derivatives: false, ..base }, &state, 3);
    if !(same(&values.f, &r.f) && same(&values.q, &r.q)) {
        return Err("values change when derivatives are not requested".into());
    }
    if values.j.iter().chain(&values.jc).any(|v| !v.is_nan()) {
        return Err("derivatives were written although not requested".into());
    }
    // Adopting a point must give the same values, and limiting afterwards must
    // find nothing to limit there.
    let adopted = eval_all(b, &EvalCx { limiting: Limiting::Adopt, ..base }, &state, 3);
    let after = eval_all(b, &EvalCx { limiting: Limiting::On, ..base }, &adopted.limit, 3);
    if !(same(&adopted.f, &r.f) && same(&adopted.q, &r.q)) || adopted.flags.limited {
        return Err("adopting a point changes the results there".into());
    }
    if after.flags.limited || !(same(&after.f, &r.f) && same(&after.q, &r.q)) {
        return Err("limiting interferes at the very point that was adopted".into());
    }

    // Finite differences, one local column at a time. Locals that share a
    // global unknown move together, so compare the sum of their entries.
    let mut xp = x.to_vec();
    for i in 0..t.n_inst() {
        let idx = &t.index[i * t.n_local..(i + 1) * t.n_local];
        for col in 0..t.n_local {
            let u = idx[col] as usize;
            if u == 0 || idx[..col].contains(&idx[col]) {
                continue;
            }
            let h = c.step * x[u].abs().max(1.0);
            xp[u] = x[u] + h;
            let hi = eval_all(b, &EvalCx { x: &xp, ..base }, &state, usize::MAX);
            xp[u] = x[u] - h;
            let lo = eval_all(b, &EvalCx { x: &xp, ..base }, &state, usize::MAX);
            xp[u] = x[u];
            for row in 0..t.n_local {
                let at = rl.at(i, row);
                let parts = [
                    ("dF/dx", &r.j, &r.f, &hi.f, &lo.f, c.f_floor),
                    ("dQ/dx", &r.jc, &r.q, &hi.q, &lo.q, c.q_floor),
                ];
                for (what, jac, mid, hi, lo, floor) in parts {
                    let exact: f64 = (t.jacobian.iter().enumerate())
                        .filter(|(_, &(r, k))| r as usize == row && idx[k as usize] == idx[col])
                        .map(|(e, _)| jac[jl.at(i, e)])
                        .sum();
                    let central = (hi[at] - lo[at]) / (2.0 * h);
                    // The one-sided slopes bracket the truth near a kink and
                    // show how much curvature the central one hides.
                    let (up, down) = ((hi[at] - mid[at]) / h, (mid[at] - lo[at]) / h);
                    // Values carry rounding errors, which a small step magnifies.
                    let rounding = 4.0 * f64::EPSILON * hi[at].abs().max(lo[at].abs());
                    let slack = c.derivative_tol * (exact.abs() + central.abs())
                        + 0.1 * (up - down).abs()
                        + (floor + rounding) / h;
                    if (exact - central).abs() > slack {
                        return Err(format!(
                            "instance {i}: {what} at row {row}, column {col} is {exact:e}, finite difference {central:e} (slack {slack:e})"
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Verify what every instance declares with [`DeviceBatch::bend`] around the point `x`: an
/// eighth of the length away in several directions, or 1 V if it is infinite. The caller
/// should stay as far from any place where two formulas of the model meet with different
/// slopes. The heat of a device is left out: it is a product of voltages and currents, whose
/// slopes pass through zero, and it bends even where all currents are straight.
pub fn check_bend(b: &dyn DeviceBatch, x: &[f64], gmin: f64) -> Result<(), String> {
    let t = b.topology();
    let local = |i: usize| &t.index[i * t.n_local..][..t.n_local];
    let mut length = vec![1.0f64; x.len()];
    for i in 0..t.n_inst() {
        let bend = b.bend(i);
        if bend.is_nan() || bend < 0.0 {
            return Err(format!("instance {i}: a bend length of {bend} V"));
        }
        for (k, &u) in local(i).iter().enumerate() {
            length[u as usize] = length[u as usize].min(0.125 * b.bend_at(i, k));
        }
    }
    let (jl, state) = (t.jacobian_layout(), vec![0.0; t.limit_layout().len(t.n_blocks())]);
    let cx = EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
    // The row of an unknown with a length of its own is that of the heat.
    let bends = |i: usize, row: usize| b.bend_at(i, row) == b.bend(i);
    let here = eval_all(b, &cx, &state, usize::MAX);
    // Each unknown goes up in half of the trials and down in the others, any two of them
    // apart in some and together in others.
    for trial in 0..16 {
        let up = |u: u64| (u.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (63 - trial / 2)) & 1 == trial & 1;
        let mut xp = x.to_vec();
        for &u in t.index.iter().filter(|&&u| u != 0) {
            xp[u as usize] = x[u as usize] + if up(u as u64) { 1.0 } else { -1.0 } * length[u as usize];
        }
        let there = eval_held(b, &EvalCx { x: &xp, ..cx }, &state, &here.memory);
        for i in (0..t.n_inst()).filter(|&i| b.bend(i) > 0.0) {
            // The larger of two numbers that differ by a factor of e^(2 s) loses this part of
            // itself.
            // Volts and kelvins alike, each against its own length.
            let part = |(k, &u): (usize, &Unknown)| length[u as usize] / b.bend_at(i, k);
            let moved = local(i).iter().enumerate().map(part).fold(0.0, f64::max);
            let most = -sumac_num::real::exp_m1(-2.0 * moved);
            // A charge that vanishes as an exponential is none long before it is 0: 1e-21 F take
            // an electron for 160 V.
            for (what, a, b, floor) in [("dF/dx", &here.j, &there.j, 0.0), ("dQ/dx", &here.jc, &there.jc, 1e-21)] {
                for row in (0..t.n_local as u8).filter(|&row| bends(i, row as usize)) {
                    let entries = || t.jacobian.iter().enumerate().filter(move |(_, entry)| entry.0 == row).map(|(e, _)| jl.at(i, e));
                    let largest = entries().map(|k| a[k].abs().max(b[k].abs())).fold(0.0, f64::max);
                    for k in entries() {
                        if (a[k] - b[k]).abs() > (most + 1e-9) * largest + floor {
                            return Err(format!(
                                "instance {i}: {what} in row {row} changes from {:e} to {:e}, by {:.3} of the largest there, within {moved:.3} of the bend length: more than that allows",
                                a[k], b[k], (a[k] - b[k]).abs() / largest
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Verify the limiting rule at `x` with the given state: the values returned
/// must be the tangent at the voltages actually used. Two requests that end up
/// limited to the same point must therefore lie on one straight line.
///
/// `x2` should be a second, equally distant request in the same direction.
pub fn check_limiting(b: &dyn DeviceBatch, state: &[f64], x: &[f64], x2: &[f64], gmin: f64) -> Result<(), String> {
    let t = b.topology();
    let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
    let at = |x: &[f64]| {
        let cx = EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::On, gmin };
        eval_all(b, &cx, state, 2)
    };
    let (r1, r2) = (at(x), at(x2));
    for i in 0..t.n_inst() {
        let ll = t.limit_layout();
        if (0..t.n_limit).any(|k| r1.limit[ll.at(i, k)] != r2.limit[ll.at(i, k)]) {
            continue; // limited to different points; nothing to compare
        }
        let idx = &t.index[i * t.n_local..(i + 1) * t.n_local];
        for row in 0..t.n_local {
            for (what, v1, v2, jac) in [("f", &r1.f, &r2.f, &r1.j), ("q", &r1.q, &r2.q, &r1.jc)] {
                let mut want = 0.0;
                let mut size = 0.0;
                for (e, &(r, c)) in t.jacobian.iter().enumerate() {
                    if r as usize == row {
                        let u = idx[c as usize] as usize;
                        let term = jac[jl.at(i, e)] * (x2[u] - x[u]);
                        want += term;
                        size += term.abs();
                    }
                }
                let (a, b) = (v1[rl.at(i, row)], v2[rl.at(i, row)]);
                if ((b - a) - want).abs() > 1e-9 * (size + a.abs() + b.abs()) + 1e-300 {
                    return Err(format!(
                        "instance {i}, row {row}: limited {what} is not the tangent (change {:e}, expected {want:e})",
                        b - a
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Structural rules on a [`Topology`].
pub fn validate_topology(t: &Topology, n_unknowns: usize) -> Result<(), String> {
    if t.block == 0 || t.n_private > t.n_local || t.n_local > u8::MAX as usize {
        return Err("bad block width or unknown counts".into());
    }
    if t.index.len() != t.n_inst() * t.n_local {
        return Err(format!("index has {} entries, expected {}", t.index.len(), t.n_inst() * t.n_local));
    }
    if let Some(&u) = t.index.iter().find(|&&u| u as usize >= n_unknowns) {
        return Err(format!("unknown {u} does not exist"));
    }
    let mut seen = std::collections::HashSet::new();
    for &(r, c) in &t.jacobian {
        if r as usize >= t.n_local || c as usize >= t.n_local {
            return Err(format!("Jacobian entry ({r}, {c}) is out of range"));
        }
        if !seen.insert((r, c)) {
            return Err(format!("Jacobian entry ({r}, {c}) is listed twice"));
        }
    }
    let mut owner = std::collections::HashMap::new();
    for i in 0..t.n_inst() {
        for k in t.n_local - t.n_private..t.n_local {
            let u = t.index[i * t.n_local + k];
            if u != 0 && owner.insert(u, (i, k)).is_some() {
                return Err(format!("private unknown {u} is used twice"));
            }
        }
    }
    Ok(())
}
