//! The values that a loop, `forEach` or `each` gives to the titles of its
//! tests, where the source writes them: `for (const code of [400, 404])`.
//!
//! The rule: they are known only where the name certainly means that one
//! list, and nothing in the file can have changed it. A list is known by its
//! name, so each place that has the name is asked: one that is not seen to
//! only read the list (`of rows`, `rows.map(…)`, `each(rows)`) can be another
//! one of that name, or change it, as `add(rows)` and `const all = rows` can.
//! A row has too many names for that: what it holds is taken for changed when
//! the file assigns to a member of that name, of whatever object.

use super::squeeze;
use super::titles::{Token, Values};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What an open part of a title can be, where the source writes all of it.
pub(super) type Fill = Option<Rc<HashSet<String>>>;

/// `c.name`, `name`, `row[0]`: a name and what is taken of its value.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Access<'t> {
    /// The empty name is the row that `each` puts into its title.
    pub root: &'t str,
    pub path: Vec<Step<'t>>,
    /// Some runners put strings in quotes there.
    pub quoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Step<'t> {
    Field(Cow<'t, str>),
    Place(usize),
}

/// The most steps of an access.
const DEEPEST: usize = 6;

/// Reads an expression that only takes a part of what a name holds.
pub(super) fn access<'t>(tokens: &[Token<'t>]) -> Option<Access<'t>> {
    let [Token::Word(root), rest @ ..] = tokens else {
        return None;
    };
    if root.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut path = Vec::new();
    let mut rest = rest;
    while !rest.is_empty() {
        let step;
        (step, rest) = match rest {
            [Token::Sign('.'), Token::Word(f), rest @ ..]
            | [
                Token::Sign('?'),
                Token::Sign('.'),
                Token::Word(f),
                rest @ ..,
            ] => (Step::Field((*f).into()), rest),
            [
                Token::Sign('['),
                Token::Word(n),
                Token::Sign(']'),
                rest @ ..,
            ] => (Step::Place(n.parse().ok()?), rest),
            _ => return None,
        };
        path.push(step);
        if path.len() > DEEPEST {
            return None;
        }
    }
    Some(Access {
        root,
        path,
        quoted: false,
    })
}

/// The bracket that belongs to each, or the end.
pub(super) fn pairs(tokens: &[Token<'_>]) -> Vec<usize> {
    let mut pairs = vec![tokens.len(); tokens.len()];
    let mut open = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Sign('(' | '[' | '{') => open.push(i),
            Token::Sign(')' | ']' | '}') => {
                if let Some(from) = open.pop() {
                    pairs[from] = i;
                    pairs[i] = from;
                }
            }
            _ => {}
        }
    }
    pairs
}

/// Where a name has its values from, when that is written.
#[derive(Debug, Clone, Copy)]
enum Origin {
    Unknown,
    /// Each of a list, which opens here.
    List(usize),
    /// What the calls of a function of this file give to its nth parameter.
    Calls {
        function: usize,
        nth: usize,
    },
}

/// A function, the place of its parameter, and what is taken of that.
type Parameter<'t> = (usize, usize, Vec<Step<'t>>);

/// A name that stands for each value of a list in these tokens.
struct Given<'t> {
    /// Where the name is given.
    at: usize,
    from: usize,
    to: usize,
    of: Origin,
    path: Vec<Step<'t>>,
}

impl Given<'_> {
    fn list(&self) -> Option<usize> {
        match self.of {
            Origin::List(at) => Some(at),
            _ => None,
        }
    }
}

/// The lists of a file, and the names that its loops give to their values.
pub(super) struct Rows<'a, 't> {
    tokens: &'a [Token<'t>],
    values: &'a Values<'a, 't>,
    /// The bracket that belongs to each, or the end.
    pairs: Vec<usize>,
    /// Where the list of a variable opens; `None` when it can change.
    lists: HashMap<&'t str, Option<usize>>,
    given: HashMap<&'t str, Vec<Given<'t>>>,
    known: RefCell<HashMap<(usize, Vec<Step<'t>>), Fill>>,
    /// Where the brackets of the calls open of each function that only this
    /// file calls, and what they give to its parameters.
    calls: Vec<Vec<usize>>,
    given_by_calls: RefCell<HashMap<Parameter<'t>, Fill>>,
    /// How many tokens may still be looked at.
    left: Cell<usize>,
}

