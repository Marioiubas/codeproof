//! Python: what a test method is worth to an override that calls it:
//! `super().test_total()`, `Base.test_total(self)`.
//!
//! The rule: an override earns something only where all of this can be seen;
//! everything else stays what it was, an override that checks nothing itself.
//!
//! - It holds nothing but that call, literals given to local names, and
//!   assertions of its own; it hands on all of its own parameters, by the
//!   names they have in the test above; it has no decorator but a plain mark
//!   ([`relays`]).
//! - Its class, those it extends, and the modules they are in only define
//!   things and make objects: no set-up and no fixture calls anything but a
//!   class of the project or a plain one ([`PLAIN`]), or sets anything but
//!   `self.x` ([`Module::steady`]); and no `conftest.py` above has a fixture
//!   for every test or a hook.
//! - The test above has a check of what it gets from an imported function, and
//!   before that nothing that could end it: only assignments, assertions and
//!   calls of what is known ([`dependable`]). A parameter will do where the
//!   fixture of its name gives such an object ([`Module::fixtures`]).

use super::node_text;
use crate::walk::{Links, Visit, preorder};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Python's own functions that a test may call before it checks.
const BUILTINS: &str = "abs dict enumerate float int isinstance len list max min next range \
    round set sorted str sum super tuple zip";

/// Classes of Python's own whose objects are what they are made of.
const PLAIN: &str = "Decimal Fraction Path PurePath UUID date datetime time timedelta";

/// Fixtures of pytest's own that a test may be about.
const PYTESTS: &str = "tmp_path capsys caplog";

/// Decorators that do not make a function run by itself.
const HARMLESS: &str = "staticmethod classmethod property setter contextmanager lru_cache wraps";

fn among(all: &str, name: &str) -> bool {
    all.split(' ').any(|a| a == name)
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    node_text(n, source).trim()
}

fn children(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    let all = n.named_children(&mut w);
    all.filter(|c| c.kind() != "comment").collect()
}

/// `@pytest.mark.slow`; not one with arguments, which may bring a fixture.
fn plain_mark(decorator: &str) -> bool {
    let name = decorator.trim().trim_start_matches('@');
    name.strip_prefix("pytest.mark.")
        .is_some_and(|m| !m.contains('(') && !m.starts_with("skip") && !m.starts_with("xfail"))
}

/// The names of the parameters after `self`, in order; `None` for a test with
/// a decorator that is no plain mark, a coroutine, or one that takes other
/// parameters than plain ones.
fn parameters(test: Node<'_>, fam: &Links<'_>, source: &str) -> Option<String> {
    let above = fam
        .parent(test)
        .filter(|p| p.kind() == "decorated_definition");
    let marked = above.is_none_or(|p| {
        let mut all = children(p).into_iter().filter(|c| c.kind() == "decorator");
        all.all(|d| plain_mark(text(d, source)))
    });
    if !marked || test.child(0).is_some_and(|c| c.kind() == "async") {
        return None;
    }
    let all = children(test.child_by_field_name("parameters")?);
    let names: Option<Vec<&str>> = all.iter().skip(1).map(|p| name_of(*p, source)).collect();
    names.map(|n| n.join(","))
}

/// `data`, `data: Rows`
fn name_of<'s>(p: Node<'_>, source: &'s str) -> Option<&'s str> {
    match p.kind() {
        "identifier" => Some(text(p, source)),
        "typed_parameter" => p
            .named_child(0)
            .filter(|n| n.kind() == "identifier")
            .map(|n| text(n, source)),
        _ => None,
    }
}

