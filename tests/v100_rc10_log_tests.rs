//! v1.0.0-rc.10: a record that leaves CodeProof is about the commit that was
//! judged, a witness and a log say what they hold, and a number is the one
//! that its text claims (CP-76, area B of the 1.0.0-rc.9 audit). Every
//! refusal is checked beside a control.

use codeproof::accept::evidence::{CheckVerdict, sha256_hex};
use codeproof::accept::gate::Decision;
use codeproof::accept::{fleet, stats, translog};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// With the repository `repo`: a base, and a change X that was judged.
    fn repository() -> (Self, String, String) {
        let d = Self::new();
        d.write("repo/ci/check.sh", "exit 1\n")
            .write("repo/a.txt", "1\n");
        d.git("repo", &["init", "-q", "-b", "main"]);
        let base = d.commit("repo");
        d.write("repo/a.txt", "2\n");
        let x = d.commit("repo");
        d.write("p.toml", POLICY).write("changed", "a.txt\n");
        (d, base, x)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn json(&self, rel: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path(rel)).unwrap()).unwrap()
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
        out
    }

    fn git(&self, dir: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.path(dir))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(&self, dir: &str) -> String {
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-qm", "c"]);
        self.git(dir, &["rev-parse", "HEAD"])
    }

    /// An accepting decision about `reports`, `changed` as the arguments say.
    fn gate(&self, out: &str, reports: &[Value], changed: &[&str]) {
        let pin = format!("sha256:{}", sha256_hex(POLICY.as_bytes()));
        let mut args = vec!["gate", "--policy", "p.toml", "--policy-digest", &pin];
        args.extend(["--repo", "repo", "--decision-out", out]);
        args.extend(changed);
        let names: Vec<String> = (0..reports.len()).map(|i| format!("r{i}.json")).collect();
        for (n, r) in names.iter().zip(reports) {
            self.write(n, r.to_string());
            args.extend(["--report", n]);
        }
        self.ok(&args);
    }

    /// The status, the bound commit and the limitations of an export.
    fn export(&self, from: &[&str], repo: Option<&str>) -> (String, Option<String>, String) {
        let mut args = vec!["export", "intelos", "--subject", "s", "--output", "e.json"];
        args.extend(from);
        args.extend(repo.iter().flat_map(|r| ["--repo", r]));
        self.ok(&args);
        let e = self.json("e.json");
        let commit = e["detail"]["binds"]["git"]["commit"].as_str();
        (
            e["status"].as_str().unwrap().into(),
            commit.map(String::from),
            e["detail"]["limitations"].to_string(),
        )
    }
}

