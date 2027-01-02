/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A `.control` block, carried out on a design.
//!
//! The language is in the crate `sumac-script`. Here are the circuit behind it, with all that
//! the block has changed, and the files that it may write.

use crate::after::{self, kind, After};
use crate::outcome::{Line, Rules, Step};
use crate::raw::{self, Format};
use crate::signals::{current_name, internal_signal};
use crate::{builders, same_file, Control, Design, Error, ErrorKind, Mark, Memory, Plot, PlotInfo, Report, Run, Signal, Unit};
use sumac_circuit::{Analysis, Circuit, DeviceId, Kind as Element, Save};
use sumac_engine::Simulator;
use sumac_netlist::{number, takes_a_meter};
use sumac_post::{Kind, Problem, Row, Values, Vector};
use sumac_script::{Host, Made, Ran, Said, Sheet};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

/// How many devices a name with a variable in it, `@m{$k}[id]`, may stand for. All of them are
/// recorded, a row of numbers each: a table of a thousand is more than anybody reads.
const MOST_MEANT: usize = 1000;

/// Whether the deck has a block.
pub fn wanted(design: &Design) -> bool {
    design.deck().is_some_and(|deck| !deck.block().is_empty())
}

/// Says that a call which runs the cards alone has left a block out.
pub fn tell_not_run(design: &Design, warnings: &mut Vec<String>) {
    if let Some(l) = design.deck().and_then(|deck| deck.block().first()) {
        warnings.push(format!("{}:{}: the '.control' block is not carried out by this call: 'simulate' does that", l.file.display(), l.line));
    }
}

/// Carry the block out, and after it the cards. `design` has the values of the step.
pub fn block(design: &Design, rules: &Rules, control: &mut Control<'_>) -> Step {
    let written = design.deck().map_or(&[][..], |deck| deck.block());
    let lines: Vec<_> = written
        .iter()
        .map(|l| sumac_script::Line { place: format!("{}:{}", l.file.display(), l.line), text: l.text.clone() })
        .collect();
    let mut warnings = Vec::new();
    let script = match sumac_script::read(&lines, &mut |w| warnings.push(w)) {
        Ok(script) => script,
        Err(p) => return Step { error: Some(Error::new(ErrorKind::Netlist, p.message).after(&warnings)), ..Step::default() },
    };
    let mut output = Vec::new();
    let mut listener = control.line.take();
    let mut session = Session {
        design,
        now: design.clone(),
        rules,
        control: &mut *control,
        run: Run { inputs: design.inputs().clone(), ..Run::default() },
        origins: Vec::new(),
        params: Vec::new(),
        waiting: Vec::new(),
        seed: None,
        resets: 0,
        quantities: Vec::new(),
        words: None,
        metered: Vec::new(),
        currents: design.deck().is_some_and(|d| d.saves_currents()),
        left: HashMap::new(),
        done: None,
        first: OnceCell::new(),
        circuit: OnceCell::new(),
        fault: OnceCell::new(),
        files: Vec::new(),
    };
    session.quantities = session.meant(script.quantities());
    session.find_metered();
    session.record();
    let ended = sumac_script::run(&script, &mut session, rules.loop_limit, &mut |said| {
        let line = match said {
            Said::Output(text) => Line { error: false, text: text.into() },
            Said::Error(text) => Line { error: true, text: text.into() },
        };
        if let Some(each) = &mut listener {
            each(&line);
        }
        output.push(line);
    });
    let Session { mut run, origins, done, files, fault, .. } = session;
    // The block ended because of it.
    let fault = fault.into_inner().flatten().filter(|e| ended.stopped.as_ref() == Some(&e.to_string()));
    control.line = listener;

    warnings.append(&mut run.warnings);
    for told in fault.iter().flat_map(|e| e.warnings.clone()).chain(ended.told) {
        // A sentence of the reader and one of a command may be the same.
        if !warnings.contains(&told) {
            warnings.push(told);
        }
    }
    run.warnings = warnings;
    let mut names = Vec::new();
    let mut shown = ended.shown;
    for (at, plot) in ended.plots.iter().enumerate() {
        let analysis = plot.origin.map(|k| origins[k]).unwrap_or_else(|| {
            run.stats.analyses.push(Report {
                analysis: made_by(plot.kind),
                seconds: 0.0,
                points: 0,
                work: Default::default(),
                numeric: Default::default(),
                numeric_asked: None,
                preset: Default::default(),
                preset_asked: None,
                fast_oscillator_phase_rad: None,
                undrawn_sources: false,
                source_charges: Vec::new(),
                error: None,
            });
            run.stats.analyses.len() - 1
        });
        for (k, sheet) in plot.sheets(design.title()).into_iter().enumerate() {
            // Single numbers beside the waveforms of `tran1` are `tran1[1]`.
            let length = sheet.vectors.first().map_or(0, |v| v.values.len());
            names.push(if k == 0 { plot.name.clone() } else { format!("{}[{length}]", plot.name) });
            run.plot_analysis.push(analysis);
            run.plots.push(from_sheet(&sheet));
        }
        if at + 1 == ended.shown.plots {
            shown.plots = names.len();
        }
    }
    let error = if control.cancel().is_requested() {
        Some(Error::from(sumac_engine::Error::Cancelled))
    } else if let Some(why) = ended.stopped {
        Some(fault.unwrap_or_else(|| Error::new(ErrorKind::Netlist, why)))
    } else if ended.failed > 0 {
        let commands = if ended.failed == 1 { "command" } else { "commands" };
        // Which is worth telling apart: a mistake in the deck, or an analysis that failed.
        let kind = run.error().map_or(ErrorKind::Netlist, |e| e.kind);
        // Whoever does not read the lines is told where to look.
        let first = output.iter().find(|l| l.error).and_then(|l| Some(l.text.split_once(": ")?.0));
        let place = match (first, ended.failed) {
            (Some(place), 1) => format!(" ({place})"),
            (Some(place), _) => format!(" (the first: {place})"),
            (None, _) => String::new(),
        };
        Some(Error::new(kind, format!("{} {commands} of the block failed{place}", ended.failed)))
    } else {
        ended.rest.map(|p| Error::new(run.error().map_or(ErrorKind::Netlist, |e| e.kind), p.message))
    };
    let cards = done.map(|d| d.after).unwrap_or_default();
    Step {
        names,
        shown,
        measured: ended.measured,
        tables: [ended.tables, cards.tables].concat(),
        fourier: [ended.fourier, cards.fourier].concat(),
        output,
        quit: ended.quit,
        error,
        files,
        run: Some(run),
        ..Step::default()
    }
}

