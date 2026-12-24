//! Tests that a hook always skips.
//!
//! `def setup; skip; end`, `before { skip }`, `setUp` with a `skipTest`, an
//! autouse fixture that calls `pytest.skip()`: no test of the class or group
//! gets to its first line, and the runners' short output says no more than
//! that some test was skipped. A skip in the hook is a skip in the body.
//!
//! One rule decides: a function *parks* its test when a skip is among the
//! statements it cannot get past. A skip under a condition, in a `try` or in
//! a closure is one for some environments; so is any skip behind a statement
//! that may leave the function first (`if dsn != "" { return open(dsn) }`
//! and then `t.Skip("no db")`). What it calls on its way counts as its own.
//!
//! And one rule says what a name stands for: a test is reported on proof
//! alone. A name that has two definitions, or one under a condition; that is
//! also a parameter, a variable or an import; that a class in between, or one
//! that inherits the test, may define again: each of these is *undecided*,
//! and says nothing. So a definition that does not skip is kept, by its name,
//! wherever it may stand before one that does.

mod read;

pub use read::{go_way, read};

use crate::language::Language;
use crate::model::{FileAnalysis, FindingKind, Severity};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tree_sitter::Node;

/// How many calls of a function are followed, how many classes a class is
/// taken to inherit from, how many functions are looked at for one test, and
/// how many classes that inherit it. Past them a hook is not judged.
const MAX_CALLS: usize = 40;
const MAX_BASES: usize = 50;
const MAX_STEPS: usize = 300;
const MAX_HEIRS: usize = 200;

/// Written before the name of a pytest fixture.
const FIXTURE: &str = "@";

/// Stands among the plain functions of a Python file for all that a star
/// imports, and the hook that may give any test its parameters.
const ANYTHING: &str = "*";
const GENERATES: &str = "pytest_generate_tests";

/// What a class may have a method of, and a framework a word for.
const WORDS: &[&str] = &["skip", "skipTest", "omit", "pend", "pending"];

/// What a call is of. A *path* names a class or a function where it is
/// written: `:Name` in the same Python file, `pkg.mod:Name` where a Python
/// file imports it from, and otherwise the full names it may have, the
/// nearest first, with a space between them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum To {
    /// A method of the test's own class: `self.need()`.
    Own(String),
    /// The same, or a function of the file: `need()` in Ruby or Kotlin.
    Either(String),
    Function(String),
    /// What the class above has under the name: `super().setUp()`.
    Super(String),
    /// `Env.need()`.
    Of(String, String),
    Fixture(String),
}

impl To {
    /// The bare name of what is called.
    fn name(&self) -> &str {
        match self {
            To::Own(n) | To::Either(n) | To::Super(n) | To::Of(_, n) => n,
            To::Function(path) => bare(path),
            To::Fixture(key) => key,
        }
    }
}

/// The last name of a path.
fn bare(path: &str) -> &str {
    path.rsplit([':', '.', ' ']).next().unwrap_or(path)
}

/// What a function does before it can end.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Way {
    /// The line it skips on.
    pub skips: Option<usize>,
    /// The word it skips by, when a class may have a method of that name:
    /// `skip`, `skipTest`.
    pub word: Option<String>,
    /// What it calls until then, whatever happens.
    pub calls: Vec<To>,
    /// The runner calls it for every test, or once before them.
    pub hook: bool,
}

impl Way {
    fn is_plain(&self) -> bool {
        self.skips.is_none() && self.calls.is_empty()
    }

    /// Of two definitions of one name: what is so whichever is meant.
    fn or(&self, other: &Way) -> Option<Way> {
        let same = self == other
            || (self.skips.is_some() && other.skips.is_some() && self.word == other.word);
        same.then(|| self.clone())
    }
}

/// Functions by name.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Named {
    pub ways: BTreeMap<String, Way>,
    /// Those that skip nothing, or that are undecided.
    pub plain: BTreeSet<String>,
}

impl Named {
    fn has(&self, name: &str) -> bool {
        self.ways.contains_key(name) || self.plain.contains(name)
    }

    fn is_empty(&self) -> bool {
        self.ways.is_empty() && self.plain.is_empty()
    }

    fn undecided(&mut self, name: &str) {
        self.ways.remove(name);
        self.plain.insert(name.to_string());
    }

    /// Adds a definition, perhaps the second of its name.
    fn add(&mut self, name: String, way: Way) {
        if self.plain.contains(&name) {
            return;
        }
        let way = match self.ways.get(&name) {
            Some(first) => first.or(&way),
            None => Some(way),
        };
        match way {
            Some(way) => {
                self.ways.insert(name, way);
            }
            None => self.undecided(&name),
        }
    }

    fn extend(&mut self, other: &Named) {
        for name in &other.plain {
            self.undecided(name);
        }
        for (name, way) in &other.ways {
            self.add(name.clone(), way.clone());
        }
    }

    fn is_within(&self, all: &Named) -> bool {
        self.plain.is_subset(&all.plain)
            && (self.ways.iter())
                .all(|(n, way)| all.plain.contains(n) || all.ways.get(n) == Some(way))
    }

    /// Leaves only what is in `skip` by its last name.
    fn retain(&mut self, skip: &BTreeSet<String>) {
        let kept = |n: &str| {
            let n = if n.starts_with(FIXTURE) { n } else { bare(n) };
            skip.contains(n)
        };
        self.ways.retain(|n, _| kept(n));
        self.plain.retain(|n| kept(n));
    }
}

/// What the hooks of a class are read from.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Class {
    /// Paths, in the order they are looked through.
    pub bases: Vec<String>,
    pub methods: Named,
    /// Go: the files that declare the type.
    pub declared: BTreeSet<u64>,
}

impl Class {
    /// Whether it has a `skip` of its own: a hook skips by that word, in a
    /// class or group that includes this one.
    fn has_own_word(&self) -> bool {
        WORDS.iter().any(|w| self.methods.plain.contains(*w))
    }
}

/// The hooks and helpers of a file that other files' tests may run.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Parked {
    /// By full name; `None` when several classes have it.
    pub classes: BTreeMap<String, Option<Class>>,
    /// Functions of no class. Pytest's fixtures are among them, as `@name`.
    pub functions: Named,
    /// The hooks and fixtures that run for every test.
    pub always: BTreeSet<String>,
    /// The paths that the tests, hooks and classes of the file name.
    pub asks: BTreeSet<String>,
    /// What those paths lead to, where that is another file's.
    #[serde(default)]
    leads: BTreeMap<String, String>,
    /// What the classes that inherit from one of the file's may define anew,
    /// by the name of that one: `None` when that is not known.
    #[serde(default)]
    heirs: BTreeMap<String, Option<BTreeSet<String>>>,
    /// Python: the names in the file that some class inherits from.
    #[serde(default)]
    inherited: BTreeSet<String>,
    /// Go: the same of `package p_test`, whose files stand beside those of
    /// `p` and see none of its functions by their bare names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<Box<Parked>>,
}

impl crate::dataflow::shared::Part for Parked {
    fn within(&self, all: &Self) -> bool {
        self.is_within(all)
    }
    fn add(&mut self, other: &Self) {
        self.extend(other);
    }
}

/// One of the classes a test's class is made of. No class: it is not known.
type Step<'a> = (&'a str, Option<&'a Class>);

/// A proof that a test is skipped.
#[derive(Debug, Clone)]
struct Proof {
    /// The line it is skipped on, 0 when that is in another function.
    line: usize,
    /// The names that led there: another definition of one is another end.
    through: Rc<BTreeSet<String>>,
    /// Whether one of them is a method that the class of the test has.
    member: bool,
}

