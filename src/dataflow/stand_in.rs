//! What a test puts in place of the code it names (CP013).
//!
//! The rule: an assertion says nothing about the code when it is certain
//! that all it looks at was put there by the test itself: it calls the very
//! member that is replaced (or one the test set on the stand-in), the
//! stand-in is in place there, and nothing of what was there before can run
//! in it. Whatever is not known on the way ends in no finding: a function
//! that calls something not known, a member the code may have set, a fake
//! that keeps what the code gave it, a restore.
//!
//! "The very member" is the same name of the same owner:
//! `patch("shop.service.requests.get")` replaces `get` of `requests`, and
//! leaves `Client.get` as it is. So both the member that is replaced and the
//! one that is called are followed to where they come from (an import, a
//! class, a variable) before they are compared, in the syntax tree, never in
//! the text.
//!
//! This module holds what the languages share: paths, and what is in their
//! place where. [`super::py_stand_ins`] and [`super::js_stand_ins`] read the
//! tests.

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
    /// For a name that was bound to it once, the shortest first.
    pub(super) bound: Vec<Bound>,
}

/// `from shop.auth import verify` binds what is there at that time: what
/// replaces `shop.auth.verify` later does not reach the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Bound {
    /// How long the path of what is bound is.
    pub(super) len: usize,
    pub(super) at: usize,
    /// As the file is loaded, before any set-up.
    pub(super) early: bool,
}

impl Place {
    pub(super) fn of(path: impl Into<String>) -> Self {
        Self {
            own: path.into(),
            class: None,
            bound: Vec::new(),
        }
    }

    /// Under another name from `at` on.
    pub(super) fn bound(mut self, at: usize, early: bool) -> Self {
        let len = self.own.len();
        if !self.own.starts_with(LOCAL) && self.bound.last().is_none_or(|b| b.len < len) {
            self.bound.push(Bound { len, at, early });
        }
        self
    }

    pub(super) fn member(mut self, name: &str) -> Self {
        for path in std::iter::once(&mut self.own).chain(&mut self.class) {
            path.push(SEP);
            path.push_str(name);
        }
        self
    }
}

/// What is in the place of a member. In the order that counts for two put
/// there at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// A function that always gives the test's own value.
    Call,
    /// One that may give what the code left somewhere.
    Acts,
    /// A mock: calling anything of it gives the test's own value.
    Whole,
    /// A class or mock whose answers may be what the code gave it.
    Fake,
    /// A property: reading it gives the test's own value.
    Read,
    /// A value of the test's own.
    Set,
    /// What it is is not known: the code itself, perhaps.
    Open,
}

/// Whether something gives back what the test itself put there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Says {
    /// Not that one knows.
    No,
    /// Unless the code ran since.
    Since(usize),
    Yes,
}

/// From, to: where it is in place.
type Reach = (usize, usize);

#[derive(Debug, Clone)]
struct Note {
    kind: Kind,
    from: usize,
    to: usize,
    /// The one it covers while it is in place, once the index is closed.
    around: Option<usize>,
}

/// The members that are replaced, and where.
#[derive(Debug, Default)]
pub(super) struct Index {
    /// By the whole path.
    exact: BTreeMap<String, Vec<Note>>,
    /// By each ending of two parts and more: `requests.get` of
    /// `shop.service.requests.get`, which is one and the same.
    endings: BTreeMap<String, Vec<Note>>,
    /// Put there by a statement, until another takes them away.
    open: BTreeMap<String, Vec<(Kind, usize)>>,
    /// The end of what is read.
    end: usize,
    /// Whether any of it is a stand-in.
    any: bool,
}