/// What a plot without an analysis came from.
fn made_by(kind: Kind) -> &'static str {
    match kind {
        Kind::Spectrum => "fft",
        Kind::Tran => "linearize",
        _ => "block",
    }
}

/// The circuit behind a block.
struct Session<'a, 'c> {
    /// As the block found it; `reset` goes back to it.
    design: &'a Design,
    /// The same with what the block has changed.
    now: Design,
    rules: &'a Rules,
    control: &'a mut Control<'c>,
    /// The cost, the warnings, the remarks and the notes of all analyses. The plots are with the block.
    run: Run,
    /// For each plot that was handed over, the analysis it came from.
    origins: Vec<usize>,
    /// What `alterparam` said and a `reset` has put in force, and what still waits for one.
    params: Vec<(String, f64)>,
    waiting: Vec<(String, f64)>,
    /// What `setseed` said, and how many resets came after it.
    seed: Option<u64>,
    resets: u64,
    /// The values of devices and models that the block names, `@m1[id]`.
    quantities: Vec<String>,
    /// What to record, if `save` was there: the words of the `.save` cards and its own.
    words: Option<Vec<String>>,
    metered: Vec<Metered>,
    /// `savecurrents`: the currents that the block names are recorded whole.
    currents: bool,
    /// The values that the last analysis left in a device, by its name and that of the value.
    left: HashMap<(String, String), f64>,
    /// What the last `run` gave, as long as nothing was changed after it.
    done: Option<Done>,
    /// The circuit as the block found it, for names, which nothing changes.
    first: OnceCell<Option<Circuit>>,
    /// The circuit as it is now, for a value that the block asks for.
    circuit: OnceCell<Option<Circuit>>,
    /// Why no circuit comes of the deck, once somebody has asked.
    fault: OnceCell<Option<Error>>,
    /// The files that the block has begun.
    files: Vec<PathBuf>,
}

/// The current of a device that does not report it, `@r1[i]`. The reader of the netlist puts a
/// source of 0 V in front of the device, which is no part of what the block has asked for.
struct Metered {
    device: DeviceId,
    /// Its name as the netlist has it, and the one that the block gives to the current.
    path: String,
    name: String,
    /// The signal of that source, and of the node behind it.
    current: String,
    node: String,
}

/// What came of the cards.
struct Done {
    after: After,
    /// The plots, by the order in which they were handed over.
    plots: std::ops::Range<usize>,
}

fn problem(e: Error) -> Problem {
    let text = e.to_string();
    // A mistake that no line of the netlist has made, `deck.cir:0: `, is that of the command,
    // whose own line is put in front.
    let bare = text.split_once(":0: ").filter(|(file, _)| !file.contains(": "));
    Problem::new(bare.map_or(text.as_str(), |b| b.1))
}

impl Session<'_, '_> {
    /// Something is different from now on.
    fn changed(&mut self) {
        self.done = None;
        self.circuit = OnceCell::new();
    }

