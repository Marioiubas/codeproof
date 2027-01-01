//! Repository symbol index (v0.29): which definition a name a file imports
//! refers to, and whether that definition asserts.
//!
//! Helpers used to be matched by name within a package scope
//! ([`crate::dataflow::helpers::package_scope`]). That misses helpers
//! imported from another package (`from tests.support import
//! assert_valid`, `testutil.Equal(t, ...)`, `import static
//! com.acme.Checks.checkValid`) and credits a same-named helper from the
//! scope even when the file imports a different, non-asserting function
//! under that name.
//!
//! The index reads every file's imports and definitions, resolves each
//! import to a module of the repository, and summarizes every definition
//! as **asserts**, **does not assert** or **unknown**, bottom-up over the
//! call graph:
//!
//! - a definition asserts if its body asserts or it calls a definition that
//!   asserts (resolved through its module or its file's imports);
//! - it does not assert if every callee is resolved and does not assert
//!   (a recursive cycle that never asserts stays unknown);
//! - anything else is unknown, and an unknown summary changes nothing.
//!
//! What a file imports is then credited exactly as imported
//! ([`FileBindings`]): `h.check` for `import helpers as h`, `check` for
//! `from helpers import check`. A name explicitly imported from a
//! definition that provably does not assert shadows a same-named scope
//! helper (Python and JavaScript, where an import rebinds the name).
//!
//! Imports that look local but cannot be resolved, ambiguous modules and
//! dynamic imports are reported as abstentions, never guessed.

pub mod cache;
pub mod reach;
pub(crate) mod rust_mod;
mod tsconfig;

pub use rust_mod::RustModDecl;

pub use tsconfig::strip_jsonc;

use crate::analyzer::node_text;
use crate::dataflow::helpers::FileHelpers;
use crate::dataflow::helpers::as_written;
use crate::dataflow::owners::LONGEST;
use crate::dataflow::{js_names, py_names};
use crate::language::Language;
use crate::walk::Links;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

/// What one file declares and imports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSymbols {
    /// Names of the functions and methods the file defines.
    pub defined: BTreeSet<String>,
    pub imports: Vec<Import>,
    /// Java: the `package` declaration. Go: the `package` clause.
    pub package: Option<String>,
    /// Java: capitalized names the file mentions, the classes of its own
    /// package it can use without an import.
    #[serde(default)]
    pub references: BTreeSet<String>,
    /// Kotlin: the other names it mentions, of which one may be a function
    /// of its package (`order.isPaid()`, `::check`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub mentions: BTreeSet<String>,
    /// Names the file binds more than once, in any scope: two imports,
    /// an import and a definition or assignment, a function and a method
    /// (Python, JavaScript), or overloads (Java, Go methods). What such a
    /// name refers to at a call depends on scope and order, so it is
    /// never credited.
    #[serde(default)]
    pub rebound: BTreeSet<String>,
    /// Kotlin, C#, Ruby: the classes, objects, interfaces, structs, records
    /// and Ruby modules the file declares (Ruby also as written, `A::B`).
    #[serde(default)]
    pub types: BTreeSet<String>,
    /// Rust: the `mod name;` declarations (see [`rust_mod`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rust_mods: Vec<RustModDecl>,
    /// Rust: the names of inline modules (`mod tests { .. }`), folded
    /// into the file's module.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub inline_mods: BTreeSet<String>,
    /// Rust: each free function's callees as written, for summaries.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub call_sites: BTreeMap<String, BTreeSet<String>>,
    /// Function names the file defines more than once: in Rust, at any
    /// nesting (an inline module's helper and a top-level function, or two
    /// inline modules); in Python and JavaScript, as a free function and a
    /// method. Which definition a bare call names depends on scope, so no
    /// definition's assertions are credited to it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub redefined: BTreeSet<String>,
}

/// One import binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// The name the file uses (`h` in `import helpers as h`).
    pub local: String,
    /// The module as written: a dotted Python module (leading dots for a
    /// relative import), a JS specifier, a Java class, a Go import path.
    pub spec: String,
    pub kind: ImportKind,
    /// 1-based line of the import.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ImportKind {
    /// One definition of the module, by its name there.
    Name(String),
    /// The module itself, used as `local.f(...)`.
    Module,
    /// Every name of the module (`from m import *`, `import static C.*`).
    Star,
    /// An import computed at run time (`importlib.import_module(x)`,
    /// `require(x)`, `import(x)`): never resolved.
    Dynamic,
}

fn line_of(n: Node<'_>) -> usize {
    n.start_position().row + 1
}

fn unquote(s: &str) -> String {
    s.trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .to_string()
}

/// Reads a file's definitions and imports.
pub fn file_symbols(language: Language, root: Node<'_>, source: &str) -> FileSymbols {
    let fam = Links::new(root);
    let fam = &fam;
    let mut s = FileSymbols::default();
    let mut binds: BTreeMap<String, usize> = BTreeMap::new();
    // Python: `import_module` is a function of the file, not `importlib`'s.
    let own_loader = language == Language::Python && source.contains("def import_module(");
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        match language {
            Language::Python => python_node(n, fam, source, own_loader, &mut s, &mut binds),
            Language::JavaScript | Language::TypeScript | Language::Tsx => {
                js_node(n, fam, source, &mut s, &mut binds)
            }
            Language::Java => java_node(n, source, &mut s, &mut binds),
            Language::Go => go_node(n, source, &mut s, &mut binds),
            Language::Kotlin => kotlin_node(n, fam, source, &mut s, &mut binds),
            Language::CSharp => csharp_node(n, source, &mut s, &mut binds),
            Language::Ruby => ruby_node(n, source, &mut s, &mut binds),
            Language::Rust => rust_mod::rust_node(n, fam, source, &mut s, &mut binds),
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    // `const { price } = require("./shop")` in two tests binds one thing.
    let mut same = BTreeSet::new();
    for imp in &s.imports {
        if !imp.local.is_empty()
            && matches!(imp.kind, ImportKind::Name(_) | ImportKind::Module)
            && same.insert((&imp.local, &imp.spec, &imp.kind))
        {
            *binds.entry(imp.local.clone()).or_default() += 1;
        }
    }
    s.rebound = binds
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(k, _)| k)
        .collect();
    s.imports
        .sort_by(|a, b| (a.line, &a.local).cmp(&(b.line, &b.local)));
    s.redefined = redefined_functions(language, fam, source);
    s
}

/// See [`FileSymbols::redefined`].
fn redefined_functions(language: Language, fam: &Links<'_>, source: &str) -> BTreeSet<String> {
    let root = fam.root();
    let js = matches!(
        language,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    );
    if !(js || matches!(language, Language::Rust | Language::Python)) {
        return BTreeSet::new();
    }
    // name → (free functions, methods)
    let mut count: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let parent_kind = |up: usize| {
            let mut p = Some(n);
            for _ in 0..up {
                p = p.and_then(|x| fam.parent(x));
            }
            p.map(|x| x.kind())
        };
        let found = match (language, n.kind()) {
            (Language::Rust, "function_item") => Some(false),
            (Language::Python, "function_definition") => {
                let p = if parent_kind(1) == Some("decorated_definition") {
                    2
                } else {
                    1
                };
                Some(parent_kind(p + 1) == Some("class_definition"))
            }
            (_, "function_declaration" | "generator_function_declaration") if js => Some(false),
            (_, "method_definition") if js => Some(true),
            (_, "variable_declarator") if js => n
                .child_by_field_name("value")
                .filter(|v| js_is_function(*v))
                .map(|_| false),
            _ => None,
        };
        if let Some(method) = found
            && let Some(name) = n.child_by_field_name("name")
        {
            let e = count
                .entry(node_text(name, source).trim().to_string())
                .or_default();
            if method {
                e.1 += 1;
            } else {
                e.0 += 1;
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    count
        .into_iter()
        .filter(|(_, (free, method))| {
            if language == Language::Rust {
                free + method > 1
            } else {
                *free > 0 && *method > 0
            }
        })
        .map(|(k, _)| k)
        .collect()
}

fn bind(binds: &mut BTreeMap<String, usize>, name: &str) {
    let name = name.trim();
    if !name.is_empty() {
        *binds.entry(name.to_string()).or_default() += 1;
    }
}

/// Every identifier a binding target names (`a`, `a, b`, `[a, *b]`,
/// `{a, b: c}`), skipping attributes, subscripts and object keys.
fn bind_targets(target: Node<'_>, source: &str, binds: &mut BTreeMap<String, usize>) {
    // A heap stack, children pushed last-first: the targets are visited in
    // document order however deep the pattern nests.
    let mut stack = vec![target];
    let mut kids = Vec::new();
    while let Some(n) = stack.pop() {
        kids.clear();
        match n.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                bind(binds, node_text(n, source))
            }
            "attribute" | "subscript" | "member_expression" | "subscript_expression" => {}
            "pair_pattern" => kids.extend(n.child_by_field_name("value")),
            "assignment_pattern" | "default_parameter" | "typed_default_parameter" => kids.extend(
                n.child_by_field_name("left")
                    .or_else(|| n.child_by_field_name("name")),
            ),
            "typed_parameter" => {
                let mut w = n.walk();
                kids.extend(n.named_children(&mut w).next());
            }
            _ => {
                let mut w = n.walk();
                // Type annotations and default values bind nothing.
                kids.extend(
                    n.named_children(&mut w)
                        .filter(|c| !matches!(c.kind(), "type" | "type_annotation")),
                );
            }
        }
        stack.extend(kids.iter().rev());
    }
}

/// True for a definition at the top level of a module, possibly decorated
/// or exported.
fn top_level<'t>(n: Node<'t>, fam: &Links<'t>) -> bool {
    let mut p = fam.parent(n);
    while let Some(x) = p.filter(|x| {
        matches!(
            x.kind(),
            "decorated_definition"
                | "export_statement"
                | "lexical_declaration"
                | "variable_declaration"
        )
    }) {
        p = fam.parent(x);
    }
    p.is_none_or(|x| matches!(x.kind(), "module" | "program"))
}

fn python_node<'t>(
    n: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    own_loader: bool,
    s: &mut FileSymbols,
    binds: &mut BTreeMap<String, usize>,
) {
    let loaded = |n: Node<'_>| py_names::of_module(n, source).filter(|_| !own_loader);
    match n.kind() {
        "function_definition" | "class_definition" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                if n.kind() == "function_definition" && top_level(n, fam) {
                    s.defined.insert(name);
                }
            }
        }
        "parameters" | "lambda_parameters" => bind_targets(n, source, binds),
        "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
            // `shop = importlib.import_module("shop")`
            if let Some((local, spec)) = loaded(n) {
                s.imports.push(Import {
                    local: local.to_string(),
                    spec: spec.to_string(),
                    kind: ImportKind::Module,
                    line: line_of(n),
                });
            } else if let Some(l) = n.child_by_field_name("left") {
                bind_targets(l, source, binds);
            }
        }
        "named_expression" => {
            if let Some(l) = n.child_by_field_name("name") {
                bind_targets(l, source, binds);
            }
        }
        "as_pattern" => {
            if let Some(a) = n.child_by_field_name("alias") {
                bind_targets(a, source, binds);
            }
        }
        "import_statement" => {
            let mut w = n.walk();
            for c in n.children_by_field_name("name", &mut w) {
                let (spec, local) = match c.kind() {
                    "aliased_import" => (
                        c.child_by_field_name("name")
                            .map(|x| node_text(x, source).trim().to_string()),
                        c.child_by_field_name("alias")
                            .map(|x| node_text(x, source).trim().to_string()),
                    ),
                    _ => {
                        let t = node_text(c, source).trim().to_string();
                        (Some(t.clone()), Some(t))
                    }
                };
                if let (Some(spec), Some(local)) = (spec, local) {
                    s.imports.push(Import {
                        local,
                        spec,
                        kind: ImportKind::Module,
                        line: line_of(n),
                    });
                }
            }
        }
        "import_from_statement" => {
            let Some(module) = n.child_by_field_name("module_name") else {
                return;
            };
            let spec = node_text(module, source)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>();
            let mut star = false;
            let mut w = n.walk();
            for c in n.children(&mut w) {
                if c.kind() == "wildcard_import" {
                    star = true;
                }
            }
            if star {
                s.imports.push(Import {
                    local: "*".into(),
                    spec,
                    kind: ImportKind::Star,
                    line: line_of(n),
                });
                return;
            }
            let mut w = n.walk();
            for c in n.children_by_field_name("name", &mut w) {
                let (name, local) = match c.kind() {
                    "aliased_import" => (
                        c.child_by_field_name("name")
                            .map(|x| node_text(x, source).trim().to_string()),
                        c.child_by_field_name("alias")
                            .map(|x| node_text(x, source).trim().to_string()),
                    ),
                    _ => {
                        let t = node_text(c, source).trim().to_string();
                        (Some(t.clone()), Some(t))
                    }
                };
                if let (Some(name), Some(local)) = (name, local) {
                    s.imports.push(Import {
                        local,
                        spec: spec.clone(),
                        kind: ImportKind::Name(name),
                        line: line_of(n),
                    });
                }
            }
        }
        "call" => {
            if let Some(f) = n.child_by_field_name("function") {
                let t = node_text(f, source).trim();
                // One that gives a name to a module is counted there.
                let named = || {
                    let of = fam.parent(n).filter(|p| p.kind() == "assignment");
                    of.is_some_and(|p| loaded(p).is_some())
                };
                if matches!(
                    t,
                    "importlib.import_module" | "__import__" | "import_module"
                ) && !named()
                {
                    s.imports.push(Import {
                        local: String::new(),
                        spec: node_text(n, source).trim().chars().take(80).collect(),
                        kind: ImportKind::Dynamic,
                        line: line_of(n),
                    });
                }
            }
        }
        _ => {}
    }
}

