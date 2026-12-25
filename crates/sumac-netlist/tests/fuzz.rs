/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists damaged at random. Whatever comes out, circuit or error, nothing may
//! panic, hang, or point to a place that does not exist.
//!
//! `SUMAC_FUZZ=100 cargo test --release --test fuzz` tries a hundred times as
//! many.

mod common;

use sumac_netlist::{BinWidth, Deck, Dialect, Variant};
use std::path::{Path, PathBuf};

/// Decks that together use everything the reader knows.
const SEEDS: &[&str] = &[
    "inverter
.option scale=1u reltol=1e-4
.param vdd=1.8 wp={2*wn} wn=1 $ comment
.subckt inv in out vdd vss wn=1 wp='wn*2' m=1
+ l=0.15
mn out in vss vss nch w={wn} l=l nf=2 ad='wn*0.3' m=m
mp out in vdd vdd pch w=wp l=l
.model nch.0 nmos level=54 lmin=1e-7 lmax=1e-6 wmin=0 wmax=1 vth0={0.4+agauss(0,0.01,3)}
.model pch pmos level=54 vth0=-0.4
.ends inv
x1 a b vdd 0 inv wn='wn' wp = {wp} m=2
x2 b c vdd 0 inv
v1 vdd 0 {vdd}
vin a 0 pulse(0 {vdd} 1n 0.1n 0.1n 5n 10n) ac 1
c1 c 0 10f
.tran 0.1n 20n
.ic v(c)=0
.save v(a) v(x1.out) i(v1) @m.x1.mn[gm]
.end
",
    "everything linear and behavioural
r1 a 0 1k tc1=1m tc2=2u m=2
r2 a b r='1k*(1+0.1*v(a,b)**2)' tc1=1m
r3 b 0 rm w=1u l=5u
.model rm r rsh=100 dw=0.1u tnom=25
c1 a 0 1p ic=0.5
c2 a 0 q='1p*tanh(v(a))'
c3 b 0 c='1p*(1+v(b))'
l1 a c 1n
l2 c 0 2n
k1 l1 l2 0.5
e1 e 0 a b 2
e2 f 0 poly(2) a 0 b 0 1 2 3 4 5 6
e3 g 0 vol='max(v(a),0)+pwl(v(b),0,0,1,2,3,4)'
e4 h 0 table {v(a)} = (0,0) (1,2) (3,4)
e5 h2 0 a 0 table = {(0,0) (1,2)}
e6 h3 0 a 0 1 2 3
g1 e 0 value={1m*v(e)*(v(f)>1 ? 2 : 3)}
v1 a 0 dc 1 sin(0 1 1meg 0 0 90)
f1 e 0 v1 2
h1 i 0 v1 1k
b1 b 0 i=1m*v(b)+ddt(1p*v(b))+i(l1)*temper
b2 j 0 v=sin(time*1e6)+abs(v(a))^0.5-limit(v(b),-1,1)
d1 e 0 dm 2 off
.model dm d is=1e-14
q1 e f 0 qn area=2
.model qn npn bf=100
s1 e 0 a b sm on
.model sm sw vt=0.5
w1 e 0 v1 wm
.model wm csw it=1m
.ac dec 10 1 1g
.dc v1 0 1 0.1 temp 0 100 50
.noise v(e) v1 dec 10 1 1g
.nodeset v(e)=1
.print tran v(e) i(r1)
.option method=gear temp=50
",
    "conditions and functions
.func f(x,y) {x*y+k}
.param k=2 corner=1 a='f(2,3)' b={a>5 ? 1 : 2} c={b*temper/27}
.global vdd!
.if (corner==1)
.param r=1k
.subckt cell p
r1 p vdd! {r}
.ends
.elseif (corner==2)
.param r=2k
.else
.param r={3*k}
.endif
x1 a cell m=3
x2 a cell
v1 vdd! 0 1
i1 a 0 pwl(0 0 1n 1m 3n 0) r=0 td=1n
v2 b 0 exp(0 1 1n 1n 5n 1n)
v3 c 0 sffm(0 1 1meg 5 1k)
v4 d 0 am(1 0 1 1k 1meg)
r2 b c {agauss(1000,10,3)}
r3 d 0 {gauss(1000,0.1,3)+aunif(0,1)+unif(1,0.1)+limit(1,1)}
.measure tran x max v(a)
.control
run
.endc
.temp 85
.probe v(a)
.op
",
];

