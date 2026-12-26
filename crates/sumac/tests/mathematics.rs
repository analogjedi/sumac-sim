/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Nothing that Sumac computes comes from the mathematics of the system. The standard
//! library hands `sin`, `exp`, `powf` and their like to the C library, whose results differ
//! in the last bits between systems and between versions of one, and it leaves open how
//! precise they are. `powi` is up to the compiler, and `max` and `min` of 0 and -0 up to
//! the processor. So the same netlist would give other results on another machine.
//!
//! This test reads the sources of all crates, without their tests, and names the lines that
//! call such a function. What to write instead:
//!
//! * `sumac_num::real::sin(x)`: the same bits everywhere, to within half a unit in the last
//!   place, for all functions of one or two numbers;
//! * `sumac_num::math::exp` and `ln`, several times as fast and to within one or two units,
//!   where time counts; code that is generic over `Lane` calls these as `x.exp()`;
//! * `x * x`, or `sumac_num::real::powi(x, n)`;
//! * `sumac_num::math::max(x, 0.0)`.
//!
//! The sources are not in a package of this crate. Where it stands alone there is nothing
//! to check.

use std::path::{Path, PathBuf};

/// Lines that may stay: the file, something of the line, and why its result is the same
/// everywhere or reaches no result.
const EXCEPTIONS: &[(&str, &str, &str)] = &[];

/// Methods of `f64` that call the system, or whose precision the standard library leaves open.
const FUNCTIONS: &[&str] = &[
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "sin_cos",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "exp2",
    "exp_m1",
    "ln_1p",
    "log",
    "log10",
    "log2",
    "powi",
    "hypot",
    "cbrt",
    "gamma",
    "ln_gamma",
    "erf",
    "erfc",
    "to_radians",
    "to_degrees",
    // The compiler may change the order of these and fuse them.
    "algebraic_add",
    "algebraic_sub",
    "algebraic_mul",
    "algebraic_div",
    "algebraic_rem",
];
/// These exist for `Lane`s, too, and there they are Sumac's own. A number of type `f64` is
/// a lane as well, but only code that is generic over lanes gets the functions of the trait.
const OF_LANES: &[&str] = &["exp", "ln", "powf"];
/// What the head of a function or an `impl` says that is generic over lanes.
const LANES: &[&str] = &["Lane", "LaneWith", "SimdLane", "Real"];

/// The text without comments, strings and characters: blanks stand for them, so that every
/// line stays where it is.
fn bare(source: &str) -> String {
    let text: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let at = |k: usize| text.get(k).copied().unwrap_or('\0');
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut k = 0;
    while k < text.len() {
        let start = k;
        if at(k) == '/' && at(k + 1) == '/' {
            while k < text.len() && at(k) != '\n' {
                k += 1;
            }
        } else if at(k) == '/' && at(k + 1) == '*' {
            let mut depth = 0;
            while k < text.len() {
                match (at(k), at(k + 1)) {
                    ('/', '*') => depth += 1,
                    ('*', '/') => depth -= 1,
                    _ => {
                        k += 1;
                        continue;
                    }
                }
                k += 2;
                if depth == 0 {
                    break;
                }
            }
        } else if at(k) == 'r'
            && (at(k + 1) == '"' || at(k + 1) == '#')
            && !(k > 0 && word(at(k - 1)) && at(k - 1) != 'b')
        {
            let marks = (k + 1..).take_while(|&j| at(j) == '#').count();
            if at(k + 1 + marks) != '"' {
                // A name such as r#type.
                out.push(at(k));
                k += 1;
                continue;
            }
            k += marks + 2;
            while k < text.len() && !(at(k) == '"' && (1..=marks).all(|j| at(k + j) == '#')) {
                k += 1;
            }
            k += marks + 1;
        } else if at(k) == '"' {
            k += 1;
            while k < text.len() && at(k) != '"' {
                k += if at(k) == '\\' { 2 } else { 1 };
            }
            k += 1;
        } else if at(k) == '\'' && (at(k + 1) == '\\' || at(k + 2) == '\'') {
            // A character, not a lifetime.
            k += if at(k + 1) == '\\' { 3 } else { 2 };
            while k < text.len() && at(k) != '\'' {
                k += 1;
            }
            k += 1;
        } else {
            out.push(at(k));
            k += 1;
            continue;
        }
        out.extend(text[start..k.min(text.len())].iter().map(|&c| if c == '\n' { '\n' } else { ' ' }));
    }
    out
}

/// Where the item that begins at `from` ends: behind its semicolon or its last brace.
fn end_of_item(text: &str, from: usize) -> usize {
    let mut depth = 0;
    for (k, c) in text[from..].char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth -= 1;
                if c == '}' && depth == 0 {
                    return from + k + 1;
                }
            }
            ';' if depth == 0 => return from + k + 1,
            _ => {}
        }
    }
    text.len()
}

