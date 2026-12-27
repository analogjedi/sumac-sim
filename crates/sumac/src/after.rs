/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the cards `.meas`, `.print` and `.four` ask for, worked out from the plots of a run.

use crate::pass::plot_names;
use crate::{Mark, Plot, PlotInfo, Run};
use sumac_circuit::{Analysis, Card, Circuit};
use sumac_post::{eval, fourier, lacks_analysis, parse_fourier, parse_list, parse_measure, scalar, signals, table, HARMONICS};
use sumac_post::{Expr, Fourier, Function, Kind, Measure, Measured, Plotted, Row, Scope, Table};
use std::collections::HashMap;

#[derive(Default)]
pub struct After {
    pub measured: Vec<Measured>,
    /// For each measurement, the plot it was made on; `None` if the deck does not run its
    /// analysis.
    pub measured_on: Vec<Option<usize>>,
    pub tables: Vec<Table>,
    pub fourier: Vec<Fourier>,
    pub warnings: Vec<String>,
}

/// Works out the cards of the circuit on the plots of its run.
pub fn cards(circuit: &Circuit, run: &Run) -> After {
    let mut after = After::default();
    if circuit.after.is_empty() {
        return after;
    }
    let mut desk = Desk::new(circuit, run);
    desk.measure(&mut after.warnings);
    for card in &circuit.after {
        match card.word.as_str() {
            ".print" => desk.print(card, &mut after),
            ".four" | ".fourier" => desk.fourier(card, &mut after),
            _ => {}
        }
    }
    after.measured_on = desk.jobs.iter().filter(|j| j.result.is_some()).map(|j| j.sheet).collect();
    after.measured = desk.jobs.into_iter().filter_map(|j| j.result).collect();
    after
}

/// Whether some card has to see the rows of the plots. If none has, the command does not keep
/// them.
pub fn wanted(circuit: &Circuit) -> bool {
    !circuit.after.is_empty()
}

/// Which analysis a plot is of.
pub(crate) fn kind(info: &PlotInfo) -> Kind {
    const KINDS: [Kind; 10] = [Kind::Op, Kind::Dc, Kind::Ac, Kind::Tran, Kind::Noise, Kind::NoiseTotal, Kind::Tf, Kind::Sens, Kind::Pz, Kind::Spectrum];
    KINDS.into_iter().find(|k| k.title() == info.name).unwrap_or(Kind::Other)
}

/// Position of the signal that the others are drawn over, if a plot of this kind has one.
pub(crate) fn scale(kind: Kind, info: &PlotInfo) -> Option<usize> {
    let has_one = match kind {
        Kind::Op | Kind::NoiseTotal | Kind::Tf | Kind::Pz | Kind::Other => false,
        // Over frequency it is complex.
        Kind::Sens => info.complex,
        _ => true,
    };
    has_one.then_some(0)
}

/// What the rows of a plot are, in the words of `sumac-post`; `None` when each is a point.
pub(crate) fn rows(plot: &Plot) -> Option<Vec<Row>> {
    let row = |mark: &Mark| match mark {
        Mark::Point => Row::Point,
        Mark::After => Row::After,
        Mark::Within => Row::Within,
    };
    plot.marks.iter().any(|mark| *mark != Mark::Point).then(|| plot.marks.iter().map(row).collect())
}

fn told(card: &Card, message: impl std::fmt::Display) -> String {
    format!("{}:{}: {message}", card.file, card.line)
}

/// A plot as expressions see it.
struct Sheet<'a> {
    plot: &'a Plot,
    rows: Option<Vec<Row>>,
    name: String,
    kind: Kind,
    /// Why it ends before its analysis was done, and where.
    broken: Option<String>,
}

