//! Per-test execution evidence parsed from test-runner output.
//!
//! A passing suite exit code only proves that *something* passed. A mapped test
//! that was never compiled (for example a Rust file missing its `mod` line) or
//! never collected must not count as evidence. This module recognises runner
//! output formats that name each executed test and records which tests were
//! observed passing, failing or ignored.
//!
//! Only formats that list every executed test are parsed. When the output uses
//! a format that does not name individual tests (pytest without `-v`, Jest or
//! Vitest default reporters), no per-test evidence is produced and the verifier
//! reports that limitation instead of guessing.

use crate::model::{LocatedResult, ObservedTests, ResultHints};
use crate::plain::plain;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Parses per-test outcomes from combined runner output.
///
/// Returns `None` when no recognised per-test line is present.
pub fn parse_observed_tests(stdout: &str, stderr: &str, complete: bool) -> Option<ObservedTests> {
    parse_observed_tests_in(None, stdout, stderr, complete)
}

/// [`parse_observed_tests`] of a command that ran in `root`, whose go.mod
/// files and paths tell which package or file a result is from.
pub fn parse_observed_tests_in(
    root: Option<&Path>,
    stdout: &str,
    stderr: &str,
    complete: bool,
) -> Option<ObservedTests> {
    parse_plain(root, None, &plain(stdout), &plain(stderr), complete)
}

/// [`parse_observed_tests_in`] of an output of `command` that has been cleaned.
/// It is empty for a run on another machine or on a copy.
pub(crate) fn parse_plain(
    root: Option<&Path>,
    command: Option<&str>,
    stdout: &str,
    stderr: &str,
    complete: bool,
) -> Option<ObservedTests> {
    let of = root.zip(command).filter(|_| stdout.contains("rootdir: "));
    let is_far = |(root, command): (&Path, &str)| {
        command.is_empty() || crate::observed_match::runs_elsewhere(command, root)
    };
    let mut found = Found {
        is_far: of.is_some_and(is_far),
        ..Found::default()
    };
    let tap = stdout.contains("TAP version") || stderr.contains("TAP version");
    let binaries = cargo_binaries(stdout, stderr);
    for text in [stdout, stderr] {
        found.read(root, text, tap, &binaries);
    }
    found.finish(root, complete)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Outcome {
    Passed,
    Failed,
    Ignored,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Ignored => "ignored",
        }
    }
}

/// A test binary as Cargo names it.
#[derive(Debug, Clone)]
struct Binary {
    file: String,
    krate: String,
    /// With the hash that tells two of the same name apart.
    exe: String,
    /// Its package, where the path says that and the crate is not called so.
    package: Option<String>,
}

/// Where a result says that its test is: a file and what it is within.
type Place = (String, Vec<String>);

#[derive(Default)]
struct Found {
    /// How many results of TAP say that they are tests, and how many do not
    /// say what they are.
    typed: (usize, usize),
    formats: BTreeSet<&'static str>,
    passed: Vec<String>,
    failed: Vec<String>,
    ignored: Vec<String>,
    located: BTreeMap<(String, String, Vec<String>, &'static str), u32>,
    /// Tests whose last result is a failure, and those that passed after one.
    failing: BTreeSet<(String, String, Vec<String>)>,
    passed_again: BTreeSet<(String, String, Vec<String>)>,
    /// By binary or package, what it has reported already.
    ran: std::collections::HashSet<(String, String, Outcome)>,
    pytest: Pytest,
    /// The results of output in which two tests can have one name and place,
    /// and the paths of the suites that TAP says were skipped as a whole.
    by_place: Vec<(String, Outcome, Place)>,
    skipped_whole: std::collections::HashSet<Place>,
    /// Whether a test of a Go package only had subtests that were skipped, in
    /// the last block that has it.
    hollow: HashMap<(String, String), bool>,
    /// A `rootdir` that is not here can be one of another machine.
    is_far: bool,
    /// Skipped subtests that are given by their line.
    skipped_at: Vec<LocatedResult>,
}

impl ObservedTests {
    /// Redacts the credentials that a name holds, as when one is the
    /// parameter of a test. Names that differ stay different.
    pub fn redact(&mut self) {
        let mut hidden: BTreeMap<String, String> = BTreeMap::new();
        let mut used: BTreeMap<String, usize> = BTreeMap::new();
        let mut redact = |s: &mut String| {
            let shown = crate::exec::redact_secrets(s);
            if shown == *s {
                return;
            }
            *s = hidden
                .entry(s.clone())
                .or_insert_with(|| {
                    let n = used.entry(shown.clone()).or_default();
                    *n += 1;
                    if *n == 1 {
                        shown
                    } else {
                        format!("{shown} #{n}")
                    }
                })
                .clone();
        };
        for names in [&mut self.passed, &mut self.failed, &mut self.ignored] {
            names.iter_mut().for_each(&mut redact);
        }
        for r in &mut self.located {
            redact(&mut r.name);
            redact(&mut r.file);
            r.within.iter_mut().for_each(&mut redact);
            r.suites.iter_mut().for_each(&mut redact);
        }
    }
}

/// What pytest says of subtests. It prints a unittest's without the test
/// that they are in, or gives only their number.
#[derive(Default)]
struct Pytest {
    /// The id on a line of its own, whose result comes later.
    open: Option<String>,
    /// Tests that had such a line.
    with_subtests: Vec<String>,
    /// Skips that are listed, and those that the last line counts.
    listed: usize,
    counted: usize,
    /// How many tests are named, whether by lines that name each one, and
    /// how many ran by the last line.
    named: usize,
    lists_all: bool,
    ran: usize,
    /// Results without a header before them that puts the `rootdir` at the
    /// root of the project.
    moved: bool,
    unplaced: bool,
    /// See [`ResultHints::sessions`], and the paths of all others.
    sessions: Vec<BTreeSet<String>>,
    other_paths: BTreeSet<String>,
    /// See [`ResultHints::rootdirs`] and [`ResultHints::passes`].
    rootdirs: BTreeSet<PathBuf>,
    passes: BTreeMap<String, u32>,
    runs: Vec<PytestRun>,
}

/// The `rootdir` of a run of pytest, as seen from the project.
#[derive(Default)]
struct RootDir {
    /// The way to it if it is below the project: `svc/`.
    prefix: String,
    /// The same if it is there and beside it, `../b/`, and where it is.
    beside: Option<(String, PathBuf)>,
}

impl RootDir {
    fn new(root: &Path, dir: &Path) -> Self {
        Self {
            prefix: below(root, dir).unwrap_or_default(),
            beside: beside(root, dir),
        }
    }

    fn is_known(&self) -> bool {
        !self.prefix.is_empty() || self.beside.is_some()
    }