fn js_is_function(v: Node<'_>) -> bool {
    matches!(
        v.kind(),
        "arrow_function" | "function_expression" | "function" | "generator_function"
    )
}

fn js_node<'t>(
    n: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    s: &mut FileSymbols,
    binds: &mut BTreeMap<String, usize>,
) {
    match n.kind() {
        "function_declaration" | "generator_function_declaration" | "class_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                if n.kind() != "class_declaration" && top_level(n, fam) {
                    s.defined.insert(name);
                }
            }
        }
        "method_definition" => {
            if let Some(name) = n.child_by_field_name("name") {
                bind(binds, node_text(name, source));
            }
        }
        "formal_parameters" | "catch_clause" => {
            if let Some(p) = n.child_by_field_name("parameter") {
                bind_targets(p, source, binds);
            } else if n.kind() == "formal_parameters" {
                bind_targets(n, source, binds);
            }
        }
        "arrow_function" => {
            if let Some(p) = n
                .child_by_field_name("parameter")
                .filter(|p| p.kind() == "identifier")
            {
                bind(binds, node_text(p, source));
            }
        }
        // `for (const load of loaders)`
        "for_in_statement" => {
            if let Some(left) = n.child_by_field_name("left") {
                bind_targets(left, source, binds);
            }
        }
        "variable_declarator" => {
            let Some(name) = n.child_by_field_name("name") else {
                return;
            };
            let Some(value) = n.child_by_field_name("value") else {
                bind_targets(name, source, binds);
                return;
            };
            // `const {a, b: c} = require('./m')`, `= await import('./m')`: its
            // names are counted as imports.
            if let Some(names) = js_names::of_modules(n, source) {
                for of in names {
                    let Some(path) = of.path else {
                        bind(binds, of.local);
                        continue;
                    };
                    s.imports.push(Import {
                        local: of.local.to_string(),
                        spec: of.spec.to_string(),
                        kind: match path.is_empty() {
                            true => ImportKind::Module,
                            false => ImportKind::Name(path),
                        },
                        line: line_of(n),
                    });
                }
                return;
            }
            bind_targets(name, source, binds);
            if js_is_function(value) && name.kind() == "identifier" && top_level(n, fam) {
                s.defined.insert(node_text(name, source).trim().to_string());
            }
        }
        "assignment_expression" => {
            if let Some(l) = n
                .child_by_field_name("left")
                .filter(|l| l.kind() == "identifier")
            {
                bind(binds, node_text(l, source));
            }
            // `exports.f = function () {}`, `module.exports.f = () => {}`
            if let (Some(l), Some(r)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ) && l.kind() == "member_expression"
                && js_is_function(r)
                && let Some(p) = l.child_by_field_name("property")
            {
                s.defined.insert(node_text(p, source).trim().to_string());
            }
        }
        "import_statement" => {
            let Some(src) = n.child_by_field_name("source") else {
                return;
            };
            let spec = unquote(node_text(src, source));
            let mut w = n.walk();
            // `import "./setup"` runs it, and names nothing.
            if !n
                .named_children(&mut w)
                .any(|c| c.kind() == "import_clause")
            {
                s.imports.push(Import {
                    local: String::new(),
                    spec: spec.clone(),
                    kind: ImportKind::Module,
                    line: line_of(n),
                });
            }
            for clause in n.named_children(&mut w) {
                if clause.kind() != "import_clause" {
                    continue;
                }
                let mut w2 = clause.walk();
                for c in clause.named_children(&mut w2) {
                    match c.kind() {
                        "identifier" => s.imports.push(Import {
                            local: node_text(c, source).trim().to_string(),
                            spec: spec.clone(),
                            kind: ImportKind::Name("default".into()),
                            line: line_of(n),
                        }),
                        "namespace_import" => {
                            let mut w3 = c.walk();
                            if let Some(id) =
                                c.named_children(&mut w3).find(|x| x.kind() == "identifier")
                            {
                                s.imports.push(Import {
                                    local: node_text(id, source).trim().to_string(),
                                    spec: spec.clone(),
                                    kind: ImportKind::Module,
                                    line: line_of(n),
                                });
                            }
                        }
                        "named_imports" => {
                            let mut w3 = c.walk();
                            for spec_node in c.named_children(&mut w3) {
                                if spec_node.kind() != "import_specifier" {
                                    continue;
                                }
                                let Some(name) = spec_node.child_by_field_name("name") else {
                                    continue;
                                };
                                let name = unquote(node_text(name, source));
                                let local = spec_node
                                    .child_by_field_name("alias")
                                    .map(|a| node_text(a, source).trim().to_string())
                                    .unwrap_or_else(|| name.clone());
                                s.imports.push(Import {
                                    local,
                                    spec: spec.clone(),
                                    kind: ImportKind::Name(name),
                                    line: line_of(n),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "export_statement" => {
            // `export { a, b as c } from './m'`, `export * from './m'`,
            // `export * as ns from './m'`: re-exports, which import.
            let Some(src) = n.child_by_field_name("source") else {
                return;
            };
            let spec = unquote(node_text(src, source));
            let mut w = n.walk();
            let mut named = false;
            for c in n.named_children(&mut w) {
                match c.kind() {
                    "export_clause" => {
                        named = true;
                        let mut w2 = c.walk();
                        for e in c.named_children(&mut w2) {
                            let Some(name) = e.child_by_field_name("name") else {
                                continue;
                            };
                            let name = unquote(node_text(name, source));
                            let local = e
                                .child_by_field_name("alias")
                                .map(|a| unquote(node_text(a, source)))
                                .unwrap_or_else(|| name.clone());
                            s.imports.push(Import {
                                local,
                                spec: spec.clone(),
                                kind: ImportKind::Name(name),
                                line: line_of(n),
                            });
                        }
                    }
                    "namespace_export" => {
                        named = true;
                        let mut w2 = c.walk();
                        if let Some(id) = c.named_children(&mut w2).last() {
                            s.imports.push(Import {
                                local: unquote(node_text(id, source)),
                                spec: spec.clone(),
                                kind: ImportKind::Module,
                                line: line_of(n),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if !named {
                s.imports.push(Import {
                    local: "*".into(),
                    spec,
                    kind: ImportKind::Star,
                    line: line_of(n),
                });
            }
        }
        "member_expression" => {
            // `require("./shop").price(2)`: named by what is written there.
            let on = n.child_by_field_name("object");
            s.imports.extend(on.and_then(|on| loaded(on, source)));
        }
        // `require("./setup")` alone runs it as well.
        "expression_statement" => {
            let of = n.named_child(0).and_then(|of| loaded(of, source));
            s.imports.extend(of.map(|of| Import {
                local: String::new(),
                ..of
            }));
        }
        "call_expression" => {
            // `import(x)` and `require(x)` outside a declaration.
            if let Some(f) = n.child_by_field_name("function") {
                s.imports.extend(loaded(f, source));
                let t = node_text(f, source).trim();
                if (t == "import" || t == "require") && js_names::module_of(n, source).is_none() {
                    s.imports.push(Import {
                        local: String::new(),
                        spec: node_text(n, source).trim().chars().take(80).collect(),
                        kind: ImportKind::Dynamic,
                        line: line_of(n),
                    });
                }
            }
        }
        _ => {}
    }
}

/// What is written where a module is used that has no name:
/// `(await import("./shop")).price(2)`.
fn loaded(n: Node<'_>, source: &str) -> Option<Import> {
    let (spec, of) = js_names::module_of(n, source)?;
    let local = as_written(node_text(n, source));
    (of.is_empty() && local.len() <= LONGEST).then(|| Import {
        local,
        spec: spec.to_string(),
        kind: ImportKind::Module,
        line: line_of(n),
    })
}

fn java_node(n: Node<'_>, source: &str, s: &mut FileSymbols, binds: &mut BTreeMap<String, usize>) {
    match n.kind() {
        "type_identifier" | "identifier" => {
            let t = node_text(n, source).trim();
            if t.starts_with(|c: char| c.is_ascii_uppercase()) {
                s.references.insert(t.to_string());
            }
        }
        "method_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                s.defined.insert(name);
            }
        }
        "package_declaration" => {
            let t = node_text(n, source)
                .trim()
                .trim_start_matches("package")
                .trim_end_matches(';')
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>();
            s.package = Some(t);
        }
        "import_declaration" => {
            let body = node_text(n, source)
                .trim()
                .trim_start_matches("import")
                .trim_end_matches(';')
                .trim();
            let (is_static, path) = match body.strip_prefix("static") {
                Some(rest) if rest.starts_with(char::is_whitespace) => (true, rest.trim()),
                _ => (false, body),
            };
            let path: String = path.chars().filter(|c| !c.is_whitespace()).collect();
            let line = line_of(n);
            if let Some(owner) = path.strip_suffix(".*") {
                s.imports.push(Import {
                    local: "*".into(),
                    spec: owner.to_string(),
                    // `import static C.*` imports C's members; `import p.*`
                    // imports the classes of package p.
                    kind: if is_static {
                        ImportKind::Star
                    } else {
                        ImportKind::Module
                    },
                    line,
                });
            } else if let Some((owner, last)) = path.rsplit_once('.') {
                if is_static {
                    s.imports.push(Import {
                        local: last.to_string(),
                        spec: owner.to_string(),
                        kind: ImportKind::Name(last.to_string()),
                        line,
                    });
                } else {
                    s.imports.push(Import {
                        local: last.to_string(),
                        spec: path.clone(),
                        kind: ImportKind::Module,
                        line,
                    });
                }
            }
        }
        _ => {}
    }
}

fn go_node(n: Node<'_>, source: &str, s: &mut FileSymbols, binds: &mut BTreeMap<String, usize>) {
    match n.kind() {
        "function_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                s.defined.insert(name);
            }
        }
        "method_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                bind(binds, node_text(name, source));
            }
        }
        "package_clause" => {
            let mut w = n.walk();
            if let Some(id) = n
                .named_children(&mut w)
                .find(|c| c.kind() == "package_identifier")
            {
                s.package = Some(node_text(id, source).trim().to_string());
            }
        }
        "import_spec" => {
            let Some(path) = n.child_by_field_name("path") else {
                return;
            };
            let spec = unquote(node_text(path, source));
            let local = match n.child_by_field_name("name") {
                Some(a) => node_text(a, source).trim().to_string(),
                // Filled in from the imported package's clause on
                // resolution; the last path segment until then.
                None => spec.rsplit('/').next().unwrap_or(&spec).to_string(),
            };
            if local == "_" {
                return;
            }
            let kind = if local == "." {
                ImportKind::Star
            } else {
                ImportKind::Module
            };
            s.imports.push(Import {
                local,
                spec,
                kind,
                line: line_of(n),
            });
        }
        _ => {}
    }
}

/// A dotted name as written, without whitespace or backquotes.
fn dotted(n: Node<'_>, source: &str) -> String {
    node_text(n, source)
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '`')
        .collect()
}

fn capitalized(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
}

fn kotlin_node<'t>(
    n: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    s: &mut FileSymbols,
    binds: &mut BTreeMap<String, usize>,
) {
    match n.kind() {
        "identifier" => {
            let t = node_text(n, source).trim().trim_matches('`');
            // Capitalized names (classes of the package used without an
            // import) and the names of called functions.
            let callee = fam
                .parent(n)
                .is_some_and(|p| p.kind() == "call_expression" && p.child(0) == Some(n));
            if capitalized(t) || callee {
                s.references.insert(t.to_string());
            } else {
                s.mentions.insert(t.to_string());
            }
        }
        "function_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().trim_matches('`').to_string();
                bind(binds, &name);
                s.defined.insert(name);
            }
        }
        "class_declaration" | "object_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                s.types
                    .insert(node_text(name, source).trim().trim_matches('`').to_string());
            }
        }
        "package_header" => {
            let mut w = n.walk();
            if let Some(q) = n
                .named_children(&mut w)
                .find(|c| c.kind() == "qualified_identifier")
            {
                s.package = Some(dotted(q, source));
            }
        }
        "import" => {
            let mut w = n.walk();
            let kids: Vec<Node<'_>> = n.children(&mut w).collect();
            let Some(q) = kids.iter().find(|c| c.kind() == "qualified_identifier") else {
                return;
            };
            let path = dotted(*q, source);
            let line = line_of(n);
            if kids.iter().any(|c| c.kind() == "*") {
                s.imports.push(Import {
                    local: "*".into(),
                    spec: path,
                    kind: ImportKind::Star,
                    line,
                });
                return;
            }
            let alias = kids
                .iter()
                .skip_while(|c| c.kind() != "as")
                .find(|c| c.kind() == "identifier")
                .map(|a| node_text(*a, source).trim().trim_matches('`').to_string());
            let last = path.rsplit('.').next().unwrap_or(&path).to_string();
            s.imports.push(Import {
                local: alias.unwrap_or(last),
                spec: path,
                kind: ImportKind::Module,
                line,
            });
        }
        _ => {}
    }
}

