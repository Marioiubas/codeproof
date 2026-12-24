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
use std::rc::Rc;
use tree_sitter::Node;

/// How many of the names around a test are kept. Each test has a list of its
/// own, so without a bound a small file of modules in modules took memory
/// and time by the square of its depth (1.0.0-rc.6: 900 KB took 8.5 GB).
pub(super) const MAX_AROUND: usize = 100;

/// How many bytes those names have together. A name as long as the file
/// around as many tests as fit in it is the same product.
const MAX_AROUND_BYTES: usize = 4000;

/// A longer name for reports (`@DisplayName`) is not kept: the test is then
/// not found under it, and so not taken for one that ran.
const MAX_TITLE_BYTES: usize = 4000;

/// How many requirements a test takes over from the comments above the
/// suites around it: those of the innermost. One that no test took is
/// reported as a tag without a test.
pub(super) const MAX_TAKEN_OVER: usize = 200;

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
    pub tags: Rc<[String]>,
}

/// The names a test is reported under, as many as are kept of those around
/// one: a suite of many methods may be run by as many tests. Under a name
/// that was left out it is not found, and so not taken for one that ran.
pub(super) fn within_bounds(names: Vec<String>) -> Vec<String> {
    let all = names.len();
    let mut bytes = 0;
    let mut kept: Vec<String> = names
        .into_iter()
        .take(MAX_AROUND)
        .take_while(|n| {
            bytes += n.len();
            bytes <= MAX_AROUND_BYTES
        })
        .collect();
    if kept.len() < all {
        kept.push(LEFT_OUT.to_string());
    }
    kept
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
        // Tests on one line are read once: the line may be the whole file.
        let (mut of, mut titles) = ((0, 0), Vec::new());
        for t in tests {
            if of != (t.line, t.end_line) {
                of = (t.line, t.end_line);
                titles = display_names(&lines, t);
            }
            t.titles = titles.clone();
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
    let mut lines: Vec<usize> = tests.iter().map(|t| t.line).collect();
    lines.sort_unstable();
    for s in spans(language, root, source, &Tags::default()) {
        let inside = out.last().is_some_and(|o| s.end <= o.1 + 1);
        let first = lines.partition_point(|l| *l < s.start);
        if !inside && lines.get(first).is_some_and(|l| *l <= s.end) {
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
                    Rc::default()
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
        // From the innermost outwards. A span may have many names (`namespace
        // A.B.C`) or none.
        let (mut names, mut bytes, mut left_out) = (Vec::new(), 0, false);
        let mut taken: Vec<&[String]> = Vec::new();
        let mut room = MAX_TAKEN_OVER;
        for (depth, s) in open.iter().rev().enumerate() {
            if left_out || depth == MAX_AROUND {
                left_out = true;
                break;
            }
            for name in s.names.iter().rev() {
                bytes += name.len();
                if names.len() == MAX_AROUND || bytes > MAX_AROUND_BYTES {
                    left_out = true;
                    break;
                }
                names.push(name.clone());
            }
            let from = s.tags.len().saturating_sub(room);
            room -= s.tags.len() - from;
            taken.push(&s.tags[from..]);
        }
        if left_out {
            names.push(LEFT_OUT.to_string());
        }
        names.reverse();
        tests[i].scope = names;
        tag(&mut tests[i], taken.into_iter().rev().flatten().cloned());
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
        let short = name.len() <= MAX_TITLE_BYTES;
        if short && !name.trim().is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}
