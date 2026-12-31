//! A run that ended well although no test ran.
//!
//! Runners say so in many ways, and exit 0 when a pattern matches nothing.
//! Only what a runner states counts: many set-ups print no numbers at all
//! (`mvn -q`, a silent reporter, a wrapper), and that says nothing. And the
//! whole output counts, as one module without tests is no news beside
//! another that ran some.
//!
//! What a runner states of the run as a whole decides, wherever it stands: a
//! single point that says `ok` can be that of a suite, or of a test that is
//! yet to do. Such lines only speak where no sum does ([`Says::MayHaveRun`]).
//!
//! Tests that were only listed or compiled did not run either, whether the
//! output says so (`1 test collected`), or the command, as it is given, as
//! npm repeats it (`> jest --listTests`), or as the files of the project
//! complete it (see `run_config`).
//!
//! [`no_test_ran_by`] and [`seen`] are asked by everything that runs a
//! test command, here or elsewhere: `verify`, `remote`, `mutate`, coverage.
//! What prints nothing, and says nothing of itself that can be read, is taken
//! at its word where a requirement says what it is a run of. Where nothing
//! does, a test has to be seen, or a known runner asked for one ([`Seen`]):
//! else a project without requirements passed with `test_command = "true"`.

use crate::listing::{Plan, plan_at};
use crate::not_again::{self, Tasks, Tool};
use crate::run_config::{self, Place};
use crate::run_outcome::{Failures, Sums};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// What a line says of the tests that ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// The sum of a runner: some did. Or a package that passed.
    Ran,
    /// Its sum: none did.
    NoneRan,
    /// Something passed, which can be less than a test.
    MayHaveRun,
    /// None did, but another runner may have said less of its own.
    MayBeNone,
    /// Tests were listed or compiled.
    Listed,
}

fn some(ran: bool) -> Option<Says> {
    Some(if ran { Says::Ran } else { Says::NoneRan })
}

/// What a whole output says.
#[derive(Debug, Clone, Default)]
pub(crate) struct Said {
    ran: bool,
    /// What the lines say that are read for nothing else: see [`other_sum`].
    other_sum: Option<bool>,
    none: bool,
    may_have_run: bool,
    may_be_none: bool,
    listed: bool,
    /// The commands that npm, yarn and others print before they run them, and
    /// how many scripts of each name.
    echoed: Plan,
    echoes: BTreeMap<String, usize>,
    /// Surefire was run, and it counted.
    surefire: bool,
    surefire_counts: bool,
    /// Gradle ran a task that is not known to only build.
    other_task: bool,
    /// Cargo compiled the tests, and then started something.
    cargo: Cargo,
    /// The names for which make, or Task, had nothing to do, and those of
    /// which a `make` said so that another one had started.
    done: Vec<String>,
    done_below: Vec<String>,
    /// There are other lines than these.
    beside: bool,
    /// Some of the output was not read.
    unread: bool,
    /// What the lines before say of the next one.
    around: Around,
    /// What the sums say of failures, for each of the two streams, and which
    /// of them is read: see `run_outcome`.
    sums: [Sums; 2],
    stream: usize,
    /// The scripts that were printed, with their names where they have one.
    scripts: Vec<(String, String)>,
    /// What was not run again, and whether Gradle named a task.
    cached: Tasks,
    names_tasks: bool,
    /// Of these, the tests that Turborepo does not show.
    unseen: BTreeSet<String>,
    /// The files that Node's runner lists as a test each.
    node: BTreeSet<String>,
    /// The assertions that the run says it leaves out.
    unasserted: crate::unasserted::Unasserted,
}

#[derive(Debug, Clone, Copy, Default)]
struct Cargo {
    finished: bool,
    started: bool,
    result: bool,
}

impl Said {
    fn add(&mut self, says: Says) {
        match says {
            Says::Ran => self.ran = true,
            Says::NoneRan => self.none = true,
            Says::MayHaveRun => self.may_have_run = true,
            Says::MayBeNone => self.may_be_none = true,
            Says::Listed => self.listed = true,
        }
    }

    /// Adds what a part says that is not kept, and was not read as closely.
    pub(crate) fn add_cut(&mut self, part: &Said, all_read: bool) {
        self.ran |= part.ran || !all_read;
        self.other_sum = self.other_sum.max(part.other_sum);
        self.none |= part.none;
        self.may_have_run |= part.may_have_run;
        self.may_be_none |= part.may_be_none;
        self.listed |= part.listed;
        self.surefire |= part.surefire;
        self.surefire_counts |= part.surefire_counts;
        self.other_task |= part.other_task;
        self.cargo.finished |= part.cargo.finished;
        self.cargo.started |= part.cargo.started;
        self.cargo.result |= part.cargo.result;
        self.done.extend(part.done.iter().cloned());
        self.cached.extend(part.cached.iter().cloned());
        self.names_tasks |= part.names_tasks;
        self.unseen.extend(part.unseen.iter().cloned());
        self.unasserted.extend(&part.unasserted);
        self.unread = true;
    }

    /// Puts the sums of the part that is not kept in their place. `stream` is
    /// 0 for the standard output.
    pub(crate) fn fill(&mut self, stream: usize, part: &Said, all_read: bool) {
        self.sums[stream].fill(&part.sums[0], all_read);
    }

    /// What this says of failures, for `run_outcome::judge`.
    pub(crate) fn into_failures(self, command: &str, root: Option<&Path>) -> Failures {
        let started = crate::exit_path::read(command, root, &self.scripts);
        let mut cached = self.cached;
        if !self.names_tasks {
            cached.extend(not_again::asked_quietly(&started.runs));
        }
        let mut texts: Vec<&str> = self.scripts.iter().map(|(_, s)| s.as_str()).collect();
        texts.push(command);
        let texts = crate::node_run::all_texts(&texts, &started);
        let ended = root.and_then(|root| crate::node_run::ended(root, &texts, &self.node));
        Failures {
            ended,
            started,
            sums: self.sums,
            cached,
            not_again: Vec::new(),
            unseen: self.unseen,
            seen: Seen::default(),
            unasserted: self.unasserted,
        }
    }

    /// Reads one line, for what it says by itself or together with those just
    /// before it. Every line goes through here, whether it is kept or not, so
    /// that a long output says no other than a short one. Returns whether it
    /// is Node's sum.
    fn read(&mut self, raw: &str, mut node: Option<&mut NodeFiles<'_>>) -> bool {
        let from_go = go_json(raw.trim());
        let line = from_go.as_ref().map_or(raw, |(line, _)| line).trim();
        if !self.ran && !self.may_have_run && self.other_sum != Some(true) {
            self.other_sum = other_sum(line).or(self.other_sum);
        }
        self.unasserted.read(line);
        // What a test printed is no sum of Go's.
        if !matches!(from_go, Some((_, true))) {
            let is_indented = raw.starts_with(['\t', ' ']) && raw[1..].starts_with(['\t', ' ']);
            self.sums[self.stream].read(line, is_indented);
        }
        if !WORDS.is_match(line) {
            debug_assert!(says_with_name(line).next().is_none(), "no word for {line}");
            // What npm and yarn say of a script is not of its making.
            self.beside |= !line.is_empty() && !raw.starts_with(['>', '$']);
            return false;
        }
        if let Some(says) = self.around.says(line) {
            self.add(says);
        }
        self.read_cached(line);
        // The logs of a task that ran before are not shown again.
        self.ran |= line.contains("cache hit, suppressing logs");
        self.surefire |= SUREFIRE_GOAL.is_match(line);
        // Maven names the goal, and Surefire that finds no test says no more.
        self.surefire_counts |= line.contains("Tests run:");
        self.other_task |= GRADLE_TASK.captures(line).is_some_and(|c| {
            !matches!(&c[2], "NO-SOURCE" | "SKIPPED") && !GRADLE_BUILDS.is_match(&c[1])
        });
        self.read_builder(line);
        for says in says_with_name(line) {
            // Node counts a file as a test if nothing in it ran.
            if says == Says::Ran && node.as_deref_mut().is_some_and(|n| n.only_files(line)) {
                self.may_be_none = true;
            } else {
                self.add(says);
            }
        }
        NODE.is_match(line)
    }

