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
    // What such a report has no record of.
    assert!(said.contains("is executable"), "{said}");
    assert!(said.contains("tracked files in `.codeproof/`"), "{said}");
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
    // One was there before.
    d.write("repo/early.txt", "1\n");
    d.verify(false, "", "r.json", &[]);
    for n in 0..500 {
        d.write(&format!("repo/late/{n}.txt"), "x\n");
    }
    let start = std::time::Instant::now();
    let said = d.gate(RULES, "r.json", true, &[]);
    assert_eq!(said.code, 0, "{}", said.out);
    // And when none of it helps.
    d.write("repo/data.txt", "good\nmore\n");
    d.git(&["commit", "-q", "-m", "c", "data.txt"]);
    let said = d.gate(RULES, "r.json", true, &[]);
    assert_eq!(said.code, 3, "{}", said.out);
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
    // A link is there whether or not what it leads to is.
    let top = format!("[protect]\npaths = [\"a.json\"]\n{rule}");
    let anywhere = format!("[protect]\npaths = [\"**/a.json\"]\n{rule}");
    d.write("plain/x/b.json", "1\n")
        .write("dangling/readme.md", "r\n")
        .write("deep/x/readme.md", "r\n");
    let link = |at: &str| std::os::unix::fs::symlink("gone.json", d.path(at)).unwrap();
    link("dangling/a.json");
    link("deep/x/a.json");
    check(&[
        ("a dangling link", &top, "dangling", "gone.txt", 3, 0, true),
        ("no beginning", &anywhere, "deep", "gone.txt", 3, 0, true),
        ("CONTROL", &top, "plain", "gone.txt", 0, 0, true),
        (
            "CONTROL no beginning",
            &anywhere,
            "plain",
            "gone.txt",
            0,
            0,
            true,
        ),
    ]);
    // Nor of a job that has the policy file and nothing else.
    let own = format!(
        "[policy]\nname = \"p\"\n[protect]\npaths = [\"golden/**\", \"policy/**\"]\n{rule}"
    );
    let digest = codeproof::accept::evidence::sha256_hex(own.as_bytes());
    d.write("job/policy/release.toml", own)
        .write("policy.txt", "docs/x.md\n");
    let gate = [
        "gate",
        "--strict",
        "--repo",
        "job",
        "--policy",
        "job/policy/release.toml",
        "--policy-digest",
        &digest,
        "--report",
        "model.json",
        "--evidence-key",
        PUBLIC,
        "--changed-files",
        "policy.txt",
    ];
    let (code, out) = d.run(&gate);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(SAYS), "{out}");
    d.write("job/golden/b.json", "1\n");
    let (code, out) = d.run(&gate);
    assert_eq!(code, 3, "with a protected file: {out}");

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
    let attribute: Step = &|d| {
        d.write("repo/.gitattributes", "data.txt text eol=crlf\n");
        d.commit();
        d.write("repo/data.txt", "good\r\n");
    };
    // (case, the marked file, its change, dirty with a mark as without one)
    let cases: &[(&str, &str, Step, bool)] = &[
        ("nothing", "data.txt", nothing, false),
        ("an edit", "data.txt", edit, true),
        ("an executable bit", "data.txt", executable, true),
        ("a file that is not there", "readme.md", gone, true),
        ("an edit of another file", "readme.md", edit, true),
        ("other line ends", "data.txt", line_ends, true),
        ("those of a checkout", "data.txt", attribute, false),
    ];
    for (case, marked, change, dirty) in cases {
        for mark in ["", "--skip-worktree", "--assume-unchanged"] {
            let d = Dir::project("");
            // Its line may end in either way.
            let run = "read line < data.txt\ncase \"$line\" in good*) ;; *) exit 1;; esac\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n";
            d.write("repo/run.sh", run).commit();
            if !mark.is_empty() {
                d.git(&["update-index", mark, marked]);
            }
            change(&d);
            d.verify(true, "", "r.json", &[]);
            let manifest = &d.json("r.json")["manifest"];
            assert_eq!(manifest["git_dirty"], *dirty, "{case}, {mark}: {manifest}");
            let named = manifest["uncommitted"].as_array().unwrap();
            assert_eq!(!named.is_empty(), *dirty, "{case}, {mark}: {manifest}");
            // Neither the tree that was verified passes (since 1.0.0-rc.14: it
            // is not what the commit has) nor its commit alone.
            let want = if *dirty { 3 } else { 0 };
            let said = d.gate(RULES, "r.json", true, &[]);
            assert_eq!(said.code, want, "{case}, {mark}: {}", said.out);
            d.git(&["clone", "-q", ".", "../other"]);
            let said = d.gate(RULES, "r.json", true, &["--repo", "other"]);
            assert_eq!(said.code, want, "{case}, {mark}: {}", said.out);
        }
    }
}

