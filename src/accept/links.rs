//! What protected paths lead to.
//!
//! The rule: a protected path stands for the bytes that someone who opens it
//! gets. So every link on the way there, and what the last one leads to (of a
//! directory, all of it, and what links in it lead to), is protected as the
//! path itself is, whether it was reached at the base or is now. Git names a
//! change of `shared/v.json` and not of the `golden/a.json` that is a link to
//! it (1.0.0-rc.9 audit).
//!
//! The links are those of git's trees and index, and those that the change
//! has in the work tree, resolved as a system does it, one name after the
//! other. Two ways lead to a protected path: a link that is protected itself,
//! and a linked directory below which there is a protected name (`golden` is
//! a link, `golden/v.json` protected).
//!
//! What is not followed is said: a link that leaves the repository, that
//! leads to nothing git has, or that goes round in a circle; and a link to a
//! directory it lies in (`golden/up -> ..`), if all behind it is protected,
//! which would be everything. A link that no pattern has a word for is not
//! said: with `*.lock`, that would be each one that leads to nothing.

use super::checkout::{as_seen, decides_checkout, entries};
use super::gate::{Name, ProtectedSet, in_line};
use crate::git::{hardened_git, input};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// As many links as Linux follows for one path.
const MAX_LINKS: usize = 40;
/// How many names one pattern may look at behind links, beside some for each
/// file: a second at most. A pattern for a few names looks at each about once.
const MOST_LOOKS: usize = 20_000;
/// No system opens a longer path.
const MAX_PATH: usize = 4096;

/// A path as the systems compare it that tell the fewest names apart.
fn key(path: &str) -> String {
    as_seen(path, false).to_lowercase()
}

/// An absolute path as [`Links::follow`] writes it.
fn spelled(path: &Path) -> String {
    let slash = crate::paths::to_slash(path);
    slash
        .trim_start_matches("//?")
        .trim_matches('/')
        .to_string()
}

/// Whether `key` is `dir` or lies below it; all do below `""`, the top.
fn within(key: &str, dir: &str) -> bool {
    dir.is_empty()
        || key
            .strip_prefix(dir)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// `key` and the directories above it.
fn upwards(key: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(key), |k| k.rsplit_once('/').map(|(dir, _)| dir))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    File,
    Submodule,
    /// The target, if it is known.
    Link(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    path: String,
    kind: Kind,
    /// Mode and object.
    state: String,
}

/// One state of the repository: its entries by their [`key`], which a
/// repository made on Linux can have several of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Side(BTreeMap<String, Vec<Entry>>);

impl Side {
    fn below<'a>(&'a self, dir: &str) -> impl Iterator<Item = &'a Entry> + use<'a> {
        let from = match dir {
            "" => String::new(),
            dir => format!("{dir}/"),
        };
        let all = self.0.range(from.clone()..);
        all.take_while(move |(k, _)| k.starts_with(&from))
            .flat_map(|(_, e)| e)
    }

    /// The entry at `path`, in another case if there is none in this.
    fn get(&self, path: &str) -> Option<&Entry> {
        let all = self.0.get(&key(path))?;
        all.iter().find(|e| e.path == path).or(all.first())
    }

    fn put(&mut self, entry: Entry) {
        let all = self.0.entry(key(&entry.path)).or_default();
        all.retain(|e| e.path != entry.path);
        all.push(entry);
    }

    fn remove(&mut self, path: &str) {
        let key = key(path);
        if let Some(all) = self.0.get_mut(&key) {
            all.retain(|e| e.path != path);
            if all.is_empty() {
                self.0.remove(&key);
            }
        }
    }

    /// The submodule that `key` is or lies in.
    fn submodule(&self, key: &str) -> Option<&Entry> {
        let mut found = upwards(key).filter_map(|k| self.0.get(k)).flatten();
        found.find(|e| e.kind == Kind::Submodule)
    }

    fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
            || self.below(key).next().is_some()
            || self.submodule(key).is_some()
    }

    fn links(&self) -> impl Iterator<Item = &Entry> {
        self.0
            .values()
            .flatten()
            .filter(|e| matches!(e.kind, Kind::Link(_)))
    }
}

/// Where a link leads.
#[derive(Debug, PartialEq, Eq)]
enum End {
    At(String),
    Outside,
    Circle,
    Unknown,
}

