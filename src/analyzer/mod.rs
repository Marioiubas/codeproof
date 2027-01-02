mod caught;
pub(crate) mod chains;
pub(crate) mod chains_jvm;
pub(crate) mod collected;
pub mod common;
mod cs_tasks;
pub mod csharp;
pub mod decl;
pub(crate) mod expected;
mod flushed;
pub mod go;
mod go_main;
pub(crate) mod guards;
pub(crate) mod hollow;
pub(crate) mod idle;
pub(crate) mod inert;
pub mod java;
mod jest;
pub(crate) mod js_promises;
pub mod js_ts;
pub mod kotlin;
pub(crate) mod parked;
mod per_file;
pub(crate) mod pools;
pub mod python;
mod reading;
mod rebound;
pub(crate) mod rejected;
pub mod ruby;
pub mod rust;
mod rust_own;
pub(crate) mod scope;
pub mod setup;
pub(crate) mod stored;
mod subtest_bodies;
mod subtest_certain;
mod subtest_changes;
mod subtest_checks;
mod subtest_fakes;
mod subtest_handed;
mod subtest_held;
mod subtest_judge;
mod subtest_names;
pub(crate) mod subtests;
pub(crate) mod table_rows;
mod tags;
mod unwaited;
pub(crate) mod unwritten;

pub(crate) use tags::with_all_suites;
pub use tags::{
    LooseTag, Over, TitledCall, UnboundTag, calls_titled, is_req_id, lost_tests_notes,
    unbound_tags, unbound_tags_notes,
};

use crate::config::CodeProofConfig;
use crate::language::Language;
use crate::model::{Confidence, FileAnalysis, Finding, FindingKind, Severity};
use anyhow::{Context, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use std::fs;
use std::path::{Path, PathBuf};
use tree_sitter::{Node, Parser};

/// A discovered source file ready for analysis or hashing.
#[derive(Debug, Clone)]
pub struct ScannedFile {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub language: Language,
    pub source: String,
}

/// Parse trees deeper than this are not walked. The walkers are iterative
/// (see [`crate::walk`]), so depth costs heap rather than call stack; the
/// cap only bounds the work an adversarial file can ask for, and file-size
/// limits bound the memory anyway. Brackets, indentation and operator
/// chains (`not not … x`, `1+1+…`, `a?b:a?b:…`) all nest the tree, so the
/// depth is measured on the parsed tree itself (tree-sitter parses
/// iteratively), never on the text: brackets inside a comment or string
/// cannot make a file unanalysable.
pub const MAX_TREE_DEPTH: usize = 100_000;

/// Depth of the tree under `root`, measured without recursion; stops
/// counting once `limit` is exceeded.
pub fn tree_depth(root: Node<'_>, limit: usize) -> usize {
    let mut cursor = root.walk();
    let (mut depth, mut max) = (0usize, 0usize);
    loop {
        if cursor.goto_first_child() {
            depth += 1;
            max = max.max(depth);
            if max > limit {
                return max;
            }
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return max;
            }
            depth -= 1;
        }
    }
}

/// Parses `source`, refusing (with the reason) a file whose parse tree is
/// too deep to be walked safely.
pub fn parse_guarded(
    language: Language,
    source: &str,
) -> std::result::Result<tree_sitter::Tree, String> {
    match language {
        Language::Python => python_indent_guard(source)?,
        Language::Ruby => ruby_heredoc_guard(source)?,
        _ => {}
    }
    let tree = parse_text(language, source)?;
    // Syntax newer than the grammar: a second reading without it.
    if language == Language::Kotlin
        && tree.root_node().has_error()
        && let Some(older) = kotlin_without_newer_syntax(source)
        && let Ok(second) = parse_text(language, &older)
        && unparsed_bytes(second.root_node()) < unparsed_bytes(tree.root_node())
    {
        return Ok(second);
    }
    Ok(tree)
}

/// Bytes of a file its grammar gave up on.
fn unparsed_bytes(root: Node<'_>) -> usize {
    let mut bytes = 0;
    crate::walk::preorder(root, |n, _| {
        if n.is_error() {
            bytes += n.end_byte() - n.start_byte();
            return crate::walk::Visit::Skip;
        }
        if n.has_error() {
            crate::walk::Visit::Descend
        } else {
            crate::walk::Visit::Skip
        }
    });
    bytes
}

/// Kotlin's guards in `when` (`is Dog if it.barks ->`) and context
/// parameters (`context(log: Logger)`) are newer than the grammar, which
/// loses the rest of the file after one. The same text with spaces in their
/// place, so that every other byte stays where it was; `None` without any.
fn kotlin_without_newer_syntax(source: &str) -> Option<String> {
    // How far a guard or a context clause is followed, and its line back.
    const LOOK: usize = 1000;
    let mut code = blank_kotlin_text(source);
    let mut out = source.as_bytes().to_vec();
    let mut found = false;
    let mut blank = |out: &mut Vec<u8>, code: &mut Vec<u8>, from: usize, to: usize| {
        for b in out[from..to].iter_mut().chain(code[from..to].iter_mut()) {
            if !matches!(*b, b'\n' | b'\r') {
                *b = b' ';
            }
        }
        found = true;
    };
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    let mut i = 0;
    while i < code.len() {
        let starts = i == 0 || !word(code[i - 1]);
        if starts && code[i..].starts_with(b"context(") {
            let before = code[..i].iter().rev().find(|b| !matches!(b, b' ' | b'\t'));
            let first =
                before.is_none_or(|b| matches!(b, b'\n' | b'\r' | b'{' | b'}' | b';' | b')'));
            let mut depth = 0i32;
            let end = (i + 7..code.len().min(i + LOOK)).find(|&k| {
                match code[k] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            if let Some(end) = end.filter(|_| first) {
                let next: Vec<u8> = code[end + 1..]
                    .iter()
                    .copied()
                    .skip_while(u8::is_ascii_whitespace)
                    .take_while(|b| b.is_ascii_lowercase() || *b == b'@')
                    .take(12)
                    .collect();
                // A declaration follows; Kotest's `context("…") { }` is a
                // call.
                const DECLARES: &[&[u8]] = &[
                    b"fun",
                    b"val",
                    b"var",
                    b"private",
                    b"internal",
                    b"public",
                    b"protected",
                    b"override",
                    b"suspend",
                    b"inline",
                    b"tailrec",
                    b"external",
                    b"open",
                    b"abstract",
                    b"final",
                    b"sealed",
                    b"data",
                    b"operator",
                    b"infix",
                    b"expect",
                    b"actual",
                    b"class",
                    b"interface",
                    b"object",
                    b"context",
                ];
                if next.starts_with(b"@") || DECLARES.contains(&next.as_slice()) {
                    blank(&mut out, &mut code, i, end + 1);
                }
                i = end + 1;
                continue;
            }
            // `block: context(Logger) () -> Unit`.
            let after = end.and_then(|e| {
                code[e + 1..]
                    .iter()
                    .copied()
                    .find(|b| !matches!(b, b' ' | b'\t'))
            });
            if let Some(end) = end
                && matches!(before, Some(b':' | b'>' | b'=' | b'('))
                && after == Some(b'(')
            {
                blank(&mut out, &mut code, i, end + 1);
                i = end + 1;
                continue;
            }
        }
        if starts && code[i..].starts_with(b"if") && code.get(i + 2).is_none_or(|b| !word(*b)) {
            // A condition comes before the guard, on its line or the one
            // above, and the branch's arrow after it.
            let from = i.saturating_sub(LOOK);
            let before = &source.as_bytes()[from..i];
            let before = before.trim_ascii_end();
            let start = before
                .iter()
                .rposition(|b| matches!(b, b'\n' | b'{' | b'}' | b';'))
                .map_or(0, |n| n + 1);
            if is_when_condition(before[start..].trim_ascii())
                && let Some(arrow) = guard_end(&code, i, LOOK)
            {
                blank(&mut out, &mut code, i, arrow);
                i = arrow;
                continue;
            }
        }
        i += 1;
    }
    found.then(|| String::from_utf8(out).ok()).flatten()
}

/// `is Dog`, `!in 1..3`, `else`, `Color.RED`, `"a"`: what a branch of a
/// `when` begins with.
fn is_when_condition(text: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(text) else {
        return false;
    };
    let operand = |t: &str| {
        !t.is_empty()
            && t.chars()
                .all(|c| c.is_alphanumeric() || "_.<>*,?`()\"'- ".contains(c))
    };
    let kind = text.strip_prefix('!').unwrap_or(text);
    if let Some(rest) = kind
        .strip_prefix("is ")
        .or_else(|| kind.strip_prefix("in "))
    {
        return operand(rest) && !rest.contains("->");
    }
    text == "else"
        || (text.starts_with('"') && text.len() > 1 && text.ends_with('"'))
        || (text.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-'))
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
            && !matches!(
                text,
                "return" | "throw" | "do" | "try" | "yield" | "in" | "is" | "as"
            ))
}

/// Where the guard that begins at `start` ends: at the branch's `->`, across
/// lines only where an operator carries it on.
fn guard_end(code: &[u8], start: usize, look: usize) -> Option<usize> {
    let mut depth = 0i32;
    for k in start..code.len().min(start + look) {
        match code[k] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => return None,
            b'-' if depth == 0 && code.get(k + 1) == Some(&b'>') => return Some(k),
            b'\n' if depth == 0 => {
                let line = code[start..k].trim_ascii_end();
                let next = code[k..].trim_ascii_start();
                let carried = [b"&&".as_slice(), b"||", b"==", b"!=", b"->", b".", b"?."];
                if !carried
                    .iter()
                    .any(|o| line.ends_with(o) || next.starts_with(o))
                {
                    return None;
                }
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    None
}

/// Kotlin source with every byte of a comment or a literal's text replaced
/// by a space, except line breaks.
fn blank_kotlin_text(source: &str) -> Vec<u8> {
    let src = source.as_bytes();
    let mut out = src.to_vec();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let find = |end: &[u8], from: usize| {
            rest.get(from..)
                .and_then(|r| r.windows(end.len()).position(|w| w == end))
                .map_or(rest.len(), |p| from + p + end.len())
        };
        let len = if rest.starts_with(b"//") {
            rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len())
        } else if rest.starts_with(b"/*") {
            find(b"*/", 2)
        } else if rest.starts_with(b"\"\"\"") {
            find(b"\"\"\"", 3)
        } else if matches!(rest[0], b'"' | b'\'') {
            let mut k = 1;
            while k < rest.len() && rest[k] != rest[0] && rest[k] != b'\n' {
                k += if rest[k] == b'\\' { 2 } else { 1 };
            }
            (k + 1).min(rest.len())
        } else {
            0
        };
        for b in &mut out[i..i + len] {
            if !matches!(*b, b'\n' | b'\r') {
                *b = b' ';
            }
        }
        i += len.max(1);
    }
    out
}

/// One parse of `source`, within its budget of time and depth.
fn parse_text(language: Language, source: &str) -> std::result::Result<tree_sitter::Tree, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&language.ts_language())
        .map_err(|e| format!("cannot load the {} grammar: {e}", language.display_name()))?;
    // A grammar's external scanner can stop making progress on malformed
    // input (tree-sitter-kotlin-ng on some files with U+FFFD) while its
    // memory grows without bound: the parse gets a time budget, generous
    // for any real file, and a file that exceeds it is reported unanalysed.
    let budget = parse_budget(source.len());
    let started = std::time::Instant::now();
    let mut over_budget = false;
    let mut progress = |_: &tree_sitter::ParseState| {
        over_budget = started.elapsed() > budget;
        over_budget
    };
    // Kotlin's scanner never returns, nor calls the budget's callback, when a
    // file ends right after an annotation that follows a `val`. With a line
    // break at its end no file does this.
    let unended = language == Language::Kotlin && !source.ends_with('\n');
    let bytes = source.as_bytes();
    let tree = parser.parse_with_options(
        &mut |offset, _| match bytes.get(offset..) {
            Some([]) if unended => b"\n",
            rest => rest.unwrap_or_default(),
        },
        None,
        Some(tree_sitter::ParseOptions::new().progress_callback(&mut progress)),
    );
    let tree = match tree {
        Some(t) => t,
        None if over_budget => {
            return Err(format!(
                "the parser did not finish within {} s (malformed input the grammar cannot recover from)",
                budget.as_secs()
            ));
        }
        None => return Err("the parser gave up on this file".to_string()),
    };
    let depth = tree_depth(tree.root_node(), MAX_TREE_DEPTH);
    if depth > MAX_TREE_DEPTH {
        return Err(format!(
            "too deeply nested to analyse safely (syntax tree depth over {MAX_TREE_DEPTH})"
        ));
    }
    Ok(tree)
}

/// Indentation levels a Python file may open. CPython itself stops at
/// 100; tree-sitter-python's scanner keeps one entry per open level and
/// aborts the whole process (a failed C `assert`) once they no longer fit
/// its 1 KB state buffer, from about 384 levels.
pub const MAX_PYTHON_INDENT_LEVELS: usize = 256;

/// Refuses a Python file that could open more than
/// [`MAX_PYTHON_INDENT_LEVELS`] indentation levels, before it reaches the
/// grammar's scanner. The scanner's levels are a strictly increasing run
/// of the indentation widths it measures at line starts, in file order,
/// so the longest strictly increasing run of those widths bounds them.
/// The widths are measured as the scanner measures them (a space 1, a tab
/// 8, `\r` and `\f` restart at 0, a backslash-newline carries on to the
/// next line, 16-bit wrapping), for every line, including lines inside
/// strings and comments: an over-estimate, never an under-estimate.
/// Linear in the file (n log n for the run).
pub fn python_indent_guard(source: &str) -> std::result::Result<(), String> {
    /// What a line start makes of the width carried into it: nothing (no
    /// indentation is measured), a fixed width, or the carried width plus
    /// some more.
    #[derive(Clone, Copy)]
    enum Width {
        None,
        Fixed(u16),
        Plus(u16),
    }
    impl Width {
        fn at(self, carried: u16) -> Option<u16> {
            match self {
                Width::None => None,
                Width::Fixed(w) => Some(w),
                Width::Plus(w) => Some(carried.wrapping_add(w)),
            }
        }
    }
    let b = source.as_bytes();
    let mut starts = vec![0usize];
    starts.extend(
        b.iter()
            .enumerate()
            .filter(|&(_, &c)| c == b'\n')
            .map(|(i, _)| i + 1),
    );
    // Each line's width function, from the last line back, so that a
    // backslash continuation composes with the next line's (already known)
    // function in constant time.
    let mut widths = vec![Width::None; starts.len()];
    for (k, &start) in starts.iter().enumerate().rev() {
        let (mut fixed, mut w) = (false, 0u16);
        let mut i = start;
        let width = loop {
            let here = if fixed {
                Width::Fixed(w)
            } else {
                Width::Plus(w)
            };
            match b.get(i) {
                Some(b' ') => w = w.wrapping_add(1),
                Some(b'\t') => w = w.wrapping_add(8),
                Some(b'\r') | Some(b'\x0c') => (fixed, w) = (true, 0),
                Some(b'\\') => {
                    let mut j = i + 1;
                    if b.get(j) == Some(&b'\r') {
                        j += 1;
                    }
                    match b.get(j) {
                        // Carried on to the next line start.
                        Some(b'\n') => {
                            break match widths.get(k + 1).copied().unwrap_or(Width::None) {
                                Width::None => Width::None,
                                Width::Fixed(v) => Width::Fixed(v),
                                Width::Plus(v) if fixed => Width::Fixed(w.wrapping_add(v)),
                                Width::Plus(v) => Width::Plus(w.wrapping_add(v)),
                            };
                        }
                        None => break Width::Fixed(0),
                        Some(_) => break Width::None,
                    }
                }
                // The line ends with no indentation of its own: the next
                // line start measures afresh.
                Some(b'\n') => break Width::None,
                None => break Width::Fixed(0),
                Some(_) => break here,
            }
            i += 1;
        };
        widths[k] = width;
    }
    // Longest strictly increasing run of the nonzero widths (patience).
    let mut tails: Vec<u16> = Vec::new();
    for w in widths.iter().filter_map(|w| w.at(0)).filter(|&w| w > 0) {
        let at = tails.partition_point(|&t| t < w);
        if at == tails.len() {
            tails.push(w);
            if tails.len() > MAX_PYTHON_INDENT_LEVELS {
                return Err(format!(
                    "indented too deeply to analyse safely (more than {MAX_PYTHON_INDENT_LEVELS} indentation levels; Python allows 100)"
                ));
            }
        } else {
            tails[at] = w;
        }
    }
    Ok(())
}

/// Bytes of tree-sitter-ruby's scanner state that the open heredocs
/// (4 plus the delimiter's length each) and nested literals (5 each) may
/// take. Past 1023 bytes the scanner can write one byte more than its
/// 1 KB buffer, and tree-sitter aborts the process (a failed C `assert`);
/// the limit leaves a wide margin below that.
pub const MAX_RUBY_SCANNER_STATE: usize = 900;

/// Refuses a Ruby file whose open heredocs could overflow the grammar's
/// scanner state, before it reaches the scanner: heredoc delimiters
/// hundreds of characters long, or many heredocs opened on one line,
/// inside deeply nested string interpolation. Every `<<` counts as a
/// heredoc start (in code, strings or comments alike), a delimiter's
/// length is counted in bytes (at least its characters), and heredocs are
/// grouped by the line their bodies start after; the nesting of literals
/// is estimated by the nesting of `#{…}`. Linear in the file.
pub fn ruby_heredoc_guard(source: &str) -> std::result::Result<(), String> {
    let b = source.as_bytes();
    if !source.contains("<<") {
        return Ok(());
    }
    let n = b.len();
    // The next newline and the next of each quote at or after a position,
    // found by pointers that only move forward: the `<<`s come in order.
    let find = |from: usize, at: &mut usize, c: u8| {
        if *at < from || (*at < n && b[*at] != c) {
            *at = from
                + b[from.min(n)..]
                    .iter()
                    .position(|&x| x == c)
                    .unwrap_or(n - from.min(n));
        }
        *at
    };
    let mut newline = 0usize;
    let mut quotes = [0usize; 3];
    let mut group = (usize::MAX, 0usize);
    let mut heredocs = 0usize;
    for i in 0..n.saturating_sub(1) {
        if b[i] != b'<' || b[i + 1] != b'<' {
            continue;
        }
        let mut j = i + 2;
        if matches!(b.get(j), Some(b'-' | b'~')) {
            j += 1;
        }
        let (len, end) = match b.get(j) {
            Some(&c @ (b'\'' | b'"' | b'`')) => {
                let q = match c {
                    b'\'' => 0,
                    b'"' => 1,
                    _ => 2,
                };
                let close = find(j + 1, &mut quotes[q], c);
                (close - (j + 1), close)
            }
            Some(_) => {
                let run = b[j..]
                    .iter()
                    .take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80)
                    .count();
                (run, j + run)
            }
            None => (0, j),
        };
        if len == 0 {
            continue;
        }
        let line = find(end.min(n), &mut newline, b'\n');
        if line != group.0 {
            group = (line, 0);
        }
        group.1 += 4 + len;
        heredocs = heredocs.max(group.1);
    }
    if heredocs == 0 {
        return Ok(());
    }
    // `#{` opens an interpolation; inside it, braces nest until the `}`
    // that closes it.
    let (mut open, mut deepest) = (Vec::<usize>::new(), 0usize);
    let mut i = 0;
    while i < n {
        match b[i] {
            b'#' if b.get(i + 1) == Some(&b'{') => {
                open.push(0);
                deepest = deepest.max(open.len());
                i += 1;
            }
            b'{' => {
                if let Some(top) = open.last_mut() {
                    *top += 1;
                }
            }
            b'}' => match open.last_mut() {
                Some(0) => {
                    open.pop();
                }
                Some(top) => *top -= 1,
                None => {}
            },
            _ => {}
        }
        i += 1;
    }
    // The outermost literal, and one more for margin.
    let literals = deepest + 2;
    if heredocs + 5 * literals > MAX_RUBY_SCANNER_STATE {
        return Err(format!(
            "heredoc delimiters too long to analyse safely (the Ruby grammar's scanner state would exceed {MAX_RUBY_SCANNER_STATE} bytes)"
        ));
    }
    Ok(())
}

