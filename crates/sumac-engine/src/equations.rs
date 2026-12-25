/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Turns the contributions of all devices into one residual and one matrix.
//!
//! Devices write into fixed places of large output arrays. Every matrix entry
//! and every equation then has a list of the places it must add up, always in
//! the same order. Sums are therefore bit-identical however the evaluation is
//! divided between threads, and each sum has a single writer.

use sumac_circuit::{DeviceId, Options};
use crate::pool::{Counter, Pool};
use crate::solver::describe;
use crate::Error;
use sumac_device::{EvalCx, EvalFlags, EvalOut, Jumps, Limiting, System, Topology, Unknown, UnknownKind, Unnoticed};
use sumac_sparse::Pattern;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Work is handed to threads in pieces of about this many nanoseconds: long
/// enough to make handing out cheap, short enough to share evenly.
const PIECE_NS: f64 = 8_000.0;
/// Rough time to add one number to a sum.
const ADD_NS: f64 = 1.0;

/// For each destination, the positions of the numbers to add.
pub(crate) struct Gather {
    start: Vec<u32>,
    from: Vec<u32>,
}

impl Gather {
    /// `pairs` are (destination, source) in the order they must be summed.
    pub fn new(n: usize, pairs: &[(u32, u32)]) -> Gather {
        let mut start = vec![0u32; n + 1];
        for &(to, _) in pairs {
            start[to as usize + 1] += 1;
        }
        for k in 0..n {
            start[k + 1] += start[k];
        }
        let mut next = start.clone();
        let mut from = vec![0; pairs.len()];
        for &(to, src) in pairs {
            from[next[to as usize] as usize] = src;
            next[to as usize] += 1;
        }
        Gather { start, from }
    }
    #[inline(always)]
    pub fn of(&self, k: usize) -> &[u32] {
        &self.from[self.start[k] as usize..self.start[k + 1] as usize]
    }
}

/// Where one batch's numbers sit in the shared arrays.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub residual: usize,
    pub jacobian: usize,
    limit: usize,
    memory: usize,
}

/// The circuit's equations. Unknown 0 is ground everywhere; row and column `k`
/// of the matrix belong to unknown `k + 1`.
pub(crate) struct Equations {
    pub sys: System,
    /// For messages.
    pub device_names: Vec<String>,
    pub pattern: Pattern,
    /// Matrix position of each unknown's diagonal, for voltages.
    diagonal: Vec<Option<u32>>,
    /// Constant part of the matrix, from linear elements.
    pub g0: Vec<f64>,
    pub c0: Vec<f64>,
    /// The same elements row by row, for the residual.
    linear_start: Vec<u32>,
    linear: Vec<(Unknown, f64, f64)>,
    /// The conductances again, but element by element: what each one adds to an
    /// equation is a current that flows at a terminal.
    terminal_start: Vec<u32>,
    /// Matrix entries of each equation, and the unknown each belongs to.
    matrix_rows: Gather,
    column: Vec<Unknown>,
    /// Voltage sources that hold a node and can take up whatever current is
    /// left over there, and which nodes these are: see [`Equations::absorb`].
    absorbers: Vec<Absorber>,
    absorbs: Vec<bool>,
    /// See [`DeviceBatch::ties`].
    ///
    /// [`DeviceBatch::ties`]: sumac_device::DeviceBatch::ties
    tie: Vec<Option<(Unknown, f64)>>,
    /// The same conductances by equation, with the unknowns at both ends.
    tied: Vec<(Unknown, Unknown, f64)>,
    tied_at: Gather,
    /// Leftovers and errors smaller than these do not matter to an equation and
    /// to an unknown.
    pub least_current: Vec<f64>,
    pub least: Vec<f64>,
    terminals: Vec<Terminal>,
    matrix: Gather,
    rows: Gather,
    pub places: Vec<Place>,
    sizes: Place,
    /// The work, cut into pieces: blocks of a batch, equations, matrix entries.
    pub device_pieces: Vec<(usize, Range<usize>)>,
    row_pieces: Vec<Range<usize>>,
    entry_pieces: Vec<Range<usize>>,
}

/// A voltage source whose current appears in the balance of nodes only: where it
/// holds one of them, that current is what the rest of the circuit draws there.
struct Absorber {
    node: Unknown,
    current: Unknown,
    /// Factor of the current in the node's balance, and in those of the nodes
    /// at the other end.
    factor: f64,
    others: Vec<(Unknown, f64)>,
}

/// Part of the current that a linear element draws from a node.
struct Terminal {
    unknown: Unknown,
    g: f64,
    /// Whether this is the element's last part in this equation.
    last: bool,
}

/// Device outputs and the sums made from them.
pub(crate) struct Values {
    f: Vec<f64>,
    q: Vec<f64>,
    pub slopes: Slopes,
    /// Work space: change of each device's charges.
    moved: Vec<f64>,
    pub limit: Vec<f64>,
    /// What devices remember from the last accepted solution, and what they
    /// will remember if the present one is accepted.
    pub memory: Vec<f64>,
    pub new_memory: Vec<f64>,
    /// Current leaving each node, or the value of each branch equation.
    pub current: Vec<f64>,
    pub charge: Vec<f64>,
}

/// Derivatives of currents and charges.
#[derive(Clone)]
pub(crate) struct Slopes {
    /// Of each device.
    pub j: Vec<f64>,
    pub jc: Vec<f64>,
    /// Their sums, on the matrix pattern.
    pub g: Vec<f64>,
    pub c: Vec<f64>,
}

