/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `sumac run <deck>`: do what a netlist asks for.

use sumac::raw::{remove_file, Format, RawWriter};
use sumac::{same_file, with_room, About, BinWidth, Cancel, Control, Design, Error, ErrorKind, Line, LoadOptions, PlotInfo, Rules, Sink, Step};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::Instant;

const USAGE: &str = "usage: sumac run <deck> [--raw FILE] [--points-only] [--stats FILE]
                 [--reltol X] [--temp C] [--param NAME=VALUE]...
                 [--alter NAME=VALUE]... [--bin-width per-finger|total]
                 [--threads N] [--json] [--quiet] [--write-outside]
       sumac --version";

const HELP: &str = "
Does what a SPICE netlist asks for: runs its analyses, once for each step of a sweep, and
prints the results. Warnings and errors go to standard error.

  --raw FILE          write the waveforms to FILE, a binary raw file as ngspice writes it
  --points-only       leave out of it the rows of a transient analysis at which the circuit
                      was not solved; they are there for the charge that flowed
  --stats FILE        write sizes, times and work done to FILE, as JSON
  --reltol X          relative tolerance, instead of the netlist's (default 1e-3)
  --temp C            temperature in degrees Celsius, instead of the netlist's
  --param NAME=VALUE  replace a top-level .param; may be repeated
  --alter NAME=VALUE  replace a value of the netlist: of a device (r1=2k), a parameter of
                      one ('m1[w]=3u') or of a model ('rm(tc1)=1m'); may be repeated
  --bin-width WHICH   the width that picks a transistor's model bin: per-finger, as
                      foundry kits expect (default), or total
  --threads N         threads for the work: for the steps of a sweep, which run side by side,
                      or within a single run; the result does not depend on it
  --json              print the results as one JSON object, for a program to read
  --quiet             print no results, only warnings and errors
  --write-outside     let the netlist write files outside the current folder

Numbers may have a SPICE suffix, as in 10u or 2meg. A value given here is used instead of
all those that a .step or .temp card has for the same thing. The exit code is 0 if everything
was done, 1 after an error, 2 if the command line is wrong, 3 after a bug in the simulator,
and 130 after Ctrl-C. The manual is docs/manual.md in the source.";

#[derive(Debug, Default)]
struct Args {
    deck: PathBuf,
    raw: Option<PathBuf>,
    points_only: bool,
    stats: Option<PathBuf>,
    reltol: Option<f64>,
    temp: Option<f64>,
    params: Vec<(String, f64)>,
    alter: Vec<(String, f64)>,
    bin_width: BinWidth,
    threads: Option<usize>,
    json: bool,
    quiet: bool,
    write_outside: bool,
    help: bool,
}

/// A number as the netlist has it, `10u` or `2meg`: the same to the last bit, so that a value
/// given here is the one that the netlist would have had.
fn number(option: &str, s: &str) -> Result<f64, String> {
    sumac::number(s).ok_or_else(|| format!("{option}: '{s}' is not a number"))
}

fn parse(args: &[OsString]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut deck = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        // Only file names need not be text.
        let option = arg.to_str().unwrap_or("");
        let shown = arg.to_string_lossy();
        let mut value = || match args.next() {
            Some(v) if !v.to_str().is_some_and(|v| v.starts_with("--")) => Ok(v),
            _ => Err(format!("{shown} needs a value")),
        };
        let text = |v: &OsString| v.to_str().map(str::to_owned).ok_or_else(|| format!("{shown}: not valid UTF-8"));
        match option {
            "--raw" => out.raw = Some(value()?.into()),
            "--points-only" => out.points_only = true,
            "--stats" => out.stats = Some(value()?.into()),
            "--reltol" => out.reltol = Some(number(option, &text(value()?)?)?),
            "--temp" => out.temp = Some(number(option, &text(value()?)?)?),
            "--param" => {
                let v = text(value()?)?;
                let (name, v) = v.split_once('=').ok_or_else(|| format!("--param {v}: expected NAME=VALUE"))?;
                out.params.push((name.to_string(), number("--param", v)?));
            }
            "--alter" => {
                let v = text(value()?)?;
                let form = "expected NAME=VALUE, as in r1=2k, m1[w]=3u or 'rm(tc1)=1m'";
                let (name, v) = v.rsplit_once('=').ok_or_else(|| format!("--alter {v}: {form}"))?;
                out.alter.push((name.to_string(), number("--alter", v)?));
            }
            "--bin-width" => {
                out.bin_width = match text(value()?)?.as_str() {
                    "per-finger" => BinWidth::PerFinger,
                    "total" => BinWidth::Total,
                    other => return Err(format!("--bin-width {other}: expected per-finger or total")),
                }
            }
            "--threads" => {
                let v = text(value()?)?;
                out.threads = Some(v.parse().map_err(|_| format!("--threads {v}: expected a count"))?);
            }
            "--json" => out.json = true,
            "--quiet" => out.quiet = true,
            "--write-outside" => out.write_outside = true,
            "--help" | "-h" => {
                out.help = true;
                return Ok(out);
            }
            _ if shown.starts_with('-') => return Err(format!("unknown option {shown}")),
            _ => {
                if deck.replace(PathBuf::from(arg)).is_some() {
                    return Err("only one deck can be run at a time".into());
                }
            }
        }
    }
    out.deck = deck.ok_or("no deck given")?;
    if let (Some(raw), Some(stats)) = (&out.raw, &out.stats) {
        if same_file(raw, stats) {
            return Err("--raw and --stats name the same file".into());
        }
    }
    Ok(out)
}

