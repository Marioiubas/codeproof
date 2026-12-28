//! Results of a run that starts outside of the project.
//!
//! `cd .. && pytest -v`, `cd ../b && node --test` and `make -C .. test` run
//! the tests of another member of the repository, too, or only those, and two
//! members often have a file and a test of the same names. The rule: such a
//! result is of this project only if it says so.
//!
//! - **A path** is that of the file that it leads to from where the runner
//!   starts, or from the top of the repository. If that is outside of the
//!   project, the result is another member's, and no evidence here.
//! - **One run can be given several directories** (`pytest tests ../b`), and
//!   then a path can lead to a file from each: the runner writes some from the
//!   directory that it was given ([`Outside::places`]). It is of the project
//!   only if no other file can have it, or if more tests passed under the name
//!   than the other files have ([`Outside::passed_here`]).
//! - **A path that leads nowhere** can still be the project's in another place
//!   (a container): what is dropped at its start has to lead to the project
//!   ([`Outside::leads_here`]).
//! - **A result without a path** (TAP, Minitest, unittest) credits nobody.
//!
//! Where a command starts its runners is read from the command, and from the
//! Makefiles, scripts and `package.json` that it runs. What cannot be read
//! says nothing, and then the results are taken as before: a program that is
//! not known can go anywhere, wherever it is started.

use super::parts;
use super::starts::{MAX_BESIDE, Start, starts_of};
use crate::language::Language;
use crate::model::ObservedTests;
use crate::run_outcome::By;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Whose a result is, where that is certain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Whose {
    /// Of this file of the project.
    Own(String),
    /// Of a file outside of it.
    Others,
    /// A file of the project has this path, and one outside of it.
    Unclear(Doubt),
    /// It names no file, and the runner starts outside of the project.
    Nameless,
}

/// The files that a path can be of, each as often as it is run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Doubt {
    /// That of the project, if it is one.
    own: Option<String>,
    /// Those outside, if these are all.
    others: Option<Vec<PathBuf>>,
}

impl Doubt {
    pub fn own(&self) -> Option<String> {
        self.own.clone()
    }
}

/// What a result says of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Said {
    /// An id of pytest, `tests/test_a.py::test_b`.
    Id,
    File,
    /// The dotted name of a module of Python, as a path.
    Module,
}

/// How many directories a run is given of which each path is looked for.
const MAX_GIVEN: usize = 64;

#[derive(Default)]
pub(super) struct Outside {
    /// The project, without links.
    root: Option<PathBuf>,
    /// The directories that a path can start in, beside those of the starts:
    /// the top of the repository, and what the project lies in.
    tops: Vec<PathBuf>,
    starts: Vec<Start>,
    /// The `rootdir` of each run of pytest that says so, as far as it is here.
    rootdirs: BTreeSet<PathBuf>,
    /// The results are from a file that the runner wrote.
    in_file: bool,
    /// Each id of pytest is of a run whose `rootdir` is the project.
    at_root: bool,
    /// Each is of a run whose `rootdir` tells which project it is of.
    placed: bool,
    /// The files of the tests.
    own: Vec<String>,
    /// What the results name, in parts: from a directory, and from the root of
    /// a machine.
    reported: BTreeSet<Vec<String>>,
    of_machine: BTreeSet<Vec<String>>,
    known: RefCell<HashMap<(String, Said), Option<Whose>>>,
    /// The words of the files outside, see [`Outside::can_have`].
    words: RefCell<HashMap<PathBuf, Option<BTreeSet<String>>>>,
    /// The modules and crates in each directory outside that Go or Cargo runs.
    names: RefCell<HashMap<PathBuf, Vec<String>>>,
    beside: OnceCell<Vec<PathBuf>>,
    /// Which of them have a directory of this path: few do, and a project has
    /// many files in each.
    beside_with: RefCell<HashMap<PathBuf, Vec<PathBuf>>>,
    /// The directories that a start is given which are not below a `rootdir`,
    /// and no more than one over [`MAX_GIVEN`].
    away: RefCell<HashMap<(usize, PathBuf), Vec<PathBuf>>>,
    /// A path from the root of a machine has the project's name before one of
    /// its files.
    is_told: OnceCell<bool>,
}

