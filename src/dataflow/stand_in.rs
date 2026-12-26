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
//! A stand-in has many names: the path it replaces, the variable or parameter
//! it is given to, what a fixture gives, an attribute, the object that holds
//! it. They share one state ([`Index::link`], [`other_names`]). What is done
//! by one name is done by all, and only two uses leave a stand-in as certain
//! as it was: telling it what to give back, when that is surely the test's
//! own, and a plain read, call or question how it was called. After any other
//! it is open: a member set on it, `del`, code or a helper that is handed it,
//! a method of the object that holds it. What is begun inside a `with` is
//! open after it ([`Index::undo`]), and what replaces an object replaces all
//! its members. What the test gives back and the code can change (a list, an
//! object) is certain until the code runs.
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

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::BTreeMap;
use tree_sitter::Node;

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
    /// An object of the code, new: nothing of the one before is in it, but
    /// what replaces a member of its class is.
    Made,
    /// In other hands: whatever was in place there may be so no longer.
    Lost,
    /// What it is is not known: the code itself, perhaps.
    Open,
}

impl Kind {
    /// Whether it is one that a test makes, and not what became of another.
    pub(super) fn is_stand_in(self) -> bool {
        self < Self::Set
    }
}

/// Whether something gives back what the test itself put there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Says {
    /// Not that one knows.
    No,
    /// Unless the code ran since.
    Since(usize),
    Yes,
    /// No longer what it was, if it was anything: another index knows.
    Lost,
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
    /// The stand-ins that statements put there, in order.
    log: Vec<String>,
    /// Other names of a path, and until where they are that.
    links: BTreeMap<String, Vec<(String, usize)>>,
}

/// How many names of one stand-in are followed.
const NAMES: usize = 64;

/// All other names of `path` at `at`, and with `members` also those of what
/// it has; `None` when they are too many to follow.
pub(super) fn other_names(
    indexes: &[&Index],
    path: &str,
    at: usize,
    members: bool,
) -> Option<Vec<String>> {
    let mut all = vec![path.to_string()];
    let mut next = 0;
    while next < all.len() {
        let of = all[next].clone();
        next += 1;
        for index in indexes {
            for other in index.linked(&of, at, members) {
                if !all.contains(&other) {
                    all.push(other);
                }
                if all.len() > NAMES {
                    return None;
                }
            }
        }
    }
    all.remove(0);
    Some(all)
}

/// What decides on a member, of all that is in the place of a part of its
/// path, the longest part first: the last that was put there. With whether it
/// is in the place of the member itself.
fn decide(found: &[(usize, Kind, usize)], len: usize) -> Option<(Kind, usize, bool)> {
    let mut best = 0;
    for (i, (_, _, from)) in found.iter().enumerate() {
        if *from > found.get(best)?.2 {
            best = i;
        }
    }
    let (of, kind, from) = *found.get(best)?;
    let whole = of == len;
    Some(match kind {
        // Of a mock, or of an object of the code?
        Kind::Set => match found.get(best + 1).map(|(_, k, _)| *k) {
            Some(Kind::Whole | Kind::Fake) => (Kind::Set, from, true),
            Some(Kind::Set | Kind::Made) | None => (Kind::Set, from, false),
            Some(_) => (Kind::Open, from, false),
        },
        Kind::Made => (kind, from, false),
        Kind::Lost => {
            let known = |(_, k, _): &(usize, Kind, usize)| k.is_stand_in() || *k == Kind::Open;
            match found.iter().any(known) {
                true => (Kind::Open, from, false),
                false => (kind, from, false),
            }
        }
        _ => (kind, from, whole),
    })
}

