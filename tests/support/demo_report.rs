//! A verification report of `fixtures/demo-auth`, made by this test binary.
//!
//! Tests used to read `fixtures/demo-auth/.codeproof/report.json`, which
//! exists only after another test binary has verified the fixture in place.
//! With the suite sharded (0.38) that binary may run on another machine, so
//! each binary that needs the report makes its own: it copies the fixture's
//! sources into a temporary directory and runs `codeproof verify
//! --skip-tests` there, once per process.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub fn demo_auth_report() -> PathBuf {
    static REPORT: OnceLock<PathBuf> = OnceLock::new();
    REPORT
        .get_or_init(|| {
            let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth");
            // Kept for the life of the process; the OS temp directory is
            // cleaned up by the system.
            let root = tempfile::tempdir().unwrap().keep();
            for f in ["Cargo.toml", "Cargo.lock", "codeproof.toml"] {
                std::fs::copy(src.join(f), root.join(f)).unwrap();
            }
            copy_dir(&src.join("src"), &root.join("src"));
            let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
                .args(["--color", "never", "verify"])
                .arg(&root)
                .arg("--skip-tests")
                .output()
                .unwrap();
            let report = root.join(".codeproof/report.json");
            assert!(
                report.is_file(),
                "verify --skip-tests wrote no report: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            report
        })
        .clone()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}