/// What is reached: the key of each path, and the protected name that leads
/// there. A directory stands for all that is below it.
type Reached = BTreeMap<String, String>;

/// What the links of a repository lead to, before and after a change.
#[derive(Debug, Default)]
pub(super) struct Links {
    /// The top of the repository, as absolute links may spell it.
    tops: Vec<String>,
    top: PathBuf,
    /// The commit, the index and the work tree.
    now: Vec<Side>,
    reached: Reached,
    /// The protected names below links to directories.
    pub(super) names: BTreeSet<String>,
    /// Attributes files and such that are links: what they lead to, and which
    /// it is that does.
    deciding: HashMap<String, String>,
    /// What was not followed.
    pub(super) warnings: Vec<String>,
    /// Why it is not known any more what is protected: patterns that could be
    /// gone through before the change, and cannot be now.
    pub(super) unclear: Option<String>,
}

/// What an approval binds of the links among the changed paths.
#[derive(Debug, Clone, Default)]
pub(super) struct Bound {
    /// Where each leads, if it was followed.
    pub(super) leads: HashMap<String, Option<String>>,
    /// What is there and the change does not touch, with its state.
    pub(super) content: BTreeSet<String>,
    /// What is there and the change does touch.
    pub(super) changed: Vec<String>,
}

impl Links {
    /// Reads them in the repository at `top`: at the commit `base`, if that
    /// is known, and now. `changed` are the paths that the change touches.
    pub(super) fn find(
        top: &Path,
        base: Option<&str>,
        changed: &[String],
        protected: &ProtectedSet,
    ) -> Result<Self> {
        let changed: Vec<String> = changed
            .iter()
            .map(|c| c.trim_start_matches("./").to_string())
            .collect();
        let tree = |commit: &str| {
            entries(
                hardened_git(top),
                &["ls-tree", "-r", "-z", "--full-tree", commit],
            )
        };
        let index = entries(hardened_git(top), &["ls-files", "-s", "-z", "--full-name"])?;
        let base = base
            .map(|base| crate::git::resolve_base(top, base))
            .transpose()?;
        let head = crate::git::resolve_commit(top, "HEAD").ok();
        let mut raw = Vec::new();
        for commit in base.iter().chain(&head) {
            raw.push(tree(commit)?);
        }
        raw.push(index);
        let in_work_tree = changed.iter().any(|c| {
            std::fs::symlink_metadata(top.join(c)).is_ok_and(|m| m.file_type().is_symlink())
        });
        let is_link = |e: &super::checkout::Entry| e.mode == "120000";
        if !in_work_tree && !raw.iter().flatten().any(is_link) {
            return Ok(Self::default());
        }
        let ids: BTreeSet<&str> = raw
            .iter()
            .flatten()
            .filter(|e| is_link(e))
            .map(|e| e.object.as_str())
            .collect();
        let ids: Vec<&str> = ids.into_iter().collect();
        let targets: HashMap<&str, Option<String>> = {
            let found = contents(top, &ids)?;
            let text = |t: Vec<u8>| {
                (t.len() <= MAX_PATH).then(|| String::from_utf8_lossy(&t).into_owned())
            };
            let found = found.into_iter().map(|t| t.and_then(text));
            ids.iter().copied().zip(found).collect()
        };
        let side = |raw: &[super::checkout::Entry]| {
            let mut side = Side::default();
            for e in raw {
                let path = String::from_utf8_lossy(&e.path).into_owned();
                let kind = match e.mode.as_str() {
                    "120000" => Kind::Link(targets[e.object.as_str()].clone()),
                    "160000" => Kind::Submodule,
                    _ => Kind::File,
                };
                let state = format!("{} {}", e.mode, e.object);
                side.put(Entry { path, kind, state });
            }
            side
        };
        let mut sides: Vec<Side> = raw.iter().map(|raw| side(raw)).collect();
        let before = base.is_some().then(|| sides.remove(0));
        let index = sides.last().cloned().unwrap_or_default();
        sides.push(work_tree(top, index, &changed, before.is_some()));
        sides.dedup();
        let mut tops: Vec<String> = Vec::new();
        for top in [std::path::absolute(top).ok(), top.canonicalize().ok()] {
            let top = top.map(|t| spelled(&t));
            tops.extend(top.filter(|t| !tops.contains(t)));
        }
        let mut found = Self {
            tops,
            top: top.to_path_buf(),
            now: sides,
            ..Self::default()
        };
        found.reach(before.as_ref(), &changed, protected)?;
        Ok(found)
    }

