//! The project's source files, and which of them a result names.

use super::classes::dotted;
use super::outside::Outside;
use super::parts;
use super::paths::{Meant, Paths, Starts, starts_of};
use crate::language::Language;
use crate::model::ResultHints;
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

/// A configuration of Vitest, which can put the root of all paths elsewhere.
fn is_vite_config(name: &str) -> bool {
    ["vitest.config.", "vite.config.", "vitest.workspace."]
        .iter()
        .any(|start| name.starts_with(start))
}

/// Whether it names a root: `root: "svc"`, `{ root }`.
fn moves_root(text: &str) -> bool {
    text.match_indices("root").any(|(at, word)| {
        let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '-' | '/');
        let after = text[at + word.len()..].trim_start_matches(['"', '\'']);
        !text[..at].ends_with(is_word) && after.trim_start().starts_with([':', ',', '}'])
    })
}

/// Read when a result asks for them.
#[derive(Default)]
pub(super) struct Files<'a> {
    root: Option<&'a Path>,
    command: String,
    hints: Option<&'a ResultHints>,
    outside: Rc<Outside>,
    /// The files of the tests in the list.
    own: BTreeSet<&'a str>,
    /// The paths and Python modules that the results of the run name.
    reported: BTreeSet<String>,
    modules: BTreeSet<String>,
    read: OnceCell<Read>,
}

struct Read {
    all: Vec<String>,
    numbers: HashMap<String, usize>,
    paths: Paths,
    /// The Python modules by their dotted names, and the file of each.
    modules: Paths,
    python: Vec<usize>,
    /// What the runs say of each path that they report.
    settled: HashMap<String, usize>,
}

/// What is left of a whole path below `root`. On Windows a runner can write
/// `c:/x` for `C:\x`.
fn without_root<'p>(path: &'p str, root: &str) -> Option<&'p str> {
    let is_sep = |b: u8| b == b'/' || b == b'\\';
    let same = |a: u8, b: u8| {
        a == b || cfg!(windows) && (a.eq_ignore_ascii_case(&b) || is_sep(a) && is_sep(b))
    };
    let begins =
        path.len() >= root.len() && path.bytes().zip(root.bytes()).all(|(a, b)| same(a, b));
    // Bytes that are the same end a character at the same place.
    begins
        .then(|| path.get(root.len()..))??
        .strip_prefix(['/', '\\'])
}

impl<'a> Files<'a> {
    /// `named` are the file and the class of each result.
    pub fn new<'r>(
        root: Option<&'a Path>,
        command: Option<&str>,
        (hints, outside): (&'a ResultHints, Rc<Outside>),
        own: BTreeSet<&'a str>,
        named: impl Iterator<Item = (&'r str, &'r [String])>,
    ) -> Self {
        let mut out = Self {
            root,
            command: command.unwrap_or_default().to_string(),
            hints: Some(hints),
            outside,
            own,
            ..Self::default()
        };
        let mut done: HashSet<(&str, &[String])> = HashSet::new();
        for (file, within) in named.filter(|n| done.insert(*n)) {
            // Rust's are of a package, and Go's a directory.
            if !file.is_empty() && !file.ends_with(".rs") {
                out.reported.insert(out.relative(file).0.to_string());
            }
            for w in within {
                if super::is_js_file(w) {
                    out.reported.insert(w.clone());
                } else if w.contains('.') && !w.contains([' ', '/']) {
                    out.modules.insert(w.clone());
                }
            }
        }
        out
    }

