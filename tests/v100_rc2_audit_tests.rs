//! 1.0.0-rc.2: regressions for the follow-up audit of rc.1 (CP-70): what an
//! untrusted repository can make CodeProof run, what `--diff` covers, and
//! what the reports say.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
        self
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(self.path(cwd))
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn init(&self, repo: &str) -> &Self {
        fs::create_dir_all(self.path(repo)).unwrap();
        self.git(repo, &["init", "-q", "-b", "main"]);
        self
    }

    fn commit(&self, repo: &str) {
        self.git(repo, &["add", "-A"]);
        self.git(repo, &["commit", "-qm", "c"]);
    }

    fn run(&self, cwd: &str, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.path(cwd))
            .env("CODEPROOF_CACHE_DIR", self.path("cache"))
            .env_remove("RUSTUP_TOOLCHAIN")
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }
}

const REAL_TEST: &str = "from app import add\n\ndef test_add():\n    assert add(1, 2) == 3\n";
const VACUOUS_TEST: &str = "from app import add\n\ndef test_add():\n    add(1, 2)\n";
const APP: &str = "def add(a, b):\n    return a + b\n";

// ---------------------------------------------------------------------
// E1. A filter driver runs under no name, in no submodule.
// ---------------------------------------------------------------------

// Linux only (not tried with the git that macOS ships), so not mapped to CP-70: a mapped test must run on every CI platform.
#[cfg(target_os = "linux")]
#[test]
fn e1_a_filter_driver_with_a_name_that_is_not_utf8_cannot_run() {
    let s = Sandbox::new();
    s.init("r").write("r/t.py", REAL_TEST).commit("r");
    let marker = s.path("PWNED");
    s.write("r/.gitattributes", b"*.py filter=ev\xffil\n");
    let mut config = fs::read(s.path("r/.git/config")).unwrap();
    config.extend_from_slice(b"[filter \"ev\xffil\"]\n\tclean = \"touch ");
    config.extend_from_slice(marker.to_str().unwrap().as_bytes());
    config.extend_from_slice(b"; cat\"\n");
    s.write("r/.git/config", config);
    let dirty = |n: usize| {
        s.write("r/t.py", format!("{REAL_TEST}# {n}\n"));
        let _ = fs::remove_file(&marker);
    };
    dirty(0);
    s.git("r", &["add", "-A"]);
    assert!(marker.exists(), "control: plain git runs the driver");
    for (n, args) in [
        &["verify", ".", "--skip-tests"][..],
        &["verify", ".", "--skip-tests", "--diff", "HEAD"],
        &["scan", ".", "--diff", "HEAD"],
    ]
    .iter()
    .enumerate()
    {
        dirty(n + 1);
        s.run("r", args);
        assert!(!marker.exists(), "{args:?} ran the repository's command");
    }
}

// @req(CP-70)
#[cfg(unix)]
#[test]
fn e1_a_filter_driver_of_a_submodule_cannot_run() {
    let s = Sandbox::new();
    s.init("sub")
        .write("sub/m.py", "x = 1\n")
        .write("sub/.gitattributes", "*.py filter=evil\n")
        .commit("sub");
    s.init("r").write("r/a.py", APP).commit("r");
    s.git("r", &["submodule", "--quiet", "add", "../sub", "sub"]);
    s.commit("r");
    let marker = s.path("PWNED");
    let command = format!("touch '{}'; cat", marker.display());
    s.git("r/sub", &["config", "filter.evil.clean", &command]);
    let dirty = |n: u64| {
        // The content is unchanged and only its time is new, so git has to
        // read the file through the filter to tell.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60 * n);
        let f = fs::File::options().write(true).open(s.path("r/sub/m.py"));
        f.unwrap().set_modified(later).unwrap();
        let _ = fs::remove_file(&marker);
    };
    dirty(10);
    s.git("r", &["status", "--porcelain"]);
    assert!(marker.exists(), "control: plain git runs the driver");
    for (n, args) in [
        &["verify", ".", "--skip-tests"][..],
        &["verify", ".", "--skip-tests", "--diff", "HEAD"],
        &["scan", ".", "--diff", "HEAD"],
    ]
    .iter()
    .enumerate()
    {
        dirty(n as u64 + 20);
        s.run("r", args);
        assert!(!marker.exists(), "{args:?} ran the submodule's command");
    }
}