    /// Follows the links of the base, `before`, and of now.
    fn reach(
        &mut self,
        before: Option<&Side>,
        changed: &[String],
        protected: &ProtectedSet,
    ) -> Result<()> {
        let (mut reached, mut names) = (Reached::new(), BTreeSet::new());
        let (mut warnings, mut wide) = (BTreeSet::new(), BTreeSet::new());
        let mut wide_before: Vec<String> = Vec::new();
        let mut deciding = HashMap::new();
        let each = protected.each()?;
        for (at, side) in before.into_iter().chain(&self.now).enumerate() {
            let mut walk = Walk::new(self, side, &mut reached);
            let of_this = walk.all(&each, &mut names);
            if at == 0 && before.is_some() {
                wide_before = of_this.iter().map(|p| p.to_string()).collect();
            }
            wide.extend(of_this);
            // Of the base, it no longer matters.
            if at > 0 || before.is_none() {
                warnings.append(&mut walk.left);
            }
            for link in side.links() {
                if decides_checkout(&link.path) {
                    let (passed, end) = self.follow(side, &link.path);
                    let to = match end {
                        End::At(to) => Some(to),
                        _ => None,
                    };
                    for path in passed.iter().skip(1).chain(&to) {
                        deciding.insert(key(path), link.path.clone());
                    }
                }
            }
        }
        // Without a base, what the change does not touch stands for it.
        if let (None, false, Some(now)) = (before, wide.is_empty(), self.now.last()) {
            let mut rest = now.clone();
            changed.iter().for_each(|path| rest.remove(path));
            let mut reached = Reached::new();
            // The states of a pattern that is spent are no more use.
            let each = protected.each()?;
            let mut walk = Walk::new(self, &rest, &mut reached);
            // As far as with the files of the change.
            walk.size = now.0.len();
            let spent = walk.all(&each, &mut BTreeSet::new());
            wide_before = spent.into_iter().map(String::from).collect();
        }
        let grown = wide.iter().copied();
        let grown = grown.filter(|p| !wide_before.iter().any(|b| b == p));
        let grown: Vec<&str> = grown.collect();
        self.unclear = (!grown.is_empty()).then(|| {
            format!("with this change, [protect] path `{}` can match in too many ways to be looked for behind links to directories, and without it that was possible: it is not known what is protected now, so all that the change touches counts. Take back the links or directories that it adds, or have it approved", grown.join("`, `"))
        });
        (self.reached, self.names, self.deciding) = (reached, names, deciding);
        self.warnings = said(&warnings);
        let wide = wide.iter().map(|pattern| {
            format!("[protect] path `{pattern}` can match in too many ways to be looked for behind links to directories, so a change of what it names there is not seen: give it a beginning, as in `golden/{}`", pattern.trim_start_matches("**/"))
        });
        self.warnings.extend(wide);
        Ok(())
    }

    /// The protected name that leads to `path`, or to something below it.
    pub(super) fn leading_to(&self, path: &str) -> Option<&str> {
        if self.reached.is_empty() {
            return None;
        }
        let key = key(path);
        let found = upwards(&key).find_map(|k| self.reached.get(k));
        let below = || {
            let from = format!("{key}/");
            let next = self.reached.range(from.clone()..).next();
            next.filter(|(k, _)| k.starts_with(&from)).map(|(_, v)| v)
        };
        found.or_else(below).map(String::as_str)
    }

    /// The attributes file, or other file that decides how files are checked
    /// out, that is a link and leads to `path`.
    pub(super) fn decided_by(&self, path: &str) -> Option<&str> {
        if self.deciding.is_empty() {
            return None;
        }
        self.deciding.get(&key(path)).map(String::as_str)
    }

    /// Whether `at`, outside, is the top of the repository, by whatever name:
    /// on macOS, `/tmp` and `/var` are links themselves.
    fn is_top(&self, at: &str) -> bool {
        let real = || {
            let at = match cfg!(windows) {
                true => at.to_string(),
                false => format!("/{at}"),
            };
            std::fs::canonicalize(at).is_ok_and(|t| self.tops.contains(&spelled(&t)))
        };
        // No deeper than anyone keeps a repository: a target can go through
        // `/proc/self/root` a thousand times.
        self.tops.iter().any(|t| t == at) || at.matches('/').count() < MAX_LINKS && real()
    }

