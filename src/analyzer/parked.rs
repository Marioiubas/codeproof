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

use super::node_text;
use crate::language::Language;
use crate::model::{FileAnalysis, FindingKind, Severity};
use crate::walk::{Visit, preorder, preorder_with};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// How many calls of a function are followed, how many classes a class is
/// taken to inherit from, and how many functions are looked at for one test.
/// Past them a hook is not judged.
const MAX_CALLS: usize = 40;
const MAX_BASES: usize = 50;
const MAX_STEPS: usize = 300;

/// Written before the name of what a hook calls in the class it inherits
/// from, and before the name of a pytest fixture.
const SUPER: &str = "super ";
const FIXTURE: &str = "@";

/// What a function does before it can end.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Way {
    /// The line it skips on.
    pub skips: Option<usize>,
    /// What it calls until then, whatever happens.
    pub calls: Vec<String>,
    /// The runner calls it for every test, or once before them.
    pub hook: bool,
}

/// What the hooks of a class are read from.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Class {
    pub bases: Vec<String>,
    pub methods: BTreeMap<String, Way>,
}

/// The hooks and helpers of a file that other files' tests may run.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Parked {
    /// By name; `None` when several classes have it.
    pub classes: BTreeMap<String, Option<Class>>,
    /// Functions of no class. Pytest's fixtures are among them, as `@name`.
    pub functions: BTreeMap<String, Way>,
    /// The fixtures that pytest runs for every test.
    pub always: BTreeSet<String>,
}

impl Parked {
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.functions.is_empty() && self.always.is_empty()
    }

    /// Adds what another file of the same Go package declares. A type's
    /// methods may be in any of them.
    pub fn extend(&mut self, other: &Parked) {
        for (name, class) in &other.classes {
            let own = self
                .classes
                .entry(name.clone())
                .or_insert_with(|| Some(Class::default()));
            match (own, class) {
                (Some(own), Some(class)) => {
                    for b in &class.bases {
                        if !own.bases.contains(b) {
                            own.bases.push(b.clone());
                        }
                    }
                    for (m, way) in &class.methods {
                        own.methods.entry(m.clone()).or_insert_with(|| way.clone());
                    }
                }
                (own, _) => *own = None,
            }
        }
        for (name, way) in &other.functions {
            self.functions
                .entry(name.clone())
                .or_insert_with(|| way.clone());
        }
        self.always.extend(other.always.iter().cloned());
    }

    /// The functions of no class that always skip the test they are given.
    pub fn parking(&self) -> BTreeSet<String> {
        self.functions
            .iter()
            .filter(|(_, way)| self.parks(way, &[], 0).is_some())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// The hook that skips every test of the class named `class`.
    pub fn class_parks(&self, class: &str) -> Option<Hook> {
        let own = self.classes.get(class)?.as_ref()?;
        self.hooks_park(class, own)
    }

    /// `class` and what it inherits from, the nearest first.
    fn line_of<'a>(&'a self, name: &'a str, class: &'a Class) -> Vec<(&'a str, &'a Class)> {
        let mut line: Vec<(&str, &Class)> = Vec::new();
        let mut seen: BTreeSet<&str> = [name].into();
        let mut next = vec![(name, class)];
        while let Some((name, class)) = next.pop() {
            line.push((name, class));
            if line.len() == MAX_BASES {
                break;
            }
            for b in class.bases.iter().rev() {
                if let Some((b, Some(c))) = self.classes.get_key_value(b.as_str())
                    && seen.insert(b)
                {
                    next.push((b, c));
                }
            }
        }
        line
    }

    fn hooks_park(&self, name: &str, class: &Class) -> Option<Hook> {
        let line = self.line_of(name, class);
        for (depth, (owner, c)) in line.iter().enumerate() {
            for (m, way) in c.methods.iter().filter(|(_, w)| w.hook) {
                // One that a class nearer to the test has replaced is only
                // run if that one calls it.
                if line[..depth].iter().any(|(_, c)| c.methods.contains_key(m)) {
                    continue;
                }
                if let Some(at) = self.parks(way, &line, depth) {
                    return Some(Hook {
                        name: match depth {
                            0 => shown(m).to_string(),
                            _ => format!("{owner}.{}", shown(m)),
                        },
                        // Another class may be in another file.
                        line: (at > 0 && depth == 0).then_some(at),
                    });
                }
            }
        }
        None
    }

    /// Whether a function that goes `way` always skips, and the line if it
    /// is known: 0 otherwise. `line` are the classes of the test, and `depth`
    /// says which of them the function is in.
    fn parks(&self, way: &Way, line: &[(&str, &Class)], depth: usize) -> Option<usize> {
        if way.skips.is_some() {
            return way.skips;
        }
        let mut next: Vec<(&str, usize)> = way.calls.iter().map(|c| (c.as_str(), depth)).collect();
        let mut seen: BTreeSet<(&str, usize)> = BTreeSet::new();
        while let Some((call, depth)) = next.pop() {
            if !seen.insert((call, depth)) {
                continue;
            }
            if seen.len() > MAX_STEPS {
                return None;
            }
            let method = |name: &str, from: usize| {
                line.iter()
                    .enumerate()
                    .skip(from)
                    .find_map(|(i, (_, c))| c.methods.get(name).map(|w| (w, i)))
            };
            let found = if let Some(name) = call.strip_prefix(SUPER) {
                method(name, depth + 1)
            } else if let Some((class, name)) = call.split_once('.') {
                self.classes
                    .get(class)
                    .and_then(|c| c.as_ref()?.methods.get(name))
                    .map(|w| (w, line.len()))
            } else {
                method(call, 0).or_else(|| self.functions.get(call).map(|w| (w, line.len())))
            };
            let Some((way, depth)) = found else { continue };
            if way.skips.is_some() {
                return Some(0);
            }
            next.extend(way.calls.iter().map(|c| (c.as_str(), depth)));
        }
        None
    }

    /// Drops what cannot be why a test is skipped: most files have hooks,
    /// and few of them skip.
    fn prune(&mut self, own: bool) {
        // The last name of each function that skips, or may by what it calls.
        let mut skip: BTreeSet<String> = BTreeSet::new();
        let last = |c: &str| c.rsplit(['.', ' ']).next().unwrap_or(c).to_string();
        loop {
            let before = skip.len();
            let methods = self.classes.values().flatten().flat_map(|c| &c.methods);
            let more: Vec<String> = methods
                .chain(&self.functions)
                .filter(|(n, w)| {
                    !skip.contains(*n)
                        && (w.skips.is_some() || w.calls.iter().any(|c| skip.contains(&last(c))))
                })
                .map(|(n, _)| n.clone())
                .collect();
            skip.extend(more);
            if skip.len() == before {
                break;
            }
        }
        // Another file may have what a hook of this one calls.
        self.functions
            .retain(|n, w| skip.contains(n) || (own && w.hook && !w.calls.is_empty()));
        self.always.retain(|n| self.functions.contains_key(n));
        for class in self.classes.values_mut().flatten() {
            class.methods.retain(|n, w| w.hook || skip.contains(n));
        }
        if own {
            self.classes.retain(|_, c| {
                c.as_ref()
                    .is_none_or(|c| !c.methods.is_empty() || !c.bases.is_empty())
            });
            return;
        }
        // Of the whole repository: a class that skips, and what inherits
        // from one.
        let mut keep: BTreeSet<String> = self
            .classes
            .iter()
            .filter(|(_, c)| {
                c.as_ref().is_some_and(|c| {
                    c.methods.iter().any(|(n, w)| {
                        w.skips.is_some()
                            || skip.contains(n)
                            || w.calls.iter().any(|c| skip.contains(&last(c)))
                    })
                })
            })
            .map(|(n, _)| n.clone())
            .collect();
        loop {
            let before = keep.len();
            let more: Vec<String> = self
                .classes
                .iter()
                .filter(|(n, c)| {
                    !keep.contains(*n)
                        && c.as_ref()
                            .is_some_and(|c| c.bases.iter().any(|b| keep.contains(b)))
                })
                .map(|(n, _)| n.clone())
                .collect();
            keep.extend(more);
            if keep.len() == before {
                break;
            }
        }
        self.classes.retain(|n, _| keep.contains(n));
    }
}

