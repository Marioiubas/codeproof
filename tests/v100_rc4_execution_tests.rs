//! 1.0.0-rc.4: what is scanned, executed and written (CP-72, the execution
//! part of the 1.0.0-rc.3 audit). Every refusal is checked beside a control.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const PLACEHOLDER: &str = "def handler(event):\n    raise NotImplementedError\n";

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
        r.write("app.py", "def f():\n    return 1\n");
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

    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.path(""))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-qm", "c"]);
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

    fn scan(&self) -> (i32, String) {
        self.run(&["scan", "."])
    }
}

fn finish(mut c: Command) -> (i32, String) {
    let o = c.output().unwrap();
    let text = [o.stdout, o.stderr].concat();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

/// The `ignore` crate expands `{a,b}`; git does not, so git tracks the file
/// without calling it ignored.
// @req(CP-72)
#[test]
fn no_ignore_pattern_hides_a_tracked_file() {
    for pattern in ["{evil,zz}.py", "ev{il}.py", "**/{evil.py,q}", "evil.py"] {
        let r = Repo::new();
        r.write("evil.py", PLACEHOLDER);
        r.write(".gitignore", &format!("{pattern}\n"));
        r.commit();
        let (code, out) = r.scan();
        assert!(
            code == 1 && out.contains("evil.py"),
            "{pattern}: {code} {out}"
        );
    }
    // Control: untracked and ignored stays out.
    let r = Repo::new();
    r.write(".gitignore", "evil.py\n");
    r.commit();
    r.write("evil.py", PLACEHOLDER);
    assert_eq!(r.scan().0, 0);
}

// @req(CP-72)
#[cfg(unix)]
#[test]
fn a_linked_gitignore_hides_nothing() {
    let r = Repo::new();
    r.write("evil.py", PLACEHOLDER);
    r.write("patterns.txt", "evil.py\n");
    std::os::unix::fs::symlink("patterns.txt", r.path(".gitignore")).unwrap();
    r.commit();
    let (code, out) = r.scan();
    assert!(code == 1 && out.contains("evil.py"), "{code} {out}");
}

/// Directories named like build output hide only what git does not track,
/// unless the project itself excludes them, which is then said.
// @req(CP-72)
#[test]
fn committed_files_in_build_directories_are_scanned() {
    for at in [
        "build",
        "dist",
        "target",
        ".codeproof",
        "node_modules/x",
        ".hypothesis",
    ] {
        let r = Repo::new();
        let file = format!("{at}/evil.py");
        r.write(&file, PLACEHOLDER);
        let (code, out) = r.scan();
        assert_eq!(code, 0, "untracked {file}: {out}");
        r.commit();
        let (code, out) = r.scan();
        assert!(code == 1 && out.contains(&file), "{file}: {code} {out}");
    }
    let r = Repo::new();
    r.write("gen/evil.py", PLACEHOLDER);
    r.write(
        "codeproof.toml",
        "[project]\nname = \"p\"\nexclude = [\"gen/**\"]\n",
    );
    r.commit();
    let (code, out) = r.scan();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("leaves out 1 source file(s)") && out.contains("gen/evil.py"),
        "{out}"
    );
}

/// Git refuses the repository (another owner, not installed): the scan may
/// not claim that nothing was left out. Without anything left out it can.
// @req(CP-72)
#[test]
fn a_scan_git_cannot_support_is_inconclusive_only_when_it_left_something_out() {
    let broken = |r: &Repo| {
        let mut c = r.command(&["scan", "."]);
        // What git says when it does not trust the directory.
        c.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .env("GIT_CONFIG_GLOBAL", r.dir.path().join("none"));
        finish(c)
    };
    let r = Repo::new();
    r.commit();
    let (code, out) = broken(&r);
    assert_eq!(code, 0, "nothing is left out: {out}");
    r.write("evil.py", PLACEHOLDER);
    r.write(".gitignore", "evil.py\n");
    r.commit();
    let (code, out) = broken(&r);
    assert!(code == 3 && out.contains("safe.directory"), "{code} {out}");
    assert_eq!(r.scan().0, 1);

    // A plain directory is not a repository git fails on.
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("build")).unwrap();
    std::fs::write(d.path().join("build/gen.py"), PLACEHOLDER).unwrap();
    std::fs::write(d.path().join("app.py"), "x = 1\n").unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    c.args(["scan", "."]).current_dir(d.path());
    assert_eq!(finish(c).0, 0);
}

