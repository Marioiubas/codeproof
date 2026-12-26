//! Python: the stand-ins of a test file (see [`super::stand_in`]): `patch`
//! and its relatives as a decorator, in a `with` or started by hand,
//! pytest-mock's `mocker`, `monkeypatch`, a member that is assigned; put in
//! place by the test, by its class or module, or by a fixture or set-up of
//! the file.

use super::node_text;
use super::shapes::{Made, Shape, Shapes, computes};
use super::stand_in::{self, Index, Kind, LOCAL, Place, SEP, Says, only_called, other_names};
use crate::walk::{Visit, preorder, preorder_with};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tree_sitter::Node;

mod own;

/// How many steps a name is followed.
const DEEP: usize = 6;
/// How many fixtures of one test are looked at.
const FIXTURES: usize = 64;
/// How many helpers that call each other are followed.
const HELPERS: usize = 4;

/// What a name of a function holds.
#[derive(Debug, Clone)]
enum Bound<'t> {
    Is(Node<'t>),
    /// `p = patch("shop.auth.verify")`, not started yet.
    Patcher(Vec<(String, Kind)>),
    /// `with monkeypatch.context() as m:`
    Monkeypatch,
    Other,
}

/// A function of the file, or its top level, as far as it was read.
#[derive(Debug, Default)]
struct Scope<'t, 's> {
    locals: BTreeMap<&'s str, Vec<(usize, Bound<'t>)>>,
    params: BTreeSet<&'s str>,
    /// Where the class it is in begins.
    class: Option<usize>,
    index: Index,
    /// The module's own statements: a test sees its variables as they are.
    top: bool,
    /// Where it puts back what a set-up may have replaced.
    restored: Option<usize>,
    /// The fixtures whose stand-ins are in place.
    fixtures: Vec<&'s str>,
    /// The calls whose mock is known by a name, or thrown away.
    kept: BTreeSet<usize>,
}

/// What a fixture does for the tests that ask for it.
#[derive(Debug, Default)]
struct Fixture<'t> {
    /// What it replaces until the test is over.
    index: Index,
    /// The class of what it gives.
    class: Option<String>,
    asks_for: Vec<String>,
    /// Whether it runs the code.
    runs: bool,
    made: Made<'t>,
}

/// A call that replaces something.
struct Patch {
    targets: Vec<(String, Kind)>,
    /// What the function it decorates is given.
    gives: Option<Kind>,
    /// It is in place at once: pytest-mock's.
    at_once: bool,
}

/// One name that an import binds.
struct Import {
    path: String,
    at: usize,
    /// The function it is in.
    within: Option<(usize, usize)>,
}

/// What every test of a file is judged by.
pub(super) struct FileStandIns<'t, 's> {
    source: &'s str,
    /// The module of the file itself: `tests.test_auth`.
    module: String,
    /// The names of it that a `patch("tests.test_auth.verify")` replaces.
    renamed: RefCell<BTreeSet<String>>,
    /// Local names, and what they import.
    imports: BTreeMap<&'s str, Vec<Import>>,
    /// Those of them that are neither the standard library's nor of a test.
    code: BTreeSet<&'s str>,
    of_tests: BTreeSet<&'s str>,
    /// `from shop.service import *`
    stars: bool,
    /// The variables, functions and classes of the module.
    vars: BTreeMap<&'s str, Node<'t>>,
    functions: BTreeMap<&'s str, Node<'t>>,
    classes: BTreeMap<&'s str, Node<'t>>,
    /// By the start of the class.
    methods: BTreeMap<(usize, &'s str), Node<'t>>,
    /// `self.limiter = RateLimiter(3)`
    attributes: BTreeMap<(usize, &'s str), Node<'t>>,
    /// The classes of the file that a class extends, nearest first, and how
    /// many of them have their set-ups run for its tests too.
    extends: BTreeMap<usize, (Vec<usize>, usize)>,
    fixtures: BTreeMap<&'s str, (Node<'t>, Option<usize>, OnceCell<Fixture<'t>>)>,
    /// What the module replaces as it is imported.
    top: Index,
    /// What is in place for all tests, or all of a class.
    everywhere: Index,
    /// Whose set-up runs the code: the classes', by where they begin, or that
    /// of all tests, at 0.
    set_up_runs: BTreeSet<usize>,
    /// The classes that a `@patch` decorates, and what it gives.
    gives: BTreeMap<usize, Vec<(Kind, String)>>,
    /// The names that a set-up knows a stand-in by, by where what it is for
    /// begins.
    links: BTreeMap<usize, Index>,
    /// What the helpers of the file change, by where they begin: `None` when
    /// that is not known.
    changed: RefCell<BTreeMap<usize, Option<Rc<Vec<String>>>>>,
    helping: Cell<usize>,
    /// The fixtures that are being read, each asked for by the one before.
    reading: RefCell<Vec<String>>,
    /// `svc` of `from shop.core import Svc, svc`: an object, as `shop.core`
    /// has classes and is no package.
    objects: BTreeSet<String>,
    /// By where they begin: what the functions return, and whether they put
    /// things back.
    returns: RefCell<BTreeMap<usize, Option<Node<'t>>>>,
    restores: RefCell<BTreeMap<usize, bool>>,
    /// What is known to be the test's own (see [`own`]), by node.
    owns: super::shapes::Owns<'t>,
    /// What the values that are being read are made of.
    made: RefCell<Made<'t>>,
    /// The same of what is in place before each test, by whose it is: that of
    /// a class, by where it begins, or of all tests, at 0.
    before: BTreeMap<usize, Made<'t>>,
    /// The classes of the project.
    shapes: &'t Shapes,
    roots: super::python::Roots,
}

/// One test, and what is replaced in it.
pub(super) struct TestStandIns<'f, 't, 's> {
    file: &'f FileStandIns<'t, 's>,
    scope: Scope<'t, 's>,
    /// The parameters that receive a mock.
    pub(super) given: BTreeSet<&'s str>,
    /// The last names of what is replaced.
    pub(super) names: BTreeSet<String>,
    /// Where the first of them is put in place.
    pub(super) first: usize,
    made: Made<'t>,
}

fn path_of(dotted: &str) -> String {
    dotted.trim().replace('.', "\u{1f}")
}

/// `tests.test_auth` of `tests/test_auth.py`.
fn module_of(file: &str) -> String {
    let file = file.strip_suffix(".py").unwrap_or(file);
    file.trim_start_matches(['.', '/'])
        .replace(['/', '\\'], ".")
}

fn last(path: &str) -> &str {
    path.rsplit(SEP).next().unwrap_or(path)
}

/// Whether a name is written like a class.
fn is_class_name(name: &str) -> bool {
    name.trim_start_matches([LOCAL, '_'])
        .starts_with(char::is_uppercase)
}

const MOCKS: &[&str] = &[
    "AsyncMock",
    "MagicMock",
    "Mock",
    "NonCallableMagicMock",
    "NonCallableMock",
    "ThreadingMock",
    "create_autospec",
];

/// What runs before each test of a class or module.
fn is_set_up(name: &str) -> bool {
    matches!(
        name,
        "setUp"
            | "setUpClass"
            | "setUpModule"
            | "asyncSetUp"
            | "setup"
            | "setup_class"
            | "setup_function"
            | "setup_method"
            | "setup_module"
    )
}

/// `self.enterContext(patch(…))`
fn is_enter(name: &str) -> bool {
    matches!(
        name,
        "enterContext" | "enterClassContext" | "enterAsyncContext" | "enter_context"
    )
}

/// What `unittest.TestCase` has that changes no stand-in.
fn is_of_unittest(name: &str) -> bool {
    matches!(
        name,
        "addAsyncCleanup"
            | "addClassCleanup"
            | "addCleanup"
            | "addTypeEqualityFunc"
            | "countTestCases"
            | "fail"
            | "id"
            | "shortDescription"
            | "skipTest"
            | "subTest"
    )
}

/// The value of `name=` in a call, or its `at`th by position.
fn argument<'t>(call: Node<'t>, at: usize, name: &str, source: &str) -> Option<Node<'t>> {
    let args = call.child_by_field_name("arguments")?;
    let mut w = args.walk();
    let mut position = 0;
    for a in args.named_children(&mut w) {
        match a.kind() {
            "comment" => {}
            "keyword_argument" => {
                let named = a.child_by_field_name("name")?;
                if node_text(named, source) == name {
                    return a.child_by_field_name("value");
                }
            }
            _ => {
                if position == at {
                    return Some(a);
                }
                position += 1;
            }
        }
    }
    None
}

fn keywords<'t, 's>(call: Node<'t>, source: &'s str) -> Vec<(&'s str, Node<'t>)> {
    let Some(args) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let mut w = args.walk();
    args.named_children(&mut w)
        .filter(|a| a.kind() == "keyword_argument")
        .filter_map(|a| {
            let name = a.child_by_field_name("name")?;
            Some((node_text(name, source), a.child_by_field_name("value")?))
        })
        .collect()
}

/// The decorators of a definition, and the definition.
fn decorators<'t>(decorated: Node<'t>) -> Vec<Node<'t>> {
    let mut w = decorated.walk();
    decorated
        .named_children(&mut w)
        .filter(|c| c.kind() == "decorator")
        .filter_map(|d| {
            let mut w = d.walk();
            d.named_children(&mut w).find(|c| c.kind() != "comment")
        })
        .collect()
}

/// Puts back what was replaced, whatever that was.
fn puts_back(name: &str) -> bool {
    matches!(
        name,
        "stop" | "stopall" | "undo" | "reload" | "restore" | "tearDown" | "doCleanups"
    ) || name.contains("unpatch")
        || name.starts_with("restore")
}