/// The time a file of `len` bytes may take to parse: a few seconds, and a
/// second more per 100 KB (real files parse at several MB/s).
pub fn parse_budget(len: usize) -> std::time::Duration {
    std::time::Duration::from_millis(3_000 + (len / 100) as u64)
}

/// Stack size for threads that run the analyzers: an ordinary 8 MB. The
/// syntax-tree walkers keep their own heap stacks, so a tree's depth never
/// grows the call stack.
pub const ANALYSIS_STACK: usize = 8 << 20;

/// Runs `f` on an analysis thread ([`ANALYSIS_STACK`]), carrying the
/// caller's deadline and trace.
pub fn with_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    const STACK: usize = ANALYSIS_STACK;
    // The analysis thread inherits the caller's deadline and trace.
    let deadline = crate::deadline::current();
    let earlier = crate::earlier::current();
    let span = crate::telemetry::current_context();
    std::thread::scope(|s| {
        match std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(s, move || {
                crate::telemetry::with_context(span, || {
                    crate::deadline::scope(deadline, || crate::earlier::scope(earlier, f))
                })
            }) {
            Ok(h) => match h.join() {
                Ok(v) => v,
                Err(p) => std::panic::resume_unwind(p),
            },
            Err(e) => panic!("could not start an analysis thread: {e}"),
        }
    })
}

/// Builds a compiled `GlobSet` from exclude patterns.
pub fn build_exclude_globset(excludes: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in excludes {
        let normalized = pattern.trim_start_matches("./");
        builder.add(
            Glob::new(normalized)
                .with_context(|| format!("Invalid exclude glob pattern: {pattern}"))?,
        );
    }
    builder.build().context("Failed to compile exclude globset")
}

/// Walks the repository respecting `.gitignore` and configured excludes, returning
/// supported source files sorted deterministically by relative path.
pub fn collect_source_files(root: &Path, config: &CodeProofConfig) -> Result<Vec<ScannedFile>> {
    Ok(collect_source_files_reporting(root, config)?.0)
}

/// The source files git tracks that `[project].exclude` leaves out. That is
/// the project's decision, and a reader of the result is told of it.
pub fn excluded_tracked_sources(root: &Path, config: &CodeProofConfig) -> Result<Vec<String>> {
    if config.project.exclude == crate::config::default_excludes() {
        return Ok(Vec::new());
    }
    let excludes = build_exclude_globset(&config.project.exclude)?;
    let mut out: Vec<String> = crate::git::tracked_files(root)
        .files()
        .iter()
        .filter(|p| Language::from_path(p).is_some())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .filter(|p| excludes.is_match(p))
        .collect();
    out.sort();
    Ok(out)
}

/// One sentence on [`excluded_tracked_sources`], or `None` without any.
pub fn excluded_sources_note(root: &Path, config: &CodeProofConfig) -> Result<Option<String>> {
    let left_out = excluded_tracked_sources(root, config)?;
    Ok(left_out.first().map(|first| {
        format!(
            "[project].exclude leaves out {} source file(s) that git tracks, so nothing here covers them (first: {first}).",
            left_out.len()
        )
    }))
}

/// Says which source files lie in the tree that are not in the commit and
/// are no uncommitted change either, since git ignores them or an exclude
/// pattern names them: a run can import them, and a clone does not have them,
/// so that it can fail where this run passed (1.0.0-rc.13 audit). Not said of
/// a directory that git ignores as a whole (packages, an environment, build
/// output), nor of hidden files and type declarations.
pub fn ignored_sources_note(root: &Path, config: &CodeProofConfig) -> Option<String> {
    let built_in = build_exclude_globset(&crate::config::default_excludes()).ok()?;
    let own = build_exclude_globset(&config.project.exclude).ok()?;
    let mut files = crate::git::ignored_files(root);
    files.retain(|p| !built_in.is_match(p));
    let mut excluded = crate::git::unignored_files(root);
    excluded.retain(|p| {
        let own_output = p.starts_with(".codeproof");
        !own_output && (built_in.is_match(p) || own.is_match(p))
    });
    files.extend(excluded);
    files.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        Language::from_path(p).is_some() && !name.starts_with('.') && !name.ends_with(".d.ts")
    });
    let first = crate::term::sanitize(&crate::paths::to_slash(files.first()?));
    Some(format!(
        "{} source file(s) that git ignores, or does not track and an exclude pattern leaves out, were there when the tests ran (first: {first}): the commit does not have them, and in a clean checkout the tests can end differently.",
        files.len()
    ))
}

/// Where to look when findings lie in committed build output or vendored
/// packages, which are scanned since 1.0.0-rc.4: `None` without any.
pub fn build_output_note<'a>(files: impl Iterator<Item = &'a str>) -> Option<String> {
    let built_in = build_exclude_globset(&crate::config::default_excludes()).ok()?;
    let files: Vec<&str> = files.filter(|f| built_in.is_match(f)).collect();
    let first = files.first()?;
    Some(format!(
        "{} finding(s) are in build output or packages that git tracks (first: {first}). If that code is generated or not yours, list it in [project].exclude.",
        files.len()
    ))
}

/// A supported source file that the walk found but could not read: its
/// relative path, language, and why. Such a file is reported unanalysed
/// (CP100), never dropped silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableFile {
    pub rel_path: String,
    pub language: Language,
    pub reason: String,
}

/// Why a production file's placeholders are not all known: a stretch of it
/// that the grammar could not parse holds one (`TODO()`, `todo!()`,
/// `NotImplementedException`) outside every function that was read.
fn placeholder_lost_to_syntax_errors(root: Node<'_>, source: &str) -> Option<String> {
    if !root.has_error() {
        return None;
    }
    let mut lost = None;
    crate::walk::preorder(root, |n, _| {
        let function = matches!(
            n.kind(),
            "function_declaration"
                | "function_item"
                | "function_definition"
                | "method_declaration"
                | "method_definition"
                | "method"
                | "singleton_method"
        );
        if lost.is_some() || function || !n.has_error() {
            return crate::walk::Visit::Skip;
        }
        if !n.is_error() {
            return crate::walk::Visit::Descend;
        }
        // The parser may drop the text it gave up on, so it is read as text.
        for (i, line) in node_text(n, source).lines().enumerate() {
            let at = [
                "TODO(",
                "todo!(",
                "unimplemented!(",
                "throw new NotImplementedException(",
                "throw NotImplementedError(",
                "raise NotImplementedError",
            ]
            .iter()
            .find_map(|m| line.find(m));
            // Not in a comment, a string or a longer name.
            if let Some(at) = at
                && !line[..at].contains("//")
                && !line[..at].contains('#')
                && !line.trim_start().starts_with('*')
                && line[..at].matches('"').count() % 2 == 0
                && !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_')
            {
                lost = Some(format!(
                    "the grammar could not parse the code around the placeholder at line {}, so that function was not checked",
                    n.start_position().row + 1 + i
                ));
                break;
            }
        }
        crate::walk::Visit::Skip
    });
    lost
}

/// Notes each test all of whose assertions only store that they fail, or check
/// something by one of two definitions and nothing by the other (`splits`), and
/// says of one that has none where a failure is lost. `counted` are the
/// assertions of the file, as [`stored::COUNTED`] has them. A `debug_assert!`
/// of Rust vouches for the others only in a build that has it.
fn doubt_stored(
    mut counted: Vec<stored::Counted>,
    (source, rust): (&str, bool),
    splits: &[((u32, u32), String)],
    analysis: &mut crate::model::FileAnalysis,
) {
    let splits: std::collections::HashMap<_, _> =
        splits.iter().map(|(at, two)| (at, two)).collect();
    let debug = |at: &(u32, u32)| {
        let text = source.get(at.0 as usize..at.1 as usize).unwrap_or("");
        let Some((name, _)) = text.split_once('!').filter(|_| rust) else {
            return false;
        };
        // `std::debug_assert_eq!`, not `debug_assert_paid!` or `check(debug_assert!(…))`
        let last = name
            .trim_end()
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'));
        let last = last.into_iter().next().unwrap_or("");
        let known = matches!(last, "debug_assert" | "debug_assert_eq" | "debug_assert_ne");
        known && !name.contains(['(', '{', '['])
    };
    counted.sort_unstable();
    let mut caught = std::collections::HashSet::new();
    for t in &analysis.tests {
        let first = counted.partition_point(|c| c.0 < t.line);
        let of = counted[first..].iter();
        let of = of.take_while(|c| c.0 <= t.end_line);
        let mut of = of.filter_map(|c| Some((c.1?, &c.2))).peekable();
        if of.peek().is_none() && first < counted.len() && counted[first].0 <= t.end_line {
            caught.insert(t.line);
        } else if of.peek().is_some() {
            let mut by = None;
            // By none of these is it certain that the test can fail.
            let (mut lost, mut built) = (false, false);
            if of.all(|(stored, at)| {
                let two = splits.get(&at).copied();
                by = by.or(two);
                let doubted = stored || two.is_some();
                lost |= doubted;
                built |= !doubted;
                doubted || debug(at)
            }) {
                match by {
                    _ if built && lost => analysis.only_debug.push(t.line),
                    Some(two) => analysis.split_checks.push((t.line, two.clone())),
                    None if lost => analysis.rebound.push((t.line, 0)),
                    None => {}
                }
            }
        }
    }
    for f in &mut analysis.findings {
        if caught.contains(&f.line) && stored::is_bare(f) && f.message.ends_with("assertions") {
            f.message.push_str(": a failure there is caught and goes no further. Raise the error again where it is caught");
        }
    }
}

/// Marks each Python or Ruby test that a later binding of its name replaces.
fn mark_replaced_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    ruby: bool,
    analysis: &mut crate::model::FileAnalysis,
) {
    let replaced = rebound::rebound(root, source, ruby);
    let rebound::Rebound { surely, perhaps } = &replaced;
    if surely.is_empty() && perhaps.is_empty() {
        return;
    }
    let lines: Vec<&str> = source.lines().collect();
    for t in analysis.tests.iter_mut().filter(|t| !t.skipped) {
        let Some(by) = surely.get(&t.line) else {
            if let Some(by) = perhaps.get(&t.line) {
                analysis.rebound.push((t.line, *by));
            }
            continue;
        };
        t.skipped = true;
        let again = lines.get(by - 1).unwrap_or(&"").trim_start();
        let again = again.trim_start_matches("async ");
        let why = match again.split_whitespace().next() {
            _ if *by == t.line => "what it is defined under never holds".to_string(),
            Some("def" | "class") => format!("the definition at line {by} replaces it"),
            _ => format!("the statement at line {by} replaces it"),
        };
        analysis.findings.push(Finding {
            kind: FindingKind::SkippedTest,
            severity: Severity::High,
            confidence: Confidence::High,
            file: file.to_string(),
            line: t.line,
            column: 1,
            symbol: t.name.clone(),
            message: format!("Test `{}` never runs: {why}", t.name),
            snippet: clip_snippet(lines.get(t.line - 1).unwrap_or(&"").trim()),
        });
    }
}

/// Why a file's tests are not all known: a stretch of it that the grammar
/// could not parse holds a test declaration, which no rule then sees.
///
/// Read only for the languages that mark a test by annotation or attribute,
/// where the marker's text says so. A syntax error elsewhere (the grammars
/// trail the languages) loses no test and is not reported.
fn tests_lost_to_syntax_errors(
    language: Language,
    root: tree_sitter::Node<'_>,
    source: &str,
    found: &[crate::model::TestCase],
) -> Option<String> {
    let markers: &[&str] = match language {
        Language::Java | Language::Kotlin => &[
            "@Test",
            "@ParameterizedTest",
            "@RepeatedTest",
            "@TestFactory",
        ],
        Language::CSharp => &[
            "[Test",
            "[TestMethod",
            "[TestCase",
            "[TestCaseSource",
            "[DataTestMethod",
            "[Fact",
            "[Theory",
        ],
        _ => return None,
    };
    if !root.has_error() {
        return None;
    }
    // `@Test`, not `@TestInstance`: the whole name.
    let mut at: Vec<usize> = markers
        .iter()
        .flat_map(|m| source.match_indices(m).map(|(at, m)| (at, at + m.len())))
        .filter(|&(_, end)| !source[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        .map(|(at, _)| at)
        .collect();
    at.sort_unstable();
    if at.is_empty() {
        return None;
    }
    // A comment or a string may talk about `@Test`.
    let mut text = Vec::new();
    crate::walk::preorder(root, |n, _| {
        if n.kind().contains("comment") || n.kind().contains("string") {
            text.push((n.start_byte(), n.end_byte()));
            return crate::walk::Visit::Skip;
        }
        crate::walk::Visit::Descend
    });
    let mut marked: Vec<usize> = Vec::new();
    let (mut line, mut read) = (1, 0);
    for at in at {
        line += source[read..at].matches('\n').count();
        read = at;
        let i = text.partition_point(|&(_, end)| end <= at);
        // In code the parser gave up on, a comment may not be a node.
        let before = source[..at].rsplit('\n').next().unwrap_or("");
        let commented =
            before.contains("//") || before.contains("/*") || before.trim_start().starts_with('*');
        let quoted = commented || text.get(i).is_some_and(|&(start, _)| start <= at);
        if !quoted && marked.last() != Some(&line) {
            marked.push(line);
        }
    }
    // Where each test that was read is declared: from its first annotation
    // to its name.
    let lines: Vec<&str> = source.lines().collect();
    let declared: Vec<(usize, usize)> = found
        .iter()
        .map(|t| {
            let name = t.name.rsplit('.').next().unwrap_or(&t.name);
            let named = lines
                .iter()
                .skip(t.line.saturating_sub(1))
                .take(50)
                .position(|l| l.contains(name));
            (t.line, t.line + named.unwrap_or(0))
        })
        .collect();
    // A marker whose test was read all the same: it is one of its
    // annotations, or the test starts below it, before the next marker.
    let lost = |line: usize| {
        if declared
            .iter()
            .any(|&(first, last)| first <= line && line <= last)
        {
            return false;
        }
        let next = marked.iter().find(|&&m| m > line).copied();
        !found
            .iter()
            .any(|t| t.line >= line && next.is_none_or(|m| t.line < m))
    };
    let mut line = None;
    crate::walk::preorder(root, |n, _| {
        if n.is_error() {
            let (first, last) = (n.start_position().row + 1, n.end_position().row + 1);
            let from = marked.partition_point(|&m| m < first);
            line = marked[from..]
                .iter()
                .take_while(|&&m| m <= last)
                .copied()
                .find(|&m| lost(m));
            return if line.is_some() {
                crate::walk::Visit::Stop
            } else {
                crate::walk::Visit::Skip
            };
        }
        if n.has_error() {
            crate::walk::Visit::Descend
        } else {
            crate::walk::Visit::Skip
        }
    });
    line.map(|l| {
        format!(
            "the {} grammar could not parse the code around the test declared at line {l}, so that test was not checked",
            language.display_name()
        )
    })
}

/// Reads a source file for analysis. UTF-16 is decoded by its byte-order
/// mark, as compilers do; other bytes that are not valid UTF-8 (a Latin-1
/// comment, say) are decoded lossily, so the file is still analysed rather
/// than skipped.
///
/// A file still holding NUL characters is an error: it is not the text a
/// parser would be reading (UTF-16 with no mark, a binary file), and an
/// empty analysis of it would look like a clean one.
pub fn read_source_lossy(path: &Path) -> std::io::Result<String> {
    let text = source_lossy(crate::paths::read(path)?);
    if text.contains('\0') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "it holds NUL characters, so it is not source text in UTF-8, or in UTF-16 with a byte-order mark",
        ));
    }
    Ok(text)
}

fn source_lossy(bytes: Vec<u8>) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|&c| unit(c)).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, u16::from_be_bytes)
    } else {
        match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        }
    }
}

/// The project's source files: every one git tracks, and every untracked
/// one that no ignore pattern and no built-in exclude covers. Only an
/// exclude the project wrote itself leaves a tracked file out
/// ([`excluded_tracked_sources`]). Also returned: the files that could not
/// be read, or that may have been left out wrongly.
pub fn collect_source_files_reporting(
    root: &Path,
    config: &CodeProofConfig,
) -> Result<(Vec<ScannedFile>, Vec<UnreadableFile>)> {
    let mut unreadable = Vec::new();
    // The built-in list names where builds and caches put their output.
    let built_in = config.project.exclude == crate::config::default_excludes();
    let excludes = build_exclude_globset(&config.project.exclude)?;
    let mut files = Vec::new();
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());

    // `.gitignore` keeps build output out of a scan, but only git's own
    // patterns count (an `.ignore` file is a search tool's setting), and a
    // tracked file is part of the project whatever pattern matches it.
    let walk = |honour_ignores: bool| {
        WalkBuilder::new(root)
            .hidden(false)
            .ignore(false)
            .git_ignore(honour_ignores)
            .git_global(false)
            .git_exclude(honour_ignores)
            .build()
            .filter_map(|entry| entry.ok().map(|e| e.into_path()))
    };
    let tracked = crate::git::tracked_files(root);
    let tracked_paths: std::collections::HashSet<PathBuf> =
        tracked.files().iter().map(|rel| root.join(rel)).collect();
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut seen = std::collections::HashSet::new();
    let mut read = std::collections::HashSet::new();
    let mut links = Vec::new();

    for path in walk(true).chain(tracked_paths.iter().cloned()) {
        crate::deadline::check()?;
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() || !seen.insert(path.clone()) {
            continue;
        }
        let rel = relative(&path);
        let Some(language) = Language::from_path(&path) else {
            continue;
        };
        if excludes.is_match(&rel) && !(built_in && tracked_paths.contains(&path)) {
            continue;
        }
        // The go tool ignores `testdata/` directories: Go files there are
        // fixtures (often deliberately broken), never built or tested.
        if language == Language::Go && rel.split('/').any(|seg| seg == "testdata") {
            continue;
        }
        let target = fs::canonicalize(&path).ok();
        // A file reached through a linked directory is outside the tree.
        let inside = target
            .as_ref()
            .is_some_and(|c| c.starts_with(&canonical_root));
        // Symlinks are never followed: a link could point outside the
        // repository (its target would be read and reported) or loop. One
        // to another source file of the tree loses nothing, since that file
        // is scanned itself; any other is source this scan did not read.
        if meta.file_type().is_symlink() {
            let is_source = target
                .as_ref()
                .is_some_and(|c| c.is_dir() || Language::from_path(c).is_some());
            // Emacs marks a file being edited with a dangling `.#name` link.
            let editor_lock = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".#"));
            let unread = UnreadableFile {
                rel_path: rel,
                language,
                reason: "it is a symbolic link to something that is not a source file of this tree, and links are not followed".to_string(),
            };
            match target {
                _ if editor_lock => {}
                // Whether that file is scanned is known once the walk ends.
                Some(target) if inside && is_source => links.push((target, unread)),
                _ => unreadable.push(unread),
            }
            continue;
        }
        if !meta.is_file() || !inside {
            continue;
        }

        let source = match read_source_lossy(&path) {
            Ok(s) => s,
            Err(e) => {
                unreadable.push(UnreadableFile {
                    rel_path: rel,
                    language,
                    reason: format!("the file could not be read: {e}"),
                });
                continue;
            }
        };

        read.extend(target);
        files.push(ScannedFile {
            abs_path: path,
            rel_path: rel,
            language,
            source,
        });
    }

    // The target of a link may be left out itself, ignored and untracked.
    for (target, mut link) in links {
        if !target.is_dir() && !read.contains(&target) {
            link.reason = "it is a symbolic link to a file that this scan leaves out, and links are not followed".to_string();
            unreadable.push(link);
        }
    }
    // Git cannot say which files it tracks, so a source file that was left
    // out may be part of the project: say so once, not for each of them.
    if let crate::git::Tracked::Unknown(why) = &tracked {
        let left_out = walk(false).find_map(|path| {
            let language = Language::from_path(&path)?;
            let rel = relative(&path);
            let by_exclude = excludes.is_match(&rel);
            let left_out = if by_exclude {
                built_in && !rel.starts_with(".git/")
            } else {
                !seen.contains(&path)
            };
            let is_file = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
            (left_out && is_file).then_some((rel, language))
        });
        if let Some((rel_path, language)) = left_out {
            unreadable.push(UnreadableFile {
                rel_path,
                language,
                reason: format!(
                    "an ignore pattern or a built-in exclude covers it, and git could not say whether it is tracked ({why}); other files may be left out in the same way. Install git, or list this directory in git's safe.directory"
                ),
            });
        }
    }
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    unreadable.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok((files, unreadable))
}

