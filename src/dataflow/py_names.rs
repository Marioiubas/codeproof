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
pub type Names = BTreeMap<String, String>;

/// The packages whose names matter. A project's own module, even one called
/// `testing`, is judged by what it does.
const LIBRARIES: [&str; 15] = [
    "assertpy",
    "chex",
    "geopandas",
    "hamcrest",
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

/// The names a file imports from the libraries, wherever it does so.
pub fn imported(root: Node<'_>, source: &str) -> Names {
    let mut out = Names::new();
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
    out
}

/// A callee by its library's name.
pub fn canonical<'a>(names: &Names, callee: &'a str) -> Cow<'a, str> {
    let callee = callee.trim();
    let end = callee
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(callee.len());
    match names.get(&callee[..end]) {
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
            let f = canonical(names, node_text(f, source));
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