/// Writes the raw file as results arrive; without one, results are dropped.
struct Output {
    raw: Option<RawWriter>,
    points_only: bool,
    /// Begun so far.
    plots: usize,
}

impl Sink for Output {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.plots += 1;
        self.raw.as_mut().map_or(Ok(()), |w| w.begin(info))
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.raw.as_mut().map_or(Ok(()), |w| w.point(row))
    }
    fn points_only(&self) -> bool {
        self.points_only
    }
    fn incomplete(&mut self, why: &Error) {
        if let Some(w) = &mut self.raw {
            w.incomplete(why);
        }
    }
    fn end(&mut self) -> Result<(), Error> {
        self.raw.as_mut().map_or(Ok(()), |w| w.end())
    }
}

/// What Ctrl-C asks to stop.
static CANCEL: OnceLock<Cancel> = OnceLock::new();

/// Let the first Ctrl-C stop the run in good order. The second one ends the
/// program at once, as it would have without this.
#[cfg(unix)]
fn stop_on_interrupt() {
    use std::ffi::c_int;
    extern "C" {
        fn signal(number: c_int, handler: usize) -> usize;
    }
    const SIGINT: c_int = 2;
    const SIG_DFL: usize = 0;
    const SIG_IGN: usize = 1;
    // Only does what is allowed in a signal handler.
    extern "C" fn interrupted(_: c_int) {
        if let Some(c) = CANCEL.get() {
            c.request();
        }
        unsafe { signal(SIGINT, SIG_DFL) };
    }
    CANCEL.get_or_init(Cancel::new);
    unsafe {
        // Whoever started the program with interrupts ignored, as nohup and
        // background jobs of scripts do, wants it to stay that way.
        if signal(SIGINT, interrupted as extern "C" fn(c_int) as usize) == SIG_IGN {
            signal(SIGINT, SIG_IGN);
        }
    }
}
#[cfg(not(unix))]
fn stop_on_interrupt() {}

fn load(args: &Args) -> Result<Design, Error> {
    Design::load(&args.deck, &LoadOptions { bin_width: args.bin_width, ..Default::default() })
}

