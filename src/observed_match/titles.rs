//! The titles that the tests of JavaScript files can have, those that are put
//! together when the file runs included: a result that names no file can be of
//! any test with its title.

use super::places::{beside, files, read};
use super::rows::{Access, Fill, Rows, Step, access};
use super::{fits_pattern, squeeze};
use crate::language::Language;
use regex::Regex;
use std::cell::{Cell, RefCell};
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

/// A text as the source puts it together, and what it takes for each open
/// part, where that is a name or a part of what a name holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Text<'t> {
    pub parts: Title,
    pub open: Vec<Option<Access<'t>>>,
}

impl<'t> Text<'t> {
    /// One that is open and nothing else.
    fn unknown() -> Self {
        Self::of(None)
    }

    fn of(access: Option<Access<'t>>) -> Self {
        Self {
            parts: vec![String::new(), String::new()],
            open: vec![access],
        }
    }

    fn whole(text: &str) -> Self {
        Self {
            parts: vec![text.to_string()],
            open: Vec::new(),
        }
    }
}

/// The most that a title which is put together may take, in bytes and in
/// parts. Past it nobody can say what it is: `a + a + a` of an `a` that is
/// made in the same way doubles with every line.
const LONGEST: usize = 1024;
const MOST_PARTS: usize = 64;

/// Fewest letters and digits that tell a title from others.
const TELLING: usize = 3;

fn letters(title: &[String]) -> usize {
    title
        .iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
}

/// Titles by a word that each must have, or the empty word.
type ByWord<T> = HashMap<String, Vec<T>>;

/// Those of `all` that share a word with `name`.
fn near<'a, T>(all: &'a ByWord<T>, name: &str) -> impl Iterator<Item = &'a T> {
    let words: BTreeSet<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .chain([""])
        .collect();
    let of: Vec<&Vec<T>> = words.into_iter().filter_map(|w| all.get(w)).collect();
    of.into_iter().flatten()
}

/// A title that is computed, what its open parts can be, and its file.
struct Computed {
    title: Title,
    open: Rc<[Fill]>,
    file: Rc<str>,
    /// Made by a call like `t.test(…)`: mostly a subtest.
    member: bool,
}

/// The computed titles that have the same text around their open parts. A
/// thousand loops of one line each make a thousand of them, and as many
/// results: each result is only held against those that can have its value.
struct Alike {
    title: Title,
    all: Vec<Computed>,
    /// Where there is one open part: those with a short list, by its values.
    by_value: HashMap<String, Vec<usize>>,
    /// The others.
    any_value: Vec<usize>,
}

impl Alike {
    /// The longest list that is held by its values.
    const SHORT: usize = 64;

    fn new(all: Vec<Computed>) -> Self {
        let title = all.first().map(|c| c.title.clone()).unwrap_or_default();
        let mut by_value: HashMap<String, Vec<usize>> = HashMap::new();
        let mut any_value = Vec::new();
        for (i, c) in all.iter().enumerate() {
            match &c.open[..] {
                [Some(list)] if title.len() == 2 && list.len() <= Self::SHORT => {
                    for value in &**list {
                        by_value.entry(value.clone()).or_default().push(i);
                    }
                }
                _ => any_value.push(i),
            }
        }
        Self {
            title,
            all,
            by_value,
            any_value,
        }
    }

    /// Those that one of `names` can be of, in their order. It leaves out
    /// only what [`is_filled`] refuses for each of them.
    fn like<'a>(&'a self, names: &[&str]) -> impl Iterator<Item = &'a Computed> + use<'a> {
        let mut at: BTreeSet<usize> = BTreeSet::new();
        for name in names.iter().filter(|n| fits_pattern(n, &self.title)) {
            at.extend(&self.any_value);
            let ([first, last], false) = (&self.title[..], self.by_value.is_empty()) else {
                continue;
            };
            let inside = name.match_indices(' ').map(|(i, _)| i + 1);
            for i in std::iter::once(0).chain(inside) {
                let value = name[i..]
                    .strip_prefix(first.as_str())
                    .and_then(|v| v.strip_suffix(last.as_str()));
                at.extend(
                    value
                        .and_then(|v| self.by_value.get(v.trim()))
                        .into_iter()
                        .flatten(),
                );
            }
        }
        at.into_iter().map(|i| &self.all[i])
    }
}

/// Words that any title can have: `should return ${x}` tells no more than
/// `return ${x}`.
fn is_common(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "should"
            | "shall"
            | "must"
            | "can"
            | "cannot"
            | "could"
            | "may"
            | "will"
            | "would"
            | "does"
            | "not"
            | "when"
            | "while"
            | "with"
            | "without"
            | "the"
            | "and"
            | "for"
            | "from"
            | "that"
            | "this"
            | "then"
            | "than"
            | "into"
            | "are"
            | "has"
            | "have"
            | "was"
            | "were"
            | "its"
            | "also"
            | "each"
            | "every"
            | "all"
            | "any"
            | "case"
            | "test"
    )
}

/// Whether the words that a title has of its own tell which results are of
/// it, without what stands in its open parts: at least two that are not
/// [common](is_common), and half of the letters of the result. `returns
/// ${code}` fits `returns nothing at all`, which is an ordinary title of
/// another test.
fn is_specific(title: &[String], name: &str) -> bool {
    let words = title
        .iter()
        .flat_map(|p| p.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| w.chars().count() >= TELLING && !is_common(w))
        .count();
    words >= 2 && 2 * letters(title) >= name.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Whether `name` is `title` with one of its values in each open part;
/// `other` says it for a part whose values are not known.
fn is_filled(
    name: &str,
    title: &[String],
    open: &[Fill],
    other: &mut dyn FnMut(&str) -> bool,
) -> bool {
    let Some((first, rest)) = title.split_first() else {
        return false;
    };
    if name.len() > LONGEST || !fits_pattern(name, title) {
        return false;
    }
    // Where the part before ends; a suite's title may come first.
    let inside = name.match_indices(' ').map(|(i, _)| i + 1);
    let mut at: BTreeSet<usize> = std::iter::once(0)
        .chain(inside)
        .filter(|&i| name[i..].starts_with(first.as_str()))
        .map(|i| i + first.len())
        .collect();
    for (n, part) in rest.iter().enumerate() {
        let fill = open.get(n).and_then(Option::as_ref);
        let last = n + 1 == rest.len();
        let mut next = BTreeSet::new();
        for from in at {
            let tail = &name[from..];
            let ends = tail.match_indices(part.as_str()).map(|(i, _)| i);
            for end in ends.filter(|end| !last || end + part.len() == tail.len()) {
                let value = tail[..end].trim();
                let is = match fill {
                    Some(all) => all.contains(value),
                    None => other(value),
                };
                if is {
                    next.insert(from + end + part.len());
                }
            }
        }
        at = next;
    }
    at.contains(&name.len())
}

/// A test of another file that can have a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Elsewhere {
    pub file: Rc<str>,
    /// The data file that the title can be from.
    pub data: Option<Rc<str>>,
}