    /// Changes the design, unless no circuit can be worked out from it then: the command is
    /// refused, and what follows runs as if it were not there.
    fn change(&mut self, change: impl FnOnce(&mut Design) -> Result<(), Error>) -> Result<(), Problem> {
        let mut trial = self.now.clone();
        let circuit = change(&mut trial).and_then(|()| trial.circuit()).map_err(problem)?;
        self.changed();
        self.now = trial;
        self.circuit = OnceCell::from(Some(circuit));
        Ok(())
    }

    fn noticed<'w>(&mut self, warnings: impl IntoIterator<Item = &'w String>) {
        for w in warnings {
            if !self.run.warnings.contains(w) {
                self.run.warnings.push(w.clone());
            }
        }
    }

    /// Runs the analyses of a circuit and hands their plots over.
    fn simulate(&mut self, circuit: Result<Circuit, Error>, started: Instant) -> (Ran, Option<(Circuit, Run)>) {
        let mut circuit = match circuit {
            Ok(circuit) => circuit,
            Err(e) => return (self.no_run(e), None),
        };
        let asked = self.ask_for_quantities(&mut circuit);
        let mut memory = Memory::default();
        let mut run = match self.now.run_circuit(&circuit, started, &mut memory, self.control) {
            Ok(run) => run,
            Err(e) => return (self.no_run(e), None),
        };
        run.plots = memory.plots;
        // ngspice adds nothing up over a single frequency, and the spectrum stays the current plot.
        let sum = |k: &usize| kind(&run.plots[*k].info) == Kind::NoiseTotal && run.plots[k - 1].points() == 1;
        if let Some(k) = (1..run.plots.len()).find(sum) {
            run.plots.remove(k);
            run.plot_analysis.remove(k);
        }
        let own = |w: &String| self.metered.iter().any(|m| w.contains(&format!("the current for '{}' is", m.name)));
        let warnings: Vec<String> = std::mem::take(&mut run.warnings).into_iter().filter(|w| !own(w)).collect();
        self.noticed(&warnings);
        // The same analysis in a loop says the same.
        for note in std::mem::take(&mut run.notes) {
            if !self.run.notes.contains(&note) {
                self.run.notes.push(note);
            }
        }
        // One for each topic, about all analyses of the block together.
        std::mem::take(&mut run.remarks).into_iter().for_each(|r| r.join(&mut self.run.remarks));
        self.left.clear();
        for plot in &mut run.plots {
            self.set_apart(plot, &asked);
        }
        let first = self.run.stats.analyses.len();
        let stats = &mut self.run.stats;
        stats.elaborate_s += run.stats.elaborate_s;
        (stats.devices, stats.unknowns, stats.matrix_nonzeros) = (run.stats.devices, run.stats.unknowns, run.stats.matrix_nonzeros);
        stats.analyses.append(&mut run.stats.analyses.clone());
        self.origins.extend(run.plot_analysis.iter().map(|a| a + first));
        let made = run.plots.iter().zip(&run.plot_analysis).map(|(plot, &a)| made(plot, &circuit.analyses[a])).collect();
        let failed = run.error().cloned().map(problem);
        (Ran { made, failed, ..Ran::default() }, Some((circuit, run)))
    }

    /// An analysis that could not begin.
    fn no_run(&mut self, e: Error) -> Ran {
        self.noticed(&e.warnings);
        Ran { failed: Some(problem(e)), ..Ran::default() }
    }

    /// The names with every device in the place of a `*`. One that could stand for very many is
    /// left out: whoever asks for it is told to name it on a card.
    fn meant(&self, names: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in names {
            let Some((pattern, what)) = parts(name).filter(|p| p.0.contains('*')) else {
                out.push(name.clone());
                continue;
            };
            let Some(circuit) = self.first() else { continue };
            let spelled = |name: &String| {
                let leaf = name.rfind('.').map(|k| name[k + 1..].chars().take(1).collect::<String>());
                [name.clone()].into_iter().chain(leaf.map(|l| format!("{l}.{name}"))).find(|n| fits(n, pattern))
            };
            let found: Vec<String> = circuit.devices.iter().filter_map(|d| spelled(&d.name)).take(MOST_MEANT + 1).collect();
            if found.len() <= MOST_MEANT {
                out.extend(found.iter().map(|d| format!("@{d}[{what}]")));
            }
        }
        let mut seen = HashSet::new();
        out.retain(|n| seen.insert(n.clone()));
        out
    }

    /// Adds to a circuit what the block names of its devices and nobody has saved. Gives the
    /// names, each with its signal.
    fn ask_for_quantities(&self, circuit: &mut Circuit) -> Vec<((String, String), String)> {
        let transient = circuit.analyses.iter().any(|a| matches!(a, Analysis::Tran { .. }));
        let wanted: Vec<(DeviceId, &str)> = self
            .quantities
            .iter()
            .filter_map(|q| {
                let (device, what) = parts(q)?;
                Some((device_named(circuit, device)?, what))
            })
            .filter(|(id, what)| !circuit.saves.contains(&Save::Internal(*id, what.to_string())))
            .collect();
        if wanted.is_empty() || matches!(circuit.analyses[..], [Analysis::Noise { .. } | Analysis::Tf { .. } | Analysis::Sens { .. } | Analysis::Pz { .. }]) {
            return Vec::new();
        }
        // A circuit that cannot be built says so when it is run.
        let Ok(sim) = Simulator::new(circuit.clone(), &builders()) else { return Vec::new() };
        let mut asked = Vec::new();
        for (id, what) in wanted {
            let device = &circuit.devices[id as usize];
            // The charging current is missing in what a junction reports.
            let part = matches!(device.kind, Element::Diode | Element::Bjt) && what.starts_with('i');
            if sim.internal(id, what).is_some() && !(transient && part) {
                asked.push(((device.name.clone(), what.to_string()), internal_signal(&device.name, what).name));
                if circuit.saves.is_empty() {
                    circuit.saves.push(Save::AllNodes);
                }
                circuit.saves.push(Save::Internal(id, what.into()));
            }
        }
        asked
    }

    /// Finds the currents that need a source to measure them.
    fn find_metered(&mut self) {
        let currents: Vec<&String> = self.quantities.iter().filter(|q| parts(q).is_some_and(|p| matches!(p.1, "i" | "current"))).collect();
        if currents.is_empty() {
            return;
        }
        let Some(circuit) = self.first() else { return };
        let one = |name: &String| {
            let id = device_named(circuit, parts(name)?.0)?;
            let device = &circuit.devices[id as usize];
            let (path, leaf) = device.name.split_at(device.name.rfind('.').map_or(0, |k| k + 1));
            takes_a_meter(device.kind, parts(name)?.1).then(|| Metered {
                device: id,
                path: device.name.clone(),
                name: name.clone(),
                current: current_name(&format!("{path}v_{leaf}")),
                node: format!("v({}#in)", device.name),
            })
        };
        self.metered = currents.into_iter().filter_map(one).collect();
    }

    /// The words of `save`, or of the cards if there was none. Empty means everything.
    fn saved(&self) -> Vec<String> {
        self.words.clone().unwrap_or_else(|| self.design.deck().map_or(Vec::new(), |d| d.saved()))
    }

    /// The currents that the block names, if `savecurrents` keeps them.
    fn kept_currents(&self) -> Vec<String> {
        const CURRENTS: [&str; 9] = ["i", "current", "id", "ig", "is", "ib", "ic", "ie", "isub"];
        let named = |q: &&String| self.first().is_some_and(|c| parts(q).is_some_and(|p| CURRENTS.contains(&p.1) && device_named(c, p.0).is_some()));
        if self.currents { self.quantities.iter().filter(named).cloned().collect() } else { Vec::new() }
    }

    /// Tells the design what to record.
    fn record(&mut self) {
        let currents = self.kept_currents();
        if self.words.is_some() || !self.metered.is_empty() || !currents.is_empty() {
            let mut words = self.saved();
            if words.is_empty() {
                words.push("all".into());
            }
            words.extend(self.metered.iter().map(|m| m.name.clone()));
            words.extend(currents);
            self.now.set_saves(Some(words));
        }
    }

    /// Takes out of a plot what nobody has saved. ngspice keeps one number of that, the one at
    /// the end.
    fn set_apart(&mut self, plot: &mut Plot, asked: &[((String, String), String)]) {
        let saved = [self.saved(), self.kept_currents()].concat();
        // Whether the current is saved under the name of its device, `i(r1)` or `r1#branch`.
        let own = |m: &Metered| {
            let device = |w: &String| {
                let name = w.strip_prefix("i(").and_then(|w| w.strip_suffix(')')).or_else(|| w.strip_suffix("#branch"))?;
                device_named(self.first()?, name)
            };
            saved.iter().any(|w| device(w) == Some(m.device))
        };
        let own: Vec<bool> = self.metered.iter().map(own).collect();
        let mut take = |signal: &str| {
            let k = plot.info.signals.iter().position(|s| s.name == signal)?;
            let x = at_the_end(plot, k);
            plot.info.signals.remove(k);
            plot.columns.remove(k);
            x
        };
        for (name, signal) in asked {
            if let Some(x) = take(signal) {
                self.left.insert(name.clone(), x);
            }
        }
        for (m, _) in self.metered.iter().zip(&own).filter(|(m, own)| !**own && !saved.contains(&m.name)) {
            if let Some(x) = take(&m.current) {
                self.left.insert((m.path.clone(), "i".into()), x);
            }
        }
        for m in &self.metered {
            take(&m.node);
        }
        for (m, own) in self.metered.iter().zip(own) {
            let Some(k) = plot.info.signals.iter().position(|s| s.name == m.current) else { continue };
            let name = format!("i({})", m.name);
            if !own {
                plot.info.signals[k].name = name;
            } else if saved.contains(&m.name) {
                plot.info.signals.push(Signal::new(name, plot.info.signals[k].unit));
                plot.columns.push(plot.columns[k].clone());
            } else if let Some(x) = at_the_end(plot, k) {
                self.left.insert((m.path.clone(), "i".into()), x);
            }
        }
        // `@v1[i]` of a device whose current is among the results of its own.
        let there = |q: &String| {
            let (device, _) = parts(q).filter(|p| matches!(p.1, "i" | "current"))?;
            let circuit = self.first()?;
            let path = &circuit.devices[device_named(circuit, device)? as usize].name;
            let k = plot.info.signals.iter().position(|s| s.name == current_name(path))?;
            Some(((path.clone(), "i".to_string()), at_the_end(plot, k)?))
        };
        let there: Vec<_> = self.quantities.iter().filter_map(there).collect();
        for (name, x) in there {
            self.left.entry(name).or_insert(x);
        }
    }

    /// Why nothing can be simulated with the deck as it was read.
    fn fault_of_deck(&self) -> Option<&Error> {
        let build = || {
            let circuit = self.design.circuit()?;
            // A deck may be a block and nothing else.
            if !circuit.devices.is_empty() {
                Simulator::new(circuit, &builders())?;
            }
            Ok(())
        };
        self.fault.get_or_init(|| build().err()).as_ref()
    }

    fn first(&self) -> Option<&Circuit> {
        self.first.get_or_init(|| self.design.circuit().ok()).as_ref()
    }

    fn now(&self) -> Option<&Circuit> {
        self.circuit.get_or_init(|| self.now.circuit().ok()).as_ref()
    }

    /// Where a file of the block may be written.
    fn place(&self, path: &str) -> Result<PathBuf, Problem> {
        let name = Path::new(path);
        let fail = |e: std::io::Error| Problem::new(format!("cannot write '{path}': {e}"));
        if !self.rules.write_outside {
            let whole = if name.is_absolute() { "is a whole path, and a block writes below the working folder" } else { "lies outside the working folder" };
            let outside = || Problem::new(format!("'{path}' {whole}: --write-outside allows it"));
            let inside = name.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
            if !inside || path.starts_with('~') {
                return Err(outside());
            }
            // Such files steer programs, and nobody looks at them.
            if name.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.') && c != Component::CurDir) {
                return Err(Problem::new(format!("'{path}' is a hidden file: --write-outside allows it")));
            }
            let start = std::env::current_dir().and_then(|d| d.canonicalize()).map_err(fail)?;
            let folder = start.join(name).parent().map_or(Ok(start.clone()), Path::canonicalize).map_err(fail)?;
            // A link may lead out, also to where nothing is yet.
            let link = start.join(name).symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
            let target = if link { start.join(name).canonicalize().map_err(|_| outside())? } else { folder.clone() };
            if !folder.starts_with(&start) || !target.starts_with(&start) {
                return Err(outside());
            }
        }
        if name.exists() && !name.is_file() && !self.rules.write_outside {
            return Err(Problem::new(format!("'{path}' is there and is no file")));
        }
        self.run.inputs.check_output(name).map_err(problem)?;
        if self.rules.outputs.iter().any(|o| same_file(o, name)) {
            return Err(Problem::new(format!("'{path}' is a file that this run writes itself at the end, as with --raw")));
        }
        // One file under two names: the other one may lie anywhere.
        #[cfg(unix)]
        if !self.rules.write_outside && name.metadata().is_ok_and(|m| std::os::unix::fs::MetadataExt::nlink(&m) > 1) {
            return Err(Problem::new(format!("'{path}' is there under a second name as well, which may lie outside the working folder: --write-outside allows it")));
        }
        Ok(name.to_path_buf())
    }
}

