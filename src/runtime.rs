use crate::config::{CodeProofConfig, RequirementSpec};
use crate::exec::ExecutionPolicy;
use crate::language::Language;
use crate::model::{
    CoverageAttribution, ExecutionEdge, ExecutionGraph, FileCoverage, RequirementCoverageEvidence,
    RuntimeEvidenceSummary, TestCase,
};
use crate::runner::{run_command_leaving_out, run_command_with_policy};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Loaded runtime coverage bundle, including optional explicit per-test execution edges.
#[derive(Debug, Clone)]
pub struct LoadedRuntimeCoverage {
    pub summary: RuntimeEvidenceSummary,
    pub per_test_edges: Vec<ExecutionEdge>,
}

#[derive(Debug, Deserialize)]
struct PerTestCoverageFileInput {
    file: String,
    #[serde(default)]
    lines_instrumented: Option<usize>,
    #[serde(default)]
    executed_lines: Vec<usize>,
    #[serde(default)]
    missed_lines: Vec<usize>,
    #[serde(default)]
    branches_instrumented: usize,
    #[serde(default)]
    branches_executed: usize,
    #[serde(default)]
    missed_branch_lines: Vec<usize>,
}

#[derive(Debug, Deserialize)]
struct PerTestCoverageEntry {
    #[serde(default)]
    requirement_id: Option<String>,
    test_name: String,
    #[serde(default)]
    test_file: String,
    #[serde(default)]
    files: Vec<PerTestCoverageFileInput>,
}

#[derive(Debug, Deserialize)]
struct PerTestCoverageDocument {
    attribution: String,
    tests: Vec<PerTestCoverageEntry>,
}

#[derive(Debug, Deserialize)]
struct IstanbulLocPos {
    line: usize,
}

#[derive(Debug, Deserialize)]
struct IstanbulLoc {
    start: IstanbulLocPos,
}

#[derive(Debug, Deserialize)]
struct IstanbulBranchEntry {
    #[serde(default)]
    line: Option<usize>,
    #[serde(default)]
    loc: Option<IstanbulLoc>,
    #[serde(default)]
    locations: Vec<IstanbulLoc>,
}

#[derive(Debug, Deserialize)]
struct IstanbulStatementEntry {
    start: IstanbulLocPos,
}

#[derive(Debug, Deserialize)]
struct IstanbulFileEntry {
    #[serde(default)]
    path: Option<String>,
    #[serde(default, rename = "statementMap")]
    statement_map: BTreeMap<String, IstanbulStatementEntry>,
    #[serde(default)]
    s: BTreeMap<String, u64>,
    #[serde(default, rename = "branchMap")]
    branch_map: BTreeMap<String, IstanbulBranchEntry>,
    #[serde(default)]
    b: BTreeMap<String, Vec<u64>>,
    #[serde(default)]
    l: BTreeMap<String, u64>,
}

thread_local! {
    /// Further roots that coverage paths are reported under while coverage
    /// from an isolated run is parsed: the container's workdir mount
    /// (`/workspace`) and the host path of the workspace copy. Set only for
    /// the duration of [`with_coverage_roots`].
    static COVERAGE_ROOTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `f` with `roots` as further roots for [`normalize_coverage_path`]:
/// a reported path under one of them (at a component boundary) is made
/// relative to it, like a path under the repository root.
pub fn with_coverage_roots<T>(roots: &[String], f: impl FnOnce() -> T) -> T {
    struct Restore(Vec<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = std::mem::take(&mut self.0);
            COVERAGE_ROOTS.with(|r| *r.borrow_mut() = prev);
        }
    }
    let roots: Vec<String> = roots
        .iter()
        .map(|r| r.replace('\\', "/").trim_end_matches('/').to_string())
        .filter(|r| !r.is_empty())
        .collect();
    let prev = COVERAGE_ROOTS.with(|r| std::mem::replace(&mut *r.borrow_mut(), roots));
    let _restore = Restore(prev);
    f()
}

/// The roots an isolated run's coverage paths can be reported under: the
/// container's workdir mount and the copy's host path (as given and
/// canonical).
fn isolated_coverage_roots(policy: &ExecutionPolicy, copy: Option<&Path>) -> Vec<String> {
    let mut roots = Vec::new();
    if policy.mode == crate::model::ExecutionMode::Isolated
        && let Some(cfg) = policy.isolation.as_ref()
    {
        roots.push(cfg.workdir_mount.clone());
    }
    if let Some(c) = copy {
        roots.push(c.to_string_lossy().into_owned());
        if let Ok(canon) = crate::paths::canonicalize(c) {
            roots.push(canon.to_string_lossy().into_owned());
        }
    }
    roots
}

/// Normalizes a reported coverage path against `root` into a POSIX-style relative path.
///
/// Within [`with_coverage_roots`], a path under one of those roots is made
/// relative to it as well (isolated runs report `/workspace/src/a.py`).
/// Whether a normalised coverage path names a file inside the project: it is
/// relative, and has no `..` (or root, or Windows prefix) component.
pub fn stays_in_root(rel: &str) -> bool {
    use std::path::Component;
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.starts_with('\\')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        && !rel.split(['/', '\\']).any(|part| part == "..")
}

pub fn normalize_coverage_path(root: &Path, raw: &str) -> String {
    let trimmed_raw = raw.trim();
    let candidate = if Path::new(trimmed_raw).is_absolute()
        && let Ok(canon_raw) = crate::paths::canonicalize(trimmed_raw)
    {
        canon_raw.to_string_lossy().replace('\\', "/")
    } else {
        trimmed_raw.replace('\\', "/")
    };

    // A directory prefix matches only at a component boundary: `/x/repo`
    // is not a prefix of `/x/repo2/src/a.rs`.
    fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
        let rest = path.strip_prefix(dir)?;
        (rest.is_empty() || rest.starts_with('/')).then(|| rest.trim_start_matches('/'))
    }
    let mut normalized = candidate;
    let root_norm = root.to_string_lossy().replace('\\', "/");
    let root_trimmed = root_norm.trim_end_matches('/');
    if !root_trimmed.is_empty()
        && let Some(rest) = under(&normalized, root_trimmed)
    {
        normalized = rest.to_string();
    }
    if let Ok(canon) = crate::paths::canonicalize(root) {
        let canon_norm = canon.to_string_lossy().replace('\\', "/");
        let canon_trimmed = canon_norm.trim_end_matches('/');
        if !canon_trimmed.is_empty()
            && let Some(rest) = under(&normalized, canon_trimmed)
        {
            normalized = rest.to_string();
        } else if let Some(no_private) = canon_trimmed.strip_prefix("/private")
            && !no_private.is_empty()
            && let Some(rest) = under(&normalized, no_private)
        {
            normalized = rest.to_string();
        }
    }
    // Windows coverage tools often spell the drive or directories in another
    // case (`c:\users\...`), or use a verbatim `\\?\` path: compare
    // component-wise, ignoring case, against the canonical root.
    if cfg!(windows)
        && crate::paths::is_rooted_or_prefixed(&normalized)
        && let Ok(canon) = crate::paths::canonicalize(root)
        && let Some(rel) = crate::paths::strip_root_prefix(
            &canon.to_string_lossy(),
            &normalized,
            crate::paths::CASE_INSENSITIVE_PATHS,
        )
    {
        normalized = rel;
    }
    // The isolated-run roots: the container's `/workspace` and the copy's
    // host path, which on Windows starts with a drive (`C:/...`) and may be
    // spelled in another case.
    if normalized.starts_with('/') || crate::paths::is_rooted_or_prefixed(&normalized) {
        let extra = COVERAGE_ROOTS.with(|r| r.borrow().clone());
        let rel = extra.iter().find_map(|r| {
            under(&normalized, r).map(str::to_string).or_else(|| {
                cfg!(windows)
                    .then(|| {
                        crate::paths::strip_root_prefix(
                            r,
                            &normalized,
                            crate::paths::CASE_INSENSITIVE_PATHS,
                        )
                    })
                    .flatten()
            })
        });
        if let Some(rest) = rel {
            normalized = rest;
        }
    }
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_string();
    }
    normalized
}

