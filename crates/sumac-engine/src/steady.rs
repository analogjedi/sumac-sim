/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What becomes of a DC solution in which something is left over: a current into an island,
//! or a voltage across a coil without resistance. There is no steady state then, but there
//! is a start for a transient analysis. See [`crate::open`].

use crate::equations::{Hold, Mode, Values, Way};
use crate::op::{tolerance, Dc, Leftovers};
use crate::open::{held, linear_conductances, Law, Names, Open, Remark, Rise, Topic};
use crate::solver::{describe, Solver};
use crate::{Core, Error, Simulator, Stats};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId};
use sumac_device::{Limiting, Unknown, UnknownKind};

/// What a DC solution is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// The steady state itself.
    Rest,
    /// Small signals around it.
    SmallSignals,
    /// The start of a transient analysis, which takes what waveforms say at time 0.
    Transient,
}

impl Simulator {
    /// Why there will not be a solution with these nodes held, or another solver if they
    /// call for other laws than usual. With `hold_ics` they are those of the initial conditions.
    pub(crate) fn solver_for(&self, hold: &[(NodeId, f64)], hold_ics: bool) -> Result<Option<Dc>, Error> {
        if let Some(e) = &self.open.refused {
            return Err(e.clone());
        }
        if !hold_ics || self.circuit.ics.is_empty() || !self.open.found() {
            return self.open.unsolved.clone().map_or(Ok(None), Err);
        }
        let sys = &self.core.eq.sys;
        let laws = self.open.laws(sys, &self.circuit, &held(hold), &linear_conductances(sys))?;
        Ok(Some(Dc::with(&self.core.eq, laws, &self.circuit.integrals)))
    }

    /// What the user may want to know but need not: which voltages and currents the
    /// charges or fluxes have decided about, because no direct current does.
    pub fn remarks(&self) -> &[Remark] {
        &self.core.remarks
    }

    /// Like [`Simulator::op`], but around which small signals are looked at: a circuit in
    /// which something rises for ever has no operating point, and small signals all the
    /// same if no device notices.
    pub fn small_signal_point(&mut self) -> Result<&[f64], Error> {
        self.solve_dc(Purpose::SmallSignals)?;
        Ok(&self.x)
    }
}

impl Simulator {
    /// A source that is zero may stand between ground and what nothing links with it. As the
    /// input of a noise analysis it has a gain, and that is infinite.
    pub(crate) fn accepts_noise_input(&self, input: DeviceId) -> Result<(), Error> {
        let is_input = |k: &&u32| self.core.eq.sys.sources[**k as usize].device == input;
        match self.open.ties.iter().find_map(|t| Some((t, t.sources.iter().find(is_input)?))) {
            Some((tie, &k)) => Err(Names::new(&self.core.eq.sys, &self.circuit).feeds_tied(k, tie)),
            None => Ok(()),
        }
    }
}

/// What the integrals over time have to do with a DC solution. It holds at its start each that
/// does not come to rest, and takes what flows into it.
impl Simulator {
    /// Say where the integrals are that have come to rest, because nobody has written that down,
    /// and which part of a loop has not. `hold` has the nodes that are held, and into those of
    /// `moving` something flows.
    pub(crate) fn tell_where_loops_rest(&mut self, purpose: Purpose, hold: &[(NodeId, f64)], moving: &[NodeId]) {
        let loops = if purpose == Purpose::Transient { &self.loops_started } else { &self.loops };
        let is_held = |u: &NodeId| hold.iter().any(|h| h.0 == *u);
        let (mut names, mut levels) = (Vec::new(), Vec::new());
        for &u in loops.iter().flatten().filter(|u| !is_held(u)) {
            names.push(describe(&self.core.eq.sys, u));
            levels.push([self.x[u as usize]; 2]);
        }
        if !names.is_empty() {
            Remark { topic: Topic::Settled, names, levels, devices: Vec::new() }.join(&mut self.core.remarks);
        }
        // Those of `moving` that are part of a loop, in the order of the netlist.
        let restless: Vec<NodeId> = moving.iter().copied().filter(|u| loops.iter().flatten().any(|l| l == u)).collect();
        match purpose {
            _ if restless.is_empty() => {}
            Purpose::Rest => {
                let names = restless.iter().map(|&u| describe(&self.core.eq.sys, u)).collect();
                Remark { topic: Topic::Restless, names, levels: Vec::new(), devices: Vec::new() }.join(&mut self.core.remarks);
            }
            // A note and no warning: a converter that switches has no such place.
            Purpose::Transient => {
                let (names, at) = (self.integrals_named(&restless), self.x[restless[0] as usize]);
                self.core.notes.push(format!(
                    "the transient analysis starts with {names}, an integral over time in a loop, at {at} V: no place was \
                     found at which the loop rests"
                ));
            }
            // See `look_at_the_integrals`.
            Purpose::SmallSignals => {}
        }
    }

