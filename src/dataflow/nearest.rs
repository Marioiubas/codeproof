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
//! names a function of the repository comes to. That a definition does not
//! assert counts against a test only where it is certain to be the one that
//! runs: [`Engine::certain`] has the list of what that takes. A call this says
//! nothing about is judged by the name alone, as
//! [`super::helpers::FileHelpers`] does.
//!
//! Where several definitions may be the one that runs (two files that each
//! open a module, two of opposite conditions) and one of them checks something
//! while another does nothing, the call counts, and [`Splits`] names both: a
//! test that checks only through such calls earns no more than `traced`. A
//! definition that the build of the caller does not have takes no part
//! ([`Engine::in_build`]). Neither is ever a reason for credit
//! ([`verdicts`]).

use super::assertion::Family;
use super::defs::{
    ANY, ASSERTER, Call, DEEPEST, Def, Defs, EXPORTS, FIXTURE, Given, Kind, LAMBDA, OBJECT, PARAM,
    Scope, UNREAD, Verdict, go_on_some,
};
use super::helpers::{BY_ITSELF, way_to_fail};
use super::owners::{LONGEST, links};
use crate::index::{Import, ImportKind};
use crate::language::Has;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

mod macros;

/// The calls of one file that name a definition, by where they start and
/// end.
pub type Verdicts = BTreeMap<(u32, u32), Verdict>;

/// How far up a class its ancestors are followed.
const ANCESTORS: usize = 64;
/// How many types of one name are told apart.
const NAMESAKES: usize = 64;
/// How many steps the type of an expression may take.
const STEPS: usize = 6;
/// A call may name more definitions than this, all overloads of one name with
/// as many arguments. They are then kept and judged as one ([`Engine::many`]):
/// each of a thousand overloads may call that name, and a list for each call
/// of all it may mean would be a million entries.
const MANY: usize = 16;
/// The file of a [`Node`] that stands for many, which has none.
const GROUP: u32 = u32::MAX;
/// How many imports a path of Rust's is followed through.
const MODULES: usize = 6;
/// Through how many functions a closure is followed that they give back.
const MOST_GIVEN: usize = 4;
/// How many modules are looked at for one path.
const MOST_MODULES: usize = 256;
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
    /// Rust: the module tree of the project.
    pub modules: &'a crate::index::rust_mod::RustFiles,
    /// Go: whether the run has it, where that is known.
    pub built: Option<bool>,
}

