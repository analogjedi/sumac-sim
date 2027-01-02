/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Turns the contributions of all devices into one residual and one matrix.
//!
//! Devices write into fixed places of large output arrays. Every matrix entry
//! and every equation then has a list of the places it must add up, always in
//! the same order. Sums are therefore bit-identical however the evaluation is
//! divided between threads, and each sum has a single writer.

use sumac_circuit::{DeviceId, NodeId, Options};
use crate::few::{are_few, Flat};
use crate::fixed::{with_pattern, Compiled, Fixed};
use crate::joined::Links;
use crate::pool::Pool;
use crate::solver::{describe, finite};
use crate::Error;
use sumac_device::{AtEnd, EvalCx, EvalFlags, EvalOut, Jumps, Limiting, Paths, System, Topology, Unknown, UnknownKind, Unnoticed};
use sumac_sparse::Pattern;
use std::mem::MaybeUninit;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Work is handed to threads in pieces of about this many nanoseconds: long
/// enough to make handing out cheap, short enough to share evenly.
const PIECE_NS: f64 = 8_000.0;
/// Rough time to add one number to a sum.
const ADD_NS: f64 = 1.0;

/// Lists of different lengths, one behind the other.
struct Table<T> {
    /// Where each list starts, and where the last one ends.
    start: Vec<u32>,
    items: Vec<T>,
}

impl<T> Table<T> {
    fn new(lists: impl IntoIterator<Item = Vec<T>>) -> Table<T> {
        let mut table = Table { start: vec![0], items: Vec::new() };
        for list in lists {
            table.items.extend(list);
            table.start.push(table.items.len() as u32);
        }
        table
    }
    #[inline(always)]
    fn of(&self, k: usize) -> &[T] {
        let ends = &self.start[k..k + 2];
        // SAFETY: nobody else writes these fields. The numbers in `start` never fall, and the last is
        // the number of items.
        unsafe { self.items.get_unchecked(ends[0] as usize..ends[1] as usize) }
    }
}

/// For each destination, the positions of the numbers to add.
pub(crate) struct Gather {
    from: Table<u32>,
    /// All positions are below this.
    sources: usize,
}

/// A [`Gather`] with the numbers that it adds. That each position is one of them has been checked
/// once, for all sums.
#[derive(Clone, Copy)]
pub(crate) struct Sums<'a> {
    gather: &'a Gather,
    from: &'a [f64],
}

impl Sums<'_> {
    /// `first`, and what goes to `k` on top.
    #[inline(always)]
    pub fn onto(&self, k: usize, first: f64) -> f64 {
        // SAFETY: `Gather::with` has compared the length with the largest position.
        self.gather.of(k).iter().fold(first, |s, &e| s + unsafe { *self.from.get_unchecked(e as usize) })
    }
}

/// What a [`Gather`] adds up, in one list of pairs of a destination and a position. Where the sums
/// are short, one loop for all of them takes less than half of what one for each does.
pub(crate) struct Listed {
    pairs: Vec<(u32, u32)>,
    /// How many destinations there are, and below what all positions are.
    to: usize,
    sources: usize,
}

impl Listed {
    /// All sums.
    pub fn sum(&self, values: &[f64], out: &mut [f64]) {
        assert!(out.len() == self.to && values.len() >= self.sources);
        out.fill(0.0);
        for &(to, e) in &self.pairs {
            // SAFETY: `Gather::listed` has made the pairs of what is below these two numbers.
            unsafe { *out.get_unchecked_mut(to as usize) += values.get_unchecked(e as usize) };
        }
    }
}

impl Gather {
    /// The same in one list, for `n` destinations.
    pub fn listed(&self, n: usize) -> Listed {
        let pairs = (0..n).flat_map(|k| self.of(k).iter().map(move |&e| (k as u32, e))).collect();
        Listed { pairs, to: n, sources: self.sources }
    }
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
        let sources = pairs.iter().map(|p| p.1 as usize + 1).max().unwrap_or(0);
        Gather { from: Table { start, items: from }, sources }
    }
    /// The sums of these numbers.
    #[inline(always)]
    pub fn with<'a>(&'a self, from: &'a [f64]) -> Sums<'a> {
        assert!(self.sources <= from.len());
        Sums { gather: self, from }
    }
    #[inline(always)]
    pub fn of(&self, k: usize) -> &[u32] {
        self.from.of(k)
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
    linear: Table<(Unknown, f64, f64)>,
    /// Where charges are counted from, in a circuit with such capacitors or with devices that
    /// count along the way.
    origin: Option<Origin>,
    /// The outputs of batches that count along the way, and the equations that they add charge to.
    along: Vec<Range<usize>>,
    along_rows: Vec<u32>,
    /// All unknowns at zero, if there is such a batch.
    nothing: Vec<f64>,
    /// The capacitors that the solver treats apart. None, unless a transient analysis runs.
    pub links: Links,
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
    /// How large the numbers are that the waves of sources add up at each node that they hold: 1 V
    /// less 1 V is 0 V to the last digit of 1 V. See [`Wave::terms`].
    ///
    /// [`Wave::terms`]: sumac_circuit::Wave::terms
    given: Vec<f64>,
    /// What [`Equations::gross_charges`] counts of the charges and the capacitances of devices.
    counted: Counted,
    /// All sums over equations in one list each, in a circuit of a few devices.
    flat: Option<Flat>,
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
    /// The shortest [`DeviceBatch::bend`] that a device at each node declares, infinite
    /// where none does and for unknowns that are no voltages. Whether all devices declare
    /// one, and the pieces of the work with those that do not.
    ///
    /// [`DeviceBatch::bend`]: sumac_device::DeviceBatch::bend
    pub bend: Vec<f64>,
    pub declared: bool,
    /// Whether some node is a derivative over time, see `Circuit::derivatives`.
    pub derivatives: bool,
    undeclared: Vec<usize>,
    terminals: Vec<Terminal>,
    matrix: Gather,
    rows: Gather,
    resistors: Vec<Resistor>,
    pub places: Vec<Place>,
    /// For each batch the functions that are written out for its pattern, if there are such.
    pub compiled: Vec<Compiled>,
    sizes: Place,
    /// The work, cut into pieces: blocks of a batch, equations, matrix entries.
    pub device_pieces: Vec<(usize, Range<usize>)>,
    row_pieces: Vec<Range<usize>>,
    entry_pieces: Vec<Range<usize>>,
}

/// What the charges at a point are counted from: see [`Equations::count_from`].
struct Origin {
    /// Where the unknowns are, for linear elements.
    x: Vec<f64>,
    /// Where they are, for devices that count along the way.
    place: Vec<f64>,
    /// The charges of each device. Nothing for one that counts along the way.
    q: Vec<f64>,
    /// The equations in which a linear element stores charge or flux.
    stores: Vec<u32>,
    /// Room for what has moved since.
    moved: Vec<f64>,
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

/// Factors for the charges and the capacitances of all devices, each at the place that its number has
/// in [`Values::q`] and in [`Slopes::jc`], so that [`Equations::gross_charges`] need not ask for every
/// one of them, at every step, between which kinds of unknowns it is.
struct Counted {
    /// 1 for a charge at a node, 0 for one at anything else.
    charges: Vec<f64>,
    /// For a capacitance between two nodes the volts that it counts for, 0 for any other entry. The
    /// lanes that a last block has too many are 0 as well.
    volts: Vec<f64>,
}

impl Counted {
    fn new(sys: &System, places: &[Place], sizes: &Place, given: &[f64]) -> Counted {
        let node = |u: Unknown| u == 0 || sys.kind(u) == UnknownKind::Voltage;
        let mut counted = Counted { charges: vec![0.0; sizes.residual], volts: vec![0.0; sizes.jacobian] };
        for (b, place) in sys.batches.iter().zip(places) {
            let t = b.topology();
            let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                for (k, _) in local.iter().enumerate().filter(|(_, &u)| node(u)) {
                    counted.charges[place.residual + rl.at(i, k)] = 1.0;
                }
                for (e, &(r, c)) in t.jacobian.iter().enumerate() {
                    let (r, c) = (local[r as usize], local[c as usize]);
                    if node(r) && node(c) {
                        counted.volts[place.jacobian + jl.at(i, e)] = OF_THEIR_OWN.max(given[c as usize]);
                    }
                }
            }
        }
        counted
    }
}

/// Part of the current that a linear element draws from a node.
struct Terminal {
    unknown: Unknown,
    g: f64,
    /// Whether this is the element's last part in this equation.
    last: bool,
}

/// A resistor whose value is an expression that is above 0 at rest, where all voltages and
/// currents are 0.
struct Resistor {
    batch: usize,
    instance: usize,
    /// That value in ohms, and the part of the resistance that follows the expression. The rest
    /// is held at rest.
    at_rest: f64,
    part: f64,
}

/// Device outputs and the sums made from them.
pub(crate) struct Values {
    pub f: Vec<f64>,
    pub q: Vec<f64>,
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

/// A resistor whose expression gives so many times its ohms at rest has let go of its nodes. See
/// `Dc::determined`.
const LET_GO: f64 = 1e6;
/// Movement of a node that does not matter, in units of the tolerance. A step may
/// be wrong by `trtol` such units.
const UNNOTICED: f64 = 0.1;
/// A sum of a few dozen numbers is rounded by a quarter of this part of the sum of their
/// magnitudes, and a transistor model finds each of them from larger ones that cancel: at a
/// gate of 700 wide SKY130 transistors that made twice as much. 8, 16 and 32 give the same.
const ROUNDING: f64 = 16.0 * f64::EPSILON;
/// The laws of devices have voltages of their own, such as the potential of a junction, whose
/// charge at 0 V is the difference of two numbers. So a node at less than this many volts is
/// not known any better than one at so many. Without that a rectifier of 1 mF at rest finds no
/// step of 0.1 ns or less in which its currents balance to a picoampere.
const OF_THEIR_OWN: f64 = 1.0;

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

/// From where the batches that count along the way count: see [`DeviceBatch::counts_along`].
///
/// [`DeviceBatch::counts_along`]: sumac_device::DeviceBatch::counts_along
#[derive(Clone, Copy)]
pub(crate) enum Way<'a> {
    /// From the last accepted point of a transient analysis.
    On,
    /// From where all unknowns are zero: the charge of a state that has no past.
    FromZero,
    /// From the point itself. The capacitances are those of this point, and there is no charge.
    Here,
    /// From a point of the caller's.
    From(&'a [f64]),
}

/// How to evaluate.
#[derive(Clone, Copy)]
pub(crate) struct Mode<'a> {
    pub time: f64,
    pub charges: bool,
    pub way: Way<'a>,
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

impl Hold {
    fn holds(self, jumps: Jumps) -> bool {
        match jumps {
            Jumps::Never => false,
            Jumps::Perhaps => self == Hold::All,
            Jumps::Always => self != Hold::None,
        }
    }
}

/// A look at resistors in a solution of the DC equations.
fn still(x: &[f64]) -> EvalCx<'_> {
    EvalCx { x, from: &[], time: 0.0, charges: false, derivatives: false, limiting: Limiting::Off, gmin: 0.0 }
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

/// Sign-reversal tracker for an unknown whose undeclared remainder oscillates around
/// an operating value `at` from expression rounding. Once `flips` reaches [`Self::FLIPS`],
/// the unknown is skipped until it moves away from `at` or a new source corner arrives.
#[derive(Clone, Copy)]
pub(crate) struct NoisyUndeclared {
    pub(crate) at: f64,
    pub(crate) last_rearm_time: f64,
    pub(crate) flips: u8,
}

impl NoisyUndeclared {
    pub(crate) const FLIPS: u8 = 3;

    pub(crate) fn is_noisy(self) -> bool {
        self.flips >= Self::FLIPS
    }
}

/// Outcome of evaluating undeclared device blocks at `x + scale * dx` to form their
/// nonlinear Taylor remainder.
pub(crate) enum UndeclaredRemainder {
    /// No non-wiring input of any undeclared device moved (`x[col] + dx[col] == x[col]`).
    Unmoved,
    /// An undeclared device limited its inputs, switched state, or returned a non-finite value.
    Limited,
    /// Remainder accumulated into `rem[..n]`, and whether any undeclared device's
    /// `new_memory` state changed between `x` and `x + scale * dx`.
    Ready { any_nonzero: bool, memory_changed: bool },
}

impl Equations {
    /// How closely integrals over time are followed in a run that ends at `stop`: as if what is
    /// integrated were off by `vntol` volts, or amperes, all along. An integral over a nanosecond
    /// is some nanovolts, and `vntol` by itself would let it be anything.
    pub fn follow_integrals(&mut self, nodes: &[NodeId], vntol: f64, stop: f64) {
        if nodes.is_empty() {
            return;
        }
        for &n in nodes {
            self.least[n as usize] = vntol * (stop / self.farads(n)).min(1.0);
        }
    }

    /// The linear capacitance at node `n`.
    pub fn farads(&self, n: Unknown) -> f64 {
        self.sys.stamps.iter().filter(|s| (s.row, s.col) == (n, n)).map(|s| s.c).sum()
    }