/// What is in place at `at`: the last that was put there and is there still.
fn latest(all: &[Note], at: usize) -> Option<(Kind, usize)> {
    let mut i = all.partition_point(|n| n.from <= at).checked_sub(1)?;
    while all[i].to <= at {
        i = all[i].around?;
    }
    Some((all[i].kind, all[i].from))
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
        !self.any
    }

    /// Notes a stand-in for the member `path`, in place within `reach`.
    pub(super) fn put(&mut self, path: &str, kind: Kind, reach: Reach) {
        if path.len() > LONGEST || path.matches(SEP).count() >= PARTS || reach.0 >= reach.1 {
            return;
        }
        self.any |= !matches!(kind, Kind::Set | Kind::Open);
        let note = Note {
            kind,
            from: reach.0,
            to: reach.1,
            around: None,
        };
        for e in endings(path) {
            let of = self.endings.entry(e.to_string()).or_default();
            of.push(note.clone());
        }
        let of = self.exact.entry(path.to_string()).or_default();
        of.push(note);
    }

    /// Notes one that is in place from `at` on.
    pub(super) fn begin(&mut self, path: &str, kind: Kind, at: usize) {
        self.any |= !matches!(kind, Kind::Set | Kind::Open);
        let open = self.open.entry(path.to_string()).or_default();
        open.push((kind, at));
    }

    /// Notes that the member is what it was, or something else, from `at` on.
    pub(super) fn end(&mut self, path: &str, at: usize) {
        for (kind, from) in self.open.remove(path).unwrap_or_default() {
            self.put(path, kind, (from, at));
        }
    }

    /// The same for the member, and all that it has. Whether there was any.
    pub(super) fn end_with_members(&mut self, path: &str, at: usize) -> bool {
        let known = self.open.contains_key(path);
        self.end(path, at);
        let first = format!("{path}{SEP}");
        let of = self.open.range(first.clone()..);
        let of = of.take_while(|(p, _)| p.starts_with(&first));
        let members: Vec<String> = of.map(|(p, _)| p.clone()).collect();
        for m in &members {
            self.end(m, at);
        }
        known || !members.is_empty()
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
            all.sort_by_key(|n| (n.from, n.kind));
            // Those that are still in place, the outermost first.
            let mut around: Vec<usize> = Vec::new();
            for i in 0..all.len() {
                while around.last().is_some_and(|o| all[*o].to <= all[i].from) {
                    around.pop();
                }
                all[i].around = around.last().copied();
                around.push(i);
            }
        }
    }

    /// What a statement put there that is still in place.
    pub(super) fn is_open(&self, path: &str) -> Option<Kind> {
        let (kind, _) = self.open.get(path)?.last()?;
        (!matches!(kind, Kind::Set | Kind::Open)).then_some(*kind)
    }

    /// All that is replaced at `at`, once closed: for each path what counts.
    pub(super) fn active(&self, at: usize) -> Vec<(String, Kind)> {
        self.exact
            .iter()
            .filter_map(|(path, all)| Some((path.clone(), latest(all, at)?.0)))
            .collect()
    }

    /// The last parts of all paths that are replaced.
    pub(super) fn names(&self) -> std::collections::BTreeSet<String> {
        self.exact
            .iter()
            .filter(|(p, _)| p.contains(SEP))
            .filter(|(_, all)| {
                let mut kinds = all.iter().map(|n| n.kind);
                kinds.any(|k| !matches!(k, Kind::Set | Kind::Open))
            })
            .filter_map(|(p, _)| p.rsplit(SEP).next())
            .map(str::to_string)
            .collect()
    }

    /// What is in place at exactly `path`, and since when.
    fn at(&self, path: &str, at: usize) -> Option<(Kind, usize)> {
        let relative = path.starts_with(SEP);
        let path = path.trim_start_matches(SEP);
        let exact = self.exact.get(path).filter(|_| !relative);
        exact
            .into_iter()
            .chain(self.endings.get(path))
            .chain(endings(path).filter_map(|e| self.exact.get(e)))
            .filter_map(|all| latest(all, at))
            .max_by_key(|(kind, from)| (*from, *kind))
    }

    /// What decides on `path`: what is in the place of the longest part of it
    /// that is replaced, since when, and whether that is all of it. `None`
    /// where nothing is.
    fn on(&self, path: &str, bound: &[Bound], at: usize) -> Option<(Kind, usize, bool)> {
        if self.exact.is_empty() || path.len() > LONGEST {
            return None;
        }
        // An import binds a module or a member of one, no variable.
        let bound = if path.starts_with(LOCAL) { &[] } else { bound };
        let shorter = path.match_indices(SEP).take(PARTS);
        let mut parts: Vec<&str> = shorter.map(|(i, _)| &path[..i]).collect();
        parts.push(path);
        let mut set = None;
        for part in parts.into_iter().rev().filter(|p| !p.is_empty()) {
            let then = bound.iter().find(|b| part.len() <= b.len);
            let at = then.map_or(at, |b| b.at);
            let Some((kind, from)) = self.at(part, at) else {
                continue;
            };
            match (kind, set) {
                // Of a mock, or of an object of the code?
                (Kind::Set, None) => set = Some(from),
                (Kind::Whole | Kind::Fake, Some(from)) => return Some((Kind::Set, from, true)),
                (_, Some(_)) => return Some((Kind::Open, from, false)),
                _ => return Some((kind, from, part.len() == path.len())),
            }
        }
        None
    }

    fn asks(
        &self,
        place: &Place,
        at: usize,
        says: impl Fn(Kind, usize, bool) -> Says,
    ) -> Option<Says> {
        let of = |path: &String| self.on(path, &place.bound, at);
        let (kind, from, all) = of(&place.own).or_else(|| of(place.class.as_ref()?))?;
        Some(says(kind, from, all))
    }

    /// Whether what a call of `place` gives back at `at` is the test's own;
    /// `None` where nothing is replaced.
    pub(super) fn answers(&self, place: &Place, at: usize) -> Option<Says> {
        self.asks(place, at, |kind, from, all| match kind {
            Kind::Whole => Says::Yes,
            Kind::Call if all => Says::Yes,
            Kind::Fake => Says::Since(from),
            Kind::Acts if all => Says::Since(from),
            _ => Says::No,
        })
    }

    /// Whether what is read of `place` at `at` is the test's own.
    pub(super) fn holds(&self, place: &Place, at: usize) -> Option<Says> {
        self.asks(place, at, |kind, from, _| match kind {
            Kind::Read => Says::Yes,
            Kind::Set => Says::Since(from),
            _ => Says::No,
        })
    }
}

/// What several indexes that hold at the same time say together.
pub(super) fn together(all: impl Iterator<Item = Option<Says>>) -> Option<Says> {
    let mut out = None;
    for says in all.flatten() {
        out = Some(match (out, says) {
            (None, s) | (Some(Says::Yes), s) | (Some(s), Says::Yes) => s,
            (Some(Says::Since(a)), Says::Since(b)) => Says::Since(a.min(b)),
            _ => Says::No,
        });
    }
    out
}