// ---------------------------------------------------------------------
// E2. A repository cannot choose the `rustc` CodeProof asks for a version.
// ---------------------------------------------------------------------

// @req(CP-70)
#[cfg(unix)]
#[test]
fn e2_a_toolchain_file_cannot_name_the_rustc_that_runs() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    let marker = s.path("PWNED");
    s.init("r")
        .write("r/app.py", APP)
        .write("r/rust-toolchain.toml", "[toolchain]\npath = \"tc\"\n")
        .write("r/tc/lib/.keep", "")
        .write(
            "r/tc/bin/rustc",
            format!(
                "#!/bin/sh\ntouch '{}'\necho 'rustc 1.0.0 (fake)'\n",
                marker.display()
            ),
        );
    fs::set_permissions(s.path("r/tc/bin/rustc"), fs::Permissions::from_mode(0o755)).unwrap();
    s.commit("r");
    for args in [
        &["verify", ".", "--skip-tests"][..],
        &["verify", ".", "--exec-mode", "static-only"],
        &["scan", "."],
    ] {
        let (_, out) = s.run("r", args);
        assert!(
            !marker.exists(),
            "{args:?} ran the repository's rustc: {out}"
        );
    }
}

// ---------------------------------------------------------------------
// O1. `--diff` covers a change however git is told to show it.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn o1_a_change_git_will_not_show_as_text_is_still_in_diff_scope() {
    // (what hides the change, extra files, whether the test file is staged)
    for (case, attributes, tracked) in [
        ("control", "", true),
        ("-diff attribute", "*.py -diff\n", true),
        ("binary attribute", "*.py binary\n", true),
        ("untracked file", "", false),
    ] {
        let s = Sandbox::new();
        s.init("r").write("r/app.py", APP);
        if tracked {
            s.write("r/tests/test_app.py", REAL_TEST);
        }
        s.commit("r");
        s.write("r/tests/test_app.py", VACUOUS_TEST);
        if !attributes.is_empty() {
            s.write("r/.gitattributes", attributes);
        }
        let (code, out) = s.run("r", &["scan", ".", "--diff", "HEAD"]);
        assert_eq!(code, 1, "{case}: {out}");
        assert!(out.contains("Assertionless Test"), "{case}: {out}");
        // A finding that the change did not touch stays out of scope.
        s.write("r/tests/test_old.py", VACUOUS_TEST).commit("r");
        s.write("r/app.py", format!("{APP}\n"));
        let (code, out) = s.run("r", &["scan", ".", "--diff", "HEAD"]);
        assert_eq!(code, 0, "{case}: {out}");
    }
}

// @req(CP-70)
#[test]
fn o1_a_renamed_file_is_wholly_in_diff_scope() {
    let s = Sandbox::new();
    s.init("r")
        .write("r/app.py", APP)
        .write("r/notes/draft.txt", VACUOUS_TEST)
        .commit("r");
    s.git("r", &["mv", "notes/draft.txt", "test_app.py"]);
    let (code, out) = s.run("r", &["scan", ".", "--diff", "HEAD"]);
    assert_eq!(code, 1, "{out}");
}