    /// The links on the way that the link at `path` takes, itself first, and
    /// where it ends.
    fn follow(&self, side: &Side, path: &str) -> (Vec<String>, End) {
        fn up(at: &mut String) {
            at.truncate(at.rfind('/').unwrap_or(0));
        }
        let mut passed = Vec::new();
        // Where we are: from the top, or, outside, from the root.
        let (mut at, mut outside) = (path.to_string(), false);
        up(&mut at);
        let mut todo = vec![path.rsplit('/').next().unwrap_or(path).to_string()];
        while let Some(name) = todo.pop() {
            match name.as_str() {
                "" | "." => continue,
                ".." => {
                    if at.is_empty() && !outside {
                        at = self.tops.first().cloned().unwrap_or_default();
                        outside = true;
                    }
                    up(&mut at);
                    continue;
                }
                _ => {}
            }
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(&name);
            if at.len() > MAX_PATH {
                return (passed, End::Unknown);
            }
            if outside {
                if self.is_top(&at) {
                    (at, outside) = (String::new(), false);
                }
                continue;
            }
            let Some(entry) = side.get(&at) else {
                continue;
            };
            let Kind::Link(target) = &entry.kind else {
                continue;
            };
            passed.push(entry.path.clone());
            let Some(target) = target else {
                return (passed, End::Unknown);
            };
            if passed.len() > MAX_LINKS {
                return (passed, End::Circle);
            }
            up(&mut at);
            let target = match cfg!(windows) {
                true => target.replace('\\', "/"),
                false => target.clone(),
            };
            if target.starts_with('/') || (cfg!(windows) && target.get(1..2) == Some(":")) {
                (at, outside) = (String::new(), true);
            }
            todo.extend(target.split('/').rev().map(String::from));
        }
        let end = if outside { End::Outside } else { End::At(at) };
        (passed, end)
    }

    /// What an approval of `paths` binds, beside their own content. Each
    /// entry that is reached is there once, however many links lead to it.
    pub(super) fn bound(&self, paths: &[String], changed: &[String]) -> Bound {
        let mut out = Bound::default();
        let named: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let changed = changed.iter().map(|p| p.trim_start_matches("./"));
        let changed: HashSet<&str> = changed.collect();
        let mut more = BTreeSet::new();
        for side in &self.now {
            let mut reached = Reached::new();
            let mut walk = Walk::new(self, side, &mut reached);
            for path in paths {
                let link = side.get(path);
                if link.is_some_and(|e| matches!(e.kind, Kind::Link(_))) {
                    walk.all_behind(path, path);
                    let to = match self.follow(side, path).1 {
                        End::At(to) if within(&key(path), &key(&to)) => None,
                        End::At(to) if side.has(&key(&to)) => Some(to),
                        End::At(to) => Some(format!("{to}, where nothing is")),
                        End::Outside | End::Circle | End::Unknown => None,
                    };
                    // The last side is the work tree.
                    out.leads.insert(path.clone(), to);
                }
            }
            let mut last: Option<&String> = None;
            for dir in reached.keys() {
                if last.is_some_and(|l| within(dir, l)) {
                    continue;
                }
                last = Some(dir);
                let itself = side.0.get(dir).into_iter().flatten();
                let within = itself.clone().next().is_none();
                let within = within.then(|| side.submodule(dir)).flatten();
                for e in itself.chain(within).chain(side.below(dir)) {
                    if named.contains(&*e.path) {
                        continue;
                    }
                    if changed.contains(&*e.path) {
                        more.insert(e.path.clone());
                    } else {
                        out.content
                            .insert(format!("{}\treached:{}", in_line(&e.path), e.state));
                    }
                }
            }
        }
        out.changed = more.into_iter().collect();
        out
    }
}