    /// The tests that did not run, as their result was there.
    fn read_cached(&mut self, line: &str) {
        self.names_tasks |= line.starts_with("> Task :");
        const FROM: &[(&LazyLock<Regex>, Tool)] = &[
            (&GRADLE_CACHED, Tool::Gradle),
            (&TURBO_CACHED, Tool::Turbo),
            (&NX_CACHED, Tool::Nx),
            (&CTEST_SKIPPED, Tool::Ctest),
        ];
        for (pattern, tool) in FROM {
            if let Some(c) = pattern.captures(line)
                && self.cached.len() < not_again::MAX_TASKS
                && !GRADLE_BUILDS.is_match(&c[1])
            {
                let is_test = ["test", "spec", "e2e"].iter().any(|t| c[1].contains(t));
                if *tool == Tool::Turbo && is_test && line.contains("suppressing logs") {
                    self.unseen.insert(c[1].to_string());
                }
                self.cached.insert((*tool, c[1].to_string()));
            }
        }
    }

    /// What Cargo and make say of what they start.
    fn read_builder(&mut self, line: &str) {
        self.cargo.finished |= CARGO_FINISHED.is_match(line);
        self.cargo.started |= CARGO_STARTS.is_match(line)
            // With `-v`, behind its variables. So it names the compiler, too.
            || line.starts_with("Running `")
                && !line.contains("--crate-name ")
                && !line.contains("/build-script-");
        self.cargo.result |= line.starts_with("test result:");
        // In any language: `make: 'test' is up to date.` names what it was
        // asked for in quotes, and no number.
        if let Some(c) = MAKE.captures(line) {
            let name = c[2].trim();
            if name.starts_with('/') {
                // The directory that it goes to, or comes from.
            } else if c[3].contains(|c: char| c.is_ascii_digit()) {
                self.beside = true;
            } else if c.get(1).is_none() {
                self.done.push(name.to_string());
            } else {
                self.done_below.push(name.to_string());
            }
        } else if let Some(c) = GO_TASK.captures(line) {
            self.done.push(c[1].to_string());
        } else {
            self.beside = true;
        }
    }

    /// Whether the command does nothing but call make, and make had nothing
    /// to do for each goal of each call. It says so of a goal for which it
    /// started nothing. A `make` below says it of its own: that stands for the
    /// one above if nothing else was printed, by it or by what it started.
    fn nothing_was_made(&self, asked: &Plan) -> bool {
        if asked.goals.is_empty() || asked.runs || asked.unknown || asked.cargo {
            return false;
        }
        let mut answers: BTreeMap<&str, usize> = BTreeMap::new();
        let below = !self.beside && !self.unread;
        let below = self.done_below.iter().filter(|_| below);
        for name in self.done.iter().chain(below) {
            *answers.entry(name).or_default() += 1;
        }
        let (any, named): (Vec<_>, Vec<_>) = asked.goals.iter().partition(|g| g.is_empty());
        let all_answered = named.iter().all(|g| {
            let left = answers.get_mut(g.as_str());
            left.is_some_and(|n| n.checked_sub(1).map(|fewer| *n = fewer).is_some())
        });
        all_answered && any.len() <= answers.values().sum()
    }

    /// Whether Cargo, alone, started no test. It names each program that it
    /// starts, and each of these its result, unless it has a harness of its
    /// own.
    fn cargo_ran_none(&self, asked: &Plan, root: Option<&Path>) -> bool {
        let alone = asked.cargo && !asked.runs && !asked.unknown && asked.goals.is_empty();
        alone
            && !self.cargo.started
            && !self.cargo.result
            // `cargo test -q` does not name them.
            && (self.cargo.finished || root.is_some_and(|r| !run_config::has_own_harness(r)))
    }

    /// Whether a runner says of its whole run that it was empty.
    fn none(&self) -> bool {
        self.none || self.surefire && !self.surefire_counts
    }

    fn echo(&mut self, name: &str, command: &str) {
        if self.scripts.len() < MAX_SCRIPTS {
            self.scripts.push((name.to_string(), command.to_string()));
        }
        *self.echoes.entry(name.to_string()).or_default() += 1;
        let mut nowhere = Place::new(None);
        self.echoed
            .add(plan_at(command, &mut nowhere).of_a_script());
    }

    /// Whether each of these scripts has printed what is in it.
    fn has_told(&self, scripts: &[String]) -> bool {
        let mut left = self.echoes.clone();
        !self.unread
            && scripts.iter().all(|s| {
                left.get_mut(s)
                    .is_some_and(|n| n.checked_sub(1).map(|fewer| *n = fewer).is_some())
            })
    }

    /// Whether a test ran, as far as this output tells.
    pub(crate) fn some_ran(&self) -> bool {
        self.ran || self.may_have_run && !self.none()
    }

    /// The same where any sign will do.
    fn shows_a_test(&self) -> bool {
        self.some_ran() || self.other_sum == Some(true)
    }
}

/// Whether the output says that no test ran, and nothing in it that some did.
pub(crate) fn no_test_ran(stdout: &str, stderr: &str) -> bool {
    let said = said(None, stdout, stderr);
    none_ran(&asked_for("", None, &said), None, &said)
}

/// The same of the output of `command`, run in `root`, by what was asked for
/// too.
pub(crate) fn no_test_ran_by(
    command: &str,
    root: Option<&Path>,
    stdout: &str,
    stderr: &str,
) -> bool {
    let said = said(root, stdout, stderr);
    none_ran(&asked_for(command, root, &said), root, &said)
        || go_named_no_test(command, stdout, stderr)
}

/// A line that says of tests that they passed, as any runner or script may put
/// it: a number beside `passed` or a word like it (`3 passed, 0 failed`, `Tests
/// passed: 3`, `3/3 tests passed`, `# PASS: 3`), `All tests passed`, or a sum of
/// all with none that failed. It shows no more than that something ran, where
/// nothing else asks for it, so it is read generously. `Some(false)` is a sum
/// of none, or of tests that were all left out: that outweighs that a runner
/// was asked for tests. `cache: 0 passed through` is no sum.
fn other_sum(line: &str) -> Option<bool> {
    if line.len() >= 300 || !GOOD_HINT.is_match(line) {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let has = |of: &[&str]| of.iter().any(|w| lower.contains(w));
    let of_tests = OF_TESTS.is_match(line);
    let number = |c: regex::Captures<'_>| {
        let n = c.iter().skip(1).flatten().next();
        n.map_or(0, |n| n.as_str().parse::<u64>().unwrap_or(0))
    };
    let found = if let Some(all) = OF_ALL.captures(line).map(number) {
        let left_out = LEFT_OUT.captures_iter(line).map(number);
        Some(all > left_out.fold(0, u64::saturating_add))
    } else if let Some(row) = CYPRESS.captures(line).map(number) {
        Some(row > 0)
    } else {
        let numbers = GOOD_NUMBER.captures_iter(line).map(|c| number(c) > 0);
        let found = numbers.reduce(|a, b| a || b);
        found.filter(|_| of_tests || OF_A_SUM.is_match(line))
    };
    let none = || has(&["no tests ran", "no tests passed", "no specs found"]).then_some(false);
    let in_words = || (GOOD_WORDS.is_match(line) && !has(&["not all"])).then_some(true);
    let found = found.or_else(none).or_else(in_words)?;
    let of_others = || OF_OTHERS.is_match(line) || has(&["error", "warning"]) && !has(&["fail"]);
    (of_tests || !of_others()).then_some(found)
}

