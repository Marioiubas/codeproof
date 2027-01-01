//! v0.38: robustness (CP-66).
//!
//! - Isolated mode works on a private copy of the tree, never a read-write
//!   bind mount of the original (the 0.25 residual, S11).
//! - `kill -9` during `mutate` leaves the original tree byte-for-byte as it
//!   was.
//! - The SARIF CodeProof writes validates against the official SARIF 2.1.0
//!   schema (vendored in `tests/data/sarif`).
//! - The CI suite-growth gate (`examples/suite_growth`) and test sharding
//!   (`scripts/test-shards.sh`).
//!
//! The HTTP soak test is in `tests/v380_soak_tests.rs`, alone in its binary
//! because it counts the process's threads and file descriptors.

#[allow(dead_code)]
#[path = "../examples/suite_growth/growth.rs"]
mod growth;

use codeproof::exec::{ContainerIsolationConfig, IsolatedWorkspace, copy_tree_for_isolation};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Every path under `root` with its bytes (files), target (links) or
/// nothing (directories), hashed in path order. Links are not followed.
fn tree_hash(root: &Path) -> String {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let ty = e.file_type().unwrap();
            if ty.is_symlink() {
                let t = std::fs::read_link(&p).unwrap();
                entries.push((rel, format!("L{}", t.display()).into_bytes()));
            } else if ty.is_dir() {
                entries.push((rel, b"D".to_vec()));
                stack.push(p);
            } else {
                let mut bytes = b"F".to_vec();
                bytes.extend(std::fs::read(&p).unwrap());
                entries.push((rel, bytes));
            }
        }
    }
    entries.sort();
    let mut h = Sha256::new();
    for (rel, bytes) in &entries {
        h.update(rel.as_bytes());
        h.update([0]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    hex::encode(h.finalize())
}

fn names_under(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name() == name {
                found.push(p.clone());
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Isolated mode: a copy, not a bind mount of the original.

fn arg_after<'a>(args: &'a [String], flag: &str, pred: impl Fn(&str) -> bool) -> Vec<&'a str> {
    args.windows(2)
        .filter(|w| w[0] == flag && pred(&w[1]))
        .map(|w| w[1].as_str())
        .collect()
}

// @req(CP-66)
#[test]
fn isolated_run_args_mount_the_copy_and_never_the_original_tree() {
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "src/lib.rs", "pub fn f() {}\n");
    std::fs::create_dir_all(src.path().join(".git/hooks")).unwrap();
    std::fs::write(src.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let ws = IsolatedWorkspace::copy_of(src.path()).unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let in_tree = ws.path().join("coverage");
    let cfg = ContainerIsolationConfig::for_image("alpine:3.20");
    let args = cfg
        .build_isolated_run_args(
            "codeproof-test-1",
            "true",
            &ws,
            &[
                ("COV_IN_TREE", &in_tree),
                ("NODE_V8_COVERAGE", out_dir.path()),
            ],
            &[],
        )
        .unwrap();

    assert!(
        arg_after(&args, "-v", |_| true).is_empty(),
        "bind mounts use --mount"
    );
    let mounts = arg_after(&args, "--mount", |_| true);
    let workspace_mount = format!("type=bind,source={},target=/workspace", ws.path().display());
    assert!(
        mounts.contains(&workspace_mount.as_str()),
        "the copy is the workspace: {mounts:?}"
    );
    let original = src.path().to_string_lossy().into_owned();
    for m in &mounts {
        let host = m
            .strip_prefix("type=bind,source=")
            .and_then(|r| r.split_once(",target="))
            .map_or(*m, |(h, _)| h);
        if host.starts_with(&original) {
            assert!(
                m.ends_with(",target=/workspace/.git,readonly"),
                "only the original .git may be mounted, read-only: {m}"
            );
        }
    }
    assert!(
        mounts.contains(
            &format!(
                "type=bind,source={},target=/workspace/.git,readonly",
                src.path().join(".git").display()
            )
            .as_str()
        ),
        "{mounts:?}"
    );
    // The copy is faithful, outside `.git`, whose mount point is empty.
    assert_eq!(
        std::fs::read_to_string(ws.path().join("src/lib.rs")).unwrap(),
        "pub fn f() {}\n"
    );
    assert!(ws.path().join(".git").is_dir());
    assert_eq!(
        std::fs::read_dir(ws.path().join(".git")).unwrap().count(),
        0
    );
    // Output paths: inside the copy, mapped under the workdir; a private
    // directory outside it, mounted so the output survives the container.
    let envs = arg_after(&args, "-e", |_| true);
    assert!(
        envs.contains(&"COV_IN_TREE=/workspace/coverage"),
        "{envs:?}"
    );
    assert!(
        envs.contains(&"NODE_V8_COVERAGE=/codeproof-env/1"),
        "{envs:?}"
    );
    assert!(
        mounts.contains(
            &format!(
                "type=bind,source={},target=/codeproof-env/1",
                out_dir.path().display()
            )
            .as_str()
        ),
        "{mounts:?}"
    );
    // Hardening is unchanged.
    for flag in ["--read-only", "--rm"] {
        assert!(args.iter().any(|a| a == flag), "{flag} missing: {args:?}");
    }
    assert_eq!(arg_after(&args, "--network", |_| true), vec!["none"]);
    assert_eq!(arg_after(&args, "--cap-drop", |_| true), vec!["ALL"]);
    // The command runs under the watchdog that ends the container with its
    // client, as `$1` of the wrapper, never interpolated into it.
    assert_eq!(
        args[args.len() - 7..],
        [
            "--",
            "alpine:3.20",
            "sh",
            "-c",
            codeproof::exec::CONTAINER_WRAPPER,
            "sh",
            "true"
        ]
    );
    assert!(args.iter().any(|a| a == "--interactive"), "{args:?}");

    // The copy is removed with the workspace, and the original is intact.
    let copy_root = ws.path().parent().unwrap().to_path_buf();
    assert!(copy_root.exists());
    drop(ws);
    assert!(!copy_root.exists(), "the workspace copy outlived its run");
    assert_eq!(
        std::fs::read_to_string(src.path().join("src/lib.rs")).unwrap(),
        "pub fn f() {}\n"
    );
}

// @req(CP-66)
#[test]
fn the_isolation_copy_is_faithful_and_never_follows_links() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "host secret\n").unwrap();
    let src = tempfile::tempdir().unwrap();
    let s = src.path();
    write(s, "a.txt", "alpha\n");
    write(s, "target/debug/build.out", "build output is copied too\n");
    write(s, "node_modules/m/index.js", "module.exports = 1;\n");
    write(s, ".hidden/x", "hidden\n");
    write(s, "nested/.git", "gitdir: elsewhere\n"); // only the top-level .git is left out
    std::fs::create_dir_all(s.join(".git")).unwrap();
    std::fs::write(s.join(".git/config"), "[core]\n").unwrap();
    // Deep enough that a recursive copy would be risky on a small stack.
    let mut deep = s.to_path_buf();
    for i in 0..200 {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("leaf.txt"), "leaf\n").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    std::fs::File::options()
        .write(true)
        .open(s.join("a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        write(s, "run.sh", "#!/bin/sh\necho hi\n");
        std::fs::set_permissions(s.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        write(s, "ro/file.txt", "read-only dir\n");
        symlink("a.txt", s.join("inside-link")).unwrap();
        symlink(outside.path().join("secret.txt"), s.join("outside-link")).unwrap();
        symlink("../../../../etc/passwd", s.join("relative-escape")).unwrap();
        symlink("does-not-exist", s.join("dangling")).unwrap();
        symlink(outside.path(), s.join("outside-dir-link")).unwrap();
        std::fs::set_permissions(s.join("ro"), std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    let dst_parent = tempfile::tempdir().unwrap();
    let dst = dst_parent.path().join("copy");
    copy_tree_for_isolation(s, &dst).unwrap();

    for rel in [
        "a.txt",
        "target/debug/build.out",
        "node_modules/m/index.js",
        ".hidden/x",
        "nested/.git",
    ] {
        assert_eq!(
            std::fs::read(s.join(rel)).unwrap(),
            std::fs::read(dst.join(rel)).unwrap(),
            "{rel}"
        );
    }
    assert!(
        !dst.join(".git").exists(),
        "the top-level .git is mounted, not copied"
    );
    let mut deep_copy = dst.clone();
    for i in 0..200 {
        deep_copy = deep_copy.join(format!("d{i}"));
    }
    assert_eq!(
        std::fs::read_to_string(deep_copy.join("leaf.txt")).unwrap(),
        "leaf\n"
    );
    assert_eq!(
        std::fs::metadata(dst.join("a.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        old,
        "modification times are kept, so build tools do not rebuild everything"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode(&dst.join("run.sh")),
            0o755,
            "the executable bit is kept"
        );
        assert_eq!(
            mode(&dst.join("ro")),
            0o555,
            "directory permissions are kept"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("ro/file.txt")).unwrap(),
            "read-only dir\n"
        );
        for (link, target) in [
            ("inside-link", PathBuf::from("a.txt")),
            ("outside-link", outside.path().join("secret.txt")),
            ("relative-escape", PathBuf::from("../../../../etc/passwd")),
            ("dangling", PathBuf::from("does-not-exist")),
            ("outside-dir-link", outside.path().to_path_buf()),
        ] {
            let meta = std::fs::symlink_metadata(dst.join(link)).unwrap();
            assert!(
                meta.file_type().is_symlink(),
                "{link} must stay a link, not a copy of its target"
            );
            assert_eq!(
                std::fs::read_link(dst.join(link)).unwrap(),
                target,
                "{link}"
            );
        }
        // Nothing from outside the tree was pulled in through a link.
        assert!(names_under(&dst, "secret.txt").is_empty());
        assert_eq!(tree_hash(outside.path()), {
            let o = tempfile::tempdir().unwrap();
            std::fs::write(o.path().join("secret.txt"), "host secret\n").unwrap();
            tree_hash(o.path())
        });
        // Let the temporary directories be removed.
        std::fs::set_permissions(s.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dst.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(
        copy_tree_for_isolation(s, &dst).is_err(),
        "the destination must be new"
    );
}

// @req(CP-66)
#[test]
fn a_copy_made_inside_the_tree_does_not_copy_itself() {
    // `TMPDIR` under the repository puts the copy inside the tree it copies.
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "a.txt", "a\n");
    std::fs::create_dir(src.path().join("tmp")).unwrap();
    let dst = src.path().join("tmp/copy");
    copy_tree_for_isolation(src.path(), &dst).unwrap();
    assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "a\n");
    assert!(dst.join("tmp").is_dir());
    assert!(
        !dst.join("tmp/copy").exists(),
        "the copy was copied into itself"
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn a_workspace_with_read_only_directories_is_still_removed() {
    use std::os::unix::fs::PermissionsExt;
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "locked/inner/f.txt", "x\n");
    for d in ["locked/inner", "locked"] {
        std::fs::set_permissions(src.path().join(d), std::fs::Permissions::from_mode(0o555))
            .unwrap();
    }
    let ws = IsolatedWorkspace::copy_of(src.path()).unwrap();
    let parent = ws.path().parent().unwrap().to_path_buf();
    assert_eq!(
        std::fs::metadata(ws.path().join("locked"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o555
    );
    drop(ws);
    assert!(
        !parent.exists(),
        "read-only directories blocked the removal of the copy"
    );
    for d in ["locked", "locked/inner"] {
        std::fs::set_permissions(src.path().join(d), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
}

/// A stand-in for `docker`: answers `info` and `rm`, and runs `run`'s
/// command on the host directory mounted at `/workspace`, as a container
/// would. It logs its arguments so the test can see the mounts.
#[cfg(unix)]
const FAKE_DOCKER: &str = r#"#!/bin/sh
case "$1" in
  info|rm) exit 0 ;;
  run) shift ;;
  *) exit 2 ;;
esac
printf '%s\n' "$@" > "$FAKE_DOCKER_LOG"
src=""; prev=""; cmd=""
for a in "$@"; do
  if [ "$prev" = "--mount" ]; then
    case "$a" in
      type=bind,source=*,target=/workspace) src="${a#type=bind,source=}"; src="${src%,target=/workspace}" ;;
    esac
  fi
  prev="$a"; cmd="$a"
done
[ -n "$src" ] || { echo "no /workspace mount" >&2; exit 3; }
cd "$src" && exec sh -c "$cmd"
"#;

// @req(CP-66)
#[cfg(unix)]
#[test]
fn an_isolated_run_writes_only_to_its_copy_and_the_copy_is_removed() {
    use std::os::unix::fs::PermissionsExt;
    let tools = tempfile::tempdir().unwrap();
    std::fs::write(tools.path().join("docker"), FAKE_DOCKER).unwrap();
    std::fs::set_permissions(
        tools.path().join("docker"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("docker-args.log");
    let scratch = tmp.path().join("tmp");
    std::fs::create_dir(&scratch).unwrap();

    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write(root, "lib.py", "def add(a, b):\n    return a + b\n");
    write(
        root,
        "test_lib.py",
        "from lib import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    );
    // A hostile suite: rewrites a source file, plants files (a fake git
    // hook among them) and reports the name of the directory above the one it
    // ran in: a whole path of the copy is shown as that of the project (since
    // 1.0.0-rc.13).
    write(
        root,
        "codeproof.toml",
        "[project]\nname = \"iso\"\ntest_command = \"echo tampered > lib.py; echo planted > planted.txt; mkdir -p .git/hooks && echo 'exit 0' > .git/hooks/pre-commit; echo RAN-IN=$(basename $(dirname $PWD)); echo '1 passed'\"\n",
    );
    let before = tree_hash(root);
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = bin()
        .args(["--color", "never", "verify"])
        .arg(root)
        .args([
            "--exec-mode",
            "isolated",
            "--container-image",
            "alpine:3.20",
            "--container-runtime",
            "docker",
            "--no-artifact",
            "--format",
            "json",
        ])
        .env("PATH", path)
        .env("FAKE_DOCKER_LOG", &log)
        .env("TMPDIR", &scratch)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let report: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)));
    let run = &report["test_run"];
    assert_eq!(run["passed"], true, "{run}");
    let tail = run["stdout_tail"].as_str().unwrap();
    let ran_in = tail
        .lines()
        .find_map(|l| l.strip_prefix("RAN-IN="))
        .unwrap_or_else(|| panic!("{tail}"));
    assert!(
        ran_in.starts_with("codeproof-isolated-"),
        "the command ran below {ran_in}, not in a copy"
    );
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(
        !args
            .lines()
            .any(|a| a.contains(&format!("source={},", root.display()))),
        "the original tree was mounted: {args}"
    );

    assert_eq!(
        tree_hash(root),
        before,
        "the isolated run changed the original tree"
    );
    assert!(!root.join("planted.txt").exists());
    assert!(!root.join(".git").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("lib.py")).unwrap(),
        "def add(a, b):\n    return a + b\n"
    );
    assert_eq!(
        std::fs::read_dir(&scratch).unwrap().count(),
        0,
        "the workspace copy was not removed"
    );
}

// ---------------------------------------------------------------------------
// kill -9 during `mutate`.

// @req(CP-66)
#[test]
fn killing_mutate_mid_run_leaves_the_original_tree_untouched() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write(root, "lib.py", "def add(a, b):\n    return a + b\n");
    // Passes on the original; on a mutant it marks that mutation is under
    // way and stays busy, so the kill lands mid-run.
    write(
        root,
        "check.sh",
        "if grep -q 'return a + b' lib.py; then exit 0; fi\n: > mutant-running\nsleep 15\nexit 1\n",
    );
    write(
        root,
        "codeproof.toml",
        "[project]\nname = \"m\"\ntest_command = \"sh check.sh\"\n",
    );
    let before = tree_hash(root);
    let scratch = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();

    let mut child = bin()
        .args([
            "mutate",
            ".",
            "--no-cache",
            "--jobs",
            "1",
            "--format",
            "json",
        ])
        .current_dir(root)
        .env("TMPDIR", scratch.path())
        .env("TMP", scratch.path())
        .env("TEMP", scratch.path())
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let marker = loop {
        // Searched in the original too, so a mutant applied in place is
        // reported as such.
        if let Some(m) = names_under(scratch.path(), "mutant-running")
            .into_iter()
            .chain(names_under(root, "mutant-running"))
            .next()
        {
            break m;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("mutate exited ({status}) before a mutant ran");
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "no mutant started within 120 s"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    // A hard kill: SIGKILL on Unix, TerminateProcess on Windows. Nothing in
    // CodeProof gets to run (no destructor, no restore).
    child.kill().unwrap();
    child.wait().unwrap();

    // The kill landed while a mutant was applied: in the copy.
    let mutated = std::fs::read_to_string(marker.parent().unwrap().join("lib.py")).unwrap();
    assert!(
        !mutated.contains("return a + b"),
        "the marker's workspace holds the mutant: {mutated}"
    );
    assert!(
        !marker.starts_with(root),
        "the mutant ran in the original tree"
    );
    // The original: same paths, same bytes, nothing added.
    assert_eq!(
        tree_hash(root),
        before,
        "kill -9 during mutate changed the original tree"
    );
    assert!(names_under(root, "mutant-running").is_empty());
    assert_eq!(
        std::fs::read_to_string(root.join("lib.py")).unwrap(),
        "def add(a, b):\n    return a + b\n"
    );
}

// ---------------------------------------------------------------------------
// SARIF 2.1.0 schema validation.

fn sarif_validator() -> jsonschema::Validator {
    let schema: Value = serde_json::from_slice(
        &std::fs::read(repo().join("tests/data/sarif/sarif-schema-2.1.0.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(
            std::fs::read(repo().join("tests/data/sarif/sarif-schema-2.1.0.json")).unwrap()
        )),
        "c3b4bb2d6093897483348925aaa73af03b3e3f4bd4ca38cef26dcb4212a2682e",
        "the vendored schema differs from the recorded upstream copy"
    );
    jsonschema::options()
        .should_validate_formats(true)
        .build(&schema)
        .unwrap()
}

fn schema_errors(v: &jsonschema::Validator, doc: &Value) -> Vec<String> {
    v.iter_errors(doc)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect()
}

/// Whether `s` is an RFC 3986 URI reference: only unreserved characters,
/// delimiters and `%XX` escapes (no spaces, backslashes, brackets outside an
/// IP literal or stray `%`), and a `:` before the first `/`, `?` or `#` only
/// after a valid scheme. The vendored SARIF schema is draft-04, whose
/// validator does not check `format: uri-reference`, so this does.
fn is_uri_reference(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'%' {
            if i + 2 >= b.len() {
                return false;
            }
            if !(b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit()) {
                return false;
            }
            i += 3;
            continue;
        }
        let ok = c.is_ascii_alphanumeric() || b"-._~:/?#@!$&'()*+,;=".contains(&c);
        if !ok {
            return false;
        }
        i += 1;
    }
    let first = s.split(['/', '?', '#']).next().unwrap_or("");
    match first.split_once(':') {
        None => true,
        Some((scheme, _)) => {
            let sb = scheme.as_bytes();
            !sb.is_empty()
                && sb[0].is_ascii_alphabetic()
                && sb
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c))
                // A one-letter "scheme" is a Windows drive (`C:x`), not a URI.
                && sb.len() > 1
        }
    }
}

/// What the schema cannot check: every `artifactLocation.uri` is a URI
/// reference, and every `ruleIndex` names a rule of its run whose id is
/// the result's `ruleId`.
fn sarif_semantic_errors(doc: &Value) -> Vec<String> {
    fn uris(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(u)) = m.get("artifactLocation").and_then(|a| a.get("uri"))
                {
                    out.push(u.clone());
                }
                for x in m.values() {
                    uris(x, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| uris(x, out)),
            _ => {}
        }
    }
    let mut errors = Vec::new();
    let mut all = Vec::new();
    uris(doc, &mut all);
    for u in all {
        if !is_uri_reference(&u) {
            errors.push(format!("artifactLocation.uri {u:?} is not a URI reference"));
        }
    }
    for (r, run) in doc["runs"].as_array().into_iter().flatten().enumerate() {
        let rules = run["tool"]["driver"]["rules"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (k, res) in run["results"].as_array().into_iter().flatten().enumerate() {
            let Some(idx) = res.get("ruleIndex") else {
                continue;
            };
            match idx.as_u64().and_then(|i| rules.get(i as usize)) {
                None => errors.push(format!(
                    "runs[{r}].results[{k}].ruleIndex {idx} is not below {}",
                    rules.len()
                )),
                Some(rule) if res.get("ruleId").is_some_and(|id| *id != rule["id"]) => {
                    errors.push(format!(
                        "runs[{r}].results[{k}].ruleIndex {idx} is rule {}, not {}",
                        rule["id"], res["ruleId"]
                    ))
                }
                Some(_) => {}
            }
        }
    }
    errors
}

/// A project with something for every part of the SARIF output: findings
/// of several rules and severities, requirement links, a failing test run
/// and a file that cannot be analysed.
fn sarif_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(
        r,
        "codeproof.toml",
        "[project]\nname = \"sarif\"\ntest_command = \"exit 1\"\n\n[[requirements]]\nid = \"REQ-1\"\ntitle = \"Adds\"\ncriticality = \"critical\"\nfiles = [\"src/calc.py\"]\ntests = [\"REQ-1\"]\n\n[[requirements]]\nid = \"REQ-2\"\ntitle = \"Untested\"\ncriticality = \"high\"\nfiles = [\"src/other.py\"]\ntests = [\"REQ-2\"]\n",
    );
    write(r, "src/calc.py", "def add(a, b):\n    return a + b\n");
    write(r, "src/other.py", "def sub(a, b):\n    return a - b\n");
    write(
        r,
        "tests/test_calc.py",
        "import pytest\nfrom src.calc import add\n\n# @req(REQ-1)\ndef test_add():\n    add(1, 2)\n\n@pytest.mark.skip\ndef test_skipped():\n    assert add(1, 1) == 2\n\ndef test_tautology():\n    assert True\n\n# TODO: real test\ndef test_placeholder():\n    pass\n",
    );
    write(
        r,
        "tests/weird name %20.js",
        "test('x', () => { expect(1).toBe(1); });\n",
    );
    write(
        r,
        "src/config.py",
        &format!(
            "API_KEY = \"{}\"\n",
            ["sk", "-", "0123456789abcdefghijklmnopqrstuv"].concat()
        ),
    );
    write(r, "src/huge.py", &"x = 1\n".repeat(400_000));
    dir
}

