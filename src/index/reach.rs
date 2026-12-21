//! Which changed functions a test reaches, for `--diff` mutation (v0.37).
//!
//! `impact` selects the test files a change can affect (through resolved
//! imports, shared package scopes, abstentions, or everything when the
//! change cannot be scoped). A mutant on a changed line is then tested only
//! when the function it sits in is reached from those tests:
//!
//! - the seeds are every identifier of the selected test files, of the
//!   inline test code of other files (Rust `#[test]` functions and
//!   `#[cfg(test)]` modules), and of the top level of every file those
//!   tests import, directly or transitively;
//! - a function whose name is among the reached identifiers is reached,
//!   and its body's identifiers, and its file's top level, are reached in
//!   turn, to a fixpoint;
//! - entry points that run without their name being written (below) are
//!   reached from the start, so a test that runs the program (`main`) or
//!   a framework callback reaches what they call.
//!
//! Names stand for any function so named, in any file, and identifiers are
//! read from the raw text (strings and comments included), so the closure
//! over-approximates what a test can call. A function that may be invoked
//! without its name being written is always in scope: an operator or
//! formatting trait method, a dunder or protocol method, a constructor, a
//! decorated, annotated or attributed function (a route handler, a
//! framework callback), a method a trait, interface or superclass
//! dispatches to (every method of a Rust `impl Trait for T`, every Go
//! method, every method of a class or object with a supertype, Kotlin
//! `operator` and `override` and C# `override` functions, methods of a
//! JavaScript object literal), a Ruby operator, setter or bang method, a
//! JavaScript default export, and every function of a Python, Ruby or
//! JavaScript file that calls by a computed name (`getattr(obj, name)`,
//! `send(name)`, `obj[name]()`). So is code outside any named function,
//! and so is a whole changed file that `impact` selects no test for while
//! some import of the repository could not be resolved (a test may reach
//! it through that import). Only a mutant that sits in a function no test
//! names is skipped, and every skip is reported.

use crate::analyzer::ScannedFile;
use crate::git_diff::DiffScope;
use crate::language::Language;
use crate::model::Mutant;
use crate::walk::Links;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

/// A named function's span in its file.
#[derive(Debug, Clone)]
struct FnSpan {
    name: String,
    start_line: usize,
    end_line: usize,
    start_byte: usize,
    end_byte: usize,
    /// Invoked without its name being written (see the module docs).
    implicit: bool,
    /// Top-level: not nested in another named function.
    top: bool,
}

/// Why a mutant is out of scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfScope {
    pub function: Option<String>,
    pub reason: String,
}

/// The reach of the tests a diff can affect.
#[derive(Debug, Default)]
pub struct DiffReach {
    /// Changed file → the reached identifiers of the tests that `impact`
    /// selects for it (`None`: no test selected).
    reached: BTreeMap<String, Option<BTreeSet<String>>>,
    /// File → its named functions.
    spans: BTreeMap<String, Vec<FnSpan>>,
    /// Why every test is selected, if so.
    pub everything: Option<String>,
}

/// Names a language runtime calls without the name being written.
const IMPLICIT: &[&str] = &[
    // Rust traits invoked by operators, formatting, iteration, `?`, drops.
    "fmt",
    "drop",
    "deref",
    "deref_mut",
    "next",
    "next_back",
    "size_hint",
    "from",
    "try_from",
    "from_str",
    "from_iter",
    "into_iter",
    "extend",
    "eq",
    "ne",
    "partial_cmp",
    "cmp",
    "lt",
    "le",
    "gt",
    "ge",
    "hash",
    "clone",
    "clone_from",
    "default",
    "index",
    "index_mut",
    "add",
    "sub",
    "mul",
    "div",
    "rem",
    "neg",
    "not",
    "bitand",
    "bitor",
    "bitxor",
    "shl",
    "shr",
    "add_assign",
    "sub_assign",
    "mul_assign",
    "div_assign",
    "rem_assign",
    "as_ref",
    "as_mut",
    "borrow",
    "borrow_mut",
    "poll",
    "serialize",
    "deserialize",
    // Entry points (Rust, Go, C), and Go's package initialisers.
    "main",
    "init",
    // Java, Kotlin, C#.
    "toString",
    "equals",
    "hashCode",
    "compareTo",
    "close",
    "run",
    "call",
    "iterator",
    "hasNext",
    "invoke",
    "ToString",
    "Equals",
    "GetHashCode",
    "CompareTo",
    "Dispose",
    "DisposeAsync",
    "GetEnumerator",
    "MoveNext",
    "Main",
    // JavaScript.
    "constructor",
    "valueOf",
    "toJSON",
    "then",
    // Ruby.
    "initialize",
    "to_s",
    "to_str",
    "inspect",
    "each",
    "method_missing",
    "respond_to_missing?",
    "<=>",
    "==",
];