/// What the paths of a scan begin with in the project around it: `tests/unit/`
/// where that directory of a project is scanned by itself. The project is the
/// nearest directory above that has a manifest or a repository. Nothing where
/// there is none, for a project of its own, and for one that tests are given
/// as data.
fn within_project(files: &[ScannedFile]) -> Option<String> {
    const PROJECT: &str = ".git codeproof.toml package.json pyproject.toml setup.py setup.cfg \
         requirements.txt Cargo.toml go.mod pom.xml build.gradle build.gradle.kts Gemfile";
    let first = files.first()?;
    let depth = Path::new(&first.rel_path).components().count();
    let root = first.abs_path.ancestors().nth(depth)?.canonicalize().ok()?;
    let is_project = |d: &Path| PROJECT.split_whitespace().any(|m| d.join(m).exists());
    if is_project(&root) || !root.join(&first.rel_path).exists() {
        return None;
    }
    let project = root.ancestors().skip(1).find(|d| is_project(d))?;
    let inside = root.strip_prefix(project).ok()?;
    let inside = inside.to_str()?.replace('\\', "/");
    let data = |d: &str| matches!(d, "fixtures" | "fixture" | "testdata" | "data" | "examples");
    (!inside.split('/').any(data)).then(|| format!("{inside}/"))
}

/// The files that only their place in the project around the scanned directory
/// shows to be test code, where tests stand in it that no directory below it
/// is for.
fn tests_by_place(files: &[ScannedFile]) -> std::collections::BTreeSet<&str> {
    let Some(above) = within_project(files) else {
        return Default::default();
    };
    let is_test = |p: &str| Language::is_test_file(Path::new(p));
    // An application that is kept there has its own, or none.
    let beside = |f: &ScannedFile| {
        let path = f.rel_path.as_str();
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        is_test(name) && !is_test(&format!("{dir}/main.py"))
    };
    if !files.iter().any(beside) {
        return Default::default();
    }
    let paths = files.iter().map(|f| f.rel_path.as_str());
    paths
        .filter(|p| !is_test(p) && is_test(&format!("{above}{p}")))
        .collect()
}

/// The files that are test code by where they are in the project around the
/// scanned directory, and the Rust files that are by declaration rather than by name:
/// the file of an out-of-line `#[cfg(test)] mod tests;` (`src/tests.rs`,
/// `src/x/tests.rs`, `src/x/tests/mod.rs`) and every file of that module's
/// directory. Their path alone does not say they are tests.
pub fn declared_test_modules(files: &[ScannedFile]) -> std::collections::BTreeSet<String> {
    use std::collections::BTreeSet;
    let rust: BTreeSet<&str> = files
        .iter()
        .filter(|f| f.language == Language::Rust)
        .map(|f| f.rel_path.as_str())
        .collect();
    let mut out = BTreeSet::new();
    out.extend(tests_by_place(files).into_iter().map(str::to_string));
    // Declarations found in test modules make more test modules: read
    // until nothing new turns up (each file at most once).
    let mut queue: Vec<&ScannedFile> = files
        .iter()
        .filter(|f| {
            // `#[cfg(all(test, unix))]` as well.
            f.language == Language::Rust && f.source.contains("cfg") && f.source.contains("test")
        })
        .collect();
    let mut done: BTreeSet<&str> = BTreeSet::new();
    while let Some(f) = queue.pop() {
        if !done.insert(f.rel_path.as_str()) {
            continue;
        }
        let in_test = out.contains(&f.rel_path);
        for (dir, name) in rust_test_mod_decls(f, in_test) {
            let file = format!("{dir}{name}.rs");
            let mod_rs = format!("{dir}{name}/mod.rs");
            let sub = format!("{dir}{name}/");
            let mut found = Vec::new();
            for c in [&file, &mod_rs] {
                if rust.contains(c.as_str()) {
                    found.push(c.clone());
                }
            }
            found.extend(
                rust.iter()
                    .filter(|p| p.starts_with(&sub))
                    .map(|p| (*p).to_string()),
            );
            for p in found {
                if out.insert(p.clone())
                    && let Some(g) = files.iter().find(|g| g.rel_path == p)
                {
                    // A declared test module's own `mod x;` lines are test
                    // modules too: read it (again, if read already).
                    done.remove(g.rel_path.as_str());
                    queue.push(g);
                }
            }
        }
    }
    out
}

/// The files of `declared` that are test code wherever they are built: not
/// `store.rs` of a `#[cfg(test)] mod store;` in `main.rs` when `lib.rs` says
/// `pub mod store;`, nor what is below it.
fn only_in_tests(
    files: &[ScannedFile],
    declared: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let by_path: std::collections::HashMap<&str, &ScannedFile> = files
        .iter()
        .filter(|f| f.language == Language::Rust)
        .map(|f| (f.rel_path.as_str(), f))
        .collect();
    // The files that declare the modules of a directory: `a/lib.rs`, `a.rs`.
    let mut plain: std::collections::HashMap<String, Vec<String>> = Default::default();
    let mut shared: Vec<String> = Vec::new();
    for path in declared.iter().filter(|p| by_path.contains_key(p.as_str())) {
        let of = path.strip_suffix("/mod.rs").or(path.strip_suffix(".rs"));
        let Some(of) = of else { continue };
        let (dir, name) = of.rsplit_once('/').map_or(("", of), |(d, n)| (d, n));
        let base = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let names = plain.entry(base).or_insert_with_key(|base| {
            let roots = ["lib.rs", "main.rs", "mod.rs"].map(|r| format!("{base}{r}"));
            (roots.into_iter().chain([format!("{dir}.rs")]))
                .filter(|p| !declared.contains(p))
                .filter_map(|p| by_path.get(p.as_str()))
                .flat_map(|f| rust_mod_decls(f, false))
                .filter(|(at, _, test)| !test && at == base)
                .map(|(_, name, _)| name)
                .collect()
        });
        if names.iter().any(|n| n == name) {
            shared.push(of.to_string());
        }
    }
    let is_shared = |p: &str| {
        shared.iter().any(|s| {
            p.strip_prefix(s.as_str())
                .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
        })
    };
    let own = declared.iter().filter(|p| !is_shared(p));
    own.cloned().collect()
}

/// Of [`rust_mod_decls`], those that are test
/// code: under `#[cfg(test)]`, inside an inline `#[cfg(test)]` module, or
/// any declaration when the whole file is test code (`all`). Each is the
/// directory its file lives in (with a trailing `/`) and its name.
fn rust_test_mod_decls(f: &ScannedFile, all: bool) -> Vec<(String, String)> {
    let all = rust_mod_decls(f, all).into_iter();
    all.filter(|(_, _, test)| *test)
        .map(|(dir, name, _)| (dir, name))
        .collect()
}

/// The out-of-line module declarations (`mod name;`) in `f`, and whether each
/// is test code.
fn rust_mod_decls(f: &ScannedFile, all: bool) -> Vec<(String, String, bool)> {
    // Most files declare none, and need not be parsed to say so.
    let declares = f.source.match_indices("mod").any(|(i, _)| {
        let mut after = f.source[i..].chars().take(200);
        after.find(|c| matches!(c, ';' | '{')) != Some('{')
    });
    if !declares {
        return Vec::new();
    }
    let Ok(tree) = parse_guarded(Language::Rust, &f.source) else {
        return Vec::new();
    };
    let src = f.source.as_str();
    let path = f.rel_path.as_str();
    let (parent, file_name) = path.rsplit_once('/').unwrap_or(("", path));
    let parent = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}/")
    };
    // Where this file's child modules live.
    let base = match file_name {
        "lib.rs" | "main.rs" | "mod.rs" => parent,
        other => format!("{parent}{}/", other.trim_end_matches(".rs")),
    };
    let mut out = Vec::new();
    // (node, module directory, inside a test module)
    let mut stack = vec![(tree.root_node(), base, all)];
    while let Some((n, dir, test)) = stack.pop() {
        let mut w = n.walk();
        // The attributes just read, which belong to the next item.
        let (mut cfg_test, mut path_attr) = (false, false);
        for c in n.named_children(&mut w) {
            match c.kind() {
                "attribute_item" => {
                    let t: String = node_text(c, src)
                        .chars()
                        .filter(|ch| !ch.is_whitespace())
                        .collect();
                    cfg_test |= crate::language::rust_cfg_is_test(&t);
                    path_attr |= t.starts_with("#[path");
                    continue;
                }
                "line_comment" | "block_comment" => continue,
                _ => {}
            }
            let (item_cfg_test, has_path_attr) = (cfg_test, path_attr);
            (cfg_test, path_attr) = (false, false);
            if c.kind() != "mod_item" {
                continue;
            }
            let Some(name) = c.child_by_field_name("name") else {
                continue;
            };
            let name = node_text(name, src)
                .trim()
                .trim_start_matches("r#")
                .to_string();
            let is_test = test || item_cfg_test;
            match c.child_by_field_name("body") {
                Some(body) => stack.push((body, format!("{dir}{name}/"), is_test)),
                // A `#[path = "..."]` module lives elsewhere: not resolved.
                None if !has_path_attr => out.push((dir.clone(), name, is_test)),
                None => {}
            }
        }
    }
    out
}

/// How a repository is analysed: the number of worker threads and where
/// (if anywhere) per-file results are cached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalysisOptions {
    /// Worker threads; 0 means one per available core.
    pub jobs: usize,
    /// Directory of the per-file analysis cache; `None` disables it.
    pub cache_dir: Option<PathBuf>,
}

impl AnalysisOptions {
    pub fn new(jobs: usize, cache_dir: Option<PathBuf>) -> Self {
        Self { jobs, cache_dir }
    }
}

/// Counters from one repository analysis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalysisStats {
    pub cache_hits: usize,
    pub cache_misses: usize,
    /// True when the symbol index was replayed from the cache.
    pub index_reused: bool,
    /// Time spent on the symbol index, in microseconds.
    pub index_micros: u64,
}

static DEFAULT_OPTIONS: std::sync::RwLock<Option<AnalysisOptions>> = std::sync::RwLock::new(None);

/// Sets the options [`analyze_repo`] uses for the rest of the process (the
/// command-line `--jobs` and `--no-cache` flags). Library callers that set
/// nothing get every core and no cache.
pub fn set_default_analysis_options(options: AnalysisOptions) {
    if let Ok(mut slot) = DEFAULT_OPTIONS.write() {
        *slot = Some(options);
    }
}

fn default_analysis_options() -> AnalysisOptions {
    DEFAULT_OPTIONS
        .read()
        .ok()
        .and_then(|o| o.clone())
        .unwrap_or_default()
}

/// The worker count `jobs` resolves to: itself, or one per core for 0.
pub fn effective_jobs(jobs: usize) -> usize {
    if jobs > 0 {
        jobs
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }
}

/// How many analysis workers fit an address-space limit (`ulimit -v`):
/// their stacks, and what the allocator reserves for each thread, may take at
/// most half of it, leaving the rest to the program and the parsers. A
/// thread that starts with nothing left aborts the process. Unlimited when no
/// limit is set.
fn workers_within_address_space() -> usize {
    #[cfg(unix)]
    {
        /// What glibc maps for a thread's own arena, before it trims it.
        const ARENA: u128 = 128 << 20;
        let mut lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit only writes the struct it is given.
        let ok = unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut lim) } == 0;
        if ok && lim.rlim_cur != libc::RLIM_INFINITY {
            let budget = (lim.rlim_cur as u128) / 2;
            return ((budget / (ANALYSIS_STACK as u128 + ARENA)) as usize).max(1);
        }
    }
    usize::MAX
}

/// Applies `f` to every item on up to `jobs` threads (each with the
/// analysis stack, [`ANALYSIS_STACK`]) and returns the results in item order, whatever order
/// the workers finished in.
pub fn par_map<T: Sync, R: Send>(items: &[T], jobs: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let jobs = effective_jobs(jobs)
        .min(items.len().max(1))
        .min(workers_within_address_space());
    if jobs <= 1 {
        return items.iter().map(&f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut slots: Vec<Option<R>> = Vec::with_capacity(items.len());
    slots.resize_with(items.len(), || None);
    let deadline = crate::deadline::current();
    let earlier = crate::earlier::current();
    let span = crate::telemetry::current_context();
    let work = || {
        crate::telemetry::with_context(span.clone(), || {
            crate::deadline::scope(deadline, || {
                crate::earlier::scope(earlier.clone(), || {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        out.push((i, f(item)));
                    }
                    out
                })
            })
        })
    };
    let done = std::thread::scope(|s| {
        // Workers share one work index, so however many start, every item
        // is processed. A worker that cannot start (address-space or
        // thread limits) only lowers the parallelism; if none starts, the
        // work runs on one analysis thread, as before 0.28.
        let mut handles = Vec::with_capacity(jobs);
        for _ in 0..jobs {
            match std::thread::Builder::new()
                .stack_size(ANALYSIS_STACK)
                .spawn_scoped(s, work)
            {
                Ok(h) => handles.push(h),
                Err(_) => break,
            }
        }
        if handles.is_empty() {
            return with_large_stack(work);
        }
        handles
            .into_iter()
            .flat_map(|h| match h.join() {
                Ok(v) => v,
                Err(p) => std::panic::resume_unwind(p),
            })
            .collect::<Vec<_>>()
    });
    for (i, r) in done {
        slots[i] = Some(r);
    }
    slots
        .into_iter()
        .map(|r| r.expect("every item is processed exactly once"))
        .collect()
}

/// Analyzes all supported source files in `root`, with the process-wide
/// options (see [`set_default_analysis_options`]).
pub fn analyze_repo(
    root: &Path,
    config: &CodeProofConfig,
) -> Result<(Vec<ScannedFile>, Vec<FileAnalysis>)> {
    let (files, analyses, _) = analyze_repo_with(root, config, &default_analysis_options())?;
    Ok((files, analyses))
}

/// Analyzes all supported source files in `root` on `options.jobs` workers,
/// replaying unchanged files from the cache when one is configured. The
/// result does not depend on the worker count or on the cache.
pub fn analyze_repo_with(
    root: &Path,
    config: &CodeProofConfig,
    options: &AnalysisOptions,
) -> Result<(Vec<ScannedFile>, Vec<FileAnalysis>, AnalysisStats)> {
    let (files, unreadable) = collect_source_files_reporting(root, config)?;
    let (analyses, stats) = analyze_files(&files, &unreadable, config, options)?;
    Ok((files, analyses, stats))
}

/// What [`findings_caused_elsewhere`] found.
#[derive(Debug, Default)]
pub struct CausedElsewhere {
    /// The findings that were not there before the change.
    pub findings: Vec<Finding>,
    /// Changed submodules whose earlier files git could not give: `findings`
    /// holds every finding of a file that names one.
    pub unreadable: Vec<String>,
    /// Changed submodules that are not checked out. They have files on
    /// neither side, so nothing here is known to come from them.
    pub absent: Vec<String>,
    /// Why the base could not be judged by its own configuration: `findings`
    /// holds all that were given.
    pub not_judged: Option<String>,
}

/// The findings of `analyses` in files the change since `base` leaves alone
/// that were not there before it: what the change does to code elsewhere,
/// such as a test whose shared helper no longer asserts anything, or one that
/// a changed `pytest.ini` no longer has collected. The project is analysed as
/// it was: with the base's version of every file that the change touches,
/// sources and configuration alike, those of a changed submodule included.
pub fn findings_caused_elsewhere(
    root: &Path,
    config_path: Option<&Path>,
    config: &CodeProofConfig,
    files: &[ScannedFile],
    findings: &[Finding],
    base: &str,
) -> Result<CausedElsewhere> {
    if findings.is_empty() {
        return Ok(CausedElsewhere::default());
    }
    let commit = crate::git::resolve_base(root, base)?;
    let changed: std::collections::BTreeSet<String> = crate::git_diff::changed_files(root, base)?
        .into_iter()
        .collect();
    let outside: Vec<String> = crate::git_diff::changed_files_outside(root, base)?;
    let mut submodules = crate::git_diff::changed_submodules(root, &commit, &changed, |p| {
        Language::from_path(Path::new(p)).is_some() || crate::earlier::may_configure(p)
    })?;
    // git names a changed submodule, not the files in it.
    let is_changed = |path: &str| {
        std::iter::successors(Some(path), |p| p.rsplit_once('/').map(|(dir, _)| dir))
            .any(|p| changed.contains(p))
    };

    // A `package.json` or a `pom.xml` above the project counts, too.
    let up = crate::git::top_and_prefix(root).map_or(String::new(), |(_, below)| {
        "../".repeat(below.matches('/').count())
    });
    let outside: Vec<String> = outside.iter().map(|p| format!("{up}{p}")).collect();
    let asked: Vec<&str> = changed
        .iter()
        .chain(&outside)
        .map(String::as_str)
        .filter(|p| crate::earlier::may_configure(p))
        .collect();
    let mut earlier = crate::earlier::Earlier::read(root, &commit, &asked)?;
    let not_read = |p: &String| submodules.unreadable.contains(p) || submodules.absent.contains(p);
    for path in changed.iter().filter(|p| !not_read(p)) {
        if root.join(path).is_dir() {
            earlier.replace(&root.join(path));
        }
    }
    for (path, bytes) in &mut submodules.files {
        if crate::earlier::may_configure(path) {
            // Only what is no source is asked for there alone.
            let bytes = match Language::from_path(Path::new(path)) {
                Some(_) => bytes.clone(),
                None => std::mem::take(bytes),
            };
            earlier.add(&root.join(&*path), bytes);
        }
    }
    let earlier = std::sync::Arc::new(earlier);

    let judged = crate::earlier::scope(Some(earlier), || -> Result<Vec<FileAnalysis>> {
        let was = CodeProofConfig::load_earlier(root, config_path)?;
        let excludes = build_exclude_globset(&was.project.exclude)?;
        let built_in = was.project.exclude == crate::config::default_excludes();
        let options = default_analysis_options();
        // A tracked file is left out only by an exclude the project wrote.
        let read = |p: &str| {
            (built_in || !excludes.is_match(p))
                .then(|| Language::from_path(Path::new(p)))
                .flatten()
        };
        // What the project left out then is not what it leaves out now.
        let others = (was.project.exclude != config.project.exclude)
            .then(|| collect_source_files_reporting(root, &was))
            .transpose()?;
        let now = others.as_ref().map_or(files, |(files, _)| files);
        let mut before: Vec<ScannedFile> = now
            .iter()
            .filter(|f| !is_changed(&f.rel_path))
            .cloned()
            .collect();
        before.extend(submodules.files.iter().filter_map(|(path, bytes)| {
            Some(ScannedFile {
                abs_path: root.join(path),
                language: read(path)?,
                rel_path: path.clone(),
                source: source_lossy(bytes.clone()),
            })
        }));
        let of_base: Vec<(&String, Language)> =
            changed.iter().filter_map(|p| Some((p, read(p)?))).collect();
        before.extend(
            par_map(&of_base, options.jobs, |(path, language)| {
                let out = crate::git::hardened_git(root)
                    .args(["cat-file", "blob", &format!("{commit}:./{path}")])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())?;
                Some(ScannedFile {
                    abs_path: root.join(path),
                    rel_path: (*path).clone(),
                    language: *language,
                    source: source_lossy(out.stdout),
                })
            })
            .into_iter()
            .flatten(),
        );
        before.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(analyze_files(&before, &[], &was, &options)?.0)
    });
    let analyses = match judged {
        Ok(a) => a,
        Err(e) if e.is::<crate::deadline::Exceeded>() => return Err(e),
        // Nothing is said to be old that was not found to be.
        Err(e) => {
            return Ok(CausedElsewhere {
                findings: findings.to_vec(),
                unreadable: submodules.unreadable,
                absent: submodules.absent,
                not_judged: Some(format!("{e:#}")),
            });
        }
    };
    // What a changed submodule held that git could not give cannot be
    // compared: nothing that may use it is said to be old.
    let unknown: std::collections::BTreeSet<&str> = files
        .iter()
        .filter(|f| {
            submodules
                .unreadable
                .iter()
                .any(|s| names_path(&f.source, s))
        })
        .map(|f| f.rel_path.as_str())
        .collect();
    // The line stays the same in a file that is left alone; two findings of
    // one kind can stand on it, and one can become worse.
    let key = |f: &Finding| {
        (
            f.file.clone(),
            f.line,
            f.kind.slug(),
            f.symbol.clone(),
            f.severity,
        )
    };
    let old: std::collections::BTreeSet<_> = analyses
        .into_iter()
        .flat_map(|a| a.findings)
        .map(|f| key(&crate::verifier::sanitize_finding(f)))
        .collect();
    Ok(CausedElsewhere {
        findings: findings
            .iter()
            .filter(|f| !old.contains(&key(f)) || unknown.contains(f.file.as_str()))
            .cloned()
            .collect(),
        unreadable: submodules.unreadable,
        absent: submodules.absent,
        not_judged: None,
    })
}

