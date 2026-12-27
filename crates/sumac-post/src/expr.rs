/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Expressions over results: `v(out)*i(vdd)`, `vdb(out)[3]`, `mean(a) > 0.5 ? 1 : 0`.
//!
//! This is the language of ngspice's `print` and `let`. Two spellings of it exist, and the
//! place decides which one is read:
//!
//! * outside quotes, `=` compares, and `**`, `==`, `!=`, `&&`, `||` and `!` are mistakes, as in
//!   ngspice; the message names the right spelling;
//! * inside `'...'`, `{...}` and `par('...')` the operators of parameters and behavioural
//!   sources hold, where those are the usual ones. A bare name is a parameter first there.

use crate::number;
use crate::types::Problem;

/// How deep parentheses, functions, signs and `?` may be nested. Reading and working out use
/// stack for each level. An expression written by hand has a handful; this leaves room for one
/// written by a program, and 100 levels fit the 2 MiB that a thread has by default.
const NESTING: usize = 100;

/// An expression that was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub(crate) node: Node,
    text: String,
    label: Option<String>,
}

impl Expr {
    /// The expression as it was written.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The heading of its column: the name given with `name=par('...')`, else its text.
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.text)
    }

    /// `all`, `allv` or `alli`, which stand for several signals and mean something only in a
    /// list.
    pub fn wildcard(&self) -> Option<&str> {
        match &self.node {
            Node::Name { name, .. } if matches!(name.as_str(), "all" | "allv" | "alli") => Some(name),
            _ => None,
        }
    }
}

/// Two operands and the sign between them. A comparison and logic give 1 or 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    /// `%` outside quotes: of the whole parts, without their signs, as ngspice does it.
    WholeRemainder,
    /// `%` inside quotes: what is left of the division, with the sign of the left side.
    Remainder,
    Less,
    LessEqual,
    More,
    MoreEqual,
    Equal,
    NotEqual,
    And,
    Or,
}

/// What a name in parentheses stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// `v(out)`
    Voltage,
    /// `i(v1)`
    Current,
    /// `@m1[id]`
    Device,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    /// The number, and how it was written: a node may be called `1`.
    Number(f64, String),
    Name {
        /// In lower case.
        name: String,
        /// Inside quotes a parameter is meant before a signal.
        quoted: bool,
    },
    /// The name as a raw file has it between the parentheses, or after the `@`.
    Signal(Family, String),
    Minus(Box<Node>),
    Not(Box<Node>),
    Power(Box<Node>, Box<Node>),
    /// Operators of one strength, from left to right. A list and not a tree, so that a sum of
    /// a thousand currents is not a thousand levels deep.
    Chain(Box<Node>, Vec<(Op, Node)>),
    /// `a , b`: a + j·b.
    Pair(Box<Node>, Box<Node>),
    Choose(Box<[Node; 3]>),
    Element {
        of: Box<Node>,
        at: Box<Node>,
        to: Option<Box<Node>>,
        /// `data[3]` may be the name of one node.
        whole: Option<String>,
    },
    Call(String, Vec<Node>),
}

/// Reads one expression. Blanks are allowed anywhere; the text ends where the expression does.
pub fn parse(text: &str) -> Result<Expr, Problem> {
    if text.trim().is_empty() {
        return Err(Problem::new("an expression is missing"));
    }
    Reader::new(text).whole()
}

/// Reads a value that belongs to a word, `val=vdd/2`, `at={t1+1n}`: as if it stood in quotes.
pub(crate) fn parse_value(text: &str) -> Result<Expr, Problem> {
    if text.trim().is_empty() {
        return Err(Problem::new("a value is missing"));
    }
    Reader { quoted: true, ..Reader::new(text) }.whole()
}

/// Reads the expressions of `print` or of an output card. They are parted by blanks or commas;
/// each goes as far as it can: `a -b` is one, `a (b)` calls `a`, `a[1] (b)` are two. A comma
/// after a blank belongs to a complex number, as in ngspice: `a, b` are two, `a , b` is one.
/// `name=par('...')` gives its column the name.
pub fn parse_list(text: &str) -> Result<Vec<Expr>, Problem> {
    let mut reader = Reader::new(text);
    let mut found = Vec::new();
    loop {
        reader.blanks();
        while reader.eat(",") {
            reader.blanks();
        }
        if reader.rest().is_empty() {
            return Ok(found);
        }
        let label = reader.label();
        let mut expr = reader.expression(Comma::List)?;
        expr.label = label;
        found.push(expr);
    }
}

