//! Which file of the project a path in a result can name.
//!
//! The rule: a path that exists as it is reported names that file and no
//! other. A longer path that ends in it is only meant when the reported one
//! does not exist, or when the run is known to have started in the directory
//! in between. Where both can be meant, each of them is a candidate, and a
//! result with several candidates credits no test.

use super::parts;
use super::places::simple_commands;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// The files that a reported path can name, each by its place in the list
/// the index was made of.
pub(super) type Meant = Rc<Vec<usize>>;

/// Files by the ends of their paths. A query takes the logarithm of their
/// number, and as long as what it finds.
pub(super) struct Ends {
    /// Each path from its last part to its first, sorted: those that share
    /// an end stand together.
    keys: Vec<(String, usize)>,
}

/// `b.py/a/` for `a/b.py`.
fn key(path: &[&str]) -> String {
    let mut out = String::new();
    for p in path.iter().rev() {
        out.push_str(p);
        out.push('/');
    }
    out
}

impl Ends {
    pub fn new<'p>(paths: impl Iterator<Item = Vec<&'p str>>) -> Self {
        let mut keys: Vec<(String, usize)> = paths.map(|p| key(&p)).zip(0..).collect();
        keys.sort_unstable();
        Self { keys }
    }

    /// Those whose path is `path`, or ends in it.
    fn ending_in(&self, path: &[&str]) -> impl Iterator<Item = (bool, usize)> + '_ {
        let key = key(path);
        let from = self.keys.partition_point(|(k, _)| *k < key);
        let end = key.clone();
        self.keys[from..]
            .iter()
            .take_while(move |(k, _)| k.starts_with(&end))
            .map(move |(k, i)| (k.len() == key.len(), *i))
    }

    /// Those whose path is `path` alone.
    pub fn exactly(&self, path: &[&str]) -> Vec<usize> {
        let same = self.ending_in(path).take_while(|(same, _)| *same);
        same.map(|(_, i)| i).collect()
    }

    /// Those whose path is `path`, or ends in it.
    pub fn at_the_end(&self, path: &[&str]) -> Vec<usize> {
        self.ending_in(path).map(|(_, i)| i).collect()
    }

    /// The longest that `path` ends in.
    fn end_of(&self, path: &[&str]) -> Vec<usize> {
        (1..path.len())
            .map(|from| self.exactly(&path[from..]))
            .find(|of| !of.is_empty())
            .unwrap_or_default()
    }
}

/// What the relative paths of all results say about where the run started.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Started {
    /// Some exist at the root alone, and none only below it.
    AtRoot,
    /// Some exist only below it, and none at the root alone.
    Below,
    #[default]
    Unknown,
}

/// The paths of one kind: files, or Python modules by their dotted names.
pub(super) struct Paths {
    ends: Ends,
    /// The directory of each, where a run of its own can start: it has a
    /// manifest or a configuration of a test runner.
    apart: Vec<Vec<bool>>,
    /// The first directory of each.
    tops: Vec<String>,
    /// Where the command starts its runner, when it says so.
    starts: Option<BTreeSet<String>>,
    started: Started,
    command: String,
    known: RefCell<HashMap<(String, bool), Meant>>,
}

impl Paths {
    /// `all` are the paths, in parts; `is_project` says whether a directory,
    /// by its first parts, can be a project of its own.
    pub fn new(all: &[Vec<&str>], command: &str, is_project: &dyn Fn(&[&str]) -> bool) -> Self {
        Self {
            ends: Ends::new(all.iter().cloned()),
            apart: all
                .iter()
                .map(|p| (0..p.len()).map(|n| n > 0 && is_project(&p[..n])).collect())
                .collect(),
            tops: all
                .iter()
                .map(|p| p.first().map_or(String::new(), |d| (*d).to_string()))
                .collect(),
            starts: starts_of(command),
            started: Started::Unknown,
            command: command.to_string(),
            known: RefCell::default(),
        }
    }