/// Whether a file refers to the directory `path`: its last name is part of a
/// path or of an import (`require('./shared/helpers')`, `from shared import`).
fn names_path(source: &str, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let in_path = |c: char| matches!(c, '/' | '\\' | '"' | '\'' | '`');
    source.lines().filter(|l| l.contains(name)).any(|line| {
        let imports = [
            "import", "from", "use", "mod", "pub", "require", "include", "using",
        ]
        .iter()
        .any(|w| line.trim_start().starts_with(w));
        line.match_indices(name).any(|(at, _)| {
            let before = line[..at].chars().next_back();
            let after = line[at + name.len()..].chars().next();
            !before.is_some_and(in_word)
                && !after.is_some_and(in_word)
                && (imports || before.is_some_and(in_path) || after.is_some_and(in_path))
        })
    })
}

fn analyze_files(
    files: &[ScannedFile],
    unreadable: &[UnreadableFile],
    config: &CodeProofConfig,
    options: &AnalysisOptions,
) -> Result<(Vec<FileAnalysis>, AnalysisStats)> {
    let declared_tests = declared_test_modules(files);
    let jobs = options.jobs;
    let cache = options
        .cache_dir
        .as_deref()
        .and_then(crate::analysis_cache::AnalysisCache::new);
    with_large_stack(|| -> Result<(Vec<FileAnalysis>, AnalysisStats)> {
        crate::deadline::check()?;
        let ts_helpers = crate::dataflow::resolve_ts_helper_exports(files);
        let command = config.project.test_command.as_deref();
        let setup = setup::Setup::read(files, command).about(files, config);
        let mut packages = PackageIndex::build_for(files, jobs, cache.as_ref(), setup);
        crate::deadline::check()?;
        packages.set_packs(
            crate::packs::vocabulary(&config.framework_packs).map_err(|e| anyhow::anyhow!(e))?,
        );
        packages.set_markers(
            crate::packs::project_markers(&config.framework_packs)
                .map_err(|e| anyhow::anyhow!(e))?,
        );
        let ts_digest = crate::analysis_cache::digest_debug(&ts_helpers);
        let outcomes = par_map(files, jobs, |file| {
            // Between files: past the deadline, stop instead of starting another.
            if let Err(e) = crate::deadline::check() {
                return (Err(e), false);
            }
            let package = packages.for_file(file).or_else(|| go_package_of_one(file));
            let package = package.as_ref();
            let declared_test = declared_tests.contains(&file.rel_path);
            let key = cache.as_ref().map(|_| {
                crate::analysis_cache::key(
                    file,
                    &format!(
                        "{}{}",
                        crate::analysis_cache::digest_debug(&package),
                        if declared_test { "#declared-test" } else { "" }
                    ),
                    if matches!(
                        file.language,
                        Language::TypeScript | Language::Tsx | Language::JavaScript
                    ) {
                        &ts_digest
                    } else {
                        ""
                    },
                )
            });
            if let (Some(c), Some(k)) = (&cache, &key)
                && let Some(hit) = c.get(k, &file.rel_path)
            {
                return (Ok(hit), true);
            }
            let mut analysis = analyze_contained(file, &ts_helpers, package, declared_test);
            if let Err(e) = crate::deadline::check() {
                return (Err(e), false);
            }
            // What others take from it could not be read.
            if let Ok(a) = &mut analysis
                && a.unanalyzed.is_none()
                && packages.unread.contains(&file.rel_path)
            {
                *a = unanalysed(&a.path, a.language, a.is_test_file, TOO_MUCH.into());
            }
            if let (Some(c), Some(k), Ok(a)) = (&cache, &key, &analysis) {
                c.put(k, a);
            }
            (analysis, false)
        });
        let timing = packages.index_timing();
        let mut stats = AnalysisStats {
            index_reused: timing.reused,
            index_micros: timing.micros,
            ..AnalysisStats::default()
        };
        let mut analyses = Vec::with_capacity(outcomes.len());
        // The first error in file order, so the message is the same for
        // every worker count.
        for (analysis, hit) in outcomes {
            if cache.is_some() {
                if hit {
                    stats.cache_hits += 1;
                } else {
                    stats.cache_misses += 1;
                }
            }
            analyses.push(analysis?);
        }
        if !unreadable.is_empty() {
            for u in unreadable {
                let is_test_file = Language::is_test_file(Path::new(&u.rel_path));
                let why = u.reason.clone();
                analyses.push(unanalysed(&u.rel_path, u.language, is_test_file, why));
            }
            analyses.sort_by(|a, b| a.path.cmp(&b.path));
        }
        Ok((analyses, stats))
    })
}

/// The tags of `tests` that are about subtests. Only files with such a tag
/// are analysed again, to see what their subtests check.
pub(crate) fn subtest_tags(
    files: &[ScannedFile],
    tests: &[crate::model::TestCase],
    config: &CodeProofConfig,
) -> Vec<subtests::Focus> {
    with_large_stack(|| subtests::read(files, tests, &|| Again::new(files, config)))
}

/// What it takes to analyse one file of `files` again, for what the analysis
/// says of the places in it ([`reading`]).
pub(crate) struct Again {
    ts_helpers: std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>,
    declared: std::collections::BTreeSet<String>,
    pub packages: PackageIndex,
}

impl Again {
    fn new(files: &[ScannedFile], config: &CodeProofConfig) -> Self {
        let options = default_analysis_options();
        let cache = options
            .cache_dir
            .as_deref()
            .and_then(crate::analysis_cache::AnalysisCache::new);
        let mut packages = {
            let setup = setup::Setup::read(files, None).about(files, config);
            PackageIndex::build_for(files, options.jobs, cache.as_ref(), setup)
        };
        if let Ok(v) = crate::packs::vocabulary(&config.framework_packs) {
            packages.set_packs(v);
        }
        if let Ok(m) = crate::packs::project_markers(&config.framework_packs) {
            packages.set_markers(m);
        }
        Self {
            ts_helpers: crate::dataflow::resolve_ts_helper_exports(files),
            declared: declared_test_modules(files),
            packages,
        }
    }

    /// `None` when the file cannot be analysed.
    pub fn read(&self, file: &ScannedFile) -> Option<reading::Reading> {
        let package = (self.packages.for_file(file)).or_else(|| go_package_of_one(file));
        let known = self.declared.contains(&file.rel_path);
        let mut read = false;
        let said = reading::during(|| {
            let of = analyze_contained(file, &self.ts_helpers, package.as_ref(), known);
            read = of.is_ok_and(|of| of.unanalyzed.is_none());
        });
        read.then_some(said)
    }
}

/// The only file of a Go package is all of it.
fn go_package_of_one(file: &ScannedFile) -> Option<crate::dataflow::helpers::FileHelpers> {
    (file.language == Language::Go).then(|| crate::dataflow::helpers::FileHelpers {
        in_package: true,
        ..Default::default()
    })
}

/// Why a file that takes more than [`crate::walk::bounded`] allows is not judged.
const TOO_MUCH: &str = "it takes too much work to analyse: something in it is nested or repeated \
                        far more often than in code that people write; split or simplify the file";

/// What is said of a file that is not analysed.
fn unanalysed(path: &str, language: Language, is_test_file: bool, why: String) -> FileAnalysis {
    FileAnalysis {
        path: path.to_string(),
        language,
        is_test_file,
        findings: Vec::new(),
        tests: Vec::new(),
        suppressed_findings: 0,
        suppressing_lines: Vec::new(),
        unwaited: Vec::new(),
        unread_handlers: Vec::new(),
        rebound: Vec::new(),
        split_checks: Vec::new(),
        given: Vec::new(),
        by_keyword: Vec::new(),
        unsure_output: Vec::new(),
        unsure_main: None,
        unread_checks: Vec::new(),
        only_debug: Vec::new(),
        loose_tags: Vec::new(),
        unanalyzed: Some(why),
    }
}

/// Analyzes one file, containing an analyzer panic to that file so one
/// pathological input yields a clear error naming the file instead of
/// aborting the whole process with exit 101.
fn analyze_contained(
    file: &ScannedFile,
    ts_helpers: &std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>,
    package: Option<&crate::dataflow::helpers::FileHelpers>,
    declared_test: bool,
) -> Result<FileAnalysis> {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        analyze_source_with_helpers(
            &file.rel_path,
            file.language,
            &file.source,
            Some(ts_helpers),
            package,
            declared_test,
        )
    }));
    match outcome {
        Ok(result) => result,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            anyhow::bail!(
                "internal analyzer error in {}: {msg}. This is a CodeProof bug; please report it.",
                file.rel_path
            );
        }
    }
}

/// Parses and analyzes a single source file using its tree-sitter grammar.
pub fn analyze_source(rel_path: &str, language: Language, source: &str) -> Result<FileAnalysis> {
    with_large_stack(|| analyze_source_with_helpers(rel_path, language, source, None, None, false))
}

/// [`analyze_source`] on the calling thread, with whatever stack it has.
/// For tests that prove the analysis fits an ordinary stack.
#[doc(hidden)]
pub fn analyze_source_on_this_thread(
    rel_path: &str,
    language: Language,
    source: &str,
) -> Result<FileAnalysis> {
    analyze_source_with_helpers(rel_path, language, source, None, None, false)
}

/// The language front end alone, on the calling thread: parses `source`
/// under the depth cap and runs the language's syntax walkers with no
/// helpers from the rest of the repository, without the data-flow pass or
/// the data-flow helper extraction. For tests of the walkers.
#[doc(hidden)]
pub fn analyze_front_end(rel_path: &str, language: Language, source: &str) -> FileAnalysis {
    let is_test_file = Language::is_test_source(Path::new(rel_path), source);
    let mut out = FileAnalysis {
        path: rel_path.to_string(),
        language,
        is_test_file,
        findings: Vec::new(),
        tests: Vec::new(),
        suppressed_findings: 0,
        suppressing_lines: Vec::new(),
        unwaited: Vec::new(),
        unread_handlers: Vec::new(),
        rebound: Vec::new(),
        split_checks: Vec::new(),
        given: Vec::new(),
        by_keyword: Vec::new(),
        unsure_output: Vec::new(),
        unsure_main: None,
        unread_checks: Vec::new(),
        only_debug: Vec::new(),
        loose_tags: Vec::new(),
        unanalyzed: None,
    };
    let tree = match parse_guarded(language, source) {
        Ok(t) => t,
        Err(reason) => {
            out.unanalyzed = Some(reason);
            return out;
        }
    };
    let root = tree.root_node();
    let h = crate::dataflow::helpers::FileHelpers::default();
    match language {
        Language::Rust => rust::analyze(root, source, rel_path, is_test_file, &h, &mut out),
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            js_ts::analyze_with(root, source, rel_path, is_test_file, h, &mut out)
        }
        Language::Python => {
            python::analyze_with(root, source, rel_path, is_test_file, &h, &mut out)
        }
        Language::Go => go::analyze(root, source, rel_path, is_test_file, &h, &mut out),
        Language::Java => java::analyze(root, source, rel_path, is_test_file, &h, &mut out),
        Language::Kotlin => {
            let h = kotlin::file_helpers(root, source);
            kotlin::analyze_with(root, source, rel_path, is_test_file, &h, &mut out);
        }
        Language::CSharp => {
            let h = csharp::file_helpers(root, source);
            csharp::analyze_with(root, source, rel_path, is_test_file, &h, &mut out);
        }
        Language::Ruby => {
            let h = ruby::file_helpers(root, source);
            ruby::analyze_with(root, source, rel_path, is_test_file, &h, &mut out);
        }
    }
    out
}

/// Helpers each file can see from the rest of the repository: the helpers
/// of the other files of its package (see
/// [`crate::dataflow::helpers::package_scope`]), repository-wide return
/// types for the typed languages, and overridden Python base methods.
///
/// Every analyzer merges these into the file's own helpers
/// ([`crate::dataflow::helpers::FileHelpers::with_package`]), so a scope's
/// helpers are kept once, as the union over all its files, rather than once
/// per file without that file: the merge comes out the same. Repository-
/// wide names are narrowed to the identifiers the file contains, the only
/// names it can ask about.
#[derive(Debug, Default)]
pub struct PackageIndex {
    scopes: std::collections::BTreeMap<String, crate::dataflow::shared::Shared>,
    typed_void: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<String>>,
    typed_value: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<String>>,
    py_overridden: std::collections::BTreeSet<String>,
    py_plain_cases: std::collections::BTreeSet<String>,
    py_test_mixins: std::collections::BTreeSet<String>,
    py_test_cases: std::collections::BTreeSet<String>,
    py_steady: std::collections::BTreeSet<String>,
    /// The fixtures of each `conftest.py`, by its directory.
    py_fixtures: std::collections::BTreeMap<String, std::collections::BTreeMap<String, bool>>,
    /// See [`collected::bare_classes`].
    py_bare: std::collections::BTreeSet<String>,
    /// See [`collected::refused_classes`].
    py_refused: std::collections::BTreeMap<String, String>,
    /// Directories whose pytest configuration names test classes.
    py_renamed: std::collections::BTreeSet<std::path::PathBuf>,
    /// Python functions that every definition makes `async`, with the
    /// modules that define them.
    py_coroutines: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// C#: the names of which each method of the project gives a task, or is
    /// `async void` ([`cs_tasks`]).
    cs_tasks: std::collections::BTreeSet<String>,
    /// What other files use of a Python file, by its path.
    py_used: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The hooks and base classes that skip the tests of other files.
    parked: parked::Repository,
    /// Go constructors of mocks that check themselves.
    go_checked: std::collections::BTreeMap<String, String>,
    symbols: crate::index::SymbolIndex,
    index_timing: crate::index::cache::IndexTiming,
    /// Framework-pack assertions per language family (see [`crate::packs`]).
    packs: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<String>>,
    /// The project's own framework-pack skip and focus names per family.
    markers: std::collections::BTreeMap<&'static str, crate::packs::Markers>,
    setup: setup::Setup,
    /// The classes of the Python, JavaScript and TypeScript files.
    shapes: crate::dataflow::shapes::Shapes,
    /// Kotlin: whether all functions of a name return a flow.
    flows: std::collections::BTreeMap<String, bool>,
    /// The files that gave nothing.
    unread: std::collections::BTreeSet<String>,
}

fn typed_key(l: Language) -> Option<&'static str> {
    match l {
        Language::Java => Some("java"),
        Language::Go => Some("go"),
        Language::Rust => Some("rust"),
        Language::Kotlin => Some("kotlin"),
        Language::CSharp => Some("csharp"),
        _ => None,
    }
}

impl PackageIndex {
    /// Builds the index, parsing on `jobs` workers. Files are merged in
    /// path order, so the index does not depend on the worker count.
    pub fn build(files: &[ScannedFile], jobs: usize) -> Self {
        Self::build_cached(files, jobs, None)
    }

    /// [`PackageIndex::build`], replaying each file's contribution from
    /// `cache` when its content is unchanged.
    pub fn build_cached(
        files: &[ScannedFile],
        jobs: usize,
        cache: Option<&crate::analysis_cache::AnalysisCache>,
    ) -> Self {
        Self::build_for(files, jobs, cache, setup::Setup::read(files, None))
    }