/// What a name leads to.
enum Found<'a> {
    Way(&'a Way, usize),
    Undecided,
    Nothing,
}

/// The names of a test framework's base classes, of which it is known that
/// they have no helper of a project's.
fn is_framework(path: &str) -> bool {
    matches!(
        bare(path),
        "Test"
            | "TestCase"
            | "Spec"
            | "IntegrationTest"
            | "SystemTestCase"
            | "IsolatedAsyncioTestCase"
            | "SimpleTestCase"
            | "TransactionTestCase"
            | "LiveServerTestCase"
            | "Suite"
            | "Mock"
            | "Assertions"
            | "object"
            | "ABC"
            | "Object"
            // Go's `*testing.T`.
            | "T"
            | "B"
            | "TB"
    )
}

/// The classes and functions a file's tests see: its own, then those of
/// other files.
struct World<'a> {
    language: Language,
    own: &'a Parked,
    rest: Option<&'a Parked>,
}

impl<'a> World<'a> {
    fn class(&self, path: &str) -> Option<&'a Class> {
        if let Some(rest) = self.rest {
            if let Some(key) = rest.leads.get(path) {
                return rest.classes.get(key)?.as_ref();
            }
            // One of another file, which names its bases in full.
            if let Some(class) = rest.classes.get(path)
                && (class.is_none() || !self.own.classes.contains_key(path))
            {
                return class.as_ref();
            }
        }
        path.split(' ')
            .find_map(|p| self.own.classes.get(p))?
            .as_ref()
    }

    /// The function or fixture that `path` leads to.
    fn function(&self, path: &str) -> Found<'a> {
        let key = self
            .rest
            .and_then(|r| r.leads.get(path))
            .map_or(path, String::as_str);
        for p in [Some(self.own), self.rest].into_iter().flatten() {
            if p.functions.plain.contains(key) {
                return Found::Undecided;
            }
            if let Some(way) = p.functions.ways.get(key) {
                return Found::Way(way, usize::MAX);
            }
            if key.starts_with(FIXTURE) && p.functions.plain.contains(ANYTHING) {
                return Found::Undecided;
            }
        }
        Found::Nothing
    }

    fn mixes(&self) -> bool {
        mixes(crate::packs::language_family(self.language))
    }

    /// `class` and what it inherits from, the nearest first.
    fn line_of(&self, name: &'a str, class: &'a Class) -> Vec<Step<'a>> {
        let mut line: Vec<Step<'_>> = Vec::new();
        let mut seen: BTreeSet<&str> = [name].into();
        let mut next = vec![(name, Some(class))];
        while let Some((name, class)) = next.pop() {
            line.push((name, class));
            if line.len() == MAX_BASES {
                // What is left out may be nearer than it looks.
                line.push(("", None));
                break;
            }
            for b in class.iter().flat_map(|c| &c.bases).rev() {
                if seen.insert(b) {
                    next.push((b, self.class(b)));
                }
            }
        }
        line
    }

    /// The names of the classes that the one at `i` of a line inherits from.
    fn above(line: &[Step<'a>], i: usize) -> BTreeSet<&'a str> {
        let by_name: BTreeMap<&str, Option<&'a Class>> = line.iter().copied().collect();
        let mut out = BTreeSet::new();
        let mut next = vec![line[i].0];
        while let Some(name) = next.pop() {
            if out.insert(name) {
                next.extend(
                    by_name
                        .get(name)
                        .copied()
                        .flatten()
                        .iter()
                        .flat_map(|c| c.bases.iter().map(String::as_str)),
                );
            }
        }
        out
    }

    /// The method `name` of the first class of `line` from `from` on that
    /// has one, if there is no doubt which that is. A `hook` has no
    /// overloads.
    fn method(&self, line: &[Step<'a>], from: usize, name: &str, hook: bool) -> Found<'a> {
        let has = |s: &Step<'_>| s.1.is_some_and(|c| c.methods.has(name));
        let Some(i) = (from..line.len()).find(|&i| has(&line[i])) else {
            // A library's class may have it.
            let open = line.iter().skip(from).any(|(n, c)| {
                c.is_none() && !is_framework(n) && !(n.is_empty() && self.language == Language::Go)
            });
            return if open {
                Found::Undecided
            } else {
                Found::Nothing
            };
        };
        let rivals = |s: &Step<'_>, at: usize| has(s) || (at < i && s.1.is_none());
        let others: Vec<&str> = (from..line.len())
            .filter(|&k| k != i && rivals(&line[k], k))
            .filter(|&k| {
                // Testify's suite has none of a project's names.
                self.language != Language::Go || line[k].1.is_some() || !is_framework(line[k].0)
            })
            .map(|k| line[k].0)
            .collect();
        if !others.is_empty() {
            if self.mixes() {
                let above = Self::above(line, i);
                if others.iter().any(|o| !above.contains(o)) {
                    return Found::Undecided;
                }
            } else if !hook && (from..line.len()).any(|k| k != i && has(&line[k])) {
                // Another number of parameters, perhaps.
                return Found::Undecided;
            }
        }
        match line[i].1.and_then(|c| c.methods.ways.get(name)) {
            Some(way) => Found::Way(way, i),
            None => Found::Undecided,
        }
    }

    fn find(&self, to: &To, line: &[Step<'a>], depth: usize) -> Found<'a> {
        match to {
            To::Own(name) => self.method(line, 0, name, false),
            To::Either(name) => match self.method(line, 0, name, false) {
                Found::Nothing => self.function(&format!(":{name}")),
                found => found,
            },
            To::Function(path) => self.function(path),
            // A function of no class has none above it.
            To::Super(name) if depth < line.len() => self.method(line, depth + 1, name, true),
            To::Super(_) => Found::Undecided,
            // `s.Base.need()`, where `Base` may be a field with that name.
            To::Of(path, _)
                if self.language == Language::Go
                    && !line.iter().skip(1).any(|(n, _)| n == path) =>
            {
                Found::Undecided
            }
            To::Of(path, name) => {
                let Some(class) = self.class(path) else {
                    return Found::Undecided;
                };
                match class.methods.ways.get(name) {
                    Some(way) => Found::Way(way, usize::MAX),
                    None => Found::Undecided,
                }
            }
            To::Fixture(key) => match self.method(line, 0, key, true) {
                Found::Way(way, i) => Found::Way(way, i),
                _ if line
                    .iter()
                    .any(|(_, c)| c.is_some_and(|c| c.methods.has(key))) =>
                {
                    Found::Undecided
                }
                _ => self.function(key),
            },
        }
    }

    /// Whether a function that goes `way` always skips. `line` are the
    /// classes of the test, and `depth` says which of them the function is
    /// in.
    fn parks(&self, way: &'a Way, line: &[Step<'a>], depth: usize) -> Option<Proof> {
        // `skip` may be a method of the class.
        let holds = |way: &Way| {
            way.skips.is_some()
                && !way.word.as_ref().is_some_and(|w| {
                    line.iter()
                        .any(|(_, c)| c.is_some_and(|c| c.methods.has(w)))
                })
        };
        if way.skips.is_some() {
            return holds(way).then(|| Proof {
                line: way.skips.unwrap_or(0),
                through: way.word.iter().cloned().collect::<BTreeSet<_>>().into(),
                member: false,
            });
        }
        let mut next: Vec<(&To, usize)> = way.calls.iter().map(|c| (c, depth)).collect();
        let mut seen: BTreeSet<(&To, usize)> = BTreeSet::new();
        let mut member = false;
        while let Some((call, depth)) = next.pop() {
            if !seen.insert((call, depth)) {
                continue;
            }
            if seen.len() > MAX_STEPS {
                return None;
            }
            let Found::Way(way, depth) = self.find(call, line, depth) else {
                continue;
            };
            member |= depth != usize::MAX;
            if holds(way) {
                let mut through: BTreeSet<String> =
                    seen.iter().map(|(c, _)| c.name().to_string()).collect();
                through.extend(way.word.clone());
                return Some(Proof {
                    line: 0,
                    through: through.into(),
                    member,
                });
            }
            if way.skips.is_none() {
                next.extend(way.calls.iter().map(|c| (c, depth)));
            }
        }
        None
    }

    /// The hook that skips every test of a class.
    fn hooks_park(&self, name: &'a str, class: &'a Class) -> Option<Hook> {
        let line = self.line_of(name, class);
        // `setUp` is one of a `TestCase` only.
        let case = line
            .iter()
            .skip(1)
            .any(|(n, _)| ["Test", "Spec", "Case"].iter().any(|w| bare(n).contains(w)));
        for (depth, (owner, c)) in line.iter().enumerate() {
            let hooks = c.iter().flat_map(|c| &c.methods.ways);
            for (m, way) in hooks.filter(|(_, w)| w.hook) {
                // One that a class nearer to the test has replaced is only
                // run if that one calls it. A block has no name to replace.
                if !m.contains('#')
                    && !matches!(self.method(&line, 0, m, true), Found::Way(_, i) if i == depth)
                {
                    continue;
                }
                if !case
                    && matches!(
                        m.as_str(),
                        "setUp" | "asyncSetUp" | "setUpClass" | "setup" | "before_setup"
                    )
                    && self.language != Language::Go
                    && self.mixes()
                {
                    continue;
                }
                let Some(mut proof) = self.parks(way, &line, depth) else {
                    continue;
                };
                let mut through = (*proof.through).clone();
                through.insert(m.clone());
                proof.through = through.into();
                return Some(Hook {
                    name: match depth {
                        0 => shown(m).to_string(),
                        _ => format!("{}.{}", bare(owner), shown(m)),
                    },
                    // Another class may be in another file.
                    line: (proof.line > 0 && depth == 0).then_some(proof.line),
                    through: proof.through,
                    member: proof.member,
                });
            }
        }
        None
    }

    /// Whether a class that inherits from the one called `name` may give
    /// `hook` another end: its tests run there too, and are no dead code.
    fn revived(&self, name: &str, hook: &Hook) -> bool {
        let known = self.rest.unwrap_or(self.own);
        if hook.is_open()
            && (known.heirs.contains_key(name) || known.inherited.contains(bare(name)))
        {
            return true;
        }
        match known.heirs.get(name) {
            Some(Some(names)) => hook.through.iter().any(|n| names.contains(n)),
            Some(None) => true,
            None => false,
        }
    }
}

/// `setup do` has no name of its own.
fn shown(method: &str) -> &str {
    let method = method.trim_start_matches(FIXTURE);
    method.split('#').next().unwrap_or(method)
}

/// The hook that skips a test.
#[derive(Debug, Clone)]
pub struct Hook {
    pub name: String,
    pub line: Option<usize>,
    through: Rc<BTreeSet<String>>,
    member: bool,
}

impl Hook {
    /// Whether what it does is for a class that inherits the test to say: a
    /// base suite asks for a `store` that each heir, its module or the
    /// nearest `conftest.py` provides.
    fn is_open(&self) -> bool {
        self.member || self.through.iter().any(|n| n.starts_with(FIXTURE))
    }
}

/// Whether the classes a class is made of may each have a method of the same
/// name, and the first of them wins.
fn mixes(family: &str) -> bool {
    matches!(family, "python" | "ruby" | "go")
}

/// The classes that inherit from each, by its last name.
fn below<'a>(classes: impl Iterator<Item = (usize, &'a Class)>) -> BTreeMap<&'a str, Vec<usize>> {
    let mut out: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, class) in classes {
        for b in &class.bases {
            let heirs = out.entry(bare(b)).or_default();
            if heirs.last() != Some(&i) {
                heirs.push(i);
            }
        }
    }
    out
}

