//! Same-file test helpers.
//!
//! Real test suites assert through helpers defined next to the tests
//! (`expectSuccess(out, err, t)` in Go, `assert_paths(...)` or a local
//! `eqnice!` macro in Rust) and call setup helpers that return nothing
//! (`wfile(...)`, `mkdirp(...)`). A call to an asserting helper is an
//! assertion whose subject is unknown; a call to a helper with no return
//! value cannot discard a return value.

use super::*;

#[derive(Debug, Clone, Default)]
pub struct FileHelpers {
    /// Non-test functions whose body asserts or fails the test.
    pub asserting: BTreeSet<String>,
    /// Functions declared with no return value.
    pub no_return: BTreeSet<String>,
    /// `macro_rules!` macros whose body asserts or panics (Rust).
    pub asserting_macros: BTreeSet<String>,
}

impl FileHelpers {
    pub fn is_asserting_call(&self, callee: &str) -> bool {
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee);
        self.asserting.contains(base)
    }
    pub fn returns_nothing(&self, callee: &str) -> bool {
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee);
        self.no_return.contains(base) && !self.asserting.contains(base)
    }
}

fn go_text_asserts(text: &str) -> bool {
    [
        ".Error(",
        ".Errorf(",
        ".Fatal(",
        ".Fatalf(",
        ".Fail(",
        ".FailNow(",
        "assert.",
        "require.",
        "panic(",
    ]
    .iter()
    .any(|m| text.contains(m))
}

/// Collects Go helpers from a parsed `_test.go` file.
pub fn go_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if matches!(n.kind(), "function_declaration" | "method_declaration")
            && let Some(name) = n.child_by_field_name("name")
        {
            let name = node_text(name, source).trim().to_string();
            if !name.starts_with("Test") {
                if n.child_by_field_name("result").is_none() {
                    h.no_return.insert(name.clone());
                }
                if let Some(body) = n.child_by_field_name("body")
                    && go_text_asserts(node_text(body, source))
                {
                    h.asserting.insert(name);
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    h
}

fn rust_text_asserts(text: &str) -> bool {
    text.contains("assert") || text.contains("panic!") || text.contains("unreachable!")
}

/// Collects Rust helpers (functions and `macro_rules!`) from a parsed file.
pub fn rust_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "function_item" => {
                if let Some(name) = n.child_by_field_name("name") {
                    let name = node_text(name, source).trim().to_string();
                    let attrs = rust_preceding_attrs(n, source);
                    let is_test = attrs.iter().any(|a| a.contains("test"));
                    if !is_test {
                        if n.child_by_field_name("return_type").is_none() {
                            h.no_return.insert(name.clone());
                        }
                        if let Some(body) = n.child_by_field_name("body")
                            && rust_text_asserts(node_text(body, source))
                        {
                            h.asserting.insert(name);
                        }
                    }
                }
            }
            "macro_definition" => {
                if let Some(name) = n.child_by_field_name("name")
                    && rust_text_asserts(node_text(n, source))
                {
                    h.asserting_macros
                        .insert(node_text(name, source).trim().to_string());
                }
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    h
}
