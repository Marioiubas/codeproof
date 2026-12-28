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

/// A name that a declaration takes from a module.
pub(crate) struct OfModule<'s> {
    pub local: &'s str,
    pub spec: &'s str,
    /// The names on the way to it, `a.price`; nothing for the module itself.
    /// `None` where that is not written: `const { ...rest } = require("./shop")`.
    pub path: Option<String>,
}

/// The module that an expression loads by a path that is written there, and
/// what it takes of it: `require("./shop")`, `(await import("./shop")).price`.
pub(crate) fn module_of<'s>(n: Node<'_>, source: &'s str) -> Option<(&'s str, String)> {
    const LOADS: &[&str] = &[
        "require",
        "import",
        "module.require",
        "jest.requireActual",
        "vi.importActual",
    ];
    let mut n = n;
    let mut path: Vec<&str> = Vec::new();
    for _ in 0..16 {
        n = match n.kind() {
            "await_expression"
            | "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression" => n.named_child(0)?,
            "member_expression" => {
                path.push(node_text(n.child_by_field_name("property")?, source).trim());
                n.child_by_field_name("object")?
            }
            "call_expression" => {
                let f = n.child_by_field_name("function")?;
                if !LOADS.contains(&node_text(f, source).trim()) {
                    return None;
                }
                let of = n.child_by_field_name("arguments")?.named_child(0)?;
                let spec = unquote(node_text(of, source));
                let written = of.kind() == "string"
                    || of.kind() == "template_string" && !spec.contains(['$', '\\']);
                path.reverse();
                return written.then(|| (spec, path.join(".")));
            }
            _ => return None,
        };
    }
    None
}

/// The names that `const … = require("./shop")` declares, in every form that
/// it can have; `None` where the value is no module. All that asks what a
/// name of a file is asks this: such a name is an import, and no variable.
pub(crate) fn of_modules<'s>(declarator: Node<'_>, source: &'s str) -> Option<Vec<OfModule<'s>>> {
    let field = |n: Node<'_>, f: &str| n.child_by_field_name(f).map(|c| c.id());
    let name = declarator.child_by_field_name("name")?;
    let (spec, of) = module_of(declarator.child_by_field_name("value")?, source)?;
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut out = Vec::new();
    let mut open = vec![(name, Some(of))];
    while let Some((n, path)) = open.pop() {
        let with = |key: &str| {
            let of = path.as_deref()?;
            Some(match of.is_empty() {
                true => key.to_string(),
                false => format!("{of}.{key}"),
            })
        };
        let mut w = n.walk();
        match n.kind() {
            "identifier" => out.push(OfModule {
                local: text(n),
                spec,
                path,
            }),
            "shorthand_property_identifier_pattern" => out.push(OfModule {
                local: text(n),
                spec,
                path: with(text(n)),
            }),
            "object_pattern" => {
                open.extend(n.named_children(&mut w).map(|c| (c, path.clone())));
            }
            "pair_pattern" => {
                let key = n.child_by_field_name("key");
                let key = key.filter(|k| matches!(k.kind(), "property_identifier" | "string"));
                let path = key.and_then(|k| with(unquote(text(k))));
                open.extend(n.child_by_field_name("value").map(|v| (v, path)));
            }
            // `price = null`: what it is without the module.
            "object_assignment_pattern" | "assignment_pattern" => {
                open.extend(n.child_by_field_name("left").map(|l| (l, path)));
            }
            "type_annotation" => {}
            _ => {
                let own = [field(n, "right"), field(n, "key")];
                let parts = n.named_children(&mut w);
                open.extend(
                    parts
                        .filter(|c| !own.contains(&Some(c.id())))
                        .map(|c| (c, None)),
                );
            }
        }
    }
    Some(out)
}

/// The names that a statement takes from modules, by `import` or `require`.
pub(crate) fn from_modules<'s>(item: Node<'_>, source: &'s str) -> Vec<OfModule<'s>> {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut w = item.walk();
    let Some(spec) = item.child_by_field_name("source") else {
        let all = item.named_children(&mut w);
        return all
            .filter_map(|d| of_modules(d, source))
            .flatten()
            .collect();
    };
    let (mut out, mut open) = (Vec::new(), vec![item]);
    while let Some(n) = open.pop() {
        let field = |f: &str| n.child_by_field_name(f).map(text);
        let (local, path) = match n.kind() {
            "identifier" => (Some(text(n)), "default"),
            "namespace_import" => (n.named_child(0).map(text), ""),
            "import_specifier" => (
                field("alias").or(field("name")),
                field("name").unwrap_or(""),
            ),
            "import_statement" | "import_clause" | "named_imports" => {
                let mut w = n.walk();
                open.extend(n.named_children(&mut w));
                continue;
            }
            _ => continue,
        };
        out.extend(local.map(|local| OfModule {
            local,
            spec: unquote(text(spec)),
            path: Some(path.to_string()),
        }));
    }
    out
}

