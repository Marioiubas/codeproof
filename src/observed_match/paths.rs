//! Which file of the project a path in a result can name.
//!
//! The rule: every file whose path ends in the reported one is a candidate,
//! and a result credits a test only if one candidate is left. A command that
//! says in plain words where it starts its runners leaves out those that no
//! run from there reports so; nothing else does. What is outside of the project
//! is seen to before: see [`super::outside`]. A pattern, a variable, `make`
//! or a script says nothing, and that a directory has no configuration of a
//! runner proves nothing: a run can start there all the same.

use super::outside::Outside;
use super::parts;
use super::places::joined_commands;
use globset::{GlobBuilder, GlobMatcher};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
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
        /// The files and directories that they are given, from the root, when
        /// there are several.
        several: BTreeSet<String>,
        /// One of them is no plain word, so it can be several.
        pattern: bool,
        /// All that they are given, from the root, patterns as they are
        /// written. None if one of them can be anything.
        within: Vec<String>,
        /// The names in what they are given.
        names: BTreeSet<String>,
    },
    /// It goes to a directory that it does not write out, `cd $DIR`, or
    /// something else starts them: a script, `make`.
    Unsaid,
}

/// The paths of one kind: files, or Python modules by their dotted names.
pub(super) struct Paths {
    ends: Ends,
    /// The paths themselves, with `/` between the parts.
    all: Vec<String>,
    /// The directories at the root.
    tops: HashSet<String>,
    starts: Starts,
    /// What the patterns of `starts` leave, if that is known.
    within: Option<Vec<GlobMatcher>>,
    /// The path of the project itself.
    root: Vec<String>,
    /// What else is in the repository.
    outside: Rc<Outside>,
    known: RefCell<HashMap<(String, bool), Meant>>,
}

impl Paths {
    /// `all` are the paths, in parts.
    pub fn new(all: &[Vec<&str>], starts: Starts, root: Vec<String>) -> Self {
        let within = match &starts {
            Starts::In { within, .. } if !within.is_empty() => within
                .iter()
                .map(|w| Some(GlobBuilder::new(w).build().ok()?.compile_matcher()))
                .collect(),
            _ => None,
        };
        Self {
            within,
            root,
            outside: Rc::default(),
            ends: Ends::new(all.iter().cloned()),
            all: all.iter().map(|p| p.join("/")).collect(),
            tops: all
                .iter()
                .filter(|p| p.len() > 1)
                .map(|p| p[0].to_string())
                .collect(),
            starts,
            known: RefCell::default(),
        }
    }

    /// With what is known of the directories around the project.
    pub fn beside(self, outside: Rc<Outside>) -> Self {
        Self { outside, ..self }
    }

    fn exactly(&self, path: &[&str]) -> Vec<usize> {
        self.ends.exactly(path)
    }

    /// Whether the path of the project ends so.
    fn is_root(&self, end: &[&str]) -> bool {
        let from = self.root.len().checked_sub(end.len());
        from.is_some_and(|from| self.root[from..].iter().eq(end))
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
                self.of_machine(path)
            } else {
                same
            };
        }
        // `../lib/tests/test_a.py`, from where the runner started.
        let up = path.iter().take_while(|p| **p == "..").count();
        let below = &path[up..];
        // A run that starts above the project names its directory first.
        let above = (1..below.len())
            .filter(|&n| self.is_root(&below[..n]))
            .flat_map(|n| self.exactly(&below[n..]));
        let ends = || {
            let mut of = self.ends.at_the_end(below);
            of.extend(above.clone());
            of
        };
        let out = match &self.starts {
            Starts::Unsaid => ends(),
            Starts::In {
                dirs,
                given,
                several,
                pattern,
                ..
            } => {
                let mut at: BTreeSet<usize> = dirs
                    .iter()
                    .filter_map(|dir| {
                        let dir = parts(dir);
                        let from = dir.len().checked_sub(up)?;
                        Some(self.exactly(&[&dir[..from], below].concat()))
                    })
                    .flatten()
                    .collect();
                let is_sure = !at.is_empty() && !report;
                if at.is_empty() {
                    at.extend(ends());
                }
                let other = |to: &String| self.moved(below, to);
                at.extend(several.iter().flat_map(other));
                if *pattern {
                    let last = &below[below.len().saturating_sub(1)..];
                    let same = self.ends.at_the_end(last).into_iter();
                    at.extend(same.filter(|i| self.is_within(*i)));
                }
                if !is_sure {
                    // A runner takes the paths in its report from where the
                    // configuration of what it was given is.
                    let is_given = |i: &usize| dirs.iter().any(|d| self.is_given(*i, d, *given));
                    at.extend(ends().into_iter().filter(is_given));
                }
                at.into_iter().collect()
            }
        };
        // One that starts above the project. A directory that the project
        // has can have a file that is not known here, which no other one is.
        if out.is_empty() && !below.first().is_some_and(|d| self.tops.contains(*d)) {
            return (1..below.len())
                .filter(|&from| self.outside.leads_here(&below[..from], false))
                .flat_map(|from| self.exactly(&below[from..]))
                .collect();
        }
        out
    }
}

