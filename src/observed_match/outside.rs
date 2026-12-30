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
//!   in one run than that one has other files ([`Outside::passed_here`]).
//! - **A path that leads nowhere** can still be the project's in another place
//!   (a container): what is dropped at its start has to lead to the project
//!   ([`Outside::leads_here`]).
//! - **A result without a path** (TAP, Minitest, unittest) credits nobody.
//!
//! Where a command starts its runners is read from the command, and from the
//! Makefiles, scripts and `package.json` that it runs. A program that is not
//! known says nothing, and takes nothing from what the others say; a runner
//! behind it starts anywhere. What a runner is given that is put together when
//! it runs is worked out as far as the command says it. The rest leaves a
//! remark ([`Outside::may_be_elsewhere`]), and makes a path unclear that is
//! there twice if the command names a place outside ([`Start::strays`]).

use super::made::Made;
use super::parts;
use super::starts::{MAX_BESIDE, Start, starts_of};
use crate::language::Language;
use crate::model::ObservedTests;
use crate::model::{TestCase, TestKind};
use crate::run_outcome::By;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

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

/// The files that a path can be of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Doubt {
    /// That of the project, if it is one.
    pub own: Option<String>,
    /// Those outside that each run has.
    others: Vec<Vec<PathBuf>>,
    /// These are all, and it runs none twice.
    sure: bool,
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

/// How many directories a run is given of which each path is looked for. With
/// more, all are unclear.
const MAX_GIVEN: usize = 64;

#[derive(Default)]
pub(super) struct Outside {
    /// The project, without links.
    root: Option<PathBuf>,
    /// The directories that a path can start in, beside those of the starts:
    /// the top of the repository, and what the project lies in.
    tops: Vec<PathBuf>,
    starts: Vec<Start>,
    /// What `make` can lead to, if it runs.
    made: Option<Made>,
    /// The `rootdir` of each run of pytest that says so, as far as it is here.
    rootdirs: BTreeSet<PathBuf>,
    /// The results are from a file that the runner wrote.
    in_file: bool,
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
    /// The text of those that say what each of their tests is called.
    texts: RefCell<HashMap<PathBuf, Option<String>>>,
    beside: OnceCell<Vec<PathBuf>>,
    /// Which of them have a directory of this path: few do, and a project has
    /// many files in each.
    beside_with: RefCell<HashMap<PathBuf, Vec<PathBuf>>>,
    /// What a run is given in the project that has none of its tests.
    inside: BTreeSet<PathBuf>,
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
        let mut formats = obs.formats.iter();
        out.in_file = formats.any(|f| crate::results_import::is_file_format(f));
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
        let command = command.unwrap_or_default();
        let (mut starts, makefiles) = starts_of(command, &root);
        let is_made = !makefiles.is_empty();
        let made = is_made.then(|| Made::new(command, &root, makefiles));
        for s in &mut starts {
            let away = s.given.iter();
            let away = away.filter(|g| !g.starts_with(&root) && g.is_dir());
            s.away = away.take(MAX_GIVEN + 1).cloned().collect();
        }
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
            made,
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

    fn look_inside(&mut self) {
        let Some(root) = &self.root else { return };
        let own = &self.own;
        let has_none = |given: &&PathBuf| {
            let Ok(path) = given.strip_prefix(root) else {
                return false;
            };
            let path = slashed(path);
            let below = format!("{path}/");
            let next = own.partition_point(|f| *f < below);
            let has_own = own.get(next).is_some_and(|f| f.starts_with(&below));
            !path.is_empty() && !has_own && own.binary_search(&path).is_err()
        };
        let given = self.starts.iter().flat_map(|s| &s.given);
        self.inside = given.filter(has_none).cloned().collect();
    }