/// The function behind `price.bind(null, 2)`, which is run with nothing that
/// it could be said to belong to.
pub(crate) fn bound<'t>(call: Node<'t>, source: &str) -> Option<Node<'t>> {
    let f = call.child_by_field_name("function");
    let f = f.filter(|f| f.kind() == "member_expression")?;
    let binds = node_text(f.child_by_field_name("property")?, source).trim() == "bind";
    let on = call.child_by_field_name("arguments")?.named_child(0);
    let nothing = on.is_none_or(|a| matches!(a.kind(), "null" | "undefined"));
    f.child_by_field_name("object").filter(|_| binds && nothing)
}

/// Whether every name that a declaration gives is one that a module has.
pub(crate) fn is_import(declarator: Node<'_>, source: &str) -> bool {
    declarator.kind() == "variable_declarator"
        && of_modules(declarator, source).is_some_and(|all| all.iter().all(|of| of.path.is_some()))
}

fn unquote(text: &str) -> &str {
    text.trim().trim_matches(['"', '\'', '`'])
}

/// Deno's own assertions: `jsr:@std/assert@1`, `$std/assert/mod.ts`,
/// `https://deno.land/std@0.224.0/testing/asserts.ts`, and the file that a
/// project hands its dependencies on from.
fn of_deno(spec: &str) -> bool {
    is_std(spec, &["assert", "asserts.ts"])
        || spec == "asserts"
        || spec.ends_with("deps.ts") && spec.starts_with('.')
}

/// Whether `spec` is one of these modules of Deno's standard library.
fn is_std(spec: &str, names: &[&str]) -> bool {
    let has = |names: &[&str]| spec.split(['/', '@', ':', '$']).any(|s| names.contains(&s));
    has(&["std"]) && has(names)
}

/// What a module itself stands for, if its members assert.
fn module(spec: &str) -> Option<&'static str> {
    match spec {
        "assert" | "node:assert" | "assert/strict" | "node:assert/strict" | "power-assert" => {
            Some("assert")
        }
        spec if of_deno(spec) => Some("assert"),
        spec if is_std(spec, &["expect", "expect.ts"]) => Some(""),
        "chai" | "vitest" | "@jest/globals" | "@playwright/test" | "bun:test" => Some(""),
        _ => None,
    }
}

/// What the module stands for that the text of a call requires on the spot, if
/// its members assert, and the text behind it.
pub(crate) fn required_there(text: &str) -> Option<(&'static str, &str)> {
    let of = text.trim_start().strip_prefix("require(")?;
    let (spec, rest) = of.split_once(')')?;
    let spec = spec.trim().trim_matches(['\'', '"', '`']);
    let rest = rest
        .strip_prefix(".strict")
        .filter(|r| r.starts_with(['.', '(']))
        .unwrap_or(rest);
    Some((module(spec)?, rest))
}

/// What a member of the module stands for, if it asserts.
fn member(spec: &str, name: &str) -> Option<String> {
    // `assertSpyCalls`, `assertSnapshot`
    if name.starts_with("assert") && is_std(spec, &["mock", "mock.ts", "snapshot", "snapshot.ts"]) {
        return Some("assert.deepEqual".to_string());
    }
    match module(spec)? {
        "" => matches!(name, "expect" | "assert").then(|| name.to_string()),
        whole if matches!(name, "strict" | "default") => Some(whole.to_string()),
        // `assertEquals` is `assert.Equals`: one of them that checks.
        whole if of_deno(spec) => match name.strip_prefix("assert") {
            Some("") => Some(whole.to_string()),
            Some("Rejects") => Some("assert.rejects".to_string()),
            Some("Throws") => Some("assert.throws".to_string()),
            Some("StrictEquals") => Some("assert.strictEqual".to_string()),
            Some("NotEquals") => Some("assert.notDeepEqual".to_string()),
            Some("Exists") => Some("assert.ok".to_string()),
            Some("False") => Some("assert.isFalse".to_string()),
            Some(of) => Some(match of.starts_with("Not") {
                true => format!("assert.not{}", &of[3..]),
                false => "assert.deepEqual".to_string(),
            }),
            None => None,
        },
        whole => Some(format!("{whole}.{name}")),
    }
}

