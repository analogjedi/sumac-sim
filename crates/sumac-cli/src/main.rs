/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `sumac run <deck>`: run every analysis in a netlist.

use sumac::raw::{remove_file, Format, RawWriter};
use sumac::{same_file, BinWidth, Cancel, Control, Design, Error, LoadOptions, PlotInfo, Run, Sink};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::Instant;

const USAGE: &str = "usage: sumac run <deck> [--raw FILE] [--stats FILE] [--reltol X] [--temp C]
                 [--param NAME=VALUE]... [--bin-width per-finger|total]
                 [--threads N] [--quiet]
       sumac --version";

const HELP: &str = "
Runs every analysis in a SPICE netlist. Warnings and errors go to standard error.

  --raw FILE          write the results to FILE, a binary raw file as ngspice writes it;
                      without this option they are discarded
  --stats FILE        write sizes, times and work done to FILE, as JSON
  --reltol X          relative tolerance, instead of the netlist's (default 1e-3)
  --temp C            temperature in degrees Celsius, instead of the netlist's
  --param NAME=VALUE  replace a top-level .param; may be repeated
  --bin-width WHICH   the width that picks a transistor's model bin: per-finger, as
                      foundry kits expect (default), or total
  --threads N         threads for the numerical work; the result does not depend on it
  --quiet             leave out the line for each analysis

Numbers may have a SPICE suffix, as in 10u or 2meg. The exit code is 0 if every
analysis has a result, 1 after an error, 2 if the command line is wrong, 3 after a bug
in the simulator, and 130 after Ctrl-C. The manual is docs/manual.md in the source.";

#[derive(Debug, Default)]
struct Args {
    deck: PathBuf,
    raw: Option<PathBuf>,
    stats: Option<PathBuf>,
    reltol: Option<f64>,
    temp: Option<f64>,
    params: Vec<(String, f64)>,
    bin_width: BinWidth,
    threads: Option<usize>,
    quiet: bool,
    help: bool,
}

/// A plain number, or one with a SPICE suffix such as `10u` or `2meg`.
fn number(option: &str, s: &str) -> Result<f64, String> {
    let lower = s.to_ascii_lowercase();
    let suffixes = [
        ("meg", 1e6),
        ("t", 1e12),
        ("g", 1e9),
        ("k", 1e3),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
        ("a", 1e-18),
    ];
    let value = lower.parse::<f64>().ok().or_else(|| {
        let (text, scale) = suffixes.iter().find_map(|&(s, k)| lower.strip_suffix(s).map(|t| (t, k)))?;
        text.parse::<f64>().ok().map(|v| v * scale)
    });
    value.filter(|v| v.is_finite()).ok_or_else(|| format!("{option}: '{s}' is not a number"))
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
            "--stats" => out.stats = Some(value()?.into()),
            "--reltol" => out.reltol = Some(number(option, &text(value()?)?)?),
            "--temp" => out.temp = Some(number(option, &text(value()?)?)?),
            "--param" => {
                let v = text(value()?)?;
                let (name, v) = v.split_once('=').ok_or_else(|| format!("--param {v}: expected NAME=VALUE"))?;
                out.params.push((name.to_string(), number("--param", v)?));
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
            "--quiet" => out.quiet = true,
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

/// Apply the command line's settings and run, writing the raw file on the way.
/// Also says whether there was anything to write, and what went wrong with the
/// file at its end: that must not cost the user the messages of the analyses.
fn run(mut design: Design, args: &Args) -> Result<(Run, bool, Result<(), Error>), Error> {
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
    let writer = args.raw.as_deref().map(|p| RawWriter::create(p, Format::Binary)).transpose()?;
    let mut output = Output { raw: writer, plots: 0 };
    let mut control = Control::new(CANCEL.get().cloned().unwrap_or_default());
    let run = design.run_controlled(&mut output, &mut control)?;
    let written = output.raw.map_or(Ok(()), RawWriter::finish);
    Ok((run, output.plots > 0, written))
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

fn execute(args: &Args, load: impl FnOnce(&Args) -> Result<Design, Error>) -> Result<Outcome, String> {
    let started = Instant::now();
    let design = load(args).map_err(told)?;
    let load_s = started.elapsed().as_secs_f64();
    for output in [&args.raw, &args.stats].into_iter().flatten() {
        design.inputs().check_output(output).map_err(|e| e.to_string())?;
    }
    // Until here there is nothing to save, and Ctrl-C ends the program.
    stop_on_interrupt();
    let (mut run, computed, written) = run(design, args).map_err(told)?;
    run.stats.load_s = load_s;
    for w in &run.warnings {
        eprintln!("warning: {w}");
    }
    for a in &run.stats.analyses {
        match &a.error {
            Some(e) => eprintln!("error: {}: {e}", a.analysis),
            None if !args.quiet => {
                eprintln!("{}: {} points in {:.3} s", a.analysis, a.points, a.seconds)
            }
            None => {}
        }
    }
    let interrupted = run.cancelled().is_some();
    let none_left = |path: &Path| eprintln!("{}: no file is left, nothing was computed", path.display());
    if let Some(raw) = args.raw.as_deref().filter(|_| !computed && written.is_ok()) {
        none_left(raw);
    }
    if let Some(path) = args.stats.as_deref().filter(|_| interrupted && !computed) {
        // One from an earlier run would be taken for that of this one.
        remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        none_left(path);
    } else if let Some(path) = &args.stats {
        std::fs::write(path, run.stats.to_json() + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Err(e) = written {
        // Either the end of the results is missing, or nothing was computed and
        // the file of an earlier run could not be taken away.
        let what = if computed { "is not complete" } else { "is not of this run and could not be removed" };
        return Err(format!("the raw file {what}: {e}"));
    }
    if interrupted {
        if let Some(raw) = args.raw.as_ref().filter(|_| computed) {
            eprintln!("interrupted: {} holds what was computed until then", raw.display());
        }
        return Ok(Outcome::Interrupted);
    }
    Ok(if run.error().is_none() { Outcome::Success } else { Outcome::Failure })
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
    match std::panic::catch_unwind(|| execute(&args, load)) {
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
        let a = args("d.cir --raw o.raw --stats s.json --reltol 1e-4 --temp -40 --param w=2u --param n=3meg --bin-width total --threads 2 --quiet")
            .unwrap();
        assert_eq!(a.deck, PathBuf::from("d.cir"));
        assert_eq!((a.raw, a.stats), (Some("o.raw".into()), Some("s.json".into())));
        assert_eq!((a.reltol, a.temp, a.threads, a.quiet), (Some(1e-4), Some(-40.0), Some(2), true));
        assert_eq!(a.params, vec![("w".to_string(), 2e-6), ("n".to_string(), 3e6)]);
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
            ["", "a b", "d --raw", "d --bogus", "d --param x", "d --temp warm", "d --bin-width x", "d --threads -1"]
        {
            assert!(args(bad).is_err(), "'{bad}' was accepted");
        }
    }
}
