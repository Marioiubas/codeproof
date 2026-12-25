//! The project's source files, and which of them a result names.

use super::classes::dotted;
use super::paths::{Meant, Paths};
use super::{class_parts, parts};
use crate::language::Language;
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// A directory that has one of these can be a project of its own: a runner
/// that is started for it takes its paths from there.
const MANIFESTS: &[&str] = &[
    "pytest.ini",
    ".pytest.ini",
    "pytest.toml",
    ".pytest.toml",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
    "setup.py",
    "package.json",
    "Gemfile",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "deno.json",
    ".rspec",
];

fn is_manifest(name: &str) -> bool {
    MANIFESTS.contains(&name)
        || name.ends_with(".csproj")
        || [
            "jest.config.",
            "vitest.config.",
            "vite.config.",
            ".mocharc.",
        ]
        .iter()
        .any(|start| name.starts_with(start))
}

/// Read when a result asks for them.
#[derive(Default)]
pub(super) struct Files<'a> {
    root: Option<&'a Path>,
    command: String,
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
}

impl<'a> Files<'a> {
    /// `named` are the file and the class of each result.
    pub fn new<'r>(
        root: Option<&'a Path>,
        command: Option<&str>,
        own: BTreeSet<&'a str>,
        named: impl Iterator<Item = (&'r str, &'r [String])>,
    ) -> Self {
        let mut out = Self {
            root,
            command: command.unwrap_or_default().to_string(),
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
        let root = self.root.and_then(Path::to_str);
        let below = root
            .filter(|r| Path::new(r).is_absolute())
            .and_then(|r| path.strip_prefix(r))
            .and_then(|p| p.strip_prefix(['/', '\\']));
        let drive = path.as_bytes().get(1) == Some(&b':');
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
                        .is_some_and(is_manifest)
            };
            let found = self.root.map(|r| super::places::files(r, wanted));
            let mut all: BTreeSet<String> = self.own.iter().map(|f| (*f).to_string()).collect();
            let mut projects: HashSet<String> = HashSet::new();
            for f in found.into_iter().flatten() {
                let (dir, name) = f.rsplit_once('/').unwrap_or(("", &f));
                if is_manifest(name) {
                    projects.insert(dir.to_string());
                }
                if Language::from_path(Path::new(&f)).is_some() {
                    all.insert(f);
                }
            }
            // A run can have files that the project ignores.
            let made = self.modules.iter().flat_map(|m| {
                let p: Vec<&str> = m.split('.').collect();
                let of = (1..=p.len()).map(|n| format!("{}.py", p[..n].join("/")));
                of.collect::<Vec<_>>()
            });
            for path in self.reported.iter().cloned().chain(made) {
                let path = parts(&path).join("/");
                let inside = !path.is_empty() && !path.split('/').any(|p| p == "..");
                if inside
                    && !all.contains(&path)
                    && Language::from_path(Path::new(&path)).is_some()
                    && self.root.is_some_and(|r| r.join(&path).is_file())
                {
                    all.insert(path);
                }
            }
            let all: Vec<String> = all.into_iter().collect();
            let split: Vec<Vec<&str>> = all.iter().map(|f| parts(f)).collect();
            let is_project = |dir: &[&str]| projects.contains(&dir.join("/"));
            let mut paths = Paths::new(&split, &self.command, &is_project);
            paths.learn(
                self.reported
                    .iter()
                    .filter(|p| !self.relative(p).1)
                    .map(|p| parts(p)),
            );
            let python: Vec<usize> = (0..all.len())
                .filter(|&i| all[i].ends_with(".py"))
                .collect();
            let split: Vec<Vec<&str>> = python.iter().map(|&i| dotted(&all[i])).collect();
            let projects: HashSet<String> = projects.iter().map(|d| d.replace('/', ".")).collect();
            let is_project = |dir: &[&str]| projects.contains(&dir.join("."));
            let mut modules = Paths::new(&split, &self.command, &is_project);
            let said: Vec<Vec<&str>> = self
                .modules
                .iter()
                .filter_map(|m| {
                    let m = class_parts(std::slice::from_ref(m));
                    let n = (1..=m.len()).rev().find(|n| modules.knows(&m[..*n]))?;
                    Some(m[..n].to_vec())
                })
                .collect();
            modules.learn(said.into_iter());
            Read {
                numbers: all.iter().cloned().zip(0..).collect(),
                all,
                paths,
                modules,
                python,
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
        let (path, absolute) = self.relative(path);
        self.read().paths.meant(&parts(path), absolute, report)
    }

    /// The files that a dotted name of a Python module can name.
    pub fn modules_meant(&self, name: &[&str]) -> Vec<usize> {
        let read = self.read();
        let of = read.modules.meant(name, false, true);
        of.iter().map(|&i| read.python[i]).collect()
    }
}
