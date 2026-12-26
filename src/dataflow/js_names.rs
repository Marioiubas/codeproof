//! What the names of a JavaScript/TypeScript file stand for (`chai.expect`
//! is `expect` after `import * as chai from "chai"`), and the calls that
//! check something only in the file's own context: a Testing Library query,
//! `cy.contains(…)`, a nock scope's `done()`, a Sinon mock's `verify()`.

use super::node_text;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// The names and the checks of one file.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct JsNames {
    /// Local names, and what they stand for: nothing for a module whose
    /// members are the assertions (`chai`).
    pub aliases: BTreeMap<String, String>,
    /// The spans of the calls that check something, in order.
    pub checks: Vec<(usize, usize)>,
    /// Whose `assert` is.
    #[serde(default)]
    pub own_assert: OwnAssert,
}

/// Whose `assert` a file calls. The second operand of Node's is a message;
/// a project's `assert(actual, expected)` may compare the two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OwnAssert {
    /// Node's, Chai's, or another library's.
    #[default]
    No,
    /// A function is given one: QUnit's, whose `ok` is like Node's, or any.
    Parameter,
    /// The file defines it, or imports it from the project.
    Yes,
}

impl JsNames {
    /// Whether a call is one of the file's checks.
    pub fn checks(&self, call: Node<'_>) -> bool {
        self.checks
            .binary_search(&(call.start_byte(), call.end_byte()))
            .is_ok()
    }
}

pub fn read(root: Node<'_>, source: &str) -> JsNames {
    JsNames {
        aliases: aliases(root, source),
        checks: checks(root, source),
        own_assert: own_assert(root, source),
    }
}

fn own_assert(root: Node<'_>, source: &str) -> OwnAssert {
    if !source.contains("assert") {
        return OwnAssert::No;
    }
    let is = |n: Option<Node<'_>>| n.is_some_and(|n| node_text(n, source).trim() == "assert");
    // A module of the project, not a package.
    let of_project = |spec: &str| spec.starts_with(['.', '/', '~', '#']) || spec.starts_with("@/");
    let mut own = OwnAssert::No;
    crate::walk::preorder(root, |n, _| {
        let bound = match n.kind() {
            "function_declaration" | "generator_function_declaration" | "class_declaration" => {
                is(n.child_by_field_name("name"))
            }
            "variable_declarator" => {
                let binds = n.child_by_field_name("name").is_some_and(|p| {
                    is(Some(p)) || (p.kind() == "object_pattern" && binds_assert(p, source))
                });
                let value = n.child_by_field_name("value").map_or("", |v| {
                    // Where it comes from is at its start.
                    let t = node_text(v, source).trim();
                    &t[..t
                        .len()
                        .min(t.char_indices().nth(120).map_or(t.len(), |c| c.0))]
                });
                let required = value
                    .strip_prefix("require(")
                    .or_else(|| value.strip_prefix("await import("));
                binds
                    && match required {
                        Some(spec) => {
                            of_project(spec.trim_start().trim_start_matches(['"', '\'', '`']))
                        }
                        // `const assert = chai.assert`, `= require(…).strict`
                        None => value.contains("=>") || value.contains("function"),
                    }
            }
            "import_statement" => {
                n.child_by_field_name("source")
                    .is_some_and(|s| of_project(unquote(node_text(s, source))))
                    && binds_assert(n, source)
            }
            "formal_parameters" => {
                let mut w = n.walk();
                let given = n
                    .named_children(&mut w)
                    .any(|p| is(Some(p.child_by_field_name("pattern").unwrap_or(p))));
                if given && own == OwnAssert::No {
                    own = OwnAssert::Parameter;
                }
                false
            }
            // `assert => { … }`
            "arrow_function" if is(n.child_by_field_name("parameter")) => {
                if own == OwnAssert::No {
                    own = OwnAssert::Parameter;
                }
                false
            }
            _ => false,
        };
        if bound {
            own = OwnAssert::Yes;
            return crate::walk::Visit::Stop;
        }
        crate::walk::Visit::Descend
    });
    own
}