    /// [`PackageIndex::build_cached`], for a project whose set-up is known.
    pub fn build_for(
        files: &[ScannedFile],
        jobs: usize,
        cache: Option<&crate::analysis_cache::AnalysisCache>,
        setup: setup::Setup,
    ) -> Self {
        use crate::dataflow::helpers::{self, FileHelpers, Share, package_scope};
        use crate::dataflow::shared::Shared;
        use std::collections::{BTreeMap, BTreeSet};
        // Helpers per peer file, grouped by scope.
        let mut scopes: BTreeMap<String, FileHelpers> = BTreeMap::new();
        // Return types, repository-wide, for the typed languages: a call to a
        // function that every declaration of that name declares with no
        // return value (or as returning its receiver) discards nothing.
        let mut typed_void: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        let mut typed_value: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        // Python classes, repository-wide, to find overridden base methods.
        let mut py_classes = Vec::new();
        let mut parked = parked::Repository::default();
        let mut go_checked: BTreeMap<String, String> = BTreeMap::new();
        let mut py_coroutines: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut py_plain_functions: BTreeSet<String> = BTreeSet::new();
        let mut py_uses: Vec<(&str, BTreeSet<String>)> = Vec::new();
        let (mut cs_tasks, mut cs_plain) = (BTreeSet::new(), BTreeSet::new());
        // Parsing and extraction run on the workers; the merge below runs in
        // file order, so the result does not depend on the worker count.
        let placed = tests_by_place(files);
        // `#[cfg(test)] mod support;`: its file is test code whatever its name.
        let declared = only_in_tests(files, &declared_test_modules(files));
        let extracted = par_map(files, jobs, |f| {
            // Past the deadline the index is thrown away: stop parsing.
            if crate::deadline::expired() {
                return None;
            }
            let typed = typed_key(f.language);
            let indexed = true;
            let (scope, share) = match package_scope(f.language, &f.rel_path) {
                Some((scope, _)) if placed.contains(&*f.rel_path) => (scope, Share::All),
                Some(s) => s,
                // Go production files: only their return types and
                // symbols are indexed.
                None if typed.is_some() || indexed => (String::new(), Share::Nothing),
                None => return None,
            };
            if share == Share::Nothing && typed.is_none() && !indexed {
                return None;
            }
            type Extract = Option<(
                FileHelpers,
                Option<Vec<helpers::PyClass>>,
                Option<crate::index::FileSymbols>,
            )>;
            let own_setup = setup.of(f);
            let _reading = setup::Reading::enter(own_setup);
            let key = cache.map(|_| {
                let key = crate::analysis_cache::extract_key(f);
                // Read otherwise, it says something else.
                if f.language == Language::Rust {
                    format!("{key}-{}", own_setup.host)
                } else if own_setup.jsdom {
                    format!("{key}-jsdom-{}-{}", own_setup.rxjs, own_setup.rxjs_ends)
                } else {
                    key
                }
            });
            // With a cache, each extract is stored with the digest of what
            // it contributes to the symbol index (see `index::cache`).
            let cached: Option<(Extract, Option<String>)> = match (cache, &key) {
                (Some(c), Some(k)) => c.get_extract(k),
                _ => None,
            };
            let (extract, contribution): (Extract, Option<String>) = cached.unwrap_or_else(|| {
                let fresh = crate::walk::bounded(&f.source, || {
                    let tree = parse_guarded(f.language, &f.source).ok()?;
                    let h = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        helpers::file_helpers(f.language, tree.root_node(), &f.source)
                    }))
                    .ok()?;
                    let classes = if f.language == Language::Python {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            helpers::python_classes(tree.root_node(), &f.source)
                        }))
                        .ok()
                    } else {
                        None
                    };
                    let symbols = indexed
                        .then(|| {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                crate::index::file_symbols(f.language, tree.root_node(), &f.source)
                            }))
                            .ok()
                        })
                        .flatten();
                    Some((h, classes, symbols))
                })
                .flatten();
                let contribution = cache.and_then(|_| {
                    let (h, _, sym) = fresh.as_ref()?;
                    crate::index::cache::contribution_digest(&(h, sym.as_ref()?))
                });
                let stored = (fresh, contribution);
                // Past the deadline it is not all of it.
                if let (Some(c), Some(k)) = (cache, &key)
                    && !crate::deadline::expired()
                {
                    c.put_extract(k, &stored);
                }
                stored
            });
            let (h, classes, symbols) = extract?;
            let harness = helpers::go_harness_scope(&f.rel_path, &h);
            let (scope, share) = harness.map_or((scope, share), |s| (s, Share::All));
            Some((scope, share, typed, h, classes, symbols, contribution))
        });
        let read = files.iter().zip(&extracted);
        let unread = read.filter(|(_, e)| e.is_none());
        let unread = unread.map(|(f, _)| f.rel_path.clone()).collect();
        // The symbol index reads every file's own helpers and symbols,
        // before scope sharing filters them.
        let started = std::time::Instant::now();
        // Stored once the calls are judged too, below.
        let mut unstored = None;
        let mixed = has_other_jvm(files);
        let (mut symbols, reused) = {
            let mut parts: Vec<crate::index::cache::KeyPart<'_>> = Vec::new();
            let mut keyed = cache.is_some();
            let inputs: Vec<crate::index::IndexInput<'_>> = files
                .iter()
                .zip(&extracted)
                .filter_map(|(f, item)| {
                    let (_, _, _, h, _, Some(sym), contribution) = item.as_ref()? else {
                        return None;
                    };
                    match contribution {
                        Some(c) if keyed => parts.push(crate::index::cache::KeyPart {
                            rel_path: &f.rel_path,
                            abs_path: &f.abs_path,
                            language: f.language,
                            product: setup.is_product(f),
                            placed: declared.contains(&f.rel_path),
                            contribution: c,
                        }),
                        _ => keyed = false,
                    }
                    Some(crate::index::IndexInput {
                        rel_path: &f.rel_path,
                        abs_path: &f.abs_path,
                        language: f.language,
                        product: setup.is_product(f),
                        placed: declared.contains(&f.rel_path),
                        helpers: h,
                        symbols: sym,
                    })
                })
                .collect();
            // Past the deadline the inputs may be partial: never stored.
            let key = (keyed && !crate::deadline::expired())
                .then(|| crate::index::cache::index_key(&parts))
                .map(|k| if mixed { format!("{k}-mixed") } else { k })
                .map(|k| match setup.built_key() {
                    built if built.is_empty() => k,
                    built => format!("{k}-{built}"),
                });
            match (cache, &key) {
                (Some(c), Some(k)) => match crate::index::cache::load(c, k) {
                    Some(ix) => (ix, true),
                    None => {
                        let probes = crate::index::cache::Probes::default();
                        let mut ix =
                            crate::index::SymbolIndex::build_probed(&inputs, jobs, &probes);
                        ix.test_code = supporting(&inputs);
                        unstored = Some((c, k.clone(), probes));
                        (ix, false)
                    }
                },
                _ => {
                    let mut ix = crate::index::SymbolIndex::build(&inputs, jobs);
                    ix.test_code = supporting(&inputs);
                    (ix, false)
                }
            }
        };
        let mut index_timing = crate::index::cache::IndexTiming {
            reused,
            micros: started.elapsed().as_micros() as u64,
        };
        let mut calls: Vec<Calls<'_>> = Vec::new();
        let mut flows: BTreeMap<String, bool> = BTreeMap::new();
        let mut shapes = Vec::new();
        // Go: what the run leaves out has a name only where nothing else does.
        let mut left_out: Vec<(String, FileHelpers)> = Vec::new();
        let mut stopping: std::collections::BTreeSet<(String, String)> = Default::default();
        let required = std::cell::LazyCell::new(|| {
            let ruby = files.iter().filter(|f| f.language == Language::Ruby);
            let lines = ruby.flat_map(|f| f.source.lines());
            let all = lines.filter_map(|l| l.trim_start().strip_prefix("require"));
            let last = all.filter_map(|l| l.rsplit(['/', '"', '\'']).nth(1));
            last.map(|name| name.trim_end_matches(".rb"))
                .collect::<std::collections::HashSet<_>>()
        });
        for (f, item) in files.iter().zip(extracted) {
            let Some((scope, share, typed, mut h, classes, mut file_syms, _)) = item else {
                continue;
            };
            let mut defs = std::mem::take(&mut h.defs);
            let built = setup.is_built(&f.rel_path);
            if built.is_none() {
                defs.on_some();
            }
            if f.language == Language::Go && built != Some(false) {
                stopping.extend(defs.stopping().map(|n| (scope.clone(), n.clone())));
            }
            // The tests of another file have it only if one requires it.
            let stem = Path::new(&f.rel_path).file_stem().and_then(|s| s.to_str());
            if f.language == Language::Ruby && !stem.is_some_and(|s| required.contains(s)) {
                h.owners.close_minitest();
            }
            let own = std::mem::take(&mut h.shapes);
            if !own.is_empty() {
                shapes.push((f.rel_path.clone(), own));
            }
            if !reused {
                let symbols = file_syms.as_mut();
                calls.push(Calls {
                    path: &f.rel_path,
                    scope: if scope.is_empty() {
                        // Go: not what the tests of the directory share.
                        let dir = f.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
                        format!("!{dir}")
                    } else {
                        scope.clone()
                    },
                    built,
                    defs,
                    own: FileHelpers {
                        asserting: h.asserting.clone(),
                        free: h.free.clone(),
                        methods: h.methods.clone(),
                        foreign: h.foreign.clone(),
                        library_values: h.library_values.clone(),
                        modules: h.modules.clone(),
                        ..FileHelpers::default()
                    },
                    package: symbols.as_ref().and_then(|s| s.package.clone()),
                    imports: symbols.map(|s| std::mem::take(&mut s.imports)),
                });
            }
            {
                if f.language == Language::Kotlin {
                    for (name, ty) in h.owners.returned() {
                        *flows.entry(name.to_string()).or_insert(true) &=
                            chains_jvm::is_pipeline(ty);
                    }
                }
                if let Some(k) = typed {
                    typed_void
                        .entry(k)
                        .or_default()
                        .extend(h.no_return.iter().cloned());
                    // A by-value builder (`fn tagged(mut self) -> Self`)
                    // returns a value too.
                    typed_value
                        .entry(k)
                        .or_default()
                        .extend(h.returns_value.iter().chain(&h.moves_receiver).cloned());
                }
                if f.language == Language::Python {
                    for name in h.coroutines.iter().filter(|n| !n.contains('.')) {
                        py_coroutines
                            .entry(name.clone())
                            .or_default()
                            .insert(python_module(&f.rel_path).to_string());
                    }
                    // An import names no method.
                    py_plain_functions.extend(
                        h.free
                            .iter()
                            .filter(|n| !h.coroutines.contains(*n))
                            .cloned(),
                    );
                }
                if f.language == Language::CSharp {
                    let bare = |n: &String| n.trim_start_matches(cs_tasks::VOID).to_string();
                    let own: BTreeSet<String> = h.coroutines.iter().map(bare).collect();
                    let all = h.no_return.iter().chain(&h.returns_value);
                    cs_plain.extend(all.filter(|n| !own.contains(*n)).cloned());
                    cs_tasks.extend(std::mem::take(&mut h.coroutines));
                }
                // A name of one file says nothing about the next one's.
                h.coroutines.clear();
                if !h.used.is_empty() {
                    py_uses.push((&f.rel_path, std::mem::take(&mut h.used)));
                }
                // Go's are its package's.
                if f.language != Language::Go {
                    parked.add(f.language, &f.rel_path, std::mem::take(&mut *h.parked));
                } else if crate::observed_match::is_for_one_platform(&f.rel_path) {
                    h.parked.undecided();
                }
                go_checked.extend(
                    h.go_makes
                        .iter()
                        .filter(|(_, ty)| ty.starts_with(decl::CHECKED))
                        .map(|(name, ty)| (name.clone(), ty.clone())),
                );
                if let Some(classes) = classes {
                    py_classes.extend(classes);
                }
                match share {
                    Share::Nothing => continue,
                    Share::Macros => {
                        h.asserting.clear();
                        h.by_error.retain(|n| n.ends_with('!'));
                        h.no_return.clear();
                        h.returns_value.clear();
                        h.calls.clear();
                        h.returns_receiver.clear();
                        h.moves_receiver.clear();
                        h.throws.clear();
                        h.uncond_calls.clear();
                        h.fails_by.retain(|n, _| n.ends_with('!'));
                    }
                    Share::All => {}
                }
                // A helper the file defines twice (in two inline modules,
                // or as a function and a method) is not shared: which one
                // a call names is unknown.
                if let Some(sym) = &file_syms {
                    h.asserting.retain(|n| !sym.redefined.contains(n));
                    h.fails_by.retain(|n, _| !sym.redefined.contains(n));
                }
                if h.is_empty() {
                    continue;
                }
                if built == Some(false) {
                    left_out.push((scope, h));
                } else {
                    scopes.entry(scope).or_default().extend(&h);
                }
            }
        }
        for (scope, mut h) in left_out {
            let all = scopes.entry(scope.clone()).or_default();
            // One that skips the test here has no say in what it does there.
            h.leave_out(|n| {
                (all.free.contains(n) || all.methods.contains(n))
                    && !stopping.contains(&(scope.clone(), n.clone()))
            });
            all.extend(&h);
        }
        let started = std::time::Instant::now();
        let scopes: BTreeMap<String, Shared> = scopes
            .into_iter()
            .map(|(scope, h)| (scope, Shared::new(h)))
            .collect();
        if !reused && !crate::deadline::expired() {
            (symbols.verdicts, symbols.splits) =
                judge_calls(&calls, mixed, &scopes, &symbols, &symbols.test_code);
        }
        if let Some((cache, key, probes)) = unstored
            && !crate::deadline::expired()
        {
            crate::index::cache::store(cache, &key, &symbols, probes);
        }
        index_timing.micros += started.elapsed().as_micros() as u64;
        let py_overridden = helpers::python_overridden(&py_classes);
        let written = helpers::python_written(&py_classes);
        let conftests = files.iter().filter_map(|f| {
            let dir = f.rel_path.strip_suffix("conftest.py")?;
            // Not `myconftest.py`.
            if !dir.is_empty() && !dir.ends_with('/') {
                return None;
            }
            let tree = parse_guarded(f.language, &f.source).ok()?;
            let m = crate::dataflow::py_base_tests::Module::new(tree.root_node(), &f.source);
            let known = m.made.is_subset(&written);
            let gives = m.fixtures.into_iter().map(|(n, gives)| (n, gives && known));
            Some((dir.to_string(), gives.collect()))
        });
        let py_fixtures = conftests.collect();
        let py_renamed = renaming_directories(files);
        py_coroutines.retain(|n, _| !py_plain_functions.contains(n));
        cs_tasks.retain(|n: &String| !cs_plain.contains(n.trim_start_matches(cs_tasks::VOID)));
        parked.settle();
        let py_files: Vec<&str> = files
            .iter()
            .filter(|f| f.language == Language::Python)
            .map(|f| f.rel_path.as_str())
            .collect();
        // `base` and `tests` for `tests/base.py`.
        let py_modules: std::collections::BTreeSet<&str> = py_files
            .iter()
            .flat_map(|f| f.strip_suffix(".py").unwrap_or(f).split('/'))
            .collect();
        let py_test_cases = helpers::python_test_cases(&py_classes, Some(&py_modules));
        let py_used = unwritten::across(&py_files, &py_uses);
        Self {
            scopes,
            typed_void,
            typed_value,
            py_overridden,
            py_coroutines,
            cs_tasks,
            py_used,
            py_plain_cases: helpers::python_plain_cases(&py_classes),
            py_test_mixins: helpers::python_test_mixins(&py_classes, &py_test_cases),
            py_test_cases,
            py_steady: helpers::python_steady(&py_classes),
            py_fixtures,
            py_bare: collected::bare_classes(&py_classes),
            py_refused: collected::refused_classes(&py_classes),
            py_renamed,
            parked,
            go_checked,
            symbols,
            index_timing,
            packs: Default::default(),
            markers: Default::default(),
            setup,
            shapes: crate::dataflow::shapes::settle(shapes),
            flows,
            unread,
        }
    }

    /// Whether the symbol index was replayed, and the time it took.
    pub fn index_timing(&self) -> crate::index::cache::IndexTiming {
        self.index_timing
    }

    /// The repository's symbol index.
    pub fn symbol_index(&self) -> &crate::index::SymbolIndex {
        &self.symbols
    }

    /// Credits the calls of these framework packs as assertions.
    pub fn set_packs(
        &mut self,
        packs: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<String>>,
    ) {
        self.packs = packs;
    }

    /// Applies the project's own framework-pack skip and focus names.
    pub fn set_markers(
        &mut self,
        markers: std::collections::BTreeMap<&'static str, crate::packs::Markers>,
    ) {
        self.markers = markers;
    }

    /// What `file` can see from the rest of the repository, if anything.
    pub fn for_file(&self, file: &ScannedFile) -> Option<crate::dataflow::helpers::FileHelpers> {
        use crate::dataflow::helpers::package_scope;
        // Read once, if at all.
        let tokens = std::cell::OnceCell::new();
        let idents = || tokens.get_or_init(|| identifier_tokens(&file.source));
        let shared = package_scope(file.language, &file.rel_path)
            .and_then(|(scope, _)| self.scopes.get(&scope));
        let mut out = shared.map(|s| s.seen_with(idents())).unwrap_or_default();
        let typed = typed_key(file.language);
        let void = typed.and_then(|k| self.typed_void.get(k));
        let value = typed.and_then(|k| self.typed_value.get(k));
        let overridden = (file.language == Language::Python && !self.py_overridden.is_empty())
            .then_some(&self.py_overridden);
        let cases = (file.language == Language::Python && !self.py_plain_cases.is_empty())
            .then_some(&self.py_plain_cases);
        if void.is_some() || value.is_some() || overridden.is_some() || cases.is_some() {
            let idents = idents();
            if let Some(cases) = cases {
                let used = idents.iter().filter(|i| cases.contains(**i));
                out.plain_cases.extend(used.map(|i| i.to_string()));
            }
            for ident in idents {
                if void.is_some_and(|v| v.contains(*ident)) {
                    out.no_return.insert((*ident).to_string());
                }
                if value.is_some_and(|v| v.contains(*ident)) {
                    out.returns_value.insert((*ident).to_string());
                }
            }
            if let Some(o) = overridden {
                // `Class.method`: asked only about methods this file defines.
                for class in idents {
                    let of = format!("{class}.");
                    out.overridden.extend(
                        o.range(of.clone()..)
                            .take_while(|cm| cm.starts_with(&of))
                            .filter(|cm| idents.contains(&cm[of.len()..]))
                            .cloned(),
                    );
                }
            }
        }
        if file.language == Language::Python && !self.py_test_mixins.is_empty() {
            let used = idents()
                .iter()
                .filter(|i| self.py_test_mixins.contains(**i));
            out.test_mixins.extend(used.map(|i| i.to_string()));
        }
        if file.language == Language::Python && !self.py_test_cases.is_empty() {
            let used = idents().iter().filter(|i| self.py_test_cases.contains(**i));
            out.test_cases.extend(used.map(|i| i.to_string()));
        }
        if file.language == Language::Python && !self.py_steady.is_empty() {
            let used = idents().iter().filter(|i| self.py_steady.contains(**i));
            out.steady.extend(used.map(|i| i.to_string()));
            // The nearest is the last, and has the last word.
            for (dir, all) in &self.py_fixtures {
                if file.rel_path.starts_with(dir.as_str()) {
                    crate::dataflow::py_base_tests::nearer(&mut out.fixtures, all.clone());
                }
            }
        }
        if file.language == Language::Python && !self.py_bare.is_empty() {
            let idents = idents();
            out.collection = collected::Collection {
                bare: idents
                    .iter()
                    .filter(|i| self.py_bare.contains(**i))
                    .map(|i| i.to_string())
                    .collect(),
                renamed: file
                    .abs_path
                    .ancestors()
                    .any(|d| self.py_renamed.contains(d)),
                extended: Default::default(),
                refused: idents
                    .iter()
                    .filter_map(|i| self.py_refused.get_key_value(*i))
                    .map(|(c, why)| (c.clone(), why.clone()))
                    .collect(),
            };
        }
        if file.language == Language::Python && !self.py_coroutines.is_empty() {
            out.coroutines.extend(
                crate::dataflow::helpers::python_from_imports(&file.source)
                    .into_iter()
                    .filter(|(module, name, _)| {
                        self.py_coroutines
                            .get(*name)
                            .is_some_and(|m| m.contains(*module))
                    })
                    .map(|(_, _, local)| local.to_string()),
            );
        }
        if file.language == Language::CSharp && !self.cs_tasks.is_empty() {
            for ident in idents() {
                let void = format!("{}{ident}", cs_tasks::VOID);
                let known = [ident.to_string(), void];
                out.coroutines
                    .extend(known.into_iter().filter(|n| self.cs_tasks.contains(n)));
            }
        }
        if let Some(used) = self.py_used.get(&file.rel_path) {
            out.used.extend(used.iter().cloned());
        }
        if file.language != Language::Go {
            *out.parked = self.parked.seen_by(file.language, &file.rel_path, idents);
        } else if !self.go_checked.is_empty() {
            let idents = idents();
            for (name, ty) in &self.go_checked {
                if idents.contains(name.as_str()) {
                    out.go_makes
                        .entry(name.clone())
                        .or_insert_with(|| ty.clone());
                }
            }
        }
        if let Some(b) = self.symbols.bindings(&file.rel_path) {
            out.imported_asserting.extend(b.asserting.iter().cloned());
            out.shadowed.extend(b.shadowed.iter().cloned());
            out.production.extend(b.production.iter().cloned());
            out.of_tests.extend(b.of_tests.iter().cloned());
            out.crates.extend(b.crates.iter().cloned());
            out.coroutines.extend(b.coroutines.iter().cloned());
        }
        out.indexed = true;
        out.setup = self.setup.of(file);
        if file.language == Language::Kotlin {
            let used = idents()
                .iter()
                .filter(|i| self.flows.get(**i) == Some(&true));
            out.flows.extend(used.map(|i| i.to_string()));
        }
        let of = match file.language {
            Language::Python => "py",
            Language::JavaScript | Language::TypeScript | Language::Tsx => "js",
            _ => "",
        };
        // Only a test is judged by them.
        if !of.is_empty() && Language::is_test_source(Path::new(&file.rel_path), &file.source) {
            for i in idents() {
                for key in ["", ".", "@"].map(|kind| format!("{of}:{kind}{i}")) {
                    let found = self.shapes.get_key_value(&key);
                    out.shapes
                        .extend(found.map(|(k, s)| (k.clone(), s.clone())));
                }
            }
        }
        if let Some(v) = self.symbols.verdicts.get(&file.rel_path) {
            out.calls_to = v.clone();
        }
        let splits = self.symbols.splits.get(&file.rel_path);
        out.splits = splits.cloned().unwrap_or_default();
        // The data flow of these languages resolves production names through
        // the index alone, never by guessing from the file.
        if matches!(
            file.language,
            Language::Kotlin | Language::CSharp | Language::Ruby
        ) {
            out.production_indexed = true;
        }
        if let Some(names) = self.packs.get(crate::packs::language_family(file.language)) {
            // Only the names the file could call, so a pack does not change
            // the cache key of files that never use it.
            out.pack_checks.extend(
                names
                    .iter()
                    .filter(|n| {
                        n.split('.')
                            .next()
                            .is_some_and(|first| file.source.contains(first))
                    })
                    .cloned(),
            );
            (out.imported_asserting).extend(out.pack_checks.iter().cloned());
        }
        if let Some(m) = self
            .markers
            .get(crate::packs::language_family(file.language))
        {
            out.pack_skips.extend(m.skips.iter().cloned());
            out.pack_focus.extend(m.focus.iter().cloned());
        }
        let known = shared.is_some()
            || !out.flows.is_empty()
            || !out.is_empty()
            || out.setup != Default::default();
        known.then_some(out)
    }
}