impl Plotted for Sheet<'_> {
    fn kind(&self) -> Kind {
        self.kind
    }
    fn count(&self) -> usize {
        self.plot.columns.len()
    }
    fn name(&self, index: usize) -> &str {
        &self.plot.info.signals[index].name
    }
    fn unit(&self, index: usize) -> &str {
        self.plot.info.signals[index].unit.symbol()
    }
    fn find(&self, name: &str) -> Option<usize> {
        let find = |name: &str| self.plot.find(name);
        let name = name.to_ascii_lowercase();
        let inside = |open: &str| name.strip_prefix(open)?.strip_suffix(')');
        find(&name).or_else(|| {
            if let Some(device) = name.strip_suffix("#branch") {
                return find(&format!("i({device})"));
            }
            if let Some(device) = inside("i(") {
                // The current of a device that is no source is that of the source which the
                // reader put in front of it: `x1.v_r2` for `x1.r2`, or `r.x1.r2`.
                let device = device.split_once('.').filter(|(letter, _)| letter.len() == 1).map_or(device, |d| d.1);
                let (path, leaf) = device.split_at(device.rfind('.').map_or(0, |k| k + 1));
                return find(&format!("i({path}v_{leaf})"));
            }
            // Noise as LTspice and SPICE2 call it, and the total of a current source.
            match inside("v(").unwrap_or(&name) {
                short @ ("onoise" | "inoise") => find(&format!("{short}_spectrum")),
                "inoise_total" => find("i(inoise_total)"),
                _ => None,
            }
        })
    }
    fn real(&self, index: usize) -> Option<&[f64]> {
        (!self.plot.info.complex).then(|| &self.plot.columns[index][..])
    }
    fn complex(&self, index: usize) -> Option<&[f64]> {
        self.plot.info.complex.then(|| &self.plot.columns[index][..])
    }
    fn scale(&self) -> Option<usize> {
        scale(self.kind, &self.plot.info)
    }
    fn rows(&self) -> Option<&[Row]> {
        self.rows.as_deref()
    }
}

/// One measurement on one plot.
struct Job<'a> {
    measure: Measure,
    card: &'a Card,
    /// `None` if the deck does not run its analysis.
    sheet: Option<usize>,
    result: Option<Measured>,
}

/// The plots of a run and what has been made of them so far.
struct Desk<'a> {
    circuit: &'a Circuit,
    run: &'a Run,
    sheets: Vec<Sheet<'a>>,
    params: HashMap<&'a str, f64>,
    functions: Vec<Function>,
    /// In the order of the results: plot by plot, card by card.
    jobs: Vec<Job<'a>>,
    /// The jobs that go by a name.
    named: HashMap<String, Vec<usize>>,
}

impl<'a> Desk<'a> {
    fn new(circuit: &'a Circuit, run: &'a Run) -> Desk<'a> {
        let broken = |k: usize, plot: &Plot, kind: Kind| {
            run.plot_error(k)?;
            let end = plot.points().checked_sub(1).map(|last| plot.columns[0][last * plot.info.width()]);
            let end = end.map_or(String::new(), |x| format!(", at {}", sumac_post::engineering(x, plot.info.signals[0].unit.symbol())));
            Some(format!("the {} ended early{end}", kind.heading()))
        };
        let sheet = |(k, (plot, name)): (usize, (&'a Plot, String))| {
            let kind = kind(&plot.info);
            Sheet { plot, rows: rows(plot), name, kind, broken: broken(k, plot, kind) }
        };
        let sheets = run.plots.iter().zip(plot_names(run)).enumerate().map(sheet).collect();
        // What `.param` says counts more than a name of the same kind for a block.
        let params = circuit.csparams.iter().chain(&circuit.params).map(|(name, value)| (name.as_str(), *value)).collect();
        let function = |f: &sumac_circuit::CardFunction| Function {
            name: f.name.clone(),
            arguments: f.arguments.clone(),
            body: f.body.clone(),
        };
        let functions = circuit.functions.iter().map(function).collect();
        Desk { circuit, run, sheets, params, functions, jobs: Vec::new(), named: HashMap::new() }
    }

    /// The plots of an analysis.
    fn of_kind(&self, kind: Kind) -> Vec<usize> {
        (0..self.sheets.len()).filter(|&k| self.sheets[k].kind == kind).collect()
    }

