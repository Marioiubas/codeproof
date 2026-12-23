//! The titles that the tests of JavaScript files can have, those that are put
//! together when the file runs included: a result that names no file can be of
//! any test with its title.

use super::places::{files, read};
use super::{fits_pattern, squeeze};
use crate::language::Language;
use regex::Regex;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn is_script(p: &Path) -> bool {
    matches!(
        Language::from_path(p),
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx)
    )
}

/// Files that a script may read its titles from.
fn is_data(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "json" | "json5" | "jsonl" | "yaml" | "yml" | "csv" | "tsv" | "txt" | "toml" | "md"
    ) && !matches!(name, "package-lock.json" | "codeproof.toml")
}

/// A title as its call gives it: the text between the parts that are only
/// known when the file runs. One part is a title that is written out.
type Title = Vec<String>;

/// Fewest letters and digits that tell a title from others.
const TELLING: usize = 3;

fn letters(title: &[String]) -> usize {
    title
        .iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
}

/// The titles that tests in JavaScript files can have.
#[derive(Default)]
pub(super) struct Titles {
    /// Those written out in files without a test in the list: left out by
    /// the configuration, or without one that is recognised.
    unlisted: BTreeMap<String, BTreeSet<Rc<str>>>,
    /// Those that are computed, of every file. By a word that each must
    /// have, or the empty word when there is none.
    computed: HashMap<String, Vec<(Title, Rc<str>)>>,
    /// What a part that is only known at run time may be, and the file it is
    /// written in; `None` when several have it. Only read when it matters.
    values: BTreeMap<String, Option<Rc<str>>>,
    /// Files that were asked about their suites.
    asked: RefCell<BTreeMap<Rc<str>, Rc<ScriptFile>>>,
}

impl Titles {
    /// Reads the files of `root`, of which `own` have a test in the list.
    pub fn new(root: &Path, own: &BTreeSet<&str>) -> Self {
        let mut out = Self::default();
        let mut scripts: Vec<Rc<str>> = Vec::new();
        let mut open = false;
        for rel in files(root, is_script) {
            let Some(source) = read(root, &rel) else {
                continue;
            };
            let rel: Rc<str> = rel.into();
            let listed = own.contains(&*rel);
            for (title, written) in calls(&source).tests {
                match &title[..] {
                    // A test in the list is known by the title it has there.
                    [_] if listed && written => {}
                    [whole] => {
                        let whole = squeeze(whole);
                        out.unlisted.entry(whole).or_default().insert(rel.clone());
                    }
                    _ => {
                        open |= letters(&title) < TELLING;
                        let word = telling_word(&title);
                        out.computed
                            .entry(word)
                            .or_default()
                            .push((title, rel.clone()));
                    }
                }
            }
            scripts.push(rel);
        }
        for of in out.computed.values_mut() {
            of.sort_unstable();
            of.dedup();
        }
        if open {
            out.read_values(root, &scripts);
        }
        out
    }

    fn read_values(&mut self, root: &Path, scripts: &[Rc<str>]) {
        let mut add = |value: &str, rel: &Rc<str>| {
            let value = squeeze(value);
            if value.is_empty() {
                return;
            }
            self.values
                .entry(value)
                .and_modify(|f| *f = f.take().filter(|f| f == rel))
                .or_insert_with(|| Some(rel.clone()));
        };
        for rel in scripts {
            let Some(source) = read(root, rel) else {
                continue;
            };
            let found = calls(&source);
            for value in found.strings.iter().chain(&found.names) {
                add(value, rel);
            }
        }
        for rel in files(root, is_data) {
            let Some(text) = read(root, &rel) else {
                continue;
            };
            let name = rel.rsplit('/').next().unwrap_or(&rel);
            let rel: Rc<str> = rel.as_str().into();
            // A test for each file of a directory.
            add(name, &rel);
            add(name.split('.').next().unwrap_or(name), &rel);
            for line in text.lines() {
                for cell in line.split(['"', '\'', ',', '\t', ';']) {
                    add(cell.trim_matches([' ', '-', '[', ']', '{', '}']), &rel);
                }
                for cell in line.split('"') {
                    add(cell, &rel);
                }
                if let Some((_, value)) = line.split_once(": ") {
                    add(value.trim_matches([' ', '"', '\'', ',']), &rel);
                }
                add(line, &rel);
            }
        }
    }

