//! The values that a loop, `forEach` or `each` gives to the titles of its
//! tests, where the source writes them: `for (const code of [400, 404])`.
//!
//! The rule: a list is known by its name, if the file gives that name once and
//! has no `name =` but there, whatever that is part of (an attribute of a tag,
//! a field, a type). What a loop or a function gives a name holds in it only.
//! A field of the rows is known until it is written through a name of the list:
//! its own, a variable that is given a part of it anywhere (`const first =
//! rows[0]`), and that of a loop or a function over it; the rows are, until one
//! is written or a method changes them. What else gets hold of a list is not
//! seen: another file, an object (`o.rows.push(…)`), what a template puts in.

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

/// The first field of what is written in a list; `None` is all of a row.
type Field<'t> = Option<&'t str>;

type Steps<'t> = Vec<Step<'t>>;

/// To the end of an expression.
const ALL: usize = usize::MAX;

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
    /// What is at the path in the expression from here, to there at most.
    Value(usize, usize),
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

/// The lists of a file, and the names that its loops give to their values.
pub(super) struct Rows<'a, 't> {
    tokens: &'a [Token<'t>],
    values: &'a Values<'a, 't>,
    /// The bracket that belongs to each, or the end.
    pairs: Vec<usize>,
    /// What loops and functions give, and what the variables are.
    given: HashMap<&'t str, Vec<Given<'t>>>,
    variables: HashMap<&'t str, Vec<Given<'t>>>,
    /// The names of loops that are a `const`.
    fixed: HashSet<usize>,
    known: RefCell<HashMap<(usize, Vec<Step<'t>>), Fill>>,
    /// The uses of each function that only this file calls: where the brackets
    /// of a call open, and the dot of a method that gets it (`rows.map(name)`).
    functions: Vec<Vec<usize>>,
    /// What is written in each list and object, by its bracket, and in each
    /// name, by where it is given.
    changed: RefCell<HashMap<usize, HashSet<Field<'t>>>>,
    reached: RefCell<HashSet<(usize, Field<'t>)>>,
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
            variables: HashMap::new(),
            fixed: HashSet::new(),
            known: RefCell::default(),
            functions: Vec::new(),
            changed: RefCell::default(),
            reached: RefCell::default(),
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
            all.reverse();
            all.sort_by_key(|g| g.at);
            all.dedup_by_key(|g| g.at);
            all.sort_by_key(|g| (g.from, Reverse(g.to)));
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
        self.variables.keys().filter_map(|name| {
            let list = self.whole(name, None)?;
            let is_whole = !self.changed.borrow().contains_key(&list);
            is_whole.then_some((*name, self.tokens.get(list..=self.pairs[list])?))
        })
    }

    /// Where the list opens that the name stands for, there if it says so.
    fn whole(&self, name: &str, at: Option<usize>) -> Option<usize> {
        let own = match &self.variables.get(name)?[..] {
            [own] if own.path.is_empty() && !self.is_changed(own.at, &[]) => own,
            _ => return None,
        };
        let holds = |at| (own.from..=own.to).contains(&at) && self.given_at(name, at).is_none();
        let is = at.is_none_or(holds);
        match own.of {
            Origin::Value(list, _) if is => Some(list).filter(|&l| self.is_whole(l)),
            _ => None,
        }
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

    /// Finds the variables, and where each parameter has its meaning.
    fn read_names(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        // Where each body begins and ends.
        let mut ends: HashMap<usize, usize> = HashMap::new();
        for i in 0..self.tokens.len() {
            let function = match self.sign(i) {
                Some('(') => {
                    body_after(self.tokens, i, self.pairs[i]).map(|b| (i, self.pairs[i], b))
                }
                Some('\u{21d2}') if i > 0 && self.word(i - 1).is_some() => {
                    Some((i - 1, i - 1, i + 1))
                }
                _ => None,
            };
            if let Some((from, last, body)) = function {
                // That of `(a) => (b) => …` ends with it.
                let around = ends.get(&from).filter(|_| self.sign(body) != Some('{'));
                let to = around.map_or_else(|| self.end_of_statement(body), |&to| to);
                ends.insert(body, to);
                if self.may_read(last - from) {
                    for at in from..=last {
                        self.give(false, at, (from, to), Origin::Unknown, Vec::new());
                    }
                }
            }
            match self.sign(i) {
                Some('{') => open.push(i),
                Some('}') => drop(open.pop()),
                _ => {}
            }
            let name = i + 1;
            if !self.declares(name) {
                continue;
            }
            let (from, to) = open.last().map_or((0, usize::MAX), |&o| (o, self.pairs[o]));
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
                _ if self.word(at + 1) == Some("require") && at > name + 1 => continue,
                (_, Some("of" | "in")) => continue,
                (Some('='), _) => Origin::Value(at + 1, ALL),
                _ => Origin::Unknown,
            };
            for (at, path) in self.pattern(name, &[]) {
                self.give(true, at, (from, to), of, path);
            }
        }
    }

    /// Notes what the name at `at` is given, as a variable of its `own` or not.
    fn give(&mut self, own: bool, at: usize, scope: (usize, usize), of: Origin, path: Steps<'t>) {
        let Some(name) = self.word(at) else { return };
        let all = match own {
            true => &mut self.variables,
            false => &mut self.given,
        };
        all.entry(name).or_default().push(Given {
            at,
            from: scope.0,
            to: scope.1,
            of,
            path,
            around: None,
        });
    }

    /// Finds what is written: `a = b`, `a.b += c`, `a[0]++`, `[a.b] = c`,
    /// `a.push(b)`, `Object.assign(a, b)`.
    fn read_writes(&self) {
        const FIRST: [&str; 3] = ["assign", "defineProperty", "defineProperties"];
        // One in the body of a loop hides that of the loop.
        for (name, all) in &self.variables {
            for given in all.iter().filter_map(|own| self.given_at(name, own.at)) {
                self.note(given.at, None);
            }
        }
        for i in 0..self.tokens.len() {
            match &self.tokens[i] {
                Token::Sign('=') if i > 0 && self.sign(i + 1) != Some('=') => {
                    let mut end = i - 1;
                    while end > 0 && self.sign(end).is_some_and(|c| "+-*/%&|^?".contains(c)) {
                        end -= 1;
                    }
                    self.write(end);
                }
                Token::Sign(c @ ('+' | '-')) if i > 0 && self.sign(i + 1) == Some(*c) => {
                    self.write(i - 1);
                }
                Token::Word(w) if i > 1 && self.sign(i - 1) == Some('.') => {
                    // `push(` or `push?.(`.
                    let call = i + 1 + 2 * usize::from(self.sign(i + 1) == Some('?'));
                    let is_call = self.sign(call) == Some('(');
                    let by_other =
                        matches!(*w, "call" | "apply") && self.word(i - 2).is_some_and(changes);
                    if is_call && (by_other || FIRST.contains(w)) {
                        self.reach(call + 1, ALL);
                    } else if (is_call && changes(w) || *w == "length")
                        && let Some(root) = self.root(i - 2)
                    {
                        self.reach(root, i - 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// Takes what the expression that ends at `end` stands for as written.
    fn write(&self, end: usize) {
        let name = |at: usize| {
            let Some(name) = self.word(at) else { return };
            // In the pattern of a loop, this is what it is without a value.
            let given = self.given_at(name, at);
            let given = given.filter(|g| g.at == at || !self.fixed.contains(&g.at));
            let own = self.variables.get(name).filter(|_| !self.declares(at));
            for given in given.into_iter().chain(own.and_then(|all| all.first())) {
                self.note(given.at, None);
            }
        };
        let is_pattern = matches!(self.sign(end), Some(')' | ']' | '}'));
        match self.root(end) {
            Some(root) if root < end => self.reach(root, end + 1),
            None if is_pattern && !self.declares(self.pairs[end]) => {
                for at in self.pairs[end] + 1..end {
                    match (self.sign(at - 1), self.sign(at + 1)) {
                        (Some('.'), _) | (_, Some(':')) => {}
                        (_, Some('.' | '[')) => self.reach(at, ALL),
                        _ => name(at),
                    }
                }
            }
            _ => name(end),
        }
    }

    /// Whether this stands behind `const`, `let` or `var`.
    fn declares(&self, at: usize) -> bool {
        let before = at.checked_sub(1).and_then(|b| self.word(b));
        matches!(before, Some("const" | "let" | "var"))
    }

    /// The name that an expression begins with which ends at `at`:
    /// `rows` of `rows.at(1).tags[0]`.
    fn root(&self, mut at: usize) -> Option<usize> {
        loop {
            at = match self.sign(at) {
                Some(')' | ']') => self.pairs[at].checked_sub(1)?,
                Some('?' | '!') => at.checked_sub(1)?,
                Some(_) => return None,
                None if at > 1 && self.sign(at - 1) == Some('.') => at - 2,
                None => {
                    let no_name = ["return", "of", "const", "let", "var"];
                    return self.word(at).filter(|w| !no_name.contains(w)).map(|_| at);
                }
            }
        }
    }

    /// The first field that is taken in the expression from `from` to `end`:
    /// `tags` in `rows.at(1).tags[0]`; none where a call gives something new.
    fn taken(&self, from: usize, end: usize) -> Option<Field<'t>> {
        let mut at = match self.sign(from) {
            Some('[' | '{') => self.pairs[from] + 1,
            Some(_) => return None,
            None => from + 1,
        };
        let mut field = None;
        while at < end {
            at = match (self.sign(at), self.sign(at + 1)) {
                (Some('!'), _) | (Some('?'), Some('.')) | (Some('.'), Some('[')) => at + 1,
                (Some('.'), None) if self.sign(at + 2) == Some('(') => {
                    let gives_rows = ["at", "find", "values", "entries"];
                    gives_rows.contains(&self.word(at + 1)?).then_some(())?;
                    self.pairs[at + 2] + 1
                }
                (Some('.'), None) => {
                    field = field.or(self.word(at + 1));
                    at + 2
                }
                (Some('['), _) => self.pairs[at] + 1,
                (Some('('), _) => return None,
                _ => break,
            };
        }
        Some(field)
    }

    /// Notes as written what the expression from `from` to `end` stands for.
    fn reach(&self, from: usize, end: usize) {
        let mut todo = vec![(from, end, None)];
        while let Some((from, end, field)) = todo.pop() {
            if !self.may_read(1) {
                return;
            }
            let Some(field) = self.taken(from, end).map(|f| f.or(field)) else {
                continue;
            };
            let Some(name) = self.word(from) else {
                self.note(from, field);
                continue;
            };
            let all = self.variables.get(name).map_or(&[][..], |all| all);
            // What was asked for once is noted.
            let is_new = |g: &&Given<'t>| self.reached.borrow_mut().insert((g.at, field));
            let given = self.given_at(name, from).filter(is_new);
            let own = all.first().filter(is_new).map_or(&[][..], |_| all);
            for given in given.into_iter().chain(own) {
                let first = given.path.iter().find_map(|s| match s {
                    Step::Field(Cow::Borrowed(f)) => Some(*f),
                    _ => None,
                });
                let field = first.or(field);
                match given.of {
                    Origin::Unknown => {}
                    Origin::Value(of, end) | Origin::Each(of, end) => todo.push((of, end, field)),
                    Origin::Calls { function, nth } => {
                        for &call in &self.functions[function] {
                            if self.sign(call) == Some('.') {
                                todo.extend(self.root(call - 1).map(|of| (of, call, field)));
                            } else if self.may_read(self.pairs[call] - call) {
                                let part = self.parts(call).get(nth).copied();
                                todo.extend(part.map(|(of, _)| (of, ALL, field)));
                            }
                        }
                    }
                }
            }
        }
    }

    fn note(&self, at: usize, field: Field<'t>) {
        let mut changed = self.changed.borrow_mut();
        changed.entry(at).or_default().insert(field);
    }

    /// Whether this much may still be looked at.
    fn may_read(&self, size: usize) -> bool {
        let left = self.left.get().checked_sub(size);
        self.left.set(left.unwrap_or(0));
        left.is_some()
    }

    /// Whether the file writes what is at `path` in the list, the object or
    /// the name at `at`, or what has it.
    fn is_changed(&self, at: usize, path: &[Step<'t>]) -> bool {
        let changed = self.changed.borrow();
        let has = |all: &HashSet<Field<'t>>| {
            let is = |s: &Step<'t>| matches!(s, Step::Field(f) if all.contains(&Some(&**f)));
            all.contains(&None) || path.iter().any(is)
        };
        // Without anything left, not all of it was read.
        self.left.get() == 0 || changed.get(&at).is_some_and(has)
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
            Token::Word(w) if from + 1 == to => self.whole(w, Some(from)),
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
                    let of = dot.checked_sub(1).map(|last| match self.root(last) {
                        None if self.sign(last) == Some(']') => {
                            let from = self.pairs[last];
                            // `(await load())['a']` takes a part of something.
                            match from.checked_sub(1).and_then(|b| self.sign(b)) {
                                Some(')' | ']' | '.') => Origin::Unknown,
                                _ => Origin::Each(from, dot),
                            }
                        }
                        from => from.map_or(Origin::Unknown, |from| Origin::Each(from, dot)),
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
        if self.sign(open) != Some('(') || !self.declares(open + 2) {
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
        if self.word(open + 1) == Some("const") {
            self.fixed.extend(name..of);
        }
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
            let body = match self.sign(params) {
                Some('(') => body_after(self.tokens, params, self.pairs[params]),
                _ => Some(params + 2),
            };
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
        let mut uses: HashMap<&'t str, Vec<usize>> = HashMap::new();
        for i in 0..self.tokens.len() {
            let Some(name) = self.word(i) else { continue };
            let Some(Some((declared, ..))) = functions.get(name) else {
                continue;
            };
            let before = i.checked_sub(1).and_then(|b| self.sign(b));
            if *declared == i || before == Some('.') {
                continue;
            }
            let of_method = before == Some('(') && i > 2 && self.sign(i - 3) == Some('.');
            match self.sign(i + 1) {
                Some('(') => uses.entry(name).or_default().push(i + 1),
                _ if of_method => uses.entry(name).or_default().push(i - 3),
                // Given to something that can call it.
                _ => drop(functions.insert(name, None)),
            }
        }
        for (name, found) in functions {
            let Some((_, params, to)) = found else {
                continue;
            };
            let function = self.functions.len();
            self.functions.push(uses.remove(name).unwrap_or_default());
            if self.sign(params) != Some('(') {
                self.bind(params, params, to, Origin::Calls { function, nth: 0 }, &[]);
                continue;
            }
            for (nth, (start, _)) in self.parts(params).into_iter().take(16).enumerate() {
                // `...all` has none.
                self.bind(start, params, to, Origin::Calls { function, nth }, &[]);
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
                    if let Origin::Each(list, end) = of {
                        self.bind(start, from, to, Origin::Value(list, end), &[]);
                    }
                }
                _ => {}
            }
        }
    }

    /// Gives the names of the pattern at `at` their part of each value.
    fn bind(&mut self, at: usize, from: usize, to: usize, of: Origin, path: &[Step<'t>]) {
        for (at, path) in self.pattern(at, path) {
            self.give(false, at, (from, to), of, path);
        }
    }

    /// The names in the pattern at `at`, and what each takes.
    fn pattern(&self, at: usize, path: &[Step<'t>]) -> Vec<(usize, Vec<Step<'t>>)> {
        let mut names: Vec<(usize, Vec<Step<'t>>)> = Vec::new();
        let with = |step: Step<'t>| [path, &[step]].concat();
        match self.sign(at) {
            None => names.push((at, path.to_vec())),
            Some('{') => {
                for (s, _) in self.parts(at) {
                    let Some(key) = self.word(s) else { continue };
                    let name = s + 2 * usize::from(self.sign(s + 1) == Some(':'));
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
        names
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
        let Some(given) = self.given_at(of.root, at) else {
            let held = self.values.held_outside(of, 0)?;
            let changed = |g: &Given<'t>| match g.of {
                _ if self.is_changed(g.at, &[]) => true,
                Origin::Value(at, _) => self.is_changed(at, &[&g.path[..], &of.path].concat()),
                _ => false,
            };
            let mut own = self.variables.get(of.root).into_iter().flatten();
            return match &held.parts[..] {
                [whole] if self.left.get() > 0 && !own.any(changed) => {
                    Some(Rc::new([squeeze(whole)].into()))
                }
                _ => None,
            };
        };
        let path = [&given.path[..], &of.path].concat();
        if self.is_changed(given.at, &[]) {
            return None;
        }
        let all = match given.of {
            Origin::Unknown | Origin::Value(..) => return None,
            Origin::Each(from, to) => {
                let list = self.list(from, to);
                self.all(list.filter(|&l| !self.is_changed(l, &path))?, path)?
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
        let calls = &self.functions[function];
        let size = |&c: &usize| self.pairs[c] - c;
        if calls.iter().any(|&c| self.sign(c) == Some('.'))
            || !self.may_read(calls.iter().map(size).sum())
        {
            return None;
        }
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
        let known = calls.iter().all(|&c| give(c).is_some());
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
        if !self.may_read(self.pairs[list] - list) {
            return None;
        }
        let rows = self.parts(list).into_iter();
        let all: Option<HashSet<String>> = rows.map(|r| self.at(r, &key.1)).collect();
        let out = all.map(Rc::new);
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

/// Whether the method of a list with this name changes it.
fn changes(method: &str) -> bool {
    " push pop shift unshift splice sort reverse fill copyWithin ".contains(&format!(" {method} "))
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
            let is = !matches!(*w, "if" | "for" | "await" | "while" | "switch" | "with");
            is.then_some(close + 1)
        }
        Token::Sign(':') if is_named_function(tokens, open) => after_type(tokens, close + 2),
        Token::Sign(':') => (close + 2..close + 18)
            .take_while(|&at| !matches!(tokens.get(at), Some(Token::Sign(';' | ',' | ')' | '='))))
            .find_map(begins),
        _ => begins(close + 1),
    }
}

/// Whether `function (` or `function run(` stands here.
fn is_named_function(tokens: &[Token<'_>], open: usize) -> bool {
    let is = |n: usize| open.checked_sub(n).map(|b| &tokens[b]) == Some(&Token::Word("function"));
    is(1) || is(2)
}

/// Where the body begins behind the type that a function gives back:
/// `Record<string, number> {`, `{ a: number } {`.
fn after_type(tokens: &[Token<'_>], from: usize) -> Option<usize> {
    let mut open = 0usize;
    for (at, t) in tokens.iter().enumerate().skip(from) {
        match t {
            // Behind these, it is a part of the type.
            Token::Sign('{')
                if open == 0
                    && !matches!(
                        tokens[at - 1],
                        Token::Sign(':' | '|' | '&' | '<' | ',' | '?' | '\u{21d2}')
                    ) =>
            {
                return Some(at);
            }
            Token::Sign('(' | '[' | '{') => open += 1,
            Token::Sign(')' | ']' | '}') => open = open.checked_sub(1)?,
            Token::Sign(';') if open == 0 => return None,
            Token::Word("function") => return None,
            _ => {}
        }
    }
    None
}
