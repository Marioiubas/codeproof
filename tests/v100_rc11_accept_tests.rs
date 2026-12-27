//! 1.0.0-rc.11: evidence that cannot be compared with what a gate judges says
//! so, and does not pass a strict gate (CP-78, the acceptance part of the
//! 1.0.0-rc.10 audit). Every refusal is checked beside a control.
#![cfg(unix)]

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;

struct Dir(tempfile::TempDir);

const LIB: &str = "def add(a, b):\n    return a + b\n";
const BAD: &str = "def add(a, b):\n    return a - b\n";
const CONFIG: &str = "[project]\nname = \"p\"\ntest_command = \"sh run.sh\"\n[[requirements]]\nid = \"R1\"\ntitle = \"adds\"\nfiles = [\"lib.py\"]\ntests = [\"R1\"]\n";
const RULES: &str = "[[rules]]\nid = \"r\"\nchecks = \"{software.*,tests.*,requirement.*}\"\n";

impl Dir {
    /// A directory with a key, a `git` that never answers in `nogit/`, and
    /// nothing in `repo/`.
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let d = Self(tempfile::tempdir().unwrap());
        d.write("gitconfig", "");
        d.write(
            "nogit/git",
            "#!/bin/sh\necho 'fatal: detected dubious ownership in repository' >&2\nexit 128\n",
        );
        let all = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(d.path("nogit/git"), all).unwrap();
        std::fs::create_dir(d.path("repo")).unwrap();
        d.ok(&["keygen", "--out-dir", "ci"]);
        d
    }

    /// The same with a project at `at` in `repo`, committed and tagged `base`.
    fn project(at: &str) -> Self {
        let d = Self::new();
        let file = |name: &str| format!("repo/{at}{name}");
        d.write(&file("lib.py"), LIB)
            .write(&file("test_lib.py"), "from lib import add\n\n# @req(R1)\ndef test_add():\n    assert add(2, 2) == 4\n")
            .write(&file("data.txt"), "good\n")
            .write(&file("run.sh"), "read line < data.txt\n[ \"$line\" = good ] || exit 1\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n")
            .write(&file("codeproof.toml"), CONFIG)
            .write("repo/.gitignore", ".codeproof/\nignored.txt\n")
            .write("repo/readme.md", "r\n");
        d.git(&["init", "-q"]);
        d.commit();
        d.git(&["tag", "base"]);
        d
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

    fn command(&self, git: bool, args: &[&str]) -> (i32, String) {
        let mut path = std::env::var_os("PATH").unwrap();
        if !git {
            let dirs = std::iter::once(self.path("nogit"));
            path = std::env::join_paths(dirs.chain(std::env::split_paths(&path))).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .env("PATH", path)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .env("CODEPROOF_CACHE_DIR", self.path("cache"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("gitconfig"))
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.command(true, args)
    }

    fn ok(&self, args: &[&str]) {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
    }

    /// Verifies `repo/{at}` with or without git, signs, and writes the report
    /// to `to`.
    fn verify(&self, git: bool, at: &str, to: &str, more: &[&str]) -> String {
        let project = format!("repo/{at}");
        let args = ["verify", &project, "--no-cache", "--sign-key", KEY];
        let (code, out) = self.command(git, &[&args[..], more].concat());
        assert_eq!(code, 0, "{out}");
        let written = self.path(&format!("{project}/.codeproof/report.json"));
        if !more.contains(&"--output") {
            std::fs::copy(written, self.path(to)).unwrap();
        }
        out
    }

    /// `from` as other evidence, sealed.
    fn converted(&self, from: &str, to: &str) {
        self.ok(&["evidence", "--from", from, "--output", to]);
        self.ok(&["seal", to, "--sign-key", KEY]);
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("gitconfig"))
            .current_dir(self.path("repo"))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }

    fn json(&self, rel: &str) -> Value {
        let text = std::fs::read_to_string(self.path(rel));
        serde_json::from_str(&text.unwrap_or_else(|e| panic!("{rel}: {e}"))).unwrap()
    }

    /// Gates `report` on `repo` with the policy `text`; with `strict`, all is
    /// given that strict acceptance asks for.
    fn gate(&self, text: &str, report: &str, strict: bool, more: &[&str]) -> Said {
        let policy = format!("[policy]\nname = \"p\"\n{text}");
        let digest = codeproof::accept::evidence::sha256_hex(policy.as_bytes());
        self.write("policy.toml", policy);
        let mut args = vec!["gate", "--policy", "policy.toml", "--report", report];
        args.extend(["--evidence-key", PUBLIC]);
        args.extend(["--decision-out", "decision.json"]);
        args.extend(["--policy-digest", &digest]);
        if strict {
            args.push("--strict");
        }
        if !more.contains(&"--repo") {
            args.extend(["--repo", "repo"]);
        }
        if !more.contains(&"--changed-files") {
            args.extend(["--diff", "base"]);
        }
        args.extend(more);
        let (code, out) = self.run(&args);
        assert!(self.path("decision.json").exists(), "{args:?}: {out}");
        let decision = self.json("decision.json");
        std::fs::remove_file(self.path("decision.json")).unwrap();
        Said {
            code,
            outcome: decision["outcome"].as_str().unwrap().to_string(),
            reasons: decision["reasons"].to_string(),
            warnings: decision["warnings"].to_string(),
            out,
        }
    }
}

const KEY: &str = "ci/codeproof-ed25519.pem";
const PUBLIC: &str = "ci/codeproof-ed25519.pub.pem";

struct Said {
    code: i32,
    outcome: String,
    reasons: String,
    warnings: String,
    /// All that people read.
    out: String,
}

/// What a test does to its repository.
type Step<'a> = &'a dyn Fn(&Dir);

// ------------------------------------------- a report that names no commit

/// Where `verify` cannot use git, its report names no commit, and only the
/// sources tied it to the tree. They were compared only while the
/// configuration was the same, and other files only while an edit was not
/// committed: with one byte more in `codeproof.toml`, an old report passed a
/// strict gate for any code.
// @req(CP-78)
#[test]
fn a_report_without_a_commit_counts_for_the_tree_it_was_made_on() {
    let write = |at: &'static str, text: &'static str| {
        move |d: &Dir| {
            d.write(&format!("repo/{at}"), text).commit();
        }
    };
    let config = format!("{CONFIG}# more\n");
    let nothing: Step = &|_| {};
    let later: Step = &|d| {
        d.write("repo/results.json", "{}")
            .write("repo/decision.json", "{}");
    };
    let both = |d: &Dir| {
        d.write("repo/lib.py", BAD)
            .write("repo/codeproof.toml", &config)
            .commit();
    };
    let weaker = |d: &Dir| {
        let command = CONFIG.replace("sh run.sh", "echo ok");
        d.write("repo/codeproof.toml", command).commit();
    };
    let tracked_and_ignored: Step = &|d| {
        d.write("repo/ignored.txt", "1\n");
        d.git(&["add", "-f", "ignored.txt"]);
        d.commit();
    };
    let untracked: Step = &|d| {
        d.write("repo/notes.txt", "1\n");
    };
    let workspace: Step = &|d| {
        let members = "[workspace]\nmembers = [\"m\"]\n";
        d.write("repo/codeproof.toml", members).commit();
    };
    let member = |d: &Dir| {
        d.write("repo/m/lib.py", BAD)
            .write("repo/m/codeproof.toml", &config)
            .commit();
    };
    let elsewhere = ["--config", "other.toml"];
    let inside = ["--format", "json", "--output", "repo/report.json"];
    // The outcome of the strict gate, that of the default one, and a word
    // that they say.
    let fine = ("accept", "accept", "");
    let unseen = ("escalate", "accept", "names no commit");
    let stale = ("block", "escalate", "stale");
    type Case<'a> = (
        &'a str,
        &'a str,
        Step<'a>,
        &'a [&'a str],
        Step<'a>,
        (&'a str, &'a str, &'a str),
    );
    let cases: &[Case] = &[
        ("nothing changed", "", nothing, &[], nothing, fine),
        ("results written later", "", nothing, &[], later, fine),
        (
            "the report is in the tree",
            "",
            nothing,
            &inside,
            nothing,
            fine,
        ),
        ("and results beside it", "", nothing, &inside, later, fine),
        ("untracked files before", "", untracked, &[], nothing, fine),
        ("with the report", "", untracked, &inside, nothing, fine),
        (
            "a tracked file that is ignored",
            "",
            tracked_and_ignored,
            &[],
            nothing,
            ("accept", "accept", "ignored.txt, which git tracks"),
        ),
        (
            "that, with the report in the tree",
            "",
            tracked_and_ignored,
            &inside,
            later,
            ("accept", "accept", "ignored.txt, which git tracks"),
        ),
        (
            "a directory",
            "m/",
            nothing,
            &[],
            nothing,
            ("accept", "accept", "what lies outside of"),
        ),
        (
            "a member of a workspace",
            "m/",
            workspace,
            &["--workspace"],
            nothing,
            ("accept", "accept", "what lies outside of"),
        ),
        (
            "the sources",
            "",
            nothing,
            &[],
            &write("lib.py", BAD),
            stale,
        ),
        ("sources and configuration", "", nothing, &[], &both, unseen),
        ("a weaker test command", "", nothing, &[], &weaker, unseen),
        (
            "test data",
            "",
            nothing,
            &[],
            &write("data.txt", "bad\n"),
            unseen,
        ),
        (
            "test data, with the report in the tree",
            "",
            nothing,
            &inside,
            &write("data.txt", "bad\n"),
            unseen,
        ),
        (
            "test data that is not committed",
            "",
            nothing,
            &[],
            &|d| {
                d.write("repo/data.txt", "bad\n");
            },
            stale,
        ),
        (
            "a new script",
            "",
            nothing,
            &[],
            &write("deploy.sh", "exit 1\n"),
            unseen,
        ),
        (
            "a file that is gone",
            "",
            nothing,
            &[],
            &|d| {
                std::fs::remove_file(d.path("repo/data.txt")).unwrap();
                d.commit();
            },
            unseen,
        ),
        (
            "an untracked file is committed with another text",
            "",
            untracked,
            &[],
            &write("notes.txt", "2\n"),
            unseen,
        ),
        ("in a directory", "m/", nothing, &[], &member, unseen),
        (
            "in a member",
            "m/",
            workspace,
            &["--workspace"],
            &member,
            unseen,
        ),
        (
            "another configuration was named",
            "",
            nothing,
            &elsewhere,
            nothing,
            unseen,
        ),
        (
            "and the sources",
            "",
            nothing,
            &elsewhere,
            &write("lib.py", BAD),
            unseen,
        ),
    ];
    for (case, at, before, options, after, (strict, default, says)) in cases {
        let d = Dir::project(at);
        d.write("other.toml", format!("{CONFIG}# other\n"));
        before(&d);
        let mut report = "report.json";
        let options = options.to_vec();
        if options == ["--workspace"] {
            d.verify(false, "", "none", &["--output", "all.txt"]);
            std::fs::copy(d.path("repo/m/.codeproof/report.json"), d.path(report)).unwrap();
        } else {
            d.verify(false, at, report, &options);
        }
        if options.contains(&"--output") {
            report = "repo/report.json";
        }
        assert_eq!(d.json(report)["git_commit"], Value::Null, "{case}");
        after(&d);
        for (want, is_strict) in [(strict, true), (default, false)] {
            let said = d.gate(RULES, report, is_strict, &[]);
            assert_eq!(said.outcome, *want, "{case}, {is_strict}: {}", said.out);
            assert!(said.out.contains(says), "{case}, {is_strict}: {}", said.out);
        }
        if *strict == "escalate" {
            let said = d.gate(RULES, report, true, &[]);
            assert!(said.reasons.contains("safe.directory"), "{}", said.reasons);
        }
    }
}