/// What the heirs of the class called `name`, and what else they are made
/// of, define: `None` when one is made of something unknown. By last names,
/// as one too many does no harm.
fn redefined(
    name: &str,
    list: &[(&str, &Class)],
    below: &BTreeMap<&str, Vec<usize>>,
    of: &dyn Fn(&str) -> Option<usize>,
    mixes: bool,
) -> Option<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    // What the class itself is made of is no news to its heirs.
    let mut known: BTreeSet<&str> = BTreeSet::new();
    let mut up: Vec<&str> = of(name)
        .iter()
        .flat_map(|&i| list[i].1.bases.iter().map(String::as_str))
        .collect();
    while let Some(b) = up.pop() {
        if known.len() <= MAX_BASES
            && known.insert(b)
            && let Some(i) = of(b)
        {
            up.extend(list[i].1.bases.iter().map(String::as_str));
        }
    }
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    let mut heirs: Vec<usize> = below.get(bare(name)).cloned().unwrap_or_default();
    while let Some(i) = heirs.pop() {
        if !seen.insert(i) {
            continue;
        }
        if seen.len() > MAX_HEIRS {
            return None;
        }
        let (heir, class) = list[i];
        out.extend(class.methods.plain.iter().cloned());
        out.extend(class.methods.ways.keys().cloned());
        heirs.extend(below.get(bare(heir)).into_iter().flatten());
        // `class Mem(MemMixin, BackendTests)`.
        for b in &class.bases {
            if known.contains(b.as_str()) || bare(b) == bare(name) || is_framework(b) {
                continue;
            }
            match of(b) {
                Some(i) if seen.contains(&i) => {}
                Some(i) => heirs.push(i),
                // An interface, where one class alone is inherited from.
                None if !mixes => {}
                None => return None,
            }
        }
    }
    Some(out)
}