/// The titles that tests in JavaScript files can have.
#[derive(Default)]
pub(super) struct Titles {
    /// Those written out in files without a test in the list: left out by
    /// the configuration, or without one that is recognised.
    unlisted: BTreeMap<String, BTreeSet<Rc<str>>>,
    /// Those that are computed, of every file.
    computed: ByWord<Alike>,
    /// The titles of suites, those that are computed apart.
    suites: HashSet<String>,
    computed_suites: ByWord<Title>,
    /// What a part that is only known at run time may be, and the file it is
    /// written in; `None` when several have it. Only read when it matters.
    values: BTreeMap<String, Option<Rc<str>>>,
    /// The data files among those.
    data: BTreeSet<Rc<str>>,
    /// The texts that a file puts together, for those that a file with an
    /// open title has or imports.
    made: HashMap<Rc<str>, ByWord<Title>>,
    imports: HashMap<Rc<str>, Vec<Rc<str>>>,
    /// Every script of the project.
    scripts: HashSet<Rc<str>>,
    /// Files that were asked about their suites.
    asked: RefCell<BTreeMap<Rc<str>, Rc<ScriptFile>>>,
}

impl Titles {
    /// Reads the files of `root`, of which `own` have a test in the list.
    pub fn new(root: &Path, own: &BTreeSet<&str>, lists: &Lists<'_>) -> Self {
        let mut out = Self::default();
        let mut scripts: Vec<Rc<str>> = Vec::new();
        // Those with tests, and those with a title that is open.
        let mut tested: Vec<Rc<str>> = Vec::new();
        let mut open: BTreeSet<Rc<str>> = BTreeSet::new();
        let mut computed: ByWord<Computed> = HashMap::new();
        for rel in files(root, is_script) {
            let Some(source) = read(root, &rel) else {
                continue;
            };
            let source = lists.with_imported(&rel, source);
            let rel: Rc<str> = rel.into();
            let listed = own.contains(&*rel);
            let found = calls(&source, false);
            if !found.tests.is_empty() {
                tested.push(rel.clone());
            }
            let calls = found.open.into_iter().zip(found.members);
            for ((title, written), (fills, member)) in found.tests.into_iter().zip(calls) {
                match &title[..] {
                    // A test in the list is known by the title it has there.
                    [_] if listed && written => {}
                    [whole] => {
                        let whole = squeeze(whole);
                        out.unlisted.entry(whole).or_default().insert(rel.clone());
                    }
                    _ => {
                        if fills.iter().any(Option::is_none) {
                            open.insert(rel.clone());
                        }
                        let word = telling_word(&title);
                        let of = computed.entry(word).or_default();
                        of.push(Computed {
                            title,
                            open: fills,
                            file: rel.clone(),
                            member,
                        });
                    }
                }
            }
            for title in found.suites {
                match &title[..] {
                    [whole] => drop(out.suites.insert(squeeze(whole))),
                    _ => {
                        let word = telling_word(&title);
                        out.computed_suites.entry(word).or_default().push(title);
                    }
                }
            }
            scripts.push(rel);
        }
        // The same loop over the same list has the same values.
        fn key(c: &Computed) -> (&Title, &Rc<str>, bool, Vec<usize>) {
            let place = |f: &Fill| f.as_ref().map_or(0, |f| Rc::as_ptr(f) as usize);
            let open = c.open.iter().map(place).collect();
            (&c.title, &c.file, c.member, open)
        }
        for (word, mut of) in computed {
            of.sort_unstable_by(|a, b| key(a).cmp(&key(b)));
            of.dedup_by(|a, b| key(a) == key(b));
            let mut alike: Vec<Vec<Computed>> = Vec::new();
            for c in of {
                match alike.last_mut() {
                    Some(last) if last[0].title == c.title => last.push(c),
                    _ => alike.push(vec![c]),
                }
            }
            let alike = alike.into_iter().map(Alike::new).collect();
            out.computed.insert(word, alike);
        }
        for of in out.computed_suites.values_mut() {
            of.sort_unstable();
            of.dedup();
        }
        if !open.is_empty() {
            out.read_values(root, &scripts, tested, &open);
        }
        out.scripts = scripts.into_iter().collect();
        out
    }