    /// The analyses of the deck along which can be measured, as a card names them, for the cards
    /// that name none. Such a card in a deck without any fails as one for `tran` does.
    fn measured_kinds(&self) -> Vec<&'static str> {
        let words = [("tran", Kind::Tran), ("ac", Kind::Ac), ("dc", Kind::Dc), ("noise", Kind::Noise)];
        let here = |kind| self.circuit.analyses.iter().any(|a| asked(a) == kind) || !self.of_kind(kind).is_empty();
        let found: Vec<_> = words.iter().filter(|w| here(w.1)).map(|w| w.0).collect();
        if found.is_empty() { vec!["tran"] } else { found }
    }

    /// Why there is no plot of this kind.
    fn no_plot(&self, kind: Kind) -> String {
        if self.circuit.analyses.iter().any(|a| asked(a) == kind) {
            format!("the {} gave no results", kind.heading())
        } else {
            format!("the deck runs no {}", kind.heading())
        }
    }

    /// Works out every `.meas` card.
    fn measure(&mut self, warnings: &mut Vec<String>) {
        let mut cards = Vec::new();
        for card in self.circuit.after.iter().filter(|c| matches!(c.word.as_str(), ".meas" | ".measure")) {
            let texts = if lacks_analysis(&card.text) {
                self.measured_kinds().iter().map(|word| format!("{word} {}", card.text)).collect()
            } else {
                vec![card.text.clone()]
            };
            for text in texts {
                match parse_measure(&text) {
                    Ok(measure) => {
                        warnings.extend(measure.notes().iter().map(|n| told(card, format!("measurement '{}': {n}", measure.name()))));
                        cards.push((measure, card));
                    }
                    Err(p) => warnings.push(told(card, format!("'{}': {p}", card.word))),
                }
            }
        }
        for sheet in 0..self.sheets.len() {
            let here = cards.iter().filter(|c| c.0.analysis() == self.sheets[sheet].kind);
            self.jobs.extend(here.map(|(m, card)| Job { measure: m.clone(), card, sheet: Some(sheet), result: None }));
        }
        let nowhere: Vec<_> = cards.into_iter().filter(|c| self.of_kind(c.0.analysis()).is_empty()).collect();
        self.jobs.extend(nowhere.into_iter().map(|(measure, card)| Job { measure, card, sheet: None, result: None }));
        for (k, job) in self.jobs.iter().enumerate() {
            self.named.entry(job.measure.name().to_string()).or_default().push(k);
        }

        // A card may use the results of others, above it or below. One pass is enough unless
        // some stand below.
        let mut waiting: Vec<usize> = (0..self.jobs.len()).collect();
        while !waiting.is_empty() {
            let before = waiting.len();
            waiting.retain(|&k| {
                let ready = self.needs(k).into_iter().all(|other| self.jobs[other].result.is_some());
                if ready {
                    let result = self.one(k, warnings);
                    self.jobs[k].result = Some(result);
                }
                !ready
            });
            if waiting.len() == before {
                // They, or some that they need, use each other.
                let names: Vec<&str> = waiting.iter().map(|&k| self.jobs[k].measure.name()).collect();
                let why = format!("it needs its own result, by way of {}", brief(&names));
                for k in waiting.drain(..) {
                    self.jobs[k].result = Some(self.jobs[k].measure.failed(&why));
                }
            }
        }
    }

    /// The jobs whose results a job uses.
    fn needs(&self, job: usize) -> Vec<usize> {
        let names = self.jobs[job].measure.uses();
        names.iter().filter(|name| self.takes_result(job, name)).filter_map(|name| self.result_for(Some(job), name)).collect()
    }

    /// Whether a name that is both a parameter and a result means the result: in `param=` it
    /// does, and in the other values, which ngspice fills in before it runs, it does not.
    fn takes_result(&self, job: usize, name: &str) -> bool {
        self.jobs[job].measure.is_param() || !self.params.contains_key(name)
    }

    /// The job whose result a name means: on the same plot before any other, and of several the
    /// last above, else the first below.
    fn result_for(&self, job: Option<usize>, name: &str) -> Option<usize> {
        let sheet = job.and_then(|job| self.jobs[job].sheet);
        let far = |&k: &usize| {
            let elsewhere = self.jobs[k].sheet != sheet;
            match job {
                Some(job) if k < job => (elsewhere, 0, job - k),
                _ => (elsewhere, 1, k),
            }
        };
        // `.meas tran x param='x+1'` means a parameter x, not its own result on another plot.
        let own = |k: &usize| job.is_some_and(|job| std::ptr::eq(self.jobs[*k].card, self.jobs[job].card));
        self.named.get(name)?.iter().copied().filter(|k| !own(k)).min_by_key(far)
    }

    fn one(&self, k: usize, warnings: &mut Vec<String>) -> Measured {
        let job = &self.jobs[k];
        let measure = &job.measure;
        let kind = measure.analysis();
        let Some(sheet) = job.sheet else {
            // It could not be read, or it has nothing to look at.
            return if kind == Kind::Other { measure.measure(&self.view(None, None)) } else { measure.failed(self.no_plot(kind)) };
        };
        if let Some((_, why)) = job.card.missing.first() {
            return measure.failed(why);
        }
        if let Some(why) = &self.sheets[sheet].broken {
            return measure.failed(why);
        }
        if let Some(failed) = self.needs(k).into_iter().find(|&k| self.jobs[k].result.as_ref().is_some_and(|r| r.value.is_none())) {
            return measure.failed(format!("it uses {}, which failed", self.jobs[failed].measure.name()));
        }
        let mut notes = Vec::new();
        let result = measure.measure_noting(&self.view(Some(sheet), Some(k)), &mut notes);
        warnings.extend(notes.iter().map(|n| told(job.card, format!("measurement '{}': {n}", measure.name()))));
        result
    }

    fn view(&self, sheet: Option<usize>, job: Option<usize>) -> View<'_> {
        View { desk: self, sheet, job }
    }

    /// `.print tran v(a) ...`: one table for each plot of that kind.
    fn print(&self, card: &Card, after: &mut After) {
        let mut say = |message: String| after.warnings.push(told(card, format!("'.print': {message}")));
        let (word, rest) = card.text.split_once(char::is_whitespace).unwrap_or((&card.text, ""));
        let kind = match word {
            "op" => Kind::Op,
            "dc" => Kind::Dc,
            "ac" => Kind::Ac,
            "tran" => Kind::Tran,
            "noise" => Kind::Noise,
            "tf" => Kind::Tf,
            "sens" => Kind::Sens,
            "pz" => Kind::Pz,
            _ => return say(format!("it prints nothing, because '{}' is not an analysis: op, dc, ac, tran, noise, tf, sens or pz comes first", brief(&[word]))),
        };
        let items = match parse_list(rest) {
            Ok(items) if items.is_empty() => return say("it names nothing to print".to_string()),
            Ok(items) => items,
            Err(p) => return say(format!("it prints nothing: {p}")),
        };
        let mut sheets = self.of_kind(kind);
        if sheets.is_empty() {
            return say(self.no_plot(kind));
        }
        if kind == Kind::Noise {
            sheets.extend(self.of_kind(Kind::NoiseTotal));
        }
        // What the reader did not find it has told.
        let known = |item: &Expr| !signals(item).iter().any(|s| card.missing.iter().any(|m| m.0 == *s));
        let mut waiting: Vec<(Expr, Option<String>)> = items.into_iter().filter(known).map(|item| (item, None)).collect();
        let mut shown = vec![false; waiting.len()];
        for sheet in sheets {
            let view = self.view(Some(sheet), None);
            let mut good = Vec::new();
            for ((item, problem), shown) in waiting.iter_mut().zip(&mut shown) {
                if self.sheets[sheet].kind == Kind::Noise && self.is_total(item) {
                    continue;
                }
                match eval(item, &view) {
                    _ if item.wildcard().is_some() => good.push(item.clone()),
                    Ok(_) => good.push(item.clone()),
                    Err(p) => {
                        problem.get_or_insert(p.message);
                        continue;
                    }
                }
                *shown = true;
            }
            if good.is_empty() {
                continue;
            }
            match table(&self.sheets[sheet].plot.info.title, &good, &view, self.print_step(sheet)) {
                Ok(table) => after.tables.push(table),
                Err(p) => after.warnings.push(told(card, format!("'.print': {p}"))),
            }
        }
        for ((item, problem), _) in waiting.iter().zip(&shown).filter(|(_, shown)| !**shown) {
            let why = problem.as_deref().unwrap_or("it is not among the results");
            after.warnings.push(told(card, format!("'.print': {} is left out: {why}", brief(&[item.name()]))));
        }
    }

    /// `.four 1k v(a) ...`: the harmonics of each signal in each transient plot.
    fn fourier(&self, card: &Card, after: &mut After) {
        let After { fourier: found, warnings, .. } = after;
        let mut say = |message: String| warnings.push(told(card, format!("'{}': {message}", card.word)));
        let read = parse_fourier(&card.text).and_then(|(frequency, items)| {
            // The frequency may be a parameter or a result.
            Ok((scalar(&frequency, &self.view(None, None), &mut false)?, items))
        });
        let (frequency, items) = match read {
            Ok(read) => read,
            Err(p) => return say(p.message),
        };
        let sheets = self.of_kind(Kind::Tran);
        if sheets.is_empty() {
            return say(self.no_plot(Kind::Tran));
        }
        for sheet in sheets {
            if let Some(why) = &self.sheets[sheet].broken {
                say(why.clone());
                continue;
            }
            let view = self.view(Some(sheet), None);
            for item in &items {
                let names = signals(item);
                let result = match card.missing.iter().find(|m| names.contains(&m.0)) {
                    Some((_, why)) => Err(why.clone()),
                    // LTspice has the number of harmonics and of periods here.
                    None if names.is_empty() => Err("it is a number, and no signal".to_string()),
                    None => fourier(&self.sheets[sheet], item, &view, frequency, HARMONICS, 1).map_err(|p| p.message),
                };
                match result {
                    Ok(result) => found.push(result),
                    Err(why) => say(format!("{} is left out: {why}", brief(&[item.name()]))),
                }
            }
        }
    }

    /// Whether an item is made of nothing but the summed noise.
    fn is_total(&self, item: &Expr) -> bool {
        let names = signals(item);
        let total = |name: &String| self.of_kind(Kind::NoiseTotal).iter().any(|&k| self.sheets[k].find(name).is_some());
        !names.is_empty() && names.iter().all(total)
    }

    /// Start, step and stop of the analysis that made a transient plot, if its card has a step.
    fn print_step(&self, sheet: usize) -> Option<(f64, f64, f64)> {
        match self.circuit.analyses.get(*self.run.plot_analysis.get(sheet)?)? {
            Analysis::Tran { step, stop, start, .. } if *step > 0.0 => Some((*start, *step, *stop)),
            _ => None,
        }
    }
}