impl Paths {
    /// The files that the path of another machine can name. As much of its end
    /// as leads to a file is the project's, or a package was put there alone:
    /// `/app/tests/a.py` can be `svc/tests/a.py`, too. And the project can lie
    /// in a directory of the name of one in it.
    fn of_machine(&self, path: &[&str]) -> Vec<usize> {
        let is = |from: &usize| !self.exactly(&path[*from..]).is_empty();
        let mut ends = (1..path.len()).filter(is);
        let Some(longest) = ends.next() else {
            return Vec::new();
        };
        if !self.outside.leads_here(&path[..longest], true) {
            return Vec::new();
        }
        let mut out = self.ends.at_the_end(&path[longest..]);
        let inside = ends.filter(|&from| self.is_root(&path[longest..from]));
        out.extend(inside.flat_map(|from| self.exactly(&path[from..])));
        out
    }

    /// The files below `to` that pytest can name by `path`: see
    /// [`crate::model::ResultHints::moved_ids`].
    fn moved(&self, path: &[&str], to: &str) -> Vec<usize> {
        let to = parts(to);
        (1..path.len())
            .flat_map(|from| self.exactly(&[&to[..], &path[from..]].concat()))
            .collect()
    }

    /// Whether the patterns of the command can have given the path `i`, or a
    /// directory that it is in. `*` goes over `/` here, as `**` can in a shell.
    fn is_within(&self, i: usize) -> bool {
        let path = &self.all[i];
        self.within.as_ref().is_none_or(|within| {
            let mut above = std::iter::successors(Some(path.as_str()), |p| {
                p.rsplit_once('/').map(|(dir, _)| dir)
            });
            above.any(|p| within.iter().any(|w| w.is_match(p)))
        })
    }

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
            Given::Named => {
                let names = match &self.starts {
                    Starts::In { names, .. } => names,
                    Starts::Unsaid => return true,
                };
                first.is_some_and(|d| names.contains(d))
            }
            Given::Below => below.is_some_and(|p| p.contains('/')),
            Given::Any => true,
        }
    }
}