/// The same report as evidence of another form, in another checkout, and
/// asked of the API: each says it, and none passes a strict gate.
// @req(CP-78)
#[test]
fn a_report_without_a_commit_is_no_better_in_another_form() {
    let d = Dir::project("");
    d.verify(false, "", "direct.json", &[]);
    d.converted("direct.json", "converted.json");
    d.git(&["clone", "-q", ".", "../other"]);
    let there = ["--repo", "other"];
    d.write("repo/.git/keep", "");
    let ask = |report: &str, strict: bool, repo: Value| {
        let policy = d.path("policy.toml");
        let digest = codeproof::accept::evidence::sha256_hex(&std::fs::read(&policy).unwrap());
        let params = json!({"policy": policy, "reports": [d.path(report)], "strict": strict,
            "policy_digest": digest, "evidence_key": d.path(PUBLIC), "repo_root": repo,
            "changed_paths": ["readme.md"]});
        let request = json!({"id": 1, "method": "gate", "params": params});
        let request = serde_json::from_value(request).unwrap();
        let answer = codeproof::api::handle(&request, &Default::default());
        serde_json::to_value(answer).unwrap()["result"].clone()
    };
    let here = json!(d.path("repo"));

    assert_eq!(d.gate(RULES, "direct.json", true, &[]).code, 0, "control");
    assert_eq!(ask("direct.json", true, here.clone())["outcome"], "accept");
    // It never passed as other evidence that names no commit.
    for (report, more) in [("converted.json", &[][..]), ("direct.json", &there)] {
        assert_eq!(d.gate(RULES, report, true, more).code, 3, "{report}");
        let said = d.gate(RULES, report, false, more);
        assert_eq!(said.code, 0, "{}", said.out);
        assert!(
            said.warnings.contains("not shown to be about"),
            "{}",
            said.out
        );
    }

    d.write("repo/lib.py", BAD)
        .write("repo/codeproof.toml", format!("{CONFIG}#\n"))
        .commit();
    for report in ["direct.json", "converted.json"] {
        for repo in [here.clone(), Value::Null] {
            let strict = ask(report, true, repo.clone());
            assert_eq!(strict["outcome"], "escalate", "{report}: {strict}");
            let default = ask(report, false, repo);
            assert_eq!(default["outcome"], "accept", "{report}: {default}");
            let warnings = default["warnings"].to_string();
            assert!(warnings.contains("not shown to be about"), "{warnings}");
        }
        let said = d.gate(RULES, report, false, &[]);
        assert!(said.out.contains("names no commit"), "{}", said.out);
    }
    // The sources alone: known to differ, in every form.
    d.write("repo/codeproof.toml", CONFIG).commit();
    for report in ["direct.json", "converted.json"] {
        let said = d.gate(RULES, report, false, &[]);
        assert_eq!(said.code, 3, "{report}: {}", said.out);
        assert!(said.out.contains("stale"), "{report}: {}", said.out);
    }
}