/// The calls by which a test runs the one above it, by their ids: none if it
/// does more than that and to check, or is in a class that is not
/// [`Module::steady`].
pub(crate) fn relays(
    test: Node<'_>,
    fam: &Links<'_>,
    source: &str,
    h: &super::helpers::FileHelpers,
) -> BTreeSet<usize> {
    let mut calls = BTreeSet::new();
    let class = super::helpers::python_enclosing_class(test, fam, source).unwrap_or_default();
    let given = |p: &str| {
        let near = h.fixtures.get(&format!("{class}.{p}"));
        let known = near.or_else(|| h.fixtures.get(p)).copied();
        known.unwrap_or_else(|| among(PYTESTS, p) && !h.fixtures.contains_key(ANY))
    };
    let (true, Some(own), Some(body)) = (
        h.steady.contains(&class),
        parameters(test, fam, source),
        test.child_by_field_name("body"),
    ) else {
        return calls;
    };
    for s in children(body) {
        let e = s.named_child(0);
        let fine = match (s.kind(), e.map_or("", |e| e.kind())) {
            ("pass_statement" | "assert_statement", _) => true,
            ("expression_statement", "string") => true,
            ("expression_statement" | "return_statement", "call") => e.is_some_and(|e| {
                let above = h.verdict(e).and_then(|v| v.test);
                let above = above.unwrap_or_else(|| "?".to_string());
                // See [`dependable`].
                let names = above.strip_prefix('*').unwrap_or(&above);
                let runs = names == own
                    && hands_on(e, source).as_ref() == Some(&own)
                    && (names == above || own.split(',').all(given));
                calls.extend(runs.then_some(e.id()));
                runs || text(e, source).starts_with("self.assert")
            }),
            ("expression_statement", "assignment") => e.is_some_and(|e| {
                let (l, r) = (
                    e.child_by_field_name("left"),
                    e.child_by_field_name("right"),
                );
                l.zip(r).is_some_and(|(l, r)| {
                    l.kind() == "identifier"
                        && !own.split(',').any(|p| p == text(l, source))
                        && literal(r)
                })
            }),
            _ => false,
        };
        if !fine {
            return BTreeSet::new();
        }
    }
    calls
}

/// `4`, `"a"`, `[1, 2]`
fn literal(n: Node<'_>) -> bool {
    let mut only = true;
    preorder(n, |c, _| {
        only &= !matches!(c.kind(), "identifier" | "call" | "lambda" | "yield");
        Visit::Descend
    });
    only
}

/// The names that a call gives its method: `data` for `super().test_x(data)`
/// and for `Base.test_x(self, data)`.
fn hands_on(call: Node<'_>, source: &str) -> Option<String> {
    let args = children(call.child_by_field_name("arguments")?);
    let names: Option<Vec<&str>> = args
        .iter()
        .map(|a| (a.kind() == "identifier").then(|| text(*a, source)))
        .collect();
    let names = names?;
    let names = names.strip_prefix(&["self"]).unwrap_or(&names);
    Some(names.join(","))
}

/// In [`Module::fixtures`]: `from tests.fixtures import *` may bring one of any
/// name, instead of those above it in the file and those of a `conftest.py`.
const ANY: &str = "*";

/// Adds the fixtures of a module to those of the directories above.
pub(crate) fn nearer(all: &mut BTreeMap<String, bool>, own: BTreeMap<String, bool>) {
    if own.contains_key(ANY) {
        all.clear();
    }
    all.extend(own);
}

/// What a module defines, for the tests of its classes.
pub(crate) struct Module<'s> {
    source: &'s str,
    /// What it may make objects of, by the first name: its imports, but for
    /// the libraries of mocks, and its own classes.
    from: BTreeSet<&'s str>,
    /// The classes that its set-ups and fixtures make objects of, but for the
    /// [`PLAIN`] ones: they have to be the project's.
    pub made: BTreeSet<String>,
    /// Where its classes begin, and end, that change nothing which a test is
    /// about.
    pub steady: BTreeMap<usize, usize>,
    /// Its fixtures, `svc` and `TestCart.svc`: whether one gives an object of
    /// those classes.
    pub fixtures: BTreeMap<String, bool>,
}

