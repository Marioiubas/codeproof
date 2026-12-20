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
//! over-approximates what a test can call. A function that is invoked
//! without its name being written, such as an operator or formatting trait
//! method, a dunder, a constructor, or a decorated, annotated or attributed
//! function (a route handler, a framework callback), is always in scope, and so is code
//! outside any named function. Only a mutant that provably sits in a
//! function no test names is skipped, and every skip is reported.

use crate::analyzer::ScannedFile;
use crate::git_diff::DiffScope;
use crate::language::Language;
use crate::model::Mutant;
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

fn implicit_name(name: &str) -> bool {
    (name.starts_with("__") && name.ends_with("__"))
        || name.starts_with('[')
        || name
            .strip_prefix("component")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        || IMPLICIT.contains(&name)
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
fn decorated(n: Node<'_>, language: Language, source: &str) -> bool {
    match language {
        Language::Python => n
            .parent()
            .is_some_and(|p| p.kind() == "decorated_definition"),
        Language::Rust => {
            let mut p = n.prev_named_sibling();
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
                p = x.prev_named_sibling();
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
                || n.prev_named_sibling().is_some_and(|p| {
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
                implicit: constructor
                    || implicit_name(name)
                    || decorated(n, file.language, &file.source),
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
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        if matches!(n.kind(), "function_item" | "mod_item") {
            let mut p = n.prev_named_sibling();
            let mut test = false;
            while let Some(x) = p.filter(|x| x.kind() == "attribute_item") {
                let t = crate::analyzer::node_text(x, &file.source);
                test |= t.contains("test");
                p = x.prev_named_sibling();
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
                out.reached.insert((*c).to_string(), None);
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