    /// An id from the root of the project: see [`pytest_id`].
    fn id(&self, root: Option<&Path>, id: &str) -> String {
        if let Some((way, dir)) = &self.beside {
            let file = id.split("::").next().unwrap_or_default();
            if !id.starts_with("../") && (dir.join(file).is_file() || !dir.exists()) {
                return format!("{way}{id}");
            }
        }
        pytest_id(root, &self.prefix, id)
    }
}

/// Whether a directory that is not there was one of this machine: below that
/// for temporary files, or one that has the project, too. That of a container
/// or of another machine (`/app`, `/ci/work`) is none.
fn was_here(root: &Path, dir: &Path) -> bool {
    // Below `/home`, there is more than this project.
    let mut above = root.ancestors().skip(1);
    let is_above = above.any(|d| d.ancestors().count() > 2 && dir.starts_with(d));
    let temp = "/tmp /var/tmp /var/folders /private/tmp /private/var/folders /dev/shm /run /opt";
    let is_temp = temp.split(' ').any(|d| dir.starts_with(d));
    let is_near = is_above || is_temp || dir.starts_with(std::env::temp_dir());
    is_near && dir.is_absolute() && !dir.exists()
}

/// The way to `dir` from `root`, when it is or was there and neither is in the
/// other.
fn beside(root: &Path, dir: &Path) -> Option<(String, PathBuf)> {
    let root = crate::paths::canonicalize(root).ok()?;
    let gone = || was_here(&root, dir).then(|| dir.to_path_buf());
    let dir = crate::paths::canonicalize(dir).ok().or_else(gone)?;
    if root.starts_with(&dir) || dir.starts_with(&root) {
        return None;
    }
    let shared = root.ancestors().find(|a| dir.starts_with(a))?;
    let up = root.strip_prefix(shared).ok()?.components().count();
    let down = dir.strip_prefix(shared).ok()?;
    let down = down.to_string_lossy().replace('\\', "/");
    Some((format!("{}{down}/", "../".repeat(up)), dir))
}

/// The runs of pytest in a text, each from its header to its last line.
///
/// Its ids start where it was started, and `rootdir` does not say where that
/// was: with a configuration in the root, one that is started in a package has
/// the root there, too. Only when that is the root are all ids where they say:
/// see [`ResultHints::moved_ids`].
#[derive(Default)]
struct Sessions {
    open: bool,
    at_root: bool,
    /// The files of its ids, and the ids that passed.
    paths: BTreeSet<String>,
    passed: BTreeSet<String>,
    done: Vec<BTreeSet<String>>,
    others: BTreeSet<String>,
    /// Results outside a run, or a run in another: the lines of two can stand
    /// among each other.
    mixed: bool,
    /// A run began in another: nobody knows whose lines are whose.
    at_once: bool,
    /// How often each id passed in this run, by its line and in the summary at
    /// the end.
    counts: BTreeMap<String, [u32; 2]>,
    listed: bool,
    run: PytestRun,
    runs: Vec<PytestRun>,
    passes: BTreeMap<String, u32>,
}

/// What one run of pytest says of its ids.
#[derive(Default)]
struct PytestRun {
    /// Its `rootdir` is that of the project or below it.
    is_own: bool,
    /// The `rootdir` that it prints, and whether the project has it: with
    /// `-q` or `--no-header`, an id can be of any directory.
    rootdir: Option<String>,
    is_placed: bool,
    passed: BTreeSet<String>,
    skipped: BTreeSet<String>,
    /// Where a skip is whose test is not named, `SKIPPED [1] tests/a.py:11`:
    /// the file, the directory of a `conftest.py`, or all for another file.
    unnamed: BTreeSet<String>,
}

/// The ids with a skip and a pass that are not known to be of one test: both
/// in one run, or in two of which the one with the pass does not say where it
/// is. One that passed in a run of a known place without a skip is none.
fn both_in_pytest(root: Option<&Path>, runs: &[PytestRun]) -> BTreeSet<String> {
    /// More runs with a skip than this are not looked at one by one.
    const MOST: usize = 50;
    let base = |id: &str| id.split('[').next().unwrap_or(id).to_string();
    // The runs that skipped an id, those that skipped a row of it, and those
    // that skipped something in a file.
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, run) in runs.iter().enumerate() {
        for id in &run.skipped {
            by_id.entry(id.clone()).or_default().push(i);
            if id.contains('[') {
                by_id.entry(base(id) + "[").or_default().push(i);
            }
        }
        for file in &run.unnamed {
            by_file.entry(file).or_default().push(i);
        }
    }
    let (mut clean, mut out) = (BTreeSet::new(), BTreeSet::new());
    if by_id.is_empty() && by_file.is_empty() {
        return out;
    }
    let beside = crate::observed_match::beside(root);
    for (i, run) in runs.iter().enumerate() {
        for id in &run.passed {
            if run.skipped.contains(id) {
                out.insert(id.clone());
                continue;
            }
            // Two runs with one `rootdir` are of one project, unless it is
            // above this one and another below it has such a file.
            let file = id.split("::").next().unwrap_or(id);
            let is_other = |n: &usize| {
                let is_one = run.rootdir.is_some() && runs[*n].rootdir == run.rootdir;
                *n != i && !(is_one && (run.is_own || !beside(file)))
            };
            let of = |found: Option<&Vec<usize>>, unless_passed: bool| {
                found.is_some_and(|all| {
                    let mut all_here = all.iter().take(MOST);
                    all.len() > MOST
                        || all_here.any(|n| {
                            is_other(n) && !(unless_passed && runs[*n].passed.contains(id))
                        })
                })
            };
            let base = base(id);
            let rows = if id.contains('[') { base } else { base + "[" };
            let starts = file.match_indices('/').map(|(i, _)| i + 1);
            let mut around = starts.chain([0, file.len()]).map(|i| &file[..i]);
            let is_unclear = !run.is_placed
                && (of(by_id.get(id), false)
                    || of(by_id.get(&rows), false)
                    || around.any(|place| of(by_file.get(place), true)));
            match is_unclear {
                true => out.insert(id.clone()),
                false => run.is_placed && clean.insert(id.clone()),
            };
        }
    }
    out.retain(|id| !clean.contains(id));
    out
}

impl Sessions {
    fn line(&mut self, line: &str) {
        if let Some(file) = pytest_skip_at(line) {
            let file = file.replace('\\', "/");
            let (dir, name) = file.split_at(file.rfind('/').map_or(0, |i| i + 1));
            let place = match name {
                "conftest.py" if !dir.starts_with("..") => dir,
                _ if name.starts_with("test") || name.ends_with("_test.py") => &file,
                _ => "",
            };
            self.run.unnamed.insert(place.to_string());
        }
        // With `-qq` a run has no last line, and one such list.
        if line.contains(" short test summary info ") && std::mem::replace(&mut self.listed, true) {
            self.settle(None);
            self.listed = true;
        }
        let begins = line.contains(" test session starts ");
        self.at_once |= begins && (self.open || !line.starts_with('='));
        if begins && line.starts_with('=') {
            self.mixed |= self.open;
            self.open = true;
            self.at_root = false;
            self.settle(None);
        } else if let Some(passed) = pytest_end(line) {
            self.settle((!self.at_once).then_some(passed));
            self.mixed |= !self.open;
            self.open = false;
            let paths = std::mem::take(&mut self.paths);
            // It lists all that it counts, and no other one's.
            let all = std::mem::take(&mut self.passed).len() == passed;
            match self.at_root && all && !paths.is_empty() {
                true => self.done.push(paths),
                false => self.others.extend(paths),
            }
        }
    }

    fn id(&mut self, id: &str, passed: bool) {
        let file = id.split("::").next().unwrap_or_default();
        self.mixed |= !self.open;
        self.paths.insert(file.to_string());
        if passed {
            self.passed.insert(id.to_string());
        }
    }

    /// `-v -rA` has each result on two lines.
    fn result(&mut self, line: &str, id: &str, outcome: Outcome) {
        let of_summary = |w: &&str| line.trim_start().starts_with(w);
        let listed = ["PASSED ", "XPASS "].iter().any(of_summary);
        if outcome == Outcome::Passed {
            self.counts.entry(id.to_string()).or_default()[usize::from(listed)] += 1;
        } else if outcome == Outcome::Ignored {
            self.run.skipped.insert(id.to_string());
        }
    }

    fn placed(&mut self, rootdir: &str, from: &RootDir) {
        self.run.rootdir = Some(rootdir.to_string());
        self.run.is_own = self.at_root || !from.prefix.is_empty();
        self.run.is_placed = self.at_root || from.is_known();
    }

    /// A run is over. Its passes count if they are as many as its last line
    /// says: a log that is printed again has more, and what follows has none.
    fn settle(&mut self, passed: Option<usize>) {
        self.listed = false;
        let mut run = std::mem::take(&mut self.run);
        let counts = std::mem::take(&mut self.counts);
        let all: u32 = counts.values().map(|[a, b]| a.max(b)).sum();
        let is_whole = passed == Some(all as usize);
        for (id, [by_line, listed]) in counts {
            let n = by_line.max(listed);
            if n > 1 && is_whole {
                let most = self.passes.entry(id.clone()).or_default();
                *most = n.max(*most);
            }
            run.passed.insert(id);
        }
        self.runs.push(run);
    }

    fn end(mut self, found: &mut Pytest) {
        self.settle(None);
        found.passes.append(&mut self.passes);
        found.runs.append(&mut self.runs);
        self.others.append(&mut self.paths);
        match self.mixed || self.open {
            true => self.others.extend(self.done.into_iter().flatten()),
            false => found.sessions.append(&mut self.done),
        }
        found.other_paths.append(&mut self.others);
    }
}