/// Things that mean something to the reader.
const PIECES: &[&str] = &[
    "(", ")", "{", "}", "'", "\"", "=", ",", "+", "-", "*", "/", "**", "^", "\\", "\\\\", "?", ":", "$", ";", "//", "\n", "\n+ ", " ", "\t", "\r\n",
    ".", ".subckt ", ".ends", "\n.ends\n", ".model ", ".param ", "\n.if (1)\n", "\n.else\n", "\n.endif\n", ".lib ", ".include ", ".end", "\n.control\n",
    "v(", "i(", "ddt(", "poly(", "table", "agauss(", "temper", "time", "1e", "1e308", "-1e308", "0", "-0", "1e-320", "meg", "99999999999999999999",
    "m=", "m=0", "nf=0", "l=", "w=1e30", "x1", "r1 a a 1", "0x", "é", "µ", "\u{0}", "\u{b}", "&&", "||", "==", "!", "%", "<", ">=", "#", "@", "[", "]",
];

/// A small generator, so that every failure can be repeated.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let x = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn boundary(s: &str, mut at: usize) -> usize {
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn damage(text: &mut String, r: &mut Random) {
    let from = boundary(text, r.below(text.len() + 1));
    let longest = 1 << r.below(7);
    let to = boundary(text, (from + r.below(longest)).min(text.len())).max(from);
    match r.below(8) {
        // Cut something out, repeat it, or replace it.
        0 => text.replace_range(from..to, ""),
        1 => {
            let part = text[from..to].to_string();
            let at = boundary(text, r.below(text.len() + 1));
            text.insert_str(at, &part);
        }
        2 | 3 => text.insert_str(from, PIECES[r.below(PIECES.len())]),
        4 => text.replace_range(from..to, PIECES[r.below(PIECES.len())]),
        // The same with whole lines and words.
        5 => {
            let lines: Vec<&str> = text.lines().collect();
            let (a, b) = (r.below(lines.len()), r.below(lines.len()));
            let mut lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            if !lines.is_empty() {
                lines.swap(a, b);
            }
            *text = lines.join("\n");
        }
        _ => {
            let words: Vec<(usize, &str)> = text.split([' ', '\n', '=', '(', ')', ',']).map(|w| (w.as_ptr() as usize - text.as_ptr() as usize, w)).collect();
            let ((at, old), (_, new)) = (words[r.below(words.len())], words[r.below(words.len())]);
            let new = new.to_string();
            text.replace_range(at..at + old.len(), &new);
        }
    }
}

/// Reads and expands a deck, and checks the place of an error. Returns whether
/// there was a circuit.
fn survives(text: &str, path: &Path, dialect: &Dialect) -> bool {
    let result = Deck::parse(text, path, dialect).and_then(|d| {
        let one = d.elaborate(&Variant::default())?;
        let again = d.elaborate(&Variant::default())?;
        assert_eq!(one.devices.len(), again.devices.len());
        Ok(one)
    });
    match result {
        Ok(c) => {
            for d in &c.devices {
                assert!(d.nodes.iter().all(|n| (*n as usize) < c.node_count()) && d.controls.iter().all(|k| (*k as usize) < c.devices.len()));
                assert!(d.model.is_none_or(|m| (m as usize) < c.models.len()));
                assert!(d.params.iter().all(|(_, v)| v.is_finite()), "{}: {:?}", d.name, d.params);
                assert!(d.source.as_ref().is_none_or(|s| s.check().is_ok()));
            }
            for card in &c.models {
                assert!(card.params.iter().all(|(_, v)| v.is_finite()), "{}: {:?}", card.name, card.params);
            }
            true
        }
        Err(e) => {
            assert!(!e.message.is_empty() && e.message.len() < 1000, "{e}");
            assert!(e.file != path || e.line <= text.lines().count(), "{e}");
            false
        }
    }
}

