//! Where a test sits in its file: the package, modules, classes and
//! `describe` blocks around it, and the display names it declares. A test
//! runner reports a test by these, so they tell two tests of one name apart
//! (see [`crate::observed`]).

use super::node_text;
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use tree_sitter::Node;

/// Lines `start..=end` (from 1) inside `names`, outermost first.
#[derive(Debug)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
    pub names: Vec<String>,
    /// Requirements named in the comment above it: every test inside is
    /// about them.
    pub tags: Vec<String>,
}

/// The requirement ids in the comment directly above line `row` (from 0),
/// past the decorators, annotations and attributes between the two.
pub(super) fn tags_above(lines: &[&str], row: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines[..row.min(lines.len())].iter().rev() {
        let line = line.trim_start();
        if is_comment_line(line) {
            for id in super::extract_requirement_ids(line) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        } else if !line.starts_with(['@', '[']) && !line.starts_with("#[") {
            break;
        }
    }
    out
}

fn is_comment_line(line: &str) -> bool {
    ["//", "/*", "*"].iter().any(|m| line.starts_with(m))
        || (line.starts_with('#') && !line.starts_with("#["))
}

/// Adds `ids` to what the test is about.
pub(super) fn tag(test: &mut TestCase, ids: impl IntoIterator<Item = String>) {
    for id in ids {
        if !test.requirement_ids.contains(&id) {
            test.requirement_ids.push(id);
        }
    }
}

/// Fills in [`TestCase::scope`] and [`TestCase::titles`]. JavaScript suites
/// are recorded by its own walker, which knows a project's `describe`s.
pub(super) fn attach(language: Language, root: Node<'_>, source: &str, tests: &mut [TestCase]) {
    if tests.is_empty() || matches!(language, Language::Go) {
        return;
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut spans = Vec::new();
    preorder(root, |n, _| {
        let names = names_of(language, n, source);
        if !names.is_empty() {
            let whole = matches!(
                n.kind(),
                "package_declaration" | "package_header" | "file_scoped_namespace_declaration"
            );
            let around = if whole { root } else { n };
            spans.push(Span {
                start: around.start_position().row + 1,
                end: around.end_position().row + 1,
                names,
                tags: if whole {
                    Vec::new()
                } else {
                    tags_above(&lines, n.start_position().row)
                },
            });
        }
        Visit::Descend
    });
    attach_spans(spans, tests);
    if matches!(
        language,
        Language::Java | Language::Kotlin | Language::CSharp
    ) {
        for t in tests {
            t.titles = display_names(&lines, t);
            // A comment between the annotations and the method.
            let from = t.line.saturating_sub(1).min(lines.len());
            let to = t.end_line.clamp(from, lines.len());
            let ids: Vec<String> = lines[from..to]
                .iter()
                .filter(|l| is_comment_line(l.trim_start()))
                .flat_map(|l| super::extract_requirement_ids(l))
                .collect();
            tag(t, ids);
        }
    }
}

/// Gives each test the names of the spans around it. `spans` are in
/// document order, so an outer one comes before those inside it.
pub(super) fn attach_spans(spans: Vec<Span>, tests: &mut [TestCase]) {
    let mut order: Vec<usize> = (0..tests.len()).collect();
    order.sort_by_key(|&i| tests[i].line);
    let mut open: Vec<&Span> = Vec::new();
    let mut next = 0;
    for i in order {
        let line = tests[i].line;
        while let Some(s) = spans.get(next).filter(|s| s.start <= line) {
            open.push(s);
            next += 1;
        }
        open.retain(|s| s.end >= line);
        tests[i].scope = open.iter().flat_map(|s| s.names.iter().cloned()).collect();
        let tags: Vec<String> = open.iter().flat_map(|s| s.tags.iter().cloned()).collect();
        tag(&mut tests[i], tags);
    }
}

fn names_of(language: Language, n: Node<'_>, source: &str) -> Vec<String> {
    let field = |f: &str| {
        n.child_by_field_name(f)
            .map(|c| node_text(c, source).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let dotted = |s: &str| {
        s.split('.')
            .map(|p| p.trim().trim_matches('`').to_string())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
    };
    match (language, n.kind()) {
        (Language::Python, "class_definition")
        | (Language::Rust, "mod_item")
        | (
            Language::Java | Language::CSharp | Language::Kotlin,
            "class_declaration"
            | "record_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "struct_declaration"
            | "object_declaration",
        ) => field("name")
            .map(|s| vec![s.trim_start_matches("r#").trim_matches('`').to_string()])
            .unwrap_or_default(),
        (Language::CSharp, "namespace_declaration" | "file_scoped_namespace_declaration") => {
            field("name").map(|s| dotted(&s)).unwrap_or_default()
        }
        (Language::Java, "package_declaration") | (Language::Kotlin, "package_header") => {
            let text = node_text(n, source);
            let after = text.split_once("package").map_or("", |(_, r)| r);
            let name = after.split(['\n', ';']).next().unwrap_or_default();
            dotted(name)
        }
        (Language::Ruby, "class" | "module") => field("name")
            .map(|s| s.split("::").map(str::to_string).collect())
            .unwrap_or_default(),
        (Language::Ruby, "call") => super::ruby::group_description(n, source)
            .map(|d| vec![d])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The names a test declares for reports: JUnit's `@DisplayName("…")`,
/// xUnit's and MSTest's `DisplayName = "…"`.
fn display_names(lines: &[&str], t: &TestCase) -> Vec<String> {
    let from = t.line.saturating_sub(1).min(lines.len());
    let to = t.end_line.clamp(from, lines.len());
    let mut out = Vec::new();
    for line in &lines[from..to] {
        let Some(rest) = line.split_once("DisplayName").map(|(_, r)| r.trim_start()) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(['(', '=']) else {
            continue;
        };
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix("value")
            .and_then(|r| r.trim_start().strip_prefix('='))
            .map_or(rest, str::trim_start);
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let mut name = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => name.extend(chars.next()),
                c => name.push(c),
            }
        }
        if !name.trim().is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}
