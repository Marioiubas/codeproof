//! 1.0.0-rc.14: evidence counts for what is gated, and nothing outside of it
//! is read (CP-81, the acceptance part of the 1.0.0-rc.13 audit): dirty trees,
//! another data set, functions that run SQL, the lock of the packs, broken
//! seals, and views that left something out without a word. Every refusal is
//! checked beside a control.

#![cfg(unix)]

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceIntegrity, EvidenceKind, Integrity, SourceRef,
    Subject, SubjectKind, load_any_report,
};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, bind_evidence, decide};
use codeproof::accept::policy::{LoadedPolicy, Policy};
use codeproof::accept::{attest, fleet, manifests, pack};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(dir: &Path, rel: &str, text: &str) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

/// A policy with a rule for each of `rules`.
fn policy(dir: &Path, rules: &[&str]) -> LoadedPolicy {
    let mut text = "[policy]\nname = \"p\"\n".to_string();
    for (i, checks) in rules.iter().enumerate() {
        text += &format!("[[rules]]\nid = \"r{i}\"\nchecks = \"{checks}\"\n");
    }
    Policy::load(&write(dir, "policy.toml", &text)).unwrap()
}

fn signed(path: &str, digest: &str) -> EvidenceIntegrity {
    EvidenceIntegrity {
        path: path.into(),
        digest: digest.into(),
        integrity: Integrity::Signed,
        key_id: Some("k".into()),
        key_verified: Some(true),
        uncommitted: false,
        note: None,
    }
}