/// What [`judge_calls`] needs of a file.
struct Calls<'a> {
    path: &'a str,
    scope: String,
    /// Go: what the condition it is built under comes to.
    built: Option<bool>,
    defs: crate::dataflow::defs::Defs,
    own: crate::dataflow::helpers::FileHelpers,
    package: Option<String>,
    imports: Option<Vec<crate::index::Import>>,
}

/// Which files hold test code whose definitions judge a call.
fn supporting(inputs: &[crate::index::IndexInput<'_>]) -> std::collections::BTreeSet<String> {
    inputs
        .iter()
        .filter(|i| {
            // `cypress/support/commands.js`: only a test runs these.
            crate::index::is_judged_as_test_code(i) || i.helpers.defs.commands.is_some()
        })
        .map(|i| i.rel_path.to_string())
        .collect()
}

/// Whether some of a project's tests or code are in a language of the JVM that
/// is not read: its classes can extend those of Java and Kotlin.
fn has_other_jvm(files: &[ScannedFile]) -> bool {
    const OTHERS: [&str; 3] = ["groovy", "scala", "clojure"];
    let mut seen: std::collections::BTreeSet<&Path> = Default::default();
    files
        .iter()
        .filter(|f| matches!(f.language, Language::Java | Language::Kotlin))
        .any(|f| {
            // `src/test` of `src/test/java/com/acme/PriceTest.java`
            let sources = f.abs_path.ancestors().find(|a| {
                let name = a.file_name().and_then(|n| n.to_str());
                name.is_some_and(|n| matches!(n, "java" | "kotlin") || OTHERS.contains(&n))
            });
            let Some((own, of)) = sources.and_then(|s| Some((s, s.parent()?))) else {
                return false;
            };
            OTHERS.iter().any(|o| own.ends_with(o))
                || seen.insert(of) && OTHERS.iter().any(|o| crate::earlier::is_dir(&of.join(o)))
        })
}

fn as_nearest<'a>(
    calls: &'a [Calls<'a>],
    index: &'a crate::index::SymbolIndex,
    support: &std::collections::BTreeSet<String>,
) -> Vec<crate::dataflow::nearest::File<'a>> {
    let file = |c: &'a Calls<'a>| crate::dataflow::nearest::File {
        path: c.path,
        defs: &c.defs,
        imports: c.imports.as_deref().unwrap_or_default(),
        package: c.package.as_deref().unwrap_or(""),
        deps: index.imports_of(c.path),
        group: c.scope.clone(),
        support: support.contains(c.path),
        modules: &index.rust,
        built: c.built,
    };
    calls.iter().map(file).collect()
}

/// The files of `languages` as [`crate::dataflow::nearest::Definitions`] needs
/// them. The index keeps no more of what each defines than its verdicts.
fn read_definitions<'a>(
    files: &'a [ScannedFile],
    languages: &[Language],
    jobs: usize,
) -> Vec<Calls<'a>> {
    use crate::dataflow::helpers;
    let of: Vec<&ScannedFile> = (files.iter())
        .filter(|f| languages.contains(&f.language))
        .collect();
    let read = par_map(&of, jobs, |f| {
        let tree = parse_guarded(f.language, &f.source).ok()?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let root = tree.root_node();
            let mut h = helpers::file_helpers(f.language, root, &f.source);
            let symbols = crate::index::file_symbols(f.language, root, &f.source);
            let dir = f.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
            let shared = helpers::go_harness_scope(&f.rel_path, &h)
                .map(|s| (s, helpers::Share::All))
                .or_else(|| helpers::package_scope(f.language, &f.rel_path));
            Calls {
                path: &f.rel_path,
                scope: match shared {
                    Some((scope, _)) if !scope.is_empty() => scope,
                    _ => format!("!{dir}"),
                },
                built: None,
                defs: {
                    h.defs.on_some();
                    std::mem::take(&mut h.defs)
                },
                own: Default::default(),
                package: symbols.package,
                imports: Some(symbols.imports),
            }
        }))
        .ok()
    });
    read.into_iter().flatten().collect()
}

/// What each call of each file does, by the function it names.
fn judge_calls(
    calls: &[Calls<'_>],
    mixed: bool,
    scopes: &std::collections::BTreeMap<String, crate::dataflow::shared::Shared>,
    index: &crate::index::SymbolIndex,
    support: &std::collections::BTreeSet<String>,
) -> (
    std::collections::BTreeMap<String, crate::dataflow::nearest::Verdicts>,
    std::collections::BTreeMap<String, crate::dataflow::nearest::Splits>,
) {
    let files = as_nearest(calls, index, support);
    let by_name = |i: usize, callee: &str| {
        let c = &calls[i];
        c.own.credits(
            scopes.get(&c.scope).map(|s| s.all()),
            index.bindings(c.path),
            callee,
        )
    };
    crate::dataflow::nearest::verdicts(&files, mixed, &by_name)
        .into_iter()
        .zip(calls)
        .map(|((v, splits), c)| ((c.path.to_string(), v), (c.path.to_string(), splits)))
        .unzip()
}

/// The directories above the Python files, up to the scanned root, whose
/// pytest configuration says how test classes are named, or whose
/// `conftest.py` collects them itself.
fn renaming_directories(files: &[ScannedFile]) -> std::collections::BTreeSet<std::path::PathBuf> {
    let mut asked = std::collections::BTreeSet::new();
    let mut out = std::collections::BTreeSet::new();
    for f in files.iter().filter(|f| f.language == Language::Python) {
        let depth = f.rel_path.split('/').count();
        for dir in f.abs_path.ancestors().skip(1).take(depth) {
            if !asked.insert(dir.to_path_buf()) {
                break;
            }
            if collected::renames_tests(dir) {
                out.insert(dir.to_path_buf());
            }
        }
        if f.rel_path.ends_with("conftest.py")
            && f.source.contains("pytest_pycollect")
            && let Some(dir) = f.abs_path.parent()
        {
            out.insert(dir.to_path_buf());
        }
    }
    out
}

/// The last segment of the name a Python file is imported by.
fn python_module(rel_path: &str) -> &str {
    let path = rel_path.strip_suffix(".py").unwrap_or(rel_path);
    let path = path.strip_suffix("/__init__").unwrap_or(path);
    path.rsplit('/').next().unwrap_or(path)
}

/// Every token of `source` that could name a helper: a superset, so the
/// narrowing in [`PackageIndex::for_file`] never hides a name the analyzer
/// would look up. Three splits are unioned: on anything but ASCII
/// alphanumerics, `_` and `$`-free Unicode letters (`fine`); on ASCII
/// punctuation and whitespace only, which keeps identifiers with Unicode
/// connector punctuation or combining marks (`re‿set`) whole; and the same
/// keeping `#`, for Rust raw identifiers (`r#match`), whose bare form
/// (`match`) the fine split already yields.
fn identifier_tokens(source: &str) -> std::collections::BTreeSet<&str> {
    let fine = |c: char| !(c.is_alphanumeric() || c == '_' || c == '$');
    let coarse = |c: char| c.is_ascii() && !(c.is_ascii_alphanumeric() || c == '_' || c == '$');
    let hashed = |c: char| coarse(c) && c != '#';
    source
        .split(fine)
        .chain(source.split(coarse))
        .chain(source.split(hashed))
        .filter(|t| !t.is_empty())
        .collect()
}

/// Helpers each file can see from the rest of the repository, keyed by
/// relative path (see [`PackageIndex`]).
pub fn package_helpers(
    files: &[ScannedFile],
) -> std::collections::BTreeMap<String, crate::dataflow::helpers::FileHelpers> {
    let index = PackageIndex::build(files, 1);
    files
        .iter()
        .filter_map(|f| index.for_file(f).map(|h| (f.rel_path.clone(), h)))
        .collect()
}

fn analyze_source_with_helpers(
    rel_path: &str,
    language: Language,
    source: &str,
    ts_helpers: Option<&std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>>,
    package: Option<&crate::dataflow::helpers::FileHelpers>,
    declared_test: bool,
) -> Result<FileAnalysis> {
    // A file is test code by its path, or by a `#[cfg(test)] mod x;` that
    // declares it (see [`declared_test_modules`]).
    let is_test_file = declared_test || Language::is_test_source(Path::new(rel_path), source);
    let whole = crate::walk::bounded(source, || {
        analyze_whole(
            rel_path,
            language,
            source,
            ts_helpers,
            package,
            is_test_file,
        )
    });
    whole.unwrap_or_else(|| {
        Ok(unanalysed(
            rel_path,
            language,
            is_test_file,
            TOO_MUCH.into(),
        ))
    })
}

fn analyze_whole(
    rel_path: &str,
    language: Language,
    source: &str,
    ts_helpers: Option<&std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>>,
    package: Option<&crate::dataflow::helpers::FileHelpers>,
    is_test_file: bool,
) -> Result<FileAnalysis> {
    let _reading = setup::Reading::enter(package.map(|p| p.setup).unwrap_or_default());
    let tree = match parse_guarded(language, source) {
        Ok(t) => t,
        Err(reason) => {
            return Ok(unanalysed(rel_path, language, is_test_file, reason));
        }
    };
    // The project's own skip and focus names, for this file's analysis.
    let mut skips = package.map(|p| p.pack_skips.clone()).unwrap_or_default();
    if language == Language::Python {
        skips.extend(crate::dataflow::helpers::python_skips_by_name(
            tree.root_node(),
            source,
        ));
    }
    let _markers = crate::packs::ProjectMarkers::enter(
        crate::packs::language_family(language),
        crate::packs::Markers {
            skips,
            focus: package.map(|p| p.pack_focus.clone()).unwrap_or_default(),
        },
    );

    let mut analysis = FileAnalysis {
        unanalyzed: None,
        ..unanalysed(rel_path, language, is_test_file, String::new())
    };

    let root = tree.root_node();
    use crate::dataflow::helpers;
    let (around, given) = (stored::COUNTED.take(), stored::TOLD.take());
    let storing = stored::STORING.take();
    // Read once for the syntax rules and the data flow.
    match language {
        Language::Rust => {
            let h = &helpers::rust_file_helpers(root, source).with_package(package);
            rust::analyze(root, source, rel_path, is_test_file, h, &mut analysis);
            crate::dataflow::analyze_rust_dataflow_with_helpers(
                root,
                source,
                rel_path,
                h,
                &mut analysis,
            );
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            js_ts::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            if is_test_file {
                let none = std::collections::BTreeMap::new();
                crate::dataflow::analyze_ts_dataflow_with_helpers(
                    root,
                    source,
                    rel_path,
                    &mut analysis,
                    ts_helpers.unwrap_or(&none),
                    package,
                );
            }
        }
        Language::Python => {
            let h = helpers::python_file_helpers(root, source).with_package(package);
            python::analyze(
                root,
                source,
                rel_path,
                is_test_file,
                h.clone(),
                &mut analysis,
            );
            if is_test_file {
                crate::dataflow::analyze_python_dataflow_with_helpers(
                    root,
                    source,
                    rel_path,
                    h,
                    &mut analysis,
                );
            }
        }
        Language::Go => {
            let h = &helpers::go_file_helpers(root, source).with_package(package);
            go::analyze(root, source, rel_path, is_test_file, h, &mut analysis);
            if is_test_file || rel_path.ends_with("_test.go") {
                crate::dataflow::analyze_go_dataflow_with_helpers(
                    root,
                    source,
                    rel_path,
                    h,
                    &mut analysis,
                );
            }
        }
        Language::Kotlin => {
            kotlin::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
        }
        Language::CSharp => {
            csharp::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
        }
        Language::Ruby => {
            ruby::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
        }
        Language::Java => {
            let h = &helpers::java_file_helpers(root, source).with_package(package);
            java::analyze(root, source, rel_path, is_test_file, h, &mut analysis);
            crate::dataflow::analyze_java_dataflow_with_helpers(
                root,
                source,
                rel_path,
                h,
                &mut analysis,
            );
        }
    }
    let splits = package.map_or(&[][..], |p| &p.splits);
    doubt_stored(
        stored::COUNTED.replace(around),
        (source, language == Language::Rust),
        splits,
        &mut analysis,
    );
    stored::doubt_callers(root, source, language, &mut analysis);
    let told = stored::TOLD.replace(given);
    stored::STORING.set(storing);
    analysis.given = told.into_iter().collect();
    // What was read is still reported; what was lost makes the file partial.
    analysis.unanalyzed = tests_lost_to_syntax_errors(language, root, source, &analysis.tests)
        .or_else(|| {
            (!is_test_file)
                .then(|| placeholder_lost_to_syntax_errors(root, source))
                .flatten()
        })
        .or(analysis.unanalyzed.take());
    let tags = tags::Tags::new(language, root, source);
    tags.bind(&mut analysis.tests);
    if language != Language::JavaScript
        && language != Language::TypeScript
        && language != Language::Tsx
    {
        scope::attach(language, root, source, &tags, &mut analysis.tests);
    }
    let around = std::cell::OnceCell::new();
    analysis.loose_tags = tags.loose(root, source, &analysis.tests, |row| {
        is_test_file || {
            let tests: Vec<_> = analysis.tests.iter().collect();
            let around =
                around.get_or_init(|| scope::rows_around_tests(language, root, source, &tests));
            around.iter().any(|(from, to)| (*from..=*to).contains(&row))
        }
    });
    if matches!(language, Language::Python | Language::Ruby) {
        let ruby = language == Language::Ruby;
        mark_replaced_tests(root, source, rel_path, ruby, &mut analysis);
    }
    // A file read on its own knows only its own classes.
    let own;
    let collection = match package {
        Some(p) => &p.collection,
        None => {
            let classes = if ts_helpers.is_none() && language == Language::Python {
                crate::dataflow::helpers::python_classes(root, source)
            } else {
                Vec::new()
            };
            own = collected::Collection {
                bare: collected::bare_classes(&classes),
                refused: collected::refused_classes(&classes),
                ..Default::default()
            };
            &own
        }
    };
    collected::mark(
        language,
        root,
        source,
        rel_path,
        collection,
        setup::current(),
        &mut analysis,
    );
    if is_test_file || !analysis.tests.is_empty() {
        let package = package.map(|p| &*p.parked);
        parked::mark(language, root, source, rel_path, package, &mut analysis);
    }

    let comments = CommentSpans::new(root, source);
    if !is_test_file {
        detect_hardcoded_secrets(source, rel_path, &comments, &mut analysis);
    }
    detect_weak_oracles(source, rel_path, &mut analysis);

    apply_inline_suppressions(root, source, &comments, &mut analysis);

    Ok(analysis)
}

/// Where a file's comments are, for the rules that read its text by line: a
/// `//` or `#` inside a string starts no comment, and `#key` in a JavaScript
/// class is a private field.
struct CommentSpans {
    /// In source order.
    spans: Vec<(usize, usize)>,
    /// The first byte of each line.
    lines: Vec<usize>,
}

impl CommentSpans {
    fn new(root: Node<'_>, source: &str) -> Self {
        let mut spans = Vec::new();
        crate::walk::preorder(root, |n, _| {
            if n.kind().contains("comment") {
                spans.push((n.start_byte(), n.end_byte()));
                return crate::walk::Visit::Skip;
            }
            crate::walk::Visit::Descend
        });
        spans.sort_unstable();
        let mut at = 0;
        let lines = source
            .split_inclusive('\n')
            .map(|l| {
                let start = at;
                at += l.len();
                start
            })
            .collect();
        Self { spans, lines }
    }

    /// Whether the byte at `column` of the line numbered `line` from 0 is in
    /// a comment.
    fn holds(&self, line: usize, column: usize) -> bool {
        let Some(at) = self.lines.get(line).map(|l| l + column) else {
            return false;
        };
        let i = self.spans.partition_point(|s| s.0 <= at);
        i > 0 && at < self.spans[i - 1].1
    }
}

/// The lines from the first attribute or decorator of a declaration to its
/// name, from 0, and the name.
struct Head {
    rows: (usize, usize),
    name: String,
    /// The lines within a list of an argument there, from 0: what is said on
    /// one is about the row of the table it holds, not about the test.
    tables: Vec<(usize, usize)>,
}

/// The declarations of a file that begin on a line above their name.
fn heads(root: Node<'_>, source: &str) -> Vec<Head> {
    let mut out: Vec<Head> = Vec::new();
    // Rust has the attributes of an item before it.
    let mut attributes: Option<usize> = None;
    crate::walk::preorder(root, |n, _| {
        let row = n.start_position().row;
        match n.kind() {
            "attribute_item" => {
                attributes.get_or_insert(row);
                return crate::walk::Visit::Skip;
            }
            kind if kind.contains("comment") => return crate::walk::Visit::Skip,
            _ if !n.is_named() => return crate::walk::Visit::Descend,
            _ => {}
        }
        let table = matches!(
            n.kind(),
            "array"
                | "array_expression"
                | "collection_literal"
                | "dictionary"
                | "element_value_array_initializer"
                | "initializer_expression"
                | "list"
                | "set"
                | "tuple"
        );
        let last = n.end_position().row;
        if table
            && last > row + 1
            && let Some(head) = out.last_mut().filter(|h| last <= h.rows.1)
        {
            head.tables.push((row + 1, last - 1));
        }
        let from = attributes.take().unwrap_or(row);
        let of = n.child_by_field_name("definition").unwrap_or(n);
        let kind = of.kind();
        let declares = kind.ends_with("_declaration")
            || kind.ends_with("_definition")
            || kind == "function_item";
        if declares
            && let Some(name) = of.child_by_field_name("name")
            && name.start_position().row > from
            && out.last().is_none_or(|h| h.rows.1 < from)
        {
            out.push(Head {
                rows: (from, name.start_position().row),
                // Kotlin: a name of several words is written in backticks.
                name: node_text(name, source).trim().trim_matches('`').to_string(),
                tables: Vec::new(),
            });
        }
        crate::walk::Visit::Descend
    });
    out
}

/// The suppression markers of a file, and what each covers.
struct Markers<'s> {
    lines: Vec<&'s str>,
    /// Read once per line however many findings it has (all of them, in a
    /// file written on one line).
    read: Vec<Option<Option<Marker>>>,
    heads: Vec<Head>,
    /// The lines of each head that have a marker.
    of_head: Vec<Option<Vec<usize>>>,
}

