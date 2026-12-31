//! The values that a loop, `forEach` or `each` gives to the titles of its
//! tests, where the source writes them: `for (const code of [400, 404])`.
//!
//! The rule: a name means what the block, the loop or the function around it
//! gives it. A list is known until one of its names is written or given to a
//! method that changes it, and so is a row: the names are its own, another
//! variable that is given it (`const first = rows[0]`), and the variable of a
//! loop or a function over it. What else gets hold of it is not seen: another
//! file, an object that holds it (`o.rows.push(…)`), and what a template puts
//! in. What `map`, `filter` or `slice` give is taken for something new.

use super::squeeze;
use super::titles::{Token, Values};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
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

/// What a name stands for. An expression is given by where it begins.
#[derive(Debug, Clone, Copy)]
enum Origin {
    Unknown,
    /// The variable of this expression.
    Value(usize),
    /// Something in this expression, or another name for it.
    Part(usize),
    /// Each value of the list that these tokens are.
    Each(usize, usize),
    /// What the calls of a function of this file give to its nth parameter.
    Calls {
        function: usize,
        nth: usize,
    },
}

/// A function, the place of its parameter, and what is taken of that.
type Parameter<'t> = (usize, usize, Vec<Step<'t>>);

/// What a name stands for in these tokens.
struct Given<'t> {
    /// Where the name is given.
    at: usize,
    from: usize,
    to: usize,
    of: Origin,
    path: Vec<Step<'t>>,
    /// The one of the same name around it.
    around: Option<usize>,
}

/// What is known of a function: where the brackets of its calls open, and
/// the methods that get it (the dot before each: `rows.forEach(rename)`).
#[derive(Default)]
struct Function {
    calls: Vec<usize>,
    methods: Vec<usize>,
}