/// What is known of a run beside whether it says that no test ran.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// Every part of the command only lists or plans tests.
    pub only_plans: bool,
    /// The output shows a test that ran, or a known runner was asked for one.
    pub a_test: bool,
}

/// Whether no test ran, and what else is known.
pub(crate) fn seen(command: &str, root: Option<&Path>, said: &Said) -> (bool, Seen) {
    let asked = asked_for(command, root, said);
    let seen = Seen {
        only_plans: asked.only_plans(),
        a_test: said.shows_a_test() || asked.tests && said.other_sum.is_none(),
    };
    (none_ran(&asked, root, said), seen)
}

/// Whether what is kept of an output shows a test that ran.
pub(crate) fn shows_a_test(stdout: &str, stderr: &str) -> bool {
    said(None, stdout, stderr).shows_a_test()
}

/// What `command` asks for in `root`, with what was printed of its scripts.
fn asked_for(command: &str, root: Option<&Path>, said: &Said) -> Plan {
    let mut asked = plan_at(command, &mut Place::new(root));
    // `true` stands for itself: whoever wrote it there means it.
    asked.other |= asked == Plan::default();
    if !asked.scripts.is_empty() || asked.other {
        let mut echoed = said.echoed.clone();
        // Those of a script that was read are known.
        if asked.scripts.is_empty() {
            echoed.goals.clear();
        }
        asked.add(echoed);
    }
    // A script is what it printed that it runs. One that did not say so
    // (yarn 2 does not) can be anything.
    if !said.has_told(&asked.scripts) {
        asked.other = true;
        asked.unknown = true;
    }
    asked
}

/// Whether no test ran, by what was asked for in `root` and what was said of
/// it.
fn none_ran(asked: &Plan, root: Option<&Path>, said: &Said) -> bool {
    if !asked.other && asked.has_listing() {
        let none = if asked.leaves_out {
            !said.ran && !said.may_have_run && !said.other_task
        } else {
            asked.dry || !said.ran
        };
        if none {
            return true;
        }
    }
    if !said.ran
        && !said.may_have_run
        && (said.nothing_was_made(asked) || said.cargo_ran_none(asked, root))
    {
        return true;
    }
    // What was listed is no news beside a part that does more.
    let listed = said.listed && !asked.has_listing();
    !said.ran && (said.none() || !said.may_have_run && (said.may_be_none || listed))
}

/// Reads whole lines of an output that are not kept. Only those are looked
/// at that hold a word some rule needs. Returns how many that were.
pub(crate) fn read_lines(lines: &[u8], said: &mut Said) -> usize {
    // They have not been cleaned with the rest: see `crate::plain`.
    let text = String::from_utf8_lossy(lines);
    let text = crate::plain::plain(&text);
    let lines = text.as_bytes();
    let mut looked_at = 0;
    let mut from = 0;
    while let Some(m) = WORDS_BYTES.find_at(lines, from) {
        let start = lines[..m.start()].iter().rposition(|b| *b == b'\n');
        let start = start.map_or(0, |i| i + 1).max(from);
        let end = lines[m.end()..].iter().position(|b| *b == b'\n');
        let end = end.map_or(lines.len(), |i| m.end() + i);
        // No runner writes a sum that long.
        let line = &lines[start..end.min(start + MAX_LINE)];
        let line = String::from_utf8_lossy(line);
        said.read(&line, None);
        // Which of the points is a suite's is not told here: in doubt, none.
        said.may_have_run |= TAP_POINT.is_match(&line) && !TAP_NO_RUN.is_match(&line);
        looked_at += 1;
        from = end;
    }
    looked_at
}

pub(crate) const MAX_LINE: usize = 64 * 1024;
/// How many scripts are looked at that the output names.
const MAX_SCRIPTS: usize = 200;

/// What a line says, also behind the name of a package: with several, that
/// may stand before it.
fn says_with_name(line: &str) -> impl Iterator<Item = Says> {
    std::iter::once(line)
        .chain(without_name(line))
        .filter_map(says)
}

/// The line behind what can be the name of a package.
pub(crate) fn without_name(line: &str) -> impl Iterator<Item = &str> {
    [&*PACKAGE, &*PACKAGE_TASK]
        .into_iter()
        .filter_map(move |p| p.find(line).map(|m| &line[m.end()..]))
}

/// Reads what a run printed. `root` is where it ran.
pub(crate) fn said(root: Option<&Path>, stdout: &str, stderr: &str) -> Said {
    let mut said = Said::default();
    let mut node = NodeFiles::new(root);
    for (stream, text) in [stdout, stderr].into_iter().enumerate() {
        said.stream = stream;
        let mut tap = Tap::default();
        let mut echo = Echo::default();
        said.around = Around::default();
        for raw in text.lines() {
            if raw == crate::runner::CUT_LINE {
                said.sums[stream].cut_here();
            }
            echo.read(raw, &mut said);
            node.read(raw);
            tap.read(raw, &node);
            tap.has_sum |= said.read(raw, Some(&mut node));
        }
        echo.end(&mut said);
        if let Some(says) = tap.says() {
            said.add(says);
        }
    }
    said.node = node.names;
    said
}

/// The commands of scripts, as they are printed before they run: by npm and
/// pnpm in a line of its own below the name of the script, both after `> `,
/// and by yarn after `$ `.
#[derive(Default)]
struct Echo<'a> {
    block: Vec<&'a str>,
}

impl<'a> Echo<'a> {
    fn read(&mut self, raw: &'a str, said: &mut Said) {
        if let Some(line) = raw.strip_prefix("> ") {
            self.block.push(line);
            return;
        }
        if !self.block.is_empty() {
            self.end(said);
        }
        if let Some(command) = raw.strip_prefix("$ ") {
            said.echo("", command);
        }
    }

    fn end(&mut self, said: &mut Said) {
        // `x@1.0.0 test`, with the directory after it in pnpm, or `test`.
        let named = usize::from(self.block.len() > 1);
        let command = self.block.split_off(named).join("\n");
        let mut words = self.block.first().unwrap_or(&"").split_whitespace();
        let (first, second) = (words.next().unwrap_or(""), words.next());
        if !command.is_empty() {
            said.echo(second.unwrap_or(first), &command);
        }
        self.block.clear();
    }
}

/// Sums that are only those of a runner below something else that it prints.
/// A wrapper may well write `1 skipped`, too.
#[derive(Debug, Clone, Default)]
struct Around {
    playwright: bool,
    ava: bool,
    ctest: bool,
    phpunit: bool,
    mocha: bool,
}

impl Around {
    fn says(&mut self, line: &str) -> Option<Says> {
        let mocha = std::mem::replace(&mut self.mocha, false);
        match line.as_bytes().first()? {
            b'R' => self.playwright |= PLAYWRIGHT_STARTS.is_match(line),
            b'P' => self.phpunit |= line.starts_with("PHPUnit "),
            b'T' if CTEST_NAME.is_match(line) => self.ctest = true,
            b'T' if self.ctest && CTEST_LISTED.is_match(line) => return Some(Says::Listed),
            b'A' if self.phpunit && PHPUNIT_LISTED.is_match(line) => return Some(Says::Listed),
            b'"' if line.starts_with("\"tests\": ") => self.mocha = true,
            b'"' if mocha => {
                let c = MOCHA_PASSES.captures(line)?;
                return Some(if c[1].bytes().any(|b| b != b'0') {
                    Says::Ran
                } else {
                    Says::MayBeNone
                });
            }
            b'1'..=b'9' if self.playwright && PLAYWRIGHT_SKIPPED.is_match(line) => {
                return Some(Says::MayBeNone);
            }
            b'1'..=b'9' if self.ava && AVA_SKIPPED.is_match(line) => {
                return Some(Says::MayBeNone);
            }
            0xe2 => self.ava |= line == "─",
            _ => {}
        }
        None
    }
}