/// Python protocol methods a library calls by convention (file-like
/// objects, mappings unpacked with `**`, `unittest` fixtures).
const PY_IMPLICIT: &[&str] = &[
    "keys",
    "read",
    "readline",
    "readlines",
    "write",
    "writelines",
    "flush",
    "fileno",
    "close",
    "seek",
    "tell",
    "setUp",
    "tearDown",
    "setUpClass",
    "tearDownClass",
    "asyncSetUp",
    "asyncTearDown",
    "setUpModule",
    "tearDownModule",
];

/// Ruby protocol methods the runtime or the core library calls: implicit
/// conversions, comparison, iteration, `case`, marshalling.
const RB_IMPLICIT: &[&str] = &[
    "to_a",
    "to_ary",
    "to_h",
    "to_hash",
    "to_i",
    "to_int",
    "to_f",
    "to_r",
    "to_c",
    "to_sym",
    "to_proc",
    "to_io",
    "to_path",
    "to_json",
    "as_json",
    "to_param",
    "coerce",
    "hash",
    "eql?",
    "equal?",
    "succ",
    "call",
    "size",
    "length",
    "respond_to?",
    "initialize_copy",
    "initialize_dup",
    "initialize_clone",
    "marshal_dump",
    "marshal_load",
    "_dump",
    "_load",
    "included",
    "extended",
    "inherited",
    "prepended",
    "method_added",
];

fn implicit_name(name: &str, language: Language) -> bool {
    (name.starts_with("__") && name.ends_with("__"))
        || name.starts_with('[')
        || name
            .strip_prefix("component")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        || IMPLICIT.contains(&name)
        || (language == Language::Python && PY_IMPLICIT.contains(&name))
        || (language == Language::Ruby && (RB_IMPLICIT.contains(&name) || !plain_ruby_name(name)))
}