/// Movement of a node that does not matter, in units of the tolerance. A step may
/// be wrong by `trtol` such units.
const UNNOTICED: f64 = 0.1;
/// A sum of a few dozen numbers is rounded by a quarter of this part of the sum of their
/// magnitudes, and a transistor model finds each of them from larger ones that cancel: at a
/// gate of 700 wide SKY130 transistors that made twice as much. 8, 16 and 32 give the same.
const ROUNDING: f64 = 16.0 * f64::EPSILON;

/// Call a function for the number of instances in a block.
macro_rules! with_lanes {
    ($w:expr, $f:ident($($arg:expr),*)) => {
        match $w {
            1 => $f::<1>($($arg),*),
            2 => $f::<2>($($arg),*),
            4 => $f::<4>($($arg),*),
            8 => $f::<8>($($arg),*),
            16 => $f::<16>($($arg),*),
            w => unimplemented!("blocks of {w} instances"),
        }
    };
}
pub(crate) use with_lanes;

/// How to evaluate.
#[derive(Clone, Copy)]
pub(crate) struct Mode {
    pub time: f64,
    pub charges: bool,
    /// Without new derivatives the old ones stay in place.
    pub derivatives: bool,
    /// Whether the sums of all conductances are wanted along with them.
    pub sums: bool,
    pub limiting: Limiting,
    pub hold: Hold,
    pub gmin: f64,
}

/// Which devices stay in the state that they remember, whatever the voltages say:
/// see [`Jumps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    None,
    /// Those whose every change of state is a jump.
    Switches,
    All,
}

/// What a time step adds to the balance of the currents.
#[derive(Clone, Copy)]
pub(crate) struct Step<'a> {
    /// Factor of the charges, and the known part of their rates.
    pub alpha: f64,
    pub known: &'a [f64],
    /// Part of the largest current at a node that may be left over.
    pub leftover: f64,
}

impl Equations {
    pub fn new(sys: System, device_names: Vec<String>, opt: &Options) -> Equations {
        let n = sys.len();
        let mut at = Place { residual: 0, jacobian: 0, limit: 0, memory: 0 };
        let mut places = Vec::new();
        for b in &sys.batches {
            let t = b.topology();
            places.push(at);
            at.residual += t.residual_layout().len(t.n_blocks());
            at.jacobian += t.jacobian_layout().len(t.n_blocks());
            at.limit += t.limit_layout().len(t.n_blocks());
            at.memory += t.memory_layout().len(t.n_blocks());
        }

        // Every position that can ever be nonzero: diagonals of the voltage
        // unknowns (for shunt conductances), linear elements, devices.
        let mut entries = Vec::new();
        let voltages = (1..n as Unknown).filter(|&u| sys.kind(u) == UnknownKind::Voltage);
        entries.extend(voltages.clone().map(|u| (u - 1, u - 1)));
        let n_diagonal = entries.len();
        entries.extend(sys.stamps.iter().map(|s| (s.row - 1, s.col - 1)));
        let mut sources = Vec::new();
        let mut row_pairs = Vec::new();
        for (b, place) in sys.batches.iter().zip(&places) {
            let t = b.topology();
            let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                for (e, &(r, c)) in t.jacobian.iter().enumerate() {
                    let (r, c) = (local[r as usize], local[c as usize]);
                    if r != 0 && c != 0 {
                        entries.push((r - 1, c - 1));
                        sources.push((place.jacobian + jl.at(i, e)) as u32);
                    }
                }
                for (k, &u) in local.iter().enumerate().filter(|(_, &u)| u != 0) {
                    row_pairs.push((u, (place.residual + rl.at(i, k)) as u32));
                }
            }
        }
        let (pattern, slot) = Pattern::from_entries(n - 1, &entries);

        let mut diagonal = vec![None; n];
        for (u, &k) in voltages.zip(&slot) {
            diagonal[u as usize] = Some(k);
        }
        let (mut g0, mut c0) = (vec![0.0; pattern.nnz()], vec![0.0; pattern.nnz()]);
        for (s, &k) in sys.stamps.iter().zip(&slot[n_diagonal..]) {
            g0[k as usize] += s.g;
            c0[k as usize] += s.c;
        }
        let device_slots = &slot[n_diagonal + sys.stamps.len()..];
        let pairs: Vec<(u32, u32)> = device_slots.iter().copied().zip(sources).collect();
        let matrix = Gather::new(pattern.nnz(), &pairs);

        let mut by_row: Vec<Vec<(Unknown, f64, f64)>> = vec![Vec::new(); n];
        for c in 0..n - 1 {
            for k in pattern.col(c).filter(|&k| g0[k] != 0.0 || c0[k] != 0.0) {
                by_row[pattern.row_idx()[k] as usize + 1].push((c as Unknown + 1, g0[k], c0[k]));
            }
        }
        let mut linear_start = vec![0];
        let mut linear = Vec::new();
        for r in by_row {
            linear.extend(r);
            linear_start.push(linear.len() as u32);
        }
        let rows = Gather::new(n, &row_pairs);