/// The points of a TAP stream. Many producers print no sum.
#[derive(Default)]
struct Tap {
    plan: bool,
    empty_plan: bool,
    skipped: bool,
    todo: bool,
    ran: usize,
    /// The last point was counted.
    last_ran: bool,
    /// Node's own sum is there, which knows more than the points.
    has_sum: bool,
    /// How far in the last line of TAP was: a point that stands further out
    /// than the one before it is the sum of those.
    indent: usize,
}

impl Tap {
    fn read(&mut self, raw: &str, node: &NodeFiles<'_>) {
        let line = raw.trim();
        let indent = raw.len() - raw.trim_start().len();
        if let Some(count) = line.strip_prefix("1..") {
            let digits = count.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && !count[digits..].starts_with(|c: char| c != ' ') {
                self.plan = true;
                self.empty_plan |= count[..digits].bytes().all(|b| b == b'0');
                self.indent = indent;
            }
            return;
        }
        // The end of the points below one, or of anything that is printed.
        if line == "}" {
            self.indent = self.indent.min(indent);
            return;
        }
        // Node says of a point what it was.
        if line == "type: 'suite'" && std::mem::take(&mut self.last_ran) {
            self.ran -= 1;
            return;
        }
        let Some(rest) = line
            .strip_prefix("not ok ")
            .or_else(|| line.strip_prefix("ok "))
            .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        else {
            return;
        };
        let sum = indent < self.indent || rest.ends_with('{');
        self.indent = indent;
        self.last_ran = false;
        if TAP_NO_RUN.is_match(rest) {
            self.skipped |= TAP_SKIP.is_match(rest);
            self.todo |= !TAP_SKIP.is_match(rest);
        } else if !sum && !(indent == 0 && node.last_was_one) {
            self.last_ran = true;
            self.ran += 1;
        }
    }

    fn says(&self) -> Option<Says> {
        if self.has_sum || !self.plan {
            None
        } else if self.ran > 0 {
            Some(Says::MayHaveRun)
        } else {
            (self.empty_plan || self.skipped && !self.todo).then_some(Says::MayBeNone)
        }
    }
}

/// Files that Node's runner counts as a test each, because nothing in them
/// was one, or because a pattern left out all that they hold. The reports
/// are the same: which it is, the file tells.
pub(crate) struct NodeFiles<'a> {
    root: Option<&'a Path>,
    /// Points for such files since the last sum.
    files: usize,
    last_was_one: bool,
    /// Whether something ran within the point that comes next.
    inner: bool,
    /// The names of all of them, and those in each format whose sum is still to
    /// come: a test can print a line that is in another one.
    names: BTreeSet<String>,
    open: [BTreeSet<String>; 3],
    /// The files below `root` by their last name, once they are needed.
    known: Option<BTreeMap<std::ffi::OsString, Vec<PathBuf>>>,
    /// What was found of each name, and how many had to be looked for.
    left_out: BTreeMap<String, bool>,
    looked_for: usize,
}

impl<'a> NodeFiles<'a> {
    pub(crate) fn new(root: Option<&'a Path>) -> Self {
        Self {
            root,
            names: BTreeSet::new(),
            open: Default::default(),
            files: 0,
            last_was_one: false,
            inner: false,
            known: None,
            left_out: BTreeMap::new(),
            looked_for: 0,
        }
    }

    fn read(&mut self, raw: &str) {
        let Some(root) = self.root else { return };
        let name = [&*NODE_SPEC_POINT, &*NODE_TAP_POINT, &*NODE_JUNIT_POINT]
            .iter()
            .enumerate()
            .find_map(|(i, p)| Some((i, p.captures(raw)?)))
            .map(|(i, c)| (i, c.extract::<1>().1[0].to_string()));
        let Some((format, name)) = name else {
            let line = raw.trim_start();
            self.last_was_one = false;
            let point = ["ok ", "not ok ", "✔ ", "✖ "]
                .iter()
                .any(|p| line.starts_with(p));
            if point && line.len() < raw.len() && !TAP_SKIP.is_match(line) {
                self.inner = true;
            }
            return;
        };
        let inner = std::mem::take(&mut self.inner);
        let is_file = !inner && NODE_FILE.is_match(&name);
        self.last_was_one = is_file && self.is_left_out(root, &name);
        self.open[format].extend(is_file.then_some(name));
        self.files += usize::from(self.last_was_one);
    }

    /// Whether this line is Node's sum, and counts nothing but such files.
    fn only_files(&mut self, line: &str) -> bool {
        let Some(c) = NODE.captures(line).filter(|c| &c[1] == "pass") else {
            return false;
        };
        let format = ["ℹ", "#", "<"].iter().position(|m| line.starts_with(m));
        self.names.append(&mut self.open[format.unwrap_or(0)]);
        let files = std::mem::take(&mut self.files);
        files > 0 && c[2].parse::<usize>().is_ok_and(|n| n <= files)
    }

    /// Whether the file `name` holds tests, though none of them ran. It may
    /// be named from a directory below `root`: then all that it can be do.
    fn is_left_out(&mut self, root: &Path, name: &str) -> bool {
        let name = name.replace('\\', "/").replace("&amp;", "&");
        if let Some(known) = self.left_out.get(&name) {
            return *known;
        }
        let files = self.find(root, &name);
        let left_out = !files.is_empty() && files.iter().all(|f| declares_node_tests(f, &name));
        self.left_out.insert(name, left_out);
        left_out
    }

    /// The files that the name in a list can be of.
    pub(crate) fn find(&mut self, root: &Path, name: &str) -> Vec<PathBuf> {
        let name = name.replace('\\', "/").replace("&amp;", "&");
        let direct = root.join(&name);
        if direct.is_file() {
            vec![direct]
        } else if self.looked_for >= MAX_LOOKED_FOR {
            Vec::new()
        } else {
            self.looked_for += 1;
            let known = self.known.get_or_insert_with(|| {
                let mut by_name: BTreeMap<_, Vec<PathBuf>> = BTreeMap::new();
                for f in crate::artifact::project_files(root).unwrap_or_default() {
                    if let Some(last) = f.file_name() {
                        by_name.entry(last.to_os_string()).or_default().push(f);
                    }
                }
                by_name
            });
            let last = Path::new(&name).file_name().unwrap_or_default();
            let same = known.get(last).into_iter().flatten();
            let named = same.filter(|f| f.ends_with(&name));
            named.map(|f| root.join(f)).collect()
        }
    }
}

/// How many names of files that are not where the run started are looked for:
/// each is compared with every file of its last name.
const MAX_LOOKED_FOR: usize = 1000;

/// Whether the file declares tests with `node:test`, though none of them ran.
/// One that is called `name`, as the file is, did, and so may one of a file
/// that asks for its own name.
fn declares_node_tests(file: &Path, name: &str) -> bool {
    let last = name.rsplit('/').next().unwrap_or(name);
    crate::analyzer::read_source_lossy(file).is_ok_and(|source| {
        let named = |q: char| source.contains(&format!("{last}{q}"));
        !['\'', '"', '`'].into_iter().any(named)
            && !OWN_NAME.is_match(&source)
            && takes_node_tests(file, &source, 0)
    })
}