/// A Ruby method name a call writes as itself (`total`, `empty?`). An
/// operator (`+`, `<<`, `===`), a setter (`total=`, called as
/// `x.total = v`) or a bang method (`save!`, which the identifier split
/// cuts at the `!`) is not.
fn plain_ruby_name(name: &str) -> bool {
    let body = name.strip_suffix('?').unwrap_or(name);
    !body.is_empty()
        && !body.starts_with(|c: char| c.is_ascii_digit())
        && body.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Type declarations whose methods [`dispatched`] looks at.
const TYPE_KINDS: &[&str] = &[
    "class_declaration",
    "abstract_class_declaration",
    "class_definition",
    "class",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
    "record_struct_declaration",
    "struct_declaration",
    "object_declaration",
    "companion_object",
];

/// A method that code other than the caller's own dispatches to without
/// writing its name: an implementation of a trait, an interface or a
/// superclass method (a Rust `impl Trait for T`, any Go method, which an
/// interface value may call, a method of a class with a supertype or of an
/// anonymous class), an operator or override (Kotlin `operator` and
/// `override`, C# `override`), a method of a JavaScript object literal
/// (handed to a framework), or a JavaScript default export, which an
/// importer calls under a name of its own.
fn dispatched<'t>(n: Node<'t>, fam: &Links<'t>, language: Language, source: &str) -> bool {
    match language {
        Language::Go => return n.kind() == "method_declaration",
        Language::Rust => {
            return fam
                .nearest(crate::walk::fact::RUST_IMPL_FN_OR_CLOSURE, n, |x| {
                    matches!(
                        x.kind(),
                        "impl_item" | "function_item" | "closure_expression" | "source_file"
                    )
                })
                .is_some_and(|x| {
                    x.kind() == "impl_item" && x.child_by_field_name("trait").is_some()
                });
        }
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            let parent = fam.parent(n);
            if n.kind() == "method_definition" && parent.is_some_and(|p| p.kind() == "object") {
                return true;
            }
            // `export default function compute`, imported as `calc`.
            let mut up = parent;
            while let Some(x) = up.filter(|x| {
                matches!(
                    x.kind(),
                    "export_statement" | "lexical_declaration" | "variable_declaration"
                )
            }) {
                if x.kind() == "export_statement" {
                    let mut w = x.walk();
                    if x.children(&mut w).any(|c| c.kind() == "default") {
                        return true;
                    }
                }
                up = fam.parent(x);
            }
        }
        Language::Kotlin | Language::CSharp => {
            let mut w = n.walk();
            let modified = n.children(&mut w).any(|c| {
                matches!(c.kind(), "modifiers" | "modifier") && {
                    let t = crate::analyzer::node_text(c, source);
                    tokens(t).any(|t| matches!(t, "override" | "operator"))
                }
            });
            if modified {
                return true;
            }
        }
        _ => {}
    }
    // The nearest function, anonymous object or type decides.
    let owner = fam.nearest(crate::walk::fact::REACH_OWNER, n, |x| {
        function_name(x, language, source).is_some()
            || matches!(x.kind(), "object_creation_expression" | "object_literal")
            || TYPE_KINDS.contains(&x.kind())
    });
    if let Some(x) = owner {
        if function_name(x, language, source).is_some() {
            return false;
        }
        match x.kind() {
            // Anonymous classes (Java `new T() { .. }`, Kotlin `object : T`).
            "object_creation_expression" | "object_literal" => return true,
            k if TYPE_KINDS.contains(&k) => {
                if language == Language::Python {
                    return x.child_by_field_name("superclasses").is_some_and(|s| {
                        let mut w = s.walk();
                        s.named_children(&mut w)
                            .any(|c| crate::analyzer::node_text(c, source).trim() != "object")
                    });
                }
                if x.child_by_field_name("superclass").is_some() {
                    return true;
                }
                let mut w = x.walk();
                return x.children(&mut w).any(|c| {
                    matches!(
                        c.kind(),
                        "superclass"
                            | "super_interfaces"
                            | "extends_interfaces"
                            | "base_list"
                            | "delegation_specifiers"
                            | "delegation_specifier"
                            | "class_heritage"
                    )
                });
            }
            _ => {}
        }
    }
    false
}

