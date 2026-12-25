//! Which file of the project a path in a result can name.
//!
//! The rule: a path that exists as it is reported names that file and no
//! other. A longer path that ends in it is only meant when the reported one
//! does not exist, or when the run can have started in the directory in
//! between. What rules that out is the command alone, and only where it names
//! the directories in plain words: behind a pattern, a variable, another
//! command or a script there can be any. Where both can be meant, each of
//! them is a candidate, and a result with several candidates credits no test.

use super::parts;
use super::places::joined_commands;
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

/// What the words of a command say of the directories that its runners test.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Given {
    /// They are plain words, or there are none.
    Named,
    /// A pattern can be any that is below the start: `*/tests`.
    Below,
    /// Any at all: `$DIR`, `../svc`, `$(cat dirs)`.
    Any,
}

/// Where a command starts its test runners.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Starts {
    /// In these directories, from the root, with these words.
    In {
        dirs: BTreeSet<String>,
        given: Given,
    },
    /// It goes to a directory that it does not write out: `cd $DIR`.
    Anywhere,
    /// Something else starts them: a script or `make`.
    Unsaid,
}

/// The paths of one kind: files, or Python modules by their dotted names.
pub(super) struct Paths {
    ends: Ends,
    /// The directory of each, where a run of its own can start: it has a
    /// manifest or a configuration of a test runner.
    apart: Vec<Vec<bool>>,
    /// The paths themselves, with `/` between the parts.
    all: Vec<String>,
    starts: Starts,
    /// Some results have paths that exist only below the root, and none has
    /// one that exists at the root alone.
    below: bool,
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
            all: all.iter().map(|p| p.join("/")).collect(),
            starts: starts_of(command),
            below: false,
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
        // That others are at the root says nothing: `make` can start several
        // runs, and each result is of one of them.
        self.below = below && !root;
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
        let mut out: Vec<usize> = match &self.starts {
            Starts::In { dirs, .. } => dirs
                .iter()
                .flat_map(|dir| self.exactly(&[&parts(dir)[..], path].concat()))
                .collect(),
            _ => Vec::new(),
        };
        if out.is_empty() {
            out.extend(same.iter().map(|(_, i)| *i));
        }
        if out.is_empty() {
            out.extend(longer());
        } else {
            let first: BTreeSet<usize> = out.iter().copied().collect();
            let others = longer().filter(|i| !first.contains(i));
            out.extend(others.filter(|&i| {
                // A runner takes the paths in its report from where the
                // configuration of what it was given is.
                let is_apart = self.apart[i][self.apart[i].len() - path.len()];
                match &self.starts {
                    Starts::Anywhere => true,
                    Starts::Unsaid => is_apart || self.below,
                    Starts::In { dirs, given } => {
                        report && is_apart && dirs.iter().any(|d| self.is_given(i, d, *given))
                    }
                }
            }));
        }
        if out.is_empty() {
            out = self.ends.end_of(path);
        }
        out
    }
}

impl Paths {
    /// Whether a runner that starts in `dir` can have been given the
    /// directory there that the path `i` is in.
    fn is_given(&self, i: usize, dir: &str, given: Given) -> bool {
        let below = match dir {
            "" => Some(self.all[i].as_str()),
            _ => self.all[i]
                .strip_prefix(dir)
                .and_then(|p| p.strip_prefix('/')),
        };
        let first = below.and_then(|p| p.split('/').next());
        match given {
            Given::Named => first.is_some_and(|d| self.command.contains(d)),
            Given::Below => first.is_some(),
            Given::Any => true,
        }
    }
}

/// The signs of a shell that make several names, or any, of a word.
const PATTERN: [char; 4] = ['*', '?', '[', ']'];
const COMPUTED: [char; 10] = ['{', '}', '$', '`', '~', '(', ')', '\\', '"', '\''];

/// Whether a word is what it says: no pattern, variable or list of files.
fn is_plain(word: &str) -> bool {
    !word.contains(PATTERN) && !word.contains(COMPUTED) && !word.starts_with('@')
}

/// What a word given to a runner can be: `svc/test_*.py` names its directory,
/// and `--junitxml=$OUT` or `-k` is none.
fn given_by(word: &str) -> Given {
    if let Some(flag) = word.strip_prefix('-') {
        // The configuration says where the paths start.
        let (flag, value) = flag.split_once('=').unwrap_or((flag, ""));
        let is_config = flag == "c" || flag.contains("config") || flag.contains("ini-file");
        return match flag.contains(['$', '`']) || (is_config && !is_plain(value)) {
            true => Given::Any,
            false => Given::Named,
        };
    }
    // Below, a `\\` would count as the sign between directories.
    let first = match word.starts_with('/') || word.contains('\\') {
        true => Some(".."),
        false => parts(word).into_iter().find(|p| *p != "."),
    };
    match first {
        None => Given::Named,
        Some("..") => Given::Any,
        Some(d) if d.contains(COMPUTED) || d.starts_with('@') => Given::Any,
        // A pattern for the files of the start names none below it, but
        // nothing tells them from directories.
        Some(d) if d.contains(PATTERN) => Given::Below,
        Some(_) => Given::Named,
    }
}