// @req(CP-66)
#[test]
fn verify_and_scan_sarif_validate_against_the_sarif_2_1_0_schema() {
    let v = sarif_validator();
    let project = sarif_project();
    let out_dir = tempfile::tempdir().unwrap();
    let verify_out = out_dir.path().join("verify.sarif");
    let o = bin()
        .args(["--color", "never", "verify"])
        .arg(project.path())
        .args(["--no-artifact", "--format", "sarif", "--output"])
        .arg(&verify_out)
        .output()
        .unwrap();
    let verify_doc: Value = serde_json::from_slice(
        &std::fs::read(&verify_out)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr))),
    )
    .unwrap();

    let mut docs = vec![("verify", verify_doc)];
    for target in [
        project.path().to_path_buf(),
        repo().join("fixtures"),
        repo(),
    ] {
        let o = bin()
            .args(["--color", "never", "scan"])
            .arg(&target)
            .args(["--format", "sarif"])
            .output()
            .unwrap();
        let doc: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
            panic!(
                "scan {}: {e}: {}",
                target.display(),
                String::from_utf8_lossy(&o.stderr)
            )
        });
        docs.push(("scan", doc));
    }
    for (what, doc) in &docs {
        let errors = schema_errors(&v, doc);
        assert!(
            errors.is_empty(),
            "{what} SARIF breaks the 2.1.0 schema: {errors:#?}"
        );
        let errors = sarif_semantic_errors(doc);
        assert!(
            errors.is_empty(),
            "{what} SARIF has invalid URIs or rule indexes: {errors:#?}"
        );
        assert_eq!(doc["version"], "2.1.0");
    }
    let results: usize = docs
        .iter()
        .map(|(_, doc)| doc["runs"][0]["results"].as_array().map_or(0, Vec::len))
        .sum();
    assert!(
        docs[0].1["runs"][0]["results"]
            .as_array()
            .is_some_and(|r| !r.is_empty()),
        "the verify document must exercise results"
    );
    assert!(
        results > 20,
        "too few results to exercise the schema: {results}"
    );
}