impl Found {
    fn add(&mut self, format: &'static str, name: &str, outcome: Outcome, place: &Place) {
        self.formats.insert(format);
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if !place.0.is_empty() || !place.1.is_empty() {
            let key = (
                name.to_string(),
                place.0.clone(),
                place.1.clone(),
                outcome.word(),
            );
            *self.located.entry(key).or_default() += 1;
        }
        let key = || (name.to_string(), place.0.clone(), place.1.clone());
        if outcome == Outcome::Failed {
            self.passed_again.remove(&key());
            self.failing.insert(key());
        } else if outcome == Outcome::Passed && !self.failing.is_empty() {
            self.passed_again.extend(self.failing.take(&key()));
        }
        match outcome {
            Outcome::Passed => self.passed.push(name.to_string()),
            Outcome::Failed => self.failed.push(name.to_string()),
            Outcome::Ignored => self.ignored.push(name.to_string()),
        }
    }

    fn read(&mut self, root: Option<&Path>, text: &str, tap: bool, binaries: &[Option<Binary>]) {
        let nowhere = Place::default();
        // libtest: which binary printed the block, and how many there were.
        let mut binary = nowhere.clone();
        let mut exe = "";
        let place = |b: &Binary| {
            let within = [Some(b.krate.clone()), b.package.clone()];
            (b.file.clone(), within.into_iter().flatten().collect())
        };
        let mut blocks = 0usize;
        // go test: a package's results come before the line that names it.
        let mut of_package: Vec<(String, Outcome)> = Vec::new();
        let mut ended = false;
        // Those that have begun and not ended. One that starts its own binary
        // has what that prints in it, with an end of its own.
        let mut running: BTreeSet<&str> = BTreeSet::new();
        let mut modules: Option<Vec<(String, String)>> = None;
        // pytest: its `rootdir`, and whether it is that of the project.
        let mut from = RootDir::default();
        let mut at_root = false;
        let mut sessions = Sessions::default();
        let mut nesting = Tap::default();
        // Go tests that were seen to start, and what libtest has begun to say.
        let mut started: BTreeSet<&str> = BTreeSet::new();
        let mut open = OpenLibtest::default();
        let mut mixed = Mixed::default();
        let mut events = crate::go_json::Packages::default();
        for line in text.lines() {
            let line = line.trim_end();
            match events.line(line) {
                crate::go_json::Line::Other => {}
                crate::go_json::Line::Event => continue,
                crate::go_json::Line::End(package, results) => {
                    let modules = modules.get_or_insert_with(|| go_modules(root));
                    self.go_package(modules, &package, results, false);
                    continue;
                }
            }
            sessions.line(line);
            // What another run prints without a header is of no known place.
            if (at_root || from.is_known()) && pytest_end(line).is_some() {
                (from, at_root) = (RootDir::default(), false);
            }
            // What `go test -c` made ends in it, and names no package.
            ended |= matches!(line, "PASS" | "FAIL");
            if let Some(name) = go_start(line) {
                let is_top = !name.contains('/');
                if std::mem::take(&mut ended) && is_top && running.is_empty() {
                    self.go_package(&[], "", std::mem::take(&mut of_package), true);
                }
                if is_top {
                    running.insert(name);
                }
                started.insert(name);
            }
            if let Some((name, outcome)) = open.next(line) {
                mixed.seen(name, outcome);
                let of = (exe.to_string(), name.to_string(), outcome);
                if exe.is_empty() || self.ran.insert(of) {
                    self.add("libtest", name, outcome, &binary);
                }
            }
            if line.contains(" ... ") {
                mixed.line(line);
            }
            if let Some(b) = cargo_binary(line) {
                binary = b.as_ref().map(place).unwrap_or_default();
                exe = if b.is_some() { line } else { "" };
            } else if is_libtest_block(line) {
                if let Some(b) = binaries.get(blocks) {
                    binary = b.as_ref().map(place).unwrap_or_default();
                    exe = b.as_ref().map_or("", |b| b.exe.as_str());
                }
                blocks += 1;
                mixed = Mixed::default();
            } else if line.starts_with("test result: ") {
                for (name, outcome) in std::mem::take(&mut mixed).end(line) {
                    let of = (exe.to_string(), name.to_string(), outcome);
                    if exe.is_empty() || self.ran.insert(of) {
                        self.add("libtest", name, outcome, &binary);
                    }
                }
            } else if let Some((name, outcome)) = parse_libtest(line) {
                mixed.seen(name, outcome);
                // Names are unique in a binary: a second result of one is the
                // same test, run again.
                if exe.is_empty()
                    || self
                        .ran
                        .insert((exe.to_string(), name.to_string(), outcome))
                {
                    self.add("libtest", name, outcome, &binary);
                }
            } else if let Some((name, outcome)) =
                parse_go_test(line).or_else(|| glued_go_test(line, &started))
            {
                of_package.push((name.to_string(), outcome));
                running.remove(name);
                ended = false;
            } else if let Some(package) = go_package(line).filter(|_| !of_package.is_empty()) {
                let modules = modules.get_or_insert_with(|| go_modules(root));
                started.clear();
                running.clear();
                self.go_package(modules, package, std::mem::take(&mut of_package), true);
            } else if let Some(dir) = line.strip_prefix("rootdir: ") {
                let dir = dir.split(", ").next().unwrap_or(dir).trim();
                from = root
                    .map(|r| RootDir::new(r, Path::new(dir)))
                    .filter(|f| !self.is_far || f.beside.as_ref().is_none_or(|b| b.1.exists()))
                    .unwrap_or_default();
                at_root = root.is_some_and(|r| is_same(r, Path::new(dir)));
                let there = root.and_then(|_| crate::paths::canonicalize(Path::new(dir)).ok());
                let gone = || Some(from.beside.as_ref()?.1.clone());
                self.pytest.rootdirs.extend(there.or_else(gone));
                sessions.at_root = at_root;
                sessions.placed(dir, &from);
            } else if let Some(sub) = parse_subtest(line) {
                let id = sub.id.map(|id| from.id(root, id));
                if let Some(id) = id {
                    sessions.id(&id, false);
                }
                self.pytest_subtest(root, &from, &sub);
            } else if let Some((name, outcome)) = parse_pytest(line) {
                let name = from.id(root, name);
                self.pytest.moved |= !at_root;
                self.pytest.unplaced |= !at_root && !from.is_known();
                // It counts one that was to fail apart.
                let as_expected = !line.split_whitespace().any(|w| w == "XPASS");
                sessions.id(&name, outcome == Outcome::Passed && as_expected);
                sessions.result(line, &name, outcome);
                // pytest does not count an expected failure as a skip.
                let expected = line.split_whitespace().any(|w| w == "XFAIL");
                if outcome == Outcome::Ignored && !line.starts_with("SKIPPED") && !expected {
                    self.pytest.listed += 1;
                }
                if self.pytest.open.take().is_some_and(|id| id == name) {
                    self.pytest.with_subtests.push(name.clone());
                }
                // Without `-v`, `-ra` names what did not just pass.
                const NAMED: [&str; 4] = ["XFAIL ", "XPASS ", "SKIPPED ", "FAILED "];
                self.pytest.lists_all |= !NAMED.iter().any(|w| line.starts_with(w));
                self.pytest.named += 1;
                self.add("pytest", &name, outcome, &nowhere);
            } else if let Some(id) = bare_pytest_id(line) {
                let id = from.id(root, id);
                sessions.id(&id, false);
                self.pytest.open = Some(id);
            } else if let Some(n) = pytest_skipped_modules(line) {
                self.pytest.listed += n;
            } else if let Some((skips, others)) = pytest_sum(line) {
                self.pytest.counted += skips;
                self.pytest.ran += others;
            } else if tap {
                nesting.line(line, self);
            }
        }
        self.go_package(&[], "", of_package, true);
        for (package, results) in events.rest() {
            let modules = modules.get_or_insert_with(|| go_modules(root));
            self.go_package(modules, &package, results, false);
        }
        sessions.end(&mut self.pytest);
        nesting.flush(self);
        self.typed.0 += nesting.typed;
        self.typed.1 += nesting.untyped;
    }

