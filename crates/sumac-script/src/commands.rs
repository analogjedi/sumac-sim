/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The commands of a block that work on its variables, its plots and the circuit.

use crate::plots::{shown, Plot};
use crate::run::{Block, Flow};
use crate::variables::{as_number, Value};
use crate::words::{tokens, Digits, Split, Token, Word};
use sumac_post::{line, Kind, Measured, Plotted, Problem, Values, Vector};

pub(crate) type Done = Result<(), Problem>;

pub(crate) fn problem<T>(message: impl Into<String>) -> Result<T, Problem> {
    Err(Problem::new(message))
}

/// They draw, which this program does not, and whether the first word is the name of a file.
const PICTURES: [(&str, bool); 8] = [
    ("plot", false), ("gnuplot", true), ("hardcopy", true), ("iplot", false), ("asciiplot", false), ("xgraph", true), ("pyplot", true), ("bltplot", false),
];

/// What follows the vectors on the line of a picture and says how to draw them.
const DRAWING: [&str; 27] = [
    "vs", "xlimit", "ylimit", "xl", "yl", "xlog", "ylog", "loglog", "xlabel", "ylabel", "title", "xdelta", "xdel", "ydelta", "ydel", "lingrid", "loggrid", "nogrid",
    "linplot", "combplot", "pointplot", "retraceplot", "nointerp", "samep", "polar", "smith", "smithgrid",
];

/// They would start a program, leave the folder or load code. A deck may do none of that.
const REFUSED: [(&str, &str); 6] = [
    ("shell", "a deck starts no other program"),
    ("system", "a deck starts no other program"),
    ("cd", "a deck stays in the folder it was started in"),
    ("codemodel", "a deck loads no compiled models"),
    ("use", "a deck loads no compiled models"),
    ("edit", "a deck starts no other program"),
];

/// They show something this program has no text for, or steer a terminal. Nothing that comes
/// later is different without them.
const SHOWS: [&str; 23] = [
    "show", "showmod", "inventory", "status", "where", "history", "help", "oldhelp", "state", "devhelp", "sysinfo", "trace", "aspice", "jobs", "rspice",
    "bug", "dump", "mdump", "mrdump", "check_ifparm", "ghelp", "spec_help", "stats",
];

/// Variables that ngspice acts on and this program does not, with what stays as it is. The
/// names are those of ngspice's manual.
const WITHOUT_EFFECT: [(&str, &str); 16] = [
    ("sqrnoise", "noise spectra stay in V/sqrt(Hz)"),
    ("interp", "the rows of a transient analysis stay where they were solved; 'linearize' puts them on a grid"),
    ("ngbehavior", "a deck is read in one way only"),
    ("strict_errorhandling", "the block goes on after an error and the run ends with an error"),
    ("xtrtol", "'option trtol = N' steers the steps"),
    ("rndseed", "'setseed N' chooses the random numbers"),
    ("fourgridsize", "'fourier' needs no grid"),
    ("polydegree", "values between rows lie on straight lines"),
    ("sourcepath", "files are looked for beside the deck"),
    ("plainwrite", "names in a raw file are written in one way only"),
    ("rawfileprec", "a raw file has all digits"),
    ("enable_noisy_r", "a resistance that depends on voltages has no noise"),
    ("nostepsizelimit", "the longest step of 'tran' holds"),
    ("no_auto_gnd", "'gnd' is the node 0"),
    ("noprintscale", "the first column of a table is its scale"),
    ("noclobber", "'>' writes over a file that is there"),
];