    fn read_values(
        &mut self,
        root: &Path,
        scripts: &[Rc<str>],
        tested: Vec<Rc<str>>,
        open: &BTreeSet<Rc<str>>,
    ) {
        let mut values: BTreeMap<String, Option<Rc<str>>> = BTreeMap::new();
        let mut add = |value: &str, rel: &Rc<str>| {
            let value = squeeze(value);
            if value.is_empty() {
                return;
            }
            values
                .entry(value)
                .and_modify(|f| *f = f.take().filter(|f| f == rel))
                .or_insert_with(|| Some(rel.clone()));
        };
        // Files by the name that an import has for them.
        let mut by_stem: HashMap<&str, Vec<&Rc<str>>> = HashMap::new();
        for rel in scripts {
            by_stem.entry(stem(rel)).or_default().push(rel);
        }
        let mut made: HashMap<Rc<str>, Vec<Title>> = HashMap::new();
        let mut reads: HashMap<Rc<str>, (Vec<String>, Vec<String>)> = HashMap::new();
        for rel in scripts {
            let Some(source) = read(root, rel) else {
                continue;
            };
            let found = calls(&source, true);
            for value in found.strings.iter().chain(&found.names) {
                add(value, rel);
            }
            let imports: BTreeSet<&Rc<str>> = found
                .imports
                .iter()
                .filter_map(|i| by_stem.get(stem(i)))
                .flatten()
                .copied()
                .filter(|i| *i != rel)
                .take(64)
                .collect();
            let imports = imports.into_iter().cloned().collect();
            self.imports.insert(rel.clone(), imports);
            made.insert(rel.clone(), found.made);
            reads.insert(rel.clone(), (found.data, found.folders));
        }
        for from in self.with_imports(open.iter().cloned()) {
            let mut of: ByWord<Title> = HashMap::new();
            for title in made.remove(&from).into_iter().flatten() {
                of.entry(telling_word(&title)).or_default().push(title);
            }
            self.made.insert(from, of);
        }
        // Only what a test reads can name one.
        let mut paths: BTreeSet<String> = BTreeSet::new();
        let mut folders: BTreeSet<String> = BTreeSet::new();
        for from in self.with_imports(tested.into_iter()) {
            let (p, f) = reads.remove(&from).unwrap_or_default();
            paths.extend(p);
            folders.extend(f);
        }
        // A path fits by its end: from the root, or the script.
        let ends = |rel: &str, of: &BTreeSet<String>| {
            let starts = rel.match_indices('/').map(|(i, _)| i + 1);
            std::iter::once(0)
                .chain(starts)
                .any(|i| of.contains(&rel[i..]))
        };
        let read_by_a_test = |rel: &str| {
            let above = rel.match_indices('/').map(|(i, _)| &rel[..i]);
            (!paths.is_empty() && ends(rel, &paths))
                || (!folders.is_empty() && above.into_iter().any(|d| ends(d, &folders)))
        };
        for rel in files(root, is_data) {
            if !read_by_a_test(&rel) {
                continue;
            }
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
            self.data.insert(rel);
        }
        self.values = values;
    }

    /// These files and those that they import, a few steps far.
    fn with_imports(&self, from: impl Iterator<Item = Rc<str>>) -> BTreeSet<Rc<str>> {
        let mut out: BTreeSet<Rc<str>> = from.collect();
        let mut last: Vec<Rc<str>> = out.iter().cloned().collect();
        for _ in 0..3 {
            let next = last.iter().filter_map(|f| self.imports.get(f)).flatten();
            let next: Vec<Rc<str>> = next.filter(|f| !out.contains(*f)).cloned().collect();
            out.extend(next.iter().cloned());
            last = next;
        }
        out
    }

    /// Whether `value` can come from somewhere else than `file` alone, and
    /// from which data file.
    fn is_value(&self, value: &str, file: &str) -> Option<Option<Rc<str>>> {
        let from = self.values.get(value)?;
        if from.as_deref() == Some(file) {
            return None;
        }
        Some(from.clone().filter(|f| self.data.contains(f)))
    }

    /// Whether some suite of the project can be called `title`.
    pub fn describes(&self, title: &str) -> bool {
        self.suites.contains(title)
            || near(&self.computed_suites, title)
                .any(|s| letters(s) < TELLING || fits_pattern(title, s))
    }

    /// The script of the project that a path in a result names.
    pub fn script(&self, path: &str) -> Option<&str> {
        let starts = path.match_indices('/').map(|(i, _)| i + 1);
        std::iter::once(0)
            .chain(starts)
            .find_map(|i| self.scripts.get(&path[i..]))
            .map(|f| &**f)
    }

    /// Whether a test of `file` that is not in the list, or one with a
    /// computed title, can be called `name`.
    pub fn is_open(&self, name: &str, file: &str) -> bool {
        let of = |f: &Rc<str>| **f == *file;
        self.unlisted
            .get(name)
            .is_some_and(|files| files.iter().any(of))
            || near(&self.computed, name)
                .flat_map(|a| a.like(&[name]))
                .filter(|c| !c.member && of(&c.file))
                .any(|c| is_filled(name, &c.title, &c.open, &mut |_| true))
    }

    /// A test that is not in the list, or one of a file other than `file`
    /// that computes its title, which can have been reported as `name` in
    /// these suites.
    pub fn elsewhere(
        &self,
        root: &Path,
        name: &str,
        title: &str,
        suites: &[&str],
        file: &str,
    ) -> Option<Elsewhere> {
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
            let files = self.unlisted.get(t)?;
            let file = files.iter().find(|f| &***f != file && has_suites(f))?;
            Some(Elsewhere {
                file: file.clone(),
                data: None,
            })
        };
        if let Some(found) = written(name).or_else(|| written(title)) {
            return Some(found);
        }
        near(&self.computed, name)
            .flat_map(|a| a.like(&[name, title]))
            .filter(|c| &*c.file != file)
            .find_map(|c| {
                let data = self
                    .can_be(c, name, file)
                    .or_else(|| self.can_be(c, title, file))?;
                has_suites(&c.file).then(|| Elsewhere {
                    file: c.file.clone(),
                    data,
                })
            })
    }

    /// Whether the title `of` a test can turn out as `name`, and with what
    /// data file. Only the values that the source gives to an open part can
    /// stand there. Where it does not say them, the title has to be specific,
    /// or what it is made of to be found somewhere.
    fn can_be(&self, of: &Computed, name: &str, file: &str) -> Option<Option<Rc<str>>> {
        let (title, from) = (&of.title[..], &of.file);
        if !is_filled(name, title, &of.open, &mut |_| true) {
            return None;
        }
        if is_specific(title, name) || of.open.iter().all(Option::is_some) {
            return Some(None);
        }
        let [first, .., last] = title else {
            return None;
        };
        self.of_values(title, name, file).or_else(|| {
            // `test(titleOf(row))`: a text that the file, or one that it
            // imports, puts together.
            let value = name
                .strip_prefix(first.as_str())?
                .strip_suffix(last.as_str())?;
            let imported = self.imports.get(from).into_iter().flatten();
            let texts = std::iter::once(from)
                .chain(imported)
                .filter(|f| &***f != file)
                .filter_map(|f| self.made.get(f));
            texts.flat_map(|of| near(of, value)).find_map(|made| {
                if is_specific(made, value) && fits_pattern(value, made) {
                    Some(None)
                } else {
                    self.of_values(made, value, file)
                }
            })
        })
    }

    /// Whether what stands between the parts of `title` in `name` is written
    /// somewhere, piece by piece.
    fn of_values(&self, title: &[String], name: &str, file: &str) -> Option<Option<Rc<str>>> {
        let [first, middle @ .., last] = title else {
            return None;
        };
        let mut rest = name
            .strip_prefix(first.as_str())?
            .strip_suffix(last.as_str())?;
        let mut data = None;
        for part in middle.iter().filter(|p| !p.trim().is_empty()) {
            let (value, after) = rest.split_once(part.as_str())?;
            data = data.or(self.is_value(value.trim(), file)?);
            rest = after;
        }
        Some(data.or(self.is_value(rest.trim(), file)?))
    }
}