    /// What the tests of a Go package did, when it has ended. In plain text a
    /// test can have printed all of that, so another block of the package says
    /// nothing of what this one skipped; an event has its own package.
    fn go_package(
        &mut self,
        modules: &[(String, String)],
        package: &str,
        mut results: Vec<(String, Outcome)>,
        is_text: bool,
    ) {
        let dir = package_dir(modules, package).unwrap_or_default();
        let within = Some(package.to_string()).filter(|p| !p.is_empty());
        let place = (dir, within.into_iter().collect());
        // A test prints what it likes, also a line of another's pass: the
        // test that was skipped did not.
        let skipped: BTreeSet<String> = results
            .iter()
            .filter(|(_, o)| *o == Outcome::Ignored)
            .map(|(n, _)| n.clone())
            .collect();
        results.retain(|(n, o)| *o != Outcome::Passed || !skipped.contains(n));
        // A package that is tested again has the same tests again. Two lines
        // of one run are two tests: of `package a` and of `package a_test`.
        // One whose every subtest was skipped passes, and is as good as skipped
        // where another block of the package has it, too.
        let paths: Vec<_> = { results.iter() }
            .filter(|_| is_text)
            .map(|(n, o)| (n.clone(), *o != Outcome::Ignored))
            .collect();
        for ((name, _), hollow) in paths.iter().zip(crate::observed_match::hollow(&paths, '/')) {
            let before = self
                .hollow
                .insert((package.to_string(), name.clone()), hollow);
            if before.is_some_and(|before| before != hollow) {
                self.by_place
                    .push((name.clone(), Outcome::Ignored, place.clone()));
            }
        }
        let before: Vec<bool> = results
            .iter()
            .map(|(n, o)| self.ran.contains(&(package.to_string(), n.clone(), *o)))
            .collect();
        for ((name, outcome), again) in results.into_iter().zip(before) {
            if again {
                continue;
            }
            self.add("go-test", &name, outcome, &place);
            if is_text {
                self.by_place.push((name.clone(), outcome, place.clone()));
                // It can be the one that passed where no package is named.
                let anywhere = (name.clone(), outcome, Place::default());
                self.by_place
                    .extend((outcome == Outcome::Ignored).then_some(anywhere));
            }
            self.ran.insert((package.to_string(), name, outcome));
        }
    }

    fn pytest_subtest(&mut self, root: Option<&Path>, from: &RootDir, sub: &Subtest<'_>) {
        // The summary has those that failed as expected without the others.
        self.pytest.lists_all |= sub.by_line || !sub.as_expected;
        let known = sub.id.is_some() || sub.at.is_some() || sub.of_open;
        if sub.outcome == Outcome::Ignored && !sub.as_expected && known {
            self.pytest.listed += sub.times;
        }
        let nowhere = Place::default();
        let id = match (sub.id, sub.at) {
            (Some(id), _) => from.id(root, id),
            (None, Some((file, line))) => {
                self.formats.insert("pytest");
                self.skipped_at.push(LocatedResult {
                    name: format!("[subtest {}]", sub.title),
                    file: from.id(root, file),
                    within: Vec::new(),
                    suites: Vec::new(),
                    outcome: sub.outcome.word().to_string(),
                    line: Some(line),
                    times: sub.times as u32,
                });
                return;
            }
            (None, None) => match self.pytest.open.as_ref().filter(|_| sub.of_open) {
                Some(id) => id.clone(),
                None => return,
            },
        };
        let name = format!("{id}[subtest {}]", sub.title);
        self.add("pytest", &name, sub.outcome, &nowhere);
    }

    /// See [`crate::observed_match::both`]. What TAP and `go test -v` print of
    /// two runs does not say whether they are two, so they are one here.
    fn with_a_skip(&self) -> BTreeMap<LocatedResult, (u32, Vec<usize>)> {
        let both = crate::observed_match::both(self.by_place.iter().map(|r| {
            let (name, outcome, place) = r;
            crate::observed_match::InRun {
                at: place,
                name,
                passed: *outcome == Outcome::Passed,
                skipped: *outcome == Outcome::Ignored,
            }
        }));
        // A subtest of Go has the path in its name.
        let is_go = self.formats.contains("go-test");
        let of = self
            .by_place
            .iter()
            .zip(&both)
            .map(|((name, outcome, at), both)| {
                let own = if is_go { '/' } else { '\0' };
                let path =
                    at.1.iter()
                        .cloned()
                        .chain(name.split(own).map(String::from));
                let is_skip = is_go && *outcome == Outcome::Ignored;
                (
                    *outcome == Outcome::Passed,
                    at.0.as_str(),
                    path.collect(),
                    *both || is_skip,
                )
            });
        let all = crate::observed_match::in_doubt(of.collect(), &self.skipped_whole);
        let mut out = BTreeMap::new();
        for (((name, outcome, place), depths), both) in self.by_place.iter().zip(all).zip(both) {
            let Some(depths) = depths.filter(|_| both || *outcome == Outcome::Passed) else {
                continue;
            };
            let key = LocatedResult {
                name: name.clone(),
                file: place.0.clone(),
                within: place.1.clone(),
                suites: Vec::new(),
                outcome: outcome.word().to_string(),
                line: None,
                times: 1,
            };
            let of: &mut (u32, Vec<usize>) = out.entry(key).or_default();
            *of = (of.0 + 1, depths);
        }
        out
    }

    fn finish(mut self, root: Option<&Path>, complete: bool) -> Option<ObservedTests> {
        // Some subtests were skipped, and nothing says of which tests.
        if self.pytest.counted > self.pytest.listed {
            for id in std::mem::take(&mut self.pytest.with_subtests) {
                self.ignored.push(format!("{id}[subtest?]"));
            }
        }
        let p = &self.pytest;
        let names_some = !p.lists_all && (p.ran == 0 || p.named < p.ran);
        // A list of some tests says nothing of the others: it is none.
        let only_some = names_some && self.failed.is_empty() && self.formats.len() == 1;
        if self.formats.is_empty() || only_some && self.formats.contains("pytest") {
            return None;
        }
        for list in [&mut self.passed, &mut self.failed, &mut self.ignored] {
            list.sort();
        }
        // pytest `-v -rA` prints each result twice, on its line and in the
        // summary; an id names one test.
        for list in [&mut self.passed, &mut self.failed, &mut self.ignored] {
            let mut last = String::new();
            list.retain(|n| {
                let again = n.contains(".py::") && *n == last;
                last.clone_from(n);
                !again
            });
        }
        let mut both = self.with_a_skip();
        let of_pytest = both_in_pytest(root, &self.pytest.runs);
        let of_pytest = of_pytest.into_iter().flat_map(|name| {
            [Outcome::Passed, Outcome::Ignored].map(|outcome| (name.clone(), outcome))
        });
        both.extend(of_pytest.map(|(name, outcome)| {
            let key = LocatedResult {
                name,
                file: String::new(),
                within: Vec::new(),
                suites: Vec::new(),
                outcome: outcome.word().to_string(),
                line: None,
                times: 1,
            };
            (key, (u32::MAX, Vec::new()))
        }));
        Some(ObservedTests {
            formats: self.formats.into_iter().map(str::to_string).collect(),
            complete,
            passed: self.passed,
            failed: self.failed,
            ignored: self.ignored,
            located: self
                .located
                .into_iter()
                .map(|((name, file, within, outcome), times)| LocatedResult {
                    name,
                    file,
                    within,
                    suites: Vec::new(),
                    outcome: outcome.to_string(),
                    line: None,
                    times,
                })
                .chain(self.skipped_at)
                .collect(),
            hints: ResultHints {
                without_suites: self.typed.0 > 0 && self.typed.1 == 0,
                moved_ids: self.pytest.moved,
                unplaced_ids: self.pytest.unplaced,
                rootdirs: self.pytest.rootdirs,
                passes: self.pytest.passes,
                sessions: self.pytest.sessions,
                other_paths: self.pytest.other_paths,
                passed_again: self.passed_again,
                both,
                ..ResultHints::default()
            },
        })
    }
}

/// Whether two paths lead to one directory.
fn is_same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// `dir` relative to `root` as the start of a path, `None` when it is not
/// below it (a container has another root).
fn below(root: &Path, dir: &Path) -> Option<String> {
    let plain = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (root, dir): (PathBuf, PathBuf) = (plain(root), plain(dir));
    let rel = dir.strip_prefix(&root).ok()?;
    let rel = rel.to_string_lossy().replace('\\', "/");
    (!rel.is_empty()).then(|| format!("{rel}/"))
}

