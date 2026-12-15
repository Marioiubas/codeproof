pub mod go;
pub mod java;
pub mod js_ts;
pub mod python;
pub mod rust;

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

/// Files nested deeper than this are not parsed: the tree walkers recurse,
/// and an adversarial file must not be able to exhaust the stack.
pub const MAX_NESTING_DEPTH: usize = 2_000;

/// Upper bound on the syntactic nesting depth of `source`, computed without
/// parsing: the deepest run of open brackets, or of indentation levels.
/// String and comment contents are counted too, so the bound is conservative.
pub fn nesting_depth(source: &str) -> usize {
    let mut brackets = 0usize;
    let mut max = 0usize;
    for b in source.bytes() {
        match b {
            b'(' | b'[' | b'{' => {
                brackets += 1;
                max = max.max(brackets);
            }
            b')' | b']' | b'}' => brackets = brackets.saturating_sub(1),
            _ => {}
        }
    }
    // Indentation levels (Python blocks nest without brackets).
    let mut indents: Vec<usize> = vec![0];
    for line in source.lines() {
        let body = line.trim_start_matches([' ', '\t']);
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let width = line.len() - body.len();
        while indents.len() > 1 && width < *indents.last().unwrap_or(&0) {
            indents.pop();
        }
        if width > *indents.last().unwrap_or(&0) {
            indents.push(width);
        }
        max = max.max(indents.len() - 1);
    }
    max
}

/// Why `source` is not parsed, if it is nested beyond [`MAX_NESTING_DEPTH`].
pub fn depth_refusal(source: &str) -> Option<String> {
    let depth = nesting_depth(source);
    (depth > MAX_NESTING_DEPTH).then(|| {
        format!("too deeply nested to analyse safely (depth {depth} > {MAX_NESTING_DEPTH})")
    })
}

/// Runs `f` on a thread with a large stack, so recursion over deep but
/// admissible syntax trees cannot overflow the caller's (often 8 MB) stack.
pub fn with_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    const STACK: usize = 256 * 1024 * 1024;
    std::thread::scope(|s| {
        match std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(s, f)
        {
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
    let excludes = build_exclude_globset(&config.project.exclude)?;
    let mut files = Vec::new();
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());

    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .build();

    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        // Symlinks are never followed: a link could point outside the
        // repository (its target would be read and reported) or loop.
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        // A file reached through a linked directory is outside the tree too.
        match fs::canonicalize(path) {
            Ok(c) if c.starts_with(&canonical_root) => {}
            _ => continue,
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");

        if excludes.is_match(&rel) {
            continue;
        }

        let Some(language) = Language::from_path(path) else {
            continue;
        };

        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };

        files.push(ScannedFile {
            abs_path: path.to_path_buf(),
            rel_path: rel,
            language,
            source,
        });
    }

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(files)
}

/// Analyzes all supported source files in `root`.
pub fn analyze_repo(
    root: &Path,
    config: &CodeProofConfig,
) -> Result<(Vec<ScannedFile>, Vec<FileAnalysis>)> {
    let files = collect_source_files(root, config)?;
    let analyses = with_large_stack(|| -> Result<Vec<FileAnalysis>> {
        let ts_helpers = crate::dataflow::resolve_ts_helper_exports(&files);
        let packages = package_helpers(&files);
        let mut analyses = Vec::with_capacity(files.len());
        for file in &files {
            // Contain analyzer panics to the file that caused them, so one
            // pathological input yields a clear error naming the file instead of
            // aborting the whole process with exit 101.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                analyze_source_with_helpers(
                    &file.rel_path,
                    file.language,
                    &file.source,
                    Some(&ts_helpers),
                    packages.get(&file.rel_path),
                )
            }));
            let analysis = match outcome {
                Ok(result) => result?,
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
            };
            analyses.push(analysis);
        }
        Ok(analyses)
    })?;
    Ok((files, analyses))
}

/// Parses and analyzes a single source file using its tree-sitter grammar.
pub fn analyze_source(rel_path: &str, language: Language, source: &str) -> Result<FileAnalysis> {
    with_large_stack(|| analyze_source_with_helpers(rel_path, language, source, None, None))
}

