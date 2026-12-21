//! 1.0.0-rc.1: the contracts are frozen.
//!
//! The command-line surface, every published schema and the exit-code table
//! are recorded under `fixtures/contracts/`. A change to any of them fails
//! here until the snapshot is updated on purpose, in the same change as its
//! CHANGELOG entry. Removing a command or flag also needs a DEPRECATION.md
//! entry naming the release that deprecated it.
//!
//! To record an intended change: `CODEPROOF_BLESS_CONTRACTS=1 cargo test
//! --release --test v100_freeze_tests`, then review the diff.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn snapshot(name: &str) -> PathBuf {
    repo().join("fixtures/contracts").join(name)
}

fn bless() -> bool {
    std::env::var_os("CODEPROOF_BLESS_CONTRACTS").is_some()
}

fn help(path: &[String]) -> String {
    let out = Command::new(bin())
        .args(path)
        .arg("--help")
        .env("NO_COLOR", "1")
        .env("COLUMNS", "200")
        .output()
        .unwrap();
    assert!(out.status.success(), "{path:?} --help failed");
    String::from_utf8(out.stdout).unwrap()
}

/// The lines of one `Heading:` section of clap's help.
fn section<'a>(help: &'a str, heading: &str) -> Vec<&'a str> {
    help.lines()
        .skip_while(|l| l.trim_end() != heading)
        .skip(1)
        // A section runs to the next heading; blank lines separate entries
        // in long help.
        .take_while(|l| l.is_empty() || l.starts_with(' '))
        // Entry lines are indented at most six columns; a description, and
        // its wrapped continuation, is indented further.
        .filter(|l| {
            let indent = l.len() - l.trim_start().len();
            !l.trim().is_empty() && indent <= 6
        })
        .collect()
}

/// One entry per command, positional argument and long flag, as
/// `<command path> <kind> <name>`.
fn cli_surface() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut todo: Vec<Vec<String>> = vec![vec![]];
    while let Some(path) = todo.pop() {
        let text = help(&path);
        let at = if path.is_empty() {
            "codeproof".to_string()
        } else {
            format!("codeproof {}", path.join(" "))
        };
        out.insert(format!("{at} command"));
        // Entry lines only: a wrapped description continues on a line
        // indented further (commands), or not starting with `<`/`[` or `-`.
        for l in section(&text, "Commands:")
            .into_iter()
            .filter(|l| l.starts_with("  ") && !l[2..].starts_with(' '))
        {
            let name = l.split_whitespace().next().unwrap();
            if name != "help" {
                let mut sub = path.clone();
                sub.push(name.to_string());
                todo.push(sub);
            }
        }
        for l in section(&text, "Arguments:")
            .into_iter()
            .filter(|l| l.trim_start().starts_with(['<', '[']))
        {
            let name = l.split_whitespace().next().unwrap();
            out.insert(format!("{at} argument {name}"));
        }
        for l in section(&text, "Options:")
            .into_iter()
            .filter(|l| l.trim_start().starts_with('-'))
        {
            if let Some(long) = l
                .split_whitespace()
                .find(|w| w.starts_with("--"))
                .map(|w| w.trim_end_matches(',').split('=').next().unwrap())
                && long != "--help"
                && long != "--version"
            {
                out.insert(format!("{at} flag {long}"));
            }
        }
    }
    out
}

/// Compares `current` with the snapshot `name`, or records it when blessing.
/// Removals and additions are reported separately: a removal breaks callers.
fn check_snapshot(name: &str, current: &BTreeSet<String>, what: &str) {
    let path = snapshot(name);
    let body: String = current.iter().map(|l| format!("{l}\n")).collect();
    if bless() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        return;
    }
    let frozen: BTreeSet<String> = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(str::to_string)
        .collect();
    let removed: Vec<_> = frozen.difference(current).collect();
    let added: Vec<_> = current.difference(&frozen).collect();
    assert!(
        removed.is_empty(),
        "{what} removed from the frozen contract (deprecate it first, see DEPRECATION.md): {removed:#?}"
    );
    assert!(
        added.is_empty(),
        "{what} added without recording it in fixtures/contracts/{name}: {added:#?}"
    );
}

// @req(CP-68)
#[test]
fn the_command_line_surface_matches_the_frozen_snapshot() {
    let surface = cli_surface();
    // The walk reached the commands this repository documents.
    for want in [
        "codeproof verify command",
        "codeproof gate command",
        "codeproof export intelos command",
        "codeproof export intelos flag --detail",
        "codeproof scan flag --format",
    ] {
        assert!(surface.contains(want), "{want} not found");
    }
    assert!(surface.len() > 300, "only {} entries", surface.len());
    check_snapshot("cli-surface.txt", &surface, "command-line surface");
}