/// An id that pytest prints, from the root of the project. `prefix` is its
/// `rootdir`, and the id starts where pytest was started: there, or above it.
fn pytest_id(root: Option<&Path>, prefix: &str, id: &str) -> String {
    let file = |id: &str| id.split("::").next().unwrap_or_default().to_string();
    let is_there = |id: &str| root.is_none_or(|r| r.join(file(id)).is_file());
    // From a directory beside the `rootdir`.
    if id.starts_with("../") {
        return id.to_string();
    }
    let below = format!("{prefix}{id}");
    if prefix.is_empty() || is_there(&below) {
        return below;
    }
    let starts = prefix.match_indices('/').map(|(at, _)| at + 1);
    let above = std::iter::once(0).chain(starts);
    above
        .filter_map(|at| id.strip_prefix(prefix.get(at..).filter(|p| !p.is_empty())?))
        .map(|rest| format!("{prefix}{rest}"))
        .next()
        .unwrap_or(below)
}

/// `test path::to::name ... ok` (also `FAILED`, `ignored`, `ignored, reason`).
fn parse_libtest(line: &str) -> Option<(&str, Outcome)> {
    let rest = line.strip_prefix("test ")?;
    let (name, result) = rest.rsplit_once(" ... ")?;
    let outcome = if result == "ok" {
        Outcome::Passed
    } else if result == "FAILED" {
        Outcome::Failed
    } else if result.starts_with("ignored") {
        Outcome::Ignored
    } else {
        return None;
    };
    let name = name.strip_suffix(" - should panic").unwrap_or(name);
    Some((name, outcome))
}

/// The results of a binary that `--nocapture` mixes with what other tests
/// print: `abctest adds ... ok`, or `test adds ... hello` and `ok` below. How
/// it comes out is chance, so what is missing is filled in by the line that
/// ends the binary's results.
#[derive(Default)]
struct Mixed<'a> {
    of: Vec<(&'a str, Option<Outcome>)>,
    /// How many can be read as they stand, and those of them that failed or
    /// were ignored.
    read: usize,
    others: usize,
}

impl<'a> Mixed<'a> {
    fn line(&mut self, line: &'a str) {
        // What a test prints can have the word `test`, too.
        static NAME: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"test (\S+)(?: - should panic)? \.\.\. ").expect("a pattern")
        });
        let last = NAME.captures_iter(line).last();
        let Some((at, name)) = last.and_then(|c| Some((c.get(0)?.start(), c.get(1)?.as_str())))
        else {
            return;
        };
        match parse_libtest(&line[at..]) {
            Some(_) if at == 0 => {}
            result => self.of.push((name, result.map(|(_, o)| o))),
        }
    }

    /// A result was read.
    fn seen(&mut self, name: &str, outcome: Outcome) {
        self.read += 1;
        self.others += usize::from(outcome != Outcome::Passed);
        self.of.retain(|(n, o)| o.is_some() || *n != name);
    }

    /// The others, if they are as many as `test result: ok. 3 passed; …`
    /// leaves: a test can print such a line itself, and then there are more.
    fn end(self, sum: &str) -> Vec<(&'a str, Outcome)> {
        let count = |what: &str| -> usize {
            let before = sum.split_once(what).map_or("", |(b, _)| b);
            let number = before.rsplit(' ').next().unwrap_or_default();
            number.parse().unwrap_or(0)
        };
        let others = count(" failed") + count(" ignored");
        if self.read + self.of.len() != count(" passed") + others {
            return Vec::new();
        }
        let known = self.of.iter().filter_map(|(_, o)| *o);
        let read = self.others + known.filter(|o| *o != Outcome::Passed).count();
        let left = (read == others).then_some(Outcome::Passed);
        let of = self.of.into_iter();
        of.filter_map(|(name, o)| Some((name, o.or(left)?)))
            .collect()
    }
}

/// `running 3 tests`, the start of one test binary's block.
fn is_libtest_block(line: &str) -> bool {
    line.strip_prefix("running ")
        .and_then(|r| r.strip_suffix(" tests").or_else(|| r.strip_suffix(" test")))
        .is_some_and(|n| n.parse::<usize>().is_ok())
}

/// `Running unittests src/lib.rs (target/debug/deps/pay-0b12)`: the root file
/// of the binary and its crate. `Some(None)` for a line that starts a block
/// of documentation tests.
fn cargo_binary(line: &str) -> Option<Option<Binary>> {
    let line = line.trim_start();
    if let Some(krate) = line.strip_prefix("Doc-tests ") {
        return (!krate.contains(' ')).then_some(None);
    }
    let rest = line.strip_prefix("Running ")?.strip_suffix(')')?;
    let (file, exe) = rest.rsplit_once(" (")?;
    let file = file.strip_prefix("unittests ").unwrap_or(file);
    if !file.ends_with(".rs") {
        return None;
    }
    // Cargo 1.100: `target/debug/build/pay/0b12/out/pay-0b12`.
    let dirs: Vec<&str> = exe.rsplit(['/', '\\']).take(5).collect();
    let package = match dirs[..] {
        [_, "out", _, package, "build"] => Some(package.replace('-', "_")),
        _ => None,
    };
    let exe = dirs.first().copied().unwrap_or(exe);
    let exe = exe.strip_suffix(".exe").unwrap_or(exe);
    let krate = exe.rsplit_once('-').map_or(exe, |(c, _)| c);
    Some(Some(Binary {
        file: file.replace('\\', "/"),
        package: package.filter(|p| p != krate),
        krate: krate.to_string(),
        exe: exe.to_string(),
    }))
}

/// Cargo names each binary on stderr and the binary prints its block on
/// stdout, in the same order. Empty when the two do not pair up.
fn cargo_binaries(stdout: &str, stderr: &str) -> Vec<Option<Binary>> {
    if stdout.lines().any(|l| cargo_binary(l).is_some()) {
        return Vec::new();
    }
    let named: Vec<_> = stderr.lines().filter_map(cargo_binary).collect();
    let blocks = stdout
        .lines()
        .filter(|l| is_libtest_block(l.trim_end()))
        .count();
    if named.len() == blocks {
        named
    } else {
        Vec::new()
    }
}

/// `--- PASS: TestName (0.00s)` from `go test -v` (subtests are indented).
pub(crate) fn parse_go_test(line: &str) -> Option<(&str, Outcome)> {
    let rest = line.trim_start().strip_prefix("--- ")?;
    let (word, rest) = rest.split_once(": ")?;
    let outcome = match word {
        "PASS" => Outcome::Passed,
        "FAIL" => Outcome::Failed,
        "SKIP" => Outcome::Ignored,
        _ => return None,
    };
    let name = rest.rsplit_once(" (").map_or(rest, |(n, _)| n);
    Some((name, outcome))
}

/// `=== RUN   TestName`, also behind what a test printed.
fn go_start(line: &str) -> Option<&str> {
    let (_, name) = line.rsplit_once("=== RUN   ")?;
    (!name.is_empty()).then_some(name)
}

/// The result of a test that has started, on a line that the test itself
/// began: `fmt.Print("working")` leaves no line end before it.
fn glued_go_test<'a>(line: &'a str, started: &BTreeSet<&str>) -> Option<(&'a str, Outcome)> {
    let at = line.rfind("--- ").filter(|&i| i > 0)?;
    let end = line.strip_suffix("s)")?;
    let (_, seconds) = end.rsplit_once(" (")?;
    seconds.parse::<f64>().ok()?;
    parse_go_test(&line[at..]).filter(|(name, _)| started.contains(name))
}

/// A test that libtest has announced and not yet judged: with `--nocapture`
/// and one thread, what the test prints comes between the two.
#[derive(Default)]
struct OpenLibtest<'a> {
    name: Option<&'a str>,
    last: &'a str,
}