/// The name that an import has for a script: `cases` for `./cases.js` and
/// `cases/index.ts`.
fn stem(path: &str) -> &str {
    let mut parts = path.rsplit('/').filter(|p| !p.is_empty() && *p != ".");
    let name = parts.next().unwrap_or_default();
    let name = match name.rsplit_once('.') {
        Some((stem, _)) if super::is_js_file(name) => stem,
        _ => name,
    };
    if name == "index" {
        return parts.next().unwrap_or(name);
    }
    name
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
        let found = calls(&text, false);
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

// ------------------------------------------------------- imported lists

/// The lists that scripts export: `export const cases = [400, 404];`.
pub(super) struct Lists<'r> {
    root: &'r Path,
    /// By the file; `None` when there is none at this path.
    known: RefCell<HashMap<String, Option<Exported>>>,
}

/// The lists of a file as source, each on one line, by their names.
type Exported = Rc<HashMap<String, Rc<str>>>;

/// The longest list that is taken from another file, in bytes, and how much
/// all of them may add to one.
const LONGEST_LIST: usize = 16 << 10;
const MOST_LISTS: usize = 64 << 10;

impl<'r> Lists<'r> {
    pub fn new(root: &'r Path) -> Self {
        Self {
            root,
            known: RefCell::default(),
        }
    }

    /// The source of `file` with the lists that it imports by their name
    /// written behind it, as if they were its own.
    fn with_imported(&self, file: &str, mut source: String) -> String {
        static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r#"\bimport\s+(?:\w+\s*,\s*)?\{([^{}]*)\}\s*from\s*["'](\.[^"'\n]*)["']|\b(?:const|let|var)\s*\{([^{}]*)\}\s*=\s*require\(\s*["'](\.[^"'\n]*)["']\s*\)"#,
            )
        });
        let mut more = String::new();
        for c in IMPORT.captures_iter(&source) {
            let (names, path) = match (c.get(1), c.get(2), c.get(3), c.get(4)) {
                (Some(n), Some(p), ..) | (_, _, Some(n), Some(p)) => (n.as_str(), p.as_str()),
                _ => continue,
            };
            let paths = beside(file, path);
            let Some(lists) = paths.into_iter().find_map(|p| self.of(p)) else {
                continue;
            };
            for name in names.split(',') {
                // `a`, `a as b`, `a: b`.
                let mut words = name
                    .split(|c: char| c.is_whitespace() || c == ':')
                    .filter(|w| !w.is_empty() && *w != "as");
                let Some(name) = words.next() else { continue };
                let here = words.next().unwrap_or(name);
                if let Some(list) = lists.get(name)
                    && more.len() + list.len() < MOST_LISTS
                {
                    more += &format!("\n;const {here} = {list};");
                }
            }
        }
        source += &more;
        source
    }

    fn of(&self, file: String) -> Option<Exported> {
        if let Some(known) = self.known.borrow().get(&file) {
            return known.clone();
        }
        let found = Some(Path::new(&file)).filter(|p| is_script(p));
        let text = found.and_then(|_| read(self.root, &file));
        let lists = text.map(|t| Rc::new(exported(&t)));
        self.known.borrow_mut().insert(file, lists.clone());
        lists
    }
}

/// The lists of a file that hold nothing but strings, numbers and objects of
/// them, and that nothing in the file changes.
fn exported(text: &str) -> HashMap<String, Rc<str>> {
    if !text.contains("export") {
        return HashMap::new();
    }
    let tokens = tokens(text);
    let values = Values::new(text);
    let rows = Rows::new(&tokens, &values);
    // `export { rows as name }` is another one.
    let renamed: HashSet<&str> = tokens
        .windows(2)
        .filter_map(|w| match w {
            [Token::Word("as"), Token::Word(name)] => Some(*name),
            _ => None,
        })
        .collect();
    rows.whole_lists()
        .filter(|(name, _)| !renamed.contains(name))
        .filter_map(|(name, list)| Some((name.to_string(), as_source(list)?.into())))
        .collect()
}

/// A list as source again, when it is all written out.
fn as_source(tokens: &[Token<'_>]) -> Option<String> {
    let mut out = String::new();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Text(t) => {
                let [whole] = &t.parts[..] else { return None };
                out.push('"');
                for c in whole.chars() {
                    match c {
                        '"' | '\\' => out.extend(['\\', c]),
                        '\n' | '\r' => out.push(' '),
                        _ => out.push(c),
                    }
                }
                out.push('"');
            }
            Token::Word(w) => {
                let key = tokens.get(i + 1) == Some(&Token::Sign(':'));
                let known = matches!(*w, "true" | "false" | "null" | "undefined")
                    || w.starts_with(|c: char| c.is_ascii_digit());
                let beside = i > 0 && matches!(tokens[i - 1], Token::Word(_));
                if beside || !(key || known) {
                    return None;
                }
                out += w;
            }
            Token::Sign(c @ ('[' | ']' | '{' | '}' | ',' | ':' | '-')) => out.push(*c),
            // `1.5`, and not `...more`.
            Token::Sign('.') if matches!(tokens[i - 1], Token::Word(_)) => out.push('.'),
            Token::Sign(_) => return None,
        }
        if out.len() > LONGEST_LIST {
            return None;
        }
    }
    Some(out)
}

// --------------------------------------------------------- reading calls

/// What a file's text says without running it.
#[derive(Default)]
struct Calls {
    /// The titles of its tests, and whether each is written in its call.
    tests: Vec<(Title, bool)>,
    /// What the open parts of each of them can be.
    open: Vec<Rc<[Fill]>>,
    /// Whether each is called as a part of something: `t.test(…)`.
    members: Vec<bool>,
    suites: Vec<Title>,
    strings: Vec<String>,
    /// Names that it declares, and keys of objects: `Object.keys(rows)`.
    names: Vec<String>,
    /// What its variables hold, where that can be told.
    known: HashMap<String, Title>,
    // The rest is only read on demand.
    /// Texts that it puts together, wherever it does.
    made: Vec<Title>,
    /// The modules that it imports.
    imports: Vec<String>,
    /// The ends of the paths of data that it reads, and of the folders that
    /// it lists.
    data: Vec<String>,
    folders: Vec<String>,
}

