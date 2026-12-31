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
        } else if self.profiles.len() < 100
            && (line.starts_with("Starting ")
                || line.strip_prefix("Running ").is_some_and(|l| {
                    ["unittests", "tests", "benches"]
                        .iter()
                        .any(|of| l.starts_with(of))
                }))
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
        // Without a value it is on.
        let set = |w: &String| {
            let (_, value) = w.split_once("debug-assertions")?;
            Some(value.trim_start_matches('=').to_string())
        };
        let is_off = |v: String| matches!(&*v, "off" | "no" | "n" | "false");
        // The flags of `.cargo/config.toml`; its profiles are read below.
        let flags = files[..2].iter().flatten().filter_map(|t| {
            let mut config: toml::Table = t.parse().ok()?;
            config.remove("profile");
            Some(words(&config.to_string()))
        });
        let mut flags = flags.flatten();
        if flags.any(|w| set(&w).is_some_and(is_off)) {
            return true;
        }
        if let Some(value) = words(command).iter().find_map(set) {
            return is_off(value);
        }
        let mut names = self.profiles.clone();
        // Cargo with `--quiet` names none.
        let flag = r"\bcargo\b[^&;|\n]*?\s(?:test|t|nextest)\s[^&;|\n]*?(?:--release|-r|--(?:cargo-)?profile[= ]([\w-]+))(?:\s|$)";
        if let (true, Ok(flag)) = (names.is_empty(), regex::Regex::new(flag)) {
            let given = flag.captures_iter(command).map(|c| c.get(1));
            names.extend(given.map(|n| n.map_or("release", |n| n.as_str()).to_string()));
        }
        if names.is_empty() {
            names.insert("test".to_string());
        }
        let files = files.iter().flatten();
        let files: Vec<toml::Table> = files.filter_map(|t| t.parse().ok()).collect();
        names.iter().any(|name| {
            let mut name = name.clone();
            // A profile takes what it does not set from another.
            for _ in 0..8 {
                let of = |key: &str| {
                    let of = |f: &toml::Table| f.get("profile")?.get(&name)?.get(key).cloned();
                    files.iter().find_map(of)
                };
                if let Some(set) = of("debug-assertions") {
                    return set.as_bool() == Some(false);
                }
                name = match (&*name, of("inherits")) {
                    (_, Some(toml::Value::String(other))) => other,
                    ("test", _) => "dev".to_string(),
                    ("bench", _) => "release".to_string(),
                    (name, _) => return name == "release",
                };
            }
            true
        })
    }
}