/// The bare names of an expression: parameters, results of measurements, or vectors.
pub fn names(expr: &Expr) -> Vec<String> {
    signals(expr).into_iter().filter(|n| !n.contains('(') && !n.starts_with('@')).collect()
}

/// The signals it needs saved, as a `.save` card would name them: `v(out)`, `i(v1)`,
/// `@m1[id]`. A bare name is given as it stands: only the circuit tells whether it is a node.
pub fn signals(expr: &Expr) -> Vec<String> {
    let mut found = Vec::new();
    collect(&expr.node, &mut found);
    found
}

/// The functions it calls, except those that belong to a signal such as `vdb(out)`. Some may be
/// functions of the deck.
pub fn calls(expr: &Expr) -> Vec<String> {
    let mut found = Vec::new();
    visit(&expr.node, &mut |node| match node {
        Node::Call(name, _) if !found.contains(name) => found.push(name.clone()),
        _ => {}
    });
    found
}

fn collect(node: &Node, found: &mut Vec<String>) {
    let mut add = |name: String| {
        if !found.contains(&name) {
            found.push(name);
        }
    };
    visit(node, &mut |node| match node {
        Node::Name { name, .. } => add(name.clone()),
        Node::Signal(family, name) => add(family.written(name)),
        Node::Element { whole: Some(whole), .. } => add(whole.clone()),
        _ => {}
    });
}

/// Shows every part of an expression to `see`, a part before what it is made of.
fn visit(node: &Node, see: &mut impl FnMut(&Node)) {
    see(node);
    match node {
        Node::Number(..) | Node::Name { .. } | Node::Signal(..) => {}
        Node::Minus(a) | Node::Not(a) => visit(a, see),
        Node::Power(a, b) | Node::Pair(a, b) => {
            visit(a, see);
            visit(b, see);
        }
        Node::Chain(first, rest) => {
            visit(first, see);
            rest.iter().for_each(|(_, n)| visit(n, see));
        }
        Node::Choose(parts) => parts.iter().for_each(|n| visit(n, see)),
        Node::Element { of, at, to, .. } => {
            visit(of, see);
            visit(at, see);
            if let Some(to) = to {
                visit(to, see);
            }
        }
        Node::Call(_, arguments) => arguments.iter().for_each(|n| visit(n, see)),
    }
}

impl Family {
    /// The whole name of a signal, as a raw file writes it.
    pub(crate) fn written(self, name: &str) -> String {
        match self {
            Family::Voltage => format!("v({name})"),
            Family::Current => format!("i({name})"),
            Family::Device => format!("@{name}"),
        }
    }
}

/// What a comma means where the reader stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Comma {
    /// It makes a complex number.
    Pair,
    /// It parts the arguments of a function.
    Separator,
    /// It makes a complex number after a blank and parts two items otherwise.
    List,
}

/// The words that may follow an operand; no signal can be called so.
const WORDS: [(&str, Op); 8] = [
    ("lt", Op::Less),
    ("le", Op::LessEqual),
    ("gt", Op::More),
    ("ge", Op::MoreEqual),
    ("eq", Op::Equal),
    ("ne", Op::NotEqual),
    ("and", Op::And),
    ("or", Op::Or),
];