/// The names in the paths that a runner is given by these words. `pytest
/// --ignore=svc` gives it no `svc`, and what it writes is no directory of
/// tests: `--junitxml=reports/unit.xml`.
fn names_in<'w>(words: &'w [&str]) -> impl Iterator<Item = &'w str> {
    const OTHER: &[&str] = &["ignore", "exclude", "junit", "output", "report", "coverage"];
    // Only these take the word after them. After any other (`--coverage`,
    // `--doctest-ignore-import-errors`) it can be the directory of the tests.
    const TAKES: &[&str] = &[
        "--ignore",
        "--ignore-glob",
        "--exclude",
        "--exclude-dir",
        "--junitxml",
        "--junit-xml",
        "--junit-prefix",
        "--cov-report",
        "--report-log",
        "--json-report-file",
        "--reporter",
        "--reporters",
        "--reporter-option",
        "--reporter-options",
        "--test-reporter",
        "--test-reporter-destination",
        "--output",
        "--output-file",
        "--outputfile",
        "--coveragedirectory",
        "--coveragereporters",
        "--testpathignorepatterns",
        "--coveragepathignorepatterns",
    ];
    let mut other = false;
    let left = words.iter().filter(move |word| {
        let is_flag = word.starts_with('-');
        let flag = word.split('=').next().unwrap_or(word).to_lowercase();
        let is_other = is_flag && OTHER.iter().any(|o| flag.contains(o));
        let drop = is_other || other && !is_flag;
        other = TAKES.contains(&flag.as_str()) && !word.contains('=');
        !drop
    });
    // `-cunit/pytest.ini`.
    let short = |w: &&'w str| w.starts_with('-') && !w.starts_with("--") && w.is_char_boundary(2);
    left.flat_map(move |w| {
        let after = Some(w).filter(|w| w.len() > 2 && short(w)).map(|w| &w[2..]);
        std::iter::once(*w).chain(after)
    })
    .flat_map(|w| {
        // `python -m unittest svc.tests.test_a`.
        let is_module = !w.starts_with('-') && !w.contains(['/', '\\']);
        w.split(move |c: char| "/\\=,:\"'".contains(c) || is_module && c == '.')
    })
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
        return match flag.contains(['$', '`']) {
            true => Given::Any,
            false if is_config && !value.is_empty() => given_by(value),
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

/// The directory that `to` is, from `here`, if that is in the project.
fn go(here: &[String], to: &str) -> Option<Vec<String>> {
    let mut there = here.to_vec();
    for p in parts(to) {
        match p {
            ".." => drop(there.pop()?),
            _ => there.push(p.to_string()),
        }
    }
    Some(there)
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

/// The name of a tool that a word starts, unless it can be a file of the
/// project: `pytest`, `.venv/bin/pytest`, `node_modules/jest/bin/jest.js`.
fn tool(word: &str) -> Option<&str> {
    let word = word.strip_prefix("-m").unwrap_or(word);
    let (dir, name) = word.rsplit_once('/').unwrap_or(("", word));
    if word.contains(COMPUTED) || word.contains(PATTERN) {
        return None;
    }
    if dir.split('/').any(|d| d == "node_modules") {
        let is_script = |end: &&str| ["js", "mjs", "cjs"].contains(end);
        let split = name.rsplit_once('.').filter(|(_, end)| is_script(end));
        return Some(split.map_or(name, |(name, _)| name));
    }
    let is_installed = dir.is_empty()
        || (dir.ends_with("/bin") || dir == "/bin")
            && (dir.starts_with('/') || dir.contains("venv/") || dir.starts_with("vendor/"));
    is_installed.then_some(name)
}

/// The words that a command gives to a test runner that it starts by itself,
/// in the directory it is in. All words before the runner's name must be known: `python3 run.py svc
/// pytest` and `yarn workspace svc jest` start it wherever they want.
fn given_to_runner<'w, 's>(words: &'w [&'s str]) -> Option<&'w [&'s str]> {
    /// What runs tests, or goes on as the command after it.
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
        "gotestsum",
    ];
    /// These start any command, script or task by their other words.
    const BUILDERS: &[(&str, &[&str])] = &[
        ("go", &["test", "vet", "build", "mod", "version"]),
        (
            "cargo",
            &[
                "test", "t", "nextest", "build", "b", "check", "clippy", "fmt",
            ],
        ),
    ];
    /// What starts the command after it, and the word that it needs before.
    /// `yarn jest` and `pdm run pytest` can be a script of the project.
    const BEFORE: &[(&str, &[&str])] = &[
        ("npx", &[]),
        ("bunx", &[]),
        ("uvx", &[]),
        ("env", &[]),
        ("time", &[]),
        ("nice", &[]),
        ("timeout", &[]),
        ("exec", &[]),
        ("command", &[]),
        ("uv", &["run"]),
        ("poetry", &["run"]),
        ("coverage", &["run"]),
        ("bundle", &["exec"]),
        ("npm", &["exec", "x"]),
        ("pnpm", &["exec", "dlx"]),
        ("yarn", &["exec", "dlx"]),
        ("bun", &["x"]),
    ];
    /// Options with a value of their own.
    const VALUES: &[&str] = &[
        "-X",
        "-W",
        "-p",
        "-n",
        "-k",
        "-s",
        "-u",
        "--source",
        "--with",
        "--extra",
        "--group",
        "--python",
        "--package",
        "--import",
        "--require",
        "--loader",
        "--signal",
    ];
    let mut words = words.iter();
    let mut module = false;
    loop {
        let name = tool(words.next()?)?;
        if RUNNERS.contains(&name) {
            return Some(words.as_slice());
        }
        if let Some((_, tasks)) = BUILDERS.iter().find(|(n, _)| *n == name) {
            let task = words.find(|w| !w.starts_with('+'))?;
            return (!module && tasks.contains(task)).then_some(words.as_slice());
        }
        let is_python = name == "py" || name.starts_with("python");
        let is_node = ["node", "deno"].contains(&name);
        let before = BEFORE.iter().find(|(n, _)| *n == name).map(|(_, w)| *w);
        if !is_python && !is_node && before.is_none() {
            return None;
        }
        let mut needs = before.unwrap_or_default();
        module = false;
        loop {
            let mut rest = words.clone();
            let word = *rest.next()?;
            let runs_module = is_python || name == "coverage" && needs.is_empty();
            // `-m pytest` and `-mpytest`, which `tool` knows.
            if word.starts_with("-m") && runs_module {
                if word == "-m" {
                    words = rest;
                }
                module = true;
                break;
            }
            if is_node && word == "--test" {
                return Some(rest.as_slice());
            }
            if word.starts_with('-') {
                if VALUES.contains(&word) {
                    rest.next();
                }
            } else if needs.contains(&word) {
                needs = &[];
            } else if name == "env" && word.contains('=')
                || ["timeout", "nice"].contains(&name)
                    && word.starts_with(|c: char| c.is_ascii_digit())
            {
            } else if !needs.is_empty()
                || name == "coverage"
                || (is_python || is_node) && !word.contains('/')
            {
                return None;
            } else {
                break;
            }
            words = rest;
        }
    }
}