impl<'s> Markers<'s> {
    fn new(root: Node<'_>, source: &'s str) -> Self {
        let lines: Vec<&str> = source.lines().collect();
        let heads = heads(root, source);
        Self {
            read: vec![None; lines.len()],
            of_head: vec![None; heads.len()],
            lines,
            heads,
        }
    }

    fn at(&mut self, i: usize, comments: &CommentSpans) -> Option<&Marker> {
        let line = self.lines.get(i)?;
        self.read[i]
            .get_or_insert_with(|| suppression_marker(line, |c| comments.holds(i, c)))
            .as_ref()
    }

    /// The head that `finding` is on, if it is about what is declared there.
    fn head_of(&self, finding: &Finding) -> Option<usize> {
        let row = finding.line.saturating_sub(1);
        let i = self.heads.partition_point(|h| h.rows.0 <= row);
        let i = i.checked_sub(1)?;
        let head = &self.heads[i];
        (row <= head.rows.1 && finding.symbol.ends_with(&head.name)).then_some(i)
    }

    /// The lines, from 0, of the markers that suppress `finding`.
    fn covering(&mut self, finding: &Finding, comments: &CommentSpans) -> Vec<usize> {
        let row = finding.line.saturating_sub(1);
        // Each place a marker for it may be, and whether that is above it.
        let mut at: Vec<(Option<usize>, bool)> =
            vec![(Some(row), false), (row.checked_sub(1), true)];
        if let Some(h) = self.head_of(finding) {
            let (from, to) = self.heads[h].rows;
            if self.of_head[h].is_none() {
                let mut with: Vec<usize> = (from..=to)
                    .filter(|&i| self.at(i, comments).is_some())
                    .collect();
                let tables = &self.heads[h].tables;
                with.retain(|i| !tables.iter().any(|t| (t.0..=t.1).contains(i)));
                self.of_head[h] = Some(with);
            }
            at.push((from.checked_sub(1), true));
            at.extend(self.of_head[h].iter().flatten().map(|&i| (Some(i), false)));
        }
        let mut out: Vec<usize> = Vec::new();
        for (i, above) in at {
            let Some(i) = i.filter(|i| !out.contains(i)) else {
                continue;
            };
            if self
                .at(i, comments)
                .is_some_and(|m| (m.alone || !above) && marker_suppresses(&m.rest, finding.kind))
            {
                out.push(i);
            }
        }
        out
    }
}

/// Filters findings suppressed via `codeproof:ignore` or `codeproof:ignore[<kind>]`
/// in a comment on the finding's line, or in one that has the line above it
/// to itself. Behind code a marker is about that code: it says nothing of
/// the line below. One behind an attribute or a decorator of a test, or above
/// the first of them, is about the test; one behind a row of a table there is
/// about that row.
fn apply_inline_suppressions(
    root: Node<'_>,
    source: &str,
    comments: &CommentSpans,
    analysis: &mut FileAnalysis,
) {
    if analysis.findings.is_empty() || !mentions_marker(source) {
        return;
    }
    let mut markers = Markers::new(root, source);
    let before = analysis.findings.len();
    let mut used = std::collections::BTreeSet::new();
    analysis.findings.retain(|f| {
        let covering = markers.covering(f, comments);
        used.extend(covering.iter().map(|i| i + 1));
        covering.is_empty()
    });
    analysis.suppressed_findings += before - analysis.findings.len();
    analysis.suppressing_lines.extend(used);
}

const MARK: &str = "codeproof:ignore";

fn mentions_marker(source: &str) -> bool {
    let (text, mark) = (source.as_bytes(), MARK.as_bytes());
    text.windows(mark.len())
        .any(|w| w[0].eq_ignore_ascii_case(&mark[0]) && w.eq_ignore_ascii_case(mark))
}

/// A suppression that is written near a finding and does not cover it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IdleMarker {
    pub file: String,
    pub line: usize,
    /// The line of the finding that is still reported.
    pub finding: usize,
    pub reason: &'static str,
}

/// The last line of what begins on each, from 0: a declaration, by the line
/// of its name as well, or a call (`it.skip('refunds', …)`).
fn ends(root: Node<'_>) -> std::collections::BTreeMap<usize, usize> {
    let mut out = std::collections::BTreeMap::new();
    crate::walk::preorder(root, |n, _| {
        let kind = n.kind();
        let declares = kind.ends_with("_declaration")
            || kind.ends_with("_definition")
            || matches!(kind, "function_item" | "method" | "singleton_method");
        if declares || matches!(kind, "call_expression" | "call" | "expression_statement") {
            let end = n.end_position().row;
            out.entry(n.start_position().row).or_insert(end);
            if let Some(name) = n.child_by_field_name("name").filter(|_| declares) {
                out.entry(name.start_position().row).or_insert(end);
            }
        }
        crate::walk::Visit::Descend
    });
    out
}

/// The `codeproof:ignore` comments that whoever wrote them most likely takes
/// to be in effect for one of `findings`, which were all reported all the
/// same: on the lines just above one, and in what it is about. `root` is
/// what the files of the findings are named from. One of the lines that
/// `used` has for a file did suppress something, and is not idle.
pub fn idle_markers(
    root: &std::path::Path,
    findings: &[Finding],
    used: &std::collections::BTreeSet<(String, usize)>,
) -> Vec<IdleMarker> {
    /// How far above a finding a marker is still taken to be meant for it.
    const NEAR: usize = 3;
    let mut by_file: std::collections::BTreeMap<&str, Vec<&Finding>> = Default::default();
    for f in findings {
        by_file.entry(&f.file).or_default().push(f);
    }
    let mut out = Vec::new();
    for (file, findings) in by_file {
        let path = std::path::Path::new(file);
        let Some(language) = Language::from_path(path) else {
            continue;
        };
        let Ok(source) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        if !mentions_marker(&source) {
            continue;
        }
        let Ok(tree) = parse_guarded(language, &source) else {
            continue;
        };
        let comments = CommentSpans::new(tree.root_node(), &source);
        let mut markers = Markers::new(tree.root_node(), &source);
        // The lines with a marker that suppressed nothing.
        let mut idle: Vec<usize> = Vec::new();
        for (i, line) in markers.lines.iter().enumerate() {
            let lower = line.to_ascii_lowercase();
            let written = lower.match_indices(MARK).any(|(at, _)| {
                let after = &lower[at + MARK.len()..];
                comments.holds(i, at) && !continues_the_word(after)
            });
            if written && !used.contains(&(file.to_string(), i + 1)) {
                idle.push(i);
            }
        }
        if idle.is_empty() {
            continue;
        }
        let ends = ends(tree.root_node());
        let mut seen = std::collections::BTreeSet::new();
        for f in findings {
            let row = f.line.saturating_sub(1);
            let head = markers
                .head_of(f)
                .map_or((row, row), |h| markers.heads[h].rows);
            let from = head.0.saturating_sub(NEAR);
            let end = ends.get(&row).copied().unwrap_or(row);
            let first = idle.partition_point(|&i| i < from);
            for &i in idle[first..].iter().take_while(|&&i| i <= end) {
                if seen.contains(&i) {
                    continue;
                }
                let inside = i > row;
                let on_it = (head.0..=head.1).contains(&i) || i == row;
                let above = i + 1 == head.0 || i + 1 == row;
                let reason = match markers.at(i, &comments) {
                    None if inside => continue,
                    None => {
                        "the comment only mentions it: a comment has to begin with it, or to end with it behind a reason and a `-`, `:` or `.`, and a reason with a word such as `not` or `removed` is none"
                    }
                    Some(m) if marker_suppresses(&m.rest, f.kind) => match m.alone {
                        _ if inside => {
                            "it belongs on the line of the finding, or alone on the line directly above"
                        }
                        true => "it is not on the line directly above",
                        false => "it stands behind other code, and is about that line alone",
                    },
                    Some(m) if names_a_rule(&m.rest) => {
                        if !(on_it || (above && m.alone)) {
                            continue;
                        }
                        "it is for another rule"
                    }
                    Some(_) if inside => continue,
                    Some(_) => "it names no rule there is",
                };
                seen.insert(i);
                out.push(IdleMarker {
                    file: file.to_string(),
                    line: i + 1,
                    finding: f.line,
                    reason,
                });
            }
        }
    }
    out
}

/// [`idle_markers`] in words.
pub fn idle_markers_notes(markers: &[IdleMarker]) -> Vec<String> {
    markers
        .iter()
        .map(|m| {
            format!(
                "{}:{}: this codeproof:ignore does not cover the finding on line {}: {}",
                crate::term::sanitize(&m.file),
                m.line,
                m.finding,
                m.reason
            )
        })
        .collect()
}

/// Whether what follows a marker names a rule, though not the one asked for.
fn names_a_rule(rest: &str) -> bool {
    FindingKind::all()
        .iter()
        .any(|k| marker_suppresses(rest, *k))
}

/// A `codeproof:ignore` on a line.
#[derive(Clone)]
struct Marker {
    /// What follows it, in lower case.
    rest: String,
    /// The line holds nothing but comments.
    alone: bool,
}

/// The `codeproof:ignore` on `line`, if a comment begins with one, or ends
/// with one after its reason (`// flaky, #12 - codeproof:ignore[skipped_test]`):
/// a comment that only mentions the marker (`never write codeproof:ignore
/// here`) is prose. `codeproof:ignored` and `codeproof:ignore-file` are other
/// words.
fn suppression_marker(line: &str, in_comment: impl Fn(usize) -> bool) -> Option<Marker> {
    let lower = line.to_ascii_lowercase();
    let pos = lower.match_indices(MARK).map(|(at, _)| at).find(|&at| {
        let before = lower[..at].trim_end();
        let after = &lower[at + MARK.len()..];
        // `//`, `///`, `/*`, `/**`, `#`, or the `*` a block comment's line
        // begins with.
        let begins = before.is_empty()
            || before.trim_start() == "*"
            || ["//", "/*", "#", "/**", "//!", "/*!"]
                .iter()
                .any(|sign| before.ends_with(sign));
        in_comment(at)
            && (begins || ends_comment(&lower, at, after, &in_comment))
            && !continues_the_word(after)
    })?;
    // JSX has its comments in braces: `{/* codeproof:ignore */}`.
    let inner = line
        .trim()
        .strip_prefix('{')
        .and_then(|l| l.strip_suffix('}'));
    let jsx = inner.is_some_and(|l| l.trim().starts_with("/*") && l.trim().ends_with("*/"));
    let alone = line
        .char_indices()
        .all(|(at, c)| c.is_whitespace() || (jsx && matches!(c, '{' | '}')) || in_comment(at));
    Some(Marker {
        rest: lower[pos + MARK.len()..].trim_start().to_string(),
        alone,
    })
}

/// Whether `after` makes another word of the marker before it.
fn continues_the_word(after: &str) -> bool {
    after.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

/// Whether the marker at `at` of `line`, in lower case, closes a comment that
/// began with a reason, which punctuation sets apart from it. One that
/// speaks of taking the marker away, or of not writing it, is no reason.
/// `after` is what follows the marker.
fn ends_comment(line: &str, at: usize, after: &str, in_comment: &impl Fn(usize) -> bool) -> bool {
    /// A longer text is no reason but a description.
    const LONGEST: usize = 400;
    const AGAINST: &[&str] = &[
        "avoid",
        "cannot",
        "delete",
        "deleted",
        "deletes",
        "deleting",
        "dont",
        "drop",
        "dropped",
        "dropping",
        "drops",
        "eg",
        "example",
        "forbid",
        "forbidden",
        "had",
        "instead",
        "longer",
        "neither",
        "never",
        "no",
        "none",
        "nor",
        "not",
        "obsolete",
        "reject",
        "rejected",
        "rejects",
        "removal",
        "remove",
        "removed",
        "removes",
        "removing",
        "replace",
        "replaced",
        "replaces",
        "stale",
        "stop",
        "unlike",
        "was",
        "were",
        "without",
    ];
    let rest = match after.strip_prefix('[').and_then(|l| l.split_once(']')) {
        Some((_, rest)) => rest,
        None => after,
    };
    let rest = rest.trim();
    let ends = rest.is_empty() || matches!(rest, "*/" | "*/}" | "*/ }") || rest.starts_with("-- ");
    let before = line[..at].trim_end();
    if !ends || !before.ends_with(['-', ':', '.', '\u{2013}', '\u{2014}']) {
        return false;
    }
    // The code before the comment says nothing of the marker.
    let mut from = at;
    for (i, _) in line[..at].char_indices().rev() {
        if !in_comment(i) {
            break;
        }
        if at - i > LONGEST {
            return false;
        }
        from = i;
    }
    let reason = line[from..at].replace("e.g", "eg").replace('\u{2019}', "'");
    reason
        // `jest/no-disabled-tests` is the name of something.
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '_' | '-' | '/')))
        .map(|w| w.trim_matches(['\'', '-', '/']))
        .all(|w| !(AGAINST.contains(&w) || w.ends_with("n't")))
}

/// True when the text after a `codeproof:ignore` marker covers `kind`:
/// no list of rules, or one that names it. A list that is never closed names
/// no rule. A rule named without brackets (`codeproof:ignore: CP005`) limits
/// the marker as well: it must not come to cover every rule. Nor must a
/// misspelt one: what stands in parentheses, or first and looks like a rule
/// (`assertionles_test`, `CP0O3`), covers nothing when no rule has that name.
/// Any other text is a reason: `codeproof:ignore: the helper asserts`.
fn marker_suppresses(rest: &str, kind: FindingKind) -> bool {
    let names =
        |tag: &str, k: &FindingKind| tag == k.slug() || tag == k.rule_id().to_ascii_lowercase();
    let mut listed = rest
        .trim_start_matches([':', '(', '=', ' ', '\t'])
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .take_while(|w| FindingKind::all().iter().any(|k| names(w, k)))
        .peekable();
    if !rest.starts_with('[') && listed.peek().is_some() {
        return listed.any(|w| names(w, &kind));
    }
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let Some(end) = after_bracket.find(']') else {
            return false;
        };
        let scoped = after_bracket[..end].trim();
        return scoped.split(',').any(|tag| {
            tag.trim() == kind.slug() || tag.trim() == kind.rule_id().to_ascii_lowercase()
        });
    }
    let first = rest
        .trim_start_matches([':', '=', ' ', '\t'])
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | ')' | '*'))
        .next()
        .unwrap_or("");
    !first.starts_with('(') && !looks_like_a_rule(first)
}

/// Whether a word is written as a rule is: a slug's words joined by `_`, or
/// `cp` and three more characters, one of them a digit.
fn looks_like_a_rule(word: &str) -> bool {
    let plain = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    plain
        && (word.trim_matches('_').contains('_')
            || word.strip_prefix("cp").is_some_and(|n| {
                (2..=4).contains(&n.len()) && n.contains(|c: char| c.is_ascii_digit())
            }))
}