    /// What the command gives a runner that has a test file named like `file`
    /// and that the project does not list, for git ignores it: `dist/test`. It
    /// can be built from `file`, or be an old copy: nothing here tells.
    pub fn copy_of(&self, file: &str) -> Option<String> {
        let root = self.root.as_ref()?;
        let at = file.match_indices('/').map(|(i, _)| i + 1);
        let ends: Vec<&str> = std::iter::once(0).chain(at).map(|i| &file[i..]).collect();
        let is_one = |g: &&PathBuf| {
            g.file_name().and_then(|n| n.to_str()) == ends.last().copied()
                || ends.iter().any(|end| g.join(end).is_file())
        };
        let found = self.inside.iter().take(MAX_GIVEN).find(is_one);
        let more = self.inside.iter().nth(MAX_GIVEN);
        Some(slashed(found.or(more)?.strip_prefix(root).ok()?))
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
        let beside = |d: &&PathBuf| !root.starts_with(d) && !d.starts_with(root);
        let dirs = self.starts.iter().filter(|s| s.runs(lang));
        let mut dirs = dirs.filter_map(|s| s.dir.as_ref()).filter(beside);
        let mut names = self.names.borrow_mut();
        let mut has = |d: &PathBuf| {
            let of = names.entry(d.clone()).or_insert_with(|| match lang {
                Language::Go => {
                    let all = crate::observed::go_modules(Some(d));
                    all.into_iter().map(|(name, _)| name).collect()
                }
                _ => crate_of(d).into_iter().collect(),
            });
            let below = |n: &String| name.strip_prefix(&**n).is_some_and(|r| r.starts_with('/'));
            of.iter().any(|n| n == name || below(n))
        };
        let is_there = dirs.any(&mut has);
        is_there.then(|| Whose::Unclear(Doubt::default()))
    }

    /// Whether a runner of `lang` starts in a place that cannot be told, or
    /// may be started by what is not read, and none is known to start here.
    fn is_unsure(&self, lang: Language) -> bool {
        let Some(root) = &self.root else { return false };
        let mut of = self.starts.iter().filter(|s| s.runs(lang));
        if of.clone().any(|s| s.dir.is_none()) {
            return true;
        }
        let is_here = of.clone().any(|s| s.known && !s.is_outside(root));
        let any = self.starts.iter().any(|s| s.by.is_none());
        !is_here && (any || of.any(|s| !s.known && !s.open))
    }

    /// Whether what is said of `test` can be of one in a directory beside the
    /// project, for all that the command says.
    pub fn may_be_beside(&self, test: &TestCase, lang: Language) -> bool {
        // The header of pytest says where all of them were made.
        let is_told = self.placed && !self.in_file && !self.rootdirs.is_empty();
        !matches!(lang, Language::Rust | Language::Go)
            && match self.is_unsure(lang) {
                true => self.is_beside(&test.file),
                false => !(is_told && lang == Language::Python) && self.is_made(test, lang),
            }
    }

    /// Whether `make` can lead to a directory beside the project that has such
    /// a test in a file of that path.
    fn is_made(&self, test: &TestCase, lang: Language) -> bool {
        let (Some(root), Some(made)) = (&self.root, &self.made) else {
            return false;
        };
        let is_one = |f: &PathBuf| {
            let way = root.ancestors().find_map(|a| f.strip_prefix(a).ok());
            let first = way.and_then(|w| w.components().next());
            first.is_none_or(|n| made.can_lead_to(&n.as_os_str().to_string_lossy()))
        };
        let twins = self.twins(&test.file);
        { twins.iter() }.any(|f| is_one(f) && self.has_like(f, test, lang))
    }

