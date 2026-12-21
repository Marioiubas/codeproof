//! 1.0.0-rc.1 audit closure. Each test reproduces a finding of the rc.1
//! audit swarm (docs/AUDIT_1.0_RC1.md) and asserts it is closed.

use std::fs;
use std::path::Path;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git")
        .status
        .success();
    assert!(ok, "git {args:?} failed");
}

fn pwned(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("PWNED"))
        .collect()
}

/// Finding: a filter driver whose name contains `=` escaped the override,
/// because `git -c filter.x=y.clean=` sets `filter.x`, not `filter.x=y.clean`.
// @req(CP-69)
#[test]
fn a_filter_driver_named_with_an_equals_sign_cannot_run() {
    let temp = tempfile::tempdir().unwrap();
    let outer = temp.path();
    let dir = outer.join("repo");
    fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-q", "."]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/a.py"), "def f(x):\n    return x + 1\n").unwrap();
    fs::write(
        dir.join("codeproof.toml"),
        "[project]\nname = \"p\"\ntest_command = \"true\"\n",
    )
    .unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "init"]);
    let names = ["x=y", "a.b=c", "=", "p q=r"];
    for (i, name) in names.iter().enumerate() {
        let marker = outer.join(format!("PWNED.{i}"));
        git(
            &dir,
            &[
                "config",
                &format!("filter.{name}.clean"),
                &format!("sh -c 'touch {}; cat'", marker.display()),
            ],
        );
        git(&dir, &["config", &format!("filter.{name}.smudge"), "cat"]);
    }
    // One file per driver: for a path, the last matching line wins.
    let mut lines = String::new();
    for (i, name) in names.iter().enumerate() {
        fs::write(dir.join(format!("src/f{i}.py")), "def g():\n    return 1\n").unwrap();
        lines.push_str(&format!("src/f{i}.py filter={name}\n"));
    }
    fs::write(dir.join(".gitattributes"), &lines).unwrap();
    fs::write(dir.join("src/a.py"), "def f(x):\n    return x + 2\n").unwrap();

    // The library calls every git command goes through.
    let st = codeproof::git::hardened_git(&dir)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    codeproof::git_diff::compute_diff_scope(&dir, "HEAD").unwrap();
    codeproof::git_diff::changed_files(&dir, "HEAD").unwrap();
    assert!(pwned(outer).is_empty(), "{:?}", pwned(outer));

    // And the command the audit used.
    let o = Command::new(bin())
        .args(["verify", "repo", "--skip-tests", "--no-artifact"])
        .current_dir(outer)
        .output()
        .unwrap();
    assert!(o.status.code().is_some(), "{o:?}");
    assert!(pwned(outer).is_empty(), "{:?}", pwned(outer));

    // Positive control: plain git does run the drivers, so the test would
    // see an escape.
    let plain = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(plain.status.success());
    assert!(!pwned(outer).is_empty(), "the hostile drivers never ran");
}