/// What the variables of a file hold.
pub(super) struct Values<'a, 't> {
    /// The first value of each; `None` when it is given several.
    set: HashMap<&'t str, Option<&'a [Token<'t>]>>,
    /// What each comes to, once it was asked for.
    known: RefCell<HashMap<&'t str, Option<Text<'t>>>>,
    /// How much its titles may still take, in bytes.
    left: Cell<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token<'t> {
    Word(&'t str),
    /// A string, or a template with the parts around what it inserts.
    Text(Text<'t>),
    Sign(char),
}

impl<'a, 't> Values<'a, 't> {
    fn new(text: &str) -> Self {
        Self {
            set: HashMap::new(),
            known: RefCell::default(),
            // A title is short beside the call that has it.
            left: Cell::new(8 * text.len() + (64 << 10)),
        }
    }

    /// Takes the value that the name at `i` is given there, if it is, and
    /// says what it is, unless that is too long.
    fn set_at(&mut self, tokens: &'a [Token<'t>], i: usize) -> Option<Option<&'a [Token<'t>]>> {
        let Token::Word(name) = &tokens[i] else {
            return None;
        };
        let set = matches!(tokens.get(i + 1), Some(Token::Sign('=')))
            && !matches!(tokens.get(i + 2), Some(Token::Sign('=')))
            && !matches!(i.checked_sub(1).map(|b| &tokens[b]), Some(Token::Sign('.')));
        if !set {
            return None;
        }
        let value = &tokens[i + 2..];
        let value = value_end(value).map(|end| &value[..end]);
        self.set
            .entry(name)
            .and_modify(|v| *v = None)
            .or_insert(value);
        Some(value)
    }

    /// What the variable `name` holds, as far as the file writes it.
    pub fn constant(&self, name: &str, depth: usize) -> Option<Text<'t>> {
        if let Some(known) = self.known.borrow().get(name) {
            return known.clone();
        }
        let (&name, value) = self.set.get_key_value(name)?;
        let value = (*value)?;
        // One that is made of itself is not known.
        self.known.borrow_mut().insert(name, None);
        let title = self.title_of(value, depth + 1);
        let title = (title.parts.len() == 1 || letters(&title.parts) > 0).then_some(title);
        self.known.borrow_mut().insert(name, title.clone());
        title
    }