/// The parts of a path that begin it, the longest first.
fn parts(path: &str) -> impl Iterator<Item = &str> {
    let shorter = path.match_indices(SEP).take(PARTS);
    let mut parts: Vec<&str> = shorter.map(|(i, _)| &path[..i]).collect();
    parts.push(path);
    parts.into_iter().rev().filter(|p| !p.is_empty())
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
        self.any |= kind.is_stand_in();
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
        if kind.is_stand_in() {
            self.any = true;
            self.log.push(path.to_string());
        }
        let open = self.open.entry(path.to_string()).or_default();
        open.push((kind, at));
    }

    /// Notes that the member is this from `at` on, and no longer what a
    /// statement put there before.
    pub(super) fn change(&mut self, path: &str, kind: Kind, at: usize) {
        self.end(path, at);
        self.begin(path, kind, at);
    }

    /// The kind that `path` is when a mock it runs is this: what it does
    /// with that is its own.
    pub(super) fn with(&self, path: &str, kind: Kind) -> Kind {
        match self.is_open(path) {
            Some(Kind::Acts | Kind::Fake) if kind.is_stand_in() => kind.max(Kind::Fake),
            _ => kind,
        }
    }

    /// Where the first stand-in is put in place, once closed.
    pub(super) fn first(&self) -> Option<usize> {
        let all = self.exact.values().flatten();
        all.filter(|n| n.kind.is_stand_in()).map(|n| n.from).min()
    }

    /// Where a block begins: for [`Self::undo`].
    pub(super) fn mark(&self) -> usize {
        self.log.len()
    }

    /// Where the block from `start` to `end` is over: what was put in place
    /// since `mark` may have been put back. Not what is of a variable that
    /// was set in it.
    pub(super) fn undo(&mut self, mark: usize, start: usize, end: usize) {
        for path in self.log.split_off(mark.min(self.log.len())) {
            let root = path.split(SEP).next().unwrap_or("");
            let set = root.rsplit_once('@').and_then(|(_, at)| at.parse().ok());
            let own = set.is_some_and(|at: usize| at >= start);
            if !own && self.is_open(&path).is_some() {
                self.change(&path, Kind::Open, end);
            }
        }
    }

    /// Notes that `a` and `b` name one stand-in from `at` to `until`.
    pub(super) fn link(&mut self, a: &str, b: &str, at: usize, until: usize) {
        if a == b || a.len().max(b.len()) > LONGEST {
            return;
        }
        for (from, to) in [(a, b), (b, a)] {
            let of = self.links.entry(from.to_string()).or_default();
            while of.last().is_some_and(|(_, until)| *until <= at) {
                of.pop();
            }
            of.push((to.to_string(), until));
        }
    }

    /// Notes that `path` holds something new.
    pub(super) fn unlink(&mut self, path: &str) {
        for (other, _) in self.links.remove(path).unwrap_or_default() {
            if let Some(of) = self.links.get_mut(&other) {
                of.retain(|(to, _)| to != path);
            }
        }
    }

    /// The names that `path` is known by as well, by one step.
    fn linked(&self, path: &str, at: usize, members: bool) -> Vec<String> {
        if self.links.is_empty() {
            return Vec::new();
        }
        let live = |of: &[(String, usize)], rest: &str, out: &mut Vec<String>| {
            let live = of.iter().rev().filter(|(_, until)| *until > at);
            out.extend(live.take(NAMES + 1).map(|(to, _)| format!("{to}{rest}")));
        };
        let mut out = Vec::new();
        for part in parts(path) {
            if let Some(of) = self.links.get(part) {
                live(of, &path[part.len()..], &mut out);
            }
        }
        if members {
            let first = format!("{path}{SEP}");
            let of = self.links.range(first.clone()..);
            for (_, of) in of.take_while(|(p, _)| p.starts_with(&first)) {
                live(of, "", &mut out);
                if out.len() > NAMES {
                    break;
                }
            }
        }
        out
    }

    /// The paths that have another name.
    pub(super) fn named(&self) -> Vec<String> {
        self.links.keys().cloned().collect()
    }

    pub(super) fn has_links(&self) -> bool {
        !self.links.is_empty()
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
        kind.is_stand_in().then_some(*kind)
    }

    /// What is in the place of `path` as far as it was read, `at` being where
    /// that is.
    pub(super) fn now(&self, place: &Place, at: usize) -> Option<Kind> {
        let last = |all: Option<&Vec<Note>>| {
            let all = all?.iter().rev().take(8);
            let mut all = all.filter(|n| n.from <= at && n.to > at);
            all.next().map(|n| (n.kind, n.from))
        };
        let of = |path: &String| {
            let found: Vec<_> = parts(path)
                .filter_map(|part| {
                    let open = self.open.get(part).and_then(|o| o.last().copied());
                    let put = [part].into_iter().chain(endings(part));
                    let put = put.map(|p| last(self.exact.get(p)));
                    let all = put.chain([open, last(self.endings.get(part))]);
                    let (kind, from) = all.flatten().max_by_key(|(k, from)| (*from, *k))?;
                    Some((part.len(), kind, from))
                })
                .collect();
            decide(&found, path.len()).map(|(kind, ..)| kind)
        };
        of(&place.own).or_else(|| of(place.class.as_ref()?))
    }

    /// The same, once closed.
    pub(super) fn kind(&self, place: &Place, at: usize) -> Option<Kind> {
        let of = |path: &String| self.on(path, &place.bound, at);
        let found = of(&place.own).or_else(|| of(place.class.as_ref()?));
        found.map(|(kind, ..)| kind)
    }

    /// All that is replaced at `at`, once closed: for each path what counts,
    /// but for what went with the object it was of.
    pub(super) fn active(&self, at: usize) -> Vec<(String, Kind)> {
        let since = |path: &str| latest(self.exact.get(path)?, at);
        self.exact
            .keys()
            .filter_map(|path| {
                let (kind, from) = since(path)?;
                let mut shorter = parts(path).skip(1);
                let gone = shorter.any(|p| since(p).is_some_and(|(_, f)| f > from));
                (!gone).then(|| (path.clone(), kind))
            })
            .collect()
    }

    /// The last parts of all paths that are replaced.
    pub(super) fn names(&self) -> std::collections::BTreeSet<String> {
        self.exact
            .iter()
            .filter(|(p, _)| p.contains(SEP))
            .filter(|(_, all)| {
                let mut kinds = all.iter().map(|n| n.kind);
                kinds.any(Kind::is_stand_in)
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

    /// What decides on `path` (see [`decide`]); `None` where nothing is.
    fn on(&self, path: &str, bound: &[Bound], at: usize) -> Option<(Kind, usize, bool)> {
        if self.exact.is_empty() || path.len() > LONGEST {
            return None;
        }
        // An import binds a module or a member of one, no variable.
        let bound = if path.starts_with(LOCAL) { &[] } else { bound };
        let found: Vec<_> = parts(path)
            .filter_map(|part| {
                let then = bound.iter().find(|b| part.len() <= b.len);
                let (kind, from) = self.at(part, then.map_or(at, |b| b.at))?;
                Some((part.len(), kind, from))
            })
            .collect();
        decide(&found, path.len())
    }

    fn asks(
        &self,
        place: &Place,
        at: usize,
        says: impl Fn(Kind, usize, bool) -> Says,
    ) -> Option<Says> {
        let class = place.class.as_ref();
        let class = class.and_then(|c| self.on(c, &place.bound, at));
        let of = |(kind, from, all)| match (kind, all) {
            (Kind::Lost | Kind::Made, _) | (Kind::Set, false) => Says::Lost,
            _ => says(kind, from, all),
        };
        match self.on(&place.own, &place.bound, at) {
            None => class.map(of),
            Some((Kind::Set | Kind::Made, _, false)) => Some(class.map_or(Says::Lost, of)),
            Some((Kind::Lost, ..)) if class.is_some() => Some(Says::No),
            Some(found) => Some(of(found)),
        }
    }

    /// Whether `place` is of an object that is new since what was in place
    /// before: only what replaces a member of its class still counts.
    pub(super) fn is_new(&self, place: &Place, at: usize) -> bool {
        matches!(
            self.on(&place.own, &place.bound, at),
            Some((Kind::Set | Kind::Made, _, false))
        )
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

/// Whether `within` does no more with the variable `name` than to call it:
/// `for f in [send, load]: f(1)`. Not where that takes long to see.
pub(super) fn only_called(within: Node<'_>, name: &str, source: &str) -> bool {
    let mut called = None;
    let mut left = 512;
    let mut only = true;
    preorder(within, |n, _| {
        left -= 1;
        if matches!(n.kind(), "call" | "call_expression") {
            called = n.child_by_field_name("function").map(|f| f.id());
        } else if n.kind().ends_with("identifier") && node_text(n, source) == name {
            only &= called == Some(n.id());
        }
        only &= left > 0;
        match only {
            true => Visit::Descend,
            false => Visit::Stop,
        }
    });
    only
}

/// What several indexes that hold at the same time say together.
pub(super) fn together(all: impl Iterator<Item = Option<Says>>) -> Option<Says> {
    let mut out = None;
    for says in all.flatten() {
        out = Some(match (out, says) {
            (Some(Says::Lost), Says::Lost) => Says::Lost,
            (Some(Says::Lost), _) | (Some(_), Says::Lost) => Says::No,
            (None, s) | (Some(Says::Yes), s) | (Some(s), Says::Yes) => s,
            (Some(Says::Since(a)), Says::Since(b)) => Says::Since(a.min(b)),
            _ => Says::No,
        });
    }
    out
}