impl<'s> Module<'s> {
    pub fn new(root: Node<'_>, source: &'s str) -> Self {
        let from = Imports::new(root, source, &BTreeSet::new()).any;
        let mut m = Self {
            source,
            made: BTreeSet::new(),
            steady: BTreeMap::new(),
            // An imported one was not read.
            fixtures: from.iter().map(|n| (n.to_string(), false)).collect(),
            from,
        };
        if !["class ", "fixture", ANY]
            .iter()
            .any(|w| source.contains(w))
        {
            return m;
        }
        let name = |s: Node<'_>| s.child_by_field_name("name").map(|n| text(n, source));
        let all = children(root);
        let own = all.iter().filter(|s| s.kind() == "class_definition");
        m.from.extend(own.filter_map(|s| name(*s)));
        let mut fine = true;
        for s in all {
            if s.kind() == "import_from_statement"
                && children(s).iter().any(|c| c.kind() == "wildcard_import")
            {
                let above = m.fixtures.iter_mut().filter(|(n, _)| !n.contains('.'));
                above.for_each(|(_, gives)| *gives = false);
                m.fixtures.insert(ANY.to_string(), false);
            }
            fine &= match s.kind() {
                "import_statement" | "import_from_statement" | "future_import_statement" => true,
                "class_definition" => {
                    let of = format!("{}.", name(s).unwrap_or(""));
                    let body = s.child_by_field_name("body").map(children);
                    if body.into_iter().flatten().all(|b| m.defines(b, &of)) {
                        m.steady.insert(s.start_byte(), s.end_byte());
                    }
                    true
                }
                "if_statement" => text(s, source).starts_with("if __name__ =="),
                _ => m.defines(s, ""),
            };
        }
        if !fine {
            m.steady.clear();
            m.fixtures.values_mut().for_each(|gives| *gives = false);
        }
        m
    }

    /// Whether a statement of the module, or of the class `of`, only defines
    /// something.
    fn defines(&mut self, s: Node<'_>, of: &str) -> bool {
        let source = self.source;
        let (inner, above) = match s.kind() {
            "decorated_definition" => match s.child_by_field_name("definition") {
                Some(d) => (d, children(s)),
                None => return false,
            },
            _ => (s, Vec::new()),
        };
        match inner.kind() {
            "class_definition" => true,
            "function_definition" => {
                let name = inner.child_by_field_name("name");
                let name = name.map_or("", |n| text(n, source));
                let mut all = above.iter().filter(|d| d.kind() == "decorator");
                let fixture = all.find(|d| {
                    let d = text(**d, source).trim_start_matches('@');
                    let d = d.split('(').next().unwrap_or(d);
                    let last = d.rsplit('.').next().unwrap_or(d);
                    // `from pytest import fixture as auto`: any but these.
                    super::helpers::makes_fixture(d)
                        || !name.starts_with("test")
                            && !among(HARMLESS, last)
                            && !d.starts_with("pytest.mark.")
                });
                let body = inner.child_by_field_name("body").map(children);
                let body = body.unwrap_or_default();
                let runs = fixture.is_some() || super::py_stand_ins::is_set_up(name);
                let sets = !runs || body.iter().all(|s| self.sets(*s));
                if let Some(d) = fixture {
                    let given = body.last().and_then(|s| s.named_child(0));
                    let given = given.and_then(|e| match e.kind() {
                        "yield" => e.named_child(0),
                        _ => Some(e),
                    });
                    let gives = sets && given.is_some_and(|e| e.kind() == "call");
                    self.fixtures.insert(format!("{of}{name}"), gives);
                    // It has another name than it says.
                    if text(*d, source).contains("name=") {
                        return false;
                    }
                }
                let decides = ["assert", "__"].iter().any(|w| name.starts_with(w));
                sets && (of.is_empty() || !decides && name != "run")
            }
            _ => self.sets(s),
        }
    }

    /// Whether a statement only gives a value to a name, or to `self.x`, or gives
    /// it back; or is the set-up of the class above.
    fn sets(&mut self, s: Node<'_>) -> bool {
        let source = self.source;
        let Some(e) = s.named_child(0) else {
            return s.kind() == "pass_statement";
        };
        // Not `assertEqual`, `test_total`, `pytestmark`.
        let own = |name: &str| {
            !["assert", "test", "pytest", "__"]
                .iter()
                .any(|w| name.starts_with(w))
        };
        let named = |l: Node<'_>| match l.kind() {
            "identifier" => own(text(l, source)),
            "attribute" => (text(l, source).strip_prefix("self."))
                .or_else(|| text(l, source).strip_prefix("cls."))
                .is_some_and(|m| own(m) && !m.contains('.')),
            _ => false,
        };
        match (s.kind(), e.kind()) {
            ("return_statement", _) | ("expression_statement", "yield") => self.makes(e),
            ("expression_statement", "string" | "ellipsis") => true,
            ("expression_statement", "call") => text(e, source).starts_with("super()."),
            ("expression_statement", "assignment") => {
                e.child_by_field_name("left").is_some_and(named)
                    && e.child_by_field_name("right").is_none_or(|r| self.makes(r))
            }
            _ => false,
        }
    }

    /// Whether an expression calls nothing but classes that are known:
    /// `Order(3)`.
    fn makes(&mut self, e: Node<'_>) -> bool {
        let mut only = true;
        preorder(e, |n, _| {
            if n.kind() == "call" {
                let (f, root) = callee(n, self.source);
                let last = f.rsplit('.').next().unwrap_or(f);
                let plain = among(PLAIN, last);
                only &= self.from.contains(root) && (plain || last.starts_with(char::is_uppercase));
                self.made.extend((!plain).then(|| last.to_string()));
            }
            only &= !matches!(n.kind(), "named_expression" | "await");
            if only { Visit::Descend } else { Visit::Skip }
        });
        only
    }
}