/// Helpers each file can see from the other files of its package (see
/// [`crate::dataflow::helpers::package_scope`]), keyed by relative path.
/// A file's own helpers are not included; the analyzers add them.
pub fn package_helpers(
    files: &[ScannedFile],
) -> std::collections::BTreeMap<String, crate::dataflow::helpers::FileHelpers> {
    use crate::dataflow::helpers::{self, FileHelpers, Share, package_scope};
    use std::collections::{BTreeMap, BTreeSet};
    // Helpers per peer file, grouped by scope.
    let mut peers: BTreeMap<String, Vec<(&str, FileHelpers)>> = BTreeMap::new();
    // Return types, repository-wide, for the typed languages: a call to a
    // function that every declaration of that name declares with no
    // return value (or as returning its receiver) discards nothing.
    let mut typed_void: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    let mut typed_value: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    let typed_key = |l: Language| match l {
        Language::Java => Some("java"),
        Language::Go => Some("go"),
        Language::Rust => Some("rust"),
        _ => None,
    };
    // Python classes, repository-wide, to find overridden base methods.
    let mut py_classes = Vec::new();
    for f in files {
        let typed = typed_key(f.language);
        let (scope, share) = match package_scope(f.language, &f.rel_path) {
            Some(s) => s,
            // Go production files: only their return types are indexed.
            None if typed.is_some() => (String::new(), Share::Nothing),
            None => continue,
        };
        if share == Share::Nothing && typed.is_none() && f.language != Language::Python {
            continue;
        }
        if depth_refusal(&f.source).is_some() {
            continue;
        }
        let mut parser = Parser::new();
        if parser.set_language(&f.language.ts_language()).is_err() {
            continue;
        }
        let Some(tree) = parser.parse(&f.source, None) else {
            continue;
        };
        let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            helpers::file_helpers(f.language, tree.root_node(), &f.source)
        }));
        if let Ok(mut h) = parsed {
            if let Some(k) = typed {
                typed_void
                    .entry(k)
                    .or_default()
                    .extend(h.no_return.iter().cloned());
                typed_value
                    .entry(k)
                    .or_default()
                    .extend(h.returns_value.iter().cloned());
            }
            if f.language == Language::Python
                && let Ok(classes) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    helpers::python_classes(tree.root_node(), &f.source)
                }))
            {
                py_classes.extend(classes);
            }
            match share {
                Share::Nothing => continue,
                Share::Macros => {
                    h.asserting.clear();
                    h.no_return.clear();
                    h.returns_value.clear();
                    h.calls.clear();
                }
                Share::All => {}
            }
            if h.is_empty() {
                continue;
            }
            peers
                .entry(scope)
                .or_default()
                .push((f.rel_path.as_str(), h));
        }
    }
    let mut out = BTreeMap::new();
    for f in files {
        let Some((scope, _)) = package_scope(f.language, &f.rel_path) else {
            continue;
        };
        let Some(list) = peers.get(&scope) else {
            continue;
        };
        let mut merged = FileHelpers::default();
        for (path, h) in list {
            if *path != f.rel_path {
                merged.extend(h);
            }
        }
        if !merged.is_empty() {
            out.insert(f.rel_path.clone(), merged);
        }
    }
    let py_overridden = helpers::python_overridden(&py_classes);
    if !py_overridden.is_empty() {
        for f in files.iter().filter(|f| f.language == Language::Python) {
            let entry = out.entry(f.rel_path.clone()).or_default();
            entry.overridden.extend(py_overridden.iter().cloned());
        }
    }
    for f in files {
        let Some(k) = typed_key(f.language) else {
            continue;
        };
        let void = typed_void.get(k);
        let value = typed_value.get(k);
        if void.is_none_or(|v| v.is_empty()) && value.is_none_or(|v| v.is_empty()) {
            continue;
        }
        let entry = out.entry(f.rel_path.clone()).or_default();
        if let Some(v) = void {
            entry.no_return.extend(v.iter().cloned());
        }
        if let Some(v) = value {
            entry.returns_value.extend(v.iter().cloned());
        }
    }
    out
}

