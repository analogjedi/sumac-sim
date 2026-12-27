/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What an analysis asks for, read from a card or from a command of a `.control` block. Both
//! come through here, so that the same words cannot mean two things.

use crate::card::Card;
use crate::elaborate::has_branch;
use crate::expr::{fault, is_blank, skip_blanks, skip_group, Fault, Res};
use crate::number::{self, show, Place};
use crate::suggest::did_you_mean;
use sumac_circuit::{
    Analysis, Circuit, DeviceId, Kind, NodeId, Output, Save, Sweep, SweepList, SweepScale, SweepTarget, GROUND,
};
use sumac_num::real;

/// An analysis in the words of its card or command, without the dot, its numbers plain ones:
/// `["tran", "1n", "10n"]`, `["dc", "v1", "0", "5", "0.1"]`, `["ac", "dec", "10", "1", "1meg"]`,
/// `["op"]`.
pub fn analysis(words: &[&str], circuit: &Circuit) -> Result<Analysis, String> {
    let Some((keyword, rest)) = words.split_first() else { return Err("no analysis is named".into()) };
    let (keyword, rest) = (keyword.to_ascii_lowercase(), rest.join(" ").to_ascii_lowercase());
    let read = Reader { circuit, keyword: &keyword, number: &plain }.read(&rest);
    read.map_err(|f| f.message)?.ok_or_else(|| format!("'{keyword}' is not an analysis"))
}

/// What the items of a `.save` card or a `save` command stand for: `["v(out)", "i(v1)",
/// "@m1[id]"]`, `["all"]`. A name that does not exist is an error here, and so is the current of
/// a device that is no unknown: a card has a source put in series with it, which takes a
/// circuit that is still being built.
pub fn saves(words: &[&str], circuit: &Circuit) -> Result<Vec<Save>, String> {
    let text = words.join(" ").to_ascii_lowercase();
    let mut list = Vec::new();
    for item in items(&text).map_err(|f| f.message)? {
        let mut found = Vec::new();
        wanted(circuit, item, &mut |w| found.push(w)).map_err(|why| format!("cannot record '{item}': {why}"))?;
        for wanted in found {
            list.push(match wanted {
                Wanted::Save(save) => save,
                Wanted::Current(id) if has_branch(circuit.devices[id as usize].kind) => Save::Current(id),
                Wanted::Current(id) => {
                    let name = &circuit.devices[id as usize].name;
                    return Err(format!("cannot record '{item}': '{name}' needs a source of 0 V in series that measures it"));
                }
            });
        }
    }
    Ok(list)
}

/// The value of a word that is a number and nothing else.
fn plain(word: &str) -> Res<'_, f64> {
    let v = number::signed(word, Place::Value);
    v.ok_or_else(|| Fault::new(word, format!("'{word}' is not a number")))
}

/// Whether an output card means an analysis by this word: `.print tran v(out)`.
pub(crate) fn is_analysis(word: &str) -> bool {
    matches!(word, "tran" | "ac" | "dc" | "op" | "noise" | "tf" | "sens" | "pz" | "disto")
}

/// Words that LTspice has for `.tran`. Each changes what is computed.
const MODIFIERS: &[&str] = &["startup", "steady", "nodiscard", "step"];

/// The value of a word on a `.tran` card.
pub(crate) fn time<'w>(word: &'w str, number: &dyn Fn(&'w str) -> Res<'w, f64>) -> Res<'w, f64> {
    number(word).map_err(|f| {
        if MODIFIERS.contains(&word) { Fault::new(word, format!("'{word}' on '.tran' is not supported")) } else { f }
    })
}

/// What the words of an analysis ask for and do not get, for the user to hear.
pub fn left_out(keyword: &str, rest: &str) -> Option<String> {
    if !keyword.trim_start_matches('.').eq_ignore_ascii_case("noise") {
        return None;
    }
    let last = items(rest).ok().filter(|items| items.len() == 7)?.pop()?;
    (last != "0").then(|| format!("'{last}' at the end of '{keyword}' has no effect: the noise of each device on its own is not among the results, only the sum"))
}