/// The directories, from the root, in which a command starts test runners.
pub(super) fn starts_of(command: &str) -> Starts {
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
    let mut several = BTreeSet::new();
    let mut within = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut anything = false;
    let mut pattern = false;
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
            // `PATH=$PWD/ci:$PATH`: the runner's name can be a script's.
            unsaid |= name == "PATH";
            let options = name.contains("OPT") || name.contains("ARG");
            if elsewhere(&[value]) || (options && !is_plain(value)) {
                return Starts::Unsaid;
            }
            if options {
                names.extend(names_in(&[value]).map(str::to_string));
            }
        }
        if let Some(first) = words.next() {
            let words: Vec<&str> = words.collect();
            let name = |w: &str| parts(w).pop().unwrap_or_default().to_string();
            if first == "cd" {
                let [to] = words[..] else {
                    return Starts::Unsaid;
                };
                // `cd a || cd b`; one in a pipe moves nothing after it.
                let after = commands.get(i + 1).map_or("", |(signs, _)| signs);
                let is_sure = |signs: &str| matches!(signs, "" | "&&" | ";" | "\n");
                if !is_sure(before)
                    || !is_sure(after)
                    || to.starts_with(['/', '-'])
                    || !is_plain(to)
                {
                    return Starts::Unsaid;
                }
                let Some(there) = go(&here, to) else {
                    return Starts::Unsaid;
                };
                here = there;
                by_chance |= before == "&&";
            } else if let Some(to) = given_to_runner(&[&[first], &words[..]].concat()) {
                // `pytest -r a` is about its summary.
                let py = name(first) == "pytest" || words.iter().any(|w| name(w) == "pytest");
                let mut words = words;
                words.retain(|w| !(py && *w == "-r"));
                if elsewhere(&words) || (by_chance && before != "&&") {
                    return Starts::Unsaid;
                }
                given = to.iter().map(|w| given_by(w)).fold(given, Given::max);
                names.extend(names_in(to).map(str::to_string));
                let paths = to.iter().filter(|w| !w.starts_with('-'));
                for w in paths {
                    let path = go(&here, w.split("::").next().unwrap_or(w));
                    anything |= given_by(w) == Given::Any || w.contains(COMPUTED);
                    pattern |= !is_plain(w);
                    within.push(path.unwrap_or_default().join("/"));
                }
                let flags = to.iter().filter(|w| w.starts_with('-'));
                anything |= flags.clone().any(|w| given_by(w) != Given::Named);
                let named = to.iter().filter(|w| !w.starts_with('-') && is_plain(w));
                let mut named: BTreeSet<String> = named
                    .filter_map(|w| go(&here, w.split("::").next().unwrap_or(w)))
                    .map(|to| to.join("/"))
                    .collect();
                if named.len() > 1 {
                    several.append(&mut named);
                }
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
                return Starts::Unsaid;
            };
            (here, by_chance) = before;
            closed -= 1;
        }
    }
    match unsaid || out.is_empty() {
        true => Starts::Unsaid,
        false => Starts::In {
            dirs: out,
            given,
            several,
            pattern: pattern || anything,
            within: match anything || within.iter().any(String::is_empty) {
                true => Vec::new(),
                false => within,
            },
            names,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> Vec<String> {
        ["home", "lib"].map(String::from).into()
    }

    #[test]
    fn a_command_says_where_its_runner_starts() {
        let said = |command: &str| match starts_of(command) {
            Starts::In { dirs, given, .. } => Some((dirs, given)),
            Starts::Unsaid => None,
        };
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
            ("python3 -X dev -W error -m pytest -v", &[""]),
            ("python3.12 -m coverage run --source pay -m pytest", &[""]),
            ("coverage run -m pytest", &[""]),
            ("uv run --with x -- pytest", &[""]),
            ("poetry run python -m pytest", &[""]),
            (".venv/bin/pytest && .venv/bin/python -m pytest", &[""]),
            ("env A=1 timeout -k 5 60 /usr/bin/python3 -m pytest", &[""]),
            ("npx -y jest && pnpm exec jest && bundle exec rspec", &[""]),
            ("node --experimental-x node_modules/jest/bin/jest.js", &[""]),
            ("node --import tsx --test test/a.js", &[""]),
            ("cd svc && node_modules/.bin/vitest run", &["svc"]),
            ("go vet ./... && go test ./... && pytest", &[""]),
            ("cargo +nightly test && pytest", &[""]),
        ] {
            let dirs = dirs.iter().map(|s| s.to_string()).collect();
            let given = Given::Named;
            assert_eq!(said(command), Some((dirs, given)), "{command}");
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
            assert_eq!(said(&command), Some((dirs, given)), "{command}");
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
            // Every wrapper, whatever the words after it are.
            "python3 run_in.py svc pytest",
            "python3 run_in.py -m pytest",
            "python3 -X dev ci/run.py svc python3 -m pytest",
            "python3 -m run_in svc pytest",
            "node run.js svc jest",
            "node run.js --test",
            "ruby run.rb rspec",
            "./pytest",
            "ci/pytest svc",
            "./uv run pytest",
            "npx lerna exec -- jest",
            "pnpm recursive exec jest",
            "yarn workspace svc jest",
            "yarn workspaces run jest",
            "yarn jest",
            "pdm run pytest",
            "uv run ci.py pytest",
            "uv run --with pytest ci.py",
            "coverage run ci.py pytest",
            "env -S 'sh run.sh' pytest",
            "timeout 60 sh run.sh pytest",
            "go run ./ci pytest",
            "go generate ./... && pytest",
            "cargo xtask pytest",
            "PATH=$PWD:$PATH pytest",
            "$RUN pytest",
            "docker run app pytest",
            "eval 'cd svc && pytest'",
        ] {
            assert_eq!(starts_of(command), Starts::Unsaid, "{command}");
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
        let meant = |command: Option<&str>, path: &str, report: bool| {
            let command = command.unwrap_or_default();
            let mut starts = starts_of(command);
            // As when pytest's ids are where they say.
            if let Starts::In {
                several, pattern, ..
            } = &mut starts
            {
                *pattern = false;
                several.clear();
            }
            let paths = Paths::new(&all, starts, root());
            let of = paths.meant(&parts(path), path.starts_with('/'), report);
            of.iter().map(|&i| files[i]).collect::<Vec<_>>()
        };
        let (a, svc_a, lib_a) = (
            "tests/test_a.py",
            "svc/tests/test_a.py",
            "lib/tests/test_a.py",
        );
        let every = &[a, lib_a, svc_a][..];
        for (command, path, report, says) in [
            (Some("pytest"), a, false, &[a][..]),
            (Some("pytest"), a, true, &[a]),
            (Some("cd svc && pytest"), a, false, &[svc_a]),
            (Some("cd svc && pytest"), a, true, &[svc_a]),
            (Some("pytest; cd svc && pytest"), a, false, &[a, svc_a]),
            // A configuration can be in what it was given, whether one is
            // known there or not.
            (Some("pytest svc"), a, true, &[a, svc_a]),
            (Some("pytest lib"), a, true, &[a, lib_a]),
            (Some("pytest --ignore=lib --ignore svc"), a, true, &[a]),
            (Some("pytest --ignore=lib/x lib"), a, true, &[a, lib_a]),
            // A switch takes no word, whatever its name has in it.
            (
                Some("pytest --doctest-ignore-import-errors svc"),
                a,
                true,
                &[a, svc_a],
            ),
            (Some("pytest --json-report svc"), a, true, &[a, svc_a]),
            (Some("jest --coverage svc"), a, true, &[a, svc_a]),
            (Some("pytest --junit-xml svc/o.xml"), a, true, &[a]),
            (Some("pytest */tests"), a, true, every),
            // What it prints starts where it was started.
            (Some("pytest */tests"), a, false, &[a]),
            (Some("cd lib && pytest */tests"), a, true, &[lib_a]),
            (Some("cd lib && pytest ../svc/tests"), a, true, every),
            (Some("cd lib && pytest ../tests"), a, true, every),
            (Some("cd lib && pytest ../tests"), a, false, &[lib_a]),
            (
                Some("cd lib && pytest ../tests"),
                "../tests/test_a.py",
                false,
                &[a],
            ),
            (
                Some("cd lib && pytest ../svc/tests"),
                "../svc/tests/test_a.py",
                false,
                &[svc_a],
            ),
            // One that is not where the command says.
            (Some("cd new && pytest"), a, false, every),
            (Some("cd $DIR && pytest"), a, true, every),
            (Some("make test"), a, true, every),
            (Some("make test"), "../tests/test_a.py", true, every),
            (None, a, false, every),
            (None, svc_a, false, &[svc_a]),
            (None, "tests/test_b.py", false, &["svc/tests/test_b.py"]),
            // The longest end; `/ci/lib` can be the project, too.
            (None, "/ci/svc/tests/test_a.py", false, &[svc_a]),
            (None, "/ci/lib/tests/test_a.py", false, &[a, lib_a]),
            (
                None,
                "/ci/svc/tests/test_b.py",
                false,
                &["svc/tests/test_b.py"],
            ),
            // Any of them can have been put at `/ci/x`.
            (None, "/ci/x/tests/test_a.py", false, &[a, lib_a, svc_a]),
            // A name in another word gives no directory.
            (
                Some("pytest --junitxml=svc.xml"),
                "tests/test_a.py",
                true,
                &[a],
            ),
            (
                Some("pytest --junitxml out/svc/a.xml"),
                "tests/test_a.py",
                true,
                &[a],
            ),
            (
                Some("pytest -k svcs --lib=x"),
                "tests/test_a.py",
                true,
                &[a],
            ),
            (
                Some("python -m unittest svc.tests"),
                "tests/test_a.py",
                true,
                &[a, svc_a],
            ),
            (
                Some("pytest -csvc/pytest.ini"),
                "tests/test_a.py",
                true,
                &[a, svc_a],
            ),
            // Started above the project, whose directory is `lib`.
            (Some("cd .. && pytest lib"), lib_a, false, &[a, lib_a]),
            (
                Some("cd .. && pytest lib"),
                "home/lib/tests/test_c.py",
                false,
                &["tests/test_c.py"],
            ),
            (
                Some("pytest ../lib/tests"),
                "../lib/tests/test_a.py",
                false,
                &[a, lib_a],
            ),
            (Some("pytest lib"), lib_a, false, &[lib_a]),
            (None, "ci/tests/test_c.py", false, &["tests/test_c.py"]),
            // A file of `svc` that is not known, and none of the root.
            (None, "svc/tests/test_c.py", false, &[]),
            (None, "tests/test_z.py", false, &[]),
        ] {
            let (mut found, mut says) = (meant(command, path, report), says.to_vec());
            found.sort();
            says.sort();
            assert_eq!(found, says, "{command:?} {path}");
        }
    }

    #[test]
    fn a_pattern_leaves_the_files_that_it_can_give() {
        let files = [
            "tests/test_a.py",
            "svc/pay/test_a.py",
            "svc/cart/test_a.py",
            "lib/test_a.py",
        ];
        let all: Vec<Vec<&str>> = files.iter().map(|f| parts(f)).collect();
        for (words, left) in [
            ("svc/*", &[1, 2][..]),
            ("./svc/*/test_a.py::test_x", &[1, 2]),
            ("svc/[a-c]* lib", &[2, 3]),
            ("svc/[!a-c]*", &[1]),
            ("*", &[0, 1, 2, 3]),
            ("svc/* $MORE", &[0, 1, 2, 3]),
            ("svc/* {lib,tests}", &[0, 1, 2, 3]),
            ("svc/* -c */pytest.ini", &[1, 2]),
            ("svc/* --config=$INI", &[0, 1, 2, 3]),
            ("svc/* && pytest", &[1, 2]),
        ] {
            let command = format!("pytest {words}");
            let paths = Paths::new(&all, starts_of(&command), root());
            // The directory is that of a neighbour.
            let of = paths.meant(&["svc", "none", "test_a.py"], false, false);
            assert_eq!(*of, left, "{command}");
        }
    }
}
