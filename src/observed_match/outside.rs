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
//! - **A path that leads nowhere** can still be the project's in another place
//!   (a container): what is dropped at its start has to lead to the project
//!   ([`Outside::leads_here`]).
//! - **A result without a path** (TAP, Minitest, unittest) credits nobody.
//!
//! Where a command starts its runners is read from the command, and from the
//! Makefiles, scripts and `package.json` that it runs. What cannot be read
//! says nothing, and then the results are taken as before.

use super::parts;
use crate::language::Language;
use crate::listing::{Call, directory, in_shell, name_of, script_call, setting, unwrapped};
use crate::model::ObservedTests;
use crate::run_outcome::{By, tests_of};
use crate::shell::{Chain, Command, Word, commands};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

/// A runner that a command starts, or a program that can start one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Start {
    /// The directory it starts in, `None` if that cannot be told.
    dir: Option<PathBuf>,
    /// It is a runner that is known, and not a program that may start any.
    known: bool,
    by: Option<By>,
    /// The files and directories that it is given, as far as they are there.
    given: Vec<PathBuf>,
}

/// Whose a result is, where that is certain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Whose {
    /// Of this file of the project.
    Own(String),
    /// Of a file outside of it.
    Others,
    /// A file of the project has this path, and one outside of it.
    Unclear,
    /// It names no file, and the runner starts outside of the project.
    Nameless,
}

#[derive(Default)]
pub(super) struct Outside {
    /// The project, without links.
    root: Option<PathBuf>,
    /// The directories that a path can start in, beside those of the starts:
    /// the top of the repository, and what the project lies in.
    tops: Vec<PathBuf>,
    starts: Vec<Start>,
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
    known: RefCell<HashMap<String, Option<Whose>>>,
    beside: OnceCell<Vec<PathBuf>>,
    /// A path from the root of a machine has the project's name before one of
    /// its files.
    is_told: OnceCell<bool>,
}