// @req(CP-66)
#[test]
fn the_sarif_schema_check_rejects_invalid_documents() {
    // Positive control: the validator is not vacuous.
    let v = sarif_validator();
    let project = sarif_project();
    let o = bin()
        .args(["--color", "never", "scan"])
        .arg(project.path())
        .args(["--format", "sarif"])
        .output()
        .unwrap();
    let good: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(schema_errors(&v, &good).is_empty());

    let mut wrong_version = good.clone();
    wrong_version["version"] = "2.0.0".into();
    let mut bad_level = good.clone();
    bad_level["runs"][0]["results"][0]["level"] = "fatal".into();
    let mut no_message = good.clone();
    no_message["runs"][0]["results"][0]
        .as_object_mut()
        .unwrap()
        .remove("message");
    let mut negative_line = good.clone();
    negative_line["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["region"]["startLine"] =
        0.into();
    let mut no_driver = good.clone();
    no_driver["runs"][0]["tool"]
        .as_object_mut()
        .unwrap()
        .remove("driver");
    let mut bad_uri = good.clone();
    bad_uri["$schema"] = "not a uri".into();
    let mut extra_prop = good.clone();
    extra_prop["runs"][0]["tool"]["driver"]["unknownProperty"] = 1.into();
    for (what, doc) in [
        ("version 2.0.0", wrong_version),
        ("level `fatal`", bad_level),
        ("result without message", no_message),
        ("startLine 0", negative_line),
        ("tool without driver", no_driver),
        ("$schema not a URI", bad_uri),
        ("unknown property", extra_prop),
    ] {
        assert!(
            !schema_errors(&v, &doc).is_empty(),
            "the schema check accepted an invalid document: {what}"
        );
    }
}

// ---------------------------------------------------------------------------
// Self-verify reports how long its test run took, whatever the outcome.

// @req(CP-66)
#[test]
fn verify_reports_the_test_run_duration_for_every_outcome() {
    for (cmd, expect) in [
        ("echo 1 passed", "PASS ("),
        ("true", "EXIT 0, NO TEST SEEN ("),
        ("exit 3", "FAIL (exit 3, "),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "test_a.py",
            "def test_a():\n    assert 1 + 1 == 2\n",
        );
        write(
            dir.path(),
            "codeproof.toml",
            &format!("[project]\nname = \"d\"\ntest_command = \"{cmd}\"\n"),
        );
        let o = bin()
            .args(["--color", "never", "verify"])
            .arg(dir.path())
            .arg("--no-artifact")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        let line = out
            .lines()
            .find(|l| l.contains("Test Suite"))
            .unwrap_or_else(|| panic!("{out}"));
        assert!(line.contains(expect), "{line}");
        let before_ms = line
            .split(" ms")
            .next()
            .unwrap_or_else(|| panic!("no duration: {line}"));
        let ms: u64 = before_ms
            .rsplit([' ', '('])
            .next()
            .unwrap()
            .parse()
            .unwrap_or_else(|e| panic!("{e}: {line}"));
        assert!(ms < 60_000, "{line}");
    }
}

