//! v0.38: every input the fuzzers ever crashed on is replayed on stable
//! Rust, through the same `codeproof::fuzzing::run_<target>` function the
//! libFuzzer target calls, so a fixed crash cannot come back unnoticed.
//!
//! Inputs live in `fuzz/regressions/<target>/<name>` (see
//! `docs/FUZZING.md`). The committed seed corpora under `fuzz/corpus/` are
//! replayed too: a seed that crashes would make every fuzzing run start
//! from a crash.
//!
//! Each input runs in a child process (this test binary, re-run as
//! [`fuzz_replay_child`]) whose panic hook aborts, as libFuzzer's does: a
//! panic the code under test catches and turns into an error (the
//! analyzer contains one per file) still counts, and a stack overflow
//! fails one input instead of the whole test binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

/// Time one input may take. The fuzzers run with `-timeout=10`; this
/// bound is looser because the replay shares the machine with the suite.
const TIME_BOUND: Duration = Duration::from_secs(60);

/// The main-thread stack libFuzzer runs a target on.
const FUZZ_STACK: usize = 8 << 20;

const CHILD_TARGET: &str = "CODEPROOF_FUZZ_REPLAY_TARGET";
const CHILD_INPUT: &str = "CODEPROOF_FUZZ_REPLAY_INPUT";

fn fuzz_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz")
}

/// `(target, file)` for every file under `fuzz/<kind>/<target>/`.
fn inputs(kind: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(targets) = std::fs::read_dir(fuzz_dir().join(kind)) else {
        return out;
    };
    for t in targets {
        let t = t.unwrap().path();
        if !t.is_dir() {
            continue;
        }
        let target = t.file_name().unwrap().to_string_lossy().into_owned();
        for f in std::fs::read_dir(&t).unwrap() {
            let f = f.unwrap().path();
            if f.is_file() && !f.file_name().unwrap().to_string_lossy().starts_with('.') {
                out.push((target.clone(), f));
            }
        }
    }
    out.sort();
    out
}

/// The child side of [`replay`]: runs one input, as libFuzzer would, with
/// any panic (caught or not) aborting the process. Without the
/// environment variables the parent sets, it does nothing.
// @req(CP-66)
#[test]
fn fuzz_replay_child() {
    let (Ok(target), Ok(input)) = (std::env::var(CHILD_TARGET), std::env::var(CHILD_INPUT)) else {
        return;
    };
    std::panic::set_hook(Box::new(|info| {
        eprintln!("fuzz replay: {info}");
        std::process::abort();
    }));
    let data = std::fs::read(&input).unwrap();
    std::thread::Builder::new()
        .stack_size(FUZZ_STACK)
        .spawn(move || codeproof::fuzzing::run(&target, &data))
        .unwrap()
        .join()
        .unwrap();
}

/// Replays one input in a child process; the error says how it failed.
fn replay(target: &str, file: &Path) -> Result<(), String> {
    if !codeproof::fuzzing::TARGETS.contains(&target) {
        return Err(format!(
            "{}: no fuzz target named {target:?}",
            file.display()
        ));
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "fuzz_replay_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_TARGET, target)
        .env(CHILD_INPUT, file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || std::io::read_to_string(stderr).unwrap_or_default());
    let status = match child.wait_timeout(TIME_BOUND).map_err(|e| e.to_string())? {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{}: did not finish within {} s",
                file.display(),
                TIME_BOUND.as_secs()
            ));
        }
    };
    let err = reader.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let why = err
        .lines()
        .find(|l| l.starts_with("fuzz replay:") || l.contains("overflow"))
        .unwrap_or("crashed");
    Err(format!("{}: {status}: {why}", file.display()))
}

fn replay_all(kind: &str) -> Vec<String> {
    inputs(kind)
        .iter()
        .filter_map(|(t, f)| replay(t, f).err())
        .collect()
}

// @req(CP-66)
#[test]
fn every_saved_fuzz_crash_replays_without_panic_or_hang() {
    let failures = replay_all("regressions");
    assert!(
        failures.is_empty(),
        "fuzz regressions fail:\n{}",
        failures.join("\n")
    );
}

// @req(CP-66)
#[test]
fn every_seed_corpus_input_replays_without_panic_or_hang() {
    let seeds = inputs("corpus");
    assert!(!seeds.is_empty(), "no seed corpus under fuzz/corpus");
    let failures = replay_all("corpus");
    assert!(
        failures.is_empty(),
        "seed inputs fail:\n{}",
        failures.join("\n")
    );
}

// @req(CP-66)
#[test]
fn every_fuzz_target_has_a_libfuzzer_binary_and_seeds() {
    let manifest = std::fs::read_to_string(fuzz_dir().join("Cargo.toml")).unwrap();
    for t in codeproof::fuzzing::TARGETS {
        let src = fuzz_dir().join("fuzz_targets").join(format!("{t}.rs"));
        let text =
            std::fs::read_to_string(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
        assert!(
            text.contains(&format!("codeproof::fuzzing::run_{t}(data)")),
            "{} must call codeproof::fuzzing::run_{t}",
            src.display()
        );
        assert!(
            manifest.contains(&format!("name = \"{t}\"")),
            "fuzz/Cargo.toml has no [[bin]] for {t}"
        );
        assert!(
            inputs("corpus").iter().any(|(target, _)| target == t),
            "fuzz/corpus/{t} has no seed"
        );
    }
    let bins: Vec<_> = std::fs::read_dir(fuzz_dir().join("fuzz_targets"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(bins.len(), codeproof::fuzzing::TARGETS.len());
}

// @req(CP-66)
#[test]
fn the_front_end_target_reaches_every_compiled_language() {
    let mut seen = std::collections::BTreeSet::new();
    for first in 0..=u8::MAX {
        if let Some((lang, rel, _)) = codeproof::fuzzing::frontend_input(&[first, 0]) {
            assert_eq!(
                codeproof::language::Language::from_path(Path::new(&rel)),
                Some(lang),
                "{rel} is not read as {lang:?}"
            );
            seen.insert(format!("{lang:?}"));
        }
    }
    let expected = [
        "Rust",
        "Python",
        "JavaScript",
        "TypeScript",
        "Tsx",
        "Go",
        "Java",
        "Kotlin",
        "CSharp",
        "Ruby",
    ]
    .into_iter()
    .filter(|l| {
        (*l != "Kotlin" || cfg!(feature = "lang-kotlin"))
            && (*l != "CSharp" || cfg!(feature = "lang-csharp"))
            && (*l != "Ruby" || cfg!(feature = "lang-ruby"))
    })
    .map(String::from)
    .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(seen, expected);
}

// @req(CP-66)
#[test]
fn a_panicking_input_is_reported_not_swallowed() {
    // The harness's own positive control: an unknown target panics inside
    // `fuzzing::run`, and a replay must report it rather than pass.
    let r = std::panic::catch_unwind(|| codeproof::fuzzing::run("no-such-target", b"x"));
    assert!(r.is_err());
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("input");
    std::fs::write(&f, b"x").unwrap();
    assert!(replay("no-such-target", &f).is_err());
}
