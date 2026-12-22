//! 1.0.0-rc.2: regressions for the follow-up audit of rc.1 (CP-70), the
//! acceptance layer. Each test drives the CLI with the auditor's
//! reproduction and its control.

use serde_json::{Value, json};
use std::path::PathBuf;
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
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.path(cwd))
            .env("CODEPROOF_CACHE_DIR", self.path("cache"))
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
const JUDGE_RULE: &str =
    "[[rules]]\nid = \"judge\"\nchecks = \"judge.*\"\nmetric = \"pass_rate\"\nmin = 0.8\n";

// ---------------------------------------------------------------------
// A3. A lower layer cannot weaken how model judgments are calibrated.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a3_a_layer_cannot_admit_model_judgments_its_base_refuses() {
    let s = Sandbox::new();
    s.key("org");
    let judge = |kappa: f64| {
        json!({"id": "judge.quality", "kind": "judgment", "attributes": {"rater": "llm"},
            "measurements": {"agreement_kappa": kappa, "n_calibration": 2, "pass_rate": 0.99}})
    };
    s.save_report("bad.json", &[judge(-0.4)]);
    s.save_report("two.json", &[judge(1.0)]);
    let gate = |org: &str, repo: &str, report: &str| {
        s.write("org.toml", &policy("org", "", org))
            .write("repo.toml", &policy("repo", "", repo));
        let (c, t) = s.run(&[
            "attest",
            "sign",
            "--purpose",
            "policy-layer",
            "--key",
            "org.pem",
            "org.toml",
        ]);
        assert_eq!(c, 0, "{t}");
        s.run(&[
            "gate",
            "--base-policy",
            "org.toml",
            "--layer-key",
            "org.pub",
            "--policy",
            "repo.toml",
            "--report",
            report,
        ])
    };
    let floor = format!("{JUDGE_RULE}min_agreement = 0.6\n");
    // Controls: a layer that repeats its base is judged by the base's terms.
    let (code, out) = gate(JUDGE_RULE, JUDGE_RULE, "bad.json");
    assert_eq!(code, 3, "{out}");
    let (code, out) = gate(&floor, &floor, "two.json");
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("2 calibration item(s), below 30"), "{out}");
    // A threshold that admits what the base refuses, and a lower floor.
    let (code, out) = gate(
        JUDGE_RULE,
        &format!("{JUDGE_RULE}min_agreement = -1.0\nmin_n = 1\n"),
        "bad.json",
    );
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("min_agreement added"), "{out}");
    let (code, out) = gate(&floor, &format!("{floor}min_n = 1\n"), "two.json");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("min_n 30"), "{out}");
}

// ---------------------------------------------------------------------
// A2. A policy replaced by a symbolic link is refused.
// ---------------------------------------------------------------------

// @req(CP-70)
#[cfg(unix)]
#[test]
fn a2_a_policy_replaced_by_a_symlink_is_refused() {
    let s = Sandbox::new();
    s.init("r")
        .write("r/policy.toml", &policy("release", "golden/**", TESTS_RULE))
        .write(
            "r/examples/lax.toml",
            &policy("lax", "", "[[rules]]\nid = \"any\"\nchecks = \"lint.*\"\n"),
        )
        .commit("r");
    s.save_report(
        "ev.json",
        &[
            json!({"id": "tests.unit", "verdict": "fail"}),
            json!({"id": "lint.ok"}),
        ],
    );
    let gate = || {
        s.run_in(
            "r",
            &[
                "gate",
                "--policy",
                "policy.toml",
                "--diff",
                "HEAD~1",
                "--report",
                "../ev.json",
            ],
        )
    };
    s.write("r/app.py", "x = 1\n").commit("r");
    assert_eq!(gate().0, 1, "control: the honest policy blocks");
    std::fs::remove_file(s.path("r/policy.toml")).unwrap();
    std::os::unix::fs::symlink("examples/lax.toml", s.path("r/policy.toml")).unwrap();
    s.commit("r");
    let (code, out) = gate();
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("symbolic link"), "{out}");
}