/// The entries of the work tree: those of the index, but for what the change
/// touches. With the base unknown, a path that is not there may have been.
fn work_tree(top: &Path, mut side: Side, changed: &[String], base_known: bool) -> Side {
    for path in changed {
        let full = top.join(path);
        let kind = match std::fs::symlink_metadata(&full) {
            Ok(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&full).ok();
                Kind::Link(target.map(|t| t.to_string_lossy().into_owned()))
            }
            Ok(m) if !m.is_dir() => Kind::File,
            Ok(_) if std::fs::symlink_metadata(full.join(".git")).is_ok() => Kind::Submodule,
            // A submodule that is not checked out, or files in place of one.
            Ok(_) => continue,
            Err(_) if base_known => {
                side.remove(path);
                continue;
            }
            Err(_) => Kind::File,
        };
        let entry = Entry {
            path: path.clone(),
            kind,
            state: String::new(),
        };
        side.put(entry);
    }
    side
}

/// The contents of `ids`, by one git process; `None` for an object that this
/// clone does not have.
fn contents(top: &Path, ids: &[&str]) -> Result<Vec<Option<Vec<u8>>>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list: String = ids.iter().flat_map(|id| [*id, "\n"]).collect();
    let out = hardened_git(top)
        .args(["cat-file", "--batch=%(objectsize)"])
        .stdin(input(list.as_bytes())?)
        .output()
        .context("git could not be run")?;
    if !out.status.success() {
        bail!("git cat-file could not read the links of the repository");
    }
    let mut rest = &out.stdout[..];
    let mut next = || {
        // `<size>` LF `<content>` LF, or `<id> missing` LF
        let end = rest.iter().position(|b| *b == b'\n')?;
        let (head, after) = (std::str::from_utf8(&rest[..end]).ok()?, &rest[end + 1..]);
        let Ok(size) = head.parse::<usize>() else {
            rest = after;
            return Some(None);
        };
        rest = after.get(size + 1..)?;
        Some(Some(after[..size].to_vec()))
    };
    let all: Option<Vec<_>> = ids.iter().map(|_| next()).collect();
    all.context("git cat-file did not answer for every link")
}

/// Why a link was not followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    Outside,
    Submodule,
    Nothing,
    Above,
}

/// A link of one side: its name, and what is found through it.
struct Way<'a> {
    path: &'a str,
    name: Name,
    /// What the names below it start with.
    above: Name,
    passed: Vec<String>,
    end: End,
    /// The key of the end.
    dir: String,
}

/// The name, the [`key`], and the entry, if it is no directory.
type Inner<'a> = (&'a str, &'a str, Option<&'a Entry>);

/// What lies directly in each directory, by the [`key`] of that.
struct Dirs<'a>(HashMap<&'a str, Vec<Inner<'a>>>);

impl<'a> Dirs<'a> {
    fn new(side: &'a Side) -> Self {
        let mut dirs: HashMap<_, Vec<_>> = HashMap::new();
        let mut known = HashSet::new();
        for (key, entry) in side
            .0
            .iter()
            .flat_map(|(k, all)| all.iter().map(move |e| (k, e)))
        {
            let (mut key, mut path, mut entry) = (key.as_str(), entry.path.as_str(), Some(entry));
            while !path.is_empty() && (entry.is_some() || known.insert(path)) {
                let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
                let dir = key.rsplit_once('/').map_or("", |(dir, _)| dir);
                dirs.entry(dir).or_default().push((name, key, entry.take()));
                (key, path) = (dir, above);
            }
        }
        Self(dirs)
    }
}

/// Follows the links of one side.
struct Walk<'a> {
    links: &'a Links,
    side: &'a Side,
    /// How many files the limit is made for.
    size: usize,
    reached: &'a mut Reached,
    /// The links that were followed to all they lead to.
    seen: HashSet<String>,
    /// The directories whose links were.
    searched: HashSet<String>,
    left: BTreeSet<(Left, String)>,
}

impl<'a> Walk<'a> {
    fn new(links: &'a Links, side: &'a Side, reached: &'a mut Reached) -> Self {
        Self {
            links,
            side,
            size: side.0.len(),
            reached,
            seen: HashSet::new(),
            searched: HashSet::new(),
            left: BTreeSet::new(),
        }
    }

    fn add(&mut self, path: &str, via: &str) {
        self.reached
            .entry(key(path))
            .or_insert_with(|| via.to_string());
    }

    /// The links of a submodule are its own; the work tree shows whether one
    /// at `to` goes out of it again.
    fn leaves(&self, to: &str, module: &Entry) -> bool {
        let real = |p: &str| self.links.top.join(p).canonicalize();
        match (real(to), real(&module.path)) {
            (Ok(to), Ok(module)) => !to.starts_with(module),
            _ => false,
        }
    }

