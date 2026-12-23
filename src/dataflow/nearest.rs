//! Judges a call by the definition it names.
//!
//! Two files of a package may each have a `check`, one that asserts and one
//! that was emptied, and a file may have several: a method of each of two
//! classes, one nested in a test, one that overrides another. A test is
//! credited with what the definition nearest to its call does: in the
//! innermost scope that has one, in its own class or what that extends, in
//! its file, and then where its imports say.
//!
//! [`verdicts`] gives, for the files of a repository, what each call that
//! names a function of the repository comes to. A call it says nothing about
//! (on a value of unknown type, through an import that is not resolved) is
//! judged by the name alone, as [`super::helpers::FileHelpers`] does.

use super::assertion::Family;
use super::defs::{ANY, Call, DEEPEST, Def, Defs, Kind, PARAM, Scope, Verdict};
use super::helpers::{BY_ITSELF, way_to_fail};
use super::owners::{LONGEST, links};
use crate::index::{Import, ImportKind};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// The calls of one file that name a definition, by where they start and
/// end.
pub type Verdicts = BTreeMap<(u32, u32), Verdict>;

/// How far up a class its ancestors are followed.
const ANCESTORS: usize = 64;
/// How many types of one name are told apart.
const NAMESAKES: usize = 64;
/// How many steps the type of an expression may take.
const STEPS: usize = 6;
/// How many bodies are read again for a class that overrides what they call.
const AGAIN: usize = 200_000;

/// One file, as [`verdicts`] needs it.
pub(crate) struct File<'a> {
    pub path: &'a str,
    pub defs: &'a Defs,
    pub imports: &'a [Import],
    /// Java, Kotlin, C#: its package or namespace.
    pub package: &'a str,
    /// The files its imports resolve to.
    pub deps: Option<&'a BTreeSet<String>>,
    /// The files whose helpers it shares.
    pub group: String,
    /// Test code: only its functions are helpers of another file's tests.
    pub support: bool,
}