fn csharp_node(
    n: Node<'_>,
    source: &str,
    s: &mut FileSymbols,
    binds: &mut BTreeMap<String, usize>,
) {
    match n.kind() {
        "identifier" => {
            let t = node_text(n, source).trim().trim_start_matches('@');
            if capitalized(t) {
                s.references.insert(t.to_string());
            }
        }
        "method_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                s.defined.insert(name);
            }
        }
        "class_declaration"
        | "struct_declaration"
        | "record_declaration"
        | "record_struct_declaration"
        | "interface_declaration"
        | "enum_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                s.types.insert(node_text(name, source).trim().to_string());
            }
        }
        "namespace_declaration" | "file_scoped_namespace_declaration" => {
            if s.package.is_none()
                && let Some(name) = n.child_by_field_name("name")
            {
                s.package = Some(dotted(name, source));
            }
        }
        "using_directive" => {
            let mut w = n.walk();
            let kids: Vec<Node<'_>> = n.children(&mut w).collect();
            let is_static = kids.iter().any(|c| c.kind() == "static");
            let alias = n.child_by_field_name("name");
            let Some(target) = kids.iter().rev().find(|c| {
                c.is_named()
                    && alias.is_none_or(|a| a.id() != c.id())
                    && matches!(c.kind(), "identifier" | "qualified_name" | "generic_name")
            }) else {
                return;
            };
            let spec = dotted(*target, source);
            let line = line_of(n);
            let imp = match (alias, is_static) {
                (Some(a), _) => Import {
                    local: node_text(a, source).trim().to_string(),
                    spec,
                    kind: ImportKind::Module,
                    line,
                },
                // `using static T;`: T's members, unqualified.
                (None, true) => Import {
                    local: "*".into(),
                    spec,
                    kind: ImportKind::Star,
                    line,
                },
                // `using N;`: the types of namespace N.
                (None, false) => Import {
                    local: "*".into(),
                    spec,
                    kind: ImportKind::Module,
                    line,
                },
            };
            s.imports.push(imp);
        }
        _ => {}
    }
}

fn ruby_node(n: Node<'_>, source: &str, s: &mut FileSymbols, binds: &mut BTreeMap<String, usize>) {
    match n.kind() {
        "constant" => {
            s.references.insert(node_text(n, source).trim().to_string());
        }
        "scope_resolution" => {
            s.references.insert(dotted(n, source));
        }
        "method" | "singleton_method" => {
            if let Some(name) = n.child_by_field_name("name") {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                s.defined.insert(name);
            }
        }
        "class" | "module" => {
            if let Some(name) = n.child_by_field_name("name") {
                let full = dotted(name, source);
                let last = full.rsplit("::").next().unwrap_or(&full).to_string();
                s.types.insert(last);
                s.types.insert(full);
            }
        }
        "call" => {
            if n.child_by_field_name("receiver").is_some() {
                return;
            }
            let Some(m) = n.child_by_field_name("method") else {
                return;
            };
            let m = node_text(m, source).trim();
            if !matches!(m, "require" | "require_relative") {
                return;
            }
            let Some(args) = n.child_by_field_name("arguments") else {
                return;
            };
            let line = line_of(n);
            let first = args.named_child(0);
            let literal = first.filter(|f| {
                f.kind() == "string" && {
                    let mut w = f.walk();
                    f.named_children(&mut w)
                        .all(|c| c.kind() == "string_content")
                }
            });
            match literal {
                Some(f) if args.named_child_count() == 1 => {
                    let path = unquote(node_text(f, source));
                    s.imports.push(Import {
                        local: "*".into(),
                        spec: if m == "require_relative" {
                            format!("./{path}")
                        } else {
                            path
                        },
                        kind: ImportKind::Star,
                        line,
                    });
                }
                _ => s.imports.push(Import {
                    local: String::new(),
                    spec: node_text(n, source).trim().chars().take(80).collect(),
                    kind: ImportKind::Dynamic,
                    line,
                }),
            }
        }
        _ => {}
    }
}

/// One file as the index sees it.
pub struct IndexInput<'a> {
    pub rel_path: &'a str,
    /// The file's absolute path (to find Go's `go.mod`).
    pub abs_path: &'a Path,
    pub language: Language,
    /// A requirement is about it.
    pub product: bool,
    /// Its place in the project around the scanned directory is one for tests.
    pub placed: bool,
    pub helpers: &'a FileHelpers,
    pub symbols: &'a FileSymbols,
}

/// A definition's summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Summary {
    Asserts,
    NoAssert,
    Unknown,
}

/// What a file's imports contribute to its helpers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBindings {
    /// Callees, exactly as written, that reach an asserting definition
    /// (`check`, `h.check`, `testutil.Equal`).
    pub asserting: BTreeSet<String>,
    /// Bare names bound by an import to a definition that provably does
    /// not assert (Python and JavaScript only).
    pub shadowed: BTreeSet<String>,
    /// Kotlin, C#, Ruby: names the file uses that resolve to a declaration
    /// of the repository's production code (not test code), unambiguously.
    /// Go: see [`go_examples_code`].
    pub production: BTreeSet<String>,
    /// Python: the names bound by an import to something of test code.
    #[serde(default)]
    pub of_tests: BTreeSet<String>,
    /// Rust: what the file calls the crates its package depends on, and what
    /// it imports from them. Those of the project are not among them.
    #[serde(default)]
    pub crates: BTreeSet<String>,
    /// Python and JavaScript: what the file calls the `async` functions that it
    /// imports, and those of a class or a module that it does.
    #[serde(default)]
    pub coroutines: BTreeSet<String>,
}

/// Why an import was not resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Abstention {
    pub file: String,
    pub line: usize,
    pub import: String,
    pub reason: String,
}

/// Counts for one language family.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageStats {
    pub files: usize,
    pub modules: usize,
    pub definitions: usize,
    pub imports: usize,
    pub resolved: usize,
    pub external: usize,
    pub abstained: usize,
    pub asserting: usize,
    pub not_asserting: usize,
    pub unknown: usize,
}

/// The repository's symbol index.
#[derive(Debug, Default)]
pub struct SymbolIndex {
    bindings: BTreeMap<String, FileBindings>,
    /// file → files of the modules it imports (resolved only).
    imports: BTreeMap<String, BTreeSet<String>>,
    pub stats: BTreeMap<&'static str, LanguageStats>,
    pub abstentions: Vec<Abstention>,
    /// file → what each of its calls that names a function of the
    /// repository does ([`crate::dataflow::nearest`]).
    pub(crate) verdicts: BTreeMap<String, crate::dataflow::nearest::Verdicts>,
    pub(crate) splits: BTreeMap<String, crate::dataflow::nearest::Splits>,
    /// The files that are test code ([`is_judged_as_test_code`]).
    pub(crate) test_code: BTreeSet<String>,
    /// The Rust files in each other, for the paths that a call writes.
    pub(crate) rust: rust_mod::RustFiles,
}

fn family(l: Language) -> Option<&'static str> {
    match l {
        Language::Python => Some("python"),
        Language::JavaScript | Language::TypeScript | Language::Tsx => Some("javascript"),
        Language::Java => Some("java"),
        Language::Go => Some("go"),
        Language::Kotlin => Some("kotlin"),
        Language::CSharp => Some("csharp"),
        Language::Ruby => Some("ruby"),
        Language::Rust => Some("rust"),
    }
}

/// `local.name`, or `local::name` in Rust.
fn member(fam: &str, local: &str, name: &str) -> String {
    if fam == "rust" {
        format!("{local}::{name}")
    } else {
        format!("{local}.{name}")
    }
}

fn module_id(input: &IndexInput<'_>) -> Option<String> {
    let rel = input.rel_path;
    let stem_path = rel.rsplit_once('.').map_or(rel, |(p, _)| p);
    match family(input.language)? {
        "python" => {
            let dotted = stem_path.replace('/', ".");
            Some(
                dotted
                    .strip_suffix(".__init__")
                    .unwrap_or(&dotted)
                    .to_string(),
            )
        }
        "javascript" => Some(stem_path.to_string()),
        "java" => {
            let stem = stem_path.rsplit('/').next().unwrap_or(stem_path);
            Some(match &input.symbols.package {
                Some(p) if !p.is_empty() => format!("{p}.{stem}"),
                _ => stem.to_string(),
            })
        }
        "go" => {
            // Only a package's non-test files can be imported.
            if rel.ends_with("_test.go") {
                return None;
            }
            Some(rel.rsplit_once('/').map_or("", |(d, _)| d).to_string())
        }
        // One module per file: a Kotlin or C# file declares any number of
        // types and functions of its package, a Ruby file is `require`d by
        // path.
        "kotlin" | "csharp" | "ruby" => Some(rel.to_string()),
        _ => None,
    }
}

#[derive(Default)]
struct Module {
    files: BTreeSet<String>,
    /// name → (asserts directly, callees as written, defining file)
    defs: BTreeMap<String, (bool, BTreeSet<String>, String)>,
    /// Names defined more than once (in two files of a Go package, or
    /// rebound in their file): their summary is unknown.
    ambiguous: BTreeSet<String>,
    go_package: Option<String>,
    /// Kotlin package, C# namespace.
    package: Option<String>,
    /// Kotlin, C#, Ruby: the types the module declares.
    types: BTreeSet<String>,
    /// Test code (see [`is_test_support`]): its declarations are never
    /// production code.
    test: bool,
}