/// What the test of a file may call.
#[derive(Default)]
pub(super) struct Imports<'s> {
    /// Not those of what runs tests, which may end one.
    any: BTreeSet<&'s str>,
    /// Those that are not Python's own.
    code: BTreeSet<&'s str>,
}

impl<'s> Imports<'s> {
    /// `foreign` are the names that come with Python.
    pub(super) fn new(root: Node<'_>, source: &'s str, foreign: &BTreeSet<String>) -> Self {
        let (mut any, mut own) = (BTreeSet::new(), BTreeSet::new());
        for s in children(root) {
            // `price = lambda n: 4` below the import.
            let set = s.named_child(0).and_then(|e| e.child_by_field_name("left"));
            let named = s
                .child_by_field_name("name")
                .filter(|_| s.kind().ends_with("definition"));
            own.extend(named.or(set).map(|n| text(n, source)));
            if !matches!(s.kind(), "import_statement" | "import_from_statement")
                || ["pytest", "unittest", "mock"]
                    .iter()
                    .any(|w| text(s, source).contains(w))
            {
                continue;
            }
            let mut w = s.walk();
            for n in s.children_by_field_name("name", &mut w) {
                let local = text(n.child_by_field_name("alias").unwrap_or(n), source);
                any.insert(local.split('.').next().unwrap_or(local));
            }
        }
        let code = any
            .iter()
            .filter(|n| !foreign.contains(**n) && !own.contains(**n));
        Self {
            code: code.copied().collect(),
            any,
        }
    }
}

/// The names of a test: each is one of these at most.
struct Names<'i, 's> {
    imports: &'i Imports<'s>,
    /// They hold what comes from the code, or are parameters.
    given: BTreeSet<&'s str>,
    /// The other parameters.
    unknown: BTreeSet<&'s str>,
    /// What the test wrote itself.
    own: BTreeSet<&'s str>,
}

/// The parameters of a test that an override may count on, in a class that is
/// [`Module::steady`]: see the rule above. After a `*`, where the test checks
/// something only if those are objects of the code.
pub(super) fn dependable(
    test: Node<'_>,
    fam: &Links<'_>,
    source: &str,
    imports: &Imports<'_>,
    module: &Module<'_>,
) -> Option<String> {
    let taken = parameters(test, fam, source)?;
    let class = super::helpers::python_enclosing_class(test, fam, source).unwrap_or_default();
    let sure = |by: bool| checks(test, source, imports, &taken, by) == Some(true);
    if sure(false) {
        return Some(taken);
    }
    // One of this class comes before those that the override can see.
    let own = |p: &str| module.fixtures.contains_key(&format!("{class}.{p}"));
    (!taken.split(',').any(own) && sure(true)).then(|| format!("*{taken}"))
}