impl<'a> OpenLibtest<'a> {
    /// The test that is judged by the line before `line`: libtest writes the
    /// outcome last, and then goes on to the next test or the summary.
    fn next(&mut self, line: &'a str) -> Option<(&'a str, Outcome)> {
        let begun = line
            .strip_prefix("test ")
            .and_then(|r| {
                r.split_once(" ... ")
                    .or(r.strip_suffix(" ...").map(|n| (n, "")))
            })
            .filter(|(n, _)| !n.strip_suffix(" - should panic").unwrap_or(n).contains(' '));
        let ends = begun.is_some() || line.starts_with("test result: ") || line == "failures:";
        let mut out = None;
        if ends && let Some(name) = self.name.take() {
            let outcome = if self.last.ends_with("ok") {
                Some(Outcome::Passed)
            } else if self.last.ends_with("FAILED") {
                Some(Outcome::Failed)
            } else {
                None
            };
            out = outcome.map(|o| (name.strip_suffix(" - should panic").unwrap_or(name), o));
        }
        if let Some((name, said)) = begun
            && parse_libtest(line).is_none()
        {
            (self.name, self.last) = (Some(name), said);
        } else if self.name.is_some() && !line.is_empty() {
            self.last = line;
        }
        out
    }
}

/// `ok  \texample.com/pay\t0.003s`, `FAIL\texample.com/pay\t0.003s`: the end
/// of a package's results.
fn go_package(line: &str) -> Option<&str> {
    let (word, rest) = line.split_once('\t')?;
    if !matches!(word.trim_end(), "ok" | "FAIL") {
        return None;
    }
    let package = rest.split('\t').next()?.trim();
    let package = package.split(' ').next().unwrap_or(package);
    (!package.is_empty()).then_some(package)
}

/// The Go modules below `root`: name and directory.
pub(crate) fn go_modules(root: Option<&Path>) -> Vec<(String, String)> {
    let Some(root) = root else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let is_near = |p: &Path| p.strip_prefix(root).unwrap_or(p).components().count() <= 8;
    let wanted = |p: &Path| p.file_name().is_some_and(|n| n == "go.mod") && is_near(p);
    for file in crate::observed_match::files(root, wanted) {
        let Ok(text) = crate::confined::read_confined(root, &root.join(&file), 1 << 20) else {
            continue;
        };
        let text = String::from_utf8_lossy(&text);
        let name = text.lines().find_map(|l| {
            let rest = l.trim().strip_prefix("module")?;
            let rest = rest.split("//").next().unwrap_or(rest);
            rest.starts_with([' ', '\t'])
                .then(|| rest.trim().trim_matches(['"', '`']).to_string())
        });
        let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            out.push((name, dir));
        }
    }
    out
}

/// The directory of `package`, `.` for the root, when one module holds it.
pub(crate) fn package_dir(modules: &[(String, String)], package: &str) -> Option<String> {
    let inside = |module: &str| {
        package
            .strip_prefix(module)
            .filter(|r| r.is_empty() || r.starts_with('/'))
    };
    let longest = modules
        .iter()
        .filter(|(m, _)| inside(m).is_some())
        .map(|(m, _)| m.len())
        .max()?;
    let mut of = modules
        .iter()
        .filter(|(m, _)| m.len() == longest && inside(m).is_some());
    let (module, dir) = of.next()?;
    if of.next().is_some() {
        return None;
    }
    let path = format!("{dir}{}", inside(module)?);
    let path = path.trim_matches('/');
    Some(if path.is_empty() { "." } else { path }.to_string())
}

/// `tests/test_x.py::TestA::test_b PASSED [ 50%]` (verbose) or
/// `PASSED tests/test_x.py::test_b` (`-rA` summary). Parameters, and so the
/// id, may hold spaces.
fn parse_pytest(line: &str) -> Option<(&str, Outcome)> {
    pytest_word(line).map(|(id, _, outcome)| (id, outcome))
}

/// The id of a test, and whether pytest calls it `XPASS` or `XFAIL`, on the
/// line that `-v` has for it.
pub(crate) fn pytest_expected(line: &str) -> Option<(&str, bool)> {
    let (rest, of_worker) = without_worker(line.trim());
    let (id, word, _) = pytest_word(line)?;
    let by_line = of_worker || !rest.starts_with(word);
    (by_line && word.starts_with('X')).then_some((id, word == "XPASS"))
}

fn pytest_word(line: &str) -> Option<(&str, &str, Outcome)> {
    const WORDS: [(&str, Outcome); 6] = [
        ("PASSED", Outcome::Passed),
        ("XPASS", Outcome::Passed),
        ("FAILED", Outcome::Failed),
        ("ERROR", Outcome::Failed),
        ("SKIPPED", Outcome::Ignored),
        ("XFAIL", Outcome::Ignored),
    ];
    if !line.contains("::") {
        return None;
    }
    let mut line = line.trim();
    line = without_worker(line).0;
    let line = without_progress(line);
    for (word, outcome) in WORDS {
        if let Some(rest) = line.strip_prefix(word)
            && rest.starts_with(' ')
        {
            let id = rest.trim_start();
            // `FAILED tests/test_x.py::test_b[a - b] - assert 1 == 2`.
            let from = id.find("] - ").map_or(0, |i| i + 1);
            let id = id[from..].find(" - ").map_or(id, |i| &id[..from + i]);
            let file = id.split("::").next().unwrap_or(id);
            return (id.contains("::") && !file.contains(' ')).then_some((id, word, outcome));
        }
    }
    let mut last: Option<(usize, &str, Outcome)> = None;
    for (word, outcome) in WORDS {
        // The word ends the line, or its reason in parentheses does.
        let at = line.strip_suffix(word).map(str::len).or_else(|| {
            let i = line.find(&format!(" {word} ("))? + 1;
            // `-vv` breaks a long reason over lines.
            let opened = |c: char| line[i..].matches(c).count();
            (line.ends_with(')') || opened('(') > opened(')')).then_some(i)
        });
        if let Some(i) = at.filter(|&i| line[..i].ends_with(' '))
            && last.is_none_or(|(j, ..)| i > j)
        {
            last = Some((i, word, outcome));
        }
    }
    let (at, word, outcome) = last?;
    let id = line[..at].trim_end();
    // `-vv` says where the test is, if that is not the file of the id: one
    // outside of the `rootdir`, or one that a decorator or a base gives.
    let from = id.rsplit_once(" <- ");
    let from = from.filter(|(_, file)| file.ends_with(".py") && !file.contains(' '));
    let id = from.map_or(id, |(id, _)| id.trim_end());
    let file = id.split("::").next().unwrap_or(id);
    (id.contains("::") && !file.contains(' ')).then_some((id, word, outcome))
}

/// A line of `pytest -v` without what `console_output_style` puts at its end:
/// `[ 50%]`, and after the result or its reason `[1/3]` or `1.234ms`.
fn without_progress(line: &str) -> &str {
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        let time = r"\d+\.\d+(?:us|ms|s)|\d+m \d+s|\d+h \d+m";
        Regex::new(&format!(
            r"^(.* (?:PASSED|XPASS|FAILED|ERROR|SKIPPED|XFAIL)(?: \(.*\))?) +(?:\[ *\d+/\d+\]|{time})$"
        ))
        .expect("a pattern")
    });
    match line.rsplit_once('[') {
        Some((head, pct)) if pct.trim_end_matches(']').trim_end().ends_with('%') => head.trim_end(),
        _ => OTHER
            .captures(line)
            .and_then(|c| c.get(1))
            .map_or(line, |m| m.as_str()),
    }
}

/// A line of pytest-xdist without its worker, `[gw0] [ 50%] PASSED
/// tests/test_x.py::test_b`, and whether it had one.
fn without_worker(line: &str) -> (&str, bool) {
    let after = |l: &'_ str| l.find(']').map(|i| i + 1);
    let Some(i) = line.strip_prefix("[gw").and(after(line)) else {
        return (line, false);
    };
    let rest = line[i..].trim_start();
    match after(rest).filter(|_| rest.starts_with('[')) {
        Some(i) => (rest[i..].trim_start(), true),
        None => (rest, true),
    }
}

/// What a line of pytest says of a subtest.
pub(crate) struct SubtestLine<'a> {
    pub(crate) id: Option<&'a str>,
    /// It failed, as expected.
    pub(crate) as_expected: bool,
    /// The line of `-v` for it, and not one of the summary.
    pub(crate) by_line: bool,
}