impl<'t, 's> FileStandIns<'t, 's> {
    pub(super) fn new(root: Node<'t>, source: &'s str, file: &str, shapes: &'t Shapes) -> Self {
        let mut out = Self {
            source,
            module: module_of(file),
            renamed: RefCell::default(),
            imports: BTreeMap::new(),
            code: BTreeSet::new(),
            of_tests: BTreeSet::new(),
            stars: false,
            vars: BTreeMap::new(),
            functions: BTreeMap::new(),
            classes: BTreeMap::new(),
            methods: BTreeMap::new(),
            attributes: BTreeMap::new(),
            extends: BTreeMap::new(),
            fixtures: BTreeMap::new(),
            top: Index::new(source.len()),
            everywhere: Index::new(source.len()),
            set_up_runs: BTreeSet::new(),
            gives: BTreeMap::new(),
            links: BTreeMap::new(),
            changed: RefCell::default(),
            helping: Cell::new(0),
            reading: RefCell::default(),
            objects: BTreeSet::new(),
            returns: RefCell::default(),
            restores: RefCell::default(),
            owns: RefCell::default(),
            made: RefCell::default(),
            before: BTreeMap::new(),
            shapes,
            roots: Default::default(),
        };
        let text = |n: Node<'_>| node_text(n, source).trim();
        // What runs without a test asking for it, with the range it is for.
        let mut hooks: Vec<(Node<'t>, Option<usize>, (usize, usize))> = Vec::new();
        let mut of_classes: Vec<(Node<'t>, Vec<Node<'t>>)> = Vec::new();
        let whole = (0, source.len());
        // The class a node is in, the decorators above it, and the function.
        type Range = Option<(usize, usize)>;
        type At<'t> = (Range, std::rc::Rc<Vec<Node<'t>>>, Range);
        let none = std::rc::Rc::new(Vec::new());
        let start: At<'t> = (None, none.clone(), None);
        preorder_with(root, start, |n, (class, above, inside)| {
            match n.kind() {
                "import_statement" | "import_from_statement" => {
                    out.import(n, *inside);
                    return None;
                }
                "decorated_definition" => {
                    return Some((*class, std::rc::Rc::new(decorators(n)), *inside));
                }
                "class_definition" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        out.classes.insert(text(name), n);
                    }
                    if !above.is_empty() {
                        of_classes.push((n, above.to_vec()));
                    }
                    let range = (n.start_byte(), n.end_byte());
                    return Some((Some(range), none.clone(), *inside));
                }
                "function_definition" if inside.is_none() => {
                    if let Some(name) = n.child_by_field_name("name").map(text) {
                        let start = class.map(|c| c.0);
                        match start {
                            Some(c) => drop(out.methods.insert((c, name), n)),
                            None => drop(out.functions.insert(name, n)),
                        }
                        let fixture = above.iter().find(|d| {
                            super::helpers::makes_fixture(text(**d).split('(').next().unwrap_or(""))
                        });
                        let mut every = is_set_up(name);
                        if let Some(d) = fixture {
                            let named = argument(*d, usize::MAX, "name", source)
                                .and_then(|v| plain(text(v)));
                            let name = named.unwrap_or(name);
                            every = argument(*d, usize::MAX, "autouse", source)
                                .is_some_and(|v| v.kind() == "true");
                            out.fixtures.insert(name, (n, start, OnceCell::new()));
                        }
                        if every {
                            hooks.push((n, start, class.unwrap_or(whole)));
                        }
                    }
                    let range = (n.start_byte(), n.end_byte());
                    return Some((*class, none.clone(), Some(range)));
                }
                "assignment" => {
                    let (left, right) = (
                        n.child_by_field_name("left"),
                        n.child_by_field_name("right"),
                    );
                    if let (Some(l), Some(r)) = (left, right) {
                        if l.kind() == "identifier" && class.is_none() && inside.is_none() {
                            out.vars.insert(text(l), r);
                        }
                        let of_self = l
                            .child_by_field_name("object")
                            .is_some_and(|o| matches!(text(o), "self" | "cls"));
                        if let (Some(c), true, Some(name)) =
                            (class, of_self, l.child_by_field_name("attribute"))
                            && r.kind() != "none"
                        {
                            out.attributes.insert((c.0, text(name)), r);
                        }
                    }
                }
                _ => {}
            }
            Some((*class, none.clone(), *inside))
        });
        out.reads_bases(&of_classes);
        // What the module itself replaces, as it is imported.
        let mut top = Scope {
            index: Index::new(source.len()),
            top: true,
            ..Scope::default()
        };
        out.read(root, &mut top);
        out.before.insert(0, out.made.take().before());
        let mut all = Index::new(source.len());
        for (class, above) in of_classes {
            let range = (class.start_byte(), class.end_byte());
            // The nearest is applied first.
            for d in above.into_iter().rev() {
                if let Some(p) = out.patch(d, &top, d.start_byte()) {
                    for (path, kind) in &p.targets {
                        all.put(path, *kind, range);
                    }
                    let given = p.gives.zip(p.targets.into_iter().next().map(|t| t.0));
                    out.gives.entry(range.0).or_default().extend(given);
                }
            }
            let made = out.made.take().before();
            out.before.entry(range.0).or_default().join(&made);
        }
        let runs = hooks.iter().filter(|(h, ..)| out.runs_code(*h));
        out.set_up_runs = runs.map(|(_, _, range)| range.0).collect();
        top.index.close();
        out.top = top.index;
        // By what it is for: what is replaced, and by which hook.
        let mut by_range: BTreeMap<(usize, usize), BTreeMap<String, (usize, Kind)>> =
            BTreeMap::new();
        for (i, (hook, class, range)) in hooks.into_iter().enumerate() {
            let done = out.leaves_in_place(hook, class).0;
            let made = out.made.take().before();
            out.before.entry(range.0).or_default().join(&made);
            if done.has_links() {
                let links = out.links.entry(range.0).or_insert_with(|| Index::new(0));
                for a in done.named() {
                    for b in other_names(&[&done], &a, 0, false).unwrap_or_default() {
                        links.link(&a, &b, 0, usize::MAX);
                    }
                }
            }
            let of = by_range.entry(range).or_default();
            for (path, kind) in done.active(usize::MAX - 1) {
                // Which of two hooks runs first is not known.
                let first = format!("{path}{SEP}");
                let members = of.range_mut(first.clone()..);
                for (_, (_, k)) in members
                    .take_while(|(p, _)| p.starts_with(&first))
                    .filter(|(_, (hook, k))| *hook != i && *k != Kind::Open)
                {
                    *k = Kind::Open;
                }
                let mut shorter = path.match_indices(SEP).map(|(at, _)| &path[..at]);
                let other = shorter.any(|p| of.get(p).is_some_and(|(hook, _)| *hook != i));
                let kind = if other { Kind::Open } else { kind };
                let had = of.get(&path).map_or(kind, |(_, k)| kind.max(*k));
                of.insert(path, (i, had));
            }
        }
        for (range, of) in by_range {
            for (path, (_, kind)) in of {
                all.put(&path, kind, range);
            }
        }
        all.close();
        out.everywhere = all;
        out
    }

    /// Notes what the classes of the file extend, of those of the file.
    fn reads_bases(&mut self, decorated: &[(Node<'t>, Vec<Node<'t>>)]) {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let decorated: BTreeSet<usize> = decorated.iter().map(|(c, _)| c.start_byte()).collect();
        // Whether its own set-up takes the place of those it inherits.
        let mut replaces = BTreeSet::new();
        for ((class, name), method) in &self.methods {
            if is_set_up(name) && !text(*method).contains("super") {
                replaces.insert(*class);
            }
        }
        let mut bases: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for class in self.classes.values() {
            if let Some(all) = class.child_by_field_name("superclasses") {
                let mut w = all.walk();
                let known = all.named_children(&mut w);
                let known = known.filter_map(|b| self.classes.get(text(b)));
                let known: Vec<usize> = known.map(|c| c.start_byte()).collect();
                if !known.is_empty() {
                    bases.insert(class.start_byte(), known);
                }
            }
        }
        for class in bases.keys() {
            let mut all = vec![*class];
            let mut set_up = usize::MAX;
            let mut next = 0;
            while let Some(c) = all.get(next).copied().filter(|_| all.len() <= DEEP) {
                next += 1;
                if replaces.contains(&c) {
                    set_up = set_up.min(all.len());
                }
                for b in bases.get(&c).into_iter().flatten() {
                    if !all.contains(b) {
                        // `@patch(…)` on a class is for its own tests.
                        if decorated.contains(b) {
                            set_up = set_up.min(all.len());
                        }
                        all.push(*b);
                    }
                }
            }
            let set_up = set_up.min(all.len());
            self.extends.insert(*class, (all, set_up));
        }
    }

    /// What `class` has by this name, or one it extends.
    fn has(
        &self,
        what: &BTreeMap<(usize, &'s str), Node<'t>>,
        class: usize,
        name: &str,
    ) -> Option<Node<'t>> {
        let own = what.get(&(class, name));
        let more = || (self.extends.get(&class)?.0.iter()).find_map(|c| what.get(&(*c, name)));
        own.or_else(more).copied()
    }

    /// The classes whose set-ups run for the tests of `class`: first itself.
    fn set_up_for(&self, class: Option<usize>) -> impl Iterator<Item = usize> {
        let more = class.and_then(|c| self.extends.get(&c));
        let more = more.map_or(&[][..], |(all, set_up)| &all[1..*set_up]);
        class.into_iter().chain(more.iter().copied())
    }

    /// The class of the project that `callee` names, where one is known.
    fn shape(&self, callee: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<&'t Shape> {
        let place = self.place(callee, scope, at, 0)?;
        let (module, name) = place.own.rsplit_once(SEP)?;
        let shape = self.shapes.get(&format!("py:{name}"))?;
        (!module.starts_with(LOCAL) && shape.is_of(module.split(SEP))).then_some(shape)
    }

    /// Whether a set-up calls anything of the code.
    fn runs_code(&self, n: Node<'t>) -> bool {
        let mut found = false;
        preorder(n, |c, _| {
            found |= c.kind() == "call"
                && c.child_by_field_name("function").is_some_and(|f| {
                    self.code.contains(self.roots.of(f, self.source))
                        && !(self.shape(f, &Scope::default(), f.start_byte()))
                            .is_some_and(|s| s.quiet)
                });
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// What the name `name` imports where `at` is.
    fn imported(&self, name: &str, at: usize) -> Option<&Import> {
        let all = self.imports.get(name)?;
        let nested = all
            .iter()
            .rfind(|i| i.within.is_some_and(|(from, to)| from <= at && at < to) && i.at <= at);
        nested.or_else(|| all.iter().rfind(|i| i.within.is_none()))
    }

    fn import(&mut self, n: Node<'t>, within: Option<(usize, usize)>) {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let module = n.child_by_field_name("module_name").map(text);
        let mut w = n.walk();
        let of_module: Vec<_> = n.children_by_field_name("name", &mut w).collect();
        self.stars |= of_module.is_empty()
            && module.is_some_and(|m| !super::python::is_python_stdlib_or_test_mod(m));
        // A module that has classes has objects too, and no modules.
        let has_classes = module.is_some_and(|m| {
            let classes = of_module.iter().map(|n| text(*n));
            let some = classes.into_iter().any(is_class_name);
            let known = format!("{}{SEP}", path_of(m));
            some || self.objects.contains(&known)
        });
        if let Some(m) = module.filter(|_| has_classes) {
            self.objects.insert(format!("{}{SEP}", path_of(m)));
        }
        for name in of_module {
            let alias = name.child_by_field_name("alias").map(text);
            let what = name
                .child_by_field_name("name")
                .map_or_else(|| text(name), text);
            let (local, path) = match (module, alias) {
                (Some(m), alias) if m.ends_with('.') => {
                    (alias.unwrap_or(what), format!("{m}{what}"))
                }
                (Some(m), alias) => (alias.unwrap_or(what), format!("{m}.{what}")),
                (None, Some(alias)) => (alias, what.to_string()),
                // `import shop.auth` binds `shop`.
                (None, None) => {
                    let top = what.split('.').next().unwrap_or(what);
                    (top, top.to_string())
                }
            };
            let from = module.unwrap_or(what);
            if super::python::is_python_test_module(from.trim_start_matches('.')) {
                self.of_tests.insert(local);
            } else if !super::python::is_python_stdlib_or_test_mod(from) && !computes(from) {
                self.code.insert(local);
            }
            self.imports.entry(local).or_default().push(Import {
                path: path_of(&path),
                at: n.start_byte(),
                within,
            });
        }
    }

    /// What `function` has replaced when it hands over to the test: at its
    /// `yield`, or when it is done. With the class of what it gives.
    fn leaves_in_place(&self, function: Node<'t>, class: Option<usize>) -> (Index, Option<String>) {
        let mut done = Index::new(usize::MAX);
        let Some(body) = function.child_by_field_name("body") else {
            return (done, None);
        };
        let params = parameters(function, self.source);
        let mut scope = Scope {
            index: Index::new(usize::MAX),
            class,
            params: params.iter().copied().collect(),
            ..Scope::default()
        };
        for name in params {
            self.asks_for(name, &mut scope);
        }
        self.read(body, &mut scope);
        let mut over = usize::MAX - 1;
        let mut gives = None;
        preorder(body, |n, _| match n.kind() {
            "function_definition" | "lambda" => Visit::Skip,
            "yield" => {
                over = n.start_byte();
                gives = n.named_child(0);
                Visit::Stop
            }
            "return_statement" => {
                gives = n.named_child(0);
                Visit::Descend
            }
            _ => Visit::Descend,
        });
        let given = gives.and_then(|g| self.place(g, &scope, g.end_byte(), 0));
        let at = over.min(body.end_byte());
        // `yield send, load`: the test may do with them what it wants.
        if let Some(g) = gives.filter(|_| given.is_none()) {
            match self.put_by_call(g, &scope, at) {
                Some(targets) => {
                    for (path, _) in targets {
                        done.link(GIVEN, &path, 0, usize::MAX);
                    }
                }
                None => self.gives_away(g, &mut scope, at),
            }
        }
        // The names that are still known when it is done.
        let stays =
            |p: &str| !p.starts_with(LOCAL) || p.starts_with(OF_SELF) || p.starts_with(OF_CLASS);
        for a in scope.index.named() {
            let rest = given.as_ref().and_then(|g| {
                let rest = a.strip_prefix(g.own.as_str())?;
                (rest.is_empty() || rest.starts_with(SEP)).then_some(rest)
            });
            if !stays(&a) && rest.is_none() {
                continue;
            }
            for b in other_names(&[&scope.index], &a, at, false).unwrap_or_default() {
                if stays(&b) {
                    if stays(&a) {
                        done.link(&a, &b, 0, usize::MAX);
                    }
                    if let Some(rest) = rest {
                        done.link(&format!("{GIVEN}{rest}"), &b, 0, usize::MAX);
                    }
                }
            }
        }
        if let Some(g) = given.as_ref().filter(|g| stays(&g.own)) {
            done.link(GIVEN, &g.own, 0, usize::MAX);
        }
        scope.index.close();
        for (path, kind) in scope.index.active(over) {
            done.put(&path, kind, (0, usize::MAX));
        }
        let made = gives.and_then(|g| {
            let patched = || match &self.put_by_call(g, &scope, at)?[..] {
                [(_, kind)] => Some(itself(*kind)),
                _ => None,
            };
            self.kind_of_mock(g, &scope, at).or_else(patched)
        });
        let kind = match given.as_ref().and_then(|g| scope.index.answers(g, at)) {
            Some(Says::Yes) => Some(Kind::Whole),
            Some(Says::Since(_)) => Some(Kind::Fake),
            _ => made,
        };
        if let Some(kind) = kind {
            done.put(GIVEN, kind, (0, usize::MAX));
        }
        // What it did to that, under the name the test knows it by.
        if let Some(g) = &given {
            for (path, kind) in scope.index.active(at) {
                let rest = path.strip_prefix(g.own.as_str());
                if let Some(rest) = rest.filter(|r| r.starts_with(SEP)) {
                    done.put(&format!("{GIVEN}{rest}"), kind, (0, usize::MAX));
                }
            }
        }
        done.close();
        (done, given.and_then(|g| g.class))
    }

    fn fixture(&self, name: &str) -> Option<&Fixture<'t>> {
        let (node, class, read) = self.fixtures.get(name)?;
        if let Some(known) = read.get() {
            return Some(known);
        }
        // One that asks for its own name means that of another file.
        let mut reading = self.reading.borrow_mut();
        if reading.len() >= FIXTURES || reading.iter().any(|r| r == name) {
            return None;
        }
        reading.push(name.to_string());
        drop(reading);
        let outer = self.made.take();
        let (index, class) = self.leaves_in_place(*node, *class);
        let made = self.made.replace(outer).before();
        self.reading.borrow_mut().pop();
        let asks_for = parameters(*node, self.source);
        Some(read.get_or_init(|| Fixture {
            index,
            class,
            runs: self.runs_code(*node),
            made,
            asks_for: asks_for.into_iter().map(str::to_string).collect(),
        }))
    }

    /// What the fixture `name` gives is `name` from here on.
    fn asks_for(&self, name: &str, scope: &mut Scope<'t, 's>) {
        let Some((name, _)) = self.fixtures.get_key_value(name) else {
            return;
        };
        scope.fixtures.push(name);
        let links = self.fixture(name).map(|f| &f.index);
        if let Some(links) = links.filter(|l| l.has_links()) {
            let own = format!("{LOCAL}{name}");
            let named = |p: &str| match p.strip_prefix(GIVEN) {
                Some(rest) => format!("{own}{rest}"),
                None => p.to_string(),
            };
            for a in links.named() {
                for b in other_names(&[links], &a, 0, false).unwrap_or_default() {
                    scope.index.link(&named(&a), &named(&b), 0, usize::MAX);
                }
            }
        }
    }

    /// The stand-ins of one test.
    pub(super) fn test(
        &self,
        function: Node<'t>,
        body: Node<'t>,
        above: &[Node<'t>],
        class: Option<Node<'t>>,
    ) -> TestStandIns<'_, 't, 's> {
        self.made.take();
        let params = parameters(function, self.source);
        let class = class.map(|c| c.start_byte());
        let end = body.end_byte();
        let mut scope = Scope {
            index: Index::new(end),
            class,
            params: params.iter().copied().collect(),
            ..Scope::default()
        };
        let mut gives: Vec<(Kind, String)> = Vec::new();
        let mut asked: Vec<&'s str> = params.clone();
        let mut data_first = false;
        for d in above {
            if let Some(p) = self.patch(*d, &scope, d.start_byte()) {
                for (path, kind) in &p.targets {
                    scope.index.put(path, *kind, (body.start_byte(), end));
                    // `patch.multiple(auth, verify=DEFAULT)` gives it by name.
                    if p.gives.is_none() && params.contains(&last(path)) {
                        let own = format!("{LOCAL}{}", last(path));
                        scope.index.link(&own, path, 0, usize::MAX);
                    }
                    self.shares_all(*d, path, &mut scope, d.start_byte(), usize::MAX);
                }
                let first = p.targets.into_iter().next().map(|t| t.0);
                gives.extend(p.gives.zip(first));
            }
            let name = node_text(*d, self.source);
            data_first |= name.starts_with("parameterized");
            if name.starts_with("pytest.mark.usefixtures") {
                asked.extend(
                    d.child_by_field_name("arguments")
                        .into_iter()
                        .flat_map(|a| {
                            let mut w = a.walk();
                            let all: Vec<&'s str> = a
                                .named_children(&mut w)
                                .filter_map(|s| plain(node_text(s, self.source).trim()))
                                .collect();
                            all
                        }),
                );
            }
        }
        if let Some(more) = class.and_then(|c| self.gives.get(&c)) {
            gives.extend(more.iter().cloned());
        }
        // The nearest decorator's comes first; those of `parameterized`
        // before all of them.
        let others = params.iter().filter(|p| !matches!(**p, "self" | "cls"));
        let count = others.clone().count();
        let skipped = if data_first {
            count.saturating_sub(gives.len())
        } else {
            0
        };
        let mut given: BTreeSet<&'s str> = BTreeSet::new();
        for (name, (kind, path)) in others.skip(skipped).zip(gives) {
            let own = format!("{LOCAL}{name}");
            scope.index.begin(&own, kind, 0);
            scope.index.link(&own, &path, 0, usize::MAX);
            if kind != Kind::Open {
                given.insert(name);
            }
        }
        // The fixtures it asks for, and those they ask for.
        let mut next = 0;
        while next < asked.len() && scope.fixtures.len() < FIXTURES {
            let name = asked[next];
            next += 1;
            let Some((name, _)) = self.fixtures.get_key_value(name) else {
                continue;
            };
            if scope.fixtures.contains(name) {
                continue;
            }
            self.asks_for(name, &mut scope);
            if let Some(f) = self.fixture(name) {
                if params.contains(name) && f.index.answers(&Place::of(GIVEN), 0) == Some(Says::Yes)
                {
                    given.insert(name);
                }
                let more = f.asks_for.iter();
                asked.extend(
                    more.filter_map(|a| self.fixtures.get_key_value(a.as_str()).map(|(k, _)| *k)),
                );
            }
        }
        self.read(body, &mut scope);
        scope.index.close();
        let names = scope.index.names();
        let mut made = self.made.take();
        let before = self.set_up_for(class).chain([0]);
        before
            .filter_map(|c| self.before.get(&c))
            .chain((scope.fixtures.iter()).filter_map(|f| Some(&self.fixture(f)?.made)))
            .for_each(|m| made.join(m));
        let outside = !(given.is_empty() && scope.fixtures.is_empty())
            || !self.everywhere.is_empty()
            || !self.top.is_empty();
        let first = match outside {
            true => 0,
            false => scope.index.first().unwrap_or(0),
        };
        TestStandIns {
            file: self,
            scope,
            given,
            names,
            first,
            made,
        }
    }

    /// Reads the statements of a function, or of the module: what its
    /// variables hold, and what it replaces from where to where.
    fn read(&self, body: Node<'t>, scope: &mut Scope<'t, 's>) {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let root = body.id();
        // The blocks it is in: where they end, and where they began.
        let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
        preorder(body, |n, _| {
            while let Some((end, start, mark)) = blocks.pop_if(|b| b.0 <= n.start_byte()) {
                scope.index.undo(mark, start, end);
            }
            let at = n.end_byte();
            match n.kind() {
                "function_definition" | "class_definition" if n.id() != root => {
                    if let Some(name) = n.child_by_field_name("name") {
                        bind(scope, text(name), at, Bound::Is(n));
                        self.overrides(n, text(name), scope);
                        if !scope.top && n.kind() == "function_definition" {
                            let own = scope.local(text(name), at);
                            self.shares(n, &own, scope, at, usize::MAX);
                        }
                    }
                    if !scope.top {
                        self.later(n, scope, at);
                    }
                    return Visit::Skip;
                }
                "lambda" => {
                    self.later(n, scope, at);
                    return Visit::Skip;
                }
                "with_statement" => {
                    blocks.push((at, n.start_byte(), scope.index.mark()));
                    let mut w = n.walk();
                    let clauses = n.named_children(&mut w);
                    for c in clauses.filter(|c| c.kind() == "with_clause") {
                        let mut w = c.walk();
                        for item in c.named_children(&mut w) {
                            self.enters(item, at, scope);
                        }
                    }
                }
                // What a mock is thrown away, or handed to who asked for it.
                "expression_statement" | "return_statement" | "yield" => {
                    scope.kept.extend(n.named_child(0).map(|c| c.id()));
                }
                "assignment" => self.assigns(n, scope),
                "named_expression" | "for_statement" | "for_in_clause" | "augmented_assignment" => {
                    let target = n
                        .child_by_field_name("left")
                        .or_else(|| n.child_by_field_name("name"));
                    match target.filter(|t| t.kind() == "identifier") {
                        Some(t) => bind(scope, text(t), n.start_byte(), Bound::Other),
                        None => self.changes_what(target, scope, at),
                    }
                    let from = n
                        .child_by_field_name("right")
                        .or_else(|| n.child_by_field_name("value"));
                    let only_calls = |name: Option<Node<'t>>, n: Node<'t>| {
                        let name = name.filter(|t| t.kind() == "identifier").map(text);
                        let body = n.child_by_field_name("body");
                        name.zip(body)
                            .is_some_and(|(t, b)| only_called(b, t, self.source))
                    };
                    // `for m in [send, load]`, `(m := send)`
                    let named = |f: Node<'_>| matches!(f.kind(), "identifier" | "attribute");
                    if let Some(from) = from.filter(|f| match n.kind() {
                        "augmented_assignment" => false,
                        "named_expression" => true,
                        "for_statement" if only_calls(target, n) => false,
                        _ => !named(*f),
                    }) {
                        self.gives_away(from, scope, from.start_byte());
                    }
                }
                "delete_statement" => {
                    let mut w = n.walk();
                    for c in n.named_children(&mut w) {
                        self.changes_what(Some(c), scope, at);
                    }
                }
                "call" => self.calls(n, scope),
                _ => {}
            }
            Visit::Descend
        });
        while let Some((end, start, mark)) = blocks.pop() {
            scope.index.undo(mark, start, end);
        }
    }

    /// What a function within a function, or a lambda, does to the stand-ins
    /// around it: when, is not known.
    fn later(&self, within: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        preorder(within, |n, _| {
            match n.kind() {
                "assignment" | "augmented_assignment" => {
                    self.changes_what(n.child_by_field_name("left"), scope, at);
                }
                "delete_statement" => {
                    let mut w = n.walk();
                    for c in n.named_children(&mut w) {
                        self.changes_what(Some(c), scope, at);
                    }
                }
                "call" => self.uses(n, scope, at, true),
                _ => {}
            }
            Visit::Descend
        });
    }

    /// All other names of `path`, those of a set-up too.
    fn others(
        &self,
        path: &str,
        scope: &Scope<'t, 's>,
        at: usize,
        members: bool,
    ) -> Option<Vec<String>> {
        let class = self
            .set_up_for(scope.class)
            .filter_map(|c| self.links.get(&c));
        let mut indexes = vec![&scope.index, &self.top];
        indexes.extend(class.into_iter().chain(self.links.get(&0)));
        other_names(&indexes, path, at, members)
    }

    /// From `at` on `path` is this, under all its names.
    fn changes(&self, path: &str, kind: Kind, scope: &mut Scope<'t, 's>, at: usize) {
        let members = matches!(kind, Kind::Lost | Kind::Open);
        match self.others(path, scope, at, members) {
            Some(all) => {
                for p in all {
                    let kind = scope.index.with(&p, kind);
                    scope.index.change(&p, kind, at);
                }
                scope.index.change(path, kind, at);
            }
            // Too many to follow.
            None => {
                scope.index.end_all(at);
                scope.restored.get_or_insert(at);
            }
        }
    }

    /// `path` is used in a way that may change what is in place there.
    fn loses(&self, path: &str, scope: &mut Scope<'t, 's>, at: usize) {
        let mut path = path;
        for own in ["__dict__", "side_effect", "return_value"] {
            path = path
                .strip_suffix(own)
                .and_then(|p| p.strip_suffix(SEP))
                .unwrap_or(path);
        }
        if !path.starts_with(NEW) && path != OWN_MODULE.trim_end_matches(SEP) {
            self.changes(path, Kind::Lost, scope, at);
        }
    }

    /// `del limiter.allow`, `limiter.count += 1`, `table["allow"] = fake`.
    fn changes_what(&self, n: Option<Node<'t>>, scope: &mut Scope<'t, 's>, at: usize) {
        let Some(n) = n else { return };
        match n.kind() {
            "identifier" => {}
            "attribute" => match self.place(n, scope, at, 0) {
                Some(p) => self.loses(&p.own, scope, at),
                None => self.gives_away(n, scope, at),
            },
            "subscript" => {
                if let Some(of) = n.child_by_field_name("value") {
                    self.gives_away(of, scope, at);
                }
            }
            _ => {
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if matches!(c.kind(), "attribute" | "subscript") {
                        self.changes_what(Some(c), scope, at);
                    }
                }
            }
        }
    }

    /// All that `n` names may be changed from here on: it is handed to
    /// something not known, or kept under a name that is not followed.
    fn gives_away(&self, n: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        let mut given = Vec::new();
        preorder(n, |a, _| match a.kind() {
            "identifier" | "attribute" => {
                given.push(a);
                Visit::Skip
            }
            // `vars(limiter)`, `type(limiter)`
            "call" => {
                let f = a.child_by_field_name("function");
                match f.map(|f| node_text(f, self.source).trim()) {
                    Some("vars" | "type" | "super") => Visit::Descend,
                    // Read with the call it is.
                    _ => Visit::Skip,
                }
            }
            "keyword_argument" => {
                given.extend(
                    a.child_by_field_name("value")
                        .filter(|v| matches!(v.kind(), "identifier" | "attribute")),
                );
                match a.child_by_field_name("value") {
                    Some(v) if !matches!(v.kind(), "identifier" | "attribute") => Visit::Descend,
                    _ => Visit::Skip,
                }
            }
            "lambda" | "comparison_operator" | "string" => Visit::Skip,
            _ => Visit::Descend,
        });
        for a in given {
            if let Some(p) = self.place(a, scope, at, 0) {
                self.loses(&p.own, scope, at);
            }
        }
    }

    /// `value` is known as `path` too: a mock with a name of its own, or one
    /// that `Mock(get=load)` has.
    fn shares(
        &self,
        value: Node<'t>,
        path: &str,
        scope: &mut Scope<'t, 's>,
        at: usize,
        until: usize,
    ) {
        match value.kind() {
            "identifier" | "attribute" => {
                if let Some(p) = self.place(value, scope, at, 0)
                    && p.own.starts_with(LOCAL)
                    && !p.own.starts_with(NEW)
                {
                    scope.index.link(path, &p.own, at, until);
                }
            }
            "call" => self.shares_all(value, path, scope, at, until),
            // One that runs a mock.
            "lambda" | "function_definition" => {
                let mut runs = Vec::new();
                let mut left = 512;
                preorder(value, |n, _| {
                    if n.kind() == "identifier"
                        && let Some(p) = self.place(n, scope, at, 0)
                        && p.own.starts_with(LOCAL)
                        && self.now(&p, scope, at).is_some_and(Kind::is_stand_in)
                    {
                        runs.push(p.own);
                    }
                    left -= 1;
                    if left == 0 {
                        Visit::Stop
                    } else {
                        Visit::Descend
                    }
                });
                for own in runs {
                    scope.index.link(path, &own, at, until);
                }
            }
            _ => {}
        }
    }

    /// The same for what a call that makes a mock is given.
    fn shares_all(
        &self,
        call: Node<'t>,
        path: &str,
        scope: &mut Scope<'t, 's>,
        at: usize,
        until: usize,
    ) {
        let how = call.child_by_field_name("function");
        let how = how.map_or("", |f| node_text(f, self.source).trim());
        let new = if how.ends_with(".object") { 2 } else { 1 };
        if how.contains("patch")
            && let Some(new) = argument(call, new, "new", self.source)
        {
            self.shares(new, path, scope, at, until);
        }
        for (name, value) in keywords(call, self.source) {
            if matches!(value.kind(), "identifier" | "attribute") {
                match name {
                    "side_effect" | "wraps" => self.shares(value, path, scope, at, until),
                    "new" | "target" | "spec" | "spec_set" | "autospec" | "new_callable" => {}
                    _ => {
                        let member = format!("{path}{SEP}{name}");
                        self.shares(value, &member, scope, at, until);
                    }
                }
            }
        }
    }

    /// What a call puts in place at once, when it gives the mock itself:
    /// `mocker.patch(…)`, `patch(…).start()`, `self.enterContext(patch(…))`.
    fn put_by_call(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
    ) -> Option<Vec<(String, Kind)>> {
        let f = n
            .child_by_field_name("function")
            .filter(|_| n.kind() == "call")?;
        let name = f.child_by_field_name("attribute").unwrap_or(f);
        if is_enter(node_text(name, self.source).trim()) {
            let given = argument(n, 0, "cm", self.source)?;
            return match self.bound(given, scope, at) {
                Some((_, Bound::Patcher(t))) => Some(t.clone()),
                _ => Some(self.patch(given, scope, at)?.targets),
            };
        }
        match self.patch(n, scope, at) {
            Some(p) => p.at_once.then_some(p.targets),
            None => self.started(n, scope, at),
        }
    }

    /// What is in the place of `place` as far as `scope` was read, or what a
    /// set-up left there.
    fn now(&self, place: &Place, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        let here = scope.index.now(place, at);
        if here.is_some() {
            return here;
        }
        let of_fixtures = scope.fixtures.iter().filter_map(|name| {
            let index = &self.fixture(name)?.index;
            let rest = place.own.strip_prefix(LOCAL)?.strip_prefix(name)?;
            let own = rest.is_empty() || rest.starts_with(SEP);
            let given = own.then(|| Place::of(format!("{GIVEN}{rest}")));
            given
                .and_then(|g| index.kind(&g, at))
                .or_else(|| index.kind(place, at))
        });
        of_fixtures.chain(self.everywhere.kind(place, at)).max()
    }

    /// `m.side_effect = fake`, `m.return_value = 3`.
    fn told(&self, of: &Place, name: &str, value: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        let now = self.now(of, scope, at);
        let kind = match name {
            "side_effect" => self.does(value, scope, at, 0),
            _ => self.gives_kind(value, scope, at),
        };
        let kind = kind.unwrap_or(Kind::Open);
        // A `side_effect` goes before what it gives back.
        let still = name == "return_value" || value.kind() == "none";
        let kind = match now {
            Some(Kind::Open | Kind::Lost) if still => Kind::Open,
            Some(Kind::Fake | Kind::Acts) if still => kind.max(Kind::Fake),
            _ => kind,
        };
        self.changes(&of.own, kind, scope, at);
        let member = of.clone().member(name).own;
        match name {
            "return_value" => self.puts(&member, value, scope, at),
            _ => self.shares(value, &of.own, scope, at, usize::MAX),
        }
    }

    /// Which paths a helper of the file may change, when it is called; `None`
    /// when that is not known.
    fn changed_by(&self, function: Node<'t>, class: Option<usize>) -> Option<Rc<Vec<String>>> {
        let key = function.start_byte();
        if let Some(known) = self.changed.borrow().get(&key) {
            return known.clone();
        }
        let body = function.child_by_field_name("body")?;
        // One that calls itself changes no more than it does.
        self.changed.borrow_mut().insert(key, Some(Rc::default()));
        let found = (self.helping.get() < HELPERS && !self.restores(function)).then(|| {
            self.helping.set(self.helping.get() + 1);
            let mut scope = Scope {
                index: Index::new(usize::MAX),
                class,
                params: parameters(function, self.source).into_iter().collect(),
                ..Scope::default()
            };
            self.read(body, &mut scope);
            self.helping.set(self.helping.get() - 1);
            let restored = scope.restored.is_some();
            scope.index.close();
            let all = scope.index.active(usize::MAX - 1).into_iter();
            let all = all.map(|(p, _)| p).filter(|p| {
                !p.starts_with(LOCAL) || p.starts_with(OF_SELF) || p.starts_with(OF_CLASS)
            });
            (!restored).then(|| Rc::new(all.collect()))
        });
        let found = found.flatten();
        self.changed.borrow_mut().insert(key, found.clone());
        found
    }

    /// `class Fake(Limiter):` with an `allow` of its own: that of a `Fake` is
    /// the test's.
    fn overrides(&self, class: Node<'t>, name: &'s str, scope: &mut Scope<'t, 's>) {
        let at = class.end_byte();
        let (Some(bases), Some(body)) = (
            class.child_by_field_name("superclasses"),
            class.child_by_field_name("body"),
        ) else {
            return;
        };
        let mut w = bases.walk();
        let of_code = bases
            .named_children(&mut w)
            .any(|b| self.code.contains(super::python::root_name(b, self.source)));
        if class.kind() != "class_definition" || !of_code {
            return;
        }
        let own = match scope.top {
            true => format!("{LOCAL}{name}"),
            false => scope.local(name, at),
        };
        let mut w = body.walk();
        for m in body.named_children(&mut w) {
            if m.kind() == "function_definition"
                && let Some(n) = m.child_by_field_name("name")
                && let Some(kind) = self.stands_in(m, scope, at, 0)
            {
                let path = format!("{own}{SEP}{}", node_text(n, self.source).trim());
                scope.index.begin(&path, kind, at);
            }
        }
    }

    /// `with patch("shop.auth.verify") as m:`
    fn enters(&self, item: Node<'t>, end: usize, scope: &mut Scope<'t, 's>) {
        let Some(value) = item.child_by_field_name("value") else {
            return;
        };
        let (value, alias) = match value.kind() {
            "as_pattern" => (
                value.named_child(0).unwrap_or(value),
                value
                    .child_by_field_name("alias")
                    .and_then(|a| a.named_child(0)),
            ),
            _ => (value, None),
        };
        let at = item.end_byte();
        scope.kept.insert(value.id());
        let targets = match self.patch(value, scope, at) {
            Some(p) => Some(p.targets),
            None => match self.bound(value, scope, at) {
                Some((_, Bound::Patcher(t))) => Some(t.clone()),
                _ => None,
            },
        };
        let name = alias
            .filter(|a| a.kind() == "identifier")
            .map(|a| node_text(a, self.source).trim());
        let Some(targets) = targets else {
            let of = value
                .child_by_field_name("function")
                .and_then(|f| self.place(f, scope, at, 0));
            let held = match of {
                Some(p)
                    if last(&p.own) == "context"
                        && p.own.to_lowercase().contains("monkeypatch") =>
                {
                    Bound::Monkeypatch
                }
                _ => Bound::Is(value),
            };
            if let Some(name) = name {
                bind(scope, name, at, held);
            }
            return;
        };
        for (path, kind) in &targets {
            scope.index.put(path, *kind, (at, end));
            self.shares_all(value, path, scope, at, end);
        }
        let own = match (name, alias) {
            (Some(name), _) => {
                bind(scope, name, at, Bound::Other);
                scope.local(name, at)
            }
            // `with patch(…) as self.send:`
            (None, Some(alias)) => match self.place(alias, scope, at, 0) {
                Some(p) => p.own,
                None => {
                    for (path, _) in &targets {
                        scope.index.put(path, Kind::Open, (at, end));
                    }
                    return;
                }
            },
            (None, None) => return,
        };
        if let [(_, kind)] = &targets[..] {
            scope.index.change(&own, itself(*kind), at);
        }
        for (path, _) in &targets {
            scope.index.link(&own, path, at, end);
        }
    }

    fn assigns(&self, n: Node<'t>, scope: &mut Scope<'t, 's>) {
        let (Some(left), Some(mut right)) = (
            n.child_by_field_name("left"),
            n.child_by_field_name("right"),
        ) else {
            return;
        };
        // `a = b = Mock()`
        while right.kind() == "assignment" {
            match right.child_by_field_name("right") {
                Some(r) => right = r,
                None => return,
            }
        }
        let at = n.end_byte();
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        match left.kind() {
            "identifier" => {
                let name = text(left);
                if let Some(targets) = self.put_by_call(right, scope, at) {
                    scope.kept.insert(right.id());
                    bind(scope, name, at, Bound::Other);
                    let own = scope.local(name, at);
                    self.is_mock_of(&own, &targets, scope, at);
                    return;
                }
                let held = match self.patch(right, scope, at) {
                    Some(p) => Bound::Patcher(p.targets),
                    None => match self.kind_of_mock(right, scope, at) {
                        Some(kind) => {
                            bind(scope, name, at, Bound::Other);
                            let own = scope.local(name, at);
                            scope.index.begin(&own, itself(kind), at);
                            self.shares_all(right, &own, scope, at, usize::MAX);
                            return;
                        }
                        None => Bound::Is(right),
                    },
                };
                bind(scope, name, at, held);
                // `mocks = [send, load]`
                if !matches!(right.kind(), "identifier" | "attribute" | "call" | "await") {
                    self.gives_away(right, scope, at);
                }
            }
            "attribute" => {
                let (Some(object), Some(name)) = (
                    left.child_by_field_name("object"),
                    left.child_by_field_name("attribute").map(text),
                ) else {
                    return;
                };
                let mut of = self.place(object, scope, at, 0);
                // `mocker.patch("shop.auth.verify").return_value = True`
                if let (None, Some([(path, _)])) =
                    (&of, self.put_by_call(object, scope, at).as_deref())
                {
                    scope.kept.insert(object.id());
                    of = Some(Place::of(path.clone()));
                }
                match of {
                    Some(of) => self.sets_member(&of, name, right, scope, at),
                    // `type(limiter).allow = fake`
                    None => self.gives_away(object, scope, at),
                }
            }
            // `sys.modules["shop.auth"] = Mock()`
            "subscript" => {
                let of = left
                    .child_by_field_name("value")
                    .and_then(|v| self.place(v, scope, at, 0));
                let key = left
                    .child_by_field_name("subscript")
                    .and_then(|k| self.string(k, scope, at, 0));
                if let (Some(of), Some(key)) = (of, key)
                    && of.own == SYS_MODULES
                {
                    self.puts(&path_of(&key), right, scope, at);
                    return;
                }
                self.changes_what(Some(left), scope, at);
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" => {
                let mut w = left.walk();
                for t in left.named_children(&mut w) {
                    if t.kind() == "identifier" {
                        bind(scope, text(t), at, Bound::Other);
                    }
                }
                self.changes_what(Some(left), scope, at);
                self.gives_away(right, scope, at);
            }
            _ => {}
        }
    }

    /// `own` holds the mock that is in the place of `targets`.
    fn is_mock_of(
        &self,
        own: &str,
        targets: &[(String, Kind)],
        scope: &mut Scope<'t, 's>,
        at: usize,
    ) {
        let kind = match targets {
            [(_, kind)] => itself(*kind),
            _ => Kind::Open,
        };
        scope.index.unlink(own);
        scope.index.change(own, kind, at);
        for (path, _) in targets {
            scope.index.link(own, path, at, usize::MAX);
        }
    }

    /// The member `name` of `of` is given a value.
    fn sets_member(
        &self,
        of: &Place,
        name: &str,
        value: Node<'t>,
        scope: &mut Scope<'t, 's>,
        at: usize,
    ) {
        // From here on it gives this, or does what the code does.
        if matches!(name, "side_effect" | "return_value") {
            return self.told(of, name, value, scope, at);
        }
        let path = of.clone().member(name).own;
        match self.put_by_call(value, scope, at) {
            Some(targets) => {
                scope.kept.insert(value.id());
                self.is_mock_of(&path, &targets, scope, at);
            }
            None => self.puts(&path, value, scope, at),
        }
    }

    /// From `at` on, `value` is in the place of `path`.
    fn puts(&self, path: &str, value: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        let kind = self.put_by(value, scope, at);
        scope.index.unlink(path);
        self.changes(path, kind, scope, at);
        self.shares(value, path, scope, at, usize::MAX);
        if !matches!(value.kind(), "identifier" | "attribute" | "call") {
            self.gives_away(value, scope, at);
        }
    }

    fn put_by(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Kind {
        let kind = self.stands_in(value, scope, at, 0);
        kind.unwrap_or_else(|| match self.own(value, scope, at, 0) {
            Some(_) if self.is_made_by_code(value) => Kind::Made,
            Some(_) => Kind::Set,
            // Its class may still be known: `Client(core.url())`.
            None if value.kind() == "call" && self.is_made_by_code(value) => Kind::Made,
            None => Kind::Open,
        })
    }

    /// `Client("u")`
    fn is_made_by_code(&self, n: Node<'t>) -> bool {
        n.kind() == "call"
            && n.child_by_field_name("function").is_some_and(|f| {
                let name = f.child_by_field_name("attribute").unwrap_or(f);
                self.code.contains(self.roots.of(f, self.source))
                    && is_class_name(node_text(name, self.source).trim())
            })
    }

    /// Whether a function of the tests puts back what was replaced.
    fn restores(&self, function: Node<'t>) -> bool {
        let known = self.restores.borrow().get(&function.start_byte()).copied();
        if let Some(known) = known {
            return known;
        }
        let mut found = false;
        preorder(function, |n, _| {
            if n.kind() == "call"
                && let Some(f) = n.child_by_field_name("function")
            {
                let name = f.child_by_field_name("attribute").unwrap_or(f);
                found |= puts_back(node_text(name, self.source).trim());
            }
            if found { Visit::Stop } else { Visit::Descend }
        });
        self.restores
            .borrow_mut()
            .insert(function.start_byte(), found);
        found
    }

    /// `p.start()`, `mocker.patch(…)`, `monkeypatch.setattr(…)`.
    fn calls(&self, n: Node<'t>, scope: &mut Scope<'t, 's>) {
        let at = n.end_byte();
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let Some(f) = n.child_by_field_name("function") else {
            return;
        };
        let name = match f.kind() {
            "attribute" => f.child_by_field_name("attribute").map_or("", text),
            _ => text(f),
        };
        let object = f.child_by_field_name("object");
        match name {
            "start" => {
                for (path, kind) in self.started(n, scope, at).unwrap_or_default() {
                    self.begins(n, &path, kind, scope, at);
                }
                return;
            }
            "stop" => {
                if let Some(Bound::Patcher(targets)) = object
                    .and_then(|o| self.bound(o, scope, at))
                    .map(|(_, b)| b.clone())
                {
                    for (path, _) in targets {
                        scope.index.end(&path, at);
                    }
                    return;
                }
                // One of a set-up: which, is not known.
                scope.index.end_all(at);
                scope.restored.get_or_insert(at);
                return;
            }
            _ if puts_back(name) => {
                scope.index.end_all(at);
                scope.restored.get_or_insert(at);
                // `core.unpatch(m)` in a `with`
                return self.uses(n, scope, at, false);
            }
            // `self.enterContext(patch(…))`
            _ if is_enter(name) => {
                for (path, kind) in self.put_by_call(n, scope, at).unwrap_or_default() {
                    self.begins(n, &path, kind, scope, at);
                }
                return;
            }
            "delattr" => {
                let of = argument(n, 0, "target", self.source);
                let path = of.and_then(|o| {
                    let name = argument(n, 1, "name", self.source);
                    let name = name.and_then(|v| self.string(v, scope, at, 0));
                    match self.string(o, scope, at, 0) {
                        Some(all) => Some(path_of(&all)),
                        None => Some(self.place(o, scope, at, 0)?.member(&name?).own),
                    }
                });
                match path {
                    Some(path) => self.changes(&path, Kind::Open, scope, at),
                    None => self.gives_away_all(n, scope, at),
                }
                return;
            }
            "setattr" | "setitem" => {
                self.sets(n, f, object, scope);
                return;
            }
            _ => {}
        }
        if let Some(p) = self.patch(n, scope, at) {
            if p.at_once {
                for (path, kind) in p.targets {
                    self.begins(n, &path, kind, scope, at);
                    self.shares_all(n, &path, scope, at, usize::MAX);
                }
            }
            return;
        }
        let own = match f.kind() {
            "identifier" if self.bound(f, scope, at).is_none() => self.functions.get(name).copied(),
            "attribute" => self.of_self(f, scope),
            _ => None,
        };
        if own.is_some_and(|f| self.restores(f)) {
            scope.index.end_all(at);
            scope.restored.get_or_insert(at);
        }
        if let Some(f) = own {
            let class = scope.class.filter(|_| object.is_some());
            match self.changed_by(f, class) {
                Some(all) => {
                    for path in all.iter() {
                        self.loses(path, scope, at);
                    }
                }
                None => {
                    scope.index.end_all(at);
                    scope.restored.get_or_insert(at);
                }
            }
        }
        self.uses(n, scope, at, false);
    }

    /// `path` is replaced from here on by the mock that `call` makes, unless
    /// that goes where it is not followed.
    fn begins(&self, call: Node<'t>, path: &str, kind: Kind, scope: &mut Scope<'t, 's>, at: usize) {
        let kind = match scope.kept.contains(&call.id()) {
            true => kind,
            false => Kind::Open,
        };
        scope.index.begin(path, kind, at);
    }

    fn gives_away_all(&self, call: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        if let Some(args) = call.child_by_field_name("arguments") {
            self.gives_away(args, scope, at);
        }
    }

    /// What a call may do to a stand-in: to the one it tells something, to
    /// those it is given, and to those of the object it is a method of. A
    /// call of the stand-in itself does nothing.
    fn uses(&self, n: Node<'t>, scope: &mut Scope<'t, 's>, at: usize, later: bool) {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let Some(f) = n.child_by_field_name("function") else {
            return;
        };
        let object = f.child_by_field_name("object");
        let name = f
            .child_by_field_name("attribute")
            .map_or_else(|| text(f), text);
        let root = self.roots.of(f, self.source);
        let of = object.and_then(|o| self.place(o, scope, at, 0));
        let arguments = n.child_by_field_name("arguments");
        let given = arguments.is_some_and(|a| a.named_child_count() > 0);
        match (name, &of) {
            ("configure_mock", Some(of)) => {
                let kind = self.of_options(n, scope, at).filter(|_| !later);
                let kind = match (kind, self.now(of, scope, at)) {
                    (None, _) | (_, Some(Kind::Open | Kind::Lost)) => Kind::Open,
                    (Some(k), Some(now @ (Kind::Fake | Kind::Acts))) => k.max(now),
                    (Some(k), _) => k,
                };
                self.changes(&of.own, kind, scope, at);
                self.shares_all(n, &of.own, scope, at, usize::MAX);
                return;
            }
            ("reset_mock", Some(of)) if given => return self.loses(&of.own, scope, at),
            ("attach_mock" | "mock_add_spec", Some(of)) => {
                self.loses(&of.own, scope, at);
                return self.gives_away_all(n, scope, at);
            }
            _ => {}
        }
        // A plain call, and a question how it was called.
        let callee = self.place(f, scope, at, 0);
        let now = callee.and_then(|p| self.now(&p, scope, at));
        let of_mock = object.is_some_and(|o| text(o).ends_with("__dict__"));
        if now.is_some_and(Kind::is_stand_in) && !of_mock {
            return;
        }
        let bare = object.is_none();
        let known = self.functions.contains_key(name) || self.bound(f, scope, at).is_some();
        if name.to_ascii_lowercase().contains("assert")
            || MOCKS.contains(&name)
            || super::python::OF_THE_TEST.contains(&root)
            || (bare && !known && own::BUILTINS.contains(&name))
            // The standard library changes nothing it is given.
            || (self.imports.contains_key(root)
                && !self.code.contains(root)
                && !self.of_tests.contains(root))
        {
            return;
        }
        match (object, of) {
            (Some(_), Some(of)) if matches!(&*of.own, "$self" | "$cls") => {
                // One of its own was read; what is not in the class may do
                // anything.
                if self.of_self(f, scope).is_none() && !is_of_unittest(name) {
                    self.loses(&of.own, scope, at);
                }
            }
            (Some(_), Some(of)) if self.is_object(&of.own) => self.loses(&of.own, scope, at),
            (Some(o), None) => self.gives_away(o, scope, at),
            _ => {}
        }
        self.gives_away_all(n, scope, at);
    }

    /// Whether a path is of an object or a class, which has methods that can
    /// change it, and not of a module.
    fn is_object(&self, path: &str) -> bool {
        let of = path.rsplit_once(SEP).map_or("", |(of, _)| of);
        path.starts_with(LOCAL)
            || path.split(SEP).any(is_class_name)
            || self.objects.contains(&format!("{of}{SEP}"))
    }

    /// `setattr(auth, "verify", fake)`, `monkeypatch.setattr("shop.auth.verify", fake)`,
    /// `monkeypatch.setitem(sys.modules, "shop.auth", fake)`.
    fn sets(&self, n: Node<'t>, f: Node<'t>, object: Option<Node<'t>>, scope: &mut Scope<'t, 's>) {
        let at = n.end_byte();
        let source = self.source;
        if let Some(o) = object {
            let of = node_text(o, source).trim();
            let monkey = of.to_ascii_lowercase().contains("monkeypatch")
                || matches!(self.bound(o, scope, at), Some((_, Bound::Monkeypatch)))
                || matches!(self.bound(o, scope, at), Some((_, Bound::Is(v)))
                    if node_text(*v, source).to_ascii_lowercase().contains("monkeypatch"));
            if !monkey {
                return;
            }
        } else if node_text(f, source).trim() == "setitem" {
            return;
        }
        let item = node_text(f, source).trim().ends_with("setitem");
        let first = argument(n, 0, "target", source).or_else(|| argument(n, 0, "dic", source));
        let Some(first) = first else {
            return;
        };
        let (path, value) = match self.string(first, scope, at, 0) {
            Some(target) => (path_of(&target), argument(n, 1, "name", source)),
            None => {
                let of = self.place(first, scope, at, 0);
                let name =
                    argument(n, 1, "name", source).and_then(|v| self.string(v, scope, at, 0));
                let (Some(of), Some(name)) = (of, name) else {
                    return self.gives_away(first, scope, at);
                };
                let value = argument(n, 2, "value", source);
                match (item, value) {
                    (true, _) if of.own == SYS_MODULES => (path_of(&name), value),
                    (true, _) => return self.loses(&of.own, scope, at),
                    (false, Some(v)) => return self.sets_member(&of, &name, v, scope, at),
                    (false, None) => (of.member(&name).own, value),
                }
            }
        };
        match value {
            Some(v) => self.puts(&path, v, scope, at),
            None => self.changes(&path, Kind::Open, scope, at),
        }
    }

    /// What `p.start()` puts in place.
    fn started(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
    ) -> Option<Vec<(String, Kind)>> {
        let f = n
            .child_by_field_name("function")
            .filter(|_| n.kind() == "call")?;
        let of = f.child_by_field_name("object")?;
        if node_text(f.child_by_field_name("attribute")?, self.source) != "start" {
            return None;
        }
        if let Some(p) = self.patch(of, scope, at) {
            return Some(p.targets);
        }
        if let Some((_, Bound::Patcher(t))) = self.bound(of, scope, at) {
            return Some(t.clone());
        }
        // `self.patcher.start()`
        let name = of.child_by_field_name("attribute")?;
        let name = node_text(name, self.source).trim();
        let made = self.has(&self.attributes, scope.class?, name)?;
        Some(self.patch(made, scope, at)?.targets)
    }

    /// What a call to `patch` or one of its relatives replaces.
    fn patch(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Patch> {
        let f = n
            .child_by_field_name("function")
            .filter(|_| n.kind() == "call")?;
        // Said by its name before it is followed.
        let written = node_text(f, self.source);
        let tail = match f.kind() {
            "attribute" => node_text(f.child_by_field_name("attribute")?, self.source).trim(),
            _ => written.trim(),
        };
        let place = self.place(f, scope, at, 0)?;
        let parts: Vec<&str> = place.own.split(SEP).collect();
        let (at_once, how) = match &parts[..] {
            ["unittest", "mock", rest @ ..] | ["mock", rest @ ..] => (false, rest),
            [m, rest @ ..] if m.starts_with(LOCAL) && m.ends_with("mocker") => (true, rest),
            // `from unittest.mock import *`
            ["$patch", rest @ ..] if tail != "start" => {
                return self.patches(n, scope, at, false, rest.first().copied().unwrap_or(""));
            }
            _ => return None,
        };
        match how {
            ["patch"] => self.patches(n, scope, at, at_once, ""),
            ["patch", how] => self.patches(n, scope, at, at_once, how),
            _ => None,
        }
    }

    fn patches(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        at_once: bool,
        how: &str,
    ) -> Option<Patch> {
        let source = self.source;
        let first = argument(
            n,
            0,
            if how == "dict" { "in_dict" } else { "target" },
            source,
        )?;
        let named = |scope: &Scope<'t, 's>| match self.string(first, scope, at, 0) {
            Some(s) => Some(path_of(&s)),
            None => self.place(first, scope, at, 0).map(|p| p.own),
        };
        let mut targets = Vec::new();
        let mut gives = None;
        match how {
            "" | "object" => {
                let (path, new) = match how {
                    "" => (self.target(&self.string(first, scope, at, 0)?), 1),
                    _ => {
                        let name = argument(n, 1, "attribute", source)?;
                        let name = self.string(name, scope, at, 0)?;
                        (format!("{}{SEP}{name}", named(scope)?), 2)
                    }
                };
                let new = argument(n, new, "new", source).filter(|v| {
                    last(
                        &self
                            .place(*v, scope, at, 0)
                            .map_or(String::new(), |p| p.own),
                    ) != "DEFAULT"
                });
                let kind = match new {
                    Some(v) => self.put_by(v, scope, at),
                    None => self.of_options(n, scope, at).unwrap_or(Kind::Open),
                };
                gives = new.is_none().then(|| itself(kind));
                targets.push((path, kind));
            }
            "multiple" => {
                let of = named(scope)?;
                for (name, value) in keywords(n, source) {
                    if matches!(
                        name,
                        "target" | "spec" | "create" | "spec_set" | "autospec" | "new_callable"
                    ) {
                        continue;
                    }
                    let default = node_text(value, source).trim().ends_with("DEFAULT");
                    let kind = match default {
                        true => Kind::Whole,
                        false => self.put_by(value, scope, at),
                    };
                    targets.push((format!("{of}{SEP}{name}"), kind));
                }
            }
            // `patch.dict("sys.modules", {"shop.auth": Mock()})`
            "dict" if named(scope)? == SYS_MODULES => {
                let values = argument(n, 1, "values", source)?;
                let mut w = values.walk();
                for pair in values.named_children(&mut w) {
                    let key = pair
                        .child_by_field_name("key")
                        .and_then(|k| self.string(k, scope, at, 0));
                    let kind = pair
                        .child_by_field_name("value")
                        .map(|v| self.put_by(v, scope, at));
                    targets.extend(key.zip(kind).map(|(k, kind)| (path_of(&k), kind)));
                }
            }
            _ => return None,
        }
        Some(Patch {
            targets,
            gives,
            at_once,
        })
    }

    /// The path of what a string names, of this module too.
    fn target(&self, dotted: &str) -> String {
        let dotted = dotted.trim();
        let (module, name) = self.module.rsplit_once('.').unwrap_or(("", &self.module));
        let mut rest = dotted;
        // `tests.test_auth.verify`, `test_auth.verify`
        while let Some((part, more)) = rest.split_once('.') {
            if part == name {
                let before = dotted[..dotted.len() - rest.len()].trim_end_matches('.');
                if !module.ends_with(before) {
                    break;
                }
                let own = more.split('.').next().unwrap_or(more);
                self.renamed.borrow_mut().insert(own.to_string());
                return format!("{OWN_MODULE}{}", path_of(more));
            }
            rest = more;
        }
        path_of(dotted)
    }

    /// What a mock made with these options stands for; `None` for one that
    /// may run the code after all.
    fn of_options(&self, call: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        let mut kind = Kind::Whole;
        for (name, value) in keywords(call, self.source) {
            match name {
                "autospec" | "create" | "instance" | "name" | "spec" | "spec_set" | "unsafe" => {}
                // Of `patch` and `patch.object`, read before.
                "attribute" | "target" => {}
                "wraps" if value.kind() == "none" => {}
                "wraps" => return None,
                "side_effect" => kind = kind.max(self.does(value, scope, at, 0)?),
                // As `new=X()`.
                "new_callable" => {
                    let name = self.place(value, scope, at, 0).map(|p| p.own);
                    match name.as_deref().map(last)? {
                        "PropertyMock" => kind = Kind::Read,
                        name if MOCKS.contains(&name) => {}
                        _ => return None,
                    }
                }
                "return_value" => kind = kind.max(self.gives_kind(value, scope, at)?),
                _ => kind = kind.max(self.has_kind(value, scope, at)?),
            }
        }
        // `Mock(**options)`
        let args = call.child_by_field_name("arguments")?;
        let mut w = args.walk();
        for a in args.named_children(&mut w) {
            if a.kind() == "dictionary_splat" {
                let of = a.named_child(0)?;
                self.own(of, scope, at, 0)?;
                let mut w = of.walk();
                let pairs = of.named_children(&mut w).filter(|p| p.kind() == "pair");
                let mut known = 0;
                for value in pairs.filter_map(|p| p.child_by_field_name("value")) {
                    known += 1;
                    kind = kind.max(self.has_kind(value, scope, at)?);
                }
                if known < of.named_child_count() || of.kind() != "dictionary" {
                    kind = kind.max(Kind::Fake);
                }
            }
        }
        Some(kind)
    }

    /// What a mock is that gives back `value`: what the code can change, it
    /// may have changed once it ran.
    fn gives_kind(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        self.own(value, scope, at, 0)?;
        Some(match self.is_fixed(value, scope, at, 0) {
            true => Kind::Whole,
            false => Kind::Fake,
        })
    }

    /// The same for one whose member `value` is.
    fn has_kind(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        match self.stands_in(value, scope, at, 0) {
            Some(Kind::Call | Kind::Whole | Kind::Read) => Some(Kind::Whole),
            Some(_) => Some(Kind::Fake),
            None => self.gives_kind(value, scope, at),
        }
    }

    /// `MagicMock(spec=RateLimiter)`, unless it runs the code after all.
    fn kind_of_mock(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        let f = n
            .child_by_field_name("function")
            .filter(|_| n.kind() == "call")?;
        let place = self.place(f, scope, at, 0)?;
        let parts: Vec<&str> = place.own.split(SEP).collect();
        let name = match &parts[..] {
            ["unittest", "mock", name] | ["mock", name] => *name,
            [m, name] if m.starts_with(LOCAL) && m.ends_with("mocker") => match *name {
                "stub" | "async_stub" => "Mock",
                name => name,
            },
            [name] => name
                .strip_prefix(LOCAL)
                .filter(|n| !self.classes.contains_key(n) && !self.functions.contains_key(n))?,
            _ => return None,
        };
        let kind = match name {
            "PropertyMock" => Kind::Read,
            _ if MOCKS.contains(&name) => Kind::Whole,
            _ => return None,
        };
        self.of_options(n, scope, at).map(|k| k.max(kind))
    }

    /// What a value stands for in the place of a member of the code, `None`
    /// where that is not known to be the test's own.
    fn stands_in(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<Kind> {
        if depth > DEEP {
            return None;
        }
        match n.kind() {
            "lambda" | "function_definition" => {
                let steady = self.own(n, scope, at, depth)?;
                Some(if steady { Kind::Call } else { Kind::Acts })
            }
            // What it answers, the code may have told it.
            "class_definition" => self.own(n, scope, at, depth).map(|_| Kind::Fake),
            "parenthesized_expression" => self.stands_in(n.named_child(0)?, scope, at, depth + 1),
            "identifier" => {
                let name = node_text(n, self.source).trim();
                if let Some(p) = self.place(n, scope, at, 0)
                    && let Some(kind) = scope.index.is_open(&p.own)
                    // `original` of `original = auth.verify` is not what is
                    // there now.
                    && p.own.starts_with(LOCAL)
                {
                    return Some(kind);
                }
                match self.bound(n, scope, at) {
                    Some((when, Bound::Is(v))) => {
                        return self.stands_in(*v, scope, *when, depth + 1);
                    }
                    Some(_) => return None,
                    None => {}
                }
                if scope.params.contains(name) {
                    let given = self.fixture(name)?;
                    return match given.index.answers(&Place::of(GIVEN), 0)? {
                        Says::Yes => Some(Kind::Whole),
                        Says::Since(_) => Some(Kind::Fake),
                        Says::No | Says::Lost => None,
                    };
                }
                let known = self.functions.get(name).or_else(|| self.classes.get(name));
                // A fake from another file of the tests is not looked into.
                let known = known.or_else(|| self.vars.get(name))?;
                self.stands_in(*known, &Scope::default(), 0, depth + 1)
            }
            // `self._fake_verify`
            "attribute" => self.stands_in(self.of_self(n, scope)?, scope, at, depth + 1),
            "call" => {
                if let Some(k) = self.kind_of_mock(n, scope, at) {
                    return Some(k);
                }
                let f = n.child_by_field_name("function")?;
                match node_text(f, self.source).trim() {
                    "staticmethod" | "classmethod" | "partial" | "functools.partial" => {
                        self.stands_in(argument(n, 0, "func", self.source)?, scope, at, depth + 1)
                    }
                    "property" => {
                        let get = argument(n, 0, "fget", self.source)?;
                        self.stands_in(get, scope, at, depth + 1)
                            .map(|_| Kind::Read)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// What a variable holds at `at`, and since when.
    fn bound<'a>(
        &self,
        n: Node<'_>,
        scope: &'a Scope<'t, 's>,
        at: usize,
    ) -> Option<&'a (usize, Bound<'t>)> {
        if n.kind() != "identifier" {
            return None;
        }
        let all = scope.locals.get(node_text(n, self.source).trim())?;
        let i = all.partition_point(|(when, _)| *when <= at);
        all.get(i.checked_sub(1)?)
    }

    /// What an expression names.
    fn place(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<Place> {
        if depth > DEEP {
            return None;
        }
        // The members, from the last to the first.
        let mut members: Vec<&'s str> = Vec::new();
        let mut n = n;
        loop {
            match n.kind() {
                "attribute" => {
                    members
                        .push(node_text(n.child_by_field_name("attribute")?, self.source).trim());
                    n = n.child_by_field_name("object")?;
                }
                "parenthesized_expression" | "await" => n = n.named_child(0)?,
                _ => break,
            }
            if members.len() > 2 * DEEP {
                return None;
            }
        }
        let mut place = match n.kind() {
            "identifier" => self.names(n, scope, at, depth)?,
            "call" => self.made(n, scope, at, depth)?,
            _ => return None,
        };
        while let Some(m) = members.pop() {
            // `self.limiter`, made by a set-up.
            let made = match (&*place.own, scope.class) {
                ("$self" | "$cls", Some(c)) => self.has(&self.attributes, c, m),
                _ => None,
            };
            place = place.member(m);
            if let Some(made) = made
                && let Some(of) = self.place(made, scope, at, depth + 1)
            {
                match of.own.starts_with(LOCAL) {
                    true => place.class = of.class,
                    // `self.auth = auth`
                    false => place = of.bound(made.start_byte(), true),
                }
            }
        }
        Some(place)
    }

    fn names(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<Place> {
        let name = node_text(n, self.source).trim();
        if let Some((when, held)) = self.bound(n, scope, at) {
            let own = local(name, *when);
            let Bound::Is(value) = held else {
                return Some(Place::of(own));
            };
            return Some(match self.place(*value, scope, *when, depth + 1) {
                // Another name of something that has one.
                Some(p) if !p.own.starts_with(NEW) => p.bound(*when, false),
                Some(p) => Place { own, ..p },
                None => Place::of(own),
            });
        }
        let own = format!("{LOCAL}{name}");
        if scope.params.contains(name) {
            let class = self.fixture(name).and_then(|f| f.class.clone());
            return Some(Place {
                own,
                class,
                bound: Vec::new(),
            });
        }
        if !self.renamed.borrow().is_empty() && self.renamed.borrow().contains(name) {
            return Some(Place::of(format!("{OWN_MODULE}{name}")));
        }
        if let Some(v) = self.vars.get(name) {
            return Some(match self.place(*v, scope, at, depth + 1) {
                Some(p) if !p.own.starts_with(NEW) => p.bound(v.start_byte(), true),
                Some(p) => Place { own, ..p },
                None => Place::of(own),
            });
        }
        let Some(import) = self.imported(name, at) else {
            return Some(Place::of(own));
        };
        Some(Place::of(import.path.clone()).bound(import.at, import.within.is_none()))
    }

    /// `RateLimiter(3)`, `getattr(auth, "verify")`, `make_limiter()`.
    fn made(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<Place> {
        let f = n.child_by_field_name("function")?;
        let name = node_text(f, self.source).trim();
        match name {
            "getattr" => {
                let of = self.place(argument(n, 0, "", self.source)?, scope, at, depth + 1)?;
                let name = argument(n, 1, "", self.source)?;
                return Some(of.member(&self.string(name, scope, at, depth + 1)?));
            }
            "import_module" | "importlib.import_module" | "__import__" => {
                let module = argument(n, 0, "name", self.source)?;
                return Some(Place::of(path_of(&self.string(
                    module,
                    scope,
                    at,
                    depth + 1,
                )?)));
            }
            _ => {}
        }
        let new = format!("{NEW}{}", n.start_byte());
        if f.kind() == "identifier"
            && self.bound(f, scope, at).is_none()
            && let Some(d) = self.functions.get(name)
            && !self.fixtures.contains_key(name)
        {
            let mut known = self.returns.borrow_mut();
            let gives = *known.entry(d.start_byte()).or_insert_with(|| {
                let mut gives = None;
                preorder(*d, |n, _| {
                    if n.kind() == "return_statement" {
                        gives = n.named_child(0);
                    }
                    Visit::Descend
                });
                gives
            });
            drop(known);
            // In a function of its own: none of these variables.
            let of = self.place(gives?, &Scope::default(), 0, depth + 2)?;
            return Some(Place { own: new, ..of });
        }
        let of = self.place(f, scope, at, depth + 1)?;
        is_class_name(last(&of.own)).then_some(Place {
            own: new,
            class: Some(of.own),
            bound: of.bound,
        })
    }

    /// What a string says, when it is written out: also `f"{MODULE}.verify"`
    /// and `f"{auth.__name__}.verify"`.
    fn string(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<String> {
        if depth > DEEP {
            return None;
        }
        let source = self.source;
        match n.kind() {
            "string" => {
                let text = node_text(n, source).trim();
                if let Some(p) = plain(text) {
                    return Some(p.to_string());
                }
                let mut said = String::new();
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    match c.kind() {
                        "string_start" | "string_end" => {}
                        "string_content" => said.push_str(node_text(c, source)),
                        "interpolation" => {
                            let of = c.child_by_field_name("expression").or(c.named_child(0))?;
                            said.push_str(&self.string(of, scope, at, depth + 1)?);
                        }
                        _ => return None,
                    }
                }
                Some(said)
            }
            "concatenated_string" => {
                let mut w = n.walk();
                n.named_children(&mut w)
                    .map(|c| self.string(c, scope, at, depth + 1))
                    .collect()
            }
            "binary_operator" => {
                let side = |f| self.string(n.child_by_field_name(f)?, scope, at, depth + 1);
                (n.child_by_field_name("operator")?.kind() == "+")
                    .then(|| Some(side("left")? + &side("right")?))?
            }
            "parenthesized_expression" => self.string(n.named_child(0)?, scope, at, depth + 1),
            "identifier" => {
                let name = node_text(n, source).trim();
                match self.bound(n, scope, at) {
                    Some((when, Bound::Is(v))) => self.string(*v, scope, *when, depth + 1),
                    Some(_) => None,
                    None if name == "__name__" => Some(self.module.clone()),
                    None => self.string(*self.vars.get(name)?, scope, at, depth + 1),
                }
            }
            // `auth.__name__`
            "attribute" if node_text(n.child_by_field_name("attribute")?, source) == "__name__" => {
                let of = self.place(n.child_by_field_name("object")?, scope, at, depth + 1)?;
                (!of.own.starts_with(LOCAL)).then(|| of.own.replace(SEP, "."))
            }
            _ => None,
        }
    }
}

/// An object that was just made, by where.
const NEW: &str = "$new@";
/// The names of the module of the tests.
const OWN_MODULE: &str = "$module\u{1f}";
/// What a fixture gives.
const GIVEN: &str = "$given";
const SYS_MODULES: &str = "sys\u{1f}modules";
const OF_SELF: &str = "$self\u{1f}";
const OF_CLASS: &str = "$cls\u{1f}";

fn local(name: &str, at: usize) -> String {
    format!("{LOCAL}{name}@{at}")
}

/// What a variable is that holds a stand-in of this kind.
fn itself(kind: Kind) -> Kind {
    match kind {
        // A `PropertyMock` is asked for its calls.
        Kind::Read => Kind::Whole,
        Kind::Set => Kind::Open,
        kind => kind,
    }
}

impl Scope<'_, '_> {
    /// The path of a variable that is set at `at`.
    fn local(&self, name: &str, at: usize) -> String {
        match self.top {
            true => format!("{LOCAL}{name}"),
            false => local(name, at),
        }
    }
}

fn bind<'t, 's>(scope: &mut Scope<'t, 's>, name: &'s str, at: usize, held: Bound<'t>) {
    if scope.top && !matches!(held, Bound::Patcher(_)) {
        return;
    }
    let of = scope.locals.entry(name).or_default();
    // In the order of the source, but for a statement within another.
    let i = of.partition_point(|(when, _)| *when <= at);
    of.insert(i, (at, held));
}

/// A string without anything to work out.
fn plain(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(['\\', '"', '\''])).then_some(inner)
}

fn parameters<'s>(function: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let Some(all) = function.child_by_field_name("parameters") else {
        return Vec::new();
    };
    let mut w = all.walk();
    all.named_children(&mut w)
        .filter_map(|p| match p.kind() {
            "identifier" => Some(p),
            "typed_parameter" => p.named_child(0).filter(|n| n.kind() == "identifier"),
            "default_parameter" | "typed_default_parameter" => p.child_by_field_name("name"),
            _ => None,
        })
        .map(|n| node_text(n, source).trim())
        .collect()
}

impl<'t, 's> TestStandIns<'_, 't, 's> {
    pub(super) fn is_empty(&self) -> bool {
        self.scope.index.is_empty()
            && self.file.everywhere.is_empty()
            && self.file.top.is_empty()
            && self.scope.fixtures.is_empty()
    }

    fn any(&self, place: &Place, at: usize, ask: Ask) -> Option<Says> {
        // What the test itself does is the last word.
        let here = ask(&self.scope.index, place, at);
        let restored = self.scope.restored.is_some_and(|r| r <= at);
        match here {
            None if restored => None,
            None => self.outside(place, at, ask),
            Some(Says::Lost) if restored => None,
            // It is another object, but of a class that may be patched.
            Some(Says::Lost) => {
                let class = place.class.clone();
                let class = class.filter(|_| self.scope.index.is_new(place, at));
                let class = class.and_then(|c| self.outside(&Place::of(c), at, ask));
                class.or_else(|| self.outside(place, at, ask).map(|_| Says::No))
            }
            here => here,
        }
    }

    fn set_up_runs(&self) -> bool {
        let mut fixtures = self.scope.fixtures.iter();
        let mut of = self.file.set_up_for(self.scope.class).chain([0]);
        of.any(|c| self.file.set_up_runs.contains(&c))
            || fixtures.any(|f| self.file.fixture(f).is_some_and(|f| f.runs))
    }

    /// The same by what was in place before the test.
    fn outside(&self, place: &Place, at: usize, ask: Ask) -> Option<Says> {
        // A set-up comes after the imports of the file.
        let mut later = place.clone();
        for b in later.bound.iter_mut().filter(|b| b.early) {
            b.at = usize::MAX;
        }
        let of_fixtures = self.scope.fixtures.iter().map(|name| {
            let f = self.file.fixture(name)?;
            let given = later
                .own
                .strip_prefix(LOCAL)
                .and_then(|p| p.strip_prefix(name))
                .filter(|rest| rest.is_empty() || rest.starts_with(SEP))
                .and_then(|rest| ask(&f.index, &Place::of(format!("{GIVEN}{rest}")), at));
            given.or_else(|| ask(&f.index, &later, at))
        });
        // A set-up it inherits is in place where its class is.
        let inherited = self.file.set_up_for(self.scope.class).skip(1);
        let hooks = std::iter::once(at).chain(inherited);
        let all = of_fixtures.chain(hooks.map(|at| ask(&self.file.everywhere, &later, at)));
        let set_up = match stand_in::together(all) {
            Some(Says::Since(_)) if self.set_up_runs() => Some(Says::No),
            Some(Says::Since(_)) => Some(Says::Since(0)),
            says => says,
        };
        let top = || {
            let end = self.file.source.len().saturating_sub(1);
            ask(&self.file.top, place, end).filter(|s| *s != Says::Lost)
        };
        match set_up {
            Some(Says::Lost) => top().map(|_| Says::No),
            Some(says) => Some(says),
            None => top(),
        }
    }

    /// Whether the test is given `name` by a fixture of the file.
    pub(super) fn of_a_fixture(&self, name: &str) -> bool {
        self.scope.fixtures.contains(&name)
    }

    /// Whether what the test is given was put there by a set-up that ran the
    /// code: what a mock recorded then is not of the test.
    pub(super) fn is_set_up_by_code(&self) -> bool {
        let of_set_up = !self.file.everywhere.is_empty() || !self.scope.fixtures.is_empty();
        of_set_up && self.set_up_runs()
    }

    /// The class of the project that `callee` names, where one is known.
    pub(super) fn shape(&self, callee: Node<'t>) -> Option<&'t Shape> {
        self.file.shape(callee, &self.scope, callee.start_byte())
    }

    /// Whether `callee` is a builtin, or of a module of Python's library, that
    /// runs nothing but what it is given.
    pub(super) fn is_library(&self, callee: Node<'t>) -> bool {
        let root = self.file.roots.of(callee, self.file.source);
        if self.scope.locals.contains_key(root)
            || self.scope.params.contains(root)
            || self.file.vars.contains_key(root)
            || self.file.functions.contains_key(root)
        {
            return false;
        }
        match self.file.imported(root, callee.start_byte()) {
            Some(i) => {
                let name = node_text(callee, self.source()).trim();
                let name = name.rsplit('.').next().unwrap_or(name);
                // While it waits, or in another process, the code may run.
                computes(i.path.split(SEP).next().unwrap_or(""))
                    && !matches!(name, "sleep" | "system" | "popen")
            }
            None => callee.kind() == "identifier" && own::BUILTINS.contains(&root),
        }
    }

    fn source(&self) -> &'s str {
        self.file.source
    }

    /// Since when the code may have changed what a stand-in gives.
    pub(super) fn made_since(&self) -> usize {
        self.made.since
    }

    /// Whether the member `name` of a value that a stand-in gives is, or may
    /// be, the code's: a property, what a constructor works out.
    pub(super) fn code_has(&self, name: &str) -> bool {
        let shape = |c| self.shape_of(c);
        !self.made.gives(name, shape, self.source())
    }

    /// Whether an object of the code may be in what a stand-in gives.
    pub(super) fn gives_objects(&self) -> bool {
        self.made.has_objects()
    }

    /// Whether comparing a value that a stand-in gives may run the code.
    pub(super) fn answers_itself(&self) -> bool {
        let shape = |c| self.shape_of(c);
        !self.made.are(shape, |s| !s.answers_itself())
    }

    /// The class of the object that `call` makes.
    fn shape_of(&self, call: Node<'t>) -> Option<&'t Shape> {
        self.shape(call.child_by_field_name("function")?)
    }

    /// Whether `n`, or the member `of` it, is as good as written out beside
    /// what a stand-in gives: `Order(1, 100)`, `FAKE`. Since when the code
    /// may have changed it.
    pub(super) fn is_own(&self, n: Node<'t>, member: Option<&str>) -> Option<usize> {
        let outer = self.file.made.take();
        let own = self.file.own(n, &self.scope, n.start_byte(), 0);
        let made = self.file.made.replace(outer);
        let shape = |c| self.shape_of(c);
        let plain = made.are(shape, |s| s.quiet && !s.answers_itself())
            && member.is_none_or(|m| made.gives(m, shape, self.source()));
        own.filter(|_| plain).map(|_| made.since)
    }

    /// The function `name` of the file.
    pub(super) fn helper(&self, name: &str) -> Option<Node<'t>> {
        let own = self.scope.locals.contains_key(name) || self.scope.params.contains(name);
        self.file.functions.get(name).copied().filter(|_| !own)
    }

    /// Whether a call of `callee` gives back what the test itself put there;
    /// `None` where nothing is known to be replaced.
    pub(super) fn answers(&self, callee: Node<'t>) -> Option<Says> {
        self.asks(callee, Index::answers)
    }

    /// Whether `n` reads a member that the test itself set.
    pub(super) fn holds(&self, n: Node<'t>) -> Option<Says> {
        self.asks(n, Index::holds)
    }

    fn asks(&self, n: Node<'t>, ask: Ask) -> Option<Says> {
        if self.is_empty() {
            return None;
        }
        let at = n.start_byte();
        self.any(&self.file.place(n, &self.scope, at, 0)?, at, ask)
    }
}

type Ask = fn(&Index, &Place, usize) -> Option<Says>;