type DefRef = (u32, u32);
/// Definitions a name may mean, shared by all that ask for it.
type Set = Rc<[DefRef]>;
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
type ByScope<'a> = HashMap<(Option<u32>, &'a str), Vec<(usize, &'a Import)>>;
/// Which of the functions of a name is meant, and whether another may be.
type Pick = Option<(usize, bool)>;
/// A set by where it is kept, and the type it was asked of.
type Asked<T> = (*const DefRef, Option<T>);

struct Engine<'a> {
    /// It tells no build from another: one definition under a condition is not
    /// known to be there, two of one name are not known apart.
    plain: bool,
    files: &'a [File<'a>],
    by_path: HashMap<&'a str, u32>,
    /// Types by the files that share helpers, and by name alone.
    grouped: HashMap<(&'a str, &'a str), Vec<Place>>,
    named: HashMap<&'a str, Vec<Place>>,
    /// Functions outside any type, by package (Kotlin), directory and clause
    /// (Go) or test tree (Ruby).
    free: HashMap<(String, &'a str), Set>,
    /// Python: the `conftest.py` of each directory.
    conftest: HashMap<&'a str, u32>,
    imports: Vec<HashMap<&'a str, Vec<&'a Import>>>,
    ancestors: RefCell<HashMap<Place, Rc<Vec<Place>>>>,
    members: RefCell<HashMap<Place, Members<'a>>>,
    types: Known<(u32, u32, &'a str), Option<Typed>>,
    overrides: RefCell<HashMap<(Place, Place), bool>>,
    /// Each expression and lambda once for every number of steps left:
    /// asked for by all that is nested in one or chained to it, their
    /// number would double with each level.
    typed: Known<(From, &'a str, usize), Option<Typed>>,
    receivers: Known<(Place, Option<Place>, usize), Receiver>,
    lines: Known<Place, Rc<Line<'a>>>,
    /// What each type in a line says of it: see [`Engine::clear`].
    clears: Known<Place, Rc<Clear>>,
    links: Known<Place, Rc<Link>>,
    /// Where the function that a call on a type names is among those of its
    /// name, and whether another part of that type has one as well.
    picks: Known<(Place, &'a str, u8, usize), Pick>,
    /// What extends each type of the project, and which types that extend
    /// another define a name.
    below: HashMap<Place, HashSet<Place>>,
    definers: HashMap<&'a str, Vec<Place>>,
    overridden: Known<(Place, &'a str), bool>,
    /// Names that some file puts something else in the place of.
    patched: HashSet<&'a str>,
    /// See [`Defs::remade`], [`Defs::fed`] and [`Defs::unread`].
    remade: HashSet<&'a str>,
    fed: HashSet<&'a str>,
    unread: HashSet<&'a str>,
    /// What each function of each file is declared as.
    called: Vec<Vec<&'a str>>,
    /// How many extension functions there are of a name, and the names of the
    /// functions that types have, in the languages with extensions.
    extensions: HashMap<&'a str, usize>,
    methods: HashSet<&'a str>,
    /// The project has files of another language that can extend the types
    /// of Java and Kotlin: see [`verdicts`].
    mixed: bool,
    /// What was found of large sets, by where they are kept. The set is held
    /// with it, so that no other comes to be in its place.
    taken: Known<(u32, *const u32, u8), Set>,
    fitting: Known<(*const DefRef, u8), (Set, Set)>,
    extending: Known<Asked<(Place, bool)>, (Set, Named)>,
    grouped_as: Known<(Asked<Place>, u32), (Set, Option<Node>)>,
    /// What the nodes of [`GROUP`] stand for.
    groups: RefCell<Vec<Rc<[Node]>>>,
    /// Cypress: its commands, which every test of the project can call.
    commands: HashMap<&'a str, Set>,
    /// JavaScript: whether a file's checks are Playwright's.
    playwright: Known<u32, bool>,
    /// Rust: see [`Engine::imports_by_scope`].
    by_scope: Known<u32, Rc<ByScope<'a>>>,
    outsides: Known<(u32, Option<&'a str>, &'a str), Named>,
    /// Go: whether each file is built on some systems only.
    some: Vec<bool>,
    /// Ruby: a module is included in every group.
    everywhere: bool,
    /// Rust: the files that have a `mod` for each file.
    around: HashMap<u32, Vec<u32>>,
    /// Rust: see [`Engine::crates`].
    crates: Known<u32, Option<Rc<BTreeSet<u32>>>>,
    /// Rust: the macros that a crate exports, by its first file; what was found
    /// of a name; the names of all functions; and whether functions of the code
    /// under test are read: a macro there uses them, or a path says a library.
    exported_macros: HashMap<(u32, &'a str), Vec<DefRef>>,
    macros: Known<(Place, &'a str), macros::Lead<DefRef>>,
    functions: HashSet<&'a str>,
    reads_tested: Cell<bool>,
    /// How many more modules are looked at for the path that is asked about.
    left: Cell<usize>,
    /// For each scope of each file, see [`Engine::whole`].
    wholes: Vec<Vec<u32>>,
    /// The types of each group by that number: the parts of one type.
    parts: HashMap<(&'a str, u32), Vec<Place>>,
}

/// A type and all it extends, asked about by the names in it. A class may have
/// thousands of bases and call a method of each, so nothing walks the line for
/// one call.
struct Line<'a> {
    all: Rc<Vec<Place>>,
    at: HashMap<Place, usize>,
    /// The places in the line of what has a variable of a name.
    vars: HashMap<&'a str, Vec<usize>>,
    /// The first in it that gives a name something else ([`Scope::rebound`]).
    rebound: HashMap<&'a str, usize>,
    /// How many names of functions come before each place.
    names: Vec<usize>,
}

/// Up to where the line of a type is clear: see [`Engine::clear`].
#[derive(Default)]
struct Clear {
    /// Something in it has a say in all of it: see [`Scope::hooked`].
    hooked: bool,
    /// The first that is unclear itself, and the first whose bases are.
    itself: Option<usize>,
    bases: Option<usize>,
    /// Those where it depends on what is asked for.
    depends: Vec<(usize, Rc<Link>)>,
}

/// What the bases of one type leave open.
enum Link {
    Sure,
    Open,
    /// Some were not found. Before the base through which the owner is
    /// reached each has to be a plain one, after it one that no type of the
    /// project has the name of.
    Partly {
        /// The first base that has each type in its line.
        through: HashMap<Place, usize>,
        /// The first that is not plain.
        strange: usize,
        /// The last that has the name of a type of the project.
        known: Option<usize>,
    },
}

/// How a value is known to be of a type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum How {
    /// It was made as one, or is the type itself.
    Made,
    /// It is `self`, or `this`.
    Own,
    /// It is declared as one, and may be of one that extends it.
    Declared,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Typed {
    at: Place,
    how: How,
    /// No other type can be meant.
    sure: bool,
}

/// Where a call came from: the scope, and the class `self` is one of when
/// that is known to be another than the one the code is written in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct From {
    at: Place,
    me: Option<Place>,
}

/// What a call names.
#[derive(Default, Clone)]
struct Named {
    defs: Set,
    /// The type it was called on.
    on: Option<Place>,
    /// Nothing between the call and these is open: see [`Engine::certain`].
    sure: bool,
}

/// The bodies a call runs, and whether they are certain to be those.
struct Ran {
    nodes: Vec<Node>,
    certain: bool,
}

/// Classes of test frameworks and of the language that have no function a
/// project's helper could be taken for.
fn plain_base(name: &str) -> bool {
    matches!(
        last_segment(name),
        "object"
            | "Object"
            | "ABC"
            | "Generic"
            | "Protocol"
            | "TestCase"
            | "SimpleTestCase"
            | "TransactionTestCase"
            | "LiveServerTestCase"
            | "IsolatedAsyncioTestCase"
            | "AsyncTestCase"
            | "Test"
            | "Serializable"
            | "AutoCloseable"
            | "Closeable"
            | "IDisposable"
            | "IAsyncLifetime"
            | "IClassFixture"
            | "ICollectionFixture"
    )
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

impl Link {
    fn clear(&self, owner: Option<Place>) -> bool {
        match self {
            Link::Sure => true,
            Link::Open => false,
            Link::Partly {
                through,
                strange,
                known,
            } => {
                let by = owner.and_then(|o| through.get(&o).copied());
                let by = by.unwrap_or(usize::MAX);
                *strange >= by && known.is_none_or(|k| k < by)
            }
        }
    }
}

impl<'a> Engine<'a> {
    fn new(files: &'a [File<'a>], mixed: bool, plain: bool) -> Self {
        let mut e = Engine {
            plain,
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
            lines: RefCell::default(),
            clears: RefCell::default(),
            links: RefCell::default(),
            picks: RefCell::default(),
            below: HashMap::new(),
            definers: HashMap::new(),
            overridden: RefCell::default(),
            patched: HashSet::new(),
            remade: HashSet::new(),
            fed: HashSet::new(),
            unread: HashSet::new(),
            called: Vec::with_capacity(files.len()),
            extensions: HashMap::new(),
            methods: HashSet::new(),
            mixed,
            some: Vec::with_capacity(files.len()),
            everywhere: false,
            around: HashMap::new(),
            exported_macros: HashMap::new(),
            macros: RefCell::default(),
            functions: HashSet::new(),
            reads_tested: Cell::new(false),
            left: Cell::new(0),
            wholes: Vec::with_capacity(files.len()),
            parts: HashMap::new(),
            taken: RefCell::default(),
            fitting: RefCell::default(),
            extending: RefCell::default(),
            grouped_as: RefCell::default(),
            groups: RefCell::default(),
            commands: HashMap::new(),
            crates: RefCell::default(),
            playwright: RefCell::default(),
            by_scope: RefCell::default(),
            outsides: RefCell::default(),
        };
        let mut free: HashMap<(String, &str), Vec<DefRef>> = HashMap::new();
        let mut numbers: HashMap<(u32, &str), u32> = HashMap::new();
        let mut number = |of: u32, name: &'a str| {
            let next = numbers.len() as u32 + 1;
            *numbers.entry((of, name)).or_insert(next)
        };
        for (i, f) in files.iter().enumerate() {
            let i = i as u32;
            e.by_path.insert(f.path, i);
            e.patched.extend(f.defs.patched.iter().map(String::as_str));
            e.remade.extend(f.defs.remade.iter().map(String::as_str));
            e.fed.extend(f.defs.fed.iter().map(String::as_str));
            e.unread.extend(f.defs.unread.iter().map(String::as_str));
            let mut called = vec![""; f.defs.defs.len()];
            let extends = matches!(f.defs.family, Some(Family::Kotlin | Family::CSharp));
            for s in &f.defs.scopes {
                for (name, ids) in &s.names {
                    for d in ids {
                        called[*d as usize] = name;
                        let extension = f.defs.defs[*d as usize].extends.is_some();
                        *e.extensions.entry(name).or_default() += usize::from(extension);
                    }
                    if extends && s.kind == Kind::Type {
                        let own = |d: &u32| f.defs.defs[*d as usize].extends.is_none();
                        e.methods
                            .extend(ids.iter().any(own).then_some(name.as_str()));
                    }
                }
            }
            // `exports.price = (n) => n * 2` has no name in the file itself.
            for (name, ids) in &f.defs.exports {
                for d in ids {
                    let own = &mut called[*d as usize];
                    if own.is_empty() {
                        *own = name;
                    }
                }
            }
            if f.defs.family == Some(Family::Rust) {
                e.functions.extend(&called);
            }
            e.called.push(called);
            e.some.push(
                f.defs.family == Some(Family::Go)
                    && (plain || f.built.is_none())
                    && go_on_some(f.path),
            );
            e.everywhere |= f.defs.everywhere;
            if f.path.rsplit('/').next() == Some("conftest.py") {
                e.conftest.insert(directory(f.path), i);
            }
            let package = number(0, f.package);
            let mut wholes: Vec<u32> = Vec::with_capacity(f.defs.scopes.len());
            for s in &f.defs.scopes {
                // What a scope is in comes before it.
                let around = wholes.get(s.parent as usize).copied();
                let around = around.unwrap_or(package);
                wholes.push(match s.name.as_str() {
                    "" => around,
                    name => number(around, name),
                });
            }
            for t in f
                .defs
                .scopes
                .iter()
                .flat_map(|s| s.types.values())
                .flatten()
            {
                let key = (f.group.as_str(), wholes[*t as usize]);
                e.parts.entry(key).or_default().push((i, *t));
            }
            e.wholes.push(wholes);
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
                    free.entry((key.clone(), name.as_str()))
                        .or_default()
                        .extend(ids.iter().map(|d| (i, *d)));
                }
                // Go: one of the package under test that checks something when
                // it is given the test's handle, for the tests beside it.
                let dir = f.group.strip_prefix('!');
                if let Some(dir) = dir.filter(|_| f.defs.family == Some(Family::Go)) {
                    let key = format!("go:{dir}:{}", f.defs.clause);
                    for (name, ids) in &top.names {
                        let checks = |d: &&u32| {
                            let judged = f.defs.defs[**d as usize].judged.as_ref();
                            judged.is_some_and(|j| j.checks_if_given(&|_| true))
                        };
                        for d in ids.iter().filter(checks) {
                            let of = free.entry((key.clone(), name.as_str()));
                            of.or_default().push((i, *d));
                        }
                    }
                }
            }
            let mut locals: HashMap<&str, Vec<&Import>> = HashMap::new();
            for imp in f.imports {
                locals.entry(imp.local.as_str()).or_default().push(imp);
            }
            e.imports.push(locals);
        }
        let mut commands: HashMap<&str, Vec<DefRef>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let Some(own) = f.defs.commands else { continue };
            for (name, ids) in &f.defs.scopes[own as usize].names {
                let all = commands.entry(name.as_str()).or_default();
                all.extend(ids.iter().map(|d| (i as u32, *d)));
            }
        }
        e.commands = commands.into_iter().map(|(k, v)| (k, v.into())).collect();
        e.free = free.into_iter().map(|(k, v)| (k, v.into())).collect();
        let mut below: HashMap<Place, HashSet<Place>> = HashMap::new();
        let mut definers: HashMap<&'a str, Vec<Place>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            for (t, s) in f.defs.scopes.iter().enumerate() {
                if s.kind != Kind::Type || s.bases.is_empty() {
                    continue;
                }
                let t = (i as u32, t as u32);
                let mut above: BTreeSet<Place> = e.ancestors_of(t).iter().copied().collect();
                // A base that is not found is any type of that name.
                for b in &s.bases {
                    if e.find_type((t.0, s.parent), b).is_none() {
                        let all = e.named.get(last_segment(b)).into_iter().flatten();
                        for a in all.take(NAMESAKES) {
                            above.extend(e.ancestors_of(*a).iter());
                        }
                    }
                }
                above.remove(&t);
                for n in s.names.keys().chain(s.vars.keys()).chain(&s.rebound) {
                    let all = definers.entry(n).or_default();
                    if all.last() != Some(&t) {
                        all.push(t);
                    }
                }
                for a in above {
                    if !e.same_type(a, t) {
                        below.entry(a).or_default().insert(t);
                    }
                }
            }
        }
        e.below = below;
        e.definers = definers;
        if let Some(modules) = files.first().map(|f| f.modules) {
            for (file, of) in &modules.children {
                let Some(file) = e.by_path.get(file.as_str()) else {
                    continue;
                };
                let children = of.values().filter(|(times, _)| !plain || *times == 1);
                for child in children.filter_map(|c| c.1.as_ref()).flatten() {
                    if let Some(c) = e.by_path.get(child.as_str()) {
                        e.around.entry(*c).or_default().push(*file);
                    }
                }
            }
        }
        let exports = |f: &File| f.defs.family == Some(Family::Rust) && !f.defs.exports.is_empty();
        for (i, f) in files.iter().enumerate().filter(|(_, f)| exports(f)) {
            for root in e.roots(i as u32) {
                for (name, ids) in &f.defs.exports {
                    let all = e.exported_macros.entry((root.0, name.as_str()));
                    all.or_default().extend(ids.iter().map(|d| (i as u32, *d)));
                }
            }
        }
        e
    }

    /// Whether another type of the project extends `t`.
    fn extended(&self, t: Place) -> bool {
        self.below.contains_key(&t)
    }

    /// Whether one that extends `t` defines `name` again.
    fn overridden(&self, t: Place, name: &str) -> bool {
        let (Some(below), Some((name, all))) =
            (self.below.get(&t), self.definers.get_key_value(name))
        else {
            return false;
        };
        if let Some(known) = self.overridden.borrow().get(&(t, *name)) {
            return *known;
        }
        // A class with a thousand bases, or one with a thousand that extend
        // it: by whichever are fewer.
        let answer = match below.len() < all.len() {
            true => below.iter().any(|b| {
                let s = self.scope(*b);
                s.names.contains_key(*name)
                    || s.vars.contains_key(*name)
                    || s.rebound.contains(*name)
            }),
            false => all.iter().any(|b| below.contains(b)),
        };
        self.overridden.borrow_mut().insert((t, *name), answer);
        answer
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

    /// Whether a type or a module is not all in what is written of it.
    fn is_unclear(&self, at: Place) -> bool {
        self.scope(at).unclear || self.plain && (self.scope(at).under || self.is_some(at.0))
    }

    /// Whether a function may not be there.
    fn is_unsure(&self, d: DefRef) -> bool {
        self.def(d).unsure || self.plain && (self.def(d).under || self.is_some(d.0))
    }

    /// Go: whether a file has a condition that it is built under.
    fn is_some(&self, file: u32) -> bool {
        self.files[file as usize].defs.conditional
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

    /// A number for the name of a type with the names of all it is in, and its
    /// package.
    fn whole(&self, t: Place) -> u32 {
        self.wholes[t.0 as usize][t.1 as usize]
    }

    /// The type `written` names in a scope.
    fn find_type(&self, at: Place, written: &'a str) -> Option<Typed> {
        let written = written.split(['<', '[', '?']).next().unwrap_or(written);
        let key = (at.0, at.1, written);
        if let Some(known) = self.types.borrow().get(&key) {
            return *known;
        }
        let found = self.look_for_type(at, written).map(|(at, sure)| Typed {
            at,
            how: How::Made,
            sure,
        });
        self.types.borrow_mut().insert(key, found);
        found
    }

    /// The types a file has under `name` for others: its own, or, in
    /// JavaScript, those it hands on (`export * from "./cart"`).
    fn types_through(&self, file: u32, name: &str, hops: usize, out: &mut Vec<Place>) {
        let own = self.files[file as usize].defs.scopes[0].types.get(name);
        if let Some(own) = own {
            out.extend(own.iter().map(|t| (file, *t)));
            return;
        }
        // `module.exports = Shop`, `module.exports = { Shop: Cart }`
        let defs = self.files[file as usize].defs;
        let given = defs.exports.get(name).and_then(|ids| ids.last());
        let given = given.and_then(|id| defs.defs.get(*id as usize));
        if let Some(own) = given.and_then(|d| defs.scopes[0].types.get(&d.of)) {
            out.extend(own.iter().map(|t| (file, *t)));
            return;
        }
        if hops == 0 || self.family(file) != Family::JavaScript {
            return;
        }
        let imports = |name: &str| self.imports[file as usize].get(name).into_iter().flatten();
        let mut named = false;
        for imp in imports(name) {
            if let ImportKind::Name(what) = &imp.kind {
                named = true;
                for f in self.imported_files(file, imp) {
                    self.types_through(f, what, hops - 1, out);
                }
            }
        }
        if named || name == "default" {
            return;
        }
        for imp in imports("*").take(MANY) {
            for f in self.imported_files(file, imp) {
                self.types_through(f, name, hops - 1, out);
            }
        }
    }

    /// The type, and whether no other can be meant.
    fn look_for_type(&self, at: Place, written: &'a str) -> Option<(Place, bool)> {
        let name = last_segment(written);
        if name.is_empty() {
            return None;
        }
        let family = self.family(at.0);
        let package = written[..written.len() - name.len()].trim_end_matches(['.', ':']);
        let inherits = matches!(
            family,
            Family::Java | Family::Kotlin | Family::CSharp | Family::Ruby
        );
        // Whether a class on the way out may have one of that name.
        let mut clear = package.is_empty();
        for s in self.outward(at) {
            let scope = self.scope(s);
            if let Some(t) = scope.types.get(name) {
                let one = t.len() == 1 || family == Family::Ruby;
                return t.last().map(|t| ((at.0, *t), clear && one));
            }
            if inherits && scope.kind == Kind::Type && !scope.bases.is_empty() {
                for a in self.ancestors_of(s).iter() {
                    if let Some(t) = self.scope(*a).types.get(name) {
                        let sure = clear && t.len() == 1 && self.clear(s, Some(*a));
                        return t.last().map(|t| ((a.0, *t), sure));
                    }
                }
                clear &= self.clear(s, None);
            }
        }
        let file = &self.files[at.0 as usize];
        // Renamed by its import, or named by it.
        let mut elsewhere = false;
        for imp in self.imports[at.0 as usize].get(name).into_iter().flatten() {
            let what = match &imp.kind {
                ImportKind::Name(n) => n.as_str(),
                ImportKind::Module => last_segment(&imp.spec),
                _ => continue,
            };
            let mut found = Vec::new();
            for f in self.imported_files(at.0, imp) {
                // `const Shop = require("./shop")`
                if imp.kind == ImportKind::Module && family == Family::JavaScript {
                    self.types_through(f, "default", 3, &mut found);
                }
                if found.is_empty() {
                    self.types_through(f, what, 3, &mut found);
                }
            }
            if let [only] = found[..] {
                return Some((only, clear && !elsewhere));
            }
            elsewhere = true;
        }
        let all = self.named.get(name)?;
        if all.len() > NAMESAKES {
            return None;
        }
        let mut in_file = all.iter().filter(|t| t.0 == at.0);
        if let Some(t) = in_file.next_back() {
            return Some((*t, clear && !elsewhere && all.len() == 1));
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
        // Those a bare name can mean here: Python and JavaScript would have
        // to import it, Rust to name it.
        let seen = |t: &&Place| match family {
            Family::Go | Family::Ruby => near(t),
            Family::Java | Family::Kotlin | Family::CSharp => {
                used(t) || self.files[t.0 as usize].package == file.package
            }
            Family::Python | Family::JavaScript | Family::Rust => false,
        };
        let alike = |t: Place| {
            let whole = self.whole(t);
            let mut others = all.iter().filter(seen).peekable();
            others.peek().is_some() && others.all(|o| self.whole(*o) == whole)
        };
        let parts = matches!(family, Family::Go | Family::CSharp | Family::Ruby);
        let choices: [&dyn Fn(&&Place) -> bool; 3] = [&exact, &near, &used];
        for (choice, named) in choices.into_iter().zip([true, false, false]) {
            let found: Vec<Place> = all.iter().filter(choice).copied().collect();
            let sure = |t: Place| match named {
                true => found.iter().all(|o| self.whole(*o) == self.whole(t)),
                false => clear && !elsewhere && alike(t),
            };
            match found[..] {
                [] => continue,
                [only] => return Some((only, sure(only))),
                [first, ..] if parts => return Some((first, sure(first))),
                _ => return None,
            }
        }
        None
    }

    /// Whether all that comes before `owner` in the line of `t` is known, and
    /// none of it is unclear: for no owner, the whole line. What is found
    /// nowhere has no place after `owner` only where it comes from outside the
    /// project, which cannot extend what is in it.
    fn clear(&self, t: Place, owner: Option<Place>) -> bool {
        let line = self.line_of(t);
        let known = self.clears.borrow().get(&t).cloned();
        let c = known.unwrap_or_else(|| {
            let c = Rc::new(self.look_along(&line));
            self.clears.borrow_mut().insert(t, c.clone());
            c
        });
        let end = owner.and_then(|o| line.at.get(&o).copied());
        // The owner has to be clear itself, not what it extends.
        let last = end.unwrap_or(line.all.len());
        !c.hooked
            && c.itself.is_none_or(|i| i > last)
            && c.bases.is_none_or(|i| i >= last)
            && c.depends
                .iter()
                .take_while(|(i, _)| *i < last)
                .all(|(_, link)| link.clear(owner))
    }

    fn look_along(&self, line: &Line<'a>) -> Clear {
        let mut c = Clear::default();
        for (i, p) in line.all.iter().enumerate() {
            let s = self.scope(*p);
            c.hooked |= s.hooked;
            if self.is_unclear(*p) || self.replaced(p.0, &s.name) {
                c.itself.get_or_insert(i);
            }
            let link = self.link(*p);
            match *link {
                Link::Sure if !s.cut => {}
                Link::Partly { .. } if !s.cut => c.depends.push((i, link)),
                _ => drop(c.bases.get_or_insert(i)),
            }
        }
        c
    }

    /// What the bases of the type `t` leave open.
    fn link(&self, t: Place) -> Rc<Link> {
        if let Some(known) = self.links.borrow().get(&t) {
            return known.clone();
        }
        let s = self.scope(t);
        let mut sure = true;
        let mut found = Vec::new();
        let (mut strange, mut known) = (usize::MAX, None);
        for (i, b) in s.bases.iter().enumerate() {
            match self.find_type((t.0, s.parent), b) {
                Some(b) => {
                    sure &= b.sure;
                    found.push((i, b.at));
                }
                None => {
                    if !plain_base(b) {
                        strange = strange.min(i);
                    }
                    if self.named.contains_key(last_segment(b)) {
                        known = Some(i);
                    }
                }
            }
        }
        let link = Rc::new(match (strange, known) {
            _ if !sure => Link::Open,
            (usize::MAX, None) => Link::Sure,
            (usize::MAX, _) if found.is_empty() => Link::Sure,
            _ if found.is_empty() => Link::Open,
            _ => {
                let mut through = HashMap::new();
                for (i, b) in found {
                    for a in self.ancestors_of(b).iter() {
                        through.entry(*a).or_insert(i);
                    }
                }
                Link::Partly {
                    through,
                    strange,
                    known,
                }
            }
        });
        self.links.borrow_mut().insert(t, link.clone());
        link
    }

    fn line_of(&self, t: Place) -> Rc<Line<'a>> {
        let all = self.ancestors_of(t);
        // One asked for while what `t` extends was worked out is not whole.
        if let Some(known) = self.lines.borrow().get(&t)
            && Rc::ptr_eq(&known.all, &all)
        {
            return known.clone();
        }
        self.clears.borrow_mut().remove(&t);
        let mut line = Line {
            at: HashMap::with_capacity(all.len()),
            vars: HashMap::new(),
            rebound: HashMap::new(),
            names: Vec::with_capacity(all.len() + 1),
            all: all.clone(),
        };
        let mut names = 0;
        for (i, p) in all.iter().enumerate() {
            let s = self.scope(*p);
            line.at.insert(*p, i);
            line.names.push(names);
            names += s.names.len();
            for v in s.vars.keys() {
                line.vars.entry(v).or_default().push(i);
            }
            for r in &s.rebound {
                line.rebound.entry(r).or_insert(i);
            }
        }
        line.names.push(names);
        let line = Rc::new(line);
        self.lines.borrow_mut().insert(t, line.clone());
        line
    }

    /// Whether some code may put something else in the place of `name`, which
    /// `file` declares, or into it.
    fn replaced(&self, file: u32, name: &str) -> bool {
        let own = &self.files[file as usize].defs.reassigned;
        !name.is_empty()
            && (self.patched.contains(name)
                || self.remade.contains(name)
                || own.contains(name)
                || own.contains("*"))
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
        // `from "./index"`, `from "."`: a path says which file it is.
        if family == Family::JavaScript && imp.spec.starts_with('.') {
            let from = self.files[file as usize].path;
            let all = super::ts::resolve_ts_specifier_candidates(from, &imp.spec);
            let known = all.iter().find(|c| deps.contains(*c));
            if let Some(f) = known.and_then(|c| self.by_path.get(c.as_str())) {
                return vec![*f];
            }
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
            // Another class of that name, in the file's own package.
            let package = self.files[*f as usize].package;
            let within = |p: &str| imp.spec.strip_prefix(p).is_some_and(|r| r.starts_with('.'));
            if matches!(family, Family::Java | Family::CSharp) && !within(package) {
                continue;
            }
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

    /// Whether the run has nothing of what is written in a scope.
    fn is_left_out(&self, at: Place) -> bool {
        self.files[at.0 as usize].built == Some(false) || self.scope(at).builds == [Has::No; 2]
    }

    /// Whether the build that runs the code at `from` has a definition.
    fn has_def(&self, from: Place, d: DefRef) -> Has {
        let [linked, tests] = self.def(d).builds;
        match self.files[d.0 as usize].built {
            Some(false) => Has::No,
            _ if linked == tests => tests,
            _ => match self.is_with_test(from, d.0) {
                Some(true) => tests,
                Some(false) => linked,
                None => Has::Perhaps,
            },
        }
    }

    /// Rust: whether the crate that `file` is part of is built with `test`
    /// where the code at `from` calls it. A crate of tests is, and so is a
    /// library in the run of its own; what links the library has it without.
    /// `None` where it can be either, or is not known. That a package may
    /// depend on itself, and link its library too, is not looked at: the
    /// answer without conditions stands.
    fn is_with_test(&self, from: Place, file: u32) -> Option<bool> {
        let own = self.crates(from.0);
        let tops = &self.files[file as usize].modules.roots;
        let is_library = |t: &u32| tops.get(self.files[*t as usize].path) == Some(&true);
        if from.0 != file {
            let (own, of) = (own.as_ref()?, self.crates(file)?);
            if own.is_disjoint(&of) {
                return Some(false);
            }
            // Its own module, or that of the library.
            if of.difference(own).any(is_library) {
                return None;
            }
        }
        let alone = own.is_some_and(|own| !own.iter().any(is_library));
        let [linked, tests] = self.scope(from).builds;
        (alone || linked == Has::No && tests != Has::No).then_some(true)
    }

    /// Rust: the crates that a file is part of, by the file at the top of
    /// each. `None` where that is not known.
    fn crates(&self, file: u32) -> Option<Rc<BTreeSet<u32>>> {
        if let Some(known) = self.crates.borrow().get(&file) {
            return known.clone();
        }
        let tops: BTreeSet<u32> = self.roots(file).into_iter().map(|t| t.0).collect();
        let known = &self.files[file as usize].modules.roots;
        let is_top = |t: &u32| known.contains_key(self.files[*t as usize].path);
        let found = (!tops.is_empty() && tops.iter().all(is_top)).then(|| Rc::new(tops));
        self.crates.borrow_mut().insert(file, found.clone());
        found
    }

    /// Leaves out what the build that `from` is in does not have. Code that is
    /// in none itself may mean any of them, and so may what calls one of Go's
    /// that skips the test here: elsewhere it does more.
    fn in_build(&self, from: Place, found: &mut Named) {
        let family = self.family(from.0);
        let built = matches!(family, Family::Go | Family::Rust | Family::Python);
        if self.plain || !built || found.defs.len() > NAMESAKES {
            return;
        }
        let has = |h: Has| found.defs.iter().all(|d| self.has_def(from, *d) == h);
        if self.is_left_out(from) {
            found.sure &= has(Has::No);
            return;
        }
        if has(Has::Yes) {
            return;
        }
        let there = found
            .defs
            .iter()
            .filter(|d| self.has_def(from, **d) != Has::No);
        let there: Vec<DefRef> = there.copied().collect();
        found.sure &= there.iter().all(|d| self.has_def(from, *d) == Has::Yes);
        if family == Family::Go && there.iter().any(|d| self.def(*d).stops) {
            found.sure = false;
            return;
        }
        found.defs = there.into();
    }

    /// The functions a file has under a name for others.
    fn exported(&self, file: u32, name: &str) -> Set {
        let defs = self.files[file as usize].defs;
        let Some(top) = defs.scopes.first() else {
            return Set::default();
        };
        if self.family(file) == Family::JavaScript
            && let Some((on, name)) = name.rsplit_once('.')
        {
            // `const { cart: { price } } = require("./shop")`
            let mut at = top;
            for part in on.split('.') {
                let found = at.types.get(part).or_else(|| {
                    let all = at.types.get(EXPORTS)?.last()?;
                    defs.scopes[*all as usize].types.get(part)
                });
                let Some(t) = found.and_then(|t| t.last()) else {
                    return Set::default();
                };
                at = &defs.scopes[*t as usize];
            }
            let ids = at.names.get(name);
            return ids.map_or_else(Set::default, |ids| self.takes(file, ids, ANY));
        }
        // `module.exports = { price(n) { … } }`
        let whole = || {
            let of = top.types.get(EXPORTS)?.last()?;
            defs.scopes[*of as usize].names.get(name)
        };
        let ids = (defs.exports.get(name).or_else(whole)).or_else(|| top.names.get(name));
        ids.map_or_else(Set::default, |ids| self.takes(file, ids, ANY))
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
                    let of = Typed {
                        at: (*f, *t),
                        how: How::Made,
                        sure: files.len() == 1,
                    };
                    return self.member(of, name, ANY);
                }
            }
            return Named::default();
        }
        let defs = match files[..] {
            [f] => self.exported(f, name),
            _ => {
                let all = files.iter().map(|f| self.exported(*f, name));
                all.flat_map(|d| d.to_vec()).collect()
            }
        };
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
                // `from .checks import *`, there.
                if self.family(file) == Family::Python {
                    let stars = self.imports[*f as usize].get("*");
                    for next in stars.into_iter().flatten().rev().take(MANY) {
                        let mut found = self.starred(*f, next, name, hops - 1);
                        if !found.defs.is_empty() {
                            found.sure &= files.len() == 1 && self.stars_known(*f);
                            return found;
                        }
                    }
                }
            }
        }
        // `export * from './checks.js'`
        if defs.is_empty()
            && hops > 0
            && let [f] = files[..]
            && self.family(f) == Family::JavaScript
            && name != "default"
        {
            let stars = self.imports[f as usize].get("*").into_iter().flatten();
            let mut found = (stars.filter(|i| i.kind == ImportKind::Star).take(NAMESAKES))
                .map(|next| self.through(f, next, name, hops - 1))
                .filter(|found| !found.defs.is_empty());
            if let Some(first) = found.next() {
                let sure = first.sure && self.stars_known(f) && found.next().is_none();
                return Named { sure, ..first };
            }
        }
        // A package of these is many files.
        let many = matches!(self.family(file), Family::Go | Family::Kotlin);
        Named {
            defs,
            on: None,
            sure: many || files.len() == 1,
        }
    }

    /// Python: what `name` is by `from checks import *`, which leaves out what
    /// `__all__` does not list, and without one what starts with `_`.
    fn starred(&self, file: u32, imp: &'a Import, name: &'a str, hops: usize) -> Named {
        let files = self.imported_files(file, imp);
        let mut known = true;
        for f in &files {
            match &self.files[*f as usize].defs.listed {
                Some(all) if all.contains(name) => {}
                Some(all) if all.contains(UNREAD) => known = false,
                None if !name.starts_with('_') || self.family(file) == Family::JavaScript => {}
                _ => return Named::default(),
            }
        }
        let mut found = self.through(file, imp, name, hops);
        found.sure &= known;
        found
    }

    /// `name` in the files `file` imports: under that name, from all of a
    /// module, or through `module`.
    fn outside(&self, file: u32, module: Option<&'a str>, name: &'a str) -> Named {
        let key = (file, module, name);
        if let Some(known) = self.outsides.borrow().get(&key) {
            return known.clone();
        }
        let found = self.look_outside(file, module, name);
        self.outsides.borrow_mut().insert(key, found.clone());
        found
    }

    fn look_outside(&self, file: u32, module: Option<&'a str>, name: &'a str) -> Named {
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
                        sure: true,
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
                // `const price = require("./price")`, of `module.exports = …`
                ImportKind::Module if self.family(file) == Family::JavaScript => "default",
                _ => continue,
            };
            let mut found = self.through(file, imp, what, 3);
            // Python: one of all from a module may come after it.
            let same = |i: &&'a Import| i.spec == imp.spec && i.kind == imp.kind;
            found.sure &= named.is_some_and(|n| n.iter().all(same))
                && (self.family(file) != Family::Python || self.stars_known(file));
            return found;
        }
        let stars = self.imports[file as usize].get("*");
        let known = self.stars_known(file);
        // Python takes the last that has the name. In Rust and in C# two that
        // have it leave open which is meant.
        let mut only: Option<Named> = None;
        for imp in stars.into_iter().flatten().rev() {
            if self.family(file) == Family::Kotlin {
                let key = (format!("kt:{}", imp.spec), name);
                if let Some(d) = self.free.get(&key) {
                    // The file's own package comes before it.
                    let own = (format!("kt:{}", self.files[file as usize].package), name);
                    return Named {
                        defs: d.clone(),
                        on: None,
                        sure: known && !self.free.contains_key(&own),
                    };
                }
            } else if imp.kind == ImportKind::Star {
                let mut found = match self.family(file) {
                    Family::Python => self.starred(file, imp, name, 3),
                    _ => self.through(file, imp, name, 0),
                };
                if found.defs.is_empty() {
                    continue;
                }
                found.sure &= known;
                // What another file of the tests writes at its top replaces
                // it, if that is loaded.
                if self.family(file) == Family::Ruby
                    && !self.plain
                    && let Some(key) = self.sharing(&self.files[file as usize])
                    && let Some(all) = self.free.get(&(key, name))
                    && !found.sure
                    && all.len() > found.defs.len()
                {
                    found.defs = all.clone();
                }
                if !matches!(self.family(file), Family::Rust | Family::CSharp) {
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
                sure: true,
            };
        }
        Named::default()
    }

    /// Whether a file has Playwright's `test` or `expect`, by itself or from a
    /// file of the project.
    fn imports_playwright(&self, file: u32) -> bool {
        if let Some(known) = self.playwright.borrow().get(&file) {
            return *known;
        }
        let own = |f: u32| {
            let imports = self.files[f as usize].imports;
            imports.iter().any(|i| i.spec.contains("playwright"))
        };
        let next = |f: &u32| -> Vec<u32> {
            let deps = self.files[*f as usize].deps.into_iter().flatten();
            let found = deps.filter_map(|d| self.by_path.get(d.as_str()).copied());
            found.take(MANY).collect()
        };
        let near = next(&file);
        let found =
            own(file) || near.iter().any(|f| own(*f)) || near.iter().flat_map(next).any(own);
        self.playwright.borrow_mut().insert(file, found);
        found
    }

    /// Whether all that `file` imports as a whole was read.
    fn stars_known(&self, file: u32) -> bool {
        let stars = self.imports[file as usize].get("*");
        let csharp = self.family(file) == Family::CSharp;
        stars
            .into_iter()
            .flatten()
            // `using NUnit.Framework;` brings types, and no function that is
            // called by its name alone.
            .filter(|imp| !csharp || imp.kind == ImportKind::Star)
            .all(|imp| !self.imported_files(file, imp).is_empty())
    }

    /// A type and all it extends, each after what extends it.
    fn ancestors_of(&self, t: Place) -> Rc<Vec<Place>> {
        if let Some(known) = self.ancestors.borrow().get(&t) {
            return known.clone();
        }
        // Asked for again while it is worked out: a type in what extends it.
        self.ancestors.borrow_mut().insert(t, Rc::new(vec![t]));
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

    /// Go: whether the type that `d` is a method of has this method of a
    /// testify suite (`.Equal`), and none of its own that is called so, or
    /// holds an assertion object in this field. A function that is given one
    /// has its type before that: `PaySuite .Equal`.
    fn asserts_by(&self, d: DefRef, by: &'a str) -> bool {
        let at = (d.0, self.def(d).scope);
        let (ty, by) = match by.split_once(' ') {
            Some((ty, by)) => (self.find_type(at, ty).map(|t| t.at), by),
            None => (self.class_of(at), by),
        };
        ty.is_some_and(|t| {
            let line = self.line_of(t);
            if let Some(method) = by.strip_prefix('.') {
                return line.all.iter().any(|p| self.scope(*p).suite)
                    && !self.members_of(t).contains_key(method);
            }
            let field = by;
            // Of a suite whose tests were always read, any doubt counts.
            if self.scope(t).suite && self.remade.contains(format!("odd.{field}").as_str()) {
                return false;
            }
            let first = line.vars.get(field).map(|at| line.all[at[0]]);
            let ty = first.and_then(|p| self.scope(p).vars.get(field));
            ty.is_some_and(|ty| ty.trim_start_matches(':') == ASSERTER)
        })
    }

    /// Python: whether one of these asserts how many arguments it was given.
    fn counts(&self, nodes: &[Node]) -> bool {
        let mut judged = nodes
            .iter()
            .filter(|(d, _)| d.0 != GROUP)
            .filter_map(|(d, _)| self.def(*d).judged.as_ref());
        judged.any(|j| j.counts)
    }

    /// Go: whether what is given to a function is certain to be called by it:
    /// that is seen in its body, or it is a subtest.
    fn runs_given(&self, from: From, (_, to, nth): &'a Given) -> bool {
        if to.is_empty() || to == LAMBDA {
            return to == LAMBDA;
        }
        match self.bodies(from, to, ANY, &mut 0) {
            Some(ran) => {
                let mut to = ran.nodes.iter().map(|(d, _)| self.def(*d));
                ran.certain && to.all(|d| d.runs.contains(nth))
            }
            None => to.ends_with(".Run") || self.code_calls(from, to, *nth),
        }
    }

    /// Whether `to` is a function of the code under test that calls its `nth`
    /// parameter: its body is no helper's, and still runs the test's check.
    fn code_calls(&self, from: From, to: &'a str, nth: u8) -> bool {
        let name = last_segment(to).trim_matches('`');
        let named = self.resolve(from, to, ANY, STEPS * 2);
        if named.defs.len() != 1 || !self.certain_first(&named, name) {
            return false;
        }
        self.meant(named).is_some_and(|named| {
            self.certain(&named, name)
                && (named.defs.iter()).all(|d| self.def(*d).runs.contains(&nth))
        })
    }

    /// What a type extends, as it is written, and the other parts of it.
    fn above(&self, t: Place) -> Vec<Place> {
        let s = self.scope(t);
        let mut out = Vec::new();
        let parts = matches!(self.family(t.0), Family::Go | Family::CSharp | Family::Ruby);
        if parts && !s.name.is_empty() {
            let group = self.files[t.0 as usize].group.as_str();
            let all = self
                .parts
                .get(&(group, self.whole(t)))
                .into_iter()
                .flatten();
            let clause = &self.files[t.0 as usize].defs.clause;
            out.extend(
                all.filter(|p| **p != t && self.files[p.0 as usize].defs.clause == *clause)
                    .take(NAMESAKES),
            );
        }
        let around = (t.0, s.parent);
        let bases = s.bases.iter().filter_map(|b| self.find_type(around, b));
        out.extend(bases.map(|b| b.at));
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

    /// Those of a list in a scope of `file` that take so many arguments.
    fn takes(&self, file: u32, defs: &'a [u32], args: u8) -> Set {
        let take = || {
            let all = defs.iter().map(|d| (file, *d));
            all.filter(|d| self.fits(*d, args)).collect()
        };
        if defs.len() <= MANY {
            return take();
        }
        let key = (file, defs.as_ptr(), args);
        if let Some(known) = self.taken.borrow().get(&key) {
            return known.clone();
        }
        let found: Set = take();
        self.taken.borrow_mut().insert(key, found.clone());
        found
    }

    fn fits(&self, d: DefRef, args: u8) -> bool {
        let (least, most) = self.def(d).takes;
        args == ANY || least <= args && args <= most
    }

    /// The same of what was found.
    fn those_that_fit(&self, defs: &Set, args: u8) -> Set {
        if args == ANY {
            return defs.clone();
        }
        let fit = || {
            let all = defs.iter().copied();
            all.filter(|d| self.fits(*d, args)).collect()
        };
        if defs.len() <= MANY {
            return fit();
        }
        let key = (defs.as_ptr(), args);
        if let Some((_, known)) = self.fitting.borrow().get(&key) {
            return known.clone();
        }
        let found: Set = fit();
        self.fitting
            .borrow_mut()
            .insert(key, (defs.clone(), found.clone()));
        found
    }

    /// The bodies of many overloads, as one node: a call of the name asserts
    /// if one of them does, which is as much as can be said, and it is never
    /// certain that none runs that does.
    fn many(&self, from: From, named: &Named, again: &mut usize) -> Option<Ran> {
        let key = ((named.defs.as_ptr(), named.on), from.at.0);
        let known = self.grouped_as.borrow().get(&key).map(|(_, n)| *n);
        let node = known.unwrap_or_else(|| {
            let bodies: Option<Vec<Node>> = (named.defs.iter())
                .map(|d| {
                    let body = self.body(from, *d, named.on, &|_| false, again)?;
                    self.def(*d).of.is_empty().then_some(body.0)
                })
                .collect();
            let node = bodies.map(|b| {
                let mut groups = self.groups.borrow_mut();
                groups.push(b.into());
                ((GROUP, groups.len() as u32 - 1), None)
            });
            let held = (named.defs.clone(), node);
            self.grouped_as.borrow_mut().insert(key, held);
            node
        });
        node.map(|n| Ran {
            nodes: vec![n],
            certain: false,
        })
    }

    /// Whether it is certain that each is meant whatever it is called on; that
    /// is not asked of many, none of which is certain to be meant.
    fn all_alone(&self, defs: &[DefRef]) -> bool {
        defs.len() <= MANY && defs.iter().all(|d| self.is_extension_alone(*d))
    }

    /// The function `name` of a type: its own, or the nearest it inherits.
    fn member(&self, t: Typed, name: &str, args: u8) -> Named {
        self.member_after(t, name, args, None)
    }

    /// Whether `name`, found in `owner`, is what a value of the type `t` has.
    fn has(&self, t: Typed, name: &str, owner: Place) -> bool {
        let line = self.line_of(t.at);
        let end = line.at.get(&owner).copied().unwrap_or(line.all.len());
        // `self.check = …` comes before any function of that name.
        let vars = line.vars.get(name).into_iter().flatten();
        let taken = vars
            .take_while(|i| **i < end)
            .any(|i| self.binds(line.all[*i].0))
            || line.rebound.get(name).is_some_and(|i| *i < end);
        t.sure
            && self.clear(t.at, Some(owner))
            && !taken
            && !self.scope(owner).rebound.contains(name)
            && match t.how {
                How::Made => true,
                How::Own => !self.overridden(t.at, name),
                How::Declared => !self.extended(t.at),
            }
    }

    /// Whether a variable and a function of one name are the same thing.
    fn binds(&self, file: u32) -> bool {
        matches!(self.family(file), Family::Python | Family::JavaScript)
    }

    /// The same, of what is above `after` in the line of `t`: `super.check()`.
    fn member_after(&self, of: Typed, name: &str, args: u8, after: Option<Place>) -> Named {
        let t = of.at;
        let members = self.members_of(t);
        let Some((name, all)) = members.get_key_value(name) else {
            return Named::default();
        };
        let after_it = |a| self.line_of(t).at.get(&a).copied();
        let from = after.and_then(after_it).map_or(0, |i| i + 1);
        let all = &all[all.partition_point(|(i, _, _)| *i < from)..];
        let key = (t, *name, args, from);
        let known = self.picks.borrow().get(&key).copied();
        let pick = known.unwrap_or_else(|| {
            let pick = self.pick(t, all, args);
            self.picks.borrow_mut().insert(key, pick);
            pick
        });
        if let Some((i, twice)) = pick {
            let (_, p, defs) = all[i];
            let mut found = self.takes(p.0, defs, args);
            // Ruby: the parts of a module, any of which may not be read.
            if twice && self.family(p.0) == Family::Ruby && !self.plain {
                let part = |o: Place| self.same_type(o, p) && self.whole(o) == self.whole(p);
                let parts = all.iter().filter(|(_, o, _)| part(*o)).take(NAMESAKES);
                found = parts
                    .flat_map(|(_, o, d)| self.takes(o.0, d, args).to_vec())
                    .collect();
            }
            return Named {
                defs: found,
                on: Some(t),
                // What comes after a class is not looked at from its end.
                sure: !twice && (self.has(of, name, p) || after.is_some() && self.clear(t, None)),
            };
        }
        // None takes that many: how it is called was not understood.
        match all {
            [(_, p, defs)] => Named {
                defs: self.takes(p.0, defs, ANY),
                on: Some(t),
                sure: false,
            },
            _ => Named::default(),
        }
    }

    /// Which of `all` in the line of `t` a call with so many arguments names,
    /// and whether another part of the same type has one as well.
    fn pick(&self, t: Place, all: &[(usize, Place, &'a [u32])], args: u8) -> Option<(usize, bool)> {
        // What a type of the same name in another file adds comes last.
        for last in [false, true] {
            for (i, (_, p, defs)) in all.iter().enumerate() {
                if (p.0 != t.0 && self.same_type(*p, t)) != last
                    || self.takes(p.0, defs, args).is_empty()
                {
                    continue;
                }
                let twice = all.iter().any(|(_, o, defs)| {
                    o != p
                        && self.same_type(*o, *p)
                        && self.whole(*o) == self.whole(*p)
                        && !self.takes(o.0, defs, args).is_empty()
                });
                return Some((i, twice));
            }
        }
        None
    }

    fn same_type(&self, a: Place, b: Place) -> bool {
        self.scope(a).name == self.scope(b).name
    }

    /// The type of an expression, written as [`super::defs`] keeps it.
    fn type_of(&self, from: From, written: &'a str, steps: usize) -> Option<Typed> {
        if steps == 0 || written.is_empty() || written == PARAM || written.len() > LONGEST {
            return None;
        }
        if let Some(name) = written.strip_prefix(OBJECT) {
            return self.find_type(from.at, name);
        }
        let declared = written.strip_prefix(['=', '@']).unwrap_or(written);
        if let Some(name) = declared.strip_prefix(':') {
            // Nothing holds Python to what it says, and to TypeScript all that
            // looks like the type is of it. In the others only what extends
            // the type is.
            let closed = match self.family(from.at.0) {
                Family::Python | Family::JavaScript => false,
                Family::Java | Family::Kotlin => !self.mixed,
                _ => true,
            };
            return self.find_type(from.at, name).map(|t| Typed {
                how: How::Declared,
                sure: t.sure && closed && !self.unread.contains(last_segment(name)),
                ..t
            });
        }
        // It is given something else further on.
        if let Some(first) = written.strip_prefix('?') {
            let t = self.type_of(from, first, steps)?;
            return Some(Typed { sure: false, ..t });
        }
        let key = (from, written, steps);
        if let Some(known) = self.typed.borrow().get(&key) {
            return *known;
        }
        let answer = self.look_at(from, written, steps);
        self.typed.borrow_mut().insert(key, answer);
        answer
    }

    fn look_at(&self, from: From, written: &'a str, steps: usize) -> Option<Typed> {
        let written = written.trim_start_matches(['&', '*', '(']);
        let written = written.strip_prefix("await").unwrap_or(written);
        let mut ty: Option<Typed> = None;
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
                    "this" | "self" | "cls" | "Self" => self.own(from),
                    // `new Checks() { … }` makes one that extends it.
                    _ if made.is_some() => self.find_type(from.at, made?).map(|t| Typed {
                        how: match written.contains('{') {
                            true => How::Declared,
                            false => How::Made,
                        },
                        ..t
                    }),
                    _ if called => {
                        let found = self.bare(from, name, ANY, steps - 1);
                        match found.defs.first() {
                            Some(d) => self.returned(*d, &found, steps - 1),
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
                let module = module?;
                // Go's `testutil.New(t)`, a function of another package.
                let made = (called && self.family(from.at.0) == Family::Go)
                    .then(|| self.outside(from.at.0, Some(module), name))
                    .filter(|_| !self.held(from, module));
                if let Some(found) = made
                    && let Some(d) = found.defs.first()
                {
                    ty = Some(self.returned(*d, &found, steps - 1)?);
                    continue;
                }
                ty = self.find_type(from.at, name).map(|t| Typed {
                    sure: self.is_in(from.at.0, module, t.at),
                    ..t
                });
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
                self.returned(*d, &found, steps - 1)
            } else {
                let line = self.line_of(t.at);
                let mut held = line.vars.get(name).into_iter().flatten();
                let holds = held.find_map(|i| {
                    let a = &line.all[*i];
                    let value = self.scope(*a).vars.get(name)?;
                    let from = From { at: *a, me: None };
                    let found = self.type_of(from, value, steps - 1)?;
                    let same = t.how == How::Made || !self.overridden(t.at, name);
                    let sure = t.sure && same && self.clear(t.at, Some(*a));
                    Some(Typed {
                        sure: found.sure && sure && !self.patched.contains(name),
                        ..found
                    })
                });
                holds.or_else(|| {
                    let types = self.scope(t.at).types.get(name)?;
                    Some(Typed {
                        at: (t.at.0, *types.last()?),
                        how: How::Made,
                        sure: t.sure && types.len() == 1,
                    })
                })
            };
            ty?;
        }
        ty
    }

    /// `self`, or `this`.
    fn own(&self, from: From) -> Option<Typed> {
        let at = from.me.or_else(|| self.class_of(from.at))?;
        Some(Typed {
            at,
            how: How::Own,
            sure: true,
        })
    }

    /// Whether a type is one of what `module` is in a file.
    fn is_in(&self, file: u32, module: &str, t: Place) -> bool {
        let named = self.imports[file as usize].get(module);
        let mut all = named.into_iter().flatten();
        all.any(|imp| self.imported_files(file, imp).contains(&t.0))
            && self
                .scope((t.0, 0))
                .types
                .get(&self.scope(t).name)
                .map(Vec::len)
                == Some(1)
    }

    /// The type of what a function returns, one of those `found`.
    fn returned(&self, d: DefRef, found: &Named, steps: usize) -> Option<Typed> {
        let def = self.def(d);
        let from = From {
            at: (d.0, def.scope),
            me: found.on,
        };
        let mut t = self.type_of(from, &def.returns, steps)?;
        // What it does return says more than what it says it does.
        if !t.sure
            && let Some(given) = self.type_of(from, &def.gives_back, steps)
            && given.sure
        {
            t = given;
        }
        let one = found.sure && found.defs.len() == 1 && !self.is_unsure(d) && !def.opaque;
        Some(Typed {
            sure: t.sure && one,
            ..t
        })
    }

    /// The type of a variable, by its nearest declaration.
    fn variable(&self, from: From, name: &str, steps: usize) -> Option<Typed> {
        let field = name.trim_start_matches('@');
        for s in self.outward(from.at) {
            if let Some(value) = self.scope(s).vars.get(field) {
                // `page = page` names itself.
                if value == field {
                    return None;
                }
                if let Some(given) = value.strip_prefix(FIXTURE) {
                    let (test, name) = given.split_once(':')?;
                    return self.playwright_fixture(s.0, test, name, steps - 1);
                }
                let found = self.type_of(From { at: s, me: from.me }, value, steps)?;
                if value.starts_with(PARAM)
                    && let given = self.fixture(s, field)
                    && let [d] = given.defs[..]
                    && self.certain(&given, field)
                    && let Some(given) = self.returned(d, &given, steps)
                    && given.sure
                {
                    return Some(given);
                }
                // An attribute can be another in a class that extends this.
                let of = self.scope(s).kind == Kind::Type;
                let sure = !of || !self.overridden(s, field);
                // `global page`; JavaScript's are seen where they are.
                let python = self.family(s.0) == Family::Python;
                let again = &self.files[s.0 as usize].defs.reassigned;
                let again = python && (again.contains(field) || again.contains("*"));
                return Some(Typed {
                    sure: found.sure && sure && !again,
                    ..found
                });
            }
        }
        None
    }

    /// What Playwright gives a callback of `test` in `file` under `name`: what
    /// the fixture of that name hands on, where `test`, or one it extends, is
    /// made with it.
    fn playwright_fixture(
        &self,
        file: u32,
        test: &'a str,
        name: &str,
        steps: usize,
    ) -> Option<Typed> {
        let (mut file, mut test) = (file, test);
        for _ in 0..8 {
            (file, test) = self.fixtures_through(file, test, 4)?;
            let of = self.files[file as usize].defs.fixtures.get(test)?;
            if let Some((scope, value)) = of.given.get(name) {
                let from = From {
                    at: (file, *scope),
                    me: None,
                };
                return self.type_of(from, value, steps);
            }
            test = &of.base;
        }
        None
    }

    /// Where the `test` that `file` has, imports or hands on (`export * from
    /// "./fixtures"`) is made with fixtures, and its name there.
    fn fixtures_through(&self, file: u32, test: &'a str, hops: usize) -> Option<(u32, &'a str)> {
        let here = &self.files[file as usize].defs;
        if here.fixtures.contains_key(test) {
            return Some((file, test));
        }
        let imports = |name: &str| self.imports[file as usize].get(name).into_iter().flatten();
        if let Some(imp) = imports(test).last() {
            let (ImportKind::Name(what), true) = (&imp.kind, hops > 0) else {
                return None;
            };
            let [of] = self.imported_files(file, imp)[..] else {
                return None;
            };
            return self.fixtures_through(of, what, hops - 1);
        }
        if hops == 0 {
            return None;
        }
        let mut found = None;
        for imp in imports("*").take(MANY) {
            for of in self.imported_files(file, imp) {
                let through = self.fixtures_through(of, test, hops - 1);
                if through.is_some() && found.is_some() && through != found {
                    return None;
                }
                found = through.or(found);
            }
        }
        found
    }

    /// The functions `callee` names, called from `from`.
    fn resolve(&self, from: From, callee: &'a str, args: u8, steps: usize) -> Named {
        let mut found = self.look_up(from, callee, args, steps);
        self.in_build(from.at, &mut found);
        found
    }

    fn look_up(&self, from: From, callee: &'a str, args: u8, steps: usize) -> Named {
        if steps == 0 {
            return Named::default();
        }
        let family = self.family(from.at.0);
        // `cy.get("#cart").showsTotal(3)`
        if family == Family::JavaScript
            && callee.starts_with("cy.")
            && let Some(all) = self.commands.get(last_segment(callee))
        {
            return Named {
                defs: all.clone(),
                on: None,
                sure: all.len() == 1,
            };
        }
        if family == Family::JavaScript
            && let Some(found) = self.of_module(from.at.0, callee)
        {
            return found;
        }
        let dot = callee.rfind('.');
        let colon = callee.rfind("::");
        let split = match (dot, colon) {
            (Some(d), Some(c)) if c > d => Some((c, 2)),
            (Some(d), _) => Some((d, 1)),
            (None, Some(c)) => Some((c, 2)),
            (None, None) => None,
        };
        let Some((at, width)) = split else {
            let mut found = self.bare(from, callee.trim_matches('`'), args, steps);
            // What it is called on is not said.
            found.sure &= self.all_alone(&found.defs);
            return found;
        };
        let receiver = callee[..at].trim_end_matches(['?', '!']);
        let name = callee[at + width..].trim_matches('`');
        let class = self.class_of(from.at);
        if family == Family::Rust && width == 2 && receiver != "Self" {
            self.left.set(MOST_MODULES);
            let modules = self.module_at(from.at, receiver, MODULES);
            let found = modules.and_then(|m| self.item_of(&m, name, MODULES));
            if let Some(found) = found.filter(|f| !f.defs.is_empty()) {
                return found;
            }
            // `support::refunds::Checker::verify`, a type of the module.
            if let Some((module, ty)) = receiver.rsplit_once("::")
                && let Some(m) = self.module_at(from.at, module, MODULES)
                && let [m] = m[..]
                && let Some([t]) = self.scope(m).types.get(ty).map(Vec::as_slice)
                && self.scope((m.0, *t)).kind == Kind::Type
            {
                let of = Typed {
                    at: (m.0, *t),
                    how: How::Made,
                    sure: true,
                };
                let found = self.member(of, name, args);
                if !found.defs.is_empty() {
                    return found;
                }
            }
        }
        // Python's `super(Base, self)`: what comes after that class.
        let after = receiver.strip_prefix("super(").and_then(|r| {
            let (of, me) = r.trim_end_matches(')').split_once(',')?;
            matches!(me.trim(), "self" | "cls").then_some(of.trim())
        });
        if let Some(of) = after.filter(|_| family == Family::Python) {
            let of = self.find_type(from.at, of);
            return match self.own(from).zip(of) {
                Some((t, of)) if self.line_of(t.at).at.contains_key(&of.at) => {
                    self.member_after(t, name, args, Some(of.at))
                }
                _ => Named::default(),
            };
        }
        match receiver {
            "this" | "self" | "cls" | "Self" if family != Family::Rust || width == 1 => {
                return match self.own(from) {
                    Some(t) => self.member(t, name, args),
                    None => Named::default(),
                };
            }
            "super" | "super()" | "base" if family != Family::Rust => {
                return match self.own(from) {
                    Some(t) => self.member_after(t, name, args, class),
                    None => Named::default(),
                };
            }
            // Rust's paths: the module it is in, the one around that.
            "self" | "super" | "Self" => {
                if receiver == "Self" {
                    let own = self.own(from);
                    return own.map_or_else(Named::default, |t| self.member(t, name, args));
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
        let on = self.type_of(from, receiver, steps.min(STEPS));
        if let Some(t) = on {
            let found = self.member(t, name, args);
            if !found.defs.is_empty() {
                return found;
            }
            if self.scope(t.at).kind == Kind::Module || family == Family::Rust {
                return self.within(t.at, name);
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
            let mut found = self.outside(from.at.0, Some(receiver), name);
            if !found.defs.is_empty() {
                let named = self.imports[from.at.0 as usize].get(receiver);
                found.sure &= named.is_none_or(|n| n.len() == 1);
                return found;
            }
        }
        // An extension function is found by its own name.
        let found = self.bare(From { me: None, ..from }, name, args, steps - 1);
        if found.defs.len() <= MANY {
            return self.extending(found, on);
        }
        let key = (found.defs.as_ptr(), on.map(|t| (t.at, t.sure)));
        if let Some((_, known)) = self.extending.borrow().get(&key) {
            return Named {
                sure: found.sure && known.sure,
                ..known.clone()
            };
        }
        let sure = found.sure;
        let defs = found.defs.clone();
        let mut found = self.extending(
            Named {
                sure: true,
                ..found
            },
            on,
        );
        self.extending
            .borrow_mut()
            .insert(key, (defs, found.clone()));
        found.sure &= sure;
        found
    }

    /// What a file says of a module where it uses it: `exports.price(2)`,
    /// `require("./shop").price(2)`, `(await import("./shop")).price(2)`.
    fn of_module(&self, file: u32, callee: &'a str) -> Option<Named> {
        let own = ["module.exports.", "exports."];
        let found = match own.iter().find_map(|o| callee.strip_prefix(o)) {
            Some(name) => Named {
                defs: self.exported(file, name),
                on: None,
                sure: true,
            },
            None => {
                let ends = match callee.as_bytes().first()? {
                    b'(' => "))",
                    b'r' | b'i' | b'm' | b'j' | b'v' => ")",
                    _ => return None,
                };
                let (module, name) = callee.split_at(callee.find(ends)? + ends.len());
                self.imports[file as usize].get(module)?;
                match name.strip_prefix('.') {
                    Some(name) => self.look_outside(file, Some(module), name),
                    None if name.is_empty() => self.look_outside(file, None, module),
                    None => return None,
                }
            }
        };
        (!found.defs.is_empty()).then_some(found)
    }

    /// Those of what was found that extend the type of `on`.
    fn extending(&self, mut found: Named, on: Option<Typed>) -> Named {
        let extensions: Vec<DefRef> = (found.defs.iter().copied())
            .filter(|d| self.def(*d).extends.is_some())
            .collect();
        found.on = None;
        // One for that very type, or the only one there is.
        let line = on.map(|t| self.ancestors_of(t.at));
        let fits = |d: &DefRef| {
            let of = self.def(*d).extends.as_deref()?;
            let of = self.find_type((d.0, 0), of)?;
            Some((line.as_ref()?.contains(&of.at), of.sure))
        };
        let known: Vec<_> = extensions.iter().map(|d| (*d, fits(d))).collect();
        if known.iter().any(|(_, f)| matches!(f, Some((true, _)))) {
            found.defs = (known.iter())
                .filter(|(_, f)| matches!(f, Some((true, _))))
                .map(|(d, _)| *d)
                .collect();
            let all = known.iter().filter_map(|(_, f)| *f);
            found.sure &= all.filter(|(is, _)| *is).all(|(_, sure)| sure);
            found.sure &= on.is_some_and(|t| t.sure);
        } else {
            found.defs = (known.iter())
                .filter(|(_, f)| f.is_none())
                .map(|(d, _)| *d)
                .collect();
            found.sure &= self.all_alone(&found.defs);
        }
        found
    }

    /// Whether a function is no extension, or one of a name that nothing else
    /// in the project has, whatever type it is called on.
    fn is_extension_alone(&self, d: DefRef) -> bool {
        let name = self.called[d.0 as usize][d.1 as usize];
        self.def(d).extends.is_none()
            || self.extensions.get(name) == Some(&1) && !self.methods.contains(name)
    }

    /// Whether what is called is what a variable, a parameter or a field was
    /// given, which can be any function.
    fn is_given(&self, from: From, callee: &'a str) -> bool {
        let family = self.family(from.at.0);
        if matches!(family, Family::Java | Family::Ruby) {
            // `check.accept(x)`, `check.call(x)`: see `way_to_fail`.
            return false;
        }
        let Some((on, name)) = callee.rsplit_once('.') else {
            for s in self.outward(from.at) {
                let scope = self.scope(s);
                if scope.names.contains_key(callee) || scope.types.contains_key(callee) {
                    return false;
                }
                if let Some(value) = scope.vars.get(callee) {
                    // Written there: read with what it is in.
                    let own = value.contains("=>")
                        || ["|", "move|", "func(", "{", "lambda"]
                            .iter()
                            .any(|w| value.starts_with(w));
                    return !own || scope.kind == Kind::File;
                }
            }
            return false;
        };
        let on = on.trim_matches(['(', ')']);
        let Some(t) = self.type_of(from, on, STEPS) else {
            return false;
        };
        let name = name.trim_matches(['(', ')']);
        self.has_field(t.at, name)
    }

    /// Whether a type, or one it extends, has a variable of that name.
    fn has_field(&self, t: Place, name: &str) -> bool {
        self.line_of(t).vars.contains_key(name)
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
            defs: ids.map_or_else(Set::default, |ids| self.takes(module.0, ids, ANY)),
            on: None,
            sure: true,
        }
    }

    /// Rust: the module that a path names where it is written, where that is
    /// known and one of the project's: see [`Engine::lead`].
    fn module_at(&self, at: Place, path: &str, hops: usize) -> Option<Vec<Place>> {
        match self.lead(at, path, hops, None) {
            macros::Lead::In(found) => Some(found),
            _ => None,
        }
    }

    /// Rust: the module called `name` in another, or in a function: written
    /// there, in a file of its own, or imported. The outer `None` where there
    /// is none, the inner one where it is not known which it is.
    fn child_module(&self, of: Place, name: &str) -> Option<Option<Vec<Place>>> {
        let scope = self.scope(of);
        let inline = scope.types.get(name).into_iter().flatten();
        let inline: Vec<Place> = inline
            .map(|t| (of.0, *t))
            .filter(|t| self.scope(*t).kind == Kind::Module)
            .collect();
        if !inline.is_empty() {
            return Some((!self.plain || inline.len() == 1).then_some(inline));
        }
        if of.1 != 0 {
            return None;
        }
        let file = &self.files[of.0 as usize];
        if let Some((times, child)) = file.modules.children.get(file.path)?.get(name) {
            let child = child.as_ref().filter(|_| !self.plain || *times == 1);
            let place = |c: &String| Some((*self.by_path.get(c.as_str())?, 0));
            return Some(child.and_then(|all| all.iter().map(place).collect()));
        }
        None
    }

    /// Rust: the files at the top of the crates that a file is part of; none
    /// where they are too many to look at.
    fn roots(&self, file: u32) -> Vec<Place> {
        let mut seen: HashSet<u32> = HashSet::from([file]);
        let mut open = vec![file];
        let mut out = Vec::new();
        while let Some(f) = open.pop() {
            if seen.len() > NAMESAKES {
                return Vec::new();
            }
            match self.around.get(&f) {
                Some(around) => open.extend(around.iter().filter(|a| seen.insert(**a))),
                None => out.push((f, 0)),
            }
        }
        out
    }

    /// Rust: the function that is called `name` in a module: one of its own,
    /// or one that it passes on (`pub use refunds::verify;`, `pub use
    /// refunds::*;`). `None` where that is not known.
    fn item_of(&self, modules: &[Place], name: &'a str, hops: usize) -> Option<Named> {
        let hops = hops.checked_sub(1)?;
        self.left.set(self.left.get().checked_sub(1)?);
        let mut all: Option<Set> = None;
        let mut sure = true;
        for m in modules {
            let mut found = self.within(*m, name).defs;
            // Imports are known by file.
            let imports = &self.imports[m.0 as usize];
            if found.is_empty() {
                let named = imports.get(name).into_iter().flatten();
                let named: Vec<_> = named.collect();
                if let [imp] = named[..]
                    && let ImportKind::Name(n) = &imp.kind
                    && let Some((path, _)) = imp.spec.rsplit_once("::")
                {
                    let of = self.module_at(*m, path, hops)?;
                    found = self.item_of(&of, n, hops)?.defs;
                } else if named.is_empty() {
                    for imp in imports.get("*").into_iter().flatten().take(NAMESAKES) {
                        let Some(of) = self.module_at(*m, &imp.spec, hops) else {
                            continue;
                        };
                        // `use super::*` in a module of this file.
                        if of.contains(m) {
                            continue;
                        }
                        let more = self.item_of(&of, name, hops).map(|f| f.defs);
                        let more = more.unwrap_or_default();
                        if !more.is_empty() && !found.is_empty() && more != found {
                            return None;
                        }
                        found = if more.is_empty() { found } else { more };
                    }
                }
            }
            // One of several modules of that name. What is in a file does not
            // say under which condition the file is there.
            if let Some(a) = all.filter(|a| *a != found) {
                if self.plain {
                    return None;
                }
                sure = modules.iter().all(|m| m.1 != 0);
                found = a.iter().chain(found.iter()).copied().collect();
            }
            all = Some(found);
        }
        Some(Named {
            defs: all?,
            on: None,
            sure,
        })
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
        // Whether a class on the way out may have one that was not read.
        let mut clear = true;
        // Rust: a module does not see the one around it.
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
                let of = Typed {
                    at: of,
                    how: How::Own,
                    sure: true,
                };
                let mut found = self.member(of, name, args);
                if !found.defs.is_empty() {
                    found.sure &= clear;
                    return found;
                }
                clear &= self.clear(of.at, None) && !self.overridden(of.at, name);
                // A property that can be called comes before what is outside.
                clear &= !hides || !self.has_field(of.at, name);
                continue;
            }
            if !sees {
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
                    // Ruby: what every group includes comes first. Python:
                    // one of all from a module may come after it.
                    let first = match family {
                        Family::Ruby => !self.everywhere,
                        Family::Python if s.1 == 0 => !self.in_stars(file, name),
                        _ => true,
                    };
                    return Named {
                        defs: found,
                        on: None,
                        sure: clear && first,
                    };
                }
                clear = false;
            }
            if let Some(value) = scope.vars.get(name).filter(|_| hides) {
                if value.starts_with(PARAM) && family == Family::Python {
                    let mut found = self.fixture(s, name);
                    found.sure &= found.defs.iter().all(|d| self.gives_its_own(*d));
                    return found;
                }
                // A property of a class or a file does not hide a function.
                if !members || matches!(scope.kind, Kind::Function | Kind::Lambda) {
                    return Named::default();
                }
                clear = false;
            }
            if scope.kind == Kind::Lambda {
                match self.receiver(from, s, steps) {
                    Receiver::None => {}
                    Receiver::Unknown => return Named::default(),
                    Receiver::Of(t) => {
                        let mut found = self.member(t, name, args);
                        if !found.defs.is_empty() {
                            found.sure &= clear;
                            return found;
                        }
                        clear &= t.sure && self.clear(t.at, None);
                        clear &= !hides || !self.has_field(t.at, name);
                    }
                }
            }
            if scope.kind == Kind::Module {
                sees = scope.bases.iter().any(|b| b == "super");
            }
        }
        // `use crate::support::check;`, also of a module of the same file. A
        // function of the code under test that asserts, as of what it is
        // given, is no check of a test's.
        if family == Family::Rust
            && let Some([imp]) = self.imports[file as usize].get(name).map(Vec::as_slice)
            && let ImportKind::Name(n) = &imp.kind
            && let Some((path, _)) = imp.spec.rsplit_once("::")
        {
            self.left.set(MOST_MODULES);
            let modules = self.module_at(from.at, path, MODULES);
            let found = modules.and_then(|m| self.item_of(&m, n, MODULES));
            let is_helper = |d: &DefRef| !self.is_product(*d);
            if let Some(found) =
                found.filter(|f| !f.defs.is_empty() && f.defs.iter().all(is_helper))
            {
                return found;
            }
        }
        if !sees {
            return Named::default();
        }
        // What a Ruby file includes everywhere.
        if family == Family::Ruby {
            let top = Typed {
                at: (file, 0),
                how: How::Own,
                sure: clear && !self.everywhere,
            };
            let found = self.member(top, name, args);
            if !found.defs.is_empty() {
                return found;
            }
        }
        let mut found = self.outside(file, None, name);
        found.sure &= clear && !(family == Family::Ruby && self.everywhere);
        if args != ANY {
            let fits = self.those_that_fit(&found.defs, args);
            if fits.is_empty() {
                found.sure = false;
            } else {
                found.defs = fits;
            }
        }
        found
    }

    /// Whether all that `file` imports as a whole leaves out `name`, as far as
    /// that is known.
    fn in_stars(&self, file: u32, name: &str) -> bool {
        let stars = self.imports[file as usize].get("*");
        stars.into_iter().flatten().any(|imp| {
            let files = self.imported_files(file, imp);
            files.iter().any(|f| !self.exported(*f, name).is_empty())
        })
    }

    /// Whether what a fixture gives is a function that is written in it, and
    /// so read with it: `return helpers.check` can be anything.
    fn gives_its_own(&self, d: DefRef) -> bool {
        let def = self.def(d);
        let gives = match def.gives_back.is_empty() {
            true => &def.returns,
            false => &def.gives_back,
        };
        if gives.starts_with("lambda") {
            return true;
        }
        let own = self.scope((d.0, def.scope)).names.get(gives.as_str());
        own.and_then(|own| <[u32; 1]>::try_from(&own[..]).ok())
            .map(|[own]| self.def((d.0, own)))
            .is_some_and(|f| f.judged.is_some() && !f.unsure && !f.opaque)
    }

    /// The fixture a test's parameter names: in its class, its file, or the
    /// nearest `conftest.py`. One that a table may give a value is not known.
    fn fixture(&self, at: Place, name: &str) -> Named {
        let mut found = self.any_fixture(at, name);
        found.sure &= !self.fed.contains(name) && !self.fed.contains("*");
        found
    }

    fn any_fixture(&self, at: Place, name: &str) -> Named {
        let file = at.0;
        if let Some(of) = self.own(From { at, me: None }) {
            let found = self.member(of, name, ANY);
            if !found.defs.is_empty() {
                return found;
            }
            if !self.clear(of.at, None) {
                return Named::default();
            }
        }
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
            // One it imports.
            if self.imports[f as usize].contains_key(name) || !self.stars_known(f) {
                return Named::default();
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
        let known = |t: Option<Typed>| t.map_or(Receiver::Unknown, Receiver::Of);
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
            Some(t) => known(self.find_type((d.0, 0), t).map(|t| Typed {
                how: How::Declared,
                sure: t.sure && found.sure,
                ..t
            })),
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
        let line = self.line_of(t);
        let end = line.at.get(&of).copied().unwrap_or(line.all.len());
        // By the names of `of`, or by those that come before it: whichever
        // are fewer.
        let answer = if known.len() < line.names[end] {
            let own = self.members_of(t);
            let first = |n: &&str| own.get(*n).and_then(|all| all.first());
            known
                .keys()
                .any(|n| first(n).is_some_and(|(i, _, _)| *i < end))
        } else {
            line.all[..end].iter().any(|p| {
                let mut names = self.scope(*p).names.keys();
                names.any(|n| known.contains_key(n.as_str()))
            })
        };
        self.overrides.borrow_mut().insert((t, of), answer);
        answer
    }

    /// Whether what a call names is certain to be what runs, which is what it
    /// takes for a definition that does not assert to count against a test.
    /// All of this has to hold:
    ///
    /// - There is one definition of the name where it was found, under no
    ///   condition (`if`, `try`, `#if`, `#[cfg]`, a build tag, the name of a
    ///   file), and it takes that many arguments.
    /// - Nothing in the project puts something else in its place: no
    ///   `setattr`, `patch`, `spyOn` or assignment to an attribute of that
    ///   name, or of one that is worked out to its type or module; and its
    ///   own file gives the name no other value ([`Engine::replaced`]).
    /// - What is written on it leaves it as it is (`leaves_as_is`), or is a
    ///   function of the project that is seen to catch what it raises. It is
    ///   no getter: that gives what is called.
    /// - The type it is called on is known: it was made there, it is `self`
    ///   and nothing that extends it defines the name again, or it is
    ///   declared as a type that nothing extends, in a language where all that
    ///   is of the type says so and is read ([`Engine::type_of`],
    ///   [`Engine::has`]).
    /// - Every type before the one that has it is read, and is all in what is
    ///   written of it; and none in the whole line has a say in what making
    ///   one gives ([`Engine::clear`]).
    /// - An extension function is one for the type it is called on, or the
    ///   only function of its name.
    /// - A fixture that is called gives a function that is written in it.
    /// - No other type, module or import can be meant: `sure`, which each
    ///   step from the call to the definition can take away.
    ///
    /// What the body hands to something else, what it calls that is not
    /// certain, and a call of what it was given leave it open too: see
    /// [`verdicts`].
    fn certain(&self, named: &Named, name: &str) -> bool {
        let [d] = named.defs[..] else {
            return false;
        };
        let def = self.def(d);
        // Under the name it is called by, and that it is declared as.
        let own = self.called[d.0 as usize][d.1 as usize];
        let around = self
            .outward((d.0, def.scope))
            .all(|s| !self.is_unclear(s) || self.scope(s).kind == Kind::File);
        named.sure
            && !self.is_unsure(d)
            && !self.some[d.0 as usize]
            && !self.patched.contains(name)
            && !self.replaced(d.0, own)
            && (!def.opaque || self.swallowed(d))
            && around
    }

    /// The bodies a call runs, or `None` where that is not known: nothing was
    /// found, or a function whose body was not read (a test, one without a
    /// body, one of the code under test).
    fn bodies(&self, from: From, callee: &'a str, args: u8, again: &mut usize) -> Option<Ran> {
        self.bodies_given(from, callee, args, &|_| false, again)
    }

    /// The same for a call that gives the test's handle to the places for
    /// which `given` holds. What fails a test through what it is given there
    /// is a check wherever it is written.
    fn bodies_given(
        &self,
        from: From,
        callee: &'a str,
        args: u8,
        given: &dyn Fn(u8) -> bool,
        again: &mut usize,
    ) -> Option<Ran> {
        if callee.ends_with('!') && self.family(from.at.0) == Family::Rust {
            let macros::Lead::In(all) = self.macros(from.at, callee) else {
                return None;
            };
            let mut named = Named {
                defs: all.into(),
                on: None,
                sure: true,
            };
            let any = !named.defs.is_empty();
            self.in_build(from.at, &mut named);
            if any && named.defs.is_empty() {
                return None;
            }
            return Some(Ran {
                nodes: named.defs.iter().map(|d| (*d, None)).collect(),
                certain: true,
            });
        }
        let name = last_segment(callee).trim_matches('`');
        let named = self.resolve(from, callee, args, STEPS * 2);
        if named.defs.len() > MANY {
            return self.many(from, &named, again);
        }
        let mut certain = self.certain_first(&named, name);
        let named = self.meant(named)?;
        certain &= self.certain(&named, name);
        let mut nodes = Vec::new();
        for d in named.defs.iter() {
            let (node, sure) = self.body(from, *d, named.on, given, again)?;
            certain &= sure;
            nodes.push(node);
        }
        Some(Ran { nodes, certain })
    }

    /// Rust: whether it is a macro that leaves out what it is given.
    fn drops(&self, d: DefRef) -> bool {
        self.def(d).judged.as_ref().is_some_and(|j| j.drops)
    }

    /// Whether a function is one of the code under test.
    fn is_product(&self, d: DefRef) -> bool {
        !self.files[d.0 as usize].support && !self.def(d).for_tests
    }

    /// One body that a call on `on` runs, if it was read, and whether it is
    /// certain to be that one as far as the body goes.
    fn body(
        &self,
        from: From,
        d: DefRef,
        on: Option<Place>,
        given: &dyn Fn(u8) -> bool,
        again: &mut usize,
    ) -> Option<(Node, bool)> {
        let def = self.def(d);
        let foreign = d.0 != from.at.0 && self.is_product(d);
        let judged = def.judged.as_ref()?;
        if foreign && !self.reads_tested.get() && !judged.checks_if_given(given) {
            return None;
        }
        // A mocked module.
        let module = segments(self.files[d.0 as usize].path).next();
        let mut certain = d.0 == from.at.0
            || !module.is_some_and(|m| self.patched.contains(m) || self.remade.contains(m));
        let own = self.class_of((d.0, def.scope));
        let changed = on.zip(own).filter(|(t, own)| self.changes(*t, *own));
        let me = changed.filter(|_| *again < AGAIN).map(|(t, _)| t);
        certain &= me.is_some() == changed.is_some();
        *again += usize::from(me.is_some());
        Some(((d, me), certain))
    }

    /// What a call runs whose value is dropped, of `nodes`: of a function that
    /// gives back a closure, its own or that of another such function, what it
    /// calls before that. And whether one of those asserts before that itself,
    /// and whether all are such.
    fn before(&self, nodes: Vec<Node>, depth: usize, again: &mut usize) -> (Vec<Node>, bool, bool) {
        let (mut out, mut asserts, mut all) = (Vec::new(), false, true);
        for n in nodes {
            let def = (n.0.0 != GROUP).then(|| self.def(n.0));
            let Some((def, judged)) = def.and_then(|d| Some((d, d.judged.as_ref()?))) else {
                all = false;
                out.push(n);
                continue;
            };
            let from = From {
                at: (n.0.0, def.scope),
                me: n.1,
            };
            let first = judged.first.as_deref();
            // `func outer(want int) func(*testing.T) { return pays(want) }`
            let mut inner = (Vec::new(), false, false);
            if first.is_none() && depth > 0 {
                let mut given = Vec::new();
                for (callee, args) in &judged.calls {
                    if judged.returns.contains(callee)
                        && let Some(ran) = self.bodies(from, callee, *args, again)
                    {
                        given.extend(ran.nodes);
                    }
                }
                if !given.is_empty() {
                    inner = self.before(given, depth - 1, again);
                }
            }
            if first.is_none() && !inner.2 {
                all = false;
                out.push(n);
                continue;
            }
            let first = first.unwrap_or(judged);
            out.extend(inner.0);
            asserts |= first.asserts || inner.1;
            asserts |= (first.named.iter()).any(|c| !first.calls.iter().any(|(k, _)| k == c));
            for (callee, args) in &first.calls {
                if first.returns.contains(callee) {
                    continue;
                }
                match self.bodies(from, callee, *args, again) {
                    Some(ran) => out.extend(ran.nodes),
                    None => asserts |= first.named.contains(callee),
                }
            }
        }
        (out, asserts, all)
    }

    /// Go: whether a `Test…` is called without the handle of a test:
    /// `TestStore(nil, 3)`. A method may have it from its suite.
    fn lacks_handle(&self, call: &Call, ran: &Ran) -> bool {
        let is_test = |n: &Node| {
            n.0.0 != GROUP && {
                let def = self.def(n.0);
                let gives = def.judged.as_ref().is_some_and(|j| j.first.is_some());
                let of = self.scope((n.0.0, def.scope)).parent;
                !gives && self.scope((n.0.0, of)).kind == Kind::File
            }
        };
        call.handles.is_empty()
            && last_segment(&call.callee).starts_with("Test")
            && ran.nodes.iter().all(is_test)
    }

    /// [`Engine::certain`] of a name that may stand for another function.
    fn certain_first(&self, named: &Named, name: &str) -> bool {
        named.defs.iter().all(|d| self.def(*d).of.is_empty()) || self.certain(named, name)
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
            let mut next = Named {
                sure: named.sure && named.defs.len() == 1,
                ..Named::default()
            };
            let mut defs = Vec::new();
            for d in named.defs.iter().copied() {
                let def = self.def(d);
                if def.of.is_empty() {
                    defs.push(d);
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
                next.sure &= found.sure && !self.is_unsure(d);
                defs.extend_from_slice(&found.defs);
            }
            next.defs = defs.into();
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
            found.sure
                && !found.defs.is_empty()
                && found
                    .defs
                    .iter()
                    .all(|d| self.def(*d).judged.as_ref().is_some_and(|j| j.swallows))
        })
    }

    /// What runs when a `with` is over: `__exit__` of what was made for it.
    /// What a class asks of its arguments when it is made or entered is no
    /// check of the test's.
    fn entered(&self, from: From, call: &'a Call) -> Option<Ran> {
        if !call.entered {
            return None;
        }
        let t = self.type_of(from, &call.callee, STEPS).or_else(|| {
            let name = last_segment(&call.callee);
            name.starts_with(char::is_uppercase)
                .then(|| self.find_type(from.at, name))
                .flatten()
                .map(|t| Typed { sure: false, ..t })
        })?;
        let mut nodes = Vec::new();
        let mut certain = t.sure && self.clear(t.at, None);
        let found = self.member(t, "__exit__", ANY);
        certain &= found.defs.is_empty() || self.certain(&found, "__exit__");
        if found.defs.len() > MANY {
            return None;
        }
        for d in found.defs.iter().copied() {
            let own = self.files[d.0 as usize].support || d.0 == from.at.0;
            if own && self.def(d).judged.is_some() {
                nodes.push((d, None));
            } else {
                certain = false;
            }
        }
        (!nodes.is_empty()).then_some(Ran { nodes, certain })
    }
}

#[derive(Clone, Copy)]
enum Receiver {
    /// The lambda has none: `this` is what it is around it.
    None,
    Unknown,
    Of(Typed),
}

/// What a body can come to by what it calls.
#[derive(Default)]
struct Reached {
    asserts: bool,
    fails: bool,
    /// It fails only by what it calls: nothing said it fails by itself.
    calls: Vec<usize>,
    /// Of these, the ones that are certain to be called where the function is,
    /// and those of which one is.
    only: Vec<usize>,
    either: Vec<Vec<usize>>,
    ways: Vec<usize>,
    /// Assertions by their name; and whether one of several is meant.
    named: Vec<(usize, bool)>,
    /// It asserts by the name of what it calls, where several are meant.
    by_name: bool,
    /// What it raises is caught.
    swallowed: bool,
    /// Something in it is not known: it calls what sounds like a check and is
    /// not certain to be none.
    open: bool,
    /// What it hands to something else.
    hands: Vec<usize>,
    /// Both.
    leads: Vec<usize>,
    /// Rust: a macro, by its arms. Which of them a call takes is not looked
    /// at, so it asserts if as many do: all that do not hand on to another.
    needs: usize,
    again: bool,
}

impl Reached {
    /// Notes what one call runs: all of it, or one of these.
    fn runs(&mut self, all: &[usize], either: bool) {
        self.calls.extend(all);
        match either {
            true => self.either.push(all.to_vec()),
            false => self.only.extend(all),
        }
    }
}

/// What the calls of a file check only by one of two definitions of a name,
/// where the other checks nothing: both, as the report says it.
pub type Splits = Vec<((u32, u32), String)>;

/// What each call of each file comes to. `by_name` says, for a callee of a
/// file that is not resolved, whether a function of that name asserts; `mixed`
/// that types of Java and Kotlin may be extended by files that are not read.
///
/// What is there under a condition can only be held against a test. So this is
/// asked twice, without a look at conditions and with one, and the lower of
/// the two answers stands: a definition that the run does have is no credit
/// where the first says that nothing is checked, or says nothing.
pub(crate) fn verdicts<'a>(
    files: &'a [File<'a>],
    mixed: bool,
    by_name: &dyn Fn(usize, &str) -> bool,
) -> Vec<(Verdicts, Splits)> {
    let mut all = answers(files, mixed, by_name, true);
    let differs = |f: &File<'_>| {
        let of = f.modules.children.get(f.path);
        let at_times = |d: &Def| d.under || d.builds[1] == Has::No;
        f.defs.family == Some(Family::Ruby)
            || f.defs.conditional
            || f.built.is_some()
            || f.defs.defs.iter().any(at_times)
            || f.defs.scopes.iter().any(|s| s.under)
            || of.is_some_and(|of| of.values().any(|(times, _)| *times > 1))
    };
    if !files.iter().any(differs) {
        return all;
    }
    let looked = answers(files, mixed, by_name, false);
    for ((plain, splits), (now, split)) in all.iter_mut().zip(looked) {
        *splits = split;
        // What the run does not have is judged by its name.
        plain.retain(|span, v| !v.asserts || v.guess || now.contains_key(span));
        for (span, v) in now {
            match plain.get_mut(&span) {
                Some(known) if known.asserts && (!v.asserts || v.guess) => *known = v,
                Some(known) => known.fails &= v.fails,
                None if !v.asserts => _ = plain.insert(span, v),
                None => {}
            }
        }
    }
    all
}