    /// A path without the project's root, and whether it is of a machine.
    fn relative<'p>(&self, path: &'p str) -> (&'p str, bool) {
        let drive = path.as_bytes().get(1) == Some(&b':');
        let below = |root: &Path| {
            let root = root.to_str().filter(|_| root.is_absolute())?;
            without_root(path, root)
        };
        // It can have the path without the links in it: `/private/tmp/x`.
        let below = self
            .root
            .filter(|_| path.starts_with('/') || drive)
            .and_then(|r| below(r).or_else(|| below(&crate::paths::canonicalize(r).ok()?)));
        match below {
            Some(p) => (p, false),
            None => (path, path.starts_with(['/', '\\']) || drive),
        }
    }

    fn read(&self) -> &Read {
        self.read.get_or_init(|| {
            let wanted = |p: &Path| {
                Language::from_path(p).is_some()
                    || p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(is_vite_config)
            };
            let found = self.root.map(|r| super::places::files(r, wanted));
            let mut all: BTreeSet<String> = self.own.iter().map(|f| (*f).to_string()).collect();
            let mut starts = starts_of(&self.command);
            if let Starts::In {
                several, pattern, ..
            } = &mut starts
                && !self.hints.is_some_and(|h| h.moved_ids)
            {
                *pattern = false;
                several.clear();
            }
            for f in found.into_iter().flatten() {
                let name = f.rsplit_once('/').map_or(f.as_str(), |(_, name)| name);
                if is_vite_config(name) && self.command.contains("vitest") {
                    let text = self.root.and_then(|r| super::places::read(r, &f));
                    if text.is_none_or(|t| moves_root(&t)) {
                        starts = Starts::Unsaid;
                    }
                }
                if Language::from_path(Path::new(&f)).is_some() {
                    all.insert(f);
                }
            }
            // A run can have files that the project ignores, below the root or
            // where the command starts it.
            let mut dirs = BTreeSet::from([String::new()]);
            if let Starts::In { dirs: at, .. } = &starts {
                dirs.extend(at.iter().cloned());
            }
            let made = self.modules.iter().flat_map(|m| {
                let p: Vec<&str> = m.split('.').collect();
                let of = (1..=p.len()).map(|n| format!("{}.py", p[..n].join("/")));
                of.collect::<Vec<_>>()
            });
            let named = self.reported.iter().cloned().chain(made);
            let named = named.flat_map(|path| {
                let at = |d: &String| [&parts(d)[..], &parts(&path)].concat().join("/");
                dirs.iter().map(at).collect::<Vec<_>>()
            });
            for path in named {
                // One with a drive leads to itself wherever it is joined.
                if crate::runtime::stays_in_root(&path)
                    && !all.contains(&path)
                    && Language::from_path(Path::new(&path)).is_some()
                    && self.root.is_some_and(|r| r.join(&path).is_file())
                {
                    all.insert(path);
                }
            }
            let all: Vec<String> = all.into_iter().collect();
            let split: Vec<Vec<&str>> = all.iter().map(|f| parts(f)).collect();
            let whole = self.root.and_then(|r| r.canonicalize().ok());
            let whole = whole.unwrap_or_default().to_string_lossy().into_owned();
            let whole: Vec<String> = parts(&whole).into_iter().map(String::from).collect();
            let settled = self.root.zip(self.hints).map(|(r, h)| {
                super::sessions::settled(r, &whole, &split, &h.sessions, &h.other_paths)
            });
            let paths = Paths::new(&split, starts.clone(), whole.clone());
            let paths = paths.beside(self.outside.clone());
            let python: Vec<usize> = (0..all.len())
                .filter(|&i| all[i].ends_with(".py"))
                .collect();
            let split: Vec<Vec<&str>> = python.iter().map(|&i| dotted(&all[i])).collect();
            let modules = Paths::new(&split, starts, whole).beside(self.outside.clone());
            Read {
                numbers: all.iter().cloned().zip(0..).collect(),
                all,
                paths,
                modules,
                python,
                settled: settled.unwrap_or_default(),
            }
        })
    }

    pub fn all(&self) -> &[String] {
        &self.read().all
    }

    /// The place of a file in the list.
    pub fn number(&self, file: &str) -> Option<usize> {
        self.read().numbers.get(file).copied()
    }

    /// The files that a path in a result can name. `report`: it is from a
    /// file that the runner wrote.
    pub fn meant(&self, path: &str, report: bool) -> Meant {
        if path.is_empty() {
            return Meant::default();
        }
        let reported = path;
        let (path, absolute) = self.relative(path);
        // On this machine a whole path is what it says.
        let is_whole = path.len() < reported.len();
        // Reports of the JVM name no file. The path is that of the module
        // whose build wrote the report: see `crate::results_import`.
        let of_jvm = [".java", ".kt"].iter().any(|end| path.ends_with(end));
        if let Some(i) = self.number(path).filter(|_| of_jvm || is_whole) {
            return vec![i].into();
        }
        if let Some(own) = self.outside.own(reported) {
            return self.number(&own).into_iter().collect::<Vec<_>>().into();
        }
        let read = self.read();
        let of = read.paths.meant(&parts(path), absolute, report);
        // One of those that the path alone leaves.
        match read.settled.get(reported).filter(|f| of.contains(f)) {
            Some(&f) => vec![f].into(),
            None => of,
        }
    }

    /// The files that a dotted name of a Python module can name.
    pub fn modules_meant(&self, name: &[&str]) -> Vec<usize> {
        if let Some(own) = self.outside.own(&format!("{}.py", name.join("/"))) {
            return self.number(&own).into_iter().collect();
        }
        let read = self.read();
        let of = read.modules.meant(name, false, true);
        of.iter().map(|&i| read.python[i]).collect()
    }
}