    /// Whether a file outside has a test that is called like `test`, or can
    /// have one for all that is seen.
    fn has_like(&self, file: &Path, test: &TestCase, lang: Language) -> bool {
        /// Titles that are made, and tests that are written elsewhere.
        static MADE: LazyLock<regex::Regex> = LazyLock::new(|| {
            let made = [
                r#"\$\{|#\{|\.each\b|\\['"`ux]|['"`]\s*\+|\+\s*['"`]"#,
                r#"\b(?:test|it|describe|context|suite)(?:\.\w+)*\(\s*[^'"`\s)]"#,
                r#"['"](?:\./|[^'"\s]*(?:/tests?/|spec|shared|common|helper|suite|contract))[^'"]*['"]"#,
                r"\b(?:extends|include|include_examples|it_behaves_like|require_relative|define_method|eval)\b",
                r"(?i)displayname|TestFactory|\bclass\s+\w+(?:\([^)]*\))?\s*:",
            ];
            regex::Regex::new(&made.join("|")).expect("a valid pattern")
        });
        if lang == Language::Python {
            // A class can have it from another one.
            let class = test.scope.last().into_iter();
            let last = |n: &str| n.rsplit(['.', ':']).next().map(String::from);
            let mut names = last(&test.name).into_iter().chain(class.cloned());
            return names.any(|n| self.can_have(file, &n));
        }
        // Rails calls `test "refund it"` `test_refund_it`.
        let plain = |s: &str| s.replace(' ', "_");
        let is_in = |t: &String, n: &str| t.contains(plain(n).trim_start_matches("test_"));
        let mut texts = self.texts.borrow_mut();
        let text = texts.entry(file.to_path_buf()).or_insert_with(|| {
            let text = super::starts::read(file);
            text.filter(|t| !MADE.is_match(t)).map(|t| plain(&t))
        });
        let mut names = { std::iter::once(&test.name) }
            .chain(&test.titles)
            .chain(&test.reported_as);
        test.kind == TestKind::Parameterised
            || text
                .as_ref()
                .is_none_or(|t| names.any(|n| n.contains("${") || is_in(t, n)))
    }