impl Parked {
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
            && self.functions.is_empty()
            && self.always.is_empty()
            && self.external.is_none()
    }

    /// Takes all for undecided: what a file defines that only some builds
    /// have.
    pub fn undecided(&mut self) {
        for named in self
            .classes
            .values_mut()
            .flatten()
            .map(|c| &mut c.methods)
            .chain([&mut self.functions])
        {
            let ways = std::mem::take(&mut named.ways);
            named.plain.extend(ways.into_keys());
        }
        if let Some(other) = &mut self.external {
            other.undecided();
        }
    }

    fn is_within(&self, all: &Self) -> bool {
        let class = |(name, own): (&String, &Option<Class>)| match (own, all.classes.get(name)) {
            (_, Some(None)) => true,
            (Some(own), Some(Some(all))) => {
                own.methods.is_within(&all.methods)
                    && own.declared.is_subset(&all.declared)
                    && own.bases.iter().all(|b| all.bases.contains(b))
            }
            _ => false,
        };
        self.classes.iter().all(class)
            && self.functions.is_within(&all.functions)
            && self.always.is_subset(&all.always)
            && match (&self.external, &all.external) {
                (Some(own), Some(all)) => own.is_within(all),
                (own, _) => own.is_none(),
            }
    }

    /// Adds what another file of the same Go package declares. A type's
    /// methods may be in any of them.
    pub fn extend(&mut self, other: &Parked) {
        for (name, class) in &other.classes {
            let own = self
                .classes
                .entry(name.clone())
                .or_insert_with(|| Some(Class::default()));
            if let (Some(own), Some(class)) = (&mut *own, class) {
                for b in &class.bases {
                    if !own.bases.contains(b) {
                        own.bases.push(b.clone());
                    }
                }
                own.methods.extend(&class.methods);
                own.declared.extend(&class.declared);
            }
            // Two files for different builds may each have it.
            let two = own.as_ref().is_some_and(|c| c.declared.len() > 1);
            if two || class.is_none() {
                *own = None;
            }
        }
        self.functions.extend(&other.functions);
        self.always.extend(other.always.iter().cloned());
        if let Some(other) = &other.external {
            self.external.get_or_insert_default().extend(other);
        }
    }

    /// Go: what the files of `package p`, or those of `p_test`, may call.
    pub fn of_package(&self, external: bool) -> Option<&Parked> {
        match external {
            true => self.external.as_deref(),
            false => Some(self),
        }
    }

    /// Go: the functions that always skip the test they are given.
    pub fn parking(&self) -> BTreeSet<String> {
        let world = World {
            language: Language::Go,
            own: self,
            rest: None,
        };
        self.functions
            .ways
            .iter()
            .filter(|(_, way)| world.parks(way, &[], usize::MAX).is_some())
            .map(|(name, _)| bare(name).to_string())
            .collect()
    }

    /// Go: whether the method `name` of the suite `class` always skips.
    pub fn method_parks(&self, class: &str, name: &str) -> bool {
        let world = World {
            language: Language::Go,
            own: self,
            rest: None,
        };
        let Some((class, Some(own))) = self.classes.get_key_value(class) else {
            return false;
        };
        let line = world.line_of(class, own);
        match world.method(&line, 0, name, false) {
            Found::Way(way, depth) => world.parks(way, &line, depth).is_some(),
            _ => false,
        }
    }

    /// Go: the hook that skips every test of the suite `class`.
    pub fn class_parks(&self, class: &str) -> Option<Hook> {
        let (name, own) = self.classes.get_key_value(class)?;
        let world = World {
            language: Language::Go,
            own: self,
            rest: None,
        };
        let hook = world.hooks_park(name, own.as_ref()?)?;
        let list: Vec<(&str, &Class)> = self
            .classes
            .iter()
            .filter_map(|(n, c)| Some((n.as_str(), c.as_ref()?)))
            .collect();
        let of = |b: &str| list.binary_search_by_key(&b, |(n, _)| n).ok();
        let below = below(list.iter().enumerate().map(|(i, (_, c))| (i, *c)));
        if hook.is_open() && below.contains_key(name.as_str()) {
            return None;
        }
        // What `p_test` makes of a suite of `p` is not looked at.
        let outside = self.external.iter().flat_map(|e| e.classes.values());
        if outside
            .flatten()
            .any(|c| c.bases.iter().any(|b| bare(b) == name))
        {
            return None;
        }
        let names = redefined(name, &list, &below, &of, true)?;
        (!hook.through.iter().any(|n| names.contains(n))).then_some(hook)
    }

    /// The last names of all that skips, or may by what it calls.
    fn skipping<'a>(all: impl Iterator<Item = &'a Parked> + Clone) -> BTreeSet<String> {
        let ways = all.flat_map(|p| {
            let methods = p.classes.values().flatten().flat_map(|c| &c.methods.ways);
            methods.chain(&p.functions.ways)
        });
        Self::spread(ways)
    }

    fn spread<'a>(ways: impl Iterator<Item = (&'a String, &'a Way)>) -> BTreeSet<String> {
        let last = |n: &'a str| if n.starts_with(FIXTURE) { n } else { bare(n) };
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut next: Vec<&str> = Vec::new();
        for (name, way) in ways {
            if way.skips.is_some() {
                next.push(last(name));
            }
            for c in &way.calls {
                callers.entry(c.name()).or_default().push(last(name));
            }
        }
        let mut skip: BTreeSet<String> = BTreeSet::new();
        while let Some(name) = next.pop() {
            if skip.insert(name.to_string()) {
                next.extend(callers.get(name).into_iter().flatten());
            }
        }
        skip
    }

    /// Drops what cannot be why a test is skipped, nor why it is not: most
    /// files have hooks, and few of them skip. Another file may have what a
    /// function of this one calls.
    fn prune(&mut self, language: Language) {
        let calls = |w: &Way| {
            w.calls.iter().any(|c| match c {
                To::Function(path) => !path.starts_with(':'),
                _ => true,
            })
        };
        let skip = Self::skipping(std::iter::once(&*self));
        let mut keep = skip.clone();
        for (n, w) in &self.functions.ways {
            if calls(w) {
                keep.insert(bare(n).to_string());
            }
        }
        // A fixture or helper that skips nothing may stand before one that
        // does; its name is all that says so.
        for (n, w) in std::mem::take(&mut self.functions.ways) {
            if w.is_plain() || !(keep.contains(bare(&n)) || n.starts_with(FIXTURE)) {
                self.functions.plain.insert(n);
            } else {
                self.functions.ways.insert(n, w);
            }
        }
        // What a name of another module leads to says nothing without a way.
        if language != Language::Go {
            self.functions.plain.retain(|n| !n.starts_with(':'));
        }
        self.always.retain(|n| self.functions.has(n));
        for class in self.classes.values_mut().flatten() {
            for (n, w) in std::mem::take(&mut class.methods.ways) {
                if w.is_plain() {
                    class.methods.plain.insert(n);
                } else {
                    class.methods.ways.insert(n, w);
                }
            }
        }
        // Two modules of a project may each have a class of one full name; the
        // one without a hook is why the other proves nothing.
        let named = matches!(
            language,
            Language::Java | Language::Kotlin | Language::CSharp
        );
        self.classes.retain(|_, c| {
            named
                || c.as_ref()
                    .is_none_or(|c| !c.methods.is_empty() || !c.bases.is_empty())
        });
    }
}

/// The classes of the repository in one family of languages.
#[derive(Debug, Default)]
struct Family {
    /// Each with its full name, its file and the class.
    list: Vec<(String, usize, Class)>,
    /// The place of each in `list`; `None` when there are several.
    by_name: BTreeMap<String, Option<usize>>,
    functions: Named,
    /// Python's, of which one alone may be what a path means.
    modules: BTreeSet<String>,
}