impl Outside {
    /// `obs` are the results of `command`, which ran in `root`, and `own` the
    /// files of the project's tests.
    pub fn new<'o>(
        root: Option<&Path>,
        command: Option<&str>,
        obs: &ObservedTests,
        own: impl Iterator<Item = &'o str>,
    ) -> Self {
        let mut out = Self::of_command(root, command);
        if out.root.is_none() {
            return out;
        }
        let formats = &obs.formats;
        out.in_file = formats
            .iter()
            .any(|f| crate::results_import::is_file_format(f));
        out.at_root = !obs.hints.moved_ids && formats.iter().any(|f| f == "pytest");
        out.placed = !obs.hints.unplaced_ids;
        out.rootdirs = obs.hints.rootdirs.clone();
        out.look_at(own);
        let ids = [&obs.passed, &obs.failed, &obs.ignored];
        let ids = ids
            .into_iter()
            .flatten()
            .filter_map(|n| super::pytest_id(n));
        let files = obs.located.iter().map(|r| r.file.as_str());
        for path in files.chain(ids.map(|(file, _)| file)) {
            if !is_source(path) {
                continue;
            }
            let of = path_parts(path);
            match is_absolute(path) {
                true => out.of_machine.insert(of),
                false => out.reported.insert(of),
            };
        }
        out
    }

    /// Only what the command says.
    pub fn of_command(root: Option<&Path>, command: Option<&str>) -> Self {
        let Some(root) = root.and_then(|r| crate::paths::canonicalize(r).ok()) else {
            return Self::default();
        };
        let starts = command.map_or_else(Vec::new, |c| starts_of(c, &root));
        let git = root.ancestors().find(|d| d.join(".git").exists());
        let above = root.parent().map(Path::to_path_buf);
        let leaves = starts.iter().any(|s| s.leaves(&root));
        let mut tops: Vec<PathBuf> = Vec::new();
        tops.extend(git.filter(|top| **top != *root).map(Path::to_path_buf));
        // The projects beside a repository of its own have nothing to do with
        // it, unless the command goes there.
        if (!tops.is_empty() || git.is_none() || leaves)
            && let Some(above) = above.filter(|d| !tops.contains(d) && d.parent().is_some())
        {
            tops.push(above);
        }
        Self {
            root: Some(root),
            tops,
            starts,
            ..Self::default()
        }
    }

    /// Reads what the directories say of the project's own test files.
    pub fn look_at<'o>(&mut self, own: impl Iterator<Item = &'o str>) {
        self.own = own.map(String::from).collect();
        self.own.sort();
        self.own.dedup();
        self.look_beside();
        self.look_inside();
    }

    /// A program that is not known, in a directory beside the project that has
    /// a test file of the same path, runs that one. Above the project it can
    /// run any.
    fn look_beside(&mut self) {
        let Some(root) = &self.root else { return };
        let mut known: HashMap<PathBuf, bool> = HashMap::new();
        for s in self.starts.iter_mut().filter(|s| !s.known && !s.sure) {
            let Some(dir) = &s.dir else { continue };
            if root.starts_with(dir) || dir.starts_with(root) {
                continue;
            }
            let has_twin = || self.own.iter().any(|f| dir.join(f).is_file());
            s.sure = *known.entry(dir.clone()).or_insert_with(has_twin);
        }
    }

    /// A test file that the project does not list, for git ignores it, is none
    /// of its own: a run that is given one by name, or a directory of them, can
    /// have the results of a copy.
    fn look_inside(&mut self) {
        let Some(root) = &self.root else { return };
        let mut names: HashMap<&str, Vec<&str>> = HashMap::new();
        for f in &self.own {
            let name = f.rsplit('/').next().unwrap_or(f);
            names.entry(name).or_default().push(f);
        }
        let own = &self.own;
        let mut left = MAX_GIVEN;
        let mut is_copy = |given: &PathBuf| {
            let Ok(path) = given.strip_prefix(root) else {
                return false;
            };
            let path = slashed(path);
            let below = format!("{path}/");
            let next = own.partition_point(|f| *f < below);
            let has_own = own.get(next).is_some_and(|f| f.starts_with(&below));
            if path.is_empty() || has_own || own.binary_search(&path).is_ok() {
                return false;
            }
            if !given.is_dir() {
                let name = path.rsplit('/').next().unwrap_or(&path);
                return names.contains_key(name);
            }
            // A few directories: each is looked at for each file.
            left = left.saturating_sub(1);
            let ends = |f: &String| {
                let at = f.match_indices('/').map(|(i, _)| i + 1);
                let mut ends = std::iter::once(0).chain(at).map(|i| &f[i..]);
                ends.any(|end| given.join(end).is_file())
            };
            left > 0 && own.iter().any(ends)
        };
        for s in &mut self.starts {
            s.copies = s.given.iter().any(&mut is_copy);
        }
    }

    /// Whether a runner starts outside of the project, or can be given tests
    /// there, so that a name alone does not tell whose a result is.
    pub fn is_nameless(&self) -> bool {
        let Some(root) = &self.root else { return false };
        let mut known = self.starts.iter().filter(|s| s.known);
        known.any(|s| s.is_outside(root))
            || !self.starts.is_empty() && self.starts.iter().all(|s| s.is_outside(root))
    }

    /// The runners that the command starts, and whether these are all.
    pub fn runners(&self) -> (Vec<By>, bool) {
        let of = self.starts.iter().filter_map(|s| s.by).collect();
        let all = self.starts.iter().all(|s| s.by.is_some());
        (of, all && !self.starts.is_empty())
    }

    /// Whether what runs tests of `lang` starts outside of the project, or can.
    pub fn is_outside(&self, lang: Language) -> bool {
        let Some(root) = &self.root else { return false };
        let runs = |s: &&Start| s.by.is_none_or(|by| languages(by).contains(&lang));
        self.starts.iter().filter(runs).any(|s| s.is_outside(root))
    }

    /// Whether each run of Cargo or Go is of all that is in a directory beside
    /// the project, whatever the crate or module there is called.
    pub fn is_elsewhere(&self, lang: Language) -> bool {
        let Some(root) = &self.root else { return false };
        let runs = |s: &&Start| s.by.is_none_or(|by| languages(by).contains(&lang));
        let mut runs = self.starts.iter().filter(runs).peekable();
        runs.peek().is_some()
            && runs.all(|s| {
                let beside = |d: &PathBuf| !root.starts_with(d) && !d.starts_with(root);
                // A workspace can have the project as a member (`"../a"`).
                let has_members = |d: &PathBuf| {
                    std::fs::read_to_string(d.join("Cargo.toml"))
                        .is_ok_and(|s| s.contains("[workspace]"))
                };
                let beside = |d: &PathBuf| beside(d) && !has_members(d);
                s.is_whole && s.dir.as_ref().is_some_and(beside)
            })
    }

    /// The same of a result of Cargo or Go that names a crate or package, where
    /// other runs are of the project and the member beside has one of that name.
    pub fn of_package(&self, name: &str, lang: Language) -> Option<Whose> {
        if self.is_elsewhere(lang) {
            return Some(Whose::Others);
        }
        let root = self.root.as_ref()?;
        let runs = |s: &&Start| s.by.is_some_and(|by| languages(by).contains(&lang));
        let dirs = self
            .starts
            .iter()
            .filter(runs)
            .filter_map(|s| s.dir.as_ref());
        let beside = dirs.filter(|d| !root.starts_with(d) && !d.starts_with(root));
        let mut names = self.names.borrow_mut();
        let has = |d: &&PathBuf| {
            let of = names.entry((*d).clone()).or_insert_with(|| match lang {
                Language::Go => {
                    let all = crate::observed::go_modules(Some(d));
                    all.into_iter().map(|(name, _)| name).collect()
                }
                _ => crate_of(d).into_iter().collect(),
            });
            let below = |n: &String| name.strip_prefix(&**n).is_some_and(|r| r.starts_with('/'));
            of.iter().any(|n| n == name || below(n))
        };
        let others: Vec<PathBuf> = beside.filter(has).cloned().collect();
        let own = Some(String::new());
        let others = Some(others).filter(|o| !o.is_empty())?;
        Some(Whose::Unclear(Doubt {
            own,
            others: Some(others),
        }))
    }

    /// Whether a runner of `lang` starts in a place that cannot be told, or
    /// may be started by what is not read, and none is known to start here.
    fn is_unsure(&self, lang: Language) -> bool {
        let Some(root) = &self.root else { return false };
        let of = |s: &&Start| s.by.is_some_and(|by| languages(by).contains(&lang));
        if self.starts.iter().filter(of).any(|s| s.dir.is_none()) {
            return true;
        }
        let here = |s: &Start| s.known && !s.is_outside(root);
        !self.starts.iter().filter(of).any(here) && self.starts.iter().any(|s| s.by.is_none())
    }

    /// Whether what is said of a test in `file` can be of one in a directory
    /// beside the project, for all that the command says.
    pub fn may_be_beside(&self, file: &str, lang: Language) -> bool {
        // Its `rootdir` says whose they are, unless it can be given any other
        // directory: see `rootdir`.
        let can_be_any = |s: &Start| s.by == Some(By::Pytest) && s.dir.is_none();
        let by_rootdir = lang == Language::Python && self.at_root && self.placed;
        let by_rootdir = by_rootdir && !self.starts.iter().any(can_be_any);
        !by_rootdir
            && !matches!(lang, Language::Rust | Language::Go)
            && self.is_unsure(lang)
            && self.is_beside(file)
    }

    /// Whose a result is that names `file`, or is `within` these packages,
    /// modules and classes. `None` where nothing speaks against the project.
    pub fn whose(
        &self,
        file: &str,
        (within, suites): (&[String], &[String]),
        python: bool,
    ) -> Option<Whose> {
        self.root.as_ref()?;
        if !file.is_empty() {
            let is_id = within.is_empty() && file.ends_with(".py");
            let said = if is_id { Said::Id } else { Said::File };
            return self.of_path(file, said).filter(|_| is_source(file));
        }
        let script = within.iter().chain(suites).find(|w| super::is_js_file(w));
        if let Some(script) = script {
            return self.of_path(script, Said::File);
        }
        if python {
            for w in within.iter().filter(|w| !w.contains([' ', '/'])) {
                let module: Vec<&str> = w.split('.').collect();
                if let Some(of) = self.of_module(&module) {
                    return of;
                }
            }
        }
        self.is_nameless().then_some(Whose::Nameless)
    }

    /// The same of a dotted name of a Python module or of a class in it.
    /// `None` if no file is there of that name.
    fn of_module(&self, name: &[&str]) -> Option<Option<Whose>> {
        for n in (1..=name.len()).rev() {
            let path = format!("{}.py", name[..n].join("/"));
            let of = self.of_path(&path, Said::Module);
            if of.is_some() || self.is_own(&parts(&path)) {
                return Some(of);
            }
        }
        None
    }

    /// The file of the project that a path is, if it is of one.
    pub fn own(&self, path: &str) -> Option<String> {
        let own = |said| match self.of_path(path, said) {
            Some(Whose::Own(file)) => Some(file),
            Some(Whose::Unclear(doubt)) => doubt.own,
            _ => None,
        };
        own(Said::File).or_else(|| own(Said::Module))
    }

    fn of_path(&self, path: &str, said: Said) -> Option<Whose> {
        let key = (path.to_string(), said);
        if let Some(known) = self.known.borrow().get(&key) {
            return known.clone();
        }
        let root = self.root.as_ref()?;
        let of = match is_absolute(path) {
            true => self.of_a_machine(path, root),
            false => self.of_a_start(&parts(path), said, root),
        };
        self.known.borrow_mut().insert(key, of.clone());
        of
    }

    /// The files that a path can be of, once for each run that can have it.
    /// `None` if a runner starts, or is given, more than can be looked at.
    fn places(&self, path: &[&str], said: Said, root: &Path) -> Option<Vec<PathBuf>> {
        let lang = Language::from_path(Path::new(path.last()?));
        let mut out = Vec::new();
        for (at, s) in self.starts.iter().enumerate() {
            let of = s.by.map(languages).unwrap_or_default();
            if !of.is_empty() && lang.is_some_and(|l| !of.contains(&l)) {
                continue;
            }
            let dir = s.dir.as_ref()?;
            let mut found = BTreeSet::new();
            match (&s.from[..], s.by) {
                ([from], Some(By::Pytest)) => {
                    let said_so = !self.rootdirs.is_empty() && !self.rootdirs.contains(from);
                    let from: Vec<&PathBuf> = match said_so {
                        true => self.rootdirs.iter().collect(),
                        false => vec![from],
                    };
                    for from in from {
                        self.of_pytest((path, said), (at, dir, from), root, &mut found)?;
                    }
                }
                ([_, ..], Some(By::Unittest)) if said == Said::Module => {
                    found.extend(s.from.iter().filter_map(|d| lexical(d, path)));
                }
                _ => found.extend(lexical(dir, path)),
            }
            out.extend(found.into_iter().filter(|f| f.is_file()));
        }
        Some(out)
    }

    /// The same of one run of pytest in `dir`, with this `rootdir`.
    fn of_pytest(
        &self,
        (path, said): (&[&str], Said),
        (start, dir, from): (usize, &PathBuf, &PathBuf),
        root: &Path,
        found: &mut BTreeSet<PathBuf>,
    ) -> Option<()> {
        // `file` of a report is as it says.
        if said == Said::File {
            found.extend(lexical(from, path));
            return Some(());
        }
        // The console has the ids from where pytest starts. Those of a
        // `rootdir` that is known were put right, see `crate::observed`.
        let goes_up = path.first() == Some(&"..");
        let below = from.starts_with(root) && from != root;
        let beside = !from.starts_with(root) && !root.starts_with(from);
        let bases: &[&Path] = match said {
            Said::Module => &[from],
            _ if self.placed && below => &[root],
            _ if self.placed && beside && goes_up => &[root, dir],
            _ if self.placed && beside && from.join(path.join("/")).is_file() => return Some(()),
            _ => &[dir],
        };
        let mut away = self.away.borrow_mut();
        let given = away.entry((start, from.clone())).or_insert_with(|| {
            let given = self.starts[start].given.iter();
            let away = given.filter(|g| !g.starts_with(from) && g.is_dir());
            away.take(MAX_GIVEN + 1).cloned().collect()
        });
        for full in bases.iter().filter_map(|b| lexical(b, path)) {
            // What is not below the `rootdir` is written as if it were.
            if let Ok(id) = full.strip_prefix(from) {
                found.extend(given.iter().map(|g| g.join(id)));
            }
            found.insert(full);
        }
        (given.len() <= MAX_GIVEN).then_some(())
    }

    /// Whether the test of the project is among those that passed as `name`:
    /// more did than there are others which can have that name.
    pub fn passed_here(&self, doubt: &Doubt, name: &str, passed: usize) -> bool {
        let Some(others) = &doubt.others else {
            return false;
        };
        let can = others.iter().filter(|f| self.can_have(f, name));
        doubt.own.is_some() && passed > can.count()
    }

    /// Whether a file outside can have a test in a class or function `name`:
    /// it has that word, or takes over what it does not name.
    fn can_have(&self, file: &Path, name: &str) -> bool {
        let mut words = self.words.borrow_mut();
        let words = words.entry(file.to_path_buf()).or_insert_with(|| {
            let text = super::starts::read(file)?;
            let is_open = ["import *", "globals(", "setattr(", "exec("];
            let word = |c: char| !c.is_alphanumeric() && c != '_';
            let words = || text.split(word).map(String::from).collect();
            (!is_open.iter().any(|w| text.contains(w))).then(words)
        });
        words.as_ref().is_none_or(|w| w.contains(name))
    }

    fn is_own(&self, path: &[&str]) -> bool {
        let root = self.root.as_ref();
        root.is_some_and(|r| r.join(path.join("/")).is_file())
    }

    /// The longest end of a path that is a file of the project.
    fn longest_own(&self, path: &[&str]) -> usize {
        let from = (0..path.len()).find(|&n| self.is_own(&path[n..]));
        from.map_or(0, |n| path.len() - n)
    }

    /// What the longest end of a path is that leads to a file from the top of
    /// the repository, where that is longer than one of the project.
    fn in_repository(&self, path: &[&str], root: &Path) -> Option<Whose> {
        let own = self.longest_own(path);
        for n in 0..path.len() {
            for top in &self.tops {
                let file = top.join(path[n..].join("/"));
                if !file.is_file() {
                    continue;
                }
                return match file.strip_prefix(root) {
                    Ok(file) => (path.len() - n >= own).then(|| Whose::Own(slashed(file))),
                    Err(_) => (path.len() - n > own).then_some(Whose::Others),
                };
            }
        }
        None
    }

    fn of_a_machine(&self, path: &str, root: &Path) -> Option<Whose> {
        let file = Path::new(path);
        if let Ok(real) = crate::paths::canonicalize(file)
            && real.is_file()
        {
            if let Ok(file) = real.strip_prefix(root) {
                return Some(Whose::Own(slashed(file)));
            }
            // A copy of the project elsewhere on this machine is none of
            // another member.
            if self.tops.iter().any(|t| real.starts_with(t)) {
                return Some(Whose::Others);
            }
        }
        if file.starts_with(root) {
            return None;
        }
        // A drive would make it whole when it is joined to a directory.
        let of = parts(path);
        let drive = usize::from(path.as_bytes().get(1) == Some(&b':'));
        self.in_repository(&of[drive..], root)
    }

    fn of_a_start(&self, path: &[&str], said: Said, root: &Path) -> Option<Whose> {
        let is_id = !self.in_file && path.last().is_some_and(|f| f.ends_with(".py"));
        let goes_up = path.first() == Some(&"..");
        let all_known = self.starts.iter().all(|s| s.known);
        // pytest says that it is the project that it took these from.
        if self.at_root && is_id && !all_known && self.is_own(path) {
            return None;
        }
        let outside = self.starts.iter().any(|s| s.is_outside(root));
        if (outside || goes_up)
            && let Some(there) = self.places(path, said, root)
        {
            let (own, others): (Vec<PathBuf>, Vec<PathBuf>) =
                there.into_iter().partition(|f| f.starts_with(root));
            let own: BTreeSet<PathBuf> = own.into_iter().collect();
            let mut files = own.iter().filter_map(|f| f.strip_prefix(root).ok());
            let one = files.next().filter(|_| own.len() == 1).map(slashed);
            match (one, own.is_empty(), others.is_empty()) {
                (_, true, false) => return Some(Whose::Others),
                (Some(one), _, true) => return Some(Whose::Own(one)),
                (None, false, true) => return None,
                (own, false, false) => {
                    let others = Some(others);
                    return Some(Whose::Unclear(Doubt { own, others }));
                }
                // The `rootdir` is here, and this is in none of the places.
                _ if said == Said::Id && self.placed && !self.rootdirs.is_empty() && all_known => {
                    return Some(Whose::Unclear(Doubt::default()));
                }
                _ => {}
            }
        }
        if goes_up {
            let there = lexical(root, path).filter(|f| f.is_file())?;
            return (!there.starts_with(root)).then_some(Whose::Others);
        }
        if self.is_own(path) {
            let all = !self.starts.is_empty() && self.starts.iter().all(|s| s.is_outside(root));
            let other = all && self.is_beside(&path.join("/"));
            return other.then(|| Whose::Unclear(Doubt::default()));
        }
        // `tests/test_a.py` of a report can be `src/tests/test_a.py`.
        let end = format!("/{}", path.join("/"));
        if self.own.iter().any(|f| f.ends_with(&end)) {
            return None;
        }
        self.in_repository(path, root)
    }

    /// Whether a directory beside the project has a file of this path, too.
    pub fn is_beside(&self, file: &str) -> bool {
        let beside = self.beside.get_or_init(|| {
            let top = self.tops.iter().min_by_key(|t| t.as_os_str().len());
            let (Some(root), Some(top)) = (&self.root, top) else {
                return Vec::new();
            };
            let mut left = MAX_BESIDE;
            let mut out = Vec::new();
            let mut look = |dir: &Path, out: &mut Vec<PathBuf>| {
                for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    let skipped = name.starts_with('.')
                        || matches!(&*name, "node_modules" | "target" | "vendor");
                    let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                    if left == 0 || skipped || !is_dir || root.starts_with(e.path()) {
                        continue;
                    }
                    left -= 1;
                    out.push(e.path());
                }
            };
            for dir in root.ancestors().skip(1).take_while(|d| d.starts_with(top)) {
                look(dir, &mut out);
            }
            for dir in out.clone() {
                look(&dir, &mut out);
            }
            out
        });
        let path = Path::new(file);
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let mut with = self.beside_with.borrow_mut();
        let with = with.entry(dir.to_path_buf()).or_insert_with(|| {
            let of = beside.iter().map(|d| d.join(dir));
            of.filter(|d| d.is_dir()).collect()
        });
        with.iter().any(|d| d.join(name).is_file())
    }

    /// Whether the directories at the start of a path that leads to no file
    /// can be the project in another place, so that the rest is one of its
    /// files: they end in its name, or all paths of the run begin so and none
    /// of them is another directory of the repository.
    pub fn leads_here(&self, dropped: &[&str], absolute: bool) -> bool {
        let Some(root) = &self.root else { return true };
        let name = root.file_name().and_then(|n| n.to_str());
        let is_named = |of: &[&str]| of.last().is_some_and(|d| Some(*d) == name);
        if is_named(dropped) {
            return true;
        }
        // The first one of a whole path is where a container has it: `/app`.
        let is_other = |at: usize| {
            let dir = dropped[at..].join("/");
            self.tops.iter().any(|t| {
                let dir = t.join(&dir);
                dir.is_dir() && !root.starts_with(&dir)
            })
        };
        if (usize::from(absolute)..dropped.len()).any(is_other) {
            return false;
        }
        let begins = |p: &Vec<String>| p.iter().zip(dropped).all(|(a, b)| a == b);
        match absolute {
            // One of them says where the project is.
            true => !*self.is_told.get_or_init(|| {
                self.of_machine.iter().any(|p| {
                    let at = p.iter().rposition(|d| Some(d.as_str()) == name);
                    at.is_some_and(|at| {
                        let rest: Vec<&str> = p[at + 1..].iter().map(String::as_str).collect();
                        !rest.is_empty() && self.is_own(&rest)
                    })
                })
            }),
            false => self.reported.iter().filter(|p| p[0] != "..").all(begins),
        }
    }
}