/// Apply the command line's settings.
fn settings(design: &mut Design, args: &Args) -> Result<(), Error> {
    if let Some(t) = args.temp {
        design.set_temp(t)?;
    }
    if let Some(x) = args.reltol {
        design.set_option("reltol", x)?;
    }
    if let Some(n) = args.threads {
        design.set_option("threads", n as f64)?;
    }
    for (name, value) in &args.params {
        design.set_param(name, *value)?;
    }
    for (name, value) in &args.alter {
        design.alter(name, *value)?;
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Success,
    /// Of at least one analysis.
    Failure,
    Interrupted,
}

/// The message of an error. What had been noticed before it goes to standard error first: the
/// cause is often there.
fn told(e: Error) -> String {
    for w in &e.warnings {
        eprintln!("warning: {w}");
    }
    e.to_string()
}

/// Results go to standard output. That nobody reads on, as after `| head`, is no reason to stop:
/// the raw file is still to be written.
fn print(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

/// Shows the steps as they end and keeps what is needed at the end of all.
struct Shown<'a> {
    args: &'a Args,
    about: About,
    /// Whether the title has been shown.
    begun: &'a Cell<bool>,
    /// The number of steps.
    of: usize,
    /// Without their plots.
    steps: Vec<Step>,
    json: Vec<String>,
    stats: Vec<String>,
    load_s: f64,
    /// The warnings and notes that have been shown: each sentence is told once.
    warned: HashSet<String>,
    /// Steps that Ctrl-C has kept from beginning.
    left_out: usize,
    outcome: Outcome,
}

impl Shown<'_> {
    fn warn(&mut self, warnings: &[String]) {
        for w in warnings {
            if self.warned.insert(w.clone()) {
                eprintln!("warning: {w}");
            }
        }
    }

    fn step(&mut self, mut step: Step) {
        let cancelled = |e: &Error| e.kind == ErrorKind::Cancelled;
        if step.error.as_ref().is_some_and(cancelled) {
            self.outcome = Outcome::Interrupted;
            if step.run.is_none() {
                self.left_out += 1;
                return;
            }
        }
        let failed = step.error.is_some() || step.quit.is_some_and(|code| code != 0);
        if failed && self.outcome == Outcome::Success {
            self.outcome = Outcome::Failure;
        }
        let noticed = step.run.as_ref().map(|r| &r.warnings).or(step.error.as_ref().map(|e| &e.warnings));
        self.warn(&noticed.cloned().unwrap_or_default());
        let remarks = step.run.iter().flat_map(|r| &r.remarks).map(ToString::to_string);
        for note in remarks.chain(step.run.iter().flat_map(|r| r.notes.iter().cloned())) {
            if !self.args.quiet && self.warned.insert(note.clone()) {
                eprintln!("note: {note}");
            }
        }
        if self.args.json {
            self.json.push(step.json());
        } else if !self.args.quiet {
            if !self.begun.replace(true) {
                print(&self.about.head());
            }
            // Without a sweep the lines of a block have been shown as they came.
            print(&if step.values.is_empty() { step.rest() } else { step.text(self.of) });
        }
        let which = if step.values.is_empty() { String::new() } else { format!("step {} of {} ({}): ", step.index + 1, self.of, step.label()) };
        let mut errors: Vec<String> = Vec::new();
        let said: Vec<&str> = step.output.iter().filter(|l| l.error).map(|l| &l.text[..]).collect();
        if !step.values.is_empty() {
            errors.extend(said.iter().map(|s| s.to_string()));
        }
        for a in step.run.iter().flat_map(|r| &r.stats.analyses) {
            let Some(e) = a.error.as_ref().map(Error::to_string) else { continue };
            // What a command of a block could not do has been said there.
            if !said.iter().any(|s| s.ends_with(&e)) {
                errors.push(format!("{}: {e}", a.analysis));
            }
        }
        if let Some(e) = &step.error {
            let e = e.to_string();
            // Often it is the failure of an analysis.
            if !errors.iter().any(|known| known.ends_with(&e)) {
                errors.push(e);
            }
        } else if let Some(code) = step.quit.filter(|&code| code != 0) {
            errors.push(format!("the netlist ended with 'quit {code}'"));
        }
        for e in errors {
            eprintln!("error: {which}{e}");
        }
        if self.args.stats.is_some() {
            if self.of == 1 {
                if let Some(run) = &mut step.run {
                    run.stats.load_s = self.load_s;
                    self.stats.push(run.stats.to_json());
                }
            } else {
                self.stats.push(step.stats_json());
            }
        }
        self.steps.push(step.summary());
    }

    /// What stands after the last step.
    fn end(&mut self, warnings: &[String]) {
        self.warn(warnings);
        self.about.exit = match self.outcome {
            Outcome::Success => 0,
            Outcome::Failure => 1,
            Outcome::Interrupted => 130,
        };
        if self.args.json {
            print(&(self.about.json(&self.json, warnings) + "\n"));
        } else if !self.args.quiet {
            print(&self.about.tail(&self.steps));
        }
    }

    /// The text of the file that `--stats` asks for.
    fn stats(&self) -> String {
        match &self.stats[..] {
            [one] if self.of == 1 => format!("{one}\n"),
            all => format!("{{\"load_s\":{:.6},\"steps\":[{}]}}\n", self.load_s, all.join(",")),
        }
    }
}