        let absorbers = held_nodes(&sys);
        let mut absorbs = vec![false; n];
        absorbers.iter().for_each(|a| absorbs[a.node as usize] = true);
        let entries: Vec<(u32, u32)> = pattern.row_idx().iter().zip(0..).map(|(r, k)| (r + 1, k)).collect();
        let matrix_rows = Gather::new(n, &entries);
        let column = (0..n - 1).flat_map(|c| pattern.col(c).map(move |_| c as Unknown + 1)).collect();
        let (mut tie, mut tied) = (vec![None; n], Vec::new());
        for b in &sys.batches {
            b.ties(&mut |inner, outer, g| {
                if g > 0.0 {
                    tie[inner as usize] = Some((outer, g));
                    tied.push((inner, outer, g));
                }
            });
        }
        let ends = tied.iter().zip(0..).flat_map(|(&(p, q, _), k)| [(p, k), (q, k)]);
        let tied_at = Gather::new(n, &ends.collect::<Vec<_>>());
        let floors = |node: f64, branch: f64| -> Vec<f64> {
            let floor = |u| if sys.kind(u) == UnknownKind::Voltage { node } else { branch };
            (0..n as Unknown).map(floor).collect()
        };
        let (least_current, least) = (floors(opt.abstol, opt.vntol), floors(opt.vntol, opt.abstol));
        let mut by_row: Vec<Vec<(u32, Terminal)>> = (0..n).map(|_| Vec::new()).collect();
        for s in sys.stamps.iter().filter(|s| s.g != 0.0) {
            by_row[s.row as usize].push((s.element, Terminal { unknown: s.col, g: s.g, last: false }));
        }
        let mut terminal_start = vec![0];
        let mut terminals: Vec<Terminal> = Vec::new();
        for mut r in by_row {
            r.sort_by_key(|t| t.0);
            let elements: Vec<u32> = r.iter().map(|t| t.0).collect();
            for (k, (e, t)) in r.into_iter().enumerate() {
                terminals.push(Terminal { last: elements.get(k + 1) != Some(&e), ..t });
            }
            terminal_start.push(terminals.len() as u32);
        }