struct Reader<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
    comma: Comma,
    quoted: bool,
    /// Inside `c ? a` a colon ends the name before it; elsewhere it may be part of one.
    choosing: bool,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader { text, at: 0, depth: 0, comma: Comma::Pair, quoted: false, choosing: false }
    }

    /// The text as one expression.
    fn whole(mut self) -> Result<Expr, Problem> {
        let expr = self.expression(Comma::Pair)?;
        self.blanks();
        if self.rest().is_empty() {
            Ok(expr)
        } else {
            Err(self.unexpected())
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn blanks(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    /// The word at the reader's place, in lower case, without taking it.
    fn word(&self) -> String {
        self.rest().chars().take_while(|c| c.is_alphanumeric() || *c == '_').flat_map(char::to_lowercase).collect()
    }

    fn expect(&mut self, token: &str) -> Result<(), Problem> {
        self.blanks();
        if self.eat(token) {
            return Ok(());
        }
        Err(match self.rest().is_empty() {
            true => Problem::new(format!("'{token}' is missing at the end of '{}'", brief(self.text))),
            false => Problem::new(format!("'{token}' is missing before '{}' in '{}'", brief(self.rest()), brief(self.text))),
        })
    }

    /// The reader stands at something that cannot follow.
    fn unexpected(&self) -> Problem {
        let rest = self.rest();
        for (wrong, right) in
            [("**", "^"), ("==", "="), ("!=", "<>"), ("&&", "and"), ("||", "or"), ("!", "not"), ("~", "not")]
        {
            if rest.starts_with(wrong) {
                return Problem::new(format!("'{wrong}' in '{}': write '{right}'", brief(self.text)));
            }
        }
        match rest.is_empty() {
            true => Problem::new(format!("something is missing at the end of '{}'", brief(self.text))),
            false => Problem::new(format!("'{}' is not expected in '{}'", brief(rest), brief(self.text))),
        }
    }

    fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T, Problem>) -> Result<T, Problem> {
        if self.depth == NESTING {
            return Err(Problem::new(format!("the expression is nested more than {NESTING} levels deep")));
        }
        self.depth += 1;
        let found = read(self);
        self.depth -= 1;
        found
    }

    /// Reads with another meaning of the comma, inside some sort of parentheses.
    fn inside<T>(&mut self, comma: Comma, read: impl FnOnce(&mut Self) -> Result<T, Problem>) -> Result<T, Problem> {
        let before = (self.comma, self.choosing);
        (self.comma, self.choosing) = (comma, false);
        let found = self.nested(read);
        (self.comma, self.choosing) = before;
        found
    }

    fn expression(&mut self, comma: Comma) -> Result<Expr, Problem> {
        self.blanks();
        let from = self.at;
        let node = self.inside(comma, Self::choice)?;
        // The reader breaks a continued line with a vertical tab.
        let text = self.text[from..self.at].trim_end().replace(|c: char| c.is_whitespace(), " ");
        Ok(Expr { node, text, label: None })
    }

    /// `name=par('...')`: takes the name and the sign.
    fn label(&mut self) -> Option<String> {
        let rest = self.rest();
        let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '#')))?;
        let (name, tail) = rest.split_at(end);
        let after = tail.trim_start().strip_prefix('=')?.trim_start();
        if name.is_empty() || !after.get(..3)?.eq_ignore_ascii_case("par") || !after[3..].trim_start().starts_with('(') {
            return None;
        }
        self.at = self.text.len() - after.len();
        Some(name.to_string())
    }

    /// `c ? a : b`
    fn choice(&mut self) -> Result<Node, Problem> {
        let condition = self.logic(0)?;
        self.blanks();
        if !self.eat("?") {
            return Ok(condition);
        }
        let choosing = std::mem::replace(&mut self.choosing, true);
        let first = self.nested(Self::choice)?;
        self.choosing = choosing;
        self.expect(":")?;
        let second = self.nested(Self::choice)?;
        Ok(Node::Choose(Box::new([condition, first, second])))
    }

    /// The operators from `or` (level 0) through `and` to the comparisons (level 2).
    fn logic(&mut self, level: usize) -> Result<Node, Problem> {
        let operand = |reader: &mut Self| if level == 2 { reader.pair() } else { reader.logic(level + 1) };
        let first = operand(self)?;
        let mut rest = Vec::new();
        while let Some(op) = self.comparison_or_logic(level) {
            rest.push((op, operand(self)?));
        }
        Ok(chain(first, rest))
    }

    /// Takes the operator the reader stands at if it is one of this level.
    fn comparison_or_logic(&mut self, level: usize) -> Option<Op> {
        const SIGNS: [(&str, Op, usize); 8] = [
            ("|", Op::Or, 0),
            ("&", Op::And, 1),
            ("<>", Op::NotEqual, 2),
            ("<=", Op::LessEqual, 2),
            (">=", Op::MoreEqual, 2),
            ("<", Op::Less, 2),
            (">", Op::More, 2),
            ("=", Op::Equal, 2),
        ];
        const QUOTED: [(&str, Op, usize); 4] =
            [("||", Op::Or, 0), ("&&", Op::And, 1), ("!=", Op::NotEqual, 2), ("==", Op::Equal, 2)];
        self.blanks();
        let doubled = QUOTED.iter().find(|s| self.rest().starts_with(s.0));
        if let Some(&(sign, op, of)) = doubled {
            // Outside quotes this is left standing, and the message says what to write.
            return (self.quoted && of == level).then(|| {
                self.at += sign.len();
                op
            });
        }
        if let Some(&(sign, op, of)) = SIGNS.iter().find(|s| self.rest().starts_with(s.0)) {
            return (of == level).then(|| {
                self.at += sign.len();
                op
            });
        }
        let word = self.word();
        let &(name, op) = WORDS.iter().find(|w| w.0 == word)?;
        let of = match op {
            Op::Or => 0,
            Op::And => 1,
            _ => 2,
        };
        (of == level).then(|| {
            self.at += name.len();
            op
        })
    }

    /// `a , b` where a comma makes a complex number.
    fn pair(&mut self) -> Result<Node, Problem> {
        let first = self.sum()?;
        if !self.pair_follows() {
            return Ok(first);
        }
        self.blanks();
        self.eat(",");
        let second = self.sum()?;
        if self.pair_follows() {
            return Err(Problem::new(format!("a complex number has two parts, not three, in '{}'", brief(self.text))));
        }
        Ok(Node::Pair(Box::new(first), Box::new(second)))
    }

    fn pair_follows(&self) -> bool {
        let comma = self.text.len() - self.rest().trim_start().len();
        self.text[comma..].starts_with(',')
            && match self.comma {
                Comma::Pair => true,
                Comma::Separator => false,
                Comma::List => self.text[..comma].ends_with(char::is_whitespace),
            }
    }

    fn sum(&mut self) -> Result<Node, Problem> {
        let first = self.product()?;
        let mut rest = Vec::new();
        loop {
            self.blanks();
            let op = match self.rest().bytes().next() {
                Some(b'+') => Op::Add,
                Some(b'-') => Op::Sub,
                _ => return Ok(chain(first, rest)),
            };
            self.at += 1;
            rest.push((op, self.product()?));
        }
    }

    fn product(&mut self) -> Result<Node, Problem> {
        let first = self.sign()?;
        let mut rest = Vec::new();
        loop {
            self.blanks();
            let op = match self.rest().bytes().next() {
                Some(b'*') if !self.rest().starts_with("**") => Op::Mul,
                Some(b'/') => Op::Div,
                Some(b'%') if self.quoted => Op::Remainder,
                Some(b'%') => Op::WholeRemainder,
                _ => return Ok(chain(first, rest)),
            };
            self.at += 1;
            rest.push((op, self.sign()?));
        }
    }

    fn sign(&mut self) -> Result<Node, Problem> {
        self.blanks();
        // `not` reaches over sums and products and stops at a comparison: `2 * not 0 + 1` is
        // `2 * not (0 + 1)`.
        if self.word() == "not" {
            self.at += "not".len();
            return Ok(Node::Not(Box::new(self.nested(Self::sum)?)));
        }
        if self.eat("-") {
            return Ok(Node::Minus(Box::new(self.nested(Self::sign)?)));
        }
        if self.eat("+") {
            return self.nested(Self::sign);
        }
        if self.quoted && (self.rest().starts_with('~') || self.rest().starts_with('!') && !self.rest().starts_with("!=")) {
            self.at += 1;
            return Ok(Node::Not(Box::new(self.nested(Self::sign)?)));
        }
        let base = self.element()?;
        self.blanks();
        if self.eat("^") || (self.quoted && self.eat("**")) {
            // The power of a power is worked out from the right, and may have a sign.
            let power = self.nested(Self::sign)?;
            return Ok(Node::Power(Box::new(base), Box::new(power)));
        }
        Ok(base)
    }

    /// An operand and the indices behind it.
    fn element(&mut self) -> Result<Node, Problem> {
        let mut node = self.operand()?;
        loop {
            self.blanks();
            let from = self.at;
            if !self.eat("[") {
                return Ok(node);
            }
            let (at, to) = self.inside(Comma::Separator, |reader| {
                let at = reader.choice()?;
                reader.blanks();
                let to = if reader.eat(",") { Some(Box::new(reader.choice()?)) } else { None };
                Ok((at, to))
            })?;
            self.expect("]")?;
            let whole = match &node {
                Node::Name { name, .. } if to.is_none() => {
                    let index = &self.text[from..self.at];
                    index[1..index.len() - 1].bytes().all(|b| b.is_ascii_digit()).then(|| format!("{name}{index}"))
                }
                _ => None,
            };
            node = Node::Element { of: Box::new(node), at: Box::new(at), to, whole };
        }
    }

    fn operand(&mut self) -> Result<Node, Problem> {
        self.blanks();
        let rest = self.rest();
        let Some(c) = rest.chars().next() else { return Err(self.unexpected()) };
        match c {
            '(' => {
                self.at += 1;
                let node = self.inside(Comma::Pair, Self::choice)?;
                self.expect(")")?;
                Ok(node)
            }
            '\'' | '{' => self.in_quotes(if c == '{' { "}" } else { "'" }),
            '@' => {
                let end = rest.find(']').ok_or_else(|| {
                    Problem::new(format!("write a quantity of a device as @device[quantity], not '{}'", brief(rest)))
                })?;
                self.at += end + 1;
                Ok(Node::Signal(Family::Device, plain(&rest[1..end + 1])))
            }
            '0'..='9' | '.' => {
                let (value, length) = number::read(rest, self.quoted)?;
                self.at += length;
                Ok(Node::Number(value, rest[..length].to_lowercase()))
            }
            c if c.is_alphabetic() || c == '_' => self.name(),
            _ => Err(self.unexpected()),
        }
    }

    /// `'...'` and `{...}`, the reader standing at the opening sign.
    fn in_quotes(&mut self, close: &str) -> Result<Node, Problem> {
        self.at += 1;
        let quoted = std::mem::replace(&mut self.quoted, true);
        let node = self.inside(Comma::Pair, Self::choice)?;
        self.quoted = quoted;
        self.expect(close)?;
        Ok(node)
    }

    /// A signal, a parameter, or a function and its arguments.
    fn name(&mut self) -> Result<Node, Problem> {
        let rest = self.rest();
        let colon = !self.choosing;
        let length = |s: &str| {
            s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '$') || c == ':' && colon))
                .unwrap_or(s.len())
        };
        let mut end = length(rest);
        // The scales of a sweep and the vectors that steer `linearize` have a minus in their
        // name.
        for (before, after) in [("v", "-sweep"), ("i", "-sweep"), ("temp", "-sweep"), ("res", "-sweep")]
            .into_iter()
            .chain([("lin", "-tstart"), ("lin", "-tstop"), ("lin", "-tstep")])
        {
            if rest[..end].eq_ignore_ascii_case(before)
                && rest.get(end..end + after.len()).is_some_and(|s| s.eq_ignore_ascii_case(after))
                && length(&rest[end + 1..]) == after.len() - 1
            {
                end += after.len();
                break;
            }
        }
        let name = rest[..end].to_lowercase();
        if matches!(name.as_str(), "and" | "or" | "not" | "lt" | "le" | "gt" | "ge" | "eq" | "ne") {
            return Err(self.unexpected());
        }
        self.at += end;
        let before = self.at;
        self.blanks();
        if !self.eat("(") {
            self.at = before;
            return Ok(Node::Name { name, quoted: self.quoted });
        }
        if let Some(end) = vector_end(&name, self.rest()) {
            let inner: String = self.rest()[..end].to_lowercase().split_whitespace().collect();
            self.at += end + 1;
            return Ok(Node::Name { name: format!("{name}({inner})"), quoted: self.quoted });
        }
        self.call(name)
    }

    /// The reader stands behind the opening parenthesis.
    fn call(&mut self, name: String) -> Result<Node, Problem> {
        // `tran1.v(out)` is `v(tran1.out)`.
        let (plot, short) = name.rfind('.').map_or(("", name.as_str()), |k| name.split_at(k + 1));
        if let Some((function, family)) = signal_function(short) {
            let mut names = self.raw_arguments(&name)?;
            // `im(v(out))` is the imaginary part of an expression, not the size of a current.
            if name != "im" || !names.iter().any(|n| n.contains('(')) {
                names.iter_mut().filter(|n| *n != "0").for_each(|n| n.insert_str(0, plot));
                return signal(&name, function, family, &names);
            }
            let inner = names.join(",");
            let reader = Reader { depth: self.depth, quoted: self.quoted, ..Reader::new(&inner) };
            return Ok(Node::Call("imag".to_string(), vec![reader.whole()?.node]));
        }
        self.blanks();
        // Without the quotes it is a function that somebody has defined: two resistors in
        // parallel are often called `par(a, b)`.
        if let Some(close) = [('\'', "'"), ('{', "}")].into_iter().find(|q| name == "par" && self.rest().starts_with(q.0)).map(|q| q.1) {
            let node = self.in_quotes(close)?;
            self.expect(")")?;
            return Ok(node);
        }
        let mut arguments = Vec::new();
        if !self.eat(")") {
            loop {
                arguments.push(self.inside(Comma::Separator, Self::choice)?);
                self.blanks();
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(")")?;
        }
        Ok(Node::Call(name, arguments))
    }

    /// The names between the parentheses of `v(...)`, taken as they stand: a node may be called
    /// `in+`, `1` or `data[3]`.
    fn raw_arguments(&mut self, function: &str) -> Result<Vec<String>, Problem> {
        let rest = self.rest();
        let mut level = 0;
        let mut from = 0;
        let mut names = Vec::new();
        for (k, c) in rest.char_indices() {
            match c {
                '(' => level += 1,
                ')' if level > 0 => level -= 1,
                ',' if level == 0 => {
                    names.push(plain(&rest[from..k]));
                    from = k + 1;
                }
                ')' => {
                    names.push(plain(&rest[from..k]));
                    self.at += k + 1;
                    if names.iter().any(String::is_empty) {
                        return Err(Problem::new(format!("{function}() needs the name of a signal")));
                    }
                    return Ok(names);
                }
                _ => {}
            }
        }
        Err(Problem::new(format!("')' is missing at the end of '{}'", brief(self.text))))
    }
}