/// True when the file calls a method or function by a name computed at
/// run time (Python `getattr(obj, "do_" + cmd)`, `globals()[name]`; Ruby
/// `send(name)`; JavaScript `obj[name]()`): any of its functions may be
/// the one called, so all of them are in scope.
fn dynamic_dispatch<'t>(root: Node<'t>, fam: &Links<'t>, language: Language, source: &str) -> bool {
    let literal = |n: Node<'_>| -> bool {
        match n.kind() {
            "string" => {
                let mut w = n.walk();
                !n.named_children(&mut w)
                    .any(|c| c.kind() == "interpolation" || c.kind() == "template_substitution")
            }
            "simple_symbol" | "number" | "integer" | "string_fragment" => true,
            "template_string" => {
                let mut w = n.walk();
                !n.named_children(&mut w)
                    .any(|c| c.kind() == "template_substitution")
            }
            _ => false,
        }
    };
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let hit = match (language, n.kind()) {
            (Language::Python, "call") => {
                let f = n
                    .child_by_field_name("function")
                    .map(|f| crate::analyzer::node_text(f, source).trim());
                let args = n.child_by_field_name("arguments");
                match f {
                    Some("getattr" | "operator.methodcaller" | "methodcaller") => {
                        let skip = usize::from(f == Some("getattr"));
                        args.and_then(|a| a.named_child(skip))
                            .is_some_and(|a| !literal(a))
                    }
                    _ => false,
                }
            }
            (Language::Python, "subscript") => n.child_by_field_name("value").is_some_and(|v| {
                let t = crate::analyzer::node_text(v, source).trim();
                matches!(t, "globals()" | "locals()" | "vars()") || t.ends_with("__dict__")
            }),
            (Language::Ruby, "call") => {
                let m = n
                    .child_by_field_name("method")
                    .map(|m| crate::analyzer::node_text(m, source).trim());
                matches!(
                    m,
                    Some(
                        "send"
                            | "public_send"
                            | "__send__"
                            | "method"
                            | "public_method"
                            | "instance_method"
                            | "try"
                    )
                ) && n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                    .is_some_and(|a| !literal(a))
            }
            (
                Language::JavaScript | Language::TypeScript | Language::Tsx,
                "subscript_expression",
            ) => {
                let called = fam.parent(n).is_some_and(|p| match p.kind() {
                    "call_expression" => p.child_by_field_name("function") == Some(n),
                    "member_expression" => p.child_by_field_name("property").is_some_and(|q| {
                        matches!(
                            crate::analyzer::node_text(q, source).trim(),
                            "call" | "apply" | "bind"
                        )
                    }),
                    _ => false,
                });
                called && n.child_by_field_name("index").is_some_and(|i| !literal(i))
            }
            _ => false,
        };
        if hit {
            return true;
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    false
}

/// Attributes that change nothing about who calls a function.
fn inert_attribute(text: &str) -> bool {
    let inner = text
        .trim()
        .trim_start_matches("#[")
        .trim_start_matches("#![")
        .trim_end_matches(']');
    let head = inner.split(['(', ' ', '=']).next().unwrap_or("");
    matches!(
        head,
        "inline"
            | "must_use"
            | "allow"
            | "warn"
            | "deny"
            | "expect"
            | "doc"
            | "cfg"
            | "track_caller"
            | "cold"
            | "deprecated"
            | "rustfmt::skip"
    )
}

/// True when a decorator, annotation or attribute precedes `n`.
fn decorated<'t>(n: Node<'t>, fam: &Links<'t>, language: Language, source: &str) -> bool {
    match language {
        Language::Python => fam
            .parent(n)
            .is_some_and(|p| p.kind() == "decorated_definition"),
        Language::Rust => {
            let mut p = fam.prev_named_sibling(n);
            while let Some(x) = p {
                match x.kind() {
                    "attribute_item" => {
                        if !inert_attribute(crate::analyzer::node_text(x, source)) {
                            return true;
                        }
                    }
                    "line_comment" | "block_comment" => {}
                    _ => break,
                }
                p = fam.prev_named_sibling(x);
            }
            false
        }
        _ => {
            // Java, Kotlin and C# annotations and attributes, and JS/TS
            // decorators, live in the node or right before it.
            let mut w = n.walk();
            let inner = n.children(&mut w).any(|c| {
                matches!(
                    c.kind(),
                    "modifiers" | "decorator" | "attribute_list" | "annotation"
                ) && {
                    let t = crate::analyzer::node_text(c, source);
                    t.contains('@') || c.kind() == "attribute_list" || c.kind() == "decorator"
                }
            });
            inner
                || fam.prev_named_sibling(n).is_some_and(|p| {
                    matches!(p.kind(), "decorator" | "annotation" | "attribute_list")
                })
        }
    }
}

fn name_of<'a>(n: Node<'_>, source: &'a str) -> Option<&'a str> {
    if let Some(name) = n.child_by_field_name("name") {
        return Some(crate::analyzer::node_text(name, source).trim());
    }
    // Kotlin: the first identifier child.
    let mut w = n.walk();
    let found = n
        .named_children(&mut w)
        .find(|c| matches!(c.kind(), "simple_identifier" | "identifier"));
    found.map(|c| crate::analyzer::node_text(c, source).trim())
}