    /// Whether `value` can come from somewhere else than `file` alone.
    fn is_value(&self, value: &str, file: &str) -> bool {
        self.values
            .get(value)
            .is_some_and(|f| f.as_deref() != Some(file))
    }

    /// Whether a test that is not in the list, or one of a file other than
    /// `file` that computes its title, can have been reported as `name` in
    /// these suites.
    pub fn may_be_elsewhere(
        &self,
        root: &Path,
        name: &str,
        title: &str,
        suites: &[&str],
        file: &str,
    ) -> bool {
        let has_suites = |f: &Rc<str>| {
            suites.is_empty() || {
                let asked = self
                    .asked
                    .borrow_mut()
                    .entry(f.clone())
                    .or_insert_with(|| ScriptFile::new(Some(root), f).into())
                    .clone();
                suites.iter().all(|s| asked.can_have_suite(s))
            }
        };
        let written = |t: &str| {
            self.unlisted
                .get(t)
                .is_some_and(|files| files.iter().any(|f| &**f != file && has_suites(f)))
        };
        if written(name) || written(title) {
            return true;
        }
        let words = name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .chain([""])
            .collect::<BTreeSet<_>>();
        words
            .into_iter()
            .filter_map(|w| self.computed.get(w))
            .flatten()
            .any(|(t, f)| {
                &**f != file
                    && (self.can_be(t, name, file) || self.can_be(t, title, file))
                    && has_suites(f)
            })
    }

    /// Whether `title` can turn out as `name`. One with hardly a letter of
    /// its own fits anything: what it is made of has to be found somewhere.
    fn can_be(&self, title: &[String], name: &str, file: &str) -> bool {
        if letters(title) >= TELLING {
            return fits_pattern(name, title);
        }
        let [first, .., last] = title else {
            return false;
        };
        let Some(value) = name
            .strip_prefix(first.as_str())
            .and_then(|n| n.strip_suffix(last.as_str()))
        else {
            return false;
        };
        let middle = &title[1..title.len() - 1];
        let mut rest = value;
        for part in middle.iter().filter(|p| !p.trim().is_empty()) {
            let Some((value, after)) = rest.split_once(part.as_str()) else {
                return false;
            };
            if !self.is_value(value.trim(), file) {
                return false;
            }
            rest = after;
        }
        self.is_value(rest.trim(), file)
    }
}

/// The longest word that every form of the title has.
fn telling_word(title: &[String]) -> String {
    let last = title.len() - 1;
    let mut best = "";
    for (i, part) in title.iter().enumerate() {
        let mut at = 0;
        for word in part.split(|c: char| !c.is_alphanumeric()) {
            // One beside an open part may go on in it.
            let open = (at == 0 && i > 0) || (at + word.len() == part.len() && i < last);
            if !open && word.len() > best.len() {
                best = word;
            }
            at += word.len();
            at += part[at..].chars().next().map_or(0, char::len_utf8);
        }
    }
    best.to_string()
}

/// What a JavaScript file with tests says about its suites.
#[derive(Default)]
pub(super) struct ScriptFile {
    text: String,
    /// Names that are given as a title: `describe(NAME, () => …)`.
    names: BTreeSet<String>,
    /// Names that hold one string: `const NAME = "billing"`.
    known: HashMap<String, String>,
    /// Suites whose titles are computed.
    suites: Vec<Title>,
    strings: HashSet<String>,
    asked: RefCell<HashMap<String, bool>>,
}