// @req(CP-72)
#[test]
fn a_scan_that_read_nothing_says_so() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("main.zig"), "pub fn main() void {}\n").unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    c.args(["scan", "."]).current_dir(d.path());
    let (code, out) = finish(c);
    assert!(code == 0 && out.contains("checked nothing"), "{code} {out}");
}

/// Names that are not UTF-8 name real files: their content, their link
/// targets and their absence are all part of the digest.
// @req(CP-72)
#[cfg(target_os = "linux")]
#[test]
fn the_input_digest_reads_files_whatever_their_name() {
    use codeproof::artifact::input_tree_digest;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let r = Repo::new();
    let root = r.path("");
    let odd = root.join(OsStr::from_bytes(b"caf\xe9.csv"));
    let dir = root.join(OsStr::from_bytes(b"d\xe9"));
    let link = root.join(OsStr::from_bytes(b"l"));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(&odd, "1").unwrap();
    std::fs::write(dir.join("x"), "1").unwrap();
    std::os::unix::fs::symlink(OsStr::from_bytes(b"a\xe9"), &link).unwrap();
    r.commit();
    let digest = || input_tree_digest(&root).unwrap();
    let mut seen = std::collections::BTreeSet::from([digest()]);
    let mut changed = |what: &str| assert!(seen.insert(digest()), "{what} went unnoticed");
    std::fs::write(&odd, "2").unwrap();
    changed("content");
    std::fs::write(dir.join("x"), "2").unwrap();
    changed("content below an odd directory");
    std::fs::write(root.join(OsStr::from_bytes(b"caf\xea.csv")), "2").unwrap();
    changed("a second odd name");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(OsStr::from_bytes(b"a\xea"), &link).unwrap();
    changed("a link target");
    std::fs::remove_file(&odd).unwrap();
    changed("deletion");
}

/// The digest of an ordinary tree is what rc.3 computed, so its reports
/// stay fresh.
// @req(CP-72)
#[test]
fn the_input_digest_of_an_ordinary_tree_is_unchanged() {
    use sha2::{Digest, Sha256};
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    std::fs::write(d.path().join("sub/b.txt"), "b").unwrap();
    std::fs::write(d.path().join("sub-a.txt"), "a").unwrap();
    let mut h = Sha256::new();
    for (name, text) in [("sub-a.txt", "a"), ("sub/b.txt", "b")] {
        h.update(format!("F:{name}\0"));
        h.update(Sha256::digest(text));
        h.update([0u8]);
    }
    let digest = codeproof::artifact::input_tree_digest(d.path()).unwrap();
    assert_eq!(digest, format!("{:x}", h.finalize()));
}

/// Data that only a build-directory exclude or a brace pattern covers is an
/// input all the same.
// @req(CP-72)
#[test]
fn the_input_digest_covers_tracked_files_in_build_directories() {
    let r = Repo::new();
    r.write("build/data.csv", "1");
    let root = r.path("");
    let digest = || codeproof::artifact::input_tree_digest(&root).unwrap();
    let untracked = digest();
    r.write("build/data.csv", "2");
    assert_eq!(digest(), untracked, "build output is no input");
    r.commit();
    let tracked = digest();
    r.write("build/data.csv", "3");
    assert_ne!(digest(), tracked);
}