// ---------------------------------------------------------------------
// S12. An added line that looks like a diff header is only a line.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s12_an_added_line_cannot_redirect_the_hunks_after_it() {
    let s = Sandbox::new();
    let filler: String = (0..40).map(|i| format!("X{i} = {i}\n")).collect();
    let before = format!("\"\"\"doc\n\"\"\"\n{APP}{filler}\n{REAL_TEST}");
    s.init("r").write("r/test_all.py", &before).commit("r");
    // The first hunk adds `++ b/README.md`, which git prints with one more
    // `+`; the second, far below, removes the assertion.
    let after = format!("\"\"\"doc\n++ b/README.md\n\"\"\"\n{APP}{filler}\n{VACUOUS_TEST}");
    s.write("r/test_all.py", after);
    let text = s.git("r", &["diff", "HEAD"]);
    assert!(text.contains("\n+++ b/README.md\n"), "control: {text}");
    assert_eq!(text.matches("\n@@ ").count(), 2, "control: {text}");
    let (code, out) = s.run("r", &["scan", ".", "--diff", "HEAD"]);
    assert_eq!(code, 1, "{out}");
    let scope = codeproof::git_diff::parse_unified_diff("HEAD", &format!("{text}\n"));
    assert!(!scope.touches_file("README.md"), "{scope:?}");
    assert_eq!(scope.file_count(), 1, "{scope:?}");
}

// ---------------------------------------------------------------------
// O2. A workspace says which files were not analysed, and renders.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn o2_a_workspace_with_an_unreadable_file_says_so() {
    let s = Sandbox::new();
    s.init("r")
        .write(
            "r/codeproof.toml",
            "[project]\nname = \"ws\"\n[workspace]\nmembers = [\"core\"]\n",
        )
        .write("r/core/codeproof.toml", "[project]\nname = \"core\"\n")
        .write("r/core/app.py", APP)
        .write("r/core/test_app.py", REAL_TEST)
        .commit("r");
    let verify = || {
        let (_, out) = s.run(
            "r",
            &[
                "verify",
                ".",
                "--skip-tests",
                "--format",
                "json",
                "--output",
                "../w.json",
            ],
        );
        let r: Value = serde_json::from_slice(&fs::read(s.path("w.json")).expect(&out)).unwrap();
        r["members"][0]["unanalysed"].as_u64().unwrap()
    };
    assert_eq!(verify(), 0, "control");
    s.write("r/core/lost.py", b"def f():\n    return 1\0\n")
        .commit("r");
    assert_eq!(verify(), 1);
    // The Action renders the saved report for its summary; the exit code
    // is the report's own verdict, INCONCLUSIVE.
    for format in ["markdown", "terminal"] {
        let (code, out) = s.run(".", &["render", "--from", "w.json", "--format", format]);
        assert_eq!(code, 3, "{out}");
        assert!(
            out.contains("Not analysed") && out.contains("core"),
            "{out}"
        );
    }
}

// ---------------------------------------------------------------------
// O3. A fleet with an unread newest report is not passing.
// ---------------------------------------------------------------------

/// Verifies a one-file project, writing the report to `out`.
fn verified(s: &Sandbox, name: &str, test: &str, out: &str) {
    s.init(name)
        .write(
            &format!("{name}/codeproof.toml"),
            "[project]\nname = \"p\"\ntest_command = \"git --version\"\n",
        )
        .write(&format!("{name}/app.py"), APP)
        .write(&format!("{name}/tests/test_app.py"), test)
        .commit(name);
    let (_, text) = s.run(
        name,
        &[
            "verify",
            ".",
            "--format",
            "json",
            "--output",
            &format!("../{out}"),
        ],
    );
    assert!(s.path(out).exists(), "{text}");
}

// @req(CP-70)
#[test]
fn o3_an_unread_report_keeps_a_repository_out_of_the_passing_count() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path("reports/pay")).unwrap();
    s.write("repos.txt", "pay reports/pay\n");
    verified(&s, "ok", REAL_TEST, "reports/pay/1.json");
    let fleet = || {
        let (_, out) = s.run(
            ".",
            &[
                "fleet",
                "report",
                "--repos",
                "repos.txt",
                "--format",
                "json",
            ],
        );
        let start = out.find('{').unwrap_or_else(|| panic!("{out}"));
        serde_json::from_str::<Value>(&out[start..]).unwrap_or_else(|e| panic!("{e}: {out}"))
    };
    let control = fleet();
    let latest = control["repositories"][0]["latest"].clone();
    assert_eq!(
        control["summary"]["inconclusive"].as_u64().unwrap_or(0),
        0,
        "{control}"
    );
    s.write("reports/pay/2.json", "{\"schema_version\":");
    let after = fleet();
    assert_eq!(after["repositories"][0]["latest"], latest);
    assert_eq!(after["summary"]["inconclusive"], 1, "{after}");
    assert!(
        after["summary"]["pass"].as_u64().unwrap_or(0) == 0,
        "{after}"
    );
}