/// [`verdicts`], by conditions or, `plain`, without a look at them.
fn answers<'a>(
    files: &'a [File<'a>],
    mixed: bool,
    by_name: &dyn Fn(usize, &str) -> bool,
    plain: bool,
) -> Vec<(Verdicts, Splits)> {
    let e = Engine::new(files, mixed, plain);
    let is_macro = |file: usize, c: &Call| {
        files[file].defs.family == Some(Family::Rust) && c.callee.ends_with('!')
    };
    let mut again = 0usize;
    // Every body that is reached, and its place in `nodes`.
    // Go: a function that is given the test's handle for a small interface is
    // another than the same without it. Rust: so is one that a macro runs.
    let mut ids: HashMap<(Node, bool), usize> = HashMap::new();
    let mut nodes: Vec<(Node, bool)> = Vec::new();
    let mut id_given = |n: Node, given: &dyn Fn(u8) -> bool, nodes: &mut Vec<(Node, bool)>| {
        // One that stands for many has no body of its own.
        let own = (n.0.0 != GROUP).then(|| e.def(n.0));
        let judged = own.and_then(|d| d.judged.as_ref());
        let handed = judged.is_some_and(|j| j.checks_if_given(given));
        let n = (n, handed || e.reads_tested.get());
        *ids.entry(n).or_insert_with(|| {
            nodes.push(n);
            nodes.len() - 1
        })
    };
    let test_at = |d: DefRef| {
        let judged = (d.0 != GROUP).then(|| e.def(d).judged.as_ref());
        judged.flatten().and_then(|j| j.test.clone())
    };
    // The file, what the call runs, whether that is certain, what it is given,
    // and whether it asserts whatever that does.
    // With that, whether it runs only one of them.
    type Made<'a> = (usize, &'a Call, Vec<usize>, bool, Vec<usize>, bool, bool);
    let mut calls: Vec<Made> = Vec::new();
    // Rust: the macros that count by their name.
    let mut guesses: Vec<(usize, (u32, u32))> = Vec::new();
    // Go: functions that are named without being called.
    let mut values: Vec<(usize, (u32, u32), usize, bool)> = Vec::new();
    // Functions that call what they were given, or something with no name.
    let mut given_calls: HashSet<DefRef> = HashSet::new();
    // Go, Rust: what a function calls only to drop what it gives.
    let mut drops: HashMap<(Place, &str), bool> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let mut body_of: Vec<Option<u32>> = vec![None; f.defs.scopes.len()];
        for (d, def) in f.defs.defs.iter().enumerate() {
            if def.of.is_empty() && def.scope != 0 {
                body_of[def.scope as usize] = Some(d as u32);
            }
        }
        let i32 = i as u32;
        let mut leave_open = |scope: u32| {
            let around = e.outward((i32, scope));
            given_calls.extend(around.filter_map(|s| Some((i32, body_of[s.1 as usize]?))));
        };
        f.defs.unnamed.iter().for_each(|s| leave_open(*s));
        for c in &f.defs.calls {
            let from = From {
                at: (i as u32, c.scope),
                me: None,
            };
            let gives = matches!(f.defs.family, Some(Family::Go | Family::Rust));
            if gives {
                let only = drops.entry((from.at, &c.callee)).or_insert(true);
                *only &= c.alone;
            }
            let handed = |p: u8| c.handles.contains(&p);
            let mut found = e.bodies_given(from, &c.callee, c.args, &handed, &mut again);
            if found.is_none() && f.defs.family == Some(Family::Python) {
                found = e.entered(from, c);
            }
            let rust = f.defs.family == Some(Family::Rust);
            let credited = || macros::is_named(&c.callee) && by_name(i, &c.callee);
            if rust && found.is_none() && credited() {
                // One of the project's in a module with a dependency's name.
                e.reads_tested.set(true);
                found = e.bodies_given(from, &c.callee, c.args, &handed, &mut again);
                // A file that is read on its own says nothing of the others.
                let lost = is_macro(i, c) && !f.path.is_empty() && e.is_lost(from, &c.callee);
                guesses.extend(lost.then_some((i, c.span)));
            }
            if is_macro(i, c) {
                // That the code under test can panic is no check of the test's.
                let kept = |d: DefRef| d.0 == i as u32 || e.drops(d) || !e.is_tested_macro(d);
                found = found.filter(|r| r.nodes.iter().all(|n| kept(n.0)));
            }
            if found.is_none() && c.scope != 0 && e.is_given(from, &c.callee) {
                leave_open(c.scope);
            }
            found =
                found.filter(|ran| f.defs.family != Some(Family::Go) || !e.lacks_handle(c, ran));
            if let Some(Ran {
                nodes: mut ran,
                mut certain,
            }) = found
            {
                let mut asserts = false;
                let several = ran.len();
                if gives && c.alone {
                    let all;
                    (ran, asserts, all) = e.before(ran, MOST_GIVEN, &mut again);
                    certain |= all;
                }
                let mut given: Vec<usize> = Vec::new();
                let mut certain = certain && !(c.spreads && e.counts(&ran));
                for h in c.hands.iter().filter(|h| *h != LAMBDA) {
                    match e.bodies(from, h, ANY, &mut again) {
                        Some(r) => given.extend(
                            r.nodes
                                .into_iter()
                                .map(|n| id_given(n, &|_| false, &mut nodes)),
                        ),
                        None => certain &= way_to_fail(h).is_none(),
                    }
                }
                let either = several > 1 && ran.len() == several;
                let ran = ran.into_iter();
                let ran = ran.map(|n| id_given(n, &handed, &mut nodes)).collect();
                calls.push((i, c, ran, certain, given, asserts, either));
            }
            e.reads_tested.set(false);
        }
        let go = f.defs.family == Some(Family::Go);
        for (span, scope, given) in f.defs.values.iter().filter(|_| f.support) {
            let from = From {
                at: (i32, *scope),
                me: None,
            };
            // In the others only what certainly runs is asked about.
            let runs = e.runs_given(from, given);
            if (go || runs)
                && let Some(Ran {
                    nodes: ran,
                    certain: true,
                }) = e.bodies(from, &given.0, ANY, &mut again)
                && let [n] = ran[..]
            {
                values.push((i, *span, id_given(n, &|_| false, &mut nodes), runs));
            }
        }
    }
    let mut reached: Vec<Reached> = Vec::new();
    let mut at = 0;
    while at < nodes.len() {
        let ((d, me), handed) = nodes[at];
        at += 1;
        e.reads_tested.set(false);
        if d.0 == GROUP {
            let group = e.groups.borrow()[d.1 as usize].clone();
            let any: Vec<usize> = (group.iter())
                .map(|n| id_given(*n, &|_| false, &mut nodes))
                .collect();
            reached.push(Reached {
                calls: any.clone(),
                either: vec![any.clone()],
                ways: any,
                ..Reached::default()
            });
            continue;
        }
        let def = e.def(d);
        let rust = e.family(d.0) == Family::Rust;
        let expands = rust && e.called[d.0 as usize][d.1 as usize].ends_with('!');
        let by_macro = rust && handed || expands && e.is_product(d);
        e.reads_tested.set(by_macro);
        let Some(mut j) = def.judged.as_ref() else {
            reached.push(Reached::default());
            continue;
        };
        if let Some((GROUP, arm)) = me {
            j = &j.arms[arm as usize];
        } else if !j.arms.is_empty() {
            let arms = (0..j.arms.len()).map(|a| (d, Some((GROUP, a as u32))));
            let arms: Vec<usize> = arms.map(|n| id_given(n, &|_| false, &mut nodes)).collect();
            reached.push(Reached {
                needs: j.arms.iter().filter(|a| !a.again).count(),
                calls: arms.clone(),
                only: arms.clone(),
                ways: arms,
                ..Reached::default()
            });
            continue;
        }
        let from = From {
            at: (d.0, def.scope),
            me: me.filter(|m| m.0 != GROUP),
        };
        if !def.decorators.is_empty() && e.swallowed(d) {
            reached.push(Reached {
                swallowed: true,
                ..Reached::default()
            });
            continue;
        }
        let by_suite = j.suite.iter().any(|field| e.asserts_by(d, field));
        // Named like an assertion, and not a call that can be looked up.
        let other = |c: &&String| !j.calls.iter().any(|(k, _)| k == *c);
        let mut r = Reached {
            asserts: j.asserts
                || by_suite
                || handed && j.by_small
                || j.named.iter().any(|c| other(&c)),
            fails: j.ways.as_ref().is_none_or(|w| w.contains(BY_ITSELF)),
            again: j.again,
            open: j.leaves || !j.suite.is_empty() && !by_suite || given_calls.contains(&d),
            ..Reached::default()
        };
        for given in &j.gives {
            let runs = e.runs_given(from, given);
            let Some(ran) = e.bodies(from, &given.0, ANY, &mut again) else {
                continue;
            };
            r.open |= !ran.certain;
            let ran = ran
                .nodes
                .into_iter()
                .map(|n| id_given(n, &|_| false, &mut nodes));
            match runs {
                true => {
                    let ran: Vec<usize> = ran.collect();
                    if j.ways.is_some() {
                        r.ways.extend(&ran);
                    }
                    r.runs(&ran, ran.len() > 1);
                }
                false => r.hands.extend(ran),
            }
        }
        for h in &def.hands {
            match e.bodies(from, h, ANY, &mut again) {
                Some(ran) => {
                    let ran = ran
                        .nodes
                        .into_iter()
                        .map(|n| id_given(n, &|_| false, &mut nodes));
                    r.hands.extend(ran);
                }
                // `d.addCallback(self.assertEqual, 3)`
                None => r.open |= way_to_fail(h).is_some(),
            }
        }
        // The same name with several numbers of arguments, side by side.
        for (callee, args) in &j.calls {
            let way = j.ways.as_ref().is_some_and(|w| w.contains(callee));
            // `same(a, b)` says nothing of what it does; its body does. One
            // that sounds like a check and is no way to fail compares a
            // value with itself.
            let plain = j.ways.is_some() && way_to_fail(callee).is_none();
            let named = j.named.contains(callee);
            // It gives on what it was given itself.
            let given = |p: u8| {
                let of = j.passes.range((callee.clone(), p, None)..);
                of.take_while(|(c, at, _)| c == callee && *at == p)
                    .any(|(_, _, own)| own.is_none() || handed)
            };
            let mut ran = e.bodies_given(from, callee, *args, &given, &mut again);
            let several = ran.as_ref().map_or(0, |r| r.nodes.len());
            let mut runs = Vec::new();
            if let Some(ran) = &mut ran {
                // A helper that only calls a function of the code under test
                // checks nothing by what that asserts of its own.
                if def.for_tests && !e.files[d.0 as usize].support && !named {
                    ran.nodes.retain(|n| n.0.0 == GROUP || !e.is_product(n.0));
                } else if rust && !by_macro && callee.ends_with('!') {
                    ran.nodes.retain(|n| !e.is_tested_macro(n.0));
                }
                if drops.get(&(from.at, callee)) == Some(&true) {
                    let before = e.before(std::mem::take(&mut ran.nodes), MOST_GIVEN, &mut again);
                    ran.nodes = before.0;
                    r.asserts |= before.1;
                    r.fails |= before.1;
                }
            }
            let spread = j.spreads.contains(callee);
            let certain =
                (ran.as_ref()).is_some_and(|r| r.certain && !(spread && e.counts(&r.nodes)));
            // One of the project's, and not known which.
            r.open |= !certain && ran.is_some();
            r.open |= (expands || by_macro) && ran.is_none() && e.is_lost(from, callee);
            // `use std::process::exit;`
            if expands && matches!(callee.as_str(), "exit" | "abort") {
                let mut all = e.imports[d.0 as usize]
                    .get(callee.as_str())
                    .into_iter()
                    .flatten();
                let ends = all.any(|i| i.spec.starts_with("std::process::"));
                (r.asserts, r.fails) = (r.asserts || ends, r.fails || ends);
            }
            for n in ran.into_iter().flat_map(|r| r.nodes) {
                // A helper that runs a test is no check: it may do more.
                if j.test.is_none() && test_at(n.0).is_some() {
                    continue;
                }
                let tested = expands && n.0.0 != GROUP && e.is_product(n.0);
                // One that never returns is no condition.
                let tested = tested && e.def(n.0).returns != ":!";
                let n = id_given(n, &given, &mut nodes);
                // Whether that is a check or the code's own condition for
                // going on, only its author knows.
                if tested && !callee.ends_with('!') && !macros::is_named(callee) {
                    r.hands.push(n);
                    continue;
                }
                runs.push(n);
                if way || plain {
                    r.ways.push(n);
                }
                if named && j.ways.is_some() {
                    r.named.push((n, several > 1));
                }
            }
            let either = several > 1 && several == runs.len();
            r.runs(&runs, either);
            if !certain {
                // That another of its name checks something is a guess: it
                // is no credit for what calls this, and nothing against it.
                let guess = !named && by_name(d.0 as usize, callee);
                r.asserts |= named && !either;
                r.by_name |= named && either;
                r.fails |= way || (plain && (named || guess));
                r.open |= guess || (!named && way_to_fail(callee).is_some());
            }
        }
        // A way that is no call as such: a macro in a macro.
        for w in j.ways.iter().flatten().filter(|w| *w != BY_ITSELF) {
            if j.calls.iter().any(|(c, _)| c == w) {
                continue;
            }
            match e.bodies(from, w, ANY, &mut again) {
                Some(ran) => {
                    r.fails |= !ran.certain;
                    let ran = ran
                        .nodes
                        .into_iter()
                        .map(|n| id_given(n, &|_| false, &mut nodes));
                    r.ways.extend(ran);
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
        |r| (0, &r.ways),
        |n| !reached[n].swallowed,
    );
    let checks = |r: &Reached| r.asserts || r.by_name || r.named.iter().any(|(n, _)| fails[*n]);
    let asserts = spread(&reached, checks, |r| (r.needs, &r.calls), |n| fails[n]);
    let any = |all: &Vec<usize>| all.iter().any(|n| asserts[*n]);
    let some = |r: &Reached| r.needs > 0 && any(&r.calls);
    let left = |r: &Reached| r.open || any(&r.hands) || some(r);
    // What is handed over runs as well, for all that is known.
    for r in &mut reached {
        r.leads = r.calls.iter().chain(&r.hands).copied().collect();
    }
    let open = spread(&reached, left, |r| (0, &r.leads), |_| true);
    // Of several that may be meant, one that checks something and one that does
    // nothing and does not say so. Where a function has overloads, two are not
    // two of one.
    let split = |all: &[usize]| {
        let def = |n: &usize| {
            let (file, d) = nodes[*n].0.0;
            (file != GROUP).then(|| e.def((file, d)))
        };
        let typed = |n: &usize| {
            let family = e.family(nodes[*n].0.0.0);
            matches!(family, Family::Java | Family::Kotlin | Family::CSharp)
        };
        let own = || all.iter().filter(|n| def(n).is_some() && !typed(n));
        let does = own().find(|n| asserts[**n])?;
        let nothing = |n: &&usize| !asserts[**n] && !open[**n] && !def(n).is_some_and(|d| d.stops);
        Some((*does, *own().find(nothing)?))
    };
    let splits: Vec<Option<(usize, usize)>> = (reached.iter())
        .map(|r| r.either.iter().find_map(|all| split(all)))
        .collect();
    for r in &mut reached {
        for all in std::mem::take(&mut r.either) {
            if split(&all).is_none() {
                r.only.extend(all);
            }
        }
    }
    let surely = |r: &Reached| r.asserts || r.named.iter().any(|(n, either)| !either && fails[*n]);
    let firm = spread(&reached, surely, |r| (r.needs, &r.only), |n| fails[n]);
    // Which two leave open whether `n` checks something.
    let between = |mut n: usize| {
        for _ in 0..DEEPEST {
            if let Some(pair) = splits[n] {
                return Some(pair);
            }
            let mut next = reached[n].calls.iter().copied();
            n = next.find(|m| asserts[*m] && !firm[*m])?;
        }
        None
    };
    let told = |(does, not): (usize, usize)| {
        let at = |n: usize| {
            let (file, d) = nodes[n].0.0;
            format!("{}:{}", files[file as usize].path, e.def((file, d)).line)
        };
        let (file, d) = nodes[does].0.0;
        let name = e.called[file as usize][d as usize];
        format!(
            "`{name}`, which checks something at {} and nothing at {}. Which of the two runs is not known",
            at(does),
            at(not)
        )
    };
    let mut out: Vec<(Verdicts, Splits)> = files.iter().map(|_| Default::default()).collect();
    for (file, c, found, certain, given, own, either) in calls {
        // A generator that nobody asks for a value runs nothing; and a test
        // of Playwright's is over before what it does not await.
        let left = c.alone
            && (e.family(file as u32) != Family::JavaScript || e.imports_playwright(file as u32));
        let runs = |n: &&usize| !(left && nodes[**n].0.0.0 != GROUP && e.def(nodes[**n].0.0).lazy);
        let checks = || found.iter().copied().filter(|n| runs(&n) && asserts[*n]);
        let pair = split(&found).filter(|_| either);
        let sure = own || pair.is_none() && checks().any(|n| firm[n]);
        let pair = pair.or_else(|| checks().next().and_then(between));
        let pair = pair.filter(|_| !sure).map(told);
        let v = Verdict {
            asserts: own || checks().next().is_some(),
            fails: own || found.iter().filter(runs).any(|n| fails[*n]),
            test: found.iter().find_map(|n| test_at(nodes[*n].0.0)),
            drops: is_macro(file, c) && found.iter().all(|n| e.drops(nodes[*n].0.0)),
            guess: false,
        };
        // A macro that may check something in a way that is not seen.
        if is_macro(file, c) && !v.asserts && (v.fails || found.iter().any(|n| open[*n])) {
            let named = |d: DefRef| macros::is_named(e.called[d.0 as usize][d.1 as usize]);
            let tells = |n: &usize| named(nodes[*n].0.0) || some(&reached[*n]);
            if macros::is_named(&c.callee) || found.iter().any(tells) {
                guesses.push((file, c.span));
            }
            continue;
        }
        // Against a test only what is certain: its name decides.
        let known = certain
            && !found.iter().filter(runs).any(|n| open[*n])
            && !given.iter().any(|n| asserts[*n] || open[*n]);
        if known || v.asserts && v.fails {
            out[file].1.extend(pair.map(|two| (c.span, two)));
            out[file].0.insert(c.span, v);
        }
    }
    for (file, span, n, runs) in values {
        // A check that nobody finds credits nothing but in Go, whose own
        // reader asks what a value is.
        let go = e.family(file as u32) == Family::Go;
        if asserts[n] && fails[n] || go && (asserts[n] || !open[n]) {
            let v = Verdict {
                asserts: asserts[n],
                fails: runs,
                ..Verdict::default()
            };
            let pair = between(n).filter(|_| asserts[n] && !firm[n]).map(told);
            out[file].1.extend(pair.map(|two| (span, two)));
            out[file].0.insert(span, v);
        }
    }
    for (file, span) in guesses {
        let v = Verdict {
            asserts: true,
            fails: true,
            guess: true,
            ..Verdict::default()
        };
        out[file].0.insert(span, v);
    }
    out
}

/// The calls of a file, by the bytes they take.
type CallsAt<'a> = HashMap<(u32, u32), &'a Call>;

/// Looks up the definitions that the names in a repository's files stand for,
/// for one that asks about a few of them.
pub(crate) struct Definitions<'a> {
    engine: Engine<'a>,
    /// The calls of each file that was asked about, by where they are.
    calls: Known<u32, Rc<CallsAt<'a>>>,
}

/// An import of a file, and the files that it can mean.
pub(crate) struct Imported<'a> {
    pub kind: &'a ImportKind,
    pub spec: &'a str,
    pub files: Vec<&'a str>,
}