/// `verify` did not say that its report names no commit, so nobody knew.
// @req(CP-78)
#[test]
fn verify_says_that_it_recorded_no_commit() {
    let d = Dir::project("");
    let said = d.verify(false, "", "r.json", &[]);
    assert!(said.contains("No commit was recorded"), "{said}");
    assert!(said.contains("safe.directory"), "{said}");
    let said = d.verify(true, "", "r.json", &[]);
    assert!(!said.contains("No commit was recorded"), "{said}");
    std::fs::remove_dir_all(d.path("repo/.git")).unwrap();
    let said = d.verify(true, "", "r.json", &[]);
    assert!(said.contains("in no git repository"), "{said}");
}

/// Of a report that names the commit, too, no comparison depends on another
/// one: a report made with `--config` did not see a source file that lay
/// beside the commit, and one made elsewhere no edit at all.
// @req(CP-78)
#[test]
fn a_report_with_a_commit_is_compared_whatever_its_configuration() {
    let nothing: Step = &|_| {};
    let edit: Step = &|d| {
        d.write("repo/data.txt", "bad\n");
    };
    let source: Step = &|d| {
        d.write("repo/helper.py", "x = 1\n");
    };
    let results: Step = &|d| {
        d.write("repo/results.json", "{}");
    };
    // Made with the same configuration or not, here or in another checkout.
    for (case, change, want) in [
        ("nothing", nothing, [0, 0, 0]),
        ("results", results, [0, 0, 0]),
        ("an edit", edit, [1, 1, 3]),
        ("a source file", source, [1, 3, 0]),
    ] {
        let d = Dir::project("");
        let other = CONFIG.replace("name = \"p\"", "name = \"p\"\nexclude = [\"conf*.py\"]");
        d.write("other.toml", other);
        // The other configuration does not scan it.
        d.write("repo/conftest.py", "x = 1\n").commit();
        d.verify(true, "", "same.json", &[]);
        d.verify(true, "", "other.json", &["--config", "other.toml"]);
        d.git(&["clone", "-q", ".", "../gone"]);
        std::fs::rename(d.path("repo"), d.path("here")).unwrap();
        std::fs::rename(d.path("gone"), d.path("repo")).unwrap();
        d.verify(true, "", "gone.json", &[]);
        let text = std::fs::read_to_string(d.path("gone.json")).unwrap();
        assert!(text.contains("root_path"));
        std::fs::remove_dir_all(d.path("repo")).unwrap();
        std::fs::rename(d.path("here"), d.path("repo")).unwrap();
        change(&d);
        let got = ["same.json", "other.json"].map(|r| d.gate(RULES, r, true, &[]));
        for ((said, want), form) in got.iter().zip(want).zip(["same", "other"]) {
            assert_eq!(said.code, want, "{case}, {form}: {}", said.out);
        }
        // Where the root that it names is not here.
        std::fs::rename(d.path("repo"), d.path("moved")).unwrap();
        let said = d.gate(RULES, "same.json", true, &["--repo", "moved"]);
        assert_eq!(said.code, want[2], "{case}, elsewhere: {}", said.out);
    }
}

