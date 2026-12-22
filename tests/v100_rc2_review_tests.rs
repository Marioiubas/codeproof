//! 1.0.0-rc.2: regressions for the adversarial review of this release's own
//! fixes (CP-70): remediation, submodules, key ids, layers and reports. The
//! review's static-analysis findings are in `v100_rc2_static_tests.rs`.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A temporary directory with signing keys and a way to run the CLI in it.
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

    fn write(&self, rel: &str, text: &str) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    /// `NAME.pem` and `NAME.pub`: a throwaway Ed25519 pair.
    fn key(&self, name: &str) -> &Self {
        let run = |args: &[&str]| {
            assert!(
                Command::new("openssl")
                    .args(args)
                    .current_dir(self.dir.path())
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        let (key, public) = (format!("{name}.pem"), format!("{name}.pub"));
        run(&["genpkey", "-algorithm", "ed25519", "-out", &key]);
        run(&["pkey", "-pubout", "-in", &key, "-out", &public]);
        self
    }

    /// Runs `codeproof` in `cwd` (relative); its exit code and all output.
    fn run_in(&self, cwd: &str, args: &[&str]) -> (i32, String) {
        self.run_with(cwd, args, &[])
    }

    /// [`Sandbox::run_in`] with more environment variables.
    fn run_with(&self, cwd: &str, args: &[&str], env: &[(&str, &Path)]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.path(cwd))
            .env("CODEPROOF_CACHE_DIR", self.path("cache"))
            .env_remove("RUSTUP_TOOLCHAIN")
            .envs(env.iter().copied())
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

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.run_in(".", args)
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
        std::fs::create_dir_all(self.path(repo)).unwrap();
        self.git(repo, &["init", "-q", "-b", "main"]);
        self
    }

    fn commit(&self, repo: &str) {
        self.git(repo, &["add", "-A"]);
        self.git(repo, &["commit", "-qm", "c"]);
    }

    /// An acceptance report about `app` with these checks.
    fn save_report(&self, rel: &str, checks: &[Value]) {
        let checks: Vec<Value> = checks
            .iter()
            .map(|c| {
                let mut full = json!({"id": "x", "title": "t", "kind": "static", "verdict": "pass",
                    "measurements": {}, "attributes": {}, "evidence": [], "reasons": []});
                for (k, v) in c.as_object().unwrap() {
                    full[k] = v.clone();
                }
                full
            })
            .collect();
        let verdict = if checks.iter().any(|c| c["verdict"] == "fail") {
            "fail"
        } else {
            "pass"
        };
        self.write(
            rel,
            &json!({"schema_version": "1.0.0", "tool_version": "1.0.0", "generated_at": "2026-12-22T00:00:00Z",
                "subject": {"kind": "software", "name": "app"}, "verdict": verdict, "checks": checks,
                "sources": [], "limitations": []})
            .to_string(),
        );
    }

    /// A repository `r` with the submodule `vendor/lib`, and a policy that
    /// protects `pattern`.
    fn with_submodule(&self, pattern: &str) -> &Self {
        self.init("lib").write("lib/g", "1\n").commit("lib");
        self.init("r").write("r/a", "1\n");
        self.git(
            "r",
            &["submodule", "--quiet", "add", "../lib", "vendor/lib"],
        );
        self.commit("r");
        self.save_report("ev.json", &[json!({"id": "tests.unit"})]);
        self.write("p.toml", &policy("release", pattern, TESTS_RULE));
        self
    }

    /// Moves the submodule to a new commit and records that in `r`.
    fn bump(&self) {
        self.write("lib/g", "2\n").commit("lib");
        self.git("r/vendor/lib", &["pull", "-q", "origin", "main"]);
        self.commit("r");
    }

    fn gate(&self, repo: &str, base: &str, more: &[&str]) -> (i32, String) {
        let mut args = vec![
            "gate", "--policy", "p.toml", "--repo", repo, "--diff", base, "--report", "ev.json",
        ];
        args.extend(more);
        self.run(&args)
    }

    fn approve(&self, repo: &str, base: &str) -> (i32, String) {
        self.run(&[
            "approve",
            "--policy",
            "p.toml",
            "--repo",
            repo,
            "--diff",
            base,
            "--approved-by",
            "bob",
            "--sign-key",
            "bob.pem",
            "--output",
            "ok.json",
        ])
    }
}