/// Whether a test checks something of the code: a parameter is of it if
/// `given`. `None` where something may end the test before that.
fn checks(
    test: Node<'_>,
    source: &str,
    imports: &Imports<'_>,
    taken: &str,
    given: bool,
) -> Option<bool> {
    let body = test.child_by_field_name("body")?;
    let lower = node_text(test, source).to_ascii_lowercase();
    if ["mock", "patch", "yield"].iter().any(|w| lower.contains(w)) {
        return None;
    }
    let taken = || taken.split(',').filter(|n| !n.is_empty());
    let mut names = Names {
        imports,
        given: taken().filter(|_| given).collect(),
        unknown: taken().filter(|_| !given).collect(),
        own: BTreeSet::new(),
    };
    let mut checked = false;
    for s in children(body) {
        let e = s.named_child(0)?;
        if s.kind() != "with_statement" && !names.knows_calls(s, source) {
            return None;
        }
        checked = match (s.kind(), e.kind()) {
            ("assert_statement", _) => names.given(e, source),
            ("expression_statement", "string") => false,
            ("expression_statement", "assignment") => {
                let (l, r) = (
                    e.child_by_field_name("left")?,
                    e.child_by_field_name("right")?,
                );
                if l.kind() == "identifier" {
                    let name = l.utf8_text(source.as_bytes()).ok()?;
                    let given = names.given(r, source);
                    names.given.remove(name);
                    names.own.remove(name);
                    names.unknown.remove(name);
                    let to = if given {
                        &mut names.given
                    } else {
                        &mut names.own
                    };
                    to.insert(name);
                }
                false
            }
            ("expression_statement", "call") => names.checks(e, source),
            ("with_statement", _) => {
                let inside = children(s.child_by_field_name("body")?);
                // `with self.assertRaises(ValueError):`, and one statement.
                let head = text(e, source);
                let raises = ["self.assertRaises(", "pytest.raises("]
                    .iter()
                    .any(|w| head.starts_with(w));
                if !raises || e.named_child_count() != 1 || inside.len() != 1 {
                    return None;
                }
                inside[0].kind() == "expression_statement" && names.given(inside[0], source)
            }
            _ => return None,
        };
        if checked {
            break;
        }
    }
    Some(checked)
}

/// What a call calls, and the first name in it: `cart.add`, `cart`.
fn callee<'s>(call: Node<'_>, source: &'s str) -> (&'s str, &'s str) {
    let f = call.child_by_field_name("function");
    let f = f.map_or("", |f| text(f, source));
    (f, f.split(['.', '(', '[']).next().unwrap_or(f))
}

impl Names<'_, '_> {
    /// `self.assertEqual(price(2), 4)`, `tm.assert_equal(total, 4)`,
    /// `super().test_total()`
    fn checks(&self, call: Node<'_>, source: &str) -> bool {
        let (f, root) = callee(call, source);
        let Some(args) = call.child_by_field_name("arguments") else {
            return false;
        };
        if f.starts_with("super().test") {
            return args.named_child_count() == 0;
        }
        let last = f.rsplit('.').next().unwrap_or(f);
        if !last.starts_with("assert") || root != "self" && !self.imports.any.contains(root) {
            return false;
        }
        // `self.assertRaises(ValueError, price, -1)`
        let named = args.named_child(1).filter(|_| last == "assertRaises");
        let code = named.is_some_and(|w| self.imports.code.contains(text(w, source)));
        code || self.given(args, source)
    }

    /// Whether something of `n` comes from the code or a parameter.
    fn given(&self, n: Node<'_>, source: &str) -> bool {
        let mut found = false;
        preorder(n, |c, _| {
            found |= match c.kind() {
                // Not run there, or not for sure.
                "lambda" | "list_comprehension" | "generator_expression" | "keyword_argument" => {
                    return Visit::Skip;
                }
                "identifier" => self.given.contains(node_text(c, source)),
                "call" => {
                    let (_, root) = callee(c, source);
                    self.imports.code.contains(root)
                        && !self.own.contains(root)
                        && !self.unknown.contains(root)
                }
                _ => false,
            };
            if found { Visit::Skip } else { Visit::Descend }
        });
        found
    }

    /// Whether all that `n` calls is known not to end the test.
    fn knows_calls(&self, n: Node<'_>, source: &str) -> bool {
        let mut known = true;
        preorder(n, |c, _| {
            if c.kind() == "call" {
                let (f, root) = callee(c, source);
                known &= self.imports.any.contains(root) && !self.unknown.contains(root)
                    || self.given.contains(root)
                    || self.own.contains(root)
                    || among(BUILTINS, f)
                    || f.starts_with("self.assert")
                    || f.starts_with("super().test")
                    || root == "self" && f.matches('.').count() > 1;
            }
            Visit::Descend
        });
        known
    }
}