    pub fn new(sys: System, device_names: Vec<String>, opt: &Options) -> Equations {
        let n = sys.len();
        let mut at = Place { residual: 0, jacobian: 0, limit: 0, memory: 0 };
        let mut places = Vec::new();
        for b in &sys.batches {
            let t = b.topology();
            // The kernels that go through all devices many times a step rely on this and look no
            // place up a second time.
            let n_index = t.n_inst() * t.n_local;
            assert!(t.block > 0 && t.n_private <= t.n_local && t.index.len() == n_index && t.index.iter().all(|&u| (u as usize) < n));
            assert!(t.jacobian.iter().all(|&(r, c)| (r as usize) < t.n_local && (c as usize) < t.n_local));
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
        let linear = Table::new(by_row);
        let rows = Gather::new(n, &row_pairs);

        let (absorbers, given) = held_nodes(&sys);
        let counted = Counted::new(&sys, &places, &at, &given);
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
        let (mut bend, mut undeclared) = (vec![f64::INFINITY; n], Vec::new());
        for (k, b) in sys.batches.iter().enumerate() {
            let t = b.topology();
            let block_ns = t.cost_ns * t.block as f64;
            for blocks in pieces(0..t.n_blocks(), |_| block_ns) {
                let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
                if instances.into_iter().any(|i| !(b.bend(i) > 0.0)) {
                    undeclared.push(device_pieces.len());
                }
                device_pieces.push((k, blocks));
            }
            // A device that declares nothing must not hide what another one at the same
            // node says.
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate().filter(|(i, _)| b.bend(*i) > 0.0) {
                for (k, &u) in local.iter().enumerate().filter(|(_, &u)| u != 0 && sys.kind(u) == UnknownKind::Voltage) {
                    bend[u as usize] = bend[u as usize].min(b.bend_at(i, k));
                }
            }
        }
        let rest = vec![0.0; n];
        let mut resistors = Vec::new();
        for (batch, b) in sys.batches.iter().enumerate() {
            let at_rest = |i| b.resistance(&still(&rest), i).filter(|r| *r > 0.0 && r.is_finite());
            let all = (0..b.topology().n_inst()).filter_map(|i| Some((i, at_rest(i)?)));
            resistors.extend(all.map(|(instance, at_rest)| Resistor { batch, instance, at_rest, part: 1.0 }));
        }
        let (mut along, mut along_rows) = (Vec::new(), Vec::new());
        for (b, at) in sys.batches.iter().zip(&places).filter(|(b, _)| b.counts_along()) {
            let (t, charge) = (b.topology(), b.paths().charge);
            along.push(at.residual..at.residual + t.residual_layout().len(t.n_blocks()));
            let alone = |k: usize| charge[k] != Paths::ANYWHERE && charge.iter().filter(|g| **g == charge[k]).count() < 2;
            let storing: Vec<usize> = (0..t.n_local).filter(|&k| !alone(k)).collect();
            along_rows.extend(t.index.chunks_exact(t.n_local).flat_map(|local| storing.iter().map(|&k| local[k])));
        }
        along_rows.sort_unstable();
        along_rows.dedup();
        let nothing = vec![0.0; if along.is_empty() { 0 } else { n }];
        let flat = are_few(&sys).then(|| {
            let mut flat = Flat::default();
            let (mut stores, mut slopes) = (vec![false; at.residual], Vec::new());
            for (b, at) in sys.batches.iter().zip(&places) {
                let t = b.topology();
                let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
                for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                    let to = |k: usize| at.residual + rl.at(i, k);
                    // Nothing is known of a charge that follows the time, or that has no derivative.
                    for k in 0..t.n_local {
                        stores[to(k)] = b.moves_charge_by_itself() || t.jacobian.iter().all(|e| e.0 as usize != k);
                    }
                    for (e, &(row, col)) in t.jacobian.iter().enumerate().filter(|(e, _)| !b.never_stores(*e)) {
                        stores[to(row as usize)] = true;
                        slopes.push((at.jacobian + jl.at(i, e), local[col as usize], to(row as usize)));
                    }
                }
            }
            for r in 0..n {
                linear.of(r).iter().for_each(|&(col, g, c)| flat.linear(r, col, g, c));
                rows.of(r).iter().for_each(|&k| flat.terminal(r, k as usize, stores[k as usize]));
            }
            slopes.into_iter().for_each(|(slope, u, to)| flat.slope(slope, u, to));
            flat
        });
        let terms = |r: usize| 2.0 * linear.of(r).len() as f64 + 2.0 * rows.of(r).len() as f64;
        let row_pieces = pieces(1..n, |r| ADD_NS * (1.0 + terms(r)));
        let entry_pieces = pieces(0..pattern.nnz(), |k| ADD_NS * (1.0 + 2.0 * matrix.of(k).len() as f64));
        let node = |u: Unknown| u == 0 || sys.kind(u) == UnknownKind::Voltage;
        let volts = |u: Unknown| OF_THEIR_OWN.max(given[u as usize]);
        let compiled = sys.batches.iter().map(|b| Compiled::new(&**b, node, volts)).collect();
        Equations {
            compiled,
            sys,
            device_names,
            pattern,
            diagonal,
            g0,
            c0,
            linear,
            origin: None,
            along,
            along_rows,
            nothing,
            links: Links::default(),
            terminal_start,
            absorbers,
            absorbs,
            given,
            counted,
            flat,
            matrix_rows,
            column,
            tie,
            tied,
            tied_at,
            least_current,
            least,
            bend,
            declared: undeclared.is_empty(),
            derivatives: false,
            undeclared,
            terminals,
            matrix,
            rows,
            resistors,
            places,
            sizes: at,
            device_pieces,
            row_pieces,
            entry_pieces,
        }
    }

    /// The first device that is held at the end of the range of its model, with what it says
    /// about it. `x` is the last point that was tried and `v` what was evaluated last. Only for
    /// an analysis that has failed: it asks every device.
    pub fn held(&self, x: &[f64], v: &Values) -> Option<(String, AtEnd)> {
        self.sys.batches.iter().zip(&self.places).find_map(|(b, at)| {
            let t = b.topology();
            let limit = &v.limit[at.limit..][..t.limit_layout().len(t.n_blocks())];
            (0..t.n_inst()).find_map(|i| Some((self.device_names[t.devices[i] as usize].clone(), b.held(i, x, limit)?)))
        })
    }

    /// Threads worth using: more would spend their time waiting.
    pub fn useful_threads(&self) -> usize {
        let cost = |t: &Topology| t.cost_ns * (t.block * t.n_blocks()) as f64;
        let devices: f64 = self.sys.batches.iter().map(|b| cost(b.topology())).sum();
        let sums = self.linear.items.len() + self.sizes.residual + self.sizes.jacobian + self.pattern.nnz();
        ((devices + 2.0 * ADD_NS * sums as f64) / (2.0 * PIECE_NS)).max(1.0) as usize
    }

    /// Number of unknowns, ground included.
    pub fn len(&self) -> usize {
        self.sys.len()
    }

    /// The unknowns at whose places the equations say that currents balance: all but the currents
    /// of branches.
    pub fn nodes(&self) -> impl Iterator<Item = usize> + '_ {
        (1..self.len()).filter(|&u| self.sys.kind(u as Unknown) == UnknownKind::Voltage)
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

    /// Whether some device counts its charges along the way.
    pub fn counts_along(&self) -> bool {
        !self.along.is_empty()
    }
    /// Keep the charges `q` of the devices that count along the way. [`Equations::count_from`] takes them for
    /// those of the point that is committed, and from there the devices begin anew. So whoever goes back to a
    /// point after a look at another has to give them back. With all other devices it does not matter: what
    /// `count_from` takes off the charges it finds again in the place they are counted from.
    pub fn keep_along(&self, q: &[f64], kept: &mut Vec<f64>) {
        kept.clear();
        self.along.iter().for_each(|along| kept.extend_from_slice(&q[along.clone()]));
    }
    pub fn give_back_along(&self, kept: &[f64], q: &mut [f64]) {
        let mut rest = kept;
        for along in &self.along {
            let (these, others) = rest.split_at(along.len());
            q[along.clone()].copy_from_slice(these);
            rest = others;
        }
    }
    /// Whether charges are to be counted from the last point, as [`Equations::count_from`] says, or from
    /// zero.
    pub fn count_from_points(&mut self, wanted: bool) {
        let stores = |r: &usize| self.linear_of(*r).iter().any(|l| l.2 != 0.0) || self.along_rows.binary_search(&(*r as u32)).is_ok();
        self.origin = wanted.then(|| Origin {
            x: vec![0.0; self.len()],
            place: self.nothing.clone(),
            q: vec![0.0; self.sizes.residual],
            stores: (1..self.len()).filter(stores).map(|r| r as u32).collect(),
            moved: vec![0.0; self.len()],
        });
    }
    /// Whether charges are counted from the last point.
    pub fn counts_from_points(&self) -> bool {
        self.origin.is_some()
    }
    /// Count charges from what they are at `x`, where those of the devices are `q`, and take what that
    /// changes off the charges `kept`, which were counted from the place before.
    ///
    /// Only differences of charges flow. Where 47 uF at 12 V are counted from zero, their last digit
    /// is 1e-19 C, and at a node with a second element the sum is rounded in another way than at the
    /// other plate. In a step of 1e-17 s that is 10 mA out of nothing. If nothing but a megohm ties
    /// both plates to ground, it lifts them by kilovolts. Counted from the last point the charges
    /// are as small as what flows in the step, and so is what rounding makes of them.
    ///
    /// Devices that count along the way begin anew at the point `place`, where nothing has flowed
    /// into them yet, and `q` says so afterwards. For linear elements `x` may be another point.
    pub fn count_from(&mut self, x: &[f64], place: &[f64], q: &mut [f64], kept: &mut [&mut [f64]]) {
        let Some(mut from) = self.origin.take() else { return };
        if let Some(flat) = &self.flat {
            flat.charges_since((x, &from.x), (q, &from.q), &mut from.moved);
        } else {
            for r in 1..self.len() {
                from.moved[r] = self.charge_since(r, &from, x, q);
            }
        }
        for kept in kept.iter_mut() {
            kept[1..].iter_mut().zip(&from.moved[1..]).for_each(|(kept, moved)| *kept -= moved);
        }
        for along in &self.along {
            q[along.clone()].fill(0.0);
        }
        from.x.copy_from_slice(x);
        from.q.copy_from_slice(q);
        if self.counts_along() {
            from.place.copy_from_slice(place);
        }
        self.origin = Some(from);
    }
    #[inline(always)]
    fn charge_since(&self, r: usize, from: &Origin, x: &[f64], q: &[f64]) -> f64 {
        let linear = self.linear_of(r).iter().fold(0.0, |c, &(col, _, dc)| c + dc * (x[col as usize] - from.x[col as usize]));
        self.rows.of(r).iter().fold(linear, |c, &k| c + (q[k as usize] - from.q[k as usize]))
    }
    #[inline(always)]
    fn linear_of(&self, r: usize) -> &[(Unknown, f64, f64)] {
        self.linear.of(r)
    }
    /// Whether anything stores charge or flux in equation `r`, where `kept` was there before.
    pub fn stores(&self, r: usize, v: &Values, kept: f64) -> bool {
        match &self.origin {
            Some(from) => from.stores.binary_search(&(r as u32)).is_ok() || self.rows.of(r).iter().any(|&k| v.q[k as usize] != 0.0),
            None => kept != 0.0 || v.charge[r] != 0.0,
        }
    }
    /// The constant part of the capacitances in the matrix without those in `links`.
    pub fn unlinked(&self, links: &Links) -> Vec<f64> {
        let mut c0 = vec![0.0; self.pattern.nnz()];
        for s in self.sys.stamps.iter().filter(|s| s.c != 0.0 && !links.holds(s.element)) {
            c0[self.position(s.row, s.col).expect("every stamp has a place")] += s.c;
        }
        c0
    }
    /// All capacitances in the matrix, from the derivatives in `v`, on top of the constant part `c0`.
    pub fn capacitances(&self, c0: &[f64], v: &Values, out: &mut [f64]) {
        self.gather(0..self.pattern.nnz(), c0, &v.slopes.jc, out);
    }

    /// Evaluate everything at `x`. `drive` is what independent sources add to
    /// each equation.
    pub fn eval(&self, x: &[f64], drive: &[f64], mode: Mode<'_>, v: &mut Values, pool: &mut Pool) -> EvalFlags {
        assert!(x.len() == self.len() && drive.len() == self.len() && x[0] == 0.0);
        let out = Outputs::new(v);
        let limited = AtomicBool::new(false);
        let work = pool.counter(self.device_pieces.len());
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
        // `x` is finite: nobody evaluates anywhere else.
        if let Some(flat) = &self.flat {
            v.current.copy_from_slice(drive);
            flat.currents(x, &v.f, &mut v.current);
            if mode.charges {
                if let Some(from) = &self.origin {
                    flat.charges_since((x, &from.x), (&v.q, &from.q), &mut v.charge);
                } else {
                    flat.charges(x, &v.q, &mut v.charge);
                }
            }
            if mode.derivatives && mode.sums {
                self.gather(0..self.pattern.nnz(), &self.g0, &v.slopes.j, &mut v.slopes.g);
                if mode.charges {
                    self.gather(0..self.pattern.nnz(), &self.c0, &v.slopes.jc, &mut v.slopes.c);
                }
            }
            return EvalFlags { limited: limited.into_inner() };
        }
        let (rows, entries) = (pool.counter(self.row_pieces.len()), pool.counter(self.entry_pieces.len()));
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
    unsafe fn eval_blocks(&self, batch: usize, blocks: Range<usize>, x: &[f64], mode: Mode<'_>, o: &Outputs) -> EvalFlags {
        let b = &self.sys.batches[batch];
        let (t, at) = (b.topology(), self.places[batch]);
        let part = |base: usize, l: sumac_device::Layout| base + l.len(blocks.start)..base + l.len(blocks.end);
        let r = part(at.residual, t.residual_layout());
        let j = part(at.jacobian, t.jacobian_layout());
        let l = part(at.limit, t.limit_layout());
        let m = part(at.memory, t.memory_layout());
        let from = match (mode.way, &self.origin) {
            _ if self.along.is_empty() => &[][..],
            (Way::Here, _) => x,
            (Way::From(place), _) => place,
            (Way::On, Some(origin)) => &origin.place,
            (Way::FromZero | Way::On, _) => &self.nothing,
        };
        let cx = EvalCx { x, from, time: mode.time, charges: mode.charges, derivatives: mode.derivatives, limiting: mode.limiting, gmin: mode.gmin };
        let out = EvalOut {
            f: o.f.part_mut(r.clone()),
            q: o.q.part_mut(r),
            j: o.j.part_mut(j.clone()),
            jc: o.jc.part_mut(j),
            limit: o.limit.part_mut(l),
            memory: o.memory.part(m.clone()),
            new_memory: o.new_memory.part_mut(m),
        };
        if mode.hold.holds(b.jumps()) {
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
        let (flowing, stored) = (self.rows.with(f), self.rows.with(q));
        for ((r, current), charge) in rows.clone().zip(current).zip(charge) {
            let (mut i, mut c) = (drive[r], 0.0);
            for &(col, dg, dc) in self.linear.of(r) {
                // `Equations::new` takes the columns from the pattern, and `eval` compares the length of
                // `x` with that of the circuit.
                let x = *x.get_unchecked(col as usize);
                i += dg * x;
                c += dc * x;
            }
            if charges {
                *charge = stored.onto(r, c);
            }
            *current = flowing.onto(r, i);
        }
        if let (true, Some(from)) = (charges, &self.origin) {
            for (r, charge) in rows.clone().zip(o.charge.part_mut(rows)) {
                *charge = self.charge_since(r, from, x, q);
            }
        }
    }

    /// # Safety
    /// As for `sum_rows`, for these matrix entries.
    unsafe fn sum_entries(&self, entries: Range<usize>, mode: Mode<'_>, o: &Outputs) {
        if mode.sums {
            self.gather(entries.clone(), &self.g0, o.j.all(), o.g.part_mut(entries.clone()));
        }
        if mode.sums && mode.charges {
            self.gather(entries.clone(), &self.c0, o.jc.all(), o.c.part_mut(entries));
        }
    }
    fn gather(&self, entries: Range<usize>, first: &[f64], from: &[f64], to: &mut [f64]) {
        let sums = self.matrix.with(from);
        for (k, to) in entries.zip(to) {
            *to = sums.onto(k, first[k]);
        }
    }
    /// One entry of the matrix: what the linear elements put there `first`, and what comes `from` the
    /// devices.
    #[inline(always)]
    fn entry(&self, k: usize, first: &[f64], from: &[f64]) -> f64 {
        self.matrix.of(k).iter().fold(first[k], |s, &e| s + from[e as usize])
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
        // The first of these two comparisons settles most of them. It is made here for all, a few rows at a
        // time and without a branch, and what has a row in it that stays open is looked at in full below.
        let n = self.len();
        let (alpha, known) = step.map_or((0.0, None), |s| (s.alpha, Some(&s.known[..n])));
        let (residual, charge, least, absorbs) = (&residual[..n], &v.charge[..n], &self.least_current[..n], &self.absorbs[..n]);
        let mut open = Vec::new();
        for from in (0..n).step_by(TOGETHER) {
            let rows = from..(from + TOGETHER).min(n);
            let mut any = false;
            if let Some(known) = known {
                for r in rows.clone() {
                    any |= !(residual[r].abs() <= part * (alpha * charge[r] + known[r]).abs() + least[r]) & !absorbs[r];
                }
            }
            if any || known.is_none() {
                open.extend(rows);
            }
        }
        let settled = |r: usize| absorbs[r] || balanced(r, residual[r].abs());
        debug_assert!((1..n).all(|r| open.binary_search(&r).is_ok() || settled(r)), "a row was passed over");
        let open = open.into_iter().filter(|&r| r > 0);
        let suspects = open.filter(|&r| !(step.is_some() && absorbs[r]) && !balanced(r, residual[r].abs()) && !ignore(r));
        // What is left over, less what rounding may have done to it there.
        let less = |r: usize| sumac_num::math::max(residual[r].abs() - self.rounding(r, x, drive, v, step, fresh), 0.0);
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

    /// Whether what is left over at every node that no source holds is no more than
    /// rounding may have made of nothing. No evaluation can then tell the point from a
    /// solution.
    pub fn within_rounding(&self, x: &[f64], drive: &[f64], v: &Values, residual: &[f64], step: Option<Step<'_>>, fresh: bool) -> bool {
        (1..self.len()).all(|r| {
            step.is_some() && self.absorbs[r] || residual[r].abs() <= self.rounding(r, x, drive, v, step, fresh)
        })
    }

    /// Whether the correction `dx` is at most `part` of the bend length at every node.
    pub fn straight(&self, dx: &[f64], part: f64) -> bool {
        dx.iter().zip(&self.bend).all(|(dx, bend)| dx.abs() <= part * bend)
    }

    /// For the devices that do not say how fast they bend: whether the correction `dx`
    /// changes none of the currents, charges and voltages that their laws give by more than
    /// `part` of itself, or by more than counts, as their derivatives in `v` have it, which
    /// have to be those of this very point `x`. On an exponential that is `part` of its
    /// e-fold, whatever that is. Beside a constant current in the same device it is more.
    pub fn hardly_moved(&self, x: &[f64], v: &Values, dx: &[f64], part: f64, opt: &Options, pool: &mut Pool) -> bool {
        if self.declared {
            return true;
        }
        let moved = AtomicBool::new(false);
        let work = pool.counter(self.undeclared.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, blocks) = &self.device_pieces[self.undeclared[k]];
                if !moved.load(Relaxed) && !self.block_hardly_moved(*batch, blocks.clone(), x, v, dx, part, opt) {
                    moved.store(true, Relaxed);
                }
            }
        });
        !moved.into_inner()
    }