type DefRef = (&'static str, String, String);

enum Resolved {
    Module(String),
    Modules(Vec<String>),
    /// Every top-level declaration of these modules, unqualified (Kotlin
    /// `import p.*`, C# `using static T;`, a Ruby `require`).
    Stars(Vec<String>),
    /// The types of this namespace, by their names (a C# `using N;`).
    Types(String),
    External,
    Abstain(&'static str),
}

const PY_BUILTINS: &[&str] = &[
    "print",
    "len",
    "str",
    "int",
    "float",
    "bool",
    "list",
    "dict",
    "set",
    "tuple",
    "range",
    "isinstance",
    "getattr",
    "setattr",
    "hasattr",
    "sorted",
    "enumerate",
    "zip",
    "map",
    "filter",
    "min",
    "max",
    "sum",
    "any",
    "all",
    "repr",
    "format",
    "open",
    "type",
    "super",
    "iter",
    "next",
    "abs",
    "round",
    "id",
    "hash",
];

impl SymbolIndex {
    /// Builds the index over `inputs` (in file order: the result does not
    /// depend on it, but abstentions are listed in it).
    pub fn build(inputs: &[IndexInput<'_>], jobs: usize) -> Self {
        Self::build_probed(inputs, jobs, &cache::Probes::default())
    }

    /// [`SymbolIndex::build`], recording in `probes` every file outside the
    /// scanned sources that resolution reads (see [`cache`]).
    pub fn build_probed(inputs: &[IndexInput<'_>], jobs: usize, probes: &cache::Probes) -> Self {
        let mut ix = SymbolIndex::default();
        // Modules, per family.
        let mut modules: BTreeMap<&'static str, BTreeMap<String, Module>> = BTreeMap::new();
        let mut file_module: BTreeMap<&str, (&'static str, String)> = BTreeMap::new();
        let rust_tree = rust_mod::RustTree::build(inputs, probes);
        ix.rust = rust_tree.files();
        for input in inputs {
            let Some(fam) = family(input.language) else {
                continue;
            };
            let support = is_test_support(input);
            ix.stats.entry(fam).or_default().files += 1;
            let id = if fam == "rust" {
                rust_tree.module_of(input.rel_path).cloned()
            } else {
                module_id(input)
            };
            let Some(id) = id else {
                continue;
            };
            let m = modules
                .entry(fam)
                .or_default()
                .entry(id.clone())
                .or_default();
            m.files.insert(input.rel_path.to_string());
            if fam == "go" {
                m.go_package = input.symbols.package.clone();
            }
            if matches!(fam, "kotlin" | "csharp") {
                m.package = input.symbols.package.clone();
            }
            m.types.extend(input.symbols.types.iter().cloned());
            m.test |= support;
            let for_tests = match fam {
                "rust" if !support => input.helpers.defs.only_for_tests(),
                _ => BTreeSet::new(),
            };
            for d in &input.symbols.defined {
                // Only test code asserts: a production method that
                // validates its input (`expect(JsonToken.NULL)`) is not a
                // test helper.
                let asserts = (support || for_tests.contains(d.as_str()))
                    && input.helpers.asserting.contains(d);
                let mut callees = input.helpers.call_sites.get(d).cloned().unwrap_or_default();
                if let Some(more) = input.symbols.call_sites.get(d) {
                    callees.extend(more.iter().cloned());
                }
                if input.symbols.rebound.contains(d) || m.defs.contains_key(d) {
                    m.ambiguous.insert(d.clone());
                }
                let e = m.defs.entry(d.clone()).or_insert((
                    false,
                    BTreeSet::new(),
                    input.rel_path.to_string(),
                ));
                e.0 |= asserts;
                e.1.extend(callees);
            }
            file_module.insert(input.rel_path, (fam, id));
        }
        for (fam, ms) in &modules {
            let st = ix.stats.entry(fam).or_default();
            st.modules = ms.len();
            st.definitions = ms.values().map(|m| m.defs.len()).sum();
        }
        let go_mods = GoModules::default();
        go_mods.index_all(inputs, probes);
        let ts_configs = tsconfig::TsConfigs::default();
        let js_packages = JsPackages::build(inputs, probes);
        let tables = Tables::new(&modules);
        // Each file's import bindings, resolved to module ids.
        // file → [(local, kind, module ids)]
        type Bound = (String, ImportKind, Vec<String>);
        // Per file: (family, bindings, stats delta, abstentions), computed
        // in parallel and merged in file order so the result is identical
        // at any `--jobs`.
        let per_file = crate::analyzer::par_map(inputs, jobs, |input| {
            let fam = family(input.language)?;
            let mut st = LanguageStats::default();
            let mut abst: Vec<Abstention> = Vec::new();
            // What may be a module of the repository that was not found.
            let mut open: Vec<&String> = Vec::new();
            let ms = modules.get(fam);
            let empty: BTreeMap<String, Module> = BTreeMap::new();
            let ms = ms.unwrap_or(&empty);
            let mut out = Vec::new();
            // Java: the other classes of the file's own package are in
            // scope without an import.
            if fam == "java" {
                let pkg = input.symbols.package.as_deref().unwrap_or("");
                let own = module_id(input);
                for (id, class) in tables.java.named(pkg, [&input.symbols.references]) {
                    if Some(id) != own.as_deref() {
                        out.push((class.to_string(), ImportKind::Module, vec![id.to_string()]));
                    }
                }
            }
            // Kotlin: the top-level declarations of the file's own package
            // are in scope without an import.
            if fam == "kotlin" {
                let pkg = input.symbols.package.as_deref().unwrap_or("");
                let ids = tables.kotlin_files(pkg, input);
                if !ids.is_empty() {
                    out.push(("*".to_string(), ImportKind::Star, ids));
                }
            }
            // C#: the types of the file's namespace and of every enclosing
            // namespace are in scope without a `using`.
            if fam == "csharp" {
                let mut ns = input.symbols.package.clone().unwrap_or_default();
                loop {
                    let types = tables.cs_types(&ns, input);
                    out.extend(types.filter(|(_, _, ids)| ids[0] != input.rel_path));
                    match ns.rsplit_once('.') {
                        Some((outer, _)) => ns = outer.to_string(),
                        None if !ns.is_empty() => ns = String::new(),
                        None => break,
                    }
                }
            }
            if fam == "rust" {
                rust_tree.resolve_file(input, &mut st, &mut abst, &mut out);
                return Some((fam, out, st, abst, BTreeSet::new(), BTreeSet::new()));
            }
            for imp in &input.symbols.imports {
                st.imports += 1;
                let r = if imp.kind == ImportKind::Dynamic {
                    Resolved::Abstain("dynamic import")
                } else if fam == "javascript" {
                    match resolve_js(input.rel_path, &imp.spec, ms) {
                        // A bare specifier: a path alias or `baseUrl`
                        // module of the nearest tsconfig, if any, else a
                        // package of this repository (an npm, yarn or pnpm
                        // workspace), if any.
                        Resolved::External | Resolved::Abstain("path alias") => {
                            match ts_configs
                                .resolve(input.abs_path, input.rel_path, &imp.spec, ms, probes)
                                .unwrap_or_else(|| resolve_js(input.rel_path, &imp.spec, ms))
                            {
                                Resolved::External => js_packages
                                    .resolve(&imp.spec, ms)
                                    .unwrap_or(Resolved::External),
                                r => r,
                            }
                        }
                        r => r,
                    }
                } else {
                    match fam {
                        "python" => match resolve_python(input.rel_path, imp, ms, &tables) {
                            r @ (Resolved::Module(_) | Resolved::Stars(_)) => r,
                            r => match python_submodule(input.rel_path, imp, ms, &tables) {
                                Some(id) => {
                                    st.resolved += 1;
                                    let local = imp.local.clone();
                                    out.push((local, ImportKind::Module, vec![id]));
                                    continue;
                                }
                                None => r,
                            },
                        },
                        "java" => resolve_java(imp, input, ms, &tables),
                        "go" => go_mods.resolve(input, &imp.spec, ms, probes),
                        "kotlin" => resolve_kotlin(imp, input, &tables),
                        "csharp" => resolve_csharp(imp, &tables),
                        "ruby" => resolve_ruby(input.rel_path, &imp.spec, ms, &tables),
                        _ => Resolved::External,
                    }
                };
                match r {
                    Resolved::Module(id) => {
                        st.resolved += 1;
                        let mut kind = imp.kind.clone();
                        let mut local = imp.local.clone();
                        // `from pkg import sub`: a submodule, not a name.
                        if fam == "python"
                            && let ImportKind::Name(n) = &imp.kind
                            && !ms.get(&id).is_some_and(|m| m.defs.contains_key(n))
                        {
                            let sub = format!("{id}.{n}");
                            if ms.contains_key(&sub) {
                                out.push((local, ImportKind::Module, vec![sub]));
                                continue;
                            }
                        }
                        // Go: the package's own name, unless aliased.
                        if fam == "go"
                            && imp.kind == ImportKind::Module
                            && let Some(p) = ms.get(&id).and_then(|m| m.go_package.clone())
                            && local == imp.spec.rsplit('/').next().unwrap_or("")
                        {
                            local = p;
                        }
                        if matches!(kind, ImportKind::Name(_)) && fam == "go" {
                            kind = ImportKind::Module;
                        }
                        // Kotlin: an imported top-level function is a name,
                        // not a class to call through.
                        if fam == "kotlin" {
                            let name = imp.spec.rsplit('.').next().unwrap_or(&imp.spec);
                            if ms.get(&id).is_some_and(|m| {
                                m.defs.contains_key(name) && !m.types.contains(name)
                            }) {
                                kind = ImportKind::Name(name.to_string());
                            }
                        }
                        out.push((local, kind, vec![id]));
                    }
                    Resolved::Stars(ids) => {
                        st.resolved += 1;
                        out.push(("*".to_string(), ImportKind::Star, ids));
                    }
                    Resolved::Types(namespace) => {
                        st.resolved += 1;
                        out.extend(tables.cs_types(&namespace, input));
                    }
                    Resolved::Modules(ids) => {
                        st.resolved += 1;
                        // `import p.*` (Java): each class under its name.
                        for id in ids {
                            let class = id.rsplit('.').next().unwrap_or(&id).to_string();
                            out.push((class, ImportKind::Module, vec![id]));
                        }
                    }
                    Resolved::External => {
                        st.external += 1;
                        // Go: without a `go.mod` it can be a package of ours.
                        if fam == "go"
                            && imp.spec.split('/').next().is_some_and(|s| s.contains('.'))
                            && go_mods.module_of(input, probes).is_none()
                        {
                            open.push(&imp.local);
                        }
                    }
                    Resolved::Abstain(reason) => {
                        st.abstained += 1;
                        open.push(&imp.local);
                        abst.push(Abstention {
                            file: input.rel_path.to_string(),
                            line: imp.line,
                            import: crate::term::sanitize(&imp.spec),
                            reason: reason.to_string(),
                        });
                    }
                }
            }
            let (mut prod, prod_deps) = production_names(input, fam, &out, ms, &tables);
            if fam == "go" {
                prod = go_examples_code(input, &out, &open, ms);
            }
            Some((fam, out, st, abst, prod, prod_deps))
        });
        let mut resolved: BTreeMap<&str, Vec<Bound>> = BTreeMap::new();
        let mut production: BTreeMap<&str, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
        for (input, item) in inputs.iter().zip(per_file) {
            let Some((fam, out, st, abst, prod, prod_deps)) = item else {
                continue;
            };
            if !prod.is_empty() || !prod_deps.is_empty() {
                production.insert(input.rel_path, (prod, prod_deps));
            }
            let t = ix.stats.entry(fam).or_default();
            t.imports += st.imports;
            t.resolved += st.resolved;
            t.external += st.external;
            t.abstained += st.abstained;
            ix.abstentions.extend(abst);
            resolved.insert(input.rel_path, out);
        }

        // Summaries, bottom-up over the call graph.
        let lookup =
            |fam: &'static str, from_file: &str, module: &str, callee: &str| -> Option<DefRef> {
                let ms = modules.get(fam)?;
                let has =
                    |id: &str, name: &str| ms.get(id).is_some_and(|m| m.defs.contains_key(name));
                let bound = resolved.get(from_file);
                // `recv.name(...)`: only through a binding named `recv`
                // (`h.check` for `import helpers as h`, `Checks.positive`
                // for an imported class, `this.positive` in Java). A method
                // call on a value (`thing.check`) is never resolved to a
                // function that merely shares its name.
                let member = if fam == "rust" {
                    callee.rsplit_once("::")
                } else {
                    callee.rsplit_once('.')
                };
                if let Some((recv, name)) = member {
                    if fam == "java"
                        && (recv == "this" || module.rsplit('.').next() == Some(recv))
                        && has(module, name)
                    {
                        return Some((fam, module.to_string(), name.to_string()));
                    }
                    for (local, kind, ids) in bound? {
                        if *kind == ImportKind::Module && local == recv {
                            let id = ids.first()?;
                            return has(id, name).then(|| (fam, id.clone(), name.to_string()));
                        }
                    }
                    return None;
                }
                if has(module, callee) {
                    return Some((fam, module.to_string(), callee.to_string()));
                }
                for (local, kind, ids) in bound? {
                    match kind {
                        ImportKind::Name(n) if local == callee => {
                            let id = ids.first()?;
                            return has(id, n).then(|| (fam, id.clone(), n.clone()));
                        }
                        ImportKind::Star => {
                            for id in ids {
                                if has(id, callee) {
                                    return Some((fam, id.clone(), callee.to_string()));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // Java: an unqualified call can be an inherited method
                // (`positive(x)` in a subclass of `Base`): resolve it
                // through the classes the file sees, when exactly one has it.
                if fam == "java" {
                    let mut hits = bound?.iter().filter_map(|(_, kind, ids)| {
                        (*kind == ImportKind::Module)
                            .then(|| ids.first())
                            .flatten()
                            .filter(|id| has(id, callee))
                    });
                    if let (Some(id), None) = (hits.next(), hits.next()) {
                        return Some((fam, id.clone(), callee.to_string()));
                    }
                }
                None
            };
        let foreign_of: BTreeMap<&str, &BTreeSet<String>> = inputs
            .iter()
            .map(|i| (i.rel_path, &i.helpers.foreign))
            .collect();
        // def → resolved callees (None if any callee is unresolved).
        // def → (asserts directly, resolved callees, every callee resolved)
        let mut graph: BTreeMap<DefRef, (bool, Vec<DefRef>, bool)> = BTreeMap::new();
        for (fam, ms) in &modules {
            for (id, m) in ms {
                for (name, (asserts, callees, file)) in &m.defs {
                    if m.ambiguous.contains(name) {
                        graph.insert((fam, id.clone(), name.clone()), (false, Vec::new(), false));
                        continue;
                    }
                    let mut refs = Vec::new();
                    let mut complete = true;
                    for c in callees {
                        if let Some(r) = lookup(fam, file, id, c) {
                            if !refs.contains(&r) {
                                refs.push(r);
                            }
                        } else {
                            let binding = c.split('.').next().unwrap_or(c);
                            let known_inert = (*fam == "python"
                                && PY_BUILTINS.contains(&c.as_str()))
                                || foreign_of
                                    .get(file.as_str())
                                    .is_some_and(|f| f.contains(binding));
                            complete &= known_inert;
                        }
                    }
                    graph.insert((fam, id.clone(), name.clone()), (*asserts, refs, complete));
                }
            }
        }
        // Asserts: a least fixpoint over the resolved callees (an
        // unresolved callee cannot take away an assertion that a resolved
        // one makes).
        // callee → callers, for worklists: each definition is settled once.
        let mut callers: BTreeMap<&DefRef, Vec<&DefRef>> = BTreeMap::new();
        for (k, (_, refs, _)) in &graph {
            for r in refs {
                callers.entry(r).or_default().push(k);
            }
        }
        // Asserts: a least fixpoint over the resolved callees (an
        // unresolved callee cannot take away an assertion that a resolved
        // one makes).
        let mut asserts: BTreeSet<DefRef> = BTreeSet::new();
        let mut work: Vec<&DefRef> = graph
            .iter()
            .filter(|(_, (a, _, _))| *a)
            .map(|(k, _)| k)
            .collect();
        while let Some(r) = work.pop() {
            if asserts.insert(r.clone()) {
                for c in callers.get(r).into_iter().flatten() {
                    if !asserts.contains(*c) {
                        work.push(c);
                    }
                }
            }
        }
        // Does not assert: every callee resolved and does not assert; a
        // cycle never gets here, so recursion stays unknown.
        let mut pending: BTreeMap<&DefRef, usize> = BTreeMap::new();
        let mut work: Vec<&DefRef> = Vec::new();
        for (k, (_, refs, complete)) in &graph {
            if asserts.contains(k) || !*complete {
                continue;
            }
            if refs.is_empty() {
                work.push(k);
            } else {
                pending.insert(k, refs.len());
            }
        }
        let mut quiet: BTreeSet<DefRef> = BTreeSet::new();
        while let Some(r) = work.pop() {
            if !quiet.insert(r.clone()) {
                continue;
            }
            for c in callers.get(r).into_iter().flatten() {
                if let Some(n) = pending.get_mut(*c) {
                    *n -= 1;
                    if *n == 0 {
                        pending.remove(*c);
                        work.push(c);
                    }
                }
            }
        }
        let summary = |r: &DefRef| {
            if asserts.contains(r) {
                Summary::Asserts
            } else if quiet.contains(r) {
                Summary::NoAssert
            } else {
                Summary::Unknown
            }
        };
        for r in graph.keys() {
            let st = ix.stats.entry(r.0).or_default();
            match summary(r) {
                Summary::Asserts => st.asserting += 1,
                Summary::NoAssert => st.not_asserting += 1,
                Summary::Unknown => st.unknown += 1,
            }
        }

        // The asserting definitions of each module.
        let mut by_module: BTreeMap<(&'static str, &str), Vec<&str>> = BTreeMap::new();
        for r in &asserts {
            by_module
                .entry((r.0, r.1.as_str()))
                .or_default()
                .push(r.2.as_str());
        }
        let coroutines_of: BTreeMap<&str, &BTreeSet<String>> = (inputs.iter())
            .filter(|i| matches!(family(i.language), Some("python" | "javascript")))
            .map(|i| (i.rel_path, &i.helpers.coroutines))
            .collect();
        let coroutines = |id: &str, ms: &BTreeMap<String, Module>| {
            let mut files = ms.get(id).into_iter().flat_map(|m| &m.files);
            let only = files.next().filter(|_| files.next().is_none());
            only.and_then(|f| coroutines_of.get(f.as_str()).copied())
        };
        let rebound_in: BTreeMap<&str, &BTreeSet<String>> = inputs
            .iter()
            .map(|i| (i.rel_path, &i.symbols.rebound))
            .collect();
        // What each file's imports bind.
        for input in inputs {
            let Some(fam) = family(input.language) else {
                continue;
            };
            let Some(ms) = modules.get(fam) else { continue };
            let mut b = FileBindings::default();
            let mut deps = BTreeSet::new();
            let rebound = &input.symbols.rebound;
            // Rust: how many glob-imported modules define each name (a name
            // two globs bring in is ambiguous, and never credited).
            let mut globbed: BTreeMap<&str, usize> = BTreeMap::new();
            if fam == "rust" {
                for (_, kind, ids) in resolved.get(input.rel_path).into_iter().flatten() {
                    if *kind == ImportKind::Star {
                        for id in ids {
                            for d in ms.get(id).into_iter().flat_map(|m| m.defs.keys()) {
                                *globbed.entry(d.as_str()).or_default() += 1;
                            }
                        }
                    }
                }
            }
            for (local, kind, ids) in resolved.get(input.rel_path).into_iter().flatten() {
                let of_tests = ids.iter().filter_map(|id| ms.get(id)).filter(|m| m.test);
                for m in of_tests.filter(|_| fam == "python") {
                    match kind {
                        ImportKind::Star => b.of_tests.extend(m.defs.keys().cloned()),
                        _ => _ = b.of_tests.insert(local.clone()),
                    }
                }
                // A name bound twice in the file (two imports, an import and
                // a definition, a parameter or a local) is credited to
                // neither binding.
                if rebound.contains(local) {
                    for id in ids {
                        if let Some(m) = ms.get(id) {
                            deps.extend(m.files.iter().cloned());
                        }
                    }
                    if matches!(kind, ImportKind::Name(_)) {
                        b.shadowed.insert(local.clone());
                    }
                    continue;
                }
                for id in ids {
                    let Some(m) = ms.get(id) else { continue };
                    deps.extend(m.files.iter().cloned());
                    let asserting_defs = by_module.get(&(fam, id.as_str()));
                    match kind {
                        ImportKind::Name(n) => {
                            let mut r = (fam, id.clone(), n.clone());
                            // A re-export (`from .checks import assert_ok`
                            // in a package's `__init__.py`, an
                            // `import`-then-use module): follow the
                            // module's own binding of the name, a few hops.
                            let mut hops = 0;
                            let mut ambiguous = false;
                            while !graph.contains_key(&r) && hops < 4 {
                                hops += 1;
                                // The module's own binding of the name; a
                                // name it binds twice is not followed.
                                let Some((file, next)) = ms.get(&r.1).and_then(|m| {
                                    m.files.iter().find_map(|f| {
                                        resolved
                                            .get(f.as_str())?
                                            .iter()
                                            .find(|(l, _, _)| *l == r.2)
                                            .map(|x| (f, x))
                                    })
                                }) else {
                                    break;
                                };
                                if rebound_in
                                    .get(file.as_str())
                                    .is_some_and(|rb| rb.contains(&r.2))
                                {
                                    ambiguous = true;
                                    break;
                                }
                                match &next.1 {
                                    ImportKind::Name(n2) => {
                                        let Some(id2) = next.2.first() else { break };
                                        r = (fam, id2.clone(), n2.clone());
                                    }
                                    ImportKind::Module => {
                                        // A module re-exported under a name.
                                        if let Some(id2) = next.2.first() {
                                            for d in by_module
                                                .get(&(fam, id2.as_str()))
                                                .into_iter()
                                                .flatten()
                                            {
                                                b.asserting.insert(member(fam, local, d));
                                            }
                                        }
                                        break;
                                    }
                                    _ => break,
                                }
                            }
                            if ambiguous {
                                if matches!(fam, "python" | "javascript") {
                                    b.shadowed.insert(local.clone());
                                }
                                continue;
                            }
                            for c in coroutines(&r.1, ms).into_iter().flatten() {
                                match c.strip_prefix(r.2.as_str()) {
                                    Some(rest) if rest.is_empty() || rest.starts_with('.') => {
                                        b.coroutines.insert(format!("{local}{rest}"));
                                    }
                                    _ => {}
                                }
                            }
                            if !graph.contains_key(&r) {
                                continue;
                            }
                            match summary(&r) {
                                Summary::Asserts => {
                                    b.asserting.insert(local.clone());
                                }
                                Summary::NoAssert if matches!(fam, "python" | "javascript") => {
                                    b.shadowed.insert(local.clone());
                                }
                                _ => {}
                            }
                        }
                        ImportKind::Module => {
                            let of = coroutines(id, ms).into_iter().flatten();
                            let of = of.filter(|c| !c.starts_with("self."));
                            b.coroutines.extend(of.map(|c| format!("{local}.{c}")));
                            for d in asserting_defs.into_iter().flatten() {
                                b.asserting.insert(member(fam, local, d));
                            }
                        }
                        ImportKind::Star => {
                            for d in asserting_defs.into_iter().flatten() {
                                // A name the file defines or binds itself is
                                // not the star import's.
                                // Rust: an explicit `use` of the name shadows
                                // a glob, and two globs make it ambiguous.
                                let explicit = fam == "rust"
                                    && (input.symbols.imports.iter().any(|i| {
                                        i.local == *d && !matches!(i.kind, ImportKind::Star)
                                    }) || globbed.get(*d).is_some_and(|n| *n > 1));
                                if !rebound.contains(*d)
                                    && !input.symbols.defined.contains(*d)
                                    && !explicit
                                {
                                    b.asserting.insert((*d).to_string());
                                }
                            }
                        }
                        ImportKind::Dynamic => {}
                    }
                }
            }
            if fam == "rust" {
                let (crates, asserting) = rust_tree.libraries(input);
                b.crates = crates;
                b.asserting.extend(asserting);
            }
            // A function the file defines twice: a bare call to it is
            // credited to neither definition.
            b.shadowed.extend(input.symbols.redefined.iter().cloned());
            if let Some((prod, prod_deps)) = production.get(input.rel_path) {
                b.production.extend(prod.iter().cloned());
                deps.extend(prod_deps.iter().cloned());
            }
            // A name with an asserting and a non-asserting binding is not
            // credited.
            let both: Vec<String> = b.asserting.intersection(&b.shadowed).cloned().collect();
            for n in both {
                b.asserting.remove(&n);
            }
            deps.remove(input.rel_path);
            if !deps.is_empty() {
                ix.imports.insert(input.rel_path.to_string(), deps);
            }
            if b != FileBindings::default() {
                ix.bindings.insert(input.rel_path.to_string(), b);
            }
        }
        ix
    }

    /// What `rel_path`'s imports bind, if anything.
    pub fn bindings(&self, rel_path: &str) -> Option<&FileBindings> {
        self.bindings.get(rel_path)
    }

    /// The files whose modules `rel_path` imports (resolved imports only).
    pub fn imports_of(&self, rel_path: &str) -> Option<&BTreeSet<String>> {
        self.imports.get(rel_path)
    }

    /// Every file that imports one of `files`, directly or transitively,
    /// with the first file of `files` it reaches.
    pub fn importers(&self, files: &BTreeSet<String>) -> BTreeMap<String, String> {
        let mut rev: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (f, deps) in &self.imports {
            for d in deps {
                rev.entry(d.as_str()).or_default().push(f.as_str());
            }
        }
        let mut reached: BTreeMap<String, String> = BTreeMap::new();
        let mut queue: Vec<(String, String)> =
            files.iter().map(|f| (f.clone(), f.clone())).collect();
        while let Some((f, origin)) = queue.pop() {
            for imp in rev.get(f.as_str()).into_iter().flatten() {
                if !files.contains(*imp) && !reached.contains_key(*imp) {
                    reached.insert((*imp).to_string(), origin.clone());
                    queue.push(((*imp).to_string(), origin.clone()));
                }
            }
        }
        reached
    }
}

/// Imports that mark a file as test code wherever it lives.
const TEST_FRAMEWORKS: &[&str] = &[
    // Go
    "testing",
    "github.com/stretchr/testify",
    "gotest.tools",
    "github.com/google/go-cmp",
    // Java
    "org.junit",
    "junit.",
    "org.testng",
    "com.google.common.truth",
    "org.assertj",
    "org.hamcrest",
    "org.mockito",
    // Python
    "pytest",
    "unittest",
    // JavaScript (not `assert`, `node:assert`, `expect` or `should`:
    // production code imports these for invariants)
    "chai",
    "vitest",
    "@jest/globals",
    "@testing-library",
    "@playwright",
    "playwright/test",
    "@cypress",
    "cypress",
    "@wdio/globals",
    "expect-webdriverio",
    "testcafe",
    "@cucumber/cucumber",
    "@storybook/test",
    "storybook/test",
    "@open-wc/testing",
    "@japa",
    "@vitest",
    "node:test",
    "bun:test",
    "ava",
    "tape",
    "uvu",
    "supertest",
    // Kotlin
    "io.kotest",
    "io.mockk",
    "kotlin.test",
    // C#
    "Xunit",
    "NUnit",
    "Microsoft.VisualStudio.TestTools",
    "Moq",
    "NSubstitute",
    "FakeItEasy",
    "FluentAssertions",
    // Ruby
    "rspec",
    "minitest",
    "test/unit",
];

/// True for test code: a test file, a file under a test-support directory,
/// or a file importing a test framework. Only its definitions can assert.
pub(crate) fn is_test_support(input: &IndexInput<'_>) -> bool {
    is_test_path(input, true) || imports_framework(input, "")
}

/// Whether a file imports a test framework, but for one called `other`.
fn imports_framework(input: &IndexInput<'_>, other: &str) -> bool {
    input.symbols.imports.iter().any(|i| {
        TEST_FRAMEWORKS.iter().filter(|t| **t != other).any(|t| {
            i.spec == *t
                || i.spec.starts_with(&format!("{t}/"))
                || i.spec.starts_with(&format!("{t}."))
                || (t.ends_with('.') && i.spec.starts_with(t))
        })
    })
}

/// Whether what a file's classes and functions do says what a test's call
/// checks: by where it is. A file that only imports a test framework may be a
/// plugin of it, or code with an assertion library, and a package called
/// `testing` or `spec` may be what is under test. In JavaScript a runner is
/// imported by tests and by their page objects (`e2e/pages/login.ts`) alone, and
/// in Go only what is made for tests takes the handle of one.
pub(crate) fn is_judged_as_test_code(input: &IndexInput<'_>) -> bool {
    is_test_path(input, false)
        || is_script(input) && imports_framework(input, "chai")
        || input.language == Language::Go && input.helpers.go_harness
}

fn is_script(input: &IndexInput<'_>) -> bool {
    matches!(
        input.language,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    )
}

/// Whether a file is a test, or in a directory for what tests share. Unless
/// `any` is set, a name that packages of production code have too (`shop/spec`,
/// `internal/test`) is one only at the top, and `spec` there in JavaScript, and
/// none is one for a file that a requirement is about;
/// [`Language::is_test_file`] knows where else each language keeps its tests.
fn is_test_path(input: &IndexInput<'_>, any: bool) -> bool {
    if input.placed || Language::is_test_file(Path::new(input.rel_path)) {
        return true;
    }
    if input.product && !any {
        return false;
    }
    if !input.product && is_beside_the_source(input) {
        return true;
    }
    let dirs = input.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
    let dirs = dirs.split('/').map(str::to_ascii_lowercase).enumerate();
    let mut dirs = dirs.filter(|(at, seg)| match seg.as_str() {
        _ if any => true,
        "testing" => false,
        "test" => *at == 0,
        "spec" | "specs" => *at == 0 && is_script(input),
        _ => true,
    });
    dirs.any(|(_, seg)| {
        matches!(
            seg.as_str(),
            "test"
                | "tests"
                | "testing"
                | "testutil"
                | "testutils"
                | "test_utils"
                | "testhelpers"
                | "test_helpers"
                | "__tests__"
                | "spec"
                | "specs"
                | "testdata"
                | "testlib"
                | "testsupport"
                // Gradle's `src/testFixtures/…`.
                | "testfixtures"
        )
    })
}

/// Whether a file is in a directory beside the source whose name is made of
/// words of testing alone: `test-utils`, `crates/test_support`. Below a source
/// directory such a name can be what the product does, and with any other word
/// in it as well: `load-test-tools`, `openapi_spec_utils`.
fn is_beside_the_source(input: &IndexInput<'_>) -> bool {
    let dirs = input.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
    let dirs = dirs.to_ascii_lowercase();
    let dirs: Vec<&str> = dirs.split('/').collect();
    // Any directory of Python's can be a package, and hold its source.
    let beside = match input.language {
        Language::Python => 1,
        _ => {
            let source = |d: &&str| matches!(*d, "src" | "lib" | "app");
            dirs.iter().position(source).unwrap_or(dirs.len())
        }
    };
    dirs[..beside].iter().any(|name| {
        let words: Vec<&str> = name.split(['-', '_']).collect();
        let tests = |w: &&str| matches!(*w, "test" | "tests" | "testing");
        let with = |w: &&str| matches!(*w, "support" | "helpers" | "utils" | "fixtures");
        words.len() > 1 && words.iter().any(tests) && words.iter().all(|w| tests(w) || with(w))
    })
}

/// Lookup tables over the modules, so resolving an import never scans
/// every module.
#[derive(Default)]
struct Tables {
    /// Every dotted suffix of every Python module id → the ids.
    py_suffix: BTreeMap<String, Vec<String>>,
    /// Every segment of every Python module id.
    py_segments: BTreeSet<String>,
    /// The classes of each Java package.
    java: Packages,
    /// What the files of each Kotlin package declare.
    kotlin: Packages,
    /// The same for each C# namespace, and the types alone.
    csharp: Packages,
    cs_types: Packages,
    /// Ruby constant → (the production files declaring it, declared in
    /// test code too).
    rb_constants: BTreeMap<String, (Vec<String>, bool)>,
    /// Ruby file name → the files called so.
    rb_files: BTreeMap<String, Vec<String>>,
}

/// Packages by name, and in each the names declared in it, with the ids of
/// the files that declare them: a file of a large package looks up the names
/// it uses, and never goes through the package.
#[derive(Default)]
struct Packages(BTreeMap<String, BTreeMap<String, Vec<String>>>);

/// The most files of a package that one name is looked for in: a private
/// function may be in every one of them.
const NAMESAKES: usize = 64;

impl Packages {
    fn add<'a>(&mut self, package: &str, id: &str, names: impl IntoIterator<Item = &'a str>) {
        let of = self.0.entry(package.to_string()).or_default();
        for name in names {
            of.entry(name.to_string()).or_default().push(id.to_string());
        }
    }

    /// The declarations in `package` of the names in `used`: each file's id,
    /// and the name.
    fn named<'a, const N: usize>(
        &'a self,
        package: &str,
        used: [&'a BTreeSet<String>; N],
    ) -> BTreeSet<(&'a str, &'a str)> {
        let Some(of) = self.0.get(package) else {
            return BTreeSet::new();
        };
        used.into_iter()
            .flatten()
            .filter_map(|name| of.get_key_value(name))
            .flat_map(|(name, ids)| {
                let ids = ids.iter().take(NAMESAKES);
                ids.map(|id| (id.as_str(), name.as_str()))
            })
            .collect()
    }

    /// True when `package`, or one enclosing it, is one of the repository's.
    fn encloses(&self, package: &str) -> bool {
        let mut cur = package;
        while !cur.is_empty() {
            if self.0.contains_key(cur) {
                return true;
            }
            cur = cur.rsplit_once('.').map_or("", |(p, _)| p);
        }
        false
    }

    /// The one file of `package` that declares `name` (a type or a
    /// function); `None` when there is no such package.
    fn declaring(&self, package: &str, name: &str) -> Option<Resolved> {
        let hits = self.0.get(package)?.get(name);
        Some(match hits.map_or(&[][..], Vec::as_slice) {
            [one] => Resolved::Module(one.clone()),
            [] => Resolved::Abstain("unresolved repository declaration"),
            _ => Resolved::Abstain("declared in more than one file"),
        })
    }
}

impl Tables {
    /// The other files of a Kotlin package that declare what a file uses.
    fn kotlin_files(&self, package: &str, input: &IndexInput<'_>) -> Vec<String> {
        let ids: BTreeSet<&str> = self
            .kotlin
            .named(
                package,
                [&input.symbols.references, &input.symbols.mentions],
            )
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id != input.rel_path)
            .collect();
        ids.into_iter().map(str::to_string).collect()
    }

    /// Bindings of the types of a C# namespace that the file names: one of a
    /// visible namespace is used by its name.
    fn cs_types<'a>(
        &'a self,
        namespace: &str,
        input: &IndexInput<'a>,
    ) -> impl Iterator<Item = (String, ImportKind, Vec<String>)> + 'a {
        self.cs_types
            .named(namespace, [&input.symbols.references])
            .into_iter()
            .map(|(id, t)| (t.to_string(), ImportKind::Module, vec![id.to_string()]))
    }

    fn new(modules: &BTreeMap<&'static str, BTreeMap<String, Module>>) -> Self {
        let mut t = Tables::default();
        for id in modules.get("python").into_iter().flat_map(|m| m.keys()) {
            let segs: Vec<&str> = id.split('.').collect();
            for i in 0..segs.len() {
                t.py_suffix
                    .entry(segs[i..].join("."))
                    .or_default()
                    .push(id.clone());
            }
            t.py_segments.extend(segs.iter().map(|s| s.to_string()));
        }
        for id in modules.get("java").into_iter().flat_map(|m| m.keys()) {
            let (pkg, class) = id.rsplit_once('.').unwrap_or(("", id));
            t.java.add(pkg, id, [class]);
        }
        for (fam, table) in [("kotlin", &mut t.kotlin), ("csharp", &mut t.csharp)] {
            for (id, m) in modules.get(fam).into_iter().flatten() {
                let functions = m.defs.keys().filter(|d| !m.types.contains(*d));
                let names = m.types.iter().chain(functions).map(String::as_str);
                table.add(m.package.as_deref().unwrap_or(""), id, names);
            }
        }
        for (id, m) in modules.get("csharp").into_iter().flatten() {
            let types = m.types.iter().map(String::as_str);
            (t.cs_types).add(m.package.as_deref().unwrap_or(""), id, types);
        }
        for (id, m) in modules.get("ruby").into_iter().flatten() {
            let name = id.rsplit('/').next().unwrap_or(id);
            let files = t.rb_files.entry(name.to_string()).or_default();
            files.push(id.clone());
            for c in &m.types {
                let e = t.rb_constants.entry(c.clone()).or_default();
                if m.test {
                    e.1 = true;
                } else {
                    e.0.push(id.clone());
                }
            }
        }
        t
    }
}

fn resolve_python(file: &str, imp: &Import, ms: &BTreeMap<String, Module>, t: &Tables) -> Resolved {
    let spec = imp.spec.as_str();
    let dots = spec.chars().take_while(|c| *c == '.').count();
    if dots > 0 {
        let rest = &spec[dots..];
        let mut pkg: Vec<&str> = file.split('/').collect();
        pkg.pop();
        for _ in 1..dots {
            if pkg.pop().is_none() {
                return Resolved::Abstain("relative import above the repository");
            }
        }
        let mut id = pkg.join(".");
        if !rest.is_empty() {
            if !id.is_empty() {
                id.push('.');
            }
            id.push_str(rest);
        }
        return if ms.contains_key(&id) {
            Resolved::Module(id)
        } else {
            Resolved::Abstain("unresolved relative import")
        };
    }
    // Absolute: the module, at the root or under a source directory.
    let found: Vec<&String> = t.py_suffix.get(spec).into_iter().flatten().collect();
    if found.len() > 1 {
        // The shortest path wins only when it is the exact module.
        if let Some(exact) = found.iter().find(|id| id.as_str() == spec) {
            return Resolved::Module((*exact).clone());
        }
        // A source root (`src/`, `lib/`) wins over copies elsewhere
        // (examples, vendored trees).
        let rooted: Vec<&&String> = found
            .iter()
            .filter(|id| {
                let prefix = &id[..id.len() - spec.len()];
                matches!(prefix, "src." | "lib." | "python." | "source.")
            })
            .collect();
        if let [one] = rooted.as_slice() {
            return Resolved::Module((**one).clone());
        }
        return Resolved::Abstain("ambiguous module");
    }
    match found.first() {
        Some(id) => Resolved::Module((*id).clone()),
        None if t
            .py_segments
            .contains(spec.split('.').next().unwrap_or(spec)) =>
        {
            Resolved::Abstain("unresolved local import")
        }
        None => Resolved::External,
    }
}

/// `from tests import helpers`, where `tests` is a directory without an
/// `__init__.py`: no module itself, but `tests.helpers` is one.
fn python_submodule(
    file: &str,
    imp: &Import,
    ms: &BTreeMap<String, Module>,
    t: &Tables,
) -> Option<String> {
    let ImportKind::Name(name) = &imp.kind else {
        return None;
    };
    let dot = if imp.spec.ends_with('.') { "" } else { "." };
    let whole = Import {
        spec: format!("{}{dot}{name}", imp.spec),
        ..imp.clone()
    };
    match resolve_python(file, &whole, ms, t) {
        Resolved::Module(id) => Some(id),
        _ => None,
    }
}

const JS_EXTS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];

fn normalize(path: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s),
        }
    }
    Some(out.join("/"))
}

fn resolve_js(file: &str, spec: &str, ms: &BTreeMap<String, Module>) -> Resolved {
    if !(spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == "..") {
        return if tsconfig::looks_like_alias(spec) {
            Resolved::Abstain("path alias")
        } else {
            Resolved::External
        };
    }
    let dir = file.rsplit_once('/').map_or("", |(d, _)| d);
    let Some(target) = normalize(&format!("{dir}/{spec}")) else {
        return Resolved::Abstain("relative import above the repository");
    };
    // `./m.js` may name `m.ts` (TypeScript's ESM convention).
    let stem = target
        .rsplit_once('.')
        .filter(|(_, e)| JS_EXTS.contains(e))
        .map_or(target.as_str(), |(s, _)| s);
    let index = if target.is_empty() {
        "index".to_string()
    } else {
        format!("{target}/index")
    };
    for cand in [stem.to_string(), index] {
        if ms.contains_key(&cand) {
            return Resolved::Module(cand);
        }
    }
    Resolved::Abstain("unresolved relative import")
}

fn resolve_java(
    imp: &Import,
    input: &IndexInput<'_>,
    ms: &BTreeMap<String, Module>,
    t: &Tables,
) -> Resolved {
    let spec = imp.spec.as_str();
    match &imp.kind {
        // `import p.*`: the classes of package p that the file names.
        ImportKind::Module if imp.local == "*" => {
            if t.java.0.contains_key(spec) {
                let used = t.java.named(spec, [&input.symbols.references]);
                Resolved::Modules(used.into_iter().map(|(id, _)| id.to_string()).collect())
            } else {
                java_external_or_abstain(spec, t)
            }
        }
        _ => {
            // A nested class (`p.Outer.Inner`) lives in its outer class's
            // file, whose definitions include the nested class's methods.
            let mut cur = spec;
            loop {
                if ms.contains_key(cur) {
                    return Resolved::Module(cur.to_string());
                }
                match cur.rsplit_once('.') {
                    Some((outer, last))
                        if last.starts_with(|c: char| c.is_ascii_uppercase())
                            && outer.rsplit('.').next().is_some_and(|o| {
                                o.starts_with(|c: char| c.is_ascii_uppercase())
                            }) =>
                    {
                        cur = outer
                    }
                    _ => break,
                }
            }
            java_external_or_abstain(spec, t)
        }
    }
}

fn java_external_or_abstain(spec: &str, t: &Tables) -> Resolved {
    // A class of one of the repository's own packages (or a package under
    // one) that is not there (generated code): abstain. Anything else is a
    // library.
    let pkg = spec.rsplit_once('.').map_or("", |(p, _)| p);
    if t.java.encloses(pkg) {
        Resolved::Abstain("unresolved repository class")
    } else {
        Resolved::External
    }
}

fn resolve_kotlin(imp: &Import, input: &IndexInput<'_>, t: &Tables) -> Resolved {
    let spec = imp.spec.as_str();
    if imp.kind == ImportKind::Star {
        return if t.kotlin.0.contains_key(spec) {
            Resolved::Stars(t.kotlin_files(spec, input))
        } else if t.kotlin.encloses(spec) {
            Resolved::Abstain("unresolved repository package")
        } else {
            Resolved::External
        };
    }
    // `p.Outer.Inner` is declared in Outer's file.
    let mut cur = spec;
    while let Some((pkg, name)) = cur.rsplit_once('.') {
        if let Some(found) = t.kotlin.declaring(pkg, name) {
            return found;
        }
        if capitalized(pkg.rsplit('.').next().unwrap_or(pkg)) {
            cur = pkg;
            continue;
        }
        break;
    }
    let pkg = spec.rsplit_once('.').map_or("", |(p, _)| p);
    if t.kotlin.encloses(pkg) {
        Resolved::Abstain("unresolved repository package")
    } else {
        Resolved::External
    }
}

fn resolve_csharp(imp: &Import, t: &Tables) -> Resolved {
    let spec = imp.spec.as_str();
    // `using N;`: a namespace.
    if imp.kind == ImportKind::Module && imp.local == "*" {
        // Or one of the repository's that only holds others.
        let prefix = format!("{spec}.");
        let inner = t.csharp.0.range(prefix.clone()..).next();
        return if t.csharp.0.contains_key(spec)
            || inner.is_some_and(|(k, _)| k.starts_with(&prefix))
        {
            Resolved::Types(spec.to_string())
        } else {
            Resolved::External
        };
    }
    // An alias or `using static`: a type.
    let Some((ns, name)) = spec.rsplit_once('.') else {
        return Resolved::External;
    };
    let r = match t.csharp.declaring(ns, name) {
        Some(found) => found,
        None if t.csharp.encloses(ns) => Resolved::Abstain("unresolved repository namespace"),
        None => Resolved::External,
    };
    match (r, &imp.kind) {
        (Resolved::Module(id), ImportKind::Star) => Resolved::Stars(vec![id]),
        (r, _) => r,
    }
}

fn resolve_ruby(file: &str, spec: &str, ms: &BTreeMap<String, Module>, t: &Tables) -> Resolved {
    let with_ext = |p: &str| {
        if p.ends_with(".rb") {
            p.to_string()
        } else {
            format!("{p}.rb")
        }
    };
    if let Some(rel) = spec.strip_prefix("./") {
        let dir = file.rsplit_once('/').map_or("", |(d, _)| d);
        let joined = if dir.is_empty() {
            with_ext(rel)
        } else {
            format!("{dir}/{}", with_ext(rel))
        };
        return match normalize(&joined) {
            Some(id) if ms.contains_key(&id) => Resolved::Stars(vec![id]),
            _ => Resolved::Abstain("unresolved require_relative"),
        };
    }
    // `require "a/b"`: a file on the load path, which is `lib/` (or the
    // repository root) in the repository's own code.
    let target = with_ext(spec);
    let suffix = format!("/{target}");
    let name = target.rsplit('/').next().unwrap_or(&target);
    let hits: Vec<&String> = (t.rb_files.get(name).into_iter().flatten())
        .filter(|id| **id == target || id.ends_with(&suffix))
        .collect();
    let lib: Vec<&&String> = hits
        .iter()
        .filter(|id| ***id == format!("lib/{target}") || id.ends_with(&format!("/lib/{target}")))
        .collect();
    match (hits.as_slice(), lib.as_slice()) {
        ([], _) => Resolved::External,
        ([one], _) => Resolved::Stars(vec![(*one).clone()]),
        (_, [one]) => Resolved::Stars(vec![(**one).clone()]),
        _ => Resolved::Abstain("ambiguous require"),
    }
}

/// Kotlin, C#, Ruby: the names a file uses that resolve, unambiguously,
/// to declarations of the repository's production code, and the files
/// declaring them. A name that a test file also declares where the file
/// can see it, or that the file declares or binds itself, is abstained on.
fn production_names(
    input: &IndexInput<'_>,
    fam: &str,
    out: &[(String, ImportKind, Vec<String>)],
    ms: &BTreeMap<String, Module>,
    t: &Tables,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut seen: BTreeMap<String, (BTreeSet<String>, bool)> = BTreeMap::new();
    if !matches!(fam, "kotlin" | "csharp" | "ruby") {
        return Default::default();
    }
    let mut note = |name: &str, id: &str| {
        if let Some(m) = ms.get(id) {
            let e = seen.entry(name.to_string()).or_default();
            if m.test {
                e.1 = true;
            } else {
                e.0.insert(id.to_string());
            }
        }
    };
    let refs = &input.symbols.references;
    for (local, kind, ids) in out {
        match kind {
            ImportKind::Module | ImportKind::Name(_) if local != "*" => {
                for id in ids {
                    note(local, id);
                }
            }
            // Ruby's required files are not where its constants come from
            // (any loaded file can declare them); see below.
            ImportKind::Star if fam != "ruby" => {
                for id in ids {
                    let Some(m) = ms.get(id) else { continue };
                    for name in m.types.iter().chain(m.defs.keys()) {
                        if refs.contains(name) {
                            note(name, id);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if fam == "ruby" {
        // Constants are global once loaded (and autoloaded in Rails).
        for r in refs {
            if let Some((prod, test)) = t.rb_constants.get(r) {
                let e = seen.entry(r.clone()).or_default();
                e.0.extend(prod.iter().filter(|id| *id != input.rel_path).cloned());
                e.1 |= *test;
            }
        }
    }
    let mut names = BTreeSet::new();
    let mut deps = BTreeSet::new();
    for (name, (ids, test)) in seen {
        if test
            || ids.is_empty()
            || input.symbols.defined.contains(&name)
            || input.symbols.types.contains(&name)
            || input.symbols.rebound.contains(&name)
        {
            continue;
        }
        deps.extend(ids);
        names.insert(name);
    }
    (names, deps)
}

/// Go: for a file with examples, the packages of the repository that it
/// imports and the functions of its own package outside of test files, and
/// with a `?` what it imports that may be one.
fn go_examples_code(
    input: &IndexInput<'_>,
    out: &[(String, ImportKind, Vec<String>)],
    open: &[&String],
    ms: &BTreeMap<String, Module>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let defined = &input.symbols.defined;
    if !defined.iter().any(|n| n.starts_with("Example")) {
        return names;
    }
    let functions = |id: &str| ms.get(id).into_iter().flat_map(|m| m.defs.keys().cloned());
    let package = input.symbols.package.as_deref().unwrap_or_default();
    if !package.ends_with("_test") {
        let dir = input.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
        names.extend(functions(dir));
    }
    for (local, kind, ids) in out {
        match kind {
            ImportKind::Star => names.extend(ids.iter().flat_map(|id| functions(id))),
            _ => _ = names.insert(local.clone()),
        }
    }
    names.extend(open.iter().map(|local| format!("?{local}")));
    names
}

/// How a workspace package's entry point is declared.
enum JsEntry {
    /// `exports` (a string, or `"."` mapped to a string) or `main`.
    Path(String),
    /// Neither: `index`.
    Index,
    /// Conditional or pattern `exports`: not followed.
    Complex,
}

/// The JavaScript packages of this repository (npm, yarn and pnpm
/// workspaces, or any `package.json` above an indexed file), by name, so
/// `import { add } from '@acme/calc'` resolves to the package's entry
/// instead of being taken for an outside dependency.
#[derive(Default)]
struct JsPackages {
    /// name → (directory, entry); `None` when two packages share it.
    by_name: BTreeMap<String, Option<(String, JsEntry)>>,
}

fn js_bare(spec: &str) -> bool {
    !(spec.starts_with('.') || spec.starts_with('/') || spec.contains(':'))
}

impl JsPackages {
    /// Reads the `package.json` of every directory above an indexed
    /// JavaScript file (through `probes`), when some file imports a bare
    /// specifier.
    fn build(inputs: &[IndexInput<'_>], probes: &cache::Probes) -> Self {
        let mut out = JsPackages::default();
        let js: Vec<&IndexInput<'_>> = inputs
            .iter()
            .filter(|i| family(i.language) == Some("javascript"))
            .collect();
        if !js
            .iter()
            .any(|i| i.symbols.imports.iter().any(|imp| js_bare(&imp.spec)))
        {
            return out;
        }
        let mut dirs: BTreeMap<String, std::path::PathBuf> = BTreeMap::new();
        for input in js {
            let parts: Vec<&str> = input.rel_path.split('/').collect();
            let Some(root) = input.abs_path.ancestors().nth(parts.len()) else {
                continue;
            };
            for k in 0..parts.len() {
                let rel = parts[..k].join("/");
                if parts[..k].contains(&"node_modules") {
                    break;
                }
                dirs.entry(rel.clone()).or_insert_with(|| root.join(&rel));
            }
        }
        for (rel, abs) in dirs {
            let Some(text) = probes.read(&abs.join("package.json")) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let Some(name) = v.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let entry = match v.get("exports") {
                Some(serde_json::Value::String(p)) => JsEntry::Path(p.clone()),
                Some(serde_json::Value::Object(o)) => match o.get(".") {
                    Some(serde_json::Value::String(p)) if o.len() == 1 => JsEntry::Path(p.clone()),
                    _ => JsEntry::Complex,
                },
                Some(_) => JsEntry::Complex,
                None => match v.get("main").and_then(|m| m.as_str()) {
                    Some(p) => JsEntry::Path(p.to_string()),
                    None => JsEntry::Index,
                },
            };
            match out.by_name.entry(name.to_string()) {
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(Some((rel, entry)));
                }
                std::collections::btree_map::Entry::Occupied(mut e) => {
                    e.insert(None);
                }
            }
        }
        out
    }

    /// A bare specifier naming a package of this repository: its module,
    /// or an abstention when that cannot be told. `None`: not ours.
    fn resolve(&self, spec: &str, ms: &BTreeMap<String, Module>) -> Option<Resolved> {
        let (name, pkg) = self
            .by_name
            .iter()
            .filter(|(n, _)| {
                spec == n.as_str()
                    || spec
                        .strip_prefix(n.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            })
            .max_by_key(|(n, _)| n.len())?;
        let Some((dir, entry)) = pkg else {
            return Some(Resolved::Abstain(
                "two packages of this repository share the name",
            ));
        };
        let target = match (&spec[name.len()..], entry) {
            ("", JsEntry::Path(p)) => normalize(&format!("{dir}/{p}")),
            ("", JsEntry::Index) => normalize(&format!("{dir}/index")),
            ("", JsEntry::Complex) => None,
            // A subpath: the file under the package, unless `exports`
            // remaps it.
            (sub, JsEntry::Path(_) | JsEntry::Index) => normalize(&format!("{dir}{sub}")),
            (_, JsEntry::Complex) => None,
        };
        Some(target.and_then(|t| tsconfig::module_at(&t, ms)).map_or(
            Resolved::Abstain("unresolved package of this repository"),
            Resolved::Module,
        ))
    }
}

/// Go module paths, read from the `go.mod` files above each Go file.
#[derive(Default)]
struct GoModules {
    cache: std::sync::Mutex<BTreeMap<std::path::PathBuf, Option<(String, String)>>>,
    /// Every module path of the repository's `go.mod` files governing a
    /// Go file → the directories that declare it.
    all: std::sync::Mutex<BTreeMap<String, BTreeSet<String>>>,
}

impl GoModules {
    /// Reads the `go.mod` governing every Go file of `inputs`, so an
    /// import of another module of the repository is known as ours.
    fn index_all(&self, inputs: &[IndexInput<'_>], probes: &cache::Probes) {
        let mut all: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for input in inputs.iter().filter(|i| family(i.language) == Some("go")) {
            if let Some((m, base)) = self.module_of(input, probes) {
                all.entry(m).or_default().insert(base);
            }
        }
        if let Ok(mut a) = self.all.lock() {
            *a = all;
        }
    }

    /// The `(module path, repository-relative directory)` of the `go.mod`
    /// governing `input`.
    fn module_of(
        &self,
        input: &IndexInput<'_>,
        probes: &cache::Probes,
    ) -> Option<(String, String)> {
        let depth = input.rel_path.matches('/').count();
        let mut dir = input.abs_path.parent()?.to_path_buf();
        let mut rel: Vec<&str> = input.rel_path.split('/').collect();
        rel.pop();
        for _ in 0..=depth {
            if let Some(hit) = self.cache.lock().ok()?.get(&dir).cloned() {
                if hit.is_some() {
                    return hit;
                }
            } else {
                let found = probes
                    .read(&dir.join("go.mod"))
                    .and_then(|text| {
                        text.lines().find_map(|l| {
                            l.trim()
                                .strip_prefix("module")
                                .filter(|r| r.starts_with(char::is_whitespace))
                                .map(|r| unquote(r.trim()))
                        })
                    })
                    .map(|m| (m, rel.join("/")));
                self.cache.lock().ok()?.insert(dir.clone(), found.clone());
                if found.is_some() {
                    return found;
                }
            }
            dir = dir.parent()?.to_path_buf();
            rel.pop();
        }
        None
    }

    fn resolve(
        &self,
        input: &IndexInput<'_>,
        spec: &str,
        ms: &BTreeMap<String, Module>,
        probes: &cache::Probes,
    ) -> Resolved {
        let own = self.module_of(input, probes);
        fn under_module<'a>(spec: &'a str, module: &str) -> Option<&'a str> {
            if spec == module {
                Some("")
            } else {
                spec.strip_prefix(module)?.strip_prefix('/')
            }
        }
        let under = |module: &str| under_module(spec, module);
        // The file's own module, else the longest other module of this
        // repository the path is under (a `go.work` workspace, a
        // `replace` directive): a package of it is resolved, never taken
        // for an outside dependency.
        let found = own
            .as_ref()
            .and_then(|(m, b)| Some((under(m)?, b.clone())))
            .map(Ok)
            .or_else(|| {
                let all = self.all.lock().ok()?;
                let (m, bases) = all
                    .iter()
                    .filter(|(m, _)| under(m).is_some())
                    .max_by_key(|(m, _)| m.len())?;
                Some(match bases.len() {
                    1 => Ok((under(m)?, bases.iter().next()?.clone())),
                    _ => Err(()),
                })
            });
        let (rest, base) = match found {
            None => return Resolved::External,
            Some(Err(())) => return Resolved::Abstain("module path of two go.mod files"),
            Some(Ok(x)) => x,
        };
        let dir = [base.as_str(), rest]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("/");
        if ms.contains_key(&dir) {
            Resolved::Module(dir)
        } else {
            Resolved::Abstain("unresolved package of this module")
        }
    }
}

/// Schema version of [`IndexReport`] and [`ImpactReport`].
pub const INDEX_REPORT_SCHEMA: &str = "1.0";

/// `codeproof index`: how much of the repository the index resolves.
#[derive(Debug, Clone, Serialize)]
pub struct IndexReport {
    pub schema_version: String,
    pub languages: BTreeMap<String, LanguageStats>,
    pub abstentions: Vec<Abstention>,
}

/// Builds the index of `root` and reports its coverage.
pub fn index_report(
    root: &Path,
    config: &crate::config::CodeProofConfig,
    jobs: usize,
) -> anyhow::Result<IndexReport> {
    let files = crate::analyzer::collect_source_files(root, config)?;
    let packages = crate::analyzer::with_large_stack(|| {
        crate::analyzer::PackageIndex::build_cached(&files, jobs, None)
    });
    let ix = packages.symbol_index();
    Ok(IndexReport {
        schema_version: INDEX_REPORT_SCHEMA.to_string(),
        languages: ix
            .stats
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
        abstentions: ix.abstentions.clone(),
    })
}

/// How many abstentions a terminal report lists.
pub const ABSTENTIONS_SHOWN: usize = 50;

/// Renders an [`IndexReport`] as a table.
pub fn render_index(report: &IndexReport) -> String {
    let mut out = String::from("Symbol index\n\n");
    out.push_str("| Language | Files | Modules | Definitions | Imports | Resolved | External | Abstained | Assert | No assert | Unknown |\n");
    out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    for (lang, s) in &report.languages {
        out.push_str(&format!(
            "| {lang} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            s.files,
            s.modules,
            s.definitions,
            s.imports,
            s.resolved,
            s.external,
            s.abstained,
            s.asserting,
            s.not_asserting,
            s.unknown
        ));
    }
    out.push_str("\nRust: macros are not expanded; `impact` still selects every test when a Rust file changes, because paths written without a `use` are not tracked.\n");
    if !report.abstentions.is_empty() {
        out.push_str(&format!(
            "\nAbstained on {} import(s): nothing was credited or shadowed through them.\n",
            report.abstentions.len()
        ));
        let mut by_reason: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &report.abstentions {
            *by_reason.entry(a.reason.as_str()).or_default() += 1;
        }
        for (r, n) in by_reason {
            out.push_str(&format!("- {r}: {n}\n"));
        }
        out.push('\n');
        for a in report.abstentions.iter().take(ABSTENTIONS_SHOWN) {
            out.push_str(&format!(
                "  {}:{}  {}  ({})\n",
                crate::term::sanitize(&a.file),
                a.line,
                a.import,
                a.reason
            ));
        }
        if report.abstentions.len() > ABSTENTIONS_SHOWN {
            out.push_str(&format!(
                "  … and {} more (--format json lists all)\n",
                report.abstentions.len() - ABSTENTIONS_SHOWN
            ));
        }
    }
    out
}

/// A test file a change can affect, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelectedTest {
    pub file: String,
    pub reason: String,
}

/// `codeproof impact`: the test files a change can affect.
#[derive(Debug, Clone, Serialize)]
pub struct ImpactReport {
    pub schema_version: String,
    pub base: String,
    pub changed_files: Vec<String>,
    pub selected: Vec<SelectedTest>,
    pub test_files: usize,
    /// True when the selection is every test file (a change the index
    /// cannot scope).
    pub everything: bool,
}

fn is_inert_document(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("docs/")
        || [".md", ".rst", ".txt", ".adoc"]
            .iter()
            .any(|e| name.ends_with(e))
        || matches!(
            name,
            "license" | "licence" | "notice" | "authors" | ".gitignore"
        )
}

/// Selects the test files `base..worktree` can affect. Conservative:
/// whatever the index cannot scope selects more, never less.
///
/// A test file is selected when it changed; when it imports, directly or
/// transitively, a changed file; when it shares helpers with a changed
/// file (same package scope); when one of its own imports was abstained
/// on; or, for every test file, when the change touches a Rust file or a
/// non-source file other than documentation.
pub fn impact_report(
    root: &Path,
    config: &crate::config::CodeProofConfig,
    base: &str,
    jobs: usize,
) -> anyhow::Result<ImpactReport> {
    let changed = crate::git_diff::changed_files(root, base)?;
    let files = crate::analyzer::collect_source_files(root, config)?;
    let packages = crate::analyzer::with_large_stack(|| {
        crate::analyzer::PackageIndex::build_cached(&files, jobs, None)
    });
    let ix = packages.symbol_index();
    let (selected, everything, tests) = select_tests(&files, ix, &changed);
    Ok(ImpactReport {
        schema_version: INDEX_REPORT_SCHEMA.to_string(),
        base: crate::term::sanitize(base),
        changed_files: changed.iter().map(|c| crate::term::sanitize(c)).collect(),
        selected: selected
            .into_iter()
            .map(|(file, reason)| SelectedTest {
                file: crate::term::sanitize(&file),
                reason,
            })
            .collect(),
        test_files: tests,
        everything: everything.is_some(),
    })
}

/// The test files `changed` can affect, each with its reason; the reason
/// every test is selected, if the change cannot be scoped; and the number
/// of test files (see [`impact_report`]).
pub fn select_tests(
    files: &[crate::analyzer::ScannedFile],
    ix: &SymbolIndex,
    changed: &[String],
) -> (BTreeMap<String, String>, Option<String>, usize) {
    use crate::dataflow::helpers::package_scope;
    let is_test = |f: &crate::analyzer::ScannedFile| Language::is_test_file(Path::new(&f.rel_path));
    let tests: Vec<&crate::analyzer::ScannedFile> = files.iter().filter(|f| is_test(f)).collect();
    let source: BTreeMap<&str, &crate::analyzer::ScannedFile> =
        files.iter().map(|f| (f.rel_path.as_str(), f)).collect();
    let mut selected: BTreeMap<String, String> = BTreeMap::new();
    let mut everything: Option<String> = None;
    for c in changed {
        match source.get(c.as_str()) {
            Some(f) if f.language == Language::Rust => {
                everything.get_or_insert(format!(
                    "{c} changed (Rust paths and macros are not tracked)"
                ));
            }
            Some(_) => {}
            None if is_inert_document(c) => {}
            // A deleted source file, or a build file, config or fixture:
            // what depends on it is unknown.
            None => {
                everything.get_or_insert(format!("{c} changed (not indexed source)"));
            }
        }
    }
    if let Some(reason) = &everything {
        for t in &tests {
            selected.insert(t.rel_path.clone(), reason.clone());
        }
    } else {
        let changed_set: BTreeSet<String> = changed
            .iter()
            .filter(|c| source.contains_key(c.as_str()))
            .cloned()
            .collect();
        let importers = ix.importers(&changed_set);
        // A file that, directly or through what it imports, has an import
        // that could not be resolved: it may depend on anything.
        let abstained_files: BTreeSet<String> =
            ix.abstentions.iter().map(|a| a.file.clone()).collect();
        let mut abstained: BTreeSet<String> = ix.importers(&abstained_files).into_keys().collect();
        abstained.extend(abstained_files);
        // A changed `conftest.py` provides fixtures to every test below it.
        let conftest_dirs: Vec<(String, &str)> = changed_set
            .iter()
            .filter(|c| c.rsplit('/').next() == Some("conftest.py"))
            .map(|c| {
                (
                    c.rsplit_once('/')
                        .map_or(String::new(), |(d, _)| format!("{d}/")),
                    c.as_str(),
                )
            })
            .collect();
        let changed_scopes: BTreeMap<String, &str> = changed_set
            .iter()
            .filter_map(|c| {
                let f = source.get(c.as_str())?;
                let (scope, _) = package_scope(f.language, &f.rel_path)?;
                Some((scope, c.as_str()))
            })
            .collect();
        for t in &tests {
            let reason = if changed_set.contains(&t.rel_path) {
                Some("changed".to_string())
            } else if let Some(origin) = importers.get(&t.rel_path) {
                Some(format!("imports {}", crate::term::sanitize(origin)))
            } else if let Some(c) = package_scope(t.language, &t.rel_path)
                .and_then(|(scope, _)| changed_scopes.get(&scope).copied())
            {
                Some(format!(
                    "shares a package with {}",
                    crate::term::sanitize(c)
                ))
            } else if t.language == Language::Go
                && changed_set.iter().any(|c| {
                    c.ends_with(".go")
                        && c.rsplit_once('/').map(|(d, _)| d)
                            == t.rel_path.rsplit_once('/').map(|(d, _)| d)
                })
            {
                Some("same Go package as a changed file".to_string())
            } else if let Some((_, c)) = conftest_dirs
                .iter()
                .find(|(d, _)| t.language == Language::Python && t.rel_path.starts_with(d.as_str()))
            {
                Some(format!("uses fixtures of {}", crate::term::sanitize(c)))
            } else if abstained.contains(&t.rel_path)
                && changed_set.iter().any(|c| {
                    source
                        .get(c.as_str())
                        .is_some_and(|f| family(f.language) == family(t.language))
                })
            {
                Some("an import it depends on could not be resolved".to_string())
            } else {
                None
            };
            if let Some(r) = reason {
                selected.insert(t.rel_path.clone(), r);
            }
        }
    }
    (selected, everything, tests.len())
}

/// Renders an [`ImpactReport`].
pub fn render_impact(report: &ImpactReport) -> String {
    let mut out = format!(
        "Test impact against {}: {} changed file(s), {} of {} test file(s) selected{}\n\n",
        report.base,
        report.changed_files.len(),
        report.selected.len(),
        report.test_files,
        if report.everything { " (all)" } else { "" }
    );
    for t in &report.selected {
        out.push_str(&format!("  {}  ({})\n", t.file, t.reason));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_handles_dots_and_escapes() {
        assert_eq!(normalize("a/./b/../c").as_deref(), Some("a/c"));
        assert_eq!(normalize("../x"), None);
    }
}