    /// Whether a runner of `lang` is given what is put together when it runs,
    /// and a directory beside the project has a test like `name` in such a
    /// file, too. Cargo and Go name the crate or package.
    pub fn may_be_elsewhere(&self, file: &str, name: &str, lang: Language) -> bool {
        let name = name.rsplit(['.', ':']).next().unwrap_or(name);
        let has = |f: &PathBuf| lang != Language::Python || self.can_have(f, name);
        !matches!(lang, Language::Rust | Language::Go)
            && self.starts.iter().any(|s| s.open && s.runs(lang))
            && self.twins(file).iter().any(has)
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

    /// The same, or else the file of the project with the longest end of it.
    pub fn own_or_like(&self, path: &str) -> Option<String> {
        self.own(path).or_else(|| {
            let of = parts(path);
            let n = self.longest_own(&of);
            (n > 0).then(|| of[of.len() - n..].join("/"))
        })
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

    /// The files that a path can be of, for each run that is known, and
    /// whether these are all.
    fn places(&self, path: &[&str], said: Said) -> (Vec<Vec<PathBuf>>, bool) {
        let lang = path.last().and_then(|f| Language::from_path(Path::new(f)));
        let (mut out, mut all) = (Vec::new(), true);
        for s in &self.starts {
            let of = s.by.map(languages).unwrap_or_default();
            let is_other = !of.is_empty() && lang.is_some_and(|l| !of.contains(&l));
            if is_other || !(s.known || s.sure || s.strays) {
                continue;
            }
            if s.open {
                out.push(self.twins(&path.join("/")));
                continue;
            }
            let Some(dir) = &s.dir else { continue };
            let mut found = BTreeSet::new();
            match (&s.from[..], s.by) {
                ([from], Some(By::Pytest)) => {
                    let said_so = !self.rootdirs.is_empty() && !self.rootdirs.contains(from);
                    let from: Vec<&PathBuf> = match said_so {
                        true => self.rootdirs.iter().collect(),
                        false => vec![from],
                    };
                    for from in from {
                        all &= self.of_pytest((path, said), (s, dir, from), &mut found);
                    }
                }
                ([_, ..], Some(By::Unittest)) if said == Said::Module => {
                    found.extend(s.from.iter().filter_map(|d| lexical(d, path)));
                }
                _ => found.extend(lexical(dir, path)),
            }
            out.push(found.into_iter().filter(|f| f.is_file()).collect());
        }
        (out, all)
    }

    /// The same of one run of pytest in `dir`, with this `rootdir`: `false`
    /// if it is given more than can be looked at.
    fn of_pytest(
        &self,
        (path, said): (&[&str], Said),
        (s, dir, from): (&Start, &PathBuf, &PathBuf),
        found: &mut BTreeSet<PathBuf>,
    ) -> bool {
        let Some(root) = self.root.as_deref() else {
            return false;
        };
        // `file` of a report is as it says.
        if said == Said::File {
            found.extend(lexical(from, path));
            return true;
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
            _ if self.placed && beside && from.join(path.join("/")).is_file() => return true,
            _ => &[dir],
        };
        for full in bases.iter().filter_map(|b| lexical(b, path)) {
            // What is not below the `rootdir` is written as if it were.
            if let Ok(id) = full.strip_prefix(from) {
                let own = s.given.iter().filter(|g| beside && g.starts_with(root));
                let given = own.take(MAX_GIVEN).chain(&s.away);
                found.extend(given.map(|g| g.join(id)));
            }
            found.insert(full);
        }
        s.away.len() <= MAX_GIVEN
    }

    /// Whether the test of the project is among those that passed as `name` in
    /// one run: more did than that has others which can have that name.
    pub fn passed_here(&self, doubt: &Doubt, name: &str, passed: usize) -> bool {
        let can = |of: &Vec<PathBuf>| of.iter().filter(|f| self.can_have(f, name)).count();
        let is_more = |n: usize| n == 0 || doubt.sure && passed > n;
        doubt.own.is_some() && doubt.others.iter().all(|of| is_more(can(of)))
    }

    /// Whether a file outside can have a test in a class or function `name`:
    /// it has that word, or takes over what it does not name.
    fn can_have(&self, file: &Path, name: &str) -> bool {
        let mut words = self.words.borrow_mut();
        let words = words.entry(file.to_path_buf()).or_insert_with(|| {
            let text = super::starts::read(file)?;
            let is_open = [
                "import *", "globals(", "locals(", "vars(", "__dict__", "setattr(", "exec(",
            ];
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
        let is_id = said == Said::Id;
        let goes_up = path.first() == Some(&"..");
        let all_known = self.starts.iter().all(|s| s.known);
        let runs = |s: &Start| s.strays || s.is_outside(root);
        if goes_up || self.starts.iter().any(runs) {
            let (mut others, all) = self.places(path, said);
            let mut own = BTreeSet::new();
            for of in &mut others {
                own.extend(of.extract_if(.., |f| f.starts_with(root)));
            }
            let mut files = own.iter().filter_map(|f| f.strip_prefix(root).ok());
            let one = files.next().filter(|_| own.len() == 1).map(slashed);
            let strays = self.starts.iter().any(|s| s.strays);
            let one = one.or((strays && self.is_own(path)).then(|| path.join("/")));
            let has_others = others.iter().any(|of| !of.is_empty());
            let sure = !self.starts.iter().any(|s| s.repeats || s.strays);
            // What is not known can run that of the project.
            let is_one = !own.is_empty() || !all_known && self.is_own(path);
            // The `rootdir` is here, and this is in none of the places.
            let is_lost = self.placed && !self.rootdirs.is_empty() && all_known;
            if !all || has_others && is_one || !has_others && own.is_empty() && is_id && is_lost {
                // Without all of them nothing can be counted.
                let own = one.filter(|_| all && has_others);
                return Some(Whose::Unclear(Doubt { own, others, sure }));
            }
            if has_others {
                return Some(Whose::Others);
            }
            if !own.is_empty() {
                return one.map(Whose::Own);
            }
        }
        if goes_up {
            // A directory of a run that was removed since.
            let gone = |f: &Path| {
                self.rootdirs
                    .iter()
                    .any(|d| f.starts_with(d) && !d.exists())
            };
            let there = lexical(root, path).filter(|f| f.is_file() || gone(f))?;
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
        !self.twins(file).is_empty()
    }

    /// Those files.
    fn twins(&self, file: &str) -> Vec<PathBuf> {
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
            return Vec::new();
        };
        let mut with = self.beside_with.borrow_mut();
        let with = with.entry(dir.to_path_buf()).or_insert_with(|| {
            let of = beside.iter().map(|d| d.join(dir));
            of.filter(|d| d.is_dir()).collect()
        });
        let files = with.iter().map(|d| d.join(name));
        files.filter(|f| f.is_file()).collect()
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