/// Whether an import or a pattern binds the name `assert`.
fn binds_assert(n: Node<'_>, source: &str) -> bool {
    crate::walk::descendants(n)
        .into_iter()
        .any(|c| match c.kind() {
            "import_specifier" => c
                .child_by_field_name("alias")
                .or_else(|| c.child_by_field_name("name"))
                .is_some_and(|l| node_text(l, source).trim() == "assert"),
            "import_clause" | "namespace_import" => {
                let mut w = c.walk();
                c.named_children(&mut w)
                    .any(|l| l.kind() == "identifier" && node_text(l, source).trim() == "assert")
            }
            "shorthand_property_identifier_pattern" => node_text(c, source).trim() == "assert",
            "pair_pattern" => c
                .child_by_field_name("value")
                .is_some_and(|l| node_text(l, source).trim() == "assert"),
            _ => false,
        })
}

fn unquote(text: &str) -> &str {
    text.trim().trim_matches(['"', '\'', '`'])
}

/// What a module itself stands for, if its members assert.
fn module(spec: &str) -> Option<&'static str> {
    match spec {
        "assert" | "node:assert" | "assert/strict" | "node:assert/strict" | "power-assert" => {
            Some("assert")
        }
        "chai" | "vitest" | "@jest/globals" | "@playwright/test" | "bun:test" => Some(""),
        _ => None,
    }
}

/// What a member of the module stands for, if it asserts.
fn member(spec: &str, name: &str) -> Option<String> {
    match module(spec)? {
        "" => matches!(name, "expect" | "assert").then(|| name.to_string()),
        whole if matches!(name, "strict" | "default") => Some(whole.to_string()),
        whole => Some(format!("{whole}.{name}")),
    }
}

/// What the default export of a module stands for.
fn default(spec: &str) -> Option<&'static str> {
    match spec {
        "expect" | "expect.js" => Some("expect"),
        _ => module(spec),
    }
}

