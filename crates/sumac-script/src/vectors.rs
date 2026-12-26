/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The commands of a block that work out expressions: `let`, `print`, `compose`, `define`,
//! and those that write vectors to files.

use crate::commands::{problem, split_assignment, Done};
use crate::plots::{shown, size, Plot};
use crate::run::Block;
use crate::variables::Value;
use crate::words::Digits;
use crate::Sheet;
use sumac_num::real;
use sumac_post::{built_in, digits, eval, parse, parse_list, Function, Plotted, Problem, Row, Table, Values, Vector};

/// Functions of this program that ngspice 47 has not: a deck may define them, as it has to there.
/// Any other is refused there too, but for `vm` and its like, where every `vm(out)` that follows
/// would mean something else.
const FREE: [&str; 17] = [
    "asin", "acos", "arctan", "asinh", "acosh", "int", "sgn", "u", "uramp", "sqr", "min", "max", "pow", "pwr", "pwrs", "atan2", "limit",
];

/// Digits behind the point that `wrdata` writes unless `set numdgt` says otherwise.
const DATA_DIGITS: usize = 8;

/// The most digits that `set numdgt` may ask for: a number has no more than 17.
const MOST_DIGITS: f64 = 30.0;

/// The most points `compose` makes, a guard against a slip of a decimal.
const MOST_POINTS: f64 = 1e7;

/// Width of a page, over which ngspice centres the title of a table, and of a column.
const PAGE: usize = 80;
const COLUMN: usize = 16;

/// The file of `write` without a name.
const RAW_FILE: &str = "rawspice.raw";

/// A vector to be printed or written, and the plot it is drawn in.
struct Item {
    vector: Vector,
    plot: usize,
}

