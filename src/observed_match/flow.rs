//! Where the open parts of a JavaScript title have their values from.
//!
//! The rule: a title can be any text only when its own value leads to
//! something that no file of the project shows: what a command prints, what
//! the network answers, or a file that is not there. That the file of the
//! test does such things elsewhere says nothing of the title. A step that
//! cannot be followed is `unknown`, and counts for all that the file does.
//!
//! The name of a data file counts where something on the way reads a file.
//! `path.basename(f, ".json")` reads none.

use super::titles::{Token, is_imported, path_of_data};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

/// What a value is made of, as far as one file tells.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Flow {
    /// What a command or the network answers.
    pub outside: bool,
    /// A step that cannot be followed.
    pub unknown: bool,
    /// The ends of the paths of data that it is read from, if it `reads`.
    pub needed: BTreeSet<String>,
    pub reads: bool,
    /// The modules that it comes from, and what it takes of each: all of it,
    /// when that is empty.
    pub imports: BTreeSet<(String, String)>,
    /// The members that it calls: functions which an object of another file
    /// only holds count when they are called.
    pub called: BTreeSet<String>,
}

type Range = (usize, usize);

/// How a name comes to its value, apart from what is assigned to it.
#[derive(Debug, Clone, Default)]
struct Def<'t> {
    name: &'t str,
    /// Where the name means this.
    scope: Range,
    /// What it is given.
    of: Vec<Range>,
    module: Option<(String, String)>,
    /// The parameters of a function of that name, where that is all it is.
    params: Option<usize>,
    /// The function of this file whose nth parameter it is.
    calls: Option<(usize, usize)>,
    class: bool,
    unknown: bool,
}

/// What a range of tokens says itself.
#[derive(Default)]
struct Direct {
    flow: Flow,
    defs: BTreeSet<usize>,
    /// The members that it calls, and the functions that its objects hold.
    called: BTreeSet<String>,
    held: Vec<(String, Range)>,
    /// What else it is made of.
    then: Vec<Range>,
}

/// A member of a class.
#[derive(Clone, Copy)]
enum Member {
    /// A function that is called by its name.
    Method,
    /// A value, or what runs without a call: a getter, a constructor.
    Value,
}

/// What a name is made of, to the last step: the functions that objects on
/// the way hold are listed.
#[derive(Clone, Default)]
struct Reach {
    flow: Flow,
    held: BTreeSet<(String, Range)>,
}

/// The names of a file and what each is made of.
pub(super) struct Flows<'a, 't> {
    tokens: &'a [Token<'t>],
    /// The bracket that belongs to each, or the end.
    pairs: Vec<usize>,
    defs: Vec<Def<'t>>,
    /// The definitions of each name, by where they begin to count.
    by_name: HashMap<&'t str, Vec<usize>>,
    /// Where each name stands for its value.
    refs: HashMap<&'t str, Vec<usize>>,
    /// Where names are declared, and the parameters of named functions.
    declared: HashSet<usize>,
    named: HashSet<usize>,
    exports: Vec<(String, Range)>,
    /// `export const a = …`
    exported: BTreeSet<String>,
    /// `export * from "./a"`.
    passed_on: Vec<String>,
    /// The bodies of the classes, and the members of each by name.
    classes: Vec<Range>,
    members: HashMap<(usize, &'t str), Vec<(Member, Range)>>,
    /// Where a member begins and has its value.
    members_at: HashMap<usize, (Member, Range)>,
    known: RefCell<HashMap<Range, Rc<Direct>>>,
    reached: RefCell<HashMap<usize, Rc<Reach>>>,
    arguments: RefCell<HashMap<usize, Option<Rc<Vec<Range>>>>>,
    /// How many tokens may still be looked at.
    left: Cell<usize>,
}

/// Words that are no names, and names that every file has.
const PLAIN: &str = "const let var function return async await new of in for if else while do \
    switch case default break continue typeof instanceof void delete yield throw \
    try catch finally class extends static get set as satisfies true false null \
    undefined NaN Infinity Object Array String Number Boolean Math JSON Date Map \
    Set Promise Symbol BigInt RegExp Error parseInt parseFloat Intl URL Buffer \
    require import export from console it test describe suite context specify \
    expect assert __dirname __filename";

/// Modules that give only what the files of the project say, and paths.
const OF_FILES: &str = "fs fs/promises path url util test assert assert/strict vitest @jest/globals \
    bun:test mocha chai ava tape tap";

fn is_plain(word: &str) -> bool {
    static ALL: LazyLock<HashSet<&str>> = LazyLock::new(|| PLAIN.split(' ').collect());
    word.starts_with(|c: char| c.is_ascii_digit()) || ALL.contains(word)
}

fn is_of_files(module: &str) -> bool {
    let module = module.strip_prefix("node:").unwrap_or(module);
    OF_FILES.split(' ').any(|m| m == module)
}