/// Blanks for everything that is only there for tests, and the modules in files of their
/// own that are.
fn without_tests(mut text: String) -> (String, Vec<String>) {
    let mut files = Vec::new();
    while let Some(at) = text.find("#[cfg(test)]") {
        // Another attribute may follow. Its brackets are closed, so they do not end the item.
        let end = end_of_item(&text, at + "#[cfg(test)]".len());
        let item = &text[at..end];
        if let Some(name) = item.strip_suffix(';').and_then(|i| i.rsplit_once("mod ")) {
            files.push(name.1.trim().to_string());
        }
        let blank: String = item.chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect();
        text.replace_range(at..end, &blank);
    }
    (text, files)
}

/// The words in front of every brace that is open at `at`.
fn heads(text: &str, at: usize) -> impl Iterator<Item = &str> {
    // A semicolon in `[L; 3]` ends nothing.
    let (mut open, mut from, mut brackets) = (Vec::new(), 0, 0);
    for (k, c) in text[..at].char_indices() {
        match c {
            '(' | '[' => brackets += 1,
            ')' | ']' => brackets -= 1,
            '{' => open.push((&text[from..k], std::mem::take(&mut brackets))),
            '}' => brackets = open.pop().map_or(0, |o| o.1),
            _ => {}
        }
        if c == '{' || c == '}' || (c == ';' && brackets == 0) {
            from = k + 1;
        }
    }
    open.into_iter().map(|o| o.0)
}

/// The arguments of the call whose bracket opens at the start of `call`, without blanks.
fn arguments(call: &str) -> Vec<String> {
    let (mut depth, mut all) = (0, vec![String::new()]);
    for c in call.chars() {
        depth += match c {
            '(' | '[' | '{' => 1,
            ')' | ']' | '}' => -1,
            _ => 0,
        };
        match c {
            _ if depth == 0 => break,
            ',' if depth == 1 => all.push(String::new()),
            '(' if depth == 1 => {}
            _ if c.is_whitespace() => {}
            _ => all.last_mut().unwrap().push(c),
        }
    }
    all
}

/// Whether `word` stands in `text`, and not only as a part of another word.
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word)
}

/// The lines of a source, without its tests, that leave a result to the system, and what is
/// wrong with each; and the names of its modules that are tests.
fn faults(source: &str) -> (Vec<(usize, String)>, Vec<String>) {
    let (text, files) = without_tests(bare(source));
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(k) = text[from..].find(['.', ':']) {
        let at = from + k;
        from = at + 1;
        let method = text[at..].starts_with('.');
        // `f64::sin` and `<f64>::sin`, but not `Pair::<f64>::sin`
        let before = &text[..at];
        let of = before.strip_suffix('>').and_then(|b| b.rsplit_once('<')).filter(|b| !b.0.ends_with("::"));
        let kind = of.map_or(before, |b| b.1);
        let path = ["f64", "f32"].iter().any(|t| kind.ends_with(t)) && text[at..].starts_with("::");
        if !method && !path {
            continue;
        }
        let rest = text[at + if path { 2 } else { 1 }..].trim_start();
        let name: &str = &rest[..rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len())];
        let call = rest[name.len()..].trim_start();
        if method && !call.starts_with('(') {
            continue;
        }
        let what = if FUNCTIONS.contains(&name) {
            format!("'{name}' is up to the system or the compiler: sumac_num::real has functions that are not")
        } else if OF_LANES.contains(&name) {
            let generic = |h: &str| {
                ["fn", "impl", "trait"].iter().any(|w| has_word(h, w)) && LANES.iter().any(|l| has_word(h, l))
            };
            if method && heads(&text, at).any(generic) {
                continue;
            }
            let own = if name == "powf" { "pow" } else { name };
            format!("'{name}' of a number is that of the system: write sumac_num::real::{own}, or math::exp and ln")
        } else if (name == "max" || name == "min") && call.starts_with('(') {
            // Which of two zeros comes out matters where one of them is written here.
            if !arguments(call).iter().any(|a| ["0.0", "-0.0", "0f64", "0.0_f64", "0."].contains(&a.as_str())) {
                continue;
            }
            format!("'{name}' leaves the sign of a zero to the processor: write sumac_num::math::{name}(x, 0.0)")
        } else {
            continue;
        };
        found.push((text[..at].matches('\n').count() + 1, what));
    }
    (found, files)
}

