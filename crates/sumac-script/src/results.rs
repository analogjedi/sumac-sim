/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The commands of a block that measure and transform: `meas`, `linearize`, `fft`, `fourier`.

use crate::commands::{problem, Done};
use crate::plots::Plot;
use crate::run::{kind_name, Block};
use crate::words::Digits;
use sumac_post::{fft, fourier, fourier_text, linearize, parse_fourier, parse_list, parse_measure, scalar, short};
use sumac_post::{eval, Kind, Plotted, Problem, Values, Vector, Window, HARMONICS};

/// Standard deviations from the middle of a Gaussian window to its end, unless
/// `set specwindoworder` says otherwise. From ngspice's manual.
const WINDOW_ORDER: f64 = 2.0;

/// The most harmonics that `set nfreqs` may ask for: a table nobody would read to its end.
const MOST_HARMONICS: f64 = 1e4;

impl Block<'_> {
    /// `meas tran NAME ...`: measures on the current plot.
    pub(crate) fn meas(&mut self, place: &str, rest: &str) -> Done {
        let text = self.expression(rest)?;
        let measure = parse_measure(&text)?;
        for note in measure.notes() {
            self.tell(place, note);
        }
        let mut notes = Vec::new();
        let found = measure.measure_noting(&self.view(), &mut notes);
        for note in notes {
            self.tell(place, &note);
        }
        self.keep_measured(found);
        Ok(())
    }

    /// `linearize [SIGNAL ...]`: the rows of a transient analysis on its print step, as a new
    /// plot. `lin-tstart`, `lin-tstop` and `lin-tstep` in the plot take the place of what the
    /// analysis was given.
    ///
    /// ngspice takes the step of the last `tran`, also for the plot of an older one.
    pub(crate) fn linearize(&mut self, _place: &str, rest: &str) -> Done {
        let words = self.words(rest, Digits::Six)?;
        let plot = self.plots.current();
        let (Some(time), Some((mut start, mut step, mut stop))) = (plot.scale(), plot.tran) else {
            return problem(format!("only a transient analysis can be put on an even grid, and '{}' is none", plot.name));
        };
        let mut text = String::new();
        for (name, value) in [("tstart", &mut start), ("tstop", &mut stop), ("tstep", &mut step)] {
            if let Some(k) = plot.find(&format!("lin-{name}")) {
                *value = plot.vectors[k].values.at(0)[0];
                text += &format!("linearize {name} is set to: {}\n", sumac_post::number(*value));
            }
        }
        if step == 0.0 {
            return problem("the analysis was given no step: 'tran STEP STOP' does that, or 'let lin-tstep = STEP'");
        }
        // What `let` added may have another length, and is no signal then.
        let long = |k: &usize| *k != time && plot.vectors[*k].values.len() == plot.vectors[time].values.len();
        let mut wrong = Vec::new();
        let signals: Vec<usize> = if words.is_empty() || words.iter().any(|w| w.text.eq_ignore_ascii_case("all")) {
            (0..plot.count()).filter(long).collect()
        } else {
            let mut found = Vec::new();
            for w in &words {
                match plot.find(&w.text) {
                    Some(k) if k == time || found.contains(&k) => {}
                    Some(k) if long(&k) => found.push(k),
                    Some(_) => wrong.push(format!("'{}' is not as long as time", w.text)),
                    None => wrong.push(format!("there is no signal '{}' in {}", w.text, plot.name)),
                }
            }
            found
        };
        // Without a signal ngspice makes a plot of times alone.
        if !signals.is_empty() {
            let vectors = linearize(plot, &signals, start, step, stop)?;
            let mut new = Plot::new(Kind::Tran, &format!("{} (linearized)", plot.title), vectors, Some(0));
            new.tran = Some((start, step, stop));
            new.heading = plot.heading.clone();
            self.say(&text);
            self.plots.add(new, kind_name(Kind::Tran));
        }
        if wrong.is_empty() { Ok(()) } else { problem(wrong.join("\n")) }
    }

    /// `fft SIGNAL ...`: the spectra of a transient plot on an even grid, as a new plot.
    ///
    /// The rows are transformed as they are. An ngspice that was built without the library
    /// FFTW adds zeros up to a power of two, which moves the lines.
    pub(crate) fn fft(&mut self, _place: &str, rest: &str) -> Done {
        let items = parse_list(&self.expression(rest)?)?;
        if items.is_empty() {
            return problem("the form is 'fft SIGNAL ...'");
        }
        let plot = self.plots.current();
        let Some(time) = plot.scale().filter(|_| plot.kind == Kind::Tran) else {
            return problem(format!("a spectrum is made of a transient analysis, and '{}' is none", plot.name));
        };
        let mut signals: Vec<Vector> = Vec::new();
        for item in &items {
            match item.wildcard() {
                Some(_) => signals.extend(plot.vectors.iter().enumerate().filter(|(k, v)| *k != time && v.values.len() == plot.vectors[time].values.len()).map(|(_, v)| v.clone())),
                // A signal keeps its own name, `v(a)` for `a`.
                None => signals.push(match plot.find(item.text()) {
                    Some(k) => plot.vectors[k].clone(),
                    None => eval(item, &self.view())?,
                }),
            }
        }
        let time = &plot.vectors[time];
        let spectra = fft(time, &signals.iter().collect::<Vec<_>>(), self.window()?)?;
        let rows = time.values.len();
        let (first, last) = (time.values.at(0)[0], time.values.at(rows - 1)[0]);
        let span = (last - first) / (rows - 1) as f64 * rows as f64;
        // The words of ngspice, so that they can be compared.
        let text = format!(
            "FFT: Time span: {} s, input length: {rows}, zero padding: 0\nFFT: Frequency resolution: {} Hz, output length: {}",
            short(span).to_lowercase(),
            short(1.0 / span).to_lowercase(),
            spectra[0].values.len()
        );
        let mut new = Plot::new(Kind::Spectrum, Kind::Spectrum.title(), spectra, Some(0));
        new.heading = plot.heading.clone();
        self.say(&text);
        self.plots.add(new, kind_name(Kind::Spectrum));
        Ok(())
    }

    /// What `set specwindow` asks for.
    fn window(&self) -> Result<Window, Problem> {
        let Some(value) = self.variables.get("specwindow") else { return Ok(Window::default()) };
        let name = value.text(Digits::Six);
        let order = self.variables.number("specwindoworder").unwrap_or(WINDOW_ORDER);
        let known = "none, rectangular, bartlet, triangle, blackman, blackmanharris, hanning, cosine, hamming, gaussian or flattop";
        Window::named(&name, order).ok_or_else(|| Problem::new(format!("'set specwindow = {name}' names no window: {known}")))
    }

    /// `fourier FREQUENCY SIGNAL ...`: the harmonics over the last period, and `thd11` as a
    /// vector for the first signal of the first call.
    ///
    /// ngspice keeps the table as a matrix `fourier11` as well, which no vector here can be.
    pub(crate) fn fourier(&mut self, _place: &str, rest: &str) -> Done {
        self.fouriers += 1;
        let (frequency, items) = parse_fourier(&self.expression(rest)?)?;
        let mut dropped = false;
        let frequency = scalar(&frequency, &self.view(), &mut dropped)?;
        if dropped {
            return problem("the frequency is a complex number");
        }
        let harmonics = self.count_set("nfreqs", HARMONICS as f64, MOST_HARMONICS)?;
        let periods = self.count_set("nperiods", 1.0, f64::from(u32::MAX))?;
        let mut found = Vec::new();
        for item in &items {
            found.push(fourier(self.plots.current(), item, &self.view(), frequency, harmonics, periods).map_err(|p| Problem::new(format!("'{}': {p}", item.text())))?);
        }
        let k = self.plots.current_index();
        for (n, f) in found.into_iter().enumerate() {
            self.say(&fourier_text(&f));
            let name = format!("thd{}{}", self.fouriers, n + 1);
            self.plots.put(k, Vector::new(name, "", Values::Real(vec![f.thd])));
            self.ended.fourier.push(f);
        }
        Ok(())
    }

    /// A variable that is a number of things, at least one.
    fn count_set(&self, name: &str, otherwise: f64, most: f64) -> Result<usize, Problem> {
        let x = match (self.variables.get(name), self.variables.number(name)) {
            (None, _) => otherwise,
            (_, Some(x)) => x,
            (Some(other), None) => return problem(format!("'set {name} = {}' is no number", other.text(Digits::Six))),
        };
        if x.fract() == 0.0 && (1.0..=most).contains(&x) { Ok(x as usize) } else { problem(format!("'set {name}' takes a whole number from 1 to {most}")) }
    }
}
