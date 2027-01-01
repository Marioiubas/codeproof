//! 1.0.0-rc.7: which commit a name means, when no test ran, which text V8
//! measured, what a workspace's links reach, and what a taken port says of a
//! mutant (CP-75, the execution part of the 1.0.0-rc.6 audit). Every refusal
//! is checked beside a control. What runners print was recorded, so that no
//! runner is needed here.

use codeproof::git::resolve_commit;
use codeproof::runner::{detect_zero_tests, no_test_ran};
use codeproof::runtime::load_runtime_coverage;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo {
    dir: tempfile::TempDir,
}

impl Repo {
    fn new() -> Self {
        let r = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(r.path("")).unwrap();
        r.git(&["init", "-q", "-b", "main"]);
        r
    }

    /// `rel` in the repository, which is not the temporary directory itself.
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("repo").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.path(""), args)
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-qm", "c", "--allow-empty"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .current_dir(self.path(""));
        c
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        finish(self.command(args))
    }

    /// The report on standard output, and the exit code.
    #[cfg(unix)]
    fn json(&self, args: &[&str]) -> (i32, Value) {
        let o = self.command(args).output().unwrap();
        let report = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
        (o.status.code().unwrap_or(-1), report)
    }
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(["-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn finish(mut c: Command) -> (i32, String) {
    let o = c.output().unwrap();
    let text = [o.stdout, o.stderr].concat();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[cfg(unix)]
fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A pull request that empties a test, as a job sees it: `pr` is checked
/// out, and the branches of the remote are at the commit it started from.
/// Returns that commit and the head.
fn pull_request() -> (Repo, String, String) {
    let r = Repo::new();
    r.write("calc.py", "def add(a, b):\n    return a + b\n");
    r.write(
        "test_calc.py",
        "from calc import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    );
    r.write(
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"echo 1 passed\"\n",
    );
    let base = r.commit();
    r.git(&["checkout", "-qb", "pr"]);
    r.write("test_calc.py", "def test_add():\n    assert True\n");
    let head = r.commit();
    let url = r.path("").display().to_string();
    r.git(&["remote", "add", "origin", &url]);
    r.git(&["update-ref", "refs/remotes/origin/main", &base]);
    r.git(&["update-ref", "refs/remotes/origin/team/base", &base]);
    r.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    (r, base, head)
}

// E1: git takes `origin/main` for the tag before it takes it for the branch
// of the remote, so who could push a tag chose what a change was compared
// with: with itself, and nothing was found.
// @req(CP-75)
#[test]
fn a_name_that_can_mean_two_commits_is_refused() {
    let (r, base, head) = pull_request();
    let refused = |name: &str, needles: &[&str]| {
        let e = resolve_commit(&r.path(""), name).expect_err(name);
        let e = format!("{e:#}");
        for n in needles {
            assert!(e.contains(n), "{name}: no {n:?} in {e}");
        }
        assert!(e.contains("commit id"), "{name}: {e}");
    };
    let means = |name: &str, commit: &str| {
        let got = resolve_commit(&r.path(""), name).map_err(|e| format!("{e:#}"));
        assert_eq!(got.as_deref(), Ok(commit), "{name}");
    };
    // (what is made, the name, whether it is refused with it)
    let short = &base[..7];
    let table: &[(&[&str], &str, &[&str])] = &[
        (
            &["tag", "origin/main"],
            "origin/main",
            &[
                "refs/tags/origin/main",
                "refs/remotes/origin/main",
                "ambiguous",
            ],
        ),
        (
            &["tag", "-a", "-m", "x", "origin/main"],
            "origin/main~0",
            &["refs/tags/origin/main"],
        ),
        (
            &["branch", "origin/main"],
            "origin/main",
            &["refs/heads/origin/main"],
        ),
        (
            &["tag", "main"],
            "main",
            &["refs/tags/main", "refs/heads/main"],
        ),
        // No branch of this name is here: only that of the remote.
        (
            &["tag", "team/base"],
            "team/base",
            &["refs/tags/team/base", "refs/remotes/origin/team/base"],
        ),
        (&["tag", "origin"], "origin", &["refs/tags/origin"]),
        // Alone, and in the place of what is not here.
        (
            &["tag", "origin/next"],
            "origin/next",
            &["fetch the branch"],
        ),
        (
            &["branch", "origin/next"],
            "origin/next",
            &["fetch the branch"],
        ),
        (
            &["tag", "refs/remotes/origin/next"],
            "origin/next",
            &["refs/tags"],
        ),
        (
            &["tag", "heads/next"],
            "heads/next",
            &["refs/tags/heads/next"],
        ),
        (&["tag", short], short, &["abbreviated"]),
        (&["tag", "ORIG_HEAD"], "ORIG_HEAD", &["refs/tags/ORIG_HEAD"]),
    ];
    for (make, name, needles) in table {
        r.git(make);
        if *name == "origin/next" && make[1].starts_with("refs/") {
            // Git finds such a tag by no short name.
            let e = resolve_commit(&r.path(""), name).expect_err(name);
            assert!(format!("{e:#}").contains("does not name a commit"), "{e:#}");
        } else {
            refused(name, needles);
        }
        let what = make.last().unwrap();
        if make[0] == "tag" {
            means(&format!("refs/tags/{what}"), &head);
            r.git(&["tag", "-d", what]);
        } else {
            means(&format!("refs/heads/{what}"), &head);
            r.git(&["branch", "-qD", what]);
        }
        // Without it, the name means what it did.
        match *name {
            "origin/next" | "heads/next" | "ORIG_HEAD" | "team/base" => {}
            name => means(name, &base),
        }
    }
    // A commit found by what its message says is chosen by who writes it.
    refused(":/c", &["message"]);
    refused("HEAD^{/c}", &["message"]);
    // A tag with the full name of a branch that is not here.
    r.git(&["tag", "refs/remotes/origin/gone"]);
    assert!(resolve_commit(&r.path(""), "refs/remotes/origin/gone").is_err());
    assert!(resolve_commit(&r.path(""), "origin/gone").is_err());
    // Nor of one that is called as what git keeps itself, or describes.
    for name in ["refs/heads/OLD_HEAD", "refs/remotes/origin/v1-2-gabc1234"] {
        r.git(&["tag", name]);
        let e = resolve_commit(&r.path(""), name).expect_err(name);
        assert!(format!("{e:#}").contains("does not name a commit"), "{e:#}");
        means(&format!("refs/tags/{name}"), &head);
        r.git(&["branch", name.rsplit('/').next().unwrap(), &base]);
    }
    means("refs/heads/OLD_HEAD", &base);

    // Two names of one commit are no question.
    r.git(&["tag", "origin/main", &base]);
    means("origin/main", &base);
}

// E1, what must go on: every way to name a base that can mean only one.
// @req(CP-75)
#[test]
fn a_name_that_means_one_commit_still_does() {
    let (r, base, head) = pull_request();
    r.git(&["tag", "v1.2.0", &base]);
    r.git(&["tag", "-a", "-m", "release", "v1.2.1", &base]);
    r.git(&["tag", "same", &base]);
    r.git(&["branch", "same", &base]);
    r.git(&["branch", "rel/2026-12", &base]);
    r.git(&["branch", "20261223", &base]);
    r.git(&["config", "branch.pr.remote", "origin"]);
    r.git(&["config", "branch.pr.merge", "refs/heads/main"]);
    r.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ]);
    let short = &base[..8];
    let table = [
        (base.as_str(), &base),
        (short, &base),
        ("HEAD", &head),
        ("@", &head),
        ("HEAD~1", &base),
        ("HEAD^", &base),
        ("@{u}", &base),
        ("pr@{upstream}", &base),
        ("main", &base),
        ("pr", &head),
        ("pr~1", &base),
        ("refs/heads/main", &base),
        ("heads/main", &base),
        ("origin", &base),
        ("origin/main", &base),
        ("origin/main~0", &base),
        ("origin/team/base", &base),
        ("refs/remotes/origin/main", &base),
        ("remotes/origin/main", &base),
        ("v1.2.0", &base),
        ("v1.2.1", &base),
        ("v1.2.1^{}", &base),
        ("v1.2.1^{commit}", &base),
        ("tags/v1.2.1", &base),
        ("same", &base),
        ("rel/2026-12", &base),
        ("20261223", &base),
    ];
    let check = |dir: &Path, name: &str, commit: &str| {
        let got = resolve_commit(dir, name).map_err(|e| format!("{e:#}"));
        assert_eq!(got.as_deref(), Ok(commit), "{name}");
    };
    for (name, commit) in table {
        check(&r.path(""), name, commit);
    }
    // A detached and shallow checkout, as jobs have it.
    let url = format!("file://{}", r.path("").display());
    let url = url.trim_end_matches('/');
    let co = r.dir.path().join("co");
    std::fs::create_dir(&co).unwrap();
    git_in(&co, &["init", "-q"]);
    git_in(&co, &["remote", "add", "origin", url]);
    git_in(
        &co,
        &[
            "fetch",
            "-q",
            "--depth=1",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );
    git_in(
        &co,
        &["fetch", "-q", "--depth=1", "origin", "refs/heads/pr"],
    );
    git_in(&co, &["checkout", "-q", "FETCH_HEAD"]);
    for (name, commit) in [
        ("origin/main", &base),
        (&base, &base),
        ("FETCH_HEAD", &head),
        ("HEAD", &head),
    ] {
        check(&co, name, commit);
    }
}

// E1: each command that takes a base went by git's choice.
// @req(CP-75)
#[test]
fn every_command_refuses_a_base_that_is_not_clear() {
    let (r, base, _) = pull_request();
    r.write("policy.toml", "[policy]\nname = \"p\"\n");
    r.run(&["verify", "."]);
    let commands: &[&[&str]] = &[
        &["scan", ".", "--diff"],
        &["verify", ".", "--no-artifact", "--diff"],
        &["mutate", ".", "--diff"],
        &["impact", ".", "--base"],
        &[
            "gate",
            "--repo",
            ".",
            "--policy",
            "policy.toml",
            "--report",
            ".codeproof/report.json",
            "--diff",
        ],
    ];
    let with = |command: &[&str], base: &str| {
        let mut args = command.to_vec();
        args.push(base);
        r.run(&args)
    };
    let (code, out) = with(commands[0], "origin/main");
    assert!(code == 1 && out.contains("test_calc.py"), "{code} {out}");
    // Which commit it is can be seen.
    assert!(out.contains(&base), "{out}");
    for command in commands {
        let (_, out) = with(command, "origin/main");
        assert!(!out.contains("ambiguous"), "{command:?}: {out}");
    }
    r.git(&["tag", "origin/main"]);
    for command in commands {
        let (code, out) = with(command, "origin/main");
        assert!(code == 2, "{command:?}: {code} {out}");
        assert!(out.contains("refs/tags/origin/main"), "{command:?}: {out}");
        let (_, out) = with(command, "refs/remotes/origin/main");
        assert!(!out.contains("ambiguous"), "{command:?}: {out}");
    }
    r.write("codeproof.toml", "[workspace]\nmembers = [\"a\"]\n");
    r.write("a/calc.py", "x = 1\n");
    let (code, out) = with(&["verify", ".", "--affected"], "origin/main");
    assert!(code == 2 && out.contains("ambiguous"), "{code} {out}");
}

/// What the Buildkite hook asks CodeProof for, in a clone of `r`.
#[cfg(unix)]
fn hook(r: &Repo, co: &Path, env: &[(&str, &str)]) -> (i32, String) {
    let plugin = r.dir.path().join("plugin");
    let hook = plugin.join("integrations/buildkite/hooks/command");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/buildkite/hooks/command");
    script(&hook, &std::fs::read_to_string(source).unwrap());
    script(
        &plugin.join("scripts/install.sh"),
        "printf '#!/bin/sh\\necho \"ran $*\"\\n' > \"$CODEPROOF_INSTALL_DIR/codeproof\"\nchmod 755 \"$CODEPROOF_INSTALL_DIR/codeproof\"\n",
    );
    // macOS has bash 3.2: `HOOK_BASH=/path/to/it` runs the hook in that.
    let mut c = Command::new(std::env::var("HOOK_BASH").unwrap_or_else(|_| "bash".into()));
    c.arg(&hook).current_dir(co);
    for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("BUILDKITE")) {
        c.env_remove(k);
    }
    c.envs(env.iter().copied());
    finish(c)
}

// E1: `git fetch origin main` takes the tag `main` of the server first. And
// the action with a `base` of its own goes through the same rule.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn the_integrations_name_the_branch_in_full() {
    let (r, base, head) = pull_request();
    let url = format!("file://{}", r.path("").display());
    let url = url.trim_end_matches('/').to_string();
    let co = r.dir.path().join("co");
    git_in(
        r.dir.path(),
        &["clone", "-q", "--no-tags", "-b", "pr", &url, "co"],
    );
    const PR: &str = "BUILDKITE_PULL_REQUEST_BASE_BRANCH";
    const SET: &str = "BUILDKITE_PLUGIN_CODEPROOF_BASE";
    let compares = |key: &str, value: &str, with: &str| {
        let (code, out) = hook(&r, &co, &[(key, value)]);
        assert!(
            code == 0 && out.contains(&format!("--diff {with} ")),
            "{key}={value}: {code} {out}"
        );
    };
    let refuses = |key: &str, value: &str, why: &str| {
        let (code, out) = hook(&r, &co, &[(key, value)]);
        assert!(
            code == 2 && out.contains(why) && !out.contains("ran "),
            "{key}={value}: {code} {out}"
        );
    };
    compares(PR, "main", &base);
    compares(SET, "main", &base);
    r.git(&["tag", "main", &head]);
    r.git(&["tag", "-a", "-m", "x", "v1.2.1", &base]);
    r.git(&["tag", "-a", "-m", "x", "both", &base]);
    r.git(&["branch", "both", &base]);
    compares(PR, "main", &base);
    refuses(SET, "main", "at different commits");
    compares(SET, "refs/heads/main", &base);
    compares(SET, "both", &base);
    compares(SET, "v1.2.1", &base);
    compares(SET, "refs/tags/v1.2.1", &base);
    compares(SET, &base, &base);
    refuses(PR, "gone", "commit id");
    // A tag in place of the branch, on the server and in the clone.
    r.git(&["tag", "gone", &head]);
    refuses(PR, "gone", "commit id");
    git_in(&co, &["tag", "origin/gone", &head]);
    refuses(PR, "gone", "commit id");
    // A full name is no more than a name to the server: with the tag
    // `refs/tags/refs/heads/gone` it finds that.
    for name in ["refs/heads/gone", "refs/remotes/origin/main"] {
        r.git(&["tag", name, &head]);
    }
    refuses(PR, "gone", "commit id");
    refuses(SET, "refs/heads/gone", "commit id");
    compares(SET, "refs/remotes/origin/main", &base);
    // And a ref that a clone has can be pushed to the server as well.
    r.git(&["update-ref", "refs/remotes/origin/main", &head]);
    compares(SET, "refs/remotes/origin/main", &base);
    compares(PR, "main", &base);
    // The server can call any ref by its own name.
    r.git(&["update-ref", "refs/changes/7", &base]);
    compares(SET, "refs/changes/7", &base);
    refuses(SET, "refs/changes/8", "commit id");
    // What only a clone calls so is not asked for: the server can have it
    // from anyone.
    const UP: &str = "refs/remotes/upstream/main";
    for name in [UP, "refs/prefetch/remotes/up/main", "refs/ci/base"] {
        git_in(&co, &["update-ref", name, &base]);
        compares(SET, name, &base);
        r.git(&["update-ref", name, &head]);
        compares(SET, name, &base);
        git_in(&co, &["update-ref", "-d", name]);
    }
    refuses(SET, UP, "the server is not asked");
    refuses(
        SET,
        "refs/prefetch/remotes/up/main",
        "the server is not asked",
    );
    // Nor is `HEAD` the branch of that name.
    r.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
    r.git(&["update-ref", "refs/heads/HEAD", &head]);
    r.git(&["update-ref", "refs/tags/HEAD", &head]);
    compares(SET, "HEAD", &base);
    compares(SET, "refs/remotes/origin/HEAD", &base);
    r.git(&["update-ref", "-d", "refs/heads/HEAD"]);
    r.git(&["update-ref", "-d", "refs/tags/HEAD"]);
    r.git(&["symbolic-ref", "HEAD", "refs/heads/pr"]);
    // The branch as it is now, not as the clone knew it.
    r.git(&["branch", "later", &base]);
    git_in(&co, &["update-ref", "refs/remotes/origin/later", &head]);
    compares(PR, "later", &base);
    compares(SET, "refs/remotes/origin/later", &base);
    // Offline, what the clone has of the branch counts, and not that tag.
    git_in(&co, &["tag", "origin/main", &head]);
    git_in(&co, &["remote", "set-url", "origin", "file:///nowhere"]);
    compares(PR, "main", &base);
    compares(SET, "refs/remotes/origin/main", &base);
    compares(SET, &base, &base);

    // The action.
    r.git(&["tag", "-d", "main", "refs/remotes/origin/main"]);
    r.git(&["update-ref", "refs/remotes/origin/main", &base]);
    let temp = r.dir.path().join("temp");
    std::fs::create_dir(&temp).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_codeproof")).parent().unwrap();
    let verdict = |base: &str| {
        std::fs::write(temp.join("out"), "").unwrap();
        let mut c = Command::new("bash");
        c.args(["-c", &action_step("Run CodeProof")])
            .current_dir(r.path(""))
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("RUNNER_TEMP", &temp)
            .env("GITHUB_OUTPUT", temp.join("out"))
            .env("GITHUB_STEP_SUMMARY", temp.join("summary"))
            .env("CP_PATH", ".")
            .env("CP_MODE", "scan")
            .env("CP_BASE", base)
            .env("CP_BASE_GIVEN", base)
            .env("CP_FAIL_ON", "fail")
            .env("CP_MUTATE", "false")
            .env("CP_ANNOTATE", "false")
            .env("CP_SARIF", temp.join("c.sarif"));
        finish(c);
        std::fs::read_to_string(temp.join("out")).unwrap()
    };
    for name in ["origin/main", &base] {
        assert!(verdict(name).contains("verdict=FAIL"), "{name}");
    }
    r.git(&["tag", "origin/main", &head]);
    assert!(verdict("origin/main").contains("verdict=ERROR"));
    assert!(verdict(&base).contains("verdict=FAIL"));
}