/// A committed link at the output path, or on the way to it, does not
/// redirect a report.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn reports_are_not_written_through_committed_links() {
    use std::os::unix::fs::symlink;
    let r = Repo::new();
    let victim = r.dir.path().join("victim");
    std::fs::write(&victim, "keep").unwrap();
    symlink(&victim, r.path("out.json")).unwrap();
    symlink(r.dir.path().join("new"), r.path("dangling.json")).unwrap();
    symlink(r.dir.path(), r.path("linked")).unwrap();
    r.commit();
    for out in ["out.json", "dangling.json"] {
        let (code, text) = r.run(&["scan", ".", "--format", "json", "--output", out]);
        assert_eq!(code, 0, "{text}");
        let written = std::fs::read_to_string(r.path(out)).unwrap();
        assert!(serde_json::from_str::<Value>(&written).is_ok(), "{written}");
        assert!(std::fs::symlink_metadata(r.path(out)).unwrap().is_file());
    }
    let (code, text) = r.run(&["scan", ".", "--output", "linked/victim"]);
    assert!(code == 2 && text.contains("symbolic link"), "{code} {text}");
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    assert!(!r.dir.path().join("new").exists());

    // Controls: a device, and a link the user keeps outside the repository.
    let o = r
        .command(&["scan", ".", "--format", "json", "--output", "/dev/stdout"])
        .output()
        .unwrap();
    assert!(serde_json::from_slice::<Value>(&o.stdout).is_ok(), "{o:?}");
    let own = r.dir.path().join("latest.json");
    symlink(&victim, &own).unwrap();
    let (code, text) = r.run(&["scan", ".", "--output", own.to_str().unwrap()]);
    assert_eq!(code, 0, "{text}");
    assert!(std::fs::symlink_metadata(&own).unwrap().is_symlink());
    assert_ne!(std::fs::read_to_string(&victim).unwrap(), "keep");
}

/// A replaced file keeps its mode, a new one gets the umask's.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn written_files_keep_ordinary_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    r.write("reference", "");
    r.run(&["scan", ".", "--output", "sub/new.txt"]);
    assert_eq!(mode(&r.path("sub/new.txt")), mode(&r.path("reference")));
    std::fs::set_permissions(r.path("reference"), std::fs::Permissions::from_mode(0o640)).unwrap();
    r.run(&["scan", ".", "--output", "reference"]);
    assert_eq!(mode(&r.path("reference")), 0o640);
}

// @req(CP-72)
#[cfg(unix)]
#[test]
fn the_artifact_directory_may_not_be_a_link() {
    let r = Repo::new();
    std::os::unix::fs::symlink(r.dir.path(), r.path(".codeproof")).unwrap();
    r.write(
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"true\"\n",
    );
    r.commit();
    let (code, out) = r.run(&["verify", "."]);
    assert!(code == 2 && out.contains("symbolic link"), "{code} {out}");
    assert!(!r.dir.path().join("report.json").exists());
}

/// `params` as a list reads as the fields of the params in order, past the
/// check of every path in them.
// @req(CP-72)
#[test]
fn list_params_do_not_escape_the_root() {
    use codeproof::api::{ApiConfig, ApiRequest, handle};
    let ask = |params: Value| {
        let req: ApiRequest =
            serde_json::from_value(json!({"id": 1, "method": "scan", "params": params})).unwrap();
        handle(&req, &ApiConfig::default())
    };
    let d = tempfile::tempdir().unwrap();
    let at = d.path().to_str().unwrap();
    assert!(ask(json!({"path": at})).ok);
    let refused = ask(json!([at]));
    assert_eq!(refused.error.unwrap().code, "invalid_request");
}