impl Host for Session<'_, '_> {
    fn title(&self) -> String {
        self.design.title().into()
    }

    fn folder(&self) -> String {
        let file = self.design.deck().and_then(|d| d.files().next());
        let Some(folder) = file.and_then(Path::parent).filter(|f| !f.as_os_str().is_empty()) else { return ".".into() };
        // A block may write to no whole path. So that a deck which was named by one can write
        // beside itself, a folder below the working folder is called by the way from there.
        let below = || {
            let start = std::env::current_dir().and_then(|d| d.canonicalize()).ok()?;
            let way = folder.canonicalize().ok()?.strip_prefix(start).ok()?.to_path_buf();
            Some(if way.as_os_str().is_empty() { ".".into() } else { way })
        };
        let named = if folder.is_absolute() { below() } else { None };
        named.as_deref().unwrap_or(folder).display().to_string()
    }

    fn constants(&self) -> Result<Vec<(String, f64)>, Problem> {
        if !self.design.deck().is_some_and(|d| d.has_constants()) {
            return Ok(Vec::new());
        }
        match self.now() {
            Some(circuit) => Ok(circuit.csparams.clone()),
            None => Err(self.fault().or_else(|| self.now.circuit().err().map(problem)).unwrap_or_else(|| Problem::new("there is no circuit"))),
        }
    }

