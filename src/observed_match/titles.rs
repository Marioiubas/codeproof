//! The titles that the tests of JavaScript files can have, those that are put
//! together when the file runs included: a result that names no file can be of
//! any test with its title.

use super::flow::{Exports, Flow, Flows, is_outside, is_reading, is_source};
use super::places::{beside, files, read};
use super::rows::{Access, Fill, Rows, Step, access};
use super::{fits_pattern, squeeze};
use crate::analyzer::decl::js_escape;
use crate::language::Language;
use crate::model::TestCase;
use regex::Regex;
use std::cell::{Cell, OnceCell, RefCell};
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
    /// What a template puts in that does more than to take a value.
    inserted: Vec<&'t str>,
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
            inserted: Vec::new(),
        }
    }

    fn whole(text: &str) -> Self {
        Self {
            parts: vec![text.to_string()],
            ..Self::default()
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

/// What the open parts of a title can be, and where those have their values
/// from of which the source does not say it.
#[derive(Debug, Default)]
pub(super) struct Open {
    fills: Vec<Fill>,
    flow: Flow,
    /// What [`Titles::can_be_any`] said of it, for a title of that file.
    any: OnceCell<(Rc<str>, bool)>,
}

impl std::ops::Deref for Open {
    type Target = [Fill];

    fn deref(&self) -> &[Fill] {
        &self.fills
    }
}

/// A title that is computed, what its open parts can be, and its file.
struct Computed {
    title: Title,
    open: Rc<Open>,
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
    /// How long those are: no other part of a long name is looked up.
    lengths: HashSet<usize>,
    /// The others.
    any_value: Vec<usize>,
    /// The calls that each of `all` stands for.
    of: Vec<Vec<usize>>,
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
            lengths: by_value.keys().map(String::len).collect(),
            by_value,
            any_value,
            of: Vec::new(),
        }
    }

    /// Those that one of `names` can be of, the surest first. It leaves out
    /// only what [`is_filled`] refuses for each of them.
    fn like<'a>(&'a self, names: &[&str]) -> impl Iterator<Item = &'a Computed> + use<'a> {
        self.at(names).map(|i| &self.all[i])
    }

    /// The places of [`Self::like`] in `all`.
    fn at(&self, names: &[&str]) -> impl Iterator<Item = usize> + use<'_> {
        let mut at: BTreeSet<usize> = BTreeSet::new();
        let mut any: &[usize] = &[];
        for name in names.iter().filter(|n| fits_pattern(n, &self.title)) {
            any = &self.any_value;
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
                        .map(str::trim)
                        .filter(|v| self.lengths.contains(&v.len()))
                        .and_then(|v| self.by_value.get(v))
                        .into_iter()
                        .flatten(),
                );
            }
        }
        at.into_iter().chain(any.iter().copied())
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
    // A suite's title may come first.
    let inside = name.match_indices(' ').map(|(i, _)| i + 1);
    fits_pattern(name, title)
        && is_filled_from(
            &mut std::iter::once(0).chain(inside),
            name,
            title,
            open,
            other,
        )
}

