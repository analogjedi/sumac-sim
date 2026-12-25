/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Watching and stopping runs, and what they leave behind.

use sumac::raw::{self, Format, RawWriter};
use sumac::{Cancel, Control, Design, ErrorKind, LoadOptions, Memory, Progress, Run, Sink};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn design(cards: &str) -> Design {
    let text = format!(
        "t\nv1 in 0 dc 1 ac 1 pulse(0 1 0 1p 1p 1 2)\nv2 low 0 0\nr1 in out 1k\nc1 out 0 1n\nd1 out low dm\n.model dm d is=1e-14\n{cards}\n.end\n"
    );
    Design::parse(&text, Path::new("t.cir"), &LoadOptions::default()).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()))
}

/// Run, and ask for a stop at report number `stop_at`.
fn watched(design: &Design, stop_at: usize, sink: &mut dyn Sink) -> (Run, Vec<Progress>) {
    let cancel = Cancel::new();
    let mut seen = Vec::new();
    let mut each = |p: &Progress| {
        seen.push(*p);
        if seen.len() == stop_at {
            cancel.request();
        }
    };
    let mut control = Control::new(cancel.clone()).on_progress(Duration::ZERO, &mut each);
    let run = design.run_controlled(sink, &mut control).unwrap();
    (run, seen)
}

#[test]
fn every_analysis_reports_and_stops() {
    let cards = [
        (".dc v1 0 1 0.01", 101),
        (".dc v1 0 1 0.1 v2 0 2 1", 33),
        (".dc temp 0 50 1", 51),
        (".dc v1 0 1 0.1 temp 0 50 10", 66),
        (".ac dec 10 1 1meg", 61),
        (".noise v(out) v1 dec 10 1 1meg", 61),
        (".tran 1n 1u", 0),
    ];
    for (card, points) in cards {
        let mut all = Memory::default();
        let (run, seen) = watched(&design(card), 0, &mut all);
        assert!(run.error().is_none(), "{card}: {:?}", run.error());
        let last = seen.last().unwrap();
        assert_eq!(last.reached, last.end, "{card}");
        assert!(seen.windows(2).all(|w| w[0].reached < w[1].reached && w[0].steps < w[1].steps), "{card}");
        if points > 0 {
            assert_eq!((seen.len(), last.end), (points, points as f64), "{card}");
        }

        // Cancelled, it is the beginning of the same result.
        let path = scratch("stop.raw");
        let mut writer = RawWriter::create(&path, Format::Binary).unwrap();
        let (run, seen) = watched(&design(&format!("{card}\n.op")), 5, &mut writer);
        writer.finish().unwrap();
        assert_eq!(seen.len(), 5, "{card}");
        assert_eq!(run.cancelled().unwrap().kind, ErrorKind::Cancelled);
        let errors: Vec<_> = run.stats.analyses.iter().map(|a| a.error.as_ref().unwrap().kind).collect();
        assert_eq!(errors, [ErrorKind::Cancelled; 2], "{card}");
        let plots = raw::read_marked(&path).unwrap();
        assert!(plots.len() == 1 && plots[0].1, "{card}");
        let (got, want) = (&plots[0].0, &all.plots[0]);
        assert!((5..=6).contains(&got.points()), "{card}: {} points", got.points());
        for (got, want) in got.columns.iter().zip(&want.columns) {
            assert_eq!(got[..], want[..got.len()], "{card}");
        }
    }
}

/// Also for a run that failed, and for one written after the fact.
#[test]
fn raw_files_say_which_plots_are_incomplete() {
    let mut memory = Memory::default();
    let (mut run, _) = watched(&design(".op\n.tran 1n 1u"), 6, &mut memory);
    run.plots = memory.plots;
    for format in [Format::Binary, Format::Ascii] {
        let path = scratch("marked.raw");
        raw::write_run(&path, &run, format).unwrap();
        let plots = raw::read_marked(&path).unwrap();
        assert_eq!(plots.iter().map(|p| p.1).collect::<Vec<_>>(), [false, true]);
        assert_eq!(plots[1].0.columns, run.plots[1].columns);
    }
    // Interest is lost by the reader of the results, not by the user.
    struct Full(RawWriter, usize);
    impl Sink for Full {
        fn begin(&mut self, info: &sumac::PlotInfo) -> Result<(), sumac::Error> {
            self.0.begin(info)
        }
        fn point(&mut self, row: &[f64]) -> Result<(), sumac::Error> {
            self.1 += 1;
            if self.1 > 3 {
                return Err(sumac::Error::new(ErrorKind::Io, "full"));
            }
            self.0.point(row)
        }
        fn incomplete(&mut self, why: &sumac::Error) {
            self.0.incomplete(why);
        }
        fn end(&mut self) -> Result<(), sumac::Error> {
            self.0.end()
        }
    }
    let path = scratch("full.raw");
    let mut sink = Full(RawWriter::create(&path, Format::Binary).unwrap(), 0);
    let run = design(".tran 1n 1u").run_into(&mut sink).unwrap();
    sink.0.finish().unwrap();
    assert!(run.error().is_some() && run.cancelled().is_none());
    let plots = raw::read_marked(&path).unwrap();
    assert!(plots[0].1 && plots[0].0.points() == 3);
}