/// A gate to which nothing is missing but what the evidence and `unbound` say.
fn options(p: &LoadedPolicy, evidence: Vec<EvidenceIntegrity>, strict: bool) -> GateOptions {
    GateOptions {
        expected_policy_digest: Some(p.digest.clone()),
        changed_paths: Some(vec!["src/pay.x".into()]),
        changed_paths_from: Some("diff:main".into()),
        unbound: vec![None; evidence.len()],
        evidence,
        strict,
        ..Default::default()
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let who = [
        "user.name=t",
        "user.email=t@example.com",
        "commit.gpgsign=false",
    ];
    let mut c = Command::new("git");
    c.current_dir(dir);
    who.iter().for_each(|w| {
        c.args(["-c", w]);
    });
    let o = c.args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {o:?}");
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn keypair(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let (key, public) = (dir.join("gate.pem"), dir.join("gate.pub.pem"));
    let run = |args: &[&str], out: &Path| {
        let mut c = Command::new("openssl");
        c.args(args).arg("-out").arg(out);
        c.output().is_ok_and(|o| o.status.success())
    };
    let made = run(&["genpkey", "-algorithm", "ed25519"], &key)
        && run(&["pkey", "-pubout", "-in", key.to_str()?], &public);
    assert!(made || !cfg!(target_os = "linux"), "openssl is needed");
    made.then_some((key, public))
}

fn subject(kind: SubjectKind, version: Option<&str>, digest: Option<&str>) -> Subject {
    Subject {
        kind,
        name: format!("the-{}", kind.label()),
        version: version.map(String::from),
        digest: digest.map(String::from),
    }
}

/// A project whose tests pass if `lib.py` adds and `data.txt` is good. Both
/// are wrong in the commit.
fn project(dir: &Path) {
    for (rel, text) in [
        ("lib.py", "def add(a, b):\n    return a - b\n"),
        ("data.txt", "bad\n"),
        ("unused.txt", "x\n"),
        (
            "test_lib.py",
            "from lib import add\n\n# @req(R1)\ndef test_add():\n    assert add(2, 2) == 4\n",
        ),
        (
            ".gitignore",
            ".codeproof/\n*_pb2.py\nextra.py\n.*.js\n*.d.ts\n.env\nenv/\n",
        ),
        (
            "run.sh",
            "echo 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n",
        ),
        (
            "codeproof.toml",
            "[project]\nname = \"p\"\ntest_command = \"sh run.sh\"\nexclude = [\"gen/**\"]\n[[requirements]]\nid = \"R1\"\ntitle = \"adds\"\nfiles = [\"lib.py\"]\ntests = [\"R1\"]\n",
        ),
    ] {
        write(dir, rel, text);
    }
    git(dir, &["init", "-q", "."]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "broken"]);
}

fn verify(root: &Path) -> codeproof::model::VerificationReport {
    let mut o = codeproof::verifier::VerifyOptions::for_path(root.to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    codeproof::verifier::verify_project(&o).unwrap()
}

// --- A2, E2: a dirty tree does not speak for its commit -------------------

// The commit was broken and the tree repaired, by hand or by a step before
// `verify`: a strict gate accepted the commit without a word, as long as the
// tree was still the same.
// @req(CP-81)
#[test]
fn a_dirty_tree_does_not_speak_for_its_commit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let p = policy(dir.path(), &["{software.verification,requirement.*}"]);
    type Step<'a> = &'a dyn Fn();
    let put = |rel: &str, text: &str| drop(write(&repo, rel, text));
    let same = std::fs::read_to_string(repo.join("lib.py")).unwrap();
    // (what, before `verify`, before the gate, the file that is named)
    let cases: [(&str, Step, Step, Option<&str>); 12] = [
        ("a clean tree", &|| (), &|| (), None),
        (
            "the same content, generated again",
            &|| put("lib.py", &same),
            &|| (),
            None,
        ),
        (
            "results of other tools, generated code that is excluded, ignored files",
            &|| {
                put("results.json", "{}");
                put("gen/a.py", "X = 1\n");
                put(".env", "A=1\n");
                put("a_pb2.py", "X = 1\n");
            },
            &|| put("more.json", "{}"),
            None,
        ),
        (
            "an edited source",
            &|| put("lib.py", "def add(a, b):\n    return a + b\n"),
            &|| (),
            Some("lib.py"),
        ),
        (
            "the same with results written later",
            &|| put("lib.py", "def add(a, b):\n    return a + b\n"),
            &|| put("more.json", "{}"),
            Some("lib.py"),
        ),
        (
            "edited test data",
            &|| put("data.txt", "good\n"),
            &|| (),
            Some("data.txt"),
        ),
        (
            "an edit that is staged",
            &|| {
                put("data.txt", "good\n");
                git(&repo, &["add", "data.txt"]);
            },
            &|| (),
            Some("data.txt"),
        ),
        (
            "a new file that is staged",
            &|| {
                put("new.txt", "good\n");
                git(&repo, &["add", "new.txt"]);
            },
            &|| (),
            Some("new.txt"),
        ),
        (
            "a file that is gone",
            &|| std::fs::remove_file(repo.join("unused.txt")).unwrap(),
            &|| (),
            Some("unused.txt"),
        ),
        (
            "a source that git does not track",
            &|| put("helper.py", "x = 1\n"),
            &|| (),
            Some("helper.py"),
        ),
        (
            "an edit that git was told not to look at",
            &|| {
                git(&repo, &["update-index", "--assume-unchanged", "data.txt"]);
                put("data.txt", "good\n");
            },
            &|| (),
            Some("data.txt"),
        ),
        // Of the same size and time, where git is told to look at no more.
        (
            "an edit that git does not see by its configuration",
            &|| {
                let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(9999);
                let touch = || {
                    let f = std::fs::File::options()
                        .append(true)
                        .open(repo.join("data.txt"))
                        .unwrap();
                    f.set_modified(old).unwrap();
                };
                git(&repo, &["config", "core.trustctime", "false"]);
                git(&repo, &["config", "core.checkStat", "minimal"]);
                touch();
                git(&repo, &["status", "--short"]);
                // Replaced, as editors do: git compares times in seconds.
                put("new", "god\n");
                std::fs::rename(repo.join("new"), repo.join("data.txt")).unwrap();
                touch();
                assert_eq!(git(&repo, &["status", "--short"]), "");
            },
            &|| (),
            Some("data.txt"),
        ),
    ];
    for (what, before, after, named) in cases {
        before();
        let report = verify(&repo);
        let direct = write(
            dir.path(),
            "direct.json",
            &serde_json::to_string(&report).unwrap(),
        );
        let converted = load_any_report(&direct).unwrap().to_json().unwrap();
        let converted = write(dir.path(), "converted.json", &converted);
        after();
        for path in [&direct, &converted] {
            let mut r = load_any_report(path).unwrap();
            assert_eq!(r.has_uncommitted(), named.is_some(), "{what}");
            let mut integrity = signed(path.to_str().unwrap(), "x");
            let unbound = bind_evidence(path, &mut r, &mut integrity, Some(&repo)).unwrap();
            assert_eq!(integrity.integrity, Integrity::Signed, "{what}: not stale");
            let gate = |strict| {
                let mut o = options(&p, vec![integrity.clone()], strict);
                o.unbound = vec![unbound.clone()];
                decide(&p, std::slice::from_ref(&r), &o).unwrap()
            };
            let (strict, default) = (gate(true), gate(false));
            assert_eq!(default.outcome, Outcome::Accept, "{what}");
            let Some(named) = named else {
                assert_eq!(strict.outcome, Outcome::Accept, "{what}: {strict:?}");
                assert_eq!(unbound, None, "{what}");
                continue;
            };
            assert_eq!(strict.outcome, Outcome::Escalate, "{what}: {strict:?}");
            for said in [strict.reasons.join("\n"), default.warnings.join("\n")] {
                assert!(said.contains(&format!("({named})")), "{what}: {said}");
                assert!(said.contains("Commit them, then verify"), "{what}: {said}");
            }
        }
        git(
            &repo,
            &["update-index", "--no-assume-unchanged", "data.txt"],
        );
        git(&repo, &["reset", "-q", "--hard"]);
        git(&repo, &["clean", "-q", "-fdx"]);
    }
}

// What the report at `r.json` of `repo` names as uncommitted, and what a
// strict gate says of it there.
fn judged(dir: &Path, repo: &Path, p: &LoadedPolicy) -> (Vec<String>, Outcome, String) {
    let report = verify(repo);
    let named = report.manifest.uncommitted.clone().unwrap();
    let path = write(dir, "r.json", &serde_json::to_string(&report).unwrap());
    let mut r = load_any_report(&path).unwrap();
    let mut integrity = signed("r.json", "x");
    let unbound = bind_evidence(&path, &mut r, &mut integrity, Some(repo)).unwrap();
    let mut o = options(p, vec![integrity], true);
    o.unbound = vec![unbound];
    let d = decide(p, &[r], &o).unwrap();
    (named, d.outcome, d.reasons.join("\n"))
}

// The edits were looked for when the tests had ended. A script that restores
// the tree at its end hid the repair that they had passed with. A tracked
// file that only the run writes is an edit as well, also one of results.
// @req(CP-81)
#[test]
fn what_was_edited_before_a_run_counts_although_the_run_undid_it() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let p = policy(dir.path(), &["{software.verification,requirement.*}"]);
    let run = std::fs::read_to_string(repo.join("run.sh")).unwrap();
    let config = std::fs::read_to_string(repo.join("codeproof.toml")).unwrap();
    let results = "exclude = [\"gen/**\"]\nresults = [\"out/*.xml\"]";
    let results = config.replace("exclude = [\"gen/**\"]", results);
    let junit = |time: &str| {
        format!(
            "<testsuite tests=\"1\"><testcase classname=\"test_lib\" name=\"test_add\" time=\"{time}\"/></testsuite>\n"
        )
    };
    let writes = format!("{run}cat > out/r.xml <<E\n{}E\n", junit("1.$$"));
    let restores = format!("{run}git checkout -q -- .\n");
    let undoes = format!("{run}cp lib.orig lib.py\n");
    type Step<'a> = &'a dyn Fn();
    let put = |rel: &str, text: &str| drop(write(&repo, rel, text));
    let lib = std::fs::read_to_string(repo.join("lib.py")).unwrap();
    let nothing: Step = &|| ();
    let repair: Step = &|| put("lib.py", "def add(a, b):\n    return a + b\n");
    let data: Step = &|| put("data.txt", "good\n");
    let result: Step = &|| put("out/r.xml", &junit("2"));
    // (the script, the configuration, before `verify`, the files that are named)
    for (script, config, before, named) in [
        (&restores, &config, nothing, &[][..]),
        (&restores, &config, repair, &["lib.py"]),
        (&restores, &config, data, &["data.txt"]),
        (&undoes, &config, repair, &["lib.py"]),
        (&run, &config, repair, &["lib.py"]),
        (&writes, &config, nothing, &["out/r.xml"]),
        (&writes, &results, nothing, &["out/r.xml"]),
        (&writes, &results, result, &["out/r.xml"]),
        (&run, &results, result, &["out/r.xml"]),
        (&writes, &results, repair, &["lib.py", "out/r.xml"]),
    ] {
        put("run.sh", script);
        put("codeproof.toml", config);
        put("lib.orig", &lib);
        put("out/r.xml", &junit("0"));
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        before();
        let (files, outcome, said) = judged(dir.path(), &repo, &p);
        assert_eq!(files, named, "{script}{config}");
        let accepted = outcome == Outcome::Accept;
        assert_eq!(accepted, named.is_empty(), "{script}{config}{said}");
        git(&repo, &["reset", "-q", "--hard"]);
    }
}