/// [`is_filled`] for a title that begins at one of `starts`.
fn is_filled_from(
    starts: &mut dyn Iterator<Item = usize>,
    name: &str,
    title: &[String],
    open: &[Fill],
    other: &mut dyn FnMut(&str) -> bool,
) -> bool {
    let Some((first, rest)) = title.split_first() else {
        return false;
    };
    // Where each of several parts ends takes too long to try in a name that
    // is this long. It can have the title, as far as is known.
    if name.len() > LONGEST && rest.len() > 1 {
        return fits_pattern(name, title);
    }
    // Where the part before ends.
    let mut at: BTreeSet<usize> = starts
        .filter(|&i| name[i..].starts_with(first.as_str()))
        .map(|i| i + first.len())
        .collect();
    for (n, part) in rest.iter().enumerate() {
        let fill = open.get(n).and_then(Option::as_ref);
        let last = n + 1 == rest.len();
        let mut next = BTreeSet::new();
        for from in at {
            let tail = &name[from..];
            let ends = match last {
                true => vec![tail.strip_suffix(part.as_str()).map(str::len)],
                false => tail
                    .match_indices(part.as_str())
                    .map(|(i, _)| Some(i))
                    .collect(),
            };
            for end in ends.into_iter().flatten() {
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

/// Something that can have made a result, for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Elsewhere {
    pub file: Rc<str>,
    pub line: usize,
    /// The data file that the title can be from.
    pub data: Option<Rc<str>>,
}

/// A call of the project that makes a test.
pub(super) struct Made {
    pub file: Rc<str>,
    pub line: usize,
    /// The test of the list that it is.
    pub test: Option<usize>,
    title: Title,
    open: Rc<Open>,
    path: Vec<Rc<Level>>,
    /// In a function that another file can call.
    loose: bool,
    /// Made by a call like `t.test(…)`: mostly a subtest.
    member: bool,
}

impl Made {
    /// The test `t` of the list, as far as that tells.
    fn unread(test: &TestCase, t: usize) -> Self {
        let level = |name: &String| {
            Rc::new(match name.contains(char::is_whitespace) {
                true => Level::Of(vec![squeeze(name)], Rc::default()),
                // It can be the name of a variable.
                false => Level::Any,
            })
        };
        let name = squeeze(&test.name);
        let title = super::placeholders(&name).unwrap_or_else(|| vec![name]);
        Self {
            file: test.file.as_str().into(),
            line: test.line,
            test: Some(t),
            open: Rc::new(Open {
                fills: vec![None; title.len() - 1],
                any: OnceCell::new(),
                flow: Flow {
                    unknown: true,
                    ..Flow::default()
                },
            }),
            title,
            path: test.scope.iter().map(level).collect(),
            loose: false,
            member: false,
        }
    }

    /// The titles of its suites and its own as one text, when all of them
    /// are written.
    fn whole(&self) -> Option<String> {
        let mut out = String::new();
        for level in &self.path {
            let Level::Of(title, _) = &**level else {
                return None;
            };
            let [whole] = &title[..] else { return None };
            out += &squeeze(whole);
            out.push(' ');
        }
        let [whole] = &self.title[..] else {
            return None;
        };
        Some(out + &squeeze(whole))
    }

    /// The title, when all of it is written.
    pub fn title(&self) -> Option<String> {
        match &self.title[..] {
            [whole] => Some(squeeze(whole)),
            _ => None,
        }
    }
}

/// How the name of a result can be read: the titles around the test and its
/// own.
pub(super) struct Reading {
    pub text: String,
    /// Where one of the titles can begin.
    pub cuts: Vec<usize>,
    /// Where that of the test begins, when it is known.
    pub title: Option<usize>,
    /// Nothing is known of the suites.
    pub free: bool,
}

/// Where the strings are that are not titles themselves.
#[derive(Default)]
struct Sources {
    files: Vec<Rc<str>>,
    /// In more files than those.
    more: bool,
}

/// The suites that a file makes.
#[derive(Default)]
struct Suites {
    written: HashSet<String>,
    computed: Vec<(Title, Rc<Open>)>,
}

/// The files that one has to do with; `None` when they are too many to say.
type Near = Option<Rc<HashSet<Rc<str>>>>;

/// The titles that tests in JavaScript files can have.
#[derive(Default)]
pub(super) struct Titles {
    /// Every call that makes a test.
    pub made: Vec<Made>,
    /// The call of each test in the list.
    pub of_test: HashMap<usize, usize>,
    /// Those of which every title is written, by all of them.
    whole: HashMap<String, Vec<usize>>,
    /// Those with a written title, by that; and of them those that can be in
    /// suites that are not written around them.
    written: HashMap<String, Vec<usize>>,
    anywhere: HashMap<String, Vec<usize>>,
    /// How long the last are.
    lengths: HashSet<usize>,
    /// Those in more than one suite, by the innermost and the title.
    inner: HashMap<String, Vec<usize>>,
    /// Those that are computed, of every file.
    computed: ByWord<Alike>,
    /// The titles of suites, those that are computed apart.
    suites: HashSet<String>,
    computed_suites: ByWord<Title>,
    /// Those with what their open parts can be, and their file.
    open_suites: ByWord<(Title, Rc<Open>, Rc<str>)>,
    /// Those that can have no test in them, by the title, with the suites
    /// around each where these are written.
    empty: HashMap<String, Vec<Option<Vec<String>>>>,
    open_empty: ByWord<(Title, Rc<Open>, Rc<str>)>,
    suites_of: HashMap<Rc<str>, Suites>,
    /// The suites that can be skipped as a whole, behind those around them.
    skippable: Vec<Vec<Rc<Level>>>,
    /// What a part that is only known at run time may be, and where that is
    /// written. Only read when it matters.
    values: HashMap<String, Sources>,
    /// The files that have a test of this title, which is no source of it.
    titled: HashSet<(String, Rc<str>)>,
    /// The data files among the sources.
    data: BTreeSet<Rc<str>>,
    /// Files that have values from outside the project: from data that is not
    /// there, a command or the network.
    outside: HashSet<Rc<str>>,
    /// Whether a file or one that it imports is one of them.
    from_outside: RefCell<HashMap<Rc<str>, bool>>,
    /// The data files of the project, and the paths that were looked for.
    all_data: Vec<String>,
    is_absent: RefCell<HashMap<String, bool>>,
    /// What each file exports, once it was asked for.
    exports: RefCell<HashMap<Rc<str>, Rc<Exports>>>,
    flows: RefCell<HashMap<(Rc<str>, Flow), bool>>,
    root: std::path::PathBuf,
    /// The texts that a file puts together, for those that a file with an
    /// open title has or imports.
    texts: HashMap<Rc<str>, ByWord<Title>>,
    imports: HashMap<Rc<str>, Vec<Rc<str>>>,
    importers: HashMap<Rc<str>, Vec<Rc<str>>>,
    imported: RefCell<HashMap<Rc<str>, Near>>,
    callers: RefCell<HashMap<Rc<str>, Near>>,
    /// The name, title and file that [`Titles::written_as`] was last asked for.
    last_written: RefCell<Option<LastWritten>>,
    /// Every script of the project.
    scripts: HashSet<Rc<str>>,
}

type LastWritten = (Box<str>, Title, Rc<str>, Written);

/// What a name is as one of a title whose values are not said.
#[derive(Clone)]
enum Written {
    /// It cannot be one.
    Unfit,
    /// It is specific, or its values are found, and in what data file.
    Found(Option<Rc<str>>),
    Nowhere,
}

/// The most calls that are looked at for one result. When more than these
/// can have made it, nobody can say which.
const MOST_MADE: usize = 512;

/// The most calls of no test in the list that are named as makers of one
/// result. One is enough to refuse it.
const MOST_OTHERS: usize = 16;

impl Titles {
    /// Reads the files of `root`. `tests` are those of the list, of which
    /// `listed` are scripts.
    pub fn new(root: &Path, tests: &[TestCase], listed: &[usize], lists: &Lists<'_>) -> Self {
        let mut out = Self::default();
        let mut own: HashMap<&str, Vec<usize>> = HashMap::new();
        for &t in listed {
            own.entry(&tests[t].file).or_default().push(t);
        }
        let mut scripts: Vec<Rc<str>> = Vec::new();
        // Those with tests, and those with a title that is open.
        let mut tested: Vec<Rc<str>> = Vec::new();
        let mut open: BTreeSet<Rc<str>> = BTreeSet::new();
        let mut imports: Vec<Vec<String>> = Vec::new();
        for rel in files(root, is_script) {
            let Some(source) = read(root, &rel) else {
                continue;
            };
            let source = lists.with_imported(&rel, source);
            let rel: Rc<str> = rel.into();
            let found = calls(&source, false);
            if !found.tests.is_empty() {
                tested.push(rel.clone());
            }
            let unknown = |fills: &Rc<Open>| fills.iter().any(Option::is_none);
            if found.open.iter().chain(&found.suites_open).any(unknown) {
                open.insert(rel.clone());
            }
            let from = out.made.len();
            let of = found.tests.into_iter().zip(found.open);
            let of = of.zip(found.members).zip(found.places);
            for ((((title, _), open), member), place) in of {
                out.made.push(Made {
                    file: rel.clone(),
                    line: place.line,
                    test: None,
                    title,
                    open,
                    path: place.path,
                    loose: place.loose,
                    member,
                });
            }
            if let Some(of) = own.get(&*rel) {
                out.place(tests, of, from);
            }
            out.skippable.extend(found.skippable);
            let mut suites = Suites {
                written: found.groups.into_iter().collect(),
                ..Suites::default()
            };
            let empty = found.suites_empty.into_iter();
            for ((title, open), empty) in found.suites.into_iter().zip(found.suites_open).zip(empty)
            {
                match &title[..] {
                    [whole] => {
                        let whole = squeeze(whole);
                        if let Some(around) = empty {
                            out.empty.entry(whole.clone()).or_default().push(around);
                        }
                        suites.written.insert(whole.clone());
                        out.suites.insert(whole);
                    }
                    _ => {
                        let word = telling_word(&title);
                        if empty.is_some() {
                            let of = out.open_empty.entry(word.clone()).or_default();
                            of.push((title.clone(), open.clone(), rel.clone()));
                        }
                        let of = out.open_suites.entry(word.clone()).or_default();
                        of.push((title.clone(), open.clone(), rel.clone()));
                        let of = out.computed_suites.entry(word).or_default();
                        of.push(title.clone());
                        suites.computed.push((title, open));
                    }
                }
            }
            out.suites_of.insert(rel.clone(), suites);
            imports.push(found.imports);
            scripts.push(rel);
        }
        // Those that are made in a way that is not known.
        for &t in listed {
            if !out.of_test.contains_key(&t) {
                out.of_test.insert(t, out.made.len());
                out.made.push(Made::unread(&tests[t], t));
            }
        }
        for of in out.computed_suites.values_mut() {
            of.sort_unstable();
            of.dedup();
        }
        out.read_imports(&scripts, imports);
        out.sort();
        if !open.is_empty() {
            out.read_values(root, &scripts, tested, &open);
        }
        out.scripts = scripts.into_iter().collect();
        out
    }

    /// Finds the calls of the tests `of` a file among those from `from` on:
    /// by the line, and the title where that has several.
    fn place(&mut self, tests: &[TestCase], of: &[usize], from: usize) {
        let mut by_line: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, made) in self.made.iter().enumerate().skip(from) {
            by_line.entry(made.line).or_default().push(i);
        }
        let mut left = Vec::new();
        for &t in of {
            let at = by_line.get_mut(&tests[t].line);
            let Some(there) = at.filter(|a| !a.is_empty()) else {
                left.push(t);
                continue;
            };
            let name = squeeze(&tests[t].name);
            let is = |&i: &usize| self.made[i].title().as_ref() == Some(&name);
            let at = there.iter().position(is).unwrap_or(0);
            let i = there.remove(at);
            self.made[i].test = Some(t);
            self.of_test.insert(t, i);
        }
        if left.is_empty() {
            return;
        }
        // A call that begins on another line than the test does.
        let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, made) in self.made.iter().enumerate().skip(from).rev() {
            if let (None, Some(title)) = (made.test, made.title()) {
                by_title.entry(title).or_default().push(i);
            }
        }
        for t in left {
            let of = by_title.get_mut(&squeeze(&tests[t].name));
            if let Some(i) = of.and_then(Vec::pop) {
                self.made[i].test = Some(t);
                self.of_test.insert(t, i);
            }
        }
    }

    fn read_imports(&mut self, scripts: &[Rc<str>], imports: Vec<Vec<String>>) {
        // Files by the name that an import has for them.
        let mut by_stem: HashMap<&str, Vec<&Rc<str>>> = HashMap::new();
        for rel in scripts {
            by_stem.entry(stem(rel)).or_default().push(rel);
        }
        for (rel, imports) in scripts.iter().zip(imports) {
            let of: BTreeSet<&Rc<str>> = imports
                .iter()
                .filter_map(|i| by_stem.get(stem(i)))
                .flatten()
                .copied()
                .filter(|i| *i != rel)
                .take(64)
                .collect();
            for i in &of {
                let by = self.importers.entry((*i).clone()).or_default();
                by.push(rel.clone());
            }
            let of = of.into_iter().cloned().collect();
            self.imports.insert(rel.clone(), of);
        }
    }

    /// Sorts the calls by what their results are looked up by.
    fn sort(&mut self) {
        // The same loop over the same list has the same values.
        type Key<'a> = (&'a Title, &'a Rc<str>, bool, Vec<usize>, &'a Flow);
        fn key(c: &Made) -> Key<'_> {
            let place = |f: &Fill| f.as_ref().map_or(0, |f| Rc::as_ptr(f) as usize);
            let open = c.open.iter().map(place).collect();
            (&c.title, &c.file, c.member, open, &c.open.flow)
        }
        let mut computed: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, made) in self.made.iter().enumerate() {
            let Some(title) = made.title() else {
                let word = telling_word(&made.title);
                computed.entry(word).or_default().push(i);
                continue;
            };
            match made.whole() {
                Some(whole) => {
                    if let [.., _, last] = &made.path[..]
                        && let Level::Of(last, _) = &**last
                    {
                        let inner = format!("{} {title}", squeeze(&last[0]));
                        self.inner.entry(inner).or_default().push(i);
                    }
                    self.whole.entry(whole).or_default().push(i);
                }
                None => self.anywhere.entry(title.clone()).or_default().push(i),
            }
            self.titled.insert((title.clone(), made.file.clone()));
            self.written.entry(title).or_default().push(i);
        }
        self.lengths = self.anywhere.keys().map(String::len).collect();
        for (word, mut of) in computed {
            of.sort_by(|&a, &b| key(&self.made[a]).cmp(&key(&self.made[b])));
            // Those with one title, and of them those with the same values.
            let mut alike: Vec<Vec<Vec<usize>>> = Vec::new();
            for i in of {
                match alike.last_mut() {
                    Some(last) if self.made[last[0][0]].title == self.made[i].title => {
                        let same = last.last_mut().expect("never empty");
                        if key(&self.made[same[0]]) == key(&self.made[i]) {
                            same.push(i);
                        } else {
                            last.push(vec![i]);
                        }
                    }
                    _ => alike.push(vec![vec![i]]),
                }
            }
            let alike = alike.into_iter().map(|of| {
                let one = |of: &Vec<usize>| {
                    let made = &self.made[of[0]];
                    Computed {
                        title: made.title.clone(),
                        open: made.open.clone(),
                        file: made.file.clone(),
                        member: made.member,
                    }
                };
                Alike {
                    of: of.clone(),
                    ..Alike::new(of.iter().map(one).collect())
                }
            });
            let alike = alike.collect();
            self.computed.insert(word, alike);
        }
    }

    fn read_values(
        &mut self,
        root: &Path,
        scripts: &[Rc<str>],
        tested: Vec<Rc<str>>,
        open: &BTreeSet<Rc<str>>,
    ) {
        /// In more files than these, it does not matter which they are.
        const MOST: usize = 8;
        let mut values: HashMap<String, Sources> = HashMap::new();
        let mut add = |value: &str, rel: &Rc<str>| {
            let value = squeeze(value);
            if value.is_empty() {
                return;
            }
            let of = values.entry(value).or_default();
            if of.files.last() == Some(rel) {
                return;
            }
            match of.files.len() < MOST {
                true => of.files.push(rel.clone()),
                false => of.more = true,
            }
        };
        let mut texts: HashMap<Rc<str>, Vec<Title>> = HashMap::new();
        let mut reads: HashMap<Rc<str>, (Vec<String>, Vec<String>)> = HashMap::new();
        let mut needed: HashMap<String, Vec<Rc<str>>> = HashMap::new();
        for rel in scripts {
            let Some(source) = read(root, rel) else {
                continue;
            };
            let found = calls(&source, true);
            for value in found.values.iter().chain(&found.names) {
                add(value, rel);
            }
            texts.insert(rel.clone(), found.made);
            if found.outside {
                self.outside.insert(rel.clone());
            }
            for path in found.needed {
                needed.entry(path).or_default().push(rel.clone());
            }
            reads.insert(rel.clone(), (found.data, found.folders));
        }
        for from in self.with_imports(open.iter().cloned()) {
            let mut of: ByWord<Title> = HashMap::new();
            for title in texts.remove(&from).into_iter().flatten() {
                of.entry(telling_word(&title)).or_default().push(title);
            }
            self.texts.insert(from, of);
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
        self.root = root.to_path_buf();
        self.all_data = files(root, is_data);
        for rel in self.all_data.clone() {
            needed.remove(&rel);
            for (i, _) in rel.match_indices('/') {
                needed.remove(&rel[i + 1..]);
            }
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
        // A file that is made by the run, or that Git ignores.
        self.outside.extend(needed.into_values().flatten());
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

    /// `file` and those that it imports or, with `callers`, that import it.
    fn near(&self, file: &Rc<str>, callers: bool) -> Near {
        /// More files than these are not told apart.
        const MOST: usize = 256;
        let (known, next) = match callers {
            true => (&self.callers, &self.importers),
            false => (&self.imported, &self.imports),
        };
        if let Some(near) = known.borrow().get(file) {
            return near.clone();
        }
        let mut out: HashSet<Rc<str>> = [file.clone()].into();
        let mut left = vec![file.clone()];
        while let Some(f) = left.pop() {
            for f in next.get(&f).into_iter().flatten() {
                if out.len() <= MOST && out.insert(f.clone()) {
                    left.push(f.clone());
                }
            }
        }
        let near = (out.len() <= MOST).then(|| Rc::new(out));
        known.borrow_mut().insert(file.clone(), near.clone());
        near
    }

    /// Whether a value in `from` can be one that no file of the project shows.
    fn can_be_any(&self, flow: &Flow, from: &Rc<str>) -> bool {
        if *flow == Flow::default() {
            return false;
        }
        let key = (from.clone(), flow.clone());
        if let Some(&is) = self.flows.borrow().get(&key) {
            return is;
        }
        let mut seen: HashSet<(Rc<str>, String)> = HashSet::new();
        let mut left = vec![(from.clone(), flow.clone())];
        let mut functions: HashSet<(Rc<str>, String)> = HashSet::new();
        let mut objects: BTreeSet<Rc<str>> = BTreeSet::new();
        let (mut needed, mut called) = (BTreeSet::new(), BTreeSet::new());
        let (mut is, mut reads) = (false, false);
        while let Some((file, flow)) = left.pop().filter(|_| !is) {
            is = flow.outside || flow.unknown && self.is_from_outside(&file);
            // The path can be given to a function of another file.
            reads |= flow.reads;
            needed.extend(flow.needed);
            called.extend(flow.called);
            for (module, name) in flow.imports {
                let near = self.imports.get(&file).into_iter().flatten();
                let of: Vec<Rc<str>> = near.filter(|f| stem(f) == stem(&module)).cloned().collect();
                // A package.
                is |= of.is_empty() && is_outside(&module);
                reads |= of.is_empty();
                for f in of {
                    if !seen.insert((f.clone(), name.clone())) {
                        continue;
                    }
                    let exports = self.exports_of(&f);
                    objects.insert(f.clone());
                    let found = exports.names.get(&name);
                    match found.or_else(|| exports.names.get("default")) {
                        Some(flow) => left.push((f, flow.clone())),
                        None if exports.passed_on.is_empty() => is |= self.is_from_outside(&f),
                        None => {
                            let of = exports.passed_on.iter();
                            let imports = of.map(|m| (m.clone(), name.clone())).collect();
                            let flow = Flow {
                                imports,
                                ..Flow::default()
                            };
                            left.push((f, flow));
                        }
                    }
                }
            }
            // The functions of the objects that it takes from other files.
            if left.is_empty() && !is {
                for f in &objects {
                    let exports = self.exports_of(f);
                    for (name, flow) in &exports.functions {
                        if called.contains(name) && functions.insert((f.clone(), name.clone())) {
                            left.push((f.clone(), flow.clone()));
                        }
                    }
                }
            }
        }
        is |= reads && needed.iter().any(|p| self.is_absent(p));
        self.flows.borrow_mut().insert(key, is);
        is
    }

    /// Whether no data file of the project has a path that ends so: the run
    /// makes it, or Git ignores it.
    fn is_absent(&self, path: &str) -> bool {
        let mut known = self.is_absent.borrow_mut();
        *known.entry(path.to_string()).or_insert_with(|| {
            let is = |f: &String| {
                f.strip_suffix(path)
                    .is_some_and(|above| above.is_empty() || above.ends_with('/'))
            };
            !self.all_data.iter().any(is)
        })
    }

    fn exports_of(&self, file: &Rc<str>) -> Rc<Exports> {
        if let Some(known) = self.exports.borrow().get(file) {
            return known.clone();
        }
        let source = read(&self.root, file).unwrap_or_default();
        let out = Rc::new(Flows::new(&tokens(&source)).exports());
        self.exports.borrow_mut().insert(file.clone(), out.clone());
        out
    }

    /// Whether anything in `file`, or in what it imports, has values that no
    /// file of the project shows.
    fn is_from_outside(&self, file: &Rc<str>) -> bool {
        if self.outside.is_empty() {
            return false;
        }
        if let Some(&is) = self.from_outside.borrow().get(file) {
            return is;
        }
        let near = self.near(file, false);
        let is = near.is_none_or(|n| n.iter().any(|f| self.outside.contains(f)));
        self.from_outside.borrow_mut().insert(file.clone(), is);
        is
    }

    /// Whether `value` is written where a title of `from` can take it from,
    /// and in which data file. `name` is the whole title: a test that has it
    /// written is no source of it for a file that has nothing to do with it.
    fn is_value(&self, value: &str, name: &str, from: &Rc<str>) -> Option<Option<Rc<str>>> {
        let of = self.values.get(value)?;
        let mut data = None;
        for f in &of.files {
            if self.data.contains(f) {
                data = data.or(Some(f));
                continue;
            }
            let has = |near: Near, f: &Rc<str>| near.is_none_or(|n| n.contains(f));
            if !self.titled.contains(&(name.to_string(), f.clone()))
                || has(self.near(from, false), f)
                || has(self.near(from, true), f)
            {
                return Some(None);
            }
        }
        match data {
            Some(data) => Some(Some(data.clone())),
            None => of.more.then_some(None),
        }
    }

    /// Whether a suite at `path` that can be skipped as a whole can have a test
    /// called `title`. `None` if the source has no such suite.
    pub fn hides(&self, path: &[String], title: &str) -> Option<bool> {
        let fits = |level: &Rc<Level>, name: &String| match &**level {
            Level::Of(title, _) => fits_pattern(name, title),
            Level::Any => true,
        };
        let is_there = |of: &&Vec<Rc<Level>>| {
            let is_open = of.iter().any(|l| matches!(**l, Level::Any));
            let ends = of.last().zip(path.last()).is_some_and(|(l, p)| fits(l, p));
            let all = || of.len() == path.len() && of.iter().zip(path).all(|(l, p)| fits(l, p));
            ends && (is_open || all())
        };
        let of: Vec<_> = self.skippable.iter().filter(is_there).collect();
        let is_in = |l: &Rc<Level>| {
            of.iter()
                .any(|of| of.last().is_some_and(|s| Rc::ptr_eq(s, l)))
        };
        // The tests of a function can be in any suite.
        let mut held = self
            .made
            .iter()
            .filter(|m| m.loose || m.path.iter().any(is_in));
        let like = |m: &Made| m.title.is_empty() || fits_pattern(title, &m.title);
        let has = || held.any(|m| m.title().map_or_else(|| like(m), |t| t == title));
        (!of.is_empty()).then(has)
    }

    /// Whether some suite of the project can be called `title`.
    pub fn describes(&self, title: &str) -> bool {
        self.suites.contains(title)
            || near(&self.computed_suites, title)
                .any(|s| letters(s) < TELLING || fits_pattern(title, s))
    }

    /// Whether a suite can have made a result of this title.
    pub fn is_suite(&self, title: &str) -> bool {
        self.suites.contains(title)
            || near(&self.open_suites, title)
                .take(MOST_MADE)
                .any(|(of, open, file)| self.can_be(of, open, file, title).is_some())
    }

    /// Whether a suite in `around` that has no test can have made a result of
    /// this title: node reports it like a test.
    pub fn can_be_empty(&self, title: &str, around: &[String]) -> bool {
        let written = self.empty.get(title).into_iter().flatten();
        written.into_iter().any(|at| {
            at.as_ref().is_none_or(|at| {
                at.iter()
                    .eq(around.iter().map(|s| squeeze(s)).collect::<Vec<_>>().iter())
            })
        }) || near(&self.open_empty, title)
            .take(MOST_MADE)
            .any(|(of, open, file)| self.can_be(of, open, file, title).is_some())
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
        let written = self.written.get(name).into_iter().flatten();
        written
            .map(|&i| &self.made[i])
            .any(|m| m.test.is_none() && of(&m.file))
            || near(&self.computed, name)
                .flat_map(|a| a.like(&[name]))
                .filter(|c| !c.member && of(&c.file))
                .any(|c| is_filled(name, &c.title, &c.open, &mut |_| true))
    }

    /// Whether a test that is not in the list, or one of another file than
    /// `file` with a computed title, can be called `name`.
    pub fn is_elsewhere(&self, name: &str, file: &str) -> bool {
        let written = self.written.get(name).into_iter().flatten();
        written
            .map(|&i| &self.made[i])
            .any(|m| m.test.is_none() && *m.file != *file)
            || near(&self.computed, name)
                .flat_map(|a| a.like(&[name]))
                .filter(|c| *c.file != *file)
                .any(|c| self.can_be(&c.title, &c.open, &c.file, name).is_some())
    }

    /// Whether a call whose title is put together when it runs, as in a loop,
    /// can have a result of this title in these suites, or in any (`None`).
    /// One in a function with a name is left out: that is mostly the wrapper
    /// which was given the title (`const itDb = (n, f) => it(n, f)`). So is
    /// what `is_out` names.
    pub fn can_loop(
        &self,
        title: &str,
        suites: Option<&[String]>,
        is_out: impl Fn(&Made) -> bool,
    ) -> bool {
        let title = squeeze(title);
        let (mut text, mut cuts) = (String::new(), Vec::new());
        for suite in suites.into_iter().flatten() {
            text += &squeeze(suite);
            text.push(' ');
            cuts.push(text.len());
        }
        let reading = Reading {
            title: suites.map(|_| text.len()),
            text: text + &title,
            cuts,
            free: suites.is_none(),
        };
        near(&self.computed, &title)
            .flat_map(|alike| alike.at(&[&title]).flat_map(|i| &alike.of[i]))
            .map(|&i| &self.made[i])
            .filter(|m| !m.loose && !is_out(m))
            .take(MOST_MADE)
            .any(|m| self.can_make(m, &reading).is_some())
    }

    /// The calls that can have made a result which reads as one of these,
    /// and the data file that the title of each can be from. `is_there` says
    /// whether a call can have made something in the file of the result.
    pub fn makers(
        &self,
        readings: &[Reading],
        is_there: &dyn Fn(usize, &Made) -> bool,
    ) -> BTreeMap<usize, Option<Rc<str>>> {
        let mut out: BTreeMap<usize, Option<Rc<str>>> = BTreeMap::new();
        let mut looked = 0;
        let others = Cell::new(0);
        let is_enough = |i: &usize| self.made[*i].test.is_none() && others.get() >= MOST_OTHERS;
        for reading in readings {
            let text = reading.text.as_str();
            let mut ids: Vec<&[usize]> = Vec::new();
            let mut starts: Vec<usize> = match reading.title {
                Some(at) => vec![at],
                None => reading.cuts.clone(),
            };
            if reading.title.is_none() {
                starts.insert(0, 0);
            }
            if reading.free {
                ids.extend(self.written.get(text).map(Vec::as_slice));
            } else {
                ids.extend(self.whole.get(text).map(Vec::as_slice));
                let any = starts.iter().map(|&i| &text[i..]);
                let any = any.filter(|t| self.lengths.contains(&t.len()));
                let any = any.filter_map(|t| self.anywhere.get(t));
                ids.extend(any.map(Vec::as_slice));
            }
            let ends: Vec<&str> = match reading.title {
                Some(at) => vec![&text[at..]],
                None => vec![text],
            };
            // Where the title is known, the calls of a file that are alike
            // are looked at once: thousands of them can be in it.
            let whole = reading.free || reading.title.is_some();
            let mut computed = Vec::new();
            for alike in near(&self.computed, ends[0]) {
                let is = |i: &usize| {
                    let c = &alike.all[*i];
                    !whole
                        || alike.of[*i].iter().all(is_enough)
                        || self.can_be(&c.title, &c.open, &c.file, ends[0]).is_some()
                };
                let of = alike.at(&ends).filter(is).map(|i| alike.of[i].as_slice());
                computed.push(of);
            }
            // Read as they are asked for: it is over long before all of a
            // thousand calls were looked at.
            let ids = ids.into_iter().chain(computed.into_iter().flatten());
            for &i in ids.flatten() {
                let made = &self.made[i];
                if is_enough(&i) {
                    looked += 1;
                    if looked > MOST_MADE {
                        return out;
                    }
                    continue;
                }
                if out.contains_key(&i) || !is_there(i, made) {
                    continue;
                }
                looked += 1;
                if looked > MOST_MADE {
                    out.insert(i, None);
                    return out;
                }
                if let Some(data) = self.can_make(made, reading) {
                    others.set(others.get() + usize::from(made.test.is_none()));
                    out.insert(i, data);
                }
            }
        }
        out
    }

    /// The tests of the list that can have one of these names, going by what
    /// is written of their titles: the rest is not known.
    pub fn unread<'n>(&self, names: impl Iterator<Item = &'n str>) -> BTreeSet<usize> {
        let mut by_title: HashMap<&[String], Vec<usize>> = HashMap::new();
        for (&t, &i) in &self.of_test {
            let made = &self.made[i];
            if made.open.iter().any(Option::is_none) {
                by_title.entry(&made.title).or_default().push(t);
            }
        }
        if by_title.is_empty() {
            return BTreeSet::new();
        }
        let mut out = BTreeSet::new();
        for name in names.collect::<BTreeSet<_>>() {
            by_title.retain(|title, tests| {
                let start = &mut std::iter::once(0);
                let unknown = vec![None; title.len() - 1];
                let is = is_filled_from(start, name, title, &unknown, &mut |_| true);
                if is {
                    out.extend(tests.iter());
                }
                !is
            });
        }
        out
    }

    /// Whether the title of the test `t` of the list is put together when it
    /// runs.
    pub fn is_computed(&self, t: usize) -> bool {
        let made = self.of_test.get(&t).map(|&i| &self.made[i]);
        made.is_some_and(|m| m.title.len() > 1)
    }

    /// What the source does not say of the whole name of the test `t` of the
    /// list, for people.
    pub fn unwritten(&self, t: usize) -> Option<&'static str> {
        let made = &self.made[*self.of_test.get(&t)?];
        if made.title.len() > 1 {
            return Some("its title is put together when it runs");
        }
        let is_open = |level: &Rc<Level>| match &**level {
            Level::Any => true,
            Level::Of(title, _) => title.len() > 1,
        };
        (made.loose || made.path.iter().any(is_open))
            .then_some("the title of a suite around it is put together when it runs")
    }

    /// Whether a result with these suites and this title, as one text, can
    /// be of the test `t`, going by what is written of its title.
    pub fn ends_like(&self, t: usize, text: &str) -> bool {
        let Some(&i) = self.of_test.get(&t) else {
            return true;
        };
        let title = &self.made[i].title;
        if let [whole] = &title[..] {
            return text.ends_with(squeeze(whole).as_str());
        }
        // One that is open can take the spaces around it, too.
        if !title.iter().all(|p| text.contains(p.trim()))
            || !title.last().is_some_and(|p| text.ends_with(p.trim()))
        {
            return false;
        }
        let unknown = vec![None; title.len() - 1];
        let title: Title = title.iter().map(|p| p.trim().to_string()).collect();
        let inside = text.match_indices(' ').map(|(i, _)| i + 1);
        let starts = &mut std::iter::once(0).chain(inside);
        is_filled_from(starts, text, &title, &unknown, &mut |_| true)
    }

    /// Whether a test that is declared in `file` can run in one of `files`.
    pub fn is_from(&self, file: &str, files: &HashSet<&str>) -> bool {
        files.contains(file)
            || self
                .near(&file.into(), true)
                .is_none_or(|near| near.iter().any(|f| files.contains(&**f)))
    }

    /// Whether a call can have made a test in one of `files`: it is there, or
    /// in a function that one of them can call.
    pub fn is_run_in(&self, made: &Made, files: &HashSet<&str>) -> bool {
        files.contains(&*made.file)
            || made.loose
                && self
                    .near(&made.file, true)
                    .is_none_or(|near| near.iter().any(|f| files.contains(&**f)))
    }

    /// Those in more than one suite of which `suite` is the innermost.
    pub fn in_suite(&self, suite: &str, title: &str) -> &[usize] {
        let of = self.inner.get(&format!("{suite} {title}"));
        of.map_or(&[], Vec::as_slice)
    }

    /// Those that are not in the list and have this title, whatever they are
    /// in.
    pub fn others(&self, title: &str) -> impl Iterator<Item = &Made> {
        let of = self.written.get(title).into_iter().flatten();
        let of = of.map(|&i| &self.made[i]).take(MOST_MADE);
        of.filter(|m| m.test.is_none())
    }

    /// The titles around a call, as far as they are written.
    pub fn is_in(&self, made: &Made, suite: &str) -> bool {
        made.path.iter().any(|l| match &**l {
            Level::Of(title, _) => title.len() > 1 || squeeze(&title[0]) == suite,
            Level::Any => true,
        })
    }

    /// The whole names that a call can have in a report, where its suites
    /// are written.
    pub fn whole_name(&self, i: usize) -> Option<String> {
        let made = &self.made[i];
        made.whole().filter(|_| !made.path.is_empty())
    }

    /// Whether a call can have made the result, going by its title and what
    /// is around it.
    fn can_make(&self, made: &Made, reading: &Reading) -> Option<Option<Rc<str>>> {
        let text = reading.text.as_str();
        let can_be =
            |title: &Title, open: &Rc<Open>, name: &str| self.can_be(title, open, &made.file, name);
        if reading.free {
            return can_be(&made.title, &made.open, text);
        }
        let mut at: BTreeSet<usize> = [0].into();
        for level in &made.path {
            let mut next = BTreeSet::new();
            for &from in &at {
                let ends = reading.cuts.iter().filter(|&&c| c > from);
                if let Level::Any = &**level {
                    next.insert(from);
                    let around = |c: usize| text[from..c].trim_end();
                    let ends = ends.filter(|&&c| self.can_be_around(made, around(c), reading));
                    next.extend(ends);
                } else if let Level::Of(title, open) = &**level {
                    let is = |c: usize| can_be(title, open, text[from..c].trim_end()).is_some();
                    next.extend(ends.filter(|&&c| is(c)));
                }
            }
            at = next;
        }
        let at = at.into_iter();
        at.filter(|at| reading.title.is_none_or(|t| t == *at))
            .find_map(|at| can_be(&made.title, &made.open, &text[at..]))
    }

    /// Whether these can be the titles of the suites around a call of the
    /// function that `made` is in: a file that can call it has them.
    fn can_be_around(&self, made: &Made, suites: &str, reading: &Reading) -> bool {
        let Some(files) = (match made.loose {
            true => self.near(&made.file, true),
            false => Some(Rc::new([made.file.clone()].into())),
        }) else {
            return true;
        };
        let words: Vec<usize> = std::iter::once(0)
            .chain(suites.match_indices(' ').map(|(i, _)| i + 1))
            .collect();
        if words.len() > 24 || reading.cuts.is_empty() {
            return true;
        }
        files.iter().any(|f| {
            let Some(of) = self.suites_of.get(f) else {
                return false;
            };
            let is = |s: &str| {
                of.written.contains(s)
                    || of
                        .computed
                        .iter()
                        .take(64)
                        .any(|(title, open)| self.can_be(title, open, f, s).is_some())
            };
            let mut at: BTreeSet<usize> = [0].into();
            for (n, &from) in words.iter().enumerate() {
                if !at.contains(&from) {
                    continue;
                }
                let ends = words[n + 1..].iter().map(|w| w - 1);
                for end in ends.chain([suites.len()]) {
                    if is(&suites[from..end]) {
                        at.insert(end + 1);
                    }
                }
            }
            at.contains(&(suites.len() + 1))
        })
    }

    /// Whether a title of the file `from` can turn out as `name`, and with
    /// what data file. Only the values that the source gives to an open part
    /// can stand there. Where it does not say them, the title has to be
    /// specific, or what it is made of to be found somewhere.
    fn can_be(
        &self,
        title: &[String],
        open: &Open,
        from: &Rc<str>,
        name: &str,
    ) -> Option<Option<Rc<str>>> {
        if let [whole] = title {
            return (squeeze(whole) == name).then_some(None);
        }
        let is_filled =
            || is_filled_from(&mut std::iter::once(0), name, title, open, &mut |_| true);
        if open.is_empty() || open.iter().any(Option::is_some) {
            if !is_filled() {
                return None;
            }
            if open.iter().all(Option::is_some) {
                return Some(None);
            }
        }
        // A thousand calls of one file can have this title one after another.
        // What it is made of is the same for all that do not say their values.
        let mut last = self.last_written.borrow_mut();
        let known = last
            .as_ref()
            .filter(|(n, t, f, _)| **n == *name && t[..] == *title && f == from);
        let written = match known {
            Some((.., written)) => written.clone(),
            None => {
                let written = if !is_filled() {
                    Written::Unfit
                } else if is_specific(title, name) {
                    Written::Found(None)
                } else {
                    let data = self.written_as(title, from, name);
                    data.map_or(Written::Nowhere, Written::Found)
                };
                *last = Some((name.into(), title.to_vec(), from.clone(), written.clone()));
                written
            }
        };
        match written {
            Written::Unfit => None,
            Written::Found(data) => Some(data),
            Written::Nowhere => self.is_any(open, from).then_some(None),
        }
    }

    /// [`Titles::can_be_any`], asked once for each call.
    fn is_any(&self, open: &Open, from: &Rc<str>) -> bool {
        let of = |from: &Rc<str>| self.can_be_any(&open.flow, from);
        let (file, is) = open.any.get_or_init(|| (from.clone(), of(from)));
        if file == from { *is } else { of(from) }
    }

    /// Whether what the open parts of `title` are in `name` is written where
    /// a title of the file `from` can take it from, and in what data file.
    fn written_as(&self, title: &[String], from: &Rc<str>, name: &str) -> Option<Option<Rc<str>>> {
        let [first, .., last] = title else {
            return None;
        };
        self.of_values(title, name, name, from).or_else(|| {
            // `test(titleOf(row))`: a text that the file, or one that it
            // imports, puts together.
            let value = name
                .strip_prefix(first.as_str())?
                .strip_suffix(last.as_str())?;
            let imported = self.imports.get(from).into_iter().flatten();
            let texts = std::iter::once(from)
                .chain(imported)
                .filter_map(|f| self.texts.get(f));
            texts.flat_map(|of| near(of, value)).find_map(|made| {
                if is_specific(made, value) && fits_pattern(value, made) {
                    Some(None)
                } else {
                    self.of_values(made, value, name, from)
                }
            })
        })
    }

    /// Whether what stands between the parts of `title` in `text`, which is
    /// `name` or in it, is written somewhere, piece by piece.
    fn of_values(
        &self,
        title: &[String],
        text: &str,
        name: &str,
        from: &Rc<str>,
    ) -> Option<Option<Rc<str>>> {
        let [first, middle @ .., last] = title else {
            return None;
        };
        let mut rest = text
            .strip_prefix(first.as_str())?
            .strip_suffix(last.as_str())?;
        let mut data = None;
        for part in middle.iter().filter(|p| !p.trim().is_empty()) {
            let (value, after) = rest.split_once(part.as_str())?;
            data = data.or(self.is_value(value.trim(), name, from)?);
            rest = after;
        }
        Some(data.or(self.is_value(rest.trim(), name, from)?))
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

    /// The source of `file` with the lists, texts and objects of texts that
    /// it imports written behind it, as if they were its own.
    fn with_imported(&self, file: &str, mut source: String) -> String {
        static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r#"\bimport\s+(?:([\w$]+)\s*,?\s*)?(?:\{([^{}]*)\}|\*\s*as\s+([\w$]+))?\s*from\s*["'](\.[^"'\n]*)["']"#,
            )
        });
        static REQUIRE: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r#"\b(?:const|let|var)\s*(?:\{([^{}]*)\}|([\w$]+))\s*=\s*require\(\s*["'](\.[^"'\n]*)["']\s*\)"#,
            )
        });
        let mut more = String::new();
        let mut add = |here: &str, value: &str| {
            if more.len() + value.len() < MOST_LISTS {
                more += &format!("\n;const {here} = {value};");
            }
        };
        let mut read = |path: &str, whole: Option<&str>, one: Option<&str>, names: &str| {
            let paths = beside(file, path);
            let Some(all) = paths.into_iter().find_map(|p| self.of(p)) else {
                return;
            };
            if let (Some(here), Some(value)) = (one, all.get("default")) {
                add(here, value);
            } else if let Some(here) = whole.or(one.filter(|_| whole.is_none())) {
                // `import T from` a module without a default holds nothing.
                let named = all.iter().filter(|(name, _)| *name != "default");
                let mut named: Vec<String> = named
                    .map(|(name, value)| format!("{name}: {value}"))
                    .collect();
                named.sort_unstable();
                if whole.is_some() {
                    add(here, &format!("{{{}}}", named.join(", ")));
                }
            }
            for name in names.split(',') {
                // `a`, `a as b`, `a: b`.
                let mut words = name
                    .split(|c: char| c.is_whitespace() || c == ':')
                    .filter(|w| !w.is_empty() && *w != "as");
                let Some(name) = words.next() else { continue };
                let here = words.next().unwrap_or(name);
                if let Some(value) = all.get(name) {
                    add(here, value);
                }
            }
        };
        let text = |m: Option<regex::Match<'_>>| m.map(|m| m.as_str().to_string());
        for c in IMPORT.captures_iter(&source) {
            let (one, names, whole) = (text(c.get(1)), text(c.get(2)), text(c.get(3)));
            let names = names.unwrap_or_default();
            read(&c[4], whole.as_deref(), one.as_deref(), &names);
        }
        for c in REQUIRE.captures_iter(&source) {
            let (names, whole) = (text(c.get(1)), text(c.get(2)));
            let names = names.unwrap_or_default();
            read(&c[3], whole.as_deref(), None, &names);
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

/// What a file can give to others that is a text, or a list or an object with
/// nothing but strings and numbers, and that nothing in the file changes.
/// `default` is what it exports without a name.
fn exported(text: &str) -> HashMap<String, Rc<str>> {
    if !text.contains("export") {
        return HashMap::new();
    }
    let tokens = tokens(text);
    let mut values = Values::new(text);
    for i in 0..tokens.len() {
        values.set_at(&tokens, i);
    }
    values.read_names(&tokens);
    let rows = Rows::new(&tokens, &values);
    // `export { rows as name }` is another one.
    let renamed: HashSet<&str> = tokens
        .windows(2)
        .filter_map(|w| match w {
            [Token::Word("as"), Token::Word(name)] => Some(*name),
            _ => None,
        })
        .collect();
    let lists: HashMap<&str, String> = rows
        .whole_lists()
        .filter_map(|(name, list)| Some((name, as_source(list)?)))
        .collect();
    let source = |value: &_| source_of(value, &values, &lists);
    let names = values.set.keys().filter(|n| !renamed.contains(*n));
    let mut out: HashMap<String, Rc<str>> = names
        .filter_map(|n| Some((n.to_string(), source(&[Token::Word(n)])?.into())))
        .collect();
    let mut add = |name: &str, value: Option<String>| match value {
        Some(value) => drop(out.insert(name.to_string(), value.into())),
        None => drop(out.remove(name)),
    };
    for (i, t) in tokens.iter().enumerate() {
        let rest = &tokens[i + 1..];
        let value = |n: usize| {
            let value = &rest[n.min(rest.len())..];
            value_end(value).map(|end| &value[..end])
        };
        match (t, rest) {
            (Token::Word("export"), [Token::Word("default"), ..]) => {
                add("default", value(1).and_then(source));
            }
            // `module.exports = { a, b: "c" }`, `exports.a = "b"`.
            (
                Token::Word("module"),
                [
                    Token::Sign('.'),
                    Token::Word("exports"),
                    Token::Sign('='),
                    ..,
                ],
            ) => {
                let Some([Token::Sign('{'), inner @ .., Token::Sign('}')]) = value(3) else {
                    continue;
                };
                for part in split_at(inner, ',') {
                    match part {
                        [Token::Word(name)] => add(name, source(part)),
                        [Token::Word(name), Token::Sign(':'), v @ ..] => add(name, source(v)),
                        _ => {}
                    }
                }
            }
            (
                Token::Word("exports"),
                [Token::Sign('.'), Token::Word(name), Token::Sign('='), ..],
            ) => add(name, value(3).and_then(source)),
            _ => {}
        }
    }
    out
}

/// The source of a value: what a name holds, or what is written there.
fn source_of<'t>(
    value: &[Token<'t>],
    values: &Values<'_, 't>,
    lists: &HashMap<&str, String>,
) -> Option<String> {
    if let [Token::Word(name)] = value {
        if let Some(list) = lists.get(name) {
            return Some(list.clone());
        }
        let value = (*values.set.get(name)?)?;
        if value.first() == Some(&Token::Sign('{')) {
            let known = !values.changed.contains(name) && !values.is_in_reach(value);
            return known.then(|| as_source(until_as(value))).flatten();
        }
    }
    if matches!(value.first(), Some(Token::Sign('{' | '['))) {
        return as_source(until_as(value));
    }
    as_source(&[Token::Text(values.title_of(value, 0))])
}

/// `[1, 2] as const` without what comes behind the brackets.
fn until_as<'a, 't>(value: &'a [Token<'t>]) -> &'a [Token<'t>] {
    match value.iter().rposition(|t| *t == Token::Word("as")) {
        Some(at) if value.get(at + 1) == Some(&Token::Word("const")) => &value[..at],
        _ => value,
    }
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
    open: Vec<Rc<Open>>,
    /// Whether each is called as a part of something: `t.test(…)`.
    members: Vec<bool>,
    /// Where each of them is, and the token that it begins with.
    places: Vec<Place>,
    starts: Vec<usize>,
    suites: Vec<Title>,
    suites_open: Vec<Rc<Open>>,
    /// Of those that can have no test in them, what is around them.
    suites_empty: Vec<Option<Option<Vec<String>>>>,
    /// Those that can be skipped as a whole, behind what is around them.
    skippable: Vec<Vec<Rc<Level>>>,
    /// The first text that a call around a test gets which is not known.
    groups: BTreeSet<String>,
    strings: Vec<String>,
    /// Those that are not the title of a call themselves.
    values: Vec<String>,
    /// Names that it declares, and keys of objects: `Object.keys(rows)`.
    names: Vec<String>,
    /// What its variables hold, where that can be told.
    known: HashMap<String, Title>,
    /// The modules that it imports.
    imports: Vec<String>,
    // The rest is only read on demand.
    /// Texts that it puts together, wherever it does.
    made: Vec<Title>,
    /// The ends of the paths of data that it reads, and of the folders that
    /// it lists.
    data: Vec<String>,
    folders: Vec<String>,
    /// Those of the paths that something is read from.
    needed: Vec<String>,
    /// It runs a command or asks the network, which can give it any text.
    outside: bool,
}