/// The API protects the policy file as `codeproof gate` does, whether or not
/// the caller names it.
// @req(CP-72)
#[test]
fn the_api_gate_finds_the_policy_in_the_repository_itself() {
    use codeproof::api::{ApiConfig, ApiRequest, handle};
    let r = Repo::new();
    r.write(
        "codeproof.policy.toml",
        "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n[protect]\npaths = [\"golden/**\"]\n",
    );
    r.commit();
    let (code, out) = r.run(&["verify", ".", "--skip-tests"]);
    assert!(code != 2, "{out}");
    let ask = |extra: Value| {
        let mut params = json!({
            "policy": r.path("codeproof.policy.toml"),
            "reports": [r.path(".codeproof/report.json")],
            "changed_paths": ["codeproof.policy.toml"],
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let req: ApiRequest =
            serde_json::from_value(json!({"id": 1, "method": "gate", "params": params})).unwrap();
        handle(&req, &ApiConfig::default())
    };
    for extra in [
        json!({}),
        json!({"repo_root": r.path("")}),
        json!({"policy_repo_path": "codeproof.policy.toml"}),
    ] {
        let answer = ask(extra.clone());
        let d = answer
            .result
            .unwrap_or_else(|| panic!("{:?}", answer.error));
        assert!(
            d["protection"]
                .to_string()
                .contains("codeproof.policy.toml"),
            "{extra}: {d}"
        );
        assert_eq!(d["outcome"], "block", "{extra}: {d}");
    }
    let wrong = ask(json!({"repo_root": r.path(""), "policy_repo_path": "other.toml"}));
    assert!(!wrong.ok);
}

/// The integrations put the installed release first on PATH: never from a
/// directory the repository can fill.
// @req(CP-72)
#[test]
fn the_integrations_install_outside_the_checkout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "integrations/gitlab/codeproof.gitlab-ci.yml",
        "integrations/buildkite/hooks/command",
    ] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        assert!(!text.contains(".codeproof-bin"), "{file}");
        assert!(
            text.contains("CODEPROOF_INSTALL_DIR=\"$(mktemp -d)\""),
            "{file}"
        );
    }
}

/// The agent names the settings after the plugin's reference, so both names
/// must work, and an unknown one must stop the step.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn the_buildkite_plugin_reads_its_settings_under_either_name() {
    use std::os::unix::fs::PermissionsExt;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/buildkite/hooks/command");
    let d = tempfile::tempdir().unwrap();
    let hooks = d.path().join("integrations/buildkite/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::create_dir(d.path().join("scripts")).unwrap();
    std::fs::copy(source, hooks.join("command")).unwrap();
    // An installer that puts a `codeproof` there which prints its arguments.
    let installer = "printf '#!/bin/sh\\necho \"ran $*\"\\n' > \"$CODEPROOF_INSTALL_DIR/codeproof\"\nchmod 755 \"$CODEPROOF_INSTALL_DIR/codeproof\"\necho \"version $1\"\n";
    std::fs::write(d.path().join("scripts/install.sh"), installer).unwrap();
    std::fs::set_permissions(
        hooks.join("command"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let run = |env: &[(&str, &str)]| {
        let mut c = Command::new("bash");
        c.arg(hooks.join("command")).current_dir(d.path());
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("BUILDKITE")) {
            c.env_remove(k);
        }
        c.envs(env.iter().copied());
        finish(c)
    };
    for name in ["CODEPROOF", "BUILDKITE"] {
        let (mode, version) = (
            format!("BUILDKITE_PLUGIN_{name}_MODE"),
            format!("BUILDKITE_PLUGIN_{name}_VERSION"),
        );
        let (code, out) = run(&[(&mode, "verify"), (&version, "v9.9.9")]);
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains("ran verify .") && out.contains("version v9.9.9"),
            "{out}"
        );
        let (code, out) = run(&[(&format!("BUILDKITE_PLUGIN_{name}_MOED"), "verify")]);
        assert!(code == 2 && out.contains("_MOED"), "{code} {out}");
    }
    let (code, out) = run(&[]);
    assert!(
        code == 0 && out.contains("ran scan . --fail-on high"),
        "{out}"
    );
}