    /// What is behind all links, for each pattern by itself: one more never
    /// takes from what another protects. Returns those that can match in too
    /// many ways, and adds the protected names below links to `names`.
    fn all<'p>(
        &mut self,
        each: &'p [(&str, ProtectedSet)],
        names: &mut BTreeSet<String>,
    ) -> Vec<&'p str> {
        let mut wide = Vec::new();
        // Worked out once, however many patterns there are.
        let side = self.side;
        let ways = side.links().map(|link| {
            let (passed, end) = self.links.follow(side, &link.path);
            let dir = match &end {
                End::At(to) => key(to),
                _ => String::new(),
            };
            let (name, above) = (Name::new(&link.path), Name::above(&link.path));
            let path = &*link.path;
            Way {
                path,
                name,
                above,
                passed,
                end,
                dir,
            }
        });
        let ways: Vec<Way> = ways.collect();
        let at: HashMap<&str, usize> = ways.iter().enumerate().map(|(i, w)| (w.path, i)).collect();
        let dirs = Dirs::new(side);
        for (pattern, alone) in each {
            let (itself, others): (Vec<&Way>, Vec<&Way>) =
                ways.iter().partition(|way| alone.covers_name(&way.name));
            for link in itself {
                self.all_behind(link.path, link.path);
            }
            match self.names_behind(alone, &dirs, others, &|path| &ways[at[path]]) {
                Some(more) => names.extend(more),
                None => wide.push(*pattern),
            }
        }
        wide
    }

    /// Everything that is behind the link at `path`, which the protected name
    /// `via` is or leads to.
    fn all_behind(&mut self, path: &str, via: &str) {
        let mut todo = vec![path.to_string()];
        while let Some(link) = todo.pop() {
            if !self.seen.insert(link.clone()) {
                continue;
            }
            let (passed, end) = self.links.follow(self.side, &link);
            for p in &passed {
                self.add(p, via);
            }
            let to = match end {
                End::At(to) => to,
                End::Outside => {
                    self.left.insert((Left::Outside, link));
                    continue;
                }
                End::Circle | End::Unknown => {
                    self.left.insert((Left::Nothing, link));
                    continue;
                }
            };
            let dir = key(&to);
            if within(&key(&link), &dir) {
                self.left.insert((Left::Above, link));
                continue;
            }
            self.add(&to, via);
            if let Some(module) = self.side.submodule(&dir) {
                if self.leaves(&to, module) {
                    self.left.insert((Left::Submodule, link));
                }
                continue;
            }
            if !self.side.has(&dir) {
                self.left.insert((Left::Nothing, link));
            }
            if upwards(&dir).any(|d| self.searched.contains(d)) {
                continue;
            }
            self.searched.insert(dir.clone());
            let inner = self.side.below(&dir);
            let inner = inner.filter(|e| matches!(e.kind, Kind::Link(_)));
            todo.extend(inner.map(|e| e.path.clone()));
        }
    }

    /// The names of one pattern behind the links that it does not name itself:
    /// `golden/v.json`, where `golden` is a link. What is found below a
    /// directory depends on it and on what the pattern has still to match
    /// there, so each such pair is looked through once, however many ways lead
    /// to it, through links or from the directory above. `None`, and nothing is
    /// protected for it, if there are too many.
    fn names_behind<'w>(
        &mut self,
        protected: &ProtectedSet,
        dirs: &'w Dirs<'w>,
        links: Vec<&'w Way<'w>>,
        way: &dyn Fn(&str) -> &'w Way<'w>,
    ) -> Option<Vec<String>> {
        let side = self.side;
        let mut looks = MOST_LOOKS + 8 * self.size;
        let mut left = Vec::new();
        // A link is named if it has a part in what the pattern matches: for
        // `*.lock` every link would have to be.
        let mut leave = |why: Left, link: &Way, above: &Name| {
            if why == Left::Above || protected.told_apart(above) {
                left.push((why, link.path.to_string()));
            }
        };
        // A link, or the key of a directory; from which pair, and its name.
        type Next<'w> = std::result::Result<&'w Way<'w>, &'w str>;
        let mut todo: VecDeque<(Option<usize>, Option<String>, Next)> = links
            .into_iter()
            .map(|link| (None, None, Ok(link)))
            .collect();
        let mut known = HashMap::new();
        // For each pair, those that lead to it, and through which link.
        let mut ways: Vec<Vec<(Option<usize>, Option<&Way>)>> = Vec::new();
        let (mut hits, mut found) = (Vec::new(), Vec::new());
        while let Some((from, name, next)) = todo.pop_front() {
            looks = looks.checked_sub(1)?;
            let link = next.ok();
            let above = name.as_deref().map(Name::above);
            let above = above.as_ref().or(link.map(|l| &l.above))?;
            let Some(ahead) = protected.ahead(above)? else {
                continue;
            };
            let name = name.as_deref().or(link.map(|l| l.path))?;
            let dir = match next {
                Err(dir) => dir,
                Ok(link) => {
                    let End::At(to) = &link.end else {
                        let why = match link.end {
                            End::Outside => Left::Outside,
                            _ => Left::Nothing,
                        };
                        leave(why, link, above);
                        continue;
                    };
                    let again = || {
                        let depth = to.split('/').filter(|n| !n.is_empty()).count();
                        let rest = link.path.splitn(depth + 1, '/').last();
                        format!("{name}/{}", rest.unwrap_or_default())
                    };
                    if within(&key(link.path), &link.dir) && protected.covers(&again(), false) {
                        // All below it is protected, and so the link once more.
                        leave(Left::Above, link, above);
                        continue;
                    }
                    &link.dir
                }
            };
            let new = ways.len();
            let at = *known.entry((dir, ahead)).or_insert(new);
            if at < new {
                ways[at].push((from, link));
                continue;
            }
            ways.push(vec![(from, link)]);
            if let Some((link, End::At(to))) = link.map(|l| (l, &l.end)) {
                if let Some(module) = side.submodule(dir) {
                    if self.leaves(to, module) {
                        leave(Left::Submodule, link, above);
                    }
                    found.push((to.clone(), name.to_string(), false));
                    hits.push((at, name.to_string()));
                    continue;
                }
                if !dirs.0.contains_key(dir) && !side.0.contains_key(dir) {
                    leave(Left::Nothing, link, above);
                }
            }
            for (inner, key, entry) in dirs.0.get(dir).into_iter().flatten() {
                looks = looks.checked_sub(1)?;
                let inner = format!("{name}/{inner}");
                let Some(e) = entry else {
                    todo.push_back((Some(at), Some(inner), Err(key)));
                    continue;
                };
                let is_link = matches!(e.kind, Kind::Link(_));
                if protected.covers(&inner, e.kind == Kind::Submodule) {
                    found.push((e.path.clone(), inner.clone(), is_link));
                    hits.push((at, inner));
                } else if is_link {
                    todo.push_back((Some(at), Some(inner), Ok(way(&e.path))));
                }
            }
        }
        self.left.extend(left);
        for (path, name, is_link) in &found {
            self.add(path, name);
            if *is_link {
                self.all_behind(path, name);
            }
        }
        // The links on the way to a protected name are protected as well.
        while let Some((at, name)) = hits.pop() {
            for (from, link) in std::mem::take(&mut ways[at]) {
                let passed = link.into_iter().flat_map(|l| &l.passed);
                passed.for_each(|p| self.add(p, &name));
                hits.extend(from.map(|from| (from, name.clone())));
            }
        }
        Some(found.into_iter().map(|(_, name, _)| name).collect())
    }
}

/// The warnings for the links that were not followed to an end.
fn said(left: &BTreeSet<(Left, String)>) -> Vec<String> {
    let mut out = Vec::new();
    for (why, what) in [
        (
            Left::Outside,
            "out of the repository, so that a change of what is there is not seen",
        ),
        (
            Left::Submodule,
            "into a submodule and out of it again, so that a change of what is there is not seen",
        ),
        (
            Left::Nothing,
            "to nothing that git has here, so that a change of what is there is not seen",
        ),
        (
            Left::Above,
            "to a directory that it lies in itself, so that not all that is there counts as protected through it",
        ),
    ] {
        let of: Vec<&str> = left
            .iter()
            .filter(|(w, _)| *w == why)
            .map(|(_, l)| l.as_str())
            .collect();
        if !of.is_empty() {
            out.push(format!(
                "a link at or above a protected path leads {what}: {}",
                super::gate::few(&of)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests;