    fn fault(&self) -> Option<Problem> {
        // What has run once can be built.
        if !self.run.stats.analyses.is_empty() {
            return None;
        }
        self.fault_of_deck().map(|e| problem(e.clone()))
    }

    fn seed(&self) -> u64 {
        self.seed.unwrap_or_else(|| self.now().map_or(0, |c| c.options.seed))
    }

    fn analysis(&mut self, words: &[&str]) -> Ran {
        let started = Instant::now();
        if let Some((name, _)) = self.waiting.first() {
            let message = format!("'alterparam {name}' has no effect before a 'reset', as in ngspice");
            self.noticed([&message]);
        }
        let circuit = self.now.circuit_for(words);
        self.simulate(circuit, started).0
    }

    fn cards(&mut self) -> Ran {
        self.done = None;
        let started = Instant::now();
        let circuit = self.now.circuit();
        if circuit.as_ref().is_ok_and(|c| c.analyses.is_empty()) {
            let why = "'run' runs the analyses that stand as cards, and this deck has none";
            return Ran { failed: Some(Problem::new(why)), ..Ran::default() };
        }
        let first = self.origins.len();
        let (mut ran, found) = self.simulate(circuit, started);
        let Some((circuit, run)) = found else { return ran };
        let mut after = after::cards(&circuit, &run);
        self.noticed(&std::mem::take(&mut after.warnings));
        for (m, plot) in after.measured.drain(..).zip(&after.measured_on) {
            match plot {
                Some(k) => ran.made[*k].measured.push(m),
                None => ran.measured.push(m),
            }
        }
        self.done = Some(Done { after, plots: first..self.origins.len() });
        ran
    }