/// The kind of plot that an analysis makes.
fn asked(analysis: &Analysis) -> Kind {
    match analysis {
        Analysis::Op => Kind::Op,
        Analysis::Ac { .. } => Kind::Ac,
        Analysis::Tran { .. } => Kind::Tran,
        Analysis::Noise { .. } => Kind::Noise,
        Analysis::Tf { .. } => Kind::Tf,
        Analysis::Sens { .. } => Kind::Sens,
        Analysis::Pz { .. } => Kind::Pz,
        // In all its spellings.
        _ => Kind::Dc,
    }
}

/// A few names for a message.
fn brief(names: &[&str]) -> String {
    const MOST: usize = 5;
    let mut text = names.iter().take(MOST).map(|n| n.chars().take(40).collect::<String>()).collect::<Vec<_>>().join(", ");
    if names.len() > MOST {
        text += " and others";
    }
    text
}

/// What the expressions of one card see.
struct View<'a> {
    desk: &'a Desk<'a>,
    sheet: Option<usize>,
    job: Option<usize>,
}

impl Scope for View<'_> {
    fn current(&self) -> Option<&dyn Plotted> {
        self.sheet.map(|k| &self.desk.sheets[k] as &dyn Plotted)
    }
    fn plot(&self, name: &str) -> Option<&dyn Plotted> {
        self.desk.sheets.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| s as &dyn Plotted)
    }
    fn function(&self, name: &str, arguments: usize) -> Option<&Function> {
        self.desk.functions.iter().find(|f| f.name == name && f.arguments.len() == arguments)
    }
    fn parameter(&self, name: &str) -> Option<f64> {
        let desk = self.desk;
        let result = || desk.jobs[desk.result_for(self.job, name)?].result.as_ref()?.value;
        let parameter = || desk.params.get(name).copied();
        let of_run = || match name {
            "temper" => Some(desk.circuit.options.temp),
            "onoise_total" | "inoise_total" => {
                let sheet = desk.of_kind(Kind::NoiseTotal).into_iter().next()?;
                desk.sheets[sheet].real(desk.sheets[sheet].find(name)?)?.first().copied()
            }
            _ => None,
        };
        let found = if self.job.is_some_and(|job| desk.takes_result(job, name)) {
            result().or_else(parameter)
        } else {
            parameter().or_else(result)
        };
        found.or_else(of_run)
    }
    fn degrees(&self) -> bool {
        false
    }
}
