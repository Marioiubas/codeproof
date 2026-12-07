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
        if !path.is_file() {
            continue;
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
    let ts_helpers = crate::dataflow::resolve_ts_helper_exports(&files);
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
    Ok((files, analyses))
}

/// Parses and analyzes a single source file using its tree-sitter grammar.
pub fn analyze_source(rel_path: &str, language: Language, source: &str) -> Result<FileAnalysis> {
    analyze_source_with_helpers(rel_path, language, source, None)
}

fn analyze_source_with_helpers(
    rel_path: &str,
    language: Language,
    source: &str,
    ts_helpers: Option<&std::collections::BTreeMap<(String, String), crate::dataflow::ValueOrigin>>,
) -> Result<FileAnalysis> {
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

    let is_test_file = Language::is_test_file(Path::new(rel_path));
    let mut analysis = FileAnalysis {
        path: rel_path.to_string(),
        language,
        is_test_file,
        findings: Vec::new(),
        tests: Vec::new(),
        suppressed_findings: 0,
    };

    let root = tree.root_node();
    match language {
        Language::Rust => {
            rust::analyze(root, source, rel_path, is_test_file, &mut analysis);
            crate::dataflow::analyze_rust_dataflow(root, source, rel_path, &mut analysis);
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            js_ts::analyze(root, source, rel_path, is_test_file, &mut analysis);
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
            python::analyze(root, source, rel_path, is_test_file, &mut analysis);
            if is_test_file {
                crate::dataflow::analyze_python_dataflow(root, source, rel_path, &mut analysis);
            }
        }
        Language::Go => {
            go::analyze(root, source, rel_path, is_test_file, &mut analysis);
            if is_test_file || rel_path.ends_with("_test.go") {
                crate::dataflow::analyze_go_dataflow(root, source, rel_path, &mut analysis);
            }
        }
        Language::Java => {
            java::analyze(root, source, rel_path, is_test_file, &mut analysis);
            crate::dataflow::analyze_java_dataflow(root, source, rel_path, &mut analysis);
        }
    }

    if !is_test_file {
        detect_hardcoded_secrets(source, rel_path, &mut analysis);
    }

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

pub(crate) fn contains_placeholder_phrase(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("not implemented")
        || lower.contains("unimplemented")
        || lower.contains("todo")
        || lower.contains("stub")
        || lower.contains("placeholder")
}