impl Block<'_> {
    /// `let NAME = EXPRESSION`, `let NAME[K] = EXPRESSION`.
    pub(crate) fn let_(&mut self, place: &str, rest: &str) -> Done {
        let text = self.expression(rest)?;
        if text.trim().is_empty() {
            return self.command_text(place, "display");
        }
        let Some((left, value)) = split_assignment(&text) else { return problem("the form is 'let NAME = EXPRESSION'") };
        let (name, index) = match left.strip_suffix(']').and_then(|l| l.rsplit_once('[')) {
            // `@m1[id]` is a name.
            Some((name, index)) if !name.starts_with('@') => (name.trim(), Some(index)),
            _ => (left, None),
        };
        let plain = |c: char| c.is_alphanumeric() || "_.#@:[]$".contains(c);
        // They steer `linearize`, and are the only ones with a minus in their name.
        let grid = matches!(name, "lin-tstart" | "lin-tstop" | "lin-tstep");
        let inside = name.strip_prefix("v(").or(name.strip_prefix("i(")).and_then(|n| n.strip_suffix(')'));
        if name.is_empty() || !(grid || inside.unwrap_or(name).chars().all(plain)) || name.starts_with(|c: char| c.is_ascii_digit()) {
            return problem(format!("'{left}' is no name for a vector"));
        }
        if value.is_empty() {
            return problem(format!("the value of '{name}' is missing"));
        }
        let expr = parse(value)?;
        if let Some(word) = expr.wildcard() {
            return problem(format!("'{word}' stands for several vectors and cannot be the value of one"));
        }
        let new = eval(&expr, &self.view())?;
        match index {
            None => {
                // The vector keeps its place where there is one, else it goes into the plot that
                // its name begins with, or into the current one.
                let (plot, name) = match (self.qualified(name), self.find(name)) {
                    (Some((plot, name)), _) => (plot, name),
                    (None, Ok((plot, _))) => (plot, name),
                    (None, Err(_)) => (self.plots.current_index(), name),
                };
                self.plots.put(plot, Vector { name: name.to_string(), ..new });
                Ok(())
            }
            Some(index) => self.let_element(place, name, index, new),
        }
    }

    fn let_element(&mut self, place: &str, name: &str, index: &str, new: Vector) -> Done {
        let Ok((plot, k)) = self.find(name) else {
            return problem(format!("there is no vector '{name}' of which an element could be set: make it first, 'let {name} = vector(10)'"));
        };
        if index.contains(',') || index.contains('[') {
            return problem(format!("'{name}[{index}]': one element can be set, not a range"));
        }
        let at = self.number(place, index)?.round();
        if new.values.len() != 1 {
            return problem(format!("'{name}[{index}]' takes one value, not {}", new.values.len()));
        }
        let value = new.values.at(0);
        let vector = &mut self.plots.get_mut(plot).vectors[k];
        let n = vector.values.len();
        if !(at >= 0.0 && at < n as f64) {
            return problem(format!("'{name}[{at}]': the vector has {n} elements, from 0 to {}", n - 1));
        }
        match &mut vector.values {
            Values::Real(_) if value[1] != 0.0 => return problem(format!("'{name}' is real and cannot take a complex value")),
            Values::Real(v) => v[at as usize] = value[0],
            Values::Complex(v) => v[at as usize] = value,
        }
        Ok(())
    }

    /// Runs a command that another one stands for.
    fn command_text(&mut self, place: &str, text: &str) -> Done {
        self.command(place, text);
        Ok(())
    }

    pub(crate) fn unlet(&mut self, place: &str, rest: &str) -> Done {
        let mut wrong = Vec::new();
        for w in self.words(rest, Digits::Six)? {
            match self.find(&w.text) {
                // As in ngspice, but there without a word.
                Ok((0, _)) if self.plots.current_index() != 0 && self.qualified(&w.text).is_none() => {
                    self.tell(place, &format!("'unlet' looks in the current plot only: '{0}' of the plot 'const' stays, 'unlet const.{0}' removes it", w.text));
                }
                Ok((plot, k)) if self.plots.get(plot).scale() == Some(k) => {
                    wrong.push(format!("'{}' stays: the other vectors of {} are drawn over it", w.text, self.plots.get(plot).name));
                }
                Ok((plot, k)) => self.plots.remove(plot, k),
                // ngspice says nothing of one that is not there.
                Err(_) => {}
            }
        }
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    /// `define f(a, b) EXPRESSION`; alone it lists what is defined.
    pub(crate) fn define(&mut self, rest: &str) -> Done {
        let text = self.expression(rest)?;
        if text.trim().is_empty() {
            let lines: Vec<String> = self.functions.iter().map(|f| format!("{}({}) = {}\n", f.name, f.arguments.join(","), f.body)).collect();
            self.say(&lines.concat());
            return Ok(());
        }
        let wrong = || Problem::new("the form is 'define NAME(ARGUMENT, ...) EXPRESSION'");
        let (head, body) = text.split_once(')').ok_or_else(wrong)?;
        let (name, arguments) = head.split_once('(').ok_or_else(wrong)?;
        let (name, body) = (name.trim(), body.trim());
        let arguments: Vec<String> = arguments.split(',').map(|a| a.trim().to_string()).collect();
        let word = |t: &str| t.starts_with(|c: char| c.is_alphabetic() || c == '_') && t.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !word(name) || !arguments.iter().all(|a| word(a)) || body.is_empty() {
            return Err(wrong());
        }
        if built_in(name) && !FREE.contains(&name) {
            return problem(format!("'{name}' is a function of this program and stays what it is: take another name"));
        }
        // `define f(x) = x*2` is not ngspice's, but means nothing else.
        let body = body.strip_prefix('=').unwrap_or(body).trim();
        // A body that cannot be read is told here and not where it is used.
        parse(body)?;
        self.functions.retain(|f| f.name != name || f.arguments.len() != arguments.len());
        self.kept += std::mem::size_of::<Function>() + body.len();
        self.functions.push(Function { name: name.into(), arguments, body: body.into() });
        Ok(())
    }

    pub(crate) fn undefine(&mut self, rest: &str) -> Done {
        for w in self.words(rest, Digits::Six)? {
            let name = w.text.to_lowercase();
            self.functions.retain(|f| name != "all" && name != "*" && f.name != name);
        }
        Ok(())
    }

    /// `compose NAME values X ...`, or `compose NAME start=A stop=B step=C` and its relatives.
    pub(crate) fn compose(&mut self, place: &str, rest: &str) -> Done {
        const FORM: &str = "the form is 'compose NAME values X ...' or 'compose NAME start=A stop=B step=C'";
        let text = self.expression(rest)?;
        let text = text.trim();
        let (name, rest) = text.split_once(char::is_whitespace).ok_or_else(|| Problem::new(FORM))?;
        let rest = rest.trim();
        let values = match rest.strip_prefix("values").filter(|r| r.starts_with(char::is_whitespace)) {
            Some(items) => {
                let mut all = Vec::new();
                for expr in parse_list(items)? {
                    let v = eval(&expr, &self.view())?.values;
                    if matches!(v, Values::Complex(_)) {
                        self.tell(place, "'compose' takes the real part of a complex value");
                    }
                    all.extend_from_slice(&v.real_parts());
                    if all.len() as f64 > MOST_POINTS {
                        return problem(format!("'compose' makes 1 to {MOST_POINTS:e} values, not more"));
                    }
                }
                all
            }
            None => self.series(place, rest, FORM)?,
        };
        if values.is_empty() {
            return problem(FORM);
        }
        let plot = self.plots.current_index();
        self.plots.put(plot, Vector::new(name, "", Values::Real(values)));
        Ok(())
    }

    /// The values of `start=A stop=B step=C` and its relatives.
    fn series(&mut self, place: &str, text: &str, form: &str) -> Result<Vec<f64>, Problem> {
        let mut given: Vec<(String, f64)> = Vec::new();
        let mut rest = text;
        while let Some((name, after)) = rest.split_once('=') {
            // A value goes to the name of the next one: `start = 1 + 2 stop = 5`.
            let end = after.find('=').map_or(after.len(), |k| after[..k].trim_end().rfind(char::is_whitespace).unwrap_or(k));
            let x = self.number(place, after[..end].trim())?;
            given.push((name.trim().to_string(), x));
            rest = after[end..].trim_start();
        }
        if !rest.is_empty() || given.is_empty() {
            return problem(form);
        }
        let known = ["start", "stop", "step", "lin", "dec", "oct", "log", "center", "span"];
        if let Some((name, _)) = given.iter().find(|g| !known.contains(&g.0.as_str())) {
            return problem(format!("'compose' knows {}, not '{name}'", known.join(", ")));
        }
        let get = |name: &str| given.iter().find(|g| g.0 == name).map(|g| g.1);
        let (start, stop) = match (get("start"), get("stop"), get("center"), get("span")) {
            (Some(a), Some(b), None, None) => (a, b),
            (None, None, Some(c), Some(s)) => (c - s / 2.0, c + s / 2.0),
            _ => return problem("'compose' needs start and stop, or center and span"),
        };
        let count = |n: f64| match (1.0..=MOST_POINTS).contains(&n) {
            true => Ok(n as usize),
            false => problem(format!("'compose' makes 1 to {MOST_POINTS:e} values, not {n}")),
        };
        // A billionth of a step more, so that rounding does not lose the last value.
        const SLACK: f64 = 1e-9;
        let linear = |n: usize| (0..n).map(|k| if n == 1 { start } else { start + (stop - start) * k as f64 / (n - 1) as f64 }).collect();
        let by = |ratio: f64, n: usize| (0..n).map(|k| start * real::pow(ratio, k as f64)).collect();
        let positive = |what: &str| match start * stop > 0.0 {
            true => Ok(()),
            false => problem(format!("'compose' with {what} needs start and stop of one sign, not {start} and {stop}")),
        };
        match (get("step"), get("lin"), get("dec"), get("oct"), get("log")) {
            (Some(step), None, None, None, None) => {
                if step == 0.0 || (stop - start) / step < 0.0 {
                    return problem(format!("steps of {step} do not lead from {start} to {stop}"));
                }
                let n = count(((stop - start) / step + SLACK).floor() + 1.0)?;
                Ok((0..n).map(|k| start + step * k as f64).collect())
            }
            (None, Some(n), None, None, None) => Ok(linear(count(n.floor())?)),
            (None, None, Some(n), None, None) | (None, None, None, Some(n), None) => {
                let (what, base) = if get("dec").is_some() { ("dec", 10.0f64) } else { ("oct", 2.0) };
                positive(what)?;
                let steps = count(n.floor())? as f64;
                let up = if stop.abs() >= start.abs() { 1.0 } else { -1.0 };
                let n = count((real::ln(stop / start).abs() / real::ln(base) * steps + SLACK).floor() + 1.0)?;
                Ok(by(real::pow(base, up / steps), n))
            }
            (None, None, None, None, Some(n)) => {
                positive("log")?;
                let n = count(n.floor())?;
                Ok(by(if n == 1 { 1.0 } else { real::pow(stop / start, 1.0 / (n - 1) as f64) }, n))
            }
            _ => problem("'compose' needs one of step, lin, dec, oct and log"),
        }
    }

    /// Digits behind the point, from `set numdgt`.
    fn digits(&self, usual: usize) -> usize {
        match self.variables.number("numdgt") {
            Some(n) if n >= 1.0 => n.min(MOST_DIGITS) as usize,
            _ => usual,
        }
    }

    /// Works out the items of `print`, `write` or `wrdata`; `all` and its relatives give the
    /// vectors of a plot.
    fn items(&self, text: &str) -> Result<Vec<Item>, Problem> {
        let mut found = Vec::new();
        for expr in parse_list(text)? {
            let (plot, word) = match self.qualified(expr.text()) {
                Some((plot, word)) => (plot, word),
                None => (self.plots.current_index(), expr.text()),
            };
            if matches!(word, "all" | "allv" | "alli" | "ally") {
                let p = self.plots.get(plot);
                let scale = p.scale().map(|k| &p.vectors[k].name);
                let wanted = |v: &Vector| match word {
                    "allv" => v.unit == "V",
                    "alli" => v.unit == "A",
                    "ally" => Some(&v.name) != scale,
                    _ => true,
                };
                found.extend(p.sorted().into_iter().filter(|v| wanted(v)).map(|v| {
                    let vector = Vector { name: shown(&v.name), ..v.clone() };
                    Item { vector, plot }
                }));
                continue;
            }
            let vector = eval(&expr, &self.view())?;
            let plot = self.plot_of(expr.text());
            found.push(Item { vector, plot });
        }
        Ok(found)
    }

    /// The plot over whose scale an expression is drawn: the first it names, else the current one.
    fn plot_of(&self, text: &str) -> usize {
        let name = |c: char| c.is_alphanumeric() || c == '_';
        let mut best: Option<(usize, usize)> = None;
        for (k, p) in self.plots.iter().enumerate().skip(1) {
            let head = format!("{}.", p.name.to_lowercase());
            let at = text.match_indices(&head).map(|m| m.0).find(|&at| !text[..at].ends_with(name));
            if let Some(at) = at.filter(|at| best.is_none_or(|b| *at < b.1)) {
                best = Some((k, at));
            }
        }
        best.map_or(self.plots.current_index(), |b| b.0)
    }

    pub(crate) fn print(&mut self, _place: &str, rest: &str) -> Done {
        let (text, file) = split_file(rest);
        let file = match file {
            Some((name, append)) => {
                let words = self.words(name, Digits::Six)?;
                match &words[..] {
                    [w] => Some((w.text.clone(), append)),
                    _ => return problem("the name of one file belongs after '>'; to compare, write 'gt'"),
                }
            }
            None => None,
        };
        let text = self.expression(text)?;
        let text = text.trim();
        let (mode, text) = match text.split_once(char::is_whitespace) {
            Some((mode @ ("line" | "col"), rest)) => (mode, rest),
            _ => ("", text),
        };
        let items = self.items(text)?;
        if items.is_empty() {
            return problem("the form is 'print EXPRESSION ...'");
        }
        let places = self.digits(6);
        let show = |x: f64| digits(x, places);
        let one = |v: &Values, k: usize| match v {
            Values::Real(v) => show(v[k]),
            Values::Complex(v) => format!("{},{}", show(v[k][0]), show(v[k][1])),
        };
        let mut out = String::new();
        if mode != "col" && items.iter().all(|i| i.vector.values.len() == 1) {
            for i in &items {
                out += &format!("{} = {}\n", i.vector.name, one(&i.vector.values, 0));
            }
        } else if mode == "line" {
            for i in &items {
                let v = &i.vector.values;
                if v.len() == 1 {
                    out += &format!("{} = {}\n", i.vector.name, one(v, 0));
                    continue;
                }
                // ngspice breaks these lines after five numbers, or three complex ones.
                let width = if matches!(v, Values::Real(_)) { 5 } else { 3 };
                out += &format!("{} = (  ", i.vector.name);
                for k in 0..v.len() {
                    out += &one(v, k);
                    out += if (k + 1) % width == 0 { "\n\t" } else { "\t" };
                }
                out += ")\n";
            }
        } else {
            out = self.table(items, &show);
        }
        self.deliver(&out, file)
    }

    /// The items as a table over the scale of their plot, laid out as ngspice does, but in one
    /// piece: ngspice begins a new page after two columns and after 55 rows. Rows at which nothing
    /// was solved are left out, and the others keep their numbers: `x[k]` is what stands in row `k`.
    fn table(&mut self, items: Vec<Item>, show: &dyn Fn(f64) -> String) -> String {
        let plot = self.plots.get(items[0].plot);
        let title = self.plot_title(plot);
        let scale = plot.scale().map(|k| Vector { name: shown(&plot.vectors[k].name), ..plot.vectors[k].clone() });
        // An item that is the scale stands there already.
        let mut columns: Vec<Vector> = items.into_iter().map(|i| i.vector).filter(|v| scale.as_ref().is_none_or(|s| s.name != v.name)).collect();
        let kind = plot.kind;
        let marks = scale.as_ref().and_then(|s| plot.marks(s.values.len()));
        let shown = |row: usize| marks.as_ref().is_none_or(|m| m.get(row) != Some(&Row::Within));
        let indent = " ".repeat(PAGE.saturating_sub(title.chars().count()) / 2);
        let rule = "-".repeat(PAGE);
        let mut text = format!("{indent}{title}\n{indent}{}\n{rule}\nIndex   ", plot.title);
        if let Some(s) = scale {
            columns.insert(0, Vector { values: Values::Real(s.values.real_parts().into_owned()), ..s });
        }
        let rows = columns.iter().map(|c| c.values.len()).max().unwrap_or(0);
        for c in &columns {
            let width = if matches!(c.values, Values::Real(_)) { COLUMN } else { 2 * COLUMN };
            text += &format!("{:<width$} ", c.name, width = width - 1);
        }
        text += &format!("\n{rule}\n");
        for row in (0..rows).filter(|&row| shown(row)) {
            text += &format!("{row}\t");
            for c in &columns {
                // A shorter vector leaves its place empty.
                match &c.values {
                    Values::Real(v) => match v.get(row) {
                        Some(x) => text += &format!("{}\t", show(*x)),
                        None => text += "\t\t",
                    },
                    Values::Complex(v) => match v.get(row) {
                        Some([re, im]) => text += &format!("{},\t{}\t", show(*re), show(*im)),
                        None => text += "\t\t\t\t",
                    },
                }
            }
            text.push('\n');
        }
        // As data the columns of a table are equally long: a shorter one gets a table of its own.
        while !columns.is_empty() {
            let n = columns[0].values.len();
            let (mut same, others): (Vec<_>, Vec<_>) = columns.into_iter().partition(|c| c.values.len() == n);
            if marks.as_ref().is_some_and(|m| m.len() == n) {
                for c in &mut same {
                    let mut row = 0..;
                    match &mut c.values {
                        Values::Real(v) => v.retain(|_| row.next().is_some_and(shown)),
                        Values::Complex(v) => v.retain(|_| row.next().is_some_and(shown)),
                    }
                }
            }
            self.kept += same.iter().map(size).sum::<usize>();
            self.ended.tables.push(Table { title: title.clone(), analysis: kind, columns: same });
            columns = others;
        }
        text
    }

    /// `write [FILE [X ...]]`: the vectors of the current plot, or those named, as a raw file.
    pub(crate) fn write(&mut self, rest: &str) -> Done {
        let (file, items) = self.file_and_items(rest)?;
        let file = file.unwrap_or_else(|| RAW_FILE.to_string());
        let items = self.items(if items.is_empty() { "all" } else { &items })?;
        let ascii = matches!(self.variables.get("filetype"), Some(Value::Text(t)) if t.eq_ignore_ascii_case("ascii"));
        let append = self.variables.is_set("appendwrite");
        // A plot of a raw file has one scale and as many rows as it.
        let mut sheets: Vec<(usize, usize, Sheet)> = Vec::new();
        for item in items {
            let plot = self.plots.get(item.plot);
            let n = item.vector.values.len();
            let k = match sheets.iter().position(|s| (s.0, s.1) == (item.plot, n)) {
                Some(k) => k,
                None => {
                    let scale = plot.scale().map(|k| &plot.vectors[k]).filter(|s| s.values.len() == n).cloned();
                    let sheet = Sheet { title: self.plot_title(plot), name: plot.title.clone(), vectors: scale.into_iter().collect(), rows: plot.marks(n) };
                    // The signals of a plot come before the numbers that were made of them.
                    let whole = plot.scale().is_some_and(|k| plot.vectors[k].values.len() == n);
                    let at = if whole { sheets.iter().position(|s| s.0 == item.plot).unwrap_or(sheets.len()) } else { sheets.len() };
                    sheets.insert(at, (item.plot, n, sheet));
                    at
                }
            };
            let vector = self.file_vector(plot, item.vector);
            let sheet = &mut sheets[k].2;
            if !sheet.vectors.iter().any(|v| v.name == vector.name) {
                sheet.vectors.push(vector);
            }
        }
        let sheets: Vec<Sheet> = sheets.into_iter().map(|s| s.2).collect();
        self.host.raw(&file, append, ascii, &sheets)?;
        self.say(&format!("{} raw file \"{file}\"\n", if ascii { "ASCII" } else { "binary" }));
        Ok(())
    }

    /// A vector under the name a raw file has for it: that of the signal, or the expression
    /// without blanks, at which readers would end the name.
    fn file_vector(&self, plot: &Plot, vector: Vector) -> Vector {
        let name = match plot.find(&vector.name) {
            Some(k) => plot.vectors[k].name.clone(),
            None => vector.name.split_whitespace().collect(),
        };
        Vector { name, ..vector }
    }

    /// The first word is a file and keeps its case, the rest are expressions.
    fn file_and_items(&self, rest: &str) -> Result<(Option<String>, String), Problem> {
        let end = end_of_word(rest);
        let file = self.words(&rest[..end], Digits::Six)?;
        let items = self.expression(&rest[end..])?.trim().to_string();
        match &file[..] {
            [] => Ok((None, items)),
            [w] => Ok((Some(w.text.clone()), items)),
            _ => problem(format!("'{}' is not the name of one file", &rest[..end])),
        }
    }

    /// `wrdata FILE X ...`: a column of the scale and one of the value for each item.
    pub(crate) fn wrdata(&mut self, rest: &str) -> Done {
        let (file, items) = self.file_and_items(rest)?;
        let (Some(file), false) = (file, items.is_empty()) else { return problem("the form is 'wrdata FILE EXPRESSION ...'") };
        let items = self.items(&items)?;
        let places = self.digits(DATA_DIGITS);
        let single = self.variables.is_set("wr_singlescale");
        let number = |x: f64| {
            let text = format!("{:.*e}", places, x.abs());
            let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
            let exponent: i32 = exponent.parse().unwrap_or(0);
            format!("{}{mantissa}e{exponent:+03} ", if x.is_sign_negative() { '-' } else { ' ' })
        };
        // As wide as a number.
        let heading = |name: &str| format!(" {name:<width$}", width = places + 7);
        let mut columns: Vec<(String, Vector)> = Vec::new();
        for item in items {
            let plot = self.plots.get(item.plot);
            // Without a scale ngspice puts the first vector in its place.
            let scale = plot.scale().or((!plot.vectors.is_empty()).then_some(0)).map(|k| plot.vectors[k].clone());
            let Some(scale) = scale else { return problem(format!("{} has no vectors to write beside '{}'", plot.name, item.vector.name)) };
            if !single || columns.is_empty() {
                columns.push((shown(&scale.name), Vector { values: Values::Real(scale.values.real_parts().into_owned()), ..scale }));
            }
            columns.push((item.vector.name.clone(), item.vector));
        }
        if single && columns.iter().any(|c| c.1.values.len() > columns[0].1.values.len()) {
            return problem("'set wr_singlescale' needs vectors that share the scale of the first");
        }
        let rows = columns.iter().step_by(if single { columns.len() } else { 2 }).map(|c| c.1.values.len()).max().unwrap_or(0);
        let mut text = String::new();
        if self.variables.is_set("wr_vecnames") {
            for (name, v) in &columns {
                text += &heading(name);
                if matches!(v.values, Values::Complex(_)) {
                    text += &heading(name);
                }
            }
            text.push('\n');
        }
        for row in 0..rows {
            for (_, v) in &columns {
                // The shorter vector goes on with its last value.
                let [re, im] = v.values.at(row);
                text += &number(re);
                if matches!(v.values, Values::Complex(_)) {
                    text += &number(im);
                }
            }
            text.push('\n');
        }
        let append = self.variables.is_set("appendwrite");
        self.deliver(&text, Some((file, append)))
    }
}