        let mut device_pieces = Vec::new();
        for (k, b) in sys.batches.iter().enumerate() {
            let t = b.topology();
            let block_ns = t.cost_ns * t.block as f64;
            device_pieces.extend(pieces(0..t.n_blocks(), |_| block_ns).into_iter().map(|r| (k, r)));
        }
        let terms = |r: usize| 2.0 * (linear_start[r + 1] - linear_start[r]) as f64 + 2.0 * rows.of(r).len() as f64;
        let row_pieces = pieces(1..n, |r| ADD_NS * (1.0 + terms(r)));
        let entry_pieces = pieces(0..pattern.nnz(), |k| ADD_NS * (1.0 + 2.0 * matrix.of(k).len() as f64));
        Equations {
            sys,
            device_names,
            pattern,
            diagonal,
            g0,
            c0,
            linear_start,
            linear,
            terminal_start,
            absorbers,
            absorbs,
            matrix_rows,
            column,
            tie,
            tied,
            tied_at,
            least_current,
            least,
            terminals,
            matrix,
            rows,
            places,
            sizes: at,
            device_pieces,
            row_pieces,
            entry_pieces,
        }
    }

    /// Threads worth using: more would spend their time waiting.
    pub fn useful_threads(&self) -> usize {
        let cost = |t: &Topology| t.cost_ns * (t.block * t.n_blocks()) as f64;
        let devices: f64 = self.sys.batches.iter().map(|b| cost(b.topology())).sum();
        let sums = self.linear.len() + self.sizes.residual + self.sizes.jacobian + self.pattern.nnz();
        ((devices + 2.0 * ADD_NS * sums as f64) / (2.0 * PIECE_NS)).max(1.0) as usize
    }

    /// Number of unknowns, ground included.
    pub fn len(&self) -> usize {
        self.sys.len()
    }

    pub fn values(&self) -> Values {
        let (s, n, nnz) = (self.sizes, self.len(), self.pattern.nnz());
        Values {
            f: vec![0.0; s.residual],
            q: vec![0.0; s.residual],
            slopes: Slopes {
                j: vec![0.0; s.jacobian],
                jc: vec![0.0; s.jacobian],
                g: vec![0.0; nnz],
                c: vec![0.0; nnz],
            },
            moved: vec![0.0; s.residual],
            limit: vec![0.0; s.limit],
            memory: vec![0.0; s.memory],
            new_memory: vec![0.0; s.memory],
            current: vec![0.0; n],
            charge: vec![0.0; n],
        }
    }

    /// Evaluate everything at `x`. `drive` is what independent sources add to
    /// each equation.
    pub fn eval(&self, x: &[f64], drive: &[f64], mode: Mode, v: &mut Values, pool: &mut Pool) -> EvalFlags {
        assert!(x.len() == self.len() && drive.len() == self.len() && x[0] == 0.0);
        let out = Outputs::new(v);
        let limited = AtomicBool::new(false);
        let work = Counter::new(self.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, blocks) = &self.device_pieces[k];
                // SAFETY: pieces never overlap, and each is taken once.
                let flags = unsafe { self.eval_blocks(*batch, blocks.clone(), x, mode, &out) };
                if flags.limited {
                    limited.store(true, Relaxed);
                }
            }
        });
        let (rows, entries) = (Counter::new(self.row_pieces.len()), Counter::new(self.entry_pieces.len()));
        pool.run(&|| {
            // SAFETY: devices have finished, so their outputs are only read now;
            // pieces of the sums never overlap, and each is taken once.
            while let Some(k) = rows.take() {
                unsafe { self.sum_rows(self.row_pieces[k].clone(), x, drive, mode.charges, &out) };
            }
            while let (true, Some(k)) = (mode.derivatives && mode.sums, entries.take()) {
                unsafe { self.sum_entries(self.entry_pieces[k].clone(), mode, &out) };
            }
        });
        EvalFlags { limited: limited.into_inner() }
    }

    /// # Safety
    /// Nobody else may use the outputs of these blocks at the same time.
    unsafe fn eval_blocks(&self, batch: usize, blocks: Range<usize>, x: &[f64], mode: Mode, o: &Outputs) -> EvalFlags {
        let b = &self.sys.batches[batch];
        let (t, at) = (b.topology(), self.places[batch]);
        let part = |base: usize, l: sumac_device::Layout| base + l.len(blocks.start)..base + l.len(blocks.end);
        let r = part(at.residual, t.residual_layout());
        let j = part(at.jacobian, t.jacobian_layout());
        let l = part(at.limit, t.limit_layout());
        let m = part(at.memory, t.memory_layout());
        let cx = EvalCx { x, time: mode.time, charges: mode.charges, derivatives: mode.derivatives, limiting: mode.limiting, gmin: mode.gmin };
        let out = EvalOut {
            f: o.f.part_mut(r.clone()),
            q: o.q.part_mut(r),
            j: o.j.part_mut(j.clone()),
            jc: o.jc.part_mut(j),
            limit: o.limit.part_mut(l),
            memory: o.memory.part(m.clone()),
            new_memory: o.new_memory.part_mut(m),
        };
        let held = match b.jumps() {
            Jumps::Never => false,
            Jumps::Perhaps => mode.hold == Hold::All,
            Jumps::Always => mode.hold != Hold::None,
        };
        if held {
            b.eval_held(&cx, blocks, out)
        } else {
            b.eval(&cx, blocks, out)
        }
    }

    /// # Safety
    /// Device outputs must not change meanwhile, and nobody else may use these
    /// rows.
    unsafe fn sum_rows(&self, rows: Range<usize>, x: &[f64], drive: &[f64], charges: bool, o: &Outputs) {
        let (f, q) = (o.f.all(), o.q.all());
        let (current, charge) = (o.current.part_mut(rows.clone()), o.charge.part_mut(rows.clone()));
        for ((r, current), charge) in rows.zip(current).zip(charge) {
            let (mut i, mut c) = (drive[r], 0.0);
            for &(col, dg, dc) in &self.linear[self.linear_start[r] as usize..self.linear_start[r + 1] as usize] {
                i += dg * x[col as usize];
                c += dc * x[col as usize];
            }
            for &k in self.rows.of(r) {
                i += f[k as usize];
            }
            if charges {
                for &k in self.rows.of(r) {
                    c += q[k as usize];
                }
                *charge = c;
            }
            *current = i;
        }
    }

    /// # Safety
    /// As for `sum_rows`, for these matrix entries.
    unsafe fn sum_entries(&self, entries: Range<usize>, mode: Mode, o: &Outputs) {
        if mode.sums {
            self.gather(entries.clone(), &self.g0, o.j.all(), o.g.part_mut(entries.clone()));
        }
        if mode.sums && mode.charges {
            self.gather(entries.clone(), &self.c0, o.jc.all(), o.c.part_mut(entries));
        }
    }
    fn gather(&self, entries: Range<usize>, first: &[f64], from: &[f64], to: &mut [f64]) {
        for (k, to) in entries.zip(to) {
            *to = self.matrix.of(k).iter().fold(first[k], |s, &e| s + from[e as usize]);
        }
    }

    /// The largest current that a single element or device terminal, or
    /// independent source, carries into equation `r`: the scale against which a
    /// leftover current is judged. Not conductance times potential: 0.01 ohm at
    /// 48 V would count as 4800 A, and the difference of the two potentials
    /// alone would not do either, because a controlled source has its
    /// conductance to nodes where its current does not flow.
    pub fn largest_current(&self, r: usize, x: &[f64], drive: &[f64], v: &Values) -> f64 {
        let (mut largest, mut sum) = (drive[r].abs(), 0.0);
        for t in &self.terminals[self.terminal_start[r] as usize..self.terminal_start[r + 1] as usize] {
            sum += t.g * x[t.unknown as usize];
            if t.last {
                largest = largest.max(f64::abs(sum));
                sum = 0.0;
            }
        }
        self.rows.of(r).iter().fold(largest, |m, &k| m.max(v.f[k as usize].abs()))
    }

    /// Whether the devices, as evaluated in `v` at `x`, balance: the leftover
    /// current at every node, in `residual`, is at most `reltol` of the largest
    /// current there, or `step.leftover` of it in a time step, plus an absolute
    /// limit. In a time step a source that holds a node takes up what is left over there
    /// ([`Equations::absorb`]). What counts then is [`Equations::sources_settled`], not
    /// how well its current had been guessed. `ignore` excepts equations that are not
    /// meant to balance.
    ///
    /// None of this grows as the step shrinks. A charge, or a capacitance times a
    /// voltage, however small, is any current in a step that is short enough.
    ///
    /// Every tolerance here comes from this one evaluation and from constants of
    /// the circuit. The derivatives in `v` count only if `fresh` says that they
    /// were taken in it as well: near an exponential, those of another point are
    /// wrong by any factor.
    #[allow(clippy::too_many_arguments)]
    pub fn balances(
        &self,
        x: &[f64],
        drive: &[f64],
        v: &Values,
        residual: &[f64],
        step: Option<Step<'_>>,
        fresh: bool,
        reltol: f64,
        ignore: impl Fn(usize) -> bool,
    ) -> bool {
        // A sum of currents that is not a number is no balance, whatever it is
        // compared with and whoever would take it up.
        if residual[1..].iter().any(|left| !left.is_finite()) {
            return false;
        }
        let part = step.map_or(reltol, |s| s.leftover);
        let balanced = |r: usize, left: f64| {
            // Most leftovers are small even compared with the current into
            // capacitors.
            let rate = step.map_or(0.0, |s| (s.alpha * v.charge[r] + s.known[r]).abs());
            let small = |scale: f64| left <= part * scale + self.least_current[r];
            small(rate) || small(self.largest_current(r, x, drive, v).max(rate))
        };
        let suspects = (1..self.len()).filter(|&r| !(step.is_some() && self.absorbs[r]) && !balanced(r, residual[r].abs()) && !ignore(r));
        // What is left over, less what rounding may have done to it there.
        let less = |r: usize| (residual[r].abs() - self.rounding(r, x, drive, v, step, fresh)).max(0.0);
        let mut suspects: Vec<(usize, f64)> = suspects.map(|r| (r, less(r))).collect();
        if step.is_some() {
            let unnoticed = |r: usize| UNNOTICED * (reltol * x[r].abs() + self.least[r]);
            for (r, left) in &mut suspects {
                // A constant resistance hands it on to the node outside.
                if let Some((outer, _)) = self.tie[*r].filter(|t| *left <= unnoticed(*r) * t.1) {
                    *r = outer as usize;
                }
            }
            suspects.sort_by_key(|s| s.0);
            suspects.dedup_by(|b, a| {
                let same = a.0 == b.0;
                if same {
                    a.1 += b.1;
                }
                same
            });
        }
        suspects.into_iter().all(|(r, left)| r == 0 || balanced(r, left))
    }

    /// What rounding may do to the sum of the currents at a node. No iteration
    /// gets below: 1000 S of contact resistance at 16 V make 4e-12 A, more than
    /// `abstol`.
    fn rounding(&self, r: usize, x: &[f64], drive: &[f64], v: &Values, step: Option<Step<'_>>, fresh: bool) -> f64 {
        let (alpha, known) = step.map_or((0.0, 0.0), |s| (s.alpha, s.known[r].abs()));
        let linear = &self.linear[self.linear_start[r] as usize..self.linear_start[r + 1] as usize];
        let linear = linear.iter().map(|&(c, g, dc)| (g.abs() + alpha * dc.abs()) * x[c as usize].abs());
        let devices = self.rows.of(r).iter().map(|&k| v.f[k as usize].abs() + alpha * if alpha > 0.0 { v.q[k as usize].abs() } else { 0.0 });
        let inside = self.tied_at.of(r).iter().map(|&k| self.tied[k as usize]);
        let inside = inside.map(|(p, q, g)| g * (x[p as usize].abs() + x[q as usize].abs()));
        let terms = drive[r].abs() + known + linear.sum::<f64>() + devices.sum::<f64>() + inside.sum::<f64>();
        if !fresh {
            return ROUNDING * terms;
        }
        // The voltages themselves are rounded, too, and a device whose equations
        // we cannot see may take the difference of two large ones.
        let steep = self.matrix_rows.of(r).iter().map(|&k| {
            let sum = |from: &[f64]| self.matrix.of(k as usize).iter().map(|&e| from[e as usize]).sum::<f64>().abs();
            let slope = sum(&v.slopes.j) + if alpha > 0.0 { alpha * sum(&v.slopes.jc) } else { 0.0 };
            slope * x[self.column[k as usize] as usize].abs()
        });
        ROUNDING * (terms + steep.sum::<f64>())
    }

    /// Let the sources that hold nodes take up the leftovers there: their currents
    /// follow from the balance of these nodes, and nothing else depends on them.
    pub fn absorb(&self, x: &mut [f64], residual: &mut [f64]) {
        for a in &self.absorbers {
            let current = -residual[a.node as usize] / a.factor;
            x[a.current as usize] += current;
            residual[a.node as usize] = 0.0;
            for &(node, factor) in &a.others {
                residual[node as usize] += factor * current;
            }
        }
        residual[0] = 0.0;
    }

    /// No source holds a node.
    pub fn absorbs_nothing(&self) -> bool {
        self.absorbers.is_empty()
    }

    /// Whether the currents that sources take up at `x` are the same, to `step.leftover` of
    /// the largest current at the node, as those at the solution that the correction
    /// `dx` leads to. The voltages may be right while the charges behind them, over a
    /// short step, are not. `left` is a copy of the residual.
    pub fn sources_settled(&self, x: &[f64], dx: &[f64], drive: &[f64], v: &Values, left: &mut [f64], step: Step<'_>) -> bool {
        self.absorbers.iter().all(|a| {
            let node = a.node as usize;
            let current = -left[node] / a.factor;
            for &(other, factor) in &a.others {
                left[other as usize] += factor * current;
            }
            let off = (dx[a.current as usize] - current).abs() * a.factor.abs();
            let least = self.least_current[node];
            off <= least
                || off <= step.leftover * self.largest_current(node, x, drive, v) + least
                || off <= self.rounding(node, x, drive, v, Some(step), false)
        })
    }

    /// Add a conductance to ground at every node to matrix values `a`.
    pub fn add_shunt(&self, shunt: f64, a: &mut [f64]) {
        for k in self.diagonal.iter().flatten() {
            a[*k as usize] += shunt;
        }
    }
    /// Where the matrix entry of an equation and an unknown is kept, if there is
    /// one.
    pub fn position(&self, row: Unknown, col: Unknown) -> Option<usize> {
        self.pattern.col(col as usize - 1).find(|&k| self.pattern.row_idx()[k] == row - 1)
    }
    pub fn diagonal(&self, u: Unknown) -> Option<usize> {
        self.diagonal[u as usize].map(|k| k as usize)
    }

    /// Charges at `x + dx`, as far as the derivatives in `v` tell.
    pub fn charges_after(&self, v: &mut Values, dx: &[f64], out: &mut [f64], pool: &mut Pool) {
        let Values { slopes, charge, moved, .. } = v;
        let to = Shared::new(moved);
        let work = Counter::new(self.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, ref blocks) = self.device_pieces[k];
                let (t, at) = (self.sys.batches[batch].topology(), self.places[batch]);
                let part = |base: usize, l: sumac_device::Layout| base + l.len(blocks.start)..base + l.len(blocks.end);
                let jc = &slopes.jc[part(at.jacobian, t.jacobian_layout())];
                // SAFETY: pieces never overlap, and each is taken once.
                let to = unsafe { to.part_mut(part(at.residual, t.residual_layout())) };
                with_lanes!(t.block, move_charges(t, blocks.clone(), jc, dx, to));
            }
        });
        for (r, (out, charge)) in out.iter_mut().zip(charge.iter()).enumerate() {
            let linear = &self.linear[self.linear_start[r] as usize..self.linear_start[r + 1] as usize];
            let q = linear.iter().fold(*charge, |q, &(col, _, c)| q + c * dx[col as usize]);
            *out = self.rows.of(r).iter().fold(q, |q, &k| q + moved[k as usize]);
        }
    }

    /// The first device that returned something other than a number, and the
    /// unknown whose equation it spoiled. Charges are looked at if `charges`.
    fn culprit(&self, v: &Values, charges: bool) -> Option<(DeviceId, Unknown)> {
        for (b, at) in self.sys.batches.iter().zip(&self.places) {
            let t = b.topology();
            let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
            for (i, (&dev, local)) in t.devices.iter().zip(t.index.chunks_exact(t.n_local)).enumerate() {
                let bad = |values: &[f64], k: usize| !values[k].is_finite();
                let value = |k: &usize| {
                    let k = at.residual + rl.at(i, *k);
                    bad(&v.f, k) || charges && bad(&v.q, k)
                };
                let slope = |e: &usize| {
                    let k = at.jacobian + jl.at(i, *e);
                    bad(&v.slopes.j, k) || charges && bad(&v.slopes.jc, k)
                };
                let row = (0..t.n_local).find(value).or_else(|| {
                    (0..t.jacobian.len()).find(slope).map(|e| t.jacobian[e].0 as usize)
                });
                if let Some(row) = row {
                    return Some((dev, local[row]));
                }
            }
        }
        None
    }

    /// The error that says which device returned something other than a number
    /// when it was evaluated last, if one did.
    pub fn invalid(&self, v: &Values, charges: bool) -> Option<Error> {
        let (dev, unknown) = self.culprit(v, charges)?;
        let device = Some(self.device_names[dev as usize].clone());
        Some(Error::NotFinite { unknown: describe(&self.sys, unknown), device })
    }

    /// Devices that remember something, and where.
    pub fn memories(&self) -> impl Iterator<Item = (DeviceId, impl Iterator<Item = usize>)> + '_ {
        let batches = self.sys.batches.iter().zip(&self.places).filter(|(b, _)| b.topology().n_memory > 0);
        batches.flat_map(|(b, at)| {
            let t = b.topology();
            let (layout, start) = (t.memory_layout(), at.memory);
            t.devices.iter().enumerate().map(move |(i, &dev)| (dev, (0..layout.fields).map(move |f| start + layout.at(i, f))))
        })
    }

    /// Whether some device does something by itself as time goes on.
    pub fn acts_by_itself(&self) -> bool {
        self.sys.batches.iter().any(|b| b.acts_by_itself())
    }
    /// Longest step from `time`, at most `dt`, in which no device does something
    /// that the ends of the step do not show. See [`DeviceBatch::look_ahead`].
    ///
    /// [`DeviceBatch::look_ahead`]: sumac_device::DeviceBatch::look_ahead
    pub fn look_ahead(&self, x: &[f64], time: f64, dt: f64, part: f64, seen: &mut [Vec<[f64; 2]>]) -> f64 {
        let acting = self.sys.batches.iter().zip(seen).filter(|(b, _)| b.acts_by_itself());
        acting.fold(dt, |dt, (b, seen)| b.look_ahead(x, time, dt, part, seen))
    }

    /// Solve for the unknowns inside devices with everything outside held.
    /// Returns whether they came to rest.
    pub fn settle_inside(&self, x: &mut [f64], drive: &[f64], v: &mut Values, gmin: f64, pool: &mut Pool) -> bool {
        for k in 0..200 {
            let limiting = if k == 0 { Limiting::Start } else { Limiting::On };
            let mode = Mode { time: 0.0, charges: false, derivatives: true, sums: false, limiting, hold: Hold::None, gmin };
            let flags = self.eval(x, drive, mode, v, pool);
            let mut most = 0.0f64;
            for (b, at) in self.sys.batches.iter().zip(&self.places) {
                let t = b.topology();
                let (m, n) = (t.n_private, t.n_local);
                if m == 0 {
                    continue;
                }
                let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
                for i in 0..t.n_inst() {
                    let mut a = vec![vec![0.0; m + 1]; m];
                    for (r, row) in a.iter_mut().enumerate() {
                        row[m] = v.f[at.residual + rl.at(i, n - m + r)];
                    }
                    for (e, &(r, c)) in t.jacobian.iter().enumerate() {
                        let (r, c) = (r as usize, c as usize);
                        if r >= n - m && c >= n - m {
                            a[r + m - n][c + m - n] += v.slopes.j[at.jacobian + jl.at(i, e)];
                        }
                    }
                    for (p, dx) in solve_dense(&mut a).into_iter().enumerate() {
                        if dx.is_finite() {
                            x[t.index[i * n + n - m + p] as usize] -= dx;
                            most = most.max(dx.abs());
                        } else {
                            // Whoever evaluates the devices next reports it.
                            most = f64::INFINITY;
                        }
                    }
                }
            }
            if !flags.limited && most < 1e-9 {
                return true;
            }
        }
        false
    }

    /// Whether there are devices that jump at some changes of state only.
    pub fn may_jump(&self) -> bool {
        self.sys.batches.iter().any(|b| b.jumps() == Jumps::Perhaps)
    }
    /// The first moment in `from..to` at which some device has to jump: see
    /// [`DeviceBatch::first_jump`].
    ///
    /// [`DeviceBatch::first_jump`]: sumac_device::DeviceBatch::first_jump
    pub fn first_jump(
        &self,
        at: &dyn Fn(Unknown, f64) -> f64,
        from: f64,
        to: f64,
        memory: &[f64],
        size: Option<Unnoticed<'_>>,
    ) -> Option<f64> {
        let jumping = self.sys.batches.iter().zip(&self.places).filter(|(b, _)| b.jumps() != Jumps::Never);
        jumping.fold(None, |first, (b, place)| {
            let t = b.topology();
            let memory = &memory[place.memory..place.memory + t.memory_layout().len(t.n_blocks())];
            b.first_jump(at, from, first.unwrap_or(to), memory, size).or(first)
        })
    }

    /// Largest next time step that every device accepts.
    pub fn step_limit(&self, x: &[f64], x_before: &[f64], dt: f64, memory: &[f64]) -> f64 {
        let each = self.sys.batches.iter().zip(&self.places).map(|(b, at)| {
            let t = b.topology();
            let len = t.memory_layout().len(t.n_blocks());
            b.step_limit(x, x_before, dt, &memory[at.memory..at.memory + len])
        });
        each.fold(f64::INFINITY, f64::min)
    }
}

