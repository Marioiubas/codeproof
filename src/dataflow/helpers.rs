//! Test helpers, from the same file and from the file's package.
//!
//! Real test suites assert through helpers defined next to the tests
//! (`expectSuccess(out, err, t)` in Go, `assert_paths(...)` or a local
//! `eqnice!` macro in Rust) and call setup helpers that return nothing
//! (`wfile(...)`, `mkdirp(...)`). A call to an asserting helper is an
//! assertion whose subject is unknown; a call to a helper with no return
//! value cannot discard a return value.
//!
//! Helpers often live in a sibling file: `assertNoErr` in `cobra_test.go`,
//! `tests/util.rs` in an integration-test tree, `testutil.rs` next to the
//! code it serves. [`package_scope`] says which files share helpers.
//! Within a scope, the helpers of every *peer* file are visible to every
//! member:
//!
//! - **Go**: the `_test.go` files of one directory (one package). Non-test
//!   files are not peers, so a production function that panics is never
//!   mistaken for an assertion helper.
//! - **Rust, under a `tests/` directory**: every `.rs` file of that tree,
//!   which is how integration tests share `tests/common` or `tests/util.rs`.
//! - **Rust, elsewhere**: the crate's `src` tree. Files whose name contains
//!   `test` (`testutil.rs`, `test_helpers.rs`) share every helper; other
//!   files share only their `macro_rules!` macros, which Rust makes visible
//!   crate-wide, so a production function that panics is never taken for
//!   an assertion helper.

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
    /// Adds `other`'s helpers to these.
    pub fn extend(&mut self, other: &FileHelpers) {
        self.asserting.extend(other.asserting.iter().cloned());
        self.no_return.extend(other.no_return.iter().cloned());
        self.asserting_macros
            .extend(other.asserting_macros.iter().cloned());
    }

    /// These helpers plus the package's, if any.
    pub fn with_package(mut self, package: Option<&FileHelpers>) -> FileHelpers {
        if let Some(p) = package {
            self.extend(p);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.asserting.is_empty() && self.no_return.is_empty() && self.asserting_macros.is_empty()
    }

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

/// What a file contributes to its package's helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    /// Nothing: the file only sees the package's helpers.
    Nothing,
    /// Only its `macro_rules!` macros (Rust source files: macros are
    /// visible crate-wide, functions are not test helpers).
    Macros,
    /// Every helper.
    All,
}

/// The helper scope of a file and what it shares there; `None` for
/// languages without package helpers.
pub fn package_scope(
    language: crate::language::Language,
    rel_path: &str,
) -> Option<(String, Share)> {
    use crate::language::Language;
    let (dir, name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    match language {
        Language::Go => rel_path
            .ends_with("_test.go")
            .then(|| (format!("go:{dir}"), Share::All)),
        Language::Rust => {
            let parts: Vec<&str> = rel_path.split('/').collect();
            let dirs = &parts[..parts.len() - 1];
            if let Some(i) = dirs.iter().position(|p| *p == "tests") {
                Some((format!("rust-tests:{}", parts[..=i].join("/")), Share::All))
            } else {
                // The crate's source tree: up to the last `src` directory.
                let scope = match dirs.iter().rposition(|p| *p == "src") {
                    Some(i) => parts[..=i].join("/"),
                    None => dir.to_string(),
                };
                let share = if name.contains("test") {
                    Share::All
                } else {
                    Share::Macros
                };
                Some((format!("rust:{scope}"), share))
            }
        }
        _ => None,
    }
}