pub(crate) fn subtest_line(line: &str) -> Option<SubtestLine<'_>> {
    parse_subtest(line).map(|s| SubtestLine {
        id: s.id,
        as_expected: s.as_expected,
        by_line: s.by_line,
    })
}

/// A subtest of a pytest test.
struct Subtest<'a> {
    outcome: Outcome,
    as_expected: bool,
    /// The line of `-v` for it, and not one of the summary.
    by_line: bool,
    /// Without an id, it is of the test that has begun.
    of_open: bool,
    title: String,
    id: Option<&'a str>,
    /// Where it was skipped, in the summary.
    at: Option<(&'a str, usize)>,
    times: usize,
}

/// Where the bracket that `text` starts with is closed: a title can have
/// brackets too, `[array[0]]`.
fn closes(text: &str, close: char) -> Option<usize> {
    let open = text.chars().next()?;
    let mut depth = 0usize;
    text.char_indices().find_map(|(i, c)| {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
        }
        (depth == 0).then_some(i)
    })
}

/// `tests/test_x.py::test_a SUBSKIPPED[mongo] (no db)  [ 50%]`, with or
/// without the id, `SUBPASSED(b=1)`, and in the summary
/// `SUBSKIPPED[mongo] [2] tests/test_x.py:9: no db`.
fn parse_subtest(line: &str) -> Option<Subtest<'_>> {
    const WORDS: [(&str, Outcome); 4] = [
        ("SUBPASSED", Outcome::Passed),
        ("SUBSKIPPED", Outcome::Ignored),
        // It failed as expected, which is not counted as a skip.
        ("SUBXFAIL", Outcome::Ignored),
        ("SUBFAILED", Outcome::Failed),
    ];
    let (line, of_worker) = without_worker(line.trim());
    let (at, word, outcome) = WORDS.iter().find_map(|&(w, o)| {
        let i = line.find(w)?;
        (i == 0 || line[..i].ends_with(' ')).then_some((i, w, o))
    })?;
    let id = line[..at].trim_end();
    if !id.is_empty() && !id.contains(".py::") {
        return None;
    }
    let by_line = of_worker || !id.is_empty();
    let rest = &line[at + word.len()..];
    let close = match rest.chars().next()? {
        '[' => ']',
        '(' => ')',
        _ => return None,
    };
    let end = closes(rest, close).or_else(|| rest.find(close))?;
    let (title, rest) = (&rest[1..end], rest[end + 1..].trim());
    let summary = rest.strip_prefix('[').and_then(|r| r.split_once("] "));
    let summary = summary.and_then(|(n, place)| Some((n.trim().parse::<usize>().ok()?, place)));
    let (times, at) = match summary {
        Some((n, place)) => {
            let mut p = place.splitn(3, ':');
            let file = p.next().filter(|f| f.ends_with(".py"));
            let line = p.next().and_then(|l| l.trim().parse().ok());
            (n, file.zip(line))
        }
        None => (1, None),
    };
    // A worker gives the id after it, and so does the summary, with a reason:
    // `tests/test_x.py::test_a[big - shop] - assert 1 == 2`.
    let other = rest.contains(".py::");
    let id = if id.is_empty() {
        let from = rest.find("] - ").map_or(0, |i| i + 1);
        let end = rest[from..].find(" - ").filter(|_| !of_worker);
        let after = end.map_or(rest, |i| &rest[..from + i]);
        let file = after.split("::").next().unwrap_or(after);
        (other && !file.contains(' ')).then_some(after)
    } else {
        Some(id)
    };
    Some(Subtest {
        outcome,
        as_expected: word == "SUBXFAIL",
        by_line,
        of_open: !other && !of_worker,
        title: title.replace([']', '['], " ").trim().to_string(),
        id,
        at: at.filter(|_| id.is_none()),
        times,
    })
}

/// `tests/test_x.py::TestA::test_b ` with no result: its subtests' come
/// first.
fn bare_pytest_id(line: &str) -> Option<&str> {
    let line = line.trim();
    let (file, rest) = line.split_once("::")?;
    (file.ends_with(".py") && !file.contains(' ') && !rest.is_empty() && !rest.contains(' '))
        .then_some(line)
}

/// How many passed, on the last line of a run: `=== 3 passed in 0.01s ===`.
fn pytest_end(line: &str) -> Option<usize> {
    let line = line.trim_matches(['=', ' ']);
    let (counts, time) = line.rsplit_once(" in ")?;
    if !time.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if counts == "no tests ran" {
        return Some(0);
    }
    let mut passed = 0;
    for part in counts.split(", ") {
        let (n, word) = part.split_once(' ')?;
        let n: usize = n.parse().ok()?;
        if word == "passed" {
            passed = n;
        }
    }
    Some(passed)
}

/// How many skips the last line counts, and how many tests that were not
/// skipped: `=== 3 passed, 5 skipped in 0.01s ===`.
fn pytest_sum(line: &str) -> Option<(usize, usize)> {
    let line = line.trim_matches(['=', ' ']);
    let (counts, time) = line.rsplit_once(" in ")?;
    if !time.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (mut skips, mut others) = (0, 0);
    for part in counts.split(", ") {
        let (n, word) = part.split_once(' ')?;
        let n: usize = n.parse().ok()?;
        match word {
            "skipped" => skips += n,
            "passed" | "failed" | "xfailed" | "xpassed" | "error" | "errors" => others += n,
            _ => {}
        }
    }
    (skips + others > 0).then_some((skips, others))
}

/// The file of `SKIPPED [2] tests/test_a.py:11: no database`, which names no
/// test.
fn pytest_skip_at(line: &str) -> Option<&str> {
    let (_, at) = line.strip_prefix("SKIPPED [")?.split_once("] ")?;
    let end = at.find(".py:")? + 3;
    (!at[end..].starts_with("::")).then(|| &at[..end])
}

/// How many files pytest skipped whole when it read them, which it counts
/// and does not list: `collecting ... collected 1 item / 1 skipped`.
fn pytest_skipped_modules(line: &str) -> Option<usize> {
    let line = line.trim();
    let line = line.strip_prefix("collecting ... ").unwrap_or(line);
    let rest = line.strip_prefix("collected ")?;
    rest.split(" / ").skip(1).find_map(|part| {
        let (n, word) = part.split_once(' ')?;
        (word == "skipped").then(|| n.parse().ok())?
    })
}

/// The state of a TAP stream: what each indented line is inside of.
#[derive(Default)]
struct Tap {
    /// Indentation and title, and whether there was a result in it.
    open: Vec<(usize, String, bool)>,
    /// The last result, held until its `type: 'suite'` would have come.
    held: Option<(String, Outcome, Place)>,
    /// It was skipped, and nothing in it is listed.
    is_whole: bool,
    /// Whether it had its `type: 'test'`, and of how many results before it
    /// that is known and is not.
    is_test: bool,
    typed: usize,
    untyped: usize,
}

impl Tap {
    fn line(&mut self, line: &str, found: &mut Found) {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if let Some(title) = text.strip_prefix("# Subtest: ") {
            self.flush(found);
            self.enter(indent, unescape_tap(title));
            return;
        }
        // node:test reports a `describe` as a test of this type.
        if matches!(text, "type: 'suite'" | "type: suite" | "type: \"suite\"") {
            if let Some((name, _, mut place)) = self.held.take().filter(|_| self.is_whole) {
                place.1.push(name.trim().to_string());
                found.skipped_whole.insert(place);
            }
            return;
        }
        if matches!(text, "type: 'test'" | "type: test" | "type: \"test\"") {
            self.is_test = self.held.is_some();
            return;
        }
        let Some((name, outcome, opens)) = parse_tap(text) else {
            return;
        };
        self.flush(found);
        let is_filled = |(i, t, filled): &(_, String, bool)| *i == indent && *t == name && *filled;
        self.is_whole = outcome == Outcome::Ignored && !self.open.iter().any(is_filled);
        self.open.retain(|o| o.0 != indent);
        for (_, _, filled) in self.open.iter_mut().filter(|o| o.0 < indent) {
            *filled = true;
        }
        let around = self.open.iter().filter(|o| o.0 < indent);
        let around: Vec<&String> = around.map(|(_, t, _)| t).collect();
        if opens {
            self.enter(indent, name);
            return;
        }
        // A file's own line, and Vitest's `file > suite > title`.
        let is_file = |s: &str| crate::observed_match::is_js_file(s) && !s.contains(" > ");
        if is_file(&name) {
            found.formats.insert("tap");
            return;
        }
        let mut place = Place::default();
        for (i, t) in around.into_iter().enumerate() {
            if i == 0 && is_file(t) {
                place.0.clone_from(t);
            } else {
                place.1.push(t.clone());
            }
        }
        let mut name = name;
        if let Some((file, rest)) = name.split_once(" > ")
            && is_file(file)
        {
            place.0 = file.to_string();
            name = rest.to_string();
        }
        self.held = Some((name, outcome, place));
    }