/// How deep commands call each other, and how many texts are read.
const MAX_CALLS: usize = 8;
const MAX_TEXTS: usize = 60;
const MAX_FILE: u64 = 512 * 1024;
/// How many directories beside the project are looked at.
const MAX_BESIDE: usize = 2000;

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
        out.own = own.map(String::from).collect();
        out.own.sort();
        out.own.dedup();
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
        let mut walk = Walk {
            texts: 0,
            starts: Vec::new(),
        };
        if let Some(command) = command {
            walk.text(command, false, Some(root.clone()), 0);
        }
        let starts = walk.starts;
        let git = root.ancestors().find(|d| d.join(".git").exists());
        let above = root.parent().map(Path::to_path_buf);
        let leaves = starts.iter().any(|s| s.is_outside(&root));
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
            return self.of_path(file).filter(|_| is_source(file));
        }
        let script = within.iter().chain(suites).find(|w| super::is_js_file(w));
        if let Some(script) = script {
            return self.of_path(script);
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
            let of = self.of_path(&path);
            if of.is_some() || self.is_own(&parts(&path)) {
                return Some(of);
            }
        }
        None
    }

    /// The file of the project that a path is, if that is certain.
    pub fn own(&self, path: &str) -> Option<String> {
        match self.of_path(path) {
            Some(Whose::Own(file)) => Some(file),
            _ => None,
        }
    }

    fn of_path(&self, path: &str) -> Option<Whose> {
        if let Some(known) = self.known.borrow().get(path) {
            return known.clone();
        }
        let root = self.root.as_ref()?;
        let of = match is_absolute(path) {
            true => self.of_a_machine(path, root),
            false => self.of_a_start(&parts(path), root),
        };
        self.known.borrow_mut().insert(path.to_string(), of.clone());
        of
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
        if file.starts_with(root) {
            return None;
        }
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
        self.in_repository(&parts(path), root)
    }

    fn of_a_start(&self, path: &[&str], root: &Path) -> Option<Whose> {
        let is_id = !self.in_file && path.last().is_some_and(|f| f.ends_with(".py"));
        let goes_up = path.first() == Some(&"..");
        let all_known = self.starts.iter().all(|s| s.known);
        // pytest says that it is the project that it took these from.
        if self.at_root && is_id && !all_known && self.is_own(path) {
            return None;
        }
        let dirs: Option<BTreeSet<&PathBuf>> = self.starts.iter().map(|s| s.dir.as_ref()).collect();
        let outside = self.starts.iter().any(|s| s.is_outside(root));
        if (outside || goes_up)
            && let Some(dirs) = dirs
        {
            let there = dirs.iter().filter_map(|d| lexical(d, path));
            let there = there.filter(|f| f.is_file());
            let (own, others): (Vec<PathBuf>, Vec<PathBuf>) =
                there.partition(|f| f.starts_with(root));
            match (&own[..], others.is_empty()) {
                ([], false) => return Some(Whose::Others),
                ([one], true) => {
                    let file = one.strip_prefix(root).ok()?;
                    return Some(Whose::Own(slashed(file)));
                }
                ([], true) => {}
                (_, true) => return None,
                // Where pytest starts elsewhere, its `rootdir` has told so.
                _ if is_id && self.placed => return None,
                _ => return Some(Whose::Unclear),
            }
        }
        if goes_up {
            let there = lexical(root, path).filter(|f| f.is_file())?;
            return (!there.starts_with(root)).then_some(Whose::Others);
        }
        if self.is_own(path) {
            let all = !self.starts.is_empty() && self.starts.iter().all(|s| s.is_outside(root));
            let other = all && self.is_beside(&path.join("/"));
            return other.then_some(Whose::Unclear);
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
        beside.iter().any(|d| d.join(file).is_file())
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

impl Start {
    /// Whether it has tests outside of `root`, going by what it is given.
    fn is_outside(&self, root: &Path) -> bool {
        match self.given.is_empty() {
            true => self.dir.as_ref().is_some_and(|d| !d.starts_with(root)),
            false => self.given.iter().any(|g| !g.starts_with(root)),
        }
    }
}

struct Walk {
    texts: usize,
    starts: Vec<Start>,
}

type Dir = Option<PathBuf>;

/// Programs that run no test, and get or look at something.
const NO_TESTS: &[&str] = &[
    "git", "pip", "pip3", "apt", "apt-get", "apk", "ls", "find", "sed", "awk", "which", "command",
    "env", "trap", "unset", "local", "readonly", "return", "shift", "source", ".", "[[", "diff",
    "chmod", "chown", "ln", "tar", "curl", "wget", "wait", "kill", "umask", "ulimit", "pwd",
    "false", "dirname", "basename", "sort", "wc", "xmllint", "eslint", "ruff", "black", "mypy",
];

impl Walk {
    fn unknown(&mut self) {
        self.starts.push(Start {
            dir: None,
            known: false,
            by: None,
            given: Vec::new(),
        });
    }

    fn text(&mut self, text: &str, is_bash: bool, here: Dir, depth: usize) {
        self.texts += 1;
        if depth > MAX_CALLS || self.texts > MAX_TEXTS {
            return self.unknown();
        }
        match commands(text, is_bash) {
            Ok((list, lost)) => {
                self.list(&list, here, depth);
                if lost.is_some() {
                    self.unknown();
                }
            }
            Err(_) => self.unknown(),
        }
    }

    /// The directory after these commands.
    fn list(&mut self, list: &[Chain], mut here: Dir, depth: usize) -> Dir {
        for chain in list {
            let start = here.clone();
            // `[ -d ../b ] && cd ../b; pytest`: it is there or not.
            let mut by_chance = chain.way.is_some() || chain.beside;
            for (i, pipe) in chain.pipes.iter().enumerate() {
                let before = here.clone();
                for command in &pipe.commands {
                    match command {
                        Command::Simple(words) => self.simple(words, &mut here, depth),
                        Command::Block(block) => {
                            let after = self.list(&block.list, here.clone(), depth);
                            if !block.own_shell {
                                here = after;
                            }
                        }
                    }
                }
                if here != before {
                    by_chance |= pipe.or || pipe.commands.len() > 1;
                    by_chance |= chain.pipes[..i].iter().any(|p| !is_sure(p));
                }
            }
            if by_chance && here != start {
                here = None;
            }
        }
        here
    }

    fn simple(&mut self, all: &[Word], here: &mut Dir, depth: usize) {
        let words: Vec<Word> = all.iter().filter(|w| !w.redirects).cloned().collect();
        let sets = words.iter().take_while(|w| setting(w).is_some()).count();
        let own = &words[sets..];
        match own.first().map(|w| w.text.as_str()) {
            None => return,
            Some("cd" | "pushd") => {
                let to = own.iter().skip(1).find(|w| w.text != "--");
                *here = to.and_then(|to| go(here.as_ref()?, to));
                return;
            }
            Some("popd") => {
                *here = None;
                return;
            }
            _ => {}
        }
        let bare = unwrapped(&words);
        let Some(first) = bare.first() else { return };
        let mut at = here.clone();
        if let Some(dir) = directory(&words[..words.len() - bare.len()]) {
            at = at.and_then(|h| go(&h, &Word::new(dir)));
        }
        let name = name_of(&first.text);
        if first.expands {
            return self.unknown();
        }
        if let Some((script, _)) = in_shell(bare) {
            return match script {
                Some(script) => self.text(&script, name == "bash", at, depth + 1),
                None => {
                    let file = bare[1..].iter().find(|w| !w.text.starts_with(['-', '+']));
                    match file {
                        Some(file) => self.script(file, at, depth),
                        None => self.other(at),
                    }
                }
            };
        }
        if matches!(name, "make" | "gmake") {
            return self.make(&bare[1..], at, depth);
        }
        if let Some(Call::One { name, dir, .. }) = script_call(bare) {
            if let Some(dir) = dir {
                at = at.and_then(|h| go(&h, &Word::new(&dir)));
            }
            if self.package(&name, &at, depth) {
                return;
            }
            if tests_of(bare).is_none() {
                return self.other(at);
            }
        }
        if let Some(by) = tests_of(bare) {
            let (dir, given) = self.given(by, bare, at);
            return self.starts.push(Start {
                known: dir.is_some(),
                by: Some(by),
                dir,
                given,
            });
        }
        if crate::listing::QUIET.contains(&name) || NO_TESTS.contains(&name) {
            return;
        }
        // It can install something, and run nothing.
        let next = bare.get(1).map_or("", |w| w.text.as_str());
        if matches!(next, "install" | "ci" | "i" | "add" | "sync" | "build") {
            return;
        }
        if first.text.contains('/') && !is_plain_program(&first.text) {
            return self.script(first, at, depth);
        }
        self.other(at);
    }

    /// Something that may start a runner where it is.
    fn other(&mut self, dir: Dir) {
        self.starts.push(Start {
            dir,
            known: false,
            by: None,
            given: Vec::new(),
        });
    }

    /// A script that a shell runs.
    fn script(&mut self, file: &Word, here: Dir, depth: usize) {
        let path = here.as_ref().map(|h| h.join(&file.text));
        let text = path.as_ref().and_then(|p| read(p));
        let is_shell = |t: &String| {
            let first = t.lines().next().unwrap_or_default();
            !first.starts_with("#!") && file.text.ends_with("sh") || {
                let program = first.rsplit(['/', ' ']).next().unwrap_or_default();
                first.starts_with("#!") && matches!(program, "sh" | "bash" | "dash" | "zsh")
            }
        };
        let Some(text) = text.filter(is_shell) else {
            return self.other(here);
        };
        // `cd "$(dirname "$0")/.."` goes to a place that is known.
        let own = path.as_ref().and_then(|p| p.parent());
        let own = own.map_or(String::new(), |d| d.to_string_lossy().into_owned());
        let mut text = text;
        for itself in [
            "$(dirname \"$0\")",
            "$(dirname $0)",
            "$(dirname -- \"$0\")",
            "$(dirname \"${BASH_SOURCE[0]}\")",
            "$(dirname -- \"${BASH_SOURCE[0]}\")",
            "${0%/*}",
        ] {
            text = text.replace(itself, &own);
        }
        self.text(&text, true, here, depth + 1);
    }

    /// Whether the package of `here` has the script `name`, which is followed.
    fn package(&mut self, name: &str, here: &Dir, depth: usize) -> bool {
        let Some(here) = here else { return false };
        let is_there = |d: &&Path| d.join("package.json").is_file();
        let Some(dir) = here.ancestors().find(is_there) else {
            return false;
        };
        let text = read(&dir.join("package.json"));
        let package: Option<serde_json::Value> = text.and_then(|t| serde_json::from_str(&t).ok());
        let script = package
            .as_ref()
            .and_then(|p| p.get("scripts")?.get(name)?.as_str());
        let Some(script) = script else { return false };
        self.text(script, false, Some(dir.to_path_buf()), depth + 1);
        true
    }

    /// The recipes of what `make` is to make.
    fn make(&mut self, words: &[Word], here: Dir, depth: usize) {
        let (mut here, mut file, mut goals) = (here, None, Vec::new());
        let mut vars = BTreeMap::new();
        let mut words = words.iter();
        while let Some(w) = words.next() {
            let value = |short: &str, long: &str| {
                let attached = w.text.strip_prefix(short).filter(|v| !v.is_empty());
                let long = w.text.strip_prefix(long).and_then(|v| v.strip_prefix('='));
                long.or(attached.filter(|_| !w.text.starts_with("--")))
                    .map(Word::new)
            };
            if matches!(w.text.as_str(), "-C" | "--directory") {
                here = words.next().and_then(|to| go(here.as_ref()?, to));
            } else if let Some(to) = value("-C", "--directory") {
                here = here.and_then(|h| go(&h, &to));
            } else if matches!(w.text.as_str(), "-f" | "--file" | "--makefile") {
                file = words.next().map(|w| w.text.clone());
            } else if let Some(of) = value("-f", "--file") {
                file = Some(of.text);
            } else if matches!(w.text.as_str(), "-n" | "--dry-run" | "--just-print") {
                return;
            } else if let Some((name, value)) = setting(w) {
                vars.insert(name.to_string(), value.to_string());
            } else if !w.text.starts_with('-') {
                goals.push(w.text.clone());
            }
        }
        let Some(dir) = here else {
            return self.unknown();
        };
        let names = ["GNUmakefile", "makefile", "Makefile"];
        let text = match file {
            Some(file) => read(&dir.join(file)),
            None => names.iter().find_map(|n| read(&dir.join(n))),
        };
        let recipes = text.and_then(|t| Makefile::read(&t, vars).recipes(&goals));
        let Some(recipes) = recipes else {
            return self.other(Some(dir));
        };
        for line in recipes {
            self.text(&line, false, Some(dir.clone()), depth + 1);
        }
    }

    /// The directory that a runner starts in, and which of its words are files
    /// or directories. `None` where a word could be any.
    fn given(&self, by: By, words: &[Word], here: Dir) -> (Dir, Vec<PathBuf>) {
        /// What stands behind these is no test.
        const VALUES: &[&str] = &[
            "-c",
            "-k",
            "-m",
            "-o",
            "-p",
            "-t",
            "-n",
            "-r",
            "-I",
            "-e",
            "-W",
            "-X",
            "-u",
            "-g",
            "--config",
            "--import",
            "--require",
            "--loader",
            "--junitxml",
            "--ignore",
            "--deselect",
            "--basetemp",
            "--reporter",
            "--test-reporter",
            "--test-reporter-destination",
            "--outputFile",
            "--out",
            "--format",
            "--package",
            "--testNamePattern",
            "--test-name-pattern",
            "--grep",
            "--top-level-directory",
            "--pattern",
            "--timeout",
            "--workers",
            "--maxWorkers",
            "--project",
            "--manifest-path",
        ];
        const MOVES: &[&str] = &["--root", "--rootDir", "--dir", "--cwd"];
        let Some(mut dir) = here else {
            return (None, Vec::new());
        };
        // Their words are names of packages and tasks.
        if matches!(
            by,
            By::Cargo | By::Nextest | By::Go | By::Surefire | By::Gradle
        ) {
            return (Some(dir), Vec::new());
        }
        let mut given = Vec::new();
        let mut i = usize::from(!words[0].text.ends_with(".py") && !words[0].text.ends_with(".rb"));
        while i < words.len() {
            let w = &words[i];
            i += 1;
            let (flag, value) = match w.text.split_once('=') {
                Some((flag, value)) => (flag, Some(Word::new(value))),
                None => (w.text.as_str(), None),
            };
            if MOVES.contains(&flag) {
                let to = value.or_else(|| words.get(i).cloned());
                let Some(to) = to.and_then(|to| go(&dir, &to)) else {
                    return (None, Vec::new());
                };
                dir = to;
                i += 1;
            } else if VALUES.contains(&flag) {
                i += usize::from(value.is_none());
            } else if w.expands && !w.text.starts_with('-') {
                return (None, Vec::new());
            } else if !w.text.starts_with('-') {
                given.extend(file_or_dir(&dir, &w.text, by));
            }
        }
        (Some(dir), given)
    }
}

/// `cd` and what always goes on: what stands before a `cd` says nothing of
/// whether it is reached.
fn is_sure(pipe: &crate::shell::Pipe) -> bool {
    pipe.commands.iter().all(|c| match c {
        Command::Simple(words) => {
            let first = words.first().map_or("", |w| w.text.as_str());
            first == "cd" || !matches!(first, "[" | "[[" | "test" | "grep" | "command" | "which")
        }
        Command::Block(_) => false,
    })
}

/// A program that is installed: `/usr/bin/tool`, `.venv/bin/tool`.
fn is_plain_program(word: &str) -> bool {
    word.starts_with("/usr/") || word.starts_with("/bin/") || word.contains("/bin/")
}

fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// The directory that `cd to` leads to.
fn go(here: &Path, to: &Word) -> Dir {
    if to.expands || to.text.is_empty() || to.text.starts_with('-') {
        return None;
    }
    if to.text.contains(['$', '~', '*', '?', '`']) {
        return None;
    }
    let dir = crate::paths::canonicalize(here.join(&to.text)).ok()?;
    dir.is_dir().then_some(dir)
}

/// What a word names below `dir`: a file, a directory, the one that a pattern
/// begins with, or a Python module.
fn file_or_dir(dir: &Path, word: &str, by: By) -> Option<PathBuf> {
    let word = word.split("::").next().unwrap_or(word);
    let is_pattern = |c: Component<'_>| {
        let part = c.as_os_str().to_string_lossy();
        part.contains(['*', '?', '[', '{'])
    };
    let whole = Path::new(word);
    let plain: PathBuf = whole.components().take_while(|c| !is_pattern(*c)).collect();
    if plain.as_os_str().is_empty() {
        return None;
    }
    let real = |p: PathBuf| crate::paths::canonicalize(p).ok();
    if let Some(found) = real(dir.join(&plain)) {
        // `tests:12` of RSpec has a line behind it.
        return Some(found);
    }
    if by == By::Unittest && !word.contains('/') && word.contains('.') {
        let of: Vec<&str> = word.split('.').collect();
        return (1..=of.len()).rev().find_map(|n| {
            let path = of[..n].join("/");
            real(dir.join(format!("{path}.py"))).or_else(|| real(dir.join(path)))
        });
    }
    let (file, line) = word.rsplit_once(':')?;
    line.parse::<usize>().ok()?;
    real(dir.join(file))
}

/// The rules of a Makefile, as far as they are plain.
struct Makefile {
    vars: BTreeMap<String, String>,
    /// What each is made of, and its recipe.
    rules: BTreeMap<String, (Vec<String>, Vec<String>)>,
    first: Option<String>,
}

impl Makefile {
    /// `set` are the variables that the command sets.
    fn read(text: &str, set: BTreeMap<String, String>) -> Self {
        let text = text.replace("\\\r\n", " ").replace("\\\n", " ");
        let mut out = Self {
            vars: set.clone(),
            rules: BTreeMap::new(),
            first: None,
        };
        let mut open: Vec<String> = Vec::new();
        for line in text.lines() {
            if let Some(recipe) = line.strip_prefix('\t') {
                for t in &open {
                    let of = out.rules.entry(t.clone()).or_default();
                    of.1.push(recipe.trim().to_string());
                }
                continue;
            }
            let line = line.split(" #").next().unwrap_or(line).trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            open.clear();
            let plain = |s: &str| {
                let s = s.trim().trim_end_matches([':', '?', '+', '!']).trim();
                (!s.is_empty() && !s.contains([' ', ':', '\t'])).then(|| s.to_string())
            };
            if let Some((name, value)) = line.split_once('=')
                && let Some(name) = plain(name.trim_start_matches("export "))
            {
                if !set.contains_key(&name) {
                    out.vars.insert(name, value.trim().to_string());
                }
                continue;
            }
            let Some((targets, rest)) = line.split_once(':') else {
                continue;
            };
            let rest = rest.trim_start_matches(':');
            let (needs, recipe) = rest.split_once(';').unwrap_or((rest, ""));
            for t in out.put_in(targets, "").split_whitespace() {
                if out.first.is_none() && !t.starts_with('.') {
                    out.first = Some(t.to_string());
                }
                let needs = out.put_in(needs, t);
                let needs = needs.split_whitespace().filter(|n| *n != "|");
                let needs: Vec<String> = needs.map(String::from).collect();
                let of = out.rules.entry(t.to_string()).or_default();
                of.0.extend(needs);
                of.1.extend((!recipe.trim().is_empty()).then(|| recipe.trim().to_string()));
                open.push(t.to_string());
            }
        }
        out
    }

    /// With the variables that it sets in their places. `$$` is a `$` of the
    /// shell.
    fn put_in(&self, text: &str, target: &str) -> String {
        let mut text = text.replace("$(MAKE)", "make").replace("${MAKE}", "make");
        text = text.replace("$@", target);
        for _ in 0..5 {
            for (name, value) in &self.vars {
                if text.contains('$') {
                    text = text.replace(&format!("$({name})"), value);
                    text = text.replace(&format!("${{{name}}}"), value);
                }
            }
        }
        text.replace("$$", "$")
    }

    /// The lines that are run for these goals, `None` if one is not there.
    fn recipes(&self, goals: &[String]) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let mut done = BTreeSet::new();
        let first = self.first.clone().into_iter().collect::<Vec<_>>();
        let goals = if goals.is_empty() { &first } else { goals };
        for goal in goals {
            self.rules.get(goal)?;
            self.add(goal, &mut done, &mut out);
        }
        (!goals.is_empty()).then_some(out)
    }

    fn add(&self, goal: &str, done: &mut BTreeSet<String>, out: &mut Vec<String>) {
        let Some((needs, recipe)) = self.rules.get(goal) else {
            return;
        };
        if done.len() > 200 || !done.insert(goal.to_string()) {
            return;
        }
        for n in needs {
            self.add(n, done, out);
        }
        for line in recipe {
            let line = line.trim_start_matches(['@', '-', '+', ' ']);
            out.push(self.put_in(line, goal));
        }
    }
}
