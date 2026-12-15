//! Test declarations, shared by the analyzers and the data-flow pass.
//!
//! One place decides what declares a test, so a test the analyzer counts is
//! the same test the data-flow pass reads, and a new syntax is learnt once.
//! Each language maps its own spelling onto [`TestKind`]: plain, over a table
//! of cases, focused (its siblings stop running), skipped, or a placeholder.

use super::node_text;
use crate::model::TestKind;
use tree_sitter::Node;

/// What a JS/TS call such as `test.only.each(table)("name", fn)` declares.
#[derive(Debug, Clone)]
pub struct JsDeclaration<'a> {
    /// The call, as written, with whitespace removed (`test.only.each`).
    pub callee: String,
    /// A `describe` block rather than a single test.
    pub suite: bool,
    pub kind: TestKind,
    /// Declared over a table (`.each`): the body's parameters are row
    /// values, never a completion callback.
    pub table: bool,
    /// The display name: the first argument, unquoted.
    pub name: String,
    /// The function that runs: the last function-typed argument, so a
    /// Vitest options object or a trailing Jest timeout is never taken for
    /// the body. `None` for `test.todo("…")`.
    pub body: Option<Node<'a>>,
}

impl JsDeclaration<'_> {
    /// Runs when the suite runs (not skipped, not a placeholder).
    pub fn active(&self) -> bool {
        !matches!(self.kind, TestKind::Skipped | TestKind::Todo)
    }
}

/// The dotted parts of `a.b.c`, or `None` for anything but identifiers and
/// plain property accesses.
fn member_parts(node: Node<'_>, source: &str) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" => Some(vec![node_text(node, source).trim().to_string()]),
        "member_expression" => {
            let obj = node.child_by_field_name("object")?;
            let prop = node.child_by_field_name("property")?;
            let mut parts = member_parts(obj, source)?;
            parts.push(node_text(prop, source).trim().to_string());
            Some(parts)
        }
        _ => None,
    }
}

/// Classifies a call expression as a JS/TS test or suite declaration.
///
/// `shadowed` holds root names the file declares itself (`function test()`),
/// whose calls are ordinary calls.
pub fn js_declaration<'a>(
    call: Node<'a>,
    source: &str,
    shadowed: &dyn Fn(&str) -> bool,
) -> Option<JsDeclaration<'a>> {
    if call.kind() != "call_expression" {
        return None;
    }
    let callee = call.child_by_field_name("function")?;
    // `test.each(table)(name, fn)` and `test.each`table`(name, fn)`: the
    // callee is itself a call whose callee ends in `.each`.
    let (parts, each) = if callee.kind() == "call_expression" {
        let inner = callee.child_by_field_name("function")?;
        let mut parts = member_parts(inner, source)?;
        if parts.last().map(String::as_str) != Some("each") || parts.len() < 2 {
            return None;
        }
        parts.pop();
        (parts, true)
    } else {
        (member_parts(callee, source)?, false)
    };
    let (root, modifiers) = parts.split_first()?;
    if shadowed(root) {
        return None;
    }
    let (suite, mut skip, mut focus) = match root.as_str() {
        "test" | "it" => (false, false, false),
        "xit" | "xtest" => (false, true, false),
        "fit" => (false, false, true),
        "describe" => (true, false, false),
        "xdescribe" => (true, true, false),
        "fdescribe" => (true, false, true),
        _ => return None,
    };
    let mut todo = false;
    for m in modifiers {
        match m.as_str() {
            "only" => focus = true,
            "skip" => skip = true,
            "todo" => todo = true,
            "concurrent" | "failing" | "sequential" => {}
            // `test.each(table)` alone is the inner call of a table test,
            // and anything else (`it.foo(...)`) is not a declaration.
            _ => return None,
        }
    }
    let kind = if todo {
        TestKind::Todo
    } else if skip {
        TestKind::Skipped
    } else if focus {
        TestKind::Focused
    } else if each {
        TestKind::Parameterised
    } else {
        TestKind::Normal
    };

    let args = call.child_by_field_name("arguments")?;
    let mut w = args.walk();
    let named: Vec<Node<'a>> = args.named_children(&mut w).collect();
    let name = named
        .first()
        .map(|n| {
            node_text(*n, source)
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == '`')
                .to_string()
        })
        .unwrap_or_else(|| "<unnamed test>".to_string());
    let is_fn = |n: &Node<'_>| {
        matches!(
            n.kind(),
            "arrow_function" | "function_expression" | "function" | "generator_function"
        )
    };
    let body = named
        .iter()
        .skip(1)
        .rev()
        .find(|n| is_fn(n))
        .copied()
        .or_else(|| named.get(1).copied().filter(|n| n.kind() == "identifier"));
    let callee_text: String = node_text(callee, source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let callee_text = if each {
        // Drop the table from `test.each([...])` for messages.
        callee_text
            .split_once("each")
            .map(|(head, _)| format!("{head}each"))
            .unwrap_or(callee_text)
    } else {
        callee_text
    };
    Some(JsDeclaration {
        callee: callee_text,
        suite,
        kind,
        table: each,
        name,
        body,
    })
}