impl<'a, 't> Flows<'a, 't> {
    pub fn new(tokens: &'a [Token<'t>]) -> Self {
        let mut out = Self {
            tokens,
            pairs: super::rows::pairs(tokens),
            defs: Vec::new(),
            by_name: HashMap::new(),
            refs: HashMap::new(),
            declared: HashSet::new(),
            named: HashSet::new(),
            exports: Vec::new(),
            exported: BTreeSet::new(),
            passed_on: Vec::new(),
            classes: Vec::new(),
            members: HashMap::new(),
            members_at: HashMap::new(),
            known: RefCell::default(),
            reached: RefCell::default(),
            arguments: RefCell::default(),
            left: Cell::new(64 * tokens.len() + 10_000),
        };
        out.read();
        out
    }

    fn sign(&self, i: usize) -> Option<char> {
        match self.tokens.get(i) {
            Some(Token::Sign(c)) => Some(*c),
            _ => None,
        }
    }

    fn word(&self, i: usize) -> Option<&'t str> {
        match self.tokens.get(i) {
            Some(Token::Word(w)) => Some(w),
            _ => None,
        }
    }

    fn string(&self, i: usize) -> Option<&str> {
        match self.tokens.get(i) {
            Some(Token::Text(t)) => match &t.parts[..] {
                [whole] => Some(whole),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the word at `i` is a part of what is before it. `...name` is
    /// not.
    fn is_member(&self, i: usize) -> bool {
        i > 0 && self.sign(i - 1) == Some('.') && !(i > 1 && self.sign(i - 2) == Some('.'))
    }

    /// `{ name: …`
    fn is_key(&self, i: usize) -> bool {
        i > 0 && matches!(self.sign(i - 1), Some('{' | ',')) && self.sign(i + 1) == Some(':')
    }

    /// Where the expression at `from` ends: at a sign that ends it, a bracket
    /// around it, or the next statement.
    fn end_of(&self, from: usize) -> usize {
        let mut at = from;
        while at < self.tokens.len() {
            match self.sign(at) {
                Some('(' | '[' | '{') => at = self.pairs[at],
                Some(';' | ',' | ')' | ']' | '}') => return at,
                Some(_) => {}
                // Two words or strings in a row are two statements.
                None if at > from => {
                    let after = match &self.tokens[at - 1] {
                        Token::Text(_) | Token::Sign(')' | ']' | '}') => true,
                        Token::Word(b) => !matches!(
                            *b,
                            "new"
                                | "await"
                                | "typeof"
                                | "as"
                                | "satisfies"
                                | "async"
                                | "function"
                                | "class"
                                | "extends"
                                | "yield"
                                | "void"
                                | "in"
                                | "instanceof"
                        ),
                        Token::Sign(_) => false,
                    };
                    let goes_on = matches!(
                        self.word(at),
                        Some("as" | "satisfies" | "in" | "instanceof" | "extends")
                    );
                    if after && !goes_on {
                        return at;
                    }
                }
                None => {}
            }
            at += 1;
        }
        self.tokens.len()
    }

    fn define(&mut self, name: &'t str, mut def: Def<'t>) -> usize {
        def.name = name;
        let of = self.by_name.entry(name).or_default();
        // Two in one place are one name with two values.
        if let Some(&last) = of.last()
            && self.defs[last].scope == def.scope
        {
            let old = &mut self.defs[last];
            old.unknown |= def.unknown
                || def.module.is_some()
                || def.calls.is_some()
                || old.calls.is_some()
                || old.params.is_some() != def.params.is_some();
            old.of.extend(def.of);
            return last;
        }
        self.defs.push(def);
        of.push(self.defs.len() - 1);
        self.defs.len() - 1
    }

    /// The names that the pattern at `at` binds, each where it stands and with
    /// its key; the values it has for those that are missing; and its end.
    fn pattern(&self, at: usize) -> (Vec<(usize, &'t str)>, Vec<Range>, usize) {
        if !matches!(self.sign(at), Some('{' | '[')) {
            let name = self.word(at).map(|_| (at, ""));
            return (name.into_iter().collect(), Vec::new(), at + 1);
        }
        let end = self.pairs[at].min(self.tokens.len());
        let (names, missing) = self.names_in((at + 1, end));
        (names, missing, end + 1)
    }

    fn names_in(&self, (from, to): Range) -> (Vec<(usize, &'t str)>, Vec<Range>) {
        let (mut names, mut missing) = (Vec::new(), Vec::new());
        let mut i = from;
        while i < to.min(self.tokens.len()) {
            if self.sign(i) == Some('=') {
                let end = self.end_of(i + 1);
                missing.push((i + 1, end));
                i = end;
                continue;
            }
            if let Some(name) = self.word(i).filter(|_| self.sign(i + 1) != Some(':')) {
                let renamed = i > 1 && self.sign(i - 1) == Some(':');
                let key = renamed.then(|| self.word(i - 2)).flatten();
                names.push((i, key.unwrap_or(name)));
            }
            i += 1;
        }
        (names, missing)
    }

    /// Finds what the names of the file mean, in one pass.
    fn read(&mut self) {
        let all = self.tokens.len();
        let mut blocks: Vec<usize> = Vec::new();
        for i in 0..all {
            match self.sign(i) {
                Some('{') => blocks.push(i),
                Some('}') => drop(blocks.pop()),
                Some('\u{21d2}') => self.read_arrow(i),
                _ => {}
            }
            let Some(word) = self.word(i) else { continue };
            let member = self.is_member(i);
            if !member && !self.is_key(i) && !self.declared.contains(&i) {
                self.refs.entry(word).or_default().push(i);
            }
            let block = blocks.last().map_or((0, all), |&b| (b, self.pairs[b]));
            match word {
                _ if member => {}
                "const" | "let" | "var" => self.read_variables(i, block),
                "function" => self.read_function(i, block),
                "class" => {
                    let body = (i + 1..all.min(i + 40)).find(|&b| self.sign(b) == Some('{'));
                    if let (Some(name), Some(body)) = (self.word(i + 1), body) {
                        let new = self.read_class(body);
                        self.declared.insert(i + 1);
                        let of = vec![(i + 2, self.pairs[body])];
                        let def = Def {
                            scope: block,
                            of,
                            params: new,
                            class: true,
                            ..Def::default()
                        };
                        let exported = matches!(
                            self.word(i.wrapping_sub(1)),
                            Some("export" | "default" | "abstract")
                        );
                        let d = self.define(name, def);
                        if let Some(new) = new {
                            self.read_params(new, d, exported);
                        }
                    } else if let Some(body) = body {
                        self.read_class(body);
                    }
                }
                "import" => self.read_import(i),
                "export" => self.read_export(i),
                // `run(title) {` in an object or a class, `catch (e) {`.
                _ if self.sign(i + 1) == Some('(')
                    && !self.named.contains(&(i + 1))
                    && self.word(i.wrapping_sub(1)) != Some("function")
                    && !matches!(
                        word,
                        "if" | "for" | "while" | "switch" | "with" | "function"
                    ) =>
                {
                    let close = self.pairs[i + 1];
                    // `run(title): void {`
                    let far = all.min(close + 12);
                    let body = match self.sign(close + 1) {
                        Some('{') => Some(close + 1),
                        Some(':') => (close + 2..far)
                            .take_while(|&b| !matches!(self.sign(b), Some(';' | ',' | ')')))
                            .find(|&b| self.sign(b) == Some('{')),
                        _ => None,
                    };
                    if let Some(body) = body {
                        let scope = (i + 1, self.pairs[body]);
                        self.define_all((i + 2, close), scope, Vec::new(), true);
                    }
                }
                _ => {}
            }
            // `exports.load = …`, `module.exports = { load }`.
            let of_module = member && i > 1 && self.word(i - 2) == Some("module");
            if word == "exports" && (!member || of_module) {
                self.read_exports(i);
            }
        }
        for of in self.by_name.values_mut() {
            of.sort_by_key(|&d| self.defs[d].scope.0);
        }
    }

    /// Reads the members of the class with this body, and tells where the
    /// parameters of its constructor are.
    fn read_class(&mut self, body: usize) -> Option<usize> {
        let class = self.classes.len();
        let end = self.pairs[body].min(self.tokens.len());
        self.classes.push((body, end));
        let mut new = None;
        let mut at = body + 1;
        let mut getter = false;
        while at < end {
            let next = self.sign(at + 1);
            let Some(name) = self.word(at) else {
                if matches!(self.sign(at), Some('(' | '[' | '{')) {
                    at = self.pairs[at];
                }
                at += 1;
                continue;
            };
            // `a?: Row[] = …`, `a: Row`.
            let typed = matches!(next, Some(':' | '?' | '!'));
            let far = end.min(at + 60);
            let set = match next {
                Some('=') => Some(at + 1),
                _ if typed => (at + 1..far)
                    .take_while(|&e| self.sign(e) != Some(';'))
                    .find(|&e| self.sign(e) == Some('=')),
                _ => None,
            };
            if next == Some('(') {
                let close = self.pairs[at + 1];
                let far = end.min(close + 12);
                let begins = match self.sign(close + 1) {
                    Some('{') => Some(close + 1),
                    Some(':') => (close + 2..far).find(|&b| self.sign(b) == Some('{')),
                    _ => None,
                };
                let Some(begins) = begins else {
                    at = close.max(at) + 1;
                    continue;
                };
                let of = (at + 1, self.pairs[begins].min(end));
                let kind = match getter || name == "constructor" {
                    true => Member::Value,
                    false => Member::Method,
                };
                if name == "constructor" {
                    new = Some(at + 1);
                }
                self.declared.insert(at);
                self.members_at.insert(at, (kind, of));
                let all = self.members.entry((class, name)).or_default();
                all.push((kind, of));
                at = of.1 + 1;
            } else if let Some(set) = set {
                let of = (set + 1, self.end_of(set + 1).min(end));
                let kind = match self.params_at(of.0) {
                    Some(_) => Member::Method,
                    None => Member::Value,
                };
                self.declared.insert(at);
                self.members_at.insert(at, (kind, of));
                let all = self.members.entry((class, name)).or_default();
                all.push((kind, of));
                at = of.1.max(at + 1);
            } else {
                getter = name == "get";
                at += 1;
                continue;
            }
            getter = false;
        }
        new
    }

    /// Gives every name of a list of parameters the same values.
    fn define_all(&mut self, list: Range, scope: Range, mut of: Vec<Range>, unknown: bool) {
        let (names, missing) = self.names_in(list);
        of.extend(missing);
        for (at, _) in names {
            let Some(name) = self.word(at) else { continue };
            self.declared.insert(at);
            let of = of.clone();
            self.define(
                name,
                Def {
                    scope,
                    of,
                    unknown,
                    ..Def::default()
                },
            );
        }
    }

    /// `const a = 1, { b, c: d } = f()`, `for (const c of rows)`.
    fn read_variables(&mut self, i: usize, block: Range) {
        let all = self.tokens.len();
        let in_for = i > 1
            && self.sign(i - 1) == Some('(')
            && matches!(self.word(i - 2), Some("for" | "await"));
        let scope = match in_for {
            true => {
                let close = self.pairs[i - 1];
                let body = match self.sign(close + 1) {
                    Some('{') => self.pairs[close + 1],
                    _ => self.end_of_statement(close + 1),
                };
                (i, body)
            }
            false => block,
        };
        let mut at = i + 1;
        loop {
            let (names, missing, mut end) = self.pattern(at);
            // `rows: Row[] = …`
            if self.sign(end) == Some(':') {
                let far = all.min(end + 60);
                let typed = (end..far).find(|&e| {
                    matches!(self.sign(e), Some('=' | ';')) || self.word(e) == Some("of")
                });
                end = typed.unwrap_or(far);
            }
            let value = match (self.sign(end), self.word(end)) {
                (Some('='), _) => Some((end + 1, self.end_of(end + 1))),
                (_, Some("of" | "in")) if in_for => Some((end + 1, self.pairs[i - 1])),
                _ => None,
            };
            let object = self.sign(at) == Some('{');
            let exported = i > 0 && self.word(i - 1) == Some("export");
            for (place, key) in names {
                let Some(name) = self.word(place) else {
                    continue;
                };
                self.declared.insert(place);
                if exported {
                    self.exported.insert(name.to_string());
                }
                let of = missing.clone();
                let mut def = Def {
                    scope,
                    of,
                    ..Def::default()
                };
                if let Some((from, to)) = value {
                    def.module = self.module_at(from, to).map(|m| {
                        (
                            m,
                            if object {
                                key.to_string()
                            } else {
                                String::new()
                            },
                        )
                    });
                    if def.module.is_none() {
                        def.of.push((from, to));
                        def.params = self.params_at(from).filter(|_| !object);
                    }
                }
                let params = def.params;
                let d = self.define(name, def);
                if let Some(params) = params {
                    self.read_params(params, d, exported);
                }
            }
            match value {
                Some((_, to)) if self.sign(to) == Some(',') && !in_for => at = to + 1,
                None if self.sign(end) == Some(',') && !in_for => at = end + 1,
                _ => return,
            }
        }
    }

    /// The end of a statement that is the body of a loop.
    fn end_of_statement(&self, from: usize) -> usize {
        let mut at = from;
        while at < self.tokens.len() {
            match self.sign(at) {
                Some('(' | '[' | '{') => at = self.pairs[at],
                Some(';' | ')' | ']' | '}') => return at,
                _ => {}
            }
            // `for (…) for (…) test(…)`, `for (…) test(…)` and a next line.
            let head = matches!(self.word(from), Some("for" | "if" | "while"));
            if !head && self.sign(at) == Some(')') && self.word(at + 1).is_some() {
                return at + 1;
            }
            at += 1;
        }
        at
    }

    /// `./a` where the tokens are `require("./a")` or `await import("./a")`.
    fn module_at(&self, from: usize, to: usize) -> Option<String> {
        let from = from + usize::from(self.word(from) == Some("await"));
        let is = matches!(self.word(from), Some("require" | "import"))
            && self.sign(from + 1) == Some('(')
            && self.pairs[from + 1] + 1 == to;
        let module = self.string(from + 2).filter(|_| is)?;
        path_of_data(module).is_none().then(|| module.to_string())
    }

    /// Where the parameters are of the function that begins at `at`: their
    /// bracket, or the one there is.
    fn params_at(&self, at: usize) -> Option<usize> {
        let at = at + usize::from(self.word(at) == Some("async"));
        if self.word(at) == Some("function") {
            let at = at + 1 + usize::from(self.sign(at + 1) == Some('*'));
            let at = at + usize::from(self.word(at).is_some());
            return (self.sign(at) == Some('(')).then_some(at);
        }
        if self.word(at).is_some() {
            return (self.sign(at + 1) == Some('\u{21d2}')).then_some(at);
        }
        let close = (self.sign(at) == Some('(')).then(|| self.pairs[at])?;
        let arrow = self.sign(close + 1) == Some('\u{21d2}');
        // `(a): Row => …`
        let typed = self.sign(close + 1) == Some(':')
            && (close + 2..self.end_of(close + 2)).any(|i| self.sign(i) == Some('\u{21d2}'));
        (arrow || typed).then_some(at)
    }

    /// The body of the function whose parameters are at `params`.
    fn body_of(&self, params: usize) -> usize {
        let head = match self.sign(params) {
            Some('(') => self.pairs[params],
            _ => params,
        };
        let far = self.tokens.len().min(head + 40);
        let body = (head + 1..far).find(|&b| matches!(self.sign(b), Some('{' | '\u{21d2}')));
        match body {
            Some(b) if self.sign(b) == Some('{') => self.pairs[b],
            Some(b) if self.sign(b + 1) == Some('{') => self.pairs[b + 1],
            Some(b) => self.end_of(b + 1),
            None => self.tokens.len(),
        }
    }

    /// The parameters of the function `function`, which this file names.
    /// What others give it is not known when it is `exported`.
    fn read_params(&mut self, params: usize, function: usize, exported: bool) {
        self.named.insert(params);
        let scope = (params, self.body_of(params));
        let parts = match self.sign(params) {
            Some('(') => self.parts(params),
            _ => vec![(params, params + 1)],
        };
        for (nth, (from, to)) in parts.into_iter().enumerate() {
            let spread = self.sign(from) == Some('.');
            let from = from + if spread { 3 } else { 0 };
            let (names, mut missing, end) = self.pattern(from);
            if let Some(set) = (end..to).find(|&e| self.sign(e) == Some('=')) {
                missing.push((set + 1, to));
            }
            for (at, _) in names {
                let Some(name) = self.word(at) else { continue };
                self.declared.insert(at);
                let def = Def {
                    scope,
                    of: missing.clone(),
                    calls: Some((function, nth)),
                    unknown: spread || exported,
                    ..Def::default()
                };
                self.define(name, def);
            }
        }
    }

    fn read_function(&mut self, i: usize, block: Range) {
        let at = i + 1 + usize::from(self.sign(i + 1) == Some('*'));
        if self.sign(at) == Some('(') {
            self.read_given(i, at);
        } else if let Some(name) = self.word(at).filter(|_| self.sign(at + 1) == Some('(')) {
            // One that is a value itself is named by its variable.
            let is_value = i > 0
                && (matches!(self.sign(i - 1), Some('(' | ',' | '=' | ':' | '[' | '?'))
                    || self.word(i - 1) == Some("async")
                        && i > 1
                        && matches!(self.sign(i - 2), Some('(' | ',' | '=' | ':' | '[' | '?')));
            if is_value {
                return self.read_given(i, at + 1);
            }
            let end = self.body_of(at + 1);
            let def = Def {
                scope: block,
                of: vec![(at + 1, end)],
                params: Some(at + 1),
                ..Def::default()
            };
            self.declared.insert(at);
            let before = i.checked_sub(1 + usize::from(i > 0 && self.word(i - 1) == Some("async")));
            let exported = before
                .and_then(|b| self.word(b))
                .is_some_and(|w| matches!(w, "export" | "default"));
            if exported {
                self.exported.insert(name.to_string());
            }
            let d = self.define(name, def);
            self.read_params(at + 1, d, exported);
        }
    }

    fn read_arrow(&mut self, arrow: usize) {
        let mut params = arrow.saturating_sub(1);
        if self.sign(params) == Some(')') {
            params = self.pairs[params];
        } else if self.word(params).is_none() || self.sign(params.wrapping_sub(1)) == Some(':') {
            return;
        }
        let start = params - usize::from(params > 0 && self.word(params - 1) == Some("async"));
        self.read_given(start, params);
    }

    /// The parameters of a function without a name of its own, which begins
    /// at `start`: what they are is up to the call that it is given to.
    fn read_given(&mut self, start: usize, params: usize) {
        let before = start.checked_sub(1);
        // `const check = (title) => …` was read with its variable.
        if self.named.contains(&params) {
            return;
        }
        let end = self.body_of(params);
        let open = before.and_then(|b| self.call_around(b));
        let of = open.map(|open| self.given_with(open, (start, end)));
        let list = match self.sign(params) {
            Some('(') => (params + 1, self.pairs[params]),
            _ => (params, params + 1),
        };
        let unknown = of.is_none();
        self.define_all(list, (params, end), of.unwrap_or_default(), unknown);
    }

    /// The bracket of the call whose arguments go on or begin at `at`.
    fn call_around(&self, at: usize) -> Option<usize> {
        let mut at = at;
        for _ in 0..200 {
            match self.sign(at) {
                Some('(') => {
                    let called = matches!(
                        self.tokens.get(at.wrapping_sub(1)),
                        Some(Token::Word(_) | Token::Text(_) | Token::Sign(')' | ']'))
                    );
                    return called.then_some(at);
                }
                Some(')' | ']' | '}') => at = self.pairs[at],
                Some('{' | '[' | ';' | '\u{21d2}') => return None,
                _ => {}
            }
            at = at.checked_sub(1)?;
        }
        None
    }

    /// What the call that opens at `open` has beside its argument `but`: what
    /// it is called on, and the other arguments.
    fn given_with(&self, open: usize, but: Range) -> Vec<Range> {
        let mut out = vec![(self.start_of(open), open)];
        let others = self.parts(open).into_iter();
        out.extend(others.filter(|&(from, to)| to <= but.0 || from >= but.1));
        out
    }

    /// Where the expression begins whose call opens at `open`: `a.b(c).d`.
    fn start_of(&self, open: usize) -> usize {
        let mut at = open;
        while let Some(before) = at.checked_sub(1) {
            match (&self.tokens[before], self.sign(at)) {
                (Token::Sign(')' | ']'), _) if self.pairs[before] < before => {
                    at = self.pairs[before]
                }
                (Token::Sign('.' | '?'), _) => at = before,
                (Token::Word(_) | Token::Text(_), Some('.' | '(' | '[' | '?')) => at = before,
                _ => break,
            }
        }
        at
    }

    /// The parts between the commas of the brackets at `open`.
    fn parts(&self, open: usize) -> Vec<Range> {
        let end = self.pairs[open].min(self.tokens.len());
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

    /// `import a, { b as c } from "./m"`, `import * as d from "./m"`.
    fn read_import(&mut self, i: usize) {
        let scope = (0, self.tokens.len());
        let end = (i + 1..self.tokens.len().min(i + 400))
            .find(|&e| self.word(e) == Some("from") || matches!(self.sign(e), Some(';' | '(')));
        let Some(end) = end.filter(|&e| self.word(e) == Some("from")) else {
            return;
        };
        let Some(module) = self.string(end + 1).map(str::to_string) else {
            return;
        };
        let mut braces = false;
        for e in i + 1..end {
            match self.sign(e) {
                Some('{') => braces = true,
                Some('}') => braces = false,
                _ => {}
            }
            let Some(name) = self.word(e).filter(|w| *w != "as" && *w != "type") else {
                continue;
            };
            self.declared.insert(e);
            if self.word(e + 1) == Some("as") {
                continue;
            }
            let renamed = self.word(e - 1) == Some("as");
            let key = match (renamed, braces) {
                (true, true) => self.word(e - 2).unwrap_or(""),
                (true, false) => "",
                (false, true) => name,
                (false, false) => "default",
            };
            let mut def = Def {
                scope,
                ..Def::default()
            };
            match path_of_data(&module) {
                Some(_) => def.of.push((end + 1, end + 2)),
                None => def.module = Some((module.clone(), key.to_string())),
            }
            self.define(name, def);
        }
    }

    fn read_export(&mut self, i: usize) {
        if self.word(i + 1) == Some("default") {
            self.exports
                .push(("default".into(), (i + 2, self.end_of(i + 2))));
        } else if self.sign(i + 1) == Some('*') {
            let module = (i + 2..i + 6).find_map(|m| self.string(m));
            self.passed_on.extend(module.map(str::to_string));
        } else if self.sign(i + 1) == Some('{') {
            let close = self.pairs[i + 1];
            // `export { a } from "./m"`.
            let module = (self.word(close + 1) == Some("from")).then(|| self.string(close + 2));
            if let Some(module) = module.flatten() {
                self.passed_on.push(module.to_string());
                return;
            }
            for (from, to) in self.parts(i + 1) {
                if let Some(name) = self.word(to - 1) {
                    self.exports.push((name.to_string(), (from, from + 1)));
                }
            }
        }
    }

    /// What is given to the `exports` at `i`.
    fn read_exports(&mut self, i: usize) {
        if self.sign(i + 1) == Some('.')
            && let Some(name) = self.word(i + 2)
            && self.sign(i + 3) == Some('=')
        {
            let of = (i + 4, self.end_of(i + 4));
            self.exports.push((name.to_string(), of));
        } else if self.sign(i + 1) == Some('=') {
            let of = (i + 2, self.end_of(i + 2));
            self.exports.push(("default".into(), of));
            if self.sign(i + 2) != Some('{') {
                return;
            }
            for (from, to) in self.parts(i + 2) {
                let Some(name) = self.word(from) else {
                    continue;
                };
                let value = if self.sign(from + 1) == Some(':') {
                    from + 2
                } else {
                    from
                };
                self.exports.push((name.to_string(), (value, to)));
            }
        }
    }

    /// The innermost meaning of `name` at the token `at`.
    fn meaning(&self, name: &str, at: usize) -> Option<usize> {
        let all = self.by_name.get(name)?;
        let before = all.partition_point(|&d| self.defs[d].scope.0 <= at);
        let mut near = all[..before].iter().rev().take(64);
        near.find(|&&d| at <= self.defs[d].scope.1).copied()
    }

    /// Takes what is looked at from what may be; false when that is used up.
    fn may_read(&self, size: usize) -> bool {
        let left = self.left.get().checked_sub(size);
        self.left.set(left.unwrap_or(0));
        left.is_some()
    }

    fn scan(&self, range: Range) -> Rc<Direct> {
        if let Some(known) = self.known.borrow().get(&range) {
            return known.clone();
        }
        let mut out = Direct::default();
        let (from, to) = (range.0, range.1.min(self.tokens.len()));
        if !self.may_read(to.saturating_sub(from) + 1) {
            out.flow.unknown = true;
            return Rc::new(out);
        }
        let mut i = from;
        while i < to {
            self.scan_at(&mut i, to, &mut out);
            i += 1;
        }
        let out = Rc::new(out);
        self.known.borrow_mut().insert(range, out.clone());
        out
    }

    fn scan_at(&self, i: &mut usize, to: usize, out: &mut Direct) {
        let at = *i;
        let name = |name: &str, out: &mut Direct| match self.meaning(name, at) {
            Some(d) => {
                match &self.defs[d].module {
                    // `lib.load()` of `import * as lib`.
                    Some((module, key))
                        if matches!(key.as_str(), "" | "default")
                            && self.sign(at + 1) == Some('.') =>
                    {
                        let key = self.word(at + 2).unwrap_or("").to_string();
                        out.flow.imports.insert((module.clone(), key));
                    }
                    _ => drop(out.defs.insert(d)),
                };
            }
            None => out.flow.unknown |= !is_plain(name),
        };
        match &self.tokens[at] {
            Token::Sign('(') => drop(self.is_held(at, to, i, out)),
            Token::Sign(_) => {}
            Token::Text(t) => {
                for of in &t.open {
                    match of {
                        Some(of) if of.root.is_empty() => {}
                        Some(of) => name(of.root, out),
                        None => out.flow.unknown = true,
                    }
                }
                let path = t.parts.last().expect("never empty");
                // One in a list is a title, as far as that tells.
                let given = is_imported(self.tokens, at)
                    || at > 0
                        && (self.sign(at - 1) == Some('=')
                            || matches!(self.sign(at - 1), Some('(' | ','))
                                && self.call_around(at - 1).is_some());
                if let Some(end) = path_of_data(path).filter(|_| given) {
                    if !self.is_of_text(at) {
                        out.flow.needed.insert(end.to_string());
                    }
                    out.flow.reads |= is_imported(self.tokens, at);
                } else if is_imported(self.tokens, at) && t.open.is_empty() {
                    let taken = self.sign(at + 2) == Some('.');
                    let key = taken.then(|| self.word(at + 3)).flatten().unwrap_or("");
                    out.flow.imports.insert((path.clone(), key.to_string()));
                }
            }
            Token::Word(word) => {
                let calls = self.sign(at + 1) == Some('(');
                let member = self.is_member(at);
                out.flow.reads |= calls && is_reading(word);
                if let Some(&(kind, of)) = self.members_at.get(&at).filter(|m| m.1.1 <= to) {
                    if let Member::Method = kind {
                        out.held.push((word.to_string(), of));
                        *i = of.1.max(at + 1) - 1;
                    } else {
                        *i = of.0 - 1;
                    }
                } else if is_source(word, calls, member) {
                    out.flow.outside = true;
                } else if *word == "this" && !member {
                    match self.of_this(at) {
                        Some(of) => out.then.extend(of),
                        None => out.flow.unknown = true,
                    }
                } else if member {
                    if calls {
                        out.called.insert(word.to_string());
                    }
                } else if self.is_key(at) {
                    // `run: () => …`, `run: load`: a function that the object
                    // only holds.
                    let end = self.end_of(at + 2).min(to);
                    let named = end == at + 3
                        && (self.word(at + 2))
                            .and_then(|w| self.meaning(w, at + 2))
                            .is_some_and(|d| self.defs[d].params.is_some());
                    if (named || self.params_at(at + 2).is_some()) && end > at + 2 {
                        out.held.push((word.to_string(), (at + 2, end)));
                        *i = end - 1;
                    }
                } else if calls
                    && at > 0
                    && matches!(self.sign(at - 1), Some('{' | ','))
                    && self.sign(self.pairs[at + 1] + 1) == Some('{')
                {
                    // `{ run() {…} }`
                    let end = self.pairs[self.pairs[at + 1] + 1].min(to);
                    out.held.push((word.to_string(), (at + 1, end)));
                    *i = end;
                } else {
                    // One of a list has no name to be called by.
                    let held = self.meaning(word, at).is_some_and(|d| {
                        self.defs[d].params.is_none() && self.defs[d].module.is_none()
                    });
                    if calls && held {
                        out.called.insert(String::new());
                    }
                    if !self.is_held(at, to, i, out) {
                        name(word, out);
                    }
                }
            }
        }
    }

    /// Whether the text at `at` is given to a call that only works on text.
    /// `.json` alone is the end of a name.
    fn is_of_text(&self, at: usize) -> bool {
        const OF_TEXT: &str = "basename extname replace replaceAll endsWith startsWith includes \
            indexOf lastIndexOf slice split trimEnd trimStart padEnd padStart match localeCompare \
            test it describe suite log";
        let is_end = self
            .string(at)
            .is_some_and(|s| s.starts_with('.') && !s.contains('/') && !s[1..].contains('.'));
        let open = at.checked_sub(1).and_then(|b| self.call_around(b));
        let called = open.and_then(|o| self.word(o.checked_sub(1)?));
        is_end || called.is_some_and(|w| OF_TEXT.split_whitespace().any(|t| t == w))
    }

    /// What `this.name` at `at` is made of, where its class says all of it.
    fn of_this(&self, at: usize) -> Option<Vec<Range>> {
        let name = self
            .word(at + 2)
            .filter(|_| self.sign(at + 1) == Some('.'))?;
        let around = |&(_, c): &(usize, &Range)| c.0 < at && at < c.1;
        let all = self.classes.iter().enumerate().rev();
        let (class, &(from, to)) = all.take(1_000).find(around)?;
        let own = self.members.get(&(class, name)).into_iter().flatten();
        let mut out: Vec<Range> = own.map(|m| m.1).collect();
        let uses = self.refs.get("this").map_or(&[][..], Vec::as_slice);
        let uses = &uses[uses.partition_point(|&i| i < from)..];
        let uses = &uses[..uses.partition_point(|&i| i < to)];
        if !self.may_read(uses.len()) {
            return None;
        }
        let same = uses.iter().filter(|&&i| self.word(i + 2) == Some(name));
        out.extend(same.filter_map(|&i| self.given_at(i)));
        (!out.is_empty()).then_some(out)
    }

    /// What the name at `i` or a part of it is given: `rows = …`,
    /// `rows.a = …`, `rows[0] = …`, `rows += …`, `rows.push(…)`.
    fn given_at(&self, i: usize) -> Option<Range> {
        let mut at = i + 1;
        loop {
            match self.sign(at) {
                Some('.') if self.word(at + 1).is_some() => at += 2,
                Some('[') => at = self.pairs[at] + 1,
                _ => break,
            }
        }
        let sign = usize::from(matches!(self.sign(at), Some('+' | '?' | '|')));
        let sign = sign + usize::from(sign == 1 && matches!(self.sign(at + 1), Some('?' | '|')));
        let set = at + sign;
        if self.sign(set) == Some('=') && self.sign(set + 1) != Some('=') {
            return Some((set + 1, self.end_of(set + 1)));
        }
        let adds = self.sign(at) == Some('(')
            && matches!(
                self.word(at - 1),
                Some("push" | "unshift" | "splice" | "set" | "add" | "append" | "fill")
            )
            && at > i + 1;
        adds.then(|| (at + 1, self.pairs[at]))
    }

    /// Passes over `() => …` in a list: `["a refund", () => refund(1)]`.
    fn is_held(&self, at: usize, to: usize, i: &mut usize, out: &mut Direct) -> bool {
        let listed = at > 0
            && matches!(self.sign(at - 1), Some('[' | ','))
            && self.params_at(at).is_some()
            && self.call_around(at - 1).is_none();
        let end = self.end_of(at).min(to);
        if listed && end > at {
            out.held.push((String::new(), (at, end)));
            *i = end - 1;
        }
        listed && end > at
    }

    /// All that the definition `d` takes its value from.
    fn ranges_of(&self, d: usize) -> Option<Rc<Vec<Range>>> {
        if let Some(known) = self.arguments.borrow().get(&d) {
            return known.clone();
        }
        let out = self.read_ranges(d).map(Rc::new);
        self.arguments.borrow_mut().insert(d, out.clone());
        out
    }

    fn read_ranges(&self, d: usize) -> Option<Vec<Range>> {
        let def = &self.defs[d];
        if def.unknown {
            return None;
        }
        let mut out = def.of.clone();
        if let Some((function, nth)) = def.calls {
            // What the calls of the function give it.
            for i in self.uses_of(function)? {
                if self.sign(i + 1) == Some('(') {
                    let parts = self.parts(i + 1);
                    let spread = |r: &&Range| self.sign(r.0) == Some('.');
                    if parts.iter().take(nth + 1).any(|r| spread(&r)) {
                        out.push((i + 2, self.pairs[i + 1]));
                    } else {
                        out.extend(parts.get(nth));
                    }
                } else {
                    // `S.all` of a class is no call of it.
                    if self.defs[function].class && self.sign(i + 1) == Some('.') {
                        continue;
                    }
                    // Given to something that can call it, or to who knows.
                    let open = i.checked_sub(1).and_then(|b| self.call_around(b))?;
                    let alone = matches!(self.sign(i + 1), Some(',' | ')'))
                        && matches!(self.sign(i - 1), Some(',' | '('));
                    if !alone {
                        return None;
                    }
                    out.extend(self.given_with(open, (i, i + 1)));
                }
            }
            return Some(out);
        }
        if def.module.is_some() {
            return Some(out);
        }
        for i in self.uses_of(d)? {
            if let Some(given) = self.given_at(i) {
                out.push(given);
            } else if matches!(self.sign(i + 1), Some(',' | ')'))
                && i > 0
                && matches!(self.sign(i - 1), Some(',' | '('))
                && let Some(open) = self.call_around(i - 1)
            {
                // `await load(rows)` can fill it.
                let start = self.start_of(open);
                let called = self.word(start).filter(|w| !is_plain(w));
                if called.is_some_and(|w| self.meaning(w, start).is_some_and(|c| c != d)) {
                    out.push((start, open));
                }
            }
        }
        Some(out)
    }

    /// Where the name of `d` stands for it.
    fn uses_of(&self, d: usize) -> Option<Vec<usize>> {
        let (from, to) = self.defs[d].scope;
        let name = self.defs[d].name;
        let all = self.refs.get(name).map_or(&[][..], Vec::as_slice);
        let all = &all[all.partition_point(|&i| i < from)..];
        let all = &all[..all.partition_point(|&i| i <= to)];
        if !self.may_read(all.len()) {
            return None;
        }
        let of = all.iter().copied();
        Some(of.filter(|&i| self.meaning(name, i) == Some(d)).collect())
    }

    /// Adds what a range says itself, and gives the names in it.
    fn add(&self, range: Range, out: &mut Reach, open: &mut Vec<Range>) -> Rc<Direct> {
        let direct = self.scan(range);
        let size = direct.defs.len() + direct.held.len() + direct.then.len() + 1;
        out.flow.unknown |= !self.may_read(size);
        out.flow.add(&direct.flow);
        out.flow.called.extend(direct.called.iter().cloned());
        out.held.extend(direct.held.iter().cloned());
        open.extend(&direct.then);
        direct
    }

    /// What the definition `d` is made of. Many titles ask for the same.
    fn reach(&self, d: usize) -> Rc<Reach> {
        if let Some(known) = self.reached.borrow().get(&d) {
            return known.clone();
        }
        let mut out = Reach::default();
        let (mut open, mut left) = (Vec::new(), vec![d]);
        let (mut seen, mut defs) = (HashSet::new(), HashSet::from([d]));
        while let Some(d) = left.pop() {
            let known = self.reached.borrow().get(&d).cloned();
            if let Some(known) = known {
                out.add(&known);
                let size = known.held.len() + known.flow.called.len() + 1;
                out.flow.unknown |= !self.may_read(size);
                continue;
            }
            out.flow.imports.extend(self.defs[d].module.clone());
            match self.ranges_of(d) {
                Some(of) => open.extend(of.iter()),
                None => out.flow.unknown = true,
            }
            while let Some(range) = open.pop() {
                if seen.insert(range) {
                    let direct = self.add(range, &mut out, &mut open);
                    left.extend(direct.defs.iter().filter(|&&d| defs.insert(d)));
                }
            }
            if self.left.get() == 0 {
                out.flow.unknown = true;
                break;
            }
        }
        let out = Rc::new(out);
        self.reached.borrow_mut().insert(d, out.clone());
        out
    }

    /// What these ranges are made of, to the last step.
    pub fn of(&self, ranges: &[Range]) -> Flow {
        self.with_held(ranges).flow
    }

    fn with_held(&self, ranges: &[Range]) -> Reach {
        let mut out = Reach::default();
        let mut open: Vec<Range> = ranges.to_vec();
        let (mut seen, mut defs) = (HashSet::new(), HashSet::new());
        loop {
            while let Some(range) = open.pop() {
                if !seen.insert(range) {
                    continue;
                }
                let direct = self.add(range, &mut out, &mut open);
                for &d in direct.defs.iter().filter(|&&d| defs.insert(d)) {
                    out.add(&self.reach(d));
                }
            }
            // The functions that objects hold, where they are called.
            let called = &out.flow.called;
            out.held.retain(|(name, range)| {
                let is = called.contains(name);
                open.extend(is.then_some(range));
                !is
            });
            if open.is_empty() {
                break;
            }
        }
        let Flow { imports, reads, .. } = &mut out.flow;
        *reads |= imports
            .iter()
            .any(|(module, key)| is_of_files(module) && is_reading(key));
        imports.retain(|(module, _)| !is_of_files(module));
        if !*reads && imports.is_empty() {
            out.flow.needed.clear();
        }
        out
    }

    /// Where the first argument of the call at `open` is.
    pub fn first_of(&self, open: usize) -> Range {
        (open + 1, self.end_of(open + 1))
    }

    /// The brackets at `open`, or the template that stands there.
    pub fn all_of(&self, open: usize) -> Range {
        let end = match self.sign(open) {
            Some('(') => self.pairs[open],
            _ => open,
        };
        (open, end + 1)
    }

    /// What each name that the file exports is made of.
    pub fn exports(&self) -> Exports {
        let mut names: BTreeMap<String, Vec<Range>> = BTreeMap::new();
        for (name, of) in &self.exports {
            names.entry(name.clone()).or_default().push(*of);
        }
        let mut held: BTreeSet<(String, Range)> = BTreeSet::new();
        let mut of = |ranges: &[Range]| {
            let reach = self.with_held(ranges);
            held.extend(reach.held);
            reach.flow
        };
        let mut names: BTreeMap<String, Flow> = names
            .into_iter()
            .map(|(name, ranges)| (name, of(&ranges)))
            .collect();
        let all = (0, self.tokens.len());
        for name in &self.exported {
            let own = self.by_name.get(name.as_str()).into_iter().flatten();
            let Some(&d) = own.into_iter().find(|&&d| self.defs[d].scope == all) else {
                continue;
            };
            let mut flow = match self.ranges_of(d) {
                Some(ranges) => of(&ranges),
                None => Flow {
                    unknown: true,
                    ..Flow::default()
                },
            };
            flow.imports.extend(self.defs[d].module.clone());
            names.insert(name.clone(), flow);
        }
        let mut functions: BTreeMap<String, Flow> = BTreeMap::new();
        for (name, range) in held.iter().filter(|(name, _)| !name.is_empty()) {
            let flow = self.of(&[*range]);
            functions.entry(name.clone()).or_default().add(&flow);
        }
        Exports {
            names,
            functions,
            passed_on: self.passed_on.clone(),
        }
    }
}

impl Flow {
    fn add(&mut self, other: &Flow) {
        self.outside |= other.outside;
        self.unknown |= other.unknown;
        self.reads |= other.reads;
        self.needed.extend(other.needed.iter().cloned());
        self.imports.extend(other.imports.iter().cloned());
        self.called.extend(other.called.iter().cloned());
    }
}

impl Reach {
    fn add(&mut self, other: &Reach) {
        self.flow.add(&other.flow);
        self.held.extend(other.held.iter().cloned());
    }
}

/// What a file gives to those that import it.
pub(super) struct Exports {
    pub names: BTreeMap<String, Flow>,
    /// The functions that its objects hold, by the name they are called by.
    pub functions: BTreeMap<String, Flow>,
    /// Modules of which it passes names on.
    pub passed_on: Vec<String>,
}

/// Modules that run commands or ask the network.
const OUTSIDE: &str = "child_process http https http2 net tls dgram dns dns/promises execa zx \
    shelljs cross-spawn axios got node-fetch cross-fetch undici ky superagent supertest needle \
    pg mysql mysql2 mysql2/promise sqlite3 better-sqlite3 mongodb mongoose redis ioredis knex \
    @prisma/client";

/// Whether what a module gives is made when it is called, by a command or
/// the network. Another package gives the same each time.
pub(super) fn is_outside(module: &str) -> bool {
    let module = module.strip_prefix("node:").unwrap_or(module);
    OUTSIDE.split_whitespace().any(|m| m == module)
}

/// Whether a call of this name can read a file. `readdir` reads names.
pub(super) fn is_reading(word: &str) -> bool {
    const NAMES: [&str; 7] = [
        "read", "load", "fetch", "open", "require", "import", "axios",
    ];
    let word = word.to_ascii_lowercase();
    !word.starts_with("readdir")
        && !word.starts_with("readlink")
        && (NAMES.iter().any(|n| word.contains(n))
            || matches!(word.as_str(), "got" | "request" | "file"))
}

/// What runs a command or asks the network. `/a/.exec(text)` does not.
pub(super) fn is_source(word: &str, calls: bool, member: bool) -> bool {
    calls
        && (matches!(word, "fetch" | "execSync" | "execFileSync" | "spawnSync")
            || (word == "exec" && !member))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the title of the last `test(` of a source leads to: `out`, `?`,
    /// the paths of data and the modules.
    fn flow(source: &str) -> String {
        let tokens = super::super::titles::tokens(source);
        let flows = Flows::new(&tokens);
        let is = |i: &usize| tokens[*i] == Token::Word("test") && flows.sign(i + 1) == Some('(');
        let at = (0..tokens.len()).rev().find(is).expect("a test");
        let flow = flows.of(&[flows.first_of(at + 1)]);
        let mut out: Vec<String> = Vec::new();
        out.extend(flow.outside.then(|| "out".to_string()));
        out.extend(flow.unknown.then(|| "?".to_string()));
        out.extend(flow.needed);
        out.extend(flow.imports.iter().map(|(m, n)| format!("{m}#{n}")));
        out.join(" ")
    }

    #[test]
    fn a_title_leads_to_what_its_value_is_made_of() {
        const NET: &str = "const { execSync } = require('child_process');\n\
            const get = async (p) => (await fetch(p)).json();\n\
            const cli = (a) => execSync(a).toString();\n";
        let mut wrong: Vec<String> = Vec::new();
        for (source, leads) in [
            // What the file does beside its titles.
            (
                "const T = { a: 1 }; for (const [n, v] of Object.entries(T)) test(n, () => {});",
                "",
            ),
            (
                "[1].map((n) => ({ n, t: 'a' + n })).forEach((c) => { test(c.t, async () => { await get(c.n); }); });",
                "",
            ),
            (
                "function check(title, n) { test(title, () => { cli(n); }); }\ncheck('a', 1);",
                "",
            ),
            (
                "const check = (title) => { test(title, () => {}); };\ncheck('a'); check(cli('b'));",
                "out",
            ),
            (
                "for (const c of [{ name: x(), run: () => get('/a') }]) test(c.name, () => c.run());\nfunction x() { return 'a'; }",
                "",
            ),
            (
                "for (const [n, run] of [[k + 'a', () => get('/a')]]) test(n, () => run());\nconst k = 'b';",
                "",
            ),
            (
                "for (const c of [{ name: () => get('/a') }]) test(c.name(), () => {});",
                "out",
            ),
            (
                "for (const c of require('./cases.json')) test(c.name, () => {});",
                "cases.json",
            ),
            (
                "const c = JSON.parse(fs.readFileSync(path.join(__dirname, 'made.json')));\nconst fs = require('fs'), path = require('path');\ntest(c.name, () => {});",
                "made.json",
            ),
            (
                "import cases from './cases.json';\nfor (const c of cases) test(c.name, () => {});",
                "cases.json",
            ),
            (
                "import { cases as all } from './cases';\nfor (const c of all) test(c.name, () => {});",
                "./cases#cases",
            ),
            (
                "import * as lib from './cases';\nfor (const c of lib.all) test(c.name, () => {});",
                "./cases#all",
            ),
            (
                "const { all: rows } = require('./cases');\nrows.forEach((c) => test(c.name, () => {}));",
                "./cases#all",
            ),
            // The members of a class, where they are used.
            (
                "class S { constructor(n) { this.n = n; } name() { return 'a ' + this.n; } run() { test(this.name(), () => { cli('ls'); }); } }\nnew S(1).run();",
                "",
            ),
            (
                "class S { static all = [['a', 1]]; static made = cli('ls'); }\nfor (const [t] of S.all) test(t, () => {});",
                "out",
            ),
            (
                "class S { static all: Row[] = [{ t: 'a' }]; load() { return get('/a'); } }\nfor (const { t } of S.all) test(t, () => {});",
                "",
            ),
            (
                "class S { load() { return get('/a'); } }\nfor (const t of new S().load()) test(t, () => {});",
                "out",
            ),
            (
                "class S { constructor(t) { this.t = t; } run() { test(this.t, () => {}); } }\nnew S('a').run(); new S(cli('b')).run();",
                "out",
            ),
            (
                "class S { get t() { return cli('b'); } run() { test(this.t, () => {}); } }\nnew S().run();",
                "out",
            ),
            (
                "class S extends B { run() { test(this.t, () => {}); } }\nnew S().run();",
                "?",
            ),
            // The end of a name is no file, and neither is one that nothing
            // reads.
            (
                "for (const f of fs.readdirSync('fx')) test(path.basename(f, '.json'), () => { fs.readFileSync(f); });\nconst fs = require('fs'), path = require('path');",
                "",
            ),
            (
                "const names = fs.readdirSync('fx').filter((f) => f.endsWith('.txt'));\nconst fs = require('fs');\nnames.forEach((f) => test(f.replace('.txt', ''), () => {}));",
                "",
            ),
            ("for (const f of ['fx/one.txt']) test(f, () => {});", ""),
            (
                "import { load } from './load';\nfor (const t of load('./made.json')) test(t, () => {});",
                "made.json ./load#load",
            ),
            (
                "const FILE = './made.json';\nfor (const t of JSON.parse(readFileSync(FILE))) test(t, () => {});\nconst { readFileSync } = require('fs');",
                "made.json",
            ),
            // What is taken from outside, however far.
            (
                "const run = execSync;\ntest(run('ls').toString(), () => {});",
                "child_process#execSync",
            ),
            (
                "for (const n of cli('ls').split(' ')) test(n, () => {});",
                "out",
            ),
            (
                "const out = cli('ls');\nconst rows = out.split(' ').map((n) => ({ n }));\nrows.forEach(({ n }) => test(n, () => {}));",
                "out",
            ),
            (
                "let rows = [];\nbefore(async () => { rows = await get('/a'); });\nfor (const r of rows) test(r, () => {});",
                "out",
            ),
            (
                "const rows = [];\nrows.push(...(await get('/a')));\nfor (const r of rows) test(r, () => {});",
                "out",
            ),
            (
                "const rows = {};\nrows.a = await get('/a');\nfor (const r in rows) test(r, () => {});",
                "out",
            ),
            (
                "const rows = [];\nasync function load(into) { into.push(await get('/a')); }\nawait load(rows);\nfor (const r of rows) test(r, () => {});",
                "out",
            ),
            (
                "get('/a').then((rows) => { for (const r of rows) test(r, () => {}); });",
                "out",
            ),
            (
                "get('/a').then(add);\nfunction add(r) { test(r, () => {}); }",
                "out",
            ),
            (
                "test(`a ${name}`, () => {});\nconst name = cli('a');",
                "out",
            ),
            ("test('a ' + cli('b'), () => {});", "out"),
            ("const { a = cli('b') } = {};\ntest(a, () => {});", "out"),
            // A name that means something else there.
            (
                "const n = cli('a');\nfor (const n of T) test(n, () => {});\nconst T = k.split(' '), k = 'a b';",
                "",
            ),
            (
                "{ const n = cli('a'); }\nfor (const n of T) test(n, () => {});\nconst T = k.split(' '), k = 'a b';",
                "",
            ),
            (
                "const n = 'a';\nclass A { run(n) { test(n, () => {}); } }",
                "?",
            ),
            // Steps that cannot be followed.
            ("exports.check = (n) => { test(n, () => {}); };", "?"),
            ("export function check(n) { test(n, () => {}); }", "?"),
            (
                "function check(n) { test(n, () => {}); }\nmodule.exports = { check };",
                "?",
            ),
            ("test(process.env.NAME, () => {});", "?"),
            ("test(this.name, () => {});", "?"),
            ("test(`${f(1)}`, () => {});", "?"),
            (
                "import { all } from 'cases';\nfor (const c of all) test(c, () => {});",
                "cases#all",
            ),
        ] {
            let found = flow(&format!("{NET}{source}"));
            if sorted(&found) != sorted(leads) {
                wrong.push(format!("{source}\n  is {found:?}, not {leads:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // As long as it gets, it comes to an end.
        let long = "const a = b, b = a; ".repeat(3_000) + "test(a, () => {});";
        flow(&long);
    }

    fn sorted(of: &str) -> Vec<&str> {
        let mut out: Vec<&str> = of.split_whitespace().collect();
        out.sort_unstable();
        out
    }
}