    /// Whether something flows into an integral at the DC solution.
    fn moves(&self, n: NodeId) -> bool {
        self.dc.values.current[n as usize].abs() > self.core.opt.abstol
    }

    /// The slopes of a device that is not linear are those at the operating point. If an integral
    /// moves on from there, that is not the state in which the circuit will be, and nothing in the
    /// numbers shows it.
    pub(crate) fn look_at_the_integrals(&mut self) {
        let moving: Vec<NodeId> = self.kept.iter().map(|h| h.0).filter(|&n| self.moves(n)).collect();
        if moving.is_empty() || self.circuit.devices.iter().all(is_linear) {
            return;
        }
        let names = self.integrals_named(&moving);
        self.core.warnings.push(format!(
            "{names}, an integral over time, is held at its start, and what it integrates is not 0: the circuit does not rest \
             at this operating point, and these are small signals around it. An integral in a loop goes to where the loop rests, \
             if there is such a place and the integral has no start of its own, as in idt(x, ic)"
        ));
    }

    /// The slope of a DC sweep does not see a loop through an integral at all.
    pub(crate) fn look_at_held_integrals(&mut self, analysis: &str) {
        if !self.kept.is_empty() {
            let names = self.integrals_named(&self.kept.iter().map(|h| h.0).collect::<Vec<_>>());
            self.core.notes.push(format!(
                "{analysis}: {names}, an integral over time, is held at its start, so a loop through it is open here, as in .dc"
            ));
        }
    }

    fn integrals_named(&self, nodes: &[NodeId]) -> String {
        let more = if nodes.len() > 1 { format!(" (with {} more)", nodes.len() - 1) } else { String::new() };
        describe(&self.core.eq.sys, nodes[0]) + &more
    }
}

/// What to say when integral `u` cannot be held at its start, because nothing decides about the
/// nodes in `open` then.
pub(crate) fn undecided(circuit: &Circuit, hold: &[(NodeId, f64)], u: NodeId, open: &[String]) -> Error {
    let (name, open) = (circuit.node_name(u), open.join(", "));
    let at = hold.iter().find(|h| h.0 == u).map_or(0.0, |h| h.1);
    Error::Request(format!(
        "cannot hold v({name}), an integral over time, at {at} V: nothing decides about {open} then. A transient analysis can \
         start with uic, or with that node in .ic as well. Without a start of its own the integral is where its loop rests"
    ))
}

/// Whether the slopes of a device are the same at every operating point. A kind that is not in these
/// lists counts as one whose slopes are not: whoever adds one and forgets this place gets a warning too
/// many, and not one too few.
pub(crate) fn is_linear(d: &Device) -> bool {
    match d.kind {
        Kind::Resistor | Kind::Capacitor | Kind::Inductor | Kind::Mutual | Kind::VSource | Kind::ISource => true,
        Kind::Vcvs | Kind::Vccs | Kind::Cccs | Kind::Ccvs => true,
        Kind::BehavioralV | Kind::BehavioralI | Kind::BehavioralQ => d.behavior.as_ref().is_some_and(|b| b.program.is_linear()),
        _ => false,
    }
}

/// A state in which something moves for ever.
struct Movement {
    x: Vec<f64>,
    drive: Vec<f64>,
    /// What is left over in each law.
    left: Leftovers,
    /// The factors of the time, of its square, and so on, for each unknown.
    motion: Vec<Vec<f64>>,
    /// What the charges and fluxes in each equation take.
    taken: Vec<f64>,
}

impl Movement {
    /// See [`Dc::start_moving`].
    fn find(
        core: &mut Core,
        dc: &mut Dc,
        all_along: bool,
        drive: &[f64],
        source: &[f64],
        left: &Leftovers,
        x: &[f64],
    ) -> Result<Movement, Error> {
        let (mut x, mut drive, mut left) = (x.to_vec(), drive.to_vec(), left.clone());
        let motion = dc.start_moving(core, all_along, &mut drive, source, &mut left, &mut x)?;
        let taken = motion.first().map_or(Vec::new(), |speed| dc.taken(&core.eq, speed));
        Ok(Movement { x, drive, left, motion, taken })
    }