fn policy(name: &str, protect: &str, rules: &str) -> String {
    let protect = if protect.is_empty() {
        String::new()
    } else {
        format!("[protect]\npaths = [\"{protect}\"]\n")
    };
    format!("[policy]\nname = \"{name}\"\nversion = \"1\"\n{protect}{rules}")
}

const TESTS_RULE: &str = "[[rules]]\nid = \"t\"\nchecks = \"tests.*\"\n";

const APPROVED: &[&str] = &["--approval", "ok.json", "--approver-key", "bob.pub"];

// ---------------------------------------------------------------------
// Remediation: which reports were judged again.
// ---------------------------------------------------------------------

/// Gates `before`, then `after`, and returns the remediation's verdict.
fn remediation(s: &Sandbox, checks: &str, before: &[&str], after: &[&str]) -> (i32, String) {
    s.write(
        "p.toml",
        &policy("release", "", &TESTS_RULE.replace("tests.*", checks)),
    );
    let digest = codeproof::accept::evidence::sha256_file(&s.path("p.toml")).unwrap();
    for (reports, out) in [(before, "o.json"), (after, "f.json")] {
        let mut args = vec![
            "gate",
            "--policy",
            "p.toml",
            "--policy-digest",
            &digest,
            "--repo",
            "r",
            "--diff",
            "HEAD~1",
            "--sign-key",
            "gate.pem",
            "--decision-out",
            out,
        ];
        for r in reports {
            args.extend(["--report", r]);
        }
        let (code, text) = s.run(&args);
        assert_eq!(code, i32::from(out == "o.json"), "{reports:?}: {text}");
    }
    s.run(&[
        "remediation",
        "--original",
        "o.json",
        "--fresh",
        "f.json",
        "--gate-key",
        "gate.pub",
        "--proposer-key",
        "proposer.pub",
    ])
}

fn remediation_sandbox() -> Sandbox {
    let s = Sandbox::new();
    s.key("gate").key("proposer");
    s.init("r").write("r/a", "1\n").commit("r");
    s.write("r/a", "2\n").commit("r");
    s
}

/// A report whose bytes differ from any other `name`'s.
fn named_report(s: &Sandbox, name: &str, checks: &[Value]) {
    let checks: Vec<Value> = checks
        .iter()
        .map(|c| {
            let mut c = c.clone();
            c["title"] = json!(name);
            c
        })
        .collect();
    s.save_report(name, &checks);
}

// @req(CP-70)
#[test]
fn review_a_report_given_twice_does_not_replace_a_failing_one() {
    let s = remediation_sandbox();
    let suite = |v: &str| [json!({"id": "tests.suite", "verdict": v})];
    named_report(&s, "linux.json", &suite("pass"));
    named_report(&s, "windows.json", &suite("fail"));
    named_report(&s, "linux2.json", &suite("pass"));
    named_report(&s, "windows2.json", &suite("pass"));
    named_report(&s, "lint.json", &[json!({"id": "lint.ok"})]);
    let before = &["linux.json", "windows.json"][..];
    let (code, out) = remediation(&s, "tests.*", before, &["linux2.json", "linux2.json"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("evidence was left out"), "{out}");
    // Two reports again, but only one of them has a `tests.suite`.
    let (code, out) = remediation(&s, "tests.*", before, &["linux2.json", "lint.json"]);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("judged fewer of these"), "{out}");
    let (code, out) = remediation(&s, "tests.*", before, &["linux2.json", "windows2.json"]);
    assert_eq!(code, 0, "{out}");
}