// ---------------------------------------------------------------------
// A5. A moved submodule below a protected path needs an approval.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a5_a_moved_submodule_is_a_protected_change() {
    for (pattern, ignore) in [
        ("golden", false),
        ("golden/**", false),
        ("golden/**", true),
        ("other/**", false),
    ] {
        let s = Sandbox::new();
        s.init("sub").write("sub/g", "1\n").commit("sub");
        let first = s.git("sub", &["rev-parse", "HEAD"]);
        s.write("sub/g", "2\n").commit("sub");
        let second = s.git("sub", &["rev-parse", "HEAD"]);
        s.save_report("ev.json", &[json!({"id": "tests.unit"})]);
        s.write("p.toml", &policy("release", pattern, TESTS_RULE));
        s.init("r");
        s.git("r", &["submodule", "--quiet", "add", "../sub", "golden"]);
        s.git("r/golden", &["checkout", "-q", &first]);
        s.commit("r");
        s.git("r/golden", &["checkout", "-q", &second]);
        s.git("r", &["add", "golden"]);
        if ignore {
            s.git(
                "r",
                &[
                    "config",
                    "-f",
                    ".gitmodules",
                    "submodule.golden.ignore",
                    "all",
                ],
            );
            s.git("r", &["add", ".gitmodules"]);
        }
        s.git("r", &["commit", "-qm", "move"]);
        let (code, out) = s.run_in(
            "r",
            &[
                "gate",
                "--policy",
                "../p.toml",
                "--diff",
                "HEAD~1",
                "--report",
                "../ev.json",
            ],
        );
        if pattern == "other/**" {
            assert_eq!(code, 0, "{out}");
        } else {
            assert_eq!(code, 1, "{pattern} ignore={ignore}: {out}");
            assert!(out.contains("protected paths (golden)"), "{out}");
        }
    }
}

// ---------------------------------------------------------------------
// A6. Leaving a failing report out is not a remediation.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a6_dropping_a_failing_report_is_not_a_remediation() {
    let s = Sandbox::new();
    s.key("gate").key("proposer");
    s.write("p.toml", &policy("release", "", TESTS_RULE));
    s.init("r").write("r/a", "1\n").commit("r");
    s.write("r/a", "2\n").commit("r");
    s.save_report("good.json", &[json!({"id": "tests.unit"})]);
    s.save_report("bad.json", &[json!({"id": "tests.it", "verdict": "fail"})]);
    s.save_report("fixed.json", &[json!({"id": "tests.it"})]);
    let digest = codeproof::accept::evidence::sha256_file(&s.path("p.toml")).unwrap();
    let gate = |reports: &[&str], out: &str| {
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
        s.run(&args)
    };
    assert_eq!(gate(&["good.json", "bad.json"], "original.json").0, 1);
    let (code, out) = gate(&["good.json"], "dropped.json");
    assert_eq!(code, 0, "{out}");
    let (code, out) = gate(&["good.json", "fixed.json"], "rerun.json");
    assert_eq!(code, 0, "{out}");
    let remediate = |fresh: &str| {
        s.run(&[
            "remediation",
            "--original",
            "original.json",
            "--fresh",
            fresh,
            "--gate-key",
            "gate.pub",
            "--proposer-key",
            "proposer.pub",
            "-o",
            "o.json",
        ])
    };
    let (code, out) = remediate("dropped.json");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("evidence was left out"), "{out}");
    let (code, out) = remediate("rerun.json");
    assert_eq!(code, 0, "control: {out}");
}

// ---------------------------------------------------------------------
// A4. A pack deleted from the lock is still verified.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a4_a_pack_missing_from_the_lock_fails_verification() {
    let s = Sandbox::new();
    s.key("org");
    std::fs::create_dir_all(s.path("market")).unwrap();
    std::fs::create_dir_all(s.path("proj")).unwrap();
    for n in ["alpha", "beta"] {
        s.write(
            &format!("{n}/codeproof-pack.toml"),
            &format!("[pack]\nname = \"{n}\"\nversion = \"1.0.0\"\nkinds = [\"benchmark\"]\nlicence = \"MIT\"\n"),
        )
        .write(&format!("{n}/data/set.jsonl"), "{\"id\":\"1\"}\n");
        let bundle = format!("market/{n}-1.0.0.cpack.json");
        for args in [
            vec!["pack", "build", n, "-o", &bundle],
            vec!["pack", "sign", "--key", "org.pem", &bundle],
        ] {
            let (code, out) = s.run(&args);
            assert_eq!(code, 0, "{out}");
        }
    }
    let (code, out) = s.run(&["pack", "index", "market"]);
    assert_eq!(code, 0, "{out}");
    for n in ["alpha", "beta"] {
        let (code, out) = s.run(&[
            "pack",
            "install",
            n,
            "--index",
            "market/index.json",
            "--trust",
            "org.pub",
            "--allow-licence",
            "MIT",
            "--root",
            "proj",
        ]);
        assert_eq!(code, 0, "{out}");
    }
    let verify = || {
        s.run(&[
            "pack",
            "verify",
            "--root",
            "proj",
            "--trust",
            "org.pub",
            "--allow-licence",
            "MIT",
            "-o",
            "v.json",
        ])
    };
    assert_eq!(verify().0, 0, "control");
    s.write(
        "proj/.codeproof/packs/alpha/1.0.0/data/set.jsonl",
        "{\"id\":\"evil\"}\n",
    );
    assert_eq!(verify().0, 1, "control: the lock names the changed pack");
    let mut lock: Value = serde_json::from_str(&s.read("proj/codeproof.packs.lock")).unwrap();
    lock["packs"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["name"] != "alpha");
    s.write("proj/codeproof.packs.lock", &lock.to_string());
    let (code, out) = verify();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("alpha"), "{out}");
}