/// A function-like node's name, if `n` is one.
fn function_name<'a>(n: Node<'_>, language: Language, source: &'a str) -> Option<&'a str> {
    let kind = n.kind();
    let is_fn = match language {
        Language::Rust => kind == "function_item",
        Language::Python => kind == "function_definition",
        Language::JavaScript | Language::TypeScript | Language::Tsx => match kind {
            "function_declaration" | "generator_function_declaration" | "method_definition" => true,
            "variable_declarator" | "public_field_definition" | "field_definition" => {
                n.child_by_field_name("value").is_some_and(|v| {
                    matches!(
                        v.kind(),
                        "arrow_function"
                            | "function_expression"
                            | "function"
                            | "generator_function"
                    )
                })
            }
            _ => false,
        },
        Language::Java => matches!(kind, "method_declaration" | "constructor_declaration"),
        Language::Go => matches!(kind, "function_declaration" | "method_declaration"),
        Language::Kotlin => kind == "function_declaration",
        Language::CSharp => matches!(
            kind,
            "method_declaration" | "constructor_declaration" | "local_function_statement"
        ),
        Language::Ruby => matches!(kind, "method" | "singleton_method"),
    };
    if !is_fn {
        return None;
    }
    if matches!(kind, "public_field_definition" | "field_definition") {
        let p = n
            .child_by_field_name("property")
            .or_else(|| n.child_by_field_name("name"))?;
        return Some(crate::analyzer::node_text(p, source).trim());
    }
    name_of(n, source)
}

fn spans_of(file: &ScannedFile) -> Vec<FnSpan> {
    let Ok(tree) = crate::analyzer::parse_guarded(file.language, &file.source) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let fam = Links::new(tree.root_node());
    let dynamic = matches!(
        file.language,
        Language::Python
            | Language::Ruby
            | Language::JavaScript
            | Language::TypeScript
            | Language::Tsx
    ) && dynamic_dispatch(tree.root_node(), &fam, file.language, &file.source);
    // (node, inside a named function)
    let mut stack = vec![(tree.root_node(), false)];
    while let Some((n, inside)) = stack.pop() {
        let named = function_name(n, file.language, &file.source).map(str::to_string);
        if let Some(name) = &named {
            let constructor = matches!(n.kind(), "constructor_declaration");
            out.push(FnSpan {
                name: name.clone(),
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                start_byte: n.start_byte(),
                end_byte: n.end_byte(),
                implicit: dynamic
                    || constructor
                    || implicit_name(name, file.language)
                    || decorated(n, &fam, file.language, &file.source)
                    || dispatched(n, &fam, file.language, &file.source),
                top: !inside,
            });
        }
        let mut w = n.walk();
        let inside = inside || named.is_some();
        stack.extend(n.children(&mut w).map(|c| (c, inside)));
    }
    out.sort_by_key(|s| (s.start_byte, std::cmp::Reverse(s.end_byte)));
    out
}

/// Rust inline test code: `#[test]` functions and `#[cfg(test)]` modules.
fn inline_tests(file: &ScannedFile) -> Vec<(usize, usize)> {
    if file.language != Language::Rust || !file.source.contains("test") {
        return Vec::new();
    }
    let Ok(tree) = crate::analyzer::parse_guarded(file.language, &file.source) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let fam = Links::new(tree.root_node());
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        if matches!(n.kind(), "function_item" | "mod_item") {
            let mut p = fam.prev_named_sibling(n);
            let mut test = false;
            while let Some(x) = p.filter(|x| x.kind() == "attribute_item") {
                let t = crate::analyzer::node_text(x, &file.source);
                test |= t.contains("test");
                p = fam.prev_named_sibling(x);
            }
            if test {
                out.push((n.start_byte(), n.end_byte()));
                continue;
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    out
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '?'))
        .flat_map(|t| [t, t.trim_end_matches('?')])
        .filter(|t| !t.is_empty())
}