/// The lists of a file, and the names that its loops give to their values.
pub(super) struct Rows<'a, 't> {
    tokens: &'a [Token<'t>],
    values: &'a Values<'a, 't>,
    /// The bracket that belongs to each, or the end.
    pairs: Vec<usize>,
    given: HashMap<&'t str, Vec<Given<'t>>>,
    known: RefCell<HashMap<(usize, Vec<Step<'t>>), Fill>>,
    /// The functions that only this file calls.
    functions: Vec<Function>,
    /// What is written: the bracket of a list or an object, or a name where
    /// it is given, and the member, if it is only that.
    changed: HashSet<(usize, Option<&'t str>)>,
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
            given: HashMap::new(),
            known: RefCell::default(),
            functions: Vec::new(),
            changed: HashSet::new(),
            given_by_calls: RefCell::default(),
            left: Cell::new(16 * tokens.len() + 1_000),
        };
        out.read_names();
        out.read_loops();
        out.read_functions();
        out.sort();
        out.read_writes();
        out
    }

    /// To be called when all names were read.
    pub fn sort(&mut self) {
        for all in self.given.values_mut() {
            // What was read last of a name counts.
            all.sort_by_key(|g| g.at);
            all.dedup_by(|new, old| {
                let same = new.at == old.at;
                if same {
                    std::mem::swap(new, old);
                }
                same
            });
            all.sort_by_key(|g| (g.from, Reverse(g.to)));
            // Of two in one block, nobody knows which is meant.
            all.dedup_by(|new, old| {
                let same = (new.from, new.to) == (old.from, old.to);
                if same {
                    old.of = Origin::Unknown;
                }
                same
            });
            let mut open: Vec<usize> = Vec::new();
            for i in 0..all.len() {
                while open.last().is_some_and(|&o| all[o].to < all[i].from) {
                    open.pop();
                }
                all[i].around = open.last().copied();
                open.push(i);
            }
        }
    }

    /// The lists of the variables that nothing changes.
    pub fn whole_lists(&self) -> impl Iterator<Item = (&'t str, &'a [Token<'t>])> {
        let changed: HashSet<usize> = self.changed.iter().map(|(at, _)| *at).collect();
        self.given.iter().filter_map(move |(name, all)| {
            let [given] = &all[..] else { return None };
            let Origin::Value(list) = given.of else {
                return None;
            };
            let known = !changed.contains(&given.at) && !changed.contains(&list);
            let known = known && self.is_whole(list);
            let list = self.tokens.get(list..=*self.pairs.get(list)?)?;
            known.then_some((*name, list))
        })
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

    /// Finds the variables and the parameters, and where each has its meaning.
    fn read_names(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        for i in 0..self.tokens.len() {
            match self.sign(i) {
                Some('{') => open.push(i),
                Some('}') => drop(open.pop()),
                Some('(') => {
                    let Some(body) = body_after(self.tokens, i, self.pairs[i]) else {
                        continue;
                    };
                    let to = self.end_of_statement(body);
                    for at in i + 1..self.pairs[i] {
                        self.give(at, (i, to), Origin::Unknown, Vec::new());
                    }
                }
                Some('\u{21d2}') if i > 0 => {
                    let to = self.end_of_statement(i + 1);
                    self.give(i - 1, (i - 1, to), Origin::Unknown, Vec::new());
                }
                _ => {}
            }
            if !matches!(self.word(i), Some("const" | "let" | "var")) {
                continue;
            }
            let name = i + 1;
            let (from, to) = match open.last() {
                Some(&o) => (o, self.pairs[o]),
                None => (0, self.tokens.len()),
            };
            let mut at = match self.sign(name) {
                Some('{' | '[') => self.pairs[name] + 1,
                _ => name + 1,
            };
            // `const rows: Row[] = [`: the type stands between.
            if self.sign(at) == Some(':') {
                let far = self.tokens.len().min(at + 60);
                while at < far && !matches!(self.sign(at), Some('=' | ';')) {
                    let opens = matches!(self.sign(at), Some('(' | '[' | '{'));
                    at = if opens { self.pairs[at] + 1 } else { at + 1 };
                }
            }
            let of = match (self.sign(at), self.word(at)) {
                // What a module gives is written behind the source.
                _ if self.word(at + 1) == Some("require") => continue,
                (_, Some("of" | "in")) => continue,
                (Some('='), _) if self.word(name).is_some() => {
                    self.give(name, (from, to), Origin::Value(at + 1), Vec::new());
                    continue;
                }
                (Some('='), _) => Origin::Part(at + 1),
                _ => Origin::Unknown,
            };
            self.bind(name, from, to, of, &[]);
        }
    }

    fn give(&mut self, at: usize, (from, to): (usize, usize), of: Origin, path: Vec<Step<'t>>) {
        let Some(name) = self.word(at) else { return };
        self.given.entry(name).or_default().push(Given {
            at,
            from,
            to,
            of,
            path,
            around: None,
        });
    }

    /// Finds what is written: `a = b`, `a.b += c`, `a[0]++`, `[a.b] = c`,
    /// `a.push(b)`, `Object.assign(a, b)`.
    fn read_writes(&mut self) {
        const CHANGES: &str = " push pop shift unshift splice sort reverse fill copyWithin ";
        const CHANGES_FIRST: &str = " assign defineProperty defineProperties call apply ";
        let is_in = |all: &str, w: &str| all.contains(&format!(" {w} "));
        let mut changed = HashSet::new();
        for i in 1..self.tokens.len() {
            match &self.tokens[i] {
                Token::Sign('=') if self.sign(i + 1) != Some('=') => {
                    let mut end = i - 1;
                    while end > 0 && self.sign(end).is_some_and(|c| "+-*/%&|^?".contains(c)) {
                        end -= 1;
                    }
                    self.write(end, &mut changed);
                }
                Token::Sign(c @ ('+' | '-')) if self.sign(i + 1) == Some(*c) => {
                    self.write(i - 1, &mut changed);
                }
                Token::Word(_) if self.sign(i + 1) != Some('(') => {}
                Token::Word(w) if self.sign(i - 1) == Some('.') && is_in(CHANGES, w) => {
                    self.reach(self.root(i.wrapping_sub(2)), None, &mut changed);
                }
                Token::Word(w) if is_in(CHANGES_FIRST, w) => {
                    self.reach(Some(i + 2), None, &mut changed);
                }
                _ => {}
            }
        }
        self.changed = changed;
    }

    /// Takes what the expression that ends at `end` stands for as written.
    fn write(&self, end: usize, changed: &mut HashSet<(usize, Option<&'t str>)>) {
        let before = |at: usize| at.checked_sub(1);
        // Not where the name is given: `const a = b`.
        let name = |at: usize, changed: &mut HashSet<_>| {
            let given = self.word(at).and_then(|name| self.given_at(name, at));
            changed.extend(given.filter(|g| g.at != at).map(|g| (g.at, None)));
        };
        match (self.sign(end), before(end).and_then(|b| self.sign(b))) {
            (Some(']' | '}'), _) => {
                let open = self.pairs[end];
                let of = before(open).filter(|_| self.sign(end) == Some(']'));
                if let Some(root) = of.and_then(|b| self.root(b)) {
                    self.reach(Some(root), None, changed);
                } else if !before(open).is_some_and(|b| self.word(b).is_some()) {
                    for at in open..end {
                        match self.sign(at + 1) {
                            Some('.' | '[') => self.reach(Some(at), None, changed),
                            _ => name(at, changed),
                        }
                    }
                }
            }
            (None, Some('.')) => {
                let member = self.word(end).filter(|w| *w != "length");
                self.reach(self.root(end.wrapping_sub(2)), member, changed);
            }
            _ => name(end, changed),
        }
    }

    /// The name that an expression begins with which ends at `at`:
    /// `rows` of `rows.at(1).tags[0]`.
    fn root(&self, mut at: usize) -> Option<usize> {
        loop {
            while let Some(c) = self.sign(at) {
                at = match c {
                    ')' | ']' => self.pairs[at].checked_sub(1)?,
                    '?' | '!' => at.checked_sub(1)?,
                    _ => return None,
                };
            }
            self.word(at)?;
            if at < 2 || self.sign(at - 1) != Some('.') {
                return Some(at);
            }
            at -= 2;
        }
    }

    /// Notes that what the expression that begins at `at` stands for is
    /// written, or only this member of it.
    fn reach(
        &self,
        at: Option<usize>,
        member: Option<&'t str>,
        changed: &mut HashSet<(usize, Option<&'t str>)>,
    ) {
        const NEW: &str =
            " map flatMap filter slice concat flat join keys values entries reduce toSorted ";
        let mut seen: HashSet<usize> = HashSet::new();
        // Each with where it ends, if that is not at its own end.
        const ALL: usize = usize::MAX;
        let mut todo: Vec<(usize, usize)> = at.map(|at| (at, ALL)).into_iter().collect();
        while let Some((at, end)) = todo.pop() {
            if matches!(self.sign(at), Some('[' | '{')) {
                changed.insert((at, member));
            }
            let Some(name) = self.word(at) else { continue };
            let method = self.word(at + 2).filter(|_| self.sign(at + 1) == Some('.'));
            if at + 1 < end && method.is_some_and(|w| NEW.contains(&format!(" {w} "))) {
                continue;
            }
            let Some(given) = self.given_at(name, at).filter(|g| seen.insert(g.at)) else {
                continue;
            };
            match given.of {
                Origin::Unknown => {}
                Origin::Value(of) | Origin::Part(of) => todo.push((of, ALL)),
                Origin::Each(of, end) => todo.push((of, end)),
                Origin::Calls { function, nth } => {
                    let Function { calls, methods } = &self.functions[function];
                    let size: usize = calls.iter().map(|&c| self.pairs[c] - c + 1).sum();
                    let size = size + methods.len();
                    let Some(left) = self.left.get().checked_sub(size) else {
                        self.left.set(0);
                        return;
                    };
                    self.left.set(left);
                    let given = |&c: &usize| Some((self.parts(c).get(nth)?.0, ALL));
                    todo.extend(calls.iter().filter_map(given));
                    // The list itself is the third that a method gives.
                    let methods = methods.iter().filter(|_| nth != 1);
                    todo.extend(methods.filter_map(|&dot| Some((self.root(dot - 1)?, dot))));
                }
            }
        }
    }

    /// Whether the file writes what is at `path` in the list or the object
    /// that opens at `at`.
    fn is_changed(&self, at: usize, path: &[Step<'t>]) -> bool {
        // Without anything left, not all of it was read.
        self.left.get() == 0
            || self.changed.contains(&(at, None))
            || path.iter().any(|s| match s {
                Step::Field(f) => self.changed.contains(&(at, Some(&**f))),
                Step::Place(_) => false,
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
            Token::Word(w) if from + 1 == to => match self.given_at(w, from)? {
                Given { at, .. } if self.is_changed(*at, &[]) => None,
                Given {
                    of: Origin::Value(list),
                    ..
                } => Some(*list).filter(|&l| self.is_whole(l)),
                _ => None,
            },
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
                    let of = dot.checked_sub(1).and_then(|last| {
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
                        (!more).then_some(Origin::Each(from, dot))
                    });
                    self.read_function(i + 2, of.unwrap_or(Origin::Unknown), false);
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
        let to = self.end_of_statement(close + 1);
        self.bind(name, at, to, Origin::Each(of + 1, close), &[]);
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
        let mut methods: HashMap<&'t str, Vec<usize>> = HashMap::new();
        for i in 0..self.tokens.len() {
            let Some(name) = self.word(i) else { continue };
            let Some(Some((declared, ..))) = functions.get(name) else {
                continue;
            };
            let before = i.checked_sub(1).and_then(|b| self.sign(b));
            if *declared == i || before == Some('.') {
                continue;
            }
            if self.sign(i + 1) == Some('(') {
                calls.entry(name).or_default().push(i + 1);
            } else if before == Some('(') && i > 2 && self.sign(i - 3) == Some('.') {
                methods.entry(name).or_default().push(i - 3);
            } else {
                // Given to something that can call it.
                functions.insert(name, None);
            }
        }
        for (name, found) in functions {
            let Some((_, params, to)) = found else {
                continue;
            };
            let function = self.functions.len();
            self.functions.push(Function {
                calls: calls.remove(name).unwrap_or_default(),
                methods: methods.remove(name).unwrap_or_default(),
            });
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
                Some(';' | ',' | ')' | ']' | '}') => return at,
                None if at > from => {
                    let begins = ["const", "let", "var", "export", "import", "return"];
                    if self.word(at).is_some_and(|w| begins.contains(&w)) {
                        return at;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        at
    }

    /// `async (c, i) => …`, `function (c) {…}`: with `spread` each value of a
    /// row is a parameter of its own.
    fn read_function(&mut self, at: usize, of: Origin, spread: bool) {
        let mut at = at + usize::from(self.word(at) == Some("async"));
        if self.word(at) == Some("function") {
            at += 1 + usize::from(self.word(at + 1).is_some());
        }
        if self.word(at).is_some() {
            if self.sign(at + 1) == Some('\u{21d2}') {
                self.bind(at, at, self.end_of_statement(at + 2), of, &[]);
            }
            return;
        }
        let Some('(') = self.sign(at) else { return };
        let Some(body) = body_after(self.tokens, at, self.pairs[at]) else {
            return;
        };
        let (from, to) = (at, self.end_of_statement(body));
        for (n, (start, _)) in self.parts(at).into_iter().take(16).enumerate() {
            match (spread, n) {
                (true, n) => self.bind(start, from, to, of, &[Step::Place(n)]),
                (false, 0) => self.bind(start, from, to, of, &[]),
                // The list again, behind the place in it.
                (false, 2) => {
                    if let Origin::Each(list, _) = of {
                        self.bind(start, from, to, Origin::Part(list), &[]);
                    }
                }
                _ => {}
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
            // `{ name = "a" }`: what it is without a value.
            let of = match self.sign(at + 1) {
                Some('=') => Origin::Unknown,
                _ => of,
            };
            self.give(at, (from, to), of, path);
        }
    }

    /// `each(rows)("title", (a, b) => …)`: the list of the first call opens
    /// at `open`, the second at `call`.
    pub fn read_each(&mut self, open: usize, call: usize) {
        let of = match self.sign(open) {
            Some('(') => Origin::Each(open + 1, self.pairs[open]),
            _ => Origin::Unknown,
        };
        self.given.entry("").or_default().push(Given {
            at: call,
            from: call,
            to: self.pairs[call],
            of,
            path: Vec::new(),
            around: None,
        });
        let function = self.parts(call).into_iter().nth(1);
        if let Some((at, _)) = function {
            let spread = self.has_lists(open);
            self.read_function(at, of, spread);
        }
    }

    /// Whether the rows of the `each` whose brackets open at `open` are lists
    /// of their own.
    fn has_lists(&self, open: usize) -> bool {
        let list = self.list(open + 1, self.pairs[open]);
        list.is_some_and(|l| self.sign(l + 1) == Some('['))
    }

    /// What the `n`th placeholder of the title of an `each` takes.
    pub fn of_place(&self, open: usize, n: usize) -> Option<Access<'t>> {
        let path = match (self.has_lists(open), n) {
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

    /// What `name` is given by the innermost block, loop or function around
    /// `at` that has it.
    fn given_at(&self, name: &str, at: usize) -> Option<&Given<'t>> {
        let all = self.given.get(name)?;
        let mut near = all.partition_point(|g| g.from <= at).checked_sub(1);
        while let Some(given) = near.map(|n| &all[n]) {
            if at <= given.to {
                return Some(given);
            }
            near = given.around;
        }
        None
    }

    /// What `of` can be at the token `at`.
    pub fn fill(&self, of: &Access<'t>, at: usize) -> Fill {
        let held = || match &self.values.held_outside(of, 0)?.parts[..] {
            [whole] => Some(Rc::new([squeeze(whole)].into())),
            _ => None,
        };
        let Some(given) = self.given_at(of.root, at) else {
            return held();
        };
        let path = [&given.path[..], &of.path].concat();
        if self.is_changed(given.at, &[]) {
            return None;
        }
        let all = match given.of {
            Origin::Unknown | Origin::Part(_) => return None,
            Origin::Value(at) => {
                return if self.is_changed(at, &path) {
                    None
                } else {
                    held()
                };
            }
            Origin::Each(from, to) => {
                let list = self.list(from, to)?;
                if self.is_changed(list, &path) {
                    return None;
                }
                self.all(list, path)?
            }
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
        let Function { calls, methods } = &self.functions[function];
        if !methods.is_empty() {
            return None;
        }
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

/// Where the body begins of the function whose parameters are in these
/// brackets: `(a) => …`, `run(a) {`, `(a): T => …`.
pub(super) fn body_after(tokens: &[Token<'_>], open: usize, close: usize) -> Option<usize> {
    let begins = |at: usize| match tokens.get(at)? {
        Token::Sign('\u{21d2}') => Some(at + 1),
        Token::Sign('{') => Some(at),
        _ => None,
    };
    let head = open.checked_sub(1).map(|b| &tokens[b]);
    match tokens.get(close + 1)? {
        Token::Sign('{') => {
            let Some(Token::Word(w)) = head else {
                return None;
            };
            let is = !matches!(*w, "if" | "for" | "while" | "switch" | "with");
            is.then_some(close + 1)
        }
        Token::Sign(':') => (close + 2..close + 18)
            .take_while(|&at| !matches!(tokens.get(at), Some(Token::Sign(';' | ',' | ')' | '='))))
            .find_map(begins),
        _ => begins(close + 1),
    }
}