    /// Learns from the relative paths that the results of a run give.
    pub fn learn<'r>(&mut self, reported: impl Iterator<Item = Vec<&'r str>>) {
        let (mut root, mut below) = (false, false);
        for path in reported {
            let (same, longer): (Vec<_>, Vec<_>) =
                self.ends.ending_in(&path).partition(|(same, _)| *same);
            root |= !same.is_empty() && longer.is_empty();
            below |= same.is_empty() && !longer.is_empty();
        }
        self.started = match (root, below) {
            (true, false) => Started::AtRoot,
            (false, true) => Started::Below,
            _ => Started::Unknown,
        };
    }

    /// Whether any can be meant by `path` as it is.
    pub fn knows(&self, path: &[&str]) -> bool {
        self.ends.ending_in(path).next().is_some()
    }

    fn exactly(&self, path: &[&str]) -> Vec<usize> {
        self.ends.exactly(path)
    }

    /// The files that `path` can name. `absolute`: it starts at the root of
    /// some machine. `report`: it is from a file that the runner wrote, whose
    /// paths start where its configuration is.
    pub fn meant(&self, path: &[&str], absolute: bool, report: bool) -> Meant {
        if path.is_empty() {
            return Meant::default();
        }
        let id = (format!("{absolute}/{}", key(path)), report);
        if let Some(known) = self.known.borrow().get(&id) {
            return known.clone();
        }
        let out: Meant = self.find(path, absolute, report).into();
        self.known.borrow_mut().insert(id, out.clone());
        out
    }

    fn find(&self, path: &[&str], absolute: bool, report: bool) -> Vec<usize> {
        if absolute {
            let same = self.exactly(path);
            return if same.is_empty() {
                self.ends.end_of(path)
            } else {
                same
            };
        }
        let (same, longer): (Vec<_>, Vec<_>) =
            self.ends.ending_in(path).partition(|(same, _)| *same);
        let longer = || longer.iter().map(|(_, i)| *i);
        let mut out: Vec<usize> = same.iter().map(|(_, i)| *i).collect();
        let mut at_root = !out.is_empty();
        if let Some(starts) = &self.starts {
            let below: Vec<usize> = starts
                .iter()
                .filter(|dir| !dir.is_empty())
                .flat_map(|dir| self.exactly(&[&parts(dir)[..], path].concat()))
                .collect();
            if !below.is_empty() {
                at_root &= starts.contains("");
                if !at_root {
                    out.clear();
                }
                out.extend(below);
                return out;
            }
        }
        if out.is_empty() {
            out.extend(longer());
        } else if self.started != Started::AtRoot && (report || self.starts.is_none()) {
            // A runner that is given files takes its paths from where their
            // configuration is, and a script can start it anywhere.
            let opaque = self.starts.is_none();
            let below = opaque && self.started == Started::Below;
            out.extend(longer().filter(|&i| {
                let above = self.apart[i].len() - path.len();
                let given = || self.tops[i].is_empty() || self.command.contains(&self.tops[i]);
                below || (self.apart[i][above] && (opaque || given()))
            }));
        }
        if out.is_empty() {
            out = self.ends.end_of(path);
        }
        out
    }
}