fn execute(args: &Args, load: impl FnOnce(&Args) -> Result<Design, Error>) -> Result<Outcome, String> {
    let started = Instant::now();
    let mut design = load(args).map_err(told)?;
    let load_s = started.elapsed().as_secs_f64();
    for output in [&args.raw, &args.stats].into_iter().flatten() {
        design.inputs().check_output(output).map_err(|e| e.to_string())?;
    }
    // Until here there is nothing to save, and Ctrl-C ends the program.
    stop_on_interrupt();
    settings(&mut design, args).map_err(told)?;
    let about = About {
        deck: args.deck.display().to_string(),
        title: design.title().to_string(),
        program: concat!("sumac ", env!("CARGO_PKG_VERSION")).into(),
        raw: args.raw.is_some(),
        exit: 0,
    };
    let (head, begun) = (about.head(), Cell::new(false));
    // What a block prints is shown at once.
    let mut line = |line: &Line| {
        if line.error {
            eprintln!("error: {}", line.text);
        } else if !args.json && !args.quiet {
            if !begun.replace(true) {
                print(&head);
            }
            print(&format!("{}\n", line.text));
        }
    };
    let mut shown = Shown {
        args,
        about,
        begun: &begun,
        of: design.step_count().map_err(told)?,
        steps: Vec::new(),
        json: Vec::new(),
        stats: Vec::new(),
        load_s,
        warned: HashSet::new(),
        left_out: 0,
        outcome: Outcome::Success,
    };
    let writer = args.raw.as_deref().map(|p| RawWriter::create(p, Format::Binary)).transpose().map_err(told)?;
    let mut output = Output { raw: writer, points_only: args.points_only, plots: 0 };
    let mut control = Control::new(CANCEL.get().cloned().unwrap_or_default()).on_line(&mut line);
    let outputs = [&args.raw, &args.stats].into_iter().flatten().cloned().collect();
    let rules = Rules { write_outside: args.write_outside, outputs, ..Rules::default() };
    let mut show = |step| {
        shown.step(step);
        Ok(())
    };
    match design.simulate_into(&rules, &mut control, Some(&mut output), &mut show) {
        Ok(outcome) => shown.end(&outcome.warnings),
        // Before the first step.
        Err(e) if e.kind == ErrorKind::Cancelled => shown.outcome = Outcome::Interrupted,
        Err(e) => return Err(told(e)),
    }
    // What goes wrong here must not cost the user the messages of the analyses.
    let written = output.raw.map_or(Ok(()), RawWriter::finish);
    let computed = output.plots > 0;
    let interrupted = shown.outcome == Outcome::Interrupted;
    let none_left = |path: &Path| eprintln!("{}: no file is left, nothing was computed", path.display());
    if let Some(raw) = args.raw.as_deref().filter(|_| !computed && written.is_ok()) {
        none_left(raw);
    }
    if let Some(path) = args.stats.as_deref().filter(|_| interrupted && !computed) {
        // One from an earlier run would be taken for that of this one.
        remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        none_left(path);
    } else if let Some(path) = &args.stats {
        std::fs::write(path, shown.stats()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Err(e) = written {
        // Either the end of the results is missing, or nothing was computed and
        // the file of an earlier run could not be taken away.
        let what = if computed { "is not complete" } else { "is not of this run and could not be removed" };
        return Err(format!("the raw file {what}: {e}"));
    }
    if interrupted {
        if shown.left_out > 0 {
            eprintln!("interrupted: {} of {} steps were not run", shown.left_out, shown.of);
        }
        if let Some(raw) = args.raw.as_ref().filter(|_| computed) {
            eprintln!("interrupted: {} holds what was computed until then", raw.display());
        }
    }
    Ok(shown.outcome)
}

/// The system calls this before the start-up code of Rust, which may be compiled to
/// instructions that an old processor does not have.
#[cfg(all(unix, target_arch = "x86_64"))]
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static CHECK: extern "C" fn() = sumac_num::processor::check_or_exit;

fn main() -> ExitCode {
    // `args` would panic on a file name that is not UTF-8.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some("--version" | "-V") => {
            println!("sumac {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}\n{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("run") => {}
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    let args = match parse(&args[1..]) {
        Ok(a) if a.help => {
            println!("{USAGE}\n{HELP}");
            return ExitCode::SUCCESS;
        }
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    // A bug in a part of the simulator must still end in a message and a status.
    let all = || with_room(|| execute(&args, load)).unwrap_or_else(|e| Err(told(e)));
    match std::panic::catch_unwind(all) {
        Ok(Ok(Outcome::Success)) => ExitCode::SUCCESS,
        Ok(Ok(Outcome::Failure)) => ExitCode::FAILURE,
        // What a shell reports for a program that Ctrl-C ended.
        Ok(Ok(Outcome::Interrupted)) => ExitCode::from(130),
        Ok(Err(e)) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!("error: internal error in the simulator");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac::circuit::{Analysis, Circuit, Device, Kind, Source};

    fn args(s: &str) -> Result<Args, String> {
        parse(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn options_are_read() {
        let a = args("d.cir --raw o.raw --stats s.json --reltol 1e-4 --temp -40 --param w=2u --param n=3meg --alter R1=10u --alter rm(tc1)=-1m --bin-width total --threads 2 --quiet")
            .unwrap();
        assert_eq!(a.deck, PathBuf::from("d.cir"));
        assert_eq!((a.raw, a.stats), (Some("o.raw".into()), Some("s.json".into())));
        assert_eq!((a.reltol, a.temp, a.threads, a.quiet), (Some(1e-4), Some(-40.0), Some(2), true));
        assert_eq!(a.params, vec![("w".to_string(), 2e-6), ("n".to_string(), 3e6)]);
        // The number that the netlist would have, not 10 * 1e-6.
        assert_eq!(a.alter, vec![("R1".to_string(), 1e-5), ("rm(tc1)".to_string(), -1e-3)]);
        assert_eq!(a.bin_width, BinWidth::Total);
    }

    /// Everything after reading the deck, on a circuit built in code.
    #[test]
    fn results_statistics_and_status() {
        let dir = std::env::temp_dir().join(format!("sumac-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (raw, stats) = (dir.join("o.raw"), dir.join("s.json"));
        let divider = |second_source: bool| {
            move |_: &Args| {
                let mut c = Circuit::new("divider");
                let (a, b) = (c.node("a"), c.node("b"));
                let source = |v| Device::new(format!("v{v}"), Kind::VSource, &[a, 0]).with_source(Source::dc(v as f64));
                c.add(source(2)).unwrap();
                c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
                c.add(Device::new("r2", Kind::Resistor, &[b, 0]).with("r", 1e3)).unwrap();
                if second_source {
                    c.add(source(3)).unwrap();
                }
                c.analyses = vec![Analysis::Op];
                Ok(Design::from_circuit(c))
            }
        };
        let mut a = args("deck --reltol 1e-5 --temp 50 --threads 1 --quiet").unwrap();
        (a.raw, a.stats) = (Some(raw.clone()), Some(stats.clone()));
        assert_eq!(execute(&a, divider(false)), Ok(Outcome::Success));
        assert_eq!(sumac::raw::read(&raw).unwrap()[0].signal("b").unwrap(), [1.0]);
        let json = std::fs::read_to_string(&stats).unwrap();
        assert!(json.starts_with("{\"load_s\":") && json.contains("\"unknowns\":3"), "{json}");
        assert_eq!(execute(&a, divider(true)), Ok(Outcome::Failure));
        assert!(std::fs::read_to_string(&stats).unwrap().contains("\"error\""));
        // A parameter that cannot be applied is an error, not ignored.
        a.params.push(("w".into(), 1.0));
        assert!(execute(&a, divider(false)).unwrap_err().contains("'w'"));
        // Interrupted before anything was computed, it leaves no file, old or new.
        // Tested here because the flag is that of the whole program.
        a.params.clear();
        std::fs::write(&raw, "older").unwrap();
        CANCEL.get_or_init(Cancel::new).request();
        assert_eq!(execute(&a, divider(false)), Ok(Outcome::Interrupted));
        assert!(!raw.exists() && !stats.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in
            ["", "a b", "d --raw", "d --bogus", "d --param x", "d --alter r1", "d --temp warm", "d --bin-width x", "d --threads -1"]
        {
            assert!(args(bad).is_err(), "'{bad}' was accepted");
        }
    }
}