/// A script without its comments, and without the strings and templates that
/// talk about `node:test`: only a string that is nothing else can import it.
/// `None` if it cannot be read.
fn code_of(file: &Path, source: &str) -> Option<String> {
    let language = crate::language::Language::from_path(file)?;
    let tree = crate::analyzer::parse_guarded(language, source).ok()?;
    let mut code = source.as_bytes().to_vec();
    crate::walk::preorder(tree.root_node(), |n, _| {
        let text = &source[n.byte_range()];
        let talks = match n.kind() {
            "string" | "template_string" => {
                text.contains("node:test") && text.len() > "'node:test'".len()
            }
            kind => kind.contains("comment"),
        };
        if talks {
            code[n.byte_range()].fill(b' ');
            return crate::walk::Visit::Skip;
        }
        crate::walk::Visit::Descend
    });
    String::from_utf8(code).ok()
}

/// Whether `source` takes from `node:test` what declares a test, itself or
/// from a file of the project that does.
pub(crate) fn takes_node_tests(file: &Path, source: &str, depth: usize) -> bool {
    let words = |names: &str| -> Vec<String> {
        let words = names.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
        words.map(str::to_string).collect()
    };
    if !NODE_TEST.is_match(source) && !NODE_IMPORT.is_match(source) {
        return false;
    }
    let Some(source) = code_of(file, source) else {
        return false;
    };
    const OTHER: &[&str] = &[
        "", "type", "mock", "before", "after", "run", "assert", "snapshot",
    ];
    let mut others = 0;
    for c in NODE_IMPORT.captures_iter(&source) {
        let names = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
        let (names, from) = (words(names), &c[3]);
        if from == "node:test" {
            if names.iter().any(|w| !OTHER.contains(&w.as_str())) {
                return true;
            }
            others += 1;
        } else if depth < 3
            && names
                .iter()
                .any(|w| matches!(w.as_str(), "test" | "it" | "describe" | "suite"))
            && let Some((at, inner)) = ["", ".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"]
                .iter()
                .map(|end| file.with_file_name(format!("{from}{end}")))
                .filter(|p| p.is_file())
                .find_map(|p| Some((crate::analyzer::read_source_lossy(&p).ok()?, p)))
                .map(|(text, p)| (p, text))
            && takes_node_tests(&at, &inner, depth + 1)
        {
            return true;
        }
    }
    // `require("node:test")("adds", …)`, and what else is not an import.
    // `require("node:test").mock` is none either.
    let uses = NODE_TEST.find_iter(&source).filter(|m| {
        let member = NODE_MEMBER.captures(&source[m.end()..]);
        !member.is_some_and(|c| OTHER.contains(&&c[1]))
    });
    uses.count() > others
}

/// Whether `go test -v` names no test, though packages passed: a `TestMain`
/// that never calls `m.Run`, say. Without `-v` Go names none in any case, and
/// what goes through a pipe or into a file is not all here.
pub(crate) fn go_named_no_test(command: &str, stdout: &str, stderr: &str) -> bool {
    let verbose = command.split(['\n', ';', '&']).any(|c| {
        let mut words = c.split_whitespace().skip_while(|w| *w != "go").skip(1);
        words.next() == Some("test")
            && words
                .take_while(|w| *w != "-args")
                .any(|w| matches!(w, "-v" | "-v=true" | "-test.v" | "--v" | "-json"))
    });
    if !verbose || command.contains(['|', '>', '`']) || command.contains("$(") {
        return false;
    }
    let mut passed = false;
    for text in [stdout, stderr] {
        for line in text.lines() {
            let line = line.trim();
            let from_go = go_json(line);
            let line = from_go.as_ref().map_or(line, |(line, _)| line).trim();
            if GO_PACKAGE.is_match(line) {
                passed = true;
            } else if line.starts_with("=== RUN") || says(line) == Some(Says::Ran) {
                // By Go, or by another runner after it.
                return false;
            }
        }
    }
    passed
}

/// What Go would have printed without `-json`, and whether it is of a test.
fn go_json(line: &str) -> Option<(String, bool)> {
    if !(line.starts_with('{') && line.contains("\"Output\"")) {
        return None;
    }
    let event: serde_json::Value = serde_json::from_str(line).ok()?;
    let output = event.get("Output")?.as_str()?.to_string();
    Some((output, event.get("Test").is_some()))
}