/// Where the first word of a line ends, quotes and braces taken into account.
fn end_of_word(text: &str) -> usize {
    let mut quote = None;
    let mut braces = 0;
    for (k, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => braces += 1,
            (None, '}') => braces -= 1,
            (None, c) if c.is_whitespace() && braces <= 0 => return k,
            _ => {}
        }
    }
    text.len()
}

/// Parts a line at a `>` or `>>` outside quotes and parentheses: the file behind it, and
/// whether it is added to. In ngspice `print a > 2` writes a file named `2`.
fn split_file(text: &str) -> (&str, Option<(&str, bool)>) {
    let mut quote = None;
    let mut depth = 0;
    for (k, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if text[k + 1..].contains(c) => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, '>') if depth <= 0 => {
                let after = &text[k + 1..];
                return (&text[..k], Some(after.strip_prefix('>').map_or((after, false), |a| (a, true))));
            }
            _ => {}
        }
    }
    (text, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_file_is_named() {
        assert_eq!(split_file("a b > out.txt"), ("a b ", Some((" out.txt", false))));
        assert_eq!(split_file("a >>\"o x\""), ("a ", Some(("\"o x\"", true))));
        assert_eq!(split_file("(a > b) c[x>1]"), ("(a > b) c[x>1]", None));
        assert_eq!(split_file("'a > b'"), ("'a > b'", None));
        assert_eq!((end_of_word("a.raw v(a)"), end_of_word("\"a b\"c d"), end_of_word("{$x}/a b"), end_of_word("a")), (5, 6, 6, 1));
    }
}