impl Block<'_> {
    /// Carries out one command.
    pub(crate) fn command(&mut self, place: &str, text: &str) -> Flow {
        let text = text.trim_start();
        let (word, rest) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
        let rest = rest.trim();
        let name = word.to_lowercase();
        let done = match name.as_str() {
            "echo" => self.echo(rest),
            "set" | "setcs" => self.set(place, rest, name == "setcs"),
            "unset" => self.unset(rest),
            "quit" | "exit" => match self.quit(rest) {
                Ok(code) => return Flow::Quit(code),
                Err(p) => Err(p),
            },
            "let" => self.let_(place, rest),
            "unlet" => self.unlet(place, rest),
            "print" => self.print(place, rest),
            "display" => self.display(rest),
            "compose" => self.compose(place, rest),
            "define" => self.define(rest),
            "undefine" => self.undefine(rest),
            "settype" => self.settype(rest),
            "setscale" => self.setscale(rest),
            "strcmp" => self.strcmp(rest),
            "setplot" => self.setplot(rest),
            "destroy" => self.destroy(rest),
            "op" | "dc" | "ac" | "tran" | "noise" | "tf" | "sens" | "pz" => self.analysis(&name, rest),
            "run" => self.run_cards(rest),
            "alter" => self.alter(place, rest),
            "altermod" => self.alter_model(place, rest),
            "alterparam" => self.alter_param(place, rest),
            "option" | "options" => self.option(place, rest),
            "setseed" => self.seed(place, rest),
            "save" => self.save(rest),
            "reset" => self.reset(),
            "remcirc" => {
                self.circuit().map(|()| self.removed = true)
            }
            // A signal that does not exist is told where it is asked for, so that no plot has a
            // vector without values.
            "remzerovec" => Ok(()),
            "write" => self.write(rest),
            "wrdata" => self.wrdata(rest),
            "meas" | "measure" => self.meas(place, rest),
            "linearize" => self.linearize(place, rest),
            "fft" => self.fft(place, rest),
            "fourier" => self.fourier(place, rest),
            "listing" => self.listing(place, rest),
            "version" => {
                let version = self.host.version();
                self.say(&version);
                Ok(())
            }
            "rusage" => {
                let elapsed = self.started.elapsed().as_secs_f64();
                self.say(&format!("elapsed since the block began: {elapsed:.3} s"));
                Ok(())
            }
            _ if name.starts_with('!') || name.starts_with('`') => problem("a deck starts no other program"),
            _ => self.other(place, &name, rest),
        };
        done.map_or_else(|p| self.wrong(place, &p.message), |()| Flow::Next)
    }

    /// Commands of ngspice that are not carried out, and words that are none.
    fn other(&mut self, place: &str, name: &str, rest: &str) -> Done {
        if let Some((_, file)) = PICTURES.iter().find(|p| p.0 == name) {
            let words = rest.split_whitespace().skip(usize::from(*file));
            let vectors: Vec<&str> = words.take_while(|w| !DRAWING.contains(&w.to_lowercase().as_str())).collect();
            let write = [&["write", "FILE"], &vectors[..]].concat().join(" ");
            self.tell(place, &format!("'{name}': this program draws nothing; '{write}' or --raw FILE writes the data"));
            return Ok(());
        }
        if name == "optran" {
            self.tell(place, "'optran' has no effect: this program finds an operating point in its own way");
            return Ok(());
        }
        if name == "osdi" {
            self.tell(place, "'osdi' has no effect: compiled Verilog-A models are not loaded");
            return Ok(());
        }
        if let Some((_, why)) = REFUSED.iter().find(|r| r.0 == name) {
            return problem(format!("'{name}' is refused: {why}"));
        }
        if SHOWS.contains(&name) {
            let instead = if name.starts_with("show") { ". 'print @m1[gm]' shows one value of a device" } else { "" };
            self.tell(place, &format!("'{name}' is not a command of this program: nothing is shown{instead}"));
            return Ok(());
        }
        if name.starts_with('.') {
            return problem(format!("'{name}' is a card and belongs outside the block"));
        }
        problem(format!("'{name}' is not a command of this program"))
    }

    // Output.

    /// Writes the text of a command to its file or among the output.
    pub(crate) fn deliver(&mut self, text: &str, file: File) -> Done {
        match file {
            None => {
                self.say(text);
                Ok(())
            }
            Some((path, append)) => {
                let mut file = self.host.create(&path, append)?;
                file.write_all(text.as_bytes()).and_then(|()| file.flush()).map_err(|e| Problem::new(format!("cannot write '{path}': {e}")))
            }
        }
    }

    fn echo(&mut self, rest: &str) -> Done {
        let mut wrong = Vec::new();
        let found = tokens(rest, Split::Files, self, Digits::Six, &mut wrong);
        let (mut words, file) = redirected(found)?;
        let open = words.first().is_some_and(|w| w.text == "-n");
        if open {
            words.remove(0);
        }
        let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        // The text is shown also when a part of it is missing; the message says which. A file is
        // not written then: the part may be missing in its name.
        match (file, open) {
            (None, true) => self.begin_line(&text),
            (Some(_), _) if !wrong.is_empty() => {}
            (file, _) => self.deliver(&format!("{text}{}", if open { "" } else { "\n" }), file)?,
        }
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    fn listing(&mut self, place: &str, rest: &str) -> Done {
        let (words, file) = redirected(self.tokens(rest, Split::Files, Digits::Six)?)?;
        // `e`xpanded or `r`unnable.
        if words.first().is_some_and(|w| w.text.starts_with(['e', 'E', 'r', 'R'])) {
            self.tell(place, "'listing' shows the netlist as it is read: subcircuits stay calls and expressions stay expressions");
        }
        let lines = self.host.listing();
        self.deliver(&(lines.join("\n") + "\n"), file)
    }

    fn quit(&mut self, rest: &str) -> Result<i32, Problem> {
        let words = self.words(rest, Digits::Six)?;
        match words.first() {
            None => Ok(0),
            Some(w) => match w.number.or_else(|| w.text.parse::<f64>().ok()) {
                Some(x) if x.fract() == 0.0 && x.abs() <= f64::from(i32::MAX) => Ok(x as i32),
                _ => problem(format!("the form is 'quit [CODE]', and '{}' is no whole number", w.text)),
            },
        }
    }

    // Variables.

    fn set(&mut self, place: &str, rest: &str, keep_case: bool) -> Done {
        if rest.is_empty() {
            let lines: Vec<String> = self.variables.iter().map(|(n, v)| format!("{n}\t{}\n", v.text(Digits::Six))).collect();
            self.say(&lines.concat());
            return Ok(());
        }
        // What was typed loses its case, what a variable puts in keeps it: `"$inputdir/Out.txt"`.
        let typed = if keep_case { rest.to_string() } else { rest.to_lowercase() };
        let tokens = self.tokens(&typed, Split::Equals, Digits::Six)?;
        for (name, value) in settings(&tokens)? {
            let value = match value {
                None => {
                    // `set l = $k` with a list k takes its first item, and each of the others is
                    // a variable of its own, as in ngspice.
                    if name.starts_with(|c: char| c.is_ascii_digit()) {
                        self.tell(place, &format!("'set' made a variable named '{name}'. The values of a list stand in parentheses: 'set l = ( $k )'"));
                    }
                    Value::On
                }
                Some(words) => match &words[..] {
                    [one] if !(one.parens.first && one.text == "()") => Value::of(one),
                    list => Value::List(list_items(list).iter().map(Value::of).collect()),
                },
            };
            self.assign(place, &name, value)?;
        }
        Ok(())
    }

    /// Gives a variable its value, and does what ngspice does with one of that name.
    fn assign(&mut self, place: &str, typed: &str, value: Value) -> Done {
        let text = value.text(Digits::All);
        let name = &*typed.to_lowercase();
        match name {
            "curplot" => return self.choose(&text),
            "curplottitle" | "curplotname" => {
                let k = self.plots.current_index();
                let plot = self.plots.get_mut(k);
                if name == "curplotname" {
                    plot.title = text;
                } else {
                    plot.heading = Some(text);
                }
                return Ok(());
            }
            "plots" | "batchmode" => return problem(format!("the variable '{name}' cannot be set")),
            "looplimit" if !as_number(&text).is_some_and(|x| x >= 1.0) => return problem("'looplimit' is a number of rounds"),
            "memlimit" if !as_number(&text).is_some_and(|x| x >= 1.0) => return problem("'memlimit' is a number of bytes"),
            _ => {}
        }
        if let Some((_, instead)) = WITHOUT_EFFECT.iter().find(|v| v.0 == name) {
            self.tell(place, &format!("'set {name}' has no effect here: {instead}"));
        }
        let text = (value != Value::On).then_some(text);
        self.variables.set(typed, value);
        // An option of the simulator may be set like a variable: `set temp = 85`.
        self.steer(name, text.as_deref())?;
        Ok(())
    }

    fn unset(&mut self, rest: &str) -> Done {
        for w in self.words(rest, Digits::Six)? {
            if self.steered.contains(&w.text.to_lowercase()) {
                return problem(format!("the option '{}' stays as it is: give it another value, or take all changes back with 'reset'", w.text));
            }
            // One that was not set is no mistake, as in ngspice.
            self.variables.unset(&w.text);
        }
        Ok(())
    }

    /// `strcmp VAR A B`: 0 if they are equal, else the difference of the first bytes that differ.
    fn strcmp(&mut self, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        let [name, a, b] = &words[..] else { return problem("the form is 'strcmp VARIABLE TEXT TEXT'") };
        let (a, b) = (a.text.as_bytes(), b.text.as_bytes());
        let byte = |s: &[u8], k: usize| s.get(k).map_or(0.0, |b| f64::from(*b));
        let k = (0..a.len().max(b.len())).find(|&k| a.get(k) != b.get(k));
        self.variables.set(&name.text, Value::Number(k.map_or(0.0, |k| byte(a, k) - byte(b, k))));
        Ok(())
    }

    // Plots.

    pub(crate) fn plot_title(&self, plot: &Plot) -> String {
        match &plot.heading {
            Some(heading) => heading.clone(),
            None if plot.name == "const" => "Constant values".into(),
            None => self.host.title(),
        }
    }

    /// `setplot NAME`, and the same as `set curplot = NAME`.
    fn choose(&mut self, name: &str) -> Done {
        let k = self.plots.current_index();
        let to = match name.to_lowercase().as_str() {
            "new" => {
                let mut plot = Plot::new(Kind::Other, "unknown", Vec::new(), None);
                plot.heading = Some("Anonymous".into());
                self.plots.add(plot, "unknown");
                return Ok(());
            }
            "previous" if k > 0 => k - 1,
            "next" if k + 1 < self.plots.count() => k + 1,
            "previous" | "next" => {
                return problem(format!("there is no {name} plot; '{}' stays the current one", self.plots.current().name));
            }
            _ => match self.plots.position(name) {
                Some(k) => k,
                None => return problem(self.no_plot(name)),
            },
        };
        self.plots.choose(to);
        Ok(())
    }

    fn no_plot(&self, name: &str) -> String {
        /// So many names are shown. After a loop there may be thousands of plots.
        const SHOWN: usize = 8;
        let mut names: Vec<&str> = self.plots.iter().map(|p| p.name.as_str()).collect();
        if names.len() > SHOWN {
            names.splice(SHOWN / 2..names.len() - SHOWN / 2, ["..."]);
        }
        format!("there is no plot '{name}', only {}", names.join(" "))
    }

    fn setplot(&mut self, rest: &str) -> Done {
        let (words, file) = redirected(self.tokens(rest, Split::Files, Digits::Six)?)?;
        if let Some(name) = words.first() {
            return self.choose(&name.text);
        }
        let mut text = String::from("List of plots available:\n\n");
        for (k, p) in self.plots.iter().enumerate().rev() {
            let mark = if k == self.plots.current_index() { "Current " } else { "\t" };
            text += &format!("{mark}{}\t{} ({})\n", p.name, self.plot_title(p), p.title);
        }
        self.deliver(&text, file)
    }

    fn destroy(&mut self, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        let mut wrong = Vec::new();
        let mut names: Vec<String> = words.into_iter().map(|w| w.text).collect();
        if names.is_empty() {
            names.push(self.plots.current().name.clone());
        }
        for name in names {
            if name.eq_ignore_ascii_case("all") {
                while self.plots.count() > 1 {
                    self.plots.destroy(self.plots.count() - 1);
                }
                self.plots.choose(0);
                continue;
            }
            match self.plots.position(&name) {
                Some(0) => wrong.push("the plot 'const' stays".into()),
                Some(k) => self.plots.destroy(k),
                None => wrong.push(self.no_plot(&name)),
            }
        }
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    // The circuit.

    /// An error once `remcirc` was there.
    fn circuit(&self) -> Done {
        if self.removed { problem("there is no circuit any more: 'remcirc' took it away") } else { Ok(()) }
    }

    fn analysis(&mut self, name: &str, rest: &str) -> Done {
        self.circuit()?;
        let words = self.words(rest, Digits::All)?;
        let mut line = vec![name.to_string()];
        for w in words {
            // `v(out, ref)` is one word of an analysis.
            let open = line.len() > 1 && line.last().is_some_and(|l| l.matches('(').count() > l.matches(')').count());
            match line.last_mut() {
                Some(last) if open => last.push_str(&w.text),
                _ => line.push(w.number.map_or_else(|| w.text.to_lowercase(), crate::words::full)),
            }
        }
        let line: Vec<&str> = line.iter().map(String::as_str).collect();
        let ran = self.host.analysis(&line);
        self.take(ran)
    }

    fn run_cards(&mut self, rest: &str) -> Done {
        self.circuit()?;
        let ran = self.host.cards();
        self.take(ran)?;
        match rest.is_empty() {
            true => Ok(()),
            false => problem(format!("'run {rest}' ran, but writes no file: 'write {rest}' does")),
        }
    }

    /// Results of measurements: shown, kept, and each a vector of the current plot.
    pub(crate) fn measured(&mut self, found: Vec<Measured>) {
        if let Some(first) = found.first() {
            let analysis = match first.analysis {
                Kind::Tran => "Transient Analysis",
                Kind::Ac => "AC Analysis",
                Kind::Dc => "DC Analysis",
                Kind::Noise | Kind::NoiseTotal => "Noise Analysis",
                _ => "Analysis",
            };
            self.say(&format!("\n  Measurements for {analysis}\n\n"));
        }
        for m in found {
            self.keep_measured(m);
        }
    }

    pub(crate) fn keep_measured(&mut self, m: Measured) {
        self.say(&(line(&m) + "\n"));
        if let Some(x) = m.value {
            let k = self.plots.current_index();
            self.plots.put(k, Vector::new(&m.name, "", Values::Real(vec![x])));
        }
        self.ended.measured.push(m);
    }

    /// `alter r1 = 3k`, `alter r1 3k`, `alter m1 w = 2u`, `alter m1 w 2u`, `alter @m1[w] = 2u`.
    fn alter(&mut self, place: &str, rest: &str) -> Done {
        let text = self.expression(rest)?;
        let (target, parameter, value) = assignment(&text, "alter DEVICE [PARAMETER] = VALUE")?;
        let value = self.one_value(place, value)?;
        let target = target.trim_start_matches('@');
        match parameter {
            Some(p) => self.host.alter(&format!("{target}[{p}]"), value),
            None => self.host.alter(target, value),
        }
    }

    /// The same for the parameters of a model card; several models may stand before the parameter.
    fn alter_model(&mut self, place: &str, rest: &str) -> Done {
        const FORM: &str = "altermod MODEL ... PARAMETER = VALUE";
        let text = self.expression(rest)?;
        let (left, value) = match split_assignment(&text) {
            Some((left, value)) => (left.to_string(), value.to_string()),
            None => {
                let words: Vec<&str> = text.split_whitespace().collect();
                let [names @ .., value] = &words[..] else { return problem(format!("the form is '{FORM}'")) };
                (names.join(" "), value.to_string())
            }
        };
        let left: Vec<&str> = left.split_whitespace().collect();
        let (models, parameter) = match &left[..] {
            [one] => match quantity(one) {
                Some((model, parameter)) => (vec![model], parameter),
                None => return problem(format!("the form is '{FORM}'")),
            },
            [models @ .., parameter] if !models.is_empty() => (models.to_vec(), *parameter),
            _ => return problem(format!("the form is '{FORM}'")),
        };
        if parameter == "file" {
            return problem("'altermod ... file = ' is not built: name each parameter");
        }
        let value = self.one_value(place, &value)?;
        for model in models {
            self.host.alter_model(model, parameter, value)?;
        }
        Ok(())
    }

    fn alter_param(&mut self, place: &str, rest: &str) -> Done {
        let text = self.expression(rest)?;
        let (name, parameter, value) = assignment(&text, "alterparam NAME = VALUE")?;
        if let Some(p) = parameter {
            return problem(format!("'alterparam {name} {p}': the parameters of a subcircuit cannot be changed, only those of the top level"));
        }
        let value = self.one_value(place, value)?;
        self.host.alter_param(name, value)
    }

    /// The value of an `alter`: one number, never a vector that is cut to its first.
    fn one_value(&mut self, place: &str, text: &str) -> Result<f64, Problem> {
        if text.trim_start().starts_with('[') {
            return problem("a list of values cannot be put in place of the card's here: change the source in the deck, or let its values follow a parameter");
        }
        let n = self.evaluate(text)?.values.len();
        if n != 1 {
            return problem(format!("'{}' has {n} values, and one is needed", text.trim()));
        }
        self.number(place, text)
    }

    /// Hands an option to the simulator. The numbers of the block have the same seed as those of
    /// the circuit.
    fn steer(&mut self, name: &str, value: Option<&str>) -> Result<bool, Problem> {
        let known = self.host.option(name, value)?;
        if name == "seed" {
            self.random = Default::default();
        }
        if known {
            self.steered.push(name.into());
        }
        Ok(known)
    }

    fn option(&mut self, place: &str, rest: &str) -> Done {
        let tokens = self.tokens(rest, Split::Equals, Digits::Six)?;
        if tokens.is_empty() {
            self.tell(place, "'option' alone does not list the options here");
        }
        let mut wrong = Vec::new();
        for (name, value) in settings(&tokens)? {
            let name = name.to_lowercase();
            let value = match &value.unwrap_or_default()[..] {
                [] => Value::On,
                [one] => Value::of(one),
                many => Value::Text(many.iter().map(|w| Value::of(w).text(Digits::All)).collect::<Vec<_>>().join(" ")),
            };
            let text = (value != Value::On).then(|| value.text(Digits::All));
            match self.steer(&name, text.as_deref()) {
                // As in ngspice, `$temp` gives it back.
                Ok(true) => self.variables.set(&name, value),
                Ok(false) => self.tell(place, &format!("option '{name}' is not supported: ignored")),
                Err(p) => wrong.push(p.message),
            }
        }
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    /// The netlist is read into the circuit again, and the numbers it gives to blocks with it.
    fn reset(&mut self) -> Done {
        self.circuit()?;
        self.host.reset()?;
        for name in std::mem::take(&mut self.steered) {
            self.variables.unset(&name);
        }
        for (name, x) in self.host.constants()? {
            self.plots.put(0, Vector::new(name, "", Values::Real(vec![x])));
        }
        Ok(())
    }

    fn seed(&mut self, place: &str, rest: &str) -> Done {
        let words = self.words(rest, Digits::All)?;
        match &words[..] {
            [w] => self.steer("seed", Some(&w.number.map_or_else(|| w.text.clone(), crate::words::full))).map(|_| ()),
            _ => {
                self.tell(place, "'setseed' without a number changes nothing here: the random numbers are the same in every run");
                Ok(())
            }
        }
    }

    fn save(&mut self, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        if words.is_empty() {
            return problem("the form is 'save SIGNAL ...'");
        }
        let words: Vec<String> = words.into_iter().map(|w| w.text.to_lowercase()).collect();
        self.host.save(&words.iter().map(String::as_str).collect::<Vec<_>>())
    }

    // Vectors that need no expression.

    fn display(&mut self, rest: &str) -> Done {
        let (words, file) = redirected(self.tokens(rest, Split::Files, Digits::Six)?)?;
        let plot = self.plots.current();
        let scale = plot.scale().or((!plot.vectors.is_empty()).then_some(0)).map(|k| &plot.vectors[k].name);
        let mut chosen = Vec::new();
        let mut wrong = Vec::new();
        for w in &words {
            match plot.find(&w.text) {
                Some(k) => chosen.push(&plot.vectors[k]),
                None => wrong.push(format!("there is no vector '{}' in {}", w.text, plot.name)),
            }
        }
        let all = words.is_empty();
        if all {
            chosen = plot.sorted();
        }
        let mut text = String::new();
        if chosen.is_empty() && all {
            text += "There are no vectors currently active.\n";
        } else if !chosen.is_empty() {
            text += "Here are the vectors currently active:\n\n";
            text += &format!("Title: {}\nName: {} ({})\n\n", self.plot_title(plot), plot.name, plot.title);
        }
        for v in chosen {
            let mark = if Some(&v.name) == scale { " [default scale]" } else { "" };
            let kind = if matches!(v.values, Values::Real(_)) { "real" } else { "complex" };
            text += &format!("    {:<20}: {}, {kind}, {} long{mark}\n", shown(&v.name), type_name(&v.unit), v.values.len());
        }
        self.deliver(&text, file)?;
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    /// `settype voltage a b`: what a vector is, for headings and files.
    fn settype(&mut self, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        let [kind, names @ ..] = &words[..] else { return problem("the form is 'settype TYPE VECTOR ...'") };
        let kind = kind.text.to_lowercase();
        let Some((unit, _)) = TYPES.iter().find(|t| t.1 == kind) else {
            let known: Vec<&str> = TYPES.iter().map(|t| t.1).collect();
            return problem(format!("there is no type '{kind}', only {}", known.join(" ")));
        };
        for w in names {
            let (plot, k) = self.find(&w.text)?;
            self.plots.get_mut(plot).vectors[k].unit = unit.to_string();
        }
        Ok(())
    }

    /// `setscale v`: what the vectors of the current plot are drawn over.
    fn setscale(&mut self, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        let [name] = &words[..] else { return problem("the form is 'setscale VECTOR'") };
        let (plot, k) = self.find(&name.text)?;
        if plot != self.plots.current_index() {
            return problem(format!("'{}' is not in the current plot, {}", name.text, self.plots.current().name));
        }
        self.plots.get_mut(plot).scale = Some(k);
        Ok(())
    }

    /// The plot and the place of a vector: in the plot its name begins with, the current one,
    /// or `const`.
    pub(crate) fn find(&self, name: &str) -> Result<(usize, usize), Problem> {
        if let Some((plot, vector)) = self.qualified(name) {
            if let Some(k) = self.plots.get(plot).find(vector) {
                return Ok((plot, k));
            }
        }
        let current = self.plots.current_index();
        for plot in [current, 0] {
            if let Some(k) = self.plots.get(plot).find(name) {
                return Ok((plot, k));
            }
        }
        problem(format!("there is no vector '{name}'"))
    }

    /// `tran1.x`: the plot and the name in it, if there is a plot of that name.
    pub(crate) fn qualified<'n>(&self, name: &'n str) -> Option<(usize, &'n str)> {
        let (plot, vector) = name.split_once('.')?;
        Some((self.plots.position(plot)?, vector)).filter(|v| !v.1.is_empty())
    }
}

/// Units and what ngspice calls a vector of that unit. A type without a symbol of its own stands
/// for itself.
const TYPES: [(&str, &str); 24] = [
    ("", "notype"),
    ("s", "time"),
    ("Hz", "frequency"),
    ("V", "voltage"),
    ("A", "current"),
    ("V/sqrt(Hz)", "voltage-density"),
    ("A/sqrt(Hz)", "current-density"),
    ("degC", "temp-sweep"),
    ("Ohm", "impedance"),
    ("S", "admittance"),
    ("W", "power"),
    ("rad", "phase"),
    ("dB", "decibel"),
    ("V^2", "voltage^2"),
    ("A^2", "current^2"),
    ("V^2/Hz", "voltage^2-density"),
    ("A^2/Hz", "current^2-density"),
    ("C", "charge"),
    ("F", "capacitance"),
    ("temperature", "temperature"),
    ("res-sweep", "res-sweep"),
    ("s-param", "s-param"),
    ("pole", "pole"),
    ("zero", "zero"),
];

pub(crate) fn type_name(unit: &str) -> &'static str {
    TYPES.iter().find(|t| t.0 == unit).map_or("notype", |t| t.1)
}

/// The name of a file that output goes to, and whether it is added to what is there.
pub(crate) type File = Option<(String, bool)>;

/// The words, and the file after `>` or `>>`.
pub(crate) fn redirected(tokens: Vec<Token>) -> Result<(Vec<Word>, File), Problem> {
    let mut words = Vec::new();
    let mut file = None;
    let mut tokens = tokens.into_iter();
    while let Some(token) = tokens.next() {
        match token {
            Token::Word(w) => words.push(w),
            Token::To(append) => match tokens.next() {
                Some(Token::Word(w)) if !w.text.is_empty() && file.is_none() => file = Some((w.text, append)),
                Some(Token::Word(_)) if file.is_some() => return problem("the output can go to one file only"),
                _ => return problem("the name of a file is missing after '>'"),
            },
            _ => {}
        }
    }
    Ok((words, file))
}

/// A name and the words of its value.
type Setting = (String, Option<Vec<Word>>);

/// `a=1 b = ( 2 3 ) c`: names, and their values if they have one.
fn settings(tokens: &[Token]) -> Result<Vec<Setting>, Problem> {
    let mut out = Vec::new();
    let mut k = 0;
    // The word at `k` with all that is glued to it.
    let whole = |k: &mut usize| -> Option<Word> {
        let Some(Token::Word(first)) = tokens.get(*k) else { return None };
        let mut word = first.clone();
        *k += 1;
        while tokens.get(*k) == Some(&Token::Glue) {
            match tokens.get(*k + 1) {
                Some(Token::Equals) => word.join(&Word { text: "=".into(), ..Word::default() }),
                Some(Token::Word(w)) => word.join(w),
                _ => {}
            }
            *k += 2;
        }
        Some(word)
    };
    while k < tokens.len() {
        let name = match &tokens[k] {
            Token::Word(w) if w.text.contains(['(', ')']) => return problem(format!("'{}' is no name", w.text)),
            Token::Word(w) => w.text.clone(),
            Token::Glue => {
                k += 1;
                continue;
            }
            _ => return problem("a name is missing before '='"),
        };
        k += 1;
        let after = k + usize::from(tokens.get(k) == Some(&Token::Glue));
        if tokens.get(after) != Some(&Token::Equals) {
            out.push((name, None));
            continue;
        }
        k = after + 1;
        k += usize::from(tokens.get(k) == Some(&Token::Glue));
        let Some(first) = whole(&mut k) else { return problem(format!("the value of '{name}' is missing after '='")) };
        let mut words = vec![first];
        // A list goes on to its parenthesis; `(a)` in one word is a text.
        if words[0].parens.first {
            let mut open = words[0].parens.open;
            while open > 0 {
                let Some(w) = whole(&mut k) else { return problem(format!("')' is missing at the end of the list '{name}'")) };
                open += w.parens.open;
                words.push(w);
            }
        }
        if let [_, .., last] = &words[..] {
            if !last.parens.last {
                return problem(format!("a blank is missing behind the ')' of the list '{name}'"));
            }
        }
        out.push((name, Some(words)));
    }
    Ok(out)
}

/// The words of a list without its parentheses, if one stands around all of them.
pub(crate) fn list_items(words: &[Word]) -> Vec<Word> {
    let mut items = words.to_vec();
    let mut open = 0;
    // Behind which word all parentheses are closed for the first time.
    let closed = words.iter().position(|w| {
        open += w.parens.open;
        open <= 0
    });
    match &mut items[..] {
        [first, .., last] if first.parens.first && last.parens.last && closed == Some(words.len() - 1) => {
            first.text.remove(0);
            last.text.pop();
        }
        [one] if one.parens.first && one.text == "()" => one.text.clear(),
        _ => {}
    }
    items.retain(|w| !w.text.is_empty());
    items
}

/// `NAME = VALUE`, at the first `=` that is not part of a comparison or inside brackets.
pub(crate) fn split_assignment(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (k, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '=' if depth == 0 => return Some((text[..k].trim(), text[k + 1..].trim())),
            _ => {}
        }
    }
    None
}