/// The classes of these languages name a test wherever it is run from: only a
/// file of the same path in another member makes them unclear.
pub(super) fn has_whole_classes(lang: Option<Language>) -> bool {
    matches!(
        lang,
        Some(Language::Java | Language::Kotlin | Language::CSharp)
    )
}

/// Rust's paths are of a package, and Go's a directory: see `crates` and
/// `go_place`.
fn is_source(path: &str) -> bool {
    Language::from_path(Path::new(path)).is_some_and(|l| l != Language::Rust && l != Language::Go)
}

/// The crate that a `Cargo.toml` makes, as Cargo names its binary.
fn crate_of(dir: &Path) -> Option<String> {
    let text = super::starts::read(&dir.join("Cargo.toml"))?;
    let manifest: toml::Value = text.parse().ok()?;
    let name = |key: &str| manifest.get(key)?.get("name")?.as_str();
    name("lib")
        .or_else(|| name("package"))
        .map(|n| n.replace('-', "_"))
}

fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':')
}

fn path_parts(path: &str) -> Vec<String> {
    parts(path).into_iter().map(String::from).collect()
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `path` from `dir`, with each `..` taken away.
fn lexical(dir: &Path, path: &[&str]) -> Option<PathBuf> {
    let mut out = dir.to_path_buf();
    for p in path {
        match *p {
            ".." => out.pop().then_some(())?,
            p => out.push(p),
        }
    }
    Some(out)
}

/// The languages that a runner is for. Of [`By::Named`] and others nothing is
/// known.
pub(super) fn languages(by: By) -> &'static [Language] {
    use Language::*;
    match by {
        By::Pytest | By::Unittest => &[Python],
        By::Cargo | By::Nextest => &[Rust],
        By::Go => &[Go],
        By::Ruby | By::Rspec => &[Ruby],
        By::Surefire | By::Gradle => &[Java, Kotlin],
        By::Dotnet => &[CSharp],
        By::Tap | By::Jest | By::Vitest | By::Mocha => &[JavaScript, TypeScript, Tsx],
        By::Bun | By::Deno | By::Playwright => &[JavaScript, TypeScript, Tsx],
        _ => &[],
    }
}