    fn rest(&mut self, kept: &[usize]) -> Ran {
        let there = |done: &Done| !done.plots.is_empty() && done.plots.clone().all(|k| kept.contains(&k));
        if self.done.as_ref().is_some_and(there) || self.now().is_some_and(|c| c.analyses.is_empty()) {
            return Ran::default();
        }
        self.cards()
    }

    fn quantity(&self, name: &str) -> Option<f64> {
        let (name, what) = parts(name)?;
        let circuit = self.now()?;
        let Some(id) = device_named(circuit, name) else {
            return circuit.models.iter().find(|m| m.name.eq_ignore_ascii_case(name))?.params.get(what);
        };
        let left = |what: &str| self.left.get(&(circuit.devices[id as usize].name.clone(), what.into())).copied();
        // The current of a device that does not report it has two names.
        left(what).or_else(|| if what == "current" { left("i") } else { None }).or_else(|| parameter_of(circuit, id, what))
    }

    fn alter(&mut self, target: &str, value: f64) -> Result<(), Problem> {
        self.change(|design| design.alter(target, value))
    }

    fn alter_model(&mut self, name: &str, parameter: &str, value: f64) -> Result<(), Problem> {
        // A device stands for the model card it uses.
        let model = self.first().and_then(|c| {
            let device = &c.devices[device_named(c, name)? as usize];
            Some(c.models[device.model? as usize].name.clone())
        });
        let model = model.unwrap_or_else(|| name.into());
        self.change(|design| design.alter(&format!("{model}({parameter})"), value))
    }

    fn alter_param(&mut self, name: &str, value: f64) -> Result<(), Problem> {
        // Nothing changes yet, but a name that does not exist is a mistake of this line.
        let mut trial = self.now.clone();
        trial.set_param(name, value).and_then(|()| trial.circuit()).map_err(problem)?;
        self.waiting.push((name.into(), value));
        Ok(())
    }