/// Each comparison reads each file once, however many there are.
// @req(CP-78)
#[test]
fn many_files_beside_the_report_take_no_longer_than_reading_them() {
    let d = Dir::project("");
    d.verify(false, "", "r.json", &[]);
    for n in 0..4000 {
        d.write(&format!("repo/out/{}/{n}.txt", n % 40), "x\n");
    }
    let start = std::time::Instant::now();
    let said = d.gate(RULES, "r.json", true, &[]);
    assert_eq!(said.code, 0, "{}", said.out);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

// ------------------------------------------------ links that are not read

/// The links of a repository are read from git. Where git refused the
/// checkout, or there was none, a change of what a protected link leads to
/// passed, and nothing said that no link was looked at.
// @req(CP-78)
#[test]
fn links_that_could_not_be_read_are_said() {
    let model = r#"{"schema_version": "1.0.0", "tool_version": "1.0.0",
        "generated_at": "2026-12-27T00:00:00Z", "verdict": "pass",
        "subject": {"kind": "model", "name": "m"},
        "checks": [{"id": "model.x", "title": "t", "kind": "observed", "verdict": "pass",
            "measurements": {}, "attributes": {}, "evidence": [], "reasons": []}]}"#;
    let rule = "[[rules]]\nid = \"r\"\nchecks = \"model.x\"\n";
    let golden = format!("[protect]\npaths = [\"golden/**\"]\n{rule}");
    let other = format!("[protect]\npaths = [\"elsewhere/**\"]\n{rule}");
    let single = format!("[protect]\npaths = [\"golden/a.json\"]\n{rule}");
    let d = Dir::new();
    d.write("model.json", model);
    d.ok(&["seal", "model.json", "--sign-key", KEY]);
    d.write("repo/shared/v.json", "1\n")
        .write("repo/golden/b.json", "1\n");
    std::os::unix::fs::symlink("../shared/v.json", d.path("repo/golden/a.json")).unwrap();
    d.git(&["init", "-q"]);
    d.commit();
    d.write("link.txt", "shared/v.json\n")
        .write("gone.txt", "shared/w.json\n");
    std::fs::create_dir(d.path("empty")).unwrap();
    const SAYS: &str = "links of the repository were not read";
    // (case, policy, repository, list, strict, default, whether it is said)
    let check = |cases: &[(&str, &str, &str, &str, i32, i32, bool)]| {
        for (case, policy, repo, list, strict, default, told) in cases {
            let more = ["--repo", repo, "--changed-files", list];
            for (want, is_strict) in [(strict, true), (default, false)] {
                let said = d.gate(policy, "model.json", is_strict, &more);
                assert_eq!(said.code, *want, "{case}, {is_strict}: {}", said.out);
                assert_eq!(said.out.contains(SAYS), *told, "{case}: {}", said.out);
                let decided = [&said.reasons[..], &said.warnings].concat();
                assert_eq!(decided.contains(SAYS), *told, "{case}: {decided}");
            }
        }
    };
    check(&[
        ("git", &golden, "repo", "link.txt", 1, 1, false),
        (
            "git, not protected",
            &other,
            "repo",
            "link.txt",
            0,
            0,
            false,
        ),
    ]);
    // A repository that git does not open, whoever owns it.
    std::fs::rename(d.path("repo/.git/HEAD"), d.path("HEAD")).unwrap();
    check(&[
        ("refused", &golden, "repo", "link.txt", 3, 0, true),
        (
            "refused, a file that is gone",
            &golden,
            "repo",
            "gone.txt",
            3,
            0,
            true,
        ),
        (
            "nothing is protected",
            rule,
            "repo",
            "link.txt",
            0,
            0,
            false,
        ),
    ]);
    // Its files, without `.git`.
    std::fs::rename(d.path("repo/.git"), d.path("dotgit")).unwrap();
    check(&[
        ("files alone", &golden, "repo", "link.txt", 3, 0, true),
        (
            "one of them protected",
            &single,
            "repo",
            "gone.txt",
            3,
            0,
            true,
        ),
        // Nobody can look at the links of what is not there.
        ("no checkout", &golden, "empty", "link.txt", 0, 0, true),
    ]);
    let ask = |strict: bool, repo: Value| {
        let policy = d.path("policy.toml");
        d.write("policy.toml", format!("[policy]\nname = \"p\"\n{golden}"));
        let digest = codeproof::accept::evidence::sha256_hex(&std::fs::read(&policy).unwrap());
        let params = json!({"policy": policy, "reports": [d.path("model.json")],
            "strict": strict, "policy_digest": digest, "evidence_key": d.path(PUBLIC),
            "repo_root": repo, "changed_paths": ["shared/v.json"]});
        let request = json!({"id": 1, "method": "gate", "params": params});
        let request = serde_json::from_value(request).unwrap();
        let answer = codeproof::api::handle(&request, &Default::default());
        let result = serde_json::to_value(answer).unwrap()["result"].clone();
        assert!(result.to_string().contains(SAYS), "{result}");
        result["outcome"].as_str().unwrap().to_string()
    };
    let repo = json!(d.path("repo"));
    assert_eq!(ask(true, repo.clone()), "escalate");
    assert_eq!(ask(false, repo), "accept");
    assert_eq!(ask(true, Value::Null), "accept");
}

