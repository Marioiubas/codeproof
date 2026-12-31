//! What the names of a Python file stand for: `raises` is `pytest.raises`
//! after `from pytest import raises`, and `nt.assert_equal` is
//! `numpy.testing.assert_equal` after `import numpy.testing as nt`. The
//! assertions of a library are then known by one name, however a file
//! imports them, and a name imported from elsewhere (`from contextlib import
//! suppress as raises`) is not taken for one.

use super::node_text;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Local names, and what they stand for.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Names {
    stands_for: BTreeMap<String, String>,
    /// Where a name is another's: in a function that has it as a parameter
    /// or assigns it, or in the whole file.
    hidden: BTreeMap<String, Vec<(usize, usize)>>,
}

impl Names {
    pub const fn new() -> Self {
        Self {
            stands_for: BTreeMap::new(),
            hidden: BTreeMap::new(),
        }
    }
}

/// The packages whose names matter. A project's own module, even one called
/// `testing`, is judged by what it does.
const LIBRARIES: [&str; 16] = [
    "assertpy",
    "chex",
    "geopandas",
    "hamcrest",
    "hypothesis",
    "nose",
    "numpy",
    "pandas",
    "playwright",
    "polars",
    "pyspark",
    "pytest",
    "testfixtures",
    "torch",
    "xarray",
    "jax",
];

/// The module that a call loads by a name that is written there:
/// `importlib.import_module("shop")`.
pub(crate) fn module_of<'s>(call: Node<'_>, source: &'s str) -> Option<&'s str> {
    let text = |n: Node<'_>| source.get(n.start_byte()..n.end_byte()).unwrap_or("");
    let f = call.child_by_field_name("function")?;
    let loads = matches!(
        text(f),
        "importlib.import_module" | "import_module" | "__import__"
    );
    let args = call.child_by_field_name("arguments").filter(|_| loads)?;
    let of = args
        .named_child(0)
        .filter(|_| args.named_child_count() == 1)?;
    let name = text(of).trim_matches(['"', '\'']);
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    // `__import__("a.b")` is `a`.
    let whole = text(f) != "__import__" || !name.contains('.');
    let named = of.kind() == "string" && !name.is_empty() && !name.starts_with('.');
    (named && whole && name.chars().all(plain)).then_some(name)
}

/// The name that an assignment gives to such a module, and the module.
pub(crate) fn of_module<'s>(assignment: Node<'_>, source: &'s str) -> Option<(&'s str, &'s str)> {
    let left = assignment.child_by_field_name("left")?;
    let name = (left.kind() == "identifier").then(|| node_text(left, source).trim())?;
    let right = assignment.child_by_field_name("right")?;
    Some((name, module_of(right, source)?))
}

/// The block of an `if TYPE_CHECKING:`, or the `else` of its opposite, which
/// holds in no run: it tells the type checker of what is written elsewhere.
pub(crate) fn only_for_types<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    if n.kind() != "if_statement" {
        return None;
    }
    let mut c = n.child_by_field_name("condition")?;
    let mut never = "consequence";
    if c.kind() == "not_operator" {
        (c, never) = (c.child_by_field_name("argument")?, "alternative");
    }
    // `t.TYPE_CHECKING`, of `import typing as t`.
    let of_module = c.child_by_field_name("object").map(|o| o.kind()) == Some("identifier");
    let text = node_text(c, source).trim();
    let is = text == "TYPE_CHECKING" || of_module && text.ends_with(".TYPE_CHECKING");
    n.child_by_field_name(never).filter(|_| is)
}

/// The names a file imports from the libraries, wherever it does so.
pub fn imported(root: Node<'_>, source: &str) -> Names {
    let mut out = BTreeMap::new();
    let known = |module: &str| {
        let top = module.split('.').next().unwrap_or(module);
        LIBRARIES.contains(&top)
    };
    // A name bound to two things is left as it is written.
    let mut twice = BTreeSet::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let module = match n.kind() {
            "import_statement" => None,
            "import_from_statement" => match n.child_by_field_name("module_name") {
                Some(m) => Some(node_text(m, source).trim()),
                None => continue,
            },
            _ => {
                let mut w = n.walk();
                stack.extend(n.named_children(&mut w));
                continue;
            }
        };
        let mut w = n.walk();
        for name in n.children_by_field_name("name", &mut w) {
            let (what, local) = match (
                name.child_by_field_name("name"),
                name.child_by_field_name("alias"),
            ) {
                (Some(what), Some(alias)) => (
                    node_text(what, source).trim(),
                    node_text(alias, source).trim(),
                ),
                _ => {
                    let what = node_text(name, source).trim();
                    // `import numpy.testing` binds `numpy`.
                    let local = match module {
                        None => what.split('.').next().unwrap_or(what),
                        Some(_) => what,
                    };
                    (what, local)
                }
            };
            let full = match module {
                Some(m) => format!("{m}.{what}"),
                None if local == what.split('.').next().unwrap_or(what) => local.to_string(),
                None => what.to_string(),
            };
            match out.get(local) {
                Some(before) if *before != full => {
                    twice.insert(local.to_string());
                }
                _ => {
                    out.insert(local.to_string(), full);
                }
            }
        }
    }
    out.retain(|local, full| known(full) && !twice.contains(local));
    let mut names = Names {
        stands_for: out,
        hidden: BTreeMap::new(),
    };
    names.hidden = hidden(root, source, &names);
    names
}

