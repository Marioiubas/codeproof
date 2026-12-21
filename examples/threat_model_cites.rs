//! CI's check that every test docs/THREAT_MODEL.md cites is one cargo runs.
//!
//! ```text
//! cargo test --locked --lib --bins --tests -- --list > list.txt
//! cargo test --locked --lib --bins --tests -- --list --ignored > ignored.txt
//! cargo run --example threat_model_cites -- docs/THREAT_MODEL.md list.txt ignored.txt
//! ```
//!
//! `tests/v390_security_tests.rs` checks the citations against the source;
//! this checks them against what cargo would actually run, which a test
//! compiled out (by a `cfg` on it or on its module), hidden in a string or a
//! comment, or ignored cannot pass. Exits 1 naming each citation that is not
//! a runnable test, 2 on bad input.

use std::collections::BTreeSet;
use std::process::ExitCode;

/// The test names in `cargo test -- --list` output: the last path segment of
/// every `name: test` line.
fn listed(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.strip_suffix(": test"))
        .map(|n| n.rsplit("::").next().unwrap_or(n).to_string())
        .collect()
}

/// Every `` `tests/...rs::name` `` or `` `src/...rs::name` `` cited in `doc`.
fn cited(doc: &str) -> BTreeSet<(String, String)> {
    doc.split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|part| {
            let (file, name) = part.split_once("::")?;
            ((file.starts_with("tests/") || file.starts_with("src/"))
                && file.ends_with(".rs")
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .then(|| (file.to_string(), name.to_string()))
        })
        .collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [doc, list, ignored] = args.as_slice() else {
        eprintln!("usage: threat_model_cites THREAT_MODEL.md LIST IGNORED_LIST");
        return ExitCode::from(2);
    };
    let read = |p: &String| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let (doc, list, ignored) = match (read(doc), read(list), read(ignored)) {
        (Ok(d), Ok(l), Ok(i)) => (d, l, i),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            eprintln!("threat_model_cites: {e}");
            return ExitCode::from(2);
        }
    };
    let runnable = listed(&list);
    let skipped = listed(&ignored);
    if runnable.is_empty() {
        eprintln!("threat_model_cites: the test list is empty");
        return ExitCode::from(2);
    }
    let cites = cited(&doc);
    let missing: Vec<String> = cites
        .iter()
        .filter(|(_, name)| !runnable.contains(name) || skipped.contains(name))
        .map(|(file, name)| format!("{file}::{name}"))
        .collect();
    println!(
        "### Threat-model citations\n\n{} cited tests, {} of them runnable.",
        cites.len(),
        cites.len() - missing.len()
    );
    if missing.is_empty() {
        ExitCode::SUCCESS
    } else {
        println!("\nNot run by cargo (missing, compiled out or ignored):\n");
        for m in &missing {
            println!("- `{m}`");
        }
        ExitCode::FAILURE
    }
}