    #[allow(clippy::too_many_arguments)]
    fn block_hardly_moved(&self, batch: usize, blocks: Range<usize>, x: &[f64], v: &Values, dx: &[f64], part: f64, opt: &Options) -> bool {
        let (b, at) = (&self.sys.batches[batch], self.places[batch]);
        let (t, wiring) = (b.topology(), b.wiring());
        let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
        let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
        instances.into_iter().filter(|&i| !(b.bend(i) > 0.0)).all(|i| {
            let local = &t.index[i * t.n_local..][..t.n_local];
            local.iter().enumerate().all(|(r, &u)| {
                let node = self.sys.kind(u) == UnknownKind::Voltage;
                if u == 0 || !node && wiring == 0 {
                    return true;
                }
                // The equation of a source that fixes a voltage is in volts.
                let least = if node { self.least_current[u as usize] } else { opt.vntol };
                let k = at.residual + rl.at(i, r);
                let (mut law, mut di, mut dq) = (v.f[k], 0.0, 0.0);
                for (e, &(_, col)) in t.jacobian.iter().enumerate().filter(|(_, entry)| entry.0 as usize == r) {
                    let (k, col) = (at.jacobian + jl.at(i, e), local[col as usize] as usize);
                    if e < wiring {
                        law -= v.slopes.j[k] * x[col];
                        continue;
                    }
                    di += v.slopes.j[k] * dx[col];
                    dq += v.slopes.jc[k] * dx[col];
                }
                di.abs() <= part * law.abs() + least && dq.abs() <= part * v.q[k].abs() + opt.chgtol
            })
        })
    }

