//! Assertions that a run leaves out, so that a failing test passes: Python's
//! `assert` under `python -O` with `pytest --assert=plain`, and Rust's
//! `debug_assert!` in a build without debug assertions.
//!
//! The rule: what the runner prints of it decides, and for Cargo what the
//! project and the command say of the profile that the tests ran in. Where the
//! command sets debug assertions by itself, only `off` counts against them.

use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unasserted {
    /// Python's `assert`: `python -O` with `pytest --assert=plain`.
    pub python: bool,
    /// The profiles that Cargo names, where not all may have Rust's
    /// `debug_assert!`.
    profiles: BTreeSet<String>,
    /// The one that was built last.
    built: Option<String>,
}

impl Unasserted {
    /// Reads a line of pytest or Cargo.
    pub(crate) fn read(&mut self, line: &str) {
        // pytest's own warning, not what a test prints.
        self.python |= line.contains("PytestConfigWarning: ASSERTIONS ARE NOT EXECUTED");
        // "Finished `release` profile [optimized]", before 1.80 without the
        // quotes. What is only built runs no test.
        if let Some(rest) = line.strip_prefix("Finished ")
            && rest.contains(" target(s) in ")
        {
            let name = rest.split_whitespace().next().unwrap_or_default();
            self.built = Some(name.trim_matches('`').to_string());
        } else if (line.starts_with("Running ") || line.starts_with("Starting "))
            && self.profiles.len() < 100
        {
            self.profiles.extend(self.built.clone());
        }
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        self.python |= other.python;
        self.profiles.extend(other.profiles.iter().cloned());
    }

    /// Whether `command` in `root` may have built Rust's tests without debug
    /// assertions: by the profile, and what the project says of it.
    pub(crate) fn has_no_debug_assertions(&self, command: &str, root: &Path) -> bool {
        let files = [".cargo/config.toml", ".cargo/config", "Cargo.toml"];
        let files = files.map(|f| crate::earlier::read_text(&root.join(f), 1 << 20));
        // `RUSTFLAGS="-C debug-assertions=off"`, `rustflags = [...]`.
        let words = |text: &str| -> Vec<String> {
            let text = text.to_ascii_lowercase().replace('_', "-");
            let ends = |c: char| c.is_whitespace() || "\"',[]".contains(c);
            text.split(ends).map(str::to_string).collect()
        };
        let set = |w: &String| {
            w.split_once("debug-assertions=")
                .map(|(_, v)| v.to_string())
        };
        let flags = files[..2].iter().flatten().flat_map(|t| words(t));
        if flags
            .filter_map(|w| set(&w))
            .any(|v| matches!(&*v, "off" | "no" | "n"))
        {
            return true;
        }
        if let Some(value) = words(command).iter().find_map(set) {
            return matches!(&*value, "off" | "no" | "n" | "false");
        }
        let mut names = self.profiles.clone();
        for part in command
            .split(['&', ';', '|', '\n'])
            .filter(|_| self.profiles.is_empty())
        {
            let words: Vec<&str> = part.split_whitespace().collect();
            let tests = |w: &&str| matches!(*w, "test" | "t" | "nextest");
            let is_cargo = words.iter().any(|w| w.rsplit('/').next() == Some("cargo"));
            if !is_cargo || !words.iter().any(tests) {
                continue;
            }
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
        let files: Vec<toml::Table> = files
            .iter()
            .flatten()
            .filter_map(|t| t.parse().ok())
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