/// Where the imported names stand for something else: `raises = suppress`,
/// `def test_pay(raises):`.
fn hidden(root: Node<'_>, source: &str, names: &Names) -> BTreeMap<String, Vec<(usize, usize)>> {
    let mut out: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    if names.stands_for.is_empty() {
        return out;
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    let whole = (root.start_byte(), root.end_byte());
    // With the function (or comprehension) a name of which hides the file's.
    crate::walk::preorder_with(root, whole, |n, scope| {
        let mut scope = *scope;
        // What is bound, to what, and where.
        let mut bound: Vec<Node<'_>> = Vec::new();
        let mut value = None;
        match n.kind() {
            "function_definition" | "lambda" => {
                if let Some(name) = n.child_by_field_name("name") {
                    bound.push(name);
                }
                hide(&mut out, names, &bound, None, scope, source);
                bound.clear();
                scope = (n.start_byte(), n.end_byte());
                let mut w = n.walk();
                let given = n.child_by_field_name("parameters");
                for p in given
                    .into_iter()
                    .flat_map(|g| g.named_children(&mut w).collect::<Vec<_>>())
                {
                    let name = p.child_by_field_name("name").or_else(|| {
                        if p.kind() == "identifier" {
                            Some(p)
                        } else {
                            p.named_child(0)
                        }
                    });
                    let default = p.child_by_field_name("value");
                    hide(&mut out, names, name.as_slice(), default, scope, source);
                }
            }
            "class_definition" => bound.extend(n.child_by_field_name("name")),
            "assignment" | "for_statement" => {
                bound.extend(n.child_by_field_name("left"));
                value = n.child_by_field_name("right");
                // `raises: Any` binds nothing.
                if value.is_none() {
                    bound.clear();
                }
            }
            "for_in_clause" => {
                // Its own scope, the comprehension around it.
                bound.extend(n.child_by_field_name("left"));
            }
            "named_expression" => {
                bound.extend(n.child_by_field_name("name"));
                value = n.child_by_field_name("value");
            }
            "as_pattern" => {
                bound.extend(n.child_by_field_name("alias"));
                value = n.named_child(0);
            }
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => scope = (n.start_byte(), n.end_byte()),
            "global_statement" if text(n).starts_with("global") => {}
            _ => {}
        }
        hide(&mut out, names, &bound, value, scope, source);
        Some(scope)
    });
    for spans in out.values_mut() {
        spans.sort_unstable();
        spans.dedup();
    }
    out
}

/// Notes that `bound` is given `value` in `scope`, unless that is what the
/// name stands for already: `raises = pytest.raises`, `expect =
/// partial(expect, …)`, or `None` where the import failed.
fn hide(
    out: &mut BTreeMap<String, Vec<(usize, usize)>>,
    names: &Names,
    bound: &[Node<'_>],
    value: Option<Node<'_>>,
    scope: (usize, usize),
    source: &str,
) {
    for b in bound {
        // `a, raises = …`, `(raises)`.
        for name in crate::walk::descendants(*b) {
            let local = node_text(name, source).trim();
            if name.kind() != "identifier" || !names.stands_for.contains_key(local) {
                continue;
            }
            let same = value.is_some_and(|v| {
                let t = node_text(v, source).trim();
                matches!(t, "None" | "False")
                    || t == names.stands_for[local]
                    || t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .any(|w| w == local)
            });
            if !same {
                out.entry(local.to_string()).or_default().push(scope);
            }
        }
    }
}

/// A callee at `at` by its library's name. One whose name is hidden there is
/// no library's.
pub fn canonical<'a>(names: &Names, callee: &'a str, at: usize) -> Cow<'a, str> {
    let callee = callee.trim();
    let end = callee
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(callee.len());
    let name = &callee[..end];
    let hidden = names
        .hidden
        .get(name)
        .is_some_and(|spans| spans.iter().any(|(from, to)| (*from..*to).contains(&at)));
    if hidden {
        return Cow::Owned(format!("<local>.{callee}"));
    }
    match names.stands_for.get(name) {
        Some(full) if *full != callee[..end] => Cow::Owned(format!("{full}{}", &callee[end..])),
        _ => Cow::Borrowed(callee),
    }
}