    /// For an undrawn step on a circuit with undeclared devices (`!self.declared`),
    /// evaluates undeclared blocks at `x + scale * dx` when any of their non-wiring inputs
    /// move, accumulating the exact nonlinear Taylor remainder
    /// `(f(x + s dx) - f(x) - s J_f dx) + alpha (q(x + s dx) - q(x) - s J_q dx)` into
    /// `rem[0..n]` in fixed deterministic order so the caller can solve for the second
    /// correction in unknown/voltage units.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn undeclared_remainder(
        &self,
        x: &[f64],
        v: &Values,
        dx: &[f64],
        scale: f64,
        alpha: f64,
        mode: Mode<'_>,
        noisy: &[Option<NoisyUndeclared>],
        trial: &mut Values,
        rem: &mut [f64],
        opt: &Options,
        pool: &mut Pool,
    ) -> UndeclaredRemainder {
        if self.declared || !self.undeclared_inputs_move(x, v, dx, scale, alpha, noisy, opt) {
            return UndeclaredRemainder::Unmoved;
        }
        let n = self.len();
        trial.current[0] = 0.0;
        for u in 1..n {
            let xt = x[u] + scale * dx[u];
            if !xt.is_finite() {
                return UndeclaredRemainder::Limited;
            }
            trial.current[u] = xt;
        }
        for &piece in &self.undeclared {
            let (batch, ref blocks) = self.device_pieces[piece];
            let t = self.sys.batches[batch].topology();
            let at = self.places[batch];
            let ml = t.memory_layout();
            let range = at.memory + ml.len(blocks.start)..at.memory + ml.len(blocks.end);
            trial.memory[range.clone()].copy_from_slice(&v.memory[range.clone()]);
            trial.new_memory[range.clone()].copy_from_slice(&v.new_memory[range]);
        }
        let x_trial = trial.current[..n].to_vec();
        let out = Outputs::new(trial);
        let failed = AtomicBool::new(false);
        let work = pool.counter(self.undeclared.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                if failed.load(Relaxed) {
                    continue;
                }
                let (batch, ref blocks) = self.device_pieces[self.undeclared[k]];
                // SAFETY: `self.undeclared` pieces are disjoint slices of `device_pieces`.
                let flags = unsafe { self.eval_blocks(batch, blocks.clone(), &x_trial, mode, &out) };
                if flags.limited {
                    failed.store(true, Relaxed);
                }
            }
        });
        if failed.into_inner() {
            return UndeclaredRemainder::Limited;
        }
        rem[..n].fill(0.0);
        let mut any_nonzero = false;
        let mut memory_changed = false;
        for &piece in &self.undeclared {
            let (batch, ref blocks) = self.device_pieces[piece];
            let (b, at) = (&self.sys.batches[batch], self.places[batch]);
            let (t, wiring) = (b.topology(), b.wiring());
            let ml = t.memory_layout();
            let m_range = at.memory + ml.len(blocks.start)..at.memory + ml.len(blocks.end);
            if trial.new_memory[m_range.clone()] != v.new_memory[m_range] {
                memory_changed = true;
            }
            let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
            let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
            for i in instances.filter(|&i| !(b.bend(i) > 0.0)) {
                let local = &t.index[i * t.n_local..][..t.n_local];
                if !self.instance_needs_undeclared_check(batch, i, x, v, dx, scale, alpha, noisy, opt) {
                    continue;
                }
                for (r, &u) in local.iter().enumerate() {
                    let node = self.sys.kind(u) == UnknownKind::Voltage;
                    if u == 0 || !node && wiring == 0 {
                        continue;
                    }
                    let k = at.residual + rl.at(i, r);
                    let (f0, f1, q0, q1) = (v.f[k], trial.f[k], v.q[k], trial.q[k]);
                    if !f1.is_finite() || (alpha > 0.0 && !q1.is_finite()) {
                        return UndeclaredRemainder::Limited;
                    }
                    let (mut df_err, mut dq_err) = (f1 - f0, if alpha > 0.0 { q1 - q0 } else { 0.0 });
                    for (e, &(_, col)) in t.jacobian.iter().enumerate().filter(|(_, entry)| entry.0 as usize == r) {
                        let (jk, col) = (at.jacobian + jl.at(i, e), local[col as usize] as usize);
                        let step = x_trial[col] - x[col];
                        df_err -= v.slopes.j[jk] * step;
                        if alpha > 0.0 {
                            dq_err -= v.slopes.jc[jk] * step;
                        }
                    }
                    let row_rem = df_err + alpha * dq_err;
                    if row_rem != 0.0 {
                        rem[u as usize] += row_rem;
                        any_nonzero = true;
                    }
                }
            }
        }
        UndeclaredRemainder::Ready { any_nonzero, memory_changed }
    }

    /// Collects moved counted inputs of undeclared pieces whose `new_memory` differs
    /// between `v` (at `x`) and `trial` (at `x + dx`).
    pub(crate) fn collect_memory_changed_inputs(
        &self,
        x: &[f64],
        dx: &[f64],
        counts: &[f64],
        v: &Values,
        trial: &Values,
        noisy: &[Option<NoisyUndeclared>],
        out: &mut Vec<(usize, f64, u32, u8)>,
    ) {
        for &piece in &self.undeclared {
            let (batch, ref blocks) = self.device_pieces[piece];
            let (b, at) = (&self.sys.batches[batch], self.places[batch]);
            let t = b.topology();
            let ml = t.memory_layout();
            let m_range = at.memory + ml.len(blocks.start)..at.memory + ml.len(blocks.end);
            if trial.new_memory[m_range.clone()] == v.new_memory[m_range] {
                continue;
            }
            let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
            for i in instances.filter(|&i| !(b.bend(i) > 0.0)) {
                let local = &t.index[i * t.n_local..][..t.n_local];
                for &u_raw in local {
                    let u = u_raw as usize;
                    if u == 0
                        || !(counts[u] > 0.0)
                        || noisy[u].is_some_and(NoisyUndeclared::is_noisy)
                        || x[u] + dx[u] == x[u]
                        || out.iter().any(|&(ou, _, _, _)| ou == u)
                    {
                        continue;
                    }
                    out.push((u, dx[u], 0, 0));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn undeclared_inputs_move(
        &self,
        x: &[f64],
        v: &Values,
        dx: &[f64],
        scale: f64,
        alpha: f64,
        noisy: &[Option<NoisyUndeclared>],
        opt: &Options,
    ) -> bool {
        self.undeclared.iter().any(|&piece| {
            let (batch, ref blocks) = self.device_pieces[piece];
            let b = &self.sys.batches[batch];
            let t = b.topology();
            let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
            instances
                .filter(|&i| !(b.bend(i) > 0.0))
                .any(|i| self.instance_needs_undeclared_check(batch, i, x, v, dx, scale, alpha, noisy, opt))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn instance_needs_undeclared_check(
        &self,
        batch: usize,
        i: usize,
        x: &[f64],
        v: &Values,
        dx: &[f64],
        scale: f64,
        alpha: f64,
        noisy: &[Option<NoisyUndeclared>],
        opt: &Options,
    ) -> bool {
        let (b, at) = (&self.sys.batches[batch], self.places[batch]);
        let (t, wiring) = (b.topology(), b.wiring());
        let local = &t.index[i * t.n_local..][..t.n_local];
        let all_noisy = local.iter().all(|&u| {
            let u = u as usize;
            u == 0
                || self.sys.kind(u as Unknown) != UnknownKind::Voltage
                || self.absorbs[u]
                || noisy[u].is_some_and(NoisyUndeclared::is_noisy)
        });
        if all_noisy {
            return false;
        }
        let mut any_bit = false;
        for &(_, col) in &t.jacobian[wiring..] {
            let u = local[col as usize] as usize;
            let d = (scale * dx[u]).abs();
            if u == 0 || d <= 64.0 * f64::EPSILON * x[u].abs() {
                continue;
            }
            any_bit = true;
            let tiny = if self.sys.kind(u as Unknown) == UnknownKind::Voltage {
                (1e-2 * opt.vntol + 1e-10 * x[u].abs()).max(64.0 * f64::EPSILON * x[u].abs())
            } else {
                (1e-2 * opt.abstol + 1e-10 * x[u].abs()).max(64.0 * f64::EPSILON * x[u].abs())
            };
            if d > tiny {
                return true;
            }
        }
        if !any_bit {
            return false;
        }
        let jl = t.jacobian_layout();
        for (r, &u) in local.iter().enumerate() {
            let node = self.sys.kind(u) == UnknownKind::Voltage;
            if u == 0 || !node && wiring == 0 {
                continue;
            }
            let (mut df_nl, mut dq_nl) = (0.0, 0.0);
            for (e, &(_, col)) in t.jacobian.iter().enumerate().filter(|(_, entry)| entry.0 as usize == r) {
                if e < wiring {
                    continue;
                }
                let (jk, col) = (at.jacobian + jl.at(i, e), local[col as usize] as usize);
                let step = (x[col] + scale * dx[col]) - x[col];
                df_nl += v.slopes.j[jk] * step;
                if alpha > 0.0 {
                    dq_nl += v.slopes.jc[jk] * step;
                }
            }
            let least = if node { self.least_current[u as usize] } else { opt.vntol };
            if df_nl.abs() > least || (alpha > 0.0 && dq_nl.abs() > opt.chgtol) {
                return true;
            }
        }
        false
    }

    /// What rounding may do to the sum of the currents at a node. No iteration
    /// gets below: 1000 S of contact resistance at 16 V make 4e-12 A, more than
    /// `abstol`.
    ///
    /// In a time step the equation of the node that stands for an island is the sum of those of all its
    /// nodes: see [`Joined`](crate::joined::Joined). What rounding leaves at the others is found there,
    /// so it is the sum of theirs, and no more.
    pub fn rounding(&self, r: usize, x: &[f64], drive: &[f64], v: &Values, step: Option<Step<'_>>, fresh: bool) -> f64 {
        let Some(s) = step else { return self.rounding_of(r, x, drive, v, 0.0, 0.0, fresh) };
        let of = |r: usize| self.rounding_of(r, x, drive, v, s.alpha, s.known[r].abs(), fresh);
        match self.links.stood_for(r as Unknown) {
            [] => of(r),
            island => island.iter().map(|&u| of(u as usize)).sum(),
        }
    }

    /// What rounding may do to the current `u` of a branch in a time step: as much as to the sum of the
    /// currents at one of its two ends, with derivatives of this very point. Nothing if `u` is no current.
    pub fn rounding_of_flow(&self, u: usize, x: &[f64], drive: &[f64], v: &Values, step: Step<'_>) -> f64 {
        if u == 0 || self.sys.kind(u as Unknown) != UnknownKind::Current {
            return 0.0;
        }
        self.pattern.col(u - 1).fold(0.0, |most, k| {
            let r = self.pattern.row_idx()[k] as usize + 1;
            // It flows where its own equation reads the voltage. Elsewhere it only controls a source.
            let end = self.sys.kind(r as Unknown) == UnknownKind::Voltage && self.position(u as Unknown, r as Unknown).is_some();
            if !end {
                return most;
            }
            let factor = self.entry(k, &self.g0, &v.slopes.j).abs().max(1.0);
            sumac_num::math::max(most, self.rounding(r, x, drive, v, Some(step), true) / factor)
        })
    }

    /// The same as [`Equations::rounding`] where `known` is the size of all that is added to the currents at a node and
    /// to `alpha` times the charge there.
    #[allow(clippy::too_many_arguments)]
    pub fn rounding_of(&self, r: usize, x: &[f64], drive: &[f64], v: &Values, alpha: f64, known: f64, fresh: bool) -> f64 {
        let linear = self.linear.of(r);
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
            let u = self.column[k as usize];
            let least = if self.sys.kind(u) == UnknownKind::Voltage { OF_THEIR_OWN } else { 0.0 };
            slope * x[u as usize].abs().max(least)
        });
        ROUNDING * (terms + steep.sum::<f64>())
    }

    /// The sum of the sizes of what adds up to the charge of equation `r` at `x`.
    pub fn gross_charge(&self, r: usize, x: &[f64], v: &Values) -> f64 {
        let linear = self.linear.of(r);
        let q = linear.iter().fold(0.0, |q, &(col, _, c)| q + (c * x[col as usize]).abs());
        self.rows.of(r).iter().fold(q, |q, &k| q + v.q[k as usize].abs())
    }

    /// The same for all nodes at once, as far as rounding goes: a device finds the charge at one of
    /// its terminals from those at the others, as a transistor that of its source, so that none is
    /// known better than the largest of them. Nor is it better than what a voltage of the device's
    /// own puts on its capacitances: next to 0 V the charge of a junction is what two numbers
    /// close to 1 differ by. Nor is a voltage that a source gives better than the numbers that it is
    /// made of. For what is no node it is the charge itself.
    pub fn gross_charges(&self, x: &[f64], v: &Values, out: &mut [f64]) {
        assert!(out.len() == self.len());
        for (r, out) in out.iter_mut().enumerate() {
            let linear = self.linear.of(r);
            let volts = |u: usize| x[u].abs().max(self.given[u]);
            *out = linear.iter().fold(0.0, |q, &(col, _, c)| q + c.abs() * volts(col as usize));
        }
        for ((b, place), compiled) in self.sys.batches.iter().zip(&self.places).zip(&self.compiled) {
            let t = b.topology();
            let charges = place.residual..place.residual + t.residual_layout().len(t.n_blocks());
            let slopes = place.jacobian..place.jacobian + t.jacobian_layout().len(t.n_blocks());
            if compiled.volts(0).is_some() {
                let (nf, nj) = (t.n_local * t.block, t.jacobian.len() * t.block);
                let numbers = v.q[charges].chunks_exact(nf).zip(v.slopes.jc[slopes].chunks_exact(nj));
                for (block, (q, jc)) in numbers.enumerate() {
                    let (index, volts) = (compiled.index(block), compiled.volts(block).expect("as for the first"));
                    let live = members(t, block).len();
                    // SAFETY: `Equations::new` has checked that the unknowns are below the length of `out`.
                    unsafe { with_pattern!(compiled.fixed, fixed::gross(index, live, q, jc, volts, out), unreachable!()) };
                }
                continue;
            }
            let q = (&self.counted.charges[charges.clone()], &v.q[charges]);
            let jc = (&self.counted.volts[slopes.clone()], &v.slopes.jc[slopes]);
            with_lanes!(t.block, add_gross(t, q, jc, out));
        }
        out[0] = 0.0;
    }

    /// Let the sources that hold nodes take up the leftovers there: their currents
    /// follow from the balance of these nodes, and nothing else depends on them.
    ///
    /// `dx` goes on leading from `x` to the solution of the linear equations.
    pub fn absorb(&self, x: &mut [f64], dx: &mut [f64], residual: &mut [f64]) {
        for a in &self.absorbers {
            let current = -residual[a.node as usize] / a.factor;
            x[a.current as usize] += current;
            dx[a.current as usize] -= current;
            residual[a.node as usize] = 0.0;
            for &(node, factor) in &a.others {
                residual[node as usize] += factor * current;
            }
        }
        residual[0] = 0.0;
    }

    /// Take the correction `dx` that is left for the currents in `free` as well. They belong to sources
    /// that take up nothing, and no tolerance is asked of them: the voltage of such a source may be right
    /// while the charge behind it, over a short step, is not, and then its current is any number.
    ///
    /// `residual` goes on belonging to `x`.
    pub fn correct_currents(&self, free: &[Unknown], v: &Values, x: &mut [f64], dx: &mut [f64], residual: &mut [f64]) {
        for &u in free {
            let moved = std::mem::take(&mut dx[u as usize]);
            x[u as usize] += moved;
            for k in self.pattern.col(u as usize - 1) {
                // The sums in `slopes.g` are not made in a transient analysis.
                residual[self.pattern.row_idx()[k] as usize + 1] += self.entry(k, &self.g0, &v.slopes.j) * moved;
            }
        }
    }

    /// Whether sources alone say at which voltage node `u` is.
    pub fn holds(&self, u: usize) -> bool {
        self.absorbs[u]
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

    /// The same for a circuit at rest, where the current of a source is an unknown of which
    /// the correction `dx` is still asked.
    pub fn currents_settled(&self, x: &[f64], dx: &[f64], drive: &[f64], v: &Values, reltol: f64, fresh: bool) -> bool {
        self.absorbers.iter().all(|a| {
            let node = a.node as usize;
            let off = dx[a.current as usize].abs() * a.factor.abs();
            let least = self.least_current[node];
            off <= least
                || off <= reltol * self.largest_current(node, x, drive, v) + least
                || off <= self.rounding(node, x, drive, v, None, fresh)
        })
    }
    /// The unknowns that follow from the balance of the nodes that sources hold.
    pub fn absorbed_currents(&self) -> impl Iterator<Item = usize> + '_ {
        self.absorbers.iter().map(|a| a.current as usize)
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

    /// Diagonal stiffness at `u` from constant linear conductances, linear capacitances,
    /// and `gmin` alone, ignoring nonlinear device conductances.
    pub(crate) fn linear_diagonal_stiffness(&self, u: usize, alpha: f64, gmin: f64) -> f64 {
        match self.diagonal[u] {
            Some(k) => {
                let k = k as usize;
                self.g0[k].abs() + (if alpha > 0.0 { alpha * self.c0[k].abs() } else { 0.0 }) + gmin
            }
            None => gmin,
        }
    }

    /// Fills `out[..n]` with `residual` after applying the pending linear branch-current
    /// updates `dx[u]` for `free` voltage sources (matching [`Self::correct_currents`]
    /// without mutating `x` or `dx`).
    pub(crate) fn residual_after_free(
        &self,
        free: &[Unknown],
        v: &Values,
        dx: &[f64],
        residual: &[f64],
        out: &mut [f64],
    ) {
        let n = self.len();
        out[..n].copy_from_slice(&residual[..n]);
        for &u in free {
            let moved = dx[u as usize];
            if moved == 0.0 {
                continue;
            }
            for k in self.pattern.col(u as usize - 1) {
                out[self.pattern.row_idx()[k] as usize + 1] += self.entry(k, &self.g0, &v.slopes.j) * moved;
            }
        }
    }

    /// Whether any undeclared device instance has a non-wiring input with a nonzero
    /// stored slope in `v.slopes` that moved between `slopes_at` and `x` or `x + dx`.
    pub(crate) fn undeclared_moved_since(
        &self,
        x: &[f64],
        dx: &[f64],
        slopes_at: &[f64],
        v: &Values,
        alpha: f64,
        noisy: &[Option<NoisyUndeclared>],
    ) -> bool {
        if self.declared {
            return false;
        }
        self.undeclared.iter().any(|&piece| {
            let (batch, ref blocks) = self.device_pieces[piece];
            let (b, at) = (&self.sys.batches[batch], self.places[batch]);
            let (t, wiring) = (b.topology(), b.wiring());
            let jl = t.jacobian_layout();
            let instances = blocks.start * t.block..(blocks.end * t.block).min(t.n_inst());
            instances.filter(|&i| !(b.bend(i) > 0.0)).any(|i| {
                let local = &t.index[i * t.n_local..][..t.n_local];
                let all_noisy = local.iter().all(|&u| {
                    let u = u as usize;
                    u == 0
                        || self.sys.kind(u as Unknown) != UnknownKind::Voltage
                        || self.absorbs[u]
                        || noisy[u].is_some_and(NoisyUndeclared::is_noisy)
                });
                if all_noisy {
                    return false;
                }
                for (e, &(_, col)) in t.jacobian.iter().enumerate().skip(wiring) {
                    let col_u = local[col as usize] as usize;
                    if col_u == 0 {
                        continue;
                    }
                    let jk = at.jacobian + jl.at(i, e);
                    if v.slopes.j[jk] == 0.0 && (alpha <= 0.0 || v.slopes.jc[jk] == 0.0) {
                        continue;
                    }
                    let scale_x = x[col_u].abs().max(slopes_at[col_u].abs());
                    let floor = 64.0 * f64::EPSILON * scale_x;
                    if (x[col_u] - slopes_at[col_u]).abs() > floor
                        || ((x[col_u] + dx[col_u]) - slopes_at[col_u]).abs() > floor
                    {
                        return true;
                    }
                }
                false
            })
        })
    }

    /// The nodes of the circuit whose charge only conduction can change, each with the place
    /// in the matrix of what it stores itself. Coils count as conducting: they have a current,
    /// and it takes time to change that. The current of any other branch flows into none of
    /// these nodes: that of a source supplies any charge in no time. Nodes inside devices are
    /// left out, which have time constants of their own.
    pub fn charged_by_conduction(&self) -> Vec<(Unknown, u32)> {
        let sys = &self.sys;
        let mut fed = vec![false; sys.n_nodes()];
        let steady = self.steady_currents();
        let mut feed = |row: Unknown, col: Unknown| {
            if (row as usize) < fed.len() && sys.kind(col) == UnknownKind::Current && !steady[col as usize] {
                fed[row as usize] = true;
            }
        };
        sys.stamps.iter().for_each(|s| feed(s.row, s.col));
        for t in sys.batches.iter().map(|b| b.topology()) {
            for local in t.index.chunks_exact(t.n_local) {
                t.jacobian.iter().for_each(|&(r, c)| feed(local[r as usize], local[c as usize]));
            }
        }
        (1..sys.n_nodes()).filter(|&u| !fed[u]).filter_map(|u| Some((u as Unknown, self.diagonal[u]?))).collect()
    }

    /// The currents of coils. Two that share all of their flux are an ideal transformer, which
    /// hands on any charge in no time, and are left out.
    pub(crate) fn steady_currents(&self) -> Vec<bool> {
        let mut own = vec![0.0; self.len()];
        let current = |u: Unknown| self.sys.kind(u) == UnknownKind::Current;
        let stamps = || self.sys.stamps.iter().filter(|s| s.c != 0.0 && current(s.row) && current(s.col));
        stamps().filter(|s| s.row == s.col).for_each(|s| own[s.row as usize] = s.c);
        let mut steady: Vec<bool> = own.iter().map(|&l| l != 0.0).collect();
        for s in stamps().filter(|s| s.row != s.col) {
            if s.c * s.c >= (1.0 - 1e-9) * own[s.row as usize] * own[s.col as usize] {
                (steady[s.row as usize], steady[s.col as usize]) = (false, false);
            }
        }
        steady
    }

    /// Whether this is the voltage of a node inside a device.
    pub fn inside(&self, u: Unknown) -> bool {
        u as usize >= self.sys.n_nodes() && self.sys.kind(u) == UnknownKind::Voltage
    }

    /// All that store charge or flux by themselves, each with the place in the matrix of its
    /// own capacitance or inductance: the nodes, those inside devices too, and the currents of
    /// coils.
    pub fn storing(&self) -> Vec<(Unknown, u32)> {
        let coils = self.sys.stamps.iter().filter(|s| s.row == s.col && s.c != 0.0 && self.sys.kind(s.row) == UnknownKind::Current);
        let coils = coils.filter_map(|s| Some((s.row, self.position(s.row, s.row)? as u32)));
        (0..).zip(&self.diagonal).filter_map(|(u, k)| Some((u, (*k)?))).chain(coils).collect()
    }

    /// Charges at `x + dx`, as far as the derivatives in `v` tell.
    pub fn charges_after(&self, v: &mut Values, dx: &[f64], out: &mut [f64], pool: &mut Pool) {
        // A movement that is no finite number must show, also beside a capacitance of 0.
        if let Some(flat) = self.flat.as_ref().filter(|_| finite(dx)) {
            out.copy_from_slice(&v.charge);
            return flat.moved(&v.slopes.jc, dx, &mut v.moved, out);
        }
        self.charges_moved(v, dx, pool);
        self.sum_charges(&v.moved, dx, |r| v.charge[r], out);
    }
    /// The charges that a movement `z` of the unknowns brings, as far as the derivatives in
    /// `v` tell: `C z`.
    pub fn store(&self, v: &mut Values, z: &[f64], out: &mut [f64], pool: &mut Pool) {
        if let Some(flat) = self.flat.as_ref().filter(|_| finite(z)) {
            out.fill(0.0);
            flat.moved(&v.slopes.jc, z, &mut v.moved, out);
            out[0] = 0.0;
            return;
        }
        self.charges_moved(v, z, pool);
        self.sum_charges(&v.moved, z, |_| 0.0, out);
        out[0] = 0.0;
    }
    fn sum_charges(&self, moved: &[f64], dx: &[f64], from: impl Fn(usize) -> f64, out: &mut [f64]) {
        assert!(dx.len() == self.len());
        let moved = self.rows.with(moved);
        for (r, out) in out.iter_mut().enumerate() {
            let linear = self.linear.of(r);
            // SAFETY: the columns are unknowns of the pattern, and there are as many as in `dx`.
            let q = linear.iter().fold(from(r), |q, &(col, _, c)| q + c * unsafe { *dx.get_unchecked(col as usize) });
            *out = moved.onto(r, q);
        }
    }
    /// The part of the devices in it, at each of their terminals.
    fn charges_moved(&self, v: &mut Values, dx: &[f64], pool: &mut Pool) {
        assert!(dx.len() == self.len());
        let Values { slopes, moved, .. } = v;
        // What is written out leaves out the capacitances that are always 0. If a movement is no finite
        // number its product with 0 F is none either, and that must show.
        let ordinary = finite(dx);
        let to = Shared::new(moved);
        let work = pool.counter(self.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, ref blocks) = self.device_pieces[k];
                let (t, at) = (self.sys.batches[batch].topology(), self.places[batch]);
                let part = |base: usize, l: sumac_device::Layout| base + l.len(blocks.start)..base + l.len(blocks.end);
                let jc = &slopes.jc[part(at.jacobian, t.jacobian_layout())];
                // SAFETY: pieces never overlap, and each is taken once.
                let to = unsafe { to.part_mut(part(at.residual, t.residual_layout())) };
                let compiled = &self.compiled[batch];
                if compiled.fixed == Fixed::No || !ordinary {
                    with_lanes!(t.block, move_charges(t, blocks.clone(), jc, dx, to));
                    continue;
                }
                let (nf, nj) = (t.n_local * t.block, t.jacobian.len() * t.block);
                for (k, block) in blocks.clone().enumerate() {
                    let index = compiled.index(block);
                    // SAFETY: `Equations::new` has checked that the unknowns are below the length of `dx`, and
                    // its numbers are finite.
                    unsafe { with_pattern!(compiled.fixed, fixed::move_charges(index, &jc[k * nj..][..nj], dx, &mut to[k * nf..][..nf]), unreachable!()) };
                }
            }
        });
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

    /// Resistors that have more than 0 ohms at rest, and less in the solution `x` of the DC
    /// equations. Returns the place of each in a list, its ohms and the volts across it. One
    /// with 0 ohms is a closed switch, and delivers nothing.
    pub fn negative(&self, x: &[f64]) -> Vec<(usize, [f64; 2])> {
        let is_negative = |(k, r): (usize, &Resistor)| {
            let b = &self.sys.batches[r.batch];
            let ohms = (1.0 - r.part) * r.at_rest + r.part * b.resistance(&still(x), r.instance)?;
            let t = b.topology();
            let end = |local: usize| x[t.index[r.instance * t.n_local + local] as usize];
            (ohms < 0.0).then(|| (k, [ohms, end(0) - end(1)]))
        };
        self.resistors.iter().enumerate().filter_map(is_negative).collect()
    }
    /// Whether a resistor of that list has let go at `x`. An expression that is no number there
    /// decides nothing either.
    pub fn has_let_go(&self, x: &[f64]) -> bool {
        self.resistors.iter().any(|r| {
            let ohms = self.sys.batches[r.batch].resistance(&still(x), r.instance);
            ohms.is_some_and(|ohms| ohms.is_nan() || ohms.abs() >= LET_GO * r.at_rest)
        })
    }
    /// The device behind a resistor of that list.
    pub fn resistor(&self, k: usize) -> &str {
        let r = &self.resistors[k];
        &self.device_names[self.sys.batches[r.batch].topology().devices[r.instance] as usize]
    }
    /// Of these resistors only a part follows their expressions. The rest is held at rest.
    pub fn hold_resistors(&mut self, which: &[usize], part: f64) {
        for &k in which {
            let r = &mut self.resistors[k];
            r.part = part;
            self.sys.batches[r.batch].hold_resistance(r.instance, r.at_rest, part);
        }
    }

    /// Devices that remember something, and where.
    pub fn memories(&self) -> impl Iterator<Item = (DeviceId, impl Iterator<Item = usize> + Clone)> + '_ {
        let batches = self.sys.batches.iter().zip(&self.places).filter(|(b, _)| b.topology().n_memory > 0);
        batches.flat_map(|(b, at)| {
            let t = b.topology();
            let (layout, start) = (t.memory_layout(), at.memory);
            t.devices.iter().enumerate().map(move |(i, &dev)| (dev, (0..layout.fields).map(move |f| start + layout.at(i, f))))
        })
    }

    /// A device that has to leave the state it is in.
    pub fn changing(&self, v: &Values) -> Option<&str> {
        let (dev, _) = self.memories().find(|(_, places)| places.clone().any(|k| v.memory[k] != v.new_memory[k]))?;
        Some(&self.device_names[dev as usize])
    }

    /// The places of the states of those devices that are free to change them.
    fn free_states(&self, hold: Hold) -> impl Iterator<Item = Range<usize>> + '_ {
        let batches = self.sys.batches.iter().zip(&self.places);
        batches.filter(move |(b, _)| b.jumps() != Jumps::Never && !hold.holds(b.jumps())).map(|(b, at)| {
            let t = b.topology();
            at.memory..at.memory + t.memory_layout().len(t.n_blocks())
        })
    }

    /// Whether one of them asks for another state than the one that it remembers.
    pub fn flips(&self, hold: Hold, v: &Values) -> bool {
        self.free_states(hold).any(|places| v.memory[places.clone()] != v.new_memory[places])
    }

    /// Let them remember the states that they ask for.
    pub fn flip(&self, hold: Hold, v: &mut Values) {
        self.free_states(hold).for_each(|places| v.memory[places.clone()].copy_from_slice(&v.new_memory[places]));
    }

    /// Whether some device does something by itself as time goes on.
    pub fn acts_by_itself(&self) -> bool {
        self.sys.batches.iter().any(|b| b.acts_by_itself())
    }
    /// Whether some charge changes by itself as time goes on.
    pub fn moves_charge_by_itself(&self) -> bool {
        self.sys.batches.iter().any(|b| b.moves_charge_by_itself())
    }
    /// Whether anything can store charge or flux, in whatever state.
    pub fn stores_anything(&self) -> bool {
        self.sys.stamps.iter().any(|s| s.c != 0.0) || self.sys.batches.iter().any(|b| b.stores_anything())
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
            let mode = Mode { time: 0.0, charges: false, way: Way::Here, derivatives: true, sums: false, limiting, hold: Hold::None, gmin };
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

    /// The first device that divides by 0 at the solution `x`, and what is wrong there.
    pub fn fault(&self, x: &[f64], time: f64) -> Option<(&str, &'static str)> {
        self.sys.batches.iter().find_map(|b| {
            let (instance, why) = b.fault(x, time)?;
            Some((self.device_names[b.topology().devices[instance] as usize].as_str(), why))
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

/// The devices of a kernel's blocks, `W` at a time: which unknown is where.
///
/// Every number read or written here has a place that [`Equations::new`] and the plan of the
/// elimination have checked once. Checking each again took 7 % of a transient analysis.
#[derive(Clone, Copy)]
pub(crate) struct Lanes<'a, const W: usize> {
    index: &'a [Unknown],
    n: usize,
    n_inst: usize,
}
impl<'a, const W: usize> Lanes<'a, W> {
    pub fn new(t: &'a Topology, blocks: &Range<usize>) -> Lanes<'a, W> {
        assert!(t.block == W && blocks.end <= t.n_blocks() && t.index.len() == t.n_inst() * t.n_local);
        Lanes { index: &t.index, n: t.n_local, n_inst: t.n_inst() }
    }
    /// Calls `each` with the lane and the unknown of the local ones in `locals`.
    ///
    /// # Safety
    /// `block` must be one of those given to `new`, and `locals` end at `n_local` or before.
    #[inline(always)]
    pub unsafe fn each(&self, block: usize, locals: Range<usize>, mut each: impl FnMut(usize, usize, usize)) {
        debug_assert!(block * W < self.n_inst && locals.end <= self.n);
        let first = block * W;
        for lane in 0..(self.n_inst - first).min(W) {
            let at = (first + lane) * self.n;
            for k in locals.clone() {
                each(lane, k, *self.index.get_unchecked(at + k) as usize);
            }
        }
    }
}

/// `out = jc dx` for each instance.
pub(crate) fn move_charges<const W: usize>(t: &Topology, blocks: Range<usize>, jc: &[f64], dx: &[f64], out: &mut [f64]) {
    out.fill(0.0);
    if t.jacobian.is_empty() {
        // A behavioural source without inputs.
        return;
    }
    let (n, ne) = (t.n_local, t.jacobian.len());
    let mut room = Workspace::<W, SMALL>::new();
    let local = room.zeros(n);
    let lanes = Lanes::<W>::new(t, &blocks);
    let (jc, out) = (jc.as_chunks::<W>().0, out.as_chunks_mut::<W>().0);
    assert!(jc.len() == blocks.len() * ne && out.len() == blocks.len() * n);
    for (b, block) in blocks.enumerate() {
        // SAFETY: the lengths have just been checked, and `Equations::new` has checked that the
        // local numbers are below `n` and the unknowns below the length of `dx`.
        unsafe {
            lanes.each(block, 0..n, |lane, k, u| local.get_unchecked_mut(k)[lane] = *dx.get_unchecked(u));
            for (e, &(row, col)) in t.jacobian.iter().enumerate() {
                let (c, dx) = (jc.get_unchecked(b * ne + e), local.get_unchecked(col as usize));
                let out = out.get_unchecked_mut(b * n + row as usize);
                for l in 0..W {
                    out[l] += c[l] * dx[l];
                }
            }
        }
    }
}

/// Add what [`Equations::gross_charges`] says of the devices of a batch. `q` and `jc` are their
/// factors and their numbers.
///
/// A charge or a capacitance that does not count has the factor 0. If it is no finite number its
/// product is none at all, and `f64::max` passes over that.
fn add_gross<const W: usize>(t: &Topology, q: (&[f64], &[f64]), jc: (&[f64], &[f64]), out: &mut [f64]) {
    let (n, ne) = (t.n_local, t.jacobian.len());
    let (nodes, q) = (q.0.as_chunks::<W>().0, q.1.as_chunks::<W>().0);
    let (volts, jc) = (jc.0.as_chunks::<W>().0, jc.1.as_chunks::<W>().0);
    for block in 0..t.n_blocks() {
        let mut largest = [0.0f64; W];
        let mut take = |factors: &[[f64; W]], numbers: &[[f64; W]]| {
            for (f, x) in factors.iter().zip(numbers) {
                for l in 0..W {
                    largest[l] = largest[l].max(f[l] * x[l].abs());
                }
            }
        };
        let (of, to) = (block * n..(block + 1) * n, block * ne..(block + 1) * ne);
        let (nodes, q) = (&nodes[of.clone()], &q[of]);
        take(nodes, q);
        take(&volts[to.clone()], &jc[to]);
        for (l, local) in members(t, block).enumerate() {
            for ((&u, node), q) in local.iter().zip(nodes).zip(q) {
                out[u as usize] += if node[l] != 0.0 { largest[l] } else { q[l].abs() };
            }
        }
    }
}

/// So many rows does [`Equations::balances`] compare at once: one vector or two of the processors that we build for.
const TOGETHER: usize = 4;

/// Room for `N` numbers of each instance in a block without memory from the heap, and for more with it.
pub(crate) struct Workspace<const W: usize, const N: usize> {
    near: [MaybeUninit<[f64; W]>; N],
    far: Vec<[f64; W]>,
}

/// So many are set to zero together, which takes a few instructions. A diode has three unknowns, and
/// to clear the room of a large device for it took longer than its part in a solution.
const AT_ONCE: usize = 8;

impl<const W: usize, const N: usize> Workspace<W, N> {
    #[inline(always)]
    pub fn new() -> Self {
        const { assert!(AT_ONCE <= N) };
        Workspace { near: [const { MaybeUninit::uninit() }; N], far: Vec::new() }
    }
    /// `n` numbers of each instance, all zero.
    #[inline(always)]
    pub fn zeros(&mut self, n: usize) -> &mut [[f64; W]] {
        if n > N {
            self.far.clear();
            self.far.resize(n, [0.0; W]);
            return &mut self.far;
        }
        if n <= AT_ONCE {
            self.near[..AT_ONCE].fill(const { MaybeUninit::new([0.0; W]) });
        } else {
            self.near[..n].fill(const { MaybeUninit::new([0.0; W]) });
        }
        // SAFETY: the first `n` have just been written, and `MaybeUninit` has the layout of what it holds.
        unsafe { std::slice::from_raw_parts_mut(self.near.as_mut_ptr().cast(), n) }
    }
}

/// Devices with no more unknowns than this need no memory from the heap.
pub(crate) const SMALL: usize = 24;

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
/// must do it: away from ground first. And how large the numbers are that the voltage of each node
/// held so is made of.
fn held_nodes(sys: &System) -> (Vec<Absorber>, Vec<f64>) {
    let mut held = vec![false; sys.len()];
    let mut given = vec![0.0; sys.len()];
    for s in &sys.sources {
        let terms = s.source.wave.as_ref().map_or(0.0, |w| w.terms());
        for &(row, weight) in s.rows.iter().filter(|r| sys.kind(r.0) == UnknownKind::Current) {
            given[row as usize] += (weight * terms).abs();
        }
    }
    held[0] = true;
    // The equation of a source holds two voltages and nothing else.
    let mut equations: Vec<(usize, Vec<(usize, f64)>, bool)> = (0..sys.len()).map(|u| (u, Vec::new(), true)).collect();
    let mut columns: Vec<Vec<(Unknown, f64)>> = vec![Vec::new(); sys.len()];
    for s in &sys.stamps {
        let (_, nodes, plain) = &mut equations[s.row as usize];
        *plain &= sys.kind(s.row) == UnknownKind::Current && sys.kind(s.col) == UnknownKind::Voltage && s.c == 0.0;
        nodes.push((s.col as usize, s.g));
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
            let open: Vec<(usize, f64)> = nodes.iter().copied().filter(|n| !held[n.0]).collect();
            let [(n, g)] = open[..] else { continue };
            held[n] = true;
            if g != 0.0 {
                let from: f64 = nodes.iter().filter(|other| other.0 != n).map(|&(u, g)| (g * given[u]).abs()).sum();
                given[n] = (given[*current] + from) / g.abs();
            }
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
            return (absorbers, given);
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
    /// Its first number, for functions whose callers have checked all places and keep threads apart.
    pub fn first(&self) -> *mut f64 {
        self.start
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

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_circuit::{Behavior, Circuit, Device, Kind, ModelCard, ModelKind, Params, Quantity, Source, Wave, GROUND};
    use sumac_device::{lower, DeviceBatch, EvalFlags, Topology};
    use sumac_expr::{BinOp, Expr, Program};

    const E_FOLD: f64 = 1e-3;

    /// Two devices that each draw `offset + 1e-9 exp(v / E_FOLD)` from their node, and store
    /// a millionth of a second of it.
    struct Walls {
        topology: Topology,
        bend: f64,
        offset: f64,
    }

    impl DeviceBatch for Walls {
        fn topology(&self) -> &Topology {
            &self.topology
        }
        fn bend(&self, _: usize) -> f64 {
            self.bend
        }
        fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
            for (slot, i) in blocks.enumerate() {
                let e = 1e-9 * (cx.x[self.topology.index[i] as usize] / E_FOLD).exp();
                (out.f[slot], out.q[slot]) = (self.offset + e, 1e-6 * (self.offset + e));
                if cx.derivatives {
                    (out.j[slot], out.jc[slot]) = (e / E_FOLD, 1e-6 * e / E_FOLD);
                }
            }
            EvalFlags::default()
        }
    }

    fn walls(nodes: [Unknown; 2], bend: f64, offset: f64) -> Box<Walls> {
        let topology = Topology {
            devices: vec![0, 0],
            n_local: 1,
            n_private: 0,
            index: nodes.to_vec(),
            jacobian: vec![(0, 0)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 1e4,
        };
        Box::new(Walls { topology, bend, offset })
    }

    /// Holds its node at `1e-9 exp(v / E_FOLD)` of another one. Its unknowns are the node,
    /// its current and the other node.
    struct Amplifier(Topology);

    impl DeviceBatch for Amplifier {
        fn topology(&self) -> &Topology {
            &self.0
        }
        fn wiring(&self) -> usize {
            2
        }
        fn eval(&self, cx: &EvalCx<'_>, _: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
            let at = |k: usize| cx.x[self.0.index[k] as usize];
            let e = 1e-9 * (at(2) / E_FOLD).exp();
            (out.f[0], out.f[1]) = (at(1), at(0) - e);
            if cx.derivatives {
                out.j.copy_from_slice(&[1.0, 1.0, -e / E_FOLD]);
            }
            EvalFlags::default()
        }
    }

    /// Diodes with emission coefficients of 1 and 0.1 from `a` and `b` to ground, one with
    /// 0.5 between the two, a resistor between `b` and `c`, and what is given.
    fn circuit(more: Vec<Box<Walls>>) -> Equations {
        let mut c = Circuit::new("");
        let [a, b, r] = ["a", "b", "c"].map(|name| c.node(name));
        for (k, (nodes, n)) in [([a, GROUND], 1.0), ([b, GROUND], 0.1), ([a, b], 0.5)].into_iter().enumerate() {
            let params: Params = [("n", n)].into_iter().collect();
            let model = c.add_model(ModelCard { name: format!("m{k}"), kind: ModelKind::D, params });
            let mut d = Device::new(format!("d{k}"), Kind::Diode, &nodes);
            d.model = Some(model);
            c.add(d).unwrap();
        }
        c.add(Device::new("r1", Kind::Resistor, &[b, r]).with("r", 1e3)).unwrap();
        let mut sys = lower(&c, &sumac_models::builders()).unwrap();
        sys.batches.extend(more.into_iter().map(|b| b as Box<dyn DeviceBatch>));
        Equations::new(sys, Vec::new(), &c.options)
    }

    /// What a device says holds at each of its nodes, the shortest length counts, and one
    /// that says nothing does not hide what the others at its node say.
    #[test]
    fn bends_are_the_smallest_at_each_node() {
        let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
        let near = |x: f64, want: f64| (x / want - 1.0).abs() < 1e-3;
        let eq = circuit(vec![]);
        assert!(eq.declared && eq.bend[0].is_infinite() && eq.bend[3].is_infinite(), "{:?}", eq.bend);
        assert!(near(eq.bend[1], 0.5 * vt) && near(eq.bend[2], 0.1 * vt), "{:?}", eq.bend);
        let eq = circuit(vec![walls([1, 3], 0.0, 0.0)]);
        assert!(!eq.declared, "one of them declares nothing");
        assert!(near(eq.bend[1], 0.5 * vt) && near(eq.bend[2], 0.1 * vt) && eq.bend[3].is_infinite(), "{:?}", eq.bend);
        let eq = circuit(vec![walls([1, 3], E_FOLD, 0.0)]);
        assert!(eq.declared && eq.bend[1] == E_FOLD && near(eq.bend[2], 0.1 * vt) && eq.bend[3] == E_FOLD);
    }

    /// The temperature of a transistor that heats itself has a length in kelvins, `k T^2 / Eg`,
    /// and the voltages beside it keep theirs.
    #[test]
    fn a_temperature_bends_within_kelvins() {
        let mut c = Circuit::new("");
        let [b, dt] = ["b", "dt"].map(|name| c.node(name));
        let params: Params = [("level", 4.0), ("rth", 300.0), ("ea", 1.12)].into_iter().collect();
        let model = c.add_model(ModelCard { name: "m".into(), kind: ModelKind::Npn, params });
        let mut q = Device::new("q1", Kind::Bjt, &[GROUND, b, GROUND, GROUND, dt]);
        q.model = Some(model);
        c.add(q).unwrap();
        let eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
        let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
        let [b, dt] = [b, dt].map(|node| eq.bend[node as usize]);
        assert!((dt / (vt * 300.15 / 1.12) - 1.0).abs() < 1e-3 && (6.9..7.0).contains(&dt), "{dt} K");
        assert!(b < 0.03, "{b} V");
    }

    #[test]
    fn a_correction_of_a_quarter_bend_is_not_straight() {
        let eq = circuit(vec![]);
        for (node, part, straight) in [(1, 0.24, false), (1, 0.12, true), (2, -0.24, false), (2, -0.12, true)] {
            let mut dx = vec![0.0; eq.len()];
            // The resistor does not mind.
            (dx[node], dx[3]) = (part * eq.bend[node], 1e3);
            assert_eq!(eq.straight(&dx, 0.125), straight, "node {node}, {part} of its bend length");
        }
        assert!(!eq.straight(&[0.0, f64::NAN, 0.0, 0.0], 0.125));
    }

    /// Where a device does not say how steep it is, its derivatives do: a correction may be
    /// an eighth of the voltage that multiplies its current by e, whatever that is. A
    /// constant current in the same device hides it, and that is what they cannot see.
    #[test]
    fn a_silent_device_is_asked_by_its_derivatives() {
        let opt = Options::default();
        let hardly = |offset: f64, part: f64, threads: usize| {
            let eq = circuit(vec![walls([1, 3], 0.0, offset)]);
            let mut pool = Pool::new(threads);
            let mut v = eq.values();
            // Only the second of them is up its wall.
            let x = [0.0, 0.0, 0.0, 15.0 * E_FOLD];
            let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
            eq.eval(&x, &vec![0.0; eq.len()], mode, &mut v, &mut pool);
            eq.hardly_moved(&x, &v, &[0.0, 0.0, 0.0, part * E_FOLD], 0.125, &opt, &mut pool)
        };
        for threads in [1, 4] {
            assert!(hardly(0.0, 0.124, threads) && hardly(0.0, -0.124, threads));
            assert!(!hardly(0.0, 0.126, threads) && !hardly(0.0, -0.126, threads));
            assert!(hardly(1.0, 1.0, threads), "a constant current hides nothing any more");
        }
    }

    /// A source that fixes a voltage has a law in volts, and that is what is asked. Its
    /// current is an unknown like any other: the derivatives know all about it.
    #[test]
    fn the_law_of_a_voltage_is_judged_and_not_its_current() {
        let mut c = Circuit::new("");
        let [a, b] = ["a", "b"].map(|name| c.node(name));
        c.add(Device::new("l1", Kind::Inductor, &[a, GROUND]).with("l", 1e-9)).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
        let mut sys = lower(&c, &sumac_models::builders()).unwrap();
        let topology = Topology {
            devices: vec![0],
            n_local: 3,
            n_private: 0,
            // The current of the coil will do.
            index: vec![1, 3, 2],
            jacobian: vec![(0, 1), (1, 0), (1, 2)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 1e4,
        };
        sys.batches.push(Box::new(Amplifier(topology)));
        let eq = Equations::new(sys, Vec::new(), &c.options);
        assert!(eq.sys.kind(1) == UnknownKind::Voltage && eq.sys.kind(3) == UnknownKind::Current);
        let (mut v, mut pool) = (eq.values(), Pool::new(1));
        let x = [0.0, 0.0, 15.0 * E_FOLD, 1e-9];
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
        eq.eval(&x, &vec![0.0; eq.len()], mode, &mut v, &mut pool);
        let mut hardly = |dv: f64, di: f64| eq.hardly_moved(&x, &v, &[0.0, 0.0, dv * E_FOLD, di], 0.125, &Options::default(), &mut pool);
        assert!(hardly(0.124, 0.0) && hardly(-0.124, 0.0) && hardly(0.124, 1.0));
        assert!(!hardly(0.126, 0.0) && !hardly(-0.126, 0.0));
    }

    /// What a small movement stores is the difference of the charges at its ends, and the charges
    /// after a movement are those with it.
    #[test]
    fn a_movement_stores_what_the_charges_change_by() {
        let mut c = Circuit::new("");
        let [a, b] = ["a", "b"].map(|name| c.node(name));
        let mut card = Params::default();
        [("is", 1e-14), ("cjo", 2e-12), ("tt", 1e-9), ("rs", 2.0)].iter().for_each(|(name, value)| card.set(name, *value));
        let diode = c.add_model(ModelCard { name: "dm".into(), kind: ModelKind::D, params: card });
        c.add(Device::new("d1", Kind::Diode, &[a, b]).with_model(diode)).unwrap();
        c.add(Device::new("c1", Kind::Capacitor, &[a, GROUND]).with("c", 1e-12)).unwrap();
        c.add(Device::new("l1", Kind::Inductor, &[b, GROUND]).with("l", 1e-9)).unwrap();
        let mut eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
        let n = eq.len();
        let mut found = Vec::new();
        // The lists for a few devices give what the blocks give, to the last bit.
        for (threads, lists) in [(1, true), (4, true), (1, false), (4, false)] {
            assert!(eq.flat.is_some() || !lists);
            if !lists {
                eq.flat = None;
            }
            let mut pool = Pool::new(threads);
            let mut v = eq.values();
            let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
            let at: Vec<f64> = (0..n).map(|u| [0.0, 0.7, 0.1, 0.68][u % 4]).collect();
            let z: Vec<f64> = (0..n).map(|u| [0.0, 1e-5, -2e-5, 3e-5][u % 4]).collect();
            let mut charge = |x: &[f64], v: &mut Values| {
                eq.eval(x, &vec![0.0; n], mode, v, &mut pool);
                v.charge.clone()
            };
            let there: Vec<f64> = at.iter().zip(&z).map(|(x, z)| x + z).collect();
            let back: Vec<f64> = at.iter().zip(&z).map(|(x, z)| x - z).collect();
            let (more, less) = (charge(&there, &mut v), charge(&back, &mut v));
            let now = charge(&at, &mut v);
            let (mut stored, mut after) = (vec![0.0; n], vec![0.0; n]);
            eq.store(&mut v, &z, &mut stored, &mut pool);
            eq.charges_after(&mut v, &z, &mut after, &mut pool);
            for u in 1..n {
                let right = 0.5 * (more[u] - less[u]);
                assert!((stored[u] - right).abs() <= 1e-6 * right.abs() + 1e-30, "{u}: {:e} C, not {right:e} C", stored[u]);
                assert!((after[u] - now[u] - stored[u]).abs() <= 1e-15 * now[u].abs(), "{u}");
            }
            assert!(stored.iter().filter(|q| **q != 0.0).count() >= 3);
            found.push((stored, after));
        }
        assert!(found.iter().all(|f| *f == found[0]));
    }

    /// For every device with a model card: a circuit of a few has its capacitances in a list, and the
    /// list gives what the blocks give, to the last bit. So do the lists of what is added up in the rows,
    /// also where charges are counted from the last point, some of them along the way.
    #[test]
    fn lists_store_what_blocks_store_for_every_device() {
        let mut builders = sumac_models::builders();
        builders.push(&sumac_bsim4::Bsim4);
        builders.push(&sumac_psp103::Psp103);
        let mut by_lists = Vec::new();
        for m in 0..cards(&mut Circuit::new("")).len() {
            for n in 1..=5 {
                let mut c = Circuit::new("");
                let (kind, terminals, model) = cards(&mut c)[m].clone();
                for k in 0..n {
                    let at: Vec<_> = (0..terminals).map(|t| c.node(&format!("n{}", (k + t) % 7))).collect();
                    let mut d = Device::new(format!("x{k}"), kind.clone(), &at).with_model(model);
                    if kind == Kind::Mosfet && terminals == 4 {
                        d = d.with("l", 0.5e-6).with("w", 2e-6);
                    }
                    c.add(d).unwrap();
                }
                let mut eq = Equations::new(lower(&c, &builders).unwrap(), Vec::new(), &c.options);
                if eq.flat.is_none() {
                    continue;
                }
                by_lists.push((m, n));
                let size = eq.len();
                let spread = |scale: f64| (0..size).map(|u| if u == 0 { 0.0 } else { scale * ((7 * u % 11) as f64 - 5.0) }).collect::<Vec<_>>();
                let (x, dx) = (spread(0.12), spread(1e-5));
                let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
                let mut found = Vec::new();
                for (threads, lists) in [(1, true), (4, true), (1, false), (4, false)] {
                    if !lists {
                        eq.flat = None;
                    }
                    eq.count_from_points(false);
                    let (mut v, mut pool) = (eq.values(), Pool::new(threads));
                    eq.eval(&x, &vec![0.0; size], mode, &mut v, &mut pool);
                    let (mut stored, mut after) = (vec![0.0; size], vec![0.0; size]);
                    eq.store(&mut v, &dx, &mut stored, &mut pool);
                    eq.charges_after(&mut v, &dx, &mut after, &mut pool);
                    assert!(kind == Kind::Switch || stored.iter().any(|q| *q != 0.0), "device {m}");
                    let mut all = vec![stored, after, v.current[1..].to_vec(), v.charge[1..].to_vec()];
                    eq.count_from_points(true);
                    let mut place = spread(0.05);
                    for scale in [0.12, 0.2] {
                        let (next, mut kept) = (spread(scale), spread(1e-12));
                        eq.eval(&place, &vec![0.0; size], Mode { way: Way::Here, ..mode }, &mut v, &mut pool);
                        eq.count_from(&place, &place, &mut v.q, &mut [&mut kept]);
                        eq.eval(&next, &vec![0.0; size], Mode { way: Way::On, ..mode }, &mut v, &mut pool);
                        let mut stored = vec![0.0; size];
                        eq.store(&mut v, &dx, &mut stored, &mut pool);
                        all.extend([kept[1..].to_vec(), stored, v.current[1..].to_vec(), v.charge[1..].to_vec()]);
                        place = next;
                    }
                    found.push(all.iter().map(|q| q.iter().map(|q| (q + 0.0).to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>());
                }
                assert!(found.iter().all(|f| *f == found[0]), "{n} of device {m}");
            }
        }
        let devices = cards(&mut Circuit::new("")).len();
        assert!((0..devices).all(|m| by_lists.contains(&(m, 1))), "{by_lists:?}");
    }

    /// [`Equations::gross_charges`] as it was before the factors were found once and for all: it asks
    /// for every charge and every capacitance what it is between.
    fn gross_charges_by_asking(eq: &Equations, x: &[f64], v: &Values, out: &mut [f64]) {
        for (r, out) in out.iter_mut().enumerate() {
            let linear = eq.linear.of(r);
            let volts = |u: usize| x[u].abs().max(eq.given[u]);
            *out = linear.iter().fold(0.0, |q, &(col, _, c)| q + c.abs() * volts(col as usize));
        }
        let node = |u: Unknown| u == 0 || eq.sys.kind(u) == UnknownKind::Voltage;
        for (b, place) in eq.sys.batches.iter().zip(&eq.places) {
            let t = b.topology();
            let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                let q = |k: usize| v.q[place.residual + rl.at(i, k)].abs();
                let mut largest = 0.0f64;
                for (k, _) in local.iter().enumerate().filter(|(_, &u)| node(u)) {
                    largest = largest.max(q(k));
                }
                for (e, &(r, c)) in t.jacobian.iter().enumerate() {
                    if node(local[r as usize]) && node(local[c as usize]) {
                        let volts = OF_THEIR_OWN.max(eq.given[local[c as usize] as usize]);
                        largest = largest.max(volts * v.slopes.jc[place.jacobian + jl.at(i, e)].abs());
                    }
                }
                for (k, &u) in local.iter().enumerate() {
                    out[u as usize] += if node(u) { largest } else { q(k) };
                }
            }
        }
        out[0] = 0.0;
    }

    /// Each kind of device that has a model card: its number of terminals and its card. With a fifth
    /// terminal a transistor heats itself.
    fn cards(c: &mut Circuit) -> Vec<(Kind, usize, sumac_circuit::ModelId)> {
        let mut card = |name: &str, kind: ModelKind, params: &[(&'static str, f64)]| {
            c.add_model(ModelCard { name: name.into(), kind, params: params.iter().copied().collect() })
        };
        let diode = [("is", 1e-14), ("cjo", 2e-12), ("tt", 1e-9), ("rs", 2.0)];
        let bipolar = [("cje", 1e-13), ("cjc", 2e-13), ("cjs", 1e-13), ("tf", 1e-10), ("rb", 100.0), ("re", 1.0), ("rc", 10.0)];
        let vbic = [
            ("level", 4.0), ("rcx", 10.0), ("rci", 40.0), ("rbx", 15.0), ("rbi", 40.0), ("re", 1.0), ("rs", 30.0), ("rbp", 50.0),
            ("cje", 4e-14), ("cjc", 2e-14), ("cjep", 3e-14), ("cjcp", 5e-14), ("cbeo", 2e-15), ("cbco", 1e-15), ("qco", 2e-14),
            ("gamm", 3e-12), ("tf", 1e-11), ("tr", 5e-10), ("isp", 1e-18), ("td", 2e-12),
        ];
        let warm = [&vbic[..], &[("rth", 300.0), ("cth", 1e-11)]].concat();
        // The gates of levels 1 to 3 count their charge along the way.
        let classic = |level: f64| [("level", level), ("tox", 2e-8), ("nsub", 1e16), ("cgso", 1e-10), ("cgdo", 2e-10), ("cgbo", 1e-10), ("cj", 1e-4), ("rd", 5.0), ("rs", 4.0), ("rg", 30.0), ("rb", 50.0)];
        let power = [("vto", 1.0), ("kp", 2.0), ("rd", 0.1), ("rs", 0.05), ("rg", 3.0), ("rb", 0.02), ("cgs", 1e-10), ("cgdmin", 1e-11), ("cgdmax", 2e-10), ("cjo", 1e-10), ("tt", 1e-9)];
        let quasi = [&power[..], &[("rq", 0.5), ("vq", 2.0)]].concat();
        let bsim3 = [("level", 49.0), ("version", 3.2), ("tox", 4e-9), ("k1", 0.5), ("k2", -0.02), ("cj", 1e-3), ("cgso", 1e-10), ("cgdo", 1e-10), ("rsh", 10.0)];
        let bsim4 = [("level", 54.0), ("version", 4.5), ("toxe", 4e-9), ("rbodymod", 1.0), ("rgatemod", 3.0), ("rshg", 0.1), ("rsh", 10.0)];
        let sky = [("level", 54.0), ("version", 4.5), ("toxe", 4e-9), ("rbodymod", 1.0), ("rsh", 10.0)];
        let gf = [("level", 54.0), ("version", 4.5), ("toxe", 8e-9), ("rsh", 7.0)];
        let psp = |sign: f64| [("type", sign), ("swgeo", 1.0), ("toxo", 2.2e-9), ("rshg", 8.0), ("rsh", 10.0), ("rbulko", 30.0), ("cinrw", 1.2e-16), ("cfrw", 1.0e-16)];
        vec![
            (Kind::Diode, 2, card("d", ModelKind::D, &diode)),
            (Kind::Bjt, 4, card("qn", ModelKind::Npn, &bipolar)),
            (Kind::Bjt, 4, card("qp", ModelKind::Pnp, &bipolar)),
            (Kind::Bjt, 4, card("vn", ModelKind::Npn, &vbic)),
            (Kind::Bjt, 4, card("vp", ModelKind::Pnp, &vbic)),
            (Kind::Bjt, 5, card("wn", ModelKind::Npn, &warm)),
            (Kind::Bjt, 5, card("wp", ModelKind::Pnp, &warm)),
            (Kind::Mosfet, 4, card("n1", ModelKind::Nmos, &classic(1.0))),
            (Kind::Mosfet, 4, card("p1", ModelKind::Pmos, &classic(1.0))),
            (Kind::Mosfet, 4, card("n2", ModelKind::Nmos, &classic(2.0))),
            (Kind::Mosfet, 4, card("p2", ModelKind::Pmos, &classic(2.0))),
            (Kind::Mosfet, 4, card("nl3", ModelKind::Nmos, &classic(3.0))),
            (Kind::Mosfet, 4, card("pl3", ModelKind::Pmos, &classic(3.0))),
            (Kind::Mosfet, 3, card("vdn", ModelKind::VdmosN, &power)),
            (Kind::Mosfet, 3, card("vdp", ModelKind::VdmosP, &quasi)),
            (Kind::Mosfet, 4, card("n3", ModelKind::Nmos, &bsim3)),
            (Kind::Mosfet, 4, card("p3", ModelKind::Pmos, &bsim3)),
            (Kind::Mosfet, 4, card("n4", ModelKind::Nmos, &bsim4)),
            (Kind::Mosfet, 4, card("p4", ModelKind::Pmos, &bsim4)),
            (Kind::Mosfet, 4, card("sky_n", ModelKind::Nmos, &sky)),
            (Kind::Mosfet, 4, card("sky_p", ModelKind::Pmos, &sky)),
            (Kind::Mosfet, 4, card("gf_n", ModelKind::Nmos, &gf)),
            (Kind::Mosfet, 4, card("gf_p", ModelKind::Pmos, &gf)),
            (Kind::Mosfet, 4, card("psp_n", ModelKind::Psp103va, &psp(1.0))),
            (Kind::Mosfet, 4, card("psp_p", ModelKind::Psp103va, &psp(-1.0))),
            (Kind::Switch, 4, card("sw", ModelKind::Sw, &[("ron", 1.0), ("roff", 1e6), ("vt", 0.5)])),
            (Kind::Switch, 4, card("vsw", ModelKind::Vswitch, &[("ron", 1.0), ("roff", 1e6), ("von", 1.0), ("voff", 0.0)])),
        ]
    }

    /// The tests below take their devices from `cards`, so every kind of model has to be there. This does not
    /// compile until a new one has been given its line.
    #[test]
    fn every_kind_of_model_is_among_the_devices_and_none_is_linear() {
        let mut c = Circuit::new("");
        let there = cards(&mut c);
        let is_there = |kind: ModelKind| there.iter().any(|(_, _, m)| c.models[*m as usize].kind == kind);
        for kind in [ModelKind::R, ModelKind::D, ModelKind::Sw] {
            // One leads to the next.
            let mut next = Some(kind);
            while let Some(kind) = next {
                next = match kind {
                    // The model of a resistor or a capacitor gives values and no equations.
                    ModelKind::R => Some(ModelKind::C),
                    ModelKind::C => None,
                    ModelKind::D => Some(ModelKind::Npn),
                    ModelKind::Npn => Some(ModelKind::Pnp),
                    ModelKind::Pnp => Some(ModelKind::Nmos),
                    ModelKind::Nmos => Some(ModelKind::Pmos),
                    ModelKind::Pmos => Some(ModelKind::VdmosN),
                    ModelKind::VdmosN => Some(ModelKind::VdmosP),
                    ModelKind::VdmosP => Some(ModelKind::Psp103va),
                    ModelKind::Psp103va => None,
                    // Controlled by a current they are the same switches.
                    ModelKind::Sw | ModelKind::Csw => Some(ModelKind::Vswitch),
                    ModelKind::Vswitch | ModelKind::Iswitch => None,
                };
                assert!(is_there(kind) || matches!(kind, ModelKind::R | ModelKind::C), "{kind:?}");
            }
        }
        for (kind, terminals, model) in there {
            let device = Device::new("x", kind.clone(), &vec![GROUND; terminals]).with_model(model);
            assert!(!crate::steady::is_linear(&device), "{kind:?}");
        }
    }

    /// Five of each device with a model card, so that the last of their blocks are not full,
    /// expressions and linear elements between four nodes. A transistor that heats itself has the
    /// node of its temperature for itself. The transistors with the names of kits have the patterns for
    /// which [`fixed`](crate::fixed) has functions. A source with an offset of 4 V holds one
    /// of these. The last batch is an [`Amplifier`]: no model of ours stores anything in the equation
    /// of a current, and a test can say that this one does.
    fn all_devices() -> Equations {
        let mut c = Circuit::new("");
        let nodes = ["a", "b", "c", "d"].map(|name| c.node(name));
        let wave = Wave::Sin { offset: 4.0, amplitude: 5.0, freq: 1e6, delay: 0.0, damping: 0.0, phase: 0.0 };
        c.add(Device::new("v1", Kind::VSource, &[nodes[0], GROUND]).with_source(Source::wave(wave))).unwrap();
        let mut coil = |name: &str, node| c.add(Device::new(name, Kind::Inductor, &[node, GROUND]).with("l", 1e-9)).unwrap();
        let (coil, another) = (coil("l1", nodes[1]), coil("l2", nodes[3]));
        c.add(Device::new("c1", Kind::Capacitor, &[nodes[0], nodes[2]]).with("c", 1e-12)).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[nodes[2], nodes[3]]).with("r", 1e3)).unwrap();
        let models = cards(&mut c);
        for (m, (kind, terminals, model)) in models.into_iter().enumerate() {
            for k in 0..5 {
                // One terminal of each is at ground now and then.
                let mut at: Vec<_> = (0..4.min(terminals)).map(|t| if (m + k + t) % 7 == 0 { GROUND } else { nodes[(k + t) % 4] }).collect();
                at.extend((4..terminals).map(|_| c.node(&format!("t{m}_{k}"))));
                let mut d = Device::new(format!("x{m}_{k}"), kind.clone(), &at).with_model(model);
                if kind == Kind::Mosfet && terminals == 4 {
                    d = d.with("l", 0.5e-6).with("w", (2 + k) as f64 * 1e-6).with("nrd", 1.0).with("nrs", 1.0);
                }
                c.add(d).unwrap();
            }
        }
        // 1 pF/V times the product of a voltage and another, and 1 ns times a current.
        let stored = |k: usize, other: Quantity| {
            let product = Expr::bin(BinOp::Mul, Expr::Num(1e-12), Expr::bin(BinOp::Mul, Expr::Var(0), Expr::Var(1)));
            let expression = Expr::bin(BinOp::Add, product, Expr::bin(BinOp::Mul, Expr::Num(1e-9), Expr::Var(2)));
            let inputs = vec![Quantity::Voltage(nodes[0]), other, Quantity::Current(coil)];
            let behavior = Behavior { program: Program::new(expression, inputs.len()), inputs, resistance: None };
            let mut d = Device::new(format!("b{k}"), if k < 2 { Kind::BehavioralQ } else { Kind::BehavioralV }, &[nodes[3], nodes[2]]);
            d.behavior = Some(behavior);
            d
        };
        for (k, other) in [Quantity::Voltage(nodes[2]), Quantity::Current(another), Quantity::Voltage(nodes[1])].into_iter().enumerate() {
            c.add(stored(k, other)).unwrap();
        }
        let mut builders = sumac_models::builders();
        builders.push(&sumac_bsim4::Bsim4);
        builders.push(&sumac_psp103::Psp103);
        let mut sys = lower(&c, &builders).unwrap();
        let topology = Topology {
            devices: vec![0],
            n_local: 3,
            n_private: 0,
            index: vec![nodes[1], sys.branch[&another], nodes[2]],
            jacobian: vec![(0, 1), (1, 0), (1, 2)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 1e4,
        };
        sys.batches.push(Box::new(Amplifier(topology)));
        Equations::new(sys, Vec::new(), &c.options)
    }

    /// Whether the device whose capacitance has this place in [`Slopes::jc`] says that it has none there.
    fn silent_entry(eq: &Equations, place: usize) -> bool {
        let batch = eq.places.iter().rposition(|p| p.jacobian <= place).unwrap();
        let (b, at) = (&eq.sys.batches[batch], place - eq.places[batch].jacobian);
        b.never_stores(at / b.topology().block % b.topology().jacobian.len())
    }

    #[test]
    fn gross_charges_are_those_found_by_asking_what_each_is_between() {
        let eq = all_devices();
        let n = eq.len();
        assert_eq!(eq.given[1], 4.0, "the largest number that the wave of the source adds up");
        assert!(eq.sys.batches.iter().any(|b| b.topology().block > 1 && b.topology().n_inst() % b.topology().block != 0));
        for pattern in [Fixed::Five, Fixed::Two] {
            let batches = eq.sys.batches.iter().zip(&eq.compiled).filter(|(_, c)| c.fixed == pattern && c.volts(0).is_some());
            let open = batches.filter(|(b, _)| b.topology().n_inst() % b.topology().block != 0).count();
            assert!(open > 0, "{pattern:?}: written out, and the last block is not full");
        }
        let (mut v, mut pool) = (eq.values(), Pool::new(1));
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 1e-12 };
        let mut seed = 1u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 40) as f64 / (1u64 << 24) as f64
        };
        assert!(eq.counts_along());
        let elsewhere = vec![0.0; n];
        let mut counted = vec![false; n];
        for state in 0..100 {
            // Small, usual and large voltages.
            let size = [0.01, 1.0, 3.0, 8.0][state % 4];
            let x: Vec<f64> = (0..n as Unknown)
                .map(|u| match eq.sys.kind(u) {
                    _ if u == 0 => 0.0,
                    UnknownKind::Voltage => size * (2.0 * random() - 1.0),
                    UnknownKind::Current => 0.01 * (2.0 * random() - 1.0),
                })
                .collect();
            // As they are at a point just accepted, where a gate that counts along the way has taken up
            // nothing, and on the way from somewhere else.
            let way = if state % 2 == 0 { Way::Here } else { Way::From(&elsewhere) };
            eq.eval(&x, &vec![0.0; n], Mode { way, ..mode }, &mut v, &mut pool);
            let last = *eq.places.last().unwrap();
            v.q[last.residual..].iter_mut().for_each(|q| *q = 1e-12 * (random() - 0.5));
            v.slopes.jc[last.jacobian..].iter_mut().for_each(|c| *c = 1e-12 * (random() - 0.5));
            // A model that fails gives numbers that are none, also where nothing counts them, but not where
            // it says that it never stores anything.
            if state % 10 == 9 {
                for bad in [f64::NAN, f64::INFINITY] {
                    let q = (random() * v.q.len() as f64) as usize;
                    v.q[q] = bad;
                    let jc = loop {
                        let jc = (random() * v.slopes.jc.len() as f64) as usize;
                        if !silent_entry(&eq, jc) {
                            break jc;
                        }
                    };
                    v.slopes.jc[jc] = bad;
                }
            }
            let (mut now, mut before) = (vec![f64::NAN; n], vec![f64::NAN; n]);
            eq.gross_charges(&x, &v, &mut now);
            gross_charges_by_asking(&eq, &x, &v, &mut before);
            for u in 0..n {
                assert_eq!(now[u].to_bits(), before[u].to_bits(), "state {state}, unknown {u}: {:e} C for {:e} C", now[u], before[u]);
                counted[u] |= now[u] > 0.0;
            }
        }
        let silent: Vec<_> = (1..n).filter(|&u| !counted[u]).map(|u| eq.sys.name(u as Unknown)).collect();
        assert_eq!(silent, ["v1#branch", "b2#branch"], "everything else stores something in some state");
    }

    /// Where nothing has flowed since the last point, the charges of a gate that counts along the way
    /// say nothing about whether one is there.
    #[test]
    fn a_gate_stores_where_it_has_taken_up_nothing() {
        let mut c = Circuit::new("");
        let [d, g] = ["d", "g"].map(|name| c.node(name));
        let card = [("tox", 2e-8)].into_iter().collect();
        let model = c.add_model(ModelCard { name: "n".into(), kind: ModelKind::Nmos, params: card });
        c.add(Device::new("m1", Kind::Mosfet, &[d, g, GROUND, GROUND]).with_model(model)).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[d, GROUND]).with("r", 1e3)).unwrap();
        let mut eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
        assert!(eq.counts_along());
        eq.count_from_points(true);
        let (mut v, mut pool, x) = (eq.values(), Pool::new(1), [0.0, 1.0, 2.0]);
        let mode = Mode { time: 0.0, charges: true, way: Way::On, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
        eq.eval(&x, &[0.0; 3], mode, &mut v, &mut pool);
        assert!(v.charge[2] > 0.0, "a gate at 2 V");
        let Values { q, charge, .. } = &mut v;
        eq.count_from(&x, &x, q, &mut [&mut charge[..]]);
        eq.eval(&x, &[0.0; 3], mode, &mut v, &mut pool);
        assert_eq!(v.charge[2], 0.0);
        assert!(eq.stores(2, &v, 0.0));
    }

    /// Nodes 1 to 3 are an island, with 2 milliohm in it, on a resistor to ground.
    fn island() -> Equations {
        let mut c = Circuit::new("");
        let [a, b, out] = ["a", "b", "out"].map(|name| c.node(name));
        c.add(Device::new("c1", Kind::Capacitor, &[a, b]).with("c", 1e-6)).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[b, out]).with("r", 2e-3)).unwrap();
        c.add(Device::new("r2", Kind::Resistor, &[out, GROUND]).with("r", 1e12)).unwrap();
        let mut eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
        eq.links = crate::joined::Links::new(&eq.sys, 1e-9, 1e5);
        eq
    }

    /// In a time step the equation of the node that stands for an island is the sum of those of all its
    /// nodes. So it rounds as they do together, to the last bit, and twice that is an error.
    #[test]
    fn the_equation_of_an_island_rounds_as_its_nodes_do_together() {
        let eq = island();
        let nodes = [1, 2, 3];
        let roots: Vec<Unknown> = nodes.into_iter().filter(|&u| !eq.links.stood_for(u).is_empty()).collect();
        assert!(roots.len() == 1 && eq.links.stood_for(roots[0]) == nodes, "{roots:?}");
        let root = roots[0] as usize;

        let (mut v, mut pool) = (eq.values(), Pool::new(1));
        // The capacitor holds the one at 1e-10 V that stands for the others, which are at 30 V.
        let mut x = [0.0, 30.0, 30.0, 30.0];
        x[root] = 1e-10;
        let (drive, known) = ([0.0; 4], [0.0, 3e-5, -7e-5, 1e-5]);
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
        eq.eval(&x, &drive, mode, &mut v, &mut pool);
        let step = Some(Step { alpha: 1e3, known: &known, leftover: 1e-3 });
        for fresh in [false, true] {
            let own = |u: Unknown| eq.rounding_of(u as usize, &x, &drive, &v, 1e3, known[u as usize].abs(), fresh);
            let sum: f64 = nodes.iter().map(|&u| own(u)).sum();
            assert_eq!(eq.rounding(root, &x, &drive, &v, step, fresh).to_bits(), sum.to_bits());
            for u in nodes.into_iter().filter(|&u| u as usize != root) {
                assert_eq!(eq.rounding(u as usize, &x, &drive, &v, step, fresh).to_bits(), own(u).to_bits(), "the others have their own");
            }
            assert_eq!(eq.rounding(root, &x, &drive, &v, None, fresh), eq.rounding_of(root, &x, &drive, &v, 0.0, 0.0, fresh), "at rest it has its own");
            let within = |part: f64| {
                let mut left = [0.0; 4];
                left[root] = part * sum;
                eq.within_rounding(&x, &drive, &v, &left, step, fresh)
            };
            assert!(within(1.0) && !within(1.0 + 1e-12) && !within(-2.0));
        }
    }

    /// The balance as well lets no more pass than that, where nothing else flows.
    #[test]
    fn twice_the_rounding_of_an_island_is_no_balance() {
        let eq = island();
        let root = (1..4).find(|&u| !eq.links.stood_for(u).is_empty()).unwrap() as usize;
        let (mut v, mut pool, x) = (eq.values(), Pool::new(1), [0.0, 30.0, 30.0, 30.0]);
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
        eq.eval(&x, &[0.0; 4], mode, &mut v, &mut pool);
        let known: Vec<f64> = v.charge.iter().map(|q| -1e3 * q).collect();
        let step = Some(Step { alpha: 1e3, known: &known, leftover: 1e-3 });
        let sum = eq.rounding(root, &x, &[0.0; 4], &v, step, true);
        assert!(sum > 100.0 * eq.least_current[root], "{sum:e} A");
        let balances = |part: f64| {
            let mut left = [0.0; 4];
            left[root] = part * sum;
            eq.balances(&x, &[0.0; 4], &v, &left, step, true, 1e-3, |_| false)
        };
        assert!(balances(1.0) && !balances(2.0));
    }

    /// What is written out for the patterns of the kits moves the charges as the general way does, to the
    /// last bit. It leaves out what stores nothing, and a movement without end must show all the same: the
    /// general way takes 0 F times that for no number.
    #[test]
    fn movements_written_out_are_those_of_the_general_way() {
        let (mut eq, mut general) = (all_devices(), all_devices());
        let n = eq.len();
        assert!(eq.flat.is_none(), "these are too many for the lists");
        general.compiled.iter_mut().for_each(|c| c.fixed = Fixed::No);
        let nodes: Vec<usize> = eq.nodes().collect();
        let mut hidden = 0;
        for threads in [1, 4] {
            let (mut v, mut pool) = (eq.values(), Pool::new(threads));
            let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 1e-12 };
            let x: Vec<f64> = (0..n).map(|u| if u == 0 { 0.0 } else { (u as f64).sin() }).collect();
            eq.eval(&x, &vec![0.0; n], mode, &mut v, &mut pool);
            let z: Vec<f64> = (0..n).map(|u| if u == 0 { 0.0 } else { 1e-3 * (3.0 * u as f64).cos() }).collect();
            let mut stored = |eq: &mut Equations, z: &[f64]| {
                let mut out = vec![0.0; n];
                eq.store(&mut v, z, &mut out, &mut pool);
                out
            };
            for (place, bad) in nodes.iter().flat_map(|&u| [0.0, f64::INFINITY, f64::NAN].map(|bad| (u, bad))) {
                let mut z = z.clone();
                z[place] = if bad == 0.0 { -0.0 } else { bad };
                let (found, right) = (stored(&mut eq, &z), stored(&mut general, &z));
                hidden += (right.iter().filter(|q| q.is_nan()).count() > 0) as usize;
                for u in 0..n {
                    assert!(found[u].to_bits() == right[u].to_bits() || found[u].is_nan() && right[u].is_nan(), "{u}, {bad} at {place}");
                }
            }
        }
        assert!(hidden > nodes.len());
    }

    /// The lists of a small circuit give the numbers of the general way: with charges from zero and
    /// from another point, with movements, and with something that is no number in them.
    #[test]
    fn the_lists_of_a_small_circuit_change_no_number() {
        let mut c = Circuit::new("");
        let mut card = Params::default();
        [("is", 1e-14), ("cjo", 2e-12), ("tt", 1e-9), ("rs", 2.0)].iter().for_each(|(name, value)| card.set(name, *value));
        let diode = c.add_model(ModelCard { name: "dm".into(), kind: ModelKind::D, params: card });
        let mut card = Params::default();
        [("ron", 0.1), ("roff", 1e6), ("vt", 0.5)].iter().for_each(|(name, value)| card.set(name, *value));
        let switch = c.add_model(ModelCard { name: "sm".into(), kind: ModelKind::Sw, params: card });
        let node: Vec<_> = ["a", "b", "c", "d"].iter().map(|n| c.node(n)).collect();
        for (k, w) in node.windows(2).enumerate() {
            c.add(Device::new(format!("d{k}"), Kind::Diode, &[w[0], w[1]]).with_model(diode)).unwrap();
            c.add(Device::new(format!("r{k}"), Kind::Resistor, &[w[1], GROUND]).with("r", 10.0 + k as f64)).unwrap();
            c.add(Device::new(format!("c{k}"), Kind::Capacitor, &[w[0], w[1]]).with("c", 1e-12 * (1.0 + k as f64))).unwrap();
            c.add(Device::new(format!("l{k}"), Kind::Inductor, &[w[0], GROUND]).with("l", 1e-6 * (1.0 + k as f64))).unwrap();
        }
        c.add(Device::new("s", Kind::Switch, &[node[0], node[2], node[3], GROUND]).with_model(switch)).unwrap();
        let mut eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
        assert!(eq.flat.is_some());
        let mut pool = Pool::new(1);
        let n = eq.len();
        let at = |k: usize| -> Vec<f64> { (0..n).map(|u| if u == 0 { 0.0 } else { ((u * 7 + k * 5) % 11) as f64 * 0.09 - 0.3 }).collect() };
        let drive: Vec<f64> = at(3).iter().map(|x| 1e-3 * x).collect();
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
        let mut results = [Vec::new(), Vec::new()];
        for results in &mut results {
            for differences in [false, true] {
                eq.count_from_points(differences);
                let mut v = eq.values();
                eq.eval(&at(0), &drive, mode, &mut v, &mut pool);
                let (mut one, mut two) = (at(4), at(5));
                eq.count_from(&at(0), &at(0), &mut v.q, &mut [&mut one, &mut two]);
                eq.eval(&at(1), &drive, mode, &mut v, &mut pool);
                results.extend([one, two, v.current.clone(), v.charge.clone(), v.slopes.g.clone(), v.slopes.c.clone()]);
                for z in [at(2), at(2).iter().map(|x| if *x > 0.4 { f64::INFINITY } else { *x }).collect()] {
                    let (mut after, mut stored) = (vec![1.0; n], vec![1.0; n]);
                    eq.charges_after(&mut v, &z, &mut after, &mut pool);
                    eq.store(&mut v, &z, &mut stored, &mut pool);
                    results.extend([after, stored]);
                }
            }
            eq.flat = None;
        }
        for (k, (a, b)) in results[0].iter().zip(&results[1]).enumerate() {
            let same = a.iter().zip(b).skip(1).all(|(a, b)| a == b || a.is_nan() && b.is_nan());
            assert!(same, "result {k}: {a:?} {b:?}");
        }
        assert!(results[0].iter().any(|r| r.iter().any(|x| x.is_nan())));
    }
}