/// Unknown behind each local one, for the instances in one block. The last
/// block may be shorter than the others.
pub(crate) fn members(t: &Topology, block: usize) -> std::slice::ChunksExact<'_, u32> {
    let end = ((block + 1) * t.block).min(t.n_inst());
    t.index[block * t.block * t.n_local..end * t.n_local].chunks_exact(t.n_local)
}

/// `out = jc dx` for each instance.
fn move_charges<const W: usize>(t: &Topology, blocks: Range<usize>, jc: &[f64], dx: &[f64], out: &mut [f64]) {
    out.fill(0.0);
    if t.jacobian.is_empty() {
        // A behavioural source without inputs.
        return;
    }
    let mut local = vec![[0.0; W]; t.n_local];
    let (jc, out) = (jc.as_chunks::<W>().0, out.as_chunks_mut::<W>().0);
    let each = jc.chunks_exact(t.jacobian.len()).zip(out.chunks_exact_mut(t.n_local));
    for (b, (jc, out)) in blocks.zip(each) {
        for (lane, index) in members(t, b).enumerate() {
            for (local, &u) in local.iter_mut().zip(index) {
                local[lane] = dx[u as usize];
            }
        }
        for (c, &(row, col)) in jc.iter().zip(&t.jacobian) {
            let (out, dx) = (&mut out[row as usize], &local[col as usize]);
            for l in 0..W {
                out[l] += c[l] * dx[l];
            }
        }
    }
}