/// The kind of test a Rust attribute declares, if any.
///
/// `#[test]` and any `path::test` (`tokio::test`, `test_log::test`), with
/// or without arguments; `#[wasm_bindgen_test]`; and the table and property
/// runners `#[rstest]`, `#[test_case(...)]` and `#[quickcheck]`.
pub fn rust_test_attribute(attr: &str) -> Option<TestKind> {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    let inner = compact.strip_prefix("#[")?.strip_suffix(']')?;
    let path = inner.split(['(', '=']).next().unwrap_or(inner);
    match path.rsplit("::").next().unwrap_or(path) {
        "test" | "wasm_bindgen_test" => Some(TestKind::Normal),
        "rstest" | "test_case" | "quickcheck" => Some(TestKind::Parameterised),
        _ => None,
    }
}

/// True for `#[ignore]`, `#[ignore = "…"]` and `#[cfg_attr(cond, ignore)]`.
pub fn rust_ignore_attribute(attr: &str) -> bool {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == "#[ignore]" || compact.starts_with("#[ignore=") {
        return true;
    }
    let Some(args) = compact
        .strip_prefix("#[cfg_attr(")
        .and_then(|s| s.strip_suffix(")]"))
    else {
        return false;
    };
    // The attributes follow the predicate, separated at the top level.
    let mut depth = 0i32;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&args[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[start..]);
    parts
        .iter()
        .skip(1)
        .any(|p| *p == "ignore" || p.starts_with("ignore="))
}

/// The kind of test a Java annotation declares, if any, by its simple name
/// (`@org.junit.jupiter.api.Test` is `Test`). TestNG's
/// `@Test(enabled = false)` declares a skipped test.
pub fn java_test_annotation(annotation: &str) -> Option<TestKind> {
    let a = annotation.trim().trim_start_matches('@');
    let (path, args) = match a.split_once('(') {
        Some((p, rest)) => (p.trim(), rest),
        None => (a, ""),
    };
    match path.rsplit('.').next().unwrap_or(path) {
        "Test" => {
            let compact: String = args.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.contains("enabled=false") {
                Some(TestKind::Skipped)
            } else {
                Some(TestKind::Normal)
            }
        }
        "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate" | "Property" => {
            Some(TestKind::Parameterised)
        }
        _ => None,
    }
}