fn add(text: &str, reached: &mut BTreeSet<String>, work: &mut Vec<String>) {
    for t in tokens(text) {
        if !reached.contains(t) {
            reached.insert(t.to_string());
            work.push(t.to_string());
        }
    }
}

/// The text of `source` outside the top-level functions of `spans`.
fn outside<'a>(source: &'a str, spans: &[FnSpan]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut at = 0;
    for s in spans.iter().filter(|s| s.top) {
        if s.start_byte >= at {
            out.push(source.get(at..s.start_byte).unwrap_or(""));
            at = s.end_byte;
        }
    }
    out.push(source.get(at..).unwrap_or(""));
    out
}

impl DiffReach {
    /// Computes the reach of the tests that `impact` selects for each file
    /// `diff` changes.
    pub fn compute(files: &[ScannedFile], diff: &DiffScope, jobs: usize) -> Self {
        crate::analyzer::with_large_stack(|| Self::compute_inner(files, diff, jobs))
    }

    fn compute_inner(files: &[ScannedFile], diff: &DiffScope, jobs: usize) -> Self {
        let packages = crate::analyzer::PackageIndex::build(files, jobs);
        let ix = packages.symbol_index();
        let changed: Vec<String> = diff.changed_lines.keys().cloned().collect();
        let (_, everything, _) = super::select_tests(files, ix, &changed);
        let by_path: BTreeMap<&str, &ScannedFile> =
            files.iter().map(|f| (f.rel_path.as_str(), f)).collect();
        let is_test = |p: &str| Language::is_test_file(Path::new(p));
        let changed_prod: Vec<&str> = changed
            .iter()
            .map(String::as_str)
            .filter(|c| by_path.contains_key(c) && !is_test(c))
            .collect();
        let mut out = DiffReach {
            everything: everything.clone(),
            ..Default::default()
        };
        if changed_prod.is_empty() {
            return out;
        }
        // Every file's named functions, and functions by name.
        let all_spans: Vec<Vec<FnSpan>> = crate::analyzer::par_map(files, jobs, spans_of);
        let mut by_name: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for (fi, spans) in all_spans.iter().enumerate() {
            for (si, s) in spans.iter().enumerate() {
                by_name.entry(s.name.as_str()).or_default().push((fi, si));
            }
        }
        let inline: Vec<Vec<(usize, usize)>> = crate::analyzer::par_map(files, jobs, inline_tests);
        let index_of: BTreeMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.rel_path.as_str(), i))
            .collect();
        // One closure per distinct selection.
        let mut memo: BTreeMap<Vec<String>, BTreeSet<String>> = BTreeMap::new();
        for c in &changed_prod {
            let selected: Vec<String> = if everything.is_some() {
                files
                    .iter()
                    .filter(|f| is_test(&f.rel_path))
                    .map(|f| f.rel_path.clone())
                    .collect()
            } else {
                let (sel, _, _) = super::select_tests(files, ix, &[(*c).to_string()]);
                sel.into_keys().collect()
            };
            let has_inline = everything.is_some() && inline.iter().any(|v| !v.is_empty());
            if selected.is_empty() && !has_inline {
                // An import the index could not resolve may be how a test
                // reaches this file: without a test to reach it through,
                // its mutants stay in scope rather than being skipped.
                if ix.abstentions.is_empty() {
                    out.reached.insert((*c).to_string(), None);
                }
                continue;
            }
            let reached = memo.entry(selected.clone()).or_insert_with(|| {
                let mut seeds: Vec<&str> = Vec::new();
                let mut opened: BTreeSet<usize> = BTreeSet::new();
                let mut open: Vec<usize> = Vec::new();
                for t in &selected {
                    if let Some(f) = by_path.get(t.as_str()) {
                        seeds.push(&f.source);
                    }
                    // What the test imports runs its top level.
                    let mut q = vec![t.clone()];
                    let mut seen = BTreeSet::new();
                    while let Some(x) = q.pop() {
                        for d in ix.imports_of(&x).into_iter().flatten() {
                            if seen.insert(d.clone()) {
                                if let Some(i) = index_of.get(d.as_str()) {
                                    open.push(*i);
                                }
                                q.push(d.clone());
                            }
                        }
                    }
                }
                if everything.is_some() {
                    for (fi, ranges) in inline.iter().enumerate() {
                        for (a, b) in ranges {
                            seeds.push(files[fi].source.get(*a..*b).unwrap_or(""));
                        }
                    }
                }
                let mut reached: BTreeSet<String> = BTreeSet::new();
                let mut work: Vec<String> = Vec::new();
                for s in seeds {
                    add(s, &mut reached, &mut work);
                }
                let mut visited: BTreeSet<(usize, usize)> = BTreeSet::new();
                // Entry points the runtime or a framework calls without
                // writing their names (`main`, trait and dunder methods,
                // decorated handlers) are roots too: a test that runs the
                // program, formats a value or sends a request reaches them.
                for (fi, spans) in all_spans.iter().enumerate() {
                    for (si, sp) in spans.iter().enumerate() {
                        if sp.implicit {
                            visited.insert((fi, si));
                            let body = files[fi].source.get(sp.start_byte..sp.end_byte);
                            add(body.unwrap_or(""), &mut reached, &mut work);
                            open.push(fi);
                        }
                    }
                    // A script's top level (`if __name__ == "__main__":`).
                    if files[fi].source.contains("__main__") {
                        open.push(fi);
                    }
                }
                loop {
                    while let Some(fi) = open.pop() {
                        if opened.insert(fi) {
                            for part in outside(&files[fi].source, &all_spans[fi]) {
                                add(part, &mut reached, &mut work);
                            }
                        }
                    }
                    let Some(name) = work.pop() else { break };
                    for &(fi, si) in by_name.get(name.as_str()).into_iter().flatten() {
                        if !visited.insert((fi, si)) {
                            continue;
                        }
                        let s = &all_spans[fi][si];
                        let body = files[fi].source.get(s.start_byte..s.end_byte).unwrap_or("");
                        add(body, &mut reached, &mut work);
                        open.push(fi);
                    }
                }
                reached
            });
            out.reached.insert((*c).to_string(), Some(reached.clone()));
        }
        for c in &changed_prod {
            if let Some(i) = index_of.get(c) {
                out.spans.insert((*c).to_string(), all_spans[*i].clone());
            }
        }
        out
    }

    /// `None` when `m` is in scope; otherwise why it is not.
    pub fn out_of_scope(&self, m: &Mutant) -> Option<OutOfScope> {
        let reached = match self.reached.get(&m.file) {
            // Not a changed production file this reach was computed for.
            None => return None,
            Some(None) => {
                return Some(OutOfScope {
                    function: None,
                    reason: "impact selects no test for this file".to_string(),
                });
            }
            Some(Some(r)) => r,
        };
        // The innermost named function around the mutant.
        let span = self
            .spans
            .get(&m.file)
            .into_iter()
            .flatten()
            .filter(|s| s.start_byte <= m.start_byte && m.end_byte <= s.end_byte)
            .min_by_key(|s| s.end_byte - s.start_byte)?;
        if span.implicit || reached.contains(&span.name) {
            return None;
        }
        Some(OutOfScope {
            function: Some(span.name.clone()),
            reason: format!(
                "no test selected by impact reaches `{}`",
                crate::term::sanitize(&span.name)
            ),
        })
    }

    /// The named function around line `line` of `file`, if any (for
    /// reports and tests).
    pub fn function_at(&self, file: &str, line: usize) -> Option<&str> {
        self.spans
            .get(file)?
            .iter()
            .filter(|s| s.start_line <= line && line <= s.end_line)
            .min_by_key(|s| s.end_line - s.start_line)
            .map(|s| s.name.as_str())
    }
}