/// The commands of a line, with the signs before each: `2>&1` is of one.
fn joined(command: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (signs, c) in joined_commands(command) {
        match out.last_mut() {
            Some((_, last)) if signs == "&" && (last.ends_with('>') || c.starts_with('>')) => {
                last.push_str(&c);
            }
            _ => out.push((signs.trim_matches('\n').to_string(), c)),
        }
    }
    out
}

/// The directories, from the root, in which a command starts test runners.
pub(super) fn starts_of(command: &str) -> Starts {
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
        "export", "set", "exit", "false", "echo", "printf", "true", ":", "mkdir", "rm", "cp", "mv",
        "cat", "test", "[", "sleep", "pip", "pip3", "touch", "unset", "tee", "grep", "tail",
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
    let elsewhere = |words: &[&str]| {
        words.iter().enumerate().any(|(i, w)| {
            let (flag, value) = match w.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (*w, words.get(i + 1).copied()),
            };
            // `--root .` says that it is here.
            ELSEWHERE.contains(&flag) && !matches!(value, Some("." | "./"))
                || w.len() > 2 && w.starts_with("-C")
        })
    };
    let mut out = BTreeSet::new();
    let mut given = Given::Named;
    let mut unsaid = false;
    let mut here: Vec<String> = Vec::new();
    // `[ -d svc ] && cd svc; pytest`: after the chain it is there or not.
    let mut by_chance = false;
    let mut around: Vec<(Vec<String>, bool)> = Vec::new();
    let commands = joined(command);
    for (i, (before, c)) in commands.iter().enumerate() {
        let mut text = c.trim();
        while let Some(rest) = text.strip_prefix('(') {
            around.push((here.clone(), by_chance));
            text = rest.trim_start();
        }
        let opened = text.matches('(').count();
        let mut closed = text.matches(')').count().saturating_sub(opened);
        let text = text.trim_end_matches([')', ' ']);
        let is_set = |w: &&str| {
            w.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
        };
        let mut words = text
            .split_whitespace()
            .map(|w| w.trim_matches(['"', '\'']))
            .peekable();
        if words.peek() == Some(&"export") {
            words.next();
        }
        while let Some(set) = words.next_if(is_set) {
            // `PYTEST_ADDOPTS="--rootdir=svc"`.
            let (name, value) = set.split_once('=').unwrap_or((set, ""));
            let value = value.trim_start_matches(['"', '\'']);
            let options = name.contains("OPT") || name.contains("ARG");
            if elsewhere(&[value]) || (options && !is_plain(value)) {
                return Starts::Anywhere;
            }
        }
        if let Some(first) = words.next() {
            let words: Vec<&str> = words.collect();
            let name = |w: &str| parts(w).pop().unwrap_or_default().to_string();
            let is_runner = |w: &&str| RUNNERS.contains(&name(w).as_str());
            if first == "cd" {
                let [to] = words[..] else {
                    return Starts::Anywhere;
                };
                // `cd a || cd b`; one in a pipe moves nothing after it.
                let after = commands.get(i + 1).map_or("", |(signs, _)| signs);
                let is_sure = |signs: &str| matches!(signs, "" | "&&" | ";" | "\n");
                if !is_sure(before)
                    || !is_sure(after)
                    || to.starts_with(['/', '-'])
                    || !is_plain(to)
                {
                    return Starts::Anywhere;
                }
                for p in parts(to) {
                    if p != ".." {
                        here.push(p.to_string());
                    } else if here.pop().is_none() {
                        return Starts::Anywhere;
                    }
                }
                by_chance |= before == "&&";
            } else if is_runner(&first)
                || (BEFORE.contains(&name(first).as_str())
                    && (words.iter().any(&is_runner) || words.contains(&"--test")))
            {
                // `pytest -r a` is about its summary.
                let py = is_runner(&first) || words.iter().any(|w| name(w) == "pytest");
                let mut words = words;
                words.retain(|w| !(py && *w == "-r"));
                if elsewhere(&words) || (by_chance && before != "&&") {
                    return Starts::Anywhere;
                }
                let words = words.iter().map(|w| given_by(w));
                given = words.fold(given, Given::max);
                out.insert(here.join("/"));
            } else if [".", "source"].contains(&first) {
                // Another script can go anywhere.
                let activates = |w: &&str| w.ends_with("/bin/activate");
                unsaid |= !words.first().is_some_and(activates);
            } else if !OTHERS.contains(&name(first).as_str()) {
                unsaid = true;
            }
        }
        while closed > 0 {
            let Some(before) = around.pop() else {
                return Starts::Anywhere;
            };
            (here, by_chance) = before;
            closed -= 1;
        }
    }
    match unsaid || out.is_empty() {
        true => Starts::Unsaid,
        false => Starts::In { dirs: out, given },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_says_where_its_runner_starts() {
        for (command, dirs) in [
            ("pytest -v", &[""][..]),
            ("PAY=1 python3 -m pytest -v tests", &[""]),
            ("pytest 2>&1 | tee log", &[""]),
            ("pytest &> log", &[""]),
            ("vitest run --root .", &[""]),
            ("cd svc && pytest", &["svc"]),
            ("cd svc\npytest || exit 1", &["svc"]),
            ("cd ./svc/api; python -m pytest .", &["svc/api"]),
            ("pytest && cd svc && pytest", &["", "svc"]),
            (
                ". venv/bin/activate && pip install x && cd svc && pytest",
                &["svc"],
            ),
            ("export CI=1; pytest -m \"not slow\"", &[""]),
            ("(cd a && npx jest) && (cd b && npx jest)", &["a", "b"]),
            ("cd a && jest && cd ../b && jest", &["a", "b"]),
            ("node --test test/*.mjs | tee log", &[""]),
            (
                "pytest -k 'a or b' --junitxml=$OUT/a.xml svc/test_*.py",
                &[""],
            ),
        ] {
            let dirs = dirs.iter().map(|s| s.to_string()).collect();
            let given = Given::Named;
            assert_eq!(starts_of(command), Starts::In { dirs, given }, "{command}");
        }
        for (words, given) in [
            ("*/tests", Given::Below),
            ("./*/tests", Given::Below),
            ("./s*", Given::Below),
            ("?vc", Given::Below),
            ("[a-s]*", Given::Below),
            ("$DIR/tests", Given::Any),
            ("${DIR}", Given::Any),
            ("{a,b}/tests", Given::Any),
            ("$(ls -d */tests)", Given::Any),
            ("`cat dirs`", Given::Any),
            ("~/svc", Given::Any),
            ("@dirs.txt", Given::Any),
            ("../svc", Given::Any),
            ("/repo/svc", Given::Any),
            ("s\"v\"c", Given::Any),
            ("s\\vc", Given::Any),
            ("-c $INI", Given::Any),
            ("--config=$INI", Given::Any),
            ("$ARGS", Given::Any),
        ] {
            let dirs = [String::new()].into();
            let command = format!("python3 -m pytest {words} --junitxml=a.xml");
            assert_eq!(starts_of(&command), Starts::In { dirs, given }, "{command}");
        }
        for command in [
            "cd $DIR && pytest",
            "cd s* && pytest",
            "cd ~/svc && pytest",
            "cd .. && pytest",
            "cd a || cd b; pytest",
            "cd a | pytest",
            "[ -d svc ] && cd svc; pytest",
            "PYTEST_ADDOPTS=$OPTS pytest",
            "export PYTEST_ADDOPTS=--rootdir=svc && pytest",
            "pytest --rootdir=svc",
            "pytest --rootdir svc",
            "PYTEST_ADDOPTS=\"--rootdir=svc\" pytest",
            "env -C svc pytest",
            "env -Csvc pytest",
        ] {
            assert_eq!(starts_of(command), Starts::Anywhere, "{command}");
        }
        for command in [
            "make test",
            "npm test",
            "sh run.sh && pytest",
            "node run.js",
            "npm --prefix svc test",
            "find . -name 'test_*.py' | xargs pytest",
            "for d in a b; do (cd $d && pytest); done",
            "bash -c \"cd svc && pytest\"",
            "pushd svc && pytest",
            ". ./env.sh && pytest",
            "find . -name tests -exec pytest {} +",
            "echo ok",
        ] {
            assert_ne!(
                std::mem::discriminant(&starts_of(command)),
                std::mem::discriminant(&Starts::In {
                    dirs: BTreeSet::new(),
                    given: Given::Named
                }),
                "{command}"
            );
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
        let (a, svc_a, lib_a) = (
            "tests/test_a.py",
            "svc/tests/test_a.py",
            "lib/tests/test_a.py",
        );
        for (command, seen, path, report, says) in [
            (Some("pytest"), &[][..], a, false, &[a][..]),
            (Some("cd svc && pytest"), &[], a, false, &[svc_a]),
            (Some("pytest; cd svc && pytest"), &[], a, false, &[a, svc_a]),
            // The configuration can be in `svc`, and not in `lib`.
            (Some("pytest svc"), &[], a, true, &[a, svc_a]),
            (Some("pytest"), &["tests/test_c.py"], a, true, &[a]),
            (Some("pytest */tests"), &[], a, true, &[a, svc_a]),
            (
                Some("pytest */tests"),
                &["tests/test_c.py"],
                a,
                true,
                &[a, svc_a],
            ),
            // What it prints starts where it was started.
            (Some("pytest */tests"), &[], a, false, &[a]),
            (Some("cd lib && pytest */tests"), &[], a, true, &[lib_a]),
            (
                Some("cd lib && pytest ../svc/tests"),
                &[],
                a,
                true,
                &[lib_a, svc_a],
            ),
            (Some("cd $DIR && pytest"), &[], a, true, &[a, lib_a, svc_a]),
            (None, &[], a, false, &[a, svc_a]),
            (None, &["tests/test_c.py"], a, false, &[a, svc_a]),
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