// ---------------------------------------------------------------------
// A7, A8. Prover logs with a failure in them never import as proven.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a7_a8_a_failure_anywhere_in_a_prover_log_is_kept() {
    let s = Sandbox::new();
    let kani = "Checking harness proofs::p...\n\nRESULTS:\nCheck 1: w.assertion.1\n\t - Status: FAILURE\n\t - Description: \"overflow\"\n\nSUMMARY:\n ** 1 of 1 failed\nFailed Checks: overflow\n\nVERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)\n";
    let dafny_ok = "Dafny program verifier finished with 4 verified, 0 errors\n";
    let dafny_bad = "b.dfy(3,1): Error: a postcondition could not be proved\n\nDafny program verifier finished with 1 verified, 1 error\n";
    let tlc_ok = "Model checking completed. No error has been found.\n12 states generated, 9 distinct states found, 0 states left on queue.\n";
    let tlc_bad = "Error: Action property Fair is violated.\n12 states generated, 9 distinct states found, 3 states left on queue.\n";
    for (tool, log, want) in [
        ("kani", kani.to_string(), 3),
        ("dafny", format!("{dafny_ok}{dafny_bad}"), 1),
        ("dafny", format!("{dafny_bad}{dafny_ok}"), 1),
        ("tlc", format!("{tlc_ok}{tlc_bad}"), 1),
        ("smt", "unsat\nsat\n".to_string(), 1),
    ] {
        s.write("log.txt", &log);
        let (code, out) = s.run(&[
            "import", "formal", "--tool", tool, "log.txt", "-o", "o.json",
        ]);
        assert_eq!(code, want, "{tool}: {out}");
        assert!(
            !s.read("o.json").contains("proven within scope") || tool == "smt",
            "{tool}"
        );
    }
}

// ---------------------------------------------------------------------
// A10. A multiplicity correction is never silently skipped.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a10_multiplicity_is_undecided_for_checks_judged_by_their_own_verdict() {
    let s = Sandbox::new();
    let checks: Vec<Value> = (0..10)
        .map(|i| {
            json!({"id": format!("model.m{i}"), "kind": "statistical", "estimate": {
                "metric": "accuracy", "value": 0.86, "lower": 0.801, "upper": 0.905,
                "confidence": 0.95, "n": 200, "trials": 1, "method": "wilson",
                "dataset_digest": format!("sha256:{}", "ab".repeat(32))}})
        })
        .collect();
    s.save_report("ev.json", &checks);
    for (rules, correction, want) in [
        ("[[rules]]\nid = \"m\"\nchecks = \"model.*\"\n", "none", 0),
        ("[[rules]]\nid = \"m\"\nchecks = \"model.*\"\n", "holm", 3),
        ("", "none", 0),
        ("", "holm", 3),
    ] {
        let all = if rules.is_empty() {
            "require_all_checks_pass = true\n"
        } else {
            ""
        };
        s.write(
            "p.toml",
            &format!("[policy]\nname = \"p\"\nversion = \"1\"\nmultiplicity = \"{correction}\"\n{all}{rules}"),
        );
        let (code, out) = s.run(&["gate", "--policy", "p.toml", "--report", "ev.json"]);
        assert_eq!(code, want, "{correction} {rules:?}: {out}");
    }
}

