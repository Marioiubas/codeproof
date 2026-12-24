//! What the files of a package share, looked up by the names a file uses.
//!
//! A package is what a directory holds, and that may be thousands of files.
//! Each needs to know what the helpers it calls do, and none needs the rest:
//! [`Shared`] settles once what every function of the package comes to, and
//! gives a file the part its own names lead to.

use super::helpers::{BY_ITSELF, FileHelpers};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A part of what a file knows that is the same for every file of its
/// package: one copy for all of them, and another only for one that has more.
#[derive(Debug, Clone, Default)]
pub struct Held<T>(Arc<T>);

/// What [`Held`] can hold.
pub trait Part: Clone {
    /// Whether adding this to `all` would change nothing.
    fn within(&self, all: &Self) -> bool;
    fn add(&mut self, other: &Self);
}

impl<T> Held<T> {
    /// Whether both are one copy.
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: Part> Held<T> {
    /// Adds what `other` has.
    pub fn join(&mut self, other: &Self) {
        if self.within(other) {
            self.0 = other.0.clone();
        } else if !other.within(self) {
            self.add(other);
        }
    }
}

impl<T> std::ops::Deref for Held<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Held<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<T: serde::Serialize> serde::Serialize for Held<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(s)
    }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Held<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(|t| Self(Arc::new(t)))
    }
}

impl Part for BTreeSet<String> {
    fn within(&self, all: &Self) -> bool {
        self.len() <= all.len() && self.iter().all(|n| all.contains(n))
    }
    fn add(&mut self, other: &Self) {
        self.extend(other.iter().cloned());
    }
}

impl Part for BTreeMap<String, BTreeSet<String>> {
    fn within(&self, all: &Self) -> bool {
        self.len() <= all.len()
            && (self.iter()).all(|(k, v)| all.get(k).is_some_and(|all| v.within(all)))
    }
    fn add(&mut self, other: &Self) {
        for (k, v) in other {
            self.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
    }
}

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
            f(&mut $h.go_suite_checks),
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