// ---------------------------------------------------------------------------
// The suite-growth gate.

const CHANGELOG: &str = "# Changelog\n\n## [0.38.0] - 2027-01-10\n\nRobustness.\n\n### Added\n- Things.\n\n## [0.37.0] - 2026-12-20\n\n- Test suite growth: an old note that must not count.\n";

fn baseline(tests: usize) -> growth::Baseline {
    growth::Baseline {
        release: "0.37.0".into(),
        tests,
        test_binaries: 40,
    }
}

// @req(CP-66)
#[test]
fn the_growth_gate_counts_tests_and_reads_the_top_changelog_section() {
    let list = "src/lib.rs - doc (line 1): test\nalpha: test\nbeta::gamma: test\nbench_x: benchmark\n\n3 tests, 1 benchmark\n";
    assert_eq!(growth::count_listed_tests(list), 3);
    let top = growth::top_release_section(CHANGELOG);
    assert!(
        top.starts_with("## [0.38.0]") && !top.contains("0.37.0"),
        "{top}"
    );
    assert_eq!(growth::growth_note(top), None);
    let noted = CHANGELOG.replace(
        "- Things.\n",
        "- Things.\n- Test suite growth: the fuzz regression corpus adds 400 tests.\n",
    );
    assert_eq!(
        growth::growth_note(growth::top_release_section(&noted)),
        Some("the fuzz regression corpus adds 400 tests.")
    );
    assert_eq!(
        growth::growth_note("## x\n**Test suite growth:** bold form\n"),
        Some("bold form")
    );
    assert_eq!(
        growth::growth_note("## x\nTest suite growth:\n"),
        None,
        "a reason is required"
    );
    let b = growth::Baseline::parse(
        "{\"release\": \"0.37.0\", \"tests\": 1000, \"test_binaries\": 42}",
    )
    .unwrap();
    assert_eq!(
        b,
        growth::Baseline {
            release: "0.37.0".into(),
            tests: 1000,
            test_binaries: 42
        }
    );
    assert_eq!(growth::Baseline::parse(&b.to_json()).unwrap(), b);
    assert!(
        growth::Baseline::parse("{\"release\": \"x\", \"tests\": 0, \"test_binaries\": 1}")
            .is_err()
    );

    // The committed baseline is well formed.
    let committed = std::fs::read_to_string(repo().join(".github/suite-baseline.json")).unwrap();
    let committed = growth::Baseline::parse(&committed).unwrap();
    assert!(
        committed.tests > 500 && committed.test_binaries > 10,
        "{committed:?}"
    );
}

// @req(CP-66)
#[test]
fn the_growth_gate_fails_over_twenty_percent_without_a_note() {
    let b = baseline(1000);
    assert!(!growth::evaluate(&b, 1000, CHANGELOG).fails());
    assert!(
        !growth::evaluate(&b, 1200, CHANGELOG).fails(),
        "exactly 20% is allowed"
    );
    assert!(
        !growth::evaluate(&b, 800, CHANGELOG).fails(),
        "shrinking is allowed"
    );
    // Positive control: 20.1% with no note (only an older release's) fails.
    let v = growth::evaluate(&b, 1201, CHANGELOG);
    assert!(v.fails(), "{v:?}");
    let noted = CHANGELOG.replace(
        "Robustness.\n",
        "Robustness.\n\nTest suite growth: Windows and fuzz regressions.\n",
    );
    let v = growth::evaluate(&b, 1500, &noted);
    assert_eq!(
        v,
        growth::Verdict::Noted {
            growth: 0.5,
            note: "Windows and fuzz regressions.".into()
        }
    );
    assert!(!v.fails());
}