/// What the files of the repository say, by language and place.
#[derive(Debug, Default)]
pub struct Repository {
    families: BTreeMap<&'static str, Family>,
    /// Each `conftest.py`'s fixtures, by its directory.
    conftests: BTreeMap<String, Parked>,
    /// Python: all modules there are, with their directories.
    modules: BTreeSet<String>,
    /// The files, and what each asks for.
    files: Vec<(&'static str, String, BTreeSet<String>)>,
    /// What a file sees of the others.
    seen: BTreeMap<String, Parked>,
    /// Python: whether some fixture of a module may skip, and then the last
    /// names of all classes that one inherits from.
    fixtures: bool,
    inherited: BTreeSet<String>,
}

/// The name of a Python file as a module, with its directories.
fn module_of(rel_path: &str) -> &str {
    let path = rel_path.strip_suffix(".py").unwrap_or(rel_path);
    path.strip_suffix("/__init__").unwrap_or(path)
}

/// The hook of a `conftest.py` that runs before each test below it.
fn is_conftest_hook(name: &str) -> bool {
    name == ":pytest_runtest_setup"
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The full names that `path` may stand for in the file at `rel_path`.
fn candidates(language: &str, rel_path: &str, path: &str) -> Vec<String> {
    if language != "python" {
        return match path.strip_prefix(':') {
            Some(name) => vec![format!("{rel_path}:{name}")],
            None => path.split(' ').map(str::to_string).collect(),
        };
    }
    let Some((module, name)) = path.split_once(':') else {
        return Vec::new();
    };
    if module.is_empty() {
        return vec![format!("{}:{name}", module_of(rel_path))];
    }
    let rest = module.trim_start_matches('.');
    let dots = module.len() - rest.len();
    let rest = rest.replace('.', "/");
    let at = |dir: &str| match (dir.is_empty(), rest.is_empty()) {
        (true, _) => format!("{rest}:{name}"),
        (_, true) => format!("{dir}:{name}"),
        _ => format!("{dir}/{rest}:{name}"),
    };
    let mut dir = directory(rel_path);
    if dots > 0 {
        for _ in 1..dots {
            dir = directory(dir);
        }
        return vec![at(dir)];
    }
    // From the root, from `src`, or from a directory around the file, which
    // the runners put on the path.
    let mut out = vec![at("src")];
    loop {
        out.push(at(dir));
        if dir.is_empty() || out.len() > MAX_BASES {
            break;
        }
        dir = directory(dir);
    }
    out.dedup();
    out
}

impl Repository {
    /// Takes in what `parked` says of the file at `rel_path`.
    pub fn add(&mut self, language: Language, rel_path: &str, parked: Parked) {
        let family = crate::packs::language_family(language);
        let python = language == Language::Python;
        if python {
            self.modules.insert(module_of(rel_path).to_string());
            let mut ways = parked.functions.ways.keys();
            self.fixtures |= ways.any(|n| n.starts_with(FIXTURE));
        }
        if language == Language::Go || (parked.is_empty() && parked.asks.is_empty()) {
            return;
        }
        let file = self.files.len();
        let place = if python {
            module_of(rel_path)
        } else {
            rel_path
        };
        let full = |name: &str| match name.strip_prefix(':') {
            Some(n) => format!("{place}:{n}"),
            None => name.to_string(),
        };
        self.files.push((family, rel_path.to_string(), parked.asks));
        let all = self.families.entry(family).or_default();
        for (name, class) in parked.classes {
            let name = full(&name);
            // Undecided in its own file, or known from another.
            let known = all.by_name.contains_key(&name);
            let at = class.map(|class| {
                all.list.push((name.clone(), file, class));
                all.list.len() - 1
            });
            all.by_name.insert(name, at.filter(|_| !known));
        }
        if python && (rel_path == "conftest.py" || rel_path.ends_with("/conftest.py")) {
            let mut c = Parked {
                functions: parked.functions.clone(),
                always: parked.always,
                ..Parked::default()
            };
            c.functions
                .ways
                .retain(|n, _| n.starts_with(FIXTURE) || is_conftest_hook(n));
            // Of a module's own hooks, those of a conftest are for no other.
            c.always
                .retain(|n| n.starts_with(FIXTURE) || is_conftest_hook(n));
            self.conftests.insert(directory(rel_path).to_string(), c);
        }
        for (name, way) in parked.functions.ways {
            if name.starts_with(':') {
                all.functions.ways.insert(full(&name), way);
            }
        }
        for name in parked.functions.plain {
            if name.starts_with(':') {
                all.functions.plain.insert(full(&name));
            }
        }
    }

    /// Finds what each path leads to, and leaves only what may skip a test.
    pub fn settle(&mut self) {
        // A module's fixture is not among the functions that others call, and
        // a class that skips nothing itself is dropped below.
        if self.fixtures
            && let Some(python) = self.families.get("python")
        {
            let bases = python.list.iter().flat_map(|(_, _, c)| &c.bases);
            self.inherited = bases.map(|b| bare(b).to_string()).collect();
        }
        let mut ways: Vec<(&String, &Way)> = Vec::new();
        for all in self.families.values() {
            ways.extend(all.list.iter().flat_map(|(_, _, c)| &c.methods.ways));
            ways.extend(&all.functions.ways);
        }
        for c in self.conftests.values() {
            ways.extend(&c.functions.ways);
        }
        let mut skip = Parked::spread(ways.into_iter());
        let mut lists = self.families.values().flat_map(|all| &all.list);
        if skip.is_empty() && !lists.any(|(_, _, c)| c.has_own_word()) {
            *self = Self {
                inherited: std::mem::take(&mut self.inherited),
                ..Self::default()
            };
            return;
        }
        // A class may have a method that is called as a skip is.
        for word in WORDS.iter().chain(&[ANYTHING, GENERATES]) {
            skip.insert(word.to_string());
        }
        for c in self.conftests.values_mut() {
            c.functions.retain(&skip);
            c.always.retain(|n| c.functions.ways.contains_key(n));
        }
        let files = std::mem::take(&mut self.files);
        if let Some(python) = self.families.get_mut("python") {
            python.modules = std::mem::take(&mut self.modules);
        }
        let mut leads: Vec<BTreeMap<String, String>> = vec![BTreeMap::new(); files.len()];
        for (family, all) in &mut self.families {
            // Before what cannot skip is dropped: of two of a name, the one
            // that is left would look like the only one.
            for (at, (_, path, asks)) in files.iter().enumerate().filter(|(_, f)| f.0 == *family) {
                for ask in asks {
                    if let Some(key) = all.resolve(family, path, ask, &skip) {
                        leads[at].insert(ask.clone(), key);
                    }
                }
            }
            if *family == "python" {
                for (dir, c) in &mut self.conftests {
                    let path = match dir.is_empty() {
                        true => "conftest.py".to_string(),
                        false => format!("{dir}/conftest.py"),
                    };
                    for way in c.functions.ways.values_mut() {
                        all.settle_way(family, &path, way, &skip);
                    }
                }
            }
            all.settle(family, &files, &skip);
        }
        if let Some(all) = self.families.get("python") {
            for c in self.conftests.values_mut() {
                let calls = c.functions.ways.values().flat_map(|w| &w.calls);
                c.leads = calls
                    .filter_map(|call| match call {
                        To::Function(path) | To::Of(path, _) => Some((path.clone(), path.clone())),
                        _ => None,
                    })
                    .collect();
                all.gather(c, &[]);
                c.leads.clear();
            }
        }
        let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (family, all) in &self.families {
            lists.clear();
            for (i, (_, file, _)) in all.list.iter().enumerate() {
                lists.entry(*file).or_default().push(i);
            }
            let list: Vec<(&str, &Class)> =
                all.list.iter().map(|(n, _, c)| (n.as_str(), c)).collect();
            let below = below(list.iter().enumerate().map(|(i, (_, c))| (i, *c)));
            let of = |b: &str| all.by_name.get(b).copied().flatten();
            for (at, (_, path, _)) in files.iter().enumerate().filter(|(_, f)| f.0 == *family) {
                let mut out = Parked {
                    leads: std::mem::take(&mut leads[at]),
                    ..Parked::default()
                };
                out.leads.retain(|_, key| {
                    key.is_empty() || all.by_name.contains_key(key) || all.functions.has(key)
                });
                all.gather(&mut out, lists.get(&at).map_or(&[][..], |l| l));
                for &i in lists.get(&at).into_iter().flatten() {
                    let name = list[i].0;
                    if below.contains_key(bare(name)) {
                        // As the file itself names it.
                        let own = match name.split_once(':') {
                            Some((_, n)) if *family == "python" => format!(":{n}"),
                            _ => name.to_string(),
                        };
                        out.heirs
                            .insert(own, redefined(name, &list, &below, &of, mixes(family)));
                    }
                }
                if !out.leads.is_empty() || !out.classes.is_empty() || !out.heirs.is_empty() {
                    self.seen.insert(path.clone(), out);
                }
            }
        }
        self.families.clear();
    }

    /// What the tests of the file at `rel_path` may run of other files.
    /// `words` gives the words in it.
    pub fn seen_by<'w>(
        &self,
        language: Language,
        rel_path: &str,
        words: impl FnOnce() -> &'w BTreeSet<&'w str>,
    ) -> Parked {
        let mut out = self.seen.get(rel_path).cloned().unwrap_or_default();
        if language != Language::Python || (self.conftests.is_empty() && self.inherited.is_empty())
        {
            return out;
        }
        let words = words();
        let inherited = words.iter().filter(|w| self.inherited.contains(**w));
        out.inherited = inherited.map(|w| w.to_string()).collect();
        // The nearest `conftest.py` has the last word on a fixture.
        let mut near: Vec<&Parked> = Vec::new();
        let mut dir = rel_path;
        while near.len() < MAX_BASES {
            dir = directory(dir);
            near.extend(self.conftests.get(dir));
            if dir.is_empty() {
                break;
            }
        }
        let mut next: Vec<String> = Vec::new();
        for c in &near {
            next.extend(c.always.iter().take(MAX_STEPS).cloned());
            out.always.extend(c.always.iter().take(MAX_STEPS).cloned());
        }
        if near.iter().any(|c| !c.functions.is_empty()) {
            next.extend(words.iter().map(|w| format!("{FIXTURE}{w}")));
            next.push(GENERATES.to_string());
        }
        // A star may import a fixture that stands before those farther out.
        if let Some(i) = near.iter().position(|c| c.functions.has(ANYTHING)) {
            near.truncate(i + 1);
            next.push(ANYTHING.to_string());
        }
        while let Some(name) = next.pop() {
            if out.functions.has(&name) {
                continue;
            }
            let Some(c) = near.iter().find(|c| c.functions.has(&name)) else {
                continue;
            };
            let Some(way) = c.functions.ways.get(&name) else {
                out.functions.plain.insert(name);
                continue;
            };
            for call in &way.calls {
                match call {
                    To::Fixture(n) | To::Function(n) => next.push(n.clone()),
                    To::Of(..) => out
                        .classes
                        .extend(c.classes.iter().map(|(n, c)| (n.clone(), c.clone()))),
                    _ => {}
                }
            }
            out.functions.ways.insert(name, way.clone());
        }
        out
    }
}

impl Family {
    /// The full name of what `path` leads to in the file at `at`. The empty
    /// name is of no class: it is not known which it leads to.
    fn resolve(
        &self,
        family: &str,
        at: &str,
        path: &str,
        skip: &BTreeSet<String>,
    ) -> Option<String> {
        let mut all = candidates(family, at, path);
        if family == "python" {
            all.retain(|c| {
                c.split_once(':')
                    .is_some_and(|(m, _)| self.modules.contains(m))
            });
            if all.len() > 1 {
                return Some(String::new());
            }
        }
        let mut found = all
            .into_iter()
            .filter(|c| {
                self.by_name.contains_key(c) || (skip.contains(bare(c)) && self.functions.has(c))
            })
            .collect::<Vec<_>>();
        found.dedup();
        let first = found.first()?;
        // The innermost of Ruby's modules has it, and an import comes before
        // Java's package. Which of C#'s namespaces is meant does not show.
        let one = found.len() == 1 || family != "csharp";
        Some(if one { first.clone() } else { String::new() })
    }

