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
            .env("GIT_CONFIG_GLOBAL", r.dir.path().join("none"))
            // GitHub's runners trust every directory there.
            .env("GIT_CONFIG_NOSYSTEM", "1");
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

/// The content of files with these names, a link's target and a file's
/// absence are all part of the input digest.
#[cfg(unix)]
fn every_change_is_in_the_digest(file: &[u8], dir: &[u8], second: &[u8], targets: [&[u8]; 2]) {
    use codeproof::artifact::input_tree_digest;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let r = Repo::new();
    let root = r.path("");
    let file = root.join(OsStr::from_bytes(file));
    let dir = root.join(OsStr::from_bytes(dir));
    let link = root.join("l");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(&file, "1").unwrap();
    std::fs::write(dir.join("x"), "1").unwrap();
    std::os::unix::fs::symlink(OsStr::from_bytes(targets[0]), &link).unwrap();
    r.commit();
    let digest = || input_tree_digest(&root).unwrap();
    let mut seen = std::collections::BTreeSet::from([digest()]);
    let mut changed = |what: &str| assert!(seen.insert(digest()), "{what} went unnoticed");
    std::fs::write(&file, "2").unwrap();
    changed("content");
    std::fs::write(dir.join("x"), "2").unwrap();
    changed("content below an odd directory");
    std::fs::write(root.join(OsStr::from_bytes(second)), "2").unwrap();
    changed("a second odd name");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(OsStr::from_bytes(targets[1]), &link).unwrap();
    changed("a link target");
    std::fs::remove_file(&file).unwrap();
    changed("deletion");
}

// @req(CP-72)
#[cfg(unix)]
#[test]
fn the_input_digest_reads_files_with_odd_names() {
    every_change_is_in_the_digest(
        "caf\u{e9} \"1\".csv".as_bytes(),
        "d\u{e9}\tx".as_bytes(),
        "caf\u{ea}\n.csv".as_bytes(),
        ["a\u{e9}".as_bytes(), "a\u{ea}".as_bytes()],
    );
}

/// Names that are not UTF-8 name real files too. Not mapped to a
/// requirement: macOS refuses such names, so the test cannot run there.
#[cfg(target_os = "linux")]
#[test]
fn the_input_digest_reads_files_whatever_their_name() {
    every_change_is_in_the_digest(
        b"caf\xe9.csv",
        b"d\xe9",
        b"caf\xea.csv",
        [b"a\xe9", b"a\xea"],
    );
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

    // A committed link to a device is no device the user chose.
    symlink("/dev/null", r.path("void.json")).unwrap();
    r.commit();
    r.run(&["scan", ".", "--format", "json", "--output", "void.json"]);
    assert!(std::fs::metadata(r.path("void.json")).unwrap().is_file());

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
    for m in [0o640, 0o666] {
        std::fs::set_permissions(r.path("reference"), std::fs::Permissions::from_mode(m)).unwrap();
        r.run(&["scan", ".", "--output", "reference"]);
        assert_eq!(mode(&r.path("reference")), m);
    }
}