/// Whether a call is an assertion of a library: by the start of its callee,
/// up to a `(`, and by the method it calls, if any.
pub fn is_assertion(callee: &str, called: &str, call_text: &str) -> bool {
    // pytest's own fixture for testing plugins.
    if matches!(
        called,
        "assert_outcomes"
            | "fnmatch_lines"
            | "fnmatch_lines_random"
            | "re_match_lines"
            | "re_match_lines_random"
            | "no_fnmatch_line"
            | "no_re_match_line"
    ) {
        return true;
    }
    let method = callee.rsplit('.').next().unwrap_or(callee);
    let receiver = callee.strip_suffix(method).unwrap_or("");
    let by_name = match method {
        "raises" | "warns" | "deprecated_call" | "fail" | "RaisesGroup" => receiver == "pytest.",
        // `assert_that(x, equal_to(1))`; AssertPy's checks nothing alone.
        "assert_that" if receiver == "hamcrest." => true,
        "compare" | "ShouldRaise" | "ShouldWarn" => receiver == "testfixtures.",
        "ok_" | "eq_" => receiver == "nose.tools.",
        // pytest-django's.
        "django_assert_num_queries" | "django_assert_max_num_queries" => receiver.is_empty(),
        // pytest-regressions': `data_regression.check(d)`.
        "check" => receiver.ends_with("_regression."),
        _ if method.starts_with("assert") => {
            receiver.ends_with(".testing.")
                || receiver.ends_with("._testing.")
                || matches!(receiver, "nose.tools." | "chex.")
        }
        // `assert_that(x).is_equal_to(1)`: the callee ends at the first `(`.
        _ => false,
    };
    by_name || (callee == "assertpy.assert_that" && chained(call_text))
}

/// Whether something is called on what the call's first `(…)` gives:
/// `expect(page).to_have_title("x")`.
pub fn chained(call_text: &str) -> bool {
    then(call_text).starts_with('.')
}

/// What follows the first `(…)` of a call.
pub fn then(call_text: &str) -> &str {
    let Some(open) = call_text.find('(') else {
        return "";
    };
    let rest = &call_text[open + 1..];
    let (mut depth, mut quote, mut escaped) = (1, None, false);
    for (i, c) in rest.char_indices() {
        if let Some(q) = quote {
            if !escaped && c == q {
                quote = None;
            }
            escaped = c == '\\' && !escaped;
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return rest[i + 1..].trim_start();
        }
    }
    ""
}

/// What the names of `a = b = Mock()` are given, each asked for in the order of
/// the source: read once for all of them, however many there are.
#[derive(Debug, Default)]
pub(super) struct Given<'t>(std::cell::Cell<Option<Node<'t>>>);