/// Git tells an edit by the time and the size of the file, and compares the
/// content where the index is no younger than the file. The index without the
/// marks was a copy, and younger: beside any marked file, an edit of the same
/// size in the second of the checkout was none, for `verify` and for what
/// `[protect]` names (its second review).
// @req(CP-78)
#[test]
fn an_edit_in_the_second_of_the_checkout_is_seen_beside_a_marked_file() {
    let protect = format!("[protect]\npaths = [\"readme.md\"]\n{RULES}");
    for mark in ["", "--skip-worktree", "--assume-unchanged"] {
        let d = Dir::project("");
        let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let written_then = |rel: &str| {
            let file = std::fs::File::options().write(true).open(d.path(rel));
            file.unwrap().set_modified(then).unwrap();
        };
        // The time of the last change of the inode cannot be set: it is as if
        // that were in the same second, too.
        d.git(&["config", "core.trustctime", "false"]);
        written_then("repo/readme.md");
        d.git(&["update-index", "--refresh"]);
        if !mark.is_empty() {
            d.git(&["update-index", mark, "data.txt"]);
        }
        written_then("repo/.git/index");
        let verified = |to: &str| {
            d.verify(true, "", to, &[]);
            d.json(to)["manifest"]["uncommitted"].to_string()
        };
        assert_eq!(verified("before.json"), "[]", "{mark}");
        for policy in [RULES, &protect] {
            let said = d.gate(policy, "before.json", true, &[]);
            assert_eq!(said.code, 0, "{mark}: {}", said.out);
        }

        d.write("repo/readme.md", "s\n");
        written_then("repo/readme.md");
        let said = d.gate(RULES, "before.json", true, &[]);
        assert_ne!(said.code, 0, "a report from before, {mark}: {}", said.out);
        assert!(said.reasons.contains("readme.md"), "{mark}: {}", said.out);
        assert_eq!(verified("after.json"), "[\"readme.md\"]", "{mark}");
        let said = d.gate(&protect, "after.json", true, &[]);
        assert_eq!(said.code, 1, "protected, {mark}: {}", said.out);
        assert!(said.reasons.contains("modifies protected"), "{}", said.out);
        d.git(&["clone", "-q", ".", "../other"]);
        let said = d.gate(RULES, "after.json", true, &["--repo", "other"]);
        assert_eq!(said.code, 3, "the commit alone, {mark}: {}", said.out);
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
    std::fs::remove_file(d.path("repo/sub/x.txt")).unwrap();
    assert!(dirty(), "a file of the submodule that is gone");
    d.write("repo/sub/x.txt", "1\n");
    d.git(&["config", "core.sparseCheckout", "true"]);
    d.write("repo/.git/info/sparse-checkout", "/*\n!/docs/\n");
    d.git(&["read-tree", "-mu", "HEAD"]);
    assert!(!d.path("repo/docs/a.txt").exists());
    assert!(!dirty(), "left out of a sparse checkout");
    d.write("repo/docs/a.txt", "2\n");
    assert!(dirty(), "written there all the same");
}

/// The mark of a file that is not there says nothing: a failing test could be
/// deleted with it. Only the patterns of a sparse checkout leave files out, as
/// git reads them, and then the report and the decision say how many. A git
/// that does not tell how it reads them (before 2.41) hides nothing either.
// @req(CP-78)
#[test]
fn a_file_that_is_not_there_is_an_edit_or_left_out_by_a_sparse_checkout() {
    const SAYS: &str = "sparse checkout leaves out 2 file(s) that the commit has (first: docs/a";
    const SAME: [&str; 2] = ["core.ignoreCase", "true"];
    const APART: [&str; 2] = ["core.ignoreCase", "false"];
    const CONE: [&str; 2] = ["core.sparseCheckoutCone", "true"];
    // (the patterns, a setting, whether they leave out `docs/`)
    let cases = [
        (None, APART, false),
        (Some("/*\n!/docs/\n"), APART, true),
        (Some("/*\n!/*/\n"), APART, true),
        (Some("/*\n!docs/\n"), APART, true),
        (Some("/*\n!/*/\n/docs/\n"), APART, false),
        (Some("/*\n!/other/\n"), APART, false),
        (Some("/*\n!/{docs,none}/\n"), APART, false),
        (Some("/*\n!/docs\\/\n"), APART, false),
        (Some("/*\n!/DOCS/\n"), APART, false),
        (Some("/*\n!/DOCS/\n"), SAME, true),
        (Some("/*\n!/*/\n/DOCS/\n"), SAME, false),
        // What lies at the top is in every cone.
        (Some("!/*/\n"), CONE, true),
        (Some("/*\n!/doc[s]/\n"), APART, true),
    ];
    let usage = Command::new("git").args(["sparse-checkout", "-h"]).output();
    let usage = usage.unwrap();
    let usage = [usage.stdout, usage.stderr].concat();
    let tells = String::from_utf8_lossy(&usage).contains("check-rules");
    for ((patterns, [key, value], out), git) in cases.iter().flat_map(|c| [(*c, true), (*c, false)])
    {
        let d = Dir::project("");
        let path = std::env::var("PATH").unwrap();
        let old = format!(
            "#!/bin/sh\nfor a; do [ \"$a\" = check-rules ] && exit 129; done\nPATH='{path}'\nexport PATH\nexec git \"$@\"\n"
        );
        d.write("nogit/git", old);
        d.git(&["config", key, value]);
        // It does not guess what the brackets mean.
        let out = out && (git && tells || !patterns.is_some_and(|p| p.contains('[')));
        d.write("repo/docs/a.txt", "1\n")
            .write("repo/docs/deep/b.txt", "1\n")
            .commit();
        if let Some(patterns) = patterns {
            d.git(&["config", "core.sparseCheckout", "true"]);
            d.write("repo/.git/info/sparse-checkout", patterns);
        }
        let names = ["docs/a.txt", "docs/deep/b.txt"];
        d.git(&[&["update-index", "--skip-worktree"][..], &names].concat());
        std::fs::remove_dir_all(d.path("repo/docs")).unwrap();
        let said = d.verify(git, "", "r.json", &[]);
        let dirty = d.json("r.json")["manifest"]["git_dirty"].clone();
        assert_eq!(dirty, !out, "{patterns:?}, {git}: {said}");
        assert_eq!(said.contains(SAYS), out, "{patterns:?}, {git}: {said}");
        d.git(&["clone", "-q", ".", "../other"]);
        let want = if out { 0 } else { 3 };
        for repo in ["repo", "other"] {
            let said = d.gate(RULES, "r.json", true, &["--repo", repo]);
            assert_eq!(said.code, want, "{patterns:?}, {repo}: {}", said.out);
            assert_eq!(said.warnings.contains(SAYS), out, "{}", said.warnings);
        }
        // One that the patterns do not leave out is an edit beside them.
        d.git(&["update-index", "--skip-worktree", "readme.md"]);
        std::fs::remove_file(d.path("repo/readme.md")).unwrap();
        d.verify(git, "", "r.json", &[]);
        let named = d.json("r.json")["manifest"]["uncommitted"].to_string();
        assert!(named.contains("readme.md"), "{patterns:?}, {git}: {named}");
    }
}

// --------------------------------------- requirements that are told apart

/// Tests and contracts name a requirement in any case of the letters, so that
/// of `R1` and `r1`, or of `R1` given twice, the one was met by the tests of
/// the other.
// @req(CP-78)
#[test]
fn two_requirements_do_not_have_the_same_id() {
    let with = |id: &str| {
        format!(
            "{CONFIG}[[requirements]]\nid = \"{id}\"\ntitle = \"refunds\"\nfiles = [\"lib.py\"]\n"
        )
    };
    for (id, same) in [("r1", true), ("R1", true), ("R2", false), ("R10", false)] {
        let d = Dir::project("");
        d.write("repo/codeproof.toml", with(id)).commit();
        for command in ["verify", "scan"] {
            let (code, out) = d.run(&[command, "repo"]);
            assert_eq!(code == 2, same, "{command}, {id}: {out}");
            let named = format!("requirements `R1` and `{id}` have the same id");
            assert_eq!(out.contains(&named), same, "{command}, {id}: {out}");
        }
        // The change that puts it right can be looked at.
        d.write("repo/codeproof.toml", with("R3")).commit();
        let (code, out) = d.run(&["scan", "repo", "--diff", "HEAD~1"]);
        assert_eq!(code, 0, "{id}: {out}");
    }
}

// ------------------------------- requirements whose tests nobody saw run

/// The project, with a runner that names each test or only exits with 0.
fn seen_to_run(named: bool) -> Dir {
    let d = Dir::project("");
    if !named {
        d.write("repo/run.sh", "echo fine\n").commit();
    }
    d
}

fn rule(id: &str, checks: &str, more: &str) -> String {
    format!("[[rules]]\nid = \"{id}\"\nchecks = \"{checks}\"\n{more}\n")
}

const TRACED: &str = "min_level = \"traced\"";

/// Where the output of the runner names no test, a requirement is met by the
/// exit code of the suite, and a test that was never collected is no failure.
/// A strict gate took it, and only `evidence_level` told.
// @req(CP-78)
#[test]
fn a_strict_gate_asks_that_the_tests_of_a_requirement_were_seen_to_run() {
    let all = |more: &str| rule("all", "requirement.*", more);
    let whole = rule("whole", "software.verification", "");
    let suite = rule("suite", "tests.suite", "");
    let every = "require_all_checks_pass = true\n".to_string();
    let blocks = "on_inconclusive = \"block\"\n".to_string();
    let by_policy = "schema_version = \"2\"\nstrict = true\n".to_string();
    // (case, the policy, traced under strict, traced by default)
    let cases = [
        ("silent", all(""), 3, 0),
        ("silent, and it blocks", blocks + &all(""), 1, 0),
        ("the policy is strict", by_policy + &all(""), 3, 3),
        ("this requirement", rule("r", "requirement.R1", ""), 3, 0),
        ("among others", RULES.to_string(), 3, 0),
        ("of software", all("subject = \"software\""), 3, 0),
        (
            "another figure",
            all("metric = \"assertions\"\nmin = 1"),
            3,
            0,
        ),
        ("all checks are asked for", every.clone() + &suite, 3, 0),
        ("the verdict rests on it", whole.clone(), 3, 0),
        ("it asks for more", all("min_level = \"tested\""), 3, 3),
        (
            "one is silent",
            all("") + &rule("r", "requirement.R1", TRACED),
            3,
            0,
        ),
        ("CONTROL it says so", all(TRACED), 0, 0),
        ("CONTROL or for less", all("min_level = \"none\""), 0, 0),
        ("CONTROL beside the verdict", all(TRACED) + &whole, 0, 0),
        ("CONTROL beside all", every + &all(TRACED), 0, 0),
        ("CONTROL not asked for", suite.clone(), 0, 0),
        (
            "CONTROL of a model",
            suite.clone() + &all("subject = \"model\"\nmin_checks = 0"),
            0,
            0,
        ),
    ];
    for named in [false, true] {
        let d = seen_to_run(named);
        d.verify(true, "", "raw.json", &[]);
        d.converted("raw.json", "converted.json");
        let level = d.json("raw.json")["requirements"][0]["evidence_level"].clone();
        assert_eq!(level, if named { "tested" } else { "traced" });
        for (case, policy, strict, default) in &cases {
            for report in ["raw.json", "converted.json"] {
                for (is_strict, want) in [(true, *strict), (false, *default)] {
                    let said = d.gate(policy, report, is_strict, &[]);
                    let want = if named { 0 } else { want };
                    let what = format!("{case}, {report}, {named}, {is_strict}: {}", said.out);
                    assert_eq!(said.code, want, "{what}");
                    let unseen = "no result names the tests mapped to them";
                    let told = said.reasons.contains(unseen);
                    let own = policy.contains("\"tested\"");
                    assert_eq!(told, want != 0 && !own, "{what}");
                    if told {
                        for word in ["pytest -v", "[project] results", TRACED] {
                            assert!(said.out.contains(word), "{what}");
                        }
                    }
                    // A policy that asks for no requirement says nothing of
                    // them, and is told so.
                    let bare = policy == &suite || case.ends_with("of a model");
                    let warned = said.warnings.contains(unseen);
                    assert_eq!(warned, bare && is_strict && !named, "{what}");
                }
            }
        }
    }
}

/// What the requirement was met by is not always a test that a runner names.
// @req(CP-78)
#[test]
fn a_requirement_that_no_test_was_needed_for_is_not_refused() {
    let d = seen_to_run(false);
    let contract = "[[contracts]]\nname = \"c\"\nrequirement_id = \"r1\"\nkind = \"cli\"\ncommand = \"sh run.sh\"\n";
    d.write("repo/codeproof.toml", format!("{CONFIG}\n{contract}"));
    d.commit();
    let all = rule("all", "requirement.*", "");
    // A contract that was not run shows nothing.
    d.verify(true, "", "without.json", &[]);
    d.verify(true, "", "with.json", &["--run-contracts"]);
    d.converted("with.json", "converted.json");
    for (report, want) in [("without.json", 3), ("with.json", 0), ("converted.json", 0)] {
        let said = d.gate(&all, report, true, &[]);
        assert_eq!(said.code, want, "{report}: {}", said.out);
    }
    // Evidence of other tools, or of an earlier release.
    let head = d.git(&["rev-parse", "HEAD"]);
    let cases = [
        ("observed", json!({"evidence_level": "tested"}), 0),
        ("observed", json!({"evidence_level": "confirmed"}), 0),
        ("formal", json!({}), 0),
        ("observed", json!({"evidence_level": "traced"}), 3),
        ("static", json!({"evidence_level": "none"}), 3),
        ("observed", json!({}), 3),
        ("observed", json!({"evidence_level": "certain"}), 3),
    ];
    for (kind, attributes, want) in cases {
        let what = format!("{kind} {attributes}");
        let report = json!({"schema_version": "1.0.0", "tool_version": "1.0.0",
            "generated_at": "2026-12-27T00:00:00Z", "verdict": "pass",
            "subject": {"kind": "software", "name": "p", "version": head},
            "checks": [{"id": "requirement.R1", "title": "t", "kind": kind, "verdict": "pass",
                "measurements": {}, "attributes": attributes, "evidence": [], "reasons": []}]});
        d.write("other.json", report.to_string());
        d.ok(&["seal", "other.json", "--sign-key", KEY]);
        let said = d.gate(&all, "other.json", true, &[]);
        assert_eq!(said.code, want, "{what}: {}", said.out);
        assert_eq!(d.gate(&all, "other.json", false, &[]).code, 0, "{what}");
    }
}

/// A layer that states a level below `tested` where its base is silent takes
/// away what a strict gate asks for.
// @req(CP-78)
#[test]
fn a_layer_does_not_accept_less_than_the_base_of_a_requirement() {
    let same = |more: &str| rule("r", "requirement.*", more);
    let mine = |more: &str| rule("mine", "requirement.*", more);
    let one = |more: &str| rule("mine", "requirement.R1", more);
    let whole = || rule("whole", "software.*", "");
    let (none, tested) = ("min_level = \"none\"", "min_level = \"tested\"");
    let every = "require_all_checks_pass = true\n";
    // (case, the base's settings, its rules, the repository's, refused)
    let cases = [
        ("the same rule", "", same(""), same(TRACED), true),
        ("nothing at all", "", same(""), same(none), true),
        ("lower than stated", "", same(tested), same(TRACED), true),
        (
            "a new rule, all looked at",
            every,
            String::new(),
            mine(TRACED),
            true,
        ),
        (
            "a new rule, the verdict asked for",
            "",
            whole(),
            mine(TRACED),
            true,
        ),
        ("about one", "", whole(), one(TRACED), true),
        ("CONTROL at the floor", "", same(""), same(tested), false),
        ("CONTROL silent", "", same(""), same(""), false),
        (
            "CONTROL the base says so",
            "",
            same(TRACED),
            same(TRACED),
            false,
        ),
        (
            "CONTROL beside the verdict",
            "",
            whole() + &same(TRACED),
            one(TRACED),
            false,
        ),
        (
            "CONTROL the base still asks",
            every,
            same(""),
            mine(TRACED),
            false,
        ),
        (
            "CONTROL not looked at before",
            "",
            rule("s", "tests.suite", ""),
            mine(TRACED),
            false,
        ),
        (
            "CONTROL of a model",
            every,
            String::new(),
            mine("subject = \"model\"\nmin_level = \"traced\""),
            false,
        ),
    ];
    let d = seen_to_run(false);
    d.verify(true, "", "r.json", &[]);
    d.ok(&["keygen", "--out-dir", "org"]);
    let key = "org/codeproof-ed25519.pub.pem";
    let layer = |name: &str, settings: &str, rules: &str| {
        let text = format!("[policy]\nname = \"{name}\"\n{settings}{rules}");
        d.write(&format!("{name}.toml"), text);
        let sign = ["attest", "sign", "--purpose", "policy-layer", "--key"];
        let what = ["org/codeproof-ed25519.pem", &format!("{name}.toml")];
        d.ok(&[&sign[..], &what].concat());
    };
    let by_policy = "schema_version = \"2\"\nstrict = true\n";
    let files = ["base.toml", "repo.toml", "--layer-key", key];
    let to = ["--output", "merged.toml"];
    for (case, settings, base, repo, refused) in &cases {
        // Strict by the base, by the repository's layer, by the flag, by none.
        for strict in ["base", "repo", "flag", ""] {
            let of = |layer: &str| if strict == layer { by_policy } else { "" };
            layer("base", &format!("{}{settings}", of("base")), base);
            layer("repo", of("repo"), repo);
            // What is stated can be lowered by nobody.
            let stated = *case == "lower than stated";
            let what = format!("{case}, strict by {strict:?}");

            let (code, out) = d.run(&[&["policy", "resolve"][..], &files, &to].concat());
            let known = matches!(strict, "base" | "repo");
            assert_eq!(code != 0, *refused && (known || stated), "{what}: {out}");
            // It does not know the flag.
            assert_eq!(
                out.contains("min_level") && out.contains("loosens"),
                *refused,
                "{what}: {out}"
            );
            // Nor does whoever finds only the file, unless it says so.
            if code == 0 {
                let text = std::fs::read_to_string(d.path("merged.toml")).unwrap();
                let told = text.starts_with("# gate with --base-policy");
                assert_eq!(told, *refused, "{what}: {text}");
                let merged = codeproof::accept::policy::Policy::parse(&text);
                assert!(merged.is_ok(), "{what}: {text}");
            }

            let mut gate = vec![
                "gate",
                "--policy",
                "repo.toml",
                "--base-policy",
                "base.toml",
            ];
            gate.extend(["--layer-key", key, "--report", "r.json", "--repo", "repo"]);
            gate.extend(["--diff", "base", "--evidence-key", PUBLIC]);
            if strict == "flag" {
                gate.push("--strict");
            }
            let (code, out) = d.run(&gate);
            let refused = *refused && (!strict.is_empty() || stated);
            assert_eq!(code == 2, refused, "{what}: {out}");
            assert_eq!(out.contains("loosens"), refused, "{what}: {out}");
        }
    }
}

/// The first block of TOML after `heading` in the documentation.
fn documented(heading: &str) -> String {
    let text = include_str!("../docs/EVIDENCE_INTEGRITY.md");
    let after = text.split(heading).nth(1).unwrap();
    let block = after.split("```toml\n").nth(1).unwrap().split("```").next();
    block.unwrap().replace("[policy]\nname = \"release\"\n", "")
}

/// A placeholder in code that no requirement is about: the verification fails,
/// and each requirement is met.
fn failing(d: &Dir) {
    let later = "def later():\n    raise NotImplementedError(\"TODO\")\n";
    d.write("repo/later.py", later).commit();
    let args = ["verify", "repo", "--no-cache", "--sign-key", KEY];
    assert_eq!(d.run(&args).0, 1);
    let report = d.path("repo/.codeproof/report.json");
    std::fs::copy(report, d.path("fail.json")).unwrap();
    let report = d.json("fail.json");
    assert_eq!(report["verdict"], "fail");
    assert_eq!(report["requirements"][0]["status"], "verified");
}

/// The policy that the documentation shows for strict acceptance passes a
/// report of tests that were seen to run, and no other.
// @req(CP-78)
#[test]
fn the_documented_strict_policy_works() {
    let policy = documented("Switch it on in either place:");
    assert!(policy.contains("strict = true"), "{policy}");
    for (named, want) in [(true, 0), (false, 3)] {
        let d = seen_to_run(named);
        d.verify(true, "", "r.json", &[]);
        let said = d.gate(&policy, "r.json", true, &[]);
        assert_eq!(said.code, want, "{}", said.out);
    }
}

/// The reason for a refusal said to state the level in the same rule, about
/// requirements alone. Done so with the documented policy, nothing asked for
/// the verdict of the verification any more, and one that failed passed.
// @req(CP-78)
#[test]
fn what_a_refusal_says_keeps_what_the_policy_asks() {
    let strict = "schema_version = \"2\"\nstrict = true\n";
    let every = "require_all_checks_pass = true\n";
    let verdict = |more: &str| rule("verified", "software.verification", more);
    let level = |more: &str| rule("level", "requirement.*", &format!("{more}{TRACED}"));
    let first = documented("Switch it on in either place:");
    let rules = documented("### Requirements that count");
    // (case, the policy, what it is told, the policy after it)
    let cases = [
        (
            "as documented",
            first,
            "with two rules in place of this one",
            format!("{strict}{rules}"),
        ),
        (
            "with more in the rule",
            strict.to_string()
                + &rule(
                    "all",
                    "{software.verification,requirement.*}",
                    "kinds = [\"observed\"]",
                ),
            "asks for the same of `requirement.*`",
            strict.to_string()
                + &verdict("kinds = [\"observed\"]")
                + &level("kinds = [\"observed\"]\n"),
        ),
        (
            "the verdict alone",
            strict.to_string() + &verdict(""),
            "leave the rules as they are, and add one",
            strict.to_string() + &verdict("") + &level(""),
        ),
        (
            "all checks",
            format!("{strict}{every}"),
            "leave the rules as they are, and add one",
            format!("{strict}{every}") + &level(""),
        ),
        (
            "a rule about requirements",
            strict.to_string() + &verdict("") + &rule("r", "requirement.R*", ""),
            "with `min_level = \\\"traced\\\"` in that rule",
            strict.to_string() + &verdict("") + &rule("r", "requirement.R*", TRACED),
        ),
    ];
    let d = seen_to_run(false);
    d.verify(true, "", "pass.json", &[]);
    let before: Vec<Said> = (cases.iter())
        .map(|(_, policy, ..)| d.gate(policy, "pass.json", true, &[]))
        .collect();
    let after: Vec<Said> = (cases.iter())
        .map(|(.., policy)| d.gate(policy, "pass.json", true, &[]))
        .collect();
    failing(&d);
    for (((case, old, says, new), before), after) in cases.iter().zip(before).zip(after) {
        assert_eq!(before.code, 3, "{case}: {}", before.out);
        assert!(before.reasons.contains(says), "{case}: {}", before.reasons);
        assert_eq!(after.code, 0, "{case}: {}", after.out);
        for policy in [old, new] {
            let said = d.gate(policy, "fail.json", true, &[]);
            assert_eq!(said.outcome, "block", "{case}: {}", said.out);
        }
    }
}

/// A killed mutant shows that some test failed. The report does not say which
/// one, so it is no evidence that those of the requirement ran.
// @req(CP-78)
#[test]
fn killed_mutants_do_not_name_the_test_that_ran() {
    let d = Dir::project("");
    d.write("repo/run.sh", "grep -q 'a + b' lib.py\n").commit();
    d.verify(true, "", "r.json", &["--mutate"]);
    let requirement = &d.json("r.json")["requirements"][0];
    let killed = requirement["mutation_evidence"]["killed"].as_u64();
    assert!(killed.is_some_and(|n| n > 0), "{requirement}");
    assert_eq!(requirement["evidence_level"], "traced");
    let all = rule("all", "requirement.*", "");
    let said = d.gate(&all, "r.json", true, &[]);
    assert_eq!(said.code, 3, "{}", said.out);
    let why = "no result names the tests mapped to them";
    assert!(said.reasons.contains(why), "{}", said.reasons);
    assert_eq!(d.gate(&all, "r.json", false, &[]).code, 0);
}

/// Whoever reads a decision by another way than the gate's output: the export,
/// the check of a fix, and the overview of many repositories.
// @req(CP-78)
#[test]
fn a_requirement_nobody_saw_tested_is_told_to_whoever_reads_the_decision() {
    let d = seen_to_run(false);
    d.ok(&["keygen", "--out-dir", "gate"]);
    let policy = format!(
        "[policy]\nname = \"p\"\n{}",
        rule("all", "requirement.*", "")
    );
    let digest = codeproof::accept::evidence::sha256_hex(policy.as_bytes());
    d.write("policy.toml", policy);
    let decide = |report: &str, to: &str, strict: &[&str]| {
        let mut args = vec![
            "gate",
            "--policy",
            "policy.toml",
            "--policy-digest",
            &digest,
        ];
        args.extend(["--repo", "repo", "--diff", "base", "--evidence-key", PUBLIC]);
        args.extend([
            "--report",
            report,
            "--log",
            "log.jsonl",
            "--decision-out",
            to,
        ]);
        args.extend(["--sign-key", "gate/codeproof-ed25519.pem"]);
        d.run(&[&args[..], strict].concat())
    };
    std::fs::create_dir(d.path("reports")).unwrap();
    d.verify(true, "", "reports/traced.json", &[]);
    let (code, out) = decide("reports/traced.json", "before.json", &["--strict"]);
    assert_eq!(code, 3, "{out}");

    let export = |decision: &str| {
        let args = [
            "export",
            "intelos",
            "--decision",
            decision,
            "--output",
            "env.json",
        ];
        d.ok(&args);
        d.json("env.json")
    };
    let envelope = export("before.json");
    assert_eq!(envelope["status"], "inconclusive", "{envelope}");
    let why = "no result names the tests mapped to them";
    assert!(envelope.to_string().contains(why), "{envelope}");

    // The report itself passed: that is what the overview is about. When it
    // is gone, the decision that did not accept it is all that is left.
    let overview = || {
        d.write("repos.txt", "p reports\n");
        let args = [
            "fleet",
            "report",
            "--repos",
            "repos.txt",
            "--log",
            "log.jsonl",
        ];
        d.ok(&[&args[..], &["--format", "json", "--output", "fleet.json"]].concat());
        d.json("fleet.json")
    };
    let all = overview();
    assert_eq!(all["repositories"][0]["latest"]["verdict"], "pass", "{all}");

    // A gate that is not strict accepts the same report. That is no fix.
    let (code, out) = decide("reports/traced.json", "lax.json", &[]);
    assert_eq!(code, 0, "{out}");
    let named = "echo 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n";
    d.write("repo/run.sh", named).commit();
    d.verify(true, "", "reports/tested.json", &[]);
    let (code, out) = decide("reports/tested.json", "after.json", &["--strict"]);
    assert_eq!(code, 0, "{out}");
    for (fresh, fixed) in [("lax.json", false), ("after.json", true)] {
        let key = "gate/codeproof-ed25519.pub.pem";
        let args = ["remediation", "--original", "before.json", "--fresh", fresh];
        let more = ["--gate-key", key, "--repo", "repo", "--output", "fix.json"];
        let (_, out) = d.run(&[&args[..], &more].concat());
        let fix = d.json("fix.json");
        let checks = fix["checks"].as_array().unwrap();
        let strict = |c: &&Value| c["id"].as_str().unwrap().ends_with("protection_as_strict");
        let strict = checks.iter().find(strict).unwrap();
        assert_eq!(strict["verdict"] == "pass", fixed, "{fresh}: {out}");
    }
    assert_eq!(export("after.json")["status"], "pass");
}

/// The results that a run writes are no input of it, and were taken for one
/// from the second run on. Of any other file that git does not track the
/// message says that it can be the reason.
// @req(CP-78)
#[test]
fn what_a_run_writes_again_is_no_other_input() {
    let xml = "echo x >> ../runs\nn=$(($(wc -c < ../runs)))\necho \"<testsuite name='t$n' tests='1'><testcase classname='test_lib' file='test_lib.py' name='test_add' time='0.01'/></testsuite>\" > r.xml\n";
    let log = "echo x >> out.log\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n";
    let results = CONFIG.replace("[[req", "results = [\"*.xml\"]\n[[req");
    // (case, what runs, the configuration, what strict says of the second run)
    for (case, run, config, want) in [
        ("results", xml, results.as_str(), 0),
        ("a log", log, CONFIG, 3),
    ] {
        let d = Dir::project("");
        d.write("repo/run.sh", run)
            .write("repo/codeproof.toml", config)
            .commit();
        d.write("repo/notes.txt", "there from the start\n")
            .write("repo/older.xml", "<not-of-this-run/>\n");
        d.verify(false, "", "first.json", &[]);
        let said = d.gate(RULES, "first.json", true, &[]);
        assert_eq!(said.code, 0, "{case}: {}", said.out);
        d.verify(false, "", "second.json", &[]);
        let said = d.gate(RULES, "second.json", true, &[]);
        assert_eq!(said.code, want, "{case}: {}", said.out);
        assert_eq!(d.gate(RULES, "second.json", false, &[]).code, 0, "{case}");
        if want != 0 {
            let names = "Git does not track out.log, ";
            assert!(said.reasons.contains(names), "{case}: {}", said.reasons);
            // As it says.
            d.write("repo/.gitignore", ".codeproof/\nout.log\n")
                .commit();
            d.verify(false, "", "third.json", &[]);
            let said = d.gate(RULES, "third.json", true, &[]);
            assert_eq!(said.code, 0, "{case}: {}", said.out);
        }
        // Another file is an input as before.
        d.verify(false, "", "last.json", &[]);
        d.write("repo/data.txt", "bad\n");
        d.git(&["commit", "-q", "-m", "c", "data.txt"]);
        let said = d.gate(RULES, "last.json", true, &[]);
        assert_eq!(said.code, 3, "{case}: {}", said.out);
    }
}

/// A gate does not know which file `verify --config` named. Source files that
/// this one excludes were called unknown, although the report has them.
// @req(CP-78)
#[test]
fn source_files_that_another_configuration_excludes() {
    let d = Dir::project("");
    let excluding = CONFIG.replace("[project]\n", "[project]\nexclude = [\"gen/**\"]\n");
    std::fs::remove_file(d.path("repo/codeproof.toml")).unwrap();
    d.write("repo/ci/codeproof.toml", &excluding).commit();
    d.write("repo/gen/g.py", "x = 1\n");
    let named = ["--config", "repo/ci/codeproof.toml"];
    d.verify(true, "", "r.json", &named);
    assert_eq!(d.json("r.json")["manifest"]["uncommitted"], json!([]));
    let gate = |report: &str| d.gate(RULES, report, true, &[]);
    assert_eq!(gate("r.json").code, 0, "{}", gate("r.json").out);
    d.write("repo/changed.txt", "lib.py\n")
        .write("repo/decision.json", "{}");
    assert_eq!(gate("r.json").code, 0, "{}", gate("r.json").out);
    // Not what the report had.
    d.write("repo/gen/g.py", "x = 2\n");
    let said = gate("r.json");
    assert_eq!(said.code, 3, "{}", said.out);
    for word in ["gen/g.py", "/repo/codeproof.toml", "verify --config"] {
        assert!(said.reasons.contains(word), "{word}: {}", said.reasons);
    }
    // As it says.
    d.write("repo/codeproof.toml", &excluding);
    d.git(&["add", "codeproof.toml"]);
    d.git(&["commit", "-q", "-m", "c"]);
    d.verify(true, "", "r.json", &named);
    d.write("repo/gen/g.py", "x = 3\n");
    assert_eq!(gate("r.json").code, 0, "{}", gate("r.json").out);
}

/// A pipeline for a pull request checks out the merge of it. The report of
/// that commit counts there, and that of the branch does not.
// @req(CP-78)
#[test]
fn a_merge_commit_in_a_pipeline_has_a_report_of_its_own() {
    let d = Dir::project("");
    d.git(&["checkout", "-q", "-b", "change"]);
    d.write("repo/readme.md", "changed\n").commit();
    d.verify(true, "", "branch.json", &[]);
    d.git(&["checkout", "-q", "-b", "main", "base"]);
    d.write("repo/other.md", "1\n").commit();
    let base = d.git(&["rev-parse", "HEAD"]);
    d.git(&["merge", "-q", "--no-ff", "-m", "m", "change"]);
    let merge = d.git(&["rev-parse", "HEAD"]);
    d.git(&["checkout", "-q", "--detach", &merge]);
    d.git(&["tag", "-f", "base", &base]);
    d.verify(true, "", "merge.json", &[]);
    d.verify(false, "", "none.json", &[]);
    d.verify(false, "", "none.json", &[]);
    for (report, want) in [("merge.json", 0), ("none.json", 0), ("branch.json", 1)] {
        let said = d.gate(RULES, report, true, &[]);
        assert_eq!(said.code, want, "{report}: {}", said.out);
    }
    // The one that names no commit counts for these files alone.
    d.write("repo/data.txt", "good\nmore\n").commit();
    for (report, want) in [("merge.json", 1), ("none.json", 3)] {
        let said = d.gate(RULES, report, true, &[]);
        assert_eq!(said.code, want, "{report}: {}", said.out);
    }
}