    fn has_stopped(&self) -> bool {
        self.left.iter().all(|l| *l == 0.0)
    }
}

/// Take the start `x` of a movement to the first moment at which everything moves. What
/// stores keeps its charge or flux, and the rest follows at once: beside a coil whose current
/// grows, an open one that is coupled to it has a voltage from the beginning. And where
/// nothing but coils can take up a current, they carry it from then on.
///
/// Returns how fast the charges and fluxes change. Or nothing, where the derivatives at the
/// start do not tell where the rest goes: [`Stepper::begin`] follows it there.
///
/// [`Stepper::begin`]: crate::tran::Stepper::begin
pub(crate) fn begin_moving(core: &mut Core, max_step: f64, x: &mut [f64]) -> Option<Vec<f64>> {
    // The shorter the steps are, the less the circuit does meanwhile. The shortest that
    // rounding leaves something of are the best.
    let parts = [1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2];
    parts.into_iter().find_map(|part| first_moment(core, part * max_step, x))
}

/// Take a few equal steps from `x`, and go back to time 0 by what has flowed in them.
fn first_moment(core: &mut Core, step: f64, x: &mut [f64]) -> Option<Vec<f64>> {
    let Core { eq, opt, drive, pool, stats, .. } = core;
    let (n, mut v, mut solver, mut b) = (eq.len(), eq.values(), Solver::new(&eq.pattern), vec![0.0; eq.len()]);
    drive.at(0.0, &mut b);
    let start = x.to_vec();
    let mut evaluate = |x: &[f64], v: &mut Values, stats: &mut Stats| {
        let (hold, limiting, gmin) = (Hold::None, Limiting::Adopt, opt.gmin);
        eq.eval(x, &b, Mode { time: 0.0, charges: true, way: Way::From(&start), derivatives: true, sums: true, limiting, hold, gmin }, v, pool);
        stats.evaluations += 1;
    };
    evaluate(x, &mut v, stats);
    let charge = v.charge.clone();
    for (a, (g, c)) in solver.a.iter_mut().zip(v.slopes.g.iter().zip(&v.slopes.c)) {
        *a = g + c / step;
    }
    solver.factor(&eq.pattern).ok()?;
    let mut solve = |mut d: Vec<f64>, stats: &mut Stats| {
        d[0] = 0.0;
        solver.solve(&mut d[1..], stats).ok().map(|()| d)
    };
    let is_node = |u: &usize| eq.sys.kind(*u as Unknown) == UnknownKind::Voltage;
    let noticed = |u: usize, d: f64, x: &[f64]| d.abs() > tolerance(eq, opt, u, x[u].abs());

    // The currents of sources follow from the rest, and are as rough as the steps are short.
    let mut stores = vec![false; n];
    eq.sys.stamps.iter().filter(|s| s.row == s.col && s.c != 0.0).for_each(|s| stores[s.row as usize] = true);
    // Charges and fluxes that have to move in no time do so in the first step, and what is
    // left of the voltages which that takes is gone after some more. Then all changes evenly.
    let (mut now, mut before, mut flowed) = (x.to_vec(), vec![0.0; n], vec![0.0; n]);
    for steps in 1..=8 {
        let then = v.current.clone();
        let change = solve(then.iter().map(|i| -i).collect(), stats)?;
        now.iter_mut().zip(&change).for_each(|(x, d)| *x += d);
        evaluate(&now, &mut v, stats);
        flowed.iter_mut().zip(&v.current).for_each(|(sum, i)| *sum += i);
        if steps > 2 && !(1..n).filter(is_node).any(|u| noticed(u, change[u] - before[u], &now)) {
            // Has some device not gone along with its derivatives?
            let wrong = solve((0..n).map(|u| flowed[u] + (v.charge[u] - charge[u]) / step).collect(), stats)?;
            if (1..n).filter(|u| is_node(u) || stores[*u]).any(|u| noticed(u, wrong[u], &now)) {
                return None;
            }
            // Currents that change evenly were those before by as much more in each step.
            let (all, more) = (f64::from(steps), 0.5 * f64::from(steps * (steps + 1)));
            let back = solve(v.current.iter().zip(&then).map(|(i, then)| all * i - more * (i - then)).collect(), stats)?;
            now.iter_mut().zip(&back).for_each(|(x, d)| *x += d);
            evaluate(&now, &mut v, stats);
            x.copy_from_slice(&now);
            return Some(v.current.iter().map(|i| -i).collect());
        }
        before = change;
    }
    None
}