/// `<file> <version> sha256:<digest>` for every published schema.
fn schema_lines() -> BTreeSet<String> {
    codeproof::schemas::artifacts()
        .into_iter()
        .map(|a| {
            let file = a.file_name();
            let bytes = std::fs::read(repo().join("schemas").join(&file)).unwrap();
            format!(
                "{file} {} sha256:{:x}",
                a.current_version,
                Sha256::digest(&bytes)
            )
        })
        .collect()
}

/// Schemas whose content changed while their version stayed the same
/// (DEPRECATION.md rule 4: any change gets a new version).
fn edited_in_place(frozen: &str, current: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in current {
        let (file_version, _) = line.rsplit_once(' ').unwrap();
        let prefix = format!("{file_version} ");
        if let Some(old) = frozen.lines().find(|l| l.starts_with(&prefix))
            && old != line
        {
            out.push(format!("{file_version} changed without a new version"));
        }
    }
    out
}

// @req(CP-68)
#[test]
fn a_schema_never_changes_without_a_new_version() {
    let current = schema_lines();
    assert_eq!(current.len(), codeproof::schemas::artifacts().len());
    if bless() {
        check_snapshot("schemas.txt", &current, "schema");
        return;
    }
    let frozen = std::fs::read_to_string(snapshot("schemas.txt")).unwrap();
    let drift = edited_in_place(&frozen, &current);
    assert!(drift.is_empty(), "{drift:#?}");
    check_snapshot("schemas.txt", &current, "schema");
}

/// The rows of the table in docs/EXIT_CODES.md, normalised.
fn exit_rows(doc: &str) -> BTreeSet<String> {
    doc.lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| {
            l.split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
}

// @req(CP-68)
#[test]
fn the_exit_code_table_matches_the_frozen_snapshot() {
    let doc = std::fs::read_to_string(repo().join("docs/EXIT_CODES.md")).unwrap();
    let rows = exit_rows(&doc);
    assert!(rows.len() >= 10, "{rows:#?}");
    check_snapshot("exit-codes.txt", &rows, "exit-code row");
}

/// The snapshots catch what they claim to: a removed flag, an added flag,
/// and a schema edited in place.
// @req(CP-68)
#[test]
fn the_freeze_checks_catch_planted_changes() {
    let surface = cli_surface();
    let tmp = tempfile::tempdir().unwrap();
    let check = |frozen: &BTreeSet<String>, current: &BTreeSet<String>| {
        let p: &Path = &tmp.path().join("snap.txt");
        let body: String = frozen.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(p, body).unwrap();
        let frozen: BTreeSet<String> = std::fs::read_to_string(p)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        (
            frozen.difference(current).count(),
            current.difference(&frozen).count(),
        )
    };
    // A flag removed from the binary.
    let mut fewer = surface.clone();
    assert!(fewer.remove("codeproof export intelos flag --detail"));
    assert_eq!(check(&surface, &fewer), (1, 0));
    // A flag added to the binary.
    let mut more = surface.clone();
    more.insert("codeproof verify flag --planted".into());
    assert_eq!(check(&surface, &more), (0, 1));

    // A schema edited without a new version is caught; with one it is not.
    let lines = schema_lines();
    let frozen: String = lines.iter().map(|l| format!("{l}\n")).collect();
    assert!(edited_in_place(&frozen, &lines).is_empty());
    let first = lines.iter().next().unwrap().clone();
    let (file_version, _) = first.rsplit_once(' ').unwrap();
    let mut edited = lines.clone();
    edited.remove(&first);
    edited.insert(format!("{file_version} sha256:{}", "0".repeat(64)));
    assert_eq!(edited_in_place(&frozen, &edited).len(), 1);
    let (file, _) = file_version.split_once(' ').unwrap();
    let mut bumped = lines.clone();
    bumped.remove(&first);
    bumped.insert(format!("{file} 999 sha256:{}", "0".repeat(64)));
    assert!(edited_in_place(&frozen, &bumped).is_empty());

    // The exit-code parser reads the real table, not an empty one.
    let doc = std::fs::read_to_string(repo().join("docs/EXIT_CODES.md")).unwrap();
    let planted = doc.replacen("| `", "| `planted` | 0 |\n| `", 1);
    assert_eq!(exit_rows(&planted).len(), exit_rows(&doc).len() + 1);
}