impl ScriptFile {
    pub fn new(root: Option<&Path>, file: &str) -> Self {
        static NAMED: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\(\s*([A-Za-z_$][\w$]*)\s*,\s*(?:\{[^{}]*\}\s*,\s*)?(?:async\b\s*)?(?:function\b|\([^()]*\)\s*(?::[^=]*)?=>|\w+\s*=>)",
            )
        });
        let text = root.and_then(|r| read(r, file)).unwrap_or_default();
        let found = calls(&text);
        let names = NAMED.captures_iter(&text).map(|c| c[1].to_string());
        let names: BTreeSet<String> = names.collect();
        Self {
            known: names
                .iter()
                .filter_map(|n| match &found.known.get(n)?[..] {
                    [whole] => Some((n.clone(), squeeze(whole))),
                    _ => None,
                })
                .collect(),
            names,
            suites: found.suites.into_iter().filter(|t| t.len() > 1).collect(),
            strings: found.strings.iter().map(|s| squeeze(s)).collect(),
            text: squeeze(&text),
            asked: RefCell::default(),
        }
    }

    /// Whether `name` is a variable that holds the title of a suite.
    pub fn names_a_suite(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// The one string that the variable `name` holds.
    pub fn value_of(&self, name: &str) -> Option<&str> {
        self.known.get(name).map(String::as_str)
    }

    /// Whether `title` is written in the file.
    pub fn has(&self, title: &str) -> bool {
        if self.strings.contains(title) {
            return true;
        }
        *self
            .asked
            .borrow_mut()
            .entry(title.to_string())
            .or_insert_with(|| {
                ['"', '\'', '`']
                    .iter()
                    .any(|q| self.text.contains(&format!("{q}{title}{q}")))
            })
    }

    /// Whether a call has this title written as its first argument.
    pub fn is_called_with(&self, title: &str) -> bool {
        !title.is_empty()
            && ['"', '\'', '`']
                .iter()
                .any(|q| self.text.contains(&format!("({q}{title}{q},")))
    }

    /// Whether each of these titles is written in the file.
    pub fn has_all<'t>(&self, titles: impl Iterator<Item = &'t str>) -> bool {
        titles
            .map(str::trim)
            .filter(|t| t.contains(char::is_alphanumeric))
            .all(|t| self.has(t))
    }

    /// Whether a suite of the file can be called `title`.
    fn can_have_suite(&self, title: &str) -> bool {
        self.has(title)
            || self
                .suites
                .iter()
                .any(|s| letters(s) < TELLING || fits_pattern(title, s))
    }
}

// --------------------------------------------------------- reading calls

/// What a file's text says without running it.
#[derive(Default)]
struct Calls {
    /// The titles of its tests, and whether each is written in its call.
    tests: Vec<(Title, bool)>,
    suites: Vec<Title>,
    strings: Vec<String>,
    /// Names that it declares, and keys of objects: `Object.keys(rows)`.
    names: Vec<String>,
    /// What its variables hold, where that can be told.
    known: HashMap<String, Title>,
}