fn analyze_source_with_helpers(
    rel_path: &str,
    language: Language,
    source: &str,
    ts_helpers: Option<&std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>>,
    package: Option<&crate::dataflow::helpers::FileHelpers>,
) -> Result<FileAnalysis> {
    let is_test_file = Language::is_test_file(Path::new(rel_path));
    if let Some(reason) = depth_refusal(source) {
        return Ok(FileAnalysis {
            path: rel_path.to_string(),
            language,
            is_test_file,
            findings: Vec::new(),
            tests: Vec::new(),
            suppressed_findings: 0,
            unanalyzed: Some(reason),
        });
    }
    let mut parser = Parser::new();
    parser
        .set_language(&language.ts_language())
        .with_context(|| {
            format!(
                "Failed to load tree-sitter grammar for {}",
                language.display_name()
            )
        })?;
    let tree = parser
        .parse(source, None)
        .with_context(|| format!("Failed to parse {rel_path}"))?;

    let mut analysis = FileAnalysis {
        path: rel_path.to_string(),
        language,
        is_test_file,
        findings: Vec::new(),
        tests: Vec::new(),
        suppressed_findings: 0,
        unanalyzed: None,
    };

    let root = tree.root_node();
    match language {
        Language::Rust => {
            rust::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            crate::dataflow::analyze_rust_dataflow_with_package(
                root,
                source,
                rel_path,
                package,
                &mut analysis,
            );
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            js_ts::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            if is_test_file {
                if let Some(helpers) = ts_helpers {
                    crate::dataflow::analyze_ts_dataflow_with_helpers(
                        root,
                        source,
                        rel_path,
                        &mut analysis,
                        helpers,
                    );
                } else {
                    crate::dataflow::analyze_ts_dataflow(root, source, rel_path, &mut analysis);
                }
            }
        }
        Language::Python => {
            python::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            if is_test_file {
                crate::dataflow::analyze_python_dataflow(root, source, rel_path, &mut analysis);
            }
        }
        Language::Go => {
            go::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            if is_test_file || rel_path.ends_with("_test.go") {
                crate::dataflow::analyze_go_dataflow_with_package(
                    root,
                    source,
                    rel_path,
                    package,
                    &mut analysis,
                );
            }
        }
        Language::Java => {
            java::analyze(root, source, rel_path, is_test_file, package, &mut analysis);
            crate::dataflow::analyze_java_dataflow_with_package(
                root,
                source,
                rel_path,
                package,
                &mut analysis,
            );
        }
    }

    if !is_test_file {
        detect_hardcoded_secrets(source, rel_path, &mut analysis);
    }
    detect_weak_oracles(source, rel_path, &mut analysis);

    apply_inline_suppressions(source, &mut analysis);

    Ok(analysis)
}

/// Filters findings suppressed via `codeproof:ignore` or `codeproof:ignore[<kind>]`
/// on the finding line or the line immediately preceding it.
fn apply_inline_suppressions(source: &str, analysis: &mut FileAnalysis) {
    let lines: Vec<&str> = source.lines().collect();
    let mut kept = Vec::with_capacity(analysis.findings.len());

    for finding in analysis.findings.drain(..) {
        let line_idx = finding.line.saturating_sub(1);
        let current_line = lines.get(line_idx).copied().unwrap_or("");
        let prev_line = line_idx
            .checked_sub(1)
            .and_then(|idx| lines.get(idx).copied())
            .unwrap_or("");

        if is_line_suppressed(current_line, finding.kind)
            || is_line_suppressed(prev_line, finding.kind)
        {
            analysis.suppressed_findings += 1;
        } else {
            kept.push(finding);
        }
    }

    analysis.findings = kept;
}