/// `setup do` has no name of its own.
fn shown(method: &str) -> &str {
    method.split('#').next().unwrap_or(method)
}

/// The hook that skips a test.
#[derive(Debug, Clone)]
pub struct Hook {
    pub name: String,
    pub line: Option<usize>,
}

/// What the files of the repository say, by language and place.
#[derive(Debug, Default)]
pub struct Repository {
    /// Classes of any file; the functions stay with their own.
    classes: BTreeMap<&'static str, Parked>,
    /// Each `conftest.py`'s fixtures, by its directory.
    conftests: BTreeMap<String, Parked>,
    /// Python functions that always skip, by module and name.
    helpers: BTreeMap<(String, String), Way>,
}

impl Repository {
    /// Takes in what `parked` says of the file at `rel_path`.
    pub fn add(&mut self, language: Language, rel_path: &str, parked: Parked) {
        if parked.is_empty() || language == Language::Go {
            return;
        }
        if language == Language::Python {
            for (name, way) in &parked.functions {
                if way.skips.is_some() && !name.starts_with(FIXTURE) {
                    let module = super::python_module(rel_path).to_string();
                    self.helpers.insert((module, name.clone()), way.clone());
                }
            }
            if let Some(dir) = rel_path.strip_suffix("conftest.py") {
                self.conftests.insert(
                    dir.trim_end_matches('/').to_string(),
                    Parked {
                        classes: BTreeMap::new(),
                        ..parked.clone()
                    },
                );
            }
        }
        let all = self
            .classes
            .entry(crate::packs::language_family(language))
            .or_default();
        for (name, class) in parked.classes {
            all.classes
                .entry(name)
                .and_modify(|c| {
                    // Two of the same name that say the same are one.
                    if *c != class {
                        *c = None;
                    }
                })
                .or_insert(class);
        }
    }

    /// Leaves only what may skip a test.
    pub fn settle(&mut self) {
        for all in self.classes.values_mut() {
            all.prune(false);
        }
        self.classes.retain(|_, p| !p.classes.is_empty());
    }

    /// What the tests of the file at `rel_path` may inherit, `names` being
    /// the words in it.
    pub fn seen_by(&self, language: Language, rel_path: &str, source: &str) -> Parked {
        let mut out = Parked::default();
        if let Some(all) = self.classes.get(crate::packs::language_family(language)) {
            let names = super::identifier_tokens(source);
            let mut next: Vec<&String> = all
                .classes
                .keys()
                .filter(|c| names.contains(c.as_str()))
                .collect();
            while let Some(name) = next.pop() {
                if out.classes.contains_key(name) {
                    continue;
                }
                let class = all.classes.get(name).cloned().flatten();
                if let Some((_, Some(c))) = all.classes.get_key_value(name) {
                    next.extend(c.bases.iter().filter(|b| all.classes.contains_key(*b)));
                }
                out.classes.insert(name.clone(), class);
            }
        }
        if language != Language::Python {
            return out;
        }
        if !self.helpers.is_empty() {
            for (module, name, local) in crate::dataflow::helpers::python_from_imports(source) {
                if let Some(way) = self.helpers.get(&(module.to_string(), name.to_string())) {
                    out.functions.insert(local.to_string(), way.clone());
                }
            }
        }
        // The nearest `conftest.py` has the last word on a fixture.
        let mut dir = rel_path;
        while !self.conftests.is_empty() {
            dir = dir.rsplit_once('/').map_or("", |(d, _)| d);
            if let Some(c) = self.conftests.get(dir) {
                for (name, way) in &c.functions {
                    out.functions
                        .entry(name.clone())
                        .or_insert_with(|| way.clone());
                }
                out.always.extend(c.always.iter().cloned());
            }
            if dir.is_empty() {
                break;
            }
        }
        out
    }
}

/// A class of the file at hand, or the file itself.
struct Place {
    name: String,
    /// Rows, from 0.
    rows: (usize, usize),
    /// The class around it, whose hooks run for its tests too.
    outer: Option<usize>,
    class: Class,
}

/// A `describe` block, or the file.
struct Group {
    rows: (usize, usize),
    outer: Option<usize>,
    /// Its hooks, as they are called, and the line of each.
    hooks: Vec<(String, usize, Way)>,
    /// The name others include it by, and those it includes.
    shared: Option<String>,
    includes: Vec<String>,
}

/// All that is read of a file.
#[derive(Default)]
struct Read {
    places: Vec<Place>,
    groups: Vec<Group>,
    functions: BTreeMap<String, Way>,
    always: BTreeSet<String>,
    /// The functions that may be tests, by name: row, class and way.
    tests: BTreeMap<String, Vec<(usize, Option<usize>, Way)>>,
}

/// What `root` says about skipping, for the other files.
pub fn read(language: Language, root: Node<'_>, source: &str) -> Parked {
    let mut parked = read_file(language, root, source).shared();
    parked.prune(true);
    parked
}