// @req(CP-66)
#[test]
fn the_growth_gate_command_exits_one_on_unexplained_growth() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("base.json"), baseline(10).to_json()).unwrap();
    std::fs::write(d.join("CHANGELOG.md"), CHANGELOG).unwrap();
    let list = |n: usize| (0..n).map(|i| format!("t{i}: test\n")).collect::<String>();
    std::fs::write(d.join("ok.txt"), list(12)).unwrap();
    std::fs::write(d.join("grown.txt"), list(13)).unwrap();
    std::fs::write(d.join("empty.txt"), "").unwrap();
    let gate = |l: &str| {
        let args: Vec<String> = [
            "--baseline",
            &d.join("base.json").to_string_lossy(),
            "--changelog",
            &d.join("CHANGELOG.md").to_string_lossy(),
            "--list",
            &d.join(l).to_string_lossy(),
            "--binaries",
            "40",
            "--duration-ms",
            "61234",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        growth::gate(&args)
    };
    let (code, out) = gate("ok.txt").unwrap();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("within the 20% limit") && out.contains("61.2 s"),
        "{out}"
    );
    let (code, out) = gate("grown.txt").unwrap();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("**FAIL:**"), "{out}");
    assert!(
        gate("empty.txt").is_err(),
        "an empty list is an error, not a pass"
    );

    let written = d.join("new-base.json");
    let args: Vec<String> = [
        "--write-baseline",
        &written.to_string_lossy(),
        "--list",
        &d.join("grown.txt").to_string_lossy(),
        "--binaries",
        "41",
        "--release",
        "0.38.0",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(growth::gate(&args).unwrap().0, 0);
    assert_eq!(
        growth::Baseline::parse(&std::fs::read_to_string(&written).unwrap()).unwrap(),
        growth::Baseline {
            release: "0.38.0".into(),
            tests: 13,
            test_binaries: 41
        }
    );
}

// ---------------------------------------------------------------------------
// CI test sharding.

#[cfg(unix)]
fn shards(args: &[&str]) -> std::process::Output {
    Command::new("bash")
        .arg(repo().join("scripts/test-shards.sh"))
        .args(args)
        .current_dir(repo())
        .output()
        .unwrap()
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn every_test_target_runs_in_exactly_one_shard() {
    let stdout = |o: std::process::Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let all: Vec<String> = stdout(shards(&["targets"]))
        .lines()
        .map(String::from)
        .collect();
    // Every integration test file is a target, plus the unit and doc tests.
    for f in std::fs::read_dir(repo().join("tests")).unwrap().flatten() {
        let p = f.path();
        if p.extension().is_some_and(|e| e == "rs") {
            let name = format!("test:{}", p.file_stem().unwrap().to_string_lossy());
            assert!(all.contains(&name), "{name} is in no shard");
        }
    }
    assert!(all.contains(&"unit".to_string()) && all.contains(&"doc".to_string()));
    let n = 3;
    let dir = tempfile::tempdir().unwrap();
    let mut union = Vec::new();
    for k in 1..=n {
        let list = stdout(shards(&["list", &k.to_string(), &n.to_string()]));
        assert!(!list.trim().is_empty(), "shard {k} is empty");
        std::fs::write(dir.path().join(format!("shard-{k}.txt")), &list).unwrap();
        union.extend(list.lines().map(String::from));
    }
    union.sort();
    let mut sorted_all = all.clone();
    sorted_all.sort();
    assert_eq!(
        union, sorted_all,
        "the shards are not a partition of the targets"
    );
    let check = shards(&["check", "3", &dir.path().to_string_lossy()]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    // Positive controls: a missing shard, a target run twice and a target
    // run nowhere are each caught.
    let broken = tempfile::tempdir().unwrap();
    let b = broken.path();
    for k in 1..=2 {
        std::fs::copy(
            dir.path().join(format!("shard-{k}.txt")),
            b.join(format!("shard-{k}.txt")),
        )
        .unwrap();
    }
    let o = shards(&["check", "3", &b.to_string_lossy()]);
    assert!(!o.status.success(), "a missing shard was accepted");
    let third = std::fs::read_to_string(dir.path().join("shard-3.txt")).unwrap();
    let first_of_third = third.lines().next().unwrap();
    std::fs::write(b.join("shard-3.txt"), format!("{third}{first_of_third}\n")).unwrap();
    let o = shards(&["check", "3", &b.to_string_lossy()]);
    assert!(!o.status.success(), "a target in two shards was accepted");
    std::fs::write(
        b.join("shard-3.txt"),
        third
            .lines()
            .skip(1)
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let o = shards(&["check", "3", &b.to_string_lossy()]);
    assert!(!o.status.success(), "a target in no shard was accepted");
    assert!(String::from_utf8_lossy(&o.stderr).contains(first_of_third));
}

// @req(CP-66)
#[test]
fn the_sarif_uri_and_rule_index_checks_reject_invalid_documents() {
    // Positive control for `sarif_semantic_errors`: what the draft-04
    // schema validator lets through is caught here.
    let doc = |uri: &str, rule_index: Value| {
        serde_json::json!({
            "version": "2.1.0",
            "runs": [{
                "tool": {"driver": {"name": "x", "rules": [{"id": "R1"}, {"id": "R2"}]}},
                "results": [{
                    "ruleId": "R2", "ruleIndex": rule_index, "message": {"text": "m"},
                    "locations": [{"physicalLocation": {
                        "artifactLocation": {"uri": uri, "uriBaseId": "SRCROOT"},
                        "region": {"startLine": 1}
                    }}]
                }]
            }]
        })
    };
    assert!(sarif_semantic_errors(&doc("src/a%20b.rs", 1.into())).is_empty());
    for (what, d) in [
        ("raw space", doc("a b.rs", 1.into())),
        ("backslash path", doc("C:\\x", 1.into())),
        ("stray %", doc("a%zz", 1.into())),
        ("trailing %", doc("a%2", 1.into())),
        ("angle brackets", doc("<a>", 1.into())),
        ("drive letter", doc("C:/x.rs", 1.into())),
        ("ruleIndex out of range", doc("src/a.rs", 99.into())),
        ("ruleIndex of another rule", doc("src/a.rs", 0.into())),
    ] {
        assert!(
            !sarif_semantic_errors(&d).is_empty(),
            "accepted an invalid document: {what}"
        );
    }
    for ok in ["src/a.rs", "a%2Fb", "file:///tmp/x", "", "./a", "a?b#c"] {
        assert!(is_uri_reference(ok), "{ok}");
    }
}

// ---------------------------------------------------------------------------
// Isolated mode: review findings (privacy of the copy, interruption, links
// in outputs, mounts, read-only trees, coverage paths).

/// A `docker` stand-in like [`FAKE_DOCKER`], which also logs `rm` calls to
/// `$FAKE_DOCKER_RM_LOG`, fails `ps` (so the stale-container sweep finds
/// nothing), and with `$FAKE_DOCKER_EXIT` set exits with that code on `run`
/// instead of running the command, as the runtime does when it cannot
/// start a container.
#[cfg(unix)]
const FAKE_DOCKER_LOGGING: &str = r#"#!/bin/sh
case "$1" in
  info) exit 0 ;;
  rm) [ -n "$FAKE_DOCKER_RM_LOG" ] && echo "$*" >> "$FAKE_DOCKER_RM_LOG"; exit 0 ;;
  run) shift ;;
  *) exit 2 ;;
esac
if [ -n "$FAKE_DOCKER_EXIT" ]; then
  echo "docker: Error response from daemon: invalid mount config" >&2
  exit "$FAKE_DOCKER_EXIT"