/// Neither a run that is refused, nor one that stops before its first plot, nor
/// a result without plots leaves a file. One from an earlier run stays if this
/// one is refused; if it ran, the old results must not look like its own.
#[test]
fn a_run_without_results_leaves_no_file() {
    let folder = scratch("nothing");
    std::fs::create_dir_all(&folder).unwrap();
    let (path, old, real) = (folder.join("new.raw"), folder.join("old.raw"), folder.join("real.raw"));
    std::fs::write(&old, "older results").unwrap();
    #[cfg(unix)]
    let link = {
        let link = folder.join("link.raw");
        std::os::unix::fs::symlink("real.raw", &link).unwrap();
        link
    };
    #[cfg(not(unix))]
    let link = folder.join("link.raw");
    let cancel = Cancel::new();
    cancel.request();
    for path in [&path, &old, &link] {
        for (cards, refused) in [("", true), (".op\n.tran 1n 1u", false)] {
            let mut writer = RawWriter::create(path, Format::Binary).unwrap();
            let done = design(cards).run_controlled(&mut writer, &mut Control::new(cancel.clone()));
            assert_eq!(done.is_err(), refused);
            assert!(writer.is_empty());
            if let Ok(run) = done {
                writer.finish().unwrap();
                assert!(!old.exists() || path != &old);
                let e = raw::write_run(path, &run, Format::Ascii).unwrap_err();
                assert!(e.kind == ErrorKind::State && e.to_string().contains("no results"), "{e}");
                std::fs::write(&old, "older results").unwrap();
            }
            assert!(!real.exists() && !folder.join("new.raw").exists());
            assert_eq!(std::fs::read_to_string(&old).unwrap(), "older results");
        }
    }
    // With results it is written, through a link too, and replaces what was there.
    for path in [&old, &link] {
        let mut writer = RawWriter::create(path, Format::Binary).unwrap();
        design(".op").run_into(&mut writer).unwrap();
        writer.finish().unwrap();
        assert_eq!(raw::read(path).unwrap().len(), 1);
    }
    #[cfg(unix)]
    assert!(real.exists());
    // A path that cannot be written is known before anything is computed.
    assert_eq!(RawWriter::create(&folder.join("no/such.raw"), Format::Binary).err().unwrap().kind, ErrorKind::Io);
    assert_eq!(RawWriter::create(&folder, Format::Binary).err().unwrap().kind, ErrorKind::Io);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A plot begins with its first point, whatever the analysis: one that fails
/// before it has a result leaves no plot, in memory or in a file.
#[test]
fn an_analysis_without_a_point_leaves_no_plot() {
    // Two sources that disagree across one pair of nodes: nothing can be solved.
    let clash = |card: &str| {
        let text = format!("t\nv1 a 0 dc 1 ac 1\nv2 a 0 2\nr1 a 0 1k\n{card}\n.end\n");
        Design::parse(&text, Path::new("t.cir"), &LoadOptions::default()).unwrap()
    };
    let cards = [
        ".op",
        ".dc v1 0 1 0.5",
        ".dc temp 0 50 25",
        ".dc v1 0 1 0.5 temp 0 50 25",
        ".ac dec 2 1 100",
        ".noise v(a) v1 dec 2 1 100",
        ".tran 1n 10n",
    ];
    for card in cards {
        let run = clash(card).run().unwrap();
        assert!(run.error().is_some(), "{card}");
        assert!(run.plots.is_empty() && run.plot_analysis.is_empty(), "{card}: {} plots", run.plots.len());
        assert_eq!(run.stats.analyses[0].points, 0, "{card}");

        let path = scratch("pointless.raw");
        std::fs::write(&path, "older results").unwrap();
        let mut writer = RawWriter::create(&path, Format::Binary).unwrap();
        clash(card).run_into(&mut writer).unwrap();
        assert!(writer.is_empty(), "{card}");
        writer.finish().unwrap();
        assert!(!path.exists(), "{card}: a file without a point is left");
    }
}
