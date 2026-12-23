//! What the files of a package share, looked up by the names a file uses.
//!
//! A package is what a directory holds, and that may be thousands of files.
//! Each needs to know what the helpers it calls do, and none needs the rest:
//! [`Shared`] settles once what every function of the package comes to, and
//! gives a file the part its own names lead to.

use super::helpers::{BY_ITSELF, FileHelpers};
use std::collections::{BTreeMap, BTreeSet};

/// The parts of [`FileHelpers`] that are sets of names and grow with the
/// package.
macro_rules! by_name {
    ($h:expr, $f:expr) => {{
        let f = $f;
        [
            f(&mut $h.asserting),
            f(&mut $h.no_return),
            f(&mut $h.asserting_macros),
            f(&mut $h.returns_value),
            f(&mut $h.returns_receiver),
            f(&mut $h.moves_receiver),
            f(&mut $h.throws),
            f(&mut $h.free),
            f(&mut $h.methods),
            f(&mut $h.checkers),
            f(&mut $h.go_methods),
            f(&mut $h.go_assigned),
            f(&mut $h.go_checks),
            f(&mut $h.macros_dropping),
        ]
    }};
}

#[derive(Debug)]
pub struct Shared {
    /// Everything, settled.
    all: FileHelpers,
    /// The sets of [`by_name`], in its order.
    sets: Vec<BTreeSet<String>>,
    /// What is not looked up by name, for every file.
    rest: FileHelpers,
    /// Each name of the sets and of `fails_by`, by the last word in it: a
    /// file that uses `Checks.paid`, `paid!` or `paid?` has the word `paid`.
    words: BTreeMap<String, BTreeSet<String>>,
    /// Those without a word at the end.
    odd: BTreeSet<String>,
}

/// The word a name ends with, without the `!`, `?` or `=` of Ruby and Rust.
fn word(name: &str) -> &str {
    let name = name.trim_end_matches(['!', '?', '=', '`']);
    name.rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .next()
        .unwrap_or("")
}

impl Shared {
    pub fn new(mut all: FileHelpers) -> Self {
        all.resolve();
        let mut rest = all.clone();
        let sets: Vec<BTreeSet<String>> = by_name!(rest, std::mem::take).into();
        rest.owners = Default::default();
        rest.fails_by.clear();
        rest.hollow.clear();
        // Settled: what a file adds, it adds itself.
        rest.calls.clear();
        rest.uncond_calls.clear();
        let mut words: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut odd = BTreeSet::new();
        for name in sets.iter().flatten().chain(all.fails_by.keys()) {
            match word(name) {
                "" => odd.insert(name.clone()),
                w => words.entry(w.to_string()).or_default().insert(name.clone()),
            };
        }
        Self {
            all,
            sets,
            rest,
            words,
            odd,
        }
    }

    /// The whole of it.
    pub fn all(&self) -> &FileHelpers {
        &self.all
    }

    /// What a file that uses the words `used` sees.
    pub fn seen_with(&self, used: &BTreeSet<&str>) -> FileHelpers {
        let mut out = self.rest.clone();
        let words = used.iter().filter_map(|w| self.words.get(*w)).flatten();
        let names: BTreeSet<&String> = words.chain(&self.odd).collect();
        let mut sets = self.sets.iter();
        let mut pick = |own: &mut BTreeSet<String>| {
            let Some(all) = sets.next() else { return };
            own.extend(names.iter().filter(|n| all.contains(**n)).copied().cloned());
        };
        by_name!(out, &mut pick);
        for name in &names {
            if self.all.fails_by.contains_key(*name) {
                // All of its ways to fail have been followed.
                let ways = (!self.all.hollow.contains(*name)).then(|| BY_ITSELF.to_string());
                out.fails_by
                    .insert((*name).clone(), ways.into_iter().collect());
            }
        }
        out.owners = self.all.owners.seen_with(used);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::word;

    #[test]
    fn a_name_is_found_by_its_last_word() {
        for (name, last) in [
            ("paid", "paid"),
            ("Checks.paid", "paid"),
            ("Order::paid", "paid"),
            ("paid!", "paid"),
            ("paid?", "paid"),
            ("`is paid`", "paid"),
            ("then(", ""),
            ("==", ""),
        ] {
            assert_eq!(word(name), last, "{name}");
        }
    }
}