/// Where the bracket ends in a vector's own name that looks like the call of a function, `None` if it
/// is a call. `rest` begins behind the bracket.
fn vector_end(name: &str, rest: &str) -> Option<usize> {
    let short = name.rsplit('.').next()?;
    let end = rest.find(')')?;
    let is_number = !rest[..end].is_empty() && rest[..end].bytes().all(|b| b.is_ascii_digit());
    (short == "output_impedance_at_v" || matches!(short, "pole" | "zero") && is_number).then_some(end)
}

/// A name in lower case and without blanks around it.
fn plain(name: &str) -> String {
    name.trim().to_lowercase()
}

fn chain(first: Node, rest: Vec<(Op, Node)>) -> Node {
    if rest.is_empty() {
        first
    } else {
        Node::Chain(Box::new(first), rest)
    }
}

/// The functions that take the name of a signal: what they do with it, and which kind it is.
pub(crate) fn signal_function(name: &str) -> Option<(&'static str, Family)> {
    Some(match name {
        "v" => ("", Family::Voltage),
        "vm" => ("mag", Family::Voltage),
        "vp" => ("ph", Family::Voltage),
        "vr" => ("real", Family::Voltage),
        "vi" => ("imag", Family::Voltage),
        "vdb" => ("db", Family::Voltage),
        "vg" | "gd" => ("group_delay", Family::Voltage),
        "i" => ("", Family::Current),
        "im" => ("mag", Family::Current),
        "ip" => ("ph", Family::Current),
        "ir" => ("real", Family::Current),
        "ii" => ("imag", Family::Current),
        "idb" => ("db", Family::Current),
        _ => return None,
    })
}