/// Where a call that makes a test stands.
#[derive(Default)]
struct Place {
    line: usize,
    /// What is around it, outermost first.
    path: Vec<Rc<Level>>,
    /// In a function that can be called from anywhere, another file too.
    loose: bool,
}

/// What is around a test.
enum Level {
    /// A suite, or a test with subtests, and what its open parts can be.
    Of(Title, Rc<Open>),
    /// A function that is called by its name, or that is given to one which
    /// is not known: whatever is around those calls, or nothing.
    Any,
}

/// What the variables of a file hold.
pub(super) struct Values<'a, 't> {
    /// The first value of each; `None` when it is given several.
    set: HashMap<&'t str, Option<&'a [Token<'t>]>>,
    /// Names that a function or a loop has for something of its own, and
    /// those of objects that change.
    pub bound: HashSet<&'t str>,
    changed: HashSet<&'t str>,
    /// Where each name is declared, bound or given another value, in order.
    made: HashMap<&'t str, Vec<usize>>,
    /// The members that are assigned, of whatever object; and whether a place
    /// in a list is, or a member that nobody knows.
    fields: HashSet<String>,
    places: bool,
    any_field: bool,
    /// The names in what the templates put in.
    inserted: HashSet<&'t str>,
    long: bool,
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
            bound: HashSet::new(),
            changed: HashSet::new(),
            made: HashMap::new(),
            fields: HashSet::new(),
            places: false,
            any_field: false,
            inserted: HashSet::new(),
            long: false,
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
        // What a module exports is written behind the source.
        if matches!(value, Some([Token::Word("require"), Token::Sign('('), ..])) {
            return Some(value);
        }
        self.set
            .entry(name)
            .and_modify(|v| *v = None)
            .or_insert(value);
        Some(value)
    }