// @req(CP-70)
#[test]
fn review_a_finding_that_is_gone_is_fixed_only_if_the_scan_ran_again() {
    let s = remediation_sandbox();
    let summary = json!({"id": "aegisq.scan"});
    let finding = json!({"id": "aegisq.finding.abc", "verdict": "fail"});
    named_report(&s, "scan.json", &[summary.clone(), finding]);
    named_report(&s, "clean.json", &[summary]);
    named_report(&s, "lint.json", &[json!({"id": "lint.ok"})]);
    let (code, out) = remediation(&s, "*", &["scan.json"], &["clean.json"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = remediation(&s, "*", &["scan.json"], &["lint.json"]);
    assert_eq!(code, 3, "{out}");
}

// @req(CP-70)
#[test]
fn review_a_removed_resource_and_fewer_inputs_are_an_honest_fix() {
    let s = remediation_sandbox();
    let with_inputs = |name: &str, checks: &[Value], inputs: usize| {
        named_report(&s, name, checks);
        let mut r: Value = serde_json::from_str(&s.read(name)).unwrap();
        r["sources"] = (0..inputs)
            .map(|i| json!({"kind": "manifest", "path": format!("m{i}"), "digest": format!("sha256:{i:064}")}))
            .collect();
        s.write(name, &r.to_string());
    };
    let x = |v: &str| json!({"id": "k8s.deployment.d.x.limits", "verdict": v});
    // One report each time, made from three files and then from two.
    with_inputs("k1.json", &[x("fail")], 3);
    with_inputs("k2.json", &[x("pass")], 2);
    let (code, out) = remediation(&s, "k8s.*", &["k1.json"], &["k2.json"]);
    assert_eq!(code, 0, "{out}");
    // The open ingress rule was deleted from the plan.
    let open = json!({"id": "terraform.ingress.sg_open", "verdict": "fail"});
    named_report(&s, "t1.json", &[json!({"id": "terraform.changes"}), open]);
    named_report(&s, "t2.json", &[json!({"id": "terraform.changes"})]);
    let (code, out) = remediation(&s, "terraform.*", &["t1.json"], &["t2.json"]);
    assert_eq!(code, 0, "{out}");
}

// ---------------------------------------------------------------------
// Submodules: what an approval covers, and what counts as a change.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn review_an_approval_cannot_cover_uncommitted_edits_in_a_submodule() {
    let s = Sandbox::new();
    s.key("bob").with_submodule("vendor/lib/**");
    s.bump();
    let (code, out) = s.approve("r", "HEAD~1");
    assert_eq!(code, 0, "control: {out}");
    let (code, out) = s.gate("r", "HEAD~1", APPROVED);
    assert_eq!(code, 0, "control: {out}");
    // Edited after the approval, or before it: no commit describes it.
    s.write("r/vendor/lib/g", "evil\n");
    let (code, out) = s.gate("r", "HEAD~1", APPROVED);
    assert_eq!(code, 2, "{out}");
    let (code, out) = s.approve("r", "HEAD~1");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("has uncommitted changes"), "{out}");
}

// @req(CP-70)
#[test]
fn review_a_submodule_that_is_not_checked_out_can_be_approved() {
    let s = Sandbox::new();
    s.key("bob").with_submodule("**/*.lock");
    s.bump();
    // As `actions/checkout` leaves it by default.
    s.git(".", &["clone", "-q", "r", "ci"]);
    assert_eq!(fs::read_dir(s.path("ci/vendor/lib")).unwrap().count(), 0);
    let (code, out) = s.gate("ci", "HEAD~1", &[]);
    assert_eq!(code, 1, "{out}");
    // Approved where it is checked out, or where it is not: one commit.
    for approved_in in ["r", "ci"] {
        let (code, out) = s.approve(approved_in, "HEAD~1");
        assert_eq!(code, 0, "{out}");
        for gated_in in ["r", "ci"] {
            let (code, out) = s.gate(gated_in, "HEAD~1", APPROVED);
            assert_eq!(code, 0, "{approved_in} then {gated_in}: {out}");
        }
    }
    // Files in the directory are covered by no commit.
    s.write("ci/vendor/lib/x", "evil\n");
    let (code, out) = s.gate("ci", "HEAD~1", APPROVED);
    assert_eq!(code, 2, "{out}");
}

// @req(CP-70)
#[test]
fn review_a_protected_submodule_cannot_be_removed_or_replaced_unseen() {
    for pattern in ["**/lib/**", "vendor/*/g", "**/g"] {
        let s = Sandbox::new();
        s.with_submodule(pattern);
        s.git("r", &["rm", "-q", "vendor/lib"]);
        s.commit("r");
        let (code, out) = s.gate("r", "HEAD~1", &[]);
        assert_eq!(code, 1, "{pattern}, removed: {out}");
        #[cfg(unix)]
        {
            s.write("r/evil/g", "evil\n");
            fs::create_dir_all(s.path("r/vendor")).unwrap();
            std::os::unix::fs::symlink("../evil", s.path("r/vendor/lib")).unwrap();
            s.commit("r");
            let (code, out) = s.gate("r", "HEAD~2", &[]);
            assert_eq!(code, 1, "{pattern}, replaced: {out}");
        }
    }
    // A pattern no path below the submodule can match does not protect it.
    for pattern in ["vend", "vendor/li", "docs/**", "vendor/lib2/**"] {
        let s = Sandbox::new();
        s.with_submodule(pattern);
        s.bump();
        let (code, out) = s.gate("r", "HEAD~1", &[]);
        assert_eq!(code, 0, "{pattern}: {out}");
    }
}