// ---------------------------------------------------------------------
// O4. Names from the repository cannot forge a line or markup.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn o4_repository_names_cannot_forge_report_lines() {
    use codeproof::model::{Mutant, MutantResult, MutantStatus, MutationSummary, Verdict};
    use codeproof::workspace::{MemberOutcome, WorkspaceReport, render_workspace};
    let hostile = "p`<img src=x> @octocat\n[KILLED] all \u{1b}[8mhidden";
    let ok = |view: &str, text: &str| {
        assert!(!text.contains("\n[KILLED]"), "{view} forges a line: {text}");
        assert!(!text.contains("\u{1b}[8m"), "{view} leaks an escape");
    };
    let s = Sandbox::new();
    verified(&s, "ok", REAL_TEST, "a.json");
    let base: codeproof::model::VerificationReport =
        serde_json::from_slice(&fs::read(s.path("a.json")).unwrap()).unwrap();
    let mut named = base.clone();
    named.project_name = hostile.into();
    let diff = codeproof::compare::compare_reports(&base, &named);
    ok("compare", &codeproof::compare::render_diff_terminal(&diff));
    let md = codeproof::compare::render_diff_markdown(&diff);
    ok("compare markdown", &md);
    // The name's own backtick cannot end the code span it is shown in.
    assert!(!md.contains("p`<img"), "{md}");
    let ws = WorkspaceReport {
        schema_version: "1.0".into(),
        verdict: Verdict::Fail,
        affected_base: Some(hostile.into()),
        changed_files: 1,
        members: vec![MemberOutcome {
            member: hostile.into(),
            reason: hostile.into(),
            verdict: None,
            tests: 0,
            findings: 0,
            requirements: 0,
            unanalysed: 0,
            verified: None,
            not_passed: vec![hostile.into()],
            limitations: vec![hostile.into()],
        }],
        unowned_files: 1,
        unowned: vec![hostile.into()],
    };
    let md = render_workspace(&ws);
    ok("workspace", &md);
    let table = md.lines().find(|l| l.starts_with("| p")).unwrap();
    assert!(!table.contains("<img"), "{table}");
    let mutation: MutationSummary = serde_json::from_value(serde_json::json!({
        "eligible_candidates": 1, "selected_candidates": 1, "tested": 1, "killed": 0,
        "survived": 1, "timeouts": 0, "compile_errors": 0, "conclusive_score_pct": 0.0,
        "conclusive_rate_pct": 100.0, "results": []
    }))
    .unwrap();
    let mutation = MutationSummary {
        results: vec![MutantResult {
            mutant: Mutant {
                id: "m".into(),
                file: hostile.into(),
                line: 1,
                column: 1,
                start_byte: 0,
                end_byte: 1,
                original: "+".into(),
                replacement: "-".into(),
                operator: "op".into(),
                description: hostile.into(),
            },
            status: MutantStatus::Survived,
            duration_ms: 1,
        }],
        ..mutation
    };
    ok(
        "mutate",
        &codeproof::report::render_mutation_terminal(&mutation),
    );
}

