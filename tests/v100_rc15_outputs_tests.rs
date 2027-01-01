//! 1.0.0-rc.15: what three outputs said of themselves (CP-82).
#![cfg(unix)]

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

fn run(dir: &Path, args: &[&str]) -> (String, Output) {
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (String::from_utf8_lossy(&o.stdout).into_owned(), o)
}

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

// @req(CP-82)
#[test]
fn a_signed_report_does_not_say_that_it_has_no_signature() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "codeproof.toml", "[project]\nname = \"x\"\n");
    write(d.path(), "pay.py", "def pay():\n    return 3\n");
    run(d.path(), &["keygen", "--out-dir", "keys"]);
    let key = "keys/codeproof-ed25519.pem";
    for (signed, args) in [
        (
            true,
            &["verify", ".", "--skip-tests", "--sign-key", key][..],
        ),
        (false, &["verify", ".", "--skip-tests"][..]),
    ] {
        run(d.path(), args);
        let text = std::fs::read_to_string(d.path().join(".codeproof/report.json")).unwrap();
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["signature"].is_object(), signed);
        let notes = report["limitations"].to_string();
        assert_eq!(notes.contains("is not a cryptographic signature"), !signed);
        assert_eq!(notes.contains("is signed with Ed25519"), signed);
        // The text is part of what the digest and the signature are about.
        let public = "keys/codeproof-ed25519.pub.pem";
        let (said, o) = match signed {
            true => run(d.path(), &["check-proof", ".", "--verify-key", public]),
            false => run(d.path(), &["check-proof", "."]),
        };
        assert!(
            o.status.success(),
            "{said}{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
}

// @req(CP-82)
#[test]
fn a_workspace_report_that_is_shown_again_says_that_nothing_checks_it() {
    let d = tempfile::tempdir().unwrap();
    let workspace = "[project]\nname = \"w\"\n[workspace]\nmembers = [\"a\"]\n";
    write(d.path(), "codeproof.toml", workspace);
    write(d.path(), "a/codeproof.toml", "[project]\nname = \"a\"\n");
    write(d.path(), "a/test_x.py", "def test_x():\n    pass\n");
    let args = [
        "verify",
        ".",
        "--skip-tests",
        "--format",
        "json",
        "--output",
        "ws.json",
    ];
    run(d.path(), &args);
    let (shown, _) = run(d.path(), &["render", "--from", "ws.json"]);
    assert!(shown.contains("Workspace verdict: FAIL"), "{shown}");
    assert!(
        shown.contains("a workspace report carries no digest"),
        "{shown}"
    );
}

// @req(CP-82)
#[test]
fn the_name_of_a_file_makes_no_line_of_its_own_in_a_listing() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "codeproof.toml", "[project]\nname = \"x\"\n");
    write(
        d.path(),
        "a\nMAPPED all good.rs",
        "pub fn pay() -> i32 { 3 }\n",
    );
    let (shown, _) = run(d.path(), &["discover", "."]);
    assert!(shown.contains("symbols: pay"), "{shown}");
    assert!(!shown.lines().any(|l| l.starts_with("MAPPED")), "{shown}");
}