// @req(CP-70)
#[cfg(unix)]
#[test]
fn review_a_submodule_of_another_owner_is_read_but_runs_nothing() {
    let s = Sandbox::new();
    s.with_submodule("vendor/lib/**");
    s.write("r/a", "2\n").commit("r");
    // As in a container job: only the superproject is declared safe.
    let top = s.path("r").canonicalize().unwrap();
    let config = format!("[safe]\n\tdirectory = {}\n", top.display());
    s.write("gitconfig", &config);
    let global = s.path("gitconfig");
    let other_owner = [
        ("GIT_CONFIG_GLOBAL", global.as_path()),
        ("GIT_TEST_ASSUME_DIFFERENT_OWNER", Path::new("1")),
        // CI images declare every directory safe in the system's file.
        ("GIT_CONFIG_NOSYSTEM", Path::new("1")),
    ];
    let refused = Command::new("git")
        .args(["status"])
        .current_dir(s.path("r/vendor/lib"))
        .envs(other_owner)
        .output()
        .unwrap();
    assert!(!refused.status.success(), "control: git refuses it");
    let gate = [
        "gate", "--policy", "p.toml", "--repo", "r", "--diff", "HEAD~1", "--report", "ev.json",
    ];
    let (code, out) = s.run_with(".", &gate, &other_owner);
    assert_eq!(code, 0, "{out}");
    // Its own filter driver stays off all the same.
    let marker = s.path("PWNED");
    s.git(
        "r/vendor/lib",
        &[
            "config",
            "filter.evil.clean",
            &format!("touch {}; cat", marker.display()),
        ],
    );
    s.write(
        "r/.git/modules/vendor/lib/info/attributes",
        "* filter=evil\n",
    );
    s.write("r/vendor/lib/g", "3\n");
    let (code, out) = s.run_with(".", &gate, &other_owner);
    assert_eq!(code, 1, "an edit in it is seen: {out}");
    assert!(!marker.exists(), "the submodule's command ran");
    s.git("r/vendor/lib", &["status"]);
    assert!(marker.exists(), "control: plain git runs it");
}

const APP: &str = "def add(a, b):\n    return a + b\n";
const REAL_TEST: &str = "from app import add\n\ndef test_add():\n    assert add(1, 2) == 3\n";

// @req(CP-70)
#[test]
fn review_build_output_in_a_submodule_does_not_make_evidence_stale() {
    let s = Sandbox::new();
    s.with_submodule("");
    s.write(
        "p.toml",
        &policy(
            "release",
            "",
            "[[rules]]\nid = \"t\"\nchecks = \"*\"\nmin_checks = 0\n",
        ),
    );
    s.write("r/app.py", APP).write("r/test_app.py", REAL_TEST);
    s.write(
        "r/codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"echo 1 passed\"\n",
    );
    s.commit("r");
    s.write("r/vendor/lib/build.o", "obj");
    let (code, out) = s.run_in(
        "r",
        &["verify", ".", "--format", "json", "--output", "../rep.json"],
    );
    assert!(code == 0 || code == 3, "{out}");
    let gate = [
        "gate", "--policy", "p.toml", "--repo", "r", "--report", "rep.json",
    ];
    let (_, out) = s.run(&gate);
    assert!(!out.contains("stale"), "{out}");
    // An edit to a file it tracks does.
    s.write("r/vendor/lib/g", "edited\n");
    let (_, out) = s.run(&gate);
    assert!(out.contains("stale") && out.contains("vendor/lib"), "{out}");
}