/// Tries the texts `one(0)`, `one(1)`, ... and reports the first that panics.
/// Returns the number of texts and how many of them were a circuit.
fn all(few: usize, one: impl Fn(usize) -> String + Sync, run: impl Fn(&str, usize) -> bool + Sync) -> (usize, usize) {
    const THREADS: usize = 2;
    let good = std::sync::atomic::AtomicUsize::new(0);
    let n = few * std::env::var("SUMAC_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    std::thread::scope(|scope| {
        for t in 0..THREADS {
            let (one, run, good) = (&one, &run, &good);
            // The default stack of a thread, on which the simulator may run too.
            std::thread::Builder::new()
                .stack_size(2 << 20)
                .spawn_scoped(scope, move || {
                    for k in (t..n).step_by(THREADS) {
                        let text = one(k);
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&text, k)));
                        match result {
                            Ok(ok) => drop(good.fetch_add(ok as usize, std::sync::atomic::Ordering::Relaxed)),
                            Err(_) => {
                                println!("number {k}: {text:?}");
                                panic!("number {k} panics");
                            }
                        }
                    }
                })
                .unwrap();
        }
    });
    (n, good.into_inner())
}

#[test]
fn the_seeds_are_valid() {
    for text in SEEDS {
        let c = Deck::parse(text, Path::new("seed.cir"), &Dialect::default()).and_then(|d| d.elaborate(&Variant::default()));
        c.unwrap_or_else(|e| panic!("{e}\n{text}"));
    }
}

#[test]
fn damaged_decks_do_not_panic() {
    let one = |k: usize| {
        let mut r = Random(k as u64);
        let mut text = SEEDS[k % SEEDS.len()].to_string();
        for _ in 0..1 + r.below(4) {
            damage(&mut text, &mut r);
        }
        text
    };
    let dialects = [BinWidth::PerFinger, BinWidth::Total].map(|bin_width| Dialect { bin_width, ..Dialect::default() });
    let (n, good) = all(3000, one, |text, k| survives(text, Path::new("seed.cir"), &dialects[k % 2]));
    println!("{n} damaged decks: {good} still are a circuit, {} give an error", n - good);
    // Otherwise the test would not test much.
    assert!(good > n / 20 && good < n * 19 / 20);
}

#[test]
fn nonsense_does_not_panic() {
    let one = |k: usize| {
        let mut r = Random(!(k as u64));
        let mut text = String::from("t\n");
        for _ in 0..r.below(60) {
            text.push_str(PIECES[r.below(PIECES.len())]);
        }
        text
    };
    let (n, good) = all(3000, one, |text, _| survives(text, Path::new("seed.cir"), &Dialect::default()));
    println!("{n} random texts: {good} are a circuit");
}

fn files_below(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_below(&path, found);
        } else if path.extension().is_some_and(|e| e == "spice") && entry.metadata().unwrap().len() < 200_000 {
            found.push(path);
        }
    }
}

/// Damages the files of the process kit, one at a time. The first definition of
/// a subcircuit counts, so what is wrong in a file in front of the library is
/// used by the many devices that follow.
#[test]
fn damaged_kit_files_do_not_panic() {
    let Some(library) = common::sky130() else { return };
    let kit = library.canonicalize().unwrap();
    let kit = kit.ancestors().nth(3).unwrap();
    let mut files = Vec::new();
    files_below(kit, &mut files);
    files.sort();
    let devices = include_str!("data/sky130_tt.inst");
    let pick = |k: usize| &files[Random(k as u64).below(files.len())];
    let one = |k: usize| {
        let mut r = Random(!(k as u64));
        let mut text = std::fs::read_to_string(pick(k)).unwrap_or_default();
        for _ in 0..1 + r.below(8) {
            damage(&mut text, &mut r);
        }
        format!("t\n.option scale=1u\n{text}\n.lib '{}' tt\n{devices}", library.display())
    };
    // The files name others by their place, so the deck has to be there too.
    let (n, good) = all(60, one, |text, k| survives(text, pick(k), &Dialect::default()));
    println!("{n} damaged files of {}: {good} still give a circuit, {} an error", files.len(), n - good);
}