/// The words of a `.tran` card without `uic`, and whether that was there.
pub(crate) fn without_uic<'a, 'w>(words: &'a [&'w str]) -> (&'a [&'w str], bool) {
    match words {
        [times @ .., "uic"] => (times, true),
        _ => (words, false),
    }
}

/// What the words of an analysis are read with.
pub(crate) struct Reader<'c, 'w> {
    pub circuit: &'c Circuit,
    /// As the user writes it, `.tran` or `tran`, for messages.
    pub keyword: &'c str,
    /// The value of a word: on a card it may be an expression.
    pub number: &'c dyn Fn(&'w str) -> Res<'w, f64>,
}

impl<'w> Reader<'_, 'w> {
    /// What the keyword and the text after it ask for, `None` if that is not an analysis.
    pub fn read(&self, rest: &'w str) -> Res<'w, Option<Analysis>> {
        let at = if rest.trim().is_empty() { rest } else { rest.trim_start() };
        Ok(Some(match self.keyword.trim_start_matches('.') {
            "op" => {
                if let Some(word) = rest.split_whitespace().next() {
                    return fault(word, format!("unexpected '{word}' after '{}'", self.keyword));
                }
                Analysis::Op
            }
            "dc" => self.dc(&self.words(rest, "source start stop step [source2 start2 stop2 step2]")?, at)?,
            "ac" => {
                const FORM: &str = "dec|oct|lin points start stop";
                let words = self.words(rest, FORM)?;
                if words.len() != 4 {
                    return self.form(at, FORM);
                }
                let (scale, points, start, stop) = self.frequencies(&words)?;
                Analysis::Ac { scale, points, start, stop }
            }
            "noise" => self.noise(rest, at)?,
            "tf" => self.transfer(rest, at)?,
            "sens" => self.sensitivity(rest, at)?,
            "pz" => self.poles(&items(rest)?, at)?,
            "tran" => self.transient(&self.words(rest, "step stop [start [max_step]] [uic]")?, at)?,
            _ => return Ok(None),
        }))
    }

    fn form<T>(&self, at: &'w str, form: &str) -> Res<'w, T> {
        fault(at, format!("the form is '{} {form}'", self.keyword))
    }

    fn words(&self, rest: &'w str, form: &str) -> Res<'w, Vec<&'w str>> {
        let card = Card::new(rest)?;
        match card.pairs.first() {
            Some(p) => fault(p.name, format!("unexpected '{}=': the form is '{} {form}'", p.name, self.keyword)),
            None => Ok(card.words),
        }
    }

    fn number(&self, word: &'w str) -> Res<'w, f64> {
        (self.number)(word)
    }

    fn transient(&self, words: &[&'w str], at: &'w str) -> Res<'w, Analysis> {
        let (times, uic) = without_uic(words);
        // Before their number, which they make wrong.
        if let Some(word) = times.iter().find(|w| MODIFIERS.contains(w)) {
            time(word, self.number)?;
        }
        if times.is_empty() || times.len() > 4 {
            let keyword = self.keyword;
            let form = format!("the form is '{keyword} step stop [start [max_step]] [uic]' or '{keyword} stop [uic]'");
            return fault(at, form);
        }
        let v = times.iter().map(|w| time(w, self.number)).collect::<Res<'w, Vec<f64>>>()?;
        let bad = |k: usize, what: &str| fault(times[k], format!("the {what} of '{}' cannot be {}", self.keyword, show(v[k])));
        // LTspice's way to write it: a single number is the stop time, and a step of 0 is none.
        let (step, end) = if v.len() == 1 { (0.0, 0) } else { (v[0], 1) };
        if step < 0.0 {
            return bad(0, "step");
        }
        let stop = v[end];
        if stop <= 0.0 {
            return bad(end, "stop time");
        }
        let start = v.get(2).copied().unwrap_or(0.0);
        if start < 0.0 || start >= stop {
            return bad(2, "start time");
        }
        if v.get(3).is_some_and(|&m| m <= 0.0) {
            return bad(3, "largest step");
        }
        Ok(Analysis::Tran { step, stop, start, max_step: v.get(3).copied(), uic })
    }

    /// `source start stop step` for each loop, the innermost first. As in LTspice a loop may
    /// also be `dec source start stop points`, `oct ...`, or `source list x1 x2 ...`.
    fn dc(&self, words: &[&'w str], at: &'w str) -> Res<'w, Analysis> {
        let form = || self.form(at, "source start stop step [source2 start2 stop2 step2]");
        let listed = |w: &&str| *w == "list" || scale(w).is_some();
        if !words.iter().any(listed) && !(words.len().is_multiple_of(4) && (4..=40).contains(&words.len())) {
            return form();
        }
        let mut loops = Vec::new();
        let mut rest = words;
        while let [first, ..] = rest {
            let spacing = scale(first);
            let words = if spacing.is_some() { &rest[1..] } else { rest };
            let (name, sweep);
            (name, sweep, rest) = match (spacing, words) {
                (None, [name, "list", values @ ..]) => {
                    let count = values.iter().take_while(|w| !self.begins_loop(w)).count();
                    let (values, rest) = values.split_at(count);
                    if values.is_empty() {
                        return fault(words[1], format!("expected values after 'list', as in '{} {name} list 1 2 5'", self.keyword));
                    }
                    let target = self.swept(name)?;
                    let values = values.iter().map(|w| self.sweep_value(target, w)).collect::<Res<'w, Vec<f64>>>()?;
                    (*name, Loop::List(SweepList { target, values }), rest)
                }
                // The order of another simulator.
                (None, [_, word, ..]) if scale(word).is_some() => {
                    return self.form(at, &format!("{word} source start stop {}", if *word == "lin" { "step" } else { "points" }));
                }
                (None | Some(SweepScale::Linear), [name, start, stop, step, rest @ ..]) => {
                    (*name, Loop::Even(self.sweep([name, start, stop, step])?), rest)
                }
                (Some(spacing), [name, start, stop, points, rest @ ..]) => {
                    let target = self.swept(name)?;
                    let values = self.spread(spacing, [start, stop, points], MOST)?;
                    (*name, Loop::List(SweepList { target, values }), rest)
                }
                (Some(SweepScale::Linear), _) => return self.form(at, "lin source start stop step"),
                (Some(_), _) => return self.form(at, &format!("{first} source start stop points")),
                (None, _) => return form(),
            };
            if loops.iter().any(|l: &Loop| l.target() == sweep.target()) {
                return fault(name, format!("'{name}' is swept twice"));
            }
            loops.push(sweep);
        }
        let even = |l: &Loop| if let Loop::Even(s) = l { Some(*s) } else { None };
        Ok(match loops.iter().map(even).collect::<Option<Vec<_>>>() {
            Some(sweeps) => Analysis::Dc { sweeps },
            None => match loops.into_iter().map(Loop::list).collect() {
                Some(sweeps) => Analysis::DcList { sweeps },
                None => return fault(at, format!("more than {MOST} values in one loop")),
            },
        })
    }

    /// Whether this word of a `.dc` card ends the list of values before it.
    fn begins_loop(&self, word: &str) -> bool {
        word == "temp" || scale(word).is_some() || find_device(self.circuit, "", word).is_some()
    }

    fn swept(&self, name: &'w str) -> Res<'w, SweepTarget> {
        match find_device(self.circuit, "", name) {
            Some(id) if is_source(self.circuit, id) => Ok(SweepTarget::Source(id)),
            Some(id) => {
                let steps = matches!(self.circuit.devices[id as usize].kind, Kind::Resistor | Kind::Capacitor | Kind::Inductor);
                let hint = if steps && self.keyword.starts_with('.') {
                    format!("; '.step {name}' runs the deck once for each value of it")
                } else {
                    String::new()
                };
                fault(name, format!("'{name}' cannot be swept: only sources and 'temp' can{hint}"))
            }
            None if name == "temp" => Ok(SweepTarget::Temperature),
            // A word that has a value is a parameter. Other simulators sweep these by `.dc` as well.
            None if self.keyword.starts_with('.') && name.starts_with(char::is_alphabetic) && self.number(name).is_ok() => {
                fault(name, format!("there is no element '{name}': '.step param {name}' runs the deck once for each value of the parameter"))
            }
            None => unknown(self.circuit, "", name, false),
        }
    }

    fn sweep(&self, w: [&'w str; 4]) -> Res<'w, Sweep> {
        let target = self.swept(w[0])?;
        let (start, stop, step) = (self.number(w[1])?, self.number(w[2])?, self.number(w[3])?);
        if start != stop && (step == 0.0 || (stop > start) != (step > 0.0)) {
            return fault(w[3], format!("steps of {} do not lead from {} to {}", show(step), show(start), show(stop)));
        }
        if target == SweepTarget::Temperature && start.min(stop) <= -273.15 {
            return fault(w[1], format!("{} is below absolute zero", show(start.min(stop))));
        }
        Ok(Sweep { target, start, stop, step })
    }

    fn sweep_value(&self, target: SweepTarget, word: &'w str) -> Res<'w, f64> {
        let v = self.number(word)?;
        if target == SweepTarget::Temperature && v <= -273.15 {
            return fault(word, format!("{} is below absolute zero", show(v)));
        }
        Ok(v)
    }

    /// The values of a loop in decades or octaves: `start`, `stop` and the number of points in
    /// each. At most `most` of them.
    pub fn spread(&self, spacing: SweepScale, w: [&'w str; 3], most: usize) -> Res<'w, Vec<f64>> {
        let (start, stop, points) = (self.number(w[0])?, self.number(w[1])?, self.number(w[2])?);
        let (base, what): (f64, _) = if spacing == SweepScale::Octave { (2.0, "octaves") } else { (10.0, "decades") };
        if start <= 0.0 {
            return fault(w[0], format!("a sweep in {what} starts above 0, not at {}", show(start)));
        }
        if stop < start {
            return fault(w[1], format!("a sweep in {what} goes up, not from {} to {}", show(start), show(stop)));
        }
        if points < 1.0 || points.fract() != 0.0 || points > 1e9 {
            return fault(w[2], format!("the number of points cannot be {}", show(points)));
        }
        // A last value that meets `stop` but for rounding belongs to the list.
        let end = stop * (1.0 + 1e-12);
        let values = (0..).map(|k| start * real::pow(base, k as f64 / points)).take_while(|v| *v <= end).take(most + 1);
        let values: Vec<f64> = values.collect();
        if values.len() > most {
            return fault(w[2], format!("more than {most} values from {} to {}", show(start), show(stop)));
        }
        Ok(values)
    }

    fn frequencies(&self, w: &[&'w str]) -> Res<'w, (SweepScale, usize, f64, f64)> {
        let Some(scale) = scale(w[0]) else {
            return fault(w[0], format!("expected 'dec', 'oct' or 'lin', not '{}'", w[0]));
        };
        let (points, start, stop) = (self.number(w[1])?, self.number(w[2])?, self.number(w[3])?);
        if points < 1.0 || points.fract() != 0.0 || points > 1e9 {
            return fault(w[1], format!("the number of points cannot be {}", show(points)));
        }
        if start < 0.0 || start == 0.0 && scale != SweepScale::Linear {
            return fault(w[2], format!("the first frequency cannot be {}", show(start)));
        }
        if stop < start {
            return fault(w[3], format!("the last frequency, {}, is below the first", show(stop)));
        }
        Ok((scale, points as usize, start, stop))
    }

    fn node(&self, name: &'w str) -> Res<'w, NodeId> {
        self.circuit.find_node(name).map_or_else(|| unknown(self.circuit, "", name, true), Ok)
    }

    /// An independent source.
    fn source(&self, name: &'w str) -> Res<'w, DeviceId> {
        match find_device(self.circuit, "", name) {
            Some(id) if is_source(self.circuit, id) => Ok(id),
            Some(_) => fault(name, format!("'{}': '{name}' is not an independent source", self.keyword)),
            None => unknown(self.circuit, "", name, false),
        }
    }

    /// `v(node)`, `v(node, node)` or `i(source)`.
    fn output(&self, item: &'w str) -> Res<'w, Output> {
        let what = || fault(item, format!("'{}': the output must be v(node), v(node,node) or i(voltage source)", self.keyword));
        match function(item) {
            Some(("v", nodes)) => match nodes.split(',').map(str::trim).collect::<Vec<_>>()[..] {
                [a] if !a.is_empty() => Ok(Output::Voltage(self.node(a)?, GROUND)),
                [a, b] if !a.is_empty() && !b.is_empty() => Ok(Output::Voltage(self.node(a)?, self.node(b)?)),
                _ => what(),
            },
            Some(("i", name)) if !name.trim().is_empty() => match find_device(self.circuit, "", name.trim()) {
                Some(id) if self.circuit.devices[id as usize].kind == Kind::VSource => Ok(Output::Current(id)),
                Some(_) => what(),
                None => unknown(self.circuit, "", name.trim(), false),
            },
            _ => what(),
        }
    }

    fn transfer(&self, rest: &'w str, at: &'w str) -> Res<'w, Analysis> {
        let keyword = self.keyword;
        match items(rest)?[..] {
            [output, input] => Ok(Analysis::Tf { output: self.output(output)?, input: self.source(input)? }),
            _ => fault(at, format!("'{keyword}' needs an output and a source, as in '{keyword} v(out) vin'")),
        }
    }

    fn sensitivity(&self, rest: &'w str, at: &'w str) -> Res<'w, Analysis> {
        let keyword = self.keyword;
        let ac = match items(rest)?[..] {
            [_] | [_, "dc"] => None,
            [_, "ac", ref sweep @ ..] if sweep.len() == 4 => Some(self.frequencies(sweep)?),
            _ => return fault(at, format!("'{keyword}' needs an output, as in '{keyword} v(out)' or '{keyword} v(out) ac dec 10 1 1meg'")),
        };
        Ok(Analysis::Sens { output: self.output(items(rest)?[0])?, ac })
    }

    fn poles(&self, words: &[&'w str], at: &'w str) -> Res<'w, Analysis> {
        let keyword = self.keyword;
        let &[a, b, c, d, by @ ("vol" | "cur"), what @ ("pol" | "zer" | "pz")] = words else {
            return fault(at, format!("'{keyword}' needs four nodes, 'cur' or 'vol', and 'pol', 'zer' or 'pz', as in '{keyword} in 0 out 0 vol pz'"));
        };
        let (input, output) = ((self.node(a)?, self.node(b)?), (self.node(c)?, self.node(d)?));
        for (two, at, name) in [(input, b, "input"), (output, d, "output")] {
            if two.0 == two.1 {
                return fault(at, format!("'{keyword}': both nodes of the {name} are the same"));
            }
        }
        Ok(Analysis::Pz { input, output, volts: by == "vol", poles: what != "zer", zeros: what != "pol" })
    }

    fn noise(&self, rest: &'w str, at: &'w str) -> Res<'w, Analysis> {
        const FORM: &str = "v(out[, ref]) source dec|oct|lin points start stop";
        let items = items(rest)?;
        let Some((&output, others)) = items.split_first() else { return self.form(at, FORM) };
        let Some(("v", nodes)) = function(output) else { return self.form(at, FORM) };
        let mut nodes = nodes.split(',').map(str::trim);
        let mut node = |default: Option<NodeId>| match (nodes.next(), default) {
            (Some(name), _) if !name.is_empty() => self.node(name),
            (None, Some(d)) => Ok(d),
            _ => self.form(at, FORM),
        };
        let output = (node(None)?, node(Some(GROUND))?);
        if nodes.next().is_some() || !(5..=6).contains(&others.len()) {
            return self.form(at, FORM);
        }
        let input = match find_device(self.circuit, "", others[0]) {
            Some(id) if is_source(self.circuit, id) => id,
            Some(_) => return fault(others[0], format!("'{}' is not an independent source", others[0])),
            None => return unknown(self.circuit, "", others[0], false),
        };
        // What a sixth value asks for: `left_out`.
        let (scale, points, start, stop) = self.frequencies(&others[1..5])?;
        Ok(Analysis::Noise { output, input, scale, points, start, stop })
    }
}

/// More values than anyone waits for, and few enough for the memory: 80 MB.
const MOST: usize = 10_000_000;

/// One loop of a `.dc` card.
enum Loop {
    Even(Sweep),
    List(SweepList),
}

impl Loop {
    fn target(&self) -> SweepTarget {
        match self {
            Loop::Even(s) => s.target,
            Loop::List(s) => s.target,
        }
    }
    /// The values one by one, those of an even sweep the same as when it runs by itself. `None`
    /// if they are too many.
    fn list(self) -> Option<SweepList> {
        match self {
            Loop::Even(s) => {
                let count = (s.stop - s.start) / s.step + 1e-6;
                let value = |k| s.start + k as f64 * s.step;
                (count.is_nan() || count < MOST as f64)
                    .then(|| SweepList { target: s.target, values: (0..=count as usize).map(value).collect() })
            }
            Loop::List(s) => Some(s),
        }
    }
}

pub(crate) fn scale(word: &str) -> Option<SweepScale> {
    match word {
        "dec" => Some(SweepScale::Decade),
        "oct" => Some(SweepScale::Octave),
        "lin" => Some(SweepScale::Linear),
        _ => None,
    }
}

fn is_source(circuit: &Circuit, id: DeviceId) -> bool {
    matches!(circuit.devices[id as usize].kind, Kind::VSource | Kind::ISource)
}

/// What an item of a `.save` card asks for.
pub(crate) enum Wanted {
    Save(Save),
    /// The current of a device that may or may not be an unknown.
    Current(DeviceId),
}

/// Whether `@name[value]` is the current through a device that reports nothing of itself: a source
/// of 0 V in series measures it.
pub fn takes_a_meter(kind: Kind, value: &str) -> bool {
    match kind {
        Kind::Resistor | Kind::Capacitor | Kind::Vccs | Kind::Cccs | Kind::BehavioralI | Kind::BehavioralQ => value == "i",
        Kind::ISource => matches!(value, "i" | "current"),
        _ => false,
    }
}

/// Hands to `take` what one item of a `.save` card stands for, nothing for ground. The error says
/// what does not exist; what came before it in the item has been handed over.
pub(crate) fn wanted(circuit: &Circuit, item: &str, take: &mut dyn FnMut(Wanted)) -> Result<(), String> {
    let device = |name: &str| find_device(circuit, "", name).ok_or_else(|| format!("there is no element '{name}'"));
    if matches!(item, "all" | "allv" | "alli") {
        take(Wanted::Save(Save::AllNodes));
        return Ok(());
    }
    if let Some(inner) = item.strip_prefix('@') {
        let Some((name, value)) = inner.strip_suffix(']').and_then(|i| i.split_once('[')) else {
            return Err("expected '@device[quantity]'".into());
        };
        let id = device(name)?;
        let kind = circuit.devices[id as usize].kind;
        take(match value {
            "i" if has_branch(kind) => Wanted::Save(Save::Current(id)),
            _ if takes_a_meter(kind, value) => Wanted::Current(id),
            _ => Wanted::Save(Save::Internal(id, value.to_string())),
        });
        return Ok(());
    }
    let nodes = match function(item) {
        _ if item.ends_with("#branch") => {
            take(Wanted::Current(device(&item[..item.len() - "#branch".len()])?));
            return Ok(());
        }
        Some(("i" | "im" | "ip" | "ir" | "ii" | "idb", name)) => {
            take(Wanted::Current(device(name.trim())?));
            return Ok(());
        }
        Some(("v" | "vm" | "vp" | "vr" | "vi" | "vdb" | "vt", nodes)) => nodes,
        Some((f, _)) => return Err(format!("'{f}(...)' is not supported")),
        None => item,
    };
    for name in nodes.split(',').map(str::trim) {
        match circuit.find_node(name) {
            Some(GROUND) => {}
            Some(node) => take(Wanted::Save(Save::Voltage(node))),
            None => return Err(format!("there is no node '{name}'")),
        }
    }
    Ok(())
}

/// A device by the name used inside the instance at `path`. Accepts the way ngspice writes it,
/// `v.x1.v2` for `x1.v2`.
pub(crate) fn find_device(circuit: &Circuit, path: &str, name: &str) -> Option<DeviceId> {
    let find = |n: &str| circuit.find_device(n);
    let inside = |n: &str| if path.is_empty() { None } else { find(&format!("{path}{n}")) };
    inside(name).or_else(|| if path.is_empty() || name.contains('.') { find(name) } else { None }).or_else(|| {
        let (letter, rest) = name.split_once('.')?;
        let leaf = rest.rsplit('.').next()?;
        let matches = letter.len() == 1 && leaf.starts_with(letter);
        matches.then(|| inside(rest).or_else(|| find(rest))).flatten()
    })
}

/// A message for a name that does not exist, with the closest one that does.
pub(crate) fn unknown<'w, T>(circuit: &Circuit, path: &str, name: &'w str, node: bool) -> Res<'w, T> {
    // Compare with the names that could be written in the same place.
    let near = |full: &'_ str| full.strip_prefix(path).filter(|n| n.contains('.') == name.contains('.')).map(str::len);
    let hint = if node {
        let names = (0..circuit.node_count() as NodeId).map(|n| circuit.node_name(n));
        did_you_mean(name, names.filter_map(|n| near(n).map(|len| &n[n.len() - len..])))
    } else {
        let names = circuit.devices.iter().map(|d| d.name.as_str());
        // The first letter says what it is, so that is rarely the mistake.
        let same_kind = |n: &&str| n.chars().next() == name.chars().next();
        did_you_mean(name, names.filter_map(|n| near(n).map(|len| &n[n.len() - len..])).filter(same_kind))
    };
    let what = if node { "nothing is connected to a node" } else { "there is no element" };
    let instance = (!path.is_empty()).then(|| path[..path.len() - 1].to_string());
    let mut f = Fault::new(name, format!("{what} '{name}'{hint}"));
    f.instance = instance;
    Err(f)
}

/// Splits a list such as `v(a, b) i(v1), out` at blanks and commas outside
/// brackets.
pub(crate) fn items(text: &str) -> Res<'_, Vec<&str>> {
    let b = text.as_bytes();
    let mut list = Vec::new();
    let mut at = 0;
    loop {
        while at < b.len() && (is_blank(b[at]) || b[at] == b',') {
            at += 1;
        }
        if at == b.len() {
            return Ok(list);
        }
        let start = at;
        while at < b.len() && !is_blank(b[at]) && b[at] != b',' {
            if matches!(b[at], b'(' | b'{' | b'\'' | b'"') {
                match skip_group(text, at) {
                    Some(end) => at = end,
                    None => return fault(&text[at..at + 1], format!("'{}' is never closed", b[at] as char)),
                }
            } else {
                at += 1;
            }
        }
        // `v (a)` is as good as `v(a)`.
        let open = skip_blanks(text, at);
        if b.get(open) == Some(&b'(') && b[start..at].iter().all(u8::is_ascii_alphabetic) {
            match skip_group(text, open) {
                Some(end) => at = end,
                None => return fault(&text[open..open + 1], "'(' is never closed"),
            }
        }
        list.push(&text[start..at]);
    }
}

/// Splits `f(x)` into `f` and `x`.
fn function(item: &str) -> Option<(&str, &str)> {
    let (name, rest) = item.split_once('(')?;
    Some((name.trim_end(), rest.strip_suffix(')')?))
}