/// What a module has at `path`, if it asserts: `strict.equal`, `assert.ok`.
fn at_path(spec: &str, path: &str) -> Option<String> {
    let Some((on, name)) = path.rsplit_once('.') else {
        return match path {
            "" => default(spec).map(str::to_string),
            name => member(spec, name),
        };
    };
    let of = on.split('.');
    let asserts = of
        .clone()
        .all(|w| matches!(w, "strict" | "default" | "assert"));
    let is_assert = module(spec)? == "assert" || of.clone().any(|w| w == "assert");
    member("assert", name).filter(|_| asserts && is_assert)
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
    // Those that stand for `assert` itself.
    let modules = std::cell::RefCell::new(BTreeSet::new());
    let mut bind = |local: &str, stands_for: Option<String>| {
        if stands_for.as_deref() == Some("assert") {
            modules.borrow_mut().insert(local.to_string());
        }
        if let Some(s) = stands_for.filter(|s| s != local) {
            out.insert(local.to_string(), s);
        }
    };
    let is_assert = |name: &str| modules.borrow().contains(name);
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        match item.kind() {
            "import_statement" => {
                for of in from_modules(item, source) {
                    let path = of.path.as_deref().unwrap_or("");
                    let stands_for = match path {
                        "" => module(of.spec).map(str::to_string),
                        "default" => default(of.spec).map(str::to_string),
                        name => member(of.spec, name),
                    };
                    bind(of.local, stands_for);
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    // `require("chai")`, `require("chai").expect`.
                    if let Some(names) = of_modules(d, source) {
                        for of in names {
                            let path = of.path.as_deref();
                            bind(of.local, path.and_then(|p| at_path(of.spec, p)));
                        }
                        continue;
                    }
                    let (Some(pattern), Some(value)) = (
                        d.child_by_field_name("name"),
                        d.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    // `const { ok } = assert;`, `const ok = assert.ok;`
                    match (pattern.kind(), value.kind()) {
                        ("object_pattern", "identifier") if is_assert(text(value)) => {
                            let mut w3 = pattern.walk();
                            for p in pattern.named_children(&mut w3) {
                                let field = |f: &str| p.child_by_field_name(f).map(text);
                                match (p.kind(), field("key"), field("value")) {
                                    ("shorthand_property_identifier_pattern", ..) => {
                                        bind(text(p), member("assert", text(p)));
                                    }
                                    ("pair_pattern", Some(key), Some(local)) => {
                                        bind(local, member("assert", key));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        ("identifier", "member_expression") => {
                            let field = |f: &str| value.child_by_field_name(f).map(text);
                            if let (Some(on), Some(name)) = (field("object"), field("property"))
                                && is_assert(on)
                            {
                                bind(text(pattern), member("assert", name));
                            }
                        }
                        _ => {}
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
/// `const { equal } = t`. What a test calls the object itself is `t` too,
/// whatever its name: the first parameter of what a declaration runs, and of
/// what `.test(…)` on such an object does. Not a name the file has from
/// elsewhere as well.
fn handed(root: Node<'_>, source: &str) -> Vec<(String, String)> {
    const LIBRARIES: &[&str] = &[
        "ava",
        "tap",
        "@tapjs/tap",
        "libtap",
        "tape",
        "blue-tape",
        "tape-catch",
        "tape-promise/tape",
        "node:test",
        "qunit",
    ];
    let qunit = source.contains("QUnit");
    let of = if qunit { "assert" } else { "t" };
    let quoted = |l: &str| {
        ['"', '\'']
            .iter()
            .any(|q| source.contains(&format!("{q}{l}{q}")))
    };
    if !qunit && !LIBRARIES.iter().any(|l| quoted(l)) {
        return Vec::new();
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    let file = crate::analyzer::decl::JsFile::new(root, source);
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
                let name = format!("{of}.{}", text(name));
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
                let of = callee.and_then(|c| c.child_by_field_name("object"));
                let declares =
                    given.is_some()
                        && (of.or(callee).is_some_and(|c| {
                            matches!(text(c), "ava" | "t" | "tap" | "tape" | "test")
                        }) || callee.zip(of).is_some_and(|(c, of)| {
                            let does = c.child_by_field_name("property").map(text);
                            objects.contains(text(of)) && does == Some("test")
                        }) || crate::analyzer::decl::js_declaration(n, source, &file)
                            .is_some_and(|d| !d.suite));
                if let Some(g) = given.filter(|_| declares) {
                    let g = g.child_by_field_name("pattern").unwrap_or(g);
                    match g.kind() {
                        "object_pattern" => take(g),
                        _ => drop(objects.insert(text(g))),
                    }
                }
            }
            "variable_declarator" => {
                let name = n.child_by_field_name("name");
                taken.extend(name.filter(|p| p.kind() == "identifier").map(text));
                if let (Some(pattern), Some(value)) = (name, n.child_by_field_name("value"))
                    && pattern.kind() == "object_pattern"
                    && objects.contains(text(value))
                {
                    take(pattern);
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    // Those of `assert` are read by that name.
    let named = objects.iter().filter(|o| !matches!(**o, "t" | "assert"));
    out.extend(named.map(|o| (o.to_string(), of.to_string())));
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