/// Names bound to `*testing.T` or `testing.TB` anywhere in a Go function,
/// its own parameter and those of subtest closures (`t.Run(..., func(st
/// *testing.T) {...})`).
pub fn go_testing_names(func: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![func];
    while let Some(n) = stack.pop() {
        if n.kind() == "parameter_declaration"
            && let Some(ty) = n.child_by_field_name("type")
        {
            let ty: String = node_text(ty, source)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if matches!(ty.as_str(), "*testing.T" | "testing.TB") {
                let mut w = n.walk();
                for name in n.children_by_field_name("name", &mut w) {
                    let name = node_text(name, source).trim().to_string();
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    out
}

/// A property test declared inside `proptest! { ... }` or
/// `quickcheck! { ... }`, whose items the parser leaves as raw tokens.
#[derive(Debug, Clone)]
pub struct RustMacroTest<'a> {
    pub name: String,
    /// The `fn` token, for the test's position.
    pub start: Node<'a>,
    /// The `{ ... }` token tree of the body.
    pub body: Node<'a>,
    /// Declares a return type (a `quickcheck` property returning `bool`).
    pub returns: bool,
}

/// The tests a `proptest!`/`quickcheck!` invocation declares. In
/// `proptest!` an item is a test only under a test attribute; in
/// `quickcheck!` every `fn` is a property.
pub fn rust_macro_tests<'a>(invocation: Node<'a>, source: &str) -> Vec<RustMacroTest<'a>> {
    let Some(mac) = invocation.child_by_field_name("macro") else {
        return Vec::new();
    };
    let mac = node_text(mac, source).trim();
    let needs_attr = match mac.rsplit("::").next().unwrap_or(mac) {
        "proptest" => true,
        "quickcheck" => false,
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut w = invocation.walk();
    for tt in invocation
        .children(&mut w)
        .filter(|c| c.kind() == "token_tree")
    {
        let mut w2 = tt.walk();
        let toks: Vec<Node<'a>> = tt.children(&mut w2).collect();
        let mut attr_test = false;
        let mut i = 0;
        while i < toks.len() {
            let t = toks[i];
            let text = node_text(t, source);
            if text == "#" && i + 1 < toks.len() && toks[i + 1].kind() == "token_tree" {
                let attr = format!("#{}", node_text(toks[i + 1], source));
                attr_test |= rust_test_attribute(&attr).is_some();
                i += 2;
                continue;
            }
            if text == "fn"
                && let Some(name) = toks.get(i + 1).filter(|n| n.kind() == "identifier")
            {
                let mut j = i + 2;
                let mut returns = false;
                let mut body = None;
                while j < toks.len() {
                    let tj = toks[j];
                    let tx = node_text(tj, source);
                    if tx == "->" {
                        returns = true;
                    }
                    if tj.kind() == "token_tree" && tx.starts_with('{') {
                        body = Some(tj);
                        break;
                    }
                    if tx == "fn" || tx == ";" {
                        break;
                    }
                    j += 1;
                }
                if let Some(body) = body
                    && (attr_test || !needs_attr)
                {
                    out.push(RustMacroTest {
                        name: node_text(*name, source).trim().to_string(),
                        start: t,
                        body,
                        returns,
                    });
                }
                attr_test = false;
                i = j + 1;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// Assertion macros called in a raw token body, `assert!(true)` aside.
pub fn rust_token_assertions(body: Node<'_>, source: &str) -> usize {
    let mut count = 0;
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        let mut w = n.walk();
        let kids: Vec<Node<'_>> = n.children(&mut w).collect();
        for (k, kid) in kids.iter().enumerate() {
            if kid.kind() == "identifier"
                && kids
                    .get(k + 1)
                    .is_some_and(|b| node_text(*b, source) == "!")
                && let Some(args) = kids.get(k + 2).filter(|a| a.kind() == "token_tree")
            {
                let name = node_text(*kid, source);
                let is_assert = name.starts_with("assert")
                    || name.starts_with("prop_assert")
                    || name.starts_with("debug_assert");
                let compact: String = node_text(*args, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if is_assert && compact != "(true)" {
                    count += 1;
                }
            }
            stack.push(*kid);
        }
    }
    count
}

/// The names a Go test asserts through: its `*testing.T` parameters and
/// the objects `assert.New(t)`/`require.New(t)` return.
#[derive(Debug, Clone, Default)]
pub struct GoTestNames {
    pub t: Vec<String>,
    pub asserters: Vec<String>,
}

const GO_FAILURES: &[&str] = &["Error", "Errorf", "Fatal", "Fatalf", "Fail", "FailNow"];

impl GoTestNames {
    /// Reads the names from a test function (its parameters and body).
    pub fn of(func: Node<'_>, source: &str) -> Self {
        let mut asserters = Vec::new();
        let mut stack = vec![func];
        while let Some(n) = stack.pop() {
            if matches!(
                n.kind(),
                "short_var_declaration" | "assignment_statement" | "var_spec"
            ) && let Some(left) = n
                .child_by_field_name("left")
                .or_else(|| n.child_by_field_name("name"))
                && let Some(right) = n
                    .child_by_field_name("right")
                    .or_else(|| n.child_by_field_name("value"))
            {
                let value: String = node_text(right, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if value.starts_with("assert.New(") || value.starts_with("require.New(") {
                    let name = node_text(left, source).trim().to_string();
                    if !name.contains(',') && !asserters.contains(&name) {
                        asserters.push(name);
                    }
                }
            }
            let mut w = n.walk();
            stack.extend(n.children(&mut w));
        }
        Self {
            t: go_testing_names(func, source),
            asserters,
        }
    }

    /// `t.Error(...)`, `t.Fatalf(...)` and the like, on a testing name.
    pub fn is_failure_call(&self, callee: &str) -> bool {
        callee.split_once('.').is_some_and(|(recv, method)| {
            self.t.iter().any(|t| t == recv) && GO_FAILURES.contains(&method)
        })
    }

    /// A testify assertion: `assert.Equal(t, …)`, or a method on an object
    /// from `assert.New(t)`. The constructors themselves assert nothing.
    pub fn is_assert_call(&self, callee: &str) -> bool {
        let Some((recv, method)) = callee.split_once('.') else {
            return false;
        };
        if method == "New" || method.contains('.') {
            return false;
        }
        matches!(recv, "assert" | "require") || self.asserters.iter().any(|a| a == recv)
    }

    /// True when `arg` is a testing name (the leading `t` of a testify call).
    pub fn is_t(&self, arg: &str) -> bool {
        self.t.iter().any(|t| t == arg)
    }

    /// The call in package form, `assert.Equal(_,a,b)`, with whitespace
    /// removed, so `a.Equal(x, y)` and `assert.Equal(t, x, y)` read alike.
    pub fn canonical_assert_text(&self, call_text: &str) -> String {
        let compact: String = call_text.chars().filter(|c| !c.is_whitespace()).collect();
        if let Some((recv, rest)) = compact.split_once('.')
            && self.asserters.iter().any(|a| a == recv)
            && let Some((method, args)) = rest.split_once('(')
        {
            return format!("assert.{method}(_,{args}");
        }
        compact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_attributes() {
        assert_eq!(rust_test_attribute("#[test]"), Some(TestKind::Normal));
        assert_eq!(
            rust_test_attribute("#[tokio::test(flavor = \"multi_thread\")]"),
            Some(TestKind::Normal)
        );
        assert_eq!(
            rust_test_attribute("#[rstest]"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(
            rust_test_attribute("#[test_case(1, 2 ; \"one\")]"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(rust_test_attribute("#[cfg(test)]"), None);
        assert_eq!(rust_test_attribute("#[tokio::main]"), None);
        assert!(rust_ignore_attribute("#[cfg_attr(miri, ignore)]"));
        assert!(rust_ignore_attribute(
            "#[cfg_attr(not(feature = \"x\"), ignore = \"slow\")]"
        ));
        assert!(!rust_ignore_attribute("#[cfg_attr(test, derive(Debug))]"));
        assert!(!rust_ignore_attribute(
            "#[cfg_attr(feature = \"ignore\", derive(X))]"
        ));
    }

    #[test]
    fn java_annotations() {
        assert_eq!(java_test_annotation("@Test"), Some(TestKind::Normal));
        assert_eq!(
            java_test_annotation("@org.junit.jupiter.api.Test"),
            Some(TestKind::Normal)
        );
        assert_eq!(
            java_test_annotation("@ParameterizedTest(name = \"{0}\")"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(
            java_test_annotation("@Test(enabled = false)"),
            Some(TestKind::Skipped)
        );
        assert_eq!(java_test_annotation("@TestInstance(PER_CLASS)"), None);
        assert_eq!(java_test_annotation("@Override"), None);
    }

    fn parse(src: &str) -> tree_sitter::Tree {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
        p.parse(src, None).unwrap()
    }

    #[test]
    fn proptest_and_quickcheck_blocks() {
        let src = "proptest! {\n    #![proptest_config(X)]\n    #[test]\n    fn adds(a in 0..10u32) {\n        prop_assert_eq!(a + 0, a);\n        assert!(true);\n    }\n    fn strategy() -> u8 { 1 }\n}\nquickcheck! {\n    fn rev(xs: Vec<u32>) -> bool { xs == xs }\n}\n";
        let t = parse(src);
        let mut w = t.root_node().walk();
        let calls: Vec<_> = t.root_node().children(&mut w).collect();
        let p = rust_macro_tests(calls[0], src);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].name, "adds");
        assert_eq!(rust_token_assertions(p[0].body, src), 1);
        let q = rust_macro_tests(calls[1], src);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].name, "rev");
        assert!(q[0].returns);
        assert_eq!(rust_token_assertions(q[0].body, src), 0);
    }
}