/// A function: the path of its file, where it is written there, and what it is
/// declared as.
pub(crate) type Written<'a> = (&'a str, (u32, u32), &'a str);

impl<'a> Definitions<'a> {
    pub(crate) fn new(files: &'a [File<'a>], mixed: bool) -> Self {
        Self {
            engine: Engine::new(files, mixed, true),
            calls: RefCell::default(),
        }
    }

    fn call(&self, path: &str, span: (u32, u32)) -> Option<(u32, &'a Call)> {
        let file = *self.engine.by_path.get(path)?;
        let mut known = self.calls.borrow_mut();
        let all = known.entry(file).or_insert_with(|| {
            let all = &self.engine.files[file as usize].defs.calls;
            Rc::new(all.iter().map(|c| (c.span, c)).collect())
        });
        Some((file, *all.get(&span)?))
    }

    /// The function that the call at `span` runs, when it is certain which.
    pub(crate) fn called(&self, path: &str, span: (u32, u32)) -> Option<Written<'a>> {
        let (file, call) = self.call(path, span)?;
        self.one(file, call.scope, &call.callee, call.args)
    }

    /// The function that `name` stands for where the call at `span` is.
    pub(crate) fn named(&self, path: &str, span: (u32, u32), name: &'a str) -> Option<Written<'a>> {
        let (file, call) = self.call(path, span)?;
        self.one(file, call.scope, name, ANY)
    }

    /// The file of the class that `name` stands for where the call at `span`
    /// is, when it is certain which.
    pub(crate) fn class(&self, path: &str, span: (u32, u32), name: &'a str) -> Option<&'a str> {
        let (file, call) = self.call(path, span)?;
        let t = self.engine.find_type((file, call.scope), name)?;
        t.sure.then(|| self.engine.files[t.at.0 as usize].path)
    }

    /// What a file imports as `local`, and `*` what it has all the names of.
    pub(crate) fn imports(&self, path: &str, local: &str) -> Vec<Imported<'a>> {
        let e = &self.engine;
        let Some(file) = e.by_path.get(path) else {
            return Vec::new();
        };
        let all = e.imports[*file as usize].get(local);
        let all = all.into_iter().flatten().take(NAMESAKES);
        all.map(|i| Imported {
            kind: &i.kind,
            spec: &i.spec,
            files: (e.imported_files(*file, i).into_iter())
                .map(|f| e.files[f as usize].path)
                .collect(),
        })
        .collect()
    }

    fn one(&self, file: u32, scope: u32, name: &'a str, args: u8) -> Option<Written<'a>> {
        let e = &self.engine;
        let from = From {
            at: (file, scope),
            me: None,
        };
        let last = last_segment(name).trim_matches('`');
        let found = e.resolve(from, name, args, STEPS * 2);
        let certain = e.certain_first(&found, last);
        let found = e.meant(found)?;
        let [d] = found.defs[..] else { return None };
        // What it calls of its own class can be another's.
        let own = e.class_of((d.0, e.def(d).scope));
        // Methods in another file than their type are its own.
        let same = |t, own| e.same_type(t, own) && e.whole(t) == e.whole(own);
        let changed =
            (found.on.zip(own)).is_some_and(|(t, own)| !same(t, own) && e.changes(t, own));
        let span = e.def(d).span;
        (certain && e.certain(&found, last) && !changed && span != (0, 0)).then(|| {
            let name = e.called[d.0 as usize][d.1 as usize];
            (e.files[d.0 as usize].path, span, name)
        })
    }
}

/// [`verdicts`], for a file read on its own.
pub(crate) fn alone(defs: &Defs, by_name: &dyn Fn(&str) -> bool) -> (Verdicts, Splits) {
    if defs.is_empty() {
        return Default::default();
    }
    let none = Default::default();
    let file = [File {
        path: "",
        defs,
        imports: &[],
        package: "",
        deps: None,
        group: String::new(),
        support: true,
        modules: &none,
        built: None,
    }];
    verdicts(&file, false, &|_, c| by_name(c))
        .pop()
        .unwrap_or_default()
}

/// The bodies for which `by_itself` holds, and all that call one through
/// `calls`, or as many as they need, as long as `may` holds of them.
fn spread(
    all: &[Reached],
    by_itself: impl Fn(&Reached) -> bool,
    calls: impl Fn(&Reached) -> (usize, &Vec<usize>),
    may: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut callers: Vec<Vec<usize>> = all.iter().map(|_| Vec::new()).collect();
    let mut needs = vec![0; all.len()];
    for (i, r) in all.iter().enumerate() {
        let (needed, calls) = calls(r);
        needs[i] = needed;
        for c in calls {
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
            needs[c] -= usize::from(needs[c] > 0 && !all[i].again);
            if needs[c] == 0 && !holds[c] && may(c) {
                holds[c] = true;
                open.push(c);
            }
        }
    }
    holds
}