/// The first value of each variable; `None` when it is given several.
type Values<'a, 't> = HashMap<&'t str, Option<&'a [Token<'t>]>>;

#[derive(Debug, Clone, PartialEq)]
enum Token<'t> {
    Word(&'t str),
    /// A string, or a template with the parts around what it inserts.
    Text(Title),
    Sign(char),
}

/// What the variable `name` holds, as far as the file writes it.
fn constant(values: &Values<'_, '_>, name: &str, depth: usize) -> Option<Title> {
    let title = title_of(values, (*values.get(name)?)?, depth + 1);
    (title.len() == 1 || letters(&title) > 0).then_some(title)
}

/// What an expression comes to: `"a " + b`, `NAME`, `` `a ${b}` ``.
fn title_of(values: &Values<'_, '_>, tokens: &[Token<'_>], depth: usize) -> Title {
    const DEEPEST: usize = 4;
    let unknown = || vec![String::new(), String::new()];
    let mut out = vec![String::new()];
    for part in split_at(tokens, '+') {
        let part = match part {
            // `("a")`, `"a" as const`.
            [Token::Sign('('), inner @ .., Token::Sign(')')] => inner,
            [Token::Text(_), Token::Word("as" | "satisfies"), ..] => &part[..1],
            other => other,
        };
        let value = match part {
            [Token::Text(t)] => t.clone(),
            [Token::Word(w)] if depth < DEEPEST => {
                constant(values, w, depth).unwrap_or_else(unknown)
            }
            _ => unknown(),
        };
        let mut value = value.into_iter();
        if let (Some(last), Some(first)) = (out.last_mut(), value.next()) {
            last.push_str(&first);
        }
        out.extend(value);
    }
    out
}

/// Where the value that starts here ends: at a `;`, a bracket around it or
/// the next statement. `None` when it is too long to be a title.
fn value_end(tokens: &[Token<'_>]) -> Option<usize> {
    const LONGEST: usize = 200;
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().take(LONGEST) {
        match t {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') if depth == 0 => return Some(i),
            Token::Sign(')' | ']' | '}') => depth -= 1,
            Token::Sign(';' | ',') if depth == 0 => return Some(i),
            // Two words or strings in a row are two statements.
            Token::Word(w) if depth == 0 && i > 0 && !matches!(*w, "as" | "satisfies") => {
                let after = match &tokens[i - 1] {
                    Token::Text(_) | Token::Sign(')' | ']' | '}') => true,
                    Token::Word(b) => {
                        !matches!(*b, "new" | "await" | "typeof" | "as" | "satisfies")
                    }
                    Token::Sign(_) => false,
                };
                if after {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    (tokens.len() <= LONGEST).then_some(tokens.len())
}

/// `tokens` in parts at `sign`, where it stands in no brackets.
fn split_at<'a, 't>(tokens: &'a [Token<'t>], sign: char) -> Vec<&'a [Token<'t>]> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0usize, 0);
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Token::Sign(c) if *c == sign && depth == 0 => {
                out.push(&tokens[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[from..]);
    out
}

/// Where the bracket that opens at `open` closes, or the end.
fn close_of(tokens: &[Token<'_>], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        match t {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// Reads the text of a file, leaving comments and regular expressions out.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token<'_>> = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            at += rest.find("*/").map_or(rest.len(), |i| i + 2);
        } else if matches!(c, '"' | '\'' | '`') {
            let (title, len) = string(rest, c);
            out.push(Token::Text(title));
            at += len;
        } else if c == '/' && begins_regex(out.last()) {
            // To the next `/` of the line that is not in brackets.
            let (mut class, mut escaped) = (false, false);
            let end = rest[1..].char_indices().find(|&(_, d)| {
                let ends = d == '\n' || (d == '/' && !class && !escaped);
                class = (class || d == '[' && !escaped) && !(d == ']' && !escaped);
                escaped = d == '\\' && !escaped;
                ends
            });
            out.push(Token::Sign('/'));
            at += end.map_or(rest.len(), |(i, _)| i + 2);
        } else if c.is_alphanumeric() || matches!(c, '_' | '$') {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .unwrap_or(rest.len());
            out.push(Token::Word(&rest[..end]));
            at += end;
        } else {
            // `=>` is one sign, and no assignment.
            let arrow = c == '=' && bytes.get(at + 1) == Some(&b'>');
            out.push(Token::Sign(if arrow { '\u{21d2}' } else { c }));
            at += c.len_utf8() + usize::from(arrow);
        }
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
    out
}

/// Whether a `/` after this begins a regular expression.
fn begins_regex(before: Option<&Token<'_>>) -> bool {
    match before {
        None => true,
        Some(Token::Sign(c)) => !matches!(c, ')' | ']' | '}'),
        Some(Token::Word(w)) => matches!(*w, "return" | "typeof" | "case" | "in" | "of"),
        Some(Token::Text(_)) => false,
    }
}

/// The string that `text` begins with, and its length.
fn string(text: &str, quote: char) -> (Title, usize) {
    let mut out = vec![String::new()];
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        let last = out.last_mut().expect("never empty");
        match c {
            _ if c == quote => return (out, i + 1),
            '\n' if quote != '`' => return (out, i),
            '\\' => match chars.next() {
                Some((_, 'n' | 't' | 'r')) => last.push(' '),
                Some((_, '\n')) | None => {}
                Some((_, d)) => last.push(d),
            },
            '$' if quote == '`' && chars.peek().is_some_and(|(_, d)| *d == '{') => {
                // What is inserted may hold strings and braces of its own.
                let mut depth = 0usize;
                let mut inner: Option<char> = None;
                for (_, d) in chars.by_ref() {
                    match (inner, d) {
                        (Some(q), _) => {
                            if d == q {
                                inner = None;
                            }
                        }
                        (None, '"' | '\'' | '`') => inner = Some(d),
                        (None, '{') => depth += 1,
                        (None, '}') => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                out.push(String::new());
            }
            _ => last.push(c),
        }
    }
    (out, text.len())
}

/// White space as one space, also at the ends.
fn tidy(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for c in part.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// The placeholders of `it.each` titles are open parts too.
fn with_placeholders(title: Title) -> Title {
    match &title[..] {
        [whole] => super::placeholders(whole).unwrap_or(title),
        _ => title,
    }
}

fn calls(text: &str) -> Calls {
    let tokens = tokens(text);
    let mut out = Calls::default();
    let mut values: Values<'_, '_> = HashMap::new();
    // `const itDb = process.env.DB ? it : it.skip`.
    let mut tests: BTreeSet<&str> = ["it", "test", "specify"].into();
    let mut suites: BTreeSet<&str> = ["describe", "suite", "context"].into();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Text(parts) => {
                if let [whole] = &parts[..] {
                    out.strings.push(whole.clone());
                }
            }
            Token::Word(name) => {
                let next = tokens.get(i + 1);
                let declared = i > 0
                    && matches!(
                        tokens[i - 1],
                        Token::Word("const" | "let" | "var" | "function" | "class")
                    );
                let key = matches!(next, Some(Token::Sign(':' | '(')))
                    && i > 0
                    && matches!(tokens[i - 1], Token::Sign('{' | ','));
                if declared || key {
                    out.names.push(name.to_string());
                }
                let set = matches!(next, Some(Token::Sign('=')))
                    && !matches!(tokens.get(i + 2), Some(Token::Sign('=')))
                    && !matches!(i.checked_sub(1).map(|b| &tokens[b]), Some(Token::Sign('.')));
                if set {
                    let value = &tokens[i + 2..];
                    let value = value_end(value).map(|end| &value[..end]);
                    values
                        .entry(name)
                        .and_modify(|v| *v = None)
                        .or_insert(value);
                    let runs = |v: &&[Token<'_>]| v.contains(&Token::Sign('\u{21d2}'));
                    if declared && let Some(value) = value.filter(|v| !runs(v)) {
                        let mut of = value.iter().filter_map(|t| match t {
                            Token::Word(w) => Some(*w),
                            _ => None,
                        });
                        let is = |set: &BTreeSet<&str>, w: &str| set.contains(w);
                        if of.clone().any(|w| is(&tests, w)) {
                            tests.insert(name);
                        } else if of.any(|w| is(&suites, w)) {
                            suites.insert(name);
                        }
                    }
                }
            }
            Token::Sign(_) => {}
        }
    }
    out.known = values
        .keys()
        .filter_map(|n| Some((n.to_string(), constant(&values, n, 0)?)))
        .collect();
    let mut i = 0;
    while i < tokens.len() {
        let Token::Word(name) = &tokens[i] else {
            i += 1;
            continue;
        };
        let start = i;
        i += 1;
        let test = tests.contains(name);
        if !test && !suites.contains(name) {
            continue;
        }
        // `it.only`, `it.each(rows)`, `` it.each`…` ``, then the call.
        let mut at = start + 1;
        let mut each = false;
        while let (Some(Token::Sign('.')), Some(Token::Word(w))) =
            (tokens.get(at), tokens.get(at + 1))
        {
            at += 2;
            if matches!(*w, "each" | "for" | "skipIf" | "runIf") {
                each |= matches!(*w, "each" | "for");
                match tokens.get(at) {
                    Some(Token::Sign('(')) => at = close_of(&tokens, at) + 1,
                    Some(Token::Text(_)) => at += 1,
                    _ => {}
                }
            }
        }
        if !matches!(tokens.get(at), Some(Token::Sign('('))) {
            continue;
        }
        // `function it(title, run) {` declares one.
        if start > 0 && matches!(tokens[start - 1], Token::Word("function")) {
            continue;
        }
        let end = close_of(&tokens, at);
        let args = &tokens[at + 1..end.max(at + 1)];
        let first = split_at(&args[..args.len().min(400)], ',')
            .into_iter()
            .next();
        let written = matches!(first, Some([Token::Text(t)]) if t.len() == 1);
        let title = match first {
            None | Some([]) => continue,
            // The test's own function names it.
            Some(
                [
                    Token::Word("async"),
                    Token::Word("function"),
                    Token::Word(f),
                    ..,
                ],
            )
            | Some([Token::Word("function"), Token::Word(f), ..]) => {
                vec![f.to_string()]
            }
            Some(first) if first.contains(&Token::Sign('\u{21d2}')) => continue,
            Some([Token::Word("function"), ..]) => continue,
            // `test({ name: "a", fn() {…} })`.
            Some([Token::Sign('{'), inner @ .., Token::Sign('}')]) => {
                let named = split_at(inner, ',').into_iter().find_map(|p| match p {
                    [Token::Word("name" | "title"), Token::Sign(':'), value @ ..] => Some(value),
                    _ => None,
                });
                match named {
                    Some(value) => title_of(&values, value, 0),
                    None => continue,
                }
            }
            Some(first) => title_of(&values, first, 0),
        };
        let title = if each {
            with_placeholders(title)
        } else {
            title
        };
        let title: Title = title.iter().map(|p| tidy(p)).collect();
        if test {
            out.tests.push((title, written));
        } else {
            out.suites.push(title);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_read_as_far_as_the_source_writes_them() {
        let open = |parts: &[&str]| parts.iter().map(|p| p.to_string()).collect::<Title>();
        for (source, title, written) in [
            ("test('a b', () => {})", open(&["a b"]), true),
            (
                "test(`a ${f(`x}`)} b`, () => {})",
                open(&["a ", " b"]),
                false,
            ),
            ("test('a ' + op + ' b', f)", open(&["a ", " b"]), false),
            ("const N = 'a' + ' b'\ntest(N, f)", open(&["a b"]), false),
            ("let N = 'a'; N = 'b'; test(N, f)", open(&["", ""]), false),
            ("test(c.title, f)", open(&["", ""]), false),
            ("test(function addsTwo() {})", open(&["addsTwo"]), false),
            ("test({ name: 'a', fn() {} })", open(&["a"]), false),
            (
                "it.each([[1, 2]])('adds %i', f)",
                open(&["adds ", ""]),
                true,
            ),
            ("it.each`a\n${1}`('adds $a', f)", open(&["adds ", ""]), true),
            ("const t = x ? it : it.skip; t('a', f)", open(&["a"]), true),
            ("const r = /['\"]/; test('a', f)", open(&["a"]), true),
            ("it.skipIf(a(1))('b', f)", open(&["b"]), true),
        ] {
            assert_eq!(calls(source).tests, [(title, written)], "{source}");
        }
        for source in [
            "// test('a')",
            "'test(1)'",
            "obj.latest('a')",
            "test(() => {})",
        ] {
            assert_eq!(calls(source).tests, [], "{source}");
        }
    }
}