    fn settle(
        &mut self,
        family: &str,
        files: &[(&'static str, String, BTreeSet<String>)],
        skip: &BTreeSet<String>,
    ) {
        self.functions.retain(skip);
        let mut ways = std::mem::take(&mut self.functions.ways);
        for (name, way) in &mut ways {
            // A function's file is in its name.
            let at = name.split_once(':').map_or("", |(m, _)| m);
            let at = if family == "python" {
                format!("{at}.py")
            } else {
                at.to_string()
            };
            self.settle_way(family, &at, way, skip);
        }
        self.functions.ways = ways;
        let mut list = std::mem::take(&mut self.list);
        for (_, file, class) in &mut list {
            let at = &files[*file].1;
            for b in &mut class.bases {
                // Where it leads nowhere its last name will do.
                *b = self
                    .resolve(family, at, b, skip)
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| format!("?:{}", bare(b)));
            }
            class.methods.retain(skip);
            for way in class.methods.ways.values_mut() {
                self.settle_way(family, at, way, skip);
            }
        }
        self.list = list;
        // A class that skips, what inherits from one, and what else that is
        // made of.
        let below = below(self.list.iter().enumerate().map(|(i, (_, _, c))| (i, c)));
        let mut keep: BTreeSet<usize> = BTreeSet::new();
        let mut next: Vec<usize> = (0..self.list.len())
            .filter(|&i| {
                let class = &self.list[i].2;
                !class.methods.ways.is_empty() || class.has_own_word()
            })
            .collect();
        while let Some(i) = next.pop() {
            if keep.insert(i) {
                next.extend(below.get(bare(&self.list[i].0)).into_iter().flatten());
            }
        }
        let mut next: Vec<usize> = keep.iter().copied().collect();
        while let Some(i) = next.pop() {
            for b in &self.list[i].2.bases {
                if let Some(&Some(b)) = self.by_name.get(b)
                    && keep.insert(b)
                {
                    next.push(b);
                }
            }
        }
        let mut list = Vec::new();
        for (i, entry) in std::mem::take(&mut self.list).into_iter().enumerate() {
            if keep.contains(&i) {
                list.push(entry);
            }
        }
        // Several of one name stay as such.
        let mut by_name: BTreeMap<String, Option<usize>> = BTreeMap::new();
        for (i, (name, ..)) in list.iter().enumerate() {
            let one = self.by_name.get(name).copied().flatten().map(|_| i);
            by_name.insert(name.clone(), one);
        }
        self.by_name = by_name;
        self.list = list;
    }

    fn settle_way(&self, family: &str, at: &str, way: &mut Way, skip: &BTreeSet<String>) {
        for c in &mut way.calls {
            if let To::Function(path) | To::Of(path, _) = c
                && let Some(key) = self.resolve(family, at, path, skip)
            {
                *path = key;
            }
        }
    }

    /// Adds to `out` what its `leads` lead to, and what the classes at `own`
    /// inherit from.
    fn gather(&self, out: &mut Parked, own: &[usize]) {
        let mut functions: Vec<&str> = Vec::new();
        let mut classes: Vec<&str> = own.iter().map(|&i| self.list[i].0.as_str()).collect();
        let leads: Vec<String> = out.leads.values().cloned().collect();
        for key in &leads {
            functions.push(key);
            classes.push(key);
        }
        let most = MAX_STEPS.max(leads.len() + own.len()) + MAX_BASES;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = classes.pop() {
            let Some(at) = self.by_name.get(name) else {
                continue;
            };
            if seen.len() >= most || !seen.insert(name) {
                continue;
            }
            let class = at.map(|i| &self.list[i].2);
            for way in class.into_iter().flat_map(|c| c.methods.ways.values()) {
                for call in &way.calls {
                    match call {
                        To::Function(path) => functions.push(path),
                        To::Of(path, _) => classes.push(path),
                        _ => {}
                    }
                }
            }
            classes.extend(
                class
                    .iter()
                    .flat_map(|c| c.bases.iter().map(String::as_str)),
            );
            out.classes.insert(name.to_string(), class.cloned());
        }
        while let Some(name) = functions.pop() {
            if out.functions.has(name) || out.functions.ways.len() >= most {
                continue;
            }
            if self.functions.plain.contains(name) {
                out.functions.plain.insert(name.to_string());
            }
            let Some(way) = self.functions.ways.get(name) else {
                continue;
            };
            functions.extend(way.calls.iter().filter_map(|c| match c {
                To::Function(path) => Some(path.as_str()),
                _ => None,
            }));
            out.functions.ways.insert(name.to_string(), way.clone());
        }
    }
}

/// A class of the file at hand, or the file itself.
struct Place {
    name: String,
    /// Rows, from 0.
    rows: (usize, usize),
    /// The class around it, whose hooks run for its tests too.
    outer: Option<usize>,
    /// The class around it, whatever the hooks.
    inside: Option<usize>,
    /// Under a condition, it may not be the class of its name.
    certain: bool,
    class: Class,
    /// The fixtures its tests are given otherwise.
    given: Given,
}

/// What `parametrize` gives a test in place of the fixtures of those names:
/// `None` when that does not show.
type Given = Option<BTreeSet<String>>;

/// A `describe` block, or the file.
#[derive(Clone)]
struct Group {
    rows: (usize, usize),
    outer: Option<usize>,
    /// Its hooks, as they are called, and the line of each.
    hooks: Vec<(String, usize, Way)>,
    /// The name others include it by, and those it includes.
    shared: Option<String>,
    includes: Vec<String>,
    /// The modules whose methods it has, as paths.
    modules: Vec<String>,
}

/// A function that may be a test.
struct Own {
    row: usize,
    place: Option<usize>,
    /// The block it stands in.
    group: usize,
    way: Way,
    given: Given,
    /// Python: where one of its subtests skips, when all that it does is in
    /// subtests that do.
    parts: Option<usize>,
}

/// All that is read of a file.
#[derive(Default)]
struct Read {
    places: Vec<Place>,
    groups: Vec<Group>,
    functions: Named,
    always: BTreeSet<String>,
    tests: BTreeMap<String, Vec<Own>>,
    /// As [`Place::given`], for the whole file.
    given: Given,
}

impl Read {
    fn shared(self) -> Parked {
        let mut asks = BTreeSet::new();
        let mut ask = |way: &Way| {
            for c in &way.calls {
                if let To::Function(path) | To::Of(path, _) = c {
                    asks.insert(path.clone());
                }
            }
        };
        for own in self.tests.values().flatten() {
            ask(&own.way);
        }
        for way in self.functions.ways.values() {
            ask(way);
        }
        let mut classes: BTreeMap<String, Option<Class>> = BTreeMap::new();
        for p in self.places {
            for way in p.class.methods.ways.values() {
                ask(way);
            }
            let one = p.certain && !classes.contains_key(&p.name);
            classes.insert(p.name, one.then_some(p.class));
        }
        for c in classes.values().flatten() {
            asks.extend(c.bases.iter().cloned());
        }
        for g in self.groups {
            asks.extend(g.modules);
        }
        Parked {
            classes,
            functions: self.functions,
            always: self.always,
            asks,
            ..Parked::default()
        }
    }
}

/// Marks the tests that a hook, or a function they call, always skips.
/// Go's are marked where they are read, with the subtests.
pub fn mark(
    language: Language,
    root: Node<'_>,
    source: &str,
    file: &str,
    package: Option<&Parked>,
    out: &mut FileAnalysis,
) {
    if matches!(language, Language::Go | Language::Rust) || out.tests.iter().all(|t| t.skipped) {
        return;
    }
    // Most files have no word that skips a test, and are told of none.
    if package.is_none_or(Parked::is_empty) && !read::may_skip(source) {
        return;
    }
    let mut read = read::read_file(language, root, source);
    let tests = std::mem::take(&mut read.tests);
    let groups = read.groups.clone();
    let mut whole = read.given.clone();
    // Each class by its own place in the file; its bases by their names, in
    // the file first.
    let places: Vec<Place> = read
        .places
        .iter()
        .map(|p| Place {
            name: p.name.clone(),
            rows: p.rows,
            outer: p.outer,
            inside: p.inside,
            certain: p.certain,
            class: p.class.clone(),
            given: p.given.clone(),
        })
        .collect();
    let own = read.shared();
    // A file read on its own knows only its own classes.
    let alone;
    let words = std::cell::OnceCell::new();
    let rest = match package {
        Some(p) => p,
        None => {
            let mut one = Repository::default();
            let mut parked = own.clone();
            parked.prune(language);
            one.add(language, file, parked);
            one.settle();
            alone = one.seen_by(language, file, || {
                words.get_or_init(|| super::identifier_tokens(source))
            });
            &alone
        }
    };
    if rest.functions.plain.contains(GENERATES) {
        whole = None;
    }
    let world = World {
        language,
        own: &own,
        rest: Some(rest),
    };
    // Which of several classes of one name the runner sees is not known.
    // Ruby adds to a class wherever it is written again.
    let decided = |p: &Place| {
        let here = own.classes.get(&p.name).is_some_and(Option::is_some);
        here && (language != Language::Ruby || world.class(&p.name).is_some())
    };
    let by_place: Vec<Option<Hook>> = places
        .iter()
        .map(|p| {
            let hook = world.hooks_park(&p.name, &p.class).filter(|_| decided(p))?;
            (!world.revived(&p.name, &hook)).then_some(hook)
        })
        .collect();
    let words = own_words(&groups, &world);
    let by_group = groups_park(&groups, &words, &world);
    // A fixture of the class comes before one of the file or of a
    // `conftest.py` that has its name.
    let nearer: Vec<BTreeSet<&str>> = places
        .iter()
        .map(|p| {
            let line = match language {
                Language::Python => world.line_of(&p.name, &p.class),
                _ => Vec::new(),
            };
            let methods = line.iter().flat_map(|(_, c)| c.iter().map(|c| &c.methods));
            methods
                .flat_map(|m| m.plain.iter().chain(m.ways.keys()))
                .filter(|n| n.starts_with(FIXTURE))
                .map(String::as_str)
                .collect()
        })
        .collect();
    let here = own.always.iter().filter(|n| !is_conftest_hook(n));
    let whole_file = here.chain(&rest.always).find_map(|name| {
        let Found::Way(way, _) = world.function(name) else {
            return None;
        };
        let proof = world.parks(way, &[], usize::MAX)?;
        let here = own.functions.has(name);
        let mut through = (*proof.through).clone();
        through.insert(name.clone());
        Some(Hook {
            name: shown(name).trim_start_matches(':').to_string(),
            line: (proof.line > 0 && here).then_some(proof.line),
            through: through.into(),
            member: proof.member,
        })
    });
    let spans: Vec<(usize, usize)> = places.iter().map(|p| p.rows).collect();
    let innermost = innermost(
        &spans,
        out.tests.iter().map(|t| (t.line - 1, t.end_line - 1)),
    );
    let group_spans: Vec<(usize, usize)> = groups.iter().map(|g| g.rows).collect();
    let in_group = self::innermost(
        &group_spans,
        out.tests.iter().map(|t| (t.line - 1, t.end_line - 1)),
    );

    let mut parked: BTreeSet<(usize, String)> = BTreeSet::new();
    let mut findings = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    // What each class inherits from, asked once for all of its tests.
    let mut ancestry: BTreeMap<usize, Vec<Step<'_>>> = BTreeMap::new();
    for (i, t) in out.tests.iter_mut().enumerate() {
        if t.skipped {
            continue;
        }
        let own_test = tests.get(&t.name).and_then(|at| {
            let mut here = at
                .iter()
                .filter(|o| (t.line - 1..t.end_line).contains(&o.row));
            here.next().filter(|_| here.next().is_none())
        });
        // A fixture that `parametrize` takes the place of does not run.
        let stands = |hook: &Hook| {
            let given = |g: &Given| match g {
                Some(names) => names.iter().any(|n| hook.through.contains(n)),
                None => hook.through.iter().any(|n| n.starts_with(FIXTURE)),
            };
            let around = std::iter::successors(innermost[i], |&p| places[p].inside).take(MAX_BASES);
            language != Language::Python
                || !(given(&whole)
                    || around.into_iter().any(|p| given(&places[p].given))
                    || own_test.is_none_or(|o| given(&o.given)))
        };
        // An heir of a class around the test has the one inside it as well.
        let revived = |hook: &Hook| {
            hook.is_open()
                && std::iter::successors(innermost[i], |&p| places[p].inside)
                    .take(MAX_BASES)
                    .any(|p| world.revived(&places[p].name, hook))
        };
        let holds = |hook: &Hook| stands(hook) && !revived(hook);
        let mut hook = whole_file.clone().filter(holds).filter(|h| {
            innermost[i].is_none_or(|p| !h.through.iter().any(|n| nearer[p].contains(n.as_str())))
        });
        // `@Nested`: the hooks of the class around it run as well.
        let mut place = innermost[i];
        while let (None, Some(p)) = (&hook, place) {
            hook = by_place[p].clone().filter(holds);
            place = places[p].outer;
        }
        if hook.is_none() {
            hook = in_group[i].and_then(|g| by_group[g].clone());
        }
        // What the test itself calls or asks for.
        let mut called = false;
        if hook.is_none()
            && let Some(o) = own_test
            && o.way.skips.is_none()
            && !o.way.calls.is_empty()
        {
            let class = o.place.map(|p| &places[p]);
            let line: &[Step<'_>] = match o.place {
                Some(at) => ancestry.entry(at).or_insert_with(|| {
                    let p = &places[at];
                    match decided(p) {
                        true => world.line_of(&p.name, &p.class),
                        false => vec![(p.name.as_str(), None)],
                    }
                }),
                None => &[],
            };
            hook = o.way.calls.iter().find_map(|c| {
                let Found::Way(way, depth) = world.find(c, line, 0) else {
                    return None;
                };
                let proof = world.parks(way, line, depth)?;
                let mut through = (*proof.through).clone();
                through.insert(c.name().to_string());
                let hook = Hook {
                    name: shown(c.name()).to_string(),
                    line: None,
                    through: through.into(),
                    member: proof.member || depth != usize::MAX,
                };
                let hidden = in_group[i]
                    .is_some_and(|g| hook.through.iter().any(|n| words[g].contains(n.as_str())));
                (holds(&hook) && !hidden && !class.is_some_and(|p| world.revived(&p.name, &hook)))
                    .then_some(hook)
            });
            called = hook.is_some();
        }
        // By itself, in every subtest it has.
        let parts = own_test.and_then(|o| o.parts);
        let why = match (&hook, parts) {
            (Some(hook), _) => {
                let at = hook
                    .line
                    .map(|l| format!(" (line {l})"))
                    .unwrap_or_default();
                let what = if called {
                    "it calls or asks for"
                } else {
                    "its set-up,"
                };
                format!("{what} `{}`{at}, always skips", hook.name)
            }
            (None, Some(line)) => format!("all its subtests always skip (line {line})"),
            (None, None) => continue,
        };
        t.skipped = true;
        parked.insert((t.line, t.name.clone()));
        let (line, name) = (t.line, &t.name);
        let mut finding = super::make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            root,
            name,
            format!("Test `{name}` never runs: {why}"),
            source,
        );
        finding.line = line;
        finding.column = 1;
        let text = lines.get(line - 1).copied().unwrap_or("");
        finding.snippet = super::clip_chars(text.trim(), 200);
        findings.push(finding);
    }
    if parked.is_empty() {
        return;
    }
    // A test that never runs has no need to assert.
    out.findings.retain(|f| {
        f.kind != FindingKind::AssertionlessTest || !parked.contains(&(f.line, f.symbol.clone()))
    });
    out.findings.extend(findings);
}

/// The words of a framework that the modules each group includes, or one
/// around it does, have methods of.
fn own_words(groups: &[Group], world: &World<'_>) -> Vec<BTreeSet<&'static str>> {
    let mut out: Vec<BTreeSet<&'static str>> = Vec::with_capacity(groups.len());
    for g in groups {
        let mut words = g.outer.map(|o| out[o].clone()).unwrap_or_default();
        for m in &g.modules {
            let Some(class) = world.class(m) else {
                continue;
            };
            for (_, c) in world.line_of(m, class) {
                let has = |w: &&&str| c.is_some_and(|c| c.methods.has(w));
                words.extend(WORDS.iter().filter(has));
            }
        }
        out.push(words);
    }
    out
}

/// The hook that skips the tests of each group, its own or one around it.
/// `words` are the ones each has a method of.
fn groups_park(groups: &[Group], words: &[BTreeSet<&str>], world: &World<'_>) -> Vec<Option<Hook>> {
    let known: BTreeSet<&str> = groups.iter().filter_map(|g| g.shared.as_deref()).collect();
    // A context of another file may define the word a hook skips by.
    let mut strange: Vec<bool> = Vec::with_capacity(groups.len());
    for g in groups {
        let own = g.includes.iter().any(|i| !known.contains(i.as_str()));
        strange.push(own || g.outer.is_some_and(|o| strange[o]));
    }
    let own = |i: usize, g: &Group| {
        g.hooks.iter().find_map(|(name, line, way)| {
            let proof = world.parks(way, &[], usize::MAX)?;
            if proof.through.iter().any(|n| words[i].contains(n.as_str())) {
                return None;
            }
            (!strange[i] || proof.through.iter().all(|n| n == "skip")).then(|| Hook {
                name: name.clone(),
                line: Some(*line),
                through: proof.through,
                member: proof.member,
            })
        })
    };
    // Of two contexts of one name, which is included is not known.
    let mut shared: BTreeMap<&str, Option<Hook>> = BTreeMap::new();
    for (i, g) in groups.iter().enumerate() {
        if let Some(name) = &g.shared {
            let hook = own(i, g);
            shared.entry(name).and_modify(|h| *h = None).or_insert(hook);
        }
    }
    let mut out: Vec<Option<Hook>> = Vec::with_capacity(groups.len());
    for (i, g) in groups.iter().enumerate() {
        // An outer group comes before those inside it.
        let hook = g
            .outer
            .and_then(|o| out[o].clone())
            .or_else(|| own(i, g))
            .or_else(|| {
                g.includes
                    .iter()
                    .find_map(|i| shared.get(i.as_str())?.clone())
            });
        out.push(hook);
    }
    out
}

/// The last of `spans` to begin that holds each of `tests`. The spans are in
/// document order and nest. One that begins or ends within a row it shares
/// with the test may not hold it: it is not taken to, unless it is all there
/// is on that row.
fn innermost(
    spans: &[(usize, usize)],
    tests: impl Iterator<Item = (usize, usize)>,
) -> Vec<Option<usize>> {
    let tests: Vec<(usize, usize)> = tests.collect();
    let mut order: Vec<usize> = (0..tests.len()).collect();
    order.sort_by_key(|&i| tests[i]);
    let mut out = vec![None; tests.len()];
    let mut open: Vec<usize> = Vec::new();
    let mut next = 0;
    for i in order {
        let (from, to) = tests[i];
        while next < spans.len() && spans[next].0 <= from {
            open.push(next);
            next += 1;
        }
        while open.last().is_some_and(|&s| spans[s].1 < from) {
            open.pop();
        }
        out[i] = open
            .iter()
            .rev()
            .take(MAX_BASES)
            .copied()
            .find(|&s| spans[s].1 >= to);
    }
    out
}