/// Spans and log entries are appended to a file, which a committed link must
/// not choose either.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn nothing_is_appended_through_committed_links() {
    use std::os::unix::fs::symlink;
    let r = Repo::new();
    let victim = r.dir.path().join("victim");
    std::fs::write(&victim, "").unwrap();
    symlink(&victim, r.path("spans.jsonl")).unwrap();
    symlink(r.dir.path().join("new"), r.path("log.jsonl")).unwrap();
    r.write("record.json", "{}");
    r.commit();
    let append = |to: &str| r.run(&["audit", "append", to, "--kind", "policy", "record.json"]);
    let spans = |to: &str| r.run(&["--otel-file", to, "scan", "."]);
    let (code, out) = spans("spans.jsonl");
    assert!(code == 0 && out.contains("spans not written"), "{out}");
    for to in ["log.jsonl", "spans.jsonl"] {
        let (code, out) = append(to);
        assert!(code == 2 && out.contains("symbolic link"), "{code} {out}");
    }
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "");
    assert!(!r.dir.path().join("new").exists());

    // Controls: files of their own, and a link outside the repository.
    let own = r.dir.path().join("own.jsonl");
    symlink(&victim, &own).unwrap();
    assert_eq!(append("fresh.jsonl").0, 0);
    assert_eq!(append("fresh.jsonl").0, 0);
    let log = std::fs::read_to_string(r.path("fresh.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 2);
    let (code, out) = spans(own.to_str().unwrap());
    assert!(code == 0 && !out.contains("not written"), "{out}");
    assert!(
        std::fs::read_to_string(&victim)
            .unwrap()
            .contains("resourceSpans")
    );
}

/// What is sent to a worker is written into a copy of the commit, never
/// through a link the commit holds.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn a_remote_run_writes_through_no_committed_link() {
    use std::os::unix::fs::PermissionsExt;
    for name in ["cp-command.sh", "cp-task.sh"] {
        let r = Repo::new();
        let victim = r.dir.path().join("profile");
        r.write(
            "codeproof.toml",
            "[project]\nname = \"p\"\ntest_command = \"echo planted\"\n",
        );
        std::os::unix::fs::symlink(&victim, r.path(name)).unwrap();
        r.commit();
        let cmesh = r.dir.path().join("cmesh");
        std::fs::write(&cmesh, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&cmesh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut c = r.command(&["remote", ".", "--cmesh", cmesh.to_str().unwrap()]);
        c.env("CMESH_COORDINATOR", "mesh.example.invalid:7070")
            .env("CMESH_FINGERPRINT", "ab".repeat(32))
            .env("CMESH_ADMIN_TOKEN", "a_00000000000000000000000000000000");
        let (code, out) = finish(c);
        assert!(code != 0 && out.contains(name), "{code} {out}");
        assert!(!victim.exists(), "{name}");
    }
}

/// Committed build output is scanned; whoever meets findings there is told
/// how to leave it out.
// @req(CP-72)
#[test]
fn findings_in_build_output_say_how_to_leave_it_out() {
    let r = Repo::new();
    r.write("dist/evil.py", PLACEHOLDER);
    r.commit();
    let (code, out) = r.scan();
    assert!(code == 1 && out.contains("[project].exclude"), "{out}");
    let r = Repo::new();
    r.write("evil.py", PLACEHOLDER);
    r.commit();
    let (code, out) = r.scan();
    assert!(code == 1 && !out.contains("[project].exclude"), "{out}");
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
    // `changed_paths` are relative to the top, so the root must be it.
    r.write("service/a.py", "x = 1\n");
    let below = ask(json!({"repo_root": r.path("service")}));
    let message = below.error.unwrap().message;
    assert!(message.contains("top directory"), "{message}");
}

/// Over HTTP the policy path is made absolute first, which must not hide
/// that a link of the repository leads to it.
// @req(CP-72)
#[cfg(unix)]
#[test]
fn the_http_api_follows_no_link_to_a_policy() {
    use codeproof::api_http::{HttpConfig, serve};
    use std::io::{Read, Write};
    let r = Repo::new();
    r.write(
        "lax.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"static.*\"\n",
    );
    std::os::unix::fs::symlink("lax.toml", r.path("linked.toml")).unwrap();
    r.commit();
    r.run(&["verify", ".", "--skip-tests"]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let token = "tenant-a-0123456789abcdef";
    let cfg = HttpConfig {
        root: Some(r.path("").canonicalize().unwrap()),
        token: Some(token.into()),
        ..Default::default()
    };
    std::thread::spawn(move || serve(listener, &cfg, Some(2)).unwrap());
    let ask = |policy: &str| -> Value {
        let body = json!({"id": 1, "method": "gate", "params": {"policy": policy,
            "reports": [".codeproof/report.json"], "changed_paths": [policy], "repo_root": "."}})
        .to_string();
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        write!(s, "POST /v1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    let control = ask("lax.toml");
    assert_eq!(control["result"]["outcome"], "block", "{control}");
    let linked = ask("linked.toml");
    assert!(linked["result"].is_null(), "{linked}");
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
        // An empty array is an unset variable to bash 3.2.
        assert!(!text.contains(" \"${diff[@]}\""), "{file}");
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

/// A requirement whose test is not compiled on one platform is not tested
/// there, and the self-check on macOS then has no verdict. (On Windows the
/// Unix-only tests are allowed for: `scripts/windows-inconclusive.sh`.)
#[test]
fn a_mapped_test_is_for_no_single_unix() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut wrong = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(tests)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.retain(|path| path.extension().is_some_and(|e| e == "rs"));
    assert!(files.len() > 50, "{files:?}");
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        // The attributes and comments directly above each function.
        let mut above: Vec<&str> = Vec::new();
        for line in text.lines() {
            if line.starts_with("#[") || line.starts_with("//") {
                above.push(line);
                continue;
            }
            let mapped = above.iter().any(|l| l.contains("@req("));
            let single = above.iter().any(|l| l.starts_with("#[cfg(target_os"));
            if line.starts_with("fn ") && mapped && single {
                wrong.push(format!("{}: {line}", path.display()));
            }
            above.clear();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