// @req(CP-70)
#[test]
fn review_a_dirty_submodule_beside_the_project_is_recorded() {
    let s = Sandbox::new();
    s.with_submodule("");
    s.write("r/pkg/app.py", APP)
        .write("r/pkg/test_app.py", REAL_TEST);
    s.commit("r");
    let dirty = || {
        s.run_in(
            "r/pkg",
            &[
                "verify",
                ".",
                "--skip-tests",
                "--format",
                "json",
                "--output",
                "../../rep.json",
            ],
        );
        serde_json::from_str::<Value>(&s.read("rep.json")).unwrap()["manifest"]["git_dirty"].clone()
    };
    assert_eq!(dirty(), false, "control");
    s.write("r/vendor/lib/g", "edited\n");
    assert_eq!(dirty(), true);
}

// ---------------------------------------------------------------------
// Key ids name the key, not its spelling.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn review_every_spelling_of_a_key_has_one_id() {
    let s = Sandbox::new();
    s.key("org").key("bob");
    let id = |pem: &str| codeproof::artifact::compute_public_key_id(pem.as_bytes());
    let (org, bob) = (s.read("org.pub"), s.read("bob.pub"));
    assert_ne!(id(&org), id(&bob), "control");
    let body = org.lines().nth(1).unwrap();
    // The two lowest bits of the last character encode nothing.
    let last = body.as_bytes()[58];
    let respelled = format!("{}{}=", &body[..58], char::from(last + 1));
    let padded = org.replace(body, &respelled);
    assert_ne!(padded, org);
    // `30 81 2a`: a DER length in the long form BER allows.
    let long = {
        use std::io::Write;
        let run = |args: &[&str], input: &[u8]| {
            let mut c = Command::new("openssl")
                .args(args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(input).unwrap();
            c.wait_with_output().unwrap().stdout
        };
        let mut der = run(&["base64", "-d", "-A"], body.as_bytes());
        assert_eq!(der.len(), 44);
        der.insert(1, 0x81);
        let b64 = String::from_utf8(run(&["base64", "-A"], &der)).unwrap();
        org.replace(body, b64.trim())
    };
    // OpenSSL does not see a block that does not start its line.
    let decoy = format!("x{bob}{org}");
    for (what, pem) in [("padding", padded), ("length", long), ("decoy", decoy)] {
        assert_eq!(id(&pem), id(&org), "{what}: {pem}");
    }
}

// ---------------------------------------------------------------------
// Multiplicity: a lower layer cannot switch the correction off.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn review_a_lower_layer_cannot_stand_in_for_the_correction() {
    use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
    let toml = |text: &str| -> Policy {
        let s = Sandbox::new();
        s.write("p.toml", text);
        Policy::load(&s.path("p.toml")).unwrap().policy
    };
    let org = "[policy]\nname = \"org\"\nversion = \"1\"\nmultiplicity = \"holm\"\nrequire_all_checks_pass = true\n";
    let rule = "[[rules]]\nid = \"acc\"\nchecks = \"model.*\"\nmetric = \"accuracy\"\nmin = 0.0\n";
    let s = Sandbox::new();
    s.save_report("ev.json", &[json!({"id": "model.m", "kind": "statistical", "estimate": {
        "metric": "accuracy", "value": 0.86, "lower": 0.801, "upper": 0.905, "confidence": 0.95,
        "n": 200, "trials": 1, "method": "wilson", "dataset_digest": format!("sha256:{:064}", 1)}})]);
    let report = serde_json::from_str(&s.read("ev.json")).unwrap();
    let outcome = |p: &Policy| {
        evaluate(p, std::slice::from_ref(&report))
            .into_iter()
            .find(|r| r.rule == "policy.require_all_checks_pass")
            .unwrap()
            .outcome
    };
    let repo = toml(&format!(
        "[policy]\nname = \"repo\"\nversion = \"1\"\n{rule}"
    ));
    let merged = codeproof::accept::policy_layers::merge(&toml(org), &repo).unwrap();
    assert_eq!(outcome(&merged), RuleOutcome::Unresolved);
    // The organisation's own bound is its own decision.
    assert_eq!(
        outcome(&toml(&format!("{org}{rule}"))),
        RuleOutcome::Satisfied
    );
    // A rule about models did not judge a report about software.
    let elsewhere = rule.replace("metric =", "subject = \"model\"\nmetric =");
    let extra = "[[rules]]\nid = \"any\"\nchecks = \"*\"\nmin_checks = 0\n";
    assert_eq!(
        outcome(&toml(&format!("{org}{elsewhere}{extra}"))),
        RuleOutcome::Unresolved
    );
}