/// Scans production files for high-confidence hardcoded secret patterns.
fn detect_hardcoded_secrets(
    source: &str,
    file: &str,
    comments: &CommentSpans,
    out: &mut FileAnalysis,
) {
    let sk_prefix = concat!("sk", "-");
    let ghp_prefix = concat!("ghp", "_");
    let akia_prefix = concat!("AK", "IA");
    let pem_tail = concat!("PRIVATE KEY", "-----");
    let lines: Vec<&str> = source.lines().collect();

    for (idx, raw_line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        let indent = raw_line.len() - raw_line.trim_start().len();
        let mut raw_line = *raw_line;
        if (trimmed.starts_with("//") || trimmed.starts_with('#')) && comments.holds(idx, indent) {
            // To JavaScript, C# and others a line, and the comment with it,
            // ends at each of these too: what follows runs.
            match raw_line.find(['\r', '\u{2028}', '\u{2029}', '\u{85}']) {
                Some(end) => raw_line = &raw_line[end..],
                None => continue,
            }
        }

        if pem_begins_key(raw_line, pem_tail)
            && pem_has_key_body(raw_line, &lines[idx + 1..], pem_tail)
        {
            out.findings.push(Finding {
                kind: FindingKind::HardcodedSecret,
                severity: Severity::Critical,
                confidence: Confidence::High,
                file: file.to_string(),
                line: line_no,
                column: 1,
                symbol: "<secret>".to_string(),
                message: "Hardcoded private key material found in source".to_string(),
                snippet: clip_snippet(trimmed),
            });
            continue;
        }

        let matched_token = has_prefixed_token(raw_line, sk_prefix, 20, |c| {
            c.is_ascii_alphanumeric() || c == '_' || c == '-'
        }) || has_prefixed_token(raw_line, ghp_prefix, 20, |c| {
            c.is_ascii_alphanumeric()
        }) || has_prefixed_token(raw_line, akia_prefix, 16, |c| {
            c.is_ascii_uppercase() || c.is_ascii_digit()
        });

        if matched_token {
            out.findings.push(Finding {
                kind: FindingKind::HardcodedSecret,
                severity: Severity::Critical,
                confidence: Confidence::High,
                file: file.to_string(),
                line: line_no,
                column: 1,
                symbol: "<secret>".to_string(),
                message: "Potential hardcoded API key or access token detected".to_string(),
                snippet: "[redacted secret line]".to_string(),
            });
        }
    }
}

/// A PEM `BEGIN … PRIVATE KEY` header of any key type (`RSA`, `EC`,
/// `OPENSSH`, `ENCRYPTED` or none).
fn pem_begins_key(line: &str, tail: &str) -> bool {
    let Some(at) = line.find("-----BEGIN ") else {
        return false;
    };
    let rest = &line[at + "-----BEGIN ".len()..];
    rest.find(tail).is_some_and(|end| {
        rest[..end]
            .chars()
            .all(|c| c.is_ascii_uppercase() || c == ' ')
    })
}

/// Key material follows the header: a run of at least 32 base64 characters
/// on the rest of its line (after an escaped `\n`) or on the next line. A
/// bare header (`BEGIN_PRIVATE_KEY = "-----BEGIN …-----"`, a parser
/// constant, or a header an encoder writes) carries no key.
fn pem_has_key_body(line: &str, following: &[&str], tail: &str) -> bool {
    let after = line
        .find(tail)
        .map(|i| &line[i + tail.len()..])
        .unwrap_or("");
    let run = |s: &str| {
        let mut best = 0;
        let mut cur = 0;
        for c in s.chars() {
            if c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=' {
                cur += 1;
                best = best.max(cur);
            } else {
                cur = 0;
            }
        }
        best >= 32
    };
    if run(&after.replace("\\n", " ")) {
        return true;
    }
    // The body may follow a few lines on: after legacy encryption headers
    // (`Proc-Type:`, `DEK-Info:`), a blank line, or string-building noise
    // (`"\n" +`, `""`). The first other line decides.
    for next in following.iter().take(8) {
        let t = next.trim();
        // Quotes, concatenation and escapes go; spaces stay, so `const
        // name = 1` never reads as one base64 run.
        let stripped: String = t
            .replace("\\n", "")
            .chars()
            .filter(|c| !matches!(c, '"' | '\'' | '`' | '+' | ',' | ';' | '(' | ')' | '\\'))
            .collect();
        let bare = stripped.trim();
        let header = bare.starts_with("Proc-Type:") || bare.starts_with("DEK-Info:");
        if bare.is_empty() || header {
            continue;
        }
        // A body line is base64 and nothing else (once quotes and
        // concatenation are gone): a long identifier is not key material.
        return bare.len() >= 32
            && bare
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    }
    false
}

fn has_prefixed_token(
    line: &str,
    prefix: &str,
    min_tail_len: usize,
    valid_char: fn(char) -> bool,
) -> bool {
    let mut start = 0;
    while let Some(rel) = line[start..].find(prefix) {
        let abs = start + rel;
        let before_ok = abs == 0
            || !line[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let tail = &line[abs + prefix.len()..];
        let key: Vec<char> = tail.chars().take_while(|&c| valid_char(c)).collect();
        // `ghp_XXXXXXXXXXXXXXXXXXXX` stands for a token.
        let placeholder = key.iter().collect::<std::collections::HashSet<_>>().len() < 3;
        if before_ok && key.len() >= min_tail_len && !placeholder {
            return true;
        }
        start = abs + prefix.len();
    }
    false
}

fn clip_snippet(s: &str) -> String {
    clip_chars(s, 100)
}

/// Truncates `s` to at most `max` characters (not bytes), appending `...` when clipped.
/// Never splits a multi-byte UTF-8 character.
pub fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(3);
    let mut out: String = s.chars().take(keep).collect();
    out.push_str("...");
    out
}

/// Extracts `@req(ID)` and `req: ID` requirement identifiers from comments, titles, or names.
pub fn extract_requirement_ids(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tags::tags_in(text)
        .into_iter()
        .flat_map(|(_, _, ids)| ids)
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

pub(crate) fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    // A slice of a `str` at char boundaries is valid UTF-8 already;
    // `utf8_text` would validate it again, in time proportional to its
    // length, for every call (quadratic over nested nodes' texts).
    // A Kotlin file's root may hold the line break `parse_text` ends it with.
    let end = node.end_byte().min(source.len());
    source.get(node.start_byte()..end).unwrap_or("")
}

pub(crate) fn first_line_snippet(node: Node<'_>, source: &str) -> String {
    let raw = node_text(node, source);
    let line = raw.lines().next().unwrap_or("").trim();
    clip_snippet(line)
}

pub(crate) fn make_finding(
    kind: FindingKind,
    severity: Severity,
    file: &str,
    node: Node<'_>,
    symbol: impl Into<String>,
    message: impl Into<String>,
    source: &str,
) -> Finding {
    // Both name the test, which may be named by as long a string as its file
    // holds, once for each of its findings.
    const MAX_SYMBOL: usize = 500;
    const MAX_MESSAGE: usize = 2000;
    let clipped = |s: String, max: usize| {
        if s.len() > max {
            clip_chars(&s, max)
        } else {
            s
        }
    };
    let pos = node.start_position();
    Finding {
        kind,
        severity,
        confidence: Confidence::High,
        file: file.to_string(),
        line: pos.row + 1,
        column: pos.column + 1,
        symbol: clipped(symbol.into(), MAX_SYMBOL),
        message: clipped(message.into(), MAX_MESSAGE),
        snippet: first_line_snippet(node, source),
    }
}

/// True if a comment inside `node` explains the code (`// Fall back to
/// parse as a double below.`) rather than marking work left to do (`//
/// TODO`, `// FIXME`). An empty block that says why it is empty is a
/// deliberate choice, not a swallowed error.
pub(crate) fn has_explanatory_comment(node: Node<'_>, source: &str) -> bool {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.kind().contains("comment") {
            let text = node_text(n, source);
            let words = text
                .trim_start_matches(['/', '*', '#', '!', ' ', '\t'])
                .trim_end_matches(['/', '*', ' ', '\t', '\r', '\n'])
                .trim();
            let lower = words.to_ascii_lowercase();
            if !words.is_empty()
                && !contains_placeholder_phrase(words)
                && !lower.contains("fixme")
                && !lower.contains("xxx")
                && !lower.contains("hack")
            {
                return true;
            }
            continue;
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    false
}

/// True if asserting `operand == operand` checks nothing: the operand is
/// non-empty and contains no call. When it contains one (`list(keys) ==
/// list(keys)`), each side evaluates the call again, so the assertion
/// checks that the result is repeatable (a view, not a one-shot
/// iterator; a deterministic function), which can fail.
pub(crate) fn is_pure_repeat(operand: &str) -> bool {
    let op = operand.trim();
    !op.is_empty() && !op.contains('(')
}

/// How code says that it is not written yet: the one list for every language.
const UNWRITTEN: [&str; 6] = [
    "not implemented",
    "unimplemented",
    "not yet implemented",
    "to be implemented",
    "not currently implemented",
    "not been implemented",
];

pub(crate) fn contains_placeholder_phrase(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    says_stub(&lower) || is_unwritten(&lower, 2, || true)
}

fn says_stub(lower: &str) -> bool {
    let words = ["todo", "stub", "placeholder"];
    words.iter().any(|w| lower.contains(w))
}

/// Whether `lower`, in lower case, says that the code around it is not written:
/// by one of the `first` of [`UNWRITTEN`] wherever it stands. The others are
/// said of one case as well (`mode b is not yet implemented`), so that they
/// count only if that is the `whole` of a function; and what is `to be
/// implemented by subclasses` is [left to them](is_for_subclasses).
pub(crate) fn is_unwritten(lower: &str, first: usize, whole: impl Fn() -> bool) -> bool {
    let (first, others) = UNWRITTEN.split_at(first);
    let said = |p: &&str| {
        let mut at = lower
            .match_indices(*p)
            .map(|(at, _)| &lower[at + p.len()..]);
        at.any(|after| !is_for_subclasses(after))
    };
    first.iter().any(|p| lower.contains(p))
        || says_implement_me(lower)
        || others.iter().any(said) && whole()
}

/// Whether `after`, in lower case, goes on with `by subclasses`, `in the derived
/// class` or the like.
fn is_for_subclasses(after: &str) -> bool {
    let mut words = after.split_whitespace();
    if !after.starts_with(' ') || !matches!(words.next(), Some("by" | "in")) {
        return false;
    }
    let mut kind = false;
    for w in words {
        match w {
            "a" | "an" | "the" | "each" | "every" | "any" | "all" | "its" => {}
            "child" | "derived" | "inheriting" | "concrete" | "extending" => kind = true,
            _ => {
                let of = ["subclass", "sub-class"].iter().any(|s| w.starts_with(s));
                return of || kind && w.starts_with("class");
            }
        }
    }
    false
}

/// Whether `n`, a throw or a panic, says that the code around it is not
/// written.
pub(crate) fn is_unwritten_failure(n: Node<'_>, source: &str) -> bool {
    let lower = node_text(n, source).to_ascii_lowercase();
    says_stub(&lower) || is_unwritten(&lower, 2, || does_only(n).is_some())
}

/// The function whose body is no more than `n`: a method too, or a closure that
/// a variable names. One that is given to a call or stands in a table is a case.
pub(crate) fn does_only(mut n: Node<'_>) -> Option<Node<'_>> {
    while let Some(p) = n.parent() {
        match p.kind() {
            "expression_statement"
            | "statement_list"
            | "statements"
            | "block"
            | "statement_block"
            | "constructor_body"
            | "function_body"
            | "body_statement"
            | "arrow_expression_clause" => {
                let mut walk = p.walk();
                let mut of = p.named_children(&mut walk);
                if of.any(|c| c.id() != n.id() && !c.kind().contains("comment")) {
                    return None;
                }
            }
            "arrow_function"
            | "function_expression"
            | "closure_expression"
            | "lambda_expression" => {
                let named = ["variable_declarator", "let_declaration"];
                return p.parent().filter(|v| named.contains(&v.kind()));
            }
            // `const table = { load() { … } }`
            "method_definition" => {
                return Some(p).filter(|p| p.parent().is_some_and(|o| o.kind() != "object"));
            }
            "method"
            | "singleton_method"
            | "function_item"
            | "function_declaration"
            | "local_function_statement"
            | "method_declaration"
            | "constructor_declaration" => {
                return Some(p);
            }
            _ => return None,
        }
        n = p;
    }
    None
}

/// `implement me`, what GoLand writes into a stub, and not `implement
/// metrics`. `lower` is in lower case.
pub(crate) fn says_implement_me(lower: &str) -> bool {
    lower
        .match_indices("implement me")
        .any(|(at, m)| !lower[at + m.len()..].starts_with(|c: char| c.is_alphanumeric()))
}

/// True for a function whose whole body is to say that it is not written:
/// `return errors.New("not implemented")`, `bail!("not implemented")`. The
/// message must be no more than that; one that says what is not supported,
/// and where, is a refusal. `body` is a block or an expression.
pub(crate) fn only_says_unwritten(body: Node<'_>, source: &str, makers: &[&str]) -> bool {
    let mut only = body;
    while only.kind().contains("block") || only.kind().contains("statement_list") {
        let mut w = only.walk();
        let mut stmts = only
            .named_children(&mut w)
            .filter(|c| !c.kind().contains("comment"));
        let (Some(first), None) = (stmts.next(), stmts.next()) else {
            return false;
        };
        only = first;
    }
    let text = node_text(only, source);
    if text.len() > 200 {
        return false;
    }
    let mut quoted = text.split('"');
    let (Some(before), Some(said), Some(after), None) =
        (quoted.next(), quoted.next(), quoted.next(), quoted.next())
    else {
        return false;
    };
    let before: String = before.chars().filter(|c| !c.is_whitespace()).collect();
    let said = said.to_lowercase();
    let said = said.trim_matches(|c: char| !c.is_alphanumeric());
    let said = said.trim_end_matches(" yet");
    makers.iter().any(|m| before.ends_with(m))
        && !after.contains('+')
        && (matches!(said, "implement me" | "todo") || UNWRITTEN.contains(&said))
}

/// Classification of one assertion line for CP015.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OracleStrength {
    Weak,
    Strong,
}

/// Classifies a line that contains an assertion. Returns `None` for lines
/// that are not assertions. "Weak" means the assertion only checks that a
/// value exists or an operation succeeded, never what the value is.
fn classify_assertion_line(line: &str) -> Option<OracleStrength> {
    let l = line.trim();
    if l.starts_with("//") || l.starts_with('#') && !l.starts_with("#[") || l.starts_with('*') {
        return None;
    }
    let compact: String = l.chars().filter(|c| !c.is_whitespace()).collect();

    // JavaScript / TypeScript expect(...) matchers. A method `.expect(`
    // (Rust's `Result::expect`, `x.expect("msg")`) is not a matcher.
    // The boundary is checked on the line with its spaces, so `await
    // expect(` and `return expect(` are matchers.
    if l.match_indices("expect(").any(|(i, _)| {
        l[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c == '.' || c == '_' || c.is_ascii_alphanumeric()))
    }) {
        // Type checks (`toBeInstanceOf`, `isinstance`) are deliberately not
        // weak: a real-repository corpus showed they usually assert a contract.
        const WEAK: [&str; 7] = [
            ".toBeDefined()",
            ".toBeTruthy()",
            ".not.toBeNull()",
            ".not.toBeUndefined()",
            ".not.toBeFalsy()",
            // Whatever is there.
            ").toEqual(expect.anything())",
            ").toStrictEqual(expect.anything())",
        ];
        return Some(if WEAK.iter().any(|w| compact.contains(w)) {
            OracleStrength::Weak
        } else {
            OracleStrength::Strong
        });
    }
    // Rust assertion macros.
    if let Some(rest) = compact
        .strip_prefix("assert!(")
        .or_else(|| compact.strip_prefix("debug_assert!("))
    {
        let inner = rest.trim_end_matches(';');
        let inner = inner.strip_suffix(')').unwrap_or(inner);
        let weak = inner.ends_with(".is_some()")
            || inner.ends_with(".is_ok()")
            || (inner.starts_with('!') && inner.ends_with(".is_empty()"));
        // `assert!(a.is_some() && a.unwrap() == 3)` carries a real check.
        let compound = inner.contains("&&") || inner.contains("==") || inner.contains("||");
        return Some(if weak && !compound {
            OracleStrength::Weak
        } else {
            OracleStrength::Strong
        });
    }
    if compact.starts_with("assert_eq!(")
        || compact.starts_with("assert_ne!(")
        || compact.starts_with("assert_matches!(")
        || compact.starts_with("debug_assert_eq!(")
    {
        return Some(OracleStrength::Strong);
    }
    // Python.
    if let Some(expr) = l.strip_prefix("assert ") {
        let expr = expr.split(',').next().unwrap_or(expr).trim();
        let weak = expr.ends_with(" is not None")
            || expr.starts_with("len(") && (expr.ends_with("> 0") || expr.ends_with(">= 1"));
        return Some(if weak {
            OracleStrength::Weak
        } else {
            OracleStrength::Strong
        });
    }
    if compact.starts_with("self.assert")
        || compact.starts_with("assert") && !compact.starts_with("assert.") && compact.contains('(')
    {
        // unittest / JUnit / AssertJ style.
        let weak = compact.starts_with("self.assertIsNotNone(")
            || compact.starts_with("assertNotNull(")
            || compact.starts_with("Assertions.assertNotNull(")
            || compact.starts_with("assertThat(") && compact.ends_with(".isNotNull();");
        return Some(if weak {
            OracleStrength::Weak
        } else {
            OracleStrength::Strong
        });
    }
    // Go testify.
    if compact.starts_with("assert.") || compact.starts_with("require.") {
        let weak = compact.starts_with("assert.NotNil(")
            || compact.starts_with("require.NotNil(")
            || compact.starts_with("assert.NoError(")
            || compact.starts_with("require.NoError(");
        return Some(if weak {
            OracleStrength::Weak
        } else {
            OracleStrength::Strong
        });
    }
    if compact.starts_with("t.Error") || compact.starts_with("t.Fatal") {
        return Some(OracleStrength::Strong);
    }
    None
}

/// CP015: flags active tests whose every assertion is a weak oracle.
fn detect_weak_oracles(source: &str, rel_path: &str, analysis: &mut FileAnalysis) {
    if analysis.tests.is_empty() {
        return;
    }
    let lines: Vec<&str> = source.lines().collect();
    // Each line classified once, however many tests span it (all of
    // them, in a file written on one line).
    let mut classified: Vec<Option<Option<OracleStrength>>> = vec![None; lines.len()];
    let mut new = Vec::new();
    for tc in &analysis.tests {
        if tc.skipped || tc.assertions == 0 || tc.end_line < tc.line {
            continue;
        }
        let range = tc.line.saturating_sub(1)..tc.end_line.min(lines.len());
        let body = lines.get(range.clone()).unwrap_or(&[]);
        let mut weak = 0usize;
        let mut strong = 0usize;
        let mut first_weak: Option<(usize, &str)> = None;
        for (i, line) in body.iter().enumerate() {
            let class =
                *classified[range.start + i].get_or_insert_with(|| classify_assertion_line(line));
            match class {
                Some(OracleStrength::Weak) => {
                    weak += 1;
                    first_weak.get_or_insert((tc.line + i, line.trim()));
                }
                Some(OracleStrength::Strong) => strong += 1,
                None => {}
            }
        }
        if strong == 0
            && weak > 0
            && let Some((line, snippet)) = first_weak
        {
            new.push(Finding {
                kind: FindingKind::WeakOracle,
                severity: FindingKind::WeakOracle.default_severity(),
                confidence: crate::model::Confidence::Medium,
                file: rel_path.to_string(),
                line,
                column: 1,
                symbol: tc.name.clone(),
                message: format!(
                    "Test `{}` only checks that values exist or calls succeed ({weak} weak assertion(s)); it would pass with wrong results",
                    tc.name
                ),
                snippet: snippet.chars().take(160).collect(),
            });
        }
    }
    analysis.findings.extend(new);
}