fn is_line_suppressed(line: &str, kind: FindingKind) -> bool {
    let lower = line.to_ascii_lowercase();
    let Some(pos) = lower.find("codeproof:ignore") else {
        return false;
    };
    let rest = lower[pos + "codeproof:ignore".len()..].trim_start();
    if let Some(after_bracket) = rest.strip_prefix('[')
        && let Some(end) = after_bracket.find(']')
    {
        let scoped = after_bracket[..end].trim();
        return scoped.split(',').any(|tag| {
            tag.trim() == kind.slug() || tag.trim() == kind.rule_id().to_ascii_lowercase()
        });
    }
    true
}

/// Scans production files for high-confidence hardcoded secret patterns.
fn detect_hardcoded_secrets(source: &str, file: &str, out: &mut FileAnalysis) {
    let sk_prefix = concat!("sk", "-");
    let ghp_prefix = concat!("ghp", "_");
    let akia_prefix = concat!("AK", "IA");
    let pem_header = concat!("-----BEGIN ", "PRIVATE KEY-----");
    let rsa_pem_header = concat!("-----BEGIN RSA ", "PRIVATE KEY-----");

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }

        if raw_line.contains(pem_header) || raw_line.contains(rsa_pem_header) {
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
        let tail_len = tail.chars().take_while(|&c| valid_char(c)).count();
        if before_ok && tail_len >= min_tail_len {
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
    let mut ids = Vec::new();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();

    // Scan for `@req(...)`
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find("@req(") {
        let abs = search_from + pos + 5;
        if let Some(end_rel) = text[abs..].find(')') {
            let inner = &text[abs..abs + end_rel];
            for token in inner.split(|c: char| c == ',' || c.is_whitespace()) {
                let cleaned = token.trim().trim_matches(|c| c == '"' || c == '\'');
                if is_valid_req_id(cleaned) && !ids.iter().any(|existing| existing == cleaned) {
                    ids.push(cleaned.to_string());
                }
            }
            search_from = abs + end_rel + 1;
        } else {
            break;
        }
    }

    // Scan for `req: ID`
    let mut idx = 0;
    while idx + 4 <= bytes.len() {
        // Compare bytes, not `&str` slices: `idx` may sit inside a multi-byte
        // UTF-8 character, and slicing a `str` there panics.
        if bytes.len() - idx >= 4 && bytes[idx..idx + 4].eq_ignore_ascii_case(b"req:") {
            let after = idx + 4;
            let rest = text[after..].trim_start();
            let token: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if is_valid_req_id(&token) && !ids.iter().any(|existing| existing == &token) {
                ids.push(token);
            }
            idx = after;
        } else {
            idx += 1;
        }
    }

    ids
}

fn is_valid_req_id(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 40
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && token.chars().any(|c| c.is_ascii_alphanumeric())
}

pub(crate) fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    node.utf8_text(source.as_bytes()).unwrap_or("")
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
    let pos = node.start_position();
    Finding {
        kind,
        severity,
        confidence: Confidence::High,
        file: file.to_string(),
        line: pos.row + 1,
        column: pos.column + 1,
        symbol: symbol.into(),
        message: message.into(),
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

pub(crate) fn contains_placeholder_phrase(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("not implemented")
        || lower.contains("unimplemented")
        || lower.contains("todo")
        || lower.contains("stub")
        || lower.contains("placeholder")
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

    // JavaScript / TypeScript expect(...) matchers.
    if compact.contains("expect(") {
        // Type checks (`toBeInstanceOf`, `isinstance`) are deliberately not
        // weak: a real-repository corpus showed they usually assert a contract.
        const WEAK: [&str; 5] = [
            ".toBeDefined()",
            ".toBeTruthy()",
            ".not.toBeNull()",
            ".not.toBeUndefined()",
            ".not.toBeFalsy()",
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
    let mut new = Vec::new();
    for tc in &analysis.tests {
        if tc.skipped || tc.assertions == 0 || tc.end_line < tc.line {
            continue;
        }
        let body = lines
            .get(tc.line.saturating_sub(1)..tc.end_line.min(lines.len()))
            .unwrap_or(&[]);
        let mut weak = 0usize;
        let mut strong = 0usize;
        let mut first_weak: Option<(usize, &str)> = None;
        for (i, line) in body.iter().enumerate() {
            match classify_assertion_line(line) {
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