/// `m1[w]` or `@m1[w]`: the device and the parameter.
fn quantity(text: &str) -> Option<(&str, &str)> {
    let (name, rest) = text.trim_start_matches('@').split_once('[')?;
    Some((name, rest.strip_suffix(']')?.trim())).filter(|q| !q.0.is_empty() && !q.1.is_empty())
}

/// What stands in an `alter`: device, parameter, value.
fn assignment<'t>(text: &'t str, form: &str) -> Result<(&'t str, Option<&'t str>, &'t str), Problem> {
    let wrong = || Problem::new(format!("the form is '{form}'"));
    let (left, value) = match split_assignment(text) {
        Some(found) => found,
        None => {
            // Without `=` a second name is a parameter only if a value follows it.
            let (first, rest) = text.trim().split_once(char::is_whitespace).ok_or_else(wrong)?;
            let rest = rest.trim();
            let name = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
            let (word, value) = rest.split_at(name);
            // `r1 x -2` gives parameter `x` a value, `r1 x - 2` is a difference.
            let begins = |v: &str| {
                let signed = v.strip_prefix(['-', '+']).unwrap_or(v);
                signed.starts_with(|c: char| c.is_alphanumeric() || "_.@([".contains(c))
            };
            let parameter = word.starts_with(char::is_alphabetic) && value.starts_with(char::is_whitespace) && begins(value.trim_start());
            match parameter {
                true => return Ok((first, Some(word), value.trim())),
                false => (first, rest),
            }
        }
    };
    if value.is_empty() {
        return Err(wrong());
    }
    let words: Vec<&str> = left.split_whitespace().collect();
    match words[..] {
        [one] => match quantity(one) {
            Some((device, parameter)) => Ok((device, Some(parameter), value)),
            None => Ok((one, None, value)),
        },
        [device, parameter] => Ok((device, Some(parameter), value)),
        _ => Err(wrong()),
    }
}
