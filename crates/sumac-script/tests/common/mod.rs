/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A host that simulates nothing: its analyses give plots that were made up, and its files
//! lie in the memory.
#![allow(dead_code)]

use sumac_post::{Kind, Problem, Values, Vector};
use sumac_script::{as_number, read, run, Ended, Host, Line, Made, Ran, Said, Sheet};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::rc::Rc;

type Files = Rc<RefCell<BTreeMap<String, Vec<u8>>>>;

#[derive(Default)]
pub struct Stand {
    /// Every call that would change the circuit, as a line.
    pub calls: Vec<String>,
    pub files: Files,
    /// How often it has been asked whether to stop, and when it says so.
    pub asked: RefCell<usize>,
    pub stop_after: Option<usize>,
    /// Whether the deck has cards that are to run when the block has ended.
    pub cards_after: bool,
    /// Whether no circuit comes of the deck.
    pub fault: bool,
    pub seed: u64,
}

struct Open(Files, String);

impl Write for Open {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().entry(self.1.clone()).or_default().extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn vector(name: &str, unit: &str, values: Vec<f64>) -> Vector {
    Vector::new(name, unit, Values::Real(values))
}

fn made(kind: Kind, title: &str, vectors: Vec<Vector>, scale: Option<usize>) -> Made {
    Made { kind, title: title.into(), vectors, scale, rows: None, measured: Vec::new(), tran: None }
}

impl Host for Stand {
    fn title(&self) -> String {
        "small circuit".into()
    }
    fn folder(&self) -> String {
        "decks".into()
    }
    fn constants(&self) -> Result<Vec<(String, f64)>, Problem> {
        Ok(vec![("half".into(), 0.5)])
    }
    fn fault(&self) -> Option<Problem> {
        self.fault.then(|| Problem::new("the circuit is at fault"))
    }
    fn seed(&self) -> u64 {
        self.seed
    }
    /// The circuit is `v1 a 0 2`, `r1 a b 1k`, `r2 b 0 1k`.
    fn analysis(&mut self, words: &[&str]) -> Ran {
        self.calls.push(words.join(" "));
        let one = match words[0] {
            "op" => made(Kind::Op, "Operating Point", vec![vector("v(a)", "V", vec![2.0]), vector("v(b)", "V", vec![1.0]), vector("i(v1)", "A", vec![-1e-3])], None),
            "dc" => {
                let v = vec![0.0, 0.5, 1.0];
                let half = v.iter().map(|x| x / 2.0).collect();
                let i = v.iter().map(|x| -x / 2e3).collect();
                made(Kind::Dc, "DC transfer characteristic", vec![vector("v-sweep", "V", v.clone()), vector("v(a)", "V", v), vector("v(b)", "V", half), vector("i(v1)", "A", i)], Some(0))
            }
            "ac" => {
                let b = Vector::new("v(b)", "V", Values::Complex(vec![[0.5, 0.0], [0.3, -0.4]]));
                made(Kind::Ac, "AC Analysis", vec![vector("frequency", "Hz", vec![1.0, 10.0]), b], Some(0))
            }
            // Without a step, `tran 0 3u`, there is no grid to print on.
            "tran" if words.len() > 2 => Made {
                tran: Some((0.0, as_number(words[1]).unwrap(), as_number(words[2]).unwrap())),
                ..made(Kind::Tran, "Transient Analysis", vec![vector("time", "s", vec![0.0, 1e-6, 3e-6]), vector("v(b)", "V", vec![0.0, 1.0, 2.0])], Some(0))
            },
            other => return Ran { failed: Some(Problem::new(format!("'{other}' cannot be run"))), ..Ran::default() },
        };
        Ran { made: vec![one], ..Ran::default() }
    }
    fn cards(&mut self) -> Ran {
        self.analysis(&["op"])
    }
    fn rest(&mut self, kept: &[usize]) -> Ran {
        self.calls.push(format!("rest {kept:?}"));
        if self.cards_after { self.analysis(&["op"]) } else { Ran::default() }
    }
    fn quantity(&self, name: &str) -> Option<f64> {
        (name == "@r1[r]").then_some(1000.0)
    }
    fn alter(&mut self, target: &str, value: f64) -> Result<(), Problem> {
        self.calls.push(format!("alter {target} {value}"));
        Ok(())
    }
    fn alter_model(&mut self, name: &str, parameter: &str, value: f64) -> Result<(), Problem> {
        self.calls.push(format!("altermod {name}({parameter}) {value}"));
        Ok(())
    }
    fn alter_param(&mut self, name: &str, value: f64) -> Result<(), Problem> {
        self.calls.push(format!("alterparam {name} {value}"));
        Ok(())
    }
    fn option(&mut self, name: &str, value: Option<&str>) -> Result<bool, Problem> {
        let known = matches!(name, "temp" | "reltol" | "method" | "seed");
        if let ("seed", Some(n)) = (name, value) {
            self.seed = n.parse().unwrap();
        }
        if known {
            self.calls.push(format!("option {name} {value:?}"));
        }
        Ok(known)
    }
    fn save(&mut self, items: &[&str]) -> Result<(), Problem> {
        self.calls.push(format!("save {}", items.join(" ")));
        Ok(())
    }
    fn reset(&mut self) -> Result<(), Problem> {
        self.calls.push("reset".into());
        Ok(())
    }
    fn listing(&self) -> Vec<String> {
        vec!["small circuit".into(), "v1 a 0 2".into()]
    }
    fn version(&self) -> String {
        "a stand-in".into()
    }
    fn create(&mut self, path: &str, append: bool) -> Result<Box<dyn Write>, Problem> {
        if path.starts_with('/') {
            return Err(Problem::new(format!("{path} lies outside")));
        }
        let mut files = self.files.borrow_mut();
        let file = files.entry(path.into()).or_default();
        if !append {
            file.clear();
        }
        drop(files);
        Ok(Box::new(Open(self.files.clone(), path.into())))
    }
    fn raw(&mut self, path: &str, append: bool, ascii: bool, plots: &[Sheet]) -> Result<(), Problem> {
        self.calls.push(format!("raw {path} append={append} ascii={ascii}"));
        for s in plots {
            let names: Vec<String> = s.vectors.iter().map(|v| format!("{}[{}]", v.name, v.values.len())).collect();
            self.calls.push(format!("  {}, {}: {}", s.title, s.name, names.join(" ")));
        }
        Ok(())
    }
    fn cancelled(&self) -> bool {
        *self.asked.borrow_mut() += 1;
        self.stop_after.is_some_and(|n| *self.asked.borrow() > n)
    }
}

/// What came of a block.
#[derive(Debug, Default)]
pub struct Heard {
    pub out: String,
    pub err: String,
    pub calls: Vec<String>,
    pub files: BTreeMap<String, String>,
    pub ended: Ended,
}

pub fn lines(text: &str) -> Vec<Line> {
    text.lines().enumerate().map(|(k, l)| Line { place: format!("d:{}", k + 1), text: l.into() }).collect()
}

pub fn with(mut host: Stand, limit: u64, text: &str) -> Heard {
    let mut warned = Vec::new();
    let script = read(&lines(text), &mut |w| warned.push(w)).unwrap_or_else(|p| panic!("{p}\n{text}"));
    let mut heard = Heard::default();
    let (mut out, mut err) = (String::new(), String::new());
    let mut hear = |said: Said| match said {
        Said::Output(line) => out += &format!("{line}\n"),
        Said::Error(line) => err += &format!("{line}\n"),
    };
    heard.ended = run(&script, &mut host, limit, &mut hear);
    (heard.out, heard.err, heard.calls) = (out, err, host.calls);
    // It is asked at the end of every block, and stands here only where that is tested.
    heard.calls.retain(|c| host.cards_after || !c.starts_with("rest "));
    heard.files = host.files.borrow().iter().map(|(n, d)| (n.clone(), String::from_utf8_lossy(d).into_owned())).collect();
    heard
}

pub fn block(text: &str) -> Heard {
    with(Stand::default(), 1000, text)
}

/// The output of a block in which nothing goes wrong.
pub fn output(text: &str) -> String {
    let h = block(text);
    assert_eq!((h.err.as_str(), h.ended.failed), ("", 0), "{text}");
    h.out
}