    /// What an expression comes to: `"a " + b`, `NAME`, `` `a ${b}` ``.
    fn title_of(&self, tokens: &[Token<'t>], depth: usize) -> Text<'t> {
        const DEEPEST: usize = 32;
        let mut out = Text::whole("");
        let mut size = 0;
        let parts = split_at(tokens, '+');
        let one = parts.len() == 1;
        for part in parts {
            let part = match part {
                // `("a")`, `"a" as const`.
                [Token::Sign('('), inner @ .., Token::Sign(')')] => inner,
                [Token::Text(_), Token::Word("as" | "satisfies"), ..] => &part[..1],
                other => other,
            };
            let value = match part {
                [Token::Text(t)] => t.clone(),
                [Token::Word(w)] if depth < DEEPEST => {
                    let known = self.constant(w, depth);
                    known.unwrap_or_else(|| Text::of(access(part)))
                }
                _ => Text::of(access(part)),
            };
            size += value.parts.iter().map(|p| p.len() + 24).sum::<usize>();
            let mut parts = value.parts.into_iter();
            if let (Some(last), Some(first)) = (out.parts.last_mut(), parts.next()) {
                last.push_str(&first);
            }
            // Two open parts side by side are one.
            for (part, access) in parts.zip(value.open) {
                let open = out.parts.len() > 1 && out.parts.last().is_some_and(String::is_empty);
                if open {
                    *out.open.last_mut().expect("one for each") = None;
                } else {
                    out.parts.push(String::new());
                    out.open.push(access);
                }
                *out.parts.last_mut().expect("never empty") = part;
            }
            if !one && (size > LONGEST || out.parts.len() > MOST_PARTS) {
                return Text::unknown();
            }
        }
        match self.left.get().checked_sub(size) {
            Some(left) => self.left.set(left),
            None => return Text::unknown(),
        }
        out
    }
}

/// Where the value that starts here ends: at a `;`, a bracket around it or
/// the next statement. `None` when it is too long to be a title.
fn value_end(tokens: &[Token<'_>]) -> Option<usize> {
    const FAR: usize = 200;
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().take(FAR) {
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
    (tokens.len() <= FAR).then_some(tokens.len())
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
    tokens_at(text).0
}

/// [`tokens`], and where each of them begins.
fn tokens_at(text: &str) -> (Vec<Token<'_>>, Vec<usize>) {
    let mut starts: Vec<usize> = Vec::new();
    let mut out: Vec<Token<'_>> = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut before = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        // What was read before began one token at most.
        starts.resize(out.len(), before);
        before = at;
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
    starts.resize(out.len(), before);
    (out, starts)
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
fn string(text: &str, quote: char) -> (Text<'_>, usize) {
    let mut out = Text::whole("");
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        let last = out.parts.last_mut().expect("never empty");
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
                let mut plain = true;
                let mut end = i;
                for (at, d) in chars.by_ref() {
                    end = at;
                    plain &= !matches!(d, '"' | '\'' | '`' | '/');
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
                out.parts.push(String::new());
                // Without a string in it, it is read in one step.
                let inserted = text.get(i + 2..end);
                let inserted = inserted.filter(|t| plain && t.len() < 100);
                out.open.push(inserted.and_then(|t| access(&tokens(t))));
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
/// `nth` gives what the ones that count, `%s`, take.
fn with_placeholders<'t>(title: Text<'t>, nth: impl Fn(usize) -> Option<Access<'t>>) -> Text<'t> {
    let [whole] = &title.parts[..] else {
        return title;
    };
    let Some((parts, of)) = super::placeholders_in(whole) else {
        return title;
    };
    let mut n = 0;
    let open = of.into_iter().map(|of| {
        let name = of.trim_start_matches(['$', '#', '{']).trim_end_matches('}');
        if of.starts_with('%') {
            // The number of the row, which takes no value.
            let counts = !of.ends_with(['#', '$']);
            n += usize::from(counts);
            return counts.then(|| nth(n - 1)).flatten();
        }
        let plain = |s: &str| !s.is_empty() && !s.contains(['#', '$']);
        let steps = name.split('.');
        steps.clone().all(plain).then(|| Access {
            root: "",
            path: steps.map(|s| Step::Field(s.to_string().into())).collect(),
            quoted: true,
        })
    });
    Text {
        open: open.collect(),
        parts,
    }
}

/// Modules whose default is the function that makes a test.
fn is_runner(module: &Token<'_>) -> bool {
    matches!(module, Token::Text(m) if matches!(&m.parts[..], [m] if matches!(
        m.as_str(), "node:test" | "test" | "ava" | "tape" | "tap" | "uvu" | "bun:test"
    )))
}

/// The other names of `test` or `describe` that a statement at `i` gives:
/// `import { test as run }`, `const { test: run } = require(…)`.
fn renamed<'t>(tokens: &[Token<'t>], i: usize, of: &mut BTreeSet<&'t str>, default: bool) {
    let near = &tokens[i + 1..tokens.len().min(i + 200)];
    let (end, between) = match (&tokens[i], near.first()) {
        (Token::Word("import"), _) => {
            let end = near.iter().position(|t| *t == Token::Word("from"));
            let end = end.filter(|e| !near[..*e].contains(&Token::Sign(';')));
            (end, Token::Word("as"))
        }
        (Token::Word("const" | "let" | "var"), Some(Token::Sign('{'))) => {
            let end = near.iter().position(|t| *t == Token::Sign('}'));
            (end, Token::Sign(':'))
        }
        _ => return,
    };
    let Some(end) = end else { return };
    for w in near[..end].windows(3) {
        if let [Token::Word(a), sign, Token::Word(b)] = w
            && *sign == between
            && of.contains(a)
        {
            of.insert(b);
        }
    }
    // `import run from "node:test"`.
    if default
        && let (Some(Token::Word(name)), Some(module)) = (near.first(), near.get(end + 1))
        && tokens[i] == Token::Word("import")
        && is_runner(module)
    {
        of.insert(name);
    }
}

/// Reads what a file says of its tests, and with `all` of its texts too.
fn calls(text: &str, all: bool) -> Calls {
    let tokens = tokens(text);
    let mut out = Calls::default();
    let mut values = Values::new(text);
    let mut order: Vec<&str> = Vec::new();
    // `const itDb = process.env.DB ? it : it.skip`.
    let mut tests: BTreeSet<&str> = ["it", "test", "specify"].into();
    let mut suites: BTreeSet<&str> = ["describe", "suite", "context"].into();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Text(parts) => {
                if let [whole] = &parts.parts[..] {
                    out.strings.push(whole.clone());
                }
            }
            Token::Word(name) => {
                if matches!(*name, "import" | "const" | "let" | "var") {
                    renamed(&tokens, i, &mut tests, true);
                    renamed(&tokens, i, &mut suites, false);
                }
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
                if let Some(value) = values.set_at(&tokens, i) {
                    order.push(name);
                    // `const run = require("node:test")`.
                    if let Some([Token::Word("require"), _, module, _]) = value
                        && is_runner(module)
                    {
                        tests.insert(name);
                    }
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
    // In the order of the source: most are made of those before them.
    for name in order {
        if let Some(title) = values.constant(name, 0) {
            out.known.entry(name.to_string()).or_insert(title.parts);
        }
    }
    if all {
        read_texts(&tokens, &values, &mut out);
    }
    let mut found = Vec::new();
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
        let mut each = None;
        while let (Some(Token::Sign('.')), Some(Token::Word(w))) =
            (tokens.get(at), tokens.get(at + 1))
        {
            at += 2;
            if matches!(*w, "each" | "for" | "skipIf" | "runIf") {
                each = each.or(matches!(*w, "each" | "for").then_some(at));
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
        let written = matches!(first, Some([Token::Text(t)]) if t.parts.len() == 1);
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
            | Some([Token::Word("function"), Token::Word(f), ..]) => Text::whole(f),
            Some(first) if first.contains(&Token::Sign('\u{21d2}')) => continue,
            Some([Token::Word("function"), ..]) => continue,
            // `test({ name: "a", fn() {…} })`.
            Some([Token::Sign('{'), inner @ .., Token::Sign('}')]) => {
                let named = split_at(inner, ',').into_iter().find_map(|p| match p {
                    [Token::Word("name" | "title"), Token::Sign(':'), value @ ..] => Some(value),
                    _ => None,
                });
                match named {
                    Some(value) => values.title_of(value, 0),
                    None => continue,
                }
            }
            Some(first) => values.title_of(first, 0),
        };
        found.push(Found {
            test,
            member: start > 0 && tokens[start - 1] == Token::Sign('.'),
            title,
            written,
            at,
            each,
        });
    }
    out.take(found, &tokens, &values);
    out
}

/// A call that makes a test or a suite.
struct Found<'t> {
    test: bool,
    member: bool,
    title: Text<'t>,
    written: bool,
    /// Where its brackets open, and those of its `each`.
    at: usize,
    each: Option<usize>,
}

impl Calls {
    fn take<'t>(&mut self, found: Vec<Found<'t>>, tokens: &[Token<'t>], values: &Values<'_, 't>) {
        // Most files have no title that is open.
        let open = |f: &Found<'_>| f.test && (f.each.is_some() || !f.title.open.is_empty());
        let mut rows = found.iter().any(open).then(|| Rows::new(tokens, values));
        if let Some(rows) = &mut rows {
            for f in &found {
                if let Some(each) = f.each {
                    rows.read_each(each, f.at);
                }
            }
            rows.sort();
        }
        for f in found {
            let title = match f.each {
                Some(_) => with_placeholders(f.title, |n| rows.as_ref()?.of_place(f.at, n)),
                None => f.title,
            };
            let parts: Title = title.parts.iter().map(|p| tidy(p)).collect();
            if !f.test {
                self.suites.push(parts);
                continue;
            }
            let fill = |a: &Option<Access<'t>>| rows.as_ref()?.fill(a.as_ref()?, f.at);
            self.open.push(title.open.iter().map(fill).collect());
            self.members.push(f.member);
            self.tests.push((parts, f.written));
        }
    }
}

/// Reads the texts that a file puts together, what it imports and the data
/// that it reads.
fn read_texts<'t>(tokens: &[Token<'t>], values: &Values<'_, 't>, out: &mut Calls) {
    let lists = tokens.iter().any(|t| {
        matches!(t, Token::Word(w) if ["readdir", "glob", "walk"].iter().any(|p| {
            w.to_ascii_lowercase().contains(p)
        }) || matches!(t, Token::Word("fg")))
    });
    let mut add = |title: Title| {
        let title: Title = title.iter().map(|p| tidy(p)).collect();
        // `${a}` says nothing.
        if title.len() > 1 && title.iter().any(|p| !p.trim().is_empty()) {
            out.made.push(title);
        }
    };
    let mut lists_open: Vec<usize> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let before = i.checked_sub(1).map(|b| &tokens[b]);
        let next = tokens.get(i + 1);
        // An operand that no `+` stands before.
        let begins = match before {
            None | Some(Token::Word("return")) => true,
            Some(Token::Sign(c)) => {
                matches!(c, '(' | ',' | '=' | '\u{21d2}' | ':' | '[' | '?' | '{')
            }
            _ => false,
        };
        if begins
            && matches!(t, Token::Text(_) | Token::Word(_))
            && matches!(next, Some(Token::Sign('+' | '.' | '(' | '[')))
        {
            let value = &tokens[i..];
            let value = value_end(value).map_or(&value[..0], |end| &value[..end]);
            if value.contains(&Token::Sign('+')) {
                add(values.title_of(value, 0).parts);
            }
        }
        match t {
            Token::Text(t) if !t.open.is_empty() => add(values.title_of(&tokens[i..=i], 0).parts),
            Token::Text(t) if t.parts[0].contains('%') => {
                add(super::placeholders(&t.parts[0]).unwrap_or_default());
            }
            Token::Sign('[') => lists_open.push(i),
            Token::Sign(']') => {
                let from = lists_open.pop();
                // `[a, "b"].join(" ")`.
                if let (Some(from), Some(call)) = (from, tokens.get(i + 1..i + 6))
                    && let [Token::Sign('.'), Token::Word("join"), _, Token::Text(by), _] = call
                    && let [by] = &by.parts[..]
                    && i - from < 200
                {
                    let mut title = vec![String::new()];
                    for (n, item) in split_at(&tokens[from + 1..i], ',').into_iter().enumerate() {
                        let mut item = values.title_of(item, 0).parts.into_iter();
                        let last = title.last_mut().expect("never empty");
                        if n > 0 {
                            last.push_str(by);
                        }
                        last.push_str(&item.next().unwrap_or_default());
                        title.extend(item);
                    }
                    let size: usize = title.iter().map(String::len).sum();
                    if size <= LONGEST && title.len() <= MOST_PARTS {
                        add(title);
                    }
                }
            }
            _ => {}
        }
        // `from "./a"`, `require("./a")`, `import("./a")`, `import "./a"`,
        // and a path that is given to a call.
        let Token::Text(Text { parts, .. }) = t else {
            continue;
        };
        let path = parts.last().expect("never empty");
        let imported = match before {
            Some(Token::Word("from" | "import")) => true,
            Some(Token::Sign('(')) => i
                .checked_sub(2)
                .is_some_and(|b| matches!(tokens[b], Token::Word("require" | "import"))),
            _ => false,
        };
        if imported && parts.len() == 1 {
            out.imports.push(path.clone());
        }
        let given = imported || matches!(before, Some(Token::Sign('(' | ',')));
        // `${__dirname}/cases.json`, `../cases.json`.
        let end = path.rsplit("../").next().unwrap_or(path);
        let end = end.trim_start_matches("./").trim_matches('/');
        if !given || end.is_empty() || end.contains(char::is_whitespace) {
            continue;
        }
        if is_data(Path::new(end)) && !end.contains('*') {
            out.data.push(end.to_string());
        } else if lists {
            // `fixtures`, `fixtures/*.json`.
            let folder = end.split('*').next().unwrap_or(end).trim_end_matches('/');
            if !folder.is_empty() {
                out.folders.push(folder.to_string());
            }
        }
    }
}

/// The titles of the subtests that this text makes: what is given to
/// `t.test(…)`, by the line. One whose title is computed from what is not
/// written there proves nothing, and is left out.
fn subtests_at<'t>(text: &'t str) -> Vec<(usize, Made)> {
    let (tokens, starts) = tokens_at(text);
    let mut values = Values::new(text);
    for i in 0..tokens.len() {
        values.set_at(&tokens, i);
    }
    let rows = std::cell::OnceCell::new();
    let mut out = Vec::new();
    let (mut line, mut read) = (1, 0);
    for (i, w) in tokens.windows(3).enumerate() {
        if let [
            Token::Sign('.'),
            Token::Word("test" | "it" | "describe" | "suite" | "only" | "skip" | "todo"),
            Token::Sign('('),
        ] = w
        {
            line += text[read..starts[i]].matches('\n').count();
            read = starts[i];
            let args = &tokens[i + 3..tokens.len().min(i + 403)];
            let first = split_at(&args[..value_end(args).unwrap_or(0)], ',');
            let Some(first) = first.first().filter(|f| !f.is_empty()) else {
                continue;
            };
            let title = values.title_of(first, 0);
            if let [whole] = &title.parts[..] {
                out.push((line, Made::Written(squeeze(whole))));
                continue;
            }
            let rows = rows.get_or_init(|| Rows::new(&tokens, &values));
            let fill = |a: &Option<Access<'t>>| rows.fill(a.as_ref()?, i + 2);
            let open: Rc<[Fill]> = title.open.iter().map(fill).collect();
            if open.iter().all(Option::is_some) {
                let parts = title.parts.iter().map(|p| tidy(p)).collect();
                out.push((line, Made::OfList(parts, open)));
            }
        }
    }
    out
}

/// [`subtests_at`] of the text of one test.
pub(super) fn subtests_in(text: &str) -> Declared {
    let mut out = Declared::default();
    out.add(subtests_at(text).iter().map(|(_, m)| m));
    out
}

/// The subtests of a file. A list can stand above the test that takes its
/// titles from it.
pub(super) struct FileSubtests(Vec<(usize, Made)>);

impl FileSubtests {
    pub fn new(lists: &Lists<'_>, file: &str, text: &str) -> Self {
        Self(subtests_at(&lists.with_imported(file, text.to_string())))
    }

    /// Adds those of the lines `from` to `to`.
    pub fn add_to(&self, out: &mut Declared, from: usize, to: usize) {
        let start = self.0.partition_point(|(line, _)| *line < from);
        let of = self.0[start..].iter().take_while(|(line, _)| *line <= to);
        out.add(of.map(|(_, m)| m));
    }
}

/// The title of a subtest: written, or with open parts from lists.
enum Made {
    Written(String),
    OfList(Title, Rc<[Fill]>),
}

/// Titles that something declares.
#[derive(Default)]
pub(super) struct Declared {
    written: HashSet<String>,
    /// Those that take their open parts from lists that are written.
    of_lists: Vec<(Title, Rc<[Fill]>)>,
}

impl Declared {
    pub fn extend(&mut self, more: Self) {
        self.written.extend(more.written);
        self.of_lists.extend(more.of_lists);
    }

    fn add<'m>(&mut self, more: impl Iterator<Item = &'m Made>) {
        for m in more {
            match m {
                Made::Written(t) => drop(self.written.insert(t.clone())),
                Made::OfList(t, open) => self.of_lists.push((t.clone(), open.clone())),
            }
        }
    }

    /// Whether one of them is, or can be, `name`.
    pub fn has(&self, name: &str) -> bool {
        self.written.contains(name)
            || self
                .of_lists
                .iter()
                .any(|(t, open)| is_filled(name, t, open, &mut |_| false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Titles are looked up by the value in them. Nothing that trying each of
    // them finds may be left out: it would credit a test that did not run.
    // @req(CP-75)
    #[test]
    fn a_title_is_found_by_its_value_as_by_trying_each() {
        let list = |values: &[&str]| -> Fill {
            let all: HashSet<String> = values.iter().map(|v| (*v).to_string()).collect();
            Some(Rc::new(all))
        };
        let long: Vec<String> = (0..Alike::SHORT + 1).map(|i| format!("n{i}")).collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        let lists = [
            list(&["a"]),
            list(&["a", "b b", "é"]),
            list(&["", "aa"]),
            list(&["a gives a", "x"]),
            list(&[]),
            list(&long),
            None,
        ];
        let texts = ["", " ", "a", "aa", "gives ", " times", "é"];
        let names: Vec<String> = {
            let words = ["a", "aa", "b b", "x", "é", "n64", "gives", "times", ""];
            let mut out = Vec::new();
            for one in words {
                for two in words {
                    for three in words {
                        out.push(format!("{one} {two} {three}"));
                        out.push(format!("{one}{two}{three}"));
                    }
                }
            }
            out
        };
        let mut found = 0;
        for first in texts {
            for last in texts {
                let one = [first, last].map(str::to_string).to_vec();
                let two = [first, " ", last].map(str::to_string).to_vec();
                for title in [one, two] {
                    let of = |i: usize| Computed {
                        title: title.clone(),
                        open: (1..title.len())
                            .map(|n| lists[(i + n - 1) % lists.len()].clone())
                            .collect(),
                        file: i.to_string().into(),
                        member: false,
                    };
                    let alike = Alike::new((0..lists.len()).map(of).collect());
                    for name in &names {
                        let is = |c: &&Computed| is_filled(name, &c.title, &c.open, &mut |_| true);
                        let file = |c: &Computed| c.file.clone();
                        let each: Vec<_> = alike.all.iter().filter(is).map(file).collect();
                        let like: Vec<_> = alike.like(&[name]).filter(is).map(file).collect();
                        assert_eq!(like, each, "{name:?} of {title:?}");
                        found += each.len();
                    }
                }
            }
        }
        assert!(found > 1000, "{found}");
    }

    #[test]
    fn a_loop_gives_its_titles_the_values_of_its_list() {
        for (source, yes, no) in [
            (
                "for (const n of [1, 'b']) t.test(`a ${n}`, f)",
                "a b",
                "a 2",
            ),
            (
                "for (const [n, m] of [[1, 2], [3, 4]]) t.test(`${n} to ${m}`, f)",
                "3 to 4",
                "3 to 5",
            ),
            (
                "const all = [{ n: 'x' }]\nfor (const { n: name } of all) t.test('a ' + name, f)",
                "a x",
                "a n",
            ),
            (
                "const all = [{ n: 'x' }]\nall.forEach((c, i) => t.test(c.n, f))",
                "x",
                "0",
            ),
            ("['x'].map((n) => t.test(`a ${n}`, f))", "a x", "a y"),
            ("t.test('a', f)", "a", "b"),
        ] {
            let of = subtests_in(source);
            assert_eq!(
                (of.has(yes), of.has(no)),
                (true, false),
                "{source} {:?} {:?}",
                of.written,
                of.of_lists
            );
        }
        // Nothing is known of these, and they prove nothing.
        for source in [
            "for (const n of all) t.test(`a ${n}`, f)",
            "const all = ['x']\nall.push(y)\nfor (const n of all) t.test(`a ${n}`, f)",
            "let all = ['x']\nall = more\nfor (const n of all) t.test(`a ${n}`, f)",
            "for (const n of ['x', ...more]) t.test(`a ${n}`, f)",
            "for (const n of ['x', more()]) t.test(`a ${n}`, f)",
            "t.test(name(), f)",
        ] {
            assert!(!subtests_in(source).has("a x"), "{source}");
        }
    }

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
            (
                "import { test as run } from 'node:test'; run('a', f)",
                open(&["a"]),
                true,
            ),
        ] {
            assert_eq!(calls(source, false).tests, [(title, written)], "{source}");
        }
        for source in [
            "// test('a')",
            "'test(1)'",
            "obj.latest('a')",
            "test(() => {})",
        ] {
            assert_eq!(calls(source, false).tests, [], "{source}");
        }
        // Each is made of the one before, ninety-nine times.
        let sum = |i: usize| {
            format!(
                "const a{i} = {};\n",
                vec![format!("a{}", i - 1); 99].join("+")
            )
        };
        let all: String = (1..9).map(sum).collect();
        let grown = calls(&format!("const a0 = 'xy';\n{all}test(a8, f)"), false);
        let sizes = grown.known.values().flatten().map(String::len);
        assert!(sizes.max().unwrap_or(0) <= 2 * LONGEST);
        assert_eq!(grown.tests, [(open(&["", ""]), false)]);
    }
}
