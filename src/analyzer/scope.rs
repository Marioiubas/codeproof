//! Where a test sits in its file: the package, modules, classes and
//! `describe` blocks around it, and the display names it declares. A test
//! runner reports a test by these, so they tell two tests of one name apart
//! (see [`crate::observed`]).

use super::node_text;
use super::tags::Tags;
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use std::collections::HashSet;
use tree_sitter::Node;

/// How many of the names around a test are kept. Each test has a list of its
/// own, so without a bound a small file of modules in modules took memory
/// and time by the square of its depth (1.0.0-rc.6: 900 KB took 8.5 GB).
const MAX_AROUND: usize = 100;

/// How many requirements a test takes over from the comments above the
/// suites around it: those of the innermost. One that no test took is
/// reported as a tag without a test.
const MAX_TAKEN_OVER: usize = 200;

/// Stands for the outer names that were left out. No runner reports it, so
/// the test never passes for one whose whole path is known.
const LEFT_OUT: &str = "\u{2026}";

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

/// Adds `ids` to what the test is about.
pub(super) fn tag(test: &mut TestCase, ids: impl IntoIterator<Item = String>) {
    let mut ids = ids.into_iter().peekable();
    if ids.peek().is_none() {
        return;
    }
    let mut seen: HashSet<String> = test.requirement_ids.iter().cloned().collect();
    for id in ids {
        if seen.insert(id.clone()) {
            test.requirement_ids.push(id);
        }
    }
}

/// Fills in [`TestCase::scope`] and [`TestCase::titles`]. JavaScript suites
/// are recorded by its own walker, which knows a project's `describe`s.
pub(super) fn attach(
    language: Language,
    root: Node<'_>,
    source: &str,
    tags: &Tags<'_>,
    tests: &mut [TestCase],
) {
    if tests.is_empty() || matches!(language, Language::Go) {
        return;
    }
    attach_spans(spans(language, root, source, tags), tests);
    if matches!(
        language,
        Language::Java | Language::Kotlin | Language::CSharp
    ) {
        let lines: Vec<&str> = source.lines().collect();
        for t in tests {
            t.titles = display_names(&lines, t);
        }
    }
}

/// The rows (from 0) of the outermost modules and classes that hold a test.
pub(super) fn rows_around_tests(
    language: Language,
    root: Node<'_>,
    source: &str,
    tests: &[&TestCase],
) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for s in spans(language, root, source, &Tags::default()) {
        let inside = out.last().is_some_and(|o| s.end <= o.1 + 1);
        if !inside && tests.iter().any(|t| (s.start..=s.end).contains(&t.line)) {
            out.push((s.start - 1, s.end - 1));
        }
    }
    out
}

fn spans(language: Language, root: Node<'_>, source: &str, tags: &Tags<'_>) -> Vec<Span> {
    let mut spans = Vec::new();
    preorder(root, |n, _| {
        let names = names_of(language, n, source);
        // A macro of tests (`proptest! { … }`) has no name of its own.
        let nameless = language == Language::Rust
            && n.kind() == "macro_invocation"
            && !super::decl::rust_macro_tests(n, source).is_empty();
        if !names.is_empty() || nameless {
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
                    tags.above(n.start_position().row)
                },
            });
        }
        Visit::Descend
    });
    spans
}

/// Gives each test the names of the spans around it, and what those are
/// tagged with: the innermost [`MAX_AROUND`] and [`MAX_TAKEN_OVER`]. `spans`
/// are in document order, so an outer one comes before those inside it.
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
        let left_out = open.len().saturating_sub(MAX_AROUND);
        let near = &open[left_out..];
        let marker = (left_out > 0).then(|| LEFT_OUT.to_string());
        let names = near.iter().flat_map(|s| s.names.iter().cloned());
        tests[i].scope = marker.into_iter().chain(names).collect();
        let count: usize = near.iter().map(|s| s.tags.len()).sum();
        let tags = near.iter().flat_map(|s| &s.tags);
        let kept = tags.skip(count.saturating_sub(MAX_TAKEN_OVER));
        tag(&mut tests[i], kept.cloned());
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