/// Gauss-Jordan elimination with the right-hand side in the last column.
/// Unknowns without a pivot are zero.
fn solve_dense(a: &mut [Vec<f64>]) -> Vec<f64> {
    let m = a.len();
    for p in 0..m {
        let best = (p..m).max_by(|&i, &j| a[i][p].abs().total_cmp(&a[j][p].abs())).unwrap();
        a.swap(p, best);
        let pivot = a[p].clone();
        for (_, row) in a.iter_mut().enumerate().filter(|(r, _)| *r != p && pivot[p] != 0.0) {
            let factor = row[p] / pivot[p];
            row[p..].iter_mut().zip(&pivot[p..]).for_each(|(x, u)| *x -= factor * u);
        }
    }
    a.iter().enumerate().map(|(p, row)| if row[p] != 0.0 { row[m] / row[p] } else { 0.0 }).collect()
}

/// The voltage sources that tie nodes to ground, directly or through each other,
/// and whose current is free to balance such a node, in the order in which they
/// must do it: away from ground first.
fn held_nodes(sys: &System) -> Vec<Absorber> {
    let mut held = vec![false; sys.len()];
    held[0] = true;
    // The equation of a source holds two voltages and nothing else.
    let mut equations: Vec<(usize, Vec<usize>, bool)> = (0..sys.len()).map(|u| (u, Vec::new(), true)).collect();
    let mut columns: Vec<Vec<(Unknown, f64)>> = vec![Vec::new(); sys.len()];
    for s in &sys.stamps {
        let (_, nodes, plain) = &mut equations[s.row as usize];
        *plain &= sys.kind(s.row) == UnknownKind::Current && sys.kind(s.col) == UnknownKind::Voltage && s.c == 0.0;
        nodes.push(s.col as usize);
        columns[s.col as usize].push((s.row, s.g));
    }
    for t in sys.batches.iter().map(|b| b.topology()) {
        t.index.iter().for_each(|&u| equations[u as usize].2 = false);
    }
    equations.retain(|(_, nodes, plain)| *plain && !nodes.is_empty());
    let mut absorbs = held.clone();
    let mut absorbers = Vec::new();
    loop {
        let before = held.iter().filter(|h| **h).count();
        for (current, nodes, _) in &equations {
            let open: Vec<usize> = nodes.iter().copied().filter(|&n| !held[n]).collect();
            let [n] = open[..] else { continue };
            held[n] = true;
            // Only if the current matters to nothing but this node and others that
            // are taken care of.
            let (own, others): (Vec<(Unknown, f64)>, Vec<_>) = columns[*current].iter().copied().partition(|c| c.0 as usize == n);
            let factor: f64 = own.iter().map(|c| c.1).sum();
            if factor != 0.0 && others.iter().all(|c| absorbs[c.0 as usize]) {
                absorbs[n] = true;
                absorbers.push(Absorber { node: n as Unknown, current: *current as Unknown, factor, others });
            }
        }
        if held.iter().filter(|h| **h).count() == before {
            absorbers.reverse();
            return absorbers;
        }
    }
}