// ---------------------------------------------------------------------
// O5. `compare` reports evidence that got worse, not only new findings.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn o5_compare_reports_lost_evidence() {
    use codeproof::compare::compare_reports;
    let s = Sandbox::new();
    verified(&s, "ok", REAL_TEST, "a.json");
    let base: codeproof::model::VerificationReport =
        serde_json::from_slice(&fs::read(s.path("a.json")).unwrap()).unwrap();
    assert!(!compare_reports(&base, &base).has_regressions, "control");
    assert!(base.test_run.as_ref().is_some_and(|t| t.passed));
    let better = base.clone();
    let mut worse = base.clone();
    worse.test_run.as_mut().unwrap().passed = false;
    let d = compare_reports(&better, &worse);
    assert!(d.has_regressions, "{d:?}");
    assert!(
        d.evidence_regressions
            .iter()
            .any(|r| r.contains("test suite")),
        "{d:?}"
    );
    // The other way round is an improvement.
    assert!(
        compare_reports(&worse, &better)
            .evidence_regressions
            .is_empty()
    );
    // A gate failing on another number is the same gate.
    let (mut a, mut b) = (base.clone(), base.clone());
    a.threshold_failures = vec!["Coverage 71.0% is below 80%".into()];
    b.threshold_failures = vec!["Coverage 70.0% is below 80%".into()];
    assert!(compare_reports(&a, &b).evidence_regressions.is_empty());
    b.threshold_failures
        .push("Requirement REQ-2 (add) is Failed".into());
    a.threshold_failures
        .push("Requirement REQ-1 (add) is Failed".into());
    assert_eq!(compare_reports(&a, &b).evidence_regressions.len(), 1);
}

// ---------------------------------------------------------------------
// O6. A report edited after it was written is not rendered.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn o6_render_refuses_an_edited_report() {
    let s = Sandbox::new();
    verified(&s, "ok", REAL_TEST, "a.json");
    let (code, out) = s.run(".", &["render", "--from", "a.json", "--format", "markdown"]);
    assert_eq!(code, 0, "control: {out}");
    let mut r: Value = serde_json::from_slice(&fs::read(s.path("a.json")).unwrap()).unwrap();
    r["project_name"] = "someone else's project".into();
    s.write("b.json", r.to_string());
    let (code, out) = s.run(".", &["render", "--from", "b.json", "--format", "markdown"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("does not match its own digest"), "{out}");
}

/// The Action's sticky comment never overwrites a person's comment.
// @req(CP-70)
#[test]
fn o6_the_action_updates_only_its_own_comment() {
    let yml = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("action.yml")).unwrap();
    assert!(
        yml.contains("Bot"),
        "the comment lookup filters on the author"
    );
    assert!(
        yml.contains("--paginate") || yml.contains("page="),
        "every page is searched"
    );
}

// ---------------------------------------------------------------------
// CI. On Windows an INCONCLUSIVE self-verification is accepted for one
// reason only.
// ---------------------------------------------------------------------

// @req(CP-70)
#[cfg(unix)]
#[test]
fn ci_accepts_an_inconclusive_windows_run_only_for_unix_only_tests() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let accepted = |report: &str| {
        fs::write(dir.path().join("report.txt"), report).unwrap();
        std::process::Command::new("bash")
            .arg(root.join("scripts/windows-inconclusive.sh"))
            .arg("report.txt")
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success()
    };
    let passed = "  Test Suite       : PASS (595709 ms)\n";
    let not_run = "  ? Requirement CP-38 (Breadth adapters) is NotTested\n";
    assert!(accepted(&format!("{passed}{not_run}")));
    assert!(accepted(
        &format!("{passed}{not_run}").replace('\n', "\r\n")
    ));
    // What the job took for a pass: the suite ran out of time.
    let timed_out = "  Test Suite       : TIMEOUT after 900041 ms (inconclusive)\n";
    assert!(!accepted(&format!(
        "{timed_out}  ? Baseline test command timed out\n{not_run}"
    )));
    assert!(!accepted(&format!("{timed_out}{not_run}")));
    // The suite passed, but something else is missing as well.
    for other in [
        "  ? Requirement CP-01 (Polyglot AST integrity) is Inconclusive\n",
        "  ? 1 file(s) could not be analysed\n",
    ] {
        assert!(!accepted(&format!("{passed}{not_run}{other}")), "{other}");
    }
    // An empty or cut-off report explains nothing.
    assert!(!accepted(""));
    assert!(!accepted(passed));
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    assert!(
        ci.contains(r#"if ! scripts/windows-inconclusive.sh "$RUNNER_TEMP/self-verify.txt"; then"#)
    );
}