fi
src=""; prev=""; cmd=""
for a in "$@"; do
  if [ "$prev" = "--mount" ]; then
    case "$a" in
      type=bind,source=*,target=/workspace) src="${a#type=bind,source=}"; src="${src%,target=/workspace}" ;;
      type=bind,\"source=*\",target=/workspace) src="${a#type=bind,\"source=}"; src="${src%\",target=/workspace}" ;;
    esac
  fi
  prev="$a"; cmd="$a"
done
[ -n "$src" ] || { echo "no /workspace mount" >&2; exit 3; }
cd "$src" && exec sh -c "$cmd"
"#;

/// A directory holding an executable `docker` ([`FAKE_DOCKER_LOGGING`]),
/// and the `PATH` that puts it first.
#[cfg(unix)]
fn fake_docker() -> (tempfile::TempDir, String) {
    use std::os::unix::fs::PermissionsExt;
    let tools = tempfile::tempdir().unwrap();
    std::fs::write(tools.path().join("docker"), FAKE_DOCKER_LOGGING).unwrap();
    std::fs::set_permissions(
        tools.path().join("docker"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (tools, path)
}

#[cfg(unix)]
fn isolated_verify(root: &Path, path: &str, tmp: &Path) -> Command {
    let mut c = bin();
    c.args(["--color", "never", "verify"])
        .arg(root)
        .args([
            "--exec-mode",
            "isolated",
            "--container-image",
            "alpine:3.20",
            "--container-runtime",
            "docker",
            "--no-artifact",
            "--format",
            "json",
        ])
        .env("PATH", path)
        .env("TMPDIR", tmp);
    c
}

/// Whether process `pid` has exited (a zombie counts as exited).
#[cfg(unix)]
fn process_exited(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence.
    if unsafe { libc::kill(pid, 0) } != 0 {
        return true;
    }
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| s.rsplit_once(") ").map(|(_, r)| r.starts_with('Z')))
        .unwrap_or(false)
}

#[cfg(unix)]
fn wait_for_file(p: &Path, child: &mut std::process::Child) -> String {
    let start = Instant::now();
    loop {
        if let Ok(s) = std::fs::read_to_string(p)
            && s.ends_with('\n')
        {
            return s;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!(
                "codeproof exited ({status}) before {} appeared",
                p.display()
            );
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{} never appeared",
            p.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn assert_exits_soon(pid: i32, what: &str) {
    let start = Instant::now();
    while !process_exited(pid) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} (pid {pid}) outlived the interrupted codeproof"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn the_isolated_copy_is_private_to_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let src = tempfile::tempdir().unwrap();
    std::fs::set_permissions(src.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    write(src.path(), "a.txt", "a\n");
    let parent = tempfile::tempdir().unwrap();
    let ws = IsolatedWorkspace::copy_of_in(src.path(), parent.path()).unwrap();
    let dir = ws.path().parent().unwrap();
    assert_eq!(
        std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o700,
        "other users can enter the copy's directory"
    );
    // The copy itself keeps the source's modes: the 0700 parent is what
    // keeps other users out.
    assert_eq!(
        std::fs::metadata(ws.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn interrupting_an_isolated_run_removes_the_container_and_the_copy() {
    use std::os::unix::process::ExitStatusExt;
    let (_tools, path) = fake_docker();
    let tmp = tempfile::tempdir().unwrap();
    let scratch = tmp.path().join("tmp");
    std::fs::create_dir(&scratch).unwrap();
    let rm_log = tmp.path().join("rm.log");
    let pid_file = tmp.path().join("pid");
    let project = tempfile::tempdir().unwrap();
    write(
        project.path(),
        "codeproof.toml",
        &format!(
            "[project]\nname = \"sig\"\ntest_command = \"echo $$ > {}; exec sleep 60\"\n",
            pid_file.display()
        ),
    );
    let mut child = isolated_verify(project.path(), &path, &scratch)
        .env("FAKE_DOCKER_RM_LOG", &rm_log)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // The fake client execs the command: this pid is the "docker run" client.
    let client: i32 = wait_for_file(&pid_file, &mut child).trim().parse().unwrap();
    // SAFETY: plain signal delivery to the child we spawned.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let status = child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    assert_exits_soon(client, "the container's client");
    let rm = std::fs::read_to_string(&rm_log).unwrap_or_default();
    assert!(
        rm.lines().any(|l| l.starts_with("rm -f codeproof-")),
        "the container was not removed: {rm:?}"
    );
    assert_eq!(
        std::fs::read_dir(&scratch).unwrap().count(),
        0,
        "the workspace copy outlived the interrupted run"
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn interrupting_a_local_run_kills_the_test_command() {
    use std::os::unix::process::ExitStatusExt;
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("pid");
    let project = tempfile::tempdir().unwrap();
    write(
        project.path(),
        "codeproof.toml",
        &format!(
            "[project]\nname = \"sig\"\ntest_command = \"sleep 60 & echo $! > {}; wait\"\n",
            pid_file.display()
        ),
    );
    let mut cmd = bin();
    cmd.args(["--color", "never", "verify"])
        .arg(project.path())
        .arg("--no-artifact")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // A signal ignored when CodeProof starts stays ignored (`nohup`), and a
    // test run in the background of a non-interactive shell inherits SIGINT
    // ignored: start CodeProof with the default action, as a terminal would.
    // SAFETY: `signal` is async-signal-safe and touches no shared state.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    let sleeper: i32 = wait_for_file(&pid_file, &mut child).trim().parse().unwrap();
    // SAFETY: plain signal delivery to the child we spawned.
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let status = child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGINT), "{status}");
    assert_exits_soon(sleeper, "the test command");
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn interrupting_mutate_kills_the_check_and_removes_the_sandbox() {
    use std::os::unix::process::ExitStatusExt;
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("pid");
    write(root, "lib.py", "def add(a, b):\n    return a + b\n");
    write(
        root,
        "check.sh",
        &format!(
            "if grep -q 'return a + b' lib.py; then exit 0; fi\nsleep 60 &\necho $! > {}\nwait\nexit 1\n",
            pid_file.display()
        ),
    );
    write(
        root,
        "codeproof.toml",
        "[project]\nname = \"m\"\ntest_command = \"sh check.sh\"\n",
    );
    let scratch = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut child = bin()
        .args([
            "mutate",
            ".",
            "--no-cache",
            "--jobs",
            "1",
            "--format",
            "json",
        ])
        .current_dir(root)
        .env("TMPDIR", scratch.path())
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let sleeper: i32 = wait_for_file(&pid_file, &mut child).trim().parse().unwrap();
    // SAFETY: plain signal delivery to the child we spawned.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let status = child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    assert_exits_soon(sleeper, "the mutant's check");
    assert_eq!(
        std::fs::read_dir(scratch.path()).unwrap().count(),
        0,
        "the mutation sandbox outlived the interrupted run"
    );
}

// @req(CP-66)
#[test]
fn containers_are_labelled_and_only_dead_processes_leftovers_are_swept() {
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "a.txt", "a\n");
    let parent = tempfile::tempdir().unwrap();
    let ws = IsolatedWorkspace::copy_of_in(src.path(), parent.path()).unwrap();
    let args = ContainerIsolationConfig::for_image("alpine:3.20")
        .build_isolated_run_args("codeproof-1-2", "true", &ws, &[], &[])
        .unwrap();
    let labels = arg_after(&args, "--label", |_| true);
    assert!(
        labels.contains(&format!("org.codeproof.run={}", std::process::id()).as_str()),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.starts_with("org.codeproof.host=")),
        "{labels:?}"
    );
    let me = std::process::id();
    let names = format!(
        "codeproof-100-1\ncodeproof-200-2\ncodeproof-{me}-3\nother-100-1\ncodeproof-x-1\ncodeproof-300-\n"
    );
    // Process 100 is gone, 200 is alive; this process's own container and
    // names that are not CodeProof's are never swept.
    let stale = codeproof::exec::stale_container_names(&names, |pid| pid == 100 || pid == me);
    assert_eq!(stale, vec!["codeproof-100-1".to_string()]);
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn outputs_are_read_back_without_following_links() {
    use codeproof::confined::read_confined;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "HOST-SECRET\n").unwrap();
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    write(r, "cov/lcov.info", "SF:a.py\nend_of_record\n");
    std::os::unix::fs::symlink(outside.path().join("secret"), r.join("link.info")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", r.join("zero.info")).unwrap();
    std::os::unix::fs::symlink(outside.path(), r.join("dirlink")).unwrap();
    std::fs::write(r.join("big.info"), vec![b'x'; 2048]).unwrap();
    let fifo = std::ffi::CString::new(r.join("fifo.info").to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);

    // A normal file is read, by absolute or relative name.
    assert_eq!(
        read_confined(r, &r.join("cov/lcov.info"), 1024).unwrap(),
        b"SF:a.py\nend_of_record\n"
    );
    assert!(read_confined(r, Path::new("cov/lcov.info"), 1024).is_ok());
    for (what, p) in [
        ("a link to a file outside", r.join("link.info")),
        ("a link to /dev/zero", r.join("zero.info")),
        ("a file under a linked directory", r.join("dirlink/secret")),
        ("a FIFO", r.join("fifo.info")),
        ("a directory", r.join("cov")),
        ("a path outside the root", outside.path().join("secret")),
        ("a path with ..", r.join("cov/../../secret")),
    ] {
        let e = read_confined(r, &p, 1024);
        assert!(e.is_err(), "read {what}");
    }
    // Oversized: an error, not a truncated read.
    let e = read_confined(r, &r.join("big.info"), 1024).unwrap_err();
    assert!(format!("{e:#}").contains("limit"), "{e:#}");
    assert_eq!(
        read_confined(r, &r.join("big.info"), 2048).unwrap().len(),
        2048
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn an_isolated_coverage_link_to_a_host_file_is_refused() {
    let (_tools, path) = fake_docker();
    let tmp = tempfile::tempdir().unwrap();
    let scratch = tmp.path().join("tmp");
    std::fs::create_dir(&scratch).unwrap();
    let host_only = tmp.path().join("private.lcov");
    std::fs::write(
        &host_only,
        "SF:/host/only/secret.py\nDA:1,1\nend_of_record\n",
    )
    .unwrap();
    for target in [host_only.display().to_string(), "/dev/zero".to_string()] {
        let project = tempfile::tempdir().unwrap();
        write(project.path(), "a.py", "def f():\n    return 1\n");
        write(
            project.path(),
            "codeproof.toml",
            &format!(
                "[project]\nname = \"s\"\ntest_command = \"echo 1 passed\"\ncoverage_command = \"ln -sf {target} lcov.info\"\ncoverage_path = \"lcov.info\"\n"
            ),
        );
        let o = isolated_verify(project.path(), &path, &scratch)
            .arg("--collect-coverage")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&o.stderr);
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(2), "{target}: {stdout}\n{stderr}");
        assert!(stderr.contains("refusing to read"), "{target}: {stderr}");
        assert!(!stdout.contains("secret.py"), "{stdout}");
    }
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn a_read_only_root_with_git_is_copied_and_a_failed_copy_is_removed() {
    use std::os::unix::fs::PermissionsExt;
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "a.txt", "a\n");
    std::fs::create_dir(src.path().join(".git")).unwrap();
    std::fs::set_permissions(src.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let ws = IsolatedWorkspace::copy_of_in(src.path(), parent.path());
    std::fs::set_permissions(src.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let ws = ws.unwrap();
    assert!(ws.path().join(".git").is_dir(), "no .git mount point");
    assert_eq!(
        std::fs::metadata(ws.path()).unwrap().permissions().mode() & 0o777,
        0o555,
        "the copy's root keeps the source's mode"
    );
    drop(ws);
    assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);

    // A copy that fails leaves nothing behind.
    let not_a_dir = src.path().join("a.txt");
    let e = IsolatedWorkspace::copy_of_in(&not_a_dir, parent.path()).unwrap_err();
    assert!(
        format!("{e:#}").contains("isolated-mode workspace"),
        "{e:#}"
    );
    assert_eq!(
        std::fs::read_dir(parent.path()).unwrap().count(),
        0,
        "a failed copy was left behind"
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn a_symlinked_git_dir_is_copied_as_a_link_and_not_mounted() {
    let base = tempfile::tempdir().unwrap();
    let real_git = base.path().join("store/real.git");
    std::fs::create_dir_all(real_git.join("hooks")).unwrap();
    let src = base.path().join("repo");
    write(&src, "a.txt", "a\n");
    std::os::unix::fs::symlink(&real_git, src.join(".git")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let ws = IsolatedWorkspace::copy_of_in(&src, parent.path()).unwrap();
    assert_eq!(
        std::fs::read_link(ws.path().join(".git")).unwrap(),
        real_git
    );
    assert!(ws.source_git_dir().is_none());
    let args = ContainerIsolationConfig::for_image("alpine:3.20")
        .build_isolated_run_args("codeproof-1-2", "true", &ws, &[], &[])
        .unwrap();
    let mounts = arg_after(&args, "--mount", |_| true);
    assert_eq!(mounts.len(), 1, "{mounts:?}");
    assert!(!mounts[0].contains(".git"), "{mounts:?}");
}

// @req(CP-66)
#[test]
fn a_temporary_directory_inside_the_tree_is_refused() {
    let src = tempfile::tempdir().unwrap();
    write(src.path(), "a.txt", "a\n");
    let inner = src.path().join("tmp");
    std::fs::create_dir(&inner).unwrap();
    let e = IsolatedWorkspace::copy_of_in(src.path(), &inner).unwrap_err();
    assert!(format!("{e:#}").contains("set TMPDIR"), "{e:#}");
    assert_eq!(std::fs::read_dir(&inner).unwrap().count(), 0);
    // The tree's own root as the temporary directory, too.
    assert!(IsolatedWorkspace::copy_of_in(src.path(), src.path()).is_err());
}

// @req(CP-66)
#[test]
fn bind_mounts_quote_commas_and_accept_colons() {
    use codeproof::exec::bind_mount;
    assert_eq!(
        bind_mount(Path::new("/tmp/a:b/ws"), "/workspace", false).unwrap(),
        "type=bind,source=/tmp/a:b/ws,target=/workspace"
    );
    assert_eq!(
        bind_mount(Path::new("/tmp/a,b\"c"), "/workspace/.git", true).unwrap(),
        "type=bind,\"source=/tmp/a,b\"\"c\",target=/workspace/.git,readonly"
    );
    assert!(bind_mount(Path::new("/tmp/a\nb"), "/workspace", false).is_err());
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn a_colon_in_tmpdir_works_and_a_runtime_failure_is_not_a_failing_test() {
    let (_tools, path) = fake_docker();
    let tmp = tempfile::tempdir().unwrap();
    let scratch = tmp.path().join("t:mp,x");
    std::fs::create_dir(&scratch).unwrap();
    let project = tempfile::tempdir().unwrap();
    write(
        project.path(),
        "codeproof.toml",
        "[project]\nname = \"c\"\ntest_command = \"echo 1 passed\"\n",
    );
    let o = isolated_verify(project.path(), &path, &scratch)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr)));
    assert_eq!(report["test_run"]["passed"], true, "{}", report["test_run"]);

    // The runtime cannot start the container (exit 125): an execution
    // error (exit 2), not a test that failed.
    let o = isolated_verify(project.path(), &path, &scratch)
        .env("FAKE_DOCKER_EXIT", "125")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("exit 125") && stderr.contains("invalid mount"),
        "{stderr}"
    );
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
}

/// A tree whose `sub/` is swapped for a link to `outside` right after the
/// copy opens it: the copy reads the directory it opened, never the link.
// @req(CP-66)
#[cfg(unix)]
#[test]
fn a_directory_swapped_for_a_link_during_the_copy_is_not_followed() {
    let base = tempfile::tempdir().unwrap();
    let outside = base.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("id_rsa"), "HOST-SECRET").unwrap();
    let src = base.path().join("repo");
    write(&src, "sub/a.txt", "a\n");
    let dst = base.path().join("copy");
    let swapped = std::cell::Cell::new(false);
    codeproof::confined::copy_tree_unix_observed(&src, &dst, &mut |opened: &Path| {
        if opened.ends_with("sub") && !swapped.get() {
            std::fs::rename(src.join("sub"), src.join("sub.real")).unwrap();
            std::os::unix::fs::symlink(&outside, src.join("sub")).unwrap();
            swapped.set(true);
        }
    })
    .unwrap();
    assert!(swapped.get());
    assert!(
        !dst.join("sub/id_rsa").exists(),
        "a file outside the tree was copied in"
    );
    assert_eq!(
        std::fs::read_to_string(dst.join("sub/a.txt")).unwrap(),
        "a\n"
    );
}

// @req(CP-66)
#[test]
fn isolated_coverage_paths_map_back_onto_the_repository() {
    use codeproof::runtime::{normalize_coverage_path, with_coverage_roots};
    let repo_dir = tempfile::tempdir().unwrap();
    let copy = tempfile::tempdir().unwrap();
    let copy_root = copy.path().to_string_lossy().into_owned();
    // A Windows copy root, given with `\\`; coverage tools report it with
    // either separator. Checked on every platform.
    let drive_root = "C:\\ci\\copy".to_string();
    let roots = vec!["/workspace".to_string(), copy_root.clone(), drive_root];
    with_coverage_roots(&roots, || {
        for (raw, want) in [
            ("/workspace/src/calc.py", "src/calc.py"),
            ("C:/ci/copy/src/calc.py", "src/calc.py"),
            ("C:\\ci\\copy\\src\\calc.py", "src/calc.py"),
            (&format!("{copy_root}/src/calc.py") as &str, "src/calc.py"),
            ("src/calc.py", "src/calc.py"),
            // Only at a component boundary.
            ("/workspace2/src/calc.py", "/workspace2/src/calc.py"),
            ("/other/src/calc.py", "/other/src/calc.py"),
        ] {
            assert_eq!(normalize_coverage_path(repo_dir.path(), raw), want, "{raw}");
        }
    });
    // Outside the scope, `/workspace` is not a root.
    assert_eq!(
        normalize_coverage_path(repo_dir.path(), "/workspace/src/calc.py"),
        "/workspace/src/calc.py"
    );
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn isolated_coverage_under_the_container_workdir_counts_as_executed() {
    let (_tools, path) = fake_docker();
    let tmp = tempfile::tempdir().unwrap();
    let scratch = tmp.path().join("tmp");
    std::fs::create_dir(&scratch).unwrap();
    // `/workspace/...` as a real container reports it, and the host path
    // of the copy as the fake runtime (which runs in the copy) sees it.
    for prefix in ["/workspace", "$(pwd)"] {
        let project = tempfile::tempdir().unwrap();
        write(
            project.path(),
            "src/calc.py",
            "def add(a, b):\n    return a + b\n",
        );
        write(
            project.path(),
            "test_calc.py",
            "# @req(R1)\ndef test_add():\n    assert True\n",
        );
        write(
            project.path(),
            "codeproof.toml",
            &format!(
                "[project]\nname = \"cov\"\ntest_command = \"echo 1 passed\"\ncoverage_command = \"printf 'SF:%s/src/calc.py\\\\nDA:1,1\\\\nDA:2,1\\\\nend_of_record\\\\n' \\\"{prefix}\\\" > lcov.info\"\ncoverage_path = \"lcov.info\"\n\n[[requirements]]\nid = \"R1\"\ntitle = \"adds\"\ncriticality = \"high\"\nfiles = [\"src/calc.py\"]\ntests = [\"R1\"]\n"
            ),
        );
        let o = isolated_verify(project.path(), &path, &scratch)
            .arg("--collect-coverage")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&o.stdout);
        let report: Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&o.stderr)));
        let never_executed: Vec<&Value> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                f["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("0 executed lines"))
            })
            .collect();
        assert!(never_executed.is_empty(), "{prefix}: {never_executed:#?}");
        let files = report.to_string();
        assert!(files.contains("src/calc.py"), "{prefix}: {files}");
    }
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn the_shard_check_fails_when_an_expected_os_uploaded_nothing() {
    let n = 3;
    let artifacts = tempfile::tempdir().unwrap();
    let a = artifacts.path();
    let lists: Vec<String> = (1..=n)
        .map(|k| {
            let o = shards(&["list", &k.to_string(), &n.to_string()]);
            assert!(o.status.success());
            String::from_utf8(o.stdout).unwrap()
        })
        .collect();
    let upload = |os: &str| {
        for (i, list) in lists.iter().enumerate() {
            let k = i + 1;
            let d = a.join(format!("test-shard-{os}-{k}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("shard-{k}.txt")), list).unwrap();
        }
    };
    upload("ubuntu-latest");
    upload("macos-latest");
    let dir = a.to_string_lossy().into_owned();
    let expected = ["ubuntu-latest", "macos-latest", "windows-latest"];
    let check = |oses: &[&str]| {
        let mut args = vec!["check-os", "3", dir.as_str()];
        args.extend(oses);
        shards(&args)
    };
    // Windows uploaded nothing (every job failed before the upload).
    let o = check(&expected);
    assert!(
        !o.status.success(),
        "an OS that uploaded nothing was accepted"
    );
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("shard 1 of 3 did not run"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    upload("windows-latest");
    let o = check(&expected);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // An OS that is not expected is reported too.
    let o = check(&expected[..2]);
    assert!(!o.status.success(), "an unexpected OS was accepted");

    // The workflow passes exactly the `test` matrix's OSes.
    let ci = std::fs::read_to_string(repo().join(".github/workflows/ci.yml")).unwrap();
    let test_job = &ci[ci.find("\n  test:\n").unwrap()..ci.find("\n  test-shards:\n").unwrap()];
    let matrix_os: Vec<&str> = test_job
        .lines()
        .find_map(|l| l.trim().strip_prefix("os: ["))
        .unwrap()
        .trim_end_matches(']')
        .split(',')
        .map(str::trim)
        .collect();
    let expected_os: Vec<&str> = ci
        .lines()
        .find_map(|l| l.trim().strip_prefix("EXPECTED_OS: "))
        .unwrap()
        .trim_matches('"')
        .split_whitespace()
        .collect();
    assert_eq!(matrix_os, expected_os);
    assert!(ci.contains("scripts/test-shards.sh check-os 3 shards $EXPECTED_OS"));
}

// @req(CP-66)
#[test]
fn every_workflow_step_runs_with_pipefail() {
    // `run:` without a `shell` is `bash -e` on Linux: `cmd | tee` passes
    // when `cmd` fails. The workflows that pipe set bash (`-eo pipefail`)
    // for every step.
    for wf in ["ci.yml", "nightly-load.yml"] {
        let text = std::fs::read_to_string(repo().join(".github/workflows").join(wf)).unwrap();
        assert!(
            text.contains("\ndefaults:\n  run:\n    shell: bash\n"),
            "{wf} has no workflow-wide `shell: bash`"
        );
        assert!(
            !text
                .lines()
                .any(|l| l.trim_start().starts_with("shell:") && l.trim() != "shell: bash"),
            "{wf}: a step overrides the shell"
        );
    }
}