// ------------------------------------- edits that git was told not to see

/// `git update-index --skip-worktree` or `--assume-unchanged` keeps an edit
/// from `git status`, and `verify` called such a tree clean: its report was
/// taken for one of the commit, which has another content.
// @req(CP-78)
#[test]
fn verify_sees_an_edit_that_git_was_told_not_to_look_at() {
    let edit: Step = &|d| {
        d.write("repo/data.txt", "good\nmore\n");
    };
    let line_ends: Step = &|d| {
        d.write("repo/data.txt", "good\r\n");
    };
    let executable: Step = &|d| {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(d.path("repo/data.txt"), mode).unwrap();
    };
    let gone: Step = &|d| std::fs::remove_file(d.path("repo/readme.md")).unwrap();
    let nothing: Step = &|_| {};
    // (case, the marked file, its change, dirty with each mark)
    let cases: &[(&str, &str, Step, [bool; 2])] = &[
        ("nothing", "data.txt", nothing, [false, false]),
        ("an edit", "data.txt", edit, [true, true]),
        ("an executable bit", "data.txt", executable, [true, true]),
        // As a sparse checkout leaves it out, and as nothing does.
        ("a file that is not there", "readme.md", gone, [false, true]),
        ("an edit of another file", "readme.md", edit, [true, true]),
        ("other line ends", "data.txt", line_ends, [false, false]),
    ];
    for (case, marked, change, dirty) in cases {
        for (mark, dirty) in ["--skip-worktree", "--assume-unchanged"].iter().zip(dirty) {
            let d = Dir::project("");
            // Its line may end in either way.
            let run = "read line < data.txt\ncase \"$line\" in good*) ;; *) exit 1;; esac\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n";
            d.write("repo/run.sh", run).commit();
            d.git(&["update-index", mark, marked]);
            change(&d);
            d.verify(true, "", "r.json", &[]);
            let manifest = &d.json("r.json")["manifest"];
            assert_eq!(manifest["git_dirty"], *dirty, "{case}, {mark}: {manifest}");
            let named = manifest["uncommitted"].as_array().unwrap();
            assert_eq!(!named.is_empty(), *dirty, "{case}, {mark}: {manifest}");
            // The tree that was verified passes, and its commit alone does not.
            let said = d.gate(RULES, "r.json", true, &[]);
            assert_eq!(said.code, 0, "{case}, {mark}: {}", said.out);
            d.git(&["clone", "-q", ".", "../other"]);
            let said = d.gate(RULES, "r.json", true, &["--repo", "other"]);
            let want = if *dirty { 3 } else { 0 };
            assert_eq!(said.code, want, "{case}, {mark}: {}", said.out);
        }
    }
}