// A file that a pattern of `results` names is an edit like any other when git
// tracks it: a source, data, or what only looks like results, which the script
// repairs and the commit has broken. Results that git does not track are none.
// @req(CP-81)
#[test]
fn a_pattern_of_results_hides_no_edit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let p = policy(dir.path(), &["{software.verification,requirement.*}"]);
    let run = std::fs::read_to_string(repo.join("run.sh")).unwrap();
    let config = std::fs::read_to_string(repo.join("codeproof.toml")).unwrap();
    let junit = "<testsuite tests=\"1\"><testcase classname=\"test_lib\" name=\"test_add\" time=\"1.$$\"/></testsuite>";
    let xml = |name: &str| format!("cat > {name} <<E\n{junit}\nE\n");
    let (tracked, new) = (&xml("r.xml")[..], &xml("new.xml")[..]);
    let lib = "printf 'def add(a, b):\\n    return a + b\\n' > lib.py\n";
    let data = "echo good > data.txt\n";
    let json = "echo '{\"tax\": 21, \"results\": {\"tests\": []}}' > app.json\n";
    let shell = "echo 'V=good # <testcase' > app.sh\n";
    // (`results`, what the script writes, the files that are named)
    for (results, writes, named) in [
        (r#""new.xml""#, &[new][..], &[][..]),
        // From the second run on it is there before.
        (r#""**/*""#, &[new], &[]),
        (r#""r.xml""#, &[tracked], &["r.xml"]),
        (r#""*.txt""#, &[tracked], &["r.xml"]),
        (r#""new.xml", "lib.py""#, &[new, lib], &["lib.py"]),
        (r#""new.xml", "data.txt""#, &[new, data], &["data.txt"]),
        (r#""new.xml", "app.*""#, &[new, json], &["app.json"]),
        (r#""new.xml", "app.*""#, &[new, shell], &["app.sh"]),
        (
            r#""**/*""#,
            &[lib, tracked, data, json],
            &["app.json", "data.txt", "lib.py", "r.xml"],
        ),
    ] {
        let script = format!("{}{run}", writes.concat());
        write(&repo, "run.sh", &script);
        let given = format!("name = \"p\"\nresults = [{results}]");
        let given = config.replace("name = \"p\"", &given);
        write(&repo, "codeproof.toml", &given);
        for name in ["r.xml", "app.json", "app.sh"] {
            write(&repo, name, "bad\n");
        }
        git(&repo, &["add", "-A", "--", ".", ":!new.xml"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        let (files, outcome, said) = judged(dir.path(), &repo, &p);
        assert_eq!(files, named, "{given}{script}");
        let accepted = outcome == Outcome::Accept;
        assert_eq!(accepted, named.is_empty(), "{given}{script}{said}");
        // To name it in `results` would not help. Of a source, it is said first
        // that it is another one than was scanned.
        let advice = said.contains("git rm --cached");
        let stale = said.contains("stale: the scanned source");
        assert_eq!(stale, named.contains(&"lib.py"), "{said}");
        assert_eq!(advice, !accepted && !stale, "{said}");
        assert!(!said.contains("[project].results"), "{said}");
        git(&repo, &["reset", "-q", "--hard"]);
    }
}

// The report names the commit that is checked out when the run has ended. A
// script that ends with `git checkout` of another one had it speak for that.
// @req(CP-81)
#[test]
fn a_run_that_leaves_another_commit_speaks_for_none() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let run = std::fs::read_to_string(repo.join("run.sh")).unwrap();
    git(&repo, &["branch", "broken"]);
    git(&repo, &["checkout", "-q", "-b", "good"]);
    write(&repo, "lib.py", "def add(a, b):\n    return a + b\n");
    git(&repo, &["commit", "-q", "-a", "-m", "good"]);
    let to = |branch: &str| format!("git checkout -q {branch}\n");
    let commits = "git -c user.name=t -c user.email=t@example.com commit -q";
    let same = format!("{commits} --allow-empty -m same\n");
    let more = format!("echo y > unused.txt\n{commits} -a -m more\n");
    // What is said of the report where the commit that it names is checked out
    // anew.
    let elsewhere = |report: &codeproof::model::VerificationReport| {
        let clone = dir.path().join("clone");
        let text = serde_json::to_string(report).unwrap();
        let path = write(dir.path(), "r.json", &text);
        git(dir.path(), &["clone", "-q", "repo", "clone"]);
        let mut r = load_any_report(&path).unwrap();
        let mut i = signed("r.json", "x");
        let unbound = bind_evidence(&path, &mut r, &mut i, Some(&clone)).unwrap();
        std::fs::remove_dir_all(&clone).unwrap();
        (r.has_uncommitted(), unbound.unwrap_or_default())
    };
    // (what the script ends with, the files that are named)
    for (end, named) in [
        (String::new(), &[][..]),
        (to("broken"), &["lib.py"]),
        (to("broken") + &to("good"), &[]),
        // Another branch and another commit, but not another tree.
        ("git checkout -q -b other\n".to_string(), &[]),
        (same, &[]),
        (more, &["unused.txt"]),
    ] {
        git(&repo, &["checkout", "-q", "good"]);
        write(&repo, ".git/run.sh", &(run.clone() + &end));
        let config = std::fs::read_to_string(repo.join("codeproof.toml")).unwrap();
        let config = config.replace("sh run.sh", "sh .git/run.sh");
        write(&repo, "codeproof.toml", &config);
        git(&repo, &["commit", "-q", "-a", "--allow-empty", "-m", "c"]);
        git(&repo, &["branch", "-f", "broken"]);
        git(&repo, &["checkout", "-q", "broken"]);
        write(&repo, "lib.py", "def add(a, b):\n    return a - b\n");
        git(&repo, &["commit", "-q", "-a", "-m", "broken"]);
        git(&repo, &["checkout", "-q", "good"]);
        let report = verify(&repo);
        let m = &report.manifest;
        assert_eq!(m.uncommitted.as_deref().unwrap(), named, "{end}");
        assert_eq!(m.git_dirty, Some(!named.is_empty()), "{end}");
        let told = report.limitations.iter().any(|l| l.contains("HEAD moved"));
        assert_eq!(told, !named.is_empty(), "{:?}", report.limitations);
        let (uncommitted, reason) = elsewhere(&report);
        assert_eq!(uncommitted, told, "{end}");
        assert_eq!(reason.contains("HEAD moved while"), told, "{end}: {reason}");
        assert_eq!(reason.is_empty(), !told, "{end}: {reason}");
        assert!(!reason.contains("not known"), "{end}: {reason}");
    }
    // A branch without a commit cannot be compared with the one that the
    // script makes.
    git(&repo, &["checkout", "-q", "--orphan", "new"]);
    write(&repo, ".git/run.sh", &format!("{run}{commits} -m first\n"));
    let report = verify(&repo);
    assert_eq!(report.manifest.uncommitted, None);
    let (uncommitted, reason) = elsewhere(&report);
    let told =
        reason.contains("HEAD moved while") && reason.contains("which files differ is not known");
    assert!(uncommitted && told, "{reason}");
}

// `chmod +x` in a step before `verify` was refused, and `git diff` shows no
// line of it: nothing said what was edited, or how to commit that.
// @req(CP-81)
#[test]
fn an_edit_of_the_executable_bit_alone_is_named_as_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let p = policy(dir.path(), &["{software.verification,requirement.*}"]);
    let file = repo.join("unused.txt");
    for (mode, text, named) in [
        (0o644, "x\n", None),
        (0o755, "x\n", Some("(unused.txt (mode only))")),
        (0o755, "y\n", Some("(unused.txt)")),
        (0o644, "y\n", Some("(unused.txt)")),
    ] {
        std::fs::write(&file, text).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        let (_, outcome, said) = judged(dir.path(), &repo, &p);
        assert_eq!(outcome == Outcome::Accept, named.is_none(), "{said}");
        assert!(named.is_none_or(|n| said.contains(n)), "{said}");
        let advice = said.contains("git update-index --chmod=+x");
        assert_eq!(advice, said.contains("mode only"), "{said}");
    }
}

// A fix that was judged before it was committed gave a remediation that
// counted for the commit without it, the broken one.
// @req(CP-81)
#[test]
fn a_fix_that_no_commit_holds_is_no_remediation() {
    use codeproof::accept::intelos::{ExportOptions, from_acceptance_report};
    use codeproof::accept::remediation::{RemediationInput, reevaluate};
    let dir = tempfile::tempdir().unwrap();
    let Some((key, public)) = keypair(dir.path()) else {
        return;
    };
    let p = policy(dir.path(), &["tests.suite"]);
    let repo = dir.path().join("repo");
    project(&repo);
    let commit = git(&repo, &["rev-parse", "HEAD"]);
    let export = ExportOptions {
        repo: Some(repo),
        ..Default::default()
    };
    let decided = |verdict, dirty: &[bool], hours: i64| -> Decision {
        let report = |_: &bool| {
            let c = Check::new("tests.suite", "t", EvidenceKind::Observed).verdict(verdict);
            AcceptanceReport::new(subject(SubjectKind::Software, Some(&commit), None), vec![c])
        };
        let reports: Vec<_> = dirty.iter().map(report).collect();
        let evidence = dirty.iter().enumerate().map(|(i, dirty)| {
            let mut e = signed(&format!("report{i}"), &format!("{verdict:?}{i}"));
            e.uncommitted = *dirty;
            e
        });
        let mut o = options(&p, evidence.collect(), false);
        o.changed_paths_head = Some(commit.clone());
        let mut d = decide(&p, &reports, &o).unwrap();
        d.decided_at -= jiff::SignedDuration::from_hours(hours);
        d.sign(&key).unwrap();
        d
    };
    use CheckVerdict::{Fail, Inconclusive, Pass};
    let file =
        |name: &str, d: &Decision| write(dir.path(), name, &serde_json::to_string(d).unwrap());
    // (of the original, of the fresh decision, its verdict, the outcome)
    for (original, fresh, verdict, want) in [
        (&[false][..], &[false][..], Pass, Pass),
        // What was blocked can have been any tree.
        (&[true], &[false], Pass, Pass),
        (&[false], &[true], Pass, Inconclusive),
        (&[false, false], &[false, true], Pass, Inconclusive),
        (&[false], &[true], Fail, Fail),
    ] {
        let (was, now) = (decided(Fail, original, 1), decided(verdict, fresh, 0));
        let mut r = reevaluate(&RemediationInput {
            original: &was,
            original_path: &file("was.json", &was),
            fresh: &now,
            fresh_path: &file("now.json", &now),
            gate_key: &public,
            proposer_keys: &[],
        })
        .unwrap();
        let outcome = r.checks.iter().find(|c| c.id == "remediation.outcome");
        let outcome = outcome.unwrap();
        assert_eq!(outcome.verdict, want, "{original:?} {fresh:?}: {outcome:?}");
        let told = outcome.reasons.iter().any(|r| r.contains("commit it"));
        assert_eq!(told, want == Inconclusive, "{outcome:?}");
        // Nor does `export intelos --from` make a pass of it. Who proposed the
        // fix is not asked here.
        r.checks.retain(|c| c.id == "remediation.outcome");
        r.refresh_verdict();
        let exported = from_acceptance_report(&r, &export).unwrap();
        assert_eq!(exported.status == "pass", want == Pass, "{exported:?}");
    }
}

// --- EX2: sources that git ignores ----------------------------------------

// The tests imported a file that a step had written and git ignored. The
// report did not have a word about it, and a clean checkout failed.
// @req(CP-81)
#[test]
fn a_source_that_git_ignores_is_named() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let said = || {
        let all = verify(dir.path()).limitations;
        all.into_iter().find(|l| l.contains("that git ignores"))
    };
    // None of these is one: data, a cache, a directory that is ignored as a
    // whole, a hidden file, types.
    for rel in [".env", "env/a.py", ".x.js", "next-env.d.ts", "loose.py"] {
        write(dir.path(), rel, "");
    }
    assert_eq!(said(), None);
    write(dir.path(), "extra.py", "x = 1\n");
    write(dir.path(), "pkg/gen/a_pb2.py", "x = 1\n");
    let ignored = said().unwrap();
    assert!(ignored.starts_with("2 source file(s)"), "{ignored}");
    assert!(ignored.contains("first: extra.py"), "{ignored}");
    // Not ignored, and no uncommitted change either: an exclude pattern,
    // built in or of the project, names it. Tracked, it is in the commit.
    for rel in ["extra.py", "pkg/gen/a_pb2.py"] {
        std::fs::remove_file(dir.path().join(rel)).unwrap();
    }
    write(dir.path(), "build/kept.py", "x = 1\n");
    git(dir.path(), &["add", "build/kept.py"]);
    git(dir.path(), &["commit", "-q", "-m", "c"]);
    assert_eq!(said(), None);
    for rel in ["build/lib.py", "gen/a.py"] {
        write(dir.path(), rel, "x = 1\n");
        let excluded = said().unwrap();
        assert!(excluded.starts_with("1 source file(s)"), "{excluded}");
        assert!(excluded.contains(&format!("first: {rel}")), "{excluded}");
        std::fs::remove_file(dir.path().join(rel)).unwrap();
    }
}

// --- E3: functions that run SQL out of a text -----------------------------

// `sha3_query` was refused by its name, and `sha1_query`, which does the same
// and came with sqlite3 3.47, read files outside of the repository.
// @req(CP-81)
#[test]
fn a_function_that_runs_sql_from_a_text_is_refused_by_its_name() {
    use codeproof::contracts::{ContractRunConfig, run_requirement_contracts};
    use codeproof::exec::ExecutionPolicy;
    use codeproof::model::ContractOutcome::{self, Error, Passed};
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.db", "");
    let run = |query: &str| -> (ContractOutcome, String) {
        let spec = json!({"name": "q", "requirement_id": "R", "kind": "sqlite", "db_path": "a.db",
            "query": query, "expect_row_count": 1});
        let cfg = ContractRunConfig {
            enabled: true,
            root: dir.path().to_path_buf(),
            policy: ExecutionPolicy::trusted_local(),
            ..Default::default()
        };
        let spec = serde_json::from_value(spec).unwrap();
        let r = run_requirement_contracts(&[spec], &cfg.policy, &cfg).remove(0);
        (r.outcome, r.message)
    };
    for query in [
        "select sha1_query('select 1')",
        "select SHA1_Query ('select 1')",
        "select sha3_query('select 1', 256)",
        "select sha1_query/* */('select 1')",
        "select sha1_query -- \n ('select 1')",
        "select \"sha1_query\"('select 1')",
        "select [sha1_query]('select 1')",
        "select `sha1_query`('select 1')",
        "select\u{feff} \u{feff}sha1_query('select 1')",
        // One that no version has yet.
        "select md5_query('select 1')",
        "select * from shell_query('select 1')",
        "select sha1_query('select 1') as x",
        "select sha1_query('select 1') as materialized",
        "select sha1_query((with a(b) as (select 'select 1') select b from a))",
        "with a_query(q) as (select 'select 1') select sha1_query(q) from a_query",
        "with t as (select 1) select 1 from t where sha1_query('select 1') in (1)",
        "create temp view v as select sha1_query('select 1') s; select s from v",
    ] {
        let (outcome, why) = run(query);
        assert_eq!(outcome, Error, "{query}: {why}");
        assert!(why.contains("the query names `"), "{query}: {why}");
    }
    // For SQLite the parameter goes on to `)`, and not the text: what looked
    // like one was the query. Of `?1from` it takes the number alone.
    for query in [
        "select $x('), data from fsdir('a') -- '",
        "select :x('), data from fsdir('a') -- '",
        "select @x('), data from fsdir('a') -- '",
        "select #x('), data from fsdir('a') -- '",
        "select $a::b('), data from fsdir('a') -- '",
        "select $é('), data from fsdir('a') -- '",
        "select 1:x('), data from fsdir('a') -- '",
        "select $x(a), 1",
        "select ?1from 'fsdir' where path = 'a'",
    ] {
        let (outcome, why) = run(query);
        assert_eq!(outcome, Error, "{query}: {why}");
        let told = why.contains("a parameter with parentheses") || why.contains("names `fsdir`");
        assert!(told, "{query}: {why}");
    }
    // A vertical tab is space for SQLite after another one, and was a sign of
    // its own here: `'fsdir'` was then the text of no table. (The character
    // that is named, the query.)
    for (named, query) in [
        ("U+000B", "select data from \u{b}'fsdir' where path = 'a'"),
        ("U+000B", "select sha1_query \u{b}('select 1')"),
        ("U+000B", "select sha3_query \u{b}('select 1')"),
        ("U+000B", "select 'a\u{b}b'"),
        ("U+0000", "select 1 \u{0}"),
        ("U+0001", "select \u{1} 1"),
        ("U+001B", "select '\u{1b}[1m'"),
        ("U+007F", "select 1 \u{7f}"),
        ("U+0085", "select\u{85} 1"),
    ] {
        let (outcome, why) = run(query);
        assert_eq!(outcome, Error, "{query:?}: {why}");
        assert!(why.contains(named), "{query:?}: {why}");
    }
    let shell = |sql: &str| {
        let mut c = Command::new("sqlite3");
        let o = c.arg(dir.path().join("a.db")).arg(sql).output();
        o.is_ok_and(|o| o.status.success())
    };
    let here = shell(
        "create table search_query(id, last_query, sha1_query); insert into search_query values(1, 'sha1_query(x)', 2);",
    );
    for query in [
        "select last_query from search_query",
        "select sha1_query from search_query",
        "select \"sha1_query\", (last_query) from [search_query]",
        "select id from search_query where last_query = 'sha1_query(x)'",
        "select id from search_query where last_query in ('sha1_query', 'sha1_query(x)')",
        "select id from search_query where sha1_query in (1, 2)",
        "with a_query(id, q) as (select id, last_query from search_query) select q from a_query",
        "with a_query(id) as not materialized (select 1) select id from a_query",
        "with recursive n_query(i) as (values(1) union all select i + 1 from n_query where i < 3) select max(i) from n_query",
        "select id /* sha1_query('select 1') */ from search_query",
        "select length(last_query) as sha1_query from search_query",
        "select id from search_query where $x is null and :a::b is null and ?1 is null",
        "select id from search_query where '$x(' <> \"last_query\" and @x is null",
        "select id from search_query where last_query not in ($x, ':x(', '#x(a)')or(?2)is null",
        "\u{feff}select id from \u{feff}search_query",
        "\u{b}select\tid\r\n\u{c}from\n\tsearch_query\r\n",
        "select id from search_query where last_query <> 'é\t\u{a0}\u{200b}' || char(11)",
    ] {
        let (outcome, why) = run(query);
        // Without sqlite3 on this machine it is not asked.
        let refused = ["the query names", "parentheses", "U+"];
        let refused = refused.iter().any(|r| why.contains(r));
        assert!(!refused, "{query}: {why}");
        assert!(!here || outcome == Passed, "{query}: {why}");
    }
}

// --- E5: what the lock of the packs names ---------------------------------

// `pack verify` opened whatever the lock named, which is a file of the
// repository that nothing signs: it told whether a file of the host exists
// and what digest it has, and never ended on a pipe.
// @req(CP-81)
#[test]
fn pack_verify_reads_only_what_lies_in_the_pack() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, public)) = keypair(dir.path()) else {
        return;
    };
    let src = dir.path().join("src");
    write(
        &src,
        "codeproof-pack.toml",
        "[pack]\nname = \"orders\"\nversion = \"1.0.0\"\nkinds = [\"benchmark\"]\nlicence = \"CC0-1.0\"\n",
    );
    write(&src, "data/a.jsonl", "{\"id\":1}\n");
    let market = dir.path().join("market");
    let b = pack::build(&src).unwrap();
    let bundle = write(
        &market,
        &pack::bundle_file_name(&b),
        &serde_json::to_string(&b).unwrap(),
    );
    let att = attest::sign(&bundle, pack::PURPOSE, &key, None).unwrap();
    std::fs::write(
        pack::att_path(&bundle),
        serde_json::to_string(&att).unwrap(),
    )
    .unwrap();
    let index = serde_json::to_string(&pack::index(&market, None).unwrap()).unwrap();
    let index = write(&market, "index.json", &index);
    let trusted: BTreeMap<String, PathBuf> = [(att.key_id.clone(), public)].into();
    let root = dir.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    let any = pack::LicencePolicy {
        allowed: Default::default(),
        any: true,
    };
    pack::install(&root, index.to_str().unwrap(), "orders", &trusted, &any).unwrap();
    let secret = write(dir.path(), "secret.txt", "S");
    let pipe = dir.path().join("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    std::fs::rename(&pipe, root.join("pipe")).unwrap();
    std::os::unix::fs::symlink("/dev/stdin", root.join("link")).unwrap();

    let lock = std::fs::read_to_string(root.join(pack::LOCK_FILE)).unwrap();
    // A pipe that is opened would hold the test for ever.
    let run = || {
        let (done, wait) = std::sync::mpsc::channel();
        let (root, trusted) = (root.clone(), trusted.clone());
        std::thread::spawn(move || done.send(pack::verify(&root, &trusted, None)).ok());
        let limit = std::time::Duration::from_secs(20);
        wait.recv_timeout(limit).expect("it does not end")
    };
    let of = |lock: &str| {
        std::fs::write(root.join(pack::LOCK_FILE), lock).unwrap();
        let r = run().unwrap();
        let c = r.checks.iter().find(|c| c.id.ends_with(".integrity"));
        let c = c.unwrap();
        (c.verdict, c.reasons.join("\n"))
    };
    let pass = (CheckVerdict::Pass, String::new());
    assert_eq!(of(&lock), pass);
    // As a system with `\` could have written it.
    let file = "\".codeproof/packs/orders/1.0.0/data/a.jsonl\"";
    assert!(lock.contains(file), "{lock}");
    let backslashes = file.replace('/', "\\\\");
    assert_eq!(of(&lock.replace(file, &backslashes)), pass);

    // What is there and what is not read the same.
    let digest = attest::file_digest(&secret).unwrap();
    let digest = format!("sha256:{}", digest.trim_start_matches("sha256:"));
    for rel in [
        "../secret.txt",
        "../absent.txt",
        secret.to_str().unwrap(),
        "pipe",
        "link",
        "/dev/stdin",
        ".codeproof/packs/orders/1.0.0/../../../../pipe",
        ".codeproof/packs/orders/1.0.0-rc.1/a",
        "..\\\\secret.txt",
        "codeproof.packs.lock",
    ] {
        for digest in [&digest, "sha256:0"] {
            let more = format!("{file}: \"{digest}\", \"{rel}\":");
            let lock = lock.replace(&format!("{file}:"), &more);
            // The first digest of the two is then that of `rel`.
            let (verdict, why) = of(&lock);
            assert_eq!(verdict, CheckVerdict::Fail, "{rel}: {why}");
            assert!(why.contains("it was not read"), "{rel}: {why}");
            assert!(
                !why.contains(&format!("{rel} changed"))
                    && !why.contains(&format!("{rel} is missing")),
                "{rel}: {why}"
            );
        }
    }
    for (what, with) in [
        ("\"name\": \"orders\"", "\"name\": \"../../..\""),
        (
            "\"version\": \"1.0.0\"",
            "\"version\": \"1.0.0/../../../..\"",
        ),
    ] {
        assert!(lock.contains(what), "{lock}");
        let (verdict, why) = of(&lock.replace(what, with));
        assert_eq!(verdict, CheckVerdict::Fail, "{with}");
        assert!(why.contains("nothing of it was read"), "{with}: {why}");
        assert!(why.contains("delete this entry"), "{with}: {why}");
    }
    // In the pack, but no file, or somewhere else.
    let installed = root.join(".codeproof/packs/orders/1.0.0");
    for name in ["data/a.jsonl", ".bundle.cpack.json"] {
        let (at, aside) = (installed.join(name), dir.path().join("aside"));
        std::fs::rename(&at, &aside).unwrap();
        for to in [&aside, &root.join("pipe")] {
            std::os::unix::fs::symlink(to, &at).unwrap();
            assert_eq!(of(&lock).0, CheckVerdict::Fail, "{name} -> {to:?}");
            std::fs::remove_file(&at).unwrap();
        }
        std::fs::rename(&aside, &at).unwrap();
    }
    assert_eq!(of(&lock), pass);
    // A pack that is a link and is not in the lock is not passed over.
    let packs = root.join(".codeproof/packs");
    std::os::unix::fs::symlink(dir.path(), packs.join("other")).unwrap();
    std::fs::write(root.join(pack::LOCK_FILE), &lock).unwrap();
    let r = run().unwrap();
    assert_eq!(r.verdict, CheckVerdict::Fail);
    assert!(!format!("{r:?}").contains("secret.txt"), "{r:?}");
    std::fs::remove_file(packs.join("other")).unwrap();
    // The lock itself.
    std::fs::remove_file(root.join(pack::LOCK_FILE)).unwrap();
    std::fs::rename(root.join("pipe"), root.join(pack::LOCK_FILE)).unwrap();
    assert!(run().is_err());
}

// --- AX1: a report about another data set ---------------------------------

// A model was scored on a file that is in the training data, and a clean
// report about another file satisfied the rule about contamination.
// @req(CP-81)
#[test]
fn a_report_about_another_data_set_is_not_one_of_the_data_measured_on() {
    let dir = tempfile::tempdir().unwrap();
    let p = policy(dir.path(), &["model.*", "dataset.contamination"]);
    let unasked = policy(dir.path(), &["model.*"]);
    let report = |kind, id: &str, set: Option<&str>| {
        let c = Check::new(id, "t", EvidenceKind::Observed).verdict(CheckVerdict::Pass);
        let of = subject(kind, None, set.filter(|_| kind == SubjectKind::Dataset));
        let mut r = AcceptanceReport::new(of, vec![c]);
        r.sources.extend(set.map(|digest| SourceRef {
            kind: "dataset".into(),
            path: format!("{digest}.jsonl"),
            digest: digest.into(),
        }));
        r
    };
    let model = |set| report(SubjectKind::Model, "model.accuracy", set);
    let data = |set| report(SubjectKind::Dataset, "dataset.contamination", set);
    use Outcome::{Accept, Escalate};
    let (a, b) = (Some("a"), Some("b"));
    for (what, p, reports, strict, named) in [
        ("the same", &p, vec![model(a), data(a)], Accept, None),
        ("another", &p, vec![model(b), data(a)], Escalate, b),
        ("another, first", &p, vec![data(a), model(b)], Escalate, b),
        (
            "both and more",
            &p,
            vec![model(b), data(a), data(b)],
            Accept,
            None,
        ),
        (
            "two results on two sets",
            &p,
            vec![model(a), model(b), data(a), data(b)],
            Accept,
            None,
        ),
        // The policy may mean one of them, and is told.
        (
            "one of two sets",
            &p,
            vec![model(a), model(b), data(a)],
            Accept,
            b,
        ),
        (
            "a report that does not say which",
            &p,
            vec![model(a), data(None)],
            Escalate,
            a,
        ),
        (
            "a result on no recorded set",
            &p,
            vec![model(None), data(a)],
            Accept,
            None,
        ),
        (
            "nobody asks for it",
            &unasked,
            vec![model(b), data(a)],
            Accept,
            None,
        ),
    ] {
        for is_strict in [true, false] {
            let evidence = (0..reports.len()).map(|i| signed(&i.to_string(), &i.to_string()));
            let d = decide(p, &reports, &options(p, evidence.collect(), is_strict)).unwrap();
            let want = if is_strict { strict } else { Accept };
            assert_eq!(d.outcome, want, "{what}: {:?}", d.reasons);
            let said = [d.reasons, d.warnings].concat().join("\n");
            let about = named.map(|n| format!("no data set report is about {n}.jsonl,"));
            match about {
                Some(about) => assert!(said.contains(&about), "{what}: {said}"),
                None => assert!(!said.contains("no data set report"), "{what}: {said}"),
            }
        }
    }
}

// --- A6, A4, EX1, B3: what was left out without a word --------------------

// A report whose verdict was changed after it was sealed got a signature as
// an evaluation run.
// @req(CP-81)
#[test]
fn a_report_with_a_broken_seal_is_not_attested() {
    let dir = tempfile::tempdir().unwrap();
    let c = Check::new("m.a", "t", EvidenceKind::Observed).verdict(CheckVerdict::Fail);
    let mut r = AcceptanceReport::new(subject(SubjectKind::Model, None, None), vec![c]);
    let state = |text: &str| {
        let path = write(dir.path(), "r.json", text);
        attest::eval_run_statement(&path, &Default::default()).map_err(|e| format!("{e:#}"))
    };
    let edited = |text: String| text.replace("\"fail\"", "\"pass\"");
    let open = r.to_json().unwrap();
    assert!(state(&open).is_ok());
    assert!(
        state(&edited(open)).is_ok(),
        "without a seal it claims nothing"
    );
    r.seal(None).unwrap();
    let sealed = r.to_json().unwrap();
    assert!(state(&sealed).is_ok());
    let why = state(&edited(sealed.clone())).unwrap_err();
    assert!(why.contains("modified after it was sealed"), "{why}");
    // What the digest does not cover.
    let more = sealed.replacen('{', "{\"note\": \"x\",", 1);
    assert!(state(&more).is_err());
}

// Drift was not looked for in an object that the cluster names, and the
// report did not say so.
// @req(CP-81)
#[test]
fn an_object_that_the_cluster_names_is_counted_as_not_compared() {
    let job = |meta| json!({"apiVersion": "batch/v1", "kind": "Job", "metadata": meta});
    let live = json!({"kind": "List", "items": [job(json!({"name": "a"}))]});
    for (metas, told) in [
        (vec![json!({"name": "a"})], None),
        (
            vec![json!({"name": "a"}), json!({"generateName": "b-"})],
            Some("1 object(s)"),
        ),
    ] {
        let items: Vec<_> = metas.into_iter().map(job).collect();
        let planned = json!({"kind": "List", "items": items});
        let checks = manifests::kubernetes_drift(&planned, &live);
        let sum = checks.iter().find(|c| c.id == "k8s.drift").unwrap();
        assert_eq!(sum.verdict, CheckVerdict::Info);
        let said = sum.reasons.iter().find(|r| r.contains("generateName"));
        assert_eq!(said.is_some(), told.is_some(), "{sum:?}");
        if let (Some(said), Some(told)) = (said, told) {
            assert!(said.starts_with(&format!("Limitation: {told}")), "{said}");
        }
    }
}

// The name of a contract, or the id of a requirement, could write a line of
// its own into the output of `doctor`.
// @req(CP-81)
#[test]
fn doctor_writes_names_on_one_line() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "codeproof.toml",
        "[project]\nname = \"x\"\n[[requirements]]\nid = \"R 1\\n  ok forged\\u001b[32m\"\ntitle = \"t\"\nfiles = []\ntests = []\n[[contracts]]\nname = \"c\\n  ok forged\\u001b[32m\"\nrequirement_id = \"no\\npe\"\nkind = \"cli\"\n",
    );
    let r = codeproof::doctor::run_doctor(dir.path());
    let mut found = 0;
    for c in r.checks {
        assert!(!c.detail.contains(['\n', '\u{1b}']), "{:?}", c.detail);
        found += usize::from(c.detail.contains("\\n  ok forged"));
    }
    assert_eq!(found, 2);
}

// A failing report in `b.JSON` or in a subdirectory was not there for the
// fleet view, which promises to name what it does not read.
// @req(CP-81)
#[test]
fn the_fleet_view_names_what_it_does_not_read() {
    let now = jiff::Timestamp::now();
    let report = |hours: i64, verdict| {
        let c = Check::new("m.a", "t", EvidenceKind::Observed).verdict(verdict);
        let mut r = AcceptanceReport::new(subject(SubjectKind::Model, None, None), vec![c]);
        r.generated_at = now - jiff::SignedDuration::from_hours(hours);
        r
    };
    let at = |hours, verdict| report(hours, verdict).to_json().unwrap();
    let mut sealed = report(5, CheckVerdict::Pass);
    sealed.seal(None).unwrap();
    use CheckVerdict::{Fail, Pass};
    // (what else is there, the count of the summary, how many are not read)
    for (more, want, unread) in [
        (vec![], "pass", 0),
        (vec![("b.json", at(1, Fail))], "fail", 0),
        (vec![("b.JSON", at(1, Fail))], "fail", 0),
        (vec![("sub/b.json", at(1, Fail))], "inconclusive", 1),
        (vec![("sub/b.Json", at(1, Pass))], "inconclusive", 1),
        // An archive, and what is no report.
        (vec![("old/b.json", at(9, Fail))], "pass", 0),
        (vec![("sub/x.json", "{}".into())], "pass", 0),
        // The same report once more, and another one of the same time.
        (vec![("history/2.json", at(5, Pass))], "pass", 0),
        (
            vec![("history/2.json", sealed.to_json().unwrap())],
            "pass",
            0,
        ),
        (vec![("history/2.json", at(5, Fail))], "inconclusive", 1),
        // Listed itself.
        (vec![("listed/b.json", at(1, Fail))], "pass", 0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "r/a.json", &at(5, Pass));
        std::fs::create_dir(dir.path().join("r/listed")).unwrap();
        for (rel, text) in &more {
            write(dir.path(), &format!("r/{rel}"), text);
        }
        let list = write(dir.path(), "repos.txt", "one r\ntwo r/listed\n");
        let f = fleet::fleet_report(&list).unwrap();
        let one = &f.repositories[0];
        assert_eq!(one.skipped.len(), unread, "{more:?}: {:?}", one.skipped);
        assert!(f.summary.contains_key(want), "{more:?}: {:?}", f.summary);
    }
    // `verify --output` in the root of the project writes two of the same.
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    project(&repo);
    let list = write(dir.path(), "repos.txt", "one repo\n");
    let first = verify(&repo);
    let second = verify(&repo);
    for (own, unread) in [(&first, 0), (&second, 1)] {
        let text = |r| serde_json::to_string(r).unwrap();
        write(&repo, "report.json", &text(&first));
        write(&repo, ".codeproof/report.json", &text(own));
        let f = fleet::fleet_report(&list).unwrap();
        let skipped = &f.repositories[0].skipped;
        assert_eq!(skipped.len(), unread, "{skipped:?}");
    }
    // What `evidence --from` makes of the latest is the same evidence, and of
    // a newer one it is not.
    let from = dir.path().join("from.json");
    for (of, unread) in [(&first, 0), (&second, 1)] {
        write(dir.path(), "from.json", &serde_json::to_string(of).unwrap());
        write(
            &repo,
            "report.json",
            &serde_json::to_string(&first).unwrap(),
        );
        std::fs::remove_dir_all(repo.join(".codeproof")).unwrap();
        let mut converted = load_any_report(&from).unwrap();
        converted.seal(None).unwrap();
        write(&repo, ".codeproof/e.json", &converted.to_json().unwrap());
        let f = fleet::fleet_report(&list).unwrap();
        let skipped = &f.repositories[0].skipped;
        assert_eq!(skipped.len(), unread, "{skipped:?}");
    }
}