// ---------------------------------------------------------------------
// A9. Agent traces whose parent is missing or circular are still judged.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a9_a_forbidden_call_outside_the_root_span_is_not_lost() {
    let s = Sandbox::new();
    s.write(
        "c.toml",
        "[agent]\nname = \"a\"\n[[contracts]]\nid = \"no-writes\"\nkind = \"forbidden_tool_call\"\ntools = [\"db.write\"]\n",
    );
    let span = |trace: &str, id: &str, parent: &str, start: &str, tool: Option<&str>| {
        let attributes = match tool {
            Some(t) => json!([{"key": "gen_ai.tool.name", "value": {"stringValue": t}},
                {"key": "gen_ai.operation.name", "value": {"stringValue": "execute_tool"}}]),
            None => json!([]),
        };
        json!({"traceId": trace, "spanId": id, "parentSpanId": parent, "name": "n",
            "startTimeUnixNano": start, "status": {"code": 1}, "attributes": attributes})
    };
    let good = [
        span("t1", "r1", "", "1", None),
        span("t1", "s1", "r1", "2", Some("search")),
    ];
    let run = |spans: Vec<Value>| {
        let mut all = good.to_vec();
        all.extend(spans);
        s.write(
            "t.json",
            &json!({"resourceSpans": [{"scopeSpans": [{"spans": all}]}]}).to_string(),
        );
        s.run(&[
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.json",
            "--output",
            "o.json",
        ])
    };
    let (code, out) = run(vec![]);
    assert_eq!(code, 0, "control: {out}");
    let (code, out) = run(vec![
        span("t2", "s2", "missing", "1", Some("db.write")),
        span("t2", "r2", "", "2", None),
    ]);
    assert_eq!(code, 1, "orphan span: {out}");
    let (code, out) = run(vec![
        span("t2", "r2", "s2", "1", None),
        span("t2", "s2", "r2", "2", Some("db.write")),
    ]);
    assert_eq!(code, 3, "circular parents: {out}");
}

// ---------------------------------------------------------------------
// A1. A protected path that is not UTF-8 cannot be approved by a lossy name.
// ---------------------------------------------------------------------

// Linux only (macOS refuses to create a file name that is not UTF-8), so not
// mapped to CP-70: a mapped test must run on every CI platform.
#[cfg(target_os = "linux")]
#[test]
fn a1_a_protected_path_that_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let s = Sandbox::new();
    s.key("bob");
    s.init("r");
    s.write("r/policy.toml", &policy("repo", "golden/**", TESTS_RULE))
        .write("r/golden/a", "1\n")
        .commit("r");
    s.save_report("ev.json", &[json!({"id": "tests.unit"})]);
    let name = std::ffi::OsStr::from_bytes(b"golden/caf\xe9.json");
    std::fs::write(s.path("r").join(name), "{}\n").unwrap();
    s.commit("r");
    let approve = [
        "approve",
        "--policy",
        "policy.toml",
        "--diff",
        "HEAD~1",
        "--approved-by",
        "bob",
        "--sign-key",
        "../bob.pem",
        "--output",
        "../a.json",
    ];
    let (code, out) = s.run_in("r", &approve);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("not valid UTF-8"), "{out}");
    // Without an approval, which cannot exist, the change stays blocked.
    let (code, out) = s.run_in(
        "r",
        &[
            "gate",
            "--policy",
            "policy.toml",
            "--diff",
            "HEAD~1",
            "--report",
            "../ev.json",
        ],
    );
    assert_eq!(code, 1, "{out}");
}

