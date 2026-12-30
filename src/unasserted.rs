//! Assertions that a run leaves out, so that a failing test passes: Python's
//! `assert` under `python -O` with `pytest --assert=plain`, and Rust's
//! `debug_assert!` in a build without debug assertions.
//!
//! The rule: what the runner prints of it decides, and for Cargo what the
//! project and the command say of the profile that it names.

use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unasserted {
    /// Python's `assert`: `python -O` with `pytest --assert=plain`.
    pub python: bool,
    /// The profiles that Cargo names, where not all may have Rust's
    /// `debug_assert!`.
    profiles: BTreeSet<String>,
}

impl Unasserted {
    /// Reads a line of pytest or Cargo.
    pub(crate) fn read(&mut self, line: &str) {
        self.python |= line.contains("ASSERTIONS ARE NOT EXECUTED and FAILING TESTS WILL PASS");
        // "Finished `release` profile [optimized]", before 1.80 without the
        // quotes.
        if let Some(rest) = line.strip_prefix("Finished ")
            && rest.contains(" target(s) in ")
            && self.profiles.len() < 100
        {
            let name = rest.split_whitespace().next().unwrap_or_default();
            self.profiles.insert(name.trim_matches('`').to_string());
        }
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        self.python |= other.python;
        self.profiles.extend(other.profiles.iter().cloned());
    }

    /// Whether `command` in `root` may have built Rust's tests without debug
    /// assertions: by the profile, and what the project says of it.
    pub(crate) fn has_no_debug_assertions(&self, command: &str, root: &Path) -> bool {
        let command = command.replace(['"', '\''], " ");
        let off = ["false", "off", "no", "n"].map(|v| format!("debug-assertions={v}"));
        if command
            .to_ascii_lowercase()
            .replace('_', "-")
            .split_whitespace()
            .any(|w| off.iter().any(|o| w.ends_with(o)))
        {
            return true;
        }
        let mut names = self.profiles.clone();
        let words: Vec<&str> = command.split_whitespace().collect();
        if names.is_empty() && words.iter().any(|w| w.rsplit('/').next() == Some("cargo")) {
            for (i, w) in words.iter().enumerate() {
                let (key, value) = w
                    .split_once('=')
                    .unwrap_or((w, words.get(i + 1).unwrap_or(&"")));
                match key {
                    "--release" | "-r" => names.insert("release".to_string()),
                    "--profile" | "--cargo-profile" => names.insert(value.to_string()),
                    _ => continue,
                };
            }
        }
        if names.is_empty() {
            names.insert("test".to_string());
        }
        let files = [".cargo/config.toml", ".cargo/config", "Cargo.toml"];
        let files: Vec<toml::Table> = files
            .iter()
            .filter_map(|f| {
                crate::earlier::read_text(&root.join(f), 1 << 20)?
                    .parse()
                    .ok()
            })
            .collect();
        names.iter().any(|name| {
            let mut name = name.as_str();
            // A profile takes what it does not set from another.
            for _ in 0..8 {
                let of = |key: &str| {
                    let mut at = files
                        .iter()
                        .filter_map(|f| f.get("profile")?.get(name)?.get(key));
                    at.next()
                };
                if let Some(set) = of("debug-assertions") {
                    return set.as_bool() == Some(false);
                }
                name = match (name, of("inherits").and_then(toml::Value::as_str)) {
                    (_, Some(other)) => other,
                    ("test", None) => "dev",
                    ("bench", None) => "release",
                    (name, None) => return name == "release",
                };
            }
            true
        })
    }
}