/// Names a file binds to an assertion module or its members at the top
/// level, each with the text it stands for: `const { equal } =
/// require('node:assert')` binds `equal` to `assert.equal`, `import ok from
/// 'node:assert'` binds `ok` to `assert`, `import { expect as e } from
/// 'chai'` binds `e` to `expect`, and `import * as chai from 'chai'` binds
/// `chai` to nothing: `chai.expect` is `expect`.
pub(crate) fn aliases(root: Node<'_>, source: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut bind = |local: &str, stands_for: Option<String>| {
        if let Some(s) = stands_for.filter(|s| s != local) {
            out.insert(local.to_string(), s);
        }
    };
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        match item.kind() {
            "import_statement" => {
                let Some(spec) = item.child_by_field_name("source") else {
                    continue;
                };
                let spec = unquote(node_text(spec, source));
                let mut stack = vec![item];
                while let Some(n) = stack.pop() {
                    match n.kind() {
                        "import_specifier" => {
                            if let Some(name) = n.child_by_field_name("name") {
                                let local = n.child_by_field_name("alias").unwrap_or(name);
                                bind(text(local), member(spec, text(name)));
                            }
                            continue;
                        }
                        "namespace_import" => {
                            if let Some(local) = n.named_child(0) {
                                bind(text(local), module(spec).map(str::to_string));
                            }
                            continue;
                        }
                        "import_clause" => {
                            if let Some(local) =
                                n.named_child(0).filter(|c| c.kind() == "identifier")
                            {
                                bind(text(local), default(spec).map(str::to_string));
                            }
                        }
                        _ => {}
                    }
                    let mut w2 = n.walk();
                    stack.extend(n.named_children(&mut w2));
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    let (Some(pattern), Some(value)) = (
                        d.child_by_field_name("name"),
                        d.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    let v: String = node_text(value, source)
                        .chars()
                        .take(100)
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    // `require("chai")`, `require("chai").expect`.
                    let Some((spec, of)) = v
                        .strip_prefix("require(")
                        .and_then(|r| r.split_once(')'))
                        .map(|(s, of)| (unquote(s), of.strip_prefix('.')))
                    else {
                        continue;
                    };
                    if pattern.kind() == "identifier" {
                        bind(
                            text(pattern),
                            match of {
                                Some(name) => member(spec, name),
                                None => default(spec).map(str::to_string),
                            },
                        );
                        continue;
                    }
                    if pattern.kind() != "object_pattern" || of.is_some_and(|m| m != "strict") {
                        continue;
                    }
                    let mut w3 = pattern.walk();
                    for p in pattern.named_children(&mut w3) {
                        match p.kind() {
                            "shorthand_property_identifier_pattern" => {
                                bind(text(p), member(spec, text(p)));
                            }
                            "pair_pattern" => {
                                if let (Some(k), Some(v)) =
                                    (p.child_by_field_name("key"), p.child_by_field_name("value"))
                                    && v.kind() == "identifier"
                                {
                                    bind(text(v), member(spec, text(k)));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for (local, name) in handed(root, source) {
        out.entry(local).or_insert(name);
    }
    let mut bind = |local: &str, stands_for: Option<String>| {
        out.extend(stands_for.map(|s| (local.to_string(), s)));
    };
    // Vitest hands each test its own `expect`: `test("…", (ctx) =>
    // ctx.expect(…))`.
    if source.contains("vitest") {
        for ctx in ["ctx", "context", "t", "testContext"] {
            if source.contains(&format!("{ctx}.expect(")) {
                bind(ctx, Some(String::new()));
            }
        }
    }
    out
}

/// The assertions that a test of AVA, tap or tape takes out of what it is
/// handed, each as one of `t`: `test("…", ({ equal, end }) => …)`,
/// `const { equal } = t`. Not a name the file has from elsewhere too.
fn handed(root: Node<'_>, source: &str) -> Vec<(String, String)> {
    const LIBRARIES: &[&str] = &["ava", "tap", "@tapjs/tap", "tape", "tape-promise/tape"];
    let quoted = |l: &str| {
        ['"', '\'']
            .iter()
            .any(|q| source.contains(&format!("{q}{l}{q}")))
    };
    if !LIBRARIES.iter().any(|l| quoted(l)) {
        return Vec::new();
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    // What the tests call the object itself.
    let mut objects: BTreeSet<&str> = BTreeSet::new();
    let mut take = |pattern: Node<'_>| {
        let mut w = pattern.walk();
        for p in pattern.named_children(&mut w) {
            let (name, local) = match p.kind() {
                "shorthand_property_identifier_pattern" => (Some(p), Some(p)),
                "pair_pattern" => (p.child_by_field_name("key"), p.child_by_field_name("value")),
                _ => continue,
            };
            if let (Some(name), Some(local)) = (name, local) {
                let name = format!("t.{}", text(name));
                if local.kind() != "object_pattern" && super::helpers::js_callee_asserts(&name) {
                    out.push((text(local).to_string(), name));
                }
            }
        }
    };
    crate::walk::preorder(root, |n, _| {
        match n.kind() {
            "import_specifier" => {
                let local = n
                    .child_by_field_name("alias")
                    .or(n.child_by_field_name("name"));
                taken.extend(local.map(text));
            }
            "function_declaration" => taken.extend(n.child_by_field_name("name").map(text)),
            "call_expression" => {
                let args = n.child_by_field_name("arguments");
                let last = args.and_then(|a| a.named_child(a.named_child_count().checked_sub(1)?));
                let given = last
                    .filter(|f| matches!(f.kind(), "arrow_function" | "function_expression"))
                    .and_then(|f| {
                        (f.child_by_field_name("parameters")
                            .and_then(|p| p.named_child(0)))
                        .or_else(|| f.child_by_field_name("parameter"))
                    });
                let callee = n.child_by_field_name("function");
                let callee = callee.map(|c| c.child_by_field_name("object").unwrap_or(c));
                if let (Some(g), Some(c)) = (given, callee)
                    && matches!(text(c), "ava" | "t" | "tap" | "tape" | "test")
                {
                    let g = g.child_by_field_name("pattern").unwrap_or(g);
                    match g.kind() {
                        "object_pattern" => take(g),
                        _ => drop(objects.insert(text(g))),
                    }
                }
            }
            "variable_declarator" => {
                if let (Some(pattern), Some(value)) = (
                    n.child_by_field_name("name"),
                    n.child_by_field_name("value"),
                ) && pattern.kind() == "object_pattern"
                    && objects.contains(text(value))
                {
                    take(pattern);
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    out.retain(|(local, _)| !taken.contains(local.as_str()));
    out
}

/// Whether a name is a Testing Library query that throws when it finds
/// nothing.
fn finds(name: &str) -> bool {
    ["getBy", "getAllBy", "findBy", "findAllBy"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .is_some_and(|by| {
            matches!(
                by,
                "AltText"
                    | "DisplayValue"
                    | "LabelText"
                    | "PlaceholderText"
                    | "Role"
                    | "TestId"
                    | "Text"
                    | "Title"
            )
        })
}

fn checks(root: Node<'_>, source: &str) -> Vec<(usize, usize)> {
    let queries = source.contains("@testing-library/") && !source.contains("@playwright/test");
    let cypress = source.contains("cy.");
    let sinon = source.contains("sinon");
    let nock = source.contains("nock");
    if !(queries || cypress || sinon || nock) {
        return Vec::new();
    }
    let mut out = Vec::new();
    // Variables that hold a nock scope or a Sinon mock, and the calls of
    // `done` and `verify` on a variable.
    let mut expecting: BTreeSet<&str> = BTreeSet::new();
    let mut asked: Vec<(&str, (usize, usize))> = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "variable_declarator" | "assignment_expression" => {
                let (name, value) = if n.kind() == "variable_declarator" {
                    ("name", "value")
                } else {
                    ("left", "right")
                };
                if let (Some(name), Some(value)) =
                    (n.child_by_field_name(name), n.child_by_field_name(value))
                    && value.kind() == "call_expression"
                {
                    let mocks = sinon
                        && value.child_by_field_name("function").is_some_and(|f| {
                            f.child_by_field_name("property")
                                .is_some_and(|p| node_text(p, source) == "mock")
                        });
                    if mocks || (nock && node_text(value, source).starts_with("nock(")) {
                        expecting.insert(node_text(name, source));
                    }
                }
            }
            // A query that is all a statement does is there for what it
            // finds: in `fireEvent.click(getByText("Pay"))` it is not.
            "expression_statement" | "return_statement" | "arrow_function" => {
                let value = if n.kind() == "arrow_function" {
                    n.child_by_field_name("body")
                } else {
                    n.named_child(0)
                };
                let awaited = value.filter(|v| v.kind() == "await_expression");
                let value = awaited.and_then(|a| a.named_child(0)).or(value);
                if let Some(call) = value.filter(|v| v.kind() == "call_expression")
                    && let Some(f) = call.child_by_field_name("function")
                {
                    let span = (call.start_byte(), call.end_byte());
                    let object = f.child_by_field_name("object");
                    let name = node_text(f.child_by_field_name("property").unwrap_or(f), source);
                    let waited = awaited.is_some() || n.kind() != "expression_statement";
                    if (queries && finds(name) && (waited || name.starts_with("get")))
                        || (cypress
                            && name == "contains"
                            && node_text(f, source).starts_with("cy."))
                    {
                        out.push(span);
                    } else if matches!(name, "done" | "verify")
                        && let Some(o) = object
                    {
                        asked.push((node_text(o, source), span));
                    }
                }
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    out.extend(
        asked
            .into_iter()
            .filter(|(name, _)| expecting.contains(name))
            .map(|(_, span)| span),
    );
    out.sort_unstable();
    out
}