    fn option(&mut self, name: &str, value: Option<&str>) -> Result<bool, Problem> {
        // The result does not depend on it, and the command shares the processors out.
        if matches!(name, "threads" | "num_threads") {
            return Ok(true);
        }
        if name == "savecurrents" {
            self.changed();
            self.currents = true;
            self.record();
            return Ok(true);
        }
        let known = matches!(
            name,
            "temp"
                | "tnom"
                | "reltol"
                | "vntol"
                | "abstol"
                | "chgtol"
                | "gmin"
                | "trtol"
                | "itl1"
                | "itl2"
                | "itl4"
                | "method"
                | "numeric"
                | "preset"
                | "seed"
        );
        if !known {
            return Ok(false);
        }
        let Some(text) = value else { return Err(Problem::new(format!("option '{name}' needs a value"))) };
        let value = match (name, text.to_lowercase().as_str()) {
            ("method", "trap" | "trapezoidal") => 0.0,
            ("method", "gear" | "gear2") => 1.0,
            ("method", _) => return Err(Problem::new(format!("the integration method is 'trap' or 'gear', not '{text}'"))),
            ("numeric", "strict") => 0.0,
            ("numeric", "certified") => 1.0,
            ("numeric", _) => return Err(Problem::new(format!("numeric is 'strict' or 'certified', not '{text}'"))),
            ("preset", "golden") => 0.0,
            ("preset", "accurate") => 1.0,
            ("preset", "fast") => 2.0,
            ("preset", _) => return Err(Problem::new(format!("preset is 'golden', 'accurate' or 'fast', not '{text}'"))),
            // As a card reads it.
            _ => number(text).ok_or_else(|| Problem::new(format!("option '{name}' needs a number, not '{text}'")))?,
        };
        self.change(|design| design.set_option(name, value))?;
        if name == "seed" {
            (self.seed, self.resets) = (Some(value as u64), 0);
        }
        Ok(true)
    }

    fn save(&mut self, items: &[&str]) -> Result<(), Problem> {
        self.changed();
        let mut words = self.saved();
        words.extend(items.iter().map(|w| w.to_string()));
        self.words = Some(words);
        self.record();
        Ok(())
    }

    /// The netlist is read into the circuit again. Only what `alterparam` said remains, and the
    /// random numbers are drawn anew.
    fn reset(&mut self) -> Result<(), Problem> {
        let seed = self.seed.or_else(|| Some(self.now()?.options.seed));
        self.changed();
        self.params.append(&mut self.waiting);
        let mut fresh = self.design.clone();
        for (name, value) in &self.params {
            fresh.set_param(name, *value).map_err(problem)?;
        }
        self.resets += 1;
        if let Some(seed) = seed {
            self.seed = Some(seed);
            fresh.set_seed(seed.wrapping_add(self.resets));
        }
        self.now = fresh;
        self.words = None;
        self.record();
        Ok(())
    }

    fn listing(&self) -> Vec<String> {
        let Some(deck) = self.design.deck() else { return Vec::new() };
        let mut lines = deck.listing();
        let own = deck.files().next();
        lines.extend(deck.block().iter().filter(|l| Some(&*l.file) == own).map(|l| (l.line, l.text.clone())));
        lines.sort_by_key(|l| l.0);
        let lines = lines.into_iter().map(|(n, text)| format!("{n:6} : {text}"));
        [format!("\t{}", deck.title()), String::new()].into_iter().chain(lines).collect()
    }

    fn version(&self) -> String {
        concat!("sumac ", env!("CARGO_PKG_VERSION")).into()
    }

    fn create(&mut self, path: &str, append: bool) -> Result<Box<dyn Write>, Problem> {
        let place = self.place(path)?;
        let file = OpenOptions::new().write(true).create(true).append(append).truncate(!append).open(&place);
        let file = file.map_err(|e| Problem::new(format!("cannot write '{path}': {e}")))?;
        if !append {
            self.files.push(place);
        }
        Ok(Box::new(file))
    }

    fn raw(&mut self, path: &str, append: bool, ascii: bool, plots: &[Sheet]) -> Result<(), Problem> {
        let place = self.place(path)?;
        let plots: Vec<Plot> = plots.iter().map(from_sheet).collect();
        let format = if ascii { Format::Ascii } else { Format::Binary };
        if !append {
            self.files.push(place.clone());
        }
        if !append || !place.exists() {
            return raw::write(&place, &plots, format).map_err(problem);
        }
        // The writer makes whole files, so what is to be added is made beside the file.
        let mut beside = place.clone().into_os_string();
        beside.push(format!(".{}.part", std::process::id()));
        // A netlist may have come with files of its own. A link of that name would lead out.
        if Path::new(&beside).symlink_metadata().is_ok() {
            return Err(Problem::new(format!("cannot add to '{path}': '{}' is in the way", Path::new(&beside).display())));
        }
        let written = raw::write(Path::new(&beside), &plots, format).map_err(problem).and_then(|()| {
            let more = std::fs::read(&beside).and_then(|data| OpenOptions::new().append(true).open(&place)?.write_all(&data));
            more.map_err(|e| Problem::new(format!("cannot write '{path}': {e}")))
        });
        // Best effort: what went wrong before counts more.
        let _ = std::fs::remove_file(&beside);
        written
    }

    fn cancelled(&self) -> bool {
        self.control.cancel().is_requested()
    }
}

/// The last value of a signal, of a complex one the real part.
fn at_the_end(plot: &Plot, signal: usize) -> Option<f64> {
    let column = &plot.columns[signal];
    column.get(column.len().checked_sub(plot.info.width())?).copied()
}

/// Device or model and quantity of `@m1[id]`.
fn parts(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix('@')?.strip_suffix(']')?.split_once('[')
}

