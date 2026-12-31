//! The values that a loop, `forEach` or `each` gives to the titles of its
//! tests, where the source writes them: `for (const code of [400, 404])`.
//!
//! The rule: a name means what the block, the loop or the function around it
//! gives it. What is at a place of a list is known until that place, or what
//! has it, is written or changed by a method, through one of its names: its
//! own, a variable that is given it (`const first = rows[0]`), and that of a
//! loop or a function over it. `at`, `find`, `values` and `entries` give the
//! same rows, and what any other call gives is taken for something new. What
//! else gets hold of a list is not seen: another file, an object that holds it
//! (`o.rows.push(…)`), and what a template puts in.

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

/// Where something is in a list or an object; `None` is any place.
type Path<'t> = Vec<Option<Step<'t>>>;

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

/// What is known of a function: where the brackets of its calls open, and
/// the methods that get it (the dot before each: `rows.forEach(rename)`).
type Function = (Vec<usize>, Vec<usize>);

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
    /// What is written in each list and object, by its bracket, and in each
    /// name, by where it is given.
    changed: RefCell<HashMap<usize, HashSet<Path<'t>>>>,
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
            changed: RefCell::default(),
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
        self.given.iter().filter_map(move |(name, all)| {
            let [given] = &all[..] else { return None };
            let list = self.whole(given)?;
            let is_whole = !self.changed.borrow().contains_key(&list);
            is_whole.then_some((*name, self.tokens.get(list..=self.pairs[list])?))
        })
    }

    /// Where the list opens that is all of what a name is given.
    fn whole(&self, given: &Given<'t>) -> Option<usize> {
        let is = given.path.is_empty() && !self.is_changed(given.at, &[]);
        match given.of {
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

    /// Finds the variables and the parameters, and where each has its meaning.
    fn read_names(&mut self) {
        let mut open: Vec<(usize, Option<usize>)> = Vec::new();
        // The bodies of functions, and the one around each block: `var` is its.
        let mut bodies: HashSet<usize> = HashSet::new();
        for i in 0..self.tokens.len() {
            match self.sign(i) {
                Some('{') => {
                    let around = open.last().and_then(|o| o.1);
                    open.push((i, bodies.get(&i).copied().or(around)));
                }
                Some('}') => drop(open.pop()),
                Some('(') => {
                    let Some(body) = body_after(self.tokens, i, self.pairs[i]) else {
                        continue;
                    };
                    if i.checked_sub(1).and_then(|b| self.word(b)) != Some("catch") {
                        bodies.insert(body);
                    }
                    let to = self.end_of_statement(body);
                    for at in i + 1..self.pairs[i] {
                        self.give(at, (i, to), Origin::Unknown, Vec::new());
                    }
                }
                Some('\u{21d2}') if i > 0 => {
                    bodies.insert(i + 1);
                    let to = self.end_of_statement(i + 1);
                    self.give(i - 1, (i - 1, to), Origin::Unknown, Vec::new());
                }
                _ => {}
            }
            if !matches!(self.word(i), Some("const" | "let" | "var")) {
                continue;
            }
            let name = i + 1;
            let is_var = self.word(i) == Some("var");
            let around = open.last();
            let around = around.and_then(|o| if is_var { o.1 } else { Some(o.0) });
            let (from, to) = around.map_or((0, self.tokens.len()), |o| (o, self.pairs[o]));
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
                (Some('='), _) => Origin::Value(at + 1, ALL),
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
    fn read_writes(&self) {
        const FIRST: [&str; 3] = ["assign", "defineProperty", "defineProperties"];
        let mut others: HashSet<usize> = HashSet::new();
        for i in 0..self.tokens.len() {
            match &self.tokens[i] {
                Token::Sign('<') => self.read_tag(i, &mut others),
                Token::Word("type") if self.begins_statement(i) => others.extend([i + 1]),
                Token::Word("class" | "enum") => self.read_fields(i, &mut others),
                Token::Sign('=') if i > 0 && self.sign(i + 1) != Some('=') => {
                    let mut end = i - 1;
                    while end > 0 && self.sign(end).is_some_and(|c| "+-*/%&|^?".contains(c)) {
                        end -= 1;
                    }
                    self.write(end, &others);
                }
                Token::Sign(c @ ('+' | '-')) if i > 0 && self.sign(i + 1) == Some(*c) => {
                    self.write(i - 1, &others);
                }
                Token::Word(w) if i > 1 && self.sign(i - 1) == Some('.') => {
                    // `push(` or `push?.(`.
                    let call = i + 1 + 2 * usize::from(self.sign(i + 1) == Some('?'));
                    if self.sign(call) != Some('(') {
                        continue;
                    }
                    let by_other =
                        matches!(*w, "call" | "apply") && self.word(i - 2).is_some_and(changes);
                    if by_other || FIRST.contains(w) {
                        self.reach(call + 1, ALL);
                    } else if changes(w)
                        && let Some(root) = self.root(i - 2)
                    {
                        self.reach(root, i - 1);
                    }
                }
                _ => {}
            }
        }
    }

    // The three below find the names before a `=` that are no variables. In
    // doubt it is one: without semicolons, `a < b` and `rows = […]` in the next
    // line look like a tag.

    /// Whether a statement surely begins at `at`: `type Code = number`.
    fn begins_statement(&self, at: usize) -> bool {
        at == 0
            || self.sign(at - 1).is_some_and(|c| ";{}".contains(c))
            || matches!(self.word(at - 1), Some("export" | "declare"))
    }

    /// The attributes of the tag at `at` (`<Badge code={code} />`), when it is
    /// closed, and stands where nothing can be compared.
    fn read_tag(&self, mut at: usize, out: &mut HashSet<usize>) {
        let is_tag = match at.checked_sub(1).map(|b| &self.tokens[b]) {
            None => true,
            Some(Token::Sign(c)) => "=\u{21d2}&|?:(,[{};>".contains(*c),
            Some(Token::Word("return" | "case" | "default")) => {
                self.sign(at.wrapping_sub(2)) != Some('.')
            }
            Some(_) => false,
        };
        let mut found = Vec::new();
        while is_tag && at + 1 < self.tokens.len() {
            at += 1;
            match (self.sign(at), self.tokens.get(at + 1)) {
                (Some('>'), _) => return out.extend(found),
                (Some('{'), _) => at = self.pairs[at],
                (Some('='), Some(Token::Text(_) | Token::Sign('{'))) => found.push(at - 1),
                (None | Some('.' | '-' | ':'), _) | (Some('/'), Some(Token::Sign('>'))) => {}
                _ => return,
            }
        }
    }

    /// The fields of the class or the enum at `at`: the first name of a member.
    fn read_fields(&self, mut at: usize, out: &mut HashSet<usize>) {
        if at > 0 && self.sign(at - 1) == Some('.') {
            return;
        }
        let is_head = |&b: &usize| self.sign(b).is_none_or(|c| ".,<>".contains(c));
        let to = self.tokens.len().min(at + 24);
        at += (at..to).take_while(is_head).count();
        if self.sign(at) != Some('{') {
            return;
        }
        let (end, mut begins) = (self.pairs[at], true);
        while at + 1 < end {
            at += 1;
            match self.sign(at) {
                Some(c @ ('(' | '[' | '{')) => {
                    begins = c == '{';
                    at = self.pairs[at];
                }
                Some(c) => begins = ";,".contains(c) || c == '#' && begins,
                // Also behind `static readonly`.
                None if begins && self.sign(at + 1) == Some('=') => out.extend([at]),
                None => {}
            }
        }
    }

    /// Takes what the expression that ends at `end` stands for as written,
    /// unless it is one of the `others`.
    fn write(&self, end: usize, others: &HashSet<usize>) {
        let name = |at: usize| {
            let given = self.word(at).and_then(|name| self.given_at(name, at));
            // Not where the name is given: `const a = b`.
            if let Some(given) = given.filter(|g| g.at != at && !others.contains(&at)) {
                self.note(given.at, Vec::new());
            }
        };
        let before = |at: usize| at.checked_sub(1);
        match self.sign(end) {
            Some(c @ (']' | '}')) => {
                let open = self.pairs[end];
                let of = before(open).filter(|_| c == ']');
                if let Some(root) = of.and_then(|b| self.root(b)) {
                    self.reach(root, end + 1);
                } else if !before(open).is_some_and(|b| self.word(b).is_some()) {
                    for at in open + 1..end {
                        match (self.sign(at - 1), self.sign(at + 1)) {
                            (Some('.'), _) => {}
                            (_, Some('.' | '[')) => self.reach(at, ALL),
                            _ => name(at),
                        }
                    }
                }
            }
            None if before(end).and_then(|b| self.sign(b)) == Some('.') => {
                // A list with another length is another.
                let to = end + 1 - 2 * usize::from(self.word(end) == Some("length"));
                if let Some(root) = self.root(end) {
                    self.reach(root, to);
                }
            }
            _ => name(end),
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
            let name = self.word(at)?;
            if at < 2 || self.sign(at - 1) != Some('.') {
                return (name != "return" && name != "of").then_some(at);
            }
            at -= 2;
        }
    }

    /// Where `rest` is in what the expression at `from` begins with, a name or
    /// a list: `rows.at(1).tags`, up to `end`. `None` where a call gives
    /// something new.
    fn taken(&self, from: usize, end: usize, rest: Path<'t>) -> Option<Path<'t>> {
        let mut at = match self.sign(from) {
            Some('[' | '{') => self.pairs[from] + 1,
            Some(_) => return None,
            None => from + 1,
        };
        let mut path = Path::new();
        // What is deeper is taken for all of this.
        while at < end && path.len() < DEEPEST {
            at = match (self.sign(at), self.sign(at + 1)) {
                (Some('!'), _) | (Some('?'), Some('.')) | (Some('.'), Some('[')) => at + 1,
                (Some('.'), None) if self.sign(at + 2) == Some('(') => {
                    match self.word(at + 1)? {
                        "at" | "find" => path.push(None),
                        "values" => {}
                        "entries" => return Some(path),
                        _ => return None,
                    }
                    self.pairs[at + 2] + 1
                }
                (Some('.'), None) => {
                    path.push(Some(Step::Field(self.word(at + 1)?.into())));
                    at + 2
                }
                (Some('['), _) => {
                    let close = self.pairs[at];
                    let place = self.word(at + 1).filter(|_| close == at + 2);
                    path.push(place.and_then(|n| n.parse().ok()).map(Step::Place));
                    close + 1
                }
                (Some('('), _) => return None,
                _ => break,
            };
        }
        path.extend(rest);
        path.truncate(DEEPEST);
        Some(path)
    }

    /// Notes as written what the expression from `from` to `end` stands for.
    fn reach(&self, from: usize, end: usize) {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut todo = vec![(from, end, Path::new())];
        while let Some((from, end, rest)) = todo.pop() {
            if !self.may_read(1) {
                return;
            }
            let Some(path) = self.taken(from, end, rest) else {
                continue;
            };
            let Some(name) = self.word(from) else {
                self.note(from, path);
                continue;
            };
            let Some(given) = self.given_at(name, from).filter(|g| seen.insert(g.at)) else {
                continue;
            };
            let path = [places(&given.path), path].concat();
            let each = || [vec![None], path.clone()].concat();
            match given.of {
                Origin::Unknown => {}
                Origin::Value(of, end) => todo.push((of, end, path)),
                Origin::Each(of, end) => todo.push((of, end, each())),
                Origin::Calls { function, nth } => {
                    let (calls, methods) = &self.functions[function];
                    let size: usize = calls.iter().map(|&c| self.pairs[c] - c + 1).sum();
                    if !self.may_read(size + methods.len()) {
                        return;
                    }
                    for &call in calls {
                        let part = self.parts(call).get(nth).copied();
                        todo.extend(part.map(|(of, _)| (of, ALL, path.clone())));
                    }
                    // The list itself is the third that a method gives.
                    for &dot in methods.iter().filter(|_| nth != 1) {
                        let path = if nth == 0 { each() } else { path.clone() };
                        todo.extend(self.root(dot - 1).map(|of| (of, dot, path)));
                    }
                }
            }
        }
    }

    fn note(&self, at: usize, path: Path<'t>) {
        let mut changed = self.changed.borrow_mut();
        changed.entry(at).or_default().insert(path);
    }

    /// Whether this much may still be looked at.
    fn may_read(&self, size: usize) -> bool {
        let left = self.left.get().checked_sub(size);
        self.left.set(left.unwrap_or(0));
        left.is_some()
    }

    /// Whether the file writes what is at `path` in the list, the object or
    /// the name at `at`, or what has it.
    fn is_changed(&self, at: usize, path: &[Option<Step<'t>>]) -> bool {
        let changed = self.changed.borrow();
        let all = changed.get(&at);
        // Without anything left, not all of it was read.
        if !self.may_read(all.map_or(0, HashSet::len)) || self.left.get() == 0 {
            return true;
        }
        let same =
            |(a, b): (&Option<Step<'t>>, &Option<Step<'t>>)| a.is_none() || b.is_none() || a == b;
        let has = |w: &Path<'t>| w.len() <= path.len() && w.iter().zip(path).all(same);
        all.is_some_and(|all| all.iter().any(has))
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
            Token::Word(w) if from + 1 == to => self.whole(self.given_at(w, from)?),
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
                        None if self.sign(last) == Some(']') => Origin::Each(self.pairs[last], dot),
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
        let mut uses: HashMap<&'t str, Function> = HashMap::new();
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
                uses.entry(name).or_default().0.push(i + 1);
            } else if before == Some('(') && i > 2 && self.sign(i - 3) == Some('.') {
                uses.entry(name).or_default().1.push(i - 3);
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
            self.functions.push(uses.remove(name).unwrap_or_default());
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
            Origin::Unknown => return None,
            Origin::Value(at, _) if self.is_changed(at, &places(&path)) => return None,
            Origin::Value(..) => return held(),
            Origin::Each(from, to) => {
                let list = self.list(from, to)?;
                if self.is_changed(list, &[vec![None], places(&path)].concat()) {
                    return None;
                }
                self.all(list, path)?
            }
            Origin::Calls { function, nth } => self.of_calls(function, nth, path)?,
        };
        // `{ name = "a" }`: what it is without a value.
        let all = match self.sign(given.at + 1) {
            Some('=') if all.contains("undefined") => {
                let from = given.at + 2;
                let mut all = HashSet::clone(&all);
                all.remove("undefined");
                all.insert(self.text(from, self.end_of_statement(from))?);
                Rc::new(all)
            }
            _ => all,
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
        let (calls, methods) = &self.functions[function];
        if !methods.is_empty() {
            return None;
        }
        let size: usize = calls.iter().map(|&c| self.pairs[c] - c).sum();
        if !self.may_read(size) {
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

fn places<'t>(path: &[Step<'t>]) -> Path<'t> {
    path.iter().cloned().map(Some).collect()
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