/// In a submodule, too, and in a checkout that git keeps sparse itself.
// @req(CP-78)
#[test]
fn marks_in_a_submodule_and_a_sparse_checkout() {
    let d = Dir::project("");
    d.write("sub/x.txt", "1\n");
    let sub = |args: &[&str]| d.git(&[&["-C", "../sub"][..], args].concat());
    sub(&["init", "-q"]);
    sub(&["add", "-A"]);
    sub(&["commit", "-q", "-m", "c"]);
    d.git(&["submodule", "--quiet", "add", "../sub", "sub"]);
    d.write("repo/docs/a.txt", "1\n").commit();
    let dirty = || {
        d.verify(true, "", "r.json", &[]);
        d.json("r.json")["manifest"]["git_dirty"].as_bool().unwrap()
    };
    assert!(!dirty(), "control");
    d.git(&["-C", "sub", "update-index", "--skip-worktree", "x.txt"]);
    assert!(!dirty(), "marked, and as it was");
    d.write("repo/sub/x.txt", "2\n");
    assert!(dirty(), "an edit in the submodule");
    d.write("repo/sub/x.txt", "1\n");
    d.git(&["config", "core.sparseCheckout", "true"]);
    d.write("repo/.git/info/sparse-checkout", "/*\n!/docs/\n");
    d.git(&["read-tree", "-mu", "HEAD"]);
    assert!(!d.path("repo/docs/a.txt").exists());
    assert!(!dirty(), "left out of a sparse checkout");
    d.write("repo/docs/a.txt", "2\n");
    assert!(dirty(), "written there all the same");
}