/// Whether a name is made like a pattern, in which a `*` stands for any text.
fn fits(name: &str, pattern: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(rest) = name.strip_prefix(parts.next().unwrap_or("")) else { return false };
    let Some(end) = parts.next_back() else { return rest.is_empty() };
    let Some(rest) = rest.strip_suffix(end) else { return false };
    // What stands between two of them may as well be the first of its kind.
    parts.try_fold(rest, |rest, part| rest.find(part).map(|k| &rest[k + part.len()..])).is_some()
}

/// A device by its name, or by the one of ngspice, `m.x1.m1` for `x1.m1`.
fn device_named(circuit: &Circuit, name: &str) -> Option<DeviceId> {
    circuit.find_device(name).or_else(|| {
        let (letter, path) = name.split_once('.')?;
        let leaf = path.rsplit('.').next()?;
        if letter.len() == 1 && leaf.starts_with(letter) { circuit.find_device(path) } else { None }
    })
}

/// What the card of a device says.
fn parameter_of(circuit: &Circuit, id: DeviceId, what: &str) -> Option<f64> {
    let device = &circuit.devices[id as usize];
    let main = match device.kind {
        Element::Resistor => Some(("r", "resistance")),
        Element::Capacitor => Some(("c", "capacitance")),
        Element::Inductor => Some(("l", "inductance")),
        _ => None,
    };
    match (&device.source, main) {
        (Some(source), _) => match what {
            "dc" => Some(source.dc_value()),
            _ => None,
        },
        (_, Some((short, long))) if what == long => device.params.get(short),
        _ => device.params.get(what),
    }
}

/// A plot as the block gets it.
fn made(plot: &Plot, analysis: &Analysis) -> Made {
    let kind = kind(&plot.info);
    let vectors = plot.info.signals.iter().zip(&plot.columns).map(|(signal, column)| {
        let values = if plot.info.complex { Values::Complex(column.as_chunks::<2>().0.to_vec()) } else { Values::Real(column.clone()) };
        Vector::new(&signal.name, signal.unit.symbol(), values)
    });
    Made {
        kind,
        title: plot.info.name.clone(),
        vectors: vectors.collect(),
        scale: after::scale(kind, &plot.info),
        rows: after::rows(plot),
        measured: Vec::new(),
        tran: match *analysis {
            Analysis::Tran { step, stop, start, .. } if kind == Kind::Tran => Some((start, step, stop)),
            _ => None,
        },
    }
}

/// The plot of a raw file. It is complex if any of its vectors is.
fn from_sheet(sheet: &Sheet) -> Plot {
    const UNITS: [Unit; 10] = [Unit::Volt, Unit::Ampere, Unit::Second, Unit::Hertz, Unit::Celsius, Unit::VoltPerRootHertz, Unit::AmperePerRootHertz, Unit::Ohm, Unit::Siemens, Unit::RadPerSecond];
    let complex = sheet.vectors.iter().any(|v| matches!(v.values, Values::Complex(_)));
    let signal = |v: &Vector| Signal::new(v.name.clone(), UNITS.into_iter().find(|u| u.symbol() == v.unit).unwrap_or(Unit::None));
    let mark = |row: &Row| match row {
        Row::Point => Mark::Point,
        Row::After => Mark::After,
        Row::Within => Mark::Within,
    };
    let column = |v: &Vector| match &v.values {
        Values::Real(v) if complex => v.iter().flat_map(|x| [*x, 0.0]).collect(),
        Values::Real(v) => v.clone(),
        Values::Complex(v) => v.as_flattened().to_vec(),
    };
    Plot {
        info: PlotInfo { title: sheet.title.clone(), name: sheet.name.clone(), complex, signals: sheet.vectors.iter().map(signal).collect() },
        columns: sheet.vectors.iter().map(column).collect(),
        marks: match &sheet.rows {
            Some(rows) => rows.iter().map(mark).collect(),
            None => vec![Mark::Point; sheet.vectors.first().map_or(0, |v| v.values.len())],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn names_fit_patterns() {
        let cases = [("m1", "m1"), ("m1", "m*"), ("m", "m*"), ("x1.m12", "x*.m*"), ("m.x1.m1", "*.m1"), ("a1b2b", "a*b"), ("abcbd", "a*b*d"), ("é1", "*1"), ("", "**")];
        for (name, pattern) in cases {
            assert!(fits(name, pattern), "{name} {pattern}");
        }
        for (name, pattern) in [("m12", "m1"), ("x1.r1", "x*.m*"), ("aba", "ab*ba"), ("abd", "a*b*bd"), ("", "a*")] {
            assert!(!fits(name, pattern), "{name} {pattern}");
        }
        // Many of them take no more time than one.
        assert!(!fits(&"a".repeat(1000), &format!("{}b*", "*a".repeat(300))));
    }
}