    fn enter(&mut self, indent: usize, title: String) {
        self.open.retain(|o| o.0 < indent);
        self.open.push((indent, title, false));
    }

    fn flush(&mut self, found: &mut Found) {
        if let Some((name, outcome, place)) = self.held.take() {
            found.add("tap", &name, outcome, &place);
            let name = name.trim().to_string();
            found.by_place.push((name, outcome, place));
            match std::mem::take(&mut self.is_test) {
                true => self.typed += 1,
                false => self.untyped += 1,
            }
        }
    }
}

/// TAP writes `#` as `\#` and `\` as `\\` in a title.
fn unescape_tap(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && matches!(chars.peek(), Some('#' | '\\')) {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

/// `ok 3 - name` / `not ok 3 - name # SKIP` (TAP, only when a TAP header was
/// seen): the title, the outcome, and whether a block of subtests opens.
fn parse_tap(t: &str) -> Option<(String, Outcome, bool)> {
    let (failed, rest) = if let Some(r) = t.strip_prefix("not ok ") {
        (true, r)
    } else {
        (false, t.strip_prefix("ok ")?)
    };
    let (num, name) = rest.split_once(' ')?;
    if !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut name = name.strip_prefix("- ").unwrap_or(name);
    let opens = name.ends_with(" {");
    if opens {
        name = name[..name.len() - 2].trim_end();
    }
    // Directives come last: `# SKIP later`, `# TODO`, `# time=1.2ms`.
    let mut skipped = false;
    while let Some(i) = name
        .rfind(" # ")
        .or_else(|| name.starts_with("# ").then_some(0))
    {
        let d = name[i..]
            .trim_start()
            .trim_start_matches("# ")
            .to_ascii_uppercase();
        if d.starts_with("SKIP") || d.starts_with("TODO") {
            skipped = true;
        } else if !(d.starts_with("TIME=") || d.starts_with("DURATION_MS")) {
            break;
        }
        name = name[..i].trim_end();
    }
    let outcome = if skipped {
        Outcome::Ignored
    } else if failed {
        Outcome::Failed
    } else {
        Outcome::Passed
    };
    Some((unescape_tap(name), outcome, opens))
}

/// Reduces a runner-reported test id to the bare test name CodeProof extracts
/// from source: the last `::`/`.` segment, without pytest parameter suffixes.
pub fn leaf_name(full: &str) -> &str {
    let no_params = match full.find('[') {
        Some(i) if full.ends_with(']') => &full[..i],
        _ => full,
    };
    let leaf = no_params.rsplit("::").next().unwrap_or(no_params).trim();
    // JUnit names a method `adds()`.
    leaf.strip_suffix("()").unwrap_or(leaf)
}

/// Outcome of looking a source test up in the observed set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Passed,
    Failed,
    Ignored,
    NotObserved,
    /// Tests share the name, and the results do not tell which of them ran.
    Ambiguous,
}

/// True when a results file's path names the repository file `file`:
/// `./spec/a_spec.rb` and `/ci/work/spec/a_spec.rb` both name `spec/a_spec.rb`.
fn same_file(reported: &str, file: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_start_matches("./").to_string();
    let (r, f) = (norm(reported), norm(file));
    let ends = |long: &str, short: &str| long == short || long.ends_with(&format!("/{short}"));
    !r.is_empty() && !f.is_empty() && (ends(&r, &f) || ends(&f, &r))
}

impl ObservedTests {
    /// Looks up a test by its name alone.
    ///
    /// Matching is by leaf name (or full name for TAP-style titles), so two
    /// tests sharing a name are indistinguishable here. Requirements are
    /// judged by [`crate::observed_match::match_results`], which knows every
    /// test of the source.
    pub fn observe(&self, test_name: &str) -> Observation {
        self.lookup(test_name, None)
    }

    /// As [`ObservedTests::observe`], but a result that names its file
    /// counts only for a test in that file.
    pub fn observe_at(&self, test_name: &str, file: &str) -> Observation {
        self.lookup(test_name, Some(file))
    }

    /// Looks up a test of the source, as if there were no others. See
    /// [`crate::observed_match::match_results`].
    pub fn observe_test(&self, test: &crate::model::TestCase) -> Observation {
        crate::observed_match::match_results(self, std::slice::from_ref(test)).of(test)
    }

    fn lookup(&self, test_name: &str, file: Option<&str>) -> Observation {
        let named = |full: &str| full == test_name || leaf_name(full) == test_name;
        let hit = |set: &[String], outcome: &str| {
            set.iter().any(|full| named(full))
                || self.located.iter().any(|r| {
                    r.outcome == outcome
                        && named(&r.name)
                        && file.is_none_or(|f| same_file(&r.file, f))
                })
        };
        if hit(&self.failed, "failed") {
            Observation::Failed
        } else if hit(&self.passed, "passed") {
            Observation::Passed
        } else if hit(&self.ignored, "ignored") {
            Observation::Ignored
        } else {
            Observation::NotObserved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_libtest_lines() {
        let out = "running 3 tests\ntest tests::adds ... ok\ntest it_fails ... FAILED\ntest slow ... ignored, takes long\n";
        let obs = parse_observed_tests(out, "", true).expect("libtest");
        assert_eq!(obs.formats, vec!["libtest"]);
        assert_eq!(obs.observe("adds"), Observation::Passed);
        assert_eq!(obs.observe("it_fails"), Observation::Failed);
        assert_eq!(obs.observe("slow"), Observation::Ignored);
        assert_eq!(obs.observe("orphan"), Observation::NotObserved);
    }

    #[test]
    fn parses_pytest_verbose_and_summary() {
        let out = "tests/test_a.py::TestX::test_one PASSED [ 50%]\nFAILED tests/test_a.py::test_two[1-2] - assert\n";
        let obs = parse_observed_tests(out, "", true).expect("pytest");
        assert_eq!(obs.observe("test_one"), Observation::Passed);
        assert_eq!(obs.observe("test_two"), Observation::Failed);
    }

    #[test]
    fn parses_go_test_verbose() {
        let out = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n    --- FAIL: TestDiv/zero (0.01s)\n--- SKIP: TestSlow (0.00s)\n";
        let obs = parse_observed_tests(out, "", true).expect("go");
        assert_eq!(obs.observe("TestAdd"), Observation::Passed);
        assert_eq!(obs.observe("TestDiv/zero"), Observation::Failed);
        assert_eq!(obs.observe("TestSlow"), Observation::Ignored);
    }

    #[test]
    fn tap_requires_header() {
        assert!(parse_observed_tests("ok 1 - adds numbers\n", "", true).is_none());
        let obs = parse_observed_tests(
            "TAP version 13\nok 1 - adds numbers\nnot ok 2 - rejects # SKIP later\n",
            "",
            true,
        )
        .expect("tap");
        assert_eq!(obs.observe("adds numbers"), Observation::Passed);
        assert_eq!(obs.observe("rejects"), Observation::Ignored);
    }

    #[test]
    fn unrecognised_output_yields_none() {
        assert!(parse_observed_tests("....\n4 passed in 0.1s\n", "", true).is_none());
        assert!(parse_observed_tests(" ✓ src/a.test.ts (3 tests) 4ms\n", "", true).is_none());
    }

    #[test]
    fn non_ascii_names_do_not_panic() {
        let obs = parse_observed_tests("test café::naïve ... ok\n", "", true).expect("libtest");
        assert_eq!(obs.observe("naïve"), Observation::Passed);
    }
}