impl Read {
    fn shared(self) -> Parked {
        let mut classes: BTreeMap<String, Option<Class>> = BTreeMap::new();
        for p in self.places {
            classes
                .entry(p.name)
                .and_modify(|c| *c = None)
                .or_insert(Some(p.class));
        }
        Parked {
            classes,
            functions: self.functions,
            always: self.always,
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
    let mut read = read_file(language, root, source);
    let tests = std::mem::take(&mut read.tests);
    let groups = std::mem::take(&mut read.groups);
    // Each class by its own place in the file; its bases by their names, in
    // the file first.
    let places: Vec<Place> = read
        .places
        .iter()
        .map(|p| Place {
            name: p.name.clone(),
            rows: p.rows,
            outer: p.outer,
            class: p.class.clone(),
        })
        .collect();
    let mut all = read.shared();
    if let Some(p) = package {
        for (name, class) in &p.classes {
            all.classes
                .entry(name.clone())
                .or_insert_with(|| class.clone());
        }
        for (name, way) in &p.functions {
            all.functions
                .entry(name.clone())
                .or_insert_with(|| way.clone());
        }
        all.always.extend(p.always.iter().cloned());
    }
    let by_place: Vec<Option<Hook>> = places
        .iter()
        .map(|p| all.hooks_park(&p.name, &p.class))
        .collect();
    let by_group = groups_park(&groups, &all);
    let whole_file = all.always.iter().find_map(|name| {
        let way = all.functions.get(name)?;
        let at = all.parks(way, &[], 0)?;
        Some(Hook {
            name: shown(name.trim_start_matches(FIXTURE)).to_string(),
            line: (at > 0 && !package.is_some_and(|p| p.functions.get(name) == Some(way)))
                .then_some(at),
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
    for (i, t) in out.tests.iter_mut().enumerate() {
        if t.skipped {
            continue;
        }
        let mut hook = whole_file.clone();
        // `@Nested`: the hooks of the class around it run as well.
        let mut place = innermost[i];
        while let (None, Some(p)) = (&hook, place) {
            hook = by_place[p].clone();
            place = places[p].outer;
        }
        if hook.is_none() {
            hook = in_group[i].and_then(|g| by_group[g].clone());
        }
        // What the test itself calls or asks for.
        let own = tests.get(&t.name).and_then(|at| {
            let mut here = at
                .iter()
                .filter(|(row, ..)| (t.line - 1..t.end_line).contains(row));
            here.next().filter(|_| here.next().is_none())
        });
        let mut called = false;
        if hook.is_none()
            && let Some((_, place, way)) = own
            && way.skips.is_none()
        {
            let line = place
                .map(|p| all.line_of(&places[p].name, &places[p].class))
                .unwrap_or_default();
            let by = way.calls.iter().find(|c| {
                let one = Way {
                    calls: vec![(*c).clone()],
                    ..Way::default()
                };
                all.parks(&one, &line, 0).is_some()
            });
            called = by.is_some();
            hook = by.map(|c| Hook {
                name: c
                    .trim_start_matches(FIXTURE)
                    .trim_start_matches(SUPER)
                    .to_string(),
                line: None,
            });
        }
        let Some(hook) = hook else { continue };
        t.skipped = true;
        parked.insert((t.line, t.name.clone()));
        let at = hook
            .line
            .map(|l| format!(" (line {l})"))
            .unwrap_or_default();
        let what = if called {
            "it calls or asks for"
        } else {
            "its set-up,"
        };
        let (line, name) = (t.line, &t.name);
        let mut finding = super::make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            root,
            name,
            format!(
                "Test `{name}` never runs: {what} `{}`{at}, always skips",
                hook.name
            ),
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

/// The hook that skips the tests of each group, its own or one around it.
fn groups_park(groups: &[Group], all: &Parked) -> Vec<Option<Hook>> {
    let own = |g: &Group| {
        g.hooks.iter().find_map(|(name, line, way)| {
            all.parks(way, &[], 0).map(|_| Hook {
                name: name.clone(),
                line: Some(*line),
            })
        })
    };
    let mut shared: BTreeMap<&str, Hook> = BTreeMap::new();
    for g in groups {
        if let (Some(name), Some(hook)) = (&g.shared, own(g)) {
            shared.insert(name, hook);
        }
    }
    let mut out: Vec<Option<Hook>> = Vec::with_capacity(groups.len());
    for g in groups {
        // An outer group comes before those inside it.
        let hook = g
            .outer
            .and_then(|o| out[o].clone())
            .or_else(|| own(g))
            .or_else(|| {
                g.includes
                    .iter()
                    .find_map(|i| shared.get(i.as_str()).cloned())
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

/// What a call is of: `self.needs_db`, and its arguments.
struct Call<'t, 's> {
    callee: &'s str,
    args: Vec<Node<'t>>,
}

/// Reads the functions of one file.
struct Reader<'s> {
    language: Language,
    source: &'s str,
    /// `from pytest import skip`: what `skip(…)` is.
    imports_skip: bool,
}

impl<'s> Reader<'s> {
    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    /// The call `n` is, unless its callee is as long as a chain that need
    /// not be read again for each of its links.
    fn call<'t>(&self, n: Node<'t>) -> Option<Call<'t, 's>> {
        const LONGEST: usize = 160;
        let args = |list: Option<Node<'t>>| -> Vec<Node<'t>> {
            let Some(list) = list else { return Vec::new() };
            let mut w = list.walk();
            list.named_children(&mut w)
                .filter(|a| !a.kind().contains("comment"))
                .take(4)
                .collect()
        };
        let short = |from: usize, to: usize| {
            (to - from <= LONGEST)
                .then(|| self.source.get(from..to))
                .flatten()
                .map(str::trim)
        };
        let (callee, args) = match (self.language, n.kind()) {
            // A bare word is a call in Ruby: `skip`.
            (Language::Ruby, "identifier") => (self.text(n), Vec::new()),
            (Language::Ruby, "super") => ("super", Vec::new()),
            (Language::Ruby, "call") => {
                let m = n.child_by_field_name("method")?;
                let from = n
                    .child_by_field_name("receiver")
                    .map_or(m.start_byte(), |r| r.start_byte());
                (
                    short(from, m.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            (Language::Java, "method_invocation") => {
                let m = n.child_by_field_name("name")?;
                (
                    short(n.start_byte(), m.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            (Language::Kotlin, "call_expression") => {
                let f = n.child(0)?;
                let mut w = n.walk();
                let list = n
                    .named_children(&mut w)
                    .find(|c| c.kind() == "value_arguments");
                (short(f.start_byte(), f.end_byte())?, args(list))
            }
            (Language::CSharp, "invocation_expression")
            | (Language::Python, "call")
            | (
                Language::JavaScript | Language::TypeScript | Language::Tsx | Language::Go,
                "call_expression",
            ) => {
                let f = n.child_by_field_name("function")?;
                (
                    short(f.start_byte(), f.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            _ => return None,
        };
        Some(Call { callee, args })
    }

    /// Whether `call` skips the test that is running, whatever is the case.
    /// `handles` are what the function was given that a test is skipped
    /// through (`t` in Go).
    fn skips(&self, call: &Call<'_, '_>, handles: &[String]) -> bool {
        let c = call.callee;
        let last = c.rsplit(['.', ':']).next().unwrap_or(c);
        let on = c[..c.len() - last.len()].trim_end_matches(['.', ':', '?']);
        // An argument, without the name it may be given by (`condition:`).
        let arg = |i: usize| {
            call.args.get(i).map(|a| {
                let t = self.text(*a);
                t.split_once(": ").map_or(t, |(_, v)| v.trim())
            })
        };
        let given = |value: &str| (0..2).any(|i| arg(i) == Some(value));
        match self.language {
            Language::Python => {
                c == "pytest.skip"
                    || (c == "skip" && self.imports_skip)
                    || (last == "skipTest" && matches!(on, "self" | "case" | "testcase"))
            }
            Language::Ruby => match c {
                "skip" | "omit" | "pend" | "pending" => true,
                "raise" => arg(0).is_some_and(|a| {
                    a.starts_with("Minitest::Skip") || a.starts_with("RSpec::Core::Pending")
                }),
                _ => false,
            },
            Language::Java | Language::Kotlin => match last {
                // JUnit 4 has the message first, JUnit 5 last.
                "assumeTrue" => given("false"),
                "assumeFalse" => given("true"),
                "abort" => on.ends_with("Assumptions"),
                _ => false,
            },
            Language::CSharp => match (on.rsplit('.').next().unwrap_or(on), last) {
                ("Assert", "Ignore" | "Inconclusive" | "Skip") => true,
                ("Assert", "SkipWhen") | ("Skip", "If") => arg(0) == Some("true"),
                ("Assert", "SkipUnless") | ("Skip", "IfNot") | ("Assume", "That") => {
                    arg(0) == Some("false")
                }
                _ => false,
            },
            Language::JavaScript | Language::TypeScript | Language::Tsx => match (on, last) {
                ("", "pending") => true,
                // Playwright's, which has a title and a function where it
                // declares a test.
                ("test", "skip" | "fixme") => {
                    call.args.is_empty()
                        || arg(0) == Some("true")
                        || (call.args.len() == 1
                            && matches!(call.args[0].kind(), "string" | "template_string"))
                }
                (on, "skip") => handles.iter().any(|h| h == on),
                _ => false,
            },
            Language::Go => {
                matches!(last, "Skip" | "Skipf" | "SkipNow") && handles.iter().any(|h| h == on)
            }
            Language::Rust => false,
        }
    }

    /// Whether what `n` raises is a skip.
    fn raises_skip(&self, n: Node<'_>) -> bool {
        let text = self.text(n);
        let text = text.get(..text.len().min(200)).unwrap_or("");
        let text = ["raise", "throw"]
            .iter()
            .find_map(|w| text.strip_prefix(w))
            .unwrap_or(text)
            .trim_start();
        let text = text.strip_prefix("new ").unwrap_or(text).trim_start();
        let name = text.split(['(', ' ', '\n', ';', '{']).next().unwrap_or("");
        let last = name.rsplit('.').next().unwrap_or(name);
        match self.language {
            Language::Python => last == "SkipTest" || name == "pytest.skip.Exception",
            Language::Java | Language::Kotlin => matches!(
                last,
                "TestAbortedException" | "AssumptionViolatedException" | "SkipException"
            ),
            Language::CSharp => matches!(
                last,
                "IgnoreException"
                    | "InconclusiveException"
                    | "AssertInconclusiveException"
                    | "SkipException"
            ),
            _ => false,
        }
    }

    /// What is written where a function's code would run later, or for
    /// something else.
    fn is_closure(&self, kind: &str) -> bool {
        match kind {
            "block" | "do_block" => self.language == Language::Ruby,
            _ => matches!(
                kind,
                "lambda"
                    | "lambda_expression"
                    | "anonymous_method_expression"
                    | "arrow_function"
                    | "function_expression"
                    | "function"
                    | "generator_function"
                    | "func_literal"
                    | "lambda_literal"
                    | "annotated_lambda"
                    | "anonymous_function"
                    | "object_literal"
                    | "class_body"
                    | "class"
                    | "module"
                    | "method"
                    | "singleton_method"
                    | "function_definition"
                    | "class_definition"
                    | "function_declaration"
                    | "generator_function_declaration"
                    | "class_declaration"
                    | "local_function_statement"
                    | "generator_expression"
                    | "list_comprehension"
                    | "set_comprehension"
                    | "dictionary_comprehension"
            ),
        }
    }

    /// An expression whose parts are not all evaluated.
    fn is_choice(&self, n: Node<'_>) -> bool {
        match n.kind() {
            "conditional_expression"
            | "ternary_expression"
            | "boolean_operator"
            | "conditional"
            | "if_modifier"
            | "unless_modifier"
            | "rescue_modifier"
            | "if_expression"
            | "when_expression"
            | "try_expression"
            | "switch_expression"
            | "if"
            | "unless"
            | "case"
            | "begin" => n.is_named(),
            "binary_expression" | "binary" | "logical_expression" => n
                .child_by_field_name("operator")
                .or_else(|| n.child(1))
                .is_some_and(|o| matches!(self.text(o), "&&" | "||" | "??" | "?:" | "and" | "or")),
            _ => false,
        }
    }

    /// A statement that runs what is in it only sometimes, or catches what
    /// it raises.
    fn is_compound(&self, kind: &str) -> bool {
        matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "for_in_statement"
                | "enhanced_for_statement"
                | "foreach_statement"
                | "for_each_statement"
                | "while_statement"
                | "do_statement"
                | "do_while_statement"
                | "try_statement"
                | "try_with_resources_statement"
                | "switch_statement"
                | "match_statement"
                | "expression_switch_statement"
                | "type_switch_statement"
                | "select_statement"
                | "if_expression"
                | "when_expression"
                | "try_expression"
                | "switch_expression"
                | "if"
                | "unless"
                | "case"
                | "case_match"
                | "while"
                | "until"
                | "for"
                | "begin"
                | "rescue"
                | "ensure"
                | "else"
                | "if_modifier"
                | "unless_modifier"
                | "while_modifier"
                | "until_modifier"
                | "rescue_modifier"
        )
    }

    /// The statements that `n` runs one after the other, if it is a list.
    fn in_order<'t>(&self, n: Node<'t>) -> Option<Vec<Node<'t>>> {
        let list = match n.kind() {
            "block" => self.language != Language::Ruby,
            "statement_list"
            | "body_statement"
            | "block_body"
            | "statement_block"
            | "constructor_body"
            | "function_body"
            | "arrow_expression_clause"
            | "lambda_literal"
            | "labeled_statement"
            | "parenthesized_statements" => true,
            // What a context manager or a lock is around.
            "with_statement" | "using_statement" | "lock_statement" | "synchronized_statement" => {
                let mut w = n.walk();
                return Some(n.named_children(&mut w).collect());
            }
            // `if true`.
            "if_statement" | "if" | "if_expression" => {
                let holds = n.child_by_field_name("condition").is_some_and(|c| {
                    matches!(
                        self.text(c).trim_matches(['(', ')']).trim(),
                        "true" | "True"
                    )
                });
                return holds
                    .then(|| {
                        n.child_by_field_name("consequence").or_else(|| {
                            let mut w = n.walk();
                            n.named_children(&mut w).nth(1)
                        })
                    })
                    .flatten()
                    .map(|c| vec![c]);
            }
            "then" => true,
            _ => false,
        };
        list.then(|| {
            let mut w = n.walk();
            n.named_children(&mut w).collect()
        })
    }

    /// Whether the function may end in `n`, with what follows left out.
    fn may_leave(&self, n: Node<'_>) -> bool {
        let mut leaves = false;
        preorder_with(n, false, |c, &nested| {
            if leaves {
                return None;
            }
            let kind = c.kind();
            leaves = c.is_named()
                && match kind {
                    "return_statement" | "return_expression" | "return" | "yield"
                    | "yield_statement" => true,
                    "next" | "break" => self.language == Language::Ruby && !nested,
                    _ => false,
                };
            // A `return` in a Ruby block, or in a lambda that Kotlin
            // inlines, leaves the function around it.
            let inlined = match self.language {
                Language::Ruby => matches!(kind, "block" | "do_block"),
                Language::Kotlin => matches!(kind, "lambda_literal" | "annotated_lambda"),
                _ => false,
            };
            if self.is_closure(kind) && !inlined && c.id() != n.id() {
                return None;
            }
            Some(nested || inlined)
        });
        leaves
    }

    /// What a function with this body does before it can end.
    fn way(&self, body: Node<'_>, handles: &[String], name: &str) -> Way {
        let mut way = Way::default();
        let mut next = vec![body];
        while let Some(n) = next.pop() {
            if let Some(mut list) = self.in_order(n) {
                list.reverse();
                next.extend(list);
                continue;
            }
            let kind = n.kind();
            if self.is_compound(kind) {
                if self.may_leave(n) {
                    break;
                }
                continue;
            }
            if self.is_closure(kind) || kind.contains("comment") {
                continue;
            }
            preorder(n, |c, _| {
                if way.skips.is_some() || self.is_closure(c.kind()) || self.is_choice(c) {
                    return Visit::Skip;
                }
                let raised = matches!(
                    c.kind(),
                    "raise_statement" | "throw_statement" | "throw_expression"
                ) && self.raises_skip(c);
                if raised {
                    way.skips = Some(c.start_position().row + 1);
                    return Visit::Skip;
                }
                if let Some(call) = self.call(c) {
                    if self.skips(&call, handles) {
                        way.skips = Some(c.start_position().row + 1);
                        return Visit::Skip;
                    }
                    if way.calls.len() < MAX_CALLS
                        && let Some(of) = self.own_call(&call, handles, name)
                        && !way.calls.contains(&of)
                    {
                        way.calls.push(of);
                    }
                }
                Visit::Descend
            });
            if way.skips.is_some()
                || self.may_leave(n)
                || matches!(
                    kind,
                    "raise_statement" | "throw_statement" | "throw_expression"
                )
            {
                break;
            }
        }
        way
    }

    /// How a call is looked up, when it may be of the project's own code:
    /// `needs_db`, `super setUp`, `Env.needsDb`.
    fn own_call(&self, call: &Call<'_, '_>, handles: &[String], name: &str) -> Option<String> {
        let c = call.callee;
        let word = |w: &str| {
            !w.is_empty()
                && w.len() <= 100
                && w.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '?' | '!'))
        };
        if self.language == Language::Go {
            // A helper that is given no handle skips nothing.
            let passes = call
                .args
                .iter()
                .any(|a| handles.iter().any(|h| h == self.text(*a)));
            let own = c
                .split_once('.')
                .filter(|(r, _)| handles.iter().any(|h| h.strip_suffix(".T()") == Some(*r)));
            return match own {
                Some((_, m)) => word(m).then(|| m.to_string()),
                None => (passes && word(c)).then(|| c.to_string()),
            };
        }
        if c == "super" {
            return Some(format!("{SUPER}{name}"));
        }
        let Some((on, m)) = c.rsplit_once('.') else {
            return word(c).then(|| c.to_string());
        };
        if !word(m) {
            return None;
        }
        match on {
            "self" | "this" | "cls" => Some(m.to_string()),
            "super()" | "super" | "base" => Some(format!("{SUPER}{m}")),
            _ => (word(on) && on.starts_with(|c: char| c.is_uppercase()))
                .then(|| format!("{on}.{m}")),
        }
    }
}

/// The names of a function's parameters.
fn parameters(func: Node<'_>, source: &str) -> Vec<String> {
    let Some(list) = func
        .child_by_field_name("parameters")
        .or_else(|| func.child_by_field_name("parameter"))
    else {
        return Vec::new();
    };
    if list.kind() == "identifier" {
        return vec![node_text(list, source).trim().to_string()];
    }
    let mut w = list.walk();
    list.named_children(&mut w)
        .filter_map(|p| {
            let p = p
                .child_by_field_name("name")
                .or_else(|| p.child_by_field_name("pattern"))
                .or_else(|| {
                    (p.kind() == "typed_parameter")
                        .then(|| p.named_child(0))
                        .flatten()
                })
                .unwrap_or(p);
            (p.kind() == "identifier").then(|| node_text(p, source).trim().to_string())
        })
        .collect()
}

fn read_file(language: Language, root: Node<'_>, source: &str) -> Read {
    let r = Reader {
        language,
        source,
        imports_skip: language == Language::Python
            && crate::dataflow::helpers::python_from_imports(source)
                .iter()
                .any(|(module, name, local)| {
                    *module == "pytest" && *name == "skip" && *local == "skip"
                }),
    };
    match language {
        Language::Python => r.python(root),
        Language::Ruby => r.ruby(root),
        Language::Java | Language::Kotlin | Language::CSharp => r.classes(root),
        Language::JavaScript | Language::TypeScript | Language::Tsx => r.javascript(root),
        Language::Go => r.go(root),
        Language::Rust => Read::default(),
    }
}

/// The quoted words in `text`.
fn quoted(text: &str) -> impl Iterator<Item = &str> {
    text.split(['"', '\'']).skip(1).step_by(2)
}

impl Reader<'_> {
    fn python(&self, root: Node<'_>) -> Read {
        let mut out = Read::default();
        // What a class or the module asks for every test of it.
        let uses = |text: &str| -> Vec<String> {
            text.split_once("usefixtures(")
                .map(|(_, names)| {
                    quoted(names.split(')').next().unwrap_or(""))
                        .map(|n| format!("{FIXTURE}{n}"))
                        .collect()
                })
                .unwrap_or_default()
        };
        preorder_with(
            root,
            (None::<usize>, None::<Node<'_>>),
            |n, &(place, decorated)| {
                match n.kind() {
                    "decorated_definition" => return Some((place, Some(n))),
                    "class_definition" => {
                        let bases = n
                            .child_by_field_name("superclasses")
                            .map(|s| {
                                let mut w = s.walk();
                                s.named_children(&mut w)
                                    .filter(|b| matches!(b.kind(), "identifier" | "attribute"))
                                    .map(|b| self.last_name(b))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut class = Class {
                            bases,
                            methods: BTreeMap::new(),
                        };
                        let asked = decorated
                            .map(|d| uses(self.decorators(d)))
                            .unwrap_or_default();
                        if !asked.is_empty() {
                            class.methods.insert(
                                "usefixtures#".to_string(),
                                Way {
                                    calls: asked,
                                    hook: true,
                                    ..Way::default()
                                },
                            );
                        }
                        out.places.push(self.place(n, None, class));
                        return Some((Some(out.places.len() - 1), None));
                    }
                    "function_definition" => {
                        let (Some(name), Some(body)) =
                            (n.child_by_field_name("name"), n.child_by_field_name("body"))
                        else {
                            return None;
                        };
                        let name = self.text(name);
                        let decorators = decorated.map(|d| self.decorators(d)).unwrap_or("");
                        let mut way = self.way(body, &[], name);
                        let fixture = ["@pytest.fixture", "@fixture", "@pytest_asyncio.fixture"]
                            .iter()
                            .any(|f| decorators.contains(f));
                        let test = name.starts_with("test");
                        if fixture || test {
                            // A test or fixture has the fixtures it names.
                            let asked = parameters(n, self.source)
                                .into_iter()
                                .filter(|p| !matches!(p.as_str(), "self" | "cls" | "request"))
                                .map(|p| format!("{FIXTURE}{p}"));
                            // They run before its own first line.
                            let mut calls: Vec<String> = asked.collect();
                            calls.extend(uses(decorators));
                            calls.append(&mut way.calls);
                            way.calls = calls;
                        }
                        if test {
                            out.tests.entry(name.to_string()).or_default().push((
                                n.start_position().row,
                                place,
                                way,
                            ));
                            return None;
                        }
                        if fixture {
                            let compact: String =
                                decorators.chars().filter(|c| !c.is_whitespace()).collect();
                            let known_as = compact
                                .split_once("name=")
                                .and_then(|(_, n)| quoted(n).next().map(str::to_string))
                                .unwrap_or_else(|| name.to_string());
                            let key = format!("{FIXTURE}{known_as}");
                            let always = compact.contains("autouse=True");
                            match place {
                                // One of a class is there for the class alone.
                                Some(p) => {
                                    way.hook = always;
                                    out.places[p].class.methods.insert(key, way);
                                }
                                None => {
                                    if always {
                                        out.always.insert(key.clone());
                                    }
                                    way.hook = true;
                                    out.functions.insert(key, way);
                                }
                            }
                            return None;
                        }
                        match place {
                            Some(p) => {
                                let class = &mut out.places[p].class;
                                way.hook = match name {
                                    // Only of a `TestCase`, which has a base.
                                    "setUp" | "asyncSetUp" | "setUpClass" => {
                                        !class.bases.is_empty()
                                    }
                                    "setup_method" | "setup_class" => true,
                                    _ => false,
                                };
                                class.methods.insert(name.to_string(), way);
                            }
                            None => {
                                if matches!(
                                    name,
                                    "setUpModule" | "setup_module" | "pytest_runtest_setup"
                                ) {
                                    way.hook = true;
                                    out.always.insert(name.to_string());
                                }
                                out.functions.insert(name.to_string(), way);
                            }
                        }
                        return None;
                    }
                    // `pytestmark = pytest.mark.usefixtures("db")`.
                    "assignment" if place.is_none() => {
                        let marks = n
                            .child_by_field_name("left")
                            .is_some_and(|l| self.text(l) == "pytestmark");
                        if marks && let Some(right) = n.child_by_field_name("right") {
                            let calls = uses(self.text(right));
                            if !calls.is_empty() {
                                out.always.insert("pytestmark".to_string());
                                out.functions.insert(
                                    "pytestmark".to_string(),
                                    Way {
                                        calls,
                                        hook: true,
                                        ..Way::default()
                                    },
                                );
                            }
                        }
                        return None;
                    }
                    "lambda" => return None,
                    _ => {}
                }
                Some((place, None))
            },
        );
        out
    }

    /// The text of the decorators of a definition.
    fn decorators(&self, decorated: Node<'_>) -> &str {
        let end = decorated
            .child_by_field_name("definition")
            .map_or(decorated.end_byte(), |d| d.start_byte());
        self.source
            .get(decorated.start_byte()..end)
            .unwrap_or_default()
    }

    /// `Base` of `pkg.Base<T>`.
    fn last_name(&self, n: Node<'_>) -> String {
        let text = self.text(n);
        let text = text.split(['<', '(', ' ', '\n']).next().unwrap_or(text);
        text.rsplit(['.', ':']).next().unwrap_or(text).to_string()
    }

    fn place(&self, n: Node<'_>, outer: Option<usize>, class: Class) -> Place {
        Place {
            name: n
                .child_by_field_name("name")
                .map(|name| self.last_name(name))
                .unwrap_or_default(),
            rows: (n.start_position().row, n.end_position().row),
            outer,
            class,
        }
    }

    /// Java, Kotlin and C#: hooks are known by their annotations.
    fn classes(&self, root: Node<'_>) -> Read {
        const JVM: &[&str] = &[
            "BeforeEach",
            "BeforeAll",
            "Before",
            "BeforeClass",
            "BeforeMethod",
            "BeforeTest",
            "BeforeSuite",
        ];
        const NET: &[&str] = &["SetUp", "OneTimeSetUp", "TestInitialize", "ClassInitialize"];
        let hooks = match self.language {
            Language::CSharp => NET,
            _ => JVM,
        };
        let mut out = Read::default();
        preorder_with(root, None::<usize>, |n, &place| {
            let kind = n.kind();
            match kind {
                "class_declaration" | "record_declaration" | "object_declaration" => {
                    let head = self.head(n, &["class_body", "declaration_list", "enum_class_body"]);
                    let nested = self.annotated(head, &["Nested"]);
                    let mut bases = Vec::new();
                    let mut w = n.walk();
                    for c in n.named_children(&mut w) {
                        let list = match c.kind() {
                            "superclass" | "base_list" | "delegation_specifiers" => c,
                            _ => continue,
                        };
                        let mut w = list.walk();
                        bases.extend(
                            list.named_children(&mut w)
                                .filter(|b| b.kind() != "argument_list")
                                .map(|b| self.last_name(b)),
                        );
                    }
                    let class = Class {
                        bases,
                        methods: BTreeMap::new(),
                    };
                    let place = self.place(n, place.filter(|_| nested), class);
                    out.places.push(place);
                    return Some(Some(out.places.len() - 1));
                }
                "method_declaration"
                | "function_declaration"
                | "constructor_declaration"
                | "anonymous_initializer" => {
                    let body = n.child_by_field_name("body").or_else(|| {
                        let mut w = n.walk();
                        n.named_children(&mut w)
                            .find(|c| matches!(c.kind(), "function_body" | "block"))
                    })?;
                    let name = n
                        .child_by_field_name("name")
                        .map(|name| self.text(name).trim_matches('`').to_string());
                    let Some(name) = name
                        .filter(|_| matches!(kind, "method_declaration" | "function_declaration"))
                    else {
                        // The runner makes an object for each test. A base's
                        // constructor runs whatever its heirs declare.
                        if let Some(p) = place {
                            let mut way = self.way(body, &[], "");
                            way.hook = true;
                            let row = n.start_position().row;
                            let class = &mut out.places[p];
                            let key = format!("constructor#{}{row}", class.name);
                            class.class.methods.insert(key, way);
                        }
                        return None;
                    };
                    let head = self.source.get(n.start_byte()..body.start_byte())?;
                    let mut way = self.way(body, &[], &name);
                    way.hook = self.annotated(head, hooks);
                    match place {
                        Some(p) => {
                            let test = (n.start_position().row, place, way.clone());
                            out.tests.entry(name.clone()).or_default().push(test);
                            // Overloads: which one is called is not known.
                            out.places[p]
                                .class
                                .methods
                                .entry(name)
                                .and_modify(|w| {
                                    if !w.hook {
                                        *w = Way {
                                            hook: way.hook,
                                            ..way.clone()
                                        };
                                    }
                                })
                                .or_insert(way);
                        }
                        None => {
                            out.functions.insert(name, way);
                        }
                    }
                    return None;
                }
                "lambda_literal" | "lambda_expression" | "object_creation_expression" => {
                    return None;
                }
                _ => {}
            }
            Some(place)
        });
        out
    }

    /// The text of `n` before the body among its children.
    fn head(&self, n: Node<'_>, bodies: &[&str]) -> &str {
        let mut w = n.walk();
        let end = n
            .named_children(&mut w)
            .find(|c| bodies.contains(&c.kind()))
            .map_or(n.end_byte(), |b| b.start_byte());
        self.source.get(n.start_byte()..end).unwrap_or_default()
    }

    /// Whether one of these annotations is in the head of a declaration.
    fn annotated(&self, head: &str, names: &[&str]) -> bool {
        let sign = match self.language {
            Language::CSharp => &['[', ','][..],
            _ => &['@'][..],
        };
        head.split(sign).skip(1).any(|a| {
            let name = a
                .trim_start()
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')))
                .next()
                .unwrap_or("");
            let name = name.rsplit('.').next().unwrap_or(name);
            names.contains(&name.strip_suffix("Attribute").unwrap_or(name))
        })
    }

    fn ruby(&self, root: Node<'_>) -> Read {
        const TEST: &[&str] = &["it", "specify", "example", "scenario", "test", "should"];
        let mut out = Read::default();
        out.groups.push(Group {
            rows: (0, usize::MAX),
            outer: None,
            hooks: Vec::new(),
            shared: None,
            includes: Vec::new(),
        });
        // The class, the group, and whether what stands here runs when it is
        // read: not under a condition, nor in some other block.
        preorder_with(
            root,
            (None::<usize>, 0usize, true),
            |n, &(place, group, direct)| {
                match n.kind() {
                    "class" | "module" => {
                        let bases = n
                            .child_by_field_name("superclass")
                            .and_then(|s| s.named_child(0))
                            .map(|b| vec![self.last_name(b)])
                            .unwrap_or_default();
                        let class = Class {
                            bases,
                            methods: BTreeMap::new(),
                        };
                        out.places.push(self.place(n, None, class));
                        return Some((Some(out.places.len() - 1), group, true));
                    }
                    "method" => {
                        let name = n.child_by_field_name("name")?;
                        let name = self.text(name).to_string();
                        let mut way = n
                            .child_by_field_name("body")
                            .map(|b| self.way(b, &[], &name))
                            .unwrap_or_default();
                        match place {
                            Some(p) => {
                                way.hook = matches!(name.as_str(), "setup" | "before_setup");
                                if name.starts_with("test") {
                                    out.tests.entry(name.clone()).or_default().push((
                                        n.start_position().row,
                                        place,
                                        way.clone(),
                                    ));
                                }
                                out.places[p].class.methods.insert(name, way);
                            }
                            None => {
                                out.functions.insert(name, way);
                            }
                        }
                        return None;
                    }
                    "singleton_method" => return None,
                    "call" => {
                        let (m, on) = super::ruby::call_parts(n, self.source)?;
                        let on = on.map(|r| self.text(r));
                        let block = n.child_by_field_name("block");
                        let args = self.call(n).map(|c| c.args).unwrap_or_default();
                        if !matches!(on, None | Some("RSpec" | "self")) {
                            return Some((place, group, false));
                        }
                        let shares = matches!(
                            m,
                            "shared_context" | "shared_examples" | "shared_examples_for"
                        );
                        if shares
                            || (block.is_some()
                                && super::ruby::group_description(n, self.source).is_some())
                        {
                            let named = |a: &Node<'_>| {
                                self.text(*a).trim_matches(['"', '\'', ':']).to_string()
                            };
                            out.groups.push(Group {
                                rows: (n.start_position().row, n.end_position().row),
                                outer: Some(group),
                                hooks: Vec::new(),
                                shared: shares.then(|| args.first().map(named)).flatten(),
                                includes: Vec::new(),
                            });
                            return Some((place, out.groups.len() - 1, true));
                        }
                        let mut hook = None;
                        match m {
                            "before" | "setup" | "prepend_before" | "append_before" | "let!"
                            | "around"
                                if direct =>
                            {
                                // `before(:each, :db)` is for tests so marked.
                                let all = m == "let!"
                                    || args.iter().all(|a| {
                                        matches!(
                                            self.text(*a),
                                            ":each" | ":all" | ":example" | ":context"
                                        )
                                    });
                                if let Some(b) = block.filter(|_| all) {
                                    let body = b.child_by_field_name("body");
                                    let mut way =
                                        body.map(|b| self.way(b, &[], m)).unwrap_or_default();
                                    // RSpec leaves an example that its hook
                                    // never runs pending.
                                    if m == "around" {
                                        let example = parameters(b, self.source);
                                        let ran = self.names(b, &example);
                                        way = Way {
                                            skips: (!ran).then(|| n.start_position().row + 1),
                                            ..Way::default()
                                        };
                                    }
                                    hook = Some(way);
                                } else if m == "setup" && block.is_none() {
                                    // `setup :needs_db`.
                                    let calls = args
                                        .iter()
                                        .filter_map(|a| self.text(*a).strip_prefix(':'))
                                        .map(str::to_string)
                                        .collect();
                                    hook = Some(Way {
                                        calls,
                                        ..Way::default()
                                    });
                                }
                            }
                            "include" | "prepend" if direct && place.is_some() => {
                                if let Some(p) = place {
                                    let class = &mut out.places[p].class;
                                    // Nearer than the class it extends.
                                    for a in &args {
                                        class.bases.insert(0, self.last_name(*a));
                                    }
                                }
                            }
                            "include_context" | "include_examples" if direct => {
                                out.groups[group].includes.extend(args.first().map(|a| {
                                    self.text(*a).trim_matches(['"', '\'', ':']).to_string()
                                }));
                            }
                            m if TEST.contains(&m) => {
                                if let (Some(b), Some(title)) = (
                                    block.and_then(|b| b.child_by_field_name("body")),
                                    args.first(),
                                ) {
                                    let title = self.text(*title).trim_matches(['"', '\'']);
                                    let way = self.way(b, &[], "");
                                    out.tests.entry(title.to_string()).or_default().push((
                                        n.start_position().row,
                                        place,
                                        way,
                                    ));
                                }
                                return None;
                            }
                            _ => {}
                        }
                        if let Some(way) = hook {
                            let line = n.start_position().row + 1;
                            match place {
                                // In a class it is inherited as a method is.
                                Some(p) if group == 0 => {
                                    let key = format!("{m}#{}{line}", out.places[p].name);
                                    out.places[p]
                                        .class
                                        .methods
                                        .insert(key, Way { hook: true, ..way });
                                }
                                _ => out.groups[group].hooks.push((m.to_string(), line, way)),
                            }
                            return None;
                        }
                        return Some((place, group, false));
                    }
                    kind if self.is_compound(kind) => return Some((place, group, false)),
                    _ => {}
                }
                Some((place, group, direct))
            },
        );
        out
    }

    /// Whether one of `names` is written in the body of `block`.
    fn names(&self, block: Node<'_>, names: &[String]) -> bool {
        let Some(body) = block.child_by_field_name("body") else {
            return false;
        };
        let mut found = false;
        preorder(body, |n, _| {
            // `yield`, `binding`, `instance_exec(&ex)`: any may run it.
            found |= matches!(n.kind(), "yield" | "block_argument")
                || (n.kind() == "identifier" && names.iter().any(|x| x == self.text(n)));
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    fn javascript(&self, root: Node<'_>) -> Read {
        const HOOKS: &[&str] = &[
            "before",
            "beforeEach",
            "beforeAll",
            "setup",
            "suiteSetup",
            "test.beforeEach",
            "test.beforeAll",
        ];
        let mut out = Read::default();
        out.groups.push(Group {
            rows: (0, usize::MAX),
            outer: None,
            hooks: Vec::new(),
            shared: None,
            includes: Vec::new(),
        });
        // The group, and whether what stands here is a statement of its own.
        preorder_with(root, (0usize, true), |n, &(group, direct)| {
            match n.kind() {
                "function_declaration" => {
                    // `this` is the caller's only when it is passed on, so
                    // what a helper skips by itself is `pending()`.
                    if let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    {
                        let name = self.text(name).to_string();
                        let way = self.way(body, &[], &name);
                        out.functions.insert(name, way);
                    }
                    return None;
                }
                "call_expression" => {
                    let call = self.call(n)?;
                    let func = |a: &&Node<'_>| {
                        matches!(a.kind(), "arrow_function" | "function_expression")
                    };
                    let given = call.args.iter().find(func).copied();
                    let line = n.start_position().row + 1;
                    if HOOKS.contains(&call.callee) {
                        if let Some(f) = given.filter(|_| direct)
                            && let Some(body) = f.child_by_field_name("body")
                        {
                            let mut handles = parameters(f, self.source);
                            // An arrow function has no `this` of its own.
                            if f.kind() == "function_expression" {
                                handles.push("this".to_string());
                            }
                            let way = self.way(body, &handles, "");
                            out.groups[group]
                                .hooks
                                .push((call.callee.to_string(), line, way));
                        }
                        return None;
                    }
                    // Playwright: at the head of a group it skips the group.
                    if direct
                        && matches!(call.callee, "test.skip" | "test.fixme")
                        && self.skips(&call, &[])
                    {
                        let way = Way {
                            skips: Some(line),
                            ..Way::default()
                        };
                        out.groups[group]
                            .hooks
                            .push((call.callee.to_string(), line, way));
                        return None;
                    }
                    let first = call.callee.split('.').next().unwrap_or("");
                    let suite = matches!(first, "describe" | "context" | "suite")
                        || call.callee.starts_with("test.describe");
                    if suite && given.is_some() {
                        out.groups.push(Group {
                            rows: (n.start_position().row, n.end_position().row),
                            outer: Some(group),
                            hooks: Vec::new(),
                            shared: None,
                            includes: Vec::new(),
                        });
                        return Some((out.groups.len() - 1, true));
                    }
                    return Some((group, false));
                }
                // The function a group is given is where its hooks stand.
                "arrow_function" | "function_expression" | "arguments" => {}
                kind if self.is_compound(kind) => return Some((group, false)),
                "class_declaration" | "method_definition" => return None,
                _ => {}
            }
            Some((group, direct))
        });
        out
    }

    /// Go: the helpers that are given a test, and the methods of types,
    /// which may be suites.
    fn go(&self, root: Node<'_>) -> Read {
        let mut out = Read::default();
        let mut at: BTreeMap<String, usize> = BTreeMap::new();
        let mut class = |out: &mut Read, name: String| -> usize {
            *at.entry(name.clone()).or_insert_with(|| {
                out.places.push(Place {
                    name,
                    rows: (0, 0),
                    outer: None,
                    class: Class::default(),
                });
                out.places.len() - 1
            })
        };
        let mut w = root.walk();
        for n in root.named_children(&mut w) {
            match n.kind() {
                "type_declaration" => {
                    let mut w = n.walk();
                    for spec in n.named_children(&mut w) {
                        let (Some(name), Some(ty)) = (
                            spec.child_by_field_name("name"),
                            spec.child_by_field_name("type"),
                        ) else {
                            continue;
                        };
                        let mut w = ty.walk();
                        let fields = ty
                            .named_children(&mut w)
                            .find(|f| f.kind() == "field_declaration_list");
                        let Some(fields) = fields else { continue };
                        let mut w = fields.walk();
                        let bases: Vec<String> = fields
                            .named_children(&mut w)
                            .filter(|f| f.child_by_field_name("name").is_none())
                            .filter_map(|f| f.child_by_field_name("type"))
                            .map(|t| self.last_name(t).trim_start_matches('*').to_string())
                            .collect();
                        let p = class(&mut out, self.text(name).to_string());
                        out.places[p].class.bases = bases;
                    }
                }
                "function_declaration" | "method_declaration" => {
                    let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    else {
                        continue;
                    };
                    let name = self.text(name).to_string();
                    let mut handles = super::decl::go_testing_names(n, self.source);
                    let receiver = n
                        .child_by_field_name("receiver")
                        .and_then(|r| r.named_child(0));
                    let Some(receiver) = receiver else {
                        if !handles.is_empty() && !name.starts_with("Test") {
                            let way = self.way(body, &handles, &name);
                            out.functions.insert(name, way);
                        }
                        continue;
                    };
                    let Some(ty) = receiver.child_by_field_name("type") else {
                        continue;
                    };
                    if let Some(r) = receiver.child_by_field_name("name") {
                        handles.push(format!("{}.T()", self.text(r)));
                    }
                    let mut way = self.way(body, &handles, &name);
                    way.hook = matches!(name.as_str(), "SetupSuite" | "SetupTest" | "BeforeTest");
                    let ty = self.last_name(ty).trim_start_matches('*').to_string();
                    let p = class(&mut out, ty);
                    out.places[p].class.methods.insert(name, way);
                }
                _ => {}
            }
        }
        out
    }
}