/// Cut a range into consecutive pieces of about equal cost.
pub(crate) fn pieces(range: Range<usize>, cost: impl Fn(usize) -> f64) -> Vec<Range<usize>> {
    let mut all = Vec::new();
    let (mut start, mut sum) = (range.start, 0.0);
    for k in range.clone() {
        sum += cost(k);
        if sum >= PIECE_NS {
            all.push(start..k + 1);
            (start, sum) = (k + 1, 0.0);
        }
    }
    if start < range.end {
        all.push(start..range.end);
    }
    all
}

/// An array that several threads write to in different places.
#[derive(Clone, Copy)]
pub(crate) struct Shared {
    start: *mut f64,
    len: usize,
}
// SAFETY: access goes through unsafe methods whose callers keep threads apart.
unsafe impl Sync for Shared {}

impl Shared {
    pub fn new(v: &mut [f64]) -> Shared {
        Shared { start: v.as_mut_ptr(), len: v.len() }
    }
    /// # Safety
    /// Nobody else may use this part while the result lives.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn part_mut(&self, r: Range<usize>) -> &mut [f64] {
        assert!(r.start <= r.end && r.end <= self.len);
        std::slice::from_raw_parts_mut(self.start.add(r.start), r.len())
    }
    /// # Safety
    /// Nobody may write to this part while the result lives.
    pub unsafe fn part(&self, r: Range<usize>) -> &[f64] {
        self.part_mut(r)
    }
    /// # Safety
    /// Nobody may write to this number at the same time.
    #[inline(always)]
    pub unsafe fn get(&self, k: usize) -> f64 {
        assert!(k < self.len);
        *self.start.add(k)
    }
    /// # Safety
    /// Nobody else may use this number at the same time.
    #[inline(always)]
    pub unsafe fn set(&self, k: usize, v: f64) {
        assert!(k < self.len);
        *self.start.add(k) = v;
    }
    /// # Safety
    /// Nobody may write to the array while the result lives.
    pub unsafe fn all(&self) -> &[f64] {
        self.part(0..self.len)
    }
}

struct Outputs {
    f: Shared,
    q: Shared,
    j: Shared,
    jc: Shared,
    limit: Shared,
    memory: Shared,
    new_memory: Shared,
    current: Shared,
    charge: Shared,
    g: Shared,
    c: Shared,
}

impl Outputs {
    fn new(v: &mut Values) -> Outputs {
        Outputs {
            f: Shared::new(&mut v.f),
            q: Shared::new(&mut v.q),
            j: Shared::new(&mut v.slopes.j),
            jc: Shared::new(&mut v.slopes.jc),
            limit: Shared::new(&mut v.limit),
            memory: Shared::new(&mut v.memory),
            new_memory: Shared::new(&mut v.new_memory),
            current: Shared::new(&mut v.current),
            charge: Shared::new(&mut v.charge),
            g: Shared::new(&mut v.slopes.g),
            c: Shared::new(&mut v.slopes.c),
        }
    }
}