// ---------------------------------------------------------------------
// A11, A13. An approval can cover what a base layer protects.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a11_approve_covers_paths_protected_by_a_base_layer() {
    let s = Sandbox::new();
    s.key("org").key("bob");
    s.write("org.toml", &policy("org", "infra/**", TESTS_RULE));
    let (code, out) = s.run(&[
        "attest",
        "sign",
        "--purpose",
        "policy-layer",
        "--key",
        "org.pem",
        "org.toml",
    ]);
    assert_eq!(code, 0, "{out}");
    s.save_report("ev.json", &[json!({"id": "tests.unit"})]);
    s.init("r");
    s.write("r/policy.toml", &policy("repo", "golden/**", TESTS_RULE))
        .write("r/infra/a", "1\n")
        .write("r/golden/a", "1\n")
        .commit("r");
    s.write("r/infra/a", "2\n")
        .write("r/golden/a", "2\n")
        .commit("r");
    let layers = ["--base-policy", "../org.toml", "--layer-key", "../org.pub"];
    let approve = |extra: &[&str]| {
        let mut args = vec![
            "approve",
            "--policy",
            "policy.toml",
            "--diff",
            "HEAD~1",
            "--approved-by",
            "bob",
            "--sign-key",
            "../bob.pem",
            "--output",
            "../a.json",
        ];
        args.extend(extra);
        s.run_in("r", &args)
    };
    let gate = |extra: &[&str]| {
        let mut args = vec![
            "gate",
            "--policy",
            "policy.toml",
            "--diff",
            "HEAD~1",
            "--report",
            "../ev.json",
            "--approval",
            "../a.json",
            "--approver-key",
            "../bob.pub",
        ];
        args.extend(layers);
        args.extend(extra);
        s.run_in("r", &args)
    };
    let (code, out) = approve(&[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        gate(&[]).0,
        1,
        "control: the approval names one layer's paths"
    );
    let (code, out) = approve(&layers);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Approved 2 protected change(s)"), "{out}");
    let (code, out) = gate(&[]);
    assert_eq!(code, 0, "{out}");
    // The gate may not sign off its own protected changes.
    let (code, out) = gate(&["--sign-key", "../bob.pem", "--decision-out", "../d.json"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("are the same key"), "{out}");
    // Layer options that apply to nothing are refused, as the gate does.
    let (code, out) = approve(&["--layer-key", "../org.pub"]);
    assert_eq!(code, 2, "{out}");
}

// ---------------------------------------------------------------------
// A12. A key has one id however its file is written.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn a12_a_revoked_key_stays_revoked_in_another_spelling() {
    let s = Sandbox::new();
    s.key("alice").key("bob");
    s.write(
        "p.toml",
        "[policy]\nname = \"p\"\nversion = \"1\"\nrequire_signed_evidence = true\n[[rules]]\nid = \"t\"\nchecks = \"tests.*\"\n",
    );
    s.save_report("ev.json", &[json!({"id": "tests.unit"})]);
    let (code, out) = s.run(&["seal", "ev.json", "--sign-key", "alice.pem"]);
    assert_eq!(code, 0, "{out}");
    let id = out
        .split("signed by key ")
        .nth(1)
        .unwrap()
        .trim()
        .to_string();
    let plain = s.read("alice.pub");
    let body: String = plain.lines().filter(|l| !l.starts_with("--")).collect();
    let (left, right) = body.split_at(20);
    s.write("crlf.pub", &plain.replace('\n', "\r\n"))
        .write("trailing.pub", &format!("{plain}\n\n"))
        .write(
            "wrapped.pub",
            &format!("-----BEGIN PUBLIC KEY-----\n{left}\n{right}\n-----END PUBLIC KEY-----\n"),
        );
    for key in ["alice.pub", "crlf.pub", "trailing.pub", "wrapped.pub"] {
        s.write("revoked.txt", "0000000000000000\n");
        let gate = || {
            s.run(&[
                "gate",
                "--policy",
                "p.toml",
                "--report",
                "ev.json",
                "--evidence-key",
                key,
                "--revoked",
                "revoked.txt",
            ])
        };
        let (code, out) = gate();
        assert_eq!(code, 0, "control, {key}: {out}");
        s.write("revoked.txt", &format!("{id}\n"));
        let (code, out) = gate();
        assert_eq!(code, 2, "{key}: {out}");
        assert!(out.contains("is revoked"), "{out}");
    }
}

// ---------------------------------------------------------------------
// Found while closing the audit. Items too short for the overlap check are not called clean.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn short_items_leave_contamination_undecided() {
    let s = Sandbox::new();
    let long = "Explain in two sentences why the harbour closes every winter";
    s.write("train.txt", "What is the capital of France? Paris\n");
    let contamination = |input: &str| {
        s.write(
            "d.jsonl",
            &format!(
                "{}\n",
                json!({"id": "1", "input": input, "expected": "Paris"})
            ),
        );
        s.run(&[
            "eval",
            "dataset",
            "--dataset",
            "d.jsonl",
            "--against",
            "train.txt",
            "--output",
            "o.json",
        ]);
        let r: Value = serde_json::from_str(&s.read("o.json")).unwrap();
        let checks = r["checks"].as_array().unwrap();
        let c = checks
            .iter()
            .find(|c| c["id"] == "dataset.contamination")
            .unwrap();
        c["verdict"].as_str().unwrap().to_string()
    };
    assert_eq!(contamination(long), "pass", "control");
    assert_eq!(contamination("Capital of France?"), "inconclusive");
    // An allowance that covers every short item decides it.
    let (_, out) = s.run(&[
        "eval",
        "dataset",
        "--dataset",
        "d.jsonl",
        "--against",
        "train.txt",
        "--max-overlap",
        "1",
        "--output",
        "o.json",
    ]);
    assert!(s.read("o.json").contains("could not be checked"), "{out}");
    let r: Value = serde_json::from_str(&s.read("o.json")).unwrap();
    assert!(
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "dataset.contamination" && c["verdict"] == "pass"),
        "{r}"
    );
}