    /// Finds the names that do not hold the same everywhere, and what the
    /// file changes.
    fn read_names(&mut self, tokens: &'a [Token<'t>]) {
        let word = |n: usize| match tokens.get(n) {
            Some(Token::Word(w)) => Some(*w),
            _ => None,
        };
        let declares = |at: usize| {
            let before = at.checked_sub(1).and_then(word);
            before.is_some_and(|w| matches!(w, "const" | "let" | "var"))
        };
        // How many patterns and parameters begin at each, less those that end.
        let mut bound = vec![0i64; tokens.len() + 1];
        let mut bind = |from: usize, to: usize| {
            bound[from] += 1;
            bound[to] -= 1;
        };
        let mut open: Vec<usize> = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            match t {
                Token::Sign('(' | '[' | '{') => open.push(i),
                Token::Sign(c @ (')' | ']' | '}')) => {
                    let from = open.pop().unwrap_or(i);
                    let head = from.checked_sub(1).and_then(word);
                    if *c == ')' && has_body(&tokens[i + 1..], head) {
                        bind(from, i);
                    } else if *c != ')' && declares(from) {
                        // `const { a } = b`, but a module is written behind.
                        let module = matches!(word(i + 2), Some("require"));
                        bind(if module { i } else { from }, i);
                    }
                }
                Token::Sign('\u{21d2}') => bind(i.saturating_sub(1), i),
                Token::Word("of" | "in") => {
                    let before = i.saturating_sub(1);
                    if declares(before) {
                        bind(before, i);
                    }
                }
                Token::Word(w) if declares(i) => self.made.entry(w).or_default().push(i),
                _ => {}
            }
        }
        let mut depth = 0;
        for (i, begins) in bound.into_iter().enumerate() {
            depth += begins;
            if let Some(name) = word(i).filter(|_| depth > 0) {
                self.bound.insert(name);
                self.made.entry(name).or_default().push(i);
            }
        }
        self.read_writes(tokens, true);
        for at in self.made.values_mut() {
            at.sort_unstable();
            at.dedup();
        }
    }

    /// Finds what is given another value: `a += b`, `o.a = b`, `o[0]++`,
    /// `[a] = b`, `Object.assign(o, b)`. `own`: these are the tokens of the
    /// file, not of what a template puts in.
    fn read_writes(&mut self, tokens: &[Token<'t>], own: bool) {
        let pairs = super::rows::pairs(tokens);
        let sign = |n: usize| match tokens.get(n) {
            Some(Token::Sign(c)) => Some(*c),
            _ => None,
        };
        for (i, t) in tokens.iter().enumerate() {
            match t {
                Token::Text(t) => {
                    for of in &t.inserted {
                        self.long |= of.len() > LONG;
                        if of.len() <= LONG {
                            let inner = super::titles::tokens(of);
                            self.inserted.extend(inner.iter().filter_map(|t| match t {
                                Token::Word(w) => Some(*w),
                                _ => None,
                            }));
                            self.read_writes(&inner, false);
                        }
                    }
                }
                Token::Sign('=') if sign(i + 1) != Some('=') => {
                    let mut end = i;
                    while end > 0 && sign(end - 1).is_some_and(|c| "+-*/%&|^?".contains(c)) {
                        end -= 1;
                    }
                    if end > 0 && !matches!(sign(end - 1), Some('=' | '!' | '<' | '>')) {
                        self.write((tokens, &pairs), end - 1, end < i, own);
                    }
                }
                Token::Sign(c @ ('+' | '-')) if sign(i + 1) == Some(*c) && i > 0 => {
                    self.write((tokens, &pairs), i - 1, true, own);
                }
                // `for (a of b)`.
                Token::Word("of") if i > 0 => self.write((tokens, &pairs), i - 1, false, own),
                Token::Word("assign" | "defineProperty" | "defineProperties" | "Reflect") => {
                    if let Some(Token::Word(w)) = tokens.get(i + 2) {
                        self.changed.insert(w);
                    }
                    self.any_field |= sign(i + 2) != Some('{');
                }
                Token::Word("splice" | "unshift" | "shift" | "copyWithin" | "reverse" | "sort") => {
                    let named = matches!(tokens.get(i.wrapping_sub(2)), Some(Token::Word(_)));
                    self.places |= sign(i + 1) == Some('(') && (named || sign(i - 2) == Some(']'));
                }
                _ => {}
            }
        }
    }

    /// Takes the value that ends at `at` for changed. `grows`: not for one
    /// that is written there.
    fn write(
        &mut self,
        (tokens, pairs): (&[Token<'t>], &[usize]),
        at: usize,
        grows: bool,
        own: bool,
    ) {
        /// No pattern is as long.
        const LONGEST: usize = 400;
        let word = |n: usize| match tokens.get(n) {
            Some(Token::Word(w)) => Some(*w),
            _ => None,
        };
        let is = |n: usize, c: char| tokens.get(n) == Some(&Token::Sign(c));
        let declares = |n: usize| matches!(word(n), Some("const" | "let" | "var"));
        let open = if is(at, ']') || is(at, '}') {
            pairs[at]
        } else {
            at
        };
        let before = open.checked_sub(1);
        let holds =
            is(at, ']') && before.is_some_and(|b| word(b).is_some() || is(b, ')') || is(b, ']'));
        if before.is_some_and(declares) || open >= tokens.len() {
            return;
        }
        if holds {
            // `row[0]`, `row["name"]`, and `row[key]`, which can be each.
            match &tokens[open + 1..at] {
                [Token::Text(t)] => drop(self.fields.insert(t.parts.concat())),
                [Token::Word(n)] if n.starts_with(|c: char| c.is_ascii_digit()) => {
                    self.places = true;
                }
                _ => self.any_field = true,
            }
        } else if at - open > LONGEST {
            (self.any_field, self.long) = (true, true);
            return;
        } else if open < at {
            for n in open + 1..at {
                if let (Some(w), true) = (word(n), !is(n + 1, '.') && !is(n + 1, ':')) {
                    self.write_name(w, own.then_some(n), is(n - 1, '.'), true);
                }
            }
            return;
        } else if let Some(w) = word(at) {
            self.write_name(
                w,
                own.then_some(at),
                before.is_some_and(|b| is(b, '.')),
                grows,
            );
        }
        // `T` of `T.a.b = …`.
        let mut root = at;
        loop {
            root = match () {
                () if is(root, ']') && pairs[root] > 0 => pairs[root] - 1,
                () if root > 1 && is(root - 1, '.') => root - 2,
                () => break,
            };
        }
        if root < at {
            self.changed.extend(word(root));
        }
    }

    fn write_name(&mut self, name: &'t str, at: Option<usize>, member: bool, grows: bool) {
        if member {
            self.fields.insert(name.to_string());
            return;
        }
        self.made.entry(name).or_default().extend(at);
        if grows && let Some(value) = self.set.get_mut(name) {
            *value = None;
        }
    }

    /// Whether `name`, which has a meaning from the token `at` on, has
    /// another one or another value somewhere in `from..=to`.
    pub fn is_remade(&self, name: &str, at: usize, (from, to): (usize, usize)) -> bool {
        self.made.get(name).is_some_and(|all| {
            let all = &all[all.partition_point(|&i| i < from)..];
            all.iter().take_while(|&&i| i <= to).any(|&i| i != at)
        })
    }

    /// How often `name` is given a meaning or a value before `at`.
    pub fn times_made(&self, name: &str, at: usize) -> usize {
        let all = self.made.get(name);
        all.map_or(0, |all| all.partition_point(|&i| i < at))
    }

    /// Whether the file may have changed what is at this step of a value.
    pub fn is_reached(&self, step: &Step<'_>) -> bool {
        self.any_field
            || match step {
                Step::Field(f) => self.fields.contains(&**f),
                Step::Place(_) => self.places,
            }
    }

    /// [`Self::is_reached`] for something in a list or an object.
    pub fn is_in_reach(&self, value: &[Token<'_>]) -> bool {
        self.any_field
            || value.windows(2).any(|w| match w {
                [Token::Word(k), Token::Sign(':')] => self.fields.contains(*k),
                [Token::Text(k), Token::Sign(':')] => self.fields.contains(&k.parts.concat()),
                [Token::Sign(_), Token::Sign('[')] => self.places,
                _ => false,
            })
    }

    /// Whether a template does something with `name` that is not read.
    pub fn is_inserted(&self, name: &str) -> bool {
        self.long || self.inserted.contains(name)
    }

    /// What is at the end of `of`, which begins with the name of a variable:
    /// `NAME`, `T.refunds`.
    pub fn held(&self, of: &Access<'t>, depth: usize) -> Option<Text<'t>> {
        if self.bound.contains(of.root) {
            return None;
        }
        self.held_outside(of, depth)
    }

    /// [`Self::held`] where no function or loop has the name for its own.
    pub fn held_outside(&self, of: &Access<'t>, depth: usize) -> Option<Text<'t>> {
        const DEEPEST: usize = 32;
        if depth > DEEPEST {
            return None;
        }
        if of.path.is_empty() {
            return self.constant(of.root, depth);
        }
        if self.changed.contains(of.root) || of.path.iter().any(|s| self.is_reached(s)) {
            return None;
        }
        let mut value: &[Token<'t>] = (*self.set.get(of.root)?)?;
        for step in &of.path {
            // `Object.freeze({…})`, `{…} as const`.
            if let [
                Token::Word("Object"),
                _,
                Token::Word("freeze"),
                Token::Sign('('),
                inner @ ..,
                Token::Sign(')'),
            ] = value
            {
                value = inner;
            }
            if let Some(at) = value.iter().rposition(|t| *t == Token::Word("as"))
                && value.get(at + 1) == Some(&Token::Word("const"))
            {
                value = &value[..at];
            }
            let inner = match (step, value) {
                (Step::Field(_), [Token::Sign('{'), inner @ .., Token::Sign('}')])
                | (Step::Place(_), [Token::Sign('['), inner @ .., Token::Sign(']')]) => inner,
                _ => return None,
            };
            let parts = split_at(inner, ',');
            // What `...more` brings is not known, nor what `[key]:` is.
            let field = matches!(step, Step::Field(_));
            let unknown = |p: &&[Token<'t>]| {
                let first = p.first();
                first == Some(&Token::Sign('.')) || field && first == Some(&Token::Sign('['))
            };
            if parts.iter().any(unknown) {
                return None;
            }
            value = match step {
                Step::Place(n) => parts.get(*n)?,
                Step::Field(name) => parts.into_iter().rev().find_map(|p| match p {
                    [Token::Word(w), Token::Sign(':'), v @ ..] if w == name => Some(v),
                    [Token::Text(t), Token::Sign(':'), v @ ..] => {
                        matches!(&t.parts[..], [w] if w == name).then_some(v)
                    }
                    [Token::Word(w)] if w == name => Some(p),
                    _ => None,
                })?,
            };
        }
        let text = self.title_of(value, depth + 1);
        (text.parts.len() == 1).then_some(text)
    }

    /// `text` with what the names in it hold, where that is written.
    fn resolved(&self, text: &Text<'t>, depth: usize) -> Text<'t> {
        let mut parts = text.parts.iter().cloned();
        let mut out = Text::whole(&parts.next().unwrap_or_default());
        for (part, of) in parts.zip(&text.open) {
            let known = of.as_ref().and_then(|of| self.held(of, depth));
            match known {
                Some(known) if out.parts.len() + known.parts.len() <= MOST_PARTS => {
                    let mut more = known.parts.into_iter();
                    let last = out.parts.last_mut().expect("never empty");
                    last.push_str(&more.next().unwrap_or_default());
                    out.parts.extend(more);
                    out.open.extend(known.open);
                    out.parts.last_mut().expect("never empty").push_str(&part);
                }
                _ => {
                    out.parts.push(part);
                    out.open.push(of.clone());
                }
            }
        }
        out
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
                [Token::Text(t)] if t.open.is_empty() || depth >= DEEPEST => t.clone(),
                [Token::Text(t)] => self.resolved(t, depth + 1),
                _ => {
                    let of = access(part);
                    let known = of.as_ref().filter(|_| depth < DEEPEST);
                    let known = known.and_then(|of| self.held(of, depth));
                    known.unwrap_or_else(|| Text::of(of))
                }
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

/// What a template puts in is read again for each one around it, up to this
/// length.
const LONG: usize = 1000;

/// Whether the brackets before `after` are the parameters of a function: `(a)
/// => …`, `run(a) {`, `(a): T => …`. `head` is the word before them.
fn has_body(after: &[Token<'_>], head: Option<&str>) -> bool {
    let named = head.is_some_and(|w| !matches!(w, "if" | "for" | "while" | "switch" | "with"));
    match after.first() {
        Some(Token::Sign('\u{21d2}')) => true,
        Some(Token::Sign('{')) => named,
        Some(Token::Sign(':')) => after
            .iter()
            .skip(1)
            .take(16)
            .take_while(|t| !matches!(t, Token::Sign(';' | ',' | ')' | '=')))
            .any(|t| matches!(t, Token::Sign('\u{21d2}' | '{'))),
        _ => false,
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

/// Reads the text of a file, leaving comments and regular expressions out.
pub(super) fn tokens(text: &str) -> Vec<Token<'_>> {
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
            '\\' => {
                let (c, len) = js_escape(&text[i + 1..]);
                while chars.next_if(|(at, _)| *at <= i + len).is_some() {}
                match c {
                    // Each reporter writes this in its own way.
                    Some(c) if c.is_control() && !c.is_whitespace() => {
                        out.parts.push(String::new());
                        out.open.push(None);
                    }
                    Some(c) => last.push(c),
                    None => {}
                }
            }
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
                let short = inserted.filter(|t| plain && t.len() < 100);
                let of = short.and_then(|t| access(&tokens(t)));
                out.inserted.extend(inserted.filter(|_| of.is_none()));
                out.open.push(of);
            }
            _ => last.push(c),
        }
    }
    (out, text.len())
}

/// White space as one space, also at the ends.
fn tidy(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for c in super::flat(part).chars() {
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
        inserted: Vec::new(),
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
    let (tokens, starts) = tokens_at(text);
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
                    if is_imported(&tokens, i) {
                        out.imports.push(whole.clone());
                    }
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
    values.read_names(&tokens);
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
    let mut opened: Vec<usize> = Vec::new();
    let pairs = super::rows::pairs(&tokens);
    while i < tokens.len() {
        // `(process.env.DB ? describe : describe.skip)("a", …)`.
        let (start, name) = match &tokens[i] {
            Token::Word(name) => (i, Some(*name)),
            Token::Sign('(') => {
                opened.push(i);
                i += 1;
                continue;
            }
            Token::Sign(')') => {
                let from = opened.pop().unwrap_or(i);
                let given = from
                    .checked_sub(1)
                    .is_some_and(|b| matches!(tokens[b], Token::Word(_) | Token::Sign(')')));
                let inner = &tokens[from..i];
                let next = matches!(tokens.get(i + 1), Some(Token::Sign('(' | '.')));
                let runs = |t: &Token<'_>| matches!(t, Token::Sign('\u{21d2}' | '{'));
                let is = next && !given && inner.len() < 40 && !inner.iter().any(runs);
                let of = inner.iter().take(40).find_map(|t| match t {
                    Token::Word(w) if tests.contains(w) || suites.contains(w) => Some(*w),
                    _ => None,
                });
                (from, of.filter(|_| is))
            }
            _ => {
                i += 1;
                continue;
            }
        };
        let mut at = i + 1;
        i += 1;
        let Some(name) = name else { continue };
        let test = tests.contains(name);
        if !test && !suites.contains(name) {
            continue;
        }
        // `it.only`, `it.each(rows)`, `` it.each`…` ``, then the call.
        let mut each = None;
        let mut test = test;
        while let (Some(Token::Sign('.')), Some(Token::Word(w))) =
            (tokens.get(at), tokens.get(at + 1))
        {
            at += 2;
            // `test.describe("a", …)`.
            test &= !matches!(*w, "describe" | "suite" | "context");
            if matches!(*w, "each" | "for" | "skipIf" | "runIf") {
                each = each.or(matches!(*w, "each" | "for").then_some(at));
                match tokens.get(at) {
                    Some(Token::Sign('(')) => at = pairs[at] + 1,
                    Some(Token::Text(_)) => at += 1,
                    _ => {}
                }
            }
        }
        if !matches!(tokens.get(at), Some(Token::Sign('('))) {
            continue;
        }
        // `nt.test("a", …)` is one call, by whichever name it is found.
        if found.last().is_some_and(|f: &Found<'_>| f.at == at) {
            continue;
        }
        // `function it(title, run) {` declares one.
        if start > 0 && matches!(tokens[start - 1], Token::Word("function")) {
            continue;
        }
        let end = pairs[at];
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
            start,
            at,
            each,
        });
    }
    if all {
        let titles: HashSet<usize> = found
            .iter()
            .filter(|f| f.written)
            .map(|f| f.at + 1)
            .collect();
        let of = tokens.iter().enumerate().filter_map(|(i, t)| match t {
            Token::Text(t) if !titles.contains(&i) => match &t.parts[..] {
                [whole] => Some(whole.clone()),
                _ => None,
            },
            _ => None,
        });
        out.values.extend(of);
    }
    out.take(found, &tokens, &values);
    let (mut line, mut read) = (1, 0);
    for (place, start) in out.places.iter_mut().zip(&mut out.starts) {
        let at = starts[*start];
        line += text[read..at].matches('\n').count();
        read = at;
        place.line = line;
    }
    out
}

/// Whether the string at `i` is the module of an import.
pub(super) fn is_imported(tokens: &[Token<'_>], i: usize) -> bool {
    match i.checked_sub(1).map(|b| &tokens[b]) {
        Some(Token::Word("from" | "import")) => true,
        Some(Token::Sign('(')) => i
            .checked_sub(2)
            .is_some_and(|b| matches!(tokens[b], Token::Word("require" | "import"))),
        _ => false,
    }
}

/// A call that makes a test or a suite.
struct Found<'t> {
    test: bool,
    member: bool,
    title: Text<'t>,
    written: bool,
    /// The token that it begins with, where its brackets open, and those of
    /// its `each`.
    start: usize,
    at: usize,
    each: Option<usize>,
}

impl Calls {
    fn take<'t>(&mut self, found: Vec<Found<'t>>, tokens: &[Token<'t>], values: &Values<'_, 't>) {
        // Most files have no title that is open.
        let open = |f: &Found<'_>| f.each.is_some() || !f.title.open.is_empty();
        let mut rows = found.iter().any(open).then(|| Rows::new(tokens, values));
        if let Some(rows) = &mut rows {
            for f in &found {
                if let Some(each) = f.each {
                    rows.read_each(each, f.at);
                }
            }
            rows.sort();
        }
        let flows: std::cell::OnceCell<Flows<'_, 't>> = std::cell::OnceCell::new();
        let around = Around::new(tokens, &found);
        let has_test = with_tests(tokens, &found);
        let mut levels: Vec<Rc<Level>> = Vec::new();
        for (n, f) in found.into_iter().enumerate() {
            let can_skip = !f.test && can_skip(tokens, f.start, f.at);
            let title = match f.each {
                Some(_) => with_placeholders(f.title, |n| rows.as_ref()?.of_place(f.at, n)),
                None => f.title,
            };
            let parts: Title = title.parts.iter().map(|p| tidy(p)).collect();
            let fill = |a: &Option<Access<'t>>| rows.as_ref()?.fill(a.as_ref()?, f.at);
            let fills: Vec<Fill> = title.open.iter().map(fill).collect();
            let flow = match fills.iter().any(Option::is_none) {
                true => {
                    let flows = flows.get_or_init(|| Flows::new(tokens));
                    let each = f.each.map(|each| flows.all_of(each));
                    let of: Vec<(usize, usize)> =
                        each.into_iter().chain([flows.first_of(f.at)]).collect();
                    flows.of(&of)
                }
                false => Flow::default(),
            };
            let open = Rc::new(Open {
                fills,
                flow,
                any: OnceCell::new(),
            });
            levels.push(Rc::new(Level::Of(parts.clone(), open.clone())));
            if can_skip {
                let mut path = around.of(n, &levels, &mut Vec::new()).0;
                path.extend(levels.last().cloned());
                self.skippable.push(path);
            }
            if !f.test {
                self.suites.push(parts);
                self.suites_open.push(open);
                let empty = (!has_test[n]).then(|| {
                    let (path, loose) = around.of(n, &levels, &mut Vec::new());
                    let written = |l: &Rc<Level>| match &**l {
                        Level::Of(title, _) if title.len() == 1 => Some(squeeze(&title[0])),
                        _ => None,
                    };
                    let path: Option<Vec<String>> = path.iter().map(written).collect();
                    path.filter(|_| !loose)
                });
                self.suites_empty.push(empty);
                continue;
            }
            let mut given = Vec::new();
            let (path, loose) = around.of(n, &levels, &mut given);
            self.groups.extend(
                given
                    .into_iter()
                    .filter_map(|open| match tokens.get(open + 1) {
                        Some(Token::Text(t)) if t.open.is_empty() => Some(squeeze(&t.parts[0])),
                        _ => None,
                    }),
            );
            self.places.push(Place {
                line: 0,
                path,
                loose,
            });
            self.starts.push(f.start);
            self.open.push(open);
            self.members.push(f.member);
            self.tests.push((parts, f.written));
        }
    }
}

/// Whether a suite can be skipped as a whole, going by what stands before its
/// function: `describe.skip(`, any options, a name that is none of the usual.
fn can_skip(tokens: &[Token<'_>], start: usize, at: usize) -> bool {
    const PLAIN: &str = " describe suite context test it only concurrent sequential ";
    let is_other =
        |t: &Token<'_>| matches!(t, Token::Word(w) if !PLAIN.contains(&format!(" {w} ")));
    let args = split_at(&tokens[at + 1..tokens.len().min(at + 400)], ',');
    let is_function = args.get(1).is_none_or(|arg| {
        let starts = matches!(
            arg.first(),
            Some(Token::Word("async" | "function") | Token::Sign('('))
        );
        starts || arg.get(1) == Some(&Token::Sign('\u{21d2}'))
    });
    !is_function || tokens[start..at].iter().any(is_other)
}

/// What a call is in: another one, or a function.
#[derive(Clone, Copy)]
enum In {
    Call(usize),
    /// A function with a name, and one that is given to an unknown call,
    /// whose brackets open here.
    Function,
    Given(usize),
}

/// What is around each call that makes a test or a suite.
struct Around {
    /// The places that something is in, and what is around those.
    all: Vec<(In, Option<usize>)>,
    of: Vec<Option<usize>>,
}

impl Around {
    fn new(tokens: &[Token<'_>], found: &[Found<'_>]) -> Self {
        let pairs = super::rows::pairs(tokens);
        let mut out = Self {
            all: Vec::new(),
            of: Vec::with_capacity(found.len()),
        };
        let calls: HashMap<usize, usize> = found.iter().zip(0..).map(|(f, n)| (f.at, n)).collect();
        // Until which token each of the innermost places goes on.
        let mut open: Vec<(usize, usize)> = Vec::new();
        let mut brackets: Vec<usize> = Vec::new();
        let mut next = found.iter().peekable();
        for (i, t) in tokens.iter().enumerate() {
            while open.last().is_some_and(|(to, _)| *to <= i) {
                open.pop();
            }
            if next.next_if(|f| f.start == i).is_some() {
                out.of.push(open.last().map(|(_, at)| *at));
            }
            let outer = brackets.last().copied();
            let place = match t {
                Token::Sign('(') => match calls.get(&i) {
                    Some(&n) => Some((In::Call(n), pairs[i])),
                    None if takes_functions(tokens, i) => Some((In::Given(i), pairs[i])),
                    None => None,
                },
                Token::Sign('{') if is_loose(tokens, &pairs, i, outer, &calls) => {
                    Some((In::Function, pairs[i]))
                }
                Token::Sign('\u{21d2}')
                    if tokens.get(i + 1) != Some(&Token::Sign('{'))
                        && is_named(tokens, &pairs, i, outer) =>
                {
                    Some((In::Function, end_of(tokens, &pairs, i + 1)))
                }
                _ => None,
            };
            match t {
                Token::Sign('(' | '[' | '{') => brackets.push(i),
                Token::Sign(')' | ']' | '}') => drop(brackets.pop()),
                _ => {}
            }
            if let Some((kind, to)) = place {
                out.all.push((kind, open.last().map(|(_, at)| *at)));
                open.push((to, out.all.len() - 1));
            }
        }
        out.of.resize(found.len(), None);
        out
    }

    /// What is around the call `n`, and whether a function that can be
    /// called from anywhere is the outermost.
    /// `given` gets the brackets of the unknown calls.
    fn of(&self, n: usize, levels: &[Rc<Level>], given: &mut Vec<usize>) -> (Vec<Rc<Level>>, bool) {
        /// A test is not in more than these.
        const DEEPEST: usize = 64;
        let mut path: Vec<Rc<Level>> = Vec::new();
        let mut loose = false;
        let mut at = self.of[n];
        while let Some(place) = at {
            let (kind, around) = self.all[place];
            at = around;
            loose = matches!(kind, In::Function);
            let any = || Rc::new(Level::Any);
            let level = match kind {
                In::Call(c) => levels.get(c).cloned().unwrap_or_else(any),
                In::Function => any(),
                In::Given(open) => {
                    given.push(open);
                    any()
                }
            };
            let same = |l: &Rc<Level>| matches!(**l, Level::Any);
            if !(same(&level) && path.last().is_some_and(same)) {
                path.push(level);
            }
            if path.len() > DEEPEST {
                path.push(any());
                loose = true;
                break;
            }
        }
        path.reverse();
        (path, loose)
    }
}

/// Which of the suites surely have a test when they run: one stands in the
/// suite itself, under no condition and in no loop.
fn with_tests(tokens: &[Token<'_>], found: &[Found<'_>]) -> Vec<bool> {
    let pairs = super::rows::pairs(tokens);
    let calls: HashMap<usize, usize> = found.iter().zip(0..).map(|(f, n)| (f.at, n)).collect();
    // What is around each bracket and each call, and how many statements
    // before a token can leave a function.
    let mut outer: HashMap<usize, Option<usize>> = HashMap::new();
    let mut within: Vec<(Option<usize>, usize)> = Vec::with_capacity(found.len());
    let mut leaves_before: HashMap<usize, usize> = HashMap::new();
    let (mut open, mut leaves): (Vec<usize>, usize) = (Vec::new(), 0);
    let mut next = found.iter().peekable();
    for (i, t) in tokens.iter().enumerate() {
        if next.next_if(|f| f.start == i).is_some() {
            within.push((open.last().copied(), leaves));
        }
        match t {
            Token::Sign('(' | '[' | '{') => {
                outer.insert(i, open.last().copied());
                leaves_before.insert(i, leaves);
                open.push(i);
            }
            Token::Sign(')' | ']' | '}') => drop(open.pop()),
            Token::Word("return" | "throw" | "break" | "continue") => leaves += 1,
            _ => {}
        }
    }
    within.resize(found.len(), (None, 0));
    const GO_ON: &str = "else do new typeof void delete in of instanceof yield case await";
    let is_statement =
        |start: usize, open: usize| match start.checked_sub(1).map(|b| (b, &tokens[b])) {
            Some((b, _)) if b == open => true,
            Some((_, Token::Sign(';' | '}') | Token::Text(_))) => true,
            Some((_, Token::Word(w))) => !GO_ON.split(' ').any(|g| g == *w),
            // `if (a) test(…)`, and `f(a)` with a test in the next line.
            Some((b, Token::Sign(')'))) => {
                let head = pairs[b].checked_sub(1).map(|h| &tokens[h]);
                !matches!(
                    head,
                    Some(Token::Word("if" | "for" | "while" | "with" | "await"))
                )
            }
            _ => false,
        };
    let mut out = vec![false; found.len()];
    for (n, f) in found.iter().enumerate().rev() {
        let (Some(open), leaves) = within[n] else {
            continue;
        };
        if f.member || f.each.is_some() || !(f.test || out[n]) {
            continue;
        }
        let around = match tokens[open] {
            Token::Sign('{') if is_statement(f.start, open) => (leaves_before.get(&open)
                == Some(&leaves))
            .then(|| outer[&open])
            .flatten(),
            // `describe("a", () => test("b", …))`
            Token::Sign('(') if tokens[f.start - 1] == Token::Sign('\u{21d2}') => Some(open),
            _ => None,
        };
        if let Some(&suite) = around.and_then(|a| calls.get(&a)) {
            out[suite] = true;
        }
    }
    out
}

/// Whether the brackets at `open` are those of a call that nothing is known
/// of: `group("a", () => {…})`.
fn takes_functions(tokens: &[Token<'_>], open: usize) -> bool {
    match open.checked_sub(1).map(|b| &tokens[b]) {
        Some(Token::Word(w)) => {
            !matches!(
                *w,
                "for"
                    | "if"
                    | "while"
                    | "switch"
                    | "catch"
                    | "function"
                    | "return"
                    | "await"
                    | "async"
                    | "forEach"
                    | "map"
                    | "flatMap"
                    | "then"
                    | "all"
            ) && open.checked_sub(2).map(|b| &tokens[b]) != Some(&Token::Word("function"))
        }
        Some(Token::Sign(')')) => true,
        _ => false,
    }
}

/// Whether the `{` at `open` begins the body of a function that is called by
/// a name. `outer` is the bracket around it.
fn is_loose(
    tokens: &[Token<'_>],
    pairs: &[usize],
    open: usize,
    outer: Option<usize>,
    calls: &HashMap<usize, usize>,
) -> bool {
    let Some(mut before) = open.checked_sub(1) else {
        return false;
    };
    // `(a): Promise<void> {`: the type stands between.
    let typed = (open.saturating_sub(20)..open).rev().find(|&i| {
        !matches!(
            tokens[i],
            Token::Word(_) | Token::Text(_) | Token::Sign('<' | '>' | '[' | ']' | '|' | '.' | '&')
        )
    });
    if let Some(at) = typed
        && at > 0
        && tokens[at] == Token::Sign(':')
        && tokens[at - 1] == Token::Sign(')')
    {
        before = at - 1;
    }
    match &tokens[before] {
        Token::Sign('\u{21d2}') => is_named(tokens, pairs, before, outer),
        // `if (a) {`, `function (a) {`, `run(a) {`; and `run(a): void {`.
        Token::Sign(')') => {
            let head = pairs[before];
            let word = |n: usize| match head.checked_sub(n).map(|b| &tokens[b]) {
                Some(Token::Word(w)) => Some(*w),
                _ => None,
            };
            let given = |at: usize| {
                let first = match at.checked_sub(1).map(|b| &tokens[b]) {
                    Some(Token::Word("async")) => at.checked_sub(2),
                    _ => at.checked_sub(1),
                };
                first.is_some_and(|b| {
                    matches!(tokens[b], Token::Sign('(' | ','))
                        && outer.is_some_and(|o| tokens[o] == Token::Sign('('))
                })
            };
            match (word(1), word(2)) {
                (Some("for" | "if" | "while" | "switch" | "catch" | "with" | "await"), _) => false,
                (Some("function"), _) => !given(head - 1),
                (Some(_), Some("function")) => !given(head - 2),
                // `test({ name: "a", fn() {…} })`.
                (Some(_), _) => !outer.is_some_and(|o| {
                    tokens[o] == Token::Sign('{') && o > 0 && calls.contains_key(&(o - 1))
                }),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether the function of the arrow at `at` is given a name, and is not
/// written where it is used.
fn is_named(tokens: &[Token<'_>], pairs: &[usize], at: usize, outer: Option<usize>) -> bool {
    const FAR: usize = 60;
    let mut i = at;
    for _ in 0..FAR {
        let Some(before) = i.checked_sub(1) else {
            return true;
        };
        i = before;
        match &tokens[i] {
            Token::Sign(')' | ']' | '}') => {
                if pairs[i] >= i {
                    return true;
                }
                i = pairs[i];
            }
            Token::Sign('(' | '[' | '{') => {
                return outer != Some(i) || tokens[i] != Token::Sign('(');
            }
            Token::Sign(',') => return !outer.is_some_and(|o| tokens[o] == Token::Sign('(')),
            // `run: () => …`, and not `(a): void => …`.
            Token::Sign(':') if i == 0 || tokens[i - 1] != Token::Sign(')') => return true,
            Token::Sign('=' | ';') | Token::Word("return" | "default") => return true,
            _ => {}
        }
    }
    true
}

/// Where the expression ends that begins at `from`.
fn end_of(tokens: &[Token<'_>], pairs: &[usize], from: usize) -> usize {
    let mut at = from;
    while at < tokens.len() {
        match &tokens[at] {
            Token::Sign('(' | '[' | '{') => {
                at = pairs[at] + 1;
                // A word behind the brackets begins another statement.
                if matches!(tokens.get(at), Some(Token::Word(_))) {
                    return at;
                }
                continue;
            }
            Token::Sign(')' | ']' | '}' | ';' | ',') => return at,
            _ => {}
        }
        at += 1;
    }
    at
}

/// The path that a script gives for what it reads, without its beginning:
/// `${__dirname}/cases.json`, `../cases.json`.
fn end_of_path(path: &str) -> Option<&str> {
    let end = path.rsplit("../").next().unwrap_or(path);
    let end = end.trim_start_matches("./").trim_matches('/');
    (!end.is_empty() && !end.contains(char::is_whitespace)).then_some(end)
}

/// The same, where it is that of a file with data.
pub(super) fn path_of_data(path: &str) -> Option<&str> {
    end_of_path(path).filter(|end| is_data(Path::new(end)) && !end.contains('*'))
}

/// Reads the texts that a file puts together, and the data that it reads.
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
    let mut reads = false;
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
        let calls = matches!(next, Some(Token::Sign('(')));
        if let Token::Word(word) = t {
            reads |= is_reading(word) && (calls || matches!(next, Some(Token::Text(_))));
            out.outside |= is_source(word, calls, matches!(before, Some(Token::Sign('.'))));
        }
        match t {
            Token::Text(t) if !t.open.is_empty() => {
                add(values.title_of(&tokens[i..=i], 0).parts);
                let inserted = t.inserted.iter().filter(|of| of.len() <= LONG);
                for t in inserted.flat_map(|of| super::titles::tokens(of)) {
                    if let Token::Text(Text { parts, .. }) = t {
                        out.values
                            .extend(<[String; 1]>::try_from(parts).into_iter().flatten());
                    }
                }
            }
            // `title += " lowers the total"`.
            Token::Text(t) if i > 1 && tokens[i - 2..i] == [Token::Sign('+'), Token::Sign('=')] => {
                add(vec![String::new(), t.parts[0].clone()]);
            }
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
        let imported = is_imported(tokens, i);
        let given = imported || matches!(before, Some(Token::Sign('(' | ',')));
        let Some(end) = end_of_path(path).filter(|_| given) else {
            continue;
        };
        if path_of_data(path).is_some() {
            // `writeFileSync("out.json", …)` takes nothing from it.
            let call = i.checked_sub(2).map(|c| &tokens[c]);
            let is_made = |w: &str| {
                let made = [
                    "write", "append", "unlink", "rm", "exists", "access", "create",
                ];
                made.iter().any(|m| w.starts_with(m))
            };
            // Neither do the file and what works on its name.
            let is_text = |w: &str| {
                let of_text =
                    "basename extname replace replaceAll endsWith slice split test it describe";
                of_text.split(' ').any(|t| t == w)
            };
            let is_end = path.starts_with('.') && !path.contains('/');
            if !is_end && !matches!(call, Some(Token::Word(w)) if is_made(w) || is_text(w)) {
                out.needed.push(end.to_string());
            }
            out.data.push(end.to_string());
        } else if lists {
            // `fixtures`, `fixtures/*.json`.
            let folder = end.split('*').next().unwrap_or(end).trim_end_matches('/');
            if !folder.is_empty() {
                out.folders.push(folder.to_string());
            }
        }
    }
    if !reads {
        out.needed.clear();
    }
}

/// The titles of the subtests that this text makes: what is given to
/// `t.test(…)`, by the line. One whose title is computed from what is not
/// written there proves nothing, and is left out.
fn subtests_at<'t>(text: &'t str) -> Vec<(usize, Subtest)> {
    let (tokens, starts) = tokens_at(text);
    let mut values = Values::new(text);
    for i in 0..tokens.len() {
        values.set_at(&tokens, i);
    }
    values.read_names(&tokens);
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
                out.push((line, Subtest::Written(squeeze(whole))));
                continue;
            }
            let rows = rows.get_or_init(|| Rows::new(&tokens, &values));
            let fill = |a: &Option<Access<'t>>| rows.fill(a.as_ref()?, i + 2);
            let open = Rc::new(Open {
                fills: title.open.iter().map(fill).collect(),
                any: OnceCell::new(),
                flow: Flow::default(),
            });
            if open.iter().all(Option::is_some) {
                let parts = title.parts.iter().map(|p| tidy(p)).collect();
                out.push((line, Subtest::OfList(parts, open)));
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
pub(super) struct FileSubtests(Vec<(usize, Subtest)>);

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
enum Subtest {
    Written(String),
    OfList(Title, Rc<Open>),
}

/// Titles that something declares.
#[derive(Default)]
pub(super) struct Declared {
    written: HashSet<String>,
    /// Those that take their open parts from lists that are written.
    of_lists: Vec<(Title, Rc<Open>)>,
}

impl Declared {
    pub fn extend(&mut self, more: Self) {
        self.written.extend(more.written);
        self.of_lists.extend(more.of_lists);
    }

    fn add<'m>(&mut self, more: impl Iterator<Item = &'m Subtest>) {
        for m in more {
            match m {
                Subtest::Written(t) => drop(self.written.insert(t.clone())),
                Subtest::OfList(t, open) => self.of_lists.push((t.clone(), open.clone())),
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

/// Every reader of a script once.
#[cfg(test)]
pub(super) fn read_each(text: &str) {
    calls(text, true);
    exported(text);
    subtests_in(text);
    Flows::new(&tokens(text)).exports();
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
                        open: Rc::new(Open {
                            any: OnceCell::new(),
                            fills: (1..title.len())
                                .map(|n| lists[(i + n - 1) % lists.len()].clone())
                                .collect(),
                            flow: Flow::default(),
                        }),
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
            // One call, and not one of `test` as well.
            (
                "const nt = require('node:test'); nt.test('a', f)",
                open(&["a"]),
                true,
            ),
            (
                "const test = require('node:test'); test.test('a', f)",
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