impl<'a, 't> Rows<'a, 't> {
    pub fn new(tokens: &'a [Token<'t>], values: &'a Values<'a, 't>) -> Self {
        let mut out = Self {
            tokens,
            values,
            pairs: pairs(tokens),
            lists: HashMap::new(),
            given: HashMap::new(),
            known: RefCell::default(),
            calls: Vec::new(),
            given_by_calls: RefCell::default(),
            left: Cell::new(16 * tokens.len() + 1_000),
        };
        out.read_lists();
        out.read_loops();
        out.read_functions();
        out.sort();
        out
    }

    /// To be called when all loops were read.
    pub fn sort(&mut self) {
        for of in self.given.values_mut() {
            of.sort_by_key(|g| g.from);
        }
    }

    /// The lists of the variables that nothing changes.
    pub fn whole_lists(&self) -> impl Iterator<Item = (&'t str, &'a [Token<'t>])> {
        let whole = |(name, at): (&&'t str, &Option<usize>)| {
            let at = (*at)?;
            let list = self.tokens.get(at..=self.pairs[at])?;
            (!self.values.is_in_reach(list)).then_some((*name, list))
        };
        self.lists.iter().filter_map(whole)
    }

    fn sign(&self, i: usize) -> Option<char> {
        match self.tokens.get(i) {
            Some(Token::Sign(c)) => Some(*c),
            _ => None,
        }
    }

    fn word(&self, i: usize) -> Option<&'t str> {
        match self.tokens.get(i) {
            Some(Token::Word(w)) => Some(*w),
            _ => None,
        }
    }

    fn read_lists(&mut self) {
        // The block that each declaration is in.
        let mut inside: HashMap<&'t str, (usize, usize)> = HashMap::new();
        let mut open: Vec<usize> = Vec::new();
        for i in 0..self.tokens.len() {
            match self.sign(i) {
                Some('{') => open.push(i),
                Some('}') => drop(open.pop()),
                _ => {}
            }
            let before = i.checked_sub(1).and_then(|b| self.word(b));
            let declared = matches!(before, Some("const" | "let" | "var"));
            let Some(name) = self.word(i).filter(|_| declared) else {
                continue;
            };
            // `const rows: Row[] = [`: the type stands between.
            let mut at = i + 1;
            if self.sign(at) == Some(':') {
                let far = self.tokens.len().min(at + 60);
                while at < far && !matches!(self.sign(at), Some('=' | ';')) {
                    let opens = matches!(self.sign(at), Some('(' | '[' | '{'));
                    at = if opens { self.pairs[at] + 1 } else { at + 1 };
                }
            }
            let list = Some(at + 1).filter(|&l| self.sign(at) == Some('=') && self.is_whole(l));
            let end = open.last().map_or(self.tokens.len(), |&o| self.pairs[o]);
            inside.insert(name, (i, end));
            self.lists
                .entry(name)
                .and_modify(|l| *l = None)
                .or_insert(list);
        }
        open.clear();
        for i in 0..self.tokens.len() {
            match self.sign(i) {
                Some('(' | '[' | '{') => open.push(i),
                Some(')' | ']' | '}') => drop(open.pop()),
                _ => {}
            }
            let Some(name) = self.word(i) else { continue };
            let Some(list @ Some(_)) = self.lists.get_mut(name).map(|l| *l) else {
                continue;
            };
            let (at, end) = inside[name];
            // An import of a name that the file has as well is of the list
            // that is written behind the source.
            let top = end == self.tokens.len();
            let known = i == at
                || self.sign(i + 1) == Some(':')
                    && open.last().is_some_and(|&o| {
                        self.sign(o) == Some('{') && matches!(self.sign(i - 1), Some('{' | ','))
                    })
                || (top || (at..end).contains(&i)) && self.is_read(i)
                || top && self.is_exchanged(i, open.last().copied());
            let known = known && !self.values.is_inserted(name);
            self.lists.insert(name, list.filter(|_| known));
        }
    }

    /// Whether the word at `i` is no name of a variable, or that of a list
    /// which only gives what it holds there.
    fn is_read(&self, i: usize) -> bool {
        const READS: &str = " forEach map flatMap filter some every find findIndex includes \
            indexOf join reduce slice concat entries keys values at flat ";
        const TAKES: &str = " expect assert JSON console Object Set Map ";
        let has = |all: &str, w: Option<&str>| w.is_some_and(|w| all.contains(&format!(" {w} ")));
        let before = |n: usize| i.checked_sub(n).and_then(|b| self.sign(b));
        let spreads = before(1) == Some('.') && before(2) == Some('.');
        if before(1) == Some('.') && !spreads {
            // `exports.rows` is the list, unless it is made here.
            let exported = i > 1 && self.word(i - 2) == Some("exports");
            if !exported || self.sign(i + 1) == Some('=') {
                return true;
            }
        }
        match self.sign(i + 1) {
            Some('.') if self.word(i + 2) == Some("length") => {
                let after = |n: usize| self.sign(i + n).unwrap_or(';');
                !"=+-*/%&|".contains(after(3)) || after(3) == after(4) && after(3) == '='
            }
            // The third parameter of the function is the list again.
            Some('.') => {
                let words = (i + 4..i + 7).take_while(|&n| self.word(n).is_some());
                let function = i + 4 + words.count();
                has(READS, self.word(i + 2))
                    && self.sign(i + 3) == Some('(')
                    && (self.sign(function) != Some('(') || self.parts(function).len() < 3)
            }
            // `rows[0].name`
            Some('[') => {
                let end = self.pairs[i + 1];
                end == i + 3 && self.word(end + 2).is_some() && self.sign(end + 1) == Some('.')
            }
            next => match i.checked_sub(1).and_then(|b| self.word(b)) {
                Some("of") => next == Some(')'),
                Some("typeof") => true,
                Some(_) => false,
                None if spreads => matches!(next, Some(',' | ']')),
                // `test.each(rows)`, `assert.equal(rows, …)`.
                None if before(1) == Some('(') && matches!(next, Some(',' | ')')) => {
                    let method = i.checked_sub(2).and_then(|b| self.word(b));
                    let member = before(3) == Some('.');
                    let object = i.checked_sub(4).filter(|_| member);
                    let of = object.map_or(method, |b| self.word(b));
                    member && matches!(method, Some("each" | "for"))
                        || has(TAKES, of) && !matches!(method, Some("assign" | "freeze"))
                }
                _ => false,
            },
        }
    }

    /// `import { rows } from "./rows"`, `export { rows }`, `exports.rows =
    /// rows`, and the key of an object. `open` is the bracket around it.
    fn is_exchanged(&self, i: usize, open: Option<usize>) -> bool {
        let word = |at: usize, back: usize| at.checked_sub(back).and_then(|b| self.word(b));
        let gives = |at: usize| {
            let of = |back: usize| word(at, back) == Some("exports");
            at > 0 && self.sign(at - 1) == Some('=') && (of(2) || of(4))
        };
        let braces = open.filter(|&o| self.sign(o) == Some('{'));
        word(i, 1) == Some("default")
            || self.word(i + 1) == Some("from")
            || gives(i)
            || braces.is_some_and(|open| {
                let after = self.pairs[open] + 1;
                word(open, 1) == Some("export")
                    || gives(open)
                    || self.word(after) == Some("from")
                    || self.sign(after) == Some('=') && self.word(after + 1) == Some("require")
            })
    }

    /// Whether a list opens at `at`, and nothing is done with it at once.
    fn is_whole(&self, at: usize) -> bool {
        self.sign(at) == Some('[')
            && matches!(
                self.sign(self.pairs[at] + 1),
                None | Some(';' | ',' | ')' | '}')
            )
    }

    /// Where the list opens that the expression in these tokens is.
    fn list(&self, from: usize, to: usize) -> Option<usize> {
        let as_const = |at: usize| at == to || matches!(self.word(at), Some("as" | "satisfies"));
        match self.tokens.get(from)? {
            Token::Sign('[') => as_const(self.pairs[from] + 1).then_some(from),
            Token::Word(w) if from + 1 == to => *self.lists.get(w)?,
            _ => None,
        }
    }

    fn read_loops(&mut self) {
        for i in 0..self.tokens.len() {
            match self.word(i) {
                Some("for") => self.read_for(i),
                Some("forEach" | "map" | "flatMap") if self.sign(i + 1) == Some('(') => {
                    let Some(dot) = i.checked_sub(1).filter(|&d| self.sign(d) == Some('.')) else {
                        continue;
                    };
                    let to = self.pairs[i + 1];
                    let list = dot.checked_sub(1).and_then(|last| {
                        let from = match self.sign(last) {
                            Some(']') => self.pairs[last],
                            _ => last,
                        };
                        // `all.rows.forEach`, `rows[0].forEach`. A name after
                        // a bracket begins a new line.
                        let opens = self.sign(from) == Some('[');
                        let more = from.checked_sub(1).is_some_and(|b| {
                            self.sign(b) == Some('.')
                                || opens
                                    && (matches!(self.sign(b), Some(')' | ']'))
                                        || self.word(b).is_some_and(|w| w != "of" && w != "return"))
                        });
                        (!more).then(|| self.list(from, dot)).flatten()
                    });
                    let of = list.map_or(Origin::Unknown, Origin::List);
                    self.read_function(i + 2, i, to, of, false);
                }
                _ => {}
            }
        }
    }

    /// `for (const c of rows) …`
    fn read_for(&mut self, at: usize) {
        let open = at + 1 + usize::from(self.word(at + 1) == Some("await"));
        if self.sign(open) != Some('(')
            || !matches!(self.word(open + 1), Some("const" | "let" | "var"))
        {
            return;
        }
        let close = self.pairs[open];
        let name = open + 2;
        let of = match self.sign(name) {
            Some('{' | '[') => self.pairs[name] + 1,
            _ => name + 1,
        };
        if self.word(of) != Some("of") || close >= self.tokens.len() {
            return;
        }
        let list = self.list(of + 1, close);
        let to = self.end_of_statement(close + 1);
        self.bind(
            name,
            at,
            to,
            list.map_or(Origin::Unknown, Origin::List),
            &[],
        );
    }

    /// `function check(name, n) {…}`, `const check = (name, n) => …`: what is
    /// known of the parameters of a function that nothing but its calls in
    /// this file can run.
    fn read_functions(&mut self) {
        // By the name: where its parameters are, and its body.
        let mut functions: HashMap<&'t str, Option<(usize, usize, usize)>> = HashMap::new();
        for i in 0..self.tokens.len() {
            let found = match self.word(i) {
                Some("function") => self
                    .word(i + 1)
                    .filter(|_| self.sign(i + 2) == Some('('))
                    .map(|name| (name, i + 1, i + 2)),
                Some("const") => self.word(i + 1).and_then(|name| {
                    let at = (self.sign(i + 2) == Some('=')).then_some(i + 3)?;
                    let at = at + usize::from(self.word(at) == Some("async"));
                    let at = at + usize::from(self.word(at) == Some("function"));
                    let is = self.sign(at) == Some('(')
                        || self.sign(at + 1) == Some('\u{21d2}') && self.word(at).is_some();
                    is.then_some((name, i + 1, at))
                }),
                _ => None,
            };
            let Some((name, declared, params)) = found else {
                continue;
            };
            let head = match self.sign(params) {
                Some('(') => self.pairs[params],
                _ => params,
            };
            // `(a): void => …`, `(a) {`.
            let far = self.tokens.len().min(head + 24);
            let body = (head + 1..far)
                .find(|&b| matches!(self.sign(b), Some('{' | '\u{21d2}')))
                .map(|b| b + usize::from(self.sign(b) == Some('\u{21d2}')));
            let Some(body) = body.filter(|&b| b < self.tokens.len()) else {
                continue;
            };
            let to = self.end_of_statement(body);
            let before = declared.checked_sub(2).and_then(|b| self.word(b));
            let exported = matches!(before, Some("export" | "default" | "async"))
                && (before != Some("async")
                    || declared.checked_sub(3).and_then(|b| self.word(b)).is_some());
            let new = (!exported).then_some((declared, params, to));
            // Of two of one name, nobody knows which is called.
            let of = functions.entry(name);
            of.and_modify(|f| *f = None).or_insert(new);
        }
        if functions.is_empty() {
            return;
        }
        let mut calls: HashMap<&'t str, Vec<usize>> = HashMap::new();
        for i in 0..self.tokens.len() {
            let Some(name) = self.word(i) else { continue };
            let Some(Some((declared, ..))) = functions.get(name) else {
                continue;
            };
            let before = i.checked_sub(1).and_then(|b| self.sign(b));
            if *declared == i || before == Some('.') {
                continue;
            }
            if self.sign(i + 1) == Some('(') && !self.values.is_inserted(name) {
                calls.entry(name).or_default().push(i + 1);
            } else {
                // Given to something that can call it.
                functions.insert(name, None);
            }
        }
        for (name, found) in functions {
            let Some((_, params, to)) = found else {
                continue;
            };
            let function = self.calls.len();
            self.calls.push(calls.remove(name).unwrap_or_default());
            if self.sign(params) != Some('(') {
                self.bind(params, params, to, Origin::Calls { function, nth: 0 }, &[]);
                continue;
            }
            for (nth, (start, _)) in self.parts(params).into_iter().take(16).enumerate() {
                let of = match self.sign(start) {
                    // `...all`
                    Some('.') => continue,
                    _ => Origin::Calls { function, nth },
                };
                self.bind(start, params, to, of, &[]);
            }
        }
    }

    fn end_of_statement(&self, from: usize) -> usize {
        if self.sign(from) == Some('{') {
            return self.pairs[from];
        }
        let mut at = from;
        while at < self.tokens.len() {
            match self.sign(at) {
                Some('(' | '[' | '{') => {
                    at = self.pairs[at];
                    // A word behind the brackets begins another statement.
                    let more = self.word(at + 1).is_some();
                    let head = matches!(self.word(from), Some("for" | "if" | "while"));
                    if more && !head {
                        return at + 1;
                    }
                }
                Some(';' | ')' | ']' | '}') => return at,
                _ => {}
            }
            at += 1;
        }
        at
    }

    /// `async (c, i) => …`, `function (c) {…}`: with `spread` each value of a
    /// row is a parameter of its own.
    fn read_function(&mut self, at: usize, from: usize, to: usize, of: Origin, spread: bool) {
        let mut at = at + usize::from(self.word(at) == Some("async"));
        if self.word(at) == Some("function") {
            at += 1 + usize::from(self.word(at + 1).is_some());
        }
        if self.word(at).is_some() {
            if self.sign(at + 1) == Some('\u{21d2}') {
                self.bind(at, from, to, of, &[]);
            }
            return;
        }
        if self.sign(at) != Some('(') {
            return;
        }
        for (n, (start, _)) in self.parts(at).into_iter().take(16).enumerate() {
            match (spread, n) {
                (true, n) => self.bind(start, from, to, of, &[Step::Place(n)]),
                (false, 0) => self.bind(start, from, to, of, &[]),
                // The place in the list.
                (false, _) => self.bind(start, from, to, Origin::Unknown, &[]),
            }
        }
    }

    /// Gives the names of the pattern at `at` their part of each value.
    fn bind(&mut self, at: usize, from: usize, to: usize, of: Origin, path: &[Step<'t>]) {
        let mut names: Vec<(usize, Vec<Step<'t>>)> = Vec::new();
        let with = |step: Step<'t>| [path, &[step]].concat();
        match self.sign(at) {
            None => names.push((at, path.to_vec())),
            Some('{') => {
                for (s, _) in self.parts(at) {
                    let Some(key) = self.word(s) else { continue };
                    let name = if self.sign(s + 1) == Some(':') {
                        s + 2
                    } else {
                        s
                    };
                    names.push((name, with(Step::Field(key.into()))));
                }
            }
            Some('[') => {
                for (n, (s, _)) in self.parts(at).into_iter().enumerate() {
                    names.push((s, with(Step::Place(n))));
                }
            }
            _ => {}
        }
        for (at, path) in names {
            let Some(name) = self.word(at) else { continue };
            // `{ name = "a" }`: what it is without a value.
            let of = match self.sign(at + 1) {
                Some('=') => Origin::Unknown,
                _ => of,
            };
            self.given.entry(name).or_default().push(Given {
                at,
                from,
                to,
                of,
                path,
            });
        }
    }

    /// `each(rows)("title", (a, b) => …)`: the list of the first call opens
    /// at `open`, the second at `call`.
    pub fn read_each(&mut self, open: usize, call: usize) {
        let list = match self.sign(open) {
            Some('(') => self.list(open + 1, self.pairs[open]),
            _ => None,
        };
        let to = self.pairs[call];
        let of = list.map_or(Origin::Unknown, Origin::List);
        let given = |path| Given {
            at: call,
            from: call,
            to,
            of,
            path,
        };
        self.given.entry("").or_default().push(given(Vec::new()));
        let function = self.parts(call).into_iter().nth(1);
        if let Some((at, _)) = function {
            let spread = self.has_lists(call);
            self.read_function(at, call, to, of, spread);
        }
    }

    /// Whether the rows of the `each` at `call` are lists of their own.
    fn has_lists(&self, call: usize) -> bool {
        self.given_at("", call)
            .and_then(Given::list)
            .is_some_and(|l| self.sign(l + 1) == Some('['))
    }

    /// What the `n`th placeholder of the title of an `each` takes.
    pub fn of_place(&self, call: usize, n: usize) -> Option<Access<'t>> {
        let path = match (self.has_lists(call), n) {
            (true, n) => vec![Step::Place(n)],
            (false, 0) => Vec::new(),
            _ => return None,
        };
        Some(Access {
            root: "",
            path,
            quoted: true,
        })
    }

    /// The parts between the commas of the brackets at `open`.
    fn parts(&self, open: usize) -> Vec<(usize, usize)> {
        let end = self.pairs[open];
        let mut out = Vec::new();
        let (mut from, mut at) = (open + 1, open + 1);
        while at < end {
            match self.sign(at) {
                Some('(' | '[' | '{') => at = self.pairs[at],
                Some(',') => {
                    out.push((from, at));
                    from = at + 1;
                }
                _ => {}
            }
            at += 1;
        }
        if from < end {
            out.push((from, end));
        }
        out
    }

    /// The innermost loop around `at` that gives `name` a value.
    fn given_at(&self, name: &str, at: usize) -> Option<&Given<'t>> {
        let all = self.given.get(name)?;
        let before = all.partition_point(|g| g.from <= at);
        let mut near = all[..before].iter().rev().take(64);
        near.find(|g| at <= g.to)
    }

    /// What `of` can be at the token `at`.
    pub fn fill(&self, of: &Access<'t>, at: usize) -> Fill {
        let Some(given) = self.given_at(of.root, at) else {
            // A name that only means something else in other places: in the
            // loops before, and not in a function that is not read here.
            let loops = self.given.get(of.root);
            let loops = loops.map_or(0, |all| all.partition_point(|g| g.from <= at));
            if self.values.times_made(of.root, at) > loops + 1 {
                return None;
            }
            let held = self.values.held_outside(of, 0)?;
            return match &held.parts[..] {
                [whole] => Some(Rc::new([squeeze(whole)].into())),
                _ => None,
            };
        };
        let path = [&given.path[..], &of.path].concat();
        if path.iter().any(|s| self.values.is_reached(s))
            || self
                .values
                .is_remade(of.root, given.at, (given.from, given.to))
        {
            return None;
        }
        let all = match given.of {
            Origin::Unknown => return None,
            Origin::List(list) => self.all(list, path)?,
            Origin::Calls { function, nth } => self.of_calls(function, nth, path)?,
        };
        if !of.quoted {
            return Some(all);
        }
        let quoted = all
            .iter()
            .flat_map(|v| [v.clone(), format!("\"{v}\""), format!("'{v}'")]);
        Some(Rc::new(quoted.collect()))
    }

    /// What is at `path` in what the calls of a function give to its `nth`
    /// parameter.
    fn of_calls(&self, function: usize, nth: usize, path: Vec<Step<'t>>) -> Fill {
        let key = (function, nth, path);
        if let Some(known) = self.given_by_calls.borrow().get(&key) {
            return known.clone();
        }
        // One that calls itself is not known.
        self.given_by_calls.borrow_mut().insert(key.clone(), None);
        let calls = &self.calls[function];
        let size: usize = calls.iter().map(|&c| self.pairs[c] - c).sum();
        let mut all: HashSet<String> = HashSet::new();
        let mut give = |call: usize| {
            let parts = self.parts(call);
            // `check(...row)`
            let spreads = |&(s, _): &(usize, usize)| self.sign(s) == Some('.');
            if parts.iter().take(nth + 1).any(spreads) {
                return None;
            }
            let (from, to) = *parts.get(nth)?;
            if let Some(text) = self.at((from, to), &key.2) {
                all.insert(text);
                return Some(());
            }
            // What the call has from a loop around it.
            let mut inner = access(&self.tokens[from..to])?;
            inner.path.extend(key.2.iter().cloned());
            all.extend(self.fill(&inner, call)?.iter().cloned());
            Some(())
        };
        let left = self.left.get().checked_sub(size);
        let known = left.is_some_and(|left| {
            self.left.set(left);
            calls.iter().all(|&c| give(c).is_some())
        });
        let out = known.then(|| Rc::new(all));
        self.given_by_calls.borrow_mut().insert(key, out.clone());
        out
    }

    /// What is at `path` in each value of the list at `list`.
    fn all(&self, list: usize, path: Vec<Step<'t>>) -> Fill {
        let key = (list, path);
        if let Some(known) = self.known.borrow().get(&key) {
            return known.clone();
        }
        let size = self.pairs[list] - list;
        let out = self.left.get().checked_sub(size).and_then(|left| {
            self.left.set(left);
            let rows = self.parts(list).into_iter();
            let all: Option<HashSet<String>> = rows.map(|r| self.at(r, &key.1)).collect();
            all.map(Rc::new)
        });
        self.known.borrow_mut().insert(key, out.clone());
        out
    }

    /// The text that is at `path` in a value.
    fn at(&self, (from, to): (usize, usize), path: &[Step<'t>]) -> Option<String> {
        let (mut from, mut to) = (from, to);
        for step in path {
            let opens = match step {
                Step::Field(_) => '{',
                Step::Place(_) => '[',
            };
            if self.sign(from) != Some(opens) || self.pairs[from] + 1 != to {
                return None;
            }
            let parts = self.parts(from);
            let spreads = |&(s, _): &(usize, usize)| self.sign(s) == Some('.');
            let found = match step {
                Step::Place(n) => {
                    // What `...more` brings has a place too.
                    if parts.iter().take(n + 1).any(spreads) {
                        return None;
                    }
                    parts.get(*n).copied()
                }
                Step::Field(name) => {
                    // `["na" + "me"]: …` and `get name() {…}` can be it, too.
                    let computed = |&(s, _): &(usize, usize)| {
                        self.sign(s) == Some('[')
                            || self.word(s) == Some("get") && self.sign(s + 1).is_none()
                    };
                    if parts.iter().any(|p| spreads(p) || computed(p)) {
                        return None;
                    }
                    let is = |s: usize| match &self.tokens[s] {
                        Token::Word(w) => w == name,
                        Token::Text(t) => matches!(&t.parts[..], [w] if w == name),
                        Token::Sign(_) => false,
                    };
                    match parts.into_iter().rfind(|&(s, _)| is(s)) {
                        // `{ name }` takes a variable, `name() {}` is none.
                        Some((s, _)) if self.sign(s + 1) != Some(':') => return None,
                        found => found.map(|(s, e)| (s + 2, e)),
                    }
                }
            };
            let Some(found) = found else {
                return Some("undefined".to_string());
            };
            (from, to) = found;
        }
        self.text(from, to)
    }

    /// A string, a number or a word of the language as a title has it.
    fn text(&self, from: usize, to: usize) -> Option<String> {
        match &self.tokens[from..to] {
            [Token::Text(t)] | [Token::Text(t), Token::Word("as"), ..] => match &t.parts[..] {
                [whole] => Some(squeeze(whole)),
                _ => None,
            },
            [Token::Word(w @ ("true" | "false" | "null" | "undefined" | "NaN" | "Infinity"))] => {
                Some((*w).to_string())
            }
            tokens @ [.., Token::Word(last)]
                if tokens.len() <= 4 && last.starts_with(|c: char| c.is_ascii_digit()) =>
            {
                let mut number = String::new();
                for t in tokens {
                    match t {
                        Token::Word(w) => number.push_str(w),
                        Token::Sign(c) => number.push(*c),
                        Token::Text(_) => return None,
                    }
                }
                // `1e3` and `0x10` are written in another way.
                let value: f64 = number.parse().ok()?;
                (value.to_string() == number).then_some(number)
            }
            // One that means something else in a function can do so here.
            [Token::Word(name)] if self.values.bound.contains(name) => None,
            [Token::Word(name)] => match &self.values.constant(name, 0)?.parts[..] {
                [whole] => Some(squeeze(whole)),
                _ => None,
            },
            _ => None,
        }
    }
}