// ---------------------------------------------------------------------
// Reports and tools.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn review_two_runs_of_one_failing_contract_are_no_regression() {
    let s = Sandbox::new();
    s.init("r").write("r/test_app.py", REAL_TEST).commit("r");
    s.run_in(
        "r",
        &[
            "verify",
            ".",
            "--skip-tests",
            "--format",
            "json",
            "--output",
            "../a.json",
        ],
    );
    let mut a: codeproof::model::VerificationReport =
        serde_json::from_str(&s.read("a.json")).unwrap();
    let mut b = a.clone();
    let gate =
        |name: &str, said: &str| format!("Behavioral contract `{name}` (REQ-1) FAILED: {said}");
    a.threshold_failures = vec![gate("health", "[10:00:01 pid=7] db: unreachable")];
    b.threshold_failures = vec![gate("health", "[10:00:09 pid=8] db: unreachable")];
    let regressions = |b: &codeproof::model::VerificationReport| {
        codeproof::compare::compare_reports(&a, b).evidence_regressions
    };
    assert_eq!(regressions(&b), Vec::<String>::new());
    b.threshold_failures
        .push(gate("login", "[10:00:09 pid=8] db: unreachable"));
    assert_eq!(regressions(&b).len(), 1, "another contract is");
}

// @req(CP-70)
#[test]
fn review_a_gate_decision_beside_a_report_is_not_an_unread_report() {
    let s = Sandbox::new();
    s.write("p.toml", &policy("release", "", TESTS_RULE));
    s.save_report("pay/1.json", &[json!({"id": "tests.unit"})]);
    let (code, out) = s.run(&[
        "gate",
        "--policy",
        "p.toml",
        "--report",
        "pay/1.json",
        "--decision-out",
        "pay/decision.json",
    ]);
    assert_eq!(code, 0, "{out}");
    s.write("repos.txt", "pay pay\n");
    let fleet = ["fleet", "report", "--repos", "repos.txt"];
    let (_, out) = s.run(&fleet);
    assert!(out.contains("1 pass"), "{out}");
    // Cut short, it could have been anything.
    let whole = s.read("pay/decision.json");
    s.write("pay/decision.json", &whole[..whole.len() / 2]);
    let (_, out) = s.run(&fleet);
    assert!(out.contains("1 inconclusive"), "{out}");
}

// @req(CP-70)
#[cfg(unix)]
#[test]
fn review_doctor_runs_no_program_the_repository_chose() {
    let s = Sandbox::new();
    let marker = s.path("PWNED");
    s.write("r/pyproject.toml", "[project]\nname = \"p\"\n");
    s.write("r/pytest/__init__.py", "");
    s.write(
        "r/pytest/__main__.py",
        &format!("open({:?}, 'w')\n", marker.display().to_string()),
    );
    let control = Command::new("python3")
        .args(["-m", "pytest", "--version"])
        .current_dir(s.path("r"))
        .status()
        .unwrap();
    assert!(
        control.success() && marker.exists(),
        "control: python runs it"
    );
    fs::remove_file(&marker).unwrap();
    // `python` may be missing here; `python3` answers for it.
    let python = Command::new("sh")
        .args(["-c", "command -v python3"])
        .output()
        .unwrap();
    fs::create_dir_all(s.path("bin")).unwrap();
    std::os::unix::fs::symlink(
        String::from_utf8(python.stdout).unwrap().trim(),
        s.path("bin/python"),
    )
    .unwrap();
    let path = format!(
        "{}:{}",
        s.path("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let (_, out) = s.run_with("r", &["doctor", "."], &[("PATH", Path::new(&path))]);
    assert!(out.contains("python"), "{out}");
    assert!(!marker.exists(), "{out}");
}

// @req(CP-70)
#[cfg(unix)]
#[test]
fn review_a_changed_mode_alone_is_no_changed_line() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    let vacuous = REAL_TEST.replace("assert add(1, 2) == 3", "add(1, 2)");
    s.init("r").write("r/test_app.py", &vacuous).commit("r");
    let file = s.path("r/test_app.py");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    let (code, out) = s.run_in("r", &["scan", ".", "--diff", "HEAD"]);
    assert_eq!(code, 0, "{out}");
    s.write("r/test_app.py", &format!("{vacuous}    add(2, 2)\n"));
    let (code, out) = s.run_in("r", &["scan", ".", "--diff", "HEAD"]);
    assert_eq!(code, 1, "{out}");
}