type DefRef = (u32, u32);
/// A scope of a file: for a type, the type.
type Place = (u32, u32);
/// A definition, and the class it was called on where that overrides
/// something it calls.
type Node = (DefRef, Option<Place>);
/// The functions of a type and all it extends, the nearest first.
type Members<'a> = Rc<ByName<'a>>;
type ByName<'a> = HashMap<&'a str, Vec<(usize, Place, &'a [u32])>>;
/// What was worked out before.
type Known<K, V> = RefCell<HashMap<K, V>>;

struct Engine<'a> {
    files: &'a [File<'a>],
    by_path: HashMap<&'a str, u32>,
    /// Types by the files that share helpers, and by name alone.
    grouped: HashMap<(&'a str, &'a str), Vec<Place>>,
    named: HashMap<&'a str, Vec<Place>>,
    /// Functions outside any type, by package (Kotlin), directory and clause
    /// (Go) or test tree (Ruby).
    free: HashMap<(String, &'a str), Vec<DefRef>>,
    /// Python: the `conftest.py` of each directory.
    conftest: HashMap<&'a str, u32>,
    imports: Vec<HashMap<&'a str, Vec<&'a Import>>>,
    ancestors: RefCell<HashMap<Place, Rc<Vec<Place>>>>,
    members: RefCell<HashMap<Place, Members<'a>>>,
    types: Known<(u32, u32, &'a str), Option<Place>>,
    overrides: RefCell<HashMap<(Place, Place), bool>>,
    /// Each expression and lambda once for every number of steps left:
    /// asked for by all that is nested in one or chained to it, their
    /// number would double with each level.
    typed: Known<(From, &'a str, usize), Option<Place>>,
    receivers: Known<(Place, Option<Place>, usize), Receiver>,
    /// For a function of an abstract type, those that take its place.
    replaced: HashMap<(Place, &'a str), Vec<DefRef>>,
}

/// Where a call came from: the scope, and the class `self` is one of when
/// that is known to be another than the one the code is written in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct From {
    at: Place,
    me: Option<Place>,
}

/// What a call names.
#[derive(Default)]
struct Named {
    defs: Vec<DefRef>,
    /// The type it was called on.
    on: Option<Place>,
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn last_segment(text: &str) -> &str {
    text.rsplit(['.', ':']).next().unwrap_or(text)
}

/// The names a file can be imported by, last first: `helpers`, `tests` for
/// `tests/helpers.py`, and for `tests/helpers/__init__.py`.
fn segments(path: &str) -> impl Iterator<Item = &str> {
    let stem = path.rsplit_once('.').map_or(path, |(s, _)| s);
    let stem = stem.strip_suffix(".test").unwrap_or(stem);
    let whole = ["/__init__", "/index", "/mod"]
        .iter()
        .find_map(|w| stem.strip_suffix(w))
        .unwrap_or(stem);
    whole.rsplit('/')
}

impl<'a> Engine<'a> {
    fn new(files: &'a [File<'a>]) -> Self {
        let mut e = Engine {
            files,
            by_path: HashMap::new(),
            grouped: HashMap::new(),
            named: HashMap::new(),
            free: HashMap::new(),
            conftest: HashMap::new(),
            imports: Vec::with_capacity(files.len()),
            ancestors: RefCell::default(),
            members: RefCell::default(),
            types: RefCell::default(),
            overrides: RefCell::default(),
            typed: RefCell::default(),
            receivers: RefCell::default(),
            replaced: HashMap::new(),
        };
        for (i, f) in files.iter().enumerate() {
            let i = i as u32;
            e.by_path.insert(f.path, i);
            if f.path.rsplit('/').next() == Some("conftest.py") {
                e.conftest.insert(directory(f.path), i);
            }
            for s in &f.defs.scopes {
                for (name, ids) in &s.types {
                    let places = ids.iter().map(|t| (i, *t));
                    e.named
                        .entry(name.as_str())
                        .or_default()
                        .extend(places.clone());
                    e.grouped
                        .entry((f.group.as_str(), name.as_str()))
                        .or_default()
                        .extend(places);
                }
            }
            if let Some(key) = e.sharing(f)
                && let Some(top) = f.defs.scopes.first()
            {
                for (name, ids) in &top.names {
                    e.free
                        .entry((key.clone(), name.as_str()))
                        .or_default()
                        .extend(ids.iter().map(|d| (i, *d)));
                }
            }
            let mut locals: HashMap<&str, Vec<&Import>> = HashMap::new();
            for imp in f.imports {
                locals.entry(imp.local.as_str()).or_default().push(imp);
            }
            e.imports.push(locals);
        }
        let mut replaced: HashMap<(Place, &'a str), Vec<DefRef>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            for (t, s) in f.defs.scopes.iter().enumerate() {
                if s.kind != Kind::Type || s.bases.is_empty() || s.names.is_empty() {
                    continue;
                }
                let t = (i as u32, t as u32);
                for a in e.ancestors_of(t).iter().filter(|a| **a != t) {
                    let above = e.scope(*a);
                    if !above.partial {
                        continue;
                    }
                    for (name, ids) in &s.names {
                        if above.names.contains_key(name) {
                            replaced
                                .entry((*a, name.as_str()))
                                .or_default()
                                .extend(ids.iter().map(|d| (t.0, *d)));
                        }
                    }
                }
            }
        }
        e.replaced = replaced;
        e
    }

    /// What the functions a file declares outside any type are shared by, in
    /// the languages where no import is needed.
    fn sharing(&self, f: &File<'_>) -> Option<String> {
        match f.defs.family? {
            Family::Kotlin => Some(format!("kt:{}", f.package)),
            Family::Go => Some(format!("{}:{}", f.group, f.defs.clause)),
            Family::Ruby => Some(f.group.clone()),
            _ => None,
        }
    }

    fn scope(&self, at: Place) -> &'a Scope {
        &self.files[at.0 as usize].defs.scopes[at.1 as usize]
    }

    fn def(&self, d: DefRef) -> &'a Def {
        &self.files[d.0 as usize].defs.defs[d.1 as usize]
    }

    fn family(&self, file: u32) -> Family {
        self.files[file as usize]
            .defs
            .family
            .unwrap_or(Family::Python)
    }

    /// `at` and the scopes around it, the innermost first.
    fn outward(&self, at: Place) -> impl Iterator<Item = Place> + '_ {
        let mut next = Some(at);
        std::iter::from_fn(move || {
            let here = next?;
            next = (here.1 != 0).then(|| (here.0, self.scope(here).parent));
            Some(here)
        })
        .take(DEEPEST)
    }

    /// The class around a scope.
    fn class_of(&self, at: Place) -> Option<Place> {
        self.outward(at).find(|s| self.scope(*s).kind == Kind::Type)
    }

    fn depends(&self, file: u32, on: u32) -> bool {
        let path = self.files[on as usize].path;
        self.files[file as usize]
            .deps
            .is_some_and(|d| d.contains(path))
    }

    /// The type `written` names in a scope.
    fn find_type(&self, at: Place, written: &'a str) -> Option<Place> {
        let written = written.split(['<', '[', '?']).next().unwrap_or(written);
        let key = (at.0, at.1, written);
        if let Some(known) = self.types.borrow().get(&key) {
            return *known;
        }
        let found = self.look_for_type(at, written);
        self.types.borrow_mut().insert(key, found);
        found
    }

    fn look_for_type(&self, at: Place, written: &'a str) -> Option<Place> {
        let name = last_segment(written);
        if name.is_empty() {
            return None;
        }
        let package = written[..written.len() - name.len()].trim_end_matches(['.', ':']);
        for s in self.outward(at) {
            if let Some(t) = self.scope(s).types.get(name) {
                return t.last().map(|t| (at.0, *t));
            }
        }
        let file = &self.files[at.0 as usize];
        // Renamed by its import, or named by it.
        for imp in self.imports[at.0 as usize].get(name).into_iter().flatten() {
            let what = match &imp.kind {
                ImportKind::Name(n) if n != "default" => n.as_str(),
                ImportKind::Name(n) => n.as_str(),
                ImportKind::Module => last_segment(&imp.spec),
                _ => continue,
            };
            let mut found = Vec::new();
            for f in self.imported_files(at.0, imp) {
                let top = &self.files[f as usize].defs.scopes[0];
                found.extend(top.types.get(what).into_iter().flatten().map(|t| (f, *t)));
            }
            if let [only] = found[..] {
                return Some(only);
            }
        }
        let all = self.named.get(name)?;
        if all.len() > NAMESAKES {
            return None;
        }
        let mut in_file = all.iter().filter(|t| t.0 == at.0);
        if let Some(t) = in_file.next_back() {
            return Some(*t);
        }
        // By its package in full, in the package, by any other import.
        let exact = |t: &&Place| {
            let f = &self.files[t.0 as usize];
            !package.is_empty() && f.package == package
        };
        let near = |t: &&Place| {
            let f = &self.files[t.0 as usize];
            f.group == file.group && f.defs.clause == file.defs.clause
        };
        let used = |t: &&Place| self.depends(at.0, t.0);
        let choices: [&dyn Fn(&&Place) -> bool; 3] = [&exact, &near, &used];
        for choice in choices {
            let found: Vec<Place> = all.iter().filter(choice).copied().collect();
            let parts = matches!(
                self.family(at.0),
                Family::Go | Family::CSharp | Family::Ruby
            );
            match found[..] {
                [] => continue,
                [only] => return Some(only),
                [first, ..] if parts => return Some(first),
                _ => return None,
            }
        }
        None
    }

    /// The files an import names, of those it was resolved to.
    fn imported_files(&self, file: u32, imp: &Import) -> Vec<u32> {
        let Some(deps) = self.files[file as usize].deps else {
            return Vec::new();
        };
        let family = self.family(file);
        if matches!(family, Family::Kotlin) {
            // By its package, which the file's name says nothing of.
            let package = match imp.kind {
                ImportKind::Star => imp.spec.as_str(),
                _ => imp.spec.rsplit_once('.').map_or("", |(p, _)| p),
            };
            return deps
                .iter()
                .filter_map(|d| self.by_path.get(d.as_str()).copied())
                .filter(|f| self.files[*f as usize].package == package)
                .take(NAMESAKES)
                .collect();
        }
        let spec: Vec<&str> = imp
            .spec
            .split(['.', '/', ':'])
            .filter(|s| !s.is_empty() && !matches!(*s, "js" | "ts" | "mjs" | "cjs" | "index"))
            .collect();
        let agrees = |path: &str, spec: &[&str]| {
            segments(path)
                .zip(spec.iter().rev())
                .take_while(|(a, b)| a == *b)
                .count()
        };
        let mut best = 0;
        let mut found = Vec::new();
        for d in deps {
            let Some(f) = self.by_path.get(d.as_str()) else {
                continue;
            };
            let mut score = agrees(d, &spec);
            if let ImportKind::Name(n) = &imp.kind {
                // `from tests import helpers`; Rust's path ends in the name.
                let mut longer = spec.clone();
                longer.push(n);
                score = score.max(agrees(d, &longer));
            }
            if matches!(family, Family::Rust) && !spec.is_empty() {
                score = score.max(agrees(d, &spec[..spec.len() - 1]));
            }
            if family == Family::Go {
                // A package is a directory.
                score = agrees(&format!("{}.go", directory(d)), &spec);
            }
            if score == 0 || score < best {
                continue;
            }
            if score > best {
                found.clear();
                best = score;
            }
            found.push(*f);
        }
        found
    }

    /// The functions a file has under a name for others.
    fn exported(&self, file: u32, name: &str) -> Vec<DefRef> {
        let defs = self.files[file as usize].defs;
        let Some(top) = defs.scopes.first() else {
            return Vec::new();
        };
        let ids = defs.exports.get(name).or_else(|| top.names.get(name));
        ids.into_iter().flatten().map(|d| (file, *d)).collect()
    }

    /// What `name` is in the files an import names: a function, or one of a
    /// type of theirs (`import static q.Checks.check`).
    fn through(&self, file: u32, imp: &'a Import, name: &'a str, hops: usize) -> Named {
        let files = self.imported_files(file, imp);
        if matches!(self.family(file), Family::Java | Family::CSharp) {
            let class = last_segment(&imp.spec);
            for f in &files {
                if let Some(t) = self.files[*f as usize].defs.scopes[0].types.get(class)
                    && let Some(t) = t.last()
                {
                    return self.member((*f, *t), name, ANY);
                }
            }
            return Named::default();
        }
        let mut defs = Vec::new();
        for f in &files {
            defs.extend(self.exported(*f, name));
        }
        if defs.is_empty() && hops > 0 {
            // `from .checks import check`, in the package that is imported.
            for f in files.iter().take(4) {
                // The last one of a name is what it is.
                let imports = self.imports[*f as usize].get(name);
                for next in imports.into_iter().flatten().rev() {
                    if let ImportKind::Name(n) = &next.kind {
                        let found = self.through(*f, next, n, hops - 1);
                        if !found.defs.is_empty() {
                            return found;
                        }
                    }
                }
            }
        }
        Named { defs, on: None }
    }

    /// `name` in the files `file` imports: under that name, from all of a
    /// module, or through `module`.
    fn outside(&self, file: u32, module: Option<&'a str>, name: &'a str) -> Named {
        if let Some(module) = module {
            for imp in self.imports[file as usize]
                .get(module)
                .into_iter()
                .flatten()
            {
                let found = self.through(file, imp, name, 3);
                if !found.defs.is_empty() {
                    return found;
                }
            }
            // Rust: `mod common;` is no import.
            if self.family(file) == Family::Rust {
                let deps = self.files[file as usize].deps.into_iter().flatten();
                let mut files = deps
                    .filter(|d| segments(d).next() == Some(module))
                    .filter_map(|d| self.by_path.get(d.as_str()));
                if let (Some(f), None) = (files.next(), files.next()) {
                    return Named {
                        defs: self.exported(*f, name),
                        on: None,
                    };
                }
            }
            return Named::default();
        }
        let named = self.imports[file as usize].get(name);
        for imp in named.into_iter().flatten().rev() {
            let what = match &imp.kind {
                ImportKind::Name(n) => n.as_str(),
                ImportKind::Module if self.family(file) == Family::Kotlin => {
                    last_segment(&imp.spec)
                }
                _ => continue,
            };
            return self.through(file, imp, what, 3);
        }
        let stars = self.imports[file as usize].get("*");
        // Python takes the last that has the name. In Rust two that have it
        // leave open which is meant.
        let mut only: Option<Named> = None;
        for imp in stars.into_iter().flatten().rev() {
            if self.family(file) == Family::Kotlin {
                let key = (format!("kt:{}", imp.spec), name);
                if let Some(d) = self.free.get(&key) {
                    return Named {
                        defs: d.clone(),
                        on: None,
                    };
                }
            } else if imp.kind == ImportKind::Star {
                let found = self.through(file, imp, name, 0);
                if found.defs.is_empty() {
                    continue;
                }
                if self.family(file) != Family::Rust {
                    return found;
                }
                if only.as_ref().is_some_and(|o| o.defs != found.defs) {
                    return Named::default();
                }
                only = Some(found);
            }
        }
        if let Some(only) = only {
            return only;
        }
        if let Some(key) = self.sharing(&self.files[file as usize])
            && let Some(d) = self.free.get(&(key, name))
        {
            return Named {
                defs: d.clone(),
                on: None,
            };
        }
        Named::default()
    }

    /// A type and all it extends, each after what extends it.
    fn ancestors_of(&self, t: Place) -> Rc<Vec<Place>> {
        if let Some(known) = self.ancestors.borrow().get(&t) {
            return known.clone();
        }
        let mut seen: HashSet<Place> = HashSet::from([t]);
        let mut out = Vec::new();
        // Written from the end: a type, then its bases, the last first.
        let mut stack = vec![(t, 0usize, false)];
        while let Some((t, depth, done)) = stack.pop() {
            if done {
                out.push(t);
                continue;
            }
            stack.push((t, depth, true));
            if depth >= ANCESTORS {
                continue;
            }
            for b in self.above(t) {
                if seen.insert(b) {
                    stack.push((b, depth + 1, false));
                }
            }
        }
        out.reverse();
        let out = Rc::new(out);
        self.ancestors.borrow_mut().insert(t, out.clone());
        out
    }

    /// What a type extends, as it is written, and the other parts of it.
    fn above(&self, t: Place) -> Vec<Place> {
        let s = self.scope(t);
        let mut out = Vec::new();
        let parts = matches!(self.family(t.0), Family::Go | Family::CSharp | Family::Ruby);
        if parts && !s.name.is_empty() {
            let group = self.files[t.0 as usize].group.as_str();
            let name = last_segment(&s.name);
            let all = self.grouped.get(&(group, name)).into_iter().flatten();
            let clause = &self.files[t.0 as usize].defs.clause;
            out.extend(
                all.filter(|p| **p != t && self.files[p.0 as usize].defs.clause == *clause)
                    .take(NAMESAKES),
            );
        }
        let around = (t.0, s.parent);
        out.extend(s.bases.iter().filter_map(|b| self.find_type(around, b)));
        out
    }

    fn members_of(&self, t: Place) -> Members<'a> {
        if let Some(known) = self.members.borrow().get(&t) {
            return known.clone();
        }
        let mut all: ByName<'a> = HashMap::new();
        for (i, a) in self.ancestors_of(t).iter().enumerate() {
            for (name, defs) in &self.scope(*a).names {
                all.entry(name.as_str()).or_default().push((i, *a, defs));
            }
        }
        let all = Rc::new(all);
        self.members.borrow_mut().insert(t, all.clone());
        all
    }

    fn takes(&self, file: u32, defs: &[u32], args: u8) -> Vec<DefRef> {
        let all = defs.iter().map(|d| (file, *d));
        if args == ANY {
            return all.collect();
        }
        all.filter(|d| {
            let (least, most) = self.def(*d).takes;
            least <= args && args <= most
        })
        .collect()
    }

    /// The function `name` of a type: its own, or the nearest it inherits.
    fn member(&self, t: Place, name: &str, args: u8) -> Named {
        self.member_after(t, name, args, None)
    }

    /// The same, of what is above `after` in the line of `t`: `super.check()`.
    fn member_after(&self, t: Place, name: &str, args: u8, after: Option<Place>) -> Named {
        let members = self.members_of(t);
        let Some(all) = members.get(name) else {
            return Named::default();
        };
        let line = after.map(|a| (a, self.ancestors_of(t)));
        let from = line
            .and_then(|(a, line)| line.iter().position(|p| *p == a))
            .map_or(0, |i| i + 1);
        let all = &all[all.partition_point(|(i, _, _)| *i < from)..];
        // What a type of the same name in another file adds comes last.
        for last in [false, true] {
            for (_, p, defs) in all {
                if (p.0 != t.0 && self.same_type(*p, t)) != last {
                    continue;
                }
                let found = self.takes(p.0, defs, args);
                if !found.is_empty() {
                    return Named {
                        defs: found,
                        on: Some(t),
                    };
                }
            }
        }
        // None takes that many: how it is called was not understood.
        match all {
            [(_, p, defs)] => Named {
                defs: defs.iter().map(|d| (p.0, *d)).collect(),
                on: Some(t),
            },
            _ => Named::default(),
        }
    }

    fn same_type(&self, a: Place, b: Place) -> bool {
        self.scope(a).name == self.scope(b).name
    }

    /// The type of an expression, written as [`super::defs`] keeps it.
    fn type_of(&self, from: From, written: &'a str, steps: usize) -> Option<Place> {
        if steps == 0 || written.is_empty() || written == PARAM || written.len() > LONGEST {
            return None;
        }
        if let Some(name) = written.strip_prefix(':') {
            return self.find_type(from.at, name);
        }
        let key = (from, written, steps);
        if let Some(known) = self.typed.borrow().get(&key) {
            return *known;
        }
        let answer = self.look_at(from, written, steps);
        self.typed.borrow_mut().insert(key, answer);
        answer
    }

    fn look_at(&self, from: From, written: &'a str, steps: usize) -> Option<Place> {
        let written = written.trim_start_matches(['&', '*', '(']);
        let written = written.strip_prefix("await").unwrap_or(written);
        let mut ty: Option<Place> = None;
        let mut first = true;
        let mut module: Option<&'a str> = None;
        let ruby = self.family(from.at.0) == Family::Ruby;
        for (name, called) in links(written) {
            let name = name.trim_end_matches(['?', '!', ')']);
            let start = std::mem::take(&mut first);
            if start {
                let made = name
                    .strip_prefix("new")
                    .filter(|n| n.starts_with(char::is_uppercase));
                ty = match name {
                    "this" | "self" | "cls" | "Self" => from.me.or_else(|| self.class_of(from.at)),
                    _ if made.is_some() => self.find_type(from.at, made?),
                    _ if called => {
                        let found = self.bare(from, name, ANY, steps - 1);
                        match found.defs.first() {
                            Some(d) => self.returned(*d, found.on, steps - 1),
                            None => self.find_type(from.at, name),
                        }
                    }
                    _ => self
                        .variable(from, name, steps - 1)
                        .or_else(|| self.find_type(from.at, name.trim_start_matches('@'))),
                };
                if ty.is_none() {
                    // A package or a module comes before the type.
                    module = Some(name);
                }
                continue;
            }
            let Some(t) = ty else {
                // `pages.LoginPage(page)`, `com.acme.Checks`.
                module?;
                ty = self.find_type(from.at, name);
                if ty.is_none() && !name.starts_with(char::is_lowercase) {
                    return None;
                }
                continue;
            };
            if ruby && name == "new" || matches!(name, "apply" | "also") {
                continue;
            }
            ty = if called {
                let found = self.member(t, name, ANY);
                let d = found.defs.first()?;
                self.returned(*d, found.on, steps - 1)
            } else {
                let holds = self.ancestors_of(t).iter().find_map(|a| {
                    let value = self.scope(*a).vars.get(name)?;
                    self.type_of(From { at: *a, me: None }, value, steps - 1)
                });
                holds.or_else(|| {
                    let inner = self.scope(t).types.get(name)?.last()?;
                    Some((t.0, *inner))
                })
            };
            ty?;
        }
        ty
    }

    /// The type of what a function returns.
    fn returned(&self, d: DefRef, on: Option<Place>, steps: usize) -> Option<Place> {
        let def = self.def(d);
        let from = From {
            at: (d.0, def.scope),
            me: on,
        };
        self.type_of(from, &def.returns, steps)
    }

    /// The type of a variable, by its nearest declaration.
    fn variable(&self, from: From, name: &str, steps: usize) -> Option<Place> {
        let field = name.trim_start_matches('@');
        for s in self.outward(from.at) {
            if let Some(value) = self.scope(s).vars.get(field) {
                // `page = page` names itself.
                if value == field {
                    return None;
                }
                return self.type_of(From { at: s, me: from.me }, value, steps);
            }
        }
        None
    }

    /// The functions `callee` names, called from `from`.
    fn resolve(&self, from: From, callee: &'a str, args: u8, steps: usize) -> Named {
        if steps == 0 {
            return Named::default();
        }
        let family = self.family(from.at.0);
        let dot = callee.rfind('.');
        let colon = callee.rfind("::");
        let split = match (dot, colon) {
            (Some(d), Some(c)) if c > d => Some((c, 2)),
            (Some(d), _) => Some((d, 1)),
            (None, Some(c)) => Some((c, 2)),
            (None, None) => None,
        };
        let Some((at, width)) = split else {
            return self.bare(from, callee.trim_matches('`'), args, steps);
        };
        let receiver = callee[..at].trim_end_matches(['?', '!']);
        let name = callee[at + width..].trim_matches('`');
        let class = self.class_of(from.at);
        match receiver {
            "this" | "self" | "cls" | "Self" if family != Family::Rust || width == 1 => {
                return match class {
                    Some(c) => self.member(from.me.unwrap_or(c), name, args),
                    None => Named::default(),
                };
            }
            "super" | "super()" | "base" if family != Family::Rust => {
                return match class {
                    Some(c) => self.member_after(from.me.unwrap_or(c), name, args, Some(c)),
                    None => Named::default(),
                };
            }
            // Rust's paths: the module it is in, the one around that.
            "self" | "super" | "Self" => {
                if receiver == "Self" {
                    return class.map_or_else(Named::default, |c| self.member(c, name, args));
                }
                let mut modules = self
                    .outward(from.at)
                    .filter(|s| matches!(self.scope(*s).kind, Kind::Module | Kind::File));
                let here = modules.next();
                let of = if receiver == "super" {
                    modules.next()
                } else {
                    here
                };
                return match of {
                    Some(m) => self.within(m, name),
                    None => Named::default(),
                };
            }
            _ => {}
        }
        // A variable, or a type.
        if let Some(t) = self.type_of(from, receiver, steps.min(STEPS)) {
            let found = self.member(t, name, args);
            if !found.defs.is_empty() {
                return found;
            }
            if self.scope(t).kind == Kind::Module || family == Family::Rust {
                return self.within(t, name);
            }
        } else if !receiver.contains(['.', '(', ':']) && !self.held(from, receiver) {
            // A module: `helpers.check(x)`, `common::check(x)`.
            if family == Family::Rust
                && let Some(m) = self
                    .outward(from.at)
                    .find_map(|s| self.scope(s).types.get(receiver)?.last())
            {
                return self.within((from.at.0, *m), name);
            }
            let found = self.outside(from.at.0, Some(receiver), name);
            if !found.defs.is_empty() {
                return found;
            }
        }
        // An extension function is found by its own name.
        let mut found = self.bare(From { me: None, ..from }, name, args, steps - 1);
        found.defs.retain(|d| self.def(*d).extension);
        found.on = None;
        found
    }

    /// Whether a name is a variable where it is used.
    fn held(&self, from: From, name: &str) -> bool {
        self.outward(from.at)
            .any(|s| self.scope(s).vars.contains_key(name))
    }

    /// `name` in a module, by its own scope alone.
    fn within(&self, module: Place, name: &str) -> Named {
        let ids = self.scope(module).names.get(name);
        Named {
            defs: ids.into_iter().flatten().map(|d| (module.0, *d)).collect(),
            on: None,
        }
    }

    /// The functions a bare `name` names.
    fn bare(&self, from: From, name: &'a str, args: u8, steps: usize) -> Named {
        if steps == 0 {
            return Named::default();
        }
        let file = from.at.0;
        let family = self.family(file);
        let members = matches!(
            family,
            Family::Java | Family::Kotlin | Family::CSharp | Family::Ruby
        );
        let hides = !matches!(family, Family::Java | Family::Ruby);
        let mut owner = true;
        // Rust: its macros are known in the modules below them.
        let mut sees = true;
        for s in self.outward(from.at) {
            let scope = self.scope(s);
            if scope.kind == Kind::Type {
                if !members {
                    continue;
                }
                let of = if std::mem::take(&mut owner) {
                    from.me.unwrap_or(s)
                } else {
                    s
                };
                let found = self.member(of, name, args);
                if !found.defs.is_empty() {
                    return found;
                }
                continue;
            }
            if !sees && !name.ends_with('!') {
                break;
            }
            if let Some(ids) = scope.names.get(name) {
                let imported = matches!(family, Family::Python | Family::JavaScript)
                    && s.1 == 0
                    && self.imports[file as usize].contains_key(name);
                // Bound twice by the file: neither is known to be meant.
                if imported {
                    return Named::default();
                }
                let found = self.takes(file, ids, args);
                if !found.is_empty() {
                    return Named {
                        defs: found,
                        on: None,
                    };
                }
            }
            if let Some(value) = scope.vars.get(name).filter(|_| hides) {
                if value == PARAM && family == Family::Python {
                    return self.fixture(file, name);
                }
                // A property of a class or a file does not hide a function.
                if !members || matches!(scope.kind, Kind::Function | Kind::Lambda) {
                    return Named::default();
                }
            }
            if scope.kind == Kind::Lambda {
                match self.receiver(from, s, steps) {
                    Receiver::None => {}
                    Receiver::Unknown => return Named::default(),
                    Receiver::Of(t) => {
                        let found = self.member(t, name, args);
                        if !found.defs.is_empty() {
                            return found;
                        }
                    }
                }
            }
            if scope.kind == Kind::Module {
                sees = scope.bases.iter().any(|b| b == "super");
            }
        }
        if !sees {
            return Named::default();
        }
        // What a Ruby file includes everywhere.
        if family == Family::Ruby {
            let found = self.member((file, 0), name, args);
            if !found.defs.is_empty() {
                return found;
            }
        }
        let mut found = self.outside(file, None, name);
        if args != ANY {
            let fits: Vec<DefRef> = found
                .defs
                .iter()
                .copied()
                .filter(|d| {
                    let (least, most) = self.def(*d).takes;
                    least <= args && args <= most
                })
                .collect();
            if !fits.is_empty() {
                found.defs = fits;
            }
        }
        found
    }

    /// The fixture a test's parameter names: in its file, or the nearest
    /// `conftest.py`.
    fn fixture(&self, file: u32, name: &str) -> Named {
        let mut files = vec![file];
        let mut dir = directory(self.files[file as usize].path);
        for _ in 0..DEEPEST {
            files.extend(self.conftest.get(dir));
            if dir.is_empty() {
                break;
            }
            dir = directory(dir);
        }
        for f in files {
            let found = self.within((f, 0), name);
            if found.defs.iter().any(|d| self.def(*d).fixture) {
                return found;
            }
        }
        Named::default()
    }

    /// What `this` is in a lambda of Kotlin's.
    fn receiver(&self, from: From, lambda: Place, steps: usize) -> Receiver {
        let key = (lambda, from.me, steps);
        if let Some(known) = self.receivers.borrow().get(&key) {
            return *known;
        }
        let answer = self.given(from, lambda, steps);
        self.receivers.borrow_mut().insert(key, answer);
        answer
    }

    fn given(&self, from: From, lambda: Place, steps: usize) -> Receiver {
        let bases = &self.scope(lambda).bases;
        let [callee, first] = &bases[..] else {
            return Receiver::None;
        };
        let around = From {
            at: (lambda.0, self.scope(lambda).parent),
            me: from.me,
        };
        let known = |t: Option<Place>| t.map_or(Receiver::Unknown, Receiver::Of);
        if callee == "with" {
            return known(self.type_of(around, first, steps.min(STEPS)));
        }
        if let Some((of, "apply" | "run")) = callee.rsplit_once('.') {
            return known(self.type_of(around, of, steps.min(STEPS)));
        }
        let found = self.resolve(around, callee, ANY, steps - 1);
        let Some(d) = found.defs.first() else {
            return Receiver::None;
        };
        match self.def(*d).gives.strip_prefix(':') {
            Some(t) => known(self.find_type((d.0, 0), t)),
            None => Receiver::None,
        }
    }

    /// Whether a type overrides something `of` could call on itself.
    fn changes(&self, t: Place, of: Place) -> bool {
        if t == of {
            return false;
        }
        if let Some(known) = self.overrides.borrow().get(&(t, of)) {
            return *known;
        }
        let known = self.members_of(of);
        let line = self.ancestors_of(t);
        let answer = line.iter().take_while(|p| **p != of).any(|p| {
            self.scope(*p)
                .names
                .keys()
                .any(|n| known.contains_key(n.as_str()))
        });
        self.overrides.borrow_mut().insert((t, of), answer);
        answer
    }

    /// The bodies a call runs, or `None` where that is not known: nothing was
    /// found, or a function whose body was not read (a test, one without a
    /// body, one of the code under test).
    fn bodies(
        &self,
        from: From,
        callee: &'a str,
        args: u8,
        again: &mut usize,
    ) -> Option<Vec<Node>> {
        let mut named = self.resolve(from, callee, args, STEPS * 2);
        if !callee.starts_with("super") {
            let name = last_segment(callee);
            let more: Vec<DefRef> = named
                .defs
                .iter()
                .filter_map(|d| {
                    let of = (d.0, self.scope((d.0, self.def(*d).scope)).parent);
                    self.replaced.get(&(of, name))
                })
                .flatten()
                .copied()
                .collect();
            named.defs.extend(more);
        }
        let named = self.meant(named)?;
        let mut out = Vec::new();
        for d in named.defs {
            let def = self.def(d);
            let foreign = d.0 != from.at.0 && !self.files[d.0 as usize].support;
            if def.judged.is_none() || foreign {
                return None;
            }
            let own = self.class_of((d.0, def.scope));
            let me = named
                .on
                .zip(own)
                .filter(|(t, own)| *again < AGAIN && self.changes(*t, *own))
                .map(|(t, _)| t);
            *again += usize::from(me.is_some());
            out.push((d, me));
        }
        Some(out)
    }

    /// The functions behind other names for them, or `None` where one is not
    /// known.
    fn meant(&self, mut named: Named) -> Option<Named> {
        for _ in 0..4 {
            if named.defs.is_empty() {
                return None;
            }
            if named.defs.iter().all(|d| self.def(*d).of.is_empty()) {
                return Some(named);
            }
            let mut next = Named::default();
            for d in named.defs {
                let def = self.def(d);
                if def.of.is_empty() {
                    next.defs.push(d);
                    continue;
                }
                let from = From {
                    at: (d.0, def.scope),
                    me: None,
                };
                let found = self.resolve(from, &def.of, ANY, STEPS);
                if found.defs.is_empty() || found.defs.contains(&d) {
                    return None;
                }
                next.on = found.on;
                next.defs.extend(found.defs);
            }
            named = next;
        }
        None
    }

    /// Python: whether a decorator of the project's catches what the
    /// function raises.
    fn swallowed(&self, d: DefRef) -> bool {
        let def = self.def(d);
        def.decorators.iter().any(|name| {
            let from = From {
                at: (d.0, self.scope((d.0, def.scope)).parent),
                me: None,
            };
            let found = self.resolve(from, name, ANY, STEPS);
            !found.defs.is_empty()
                && found
                    .defs
                    .iter()
                    .all(|d| self.def(*d).judged.as_ref().is_some_and(|j| j.swallows))
        })
    }

    /// The methods that run when a `with` enters what a class makes.
    fn entered(&self, from: From, call: &'a Call) -> Option<Vec<Node>> {
        let t = self.type_of(from, &call.callee, STEPS).or_else(|| {
            let name = last_segment(&call.callee);
            name.starts_with(char::is_uppercase)
                .then(|| self.find_type(from.at, name))
                .flatten()
        })?;
        let mut out = Vec::new();
        for name in ["__init__", "__post_init__", "__enter__", "__exit__"] {
            let with = !name.ends_with("it__") && !name.starts_with("__e");
            if with && !call.entered {
                continue;
            }
            for d in self.member(t, name, ANY).defs {
                let own = self.files[d.0 as usize].support || d.0 == from.at.0;
                if own && self.def(d).judged.is_some() {
                    out.push((d, None));
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

#[derive(Clone, Copy)]
enum Receiver {
    /// The lambda has none: `this` is what it is around it.
    None,
    Unknown,
    Of(Place),
}

/// What a body can come to by what it calls.
#[derive(Default)]
struct Reached {
    asserts: bool,
    fails: bool,
    /// It fails only by what it calls: nothing said it fails by itself.
    calls: Vec<usize>,
    ways: Vec<usize>,
    /// Assertions by their name.
    named: Vec<usize>,
    /// What it raises is caught.
    swallowed: bool,
    /// It calls what sounds like a check and is found nowhere.
    open: bool,
}

/// What each call of each file comes to. `by_name` says, for a callee of a
/// file that is not resolved, whether a function of that name asserts.
pub(crate) fn verdicts<'a>(
    files: &'a [File<'a>],
    by_name: &dyn Fn(usize, &str) -> bool,
) -> Vec<Verdicts> {
    let e = Engine::new(files);
    let mut again = 0usize;
    // Every body that is reached, and its place in `nodes`.
    let mut ids: HashMap<Node, usize> = HashMap::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut id = |n: Node, nodes: &mut Vec<Node>| {
        *ids.entry(n).or_insert_with(|| {
            nodes.push(n);
            nodes.len() - 1
        })
    };
    let mut calls: Vec<(usize, &Call, Vec<usize>)> = Vec::new();
    for (i, f) in files.iter().enumerate() {
        for c in &f.defs.calls {
            let from = From {
                at: (i as u32, c.scope),
                me: None,
            };
            let mut found = e.bodies(from, &c.callee, c.args, &mut again);
            if found.is_none() && f.defs.family == Some(Family::Python) {
                found = e.entered(from, c);
            }
            if let Some(found) = found {
                let found = found.into_iter().map(|n| id(n, &mut nodes)).collect();
                calls.push((i, c, found));
            }
        }
    }
    let mut reached: Vec<Reached> = Vec::new();
    let mut at = 0;
    while at < nodes.len() {
        let (d, me) = nodes[at];
        at += 1;
        let def = e.def(d);
        let Some(j) = &def.judged else {
            reached.push(Reached::default());
            continue;
        };
        let from = From {
            at: (d.0, def.scope),
            me,
        };
        if !def.decorators.is_empty() && e.swallowed(d) {
            reached.push(Reached {
                swallowed: true,
                ..Reached::default()
            });
            continue;
        }
        // Named like an assertion, and not a call that can be looked up.
        let other = |c: &&String| !j.calls.iter().any(|(k, _)| k == *c);
        let mut r = Reached {
            asserts: j.asserts || j.named.iter().any(|c| other(&c)),
            fails: j.ways.as_ref().is_none_or(|w| w.contains(BY_ITSELF)),
            ..Reached::default()
        };
        // The same name with several numbers of arguments, side by side.
        for (callee, args) in &j.calls {
            let way = j.ways.as_ref().is_some_and(|w| w.contains(callee));
            // `same(a, b)` says nothing of what it does; its body does. One
            // that sounds like a check and is no way to fail compares a
            // value with itself.
            let plain = j.ways.is_some() && way_to_fail(callee).is_none();
            let named = j.named.contains(callee);
            match e.bodies(from, callee, *args, &mut again) {
                Some(found) => {
                    for n in found {
                        let n = id(n, &mut nodes);
                        r.calls.push(n);
                        if way || plain {
                            r.ways.push(n);
                        }
                        if named && j.ways.is_some() {
                            r.named.push(n);
                        }
                    }
                }
                None => {
                    let checks = named || by_name(d.0 as usize, callee);
                    r.asserts |= checks;
                    r.fails |= way || (plain && checks);
                    r.open |= !checks && way_to_fail(callee).is_some();
                }
            }
        }
        // A way that is no call as such: a macro in a macro.
        for w in j.ways.iter().flatten().filter(|w| *w != BY_ITSELF) {
            if j.calls.iter().any(|(c, _)| c == w) {
                continue;
            }
            match e.bodies(from, w, ANY, &mut again) {
                Some(found) => {
                    let found = found.into_iter().map(|n| id(n, &mut nodes));
                    r.ways.extend(found);
                }
                None => r.fails = true,
            }
        }
        reached.push(r);
    }
    // From what can fail, and then from what asserts, to what calls it.
    let fails = spread(
        &reached,
        |r| r.fails,
        |r| &r.ways,
        |n| !reached[n].swallowed,
    );
    let checks = |r: &Reached| r.asserts || r.named.iter().any(|n| fails[*n]);
    let asserts = spread(&reached, checks, |r| &r.calls, |n| fails[n]);
    let open = spread(&reached, |r| r.open, |r| &r.calls, |_| true);
    let mut out: Vec<Verdicts> = files.iter().map(|_| Verdicts::new()).collect();
    for (file, c, found) in calls {
        // A generator that nobody asks for a value runs nothing.
        let runs = |n: &&usize| !(c.alone && e.def(nodes[**n].0).lazy);
        let v = Verdict {
            asserts: found.iter().filter(runs).any(|n| asserts[*n]),
            fails: found.iter().filter(runs).any(|n| fails[*n]),
        };
        // What it does is not known: its name decides.
        if !v.asserts && found.iter().any(|n| open[*n]) {
            continue;
        }
        out[file].insert(c.span, v);
    }
    out
}

/// [`verdicts`], for a file read on its own.
pub(crate) fn alone(defs: &Defs, by_name: &dyn Fn(&str) -> bool) -> Verdicts {
    if defs.is_empty() {
        return Verdicts::new();
    }
    let file = [File {
        path: "",
        defs,
        imports: &[],
        package: "",
        deps: None,
        group: String::new(),
        support: true,
    }];
    verdicts(&file, &|_, c| by_name(c))
        .pop()
        .unwrap_or_default()
}

/// The bodies for which `by_itself` holds, and all that call one through
/// `calls`, as long as `may` holds of them.
fn spread(
    all: &[Reached],
    by_itself: impl Fn(&Reached) -> bool,
    calls: impl Fn(&Reached) -> &Vec<usize>,
    may: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut callers: Vec<Vec<usize>> = all.iter().map(|_| Vec::new()).collect();
    for (i, r) in all.iter().enumerate() {
        for c in calls(r) {
            callers[*c].push(i);
        }
    }
    let mut holds = vec![false; all.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, r) in all.iter().enumerate() {
        if by_itself(r) && may(i) {
            holds[i] = true;
            open.push(i);
        }
    }
    while let Some(i) = open.pop() {
        for c in std::mem::take(&mut callers[i]) {
            if !holds[c] && may(c) {
                holds[c] = true;
                open.push(c);
            }
        }
    }
    holds
}