/// Every source file below `folder`, in order.
fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap_or_else(|e| panic!("{} cannot be read: {e}", folder.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn nothing_is_computed_by_the_system() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("crates/sumac/Cargo.toml").exists() {
        println!("skipped: this crate is not inside the Sumac repository");
        return;
    }
    let mut files = Vec::new();
    let mut crates: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path().join("src"))
        .filter(|p| p.is_dir())
        .collect();
    crates.push(root.join("cosim/host/src"));
    crates.iter().for_each(|folder| sources(folder, &mut files));
    assert!(files.len() > 100, "only {} source files found: did they move?", files.len());

    let (mut lines, mut tests) = (Vec::new(), Vec::new());
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap();
        let (found, modules) = faults(&source);
        // `mod tests;` in a.rs is a/tests.rs, and in lib.rs or mod.rs it is beside it.
        let stem = path.file_stem().unwrap();
        let folder = if stem == "lib" || stem == "main" || stem == "mod" {
            path.parent().unwrap().into()
        } else {
            path.with_extension("")
        };
        for module in modules {
            tests.push(folder.join(format!("{module}.rs")));
            tests.push(folder.join(module));
        }
        for (line, what) in found {
            let text = source.lines().nth(line - 1).unwrap_or("").trim().to_string();
            lines.push((path.clone(), line, what, text));
        }
    }
    let name = |path: &Path| path.strip_prefix(&root).unwrap().display().to_string();
    lines.retain(|(path, ..)| !tests.iter().any(|t| path.starts_with(t)));
    for (file, text, why) in EXCEPTIONS {
        let before = lines.len();
        lines.retain(|l| !(name(&l.0) == *file && l.3.contains(text)));
        assert!(before > lines.len(), "the exception for {file} ({why}) is needed no more: take it out");
    }
    let said: Vec<String> =
        lines.iter().map(|(p, line, what, text)| format!("{}:{line}: {what}\n        {text}", name(p))).collect();
    assert!(
        said.is_empty(),
        "these lines can give other results on another machine (the head of crates/sumac/tests/mathematics.rs says why):\n    {}",
        said.join("\n    ")
    );
}

#[test]
fn calls_are_found_where_they_are_and_nowhere_else() {
    let lines = |source: &str| faults(source).0.iter().map(|f| f.0).collect::<Vec<_>>();
    // Calls on numbers, over two lines, as a path, and a power of a whole number.
    assert_eq!(lines("fn f(x: f64) -> f64 {\n    x.sin() + x.exp()\n        .ln()\n}"), [2, 2, 3]);
    assert_eq!(lines("fn f(v: &[f64]) -> Vec<f64> {\n    v.iter().map(|x| f64::ln(*x)).chain(v.iter().copied().map(f64::sqrt)).collect()\n}"), [2]);
    assert_eq!(
        lines("const A: f64 = 2.0;\nfn f(x: f64) -> f64 { x . powi (2) * x.powf(A) * x.to_radians() }"),
        [2, 2, 2]
    );
    assert_eq!(lines("fn f(x: f64) -> f64 { <f64>::sin(x) + Pair::<f64>::sin(x).0 + x.algebraic_add(1.0) }"), [1, 1]);
    // Zeros of either sign.
    assert_eq!(lines("fn f(x: f64) -> f64 { x.max(0.0) - x.min( -0.0 ) + x.max(1.0) + 10.0.min(x) }"), [1, 1]);
    assert_eq!(lines("fn f(x: f64) -> f64 {\n    f64::max(g(x, 0.0), 0.0) + f64::min(0.0, x)\n        + f64::max(g(0.0), x)\n}"), [2, 2]);
    // Lanes have functions of their own, but not all of them, and not outside generic code.
    assert_eq!(
        lines("fn f<L: Lane>(x: L) -> L {\n    x.exp() + x.ln().powf(x)\n}\nfn g(x: f64) -> f64 { x.exp() }"),
        [4]
    );
    assert_eq!(
        lines("impl<T> A<T>\nwhere\n    T: Real,\n{\n    fn f(x: T) -> T { if x > x { x.exp() } else { x.tan() } }\n}"),
        [5]
    );
    assert_eq!(
        lines("fn f<L: Lane>(x: [L; 2]) -> [L; 2] {\n    let y = [0; 3];\n    x.map(|x| { let y = 1; x.exp() })\n}"),
        []
    );
    assert_eq!(lines("struct Lane;\nfn g(x: f64) -> f64 { x.exp() }"), [2]);
    // Comments, strings and characters are no code, and what follows them is.
    assert_eq!(lines("// x.sin()\n/* x.sin() /* */ x.sin() */\nconst S: &str = \"x.sin() \\\" x.sin()\";\nconst R: &str = r#\"x.sin()\"#;"), []);
    assert_eq!(lines("fn f<'a>(x: &'a f64) -> f64 { let c = '\"'; let d = '\\''; x.sin() }"), [1]);
    // Tests may ask the system: that is what they compare with.
    assert_eq!(
        lines("#[cfg(test)]\nmod tests {\n    fn f(x: f64) -> f64 { x.sin() }\n}\nfn g(x: f64) -> f64 { x.cos() }"),
        [5]
    );
    assert_eq!(
        lines("#[cfg(test)]\n#[rustfmt::skip]\nfn f(x: f64) -> f64 { x.sin() }\nfn g(x: f64) -> f64 { x.cos() }"),
        [4]
    );
    assert_eq!(faults("#[cfg(test)]\nmod checks;\nfn g(x: f64) {}").1, ["checks"]);
    // Functions of the same names that are Sumac's own.
    assert_eq!(lines("fn f(x: f64) -> f64 { real::sin(x) + math::exp(x) + pow(x, 2.0) + self.log.len() as f64 }"), []);
}