/// The script of a step of the GitHub Action.
#[cfg(unix)]
fn action_step(step: &str) -> String {
    let yml =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("action.yml")).unwrap();
    let mut lines = yml
        .lines()
        .skip_while(|l| l.trim() != format!("- name: {step}"));
    assert!(lines.next().is_some(), "no step {step:?} in action.yml");
    let mut lines = lines.skip_while(|l| l.trim() != "run: |");
    lines.next().expect("a run block");
    let indent = |l: &str| l.len() - l.trim_start().len();
    let body: Vec<&str> = lines.collect();
    let first = indent(body[0]);
    body.iter()
        .take_while(|l| l.trim().is_empty() || indent(l) >= first)
        .map(|l| l.get(first..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

// E2: of these the runner says itself that none ran, and it passed.
// @req(CP-75)
#[test]
fn a_run_that_says_it_ran_none_in_other_words_is_believed() {
    // (runner, output, whether no test ran)
    let table: &[(&str, &str, bool)] = &[
        (
            "pytest --co",
            "test_a.py::test_a\n\n1 test collected in 0.01s\n",
            true,
        ),
        (
            "pytest --co",
            "<Module test_a.py>\n  <Function test_a>\n\n========================== 1 test collected in 0.02s ===========================\n",
            true,
        ),
        (
            "pytest",
            "no tests collected (1 deselected) in 0.02s\n",
            true,
        ),
        (
            "pytest",
            "collected 1 item\n\ntest_a.py .            [100%]\n\n===== 1 passed in 0.01s =====\n",
            false,
        ),
        ("a program's own help", "usage: pay [--dry-run]\n", false),
        ("a program's own version", "pay 1.4.0\n", false),
        ("a program's own version", "1.4.0\n", false),
        (
            "jest -o",
            "No tests found related to files changed since last commit.\nPress `a` to run all tests, or run Jest with `--watchAll`.\n",
            true,
        ),
        (
            "jest --changedSince",
            "No tests found related to files changed since \"HEAD\".\n",
            true,
        ),
        ("jest -f", "No failed test found.\n", true),
        (
            "jest --json",
            "{\"numFailedTests\":0,\"numPassedTests\":0,\"numPendingTests\":1,\"numTotalTests\":1,\"success\":true}\n",
            true,
        ),
        (
            "jest --json",
            "{\"numFailedTests\":0,\"numPassedTests\":2,\"numPendingTests\":1,\"numTotalTests\":3,\"success\":true}\n",
            false,
        ),
        (
            "vitest --changed",
            "No changed files found, exiting with code 0\n",
            true,
        ),
        (
            "vitest: tap",
            "TAP version 13\n1..1\nok 1 - calc.test.js # SKIP {\n    1..1\n    ok 1 - adds # SKIP\n}\n",
            true,
        ),
        (
            "vitest: tap",
            "TAP version 13\n1..1\nok 1 - calc.test.js # time=3ms {\n    1..2\n    ok 1 - adds # time=1ms\n    ok 2 - subtracts # SKIP\n}\n",
            false,
        ),
        (
            "mocha -R json",
            "{\n  \"stats\": {\n    \"suites\": 0,\n    \"tests\": 0,\n    \"passes\": 0,\n    \"pending\": 0,\n    \"failures\": 0\n  }\n}\n",
            true,
        ),
        (
            "mocha -R json",
            "{\n  \"stats\": {\n    \"suites\": 0,\n    \"tests\": 1,\n    \"passes\": 1,\n    \"pending\": 0,\n    \"failures\": 0\n  }\n}\n",
            false,
        ),
        (
            "mocha -R json-stream",
            "[\"start\",{\"total\":0}]\n[\"end\",{\"suites\":0,\"tests\":0,\"passes\":0,\"pending\":0,\"failures\":0}]\n",
            true,
        ),
        (
            "mocha -R json-stream",
            "[\"start\",{\"total\":1}]\n[\"end\",{\"suites\":0,\"tests\":1,\"passes\":1,\"pending\":0,\"failures\":0}]\n",
            false,
        ),
        (
            "mocha -R xunit",
            "<testsuite name=\"Mocha Tests\" tests=\"0\" failures=\"0\" errors=\"0\" skipped=\"0\" time=\"0.001\">\n</testsuite>\n",
            true,
        ),
        (
            "mocha -R xunit",
            "<testsuite name=\"Mocha Tests\" tests=\"2\" failures=\"0\" errors=\"0\" skipped=\"1\" time=\"0.001\">\n</testsuite>\n",
            false,
        ),
        (
            "playwright",
            "\nRunning 5 tests using 1 worker\n\n  2 skipped\n",
            true,
        ),
        (
            "playwright",
            "\nRunning 5 tests using 1 worker\n\n  2 skipped\n  3 passed (4.1s)\n",
            false,
        ),
        ("ava", "\n  - [skip] x\n  ─\n\n  1 test skipped\n", true),
        (
            "ava",
            "\n  - [skip] x\n  ─\n\n  2 tests passed\n  1 test skipped\n",
            false,
        ),
        (
            "tape",
            "TAP version 13\n\n1..0\n# tests 0\n# pass  0\n\n# ok\n",
            true,
        ),
        (
            "tape",
            "TAP version 13\n# adds\nok 1 is three\n\n1..1\n# tests 1\n# pass  1\n\n# ok\n",
            false,
        ),
        ("cucumber", "0 scenarios\n0 steps\n0m00.001s\n", true),
        (
            "cucumber",
            "1 scenario (1 skipped)\n1 step (1 skipped)\n",
            true,
        ),
        ("cucumber", "2 scenarios (1 skipped, 1 passed)\n", false),
        (
            "cargo test --no-run",
            "   Compiling x v0.1.0\n    Finished `test` profile\n  Executable unittests src/lib.rs (target/debug/deps/x-1f)\n",
            true,
        ),
        (
            "cargo test -- --list",
            "adds: test\n\n1 test, 0 benchmarks\n   Doc-tests x\n0 tests, 0 benchmarks\n",
            true,
        ),
        (
            "cargo, and no doc test",
            "running 1 test\ntest adds ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored\n\n   Doc-tests x\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n",
            false,
        ),
        ("go test", "ok  \tx\t0.004s\n", false),
        (
            "gradle test --dry-run",
            ":compileJava SKIPPED\n:test SKIPPED\n\nBUILD SUCCESSFUL in 1s\n",
            true,
        ),
        (
            "gradle test",
            "> Task :compileJava\n> Task :test\n\nBUILD SUCCESSFUL in 1s\n",
            false,
        ),
        (
            "ctest -N",
            "Test project /b\n  Test #1: adds\n\nTotal Tests: 1\n",
            true,
        ),
        (
            "dotnet test -t",
            "The following Tests are available:\n    A.Adds\n",
            true,
        ),
        (
            "phpunit --list-tests",
            "PHPUnit 11.0.0\n\nAvailable tests:\n - PayTest::testAdds\n",
            true,
        ),
        // What says nothing of tests is no zero.
        ("mvn -q", "", false),
        ("a wrapper", "all good\n", false),
        ("a wrapper", "No tests ran longer than 5 s\n", false),
        // Of several packages, one that ran some is enough.
        (
            "a monorepo",
            "packages/a test: No tests found related to files changed since last commit.\npackages/b test: Tests:       3 passed, 3 total\n",
            false,
        ),
        (
            "a monorepo",
            "No test files found, exiting with code 0\n Tests  3 passed (3)\n",
            false,
        ),
        (
            "a monorepo",
            "1 test collected in 0.01s\n3 passed in 0.10s\n",
            false,
        ),
        (
            "a monorepo that changed nothing",
            "No projects matched the filters in \"/r\"\n",
            true,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, output, none) in table {
        for (out, err) in [(output, &""), (&"", output)] {
            if detect_zero_tests(out, err) != *none {
                wrong.push(format!("{what}, not {none}: {output}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The rules for E2 let points and lines of a run count as tests that ran, and
// some of these cancelled the sum of the runner itself. Each of these was a
// zero in 1.0.0-rc.6, and has to stay one whatever stands around it.
// @req(CP-75)
#[test]
fn a_runners_own_sum_decides() {
    const SUITE: &str = "TAP version 13\n# Subtest: s\nok 1 - s\n  ---\n  duration_ms: 0.9\n  type: 'suite'\n  ...\n1..1\n# tests 0\n# suites 1\n# pass 0\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n";
    const TODO: &str = "TAP version 13\n# Subtest: adds\nnot ok 1 - adds # TODO\n  ---\n  duration_ms: 0.6\n  type: 'test'\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 0\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 1\n";
    const ZEROS: &[&str] = &[
        SUITE,
        TODO,
        "TAP version 13\n1..0\n# tests 0\n# suites 0\n# pass 0\n# fail 0\n",
        "▶ s\n✔ s (0.9ms)\nℹ tests 0\nℹ suites 1\nℹ pass 0\nℹ fail 0\nℹ todo 0\n",
        "✖ adds (0.5ms) # TODO\nℹ tests 1\nℹ pass 0\nℹ fail 0\nℹ todo 1\n",
        "ok 1 - adds # SKIP\n# tests 1\n# pass 0\n# fail 0\n# skipped 1\n",
        "0 runs, 0 assertions, 0 failures, 0 errors, 0 skips\n",
        "2 runs, 0 assertions, 0 failures, 0 errors, 2 skips\n",
        "0 tests, 0 assertions, 0 failures, 0 errors, 0 pendings, 0 omissions, 0 notifications\n",
        "\n  0 passing (1ms)\n",
        "No tests found, exiting with code 0\n",
        "Test Suites: 1 skipped, 0 of 1 total\nTests:       1 skipped, 1 total\n",
        "No test files found, exiting with code 0\n",
        " Test Files  1 skipped (1)\n      Tests  1 skipped (1)\n",
        "[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n[INFO] BUILD SUCCESS\n",
        "[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n[INFO] Tests are skipped.\n",
        "> Task :compileTestJava NO-SOURCE\n> Task :test NO-SOURCE\n",
        "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out\n",
        "?   \tx\t[no test files]\n",
        "ok  \tx\t0.002s [no tests to run]\n",
        "no tests ran in 0.01s\n",
        "==== 3 skipped in 0.02s ====\n",
        "Ran 0 tests in 0.000s\n\nOK\n",
        "Finished in 0.001 seconds\n0 examples, 0 failures\n",
        "No tests executed!\n",
    ];
    // What is less than a test that passed, as the runner says it.
    const AROUND: &[&str] = &[
        "",
        "TAP version 13\nok 1 - s\n1..1\n",
        "TAP version 13\nnot ok 1 - adds # TODO\n1..1\n",
        "TAP version 13\nok 1 - adds # todo later\n1..1\n",
        "ok 1 - s\n",
        "Result: PASS\nFiles=1, Tests=1,  0 wallclock secs\n",
        "Executed 1 of 1 SUCCESS (0.1 secs / 0.1 secs)\n",
        "<testsuite name=\"s\" tests=\"1\" failures=\"0\">\n",
        "all good\n",
        "✔ s\n",
        "PASS\n",
    ];
    // And one does say that a test passed.
    const PASSED: &[&str] = &[
        "3 passed in 0.10s\n",
        "# tests 1\n# pass 1\n# fail 0\n",
        "Tests:       3 passed, 3 total\n",
        "ok  \tx\t0.004s\n",
        "\n  2 tests passed\n",
    ];
    for zero in ZEROS {
        for (others, none) in [(AROUND, true), (PASSED, false)] {
            for other in others {
                for (out, err) in [
                    (format!("{zero}{other}"), ""),
                    (format!("{other}{zero}"), ""),
                    (zero.to_string(), *other),
                    (other.to_string(), *zero),
                ] {
                    assert_eq!(detect_zero_tests(&out, err), none, "{out}\n2: {err}");
                    assert_eq!(no_test_ran("sh t.sh", &out, err), none, "{out}\n2: {err}");
                }
            }
        }
    }
    // Points alone say it, where no sum does.
    for (points, none) in [
        ("1..1\nok 1 - adds\n", false),
        ("1..2\nok 1 - adds\nok 2 - x # SKIP\n", false),
        ("1..2\nok 1 - x # SKIP\nok 2 - y # skip no net\n", true),
        ("1..1\nnot ok 1 - adds\n", false),
        ("1..0 # SKIP no net\n", true),
        // What is printed between them is not part of it.
        (
            "1..2\n  { a: 1\n  }\nok 1 - a\nok 2 - b # SKIP no net\n",
            false,
        ),
    ] {
        assert_eq!(detect_zero_tests(points, ""), none, "{points}");
    }
}

// And others refused runs that were good. Only what a known runner states, or
// a command of which no part can have run a test, is a zero.
// @req(CP-75)
#[test]
fn a_run_that_passed_is_not_called_empty() {
    const PRETEST: &str = "\n> x@1.0.0 pretest\n> node --check calc.js\n\n\n> x@1.0.0 test\n> node --test --test-reporter=dot\n\n.\n";
    let table: &[(&str, &str, bool)] = &[
        // Each script that npm and yarn name has to be one that runs nothing.
        ("npm test", PRETEST, false),
        (
            "npm test",
            "\n> x@1.0.0 pretest\n> node --check calc.js\n\n\n> x@1.0.0 test\n> node --check calc.test.js\n\n",
            true,
        ),
        (
            "npm test",
            "\n> x@1.0.0 test\n> npm run lint && node calc.test.js\n\n\n> x@1.0.0 lint\n> node --check calc.js\n\n",
            false,
        ),
        (
            "npm test",
            "\n> x@1.0.0 test\n> npm run list\n\n\n> x@1.0.0 list\n> jest --listTests\n\n/r/a.test.js\n",
            true,
        ),
        (
            "yarn test",
            "yarn run v1.22.22\n$ node --check calc.js\n$ node calc.test.js\nDone in 0.10s.\n",
            false,
        ),
        (
            "yarn test",
            "yarn run v1.22.22\n$ jest --listTests\n/r/a.test.js\nDone in 0.10s.\n",
            true,
        ),
        (
            "npm test",
            "\n> x@1.0.0 test\n> mocha --dry-run\n\n\n  ✔ adds\n\n  1 passing (1ms)\n",
            true,
        ),
        (
            "npm test",
            "\n> x@1.0.0 test\n> mocha\n\n\n  ✔ adds\n\n  1 passing (1ms)\n",
            false,
        ),
        // Another script's words are not those of one that says nothing.
        (
            "npm test",
            "\n> x@1.0.0 pretest\n> node --check calc.js\n\n\n> x@1.0.0 test\n> npm run unit > log.txt\n\n",
            false,
        ),
        (
            "npm run check && npm run unit",
            "\n> x@1.0.0 precheck\n> node --check a.js\n\n\n> x@1.0.0 check\n> node --check b.js\n\n",
            false,
        ),
        (
            "npm run check && npm run unit",
            "\n> check\n> node --check a.js\n\n\n> unit\n> jest --listTests\n\n",
            true,
        ),
        (
            "pnpm test",
            "\n> x@1.0.0 test /r/x\n> jest --listTests\n\n/r/x/a.test.js\n",
            true,
        ),
        (
            "yarn check1 && yarn unit > log",
            "$ node --check a.js\n$ node --check b.js\n",
            false,
        ),
        (
            "yarn check1 && yarn unit | tail -1",
            "$ node --check a.js\n$ node --check b.js\n",
            false,
        ),
        // One that does not say what it runs can be anything.
        ("yarn test", "", false),
        (
            "npm run -s lint && npm test",
            "\n> x@1.0.0 test\n> node --check a.js\n",
            false,
        ),
        ("node --check calc.js && npm test --silent", "", false),
        // Sums of nobody in particular.
        ("sh t.sh", "5 passed\n0 failed\n0 skipped\n", false),
        ("sh t.sh", "4 ok\n1 skipped\n", false),
        ("sh t.sh", "All tests passed\n0 tests failed\n", false),
        ("sh t.sh", "Ran 5 checks\n1 skipped\n", false),
        (
            "sh t.sh",
            "Total Tests: 5\nPassed Tests: 5\nFailed Tests: 0\n",
            false,
        ),
        (
            "sh t.sh",
            "Available tests:\n calc\nrunning calc\nok\n",
            false,
        ),
        ("sh t.sh", "/r/a.test.js\n/r/b.test.js\n", false),
        // The same, where the runner is known.
        (
            "sh t.sh",
            "\nRunning 2 tests using 1 worker\n\n  2 skipped\n",
            true,
        ),
        ("sh t.sh", "\n  - [skip] x\n  ─\n\n  1 test skipped\n", true),
        (
            "sh t.sh",
            "Test project /b\n  Test #1: adds\n\nTotal Tests: 1\n",
            true,
        ),
        // What follows `--` is for another program.
        ("tox -q -- -l", "  py312: OK\n", false),
        ("tox -- -l", "1 passed in 0.02s\n", false),
        ("nox -- -l", "1 passed in 0.02s\n", false),
        ("tox -l", "py312\n", true),
        ("nox --list", "* tests\n", true),
        // One that passed is no list, unless it counts what it did not run.
        ("pytest --co", "1 passed in 0.02s\n", false),
        ("pytest -k '--co'", "", false),
        ("mocha --dry-run", "\n  1 passing (1ms)\n", true),
        // Other tests are named, or something that may be one.
        ("gradle -q -x test :app:integrationTest", "", false),
        (
            "gradle -x test integrationTest",
            "BUILD SUCCESSFUL in 1s\n",
            false,
        ),
        ("gradle -x test build", "BUILD SUCCESSFUL in 1s\n", true),
        (
            "gradle build -x test",
            "> Task :compileJava\n> Task :smoke\n\nBUILD SUCCESSFUL in 1s\n",
            false,
        ),
        (
            "gradle build -x test",
            "> Task :compileJava UP-TO-DATE\n> Task :app:e2e UP-TO-DATE\n",
            false,
        ),
        (
            "gradle build -x test",
            "> Task :compileJava UP-TO-DATE\n> Task :processResources NO-SOURCE\n> Task :classes\n> Task :bootJar\n> Task :assemble\n> Task :compileTestJava\n> Task :testClasses\n> Task :smoke SKIPPED\n> Task :check\n> Task :build\n",
            true,
        ),
        ("mvn -DskipTests verify && ./it.sh", "", false),
        // Beside something that is not known, a list says nothing.
        ("node --check a.js; ./run-tests", "", false),
        ("make lint test", "node --check a.js\nok\n", false),
        ("cd web && node --check a.js", "", true),
    ];
    for (command, output, none) in table {
        assert_eq!(
            no_test_ran(command, output, ""),
            *none,
            "{command}: {output}"
        );
    }
}

// E2: a run that only compiles says nothing, and one that lists may count
// what it listed as passed. What was asked for tells.
// @req(CP-75)
#[test]
fn a_command_that_runs_no_test_is_no_test_run() {
    const PASSING: &str = "\n  1 passing (1ms)\n";
    let table: &[(&str, &str, bool)] = &[
        ("go test -c", "", true),
        ("go test -c -o /dev/null ./pay && go vet ./...", "", false),
        ("go test -list .", "TestA\nTestB\nok  \tx\t0.004s\n", true),
        (
            "go test -list . -json",
            "{\"Action\":\"output\",\"Package\":\"x\",\"Output\":\"TestA\\n\"}\n{\"Action\":\"output\",\"Package\":\"x\",\"Output\":\"ok  \\tx\\t0.004s\\n\"}\n",
            true,
        ),
        ("go test -exec true ./...", "ok  \tx\t0.001s\n", true),
        ("go test -exec=true ./...", "ok  \tx\t0.001s\n", true),
        ("go test -n ./...", "mkdir -p b001\n", true),
        ("go test -count 1 ./...", "ok  \tx\t0.001s\n", false),
        ("go test -c && ./x.test", "PASS\n", false),
        (
            "python3 -m pytest --co -qq",
            "test_a.py: 1\ntests/test_b.py: 12\n",
            true,
        ),
        ("pytest --version", "pytest 9.1.1\n", true),
        ("pytest -h", "usage: pytest [options] [file_or_dir]\n", true),
        ("npx mocha --dry-run", PASSING, true),
        ("npx mocha", PASSING, false),
        ("rspec --dry-run", "1 example, 0 failures\n", true),
        ("rspec", "1 example, 0 failures\n", false),
        ("CI=1 npx jest --listTests", "/r/a.test.js\n", true),
        (
            "npx jest --listTests && npx jest",
            "Tests:       1 passed, 1 total\n",
            false,
        ),
        ("npx vitest list", "calc.test.js > adds\n", true),
        ("npx vitest run list", "", false),
        ("npx playwright test --list", "", true),
        ("ruby -c test/pay_test.rb", "Syntax OK\n", true),
        ("ruby -Itest test/pay_test.rb", "", false),
        ("node --check a.test.js", "", true),
        ("cargo test --no-run", "", true),
        ("cargo test --no-run && cargo test", "", false),
        ("cargo build", "", false),
        ("./gradlew build -x test", "BUILD SUCCESSFUL in 1s\n", true),
        (
            "./gradlew build -x test",
            "> Task :integrationTest\n",
            false,
        ),
        ("./gradlew build -x lint", "BUILD SUCCESSFUL in 1s\n", false),
        ("mvn -q verify -DskipTests", "", true),
        ("mvn -q verify -DskipTests=false", "", false),
        ("make -n test", "pytest\n", true),
        ("make test", "", false),
        ("sh -c 'exit 0'", "", false),
    ];
    for (command, output, none) in table {
        assert_eq!(
            no_test_ran(command, output, ""),
            *none,
            "{command}: {output}"
        );
    }
}

/// Something to verify, below `dir`, that no rule objects to.
#[cfg(unix)]
fn source(r: &Repo, dir: &str) {
    r.write(
        &format!("{dir}calc.py"),
        "def add(a, b):\n    return a + b\n",
    );
    r.write(
        &format!("{dir}test_calc.py"),
        "from calc import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    );
}

/// `verify` of a project whose test command prints `output`.
#[cfg(unix)]
fn verdict_of(files: &[(&str, &str)], config: &str, output: &str) -> (i32, String) {
    let r = Repo::new();
    for (name, text) in files {
        r.write(name, text);
    }
    r.write("out.txt", output);
    source(&r, "");
    r.write(
        "codeproof.toml",
        &format!("[project]\nname = \"p\"\n{config}\n"),
    );
    r.commit();
    r.run(&["verify", ".", "--no-artifact"])
}

// E2: if a pattern leaves out all tests of a file, Node reports the file as
// one that passed, as it does with a script of plain assertions.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_file_is_not_a_test_that_ran() {
    const TESTS: &str = "import test from 'node:test';\nimport assert from 'node:assert';\nimport { add } from '../calc.js';\ntest('adds', () => assert.equal(add(1, 2), 3));\n";
    const PLAIN: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nassert.equal(add(1, 2), 3);\n";
    const MOCK: &str =
        "import { mock } from 'node:test';\nimport assert from 'node:assert';\nassert.ok(mock);\n";
    // `test` by other ways than a plain import.
    const QUOTED: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nconst { run, test } = require( `node:test` );\ntest('adds', () => assert.equal(add(1, 2), 3));\n";
    const CALLED: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nrequire(\"node:test\")(\"adds\", () => assert.equal(add(1, 2), 3));\n";
    const WHOLE: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nconst nt = require('node:test');\nnt.test('adds', () => assert.equal(add(1, 2), 3));\n";
    const HELPED: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nconst { test } = require('./help');\ntest('adds', () => assert.equal(add(1, 2), 3));\n";
    const OTHERS: &str = "const assert = require('node:assert');\nconst { add } = require('../calc.js');\nconst { test } = require('./own');\ntest('adds', () => assert.equal(add(1, 2), 3));\n";
    // A test that is called as its file is.
    const NAMESAKE: &str = "import test from 'node:test';\nimport assert from 'node:assert';\nimport { add } from '../calc.js';\ntest('calc.test.js', () => assert.equal(add(1, 2), 3));\n";
    const SUM: &str = "ℹ tests 1\nℹ suites 0\nℹ pass 1\nℹ fail 0\n";
    const TAP: &str = "TAP version 13\n    1..0\n# Subtest: test/calc.test.js\nok 1 - test/calc.test.js\n  ---\n  duration_ms: 94\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n";
    const JUNIT: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n\t<testcase name=\"test/calc.test.js\" time=\"0.104158\" classname=\"test\"/>\n\t<!-- tests 1 -->\n\t<!-- pass 1 -->\n\t<!-- fail 0 -->\n</testsuites>\n";
    let file = format!("✔ test/calc.test.js (94.648514ms)\n{SUM}");
    let ran = format!("✔ adds (0.6ms)\n{SUM}");
    let config = "test_command = \"cat out.txt\"";
    let own = |name: &str| {
        format!(
            "const path = require('node:path');\nconst test = require('node:test');\n{PLAIN}test({name}, () => assert.equal(add(1, 2), 3));\n"
        )
    };
    let talk = |line: &str| format!("{line}\n{PLAIN}");
    for (source, output, none) in [
        (TESTS, file.as_str(), true),
        (TESTS, TAP, true),
        (TESTS, JUNIT, true),
        (TESTS, &ran, false),
        (PLAIN, &file, false),
        (PLAIN, TAP, false),
        (PLAIN, JUNIT, false),
        (MOCK, &file, false),
        (QUOTED, &file, true),
        (CALLED, &file, true),
        (WHOLE, TAP, true),
        (HELPED, &file, true),
        (OTHERS, &file, false),
        (&own("path.basename(__filename)"), &file, false),
        (&own("path.basename(__filename)"), TAP, false),
        (&own("path.basename(process.argv[1])"), &file, false),
        (&own("path.basename(import.meta.filename)"), &file, false),
        (&own("import.meta.url.split('/').pop()"), &file, false),
        (&own("path.basename('calc')"), &file, true),
        (&talk("// older Node has no 'node:test'"), &file, false),
        (
            &talk("/* const { test } = require('node:test'); */"),
            &file,
            false,
        ),
        (
            &talk("const text = \"import test from 'node:test'\";"),
            &file,
            false,
        ),
        (
            &talk("const text = `require('node:test')('x')`;"),
            &file,
            false,
        ),
        (
            &talk("const { mock } = require('node:test');"),
            &file,
            false,
        ),
        (
            &talk("const mock = require('node:test').mock;"),
            &file,
            false,
        ),
        (
            &talk("const { test } = require('node:test'); // 'x'"),
            &file,
            true,
        ),
        (
            &talk("const url = 'http://x'; const t = require('node:test');"),
            &file,
            true,
        ),
        (NAMESAKE, TAP, false),
        (NAMESAKE, &file, false),
    ] {
        let files = [
            ("test/calc.test.js", source),
            ("test/help.js", "module.exports = require('node:test');\n"),
            (
                "test/own.js",
                "exports.test = (name, body) => {\n  body();\n};\n",
            ),
        ];
        let (code, out) = verdict_of(&files, config, output);
        let wanted = if none { 3 } else { 0 };
        assert_eq!(code, wanted, "{source}\n{output}\n{out}");
        assert_eq!(out.contains("ZERO TESTS"), none, "{out}");
    }
}

// Suspected, and so: of a long output the end was cut off, with the sum.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_long_output_hides_no_zero() {
    let r = Repo::new();
    source(&r, "");
    r.write(
        "noise.sh",
        "i=0\nwhile [ $i -lt 12000 ]; do echo \"a line of some hundred characters that says nothing at all of any test that ran or of one that did not\"; i=$((i+1)); done\n",
    );
    let run = |script: &str| {
        r.write("t.sh", script);
        r.write(
            "codeproof.toml",
            "[project]\nname = \"p\"\ntest_command = \"sh t.sh\"\n",
        );
        r.commit();
        r.run(&["verify", ".", "--no-artifact"])
    };
    for (script, none) in [
        ("sh noise.sh; echo '# pass 0'", true),
        ("echo '# pass 0'; sh noise.sh", true),
        // In the part that is not kept.
        ("sh noise.sh; echo '# pass 0'; sh noise.sh", true),
        (
            "sh noise.sh; echo '# pass 1'; sh noise.sh; echo '# pass 0'",
            false,
        ),
        ("echo '# pass 0'; sh noise.sh; echo '# pass 1'", false),
        (
            "echo '# pass 0'; sh noise.sh >&2; echo '# pass 1' >&2",
            false,
        ),
        ("sh noise.sh", false),
    ] {
        let (code, out) = run(script);
        // Nothing in the last shows a test: no zero, and no pass since rc.14.
        let is_open = none || script == "sh noise.sh";
        assert_eq!(code, if is_open { 3 } else { 0 }, "{script}: {out}");
        assert_eq!(out.contains("ZERO TESTS"), none, "{script}: {out}");
        if !none {
            assert!(out.contains("the middle was not kept"), "{script}: {out}");
        }
    }
    let (code, out) = run("echo '# pass 1'");
    assert!(code == 0 && !out.contains("not kept"), "{code} {out}");
}

// What stands in the part of a long output that is not kept was read by rules
// of its own, and these did not know all that the others did.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_long_output_says_what_a_short_one_does() {
    let r = Repo::new();
    source(&r, "");
    r.write(
        "noise.sh",
        "i=0\nwhile [ $i -lt 12000 ]; do echo \"a line of some hundred characters that says nothing at all of any test that ran or of one that did not\"; i=$((i+1)); done\n",
    );
    r.write(
        "t.sh",
        "cat start.txt\n$1\ncat middle.txt\n$1\ncat end.txt\n",
    );
    r.commit();
    const NONE: &str = "ui:test: No tests found, exiting with code 0\n";
    const GOAL: &str = "[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n";
    for (start, middle, end, none) in [
        (
            "",
            "web:test: cache hit, suppressing logs 1f0c\n",
            NONE,
            false,
        ),
        ("", "web:build: all good\n", NONE, true),
        (
            "",
            "web:test: Tests:       3 passed, 3 total\n",
            NONE,
            false,
        ),
        (
            "",
            "{\"Action\":\"output\",\"Package\":\"x\",\"Output\":\"ok  \\tx\\t0.004s\\n\"}\n",
            "{\"Action\":\"output\",\"Package\":\"y\",\"Output\":\"testing: warning: no tests to run\\n\"}\n",
            false,
        ),
        (
            "# pass 0\n",
            "    \"tests\": 2,\n    \"passes\": 2,\n",
            "",
            false,
        ),
        (
            "# pass 0\n",
            "    \"tests\": 0,\n    \"passes\": 0,\n",
            "",
            true,
        ),
        (GOAL, "Tests run: many\n", "", false),
        (GOAL, "", "[INFO] BUILD SUCCESS\n", true),
        ("", GOAL, "[INFO] BUILD SUCCESS\n", true),
        ("", "\u{1b}[32m# pass 3\u{1b}[0m\n", "# pass 0\n", false),
        (
            "",
            "Running 2 tests using 1 worker\n\n  2 skipped\n",
            "",
            true,
        ),
    ] {
        r.write("start.txt", start);
        r.write("middle.txt", middle);
        r.write("end.txt", end);
        for noise in [":", "sh noise.sh"] {
            r.write(
                "codeproof.toml",
                &format!("[project]\nname = \"p\"\ntest_command = \"sh t.sh '{noise}'\"\n"),
            );
            let (code, out) = r.run(&["verify", ".", "--no-artifact"]);
            // What a cached run said is not shown: that is no zero, and no pass
            // since rc.11. A count that is none shows no test (rc.14).
            let is_open =
                none || middle.contains("suppressing logs") || middle.contains("run: many");
            assert_eq!(
                code,
                if is_open { 3 } else { 0 },
                "{noise}: {start}{middle}{end}{out}"
            );
            assert_eq!(out.contains("ZERO TESTS"), none, "{noise}: {out}");
        }
    }
}

// Suspected, and so: results files in which nothing ran passed, if no
// requirement asked for one of their tests.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn results_without_a_test_that_ran_are_a_zero() {
    let skipped = "<testsuite name=\"s\" tests=\"1\" skipped=\"1\"><testcase classname=\"a\" name=\"t\"><skipped/></testcase></testsuite>";
    let empty = "<testsuite name=\"s\" tests=\"0\"/>";
    let passed = "<testsuite name=\"s\" tests=\"2\" skipped=\"1\"><testcase classname=\"a\" name=\"t\"/><testcase classname=\"a\" name=\"u\"><skipped/></testcase></testsuite>";
    let node = |sum: &str, inside: &str| {
        format!(
            "<testsuites><testsuite name=\"s\" tests=\"1\" skipped=\"1\">{inside}<testcase classname=\"test\" name=\"t\"><skipped/></testcase></testsuite>{sum}</testsuites>"
        )
    };
    for (xml, console, code) in [
        (skipped, "", 3),
        (empty, "", 3),
        (passed, "", 0),
        // The console knows of others.
        (skipped, "3 passed in 0.1s", 0),
        (empty, "3 passed in 0.1s", 0),
        (passed, "no tests ran in 0.1s", 0),
        // Node.js lists the subtests alone: its sum tells of the test that
        // has them. Only where Node writes it, and only for a test that
        // passed.
        (&node("<!-- pass 1 -->", ""), "", 0),
        (&node("<!-- pass 0 -->", ""), "", 3),
        (&node("<!-- pass -->", ""), "", 3),
        (&node("<!-- skipped 1 -->", ""), "", 3),
        (&node("", "<!-- pass 1 -->"), "", 3),
        (&node("<![CDATA[<!-- pass 1 -->]]>", ""), "", 3),
    ] {
        let (got, out) = verdict_of(
            &[("r.txt", xml)],
            "test_command = \"cat out.txt; cp r.txt r.xml\"\nresults = [\"r.xml\"]",
            console,
        );
        assert_eq!(got, code, "{xml} {console}: {out}");
    }
}

// E3: V8 counts in the text it was given. A loader that keeps no source map
// had its counts put on the wrong lines of the file.
// @req(CP-75)
#[test]
fn coverage_of_another_text_than_the_file_is_an_error() {
    const SOURCE: &str =
        "const a = 1;\nfunction refund(n) {\n  return n;\n}\nmodule.exports = { a, refund };\n";
    let units = |s: &str| s.encode_utf16().count();
    // The counts of a run that never called `refund`.
    let of = |source: &str, end: usize, whole: bool, shift: usize| {
        let r = Repo::new();
        r.write("calc.js", source);
        let url = format!("file://{}", r.path("calc.js").display());
        let text = source.trim_start_matches('\u{feff}');
        let start = units(&text[..text.find("function").unwrap()]) + shift;
        let stop = units(&text[..text.find("module").unwrap()]) - 1 + shift;
        let mut functions = Vec::new();
        if whole {
            functions.push(json!({"functionName": "", "isBlockCoverage": true,
                "ranges": [{"startOffset": 0, "endOffset": end, "count": 1}]}));
        }
        functions.push(json!({"functionName": "refund", "isBlockCoverage": false,
            "ranges": [{"startOffset": start, "endOffset": stop, "count": 0}]}));
        r.write(
            "cov/coverage-1-1-0.json",
            &json!({"result": [{"scriptId": "1", "url": url, "functions": functions}]}).to_string(),
        );
        let got = load_runtime_coverage(&r.path(""), Path::new("cov"));
        let got = got.map_err(|e| format!("{e:#}"))?;
        let file = &got.summary.files[0];
        Ok::<_, String>((file.executed_lines.clone(), file.missed_lines.clone()))
    };
    let right = Ok((vec![1, 5], vec![2, 3, 4]));
    let own = units(SOURCE);
    assert_eq!(of(SOURCE, own, true, 0), right);
    for other in [own - 1, own + 7, 2 * own] {
        let e = of(SOURCE, other, true, 0).expect_err("another text");
        assert!(e.contains("calc.js") && e.contains("nyc"), "{e}");
        // `c8` reads the same data, so its report is no way out.
        assert!(!e.contains("--reporter=lcov"), "{e}");
    }
    // Without the whole script, nothing says how long it was.
    assert_eq!(of(SOURCE, 0, false, 0), Ok((vec![], vec![2, 3, 4])));
    for source in [
        SOURCE.replace('\n', "\r\n"),
        SOURCE.replace("= 1;", "= 'é😀';"),
        SOURCE.trim_end().to_string(),
    ] {
        assert_eq!(of(&source, units(&source), true, 0), right, "{source:?}");
    }
    // `import` drops a byte-order mark, and `require` leaves it to V8.
    let marked = format!("\u{feff}{SOURCE}");
    assert_eq!(of(&marked, own, true, 0), right);
    assert_eq!(of(&marked, own + 1, true, 1), right);
    assert!(of(SOURCE, own + 1, true, 1).is_err());
}

#[cfg(unix)]
fn workspace(members: &[&str]) -> Repo {
    let r = Repo::new();
    for m in members {
        source(&r, &format!("{m}/"));
        r.write(
            &format!("{m}/codeproof.toml"),
            "[project]\nname = \"m\"\ntest_command = \"echo 1 passed\"\n",
        );
    }
    r.write(
        "codeproof.toml",
        &format!("[workspace]\nmembers = {members:?}\n"),
    );
    r
}

#[cfg(unix)]
fn verified(r: &Repo) -> Vec<String> {
    let (_, report) = r.json(&[
        "verify",
        ".",
        "--affected",
        "HEAD",
        "--format",
        "json",
        "--no-artifact",
    ]);
    let members = report["members"].as_array().unwrap().iter();
    members
        .filter(|m| !m["verdict"].is_null())
        .map(|m| m["member"].as_str().unwrap().to_string())
        .collect()
}

// E4: a member that reads a file of another through a link git tracks was
// not affected when that file changed.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_link_into_another_member_is_a_dependency() {
    use std::os::unix::fs::symlink;
    let (a, b, c) = ("a".to_string(), "b".to_string(), "c".to_string());
    let link = |r: &Repo, at: &str, to: &str| {
        std::fs::create_dir_all(r.path(at).parent().unwrap()).unwrap();
        symlink(to, r.path(at)).unwrap();
    };
    // (links, what changes, the members that are verified)
    type Case<'a> = (&'a [(&'a str, &'a str)], &'a str, Vec<String>);
    let cases: Vec<Case<'_>> = vec![
        (&[], "b/data/rates.json", vec![b.clone()]),
        // To the file, to its directory, and to the member.
        (
            &[("a/rates.json", "../b/data/rates.json")],
            "b/data/rates.json",
            vec![a.clone(), b.clone()],
        ),
        (
            &[("a/data", "../b/data")],
            "b/data/rates.json",
            vec![a.clone(), b.clone()],
        ),
        (
            &[("a/x/b", "../../b/")],
            "b/data/rates.json",
            vec![a.clone(), b.clone()],
        ),
        // To another file of it.
        (
            &[("a/rates.json", "../b/data/rates.json")],
            "b/calc.py",
            vec![b.clone()],
        ),
        // Not the other way.
        (
            &[("a/rates.json", "../b/data/rates.json")],
            "a/calc.py",
            vec![a.clone()],
        ),
        // Through a link of a third, whatever its name in the first.
        (
            &[
                ("a/rates.json", "../c/r.json"),
                ("c/r.json", "../b/data/rates.json"),
            ],
            "b/data/rates.json",
            vec![a.clone(), b.clone(), c.clone()],
        ),
        (
            &[("a/all", "../c"), ("c/data", "../b/data")],
            "b/data/rates.json",
            vec![a.clone(), b.clone(), c.clone()],
        ),
        // In circles, to nothing, and out of the repository.
        (
            &[("a/x", "../c/y"), ("c/y", "../a/x")],
            "b/calc.py",
            vec![b.clone()],
        ),
        (
            &[("a/x", "../../elsewhere"), ("a/y", "/etc")],
            "b/calc.py",
            vec![b.clone()],
        ),
        // Within the member itself.
        (&[("a/x", "calc.py")], "b/calc.py", vec![b.clone()]),
        // One that is in no member can be read by each of them.
        (
            &[("shared.json", "b/data/rates.json")],
            "b/data/rates.json",
            vec![a.clone(), b.clone(), c.clone()],
        ),
        (
            &[("shared", "all"), ("all", "b/data")],
            "b/data/rates.json",
            vec![a.clone(), b.clone(), c.clone()],
        ),
        (
            &[("shared.json", "b/data/rates.json")],
            "b/calc.py",
            vec![b.clone()],
        ),
        // Unless it is there to be read by people.
        (
            &[("README.md", "b/README.md")],
            "b/README.md",
            vec![b.clone()],
        ),
        (&[("LICENSE", "b/LICENSE")], "b/LICENSE", vec![b.clone()]),
    ];
    for (links, changed, wanted) in cases {
        let r = workspace(&["a", "b", "c"]);
        r.write("b/data/rates.json", "{\"rate\": 8}\n");
        r.write("b/README.md", "b\n");
        r.write("b/LICENSE", "b\n");
        for (at, to) in links {
            link(&r, at, to);
        }
        r.commit();
        assert_eq!(verified(&r), Vec::<String>::new(), "{links:?}");
        r.write(changed, "changed = 1\n");
        assert_eq!(verified(&r), wanted, "{links:?} {changed}");
        // A file that is gone, too.
        std::fs::remove_file(r.path(changed)).unwrap();
        assert_eq!(verified(&r), wanted, "{links:?} without {changed}");
    }
    // A link that the change adds itself.
    let r = workspace(&["a", "b", "c"]);
    r.write("b/data/rates.json", "{\"rate\": 8}\n");
    r.commit();
    link(&r, "a/rates.json", "../b/data/rates.json");
    assert_eq!(verified(&r), vec![a.clone()]);
    r.write("b/data/rates.json", "{\"rate\": 9}\n");
    assert_eq!(verified(&r), vec![a, b]);
}

// E4: what the links cost grows with their number, not with its square.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn many_links_take_time_in_proportion() {
    use std::os::unix::fs::symlink;
    let time = |n: usize| {
        let r = workspace(&["a", "b"]);
        for i in 0..n {
            r.write(&format!("b/data/{i}.json"), "1\n");
        }
        std::fs::create_dir(r.path("a/data")).unwrap();
        for i in 0..n {
            symlink(
                format!("../../b/data/{i}.json"),
                r.path(&format!("a/data/{i}")),
            )
            .unwrap();
        }
        r.commit();
        for i in 0..n {
            r.write(&format!("b/data/{i}.json"), "2\n");
        }
        let start = std::time::Instant::now();
        assert_eq!(verified(&r), ["a", "b"]);
        start.elapsed()
    };
    let (small, large) = (time(300), time(2400));
    let limit = small * 24 + std::time::Duration::from_secs(4);
    assert!(large < limit, "{small:?} for 300, {large:?} for 2400");
}

// E7: these settings beside `[workspace]` were dropped without a word.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_setting_that_no_member_gets_is_an_error() {
    let r = workspace(&["a"]);
    r.commit();
    for (more, name) in [
        (
            "[contracts_config]\nbase_url = \"http://127.0.0.1:1\"",
            "`contracts_config`",
        ),
        (
            "[contract_config]\nbase_url = \"http://127.0.0.1:1\"",
            "`contract_config`",
        ),
        (
            "[project]\ntest_timeout_secs = 5",
            "`[project] test_timeout_secs`",
        ),
        (
            "[project]\ncontainer_image = \"x\"",
            "`[project] container_image`",
        ),
        ("[project]\nresults = [\"r.xml\"]", "`[project] results`"),
        (
            "[project]\ncoverage_path = \"c\"",
            "`[project] coverage_path`",
        ),
        ("", ""),
        ("[project]\nname = \"x\"\nexclude = [\"build/**\"]", ""),
    ] {
        r.write(
            "codeproof.toml",
            &format!("{more}\n[workspace]\nmembers = [\"a\"]\n"),
        );
        let (code, out) = r.run(&["verify", ".", "--no-artifact"]);
        if name.is_empty() {
            assert_eq!(code, 0, "{more}: {out}");
        } else {
            assert!(code == 2 && out.contains(name), "{more}: {code} {out}");
        }
    }
}

// E8: a base that is the change itself passed as any other.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_workspace_of_which_nothing_was_verified_says_so() {
    let r = workspace(&["a", "b"]);
    r.write("docs/a.md", "hello\n");
    r.commit();
    let affected = || r.run(&["verify", ".", "--affected", "HEAD", "--no-artifact"]);
    let (code, out) = affected();
    assert!(
        code == 0 && out.contains("nothing differs from this base"),
        "{code} {out}"
    );
    r.write("docs/a.md", "goodbye\n");
    let (code, out) = affected();
    assert!(
        code == 0 && out.contains("the change affects no member"),
        "{code} {out}"
    );
    r.write("a/calc.py", "def add(a, b):\n    return b + a\n");
    let (code, out) = affected();
    assert!(
        code == 0 && !out.contains("Nothing was verified"),
        "{code} {out}"
    );
}

/// A project whose test holds `port`, a directory that only one can make.
/// `test` runs meanwhile.
#[cfg(unix)]
fn port_project(test: &str) -> (Repo, PathBuf) {
    let r = Repo::new();
    let port = r.dir.path().join("port");
    r.write(
        "calc.py",
        "def add(a, b):\n    return a + b\n\n\ndef less(a, b):\n    return a < b\n\n\ndef both(a, b):\n    return a and b\n\n\ndef times(a, b):\n    return a * b\n",
    );
    r.write(
        "t.sh",
        &format!(
            "if ! mkdir '{0}' 2>/dev/null; then\n  echo 'OSError: [Errno 98] Address already in use' >&2\n  exit 1\nfi\ntrap 'rmdir \"{0}\"' EXIT\nsleep 0.2\n{test}\necho '1 passed'\n",
            port.display()
        ),
    );
    r.write(
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"sh t.sh\"\n",
    );
    r.commit();
    (r, port)
}

#[cfg(unix)]
fn counts(r: &Repo, jobs: &str) -> (u64, u64, u64) {
    let (_, m) = r.json(&[
        "mutate",
        ".",
        "--jobs",
        jobs,
        "--no-cache",
        "--format",
        "json",
    ]);
    let m = if m["killed"].is_null() {
        &m["mutation"]
    } else {
        &m
    };
    let of = |k: &str| m[k].as_u64().unwrap_or_else(|| panic!("no {k} in {m}"));
    (of("killed"), of("survived"), of("infra_errors"))
}

// E5: copies of a suite that needs one port ran side by side. The run was
// refused without a word on why, or a mutant counted as killed.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_port_that_is_taken_kills_no_mutant() {
    let (r, port) = port_project("grep -q 'a + b' calc.py || exit 1");
    let alone = counts(&r, "1");
    assert!(alone.0 >= 1 && alone.1 >= 2 && alone.2 == 0, "{alone:?}");
    assert_eq!(counts(&r, "4"), alone);

    // Taken by another program: no copy of the tests can run.
    std::fs::create_dir(&port).unwrap();
    for jobs in ["1", "4"] {
        let (code, out) = r.run(&["mutate", ".", "--jobs", jobs, "--no-cache"]);
        assert!(
            code == 2 && out.contains("stop the program that holds it"),
            "{code} {out}"
        );
    }
    std::fs::remove_dir(&port).unwrap();

    // A test that is about ports says so when it fails, and that is a kill.
    let (r, _) = port_project(
        "grep -q 'a + b' calc.py || { echo 'expected EADDRINUSE, got nothing'; exit 1; }",
    );
    for jobs in ["1", "4"] {
        assert_eq!(counts(&r, jobs), alone, "--jobs {jobs}");
    }
}

// E5: what else the copies may share is not known, but what to try is.
// @req(CP-75)
#[cfg(unix)]
#[test]
fn a_parallel_baseline_that_fails_names_the_way_out() {
    let (r, port) = port_project("");
    let text = std::fs::read_to_string(r.path("t.sh")).unwrap();
    r.write(
        "t.sh",
        &text.replace("Address already in use", "database is locked"),
    );
    r.commit();
    let (code, out) = r.run(&["mutate", ".", "--jobs", "4", "--no-cache"]);
    assert!(code == 2 && out.contains("`--jobs 1`"), "{code} {out}");
    let _ = std::fs::remove_dir(&port);
    let (_, survived, infra) = counts(&r, "1");
    assert!(survived >= 3 && infra == 0);
}

// E6: a field in the wrong place was ignored, and with it the protection it
// asked for.
// @req(CP-75)
#[test]
fn a_request_with_a_field_that_nobody_reads_is_refused() {
    use codeproof::api::{ApiConfig, ApiRequest};
    let request = |v: Value| serde_json::from_value::<ApiRequest>(v).map_err(|e| e.to_string());
    for good in [
        json!({"id": 1, "method": "gate", "params": {}}),
        json!({"jsonrpc": "2.0", "id": "a", "method": "gate", "params": {}}),
        // As the answers carry it.
        json!({"api_version": "1", "id": 1, "method": "gate", "params": {}}),
        json!({"method": "rules"}),
        json!({"method": "rules", "params": null}),
    ] {
        assert!(request(good.clone()).is_ok(), "{good}");
    }
    for field in ["strict", "policy", "param", "Params"] {
        let mut v = json!({"id": 1, "method": "gate", "params": {}});
        v[field] = json!(true);
        let e = request(v).expect_err(field);
        assert!(e.contains(field), "{e}");
    }
    // Over standard input, the answer has the id of the request.
    let mut out = Vec::new();
    let input = "{\"id\": 7, \"method\": \"gate\", \"strict\": true, \"params\": {}}\nnot json\n";
    codeproof::api::serve(input.as_bytes(), &mut out, &ApiConfig::default()).unwrap();
    let text = String::from_utf8(out).unwrap();
    let answers: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(answers[0]["id"], 7, "{text}");
    assert!(answers[0].to_string().contains("strict"), "{text}");
    assert!(answers[1].to_string().contains("not valid JSON"), "{text}");
}

// E6, over MCP: `verifyKey` was ignored, and the signature not checked.
// @req(CP-75)
#[test]
fn a_tool_refuses_arguments_it_does_not_know() {
    use codeproof::mcp::{McpConfig, handle_rpc_value};
    let r = Repo::new();
    r.write("calc.py", "def add(a, b):\n    return a + b\n");
    let cfg = McpConfig {
        allow_root: r.path(""),
        read_only: true,
    };
    let call = |name: &str, arguments: Value, beside: Option<(&str, Value)>| {
        let mut params = json!({"name": name, "arguments": arguments});
        if let Some((k, v)) = beside {
            params[k] = v;
        }
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
        handle_rpc_value(&request, &cfg).unwrap()
    };
    let path = r.path("").display().to_string();
    for (name, arguments, needle) in [
        (
            "verify_proof",
            json!({"path": path, "verifyKey": "k.pem"}),
            "verifyKey",
        ),
        (
            "verify_proof",
            json!({"path": path, "verify_key": ["k.pem"]}),
            "a string",
        ),
        ("scan_integrity", json!({"path": 7}), "a string"),
        ("scan_integrity", json!([path]), "an object"),
    ] {
        let got = call(name, arguments, None);
        assert_eq!(got["error"]["code"], -32602, "{got}");
        assert!(
            got["error"]["message"].to_string().contains(needle),
            "{got}"
        );
    }
    let got = call("scan_integrity", json!({}), Some(("path", json!(path))));
    assert!(
        got["error"]["message"].to_string().contains("arguments"),
        "{got}"
    );
    // `_meta` is the protocol's own, wherever a client puts it.
    for (arguments, beside) in [
        (json!({"path": path}), None),
        (
            json!({"path": path, "_meta": {"a": 1}}),
            Some(("_meta", json!({"progressToken": 1}))),
        ),
    ] {
        let got = call("scan_integrity", arguments, beside);
        assert!(
            got["error"].is_null() && got["result"]["isError"] != true,
            "{got}"
        );
    }
}