/// What independent sources alone leave over is there whatever the solution is. Then an
/// operating point is not worth looking for.
pub(crate) fn may_rest(core: &Core, circuit: &Circuit, dc: &Dc, purpose: Purpose) -> Result<(), Error> {
    let Some(laws) = dc.laws.as_ref().filter(|_| purpose == Purpose::Rest) else { return Ok(()) };
    let source = core.drive.values(None);
    match laws.all.iter().find_map(|b| Some((&b.law, b.left_by_sources(&source).filter(|l| *l != 0.0)?))) {
        Some((law, left)) => {
            let names = Names::new(&core.eq.sys, circuit).without(&source);
            Err(names.no_steady_state(&Rise { law, left, taken: &[], motion: &[] }))
        }
        None => Ok(()),
    }
}

/// Look at the solution `x` of the DC equations with `drive`, and bring it to a start if it
/// is no steady state. Returns whether something moves from there.
pub(crate) fn settle(
    core: &mut Core,
    circuit: &Circuit,
    open: &Open,
    dc: &mut Dc,
    purpose: Purpose,
    drive: &mut [f64],
    x: &mut Vec<f64>,
) -> Result<bool, Error> {
    if open.ties.is_empty() && dc.laws.is_none() {
        return Ok(false);
    }
    let source = core.drive.values((purpose == Purpose::Transient).then_some(0.0));
    for t in &open.ties {
        if let Some(&k) = t.sources.iter().find(|&&k| source[k as usize] != 0.0) {
            return Err(Names::new(&core.eq.sys, circuit).feeds_tied(k, t));
        }
    }
    let mut left = dc.leftovers(core, drive, &source, &[], x)?;
    let mut moves = left.iter().any(|l| *l != 0.0);
    let mut said = core.remarks.iter().filter(|r| !matches!(r.topic, Topic::Settled | Topic::Restless)).peekable();
    if purpose == Purpose::Rest && !moves && said.peek().is_some() && said.all(|r| r.levels.is_empty()) {
        // Every point of a sweep says the same.
        return Ok(false);
    }
    let (mut motion, mut taken, mut lost) = (Vec::new(), Vec::new(), false);
    if moves {
        // The words are about what goes on for ever, once all that can settle has settled,
        // and so are small signals. A transient analysis starts before that. The two differ
        // only if the rest of the circuit feeds what moves.
        let at_start = |core: &mut Core, dc: &mut Dc| Movement::find(core, dc, false, drive, &source, &left, x);
        let (words, state) = match purpose {
            Purpose::Transient if !dc.is_fed() => (None, Some(at_start(core, dc)?)),
            _ => match (Movement::find(core, dc, true, drive, &source, &left, x), purpose) {
                (later, Purpose::Transient) if !later.as_ref().is_ok_and(Movement::has_stopped) => {
                    (later.ok(), Some(at_start(core, dc)?))
                }
                (Err(_), _) => {
                    lost = true;
                    (None, at_start(core, dc).ok())
                }
                (Ok(later), _) => (None, Some(later)),
            },
        };
        if let Some(m) = &state {
            moves = !m.has_stopped();
            drive.copy_from_slice(&m.drive);
            x.clone_from(&m.x);
        }
        if let Some(m) = words.or(state) {
            (left, motion, taken) = (m.left, m.motion, m.taken);
        }
    }
    let names = Names::new(&core.eq.sys, circuit).without(&source);
    let laws = dc.laws.iter().flat_map(|l| &l.all).map(|b| &b.law).zip(left.iter().copied());
    let (moving, resting): (Vec<_>, Vec<_>) = laws.partition(|l| l.1 != 0.0);
    let rise = |(law, left)| Rise { law, left, taken: &taken, motion: &motion };
    let moving: Vec<Rise<'_>> = moving.into_iter().map(rise).collect();
    if let Some(rise) = moving.first() {
        let noticed = || lost || motion.iter().any(|x| dc.notices(&core.eq, circuit, x));
        if purpose == Purpose::Rest || purpose == Purpose::SmallSignals && noticed() {
            return Err(names.no_steady_state(rise));
        }
    }
    let resting: Vec<&Law> = resting.into_iter().map(|l| l.0).collect();
    let warning = moves.then(|| names.starts_moving(&moving, purpose));
    let remarks = names.remarks(&resting, &open.ties, x);
    core.warnings.extend(warning);
    remarks.into_iter().for_each(|r| r.join(&mut core.remarks));
    Ok(moves)
}
