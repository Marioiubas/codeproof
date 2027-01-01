//! 1.0.0-rc.15: what the settings of a clone can start (CP-82).
#![cfg(unix)]

use codeproof::accept::gate::check_changed_files;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

fn git(dir: &Path, args: &[&str], input: &str) -> String {
    let mut child = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A clone whose settings check signatures with a program of its own, and in
/// whose history a signed commit adds `gone.txt`.
fn signed_history(dir: &Path, kind: &str) {
    git(dir, &["init", "-q", "."], "");
    std::fs::write(dir.join("gone.txt"), "a\n").unwrap();
    git(dir, &["add", "gone.txt"], "");
    git(dir, &["commit", "-qm", "one"], "");
    let plain = git(dir, &["cat-file", "commit", "HEAD"], "");
    let (head, message) = plain.split_once("\n\n").unwrap();
    let signed = format!(
        "{head}\ngpgsig -----BEGIN {kind}-----\n \n AAAA\n -----END {kind}-----\n\n{message}\n"
    );
    let id = git(
        dir,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        &signed,
    );
    git(dir, &["reset", "-q", "--hard", &id], "");
    std::fs::remove_file(dir.join("gone.txt")).unwrap();
    let program = dir.join("check.sh");
    let ran = dir.join("RAN");
    let script = format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.display());
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.to_str().unwrap();
    std::fs::write(dir.join("signers"), "").unwrap();
    for (key, value) in [
        ("log.showSignature", "true"),
        ("gpg.program", program),
        ("gpg.x509.program", program),
        ("gpg.ssh.program", program),
        ("gpg.ssh.allowedSignersFile", "signers"),
    ] {
        git(dir, &["config", key, value], "");
    }
}

// @req(CP-82)
#[test]
fn a_clone_cannot_name_the_program_that_checks_signatures() {
    for kind in ["PGP SIGNATURE", "SIGNED MESSAGE", "SSH SIGNATURE"] {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        signed_history(dir, kind);
        let ran = dir.join("RAN");

        // The list names a file that only the history knows.
        check_changed_files(dir, &["gone.txt".to_string()]).unwrap();
        assert!(
            !ran.exists(),
            "{kind}: the gate ran the program of the clone"
        );

        // Git by itself does run it.
        git(
            dir,
            &["log", "-1", "--format=%H", "--all", "--", "gone.txt"],
            "",
        );
        assert!(ran.exists(), "{kind}: the control");
    }
}