/// The path of a `file://` URL's remainder: `/C:/x` is the Windows path
/// `C:/x` (`file:///C:/x`), anything else is kept as is.
fn file_url_path(rest: &str) -> &str {
    match rest.as_bytes() {
        [b'/', d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic() => &rest[1..],
        _ => rest,
    }
}

/// Automatically collects runtime coverage via `[project].coverage_command` or native
/// per-test Node.js `NODE_V8_COVERAGE` traces.
pub fn collect_runtime_coverage(
    root: &Path,
    config: &CodeProofConfig,
    tests: &[TestCase],
    policy: &ExecutionPolicy,
) -> Result<LoadedRuntimeCoverage> {
    policy.ensure_can_execute()?;

    if let Some(ref cov_cmd) = config.project.coverage_command {
        const CANDIDATES: &[&str] = &[
            "coverage/lcov.info",
            "coverage/coverage-final.json",
            "lcov.info",
            "coverage",
        ];
        let places: Vec<&str> = match &config.project.coverage_path {
            Some(p) => vec![p.as_str()],
            None => CANDIDATES.to_vec(),
        };
        // A report that is there before the command runs, committed or left by
        // an earlier run, is not what the command measured: it is out of the
        // way during the run, and back afterwards unless the command wrote
        // another. Removing it also makes a build tool that skips up-to-date
        // work write it again.
        let in_place = matches!(policy.mode, crate::model::ExecutionMode::TrustedLocal);
        let _only_one = if in_place {
            let lock = only_one_at_a_time(root)?;
            put_back_what_was_left(root, &places);
            lock
        } else {
            None
        };
        let old = reports_already_there(root, &places);
        let _set_aside = if in_place {
            SetAside::take(root, &old)?
        } else {
            SetAside::default()
        };
        let left_out: Vec<std::path::PathBuf> = old
            .iter()
            .filter_map(|p| p.strip_prefix(root).ok().map(Path::to_path_buf))
            .collect();
        // Isolated and brokered modes run on a copy of the tree: the coverage
        // output is read from the copy, as that is where the command wrote it.
        let (exec, workspace) =
            run_command_leaving_out(cov_cmd, root, policy, None, &[], &left_out)?;
        let out_root = workspace.as_ref().map_or(root, |w| w.path());
        if exec.timed_out {
            anyhow::bail!("Coverage command timed out: `{cov_cmd}`");
        }
        if !exec.passed {
            let err_tail = exec
                .stderr
                .lines()
                .rev()
                .take(12)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            let was_there = if old.is_empty() {
                String::new()
            } else {
                let names: Vec<String> = left_out.iter().map(|p| p.display().to_string()).collect();
                format!(
                    " (while it ran, the report that was there before, {}, was out of the way: a coverage command has to write the report itself)",
                    names.join(", ")
                )
            };
            anyhow::bail!(
                "Coverage command `{cov_cmd}` failed (exit {}): {err_tail}{was_there}",
                exec.exit_code
            );
        }

        let cov_rel = places
            .iter()
            .map(Path::new)
            .find(|rel| out_root.join(rel).exists())
            .map(Path::to_path_buf)
            .ok_or_else(|| {
                let was_there = if old.is_empty() {
                    ""
                } else {
                    "; a report was there before the command ran, and it is not used: pass it with `--coverage <PATH>` if it is the one to read"
                };
                anyhow::anyhow!(
                    "Coverage command `{cov_cmd}` succeeded but no coverage output found (configure `[project].coverage_path`){was_there}"
                )
            })?;
        let Some(ws) = workspace else {
            return load_runtime_coverage(root, &cov_rel);
        };
        // The output is read from the copy, which the container could
        // write: never through a link, only a regular file, of bounded size
        // (`crate::confined`). Paths in it are under the container's
        // workdir (`/workspace/src/a.py`), the copy, or relative; they are
        // mapped back onto the repository, and source files are read from
        // the repository, not the copy. The report is named by where it
        // would be in the tree, as the copy is deleted.
        let in_copy = ws.path().join(&cov_rel);
        let roots = isolated_coverage_roots(policy, Some(ws.path()));
        let mut loaded = with_coverage_roots(&roots, || {
            load_coverage_from(root, &in_copy, Some(ws.path()))
        })?;
        if loaded.summary.report_path == in_copy.display().to_string() {
            loaded.summary.report_path = root.join(&cov_rel).display().to_string();
        }
        return Ok(loaded);
    }

    collect_node_per_test_v8_coverage(root, tests, policy)
}

/// The coverage reports at `places` now: a file or a link, or in a directory
/// the V8 documents, which are all read together.
fn reports_already_there(root: &Path, places: &[&str]) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for place in places {
        let path = root.join(place);
        if !path.is_dir() {
            if fs::symlink_metadata(&path).is_ok() {
                out.push(path);
            }
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        out.extend(entries.flatten().map(|e| e.path()).filter(|p| {
            // Reading a named pipe would wait for ever.
            p.extension().is_some_and(|e| e == "json")
                && p.is_file()
                && fs::read_to_string(p).is_ok_and(|raw| {
                    serde_json::from_str::<V8CoverageDocument>(&raw)
                        .is_ok_and(|d| !d.result.is_empty())
                })
        }));
    }
    out
}

/// Two runs at once in one directory would each take the report that the
/// other puts back, or writes, for its own. Held until dropped, or the
/// process is gone. `None` where files cannot be locked.
fn only_one_at_a_time(root: &Path) -> Result<Option<fs::File>> {
    // Where a directory can be locked, nothing is written.
    let file = if cfg!(unix) {
        fs::File::open(root).ok()
    } else {
        let dir = root.join(".codeproof");
        let path = dir.join("coverage.lock");
        if crate::output::refuse_planted_links(&path).is_ok() {
            let _ = fs::create_dir_all(&dir);
        }
        crate::output::open_append(&path).ok()
    };
    let Some(file) = file else {
        return Ok(None);
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => anyhow::bail!(
            "Another CodeProof run is measuring coverage in this directory: start this one again when it is done, or use another checkout"
        ),
        Err(fs::TryLockError::Error(_)) => Ok(None),
    }
}

/// Puts back the reports that a run which was killed had set aside.
fn put_back_what_was_left(root: &Path, places: &[&str]) {
    for place in places {
        for left in crate::paths::SavedFile::left(root, Path::new(place)) {
            left.restore();
        }
    }
}

/// Files out of the way until this is dropped.
#[derive(Default)]
struct SetAside(Vec<(crate::paths::SavedFile, crate::interrupt::Registration)>);

impl SetAside {
    fn take(root: &Path, paths: &[std::path::PathBuf]) -> Result<Self> {
        let mut out = Self::default();
        for p in paths {
            let saved = crate::paths::SavedFile::take(root, p).with_context(|| {
                format!(
                    "Cannot set aside the coverage report {} that was there before the coverage command",
                    p.display()
                )
            })?;
            if let Some(s) = saved {
                let undo = crate::interrupt::register(crate::interrupt::Cleanup::File(s.clone()));
                out.0.push((s, undo));
            }
        }
        Ok(out)
    }
}

impl Drop for SetAside {
    fn drop(&mut self) {
        for (f, _) in &self.0 {
            f.restore();
        }
    }
}

fn collect_node_per_test_v8_coverage(
    root: &Path,
    tests: &[TestCase],
    policy: &ExecutionPolicy,
) -> Result<LoadedRuntimeCoverage> {
    const MAX_PER_TEST_RUNS: usize = 150;
    let node_tests: Vec<&TestCase> = tests
        .iter()
        .filter(|t| {
            !t.skipped
                && matches!(
                    Path::new(&t.file).extension().and_then(|e| e.to_str()),
                    Some("js" | "mjs" | "cjs" | "ts" | "mts")
                )
        })
        .collect();
    let all = node_tests.len();
    let node_tests: Vec<&TestCase> = node_tests.into_iter().take(MAX_PER_TEST_RUNS).collect();

    if node_tests.is_empty() {
        anyhow::bail!(
            "Cannot auto-collect runtime coverage: no `[project].coverage_command` configured and no Node.js JS/TS test files found; pass `--coverage <PATH>` or configure `[project].coverage_command` + `[project].coverage_path`."
        );
    }

    // The per-test commands are quoted for a POSIX shell. On Windows, a
    // local run without `sh.exe` falls back to `cmd.exe`, where `'` is not a
    // quote: a test name with `&` would start a second command and the
    // pattern would never match. Refuse rather than mis-run.
    if cfg!(windows)
        && policy.mode == crate::model::ExecutionMode::TrustedLocal
        && crate::runner::windows_sh(std::env::var_os("PATH"), std::env::var_os("ProgramFiles"))
            .is_none()
    {
        anyhow::bail!(
            "Cannot auto-collect per-test coverage on Windows without a POSIX `sh` (Git for Windows): the commands are quoted for sh, not cmd.exe. Install Git for Windows or configure `[project].coverage_command`."
        );
    }

    let mut all_v8_docs: Vec<String> = Vec::new();
    let mut edges: Vec<ExecutionEdge> = Vec::new();
    let mut not_run: Vec<String> = Vec::new();
    // In isolated mode the scripts' URLs are under the container's workdir.
    let isolated = policy.mode == crate::model::ExecutionMode::Isolated;
    let roots = isolated_coverage_roots(policy, None);

    for tc in node_tests {
        let cov_dir = tempfile::tempdir().context("Failed to create temp NODE_V8_COVERAGE dir")?;
        let pattern = format!("^{}$", escape_regex_literal(&tc.name));
        let cmd = format!(
            "node --test --test-name-pattern={} {}",
            posix_shell_quote(&pattern),
            posix_shell_quote(&tc.file)
        );
        let exec = run_command_with_policy(
            &cmd,
            root,
            policy,
            None,
            &[("NODE_V8_COVERAGE", cov_dir.path())],
        )?;
        if exec.timed_out {
            anyhow::bail!(
                "Per-test coverage run timed out for `{}` ({})",
                tc.name,
                tc.file
            );
        }
        if !exec.passed {
            let err_tail = exec
                .stderr
                .lines()
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            anyhow::bail!(
                "Per-test Node coverage run failed for `{}` ({}): exit {} {}",
                tc.name,
                tc.file,
                exec.exit_code,
                err_tail
            );
        }

        // What was loaded without a test that ran says nothing of the test.
        if exec.zero_tests_detected {
            not_run.push(format!("{} ({}:{})", tc.name, tc.file, tc.line));
            continue;
        }

        let mut test_docs = Vec::new();
        let mut entries: Vec<_> = fs::read_dir(cov_dir.path())?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        entries.sort();
        for p in entries {
            if isolated {
                // Mounted into the container: read back confined.
                test_docs.push(crate::confined::read_confined_to_string(
                    cov_dir.path(),
                    &p,
                    crate::confined::MAX_COVERAGE_BYTES,
                )?);
            } else if let Ok(raw) = fs::read_to_string(&p) {
                test_docs.push(raw);
            }
        }
        if test_docs.is_empty() {
            continue;
        }

        let refs: Vec<&str> = test_docs.iter().map(|s| s.as_str()).collect();
        let per_test_summary = with_coverage_roots(&roots, || {
            parse_v8_coverage_json(root, cov_dir.path(), &refs)
        })?;
        let req_ids: Vec<String> = if tc.requirement_ids.is_empty() {
            vec![String::new()]
        } else {
            tc.requirement_ids.clone()
        };

        for fc in &per_test_summary.files {
            if Language::is_test_file(Path::new(&fc.file)) || fc.lines_executed == 0 {
                continue;
            }
            for req_id in &req_ids {
                edges.push(ExecutionEdge {
                    requirement_id: req_id.clone(),
                    test_name: tc.name.clone(),
                    test_file: tc.file.clone(),
                    target_file: fc.file.clone(),
                    edge_kind: "runtime_per_test".to_string(),
                    attribution: CoverageAttribution::PerTest,
                    lines_executed: Some(fc.lines_executed),
                });
            }
        }
        all_v8_docs.extend(test_docs);
    }

    let nothing_measured = format!(
        "`node --test --test-name-pattern` ran no test for these, so nothing was measured for them (a name that is put together when the test runs is not found): {}. `[project].coverage_command` can measure them",
        not_run.join(", ")
    );
    if all_v8_docs.is_empty() && not_run.is_empty() {
        anyhow::bail!(
            "No V8 coverage artifacts were emitted by `node --test` across discovered JS/TS tests"
        );
    }

    let doc_refs: Vec<&str> = all_v8_docs.iter().map(|s| s.as_str()).collect();
    let mut summary = with_coverage_roots(&roots, || {
        parse_v8_coverage_json(root, Path::new("auto:node_v8_per_test"), &doc_refs)
    })?;
    summary.source_format = "node_v8_per_test".to_string();
    summary.report_path = "auto:node_v8_per_test".to_string();
    summary.attribution = CoverageAttribution::PerTest;
    summary.limitations.clear();
    if !not_run.is_empty() {
        summary.limitations.push(nothing_measured);
    }
    if all > MAX_PER_TEST_RUNS {
        summary.limitations.push(format!(
            "Each test is run on its own to measure it, and only the first {MAX_PER_TEST_RUNS} of {all} were: nothing was measured for the others. `[project].coverage_command` can measure them"
        ));
    }

    Ok(LoadedRuntimeCoverage {
        summary,
        per_test_edges: edges,
    })
}

fn escape_regex_literal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(
            ch,
            '\\' | '^' | '$' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn posix_shell_quote(input: &str) -> String {
    let escaped = input.replace('\'', "'\\''");
    format!("'{escaped}'")
}

/// Loads runtime coverage from a directory (`NODE_V8_COVERAGE`), LCOV (`*.info`), Istanbul/Vitest JSON (`coverage-final.json`), or per-test JSON.
pub fn load_runtime_coverage(root: &Path, path: &Path) -> Result<LoadedRuntimeCoverage> {
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    load_coverage_from(root, &resolved, None)
}

/// Loads the coverage at `resolved`, with paths in it relative to `root`.
/// With `confine`, `resolved` was written by an untrusted run in that
/// directory: it must lie inside it, and every file is read with
/// [`crate::confined::read_confined`] (no links, regular files only, at
/// most [`crate::confined::MAX_COVERAGE_BYTES`] each).
fn load_coverage_from(
    root: &Path,
    resolved: &Path,
    confine: Option<&Path>,
) -> Result<LoadedRuntimeCoverage> {
    let mut loaded = read_coverage_from(root, resolved, confine)?;
    drop_lines_past_the_end(root, &mut loaded.summary);
    Ok(loaded)
}

/// Leaves out the lines a report says were run beyond the last one of a file,
/// or in one that is not there: they are of another file, or of another
/// version of it. Those that were *not* run still count, as do the lines that
/// a total counts and nothing lists.
fn drop_lines_past_the_end(root: &Path, summary: &mut RuntimeEvidenceSummary) {
    let (mut dropped, mut gone) = (Vec::new(), Vec::new());
    for f in &mut summary.files {
        let past = |l: &[usize], last: usize| l.iter().filter(|l| **l > last).count();
        let path = root.join(&f.file);
        let last = match crate::analyzer::read_source_lossy(&path) {
            // The empty line after the last line break counts for some tools.
            Ok(source) => source.split('\n').count(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => continue,
        };
        let (run, missed) = (past(&f.executed_lines, last), past(&f.missed_lines, last));
        if run + missed == 0 {
            continue;
        }
        let listed = f.executed_lines.len() + f.missed_lines.len();
        let unlisted = f.lines_instrumented.saturating_sub(listed);
        f.executed_lines.retain(|l| *l <= last);
        f.lines_executed = f.executed_lines.len();
        f.lines_instrumented = f.lines_executed + f.missed_lines.len() + unlisted;
        let named = format!("{} ({run} run, {missed} missed)", f.file);
        if last == 0 {
            f.branches_instrumented = f.branches_instrumented.saturating_sub(f.branches_executed);
            f.branches_executed = 0;
            gone.push(named);
        } else {
            dropped.push(named);
        }
    }
    if dropped.is_empty() && gone.is_empty() {
        return;
    }
    let mut again = finalize_runtime_summary(
        &summary.source_format,
        Path::new(&summary.report_path),
        summary.attribution,
        std::mem::take(&mut summary.files),
        std::mem::take(&mut summary.limitations),
    );
    if !dropped.is_empty() {
        again.limitations.push(format!(
            "The report has lines past the end of a file, so it may be of another version of it; those it calls run are not counted: {}.",
            dropped.join(", ")
        ));
    }
    if !gone.is_empty() {
        again.limitations.push(format!(
            "The report has files that are not there; the lines of them that it calls run are not counted: {}.",
            gone.join(", ")
        ));
    }
    *summary = again;
}

fn read_coverage_from(
    root: &Path,
    resolved: &Path,
    confine: Option<&Path>,
) -> Result<LoadedRuntimeCoverage> {
    let read = |p: &Path| -> Result<String> {
        match confine {
            Some(c) => {
                crate::confined::read_confined_to_string(c, p, crate::confined::MAX_COVERAGE_BYTES)
            }
            None => fs::read_to_string(p)
                .with_context(|| format!("Failed to read coverage report {}", p.display())),
        }
    };
    let is_dir = match confine {
        Some(c) => crate::confined::is_confined_dir(c, resolved),
        None => resolved.is_dir(),
    };
    let resolved = resolved.to_path_buf();
    if is_dir {
        let mut json_docs = Vec::new();
        let mut entries: Vec<_> = fs::read_dir(&resolved)
            .with_context(|| format!("Failed to read coverage directory {}", resolved.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        entries.sort();
        for entry in entries {
            if confine.is_some() {
                json_docs.push(read(&entry)?);
            } else if !entry.is_file() {
                anyhow::bail!("{} is not a regular file", entry.display());
            } else if let Ok(raw) = fs::read_to_string(&entry) {
                json_docs.push(raw);
            }
        }
        let doc_refs: Vec<&str> = json_docs.iter().map(|s| s.as_str()).collect();
        // The HTML pages of a report, say: nothing was measured there.
        let measured = |raw: &&str| {
            serde_json::from_str::<V8CoverageDocument>(raw).is_ok_and(|d| !d.result.is_empty())
        };
        if !doc_refs.iter().any(measured) {
            anyhow::bail!(
                "{} is a directory without a coverage document of Node (NODE_V8_COVERAGE): name the report itself, such as `coverage/lcov.info`, in `[project] coverage_path` or `--coverage`",
                resolved.display()
            );
        }
        let summary = parse_v8_coverage_json(root, &resolved, &doc_refs)?;
        return Ok(LoadedRuntimeCoverage {
            summary,
            per_test_edges: Vec::new(),
        });
    }

    let content = read(&resolved)?;
    let trimmed = content.trim_start();
    if trimmed.starts_with('{') {
        if let Ok(per_test_doc) = serde_json::from_str::<PerTestCoverageDocument>(trimmed)
            && per_test_doc.attribution == "per_test"
        {
            return parse_per_test_json(root, &resolved, per_test_doc);
        }
        if serde_json::from_str::<V8CoverageDocument>(trimmed)
            .is_ok_and(|doc| !doc.result.is_empty() || trimmed.contains("\"result\""))
        {
            return parse_v8_coverage_json(root, &resolved, &[trimmed]).map(|summary| {
                LoadedRuntimeCoverage {
                    summary,
                    per_test_edges: Vec::new(),
                }
            });
        }
        return parse_istanbul_json(root, &resolved, trimmed).map(|summary| {
            LoadedRuntimeCoverage {
                summary,
                per_test_edges: Vec::new(),
            }
        });
    }
    parse_lcov(root, &resolved, &content).map(|summary| LoadedRuntimeCoverage {
        summary,
        per_test_edges: Vec::new(),
    })
}

#[derive(Debug, Deserialize)]
struct V8CoverageRange {
    #[serde(rename = "startOffset")]
    start_offset: usize,
    #[serde(rename = "endOffset")]
    end_offset: usize,
    count: u64,
}

#[derive(Debug, Deserialize)]
struct V8FunctionCoverage {
    #[serde(rename = "functionName", default)]
    name: String,
    #[serde(default)]
    ranges: Vec<V8CoverageRange>,
}

#[derive(Debug, Deserialize)]
struct V8ScriptCoverage {
    url: String,
    #[serde(default)]
    functions: Vec<V8FunctionCoverage>,
}

#[derive(Debug, Deserialize)]
struct V8CoverageDocument {
    #[serde(default)]
    result: Vec<V8ScriptCoverage>,
    /// For each script with a source map, the map and the text that ran.
    #[serde(rename = "source-map-cache", default)]
    source_maps: BTreeMap<String, crate::source_map::Kept>,
}

/// Which text V8 counted in, where that is the file's own.
enum Ran {
    File,
    /// `require` leaves the byte-order mark to V8.
    WithMark,
}

/// Compares the length of the text that ran with that of the file (`units`).
/// Node itself adds only a comment with the name of the script, when it takes
/// the types out of a file. `None` if it is another text.
fn text_that_ran(script: &V8ScriptCoverage, units: &[u16], mark: bool) -> Option<Ran> {
    // The first function is the script as a whole; without it, nothing says
    // how long it was.
    let whole = script.functions.first().filter(|f| f.name.is_empty());
    let Some(end) = whole
        .and_then(|f| f.ranges.first())
        .filter(|r| r.start_offset == 0)
        .map(|r| r.end_offset)
    else {
        return Some(Ran::File);
    };
    let path = percent_decode_path(script.url.strip_prefix("file://").unwrap_or(&script.url));
    let comment = |name: &str| "\n\n//# sourceURL=".len() + name.encode_utf16().count();
    let added = [0, comment(&script.url), comment(file_url_path(&path))];
    let is = |more: usize| added.iter().any(|a| units.len() + more + a == end);
    if is(0) {
        Some(Ran::File)
    } else if mark && is(1) {
        Some(Ran::WithMark)
    } else {
        None
    }
}

/// Parses one or more Node.js `NODE_V8_COVERAGE` JSON documents into `RuntimeEvidenceSummary`.
pub fn parse_v8_coverage_json(
    root: &Path,
    report_path: &Path,
    docs: &[&str],
) -> Result<RuntimeEvidenceSummary> {
    #[derive(Default)]
    struct V8FileAgg {
        executed_lines: BTreeSet<usize>,
        missed_lines: BTreeSet<usize>,
        branches_instrumented: usize,
        branches_executed: usize,
        missed_branch_lines: BTreeSet<usize>,
    }

    let mut per_file: BTreeMap<String, V8FileAgg> = BTreeMap::new();

    for raw in docs {
        let doc: V8CoverageDocument = serde_json::from_str(raw).with_context(|| {
            format!(
                "Failed to parse Node V8 coverage JSON from {}",
                report_path.display()
            )
        })?;
        for script in doc.result {
            let Some(file_url_rest) = script.url.strip_prefix("file://") else {
                continue;
            };
            let decoded = percent_decode_path(file_url_rest);
            let rel = normalize_coverage_path(root, file_url_path(&decoded));
            // Coverage written by the code under test names the file to read:
            // a `../` path must not reach outside the project (rc.1 audit).
            if !stays_in_root(&rel) || rel.contains("node_modules/") {
                continue;
            }
            let abs_file = root.join(&rel);
            // A source that is not valid UTF-8 is decoded lossily rather
            // than dropped from the coverage report.
            let Ok(source) = crate::analyzer::read_source_lossy(&abs_file) else {
                continue;
            };

            // V8 counts in UTF-16 units, of a text without its byte-order mark.
            let mark = source.strip_prefix('\u{feff}');
            let mut units: Vec<u16> = mark.unwrap_or(&source).encode_utf16().collect();
            // A loader such as tsx gives V8 another text than the file's: the
            // offsets are of that one, and only its source map leads back.
            let kept = doc.source_maps.get(&script.url);
            let unusable = |how: &str| {
                anyhow::anyhow!(
                    "{} measures {} as a loader rewrote it, {how}, so its lines cannot be told: use a tool that instruments the source itself, such as `nyc` or Vitest's `istanbul` provider (`c8` reads the same data as this)",
                    report_path.display(),
                    crate::term::sanitize(&rel)
                )
            };
            let mapped = match kept.filter(|k| !k.is_of(&units)) {
                // Not every loader leaves a map (jiti, @swc-node). Then the
                // length of the text tells that it is not the file's.
                None => match text_that_ran(&script, &units, mark.is_some()) {
                    Some(Ran::File) => None,
                    Some(Ran::WithMark) => {
                        units.insert(0, 0xfeff);
                        None
                    }
                    None => return Err(unusable("and left no source map")),
                },
                Some(k) => {
                    let name = rel.rsplit('/').next().unwrap_or(&rel);
                    // An empty map is of a text with nothing in it: not of
                    // one with functions that were not called.
                    let unrun = || {
                        let ranges = script.functions.iter().flat_map(|f| &f.ranges);
                        ranges.clone().any(|r| r.count == 0)
                    };
                    let Some(s) = k.mapped(name).filter(|m| !m.is_empty() || !unrun()) else {
                        return Err(unusable("without a usable source map"));
                    };
                    Some(s)
                }
            };
            let line_starts = compute_line_starts(&units);
            let ran = mapped.as_ref().map_or(units.len(), |m| m.len());
            let line_at = |offset: usize| match &mapped {
                None => offset_to_line(&line_starts, offset),
                Some(m) => m.line_at(offset),
            };
            let mut unit_cov: Vec<Option<bool>> = vec![None; ran];
            let entry = per_file.entry(rel).or_default();

            let mut all_ranges: Vec<(usize, usize, u64)> = Vec::new();
            for func in script.functions {
                if func.ranges.is_empty() {
                    continue;
                }
                let fn_executed = func.ranges[0].count > 0;
                for (r_idx, range) in func.ranges.iter().enumerate() {
                    if fn_executed && (func.ranges.len() > 1 || r_idx > 0) {
                        let start_ln = line_at(range.start_offset);
                        entry.branches_instrumented += 1;
                        if range.count > 0 {
                            entry.branches_executed += 1;
                        } else {
                            entry.missed_branch_lines.insert(start_ln);
                        }
                    }
                    all_ranges.push((range.start_offset, range.end_offset, range.count));
                }
            }

            // Paint outer spans before inner spans so uncovered inner blocks (`count == 0`) override parent ranges.
            all_ranges.sort_by_key(|(s, e, _)| std::cmp::Reverse(e.saturating_sub(*s)));
            let unrun: Vec<(usize, usize)> = all_ranges
                .iter()
                .filter(|(_, _, count)| *count == 0)
                .map(|(s, e, _)| (*s, *e))
                .collect();
            for (s, e, count) in all_ranges {
                let start = s.min(unit_cov.len());
                let end = e.min(unit_cov.len());
                let is_exec = count > 0;
                for slot in &mut unit_cov[start..end] {
                    *slot = Some(is_exec);
                }
            }

            if let Some(mapped) = &mapped {
                let by_line = mapped.lines(&unit_cov, unrun, line_starts.len());
                for (line_no, run) in by_line {
                    if run {
                        entry.executed_lines.insert(line_no);
                        entry.missed_lines.remove(&line_no);
                    } else if !entry.executed_lines.contains(&line_no) {
                        entry.missed_lines.insert(line_no);
                    }
                }
                continue;
            }

            let is_space = |u: &u16| u8::try_from(*u).is_ok_and(|b| b.is_ascii_whitespace());
            for (idx, start_off) in line_starts.iter().enumerate() {
                let line_no = idx + 1;
                let end_off = line_starts.get(idx + 1).copied().unwrap_or(units.len());
                let mut any_inst = false;
                let mut any_exec = false;
                for off in *start_off..end_off {
                    if units.get(off).is_none_or(is_space) {
                        continue;
                    }
                    if let Some(exec) = unit_cov.get(off).copied().flatten() {
                        any_inst = true;
                        if exec {
                            any_exec = true;
                        }
                    }
                }
                if any_inst {
                    if any_exec {
                        entry.executed_lines.insert(line_no);
                        entry.missed_lines.remove(&line_no);
                    } else if !entry.executed_lines.contains(&line_no) {
                        entry.missed_lines.insert(line_no);
                    }
                }
            }
        }
    }

    let files = per_file
        .into_iter()
        .map(|(file, agg)| {
            let executed_lines: Vec<usize> = agg.executed_lines.into_iter().collect();
            let missed_lines: Vec<usize> = agg.missed_lines.into_iter().collect();
            let lines_executed = executed_lines.len();
            let lines_instrumented = lines_executed + missed_lines.len();
            FileCoverage {
                file,
                lines_instrumented,
                lines_executed,
                executed_lines,
                missed_lines,
                branches_instrumented: agg.branches_instrumented,
                branches_executed: agg.branches_executed,
                missed_branch_lines: agg.missed_branch_lines.into_iter().collect(),
            }
        })
        .collect();

    Ok(finalize_runtime_summary(
        "v8_json",
        report_path,
        CoverageAttribution::AggregateOnly,
        files,
        vec![
            "Node V8 coverage is aggregate script-level execution data; individual test-to-line attribution is not claimed."
                .to_string(),
        ],
    ))
}

fn compute_line_starts(units: &[u16]) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, u) in units.iter().enumerate() {
        if *u == u16::from(b'\n') {
            starts.push(idx + 1);
        }
    }
    starts
}

fn offset_to_line(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|&s| s <= offset).max(1)
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_per_test_json(
    root: &Path,
    report_path: &Path,
    doc: PerTestCoverageDocument,
) -> Result<LoadedRuntimeCoverage> {
    #[derive(Default)]
    struct FileAgg {
        exec: BTreeSet<usize>,
        missed: BTreeSet<usize>,
        instrumented_override: Option<usize>,
        branches_instrumented: usize,
        branches_executed: usize,
        missed_branch_lines: BTreeSet<usize>,
    }

    let mut per_file: BTreeMap<String, FileAgg> = BTreeMap::new();
    let mut edges = Vec::new();

    for test in doc.tests {
        let req_id = test.requirement_id.unwrap_or_default();
        let test_file = normalize_coverage_path(root, &test.test_file);
        for f in test.files {
            let rel = normalize_coverage_path(root, &f.file);
            // As in every format: another project's file is not this one's.
            if !stays_in_root(&rel) {
                continue;
            }
            edges.push(ExecutionEdge {
                requirement_id: req_id.clone(),
                test_name: test.test_name.clone(),
                test_file: test_file.clone(),
                target_file: rel.clone(),
                edge_kind: "runtime_per_test".to_string(),
                attribution: CoverageAttribution::PerTest,
                lines_executed: Some(f.executed_lines.len()),
            });
            let entry = per_file.entry(rel).or_default();
            for line in f.executed_lines {
                entry.exec.insert(line);
                entry.missed.remove(&line);
            }
            for line in f.missed_lines {
                if !entry.exec.contains(&line) {
                    entry.missed.insert(line);
                }
            }
            if let Some(inst) = f.lines_instrumented {
                let cur = entry.instrumented_override.unwrap_or(0);
                entry.instrumented_override = Some(cur.max(inst));
            }
            entry.branches_instrumented = entry.branches_instrumented.max(f.branches_instrumented);
            entry.branches_executed = entry.branches_executed.max(f.branches_executed);
            for line in f.missed_branch_lines {
                entry.missed_branch_lines.insert(line);
            }
        }
    }

    let files = per_file
        .into_iter()
        .map(|(file, agg)| {
            let executed_lines: Vec<usize> = agg.exec.into_iter().collect();
            let missed_lines: Vec<usize> = agg.missed.into_iter().collect();
            let lines_executed = executed_lines.len();
            // A total that is less than what is listed is no total of it.
            let lines_instrumented = agg
                .instrumented_override
                .unwrap_or(0)
                .max(lines_executed + missed_lines.len());
            FileCoverage {
                file,
                lines_instrumented,
                lines_executed,
                executed_lines,
                missed_lines,
                branches_instrumented: agg.branches_instrumented,
                branches_executed: agg.branches_executed.min(agg.branches_instrumented),
                missed_branch_lines: agg.missed_branch_lines.into_iter().collect(),
            }
        })
        .collect();

    Ok(LoadedRuntimeCoverage {
        summary: finalize_runtime_summary(
            "per_test_json",
            report_path,
            CoverageAttribution::PerTest,
            files,
            Vec::new(),
        ),
        per_test_edges: edges,
    })
}

/// Parses an LCOV (`SF:`, `DA:`, `BRDA:`, `end_of_record`) coverage report into `RuntimeEvidenceSummary`.
pub fn parse_lcov(
    root: &Path,
    report_path: &Path,
    content: &str,
) -> Result<RuntimeEvidenceSummary> {
    #[derive(Default)]
    struct Record {
        source_file: Option<String>,
        da: BTreeMap<usize, u64>,
        lf: Option<usize>,
        lh: Option<usize>,
        brda: Vec<(usize, u64)>,
        brf: Option<usize>,
        brh: Option<usize>,
    }

    let mut records = Vec::new();
    let mut cur = Record::default();
    let mut saw_lcov_directive = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "end_of_record" {
            saw_lcov_directive = true;
            if cur.source_file.is_some() {
                records.push(std::mem::take(&mut cur));
            } else {
                cur = Record::default();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("SF:") {
            saw_lcov_directive = true;
            let file = normalize_coverage_path(root, rest);
            // A record for a file outside the project is not project coverage.
            cur.source_file = stays_in_root(&file).then_some(file);
        } else if let Some(rest) = line.strip_prefix("DA:") {
            saw_lcov_directive = true;
            let mut parts = rest.split(',');
            if let (Some(line_str), Some(hits_str)) = (parts.next(), parts.next())
                && let (Ok(ln), Ok(hits)) = (
                    line_str.trim().parse::<usize>(),
                    hits_str.trim().parse::<u64>(),
                )
            {
                let entry = cur.da.entry(ln).or_insert(0);
                *entry = (*entry).max(hits);
            }
        } else if let Some(rest) = line.strip_prefix("LF:") {
            cur.lf = rest.trim().parse::<usize>().ok();
        } else if let Some(rest) = line.strip_prefix("LH:") {
            cur.lh = rest.trim().parse::<usize>().ok();
        } else if let Some(rest) = line.strip_prefix("BRDA:") {
            saw_lcov_directive = true;
            let parts: Vec<&str> = rest.split(',').collect();
            if parts.len() >= 4
                && let Ok(ln) = parts[0].trim().parse::<usize>()
            {
                let hits = if parts[3].trim() == "-" {
                    0
                } else {
                    parts[3].trim().parse::<u64>().unwrap_or(0)
                };
                cur.brda.push((ln, hits));
            }
        } else if let Some(rest) = line.strip_prefix("BRF:") {
            cur.brf = rest.trim().parse::<usize>().ok();
        } else if let Some(rest) = line.strip_prefix("BRH:") {
            cur.brh = rest.trim().parse::<usize>().ok();
        }
    }
    if cur.source_file.is_some() {
        records.push(cur);
    }

    if !saw_lcov_directive {
        anyhow::bail!(
            "Coverage file {} is neither valid JSON nor recognizable LCOV (missing SF:/DA:/end_of_record)",
            report_path.display()
        );
    }

    #[derive(Default)]
    struct MergedFile {
        da: BTreeMap<usize, u64>,
        missed_unlisted: usize,
        brda: Vec<(usize, u64)>,
        brf_sum: usize,
        brh_sum: usize,
    }

    let mut merged: BTreeMap<String, MergedFile> = BTreeMap::new();
    for rec in records {
        let Some(file) = rec.source_file else {
            continue;
        };
        let entry = merged.entry(file).or_default();
        // `LF:` counts lines that are not listed, too. Node leaves out those of
        // a comment that says to ignore them, and counts them in `LH:` as well.
        // Without a line that was hit, `LH:` is a claim and no measurement.
        let hit = rec.da.values().filter(|hits| **hits > 0).count();
        let said = if hit == 0 { 0 } else { rec.lh.unwrap_or(0) };
        let missed = rec.lf.unwrap_or(0).saturating_sub(said.max(hit));
        let unlisted = missed.saturating_sub(rec.da.len() - hit);
        entry.missed_unlisted = entry.missed_unlisted.max(unlisted);
        for (ln, hits) in rec.da {
            let e = entry.da.entry(ln).or_insert(0);
            *e = (*e).max(hits);
        }
        entry.brda.extend(rec.brda);
        entry.brf_sum = entry.brf_sum.max(rec.brf.unwrap_or(0));
        entry.brh_sum = entry.brh_sum.max(rec.brh.unwrap_or(0));
    }

    let files = merged
        .into_iter()
        .map(|(file, m)| {
            let mut executed_lines = Vec::new();
            let mut missed_lines = Vec::new();
            for (ln, hits) in &m.da {
                if *hits > 0 {
                    executed_lines.push(*ln);
                } else {
                    missed_lines.push(*ln);
                }
            }
            let lines_instrumented = m.da.len() + m.missed_unlisted;
            let lines_executed = executed_lines.len();

            let (branches_instrumented, branches_executed, missed_branch_lines) =
                if !m.brda.is_empty() {
                    let inst = m.brda.len();
                    let mut exec = 0usize;
                    let mut missed = BTreeSet::new();
                    for (ln, hits) in &m.brda {
                        if *hits > 0 {
                            exec += 1;
                        } else {
                            missed.insert(*ln);
                        }
                    }
                    (inst, exec, missed.into_iter().collect())
                } else {
                    (m.brf_sum, m.brh_sum.min(m.brf_sum), Vec::new())
                };

            FileCoverage {
                file,
                lines_instrumented,
                lines_executed,
                executed_lines,
                missed_lines,
                branches_instrumented,
                branches_executed,
                missed_branch_lines,
            }
        })
        .collect();

    Ok(finalize_runtime_summary(
        "lcov",
        report_path,
        CoverageAttribution::AggregateOnly,
        files,
        vec!["LCOV coverage is aggregate file-level data; individual test-to-line attribution is not claimed.".to_string()],
    ))
}

/// Parses an Istanbul / Vitest `coverage-final.json` file into `RuntimeEvidenceSummary`.
pub fn parse_istanbul_json(
    root: &Path,
    report_path: &Path,
    content: &str,
) -> Result<RuntimeEvidenceSummary> {
    let map: BTreeMap<String, IstanbulFileEntry> = serde_json::from_str(content)
        .with_context(|| format!("Failed to parse Istanbul JSON in {}", report_path.display()))?;

    let mut files = Vec::with_capacity(map.len());
    let mut outside = None;
    for (key, entry) in map {
        let raw_path = entry.path.as_deref().unwrap_or(&key);
        let file = normalize_coverage_path(root, raw_path);
        // A report over a whole monorepo has the other packages' files too.
        if !stays_in_root(&file) {
            outside.get_or_insert(file);
            continue;
        }

        let mut line_hits: BTreeMap<usize, u64> = BTreeMap::new();
        if !entry.l.is_empty() {
            for (ln_str, hits) in &entry.l {
                if let Ok(ln) = ln_str.parse::<usize>() {
                    let prev = line_hits.entry(ln).or_insert(0);
                    *prev = (*prev).max(*hits);
                }
            }
        } else {
            for (stmt_id, loc) in &entry.statement_map {
                let hits = entry.s.get(stmt_id).copied().unwrap_or(0);
                let prev = line_hits.entry(loc.start.line).or_insert(0);
                *prev = (*prev).max(hits);
            }
        }

        let mut executed_lines = Vec::new();
        let mut missed_lines = Vec::new();
        for (ln, hits) in &line_hits {
            if *hits > 0 {
                executed_lines.push(*ln);
            } else {
                missed_lines.push(*ln);
            }
        }

        let mut branches_instrumented = 0usize;
        let mut branches_executed = 0usize;
        let mut missed_branch_lines = BTreeSet::new();
        for (branch_id, counts) in &entry.b {
            let line = entry
                .branch_map
                .get(branch_id)
                .and_then(|bm| {
                    bm.line
                        .or_else(|| bm.loc.as_ref().map(|l| l.start.line))
                        .or_else(|| bm.locations.first().map(|l| l.start.line))
                })
                .unwrap_or(0);
            for &count in counts {
                branches_instrumented += 1;
                if count > 0 {
                    branches_executed += 1;
                } else if line > 0 {
                    missed_branch_lines.insert(line);
                }
            }
        }

        files.push(FileCoverage {
            file,
            lines_instrumented: line_hits.len(),
            lines_executed: executed_lines.len(),
            executed_lines,
            missed_lines,
            branches_instrumented,
            branches_executed,
            missed_branch_lines: missed_branch_lines.into_iter().collect(),
        });
    }

    let mut limitations = vec!["Istanbul coverage-final.json is aggregate suite data; individual test-to-line attribution is not claimed.".to_string()];
    if let Some(first) = outside.filter(|_| files.is_empty()) {
        limitations.push(format!(
            "No file in this report is inside the project (it has {first}, for one)."
        ));
    }
    Ok(finalize_runtime_summary(
        "istanbul_json",
        report_path,
        CoverageAttribution::AggregateOnly,
        files,
        limitations,
    ))
}

fn finalize_runtime_summary(
    source_format: &str,
    report_path: &Path,
    attribution: CoverageAttribution,
    mut files: Vec<FileCoverage>,
    limitations: Vec<String>,
) -> RuntimeEvidenceSummary {
    files.sort_by(|a, b| a.file.cmp(&b.file));
    let total_lines_instrumented: usize = files.iter().map(|f| f.lines_instrumented).sum();
    let total_lines_executed: usize = files.iter().map(|f| f.lines_executed).sum();
    let line_coverage_pct = if total_lines_instrumented > 0 {
        Some((total_lines_executed as f64 / total_lines_instrumented as f64) * 100.0)
    } else {
        None
    };

    let total_branches_instrumented: usize = files.iter().map(|f| f.branches_instrumented).sum();
    let total_branches_executed: usize = files.iter().map(|f| f.branches_executed).sum();
    let branch_coverage_pct = if total_branches_instrumented > 0 {
        Some((total_branches_executed as f64 / total_branches_instrumented as f64) * 100.0)
    } else {
        None
    };

    RuntimeEvidenceSummary {
        source_format: source_format.to_string(),
        report_path: report_path.display().to_string(),
        attribution,
        files_covered: files.len(),
        total_lines_instrumented,
        total_lines_executed,
        line_coverage_pct,
        total_branches_instrumented,
        total_branches_executed,
        branch_coverage_pct,
        files,
        limitations,
    }
}

/// Computes line/branch coverage for one requirement across its matched production files.
pub fn summarize_requirement_coverage(
    req: &RequirementSpec,
    matched_prod_files: &[String],
    runtime: &RuntimeEvidenceSummary,
) -> RequirementCoverageEvidence {
    let coverage_by_file: BTreeMap<&str, &FileCoverage> =
        runtime.files.iter().map(|f| (f.file.as_str(), f)).collect();

    let mut matched_entries: BTreeMap<String, &FileCoverage> = BTreeMap::new();
    for cov in &runtime.files {
        if path_matches_patterns(&cov.file, &req.files) {
            matched_entries.insert(cov.file.clone(), cov);
        }
    }

    let mut unexecuted_files = Vec::new();
    for prod_file in matched_prod_files {
        match coverage_by_file.get(prod_file.as_str()) {
            Some(cov) => {
                // A file with no instrumented line (an empty `__init__.py`)
                // has nothing to execute; it is not unexecuted code.
                if cov.lines_executed == 0 && cov.lines_instrumented > 0 {
                    unexecuted_files.push(prod_file.clone());
                }
            }
            None => {
                // Omitted files in coverage tools like Vitest/Istanbul with `all: false` had 0 executed lines.
                unexecuted_files.push(prod_file.clone());
            }
        }
    }
    unexecuted_files.sort();
    unexecuted_files.dedup();

    let mut lines_instrumented = 0usize;
    let mut lines_executed = 0usize;
    let mut branches_instrumented = 0usize;
    let mut branches_executed = 0usize;
    let mut missed_branch_lines = Vec::new();

    for (file, cov) in &matched_entries {
        lines_instrumented += cov.lines_instrumented;
        lines_executed += cov.lines_executed;
        branches_instrumented += cov.branches_instrumented;
        branches_executed += cov.branches_executed;
        for &ln in &cov.missed_branch_lines {
            missed_branch_lines.push((file.clone(), ln));
        }
    }

    let line_coverage_pct = if lines_instrumented > 0 {
        Some((lines_executed as f64 / lines_instrumented as f64) * 100.0)
    } else if !unexecuted_files.is_empty() {
        Some(0.0)
    } else {
        None
    };

    let branch_coverage_pct = if branches_instrumented > 0 {
        Some((branches_executed as f64 / branches_instrumented as f64) * 100.0)
    } else {
        None
    };

    RequirementCoverageEvidence {
        attribution: runtime.attribution,
        matched_files: matched_entries.len().max(matched_prod_files.len()),
        lines_instrumented,
        lines_executed,
        line_coverage_pct,
        branches_instrumented,
        branches_executed,
        branch_coverage_pct,
        unexecuted_files,
        missed_branch_lines,
    }
}

/// Builds the test-to-code execution dependency graph without fabricating per-test attribution.
pub fn build_execution_graph(
    requirements: &[RequirementSpec],
    tests: &[TestCase],
    prod_files: &[String],
    runtime: Option<&RuntimeEvidenceSummary>,
    per_test_edges: &[ExecutionEdge],
) -> ExecutionGraph {
    if !per_test_edges.is_empty() {
        return ExecutionGraph {
            attribution: CoverageAttribution::PerTest,
            edges: per_test_edges.to_vec(),
            limitations: Vec::new(),
        };
    }

    let coverage_by_file: BTreeMap<&str, usize> = runtime
        .map(|rt| {
            rt.files
                .iter()
                .map(|f| (f.file.as_str(), f.lines_executed))
                .collect()
        })
        .unwrap_or_default();

    let mut edges = Vec::new();
    for req in requirements {
        let req_tests: Vec<&TestCase> = tests
            .iter()
            .filter(|t| test_matches_patterns(t, req))
            .collect();
        let req_files: Vec<&String> = prod_files
            .iter()
            .filter(|f| path_matches_patterns(f, &req.files))
            .collect();

        for test in &req_tests {
            for target_file in &req_files {
                let edge_kind = if runtime.is_some() {
                    "runtime_aggregate"
                } else {
                    "static_mapping"
                };
                edges.push(ExecutionEdge {
                    requirement_id: req.id.clone(),
                    test_name: test.name.clone(),
                    test_file: test.file.clone(),
                    target_file: (*target_file).clone(),
                    edge_kind: edge_kind.to_string(),
                    attribution: CoverageAttribution::AggregateOnly,
                    lines_executed: coverage_by_file.get(target_file.as_str()).copied(),
                });
            }
        }
    }

    let limitation = if runtime.is_some() {
        "Runtime coverage is suite-aggregate only; edges map requirement tests to matched files using aggregate executed line counts.".to_string()
    } else {
        "No runtime coverage report supplied; graph reflects static requirement-to-file traceability only.".to_string()
    };

    ExecutionGraph {
        attribution: CoverageAttribution::AggregateOnly,
        edges,
        limitations: vec![limitation],
    }
}

/// True when any requirement file pattern covers `rel_path` (see [`crate::matcher`]).
pub fn path_matches_patterns(rel_path: &str, patterns: &[String]) -> bool {
    crate::matcher::path_matches_any(rel_path, patterns)
}

fn test_matches_patterns(tc: &TestCase, req: &RequirementSpec) -> bool {
    crate::matcher::test_matches(tc, req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // @req(CP-66)
    #[test]
    fn a_windows_file_url_names_a_drive_path() {
        // `file:///C:/x` (V8 on Windows) is `C:/x`, not `/C:/x`.
        assert_eq!(file_url_path("/C:/ci/repo/a.mjs"), "C:/ci/repo/a.mjs");
        assert_eq!(file_url_path("/d:\\repo\\a.mjs"), "d:\\repo\\a.mjs");
        // POSIX paths and other shapes are unchanged.
        assert_eq!(file_url_path("/home/u/a.mjs"), "/home/u/a.mjs");
        assert_eq!(file_url_path("/C:"), "/C:");
        assert_eq!(file_url_path("/1:/x"), "/1:/x");
        // With the copy root registered, such a path maps into the repository.
        with_coverage_roots(&["C:\\ci\\repo".to_string()], || {
            assert_eq!(
                normalize_coverage_path(
                    Path::new("/elsewhere"),
                    file_url_path("/C:/ci/repo/src/a.mjs")
                ),
                "src/a.mjs"
            );
        });
    }

    #[test]
    fn parses_lcov_with_lines_and_branches_as_aggregate_only() {
        let root = PathBuf::from("/repo");
        let lcov = "\
TN:
SF:/repo/src/auth.ts
DA:1,2
DA:2,2
DA:3,0
BRDA:2,0,0,1
BRDA:2,0,1,0
LF:3
LH:2
BRF:2
BRH:1
end_of_record
";
        let summary = parse_lcov(&root, Path::new("coverage/lcov.info"), lcov).unwrap();
        assert_eq!(summary.attribution, CoverageAttribution::AggregateOnly);
        assert_eq!(summary.files_covered, 1);
        assert_eq!(summary.total_lines_instrumented, 3);
        assert_eq!(summary.total_lines_executed, 2);
        assert_eq!(summary.total_branches_instrumented, 2);
        assert_eq!(summary.total_branches_executed, 1);
        assert_eq!(summary.files[0].file, "src/auth.ts");
        assert_eq!(summary.files[0].missed_lines, vec![3]);
        assert_eq!(summary.files[0].missed_branch_lines, vec![2]);
    }

    #[test]
    fn parses_istanbul_json_and_tracks_missed_branches() {
        let root = PathBuf::from("/app");
        let json = r#"{
          "/app/src/expiry.ts": {
            "path": "/app/src/expiry.ts",
            "statementMap": {
              "0": { "start": { "line": 4 } },
              "1": { "start": { "line": 5 } }
            },
            "s": { "0": 3, "1": 0 },
            "branchMap": {
              "0": { "line": 5, "locations": [] }
            },
            "b": { "0": [3, 0] }
          }
        }"#;
        let summary = parse_istanbul_json(&root, Path::new("coverage-final.json"), json).unwrap();
        assert_eq!(summary.attribution, CoverageAttribution::AggregateOnly);
        assert_eq!(summary.total_lines_instrumented, 2);
        assert_eq!(summary.total_lines_executed, 1);
        assert_eq!(summary.total_branches_instrumented, 2);
        assert_eq!(summary.total_branches_executed, 1);
        assert_eq!(summary.files[0].missed_branch_lines, vec![5]);
    }

    #[test]
    fn per_test_json_preserves_per_test_attribution() {
        let tmp = tempfile::tempdir().unwrap();
        let cov_path = tmp.path().join("per-test.json");
        fs::write(
            &cov_path,
            r#"{
              "attribution": "per_test",
              "tests": [
                {
                  "requirement_id": "AUTH-01",
                  "test_name": "rejects expired tokens",
                  "test_file": "tests/auth.test.ts",
                  "files": [
                    {
                      "file": "src/auth.ts",
                      "lines_instrumented": 4,
                      "executed_lines": [1, 2, 3, 4],
                      "missed_lines": [],
                      "branches_instrumented": 2,
                      "branches_executed": 2,
                      "missed_branch_lines": []
                    }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();
        let loaded = load_runtime_coverage(tmp.path(), &cov_path).unwrap();
        assert_eq!(loaded.summary.attribution, CoverageAttribution::PerTest);
        assert_eq!(loaded.per_test_edges.len(), 1);
        assert_eq!(loaded.per_test_edges[0].target_file, "src/auth.ts");
    }
}