/// The directories, from the root, in which a command starts test runners;
/// `None` when it does not say: a script or `make` does it.
pub(super) fn starts_of(command: &str) -> Option<BTreeSet<String>> {
    /// What starts a runner where it is itself.
    const RUNNERS: &[&str] = &[
        "pytest",
        "py.test",
        "nose2",
        "unittest",
        "jest",
        "vitest",
        "mocha",
        "ava",
        "tape",
        "jasmine",
        "rspec",
        "phpunit",
        "go",
        "gotestsum",
        "cargo",
    ];
    const BEFORE: &[&str] = &[
        "python", "python3", "uv", "uvx", "poetry", "pipenv", "pdm", "hatch", "npx", "bunx",
        "pnpm", "yarn", "bundle", "coverage", "node", "bun", "deno", "ruby", "env", "time", "nice",
        "timeout",
    ];
    /// What goes on in the same directory and runs no test.
    const OTHERS: &[&str] = &[
        "export", "set", "echo", "printf", "true", ":", "mkdir", "rm", "cp", "mv", "cat", "test",
        "[", "sleep", "pip", "pip3", "touch", "source", ".", "unset", "tee", "grep", "tail",
        "head",
    ];
    /// What starts it somewhere else.
    const ELSEWHERE: &[&str] = &[
        "-C",
        "--prefix",
        "--rootdir",
        "--rootDir",
        "--root",
        "--directory",
        "--project-directory",
        "--cwd",
        "--chdir",
        "--workspace",
        "--workspaces",
        "-w",
        "-r",
        "--filter",
        "--projects",
        "--manifest-path",
        "--dir",
    ];
    let mut out = BTreeSet::new();
    let mut here: Vec<String> = Vec::new();
    let mut around: Vec<Vec<String>> = Vec::new();
    for c in simple_commands(command) {
        let mut text = c.trim();
        while let Some(rest) = text.strip_prefix('(') {
            around.push(here.clone());
            text = rest.trim_start();
        }
        let opened = text.matches('(').count();
        let mut closed = text.matches(')').count().saturating_sub(opened);
        let text = text.trim_end_matches([')', ' ']);
        let mut words = text
            .split_whitespace()
            .map(|w| w.trim_matches(['"', '\'']))
            .skip_while(|w| {
                w.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                })
            });
        if let Some(first) = words.next() {
            let words: Vec<&str> = words.collect();
            let name = |w: &str| parts(w).pop().unwrap_or_default().to_string();
            let is_runner = |w: &&str| RUNNERS.contains(&name(w).as_str());
            if first == "cd" {
                let [to] = words[..] else { return None };
                if to.starts_with(['/', '~', '-']) || to.contains(['$', '`', '*']) {
                    return None;
                }
                for p in parts(to) {
                    if p == ".." {
                        here.pop()?;
                    } else {
                        here.push(p.to_string());
                    }
                }
            } else if is_runner(&first)
                || (BEFORE.contains(&name(first).as_str())
                    && (words.iter().any(|w| is_runner(w)) || words.contains(&"--test")))
            {
                let moves = |w: &&str| {
                    let flag = w.split('=').next().unwrap_or(w);
                    ELSEWHERE.contains(&flag)
                };
                // `pytest -r a` is about its summary.
                let py = is_runner(&first) || words.iter().any(|w| name(w) == "pytest");
                if words.iter().any(|w| moves(w) && !(py && *w == "-r")) {
                    return None;
                }
                out.insert(here.join("/"));
            } else if !OTHERS.contains(&name(first).as_str()) {
                return None;
            }
        }
        while closed > 0 {
            here = around.pop()?;
            closed -= 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_says_where_its_runner_starts() {
        for (command, dirs) in [
            ("pytest -v", Some(&[""][..])),
            ("PAY=1 python3 -m pytest -v tests", Some(&[""])),
            ("cd svc && pytest", Some(&["svc"])),
            ("cd ./svc/api; python -m pytest ..", Some(&["svc/api"])),
            ("pytest && cd svc && pytest", Some(&["", "svc"])),
            (
                "(cd a && npx jest) && (cd b && npx jest)",
                Some(&["a", "b"]),
            ),
            ("cd a && jest && cd ../b && jest", Some(&["a", "b"])),
            ("node --test test/*.mjs | tee log", Some(&[""])),
            ("make test", None),
            ("npm test", None),
            ("sh run.sh && pytest", None),
            ("node run.js", None),
            ("cd $DIR && pytest", None),
            ("cd .. && pytest", None),
            ("pytest --rootdir=svc", None),
            ("npm --prefix svc test", None),
            ("echo ok", None),
        ] {
            let dirs = dirs.map(|d| d.iter().map(|s| s.to_string()).collect());
            assert_eq!(starts_of(command), dirs, "{command}");
        }
    }

    #[test]
    fn a_path_names_the_file_that_exists() {
        let files = [
            "tests/test_a.py",
            "svc/tests/test_a.py",
            "svc/tests/test_b.py",
            "lib/tests/test_a.py",
            "tests/test_c.py",
        ];
        let all: Vec<Vec<&str>> = files.iter().map(|f| parts(f)).collect();
        let meant = |command: Option<&str>, seen: &[&str], path: &str, report: bool| {
            let mut paths = Paths::new(&all, command.unwrap_or_default(), &|d| d == ["svc"]);
            paths.learn(seen.iter().map(|p| parts(p)));
            let of = paths.meant(&parts(path), path.starts_with('/'), report);
            of.iter().map(|&i| files[i]).collect::<Vec<_>>()
        };
        let (a, svc_a) = ("tests/test_a.py", "svc/tests/test_a.py");
        for (command, seen, path, report, says) in [
            (Some("pytest"), &[][..], a, false, &[a][..]),
            (Some("cd svc && pytest"), &[], a, false, &[svc_a]),
            (Some("pytest; cd svc && pytest"), &[], a, false, &[a, svc_a]),
            // The configuration can be in `svc`, and not in `lib`.
            (Some("pytest svc"), &[], a, true, &[a, svc_a]),
            (Some("pytest"), &["tests/test_c.py"], a, true, &[a]),
            (None, &[], a, false, &[a, svc_a]),
            (None, &["tests/test_c.py"], a, false, &[a]),
            (
                None,
                &["tests/test_c.py", "tests/test_b.py"],
                a,
                false,
                &[a, svc_a],
            ),
            (
                None,
                &[],
                "tests/test_b.py",
                false,
                &["svc/tests/test_b.py"],
            ),
            (None, &[], "/ci/svc/tests/test_a.py", false, &[svc_a]),
            (None, &[], "ci/tests/test_c.py", false, &["tests/test_c.py"]),
            (None, &[], "tests/test_z.py", false, &[]),
        ] {
            assert_eq!(
                meant(command, seen, path, report),
                says,
                "{command:?} {path}"
            );
        }
    }
}