macro_rules! pattern {
    ($see:vis $name:ident, $text:literal) => {
        $see static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

// `api:test: ` of Turborepo, `[api]: ` of Yarn, `api-1  | ` of Docker Compose,
// and `packages/api test: ` of pnpm.
pattern!(PACKAGE, r"^(?:\[[^\]]+\]:?|\S+:|\S+ +\|) +");
pattern!(PACKAGE_TASK, r"^\S+ \S+: +");
// unittest. How many it skipped, which it says below, does not tell whether
// others ran: a class or a subtest that is skipped is not counted here.
pattern!(pub(crate) UNITTEST, r"^Ran (\d+) tests? in ");
pattern!(
    SUREFIRE_GOAL,
    r"^(\[INFO\] )?--- (maven-)?(surefire|failsafe)(-plugin)?:\S+:(test|integration-test)\b"
);
// Cargo.
pattern!(pub(crate) CARGO, r"^test result: \w+\. (\d+) passed; (\d+) failed\b");
pattern!(pub(crate) NEXTEST, r"^Summary \[.*\] +(\d+)(?:/\d+)? tests? run:");
// Go: `ok  	pkg	0.1s`, and `--- PASS: TestA`.
pattern!(pub(crate) GO_PACKAGE, r"^ok\s*\t\S+\t");
pattern!(GO_TEST, r"^--- (PASS|FAIL): \S");
// Node's own runner: in TAP `# pass 1`, in its spec reporter `ℹ pass 1`.
// Its JUnit reporter has the TAP sum in comments.
pattern!(NODE, r"^(?:#|ℹ|<!--) (pass|fail) +(\d+)(?: -->)?$");
// A point that is in no other: of a test or of a file.
pattern!(NODE_SPEC_POINT, r"^✔ (.+) \(\d+(?:\.\d+)?ms\)$");
pattern!(NODE_TAP_POINT, r"^ok \d+ - (.+)$");
pattern!(NODE_JUNIT_POINT, r#"^\t<testcase name="([^"]+)""#);
pattern!(pub(crate) NODE_FILE, r"\.[cm]?[jt]sx?$");
// An import of `node:test`, or of a file beside.
pattern!(
    pub(crate) NODE_IMPORT,
    r#"(?:import\s+([^;'"`]*?)\s+from\s*|(?:const|let|var)\s+([^;=]*?)\s*=\s*(?:await\s+)?(?:require|import)\s*\(\s*)['"`](node:test|\.{1,2}/[^'"`\s]+)['"`]\s*\)?(?:\s*(?:;|\n|$))"#
);
// Any use of it, and what is taken from it on the spot.
pattern!(
    NODE_TEST,
    r#"(?:\bfrom|\b(?:require|import|getBuiltinModule)\s*\()\s*['"`]node:test['"`]"#
);
pattern!(NODE_MEMBER, r"^\s*\)\s*\.\s*(\w+)");
// What a file calls itself.
pattern!(
    pub(crate) OWN_NAME,
    r"\b__filename\b|\bimport\s*\.\s*meta\b|\.\s*filename\b|\bprocess\s*\.\s*argv\b"
);
pattern!(TAP_SKIP, r"(?i)#\s*skip");
// Of a test that is yet to do, a failure is no failure.
pattern!(pub(crate) TAP_NO_RUN, r"(?i)#\s*(?:skip|todo)");
pattern!(TAP_POINT, r"^\s*(?:not )?ok \d+\b");
// Mocha: `1 passing (5ms)`.
pattern!(MOCHA, r"^(\d+) (passing|failing)\b");
// Jest: `Tests: 1 skipped, 2 passed, 3 total`; Vitest: `Tests  1 passed (1)`.
pattern!(pub(crate) JEST, r"^Tests:\s+(.*)\b\d+ total$");
pattern!(pub(crate) VITEST, r"^Tests  +(.*)\(\d+\)$");
pattern!(
    PASSED_OR_FAILED,
    r"\b(\d+) (?:passed|failed|errors?|xfailed|xpassed)\b"
);
// Both in JSON: `"numPassedTests":1`.
pattern!(JEST_JSON, r#""numPassedTests": ?(\d+)"#);
// Pytest: `=== 1 passed, 2 deselected in 0.01s ===`. A program may well log `2
// failures in 5 minutes`.
pattern!(
    pub(crate) PYTEST,
    r"^(?:=+ )?(\d+ (?:passed|failed|errors?|skipped|deselected|xfailed|xpassed|warnings?|reruns?|subtests passed)\b(?:, \d+ (?:subtests )?[a-z]+)*) in \d+\.\d+(?:s| seconds)(?: \(.*\))?(?: =+)?$"
);
// `1 test collected in 0.01s`: with `--collect-only`, and then none ran.
// `collected 1 item` is printed before any run.
pattern!(
    PYTEST_COLLECTED,
    r"^(?:=+ )?(?:no|\d+(?:/\d+)?) tests? collected\b.* in \d"
);
// AVA.
pattern!(AVA, r"^([1-9]\d*) tests? passed$");
// Playwright and AVA, if nothing passed: `2 skipped`, `1 test skipped`.
pattern!(pub(crate) PLAYWRIGHT, r"^(\d+) passed \(");
pattern!(PLAYWRIGHT_FLAKY, r"^[1-9]\d* flaky$");
pattern!(
    pub(crate) PLAYWRIGHT_STARTS,
    r"^Running \d+ tests? using \d+ workers?\b"
);
pattern!(PLAYWRIGHT_SKIPPED, r"^\d+ skipped$");
pattern!(AVA_SKIPPED, r"^\d+ tests? skipped$");
// Mocha's reporters for programs.
pattern!(MOCHA_PASSES, r#"^"passes": (\d+),$"#);
pattern!(MOCHA_STREAM, r#"^\["end",\{.*"passes": ?(\d+)[,}]"#);
// JUnit's format on the console.
pattern!(SUITE, r"<testsuites?\b([^>]*)>");
pattern!(SUITE_TESTS, r#"\btests="(\d+)""#);
pattern!(SUITE_SKIPPED, r#"\b(?:skipped|disabled)="(\d+)""#);
// Behind the name of the browser.
pattern!(KARMA, r"\bExecuted (\d+) of \d+ ");
pattern!(CUCUMBER, r"^(\d+) scenarios?(?: \((.*)\))?$");
pattern!(PASSED, r"\b(\d+) passed\b");
pattern!(BEHAVE, r"^(\d+) scenarios? passed, (\d+) failed");
pattern!(
    BUSTED,
    r"^(\d+) success(?:es)? / (\d+) failures? / (\d+) errors?"
);
pattern!(PROVE, r"^Files=\d+, Tests=(\d+)");
pattern!(EXUNIT_NONE, r"^0 tests, 0 failures\b");
// `cargo test --no-run`, and `cargo test -- --list`.
pattern!(CARGO_COMPILED, r"^Executable (?:unittests )?\S+ \(.+\)$");
pattern!(CARGO_LISTED, r"^\d+ tests?, \d+ benchmarks?$");
// `Finished `test` profile [unoptimized] target(s) in 0.1s`, and before 1.80
// `Finished test [unoptimized] …`.
pattern!(CARGO_FINISHED, r"^Finished .*\] target\(s\) in ");
pattern!(
    CARGO_STARTS,
    r"^(?:Running (?:unittests )?\S+(?: \(.+\))?|Doc-tests \S+)$"
);
// Not its errors and warnings: `make: *** […]`, `make: Warning: File …`.
pattern!(
    MAKE,
    r#"^(?:\S*/)?g?make(\[\d+\])?: [^:*'"`‘’‚“”„«»]*['"`‘’‚“”„«»]([^'"`‘’‚“”„«»]+)['"’‘“”«»](.*)$"#
);
pattern!(GO_TASK, r#"^task: Task "([^"]+)" is up to date$"#);
// The points of `pytest -qq`, which prints no sum. `,`, `u` and `-` are of
// subtests.
pattern!(PYTEST_POINTS, r"^([.sxXFERu,-]+) +\[ *\d+(?:%|/\d+)\]$");
// `test_a.py::test_a PASSED [100%]`, below the same name without a result
// if the test has subtests.
pattern!(
    PYTEST_RESULT,
    r"^\S+\.py::\S.* (?:SUB)?(?:PASSED|FAILED|XFAIL|XPASS|PASS|FAIL)\b"
);
// `test_a.py: 2` of `pytest --co -qq`, and `test_a.py::test_a` of `-q`.
pattern!(
    PYTEST_FILES,
    r"^(?:\S*/)?(?:test_[^/\s]*|[^/\s]*_test|tests?)\.py(?:: \d+|::\S+)$"
);
// `pytest --markers`, and `--help`.
pattern!(
    PYTEST_HELP,
    r"^(?:@pytest\.mark\.\w+(?:\(.*\))?: |usage: .*\bpy\.?test\b.* \[options\] )"
);
pattern!(GRADLE_DRY, r"^:(?:\S+:)?(?:test|\w+Tests?) SKIPPED$");
// `ctest -N`: `Test #1: adds`, and `Total Tests: 1`.
pattern!(CTEST_NAME, r"^Test +#\d+: ");
pattern!(CTEST_LISTED, r"^Total Tests: \d+$");
pattern!(PLAYWRIGHT_LISTED, r"^Total: \d+ tests? in \d+ files?$");
pattern!(
    PHPUNIT_LISTED,
    r"^Available (?:tests?|test suites?|groups?)(?:\(s\))?:$"
);
pattern!(TURBO, r"^Tasks: +0 successful, 0 total$");
pattern!(NONE_FOUND, r"^No .+ found, exiting with code 0");
// Minitest and test-unit.
pattern!(
    pub(crate) RUBY,
    r"^(\d+) (?:runs|tests), \d+ assertions, \d+ failures, \d+ errors(?:, (\d+) pendings, (\d+) omissions|, (\d+) skips)?"
);
pattern!(
    pub(crate) RSPEC,
    r"^(\d+) examples?, \d+ failures?(?:, (\d+) pending)?"
);
pattern!(
    pub(crate) PHPUNIT,
    r"^(?:OK \((\d+) tests?, |Tests: (\d+), Assertions: \d+(?:.*\bSkipped: (\d+))?)"
);
// Maven, without the counts of a single class being told from the sum.
pattern!(
    pub(crate) SUREFIRE,
    r"Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)"
);
pattern!(GRADLE, r"^> Task :(?:\S+:)?(?:test|\w+Tests?)\b *(\S*)$");
pattern!(GRADLE_CACHED, r"^> Task (:\S+) +(?:UP-TO-DATE|FROM-CACHE)$");
pattern!(TURBO_CACHED, r"^([\w@/.:#-]+): cache hit,");
pattern!(
    NX_CACHED,
    r"nx run ([\w@/.-]+:[\w.-]+)\S*(?: .*)? +\[(?:local cache|remote cache|existing outputs match the cache.*)\]"
);
pattern!(
    CTEST_SKIPPED,
    r"^\d+/\d+ Test +#\d+: (\S+) \.*\*\*\*(?:Skipped|Not Run \(Disabled\)) "
);
pattern!(GRADLE_TASK, r"^> Task (\S+) *(\S*)$");
// Of any other, a build may well be the one that runs its tests (`smoke`).
pattern!(
    GRADLE_BUILDS,
    r"(?:^|:)(?:(?:compile|process|generate|lint|checkstyle|pmd|spotbugs|spotless|detekt|ktlint|merge|package|assemble|bundle)(?:[A-Z]\w*)?|\w*(?:[cC]lasses|[jJ]ar|[wW]ar|[zZ]ip|[tT]ar|[jJ]avadoc|Scripts)|build|clean|check|installDist)$"
);
pattern!(DOTNET, r"\bPassed: +(\d+)\b");
pattern!(pub(crate) DENO, r"^(?:ok|FAILED) \| (\d+) passed.* \| (\d+) failed\b");
pattern!(pub(crate) BUN, r"^Ran (\d+) tests? across ");
pattern!(XCTEST, r"^Executed (\d+) tests?, with ");
pattern!(SWIFT_TESTING, r"Test run with (\d+) tests? ");
pattern!(GTEST, r"^\[==========\] Running (\d+) tests? from ");
pattern!(CTEST, r"\d+ tests failed out of (\d+)$");
pattern!(
    SCALA,
    r"^(?:\[info\] )?Tests: succeeded (\d+), failed (\d+)"
);

// For `other_sum`.
pattern!(
    GOOD_HINT,
    r"(?i-u)pass|succe|\bok *[:=(]|fail|done \d|\bran\b|tests? run|no specs"
);
pattern!(
    GOOD_NUMBER,
    r"(?ix)(?: (?: ^|[^\w.%:] )(\d+)(?: (?:/|\ (?:out\ )?of\ )\d+ )?
        (?: (?:\ (?:unit|total|tests?|specs?|cases?|examples?|assertions?|suites?))+\)? )?
        \ *(?: pass(?:ed|es|ing)?|succe(?:eded|ssful|ss(?:es)?) )
    | \b(?: (?:pass(?:ed|es|ing)?|succe(?:eded|ssful|ss(?:es)?))(?:\ tests)?|ok\ *[:=(] )
        [\s:=()\]]*(?: (?:passes|successes|total)[\s=]* )?
        (\d+)(?: (?:/|\ (?:out\ )?of\ )\d+ )?
    ) (?: \s*\.*$ | \.[\s.] | \s*[^\w\s.%] | \s+(?: \d | (?:in|of|and|with|after)\b
        | total|fail|skip|pend|warn|error|case|test|spec|example|assert|scenario|suite ) )"
);
// A line that speaks of tests; or else, that reads as a sum of them, which
// `latest: 3 succeeded` does not.
pattern!(
    OF_TESTS,
    r"(?i)(?:\b|_|doc|unit)tests?(?:ed|ing|cases?)?\b|\b(?:specs?|examples?|assert\w*|scenarios?)\b"
);
pattern!(
    OF_A_SUM,
    r"(?i)^\W*(?:\d|succe|ok\b)|\b(?:pass|fail|skip|pending|total\b|executed\b|results?\b)"
);
pattern!(
    OF_ALL,
    r"(?i)^(?:\d+ doctests?, )?(\d+) (?:specs?|tests?|examples?),? \d+ failures?|^(?:done|ran:?) (\d+) tests?\b|\b(\d+) tests? run\b|\btotal: (\d+), errors: \d+, failed:"
);
pattern!(
    LEFT_OUT,
    r"(?i)(\d+) (?:skipped|pending|excluded|ignored)|skipped: (\d+)"
);
// Its table; and tox, nox and Nx, which count no tests.
pattern!(CYPRESS, r"All specs passed!\s+\S+\s+\d+\s+(\d+|-)");
pattern!(
    GOOD_WORDS,
    r"(?i)\btests? (?:have |suite \S+ )?(?:passed|succeeded|successful|ok)\b|^\S+: OK \(\d|\bsession \S+ was successful|\bran target (?:[\w-]+-)?(?:test|e2e)(?::\w+)? for "
);
// Of a build, a linter or a scan, unless the line speaks of tests.
pattern!(
    OF_OTHERS,
    r"(?i)\b(?:build|lint\w*|check(?:s|ed)?|files?|links?|tasks?|steps?)\b"
);

/// Said of a run, or a part of it, in so many words.
const NONE: &[&str] = &[
    "collected 0 items",
    "no tests ran",
    "NO TESTS RAN",
    "[no test files]",
    "[no tests to run]",
    "No tests found, exiting with code 0",
    "No test files found, exiting with code 0",
    "No tests executed!",
    "No tests to run.",
    "Tests are skipped.",
    "No tests were executed",
    "No tests were found!!!",
    "No examples found.",
    "No test is available in ",
    "No test matches the given testcase filter",
];

/// The same, by runners that may stand beside others.
const MAY_BE_NONE: &[&str] = &[
    // Jest.
    "No tests found related to files changed since ",
    "No failed test found.",
    // Prove.
    "Result: NOTESTS",
    // `mix test`, and Swift.
    "There are no tests to run",
    "No matching test cases were run",
    // Turborepo, Nx and pnpm, if a change touches no package.
    "No tasks were executed",
    "No tasks were run",
    "No projects matched the filters",
    "None of the selected packages has a ",
    "No packages found with the lifecycle script ",
    // Meson.
    "No tests defined.",
    "No suitable tests defined.",
];

const LISTED: &[&str] = &["The following Tests are available:", "Listing tests:"];

/// A word of each rule there is, so that most lines need no other look.
const WORDS_OF_RULES: &[&str] = &[
    // Of the lines around one, too: see `Around`.
    "Running ",
    "PHPUnit ",
    "Available ",
    "Test ",
    "Total Tests: ",
    "\"tests\": ",
    "─",
    "Ran ",
    " run:",
    "Tests ",
    "Tests:",
    "tests ran",
    "TESTS",
    " passing",
    " failing",
    " passed",
    " failed",
    " flaky",
    " skipped",
    " SKIPPED",
    "Passed:",
    "Executed ",
    "Test run with",
    "[=====",
    "test result:",
    "scenario",
    "success",
    " assertions",
    " example",
    "OK (",
    "surefire",
    "failsafe",
    "# pass",
    "# fail",
    "\u{2139} ",
    "<!-- ",
    "> Task :",
    "ok\t",
    "ok \t",
    "ok  \t",
    "\"Output\"",
    "--- PASS",
    "--- FAIL",
    "cache hit",
    "nx run ",
    " in 0",
    " in 1",
    " in 2",
    " in 3",
    " in 4",
    " in 5",
    " in 6",
    " in 7",
    " in 8",
    " in 9",
    "ok 0",
    "ok 1",
    "ok 2",
    "ok 3",
    "ok 4",
    "ok 5",
    "ok 6",
    "ok 7",
    "ok 8",
    "ok 9",
    "exiting with code",
    "numPassedTests",
    "\"passes\"",
    "<testsuite",
    "Files=",
    "0 tests, 0 failures",
    "Executable ",
    " benchmark",
    " tests in ",
    " test in ",
    "Tasks: ",
    "collected",
    "Finished ",
    "Doc-tests ",
    "make: ",
    "make[",
    "is up to date",
    "%]",
    // `[ 69/200]`
    "0]",
    "1]",
    "2]",
    "3]",
    "4]",
    "5]",
    "6]",
    "7]",
    "8]",
    "9]",
    ".py: ",
    ".py::",
    "@pytest.mark.",
    "usage: ",
];

fn words_of_rules() -> String {
    let all = [WORDS_OF_RULES, NONE, MAY_BE_NONE, LISTED].concat();
    let all: Vec<String> = all.iter().map(|w| regex::escape(w)).collect();
    all.join("|")
}

static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(&words_of_rules()).expect("a pattern"));
static WORDS_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    let all = [words_of_rules(), crate::run_outcome::in_any_sum()].join("|");
    regex::bytes::Regex::new(&all).expect("a pattern")
});

/// Whether one of the numbers of `passed` and `failed` in `counts` is not 0.
fn any(counts: &str) -> bool {
    PASSED_OR_FAILED
        .captures_iter(counts)
        .any(|c| c[1].bytes().any(|b| b != b'0'))
}

fn says(line: &str) -> Option<Says> {
    sum(line).or_else(|| less_than_a_sum(line))
}

fn number(c: &regex::Captures<'_>, i: usize) -> usize {
    c.get(i).map_or(0, |m| m.as_str().parse().unwrap_or(1))
}

/// What a runner says of its whole run.
fn sum(line: &str) -> Option<Says> {
    if NONE.iter().any(|s| line.contains(s)) {
        return Some(Says::NoneRan);
    }
    // The first number is of the tests that ran.
    for p in [
        &*UNITTEST,
        &*NEXTEST,
        &*MOCHA,
        &*PLAYWRIGHT,
        &*DOTNET,
        &*BUN,
        &*XCTEST,
        &*SWIFT_TESTING,
        &*GTEST,
        &*CTEST,
    ] {
        if let Some(c) = p.captures(line) {
            return some(number(&c, 1) > 0);
        }
    }
    // Any of them is.
    for p in [&*CARGO, &*DENO, &*SCALA] {
        if let Some(c) = p.captures(line) {
            return some((1..c.len()).any(|i| number(&c, i) > 0));
        }
    }
    // The others are of tests that did not run after all.
    for p in [&*RUBY, &*RSPEC, &*SUREFIRE] {
        if let Some(c) = p.captures(line) {
            return some(number(&c, 1) > (2..c.len()).map(|i| number(&c, i)).sum());
        }
    }
    if let Some(c) = PHPUNIT.captures(line) {
        return match number(&c, 1) + number(&c, 2) {
            0 => Some(Says::NoneRan),
            n if n > number(&c, 3) => Some(Says::Ran),
            _ => Some(Says::MayBeNone),
        };
    }
    for p in [&*JEST, &*VITEST, &*PYTEST] {
        if let Some(c) = p.captures(line) {
            return some(any(&c[1]));
        }
    }
    if let Some(c) = NODE.captures(line) {
        // `fail 0` is said of any good run.
        return (&c[1] == "pass" || number(&c, 2) > 0).then(|| {
            if number(&c, 2) > 0 {
                Says::Ran
            } else {
                Says::NoneRan
            }
        });
    }
    if let Some(c) = GRADLE.captures(line) {
        // `UP-TO-DATE` and `FROM-CACHE` ran before.
        return some(!matches!(&c[1], "NO-SOURCE" | "SKIPPED"));
    }
    if GO_PACKAGE.is_match(line) || GO_TEST.is_match(line) {
        return Some(Says::Ran);
    }
    None
}

/// What else is said (1.0.0-rc.7). Only a number of tests that passed is as
/// good as a sum: nothing here may make a run pass of which a runner says
/// that it was empty.
fn less_than_a_sum(line: &str) -> Option<Says> {
    let passed = |n: usize| Some(if n > 0 { Says::Ran } else { Says::MayBeNone });
    if MAY_BE_NONE.iter().any(|s| line.contains(s)) {
        return Some(Says::MayBeNone);
    }
    if LISTED.iter().any(|s| line.contains(s)) {
        return Some(Says::Listed);
    }
    for p in [&*NONE_FOUND, &*EXUNIT_NONE, &*TURBO] {
        if p.is_match(line) {
            return Some(Says::MayBeNone);
        }
    }
    for p in [
        &*PYTEST_COLLECTED,
        &*CARGO_COMPILED,
        &*CARGO_LISTED,
        &*PYTEST_FILES,
        &*PYTEST_HELP,
        &*GRADLE_DRY,
        &*PLAYWRIGHT_LISTED,
    ] {
        if p.is_match(line) {
            return Some(Says::Listed);
        }
    }
    if let Some(c) = PYTEST_POINTS.captures(line) {
        return Some(if c[1].contains(|c| !matches!(c, 's' | '-')) {
            Says::MayHaveRun
        } else {
            Says::MayBeNone
        });
    }
    if PYTEST_RESULT.is_match(line) {
        return Some(Says::MayHaveRun);
    }
    if AVA.is_match(line) || PLAYWRIGHT_FLAKY.is_match(line) {
        return Some(Says::Ran);
    }
    for p in [&*JEST_JSON, &*MOCHA_STREAM] {
        if let Some(c) = p.captures(line) {
            return passed(number(&c, 1));
        }
    }
    if let Some(c) = CUCUMBER.captures(line) {
        let how = c.get(2).map_or("", |m| m.as_str());
        return match PASSED.captures(how) {
            Some(p) => passed(number(&p, 1)),
            None if any(how) => None,
            None => (number(&c, 1) == 0 || !how.is_empty()).then_some(Says::MayBeNone),
        };
    }
    // Passed, and failed: then another decides.
    for p in [&*BEHAVE, &*BUSTED] {
        if let Some(c) = p.captures(line) {
            let failed = (2..c.len()).any(|i| number(&c, i) > 0);
            return if failed { None } else { passed(number(&c, 1)) };
        }
    }
    // These count what did not pass, too.
    for p in [&*KARMA, &*PROVE] {
        if let Some(c) = p.captures(line) {
            return Some(if number(&c, 1) > 0 {
                Says::MayHaveRun
            } else {
                Says::MayBeNone
            });
        }
    }
    let suites = SUITE.captures_iter(line).filter_map(|c| {
        let tests: usize = SUITE_TESTS.captures(&c[1])?[1].parse().ok()?;
        let skipped = SUITE_SKIPPED.captures_iter(&c[1]);
        let skipped: usize = skipped.filter_map(|s| s[1].parse::<usize>().ok()).sum();
        Some(tests > skipped)
    });
    suites.reduce(|a, b| a || b).map(|ran| {
        if ran {
            Says::MayHaveRun
        } else {
            Says::MayBeNone
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_that_can_say_something_are_looked_at() {
        // By the number of lines, not by the time: the machine may be busy.
        let look = |text: &str| {
            let mut said = Said::default();
            (read_lines(text.as_bytes(), &mut said), said)
        };
        for noise in ["x\n", "\n", "GET /pay 200 12ms\n", "é ▶ … done\n"] {
            let many = noise.repeat(200_000);
            let (looked_at, said) = look(&format!("{many}# pass 0\n{many}"));
            assert_eq!(looked_at, 1, "{noise}");
            assert!(said.none && !said.ran, "{noise}");
        }
        // Each line that can is looked at once, whatever it holds.
        let (looked_at, said) = look(&"1 passed, 2 passed in 0.1s\n".repeat(1000));
        assert_eq!(looked_at, 1000);
        assert!(said.ran);
        // Of a line without end only the start.
        let (looked_at, said) = look(&"no tests ran ".repeat(100_000));
        assert_eq!(looked_at, 1);
        assert!(said.none);
        // The first and the last line are whole ones.
        assert!(look("3 passed in 0.1s").1.ran);
        assert!(look("x\n3 passed in 0.1s").1.ran);
    }
}
