//! What a test puts in place of the code it names (CP013).
//!
//! The rule: an assertion says nothing about the code when all it looks at
//! is what a stand-in gives back, one that the test itself put, at that
//! place, for the very member it calls. "The very member" is the same name of
//! the same owner: `patch("shop.service.requests.get")` replaces `get` of
//! `requests`, and leaves `Client.get` as it is. So both the member that is
//! replaced and the one that is called are followed to where they come from
//! (an import, a class, a variable) before they are compared, in the syntax
//! tree, never in the text.
//!
//! A stand-in that runs the code after all (`wraps=`, a spy without a value
//! of its own, a function that calls the original) is none.
//!
//! This module holds what the languages share: paths, and which of them are
//! replaced where. [`super::py_stand_ins`] and [`super::js_stand_ins`] read
//! the tests.

use std::collections::BTreeMap;

/// Between the parts of a path: a module of JavaScript has dots of its own.
pub(super) const SEP: char = '\u{1f}';
/// A variable of the test: what follows is not a module.
pub(super) const LOCAL: char = '$';
/// Longer paths are not followed.
const LONGEST: usize = 400;
/// Nor those of more parts.
const PARTS: usize = 12;

/// What an expression names: its own path, and for the member of an object
/// that of the member of its class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) own: String,
    pub(super) class: Option<String>,
}

impl Place {
    pub(super) fn of(path: impl Into<String>) -> Self {
        Self {
            own: path.into(),
            class: None,
        }
    }

    pub(super) fn member(mut self, name: &str) -> Self {
        for path in std::iter::once(&mut self.own).chain(&mut self.class) {
            path.push(SEP);
            path.push_str(name);
        }
        self
    }
}

/// How much a stand-in stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// A function: calling the member gives the test's own value.
    Call,
    /// A mock, or a class: so does calling anything of the member.
    Whole,
    /// A property: so does reading it.
    Read,
}

/// From, to: where it is in place.
type Reach = (usize, usize);

/// The members that are replaced, and where.
#[derive(Debug, Default)]
pub(super) struct Index {
    /// By the whole path.
    exact: BTreeMap<String, Vec<(Kind, Reach)>>,
    /// By each ending of two parts and more: `requests.get` of
    /// `shop.service.requests.get`, which is one and the same.
    endings: BTreeMap<String, Vec<(Kind, Reach)>>,
    /// Put there by a statement, until another takes them away.
    open: BTreeMap<String, Vec<(Kind, usize)>>,
    /// The end of what is read.
    end: usize,
}

/// The endings of a path of at least two parts, without the path itself.
fn endings(path: &str) -> impl Iterator<Item = &str> {
    let parts = path.matches(SEP).count() + 1;
    let local = path.starts_with(LOCAL);
    path.match_indices(SEP)
        .take(if local { 0 } else { parts.saturating_sub(2) })
        .map(|(i, s)| &path[i + s.len()..])
}

impl Index {
    /// `end`: where what a statement replaces is put back, if none does.
    pub(super) fn new(end: usize) -> Self {
        Self {
            end,
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.exact.is_empty() && self.open.is_empty()
    }

    /// Notes a stand-in for the member `path`, in place within `reach`.
    pub(super) fn put(&mut self, path: &str, kind: Kind, reach: Reach) {
        if path.len() > LONGEST || path.matches(SEP).count() >= PARTS || reach.0 >= reach.1 {
            return;
        }
        for e in endings(path) {
            let of = self.endings.entry(e.to_string()).or_default();
            of.push((kind, reach));
        }
        let of = self.exact.entry(path.to_string()).or_default();
        of.push((kind, reach));
    }

    /// Notes one that is in place from `at` on.
    pub(super) fn begin(&mut self, path: &str, kind: Kind, at: usize) {
        let open = self.open.entry(path.to_string()).or_default();
        open.push((kind, at));
    }

    /// Notes that the member is what it was, or something else, from `at` on.
    pub(super) fn end(&mut self, path: &str, at: usize) {
        for (kind, from) in self.open.remove(path).unwrap_or_default() {
            self.put(path, kind, (from, at));
        }
    }

    /// The same for all that statements replaced.
    pub(super) fn end_all(&mut self, at: usize) {
        for (path, all) in std::mem::take(&mut self.open) {
            for (kind, from) in all {
                self.put(&path, kind, (from, at));
            }
        }
    }

    /// To be called once, when all is noted: sorts, so that a look-up takes
    /// no longer for a member that is replaced a thousand times.
    pub(super) fn close(&mut self) {
        self.end_all(self.end);
        for all in self.exact.values_mut().chain(self.endings.values_mut()) {
            all.sort_unstable();
            // The furthest end of those that begin before.
            let mut last: Option<(Kind, usize)> = None;
            for (kind, (_, to)) in all.iter_mut() {
                if let Some((k, furthest)) = last
                    && k == *kind
                {
                    *to = furthest.max(*to);
                }
                last = Some((*kind, *to));
            }
        }
    }

    /// Whether a statement put one there that is still in place.
    pub(super) fn is_open(&self, path: &str) -> bool {
        self.open.contains_key(path)
    }

    /// All that is replaced at `at`, once closed.
    pub(super) fn active(&self, at: usize) -> Vec<(String, Kind)> {
        let mut out = Vec::new();
        for (path, all) in &self.exact {
            for (kind, (from, to)) in all {
                if *from <= at && at < *to {
                    out.push((path.clone(), *kind));
                }
            }
        }
        out.dedup();
        out
    }

    /// The last parts of all paths.
    pub(super) fn names(&self) -> std::collections::BTreeSet<String> {
        self.exact
            .keys()
            .filter(|p| p.contains(SEP))
            .filter_map(|p| p.rsplit(SEP).next())
            .map(str::to_string)
            .collect()
    }

    fn has(&self, path: &str, at: usize, kinds: &[Kind]) -> bool {
        let of = |all: Option<&Vec<(Kind, Reach)>>| {
            all.is_some_and(|all| {
                kinds.iter().any(|k| {
                    let i = all.partition_point(|(kind, (from, _))| (kind, from) <= (k, &at));
                    i > 0 && all[i - 1].0 == *k && all[i - 1].1.1 > at
                })
            })
        };
        let relative = path.starts_with(SEP);
        let path = path.trim_start_matches(SEP);
        (!relative && of(self.exact.get(path)))
            || of(self.endings.get(path))
            || endings(path).any(|e| of(self.exact.get(e)))
    }

    /// Whether what a call of `place` gives back at `at` is the test's own.
    pub(super) fn answers(&self, place: &Place, at: usize) -> bool {
        self.within(place, at, &[Kind::Call, Kind::Whole])
    }

    /// Whether what is read of `place` at `at` is the test's own.
    pub(super) fn holds(&self, place: &Place, at: usize) -> bool {
        self.within(place, at, &[Kind::Read])
    }

    fn within(&self, place: &Place, at: usize, kinds: &[Kind]) -> bool {
        if self.exact.is_empty() {
            return false;
        }
        std::iter::once(&place.own)
            .chain(&place.class)
            .filter(|p| p.len() <= LONGEST)
            .any(|path| {
                self.has(path, at, kinds)
                    // Something of a mock is a mock, and so is what it gives.
                    || path
                        .match_indices(SEP)
                        .take(PARTS)
                        .any(|(i, _)| i > 0 && self.has(&path[..i], at, &[Kind::Whole]))
            })
    }
}