impl<'t> Given<'t> {
    pub(super) fn by(&self, assignment: Node<'t>) -> Option<Node<'t>> {
        let mut value = assignment.child_by_field_name("right")?;
        if value.kind() != "assignment" {
            return Some(value);
        }
        // The value of a chain ends where each of its assignments does.
        let known = self
            .0
            .get()
            .filter(|k| k.end_byte() == value.end_byte() && k.start_byte() > value.start_byte());
        if known.is_some() {
            return known;
        }
        while value.kind() == "assignment" {
            value = value.child_by_field_name("right")?;
        }
        self.0.set(Some(value));
        Some(value)
    }
}

/// The names of a Python file that hold a mock of `unittest.mock` or
/// pytest-mock, as they are written (`repo`, `self.repo`, `svc.send`): every
/// attribute of one is a mock, and true.
pub fn mocks(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut held: BTreeSet<String> = BTreeSet::new();
    if !["Mock", "patch", "create_autospec", "mocker"]
        .iter()
        .any(|w| source.contains(w))
    {
        return held;
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    // Names that hold something else as well.
    let mut other: BTreeSet<String> = BTreeSet::new();
    let mut own: BTreeSet<&str> = BTreeSet::new();
    let given = Given::default();
    crate::walk::preorder(root, |n, _| {
        let mut give = |target: Node<'_>, value: Node<'_>| {
            if !matches!(target.kind(), "identifier" | "attribute") {
                return;
            }
            let target = text(target).to_string();
            if makes_mock(value, source, &own) || holds(&held, text(value)) {
                held.insert(target);
            } else if value.kind() != "none" {
                other.insert(target);
            }
        };
        match n.kind() {
            // The project's own `class Mock`.
            "class_definition" => own.extend(n.child_by_field_name("name").map(text)),
            "assignment" => {
                if let (Some(l), Some(v)) = (n.child_by_field_name("left"), given.by(n)) {
                    give(l, v);
                }
            }
            "named_expression" => {
                if let (Some(l), Some(v)) = (
                    n.child_by_field_name("name"),
                    n.child_by_field_name("value"),
                ) {
                    give(l, v);
                }
            }
            // `with patch("shop.send") as send:`
            "as_pattern" => {
                let alias = n.child_by_field_name("alias").and_then(|a| {
                    if a.kind() == "as_pattern_target" {
                        a.named_child(0)
                    } else {
                        Some(a)
                    }
                });
                if let (Some(l), Some(v)) = (alias, n.named_child(0)) {
                    give(l, v);
                }
            }
            "decorated_definition" => {
                let Some(def) = n.child_by_field_name("definition") else {
                    return crate::walk::Visit::Descend;
                };
                let mut w = n.walk();
                let decorators: Vec<&str> = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "decorator")
                    .map(|d| super::helpers::python_decorator(d, source))
                    .collect();
                // Each `@patch("shop.send")` gives the test one more.
                let patched = decorators
                    .iter()
                    .filter(|d| {
                        let callee = d.split('(').next().unwrap_or("");
                        (callee.ends_with("patch") || callee.ends_with("patch.object"))
                            && !d.contains("new=")
                    })
                    .count();
                let mut w = def.walk();
                let given = def.child_by_field_name("parameters");
                held.extend(
                    given
                        .into_iter()
                        .flat_map(|g| g.named_children(&mut w).collect::<Vec<_>>())
                        .filter(|p| p.kind() == "identifier")
                        .map(text)
                        .filter(|p| !matches!(*p, "self" | "cls"))
                        .take(patched)
                        .map(str::to_string),
                );
                // A fixture that gives one.
                if decorators.iter().any(|d| super::helpers::makes_fixture(d))
                    && let Some(name) = def.child_by_field_name("name")
                    && let Some(body) = def.child_by_field_name("body")
                    && crate::walk::descendants(body).into_iter().any(|r| {
                        matches!(r.kind(), "return_statement" | "yield")
                            && r.named_child(0).is_some_and(|v| {
                                makes_mock(v, source, &own)
                                    || (v.kind() == "identifier"
                                        && binds_mock(body, text(v), source, &own))
                            })
                    })
                {
                    held.insert(text(name).to_string());
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    &held - &other
}

/// Whether `body` gives the variable `name` a mock.
fn binds_mock(body: Node<'_>, name: &str, source: &str, own: &BTreeSet<&str>) -> bool {
    crate::walk::descendants(body).into_iter().any(|n| {
        n.kind() == "assignment"
            && n.child_by_field_name("left")
                .is_some_and(|l| node_text(l, source).trim() == name)
            && n.child_by_field_name("right")
                .is_some_and(|v| makes_mock(v, source, own))
    })
}

/// `MagicMock()`, `mock.create_autospec(Repo)`, `patch("shop.send")`,
/// `mocker.spy(shop, "send")`.
fn makes_mock(value: Node<'_>, source: &str, own: &BTreeSet<&str>) -> bool {
    let Some(f) = value
        .child_by_field_name("function")
        .filter(|_| value.kind() == "call")
    else {
        return false;
    };
    let f = node_text(f, source).trim();
    // `patch("shop.send").start()`
    let f = f
        .strip_suffix(".start")
        .and_then(|p| p.split('(').next())
        .unwrap_or(f);
    let (receiver, last) = f.rsplit_once('.').unwrap_or(("", f));
    match last {
        "Mock"
        | "MagicMock"
        | "AsyncMock"
        | "NonCallableMock"
        | "NonCallableMagicMock"
        | "PropertyMock"
        | "create_autospec" => !own.contains(last),
        "patch" => true,
        "object" => receiver.ends_with("patch"),
        "spy" | "stub" | "async_stub" => receiver.ends_with("mocker"),
        _ => false,
    }
}

/// Whether `written` is one of the names, or an attribute, item or call of
/// one: `repo.save` of `repo`.
pub fn holds(names: &BTreeSet<String>, written: &str) -> bool {
    names.contains(written)
        || written
            .match_indices(['.', '(', '['])
            .take(32)
            .any(|(i, _)| names.contains(&written[..i]))
}

/// Whether a `with` statement checks what its body does: that it raises,
/// warns or makes so many queries.
pub fn checks_body(with: Node<'_>, source: &str, names: &Names) -> bool {
    let mut stack: Vec<Node<'_>> = Vec::new();
    let mut w = with.walk();
    stack.extend(
        with.named_children(&mut w)
            .filter(|c| c.kind() == "with_clause"),
    );
    while let Some(n) = stack.pop() {
        if n.kind() == "call"
            && let Some(f) = n.child_by_field_name("function")
        {
            let f = canonical(names, node_text(f, source), f.start_byte());
            return matches!(
                &*f,
                "pytest.raises"
                    | "pytest.warns"
                    | "pytest.deprecated_call"
                    | "pytest.RaisesGroup"
                    | "django_assert_num_queries"
                    | "django_assert_max_num_queries"
            );
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    false
}