const POLICY: &str = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n[protect]\npaths = [\"ci/**\"]\n";
const KEY: &str = "codeproof-ed25519";

fn report(kind: &str, version: Option<&str>, verdict: &str, at: &str) -> Value {
    let c = json!({"id": "m.a", "title": "t", "kind": "observed", "verdict": verdict});
    let mut r = json!({"schema_version": "1.0", "tool_version": "x", "generated_at": at,
        "subject": {"kind": kind, "name": "s"}, "verdict": verdict, "checks": [c]});
    if let Some(v) = version {
        r["subject"]["version"] = json!(v);
    }
    r
}

fn passing(kind: &str, version: Option<&str>) -> Value {
    report(kind, version, "pass", "2026-12-22T00:00:00Z")
}

// Only the versions of software counted as commits. A decision about a model
// or an agent, or one with a list of changed files, was a pass for whatever
// commit was checked out when it was exported: also for one that changed a
// protected file, which the gate had never seen.
// @req(CP-76)
#[test]
fn a_decision_is_exported_for_the_commit_that_was_judged() {
    let (d, base, x) = Dir::repository();
    let plan = |mut r: Value| {
        r["sources"] = json!([{"kind": "terraform-plan", "path": "plan.json", "digest": "x"}]);
        r
    };
    let diff = ["--diff", base.as_str()];
    let list = ["--changed-files", "changed"];
    let foreign = "ab".repeat(20);
    let mut decisions = Vec::new();
    for (case, reports, unnamed) in [
        ("model", vec![passing("model", Some("v1"))], false),
        // A model's version is no commit of the repository.
        ("odd model", vec![passing("model", Some(&foreign))], false),
        ("agent", vec![passing("agent", None)], false),
        ("dataset", vec![passing("dataset", None)], false),
        ("software", vec![passing("software", Some(&x))], false),
        ("a version", vec![passing("software", Some("1.2"))], true),
        ("no version", vec![passing("software", None)], true),
        ("a plan", vec![plan(passing("infrastructure", None))], true),
        (
            "mixed",
            vec![passing("model", None), passing("software", Some(&x))],
            false,
        ),
    ] {
        for (how, changed) in [("diff", &diff), ("list", &list)] {
            let out = format!("{case} {how}.json");
            d.gate(&out, &reports, changed);
            let p = &d.json(&out)["protection"];
            assert_eq!(p["changed_paths_head"], *x, "{out}: {p}");
            assert_eq!(p["changed_paths_base"].is_null(), how == "list", "{p}");
            decisions.push((out, unnamed));
        }
    }
    // The API records it as well, when it is told where the repository is.
    let params = json!({"policy": d.path("p.toml"), "reports": [d.path("r0.json")], "changed_paths": ["a.txt"],
        "policy_digest": format!("sha256:{}", sha256_hex(POLICY.as_bytes())), "repo_root": d.path("repo")});
    let req = json!({"id": 1, "method": "gate", "params": params});
    let r = codeproof::api::handle(&serde_json::from_value(req).unwrap(), &Default::default());
    let r = serde_json::to_value(&r).unwrap();
    d.write("api.json", r["result"].to_string());
    decisions.push(("api.json".into(), false));

    let unknown = "no commit is recorded";
    for (file, unnamed) in &decisions {
        let from = ["--decision", file.as_str()];
        let (status, commit, limits) = d.export(&from, Some("repo"));
        assert_eq!((&*status, commit.as_ref()), ("pass", Some(&x)), "{file}");
        assert!(!limits.contains(unknown), "{file}: {limits}");
        // The commit bound is not that of the evidence, and that is said
        // without calling it the one of the export.
        let said = limits.contains("binds.git names the one that the gate had checked out");
        assert_eq!(said, *unnamed, "{file}: {limits}");
        assert!(!limits.contains("when it was exported"), "{file}: {limits}");
        // Without a repository nothing is bound, and nothing is compared.
        let (status, commit, limits) = d.export(&from, None);
        assert_eq!((&*status, commit), ("pass", None), "{file}");
        assert!(limits.contains("no --repo"), "{file}: {limits}");
    }

    // Y changes what is protected. On a branch, detached, in a clone without
    // history, and in a repository that has nothing to do with it.
    d.write("repo/ci/check.sh", "exit 0\n");
    d.commit("repo");
    d.git("repo", &["branch", "later"]);
    let url = format!("file://{}", d.path("repo").display());
    d.git(".", &["clone", "-q", "--depth", "1", &url, "shallow"]);
    d.git(".", &["clone", "-q", &url, "detached"]);
    d.git("detached", &["checkout", "-q", "--detach"]);
    d.write("other/z", "z\n");
    d.git("other", &["init", "-q"]);
    d.commit("other");
    for repo in ["repo", "shallow", "detached", "other"] {
        for (file, _) in &decisions {
            let (status, commit, limits) = d.export(&["--decision", file], Some(repo));
            assert_eq!(
                (&*status, commit.as_ref()),
                ("inconclusive", Some(&x)),
                "{file} in {repo}: {limits}"
            );
            assert!(limits.contains("export at the commit"), "{file}: {limits}");
        }
    }
    // Back at the commit, in the clone too, a pass is one again.
    d.git("detached", &["checkout", "-q", "--detach", &x]);
    for (file, _) in &decisions {
        let (status, ..) = d.export(&["--decision", file], Some("detached"));
        assert_eq!(status, "pass", "{file}");
    }
}

// The same where no commit is on record: the export bound the one of the day
// and did not say that nobody had judged it.
// @req(CP-76)
#[test]
fn an_export_says_when_no_commit_is_known() {
    let (d, _, x) = Dir::repository();
    d.gate(
        "list.json",
        &[passing("model", None)],
        &["--changed-files", "changed"],
    );
    // As a release up to 1.0.0-rc.9 wrote it.
    let raw = std::fs::read(d.path("list.json")).unwrap();
    let mut old: Decision = serde_json::from_slice(&raw).unwrap();
    assert!(old.protection.changed_paths_head.take().is_some());
    old.seal().unwrap();
    d.write("old.json", serde_json::to_string(&old).unwrap());
    let live = {
        let mut r = passing("infrastructure", None);
        r["sources"] = json!([{"kind": "kubernetes-live", "path": "dump.json", "digest": "x"}]);
        r
    };
    d.write("model.json", passing("model", Some("v1")).to_string())
        .write("agent.json", passing("agent", None).to_string())
        .write("live.json", live.to_string())
        .write("soft.json", passing("software", None).to_string())
        .write("at.json", passing("software", Some(&x)).to_string());
    d.write("repo/a.txt", "3\n");
    let y = d.commit("repo");
    let unknown = "no commit is recorded for what was judged";
    let unnamed = "names the one the repository was at when it was exported";
    for (from, status, commit, said) in [
        (["--decision", "old.json"], "pass", &y, unknown),
        // Not code: a model stays as good as it was when the code moves on.
        (["--from", "model.json"], "pass", &y, unknown),
        (["--from", "agent.json"], "pass", &y, unknown),
        (["--from", "live.json"], "pass", &y, unknown),
        (["--from", "soft.json"], "pass", &y, unnamed),
        (["--from", "at.json"], "inconclusive", &x, "for commit"),
    ] {
        let mut from = from.to_vec();
        from.extend(["--task", "t"]);
        let got = d.export(&from, Some("repo"));
        assert_eq!(
            (&*got.0, got.1.as_ref()),
            (status, Some(commit)),
            "{from:?}"
        );
        for other in [unknown, unnamed, "for commit"] {
            assert_eq!(got.2.contains(other), other == said, "{from:?}: {}", got.2);
        }
    }
}

// In a pull request the gate judges a merge that GitHub makes for the run.
// Exported at the head of the pull request it was a pass for that commit; now
// it is not, and the record says what to do.
// @req(CP-76)
#[test]
fn an_export_beside_a_merge_that_ci_made_says_what_to_do() {
    let (d, base, x) = Dir::repository();
    d.git("repo", &["checkout", "-q", "--detach", &base]);
    d.write("repo/b.txt", "1\n");
    let main = d.commit("repo");
    d.git("repo", &["merge", "-q", "--no-ff", "-m", "M", &x]);
    let merge = d.git("repo", &["rev-parse", "HEAD"]);
    let model = [passing("model", None)];
    d.gate("diff.json", &model, &["--diff", &main]);
    d.gate("list.json", &model, &["--changed-files", "changed"]);
    let advice = "pull_request.head.sha";
    for (at, want) in [
        (&merge, "pass"),
        (&x, "inconclusive"),
        (&main, "inconclusive"),
    ] {
        d.git("repo", &["checkout", "-q", "--detach", at]);
        for file in ["diff.json", "list.json"] {
            let (status, commit, limits) = d.export(&["--decision", file], Some("repo"));
            assert_eq!((&*status, commit.as_ref()), (want, Some(&merge)), "{file}");
            assert_eq!(limits.contains(advice), at != &merge, "{file}: {limits}");
        }
    }
}

// A remediation report about a model did not say which commit its fresh
// decision had judged.
// @req(CP-76)
#[test]
fn a_remediation_is_exported_for_the_commit_of_its_fresh_decision() {
    let (d, base, x) = Dir::repository();
    let pin = format!("sha256:{}", sha256_hex(POLICY.as_bytes()));
    for k in ["gate", "prop"] {
        d.ok(&["keygen", "--out-dir", k]);
    }
    let private = format!("gate/{KEY}.pem");
    for (n, verdict, want) in [("o", "fail", 1), ("f", "pass", 0)] {
        // The fresh one is newer.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let at = format!("2026-12-22T0{}:00:00Z", 1 - want);
        let r = report("model", Some("v1"), verdict, &at);
        let (file, out) = (format!("{n}.json"), format!("d{n}.json"));
        d.write(&file, r.to_string());
        let args = ["gate", "--policy", "p.toml", "--policy-digest", &pin];
        let rest = ["--repo", "repo", "--diff", &base, "--sign-key", &private];
        let files = ["--report", &file, "--decision-out", &out];
        let (code, said) = d.run(&[&args[..], &rest, &files].concat());
        assert_eq!(code, want, "{said}");
    }
    let (gate, prop) = (format!("gate/{KEY}.pub.pem"), format!("prop/{KEY}.pub.pem"));
    let args = ["remediation", "--original", "do.json", "--fresh", "df.json"];
    let rest = ["--gate-key", &gate, "--proposer-key", &prop];
    let to = ["--repo", "repo", "--output", "rem.json"];
    d.ok(&[&args[..], &rest, &to].concat());
    let from = ["--from", "rem.json", "--task", "t"];
    assert_eq!(d.export(&from, Some("repo")).0, "pass");
    d.write("repo/a.txt", "3\n");
    d.commit("repo");
    let (status, commit, limits) = d.export(&from, Some("repo"));
    assert_eq!((&*status, commit), ("inconclusive", Some(x)), "{limits}");
    assert_eq!(d.export(&from, None).0, "pass");
}

// Judge reports up to 1.0.0-rc.8 have the digests of two files of labels and
// no path. Both were taken for one file with different contents, and a valid
// pass was exported as inconclusive.
// @req(CP-76)
#[test]
fn files_without_a_path_are_not_one_file() {
    let (d, base, _) = Dir::repository();
    let digest = |c: char| format!("sha256:{}", String::from(c).repeat(64));
    let labels = |a: &str, b: &str| {
        let mut r = passing("model", None);
        r["sources"] = json!([{"kind": "judge-labels", "path": a, "digest": digest('a')},
            {"kind": "human-labels", "path": b, "digest": digest('b')}]);
        r
    };
    d.write("labels", "x");
    let not_bound = "2 judged file(s) are not bound";
    for (a, b, status, said) in [
        ("", "", "pass", not_bound),
        (" ", "", "pass", not_bound),
        ("one", "two", "pass", ""),
        // One file that did have different contents.
        ("labels", "labels", "inconclusive", "different contents"),
    ] {
        let r = labels(a, b);
        d.gate("d.json", &[r.clone(), r.clone()], &["--diff", &base]);
        d.write("r.json", r.to_string());
        for from in [["--decision", "d.json"], ["--from", "r.json"]] {
            let args = [&from[..], &["--task", "t"]].concat();
            let (got, _, limits) = d.export(&args, Some("repo"));
            assert_eq!(got, status, "{from:?} {a:?} {b:?}: {limits}");
            let said = if from[0] == "--decision" {
                said.replace('2', "4")
            } else {
                said.to_string()
            };
            assert!(limits.contains(&said), "{from:?}: {limits}");
            let conflict = limits.contains("different contents");
            assert_eq!(conflict, status != "pass", "{from:?}: {limits}");
        }
    }
}

// Whether a witness key was valid when it signed was looked up at the first
// signature in the file under its id, and another one then verified. Nobody
// signs that list, so whoever can edit the file chose the time.
// @req(CP-76)
#[test]
fn a_witness_counts_by_the_time_that_it_signed() {
    let d = Dir::new();
    for k in ["log", "wit"] {
        d.ok(&["keygen", "--out-dir", k]);
    }
    let [log, wit] =
        ["log", "wit"].map(|k| (format!("{k}/{KEY}.pem"), format!("{k}/{KEY}.pub.pem")));
    d.write("r.json", "{\"n\":1}");
    d.ok(&["audit", "append", "a.jsonl", "--kind", "policy", "r.json"]);
    d.ok(&[
        "audit",
        "checkpoint",
        "a.jsonl",
        "--sign-key",
        &log.0,
        "-o",
        "cp.json",
    ]);
    let args = ["audit", "cosign", "a.jsonl", "--checkpoint", "cp.json"];
    d.ok(&[&args[..], &["--sign-key", &wit.0, "-o", "cp.json"]].concat());
    let cp = d.json("cp.json");
    let signed = cp["witnesses"][0].clone();
    let forged = |at: &str, zero: bool| {
        let mut w = signed.clone();
        w["signed_at"] = json!(at);
        if zero {
            w["signature_hex"] = json!("00".repeat(64));
        }
        w
    };
    let upper = {
        let mut w = forged("2024-06-01T00:00:00Z", false);
        w["key_id"] = json!(w["key_id"].as_str().unwrap().to_uppercase());
        w
    };
    let verify = |witnesses: Value, until: &str| {
        let mut c = cp.clone();
        c["witnesses"] = witnesses;
        let ring = format!(
            "[[key]]\npublic_key = \"{}\"\nroles = [\"log\"]\n[[key]]\npublic_key = \"{}\"\nroles = [\"witness\"]\nnot_before = \"2020-01-01T00:00:00Z\"\nnot_after = \"{until}\"\n",
            log.1, wit.1
        );
        d.write("c.json", c.to_string()).write("keys.toml", ring);
        let args = ["audit", "verify-log", "a.jsonl", "--checkpoint", "c.json"];
        let keys = ["--key", &log.1, "--witness-key", &wit.1];
        let rest = ["--witnesses", "1", "--keyring", "keys.toml"];
        d.run(&[&args[..], &keys, &rest].concat())
    };
    let (early, late) = ("2010-01-01T00:00:00Z", "2024-06-01T00:00:00Z");
    let (past, open) = ("2025-01-01T00:00:00Z", "2100-01-01T00:00:00Z");
    for (case, witnesses, until, want) in [
        ("within its time", json!([signed]), open, 0),
        ("after its time", json!([signed]), past, 1),
        (
            "another time first",
            json!([forged(late, false), signed]),
            past,
            1,
        ),
        (
            "no signature first",
            json!([forged(late, true), signed]),
            past,
            1,
        ),
        ("in capitals first", json!([upper, signed]), past, 1),
        (
            "another time last",
            json!([signed, forged(late, false)]),
            past,
            1,
        ),
        ("only another time", json!([forged(late, false)]), open, 1),
        // The reverse: rubbish before a valid one took its place.
        (
            "too early first",
            json!([forged(early, false), signed]),
            open,
            0,
        ),
        (
            "several",
            json!([forged(late, true), signed, forged(early, true)]),
            open,
            0,
        ),
    ] {
        let (code, out) = verify(witnesses, until);
        assert_eq!(code, want, "{case}: {out}");
        let said = out.contains("not counting witness");
        assert_eq!(
            said,
            until == past || case.contains("early") || case == "several",
            "{case}: {out}"
        );
    }
}

// `--key` without `--checkpoint` checked nothing, also when there was no such
// file, and the answer was VALID.
// @req(CP-76)
#[test]
fn a_key_that_would_check_nothing_is_refused() {
    let d = Dir::new();
    d.ok(&["keygen", "--out-dir", "log"]);
    let (private, public) = (format!("log/{KEY}.pem"), format!("log/{KEY}.pub.pem"));
    d.write("r.json", "{\"n\":1}");
    d.ok(&["audit", "append", "a.jsonl", "--kind", "policy", "r.json"]);
    d.ok(&[
        "audit",
        "checkpoint",
        "a.jsonl",
        "--sign-key",
        &private,
        "-o",
        "cp.json",
    ]);
    for (more, want) in [
        (vec![], 0),
        (vec!["--key", public.as_str()], 2),
        (vec!["--key", "nofile.pem"], 2),
        (vec!["--checkpoint", "cp.json"], 2),
        (vec!["--checkpoint", "cp.json", "--key", &public], 0),
    ] {
        let (code, out) = d.run(&[&["audit", "verify-log", "a.jsonl"], &more[..]].concat());
        assert_eq!(code, want, "{more:?}: {out}");
        assert!(want == 0 || !out.contains("VALID"), "{more:?}: {out}");
    }
}

// Two spellings of a key id in groups were not taken for one beside a list
// that was read, so that nobody was told that the key is still trusted.
// @req(CP-76)
#[test]
fn a_key_in_groups_is_seen_whatever_is_between_them() {
    let d = Dir::new();
    for (between, want) in [
        (":", 2),
        ("_", 2),
        ("/", 2),
        ("\n", 2),
        ("\t", 2),
        (" and ", 0),
    ] {
        let id = ["3095", "abbc", "efcd", "e69c"].join(between);
        for (kind, record) in [
            (
                "revocation",
                json!({"revoked_key_ids": ["aaaaaaaaaaaaaaaa"], "also": id}),
            ),
            ("policy", json!({"revoked": id})),
        ] {
            d.write("r.json", record.to_string());
            let (code, out) = d.run(&["audit", "append", "a.jsonl", "--kind", kind, "r.json"]);
            assert_eq!(code, want, "{kind} {id:?}: {out}");
        }
        // Dates and paths are none.
        d.write("r.json", json!({"revoked_key_ids": ["aaaaaaaaaaaaaaaa"], "by": "2026/12/22", "file": "docs/keys_old/a.md"}).to_string());
        d.ok(&[
            "audit",
            "append",
            "a.jsonl",
            "--kind",
            "revocation",
            "r.json",
        ]);
    }
}

/// `n` reports about `name`, each logged by a decision; their files are in
/// `name`'s directory.
fn logged(d: &Dir, dir: &str, name: &str, verdicts: &[&str]) {
    for (i, verdict) in verdicts.iter().enumerate() {
        let mut r = report(
            "software",
            None,
            verdict,
            &format!("2026-12-22T0{i}:00:00Z"),
        );
        r["subject"]["name"] = json!(name);
        let file = format!("{dir}/{name}{i}.json");
        d.write(&file, r.to_string());
        d.write("p.toml", POLICY);
        let args = ["gate", "--policy", "p.toml", "--report", &file];
        let (code, out) = d.run(&[&args[..], &["--log", "a.jsonl"]].concat());
        assert_eq!(code, i32::from(*verdict == "fail"), "{out}");
    }
}

// With the newest report gone, `fleet report --log` showed the pass before it
// as the latest, although the log names the one that is missing.
// @req(CP-76)
#[test]
fn a_fleet_report_names_what_the_log_has_and_the_directory_has_not() {
    let summary = |d: &Dir, repos: &str| {
        d.write("repos.txt", repos);
        let args = [
            "fleet",
            "report",
            "--repos",
            "repos.txt",
            "--log",
            "a.jsonl",
        ];
        let text = d.ok(&args);
        d.ok(&[&args[..], &["--format", "json", "--output", "f.json"]].concat());
        (d.json("f.json"), text)
    };
    let gone = "is in no directory of the list";
    for (case, remove, repos, want, named) in [
        ("all there", vec![], "app reps\n", "fail", false),
        (
            "the newest",
            vec!["reps/app2.json"],
            "app reps\n",
            "inconclusive",
            true,
        ),
        (
            "both newer ones",
            vec!["reps/app2.json", "reps/app1.json"],
            "app reps\n",
            "inconclusive",
            true,
        ),
        (
            "an older one",
            vec!["reps/app0.json"],
            "app reps\n",
            "fail",
            false,
        ),
        // The log is shared: what is missing is not about this repository.
        (
            "of another",
            vec!["lib/lib1.json"],
            "app reps\n",
            "fail",
            false,
        ),
        (
            "in the other",
            vec!["lib/lib1.json"],
            "lib lib\n",
            "inconclusive",
            true,
        ),
        // It is only filed elsewhere.
        ("moved", vec![], "lib lib\napp reps\n", "fail", false),
    ] {
        let d = Dir::new();
        logged(&d, "reps", "app", &["pass", "pass", "fail"]);
        logged(&d, "lib", "lib", &["pass", "pass"]);
        for file in remove {
            std::fs::remove_file(d.path(file)).unwrap();
        }
        let (f, text) = summary(&d, repos);
        assert_eq!(f["summary"][want], 1, "{case}: {f}");
        assert_eq!(text.contains(gone), named, "{case}: {text}");
        assert_eq!(f.to_string().contains(gone), named, "{case}: {f}");
    }
    // An older pass stays one when the last of all is there.
    let d = Dir::new();
    logged(&d, "reps", "app", &["fail", "pass"]);
    std::fs::remove_file(d.path("reps/app0.json")).unwrap();
    assert_eq!(summary(&d, "app reps\n").0["summary"]["pass"], 1);
}

// The missing reports of a long log are looked up once for all repositories.
// @req(CP-76)
#[test]
fn a_fleet_report_grows_with_the_log_and_not_with_its_square() {
    let time = |n: usize| {
        let d = Dir::new();
        logged(&d, "r0", "app", &["pass"]);
        let first = translog::read(&d.path("a.jsonl")).unwrap().remove(0).record;
        let mut decision: Decision = serde_json::from_str(&first).unwrap();
        std::fs::remove_file(d.path("a.jsonl")).unwrap();
        let mut repos = String::new();
        let mut evidence = Vec::new();
        for i in 0..n {
            repos.push_str(&format!("n{i} r0\n"));
            let mut e = decision.evidence[0].clone();
            e.digest = format!("sha256:{i:064x}");
            evidence.push(e);
        }
        decision.subjects = vec![decision.subjects[0].clone(); n];
        let here = std::mem::replace(&mut decision.evidence, evidence);
        let mut newer = decision.clone();
        decision.evidence = here;
        decision.subjects.truncate(1);
        for d2 in [&mut decision, &mut newer] {
            d2.seal().unwrap();
            let raw = serde_json::to_vec(d2).unwrap();
            translog::append(&d.path("a.jsonl"), "decision", &raw).unwrap();
        }
        d.write("repos.txt", repos);
        let opts = fleet::FleetOptions {
            log: Some(d.path("a.jsonl")),
            ..Default::default()
        };
        let start = std::time::Instant::now();
        let f = fleet::fleet_report_with(&d.path("repos.txt"), &opts).unwrap();
        assert_eq!(f.summary["inconclusive"], n);
        // One line for each, however many are missing.
        assert!(f.repositories.iter().all(|r| r.skipped.len() == 1));
        start.elapsed()
    };
    let (small, large) = (time(100), time(800));
    let most = small * 32 + std::time::Duration::from_millis(500);
    assert!(large < most, "{small:?} for 100, {large:?} for 800");
}

/// The Wilson interval of the share `p` of `n`, from what defines it: the
/// rates whose score test does not reject `p`.
fn wilson(p: f64, n: f64) -> (f64, f64) {
    let z2 = 1.959_963_984_540_054_f64.powi(2);
    let rejected = |rate: f64| (p - rate).powi(2) * n > z2 * rate * (1.0 - rate);
    let search = |mut outside: f64, mut inside: f64| {
        for _ in 0..200 {
            let mid = (outside + inside) / 2.0;
            if rejected(mid) {
                outside = mid;
            } else {
                inside = mid;
            }
        }
        inside
    };
    (search(0.0, p), search(1.0, p))
}

// The mean over several trials was rounded to whole items before the
// interval was computed: 92.5 of 100 became 93, whose lower bound passed a
// threshold that the measured share does not reach.
// @req(CP-76)
#[test]
fn the_interval_of_several_trials_is_that_of_the_measured_share() {
    let d = Dir::new();
    for (n, rights, min, want) in [
        (100, vec![92, 93], "0.86", 3),
        (100, vec![93, 93], "0.86", 0),
        (100, vec![92, 93], "0.856", 0),
        (20, vec![19, 20], "0.7", 0),
        (10, vec![9, 10, 10], "0.6", 0),
        // Down is as wrong: the upper bound would exclude what is possible.
        (100, vec![92, 93], "0.9588", 3),
        (100, vec![92, 93], "0.99", 1),
    ] {
        let rows = |f: &dyn Fn(usize) -> Value| -> String {
            (0..n).map(|i| format!("{}\n", f(i))).collect()
        };
        d.write(
            "ds.jsonl",
            rows(&|i| json!({"id": i.to_string(), "input": format!("q{i}"), "expected": "a"})),
        );
        let mut args = vec!["eval", "trials", "--model", "m", "--task", "t"];
        args.extend(["--dataset", "ds.jsonl", "--min-score", min]);
        args.extend(["--min-samples", "10", "--output", "o.json"]);
        let names: Vec<String> = (0..rights.len()).map(|t| format!("p{t}.jsonl")).collect();
        for (name, right) in names.iter().zip(&rights) {
            let answer = |i| if i < *right { "a" } else { "b" };
            d.write(
                name,
                rows(&|i| json!({"id": i.to_string(), "output": answer(i)})),
            );
            args.extend(["--predictions", name]);
        }
        let (code, out) = d.run(&args);
        assert_eq!(code, want, "{rights:?} of {n}, at least {min}: {out}");
        let e = d.json("o.json")["checks"][0]["estimate"].clone();
        let share = rights.iter().sum::<usize>() as f64 / (rights.len() * n) as f64;
        let (lo, hi) = wilson(share, n as f64);
        let bound = |k: &str| e[k].as_f64().unwrap();
        assert!((bound("value") - share).abs() < 1e-12, "{e}");
        assert!(bound("lower") <= lo + 1e-9, "{rights:?} of {n}: {lo} {e}");
        assert!(bound("upper") >= hi - 1e-9, "{rights:?} of {n}: {hi} {e}");
    }
    // The function itself, for whole items and others.
    for (p, n) in [
        (0.925, 100),
        (0.93, 100),
        (0.0, 7),
        (1.0, 7),
        (0.5, 1),
        (0.31, 13),
    ] {
        let (lo, hi) = stats::wilson_interval_of(p, n, 0.95);
        let (l, h) = wilson(p, n as f64);
        assert!(
            (lo - l).abs() < 1e-6 && (hi - h).abs() < 1e-6,
            "{p} of {n}: {lo} {hi}, {l} {h}"
        );
    }
    assert_eq!(stats::wilson_interval_of(0.5, 0, 0.95), (0.0, 1.0));
    assert!(stats::wilson_interval_of(f64::NAN, 9, 0.95).0.is_nan());
}

// The same rounding elsewhere: a share of whole items is counted, also one
// that a report rounded to four decimals, and any other is not.
// @req(CP-76)
#[test]
fn a_share_is_counted_only_if_it_is_one_of_whole_items() {
    for (value, n, want) in [
        (0.92, 100, Some(92)),
        (0.925, 100, None),
        (2.0 / 3.0, 3, Some(2)),
        (0.6667, 3, Some(2)),
        (0.6667, 3000, Some(2000)),
        (0.975, 20, None),
        (0.0, 5, Some(0)),
        (1.0, 5, Some(5)),
        (1.1, 10, None),
        (f64::NAN, 10, None),
        (0.5, 0, None),
    ] {
        assert_eq!(stats::whole_successes(value, n), want, "{value} of {n}");
    }
    // A corrected bound: exact for what was counted, else by its interval.
    let d = Dir::new();
    let policy = "[policy]\nname = \"p\"\nschema_version = \"2\"\nmultiplicity = \"holm\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\nmetric = \"accuracy\"\nmin = 0.8\n";
    d.write("p.toml", policy);
    for (value, method) in [(0.92, "exact-binomial"), (0.925, "interval-bound")] {
        let (lower, upper) = wilson(value, 100.0);
        let mut r = passing("model", None);
        r["checks"][0]["kind"] = json!("statistical");
        r["checks"][0]["estimate"] = json!({"metric": "accuracy", "value": value, "lower": lower, "upper": upper,
            "confidence": 0.95, "n": 100, "trials": 1, "method": "wilson", "dataset_digest": format!("sha256:{}", "a".repeat(64))});
        d.write("r.json", r.to_string());
        let args = ["gate", "--policy", "p.toml", "--report", "r.json"];
        let (code, out) = d.run(&[&args[..], &["--decision-out", "d.json"]].concat());
        assert_eq!(code, 0, "{out}");
        let a = &d.json("d.json")["rules"][0]["adjustments"][0];
        assert_eq!(a["p_method"], method, "{value}: {a}");
    }
}

// `eval sample-size --p 1` said that one item is enough for ±0.05. Now it is
// the smallest number that the sentence beside it is true for.
// @req(CP-76)
#[test]
fn a_sample_size_is_the_smallest_with_that_half_width() {
    let half = |p: f64, n: usize| {
        let (lo, hi) = wilson(p, n as f64);
        (hi - lo) / 2.0
    };
    for (p, margin, known) in [
        (1.0, 0.05, Some(35)),
        (0.0, 0.05, Some(35)),
        (0.999, 0.05, Some(36)),
        (0.99, 0.05, Some(43)),
        (0.95, 0.05, Some(83)),
        (0.5, 0.05, Some(381)),
        (0.9, 0.05, None),
        (0.99, 0.01, None),
        (0.5, 0.01, None),
        (0.3, 0.1, None),
        (0.5, 0.49, None),
    ] {
        let first = (1..).find(|n| half(p, *n) <= margin).unwrap();
        assert!(known.is_none_or(|k| k == first), "{p} ±{margin}: {first}");
        assert_eq!(
            stats::required_sample_size(p, margin, 0.95),
            first,
            "{p} ±{margin}"
        );
    }
    let out = Dir::new().ok(&["eval", "sample-size", "--p", "1", "--margin", "0.05"]);
    assert!(out.starts_with("35\n"), "{out}");
    assert!(out.contains("half-width of at most 0.05"), "{out}");
}

// A copy of a predictions file was a second trial, without a word. It may be
// the answer of a model without randomness as well, so it is no error.
// @req(CP-76)
#[test]
fn trials_that_are_the_same_are_named() {
    let d = Dir::new();
    let rows =
        |f: &dyn Fn(usize) -> Value| -> String { (0..40).map(|i| format!("{}\n", f(i))).collect() };
    d.write(
        "ds.jsonl",
        rows(&|i| json!({"id": i.to_string(), "input": format!("q{i}"), "expected": "a"})),
    );
    for (name, right) in [("p", 40), ("copy", 40), ("other", 39)] {
        let answer = |i| if i < right { "a" } else { "b" };
        d.write(
            &format!("{name}.jsonl"),
            rows(&|i| json!({"id": i.to_string(), "output": answer(i)})),
        );
    }
    std::fs::hard_link(d.path("p.jsonl"), d.path("hard.jsonl")).unwrap();
    for (second, code, said) in [
        ("copy.jsonl", 0, true),
        ("hard.jsonl", 0, true),
        ("other.jsonl", 0, false),
        ("p.jsonl", 2, false),
    ] {
        let _ = std::fs::remove_file(d.path("o.json"));
        let args = [
            "eval",
            "trials",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "ds.jsonl",
        ];
        let files = ["--predictions", "p.jsonl", "--predictions", second];
        let rest = [
            "--min-score",
            "0.8",
            "--min-samples",
            "10",
            "--output",
            "o.json",
        ];
        let (got, out) = d.run(&[&args[..], &files, &rest].concat());
        assert_eq!(got, code, "{second}: {out}");
        assert_eq!(out.contains("byte for byte"), said, "{second}: {out}");
        if code == 0 {
            let r = d.json("o.json");
            let limits = r["limitations"].to_string();
            assert_eq!(limits.contains("byte for byte"), said, "{second}: {limits}");
            assert_eq!(r["verdict"], json!(CheckVerdict::Pass), "{second}");
        }
    }
}

#[cfg(target_os = "linux")]
mod limited {
    use super::*;
    use std::os::unix::process::CommandExt;

    // A limit on the size of files, or a full disk, cut the name in the lock
    // file. With a part of a name it belonged to somebody unknown: this
    // writer waited for itself, and nobody could write to the log again.
    // @req(CP-76)
    #[test]
    fn a_lock_file_that_was_cut_locks_nobody_out() {
        for bytes in [0_u64, 1, 20, 40, 57, 90, 1024] {
            let d = Dir::new();
            d.write("r.json", format!("{{\"n\":\"{}\"}}", "9".repeat(2048)));
            let append = || {
                let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
                c.args(["audit", "append", "a.jsonl", "--kind", "policy", "r.json"])
                    .env("CODEPROOF_LOG_LOCK_WAIT_SECS", "2")
                    .current_dir(d.0.path());
                c
            };
            assert!(append().status().unwrap().success());
            let before = std::fs::read(d.path("a.jsonl")).unwrap();
            let mut c = append();
            // SAFETY: setrlimit may be called between fork and exec.
            unsafe {
                c.pre_exec(move || {
                    let l = libc::rlimit {
                        rlim_cur: bytes,
                        rlim_max: bytes,
                    };
                    match libc::setrlimit(libc::RLIMIT_FSIZE, &l) {
                        0 => Ok(()),
                        _ => Err(std::io::Error::last_os_error()),
                    }
                });
            }
            let o = c.output().unwrap();
            let said = String::from_utf8_lossy(&o.stderr).into_owned();
            assert_eq!(o.status.code(), Some(2), "{bytes}: {said}");
            assert!(!said.contains("locked by another"), "{bytes}: {said}");
            assert!(!d.path("a.jsonl.lock").exists(), "{bytes}: {said}");
            assert_eq!(std::fs::read(d.path("a.jsonl")).unwrap(), before, "{bytes}");
            assert!(append().status().unwrap().success(), "{bytes}");
        }
        // What somebody else wrote is theirs, also when it is short.
        for text in ["123", "123 host", "something else\n"] {
            let d = Dir::new();
            d.write("r.json", "{}").write("a.jsonl.lock", text);
            let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
            c.args(["audit", "append", "a.jsonl", "--kind", "policy", "r.json"])
                .env("CODEPROOF_LOG_LOCK_WAIT_SECS", "0")
                .current_dir(d.0.path());
            assert_eq!(c.output().unwrap().status.code(), Some(2), "{text:?}");
            let left = std::fs::read_to_string(d.path("a.jsonl.lock")).unwrap();
            assert_eq!(left, text);
        }
    }
}