fn signal(written: &str, function: &str, family: Family, names: &[String]) -> Result<Node, Problem> {
    let one = |name: &String| match family {
        Family::Voltage if name == "0" => Node::Number(0.0, "0".to_string()),
        _ => Node::Signal(family, name.clone()),
    };
    let node = match names {
        [a] => one(a),
        [a, b] if family == Family::Voltage => Node::Chain(Box::new(one(a)), vec![(Op::Sub, one(b))]),
        _ => {
            let most = if family == Family::Voltage { "one node or two" } else { "one source" };
            return Err(Problem::new(format!("{written}() takes {most}, not {}", names.len())));
        }
    };
    Ok(if function.is_empty() { node } else { Node::Call(function.to_string(), vec![node]) })
}

/// The start of a long text, for a message, without the quotes around it.
pub(crate) fn brief(text: &str) -> String {
    /// Enough to find the place on a card.
    const LONGEST: usize = 60;
    let bare = |(open, close)| text.trim().strip_prefix(open)?.strip_suffix(close).filter(|t: &&str| !t.contains([open, close]));
    let inner = [('\'', '\''), ('"', '"'), ('{', '}')].into_iter().find_map(bare);
    let clean = inner.unwrap_or(text).trim().replace(|c: char| c.is_whitespace(), " ");
    match clean.char_indices().nth(LONGEST) {
        None => clean,
        Some((k, _)) => format!("{}...", &clean[..k]),
    }
}
