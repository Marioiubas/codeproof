//! Lines that show that a run of tests began, of runners that always end with
//! a sum.
//!
//! The rule: **if such a line has no sum behind it, the run did not end**, also
//! if the command exits 0 (`os._exit(0)` in a test). If it names a failure, a
//! test failed.
//!
//! - Any program can print `✓ done`. So a line counts only if the command
//!   starts that runner, by its name, or if no other program writes it so
//!   (`test_a (test_app.TestA.test_a) ... ok`).
//! - Each run is asked by itself: of `pytest -q a && pytest -qq b`, the first is
//!   due a sum, and the second only its points up to `[100%]`.
//! - A runner that is told to be quiet (`mvn -q`, `pytest -qq`) or to report in
//!   a form that has no sum (`mocha -R xunit`) says nothing by leaving it out.
//!   But of pytest an `F` among the points is a failure, and points that stop
//!   at `[ 57%]` are of a run that did not end.
//! - Where it is certain that a run had to print a sum (pytest, whose
//!   configuration is read for that, and `python -m unittest`), it did not end
//!   if there is none, also if it printed nothing at all. That holds as long as
//!   the stream it prints the sum to is on the console, and where it cannot be
//!   told how much it prints, it is read as one that prints none.
//! - Cargo and Playwright, and pytest without `-q`, say how many tests they
//!   have when they begin, and are read by that: see `run_outcome`.

use crate::exit_path::{Fate, Run};
use crate::listing::{name_of, unwrapped};
use crate::run_outcome::{By, runner_of, taken};
use crate::zero_tests::PYTEST;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

/// Whose a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum How {
    /// No other program writes it.
    Sure,
    /// Of the runner, if the command names it.
    Own,
    /// The same, of a line that stands at least two columns in: what a test
    /// prints begins in the first.
    Indented,
    /// `..F`, which is little to tell a runner by.
    Points,
    /// Points up to `[100%]`: all that a run prints that is to print no sum.
    Full,
    /// That a run began, by a line whose place in the output is not certain.
    /// It counts only where fewer sums are there than runs.
    Start,
}

/// Every such line. It names a failure if `red` is there.
pub(crate) static ROWS: LazyLock<Vec<(By, How, Regex)>> = LazyLock::new(|| {
    use By::*;
    use How::*;
    [
        (Unittest, Sure, r"^(?:test|setUp|tearDown)\w* \(\w+(?:\.\w+)+\)(?: \[.*\]| \(.*\))* \.\.\.(?: (?P<red>FAIL|ERROR|unexpected success)$| |$)"),
        // Its docstring and the result are in the next line.
        (Unittest, Own, r"^test\w* \(\w+(?:\.\w+)+\)$"),
        (Unittest, Points, r"^[.sx]*(?P<red>[uFE])?[.sxuFE]*$"),
        // At the end of a line, how much of the run is done.
        (Pytest, Sure, r"^[.sxXR,-]*(?P<red>[FEu])?[.sxXFERu,-]* +\[(?P<at> *\d+)(?:%|/(?P<of>\d+))\]$"),
        (Pytest, Points, r"^[.sxXR,-]*(?P<red>[FEu])?[.sxXFERu,-]*(?: {2,}\d[\d.]*[a-z]+)?$"),
        (Ruby, Sure, r"^\S.*#test_\S.* = \d+\.\d+ s = (?:[.S]|(?P<red>[FE]))$"),
        (Ruby, Sure, r"^Run options: (?:.* )?--seed \d+$"),
        (Ruby, Points, r"^[.S]*(?P<red>[FE])?[.SFE]*$"),
        (Rspec, Own, r"\((?P<red>FAILED) - \d+\)$"),
        (Rspec, Points, r"^[.*]*(?P<red>F)?[.*F]*$"),
        (Phpunit, Own, r"^PHPUnit \d+\.\d+.* by Sebastian Bergmann"),
        (Jest, Own, r"^(?:PASS|(?P<red>FAIL)) +(?:\S+ +)?\S+\.[cm]?[jt]sx?(?: \(.*\))?$"),
        (Vitest, Own, r"^(?:RUN|DEV) +v\d+\.\d+"),
        (Vitest, Own, r"^[✓✔√] +(?:\|.*\| +)?\S+\.[cm]?[jt]sx? +(?:>|\(\d+ tests?)"),
        (Vitest, Own, r"^(?P<red>×|FAIL) +(?:\|.*\| +)?\S+\.[cm]?[jt]sx?(?: .*)?$"),
        (Vitest, Own, r"^❯ +(?:\|.*\| +)?\S+\.[cm]?[jt]sx? +\(.*(?P<red>\d+ failed)"),
        (Mocha, Indented, r"^[✓✔√] \S"),
        (Mocha, Indented, r"^(?P<red>\d+\)) \S"),
        (Mocha, Points, r"^[․,]*(?P<red>!)?[․,!]*$"),
        (Tap, Own, r"^[✓✔√] .+ \(\d+(?:\.\d+)?ms\)$"),
        (Tap, Own, r"^TAP version \d+$"),
        (Bun, Own, r"^\((?:pass|(?P<red>fail))\) \S"),
        // It goes to the other stream, and can come late.
        (Bun, Start, r"^bun test v\d"),
        (Deno, Points, r"^[.,]*(?P<red>!)?[.,!]*$"),
        (Deno, Own, r"^running \d+ tests? from \S"),
        (Nextest, Own, r"^(?:PASS|(?P<red>FAIL|SIG[A-Z]+)) \[ *\d+\.\d+s\]"),
        (Go, Own, r"^=== RUN +\S"),
        (Dotnet, Own, r"^(?:Passed|(?P<red>Failed)) \S.* \[(?:< )?\d[\d.]* m?s\]$"),
        (Surefire, Own, r"^\[INFO\] Running \S*(?:Test|IT\b|Spec|Case)\S*$"),
    ]
    .into_iter()
    .map(|(by, how, p)| (by, how, Regex::new(p).expect("a pattern")))
    .collect()
});

/// What a runner says that ends without a sum, as it had no test.
pub(crate) static NO_TEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:No test files found|No tests executed!|No tests found)").expect("a pattern")
});

/// The end of a run of pytest in other words than its sum has: that there was
/// no test, a count of some that did not run, or one with words of a plugin,
/// which stand behind its `own`; and `Results (0.05s):` of pytest-sugar and
/// pytest-pretty. If it does not begin so, it can be of any program: `3 files
/// checked, 2 warnings in 0.12s`.
static PYTEST_ENDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?P<own>Results \(\d+(?:\.\d+)?m?s\):)$|^(?:=+ )?(?:(?P<words>no tests ran|[1-9]\d* (?:passed|deselected|skipped|xfailed|xpassed|warnings?|rerun|subtests \w+)\b.*)|\d+ \S.*)",
        r" in \d+\.\d+(?:s| seconds)\b.*$",
    ))
    .expect("a pattern")
});

/// Whether a line is a command that starts pytest, as it is shown before it
/// runs: by `make`, `sh -x`, npm, tox and nox.
fn starts_pytest(line: &str) -> bool {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[+]+ |[>$] |\S+: commands\[\d+\]> |nox > )").expect("a pattern")
    });
    let line = &line[MARK.find(line).map_or(0, |m| m.end())..];
    line.split(['|', '&', ';']).any(|command| {
        let words = command
            .split_whitespace()
            .map(|w| w.trim_matches(['(', ')']));
        let words: Vec<&str> = words.filter(|w| !matches!(*w, "" | "do")).collect();
        runner_of(&words) == Some(By::Pytest)
    })
}

/// A line, and whether it names a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    pub is_red: bool,
    /// There is no line: the text is the command that had to print one.
    pub is_missing: bool,
}

impl Line {
    /// Of several runs it is not known which one printed none.
    fn none_of(runs: &[&Run]) -> Self {
        let mut texts: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
        texts.dedup();
        Self {
            text: texts.join("` or `"),
            is_red: false,
            is_missing: true,
        }
    }
}

type Open = BTreeMap<(By, How), Line>;

/// Whether a sum of the first ends a run of the second.
pub(crate) fn ends(sum: By, by: By) -> bool {
    match sum {
        By::Build => by == By::Build || by.ignores_failures(),
        // Vitest writes the JSON of Jest.
        By::Jest => matches!(by, By::Jest | By::Vitest),
        _ => by == sum,
    }
}

/// The lines of one stream that no sum stands behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lines {
    open: Open,
    /// Those before the part of the output that was left out.
    before_cut: Open,
    /// What there was of each, with a sum or without.
    seen: Open,
    /// The first line of all.
    first: Option<String>,
    /// How many runs said that they had no test.
    empty: usize,
    /// How many runs of pytest ended with other words than those of its sum.
    pub ends: usize,
    /// How many times its points went up to 100 % without a failure.
    full: usize,
    /// How many of these had no sum before the next ones, and whether the last
    /// has none yet.
    alone: usize,
    is_full: bool,
    /// Whether it shows a command that starts pytest.
    starts_pytest: bool,
    /// Whether that starts it many times, in a loop: no sum is the last then.
    repeats: bool,
    /// Whether it shows the header of one that did not end.
    has_header: bool,
    /// Whether the last that is known of pytest is a sum, and not a start:
    /// here, and before the part that was left out.
    is_over: Option<bool>,
    was_over: Option<bool>,
    /// The last line is `OK`.
    is_ok: bool,
    /// Not all of the output was read: sums can be in the rest.
    is_part: bool,
}

impl Lines {
    /// Reads a line that fits the row `i`.
    pub(crate) fn read(&mut self, i: usize, line: &str, is_indented: bool) {
        let (by, how, pattern) = &ROWS[i];
        if *how == How::Indented && !is_indented {
            return;
        }
        let Some(c) = pattern.captures(line) else {
            return;
        };
        let is_red = c.name("red").is_some();
        let count = |name: &str| c.name(name).map(|n| n.as_str());
        let mut how = *how;
        let all = count("of").unwrap_or("100");
        // It has the same width in each line. So `[30%]` is of another program.
        if count("at").is_some_and(|at| at.len() != all.len()) {
            return;
        }
        if count("at") == Some(all) {
            how = How::Full;
            self.full += usize::from(!is_red);
            if !is_red {
                self.alone += usize::from(std::mem::replace(&mut self.is_full, true));
            }
            self.open.remove(&(*by, How::Sure));
            self.open
                .retain(|(b, h), l| (*b, *h) != (*by, How::Points) || l.is_red);
        }
        let new = || Line {
            text: line.chars().take(200).collect(),
            is_red,
            is_missing: false,
        };
        let open = (how != How::Start).then_some(&mut self.open);
        for lines in open.into_iter().chain([&mut self.seen]) {
            let known = lines.entry((*by, how)).or_insert_with(new);
            if is_red && !known.is_red {
                *known = new();
            }
        }
    }

    pub(crate) fn names_a_failure(&self) -> bool {
        self.seen.values().any(|line| line.is_red)
    }

    /// What is told of every line that is not empty.
    pub(crate) fn look(&mut self, line: &str) {
        if self.first.is_none() {
            self.first = Some(line.chars().take(200).collect());
        }
        if line.starts_with("No test") && NO_TEST.is_match(line) {
            self.empty += 1;
            self.end(By::Vitest);
            self.end(By::Phpunit);
        }
        self.is_ok = line == "OK";
        let starts = line.contains("pytest") && line.len() < 2000 && starts_pytest(line);
        self.starts_pytest |= starts;
        self.repeats |= starts && line.split([' ', ';']).any(|w| matches!(w, "for" | "while"));
        // pytest-sugar has no frame around it.
        self.has_header |= line.contains("est session starts");
        if starts || self.has_header && self.is_over == Some(true) {
            if self.is_over == Some(true) {
                self.open.retain(|(by, _), _| *by != By::Pytest);
            }
            self.is_over = Some(false);
        }
        let may_end = line.starts_with(|c: char| c.is_ascii_digit() || "=nR".contains(c));
        if may_end
            && let Some(c) = PYTEST_ENDS.captures(line)
            && !PYTEST.is_match(line)
            && (c.name("own").or(c.name("words")).is_some() || self.has_all_points())
            && !line.contains(" failed")
        {
            self.ends += 1;
            self.end(By::Pytest);
        }
    }

    /// Whether a run of pytest had points up to 100 %, and no sum yet.
    fn has_all_points(&self) -> bool {
        let full = self.open.get(&(By::Pytest, How::Full));
        full.is_some_and(|line| !line.is_red)
    }

    /// A run of this runner ended with its sum.
    pub(crate) fn end(&mut self, by: By) {
        if by == By::Pytest {
            self.is_over = Some(!self.repeats);
            self.has_header = false;
            self.is_full = false;
        }
        self.open.retain(|(b, _), _| !ends(by, *b));
        self.before_cut.retain(|(b, _), _| !ends(by, *b));
    }

    pub(crate) fn cut_here(&mut self) {
        self.was_over = self.is_over.take();
        self.before_cut.append(&mut self.open);
    }

    /// Puts in the part that was left out, which has a sum of those that
    /// `ended` in it; `is_after` tells whether one stands behind it. If not
    /// all of it was read, nobody knows what it ends.
    pub(crate) fn fill(
        &mut self,
        part: &Self,
        all_read: bool,
        ended: impl Iterator<Item = By>,
        is_after: impl Fn(By) -> bool,
    ) {
        let is_over = self.is_over.or(part.is_over).or(self.was_over);
        self.empty += part.empty;
        self.ends += part.ends;
        self.full += part.full;
        self.alone += part.alone + usize::from(part.is_full && !is_after(By::Pytest));
        self.starts_pytest |= part.starts_pytest;
        self.repeats |= part.repeats;
        self.is_part |= !all_read;
        if !all_read {
            self.before_cut.clear();
            self.is_over = is_over;
            return;
        }
        let mut open = std::mem::take(&mut self.open);
        let empty = [By::Vitest, By::Phpunit].into_iter();
        let pytest = (part.ends > 0).then_some(By::Pytest);
        for by in ended.chain(empty.filter(|_| part.empty > 0)).chain(pytest) {
            self.end(by);
        }
        let part_open = part.open.iter().filter(|((by, _), _)| !is_after(*by));
        let before = std::mem::take(&mut self.before_cut).into_iter();
        let part_open = part_open.map(|(k, l)| (*k, l.clone()));
        for (key, line) in before.chain(part_open) {
            let known = open.entry(key).or_insert_with(|| line.clone());
            if line.is_red && !known.is_red {
                *known = line;
            }
        }
        self.open = open;
        self.is_over = is_over;
    }
}

/// `go test -c`: what it makes is a program that names no package.
pub(crate) fn makes_a_program(run: &Run) -> bool {
    run.by == By::Go && run.text.split_whitespace().any(|w| w == "-c")
}

/// Whether it only lists its tests, builds them or tells its version.
fn runs_no_test(run: &Run) -> bool {
    const NONE: &[&str] = &[
        "-h",
        "--help",
        "--version",
        "--list",
        "--listTests",
        "--list-tests",
        "--list-suites",
        "--list-groups",
        "--atleast-version",
        "--check-version",
        "--showConfig",
        "--clearCache",
        "--collect-only",
        "--co",
        "--no-run",
    ];
    let words: Vec<&str> = run.text.split_whitespace().collect();
    let given = unwrapped(&words).get(1..).unwrap_or_default();
    let is_list = match run.by {
        By::Vitest => given.first() == Some(&"list"),
        By::Nextest => matches!(given.get(1), Some(&("list" | "archive" | "show-config"))),
        _ => false,
    };
    // What is behind it is for the tests.
    let mut own = given.iter().take_while(|w| **w != "-args");
    is_list
        || own.any(|w| {
            let of = w.split_once('=').map_or(*w, |(name, _)| name);
            NONE.contains(&of)
                || match run.by {
                    By::Go => matches!(of, "-c" | "-list"),
                    By::Dotnet => of == "-t",
                    By::Jest | By::Vitest => of == "-v",
                    _ => false,
                }
        })
}

/// The runs, but for a call of a runner that runs no test beside one that does:
/// `phpunit --version && phpunit`. Alone, it stays for what it is.
pub(crate) fn with_tests(runs: &[Run]) -> Vec<Run> {
    let runs_some = |by: By| runs.iter().any(|r| r.by == by && !runs_no_test(r));
    let all = runs.iter();
    all.filter(|r| !runs_no_test(r) || !runs_some(r.by))
        .cloned()
        .collect()
}

/// Whether it always has a sum on the console, as the command starts it.
fn has_sum(run: &Run) -> bool {
    let words: Vec<&str> = run.text.split_whitespace().collect();
    let [name, given @ ..] = unwrapped(&words) else {
        return false;
    };
    // A file of tests may use any runner, or none.
    let is_runner = match run.by {
        By::Unittest => matches!(
            name_of(name),
            "unittest" | "nose2" | "nosetests" | "trial" | "manage.py"
        ),
        By::Ruby => matches!(name_of(name), "rails"),
        By::Tap => given.contains(&"--test"),
        _ => true,
    };
    is_runner && !is_told_none(run)
}

/// Whether it runs tests, and is told to print no sum of them.
pub(crate) fn is_quiet(run: &Run) -> bool {
    is_told_none(run) && !runs_no_test(run)
}

/// Whether it is told to print no sum, or does something else than to test.
fn is_told_none(run: &Run) -> bool {
    let words: Vec<&str> = run.text.split_whitespace().collect();
    let given = unwrapped(&words).get(1..).unwrap_or_default();
    if run.by == By::Pytest {
        // `--tap` and `--tap-stream` are of pytest-tap, whose sum is the plan.
        const NONE: &[&str] = &[
            "-V",
            "--fixtures",
            "--markers",
            "--cache-show",
            "--tap",
            "--tap-stream",
        ];
        return run.is_mute || runs_no_test(run) || given.iter().any(|w| NONE.contains(w));
    }
    let is_quiet =
        run.by.ignores_failures() && given.iter().any(|w| matches!(*w, "-q" | "--quiet"));
    const OTHER: &[&str] = &[
        "--list",
        "--version",
        "--help",
        "--clear",
        "--show",
        "--init",
        "--merge",
        "--no-results",
        "--no-output",
        "--out",
    ];
    let other = |w: &str| {
        OTHER.iter().any(|o| w.starts_with(o)) || matches!(w, "-h" | "-V" | "-o" | "bench")
    };
    is_quiet
        || runs_no_test(run)
        || given.iter().any(|w| other(w))
        || reporters(run.by, given) == Some(false)
}

/// Whether one of the reporters that are asked for has a sum, if any is.
fn reporters(by: By, given: &[&str]) -> Option<bool> {
    const WITH_SUM: &[&str] = &[
        "spec",
        "default",
        "verbose",
        "documentation",
        "doc",
        "d",
        "list",
        "tree",
        "basic",
        "progress",
        "p",
        "dot",
        "dots",
        "min",
        "nyan",
        "landing",
        "tap",
        "pretty",
        "summary",
        "agent",
    ];
    let mut asked = Vec::new();
    for (i, word) in given.iter().enumerate() {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let is_name = match name {
            "--reporter" | "--reporters" | "--test-reporter" => true,
            "-R" => by == By::Mocha,
            "-f" | "--format" => by == By::Rspec,
            _ => false,
        };
        if is_name {
            asked.push(match value {
                "" => given.get(i + 1).copied().unwrap_or_default(),
                value => value,
            });
        } else if by == By::Rspec
            && let Some(value) = name.strip_prefix("-f")
        {
            asked.push(value);
        }
    }
    // That of Node prints points only.
    let of = |w: &&str| {
        let w = w.trim_matches(['\'', '"']);
        WITH_SUM.contains(&w) && !(by == By::Tap && w == "dot")
    };
    (!asked.is_empty()).then(|| asked.iter().any(of))
}

/// A line of a run that has no sum. `ended` tells how many sums there are in
/// a stream that end a run of a runner.
///
/// Once there are as many as the command starts runs of it, each run ended, and
/// what comes behind them is of another program (`rspec && rubocop`), of a test
/// whose output comes late, or it is shown again (`grep PASS log`). But if
/// there `is_only` pytest, points behind its last sum are of a run in a loop.
pub(crate) fn without_sum(
    runs: &[Run],
    is_only: bool,
    streams: [&Lines; 2],
    ended: impl Fn(usize, By) -> usize,
) -> Option<(By, Line)> {
    // A run that said it had no test ended, too.
    let empty: usize = streams.iter().map(|s| s.empty).sum();
    let empty = |by: By| match by {
        By::Vitest | By::Phpunit | By::Jest => empty,
        By::Pytest => streams.iter().map(|s| s.ends).sum(),
        _ => 0,
    };
    let sums = |by: By| ended(0, by) + ended(1, by) + empty(by);
    let is_done = |by: By| {
        let of = || runs.iter().filter(|r| r.by == by);
        let started = taken(of().filter(|r| !r.again && !r.is_gone() && !is_told_none(r)));
        // Of each module Maven has one, and one of the build.
        let end = if by.ignores_failures() { By::Build } else { by };
        started > 0 && !of().any(Run::is_several) && sums(end) >= started
    };
    let of = |hows: &[How], by: By| -> Vec<(By, Line)> {
        let mut found = Vec::new();
        let is_done = is_done(by);
        if is_done && !(is_only && by == By::Pytest) {
            return found;
        }
        // `pytest && echo ...`: where each run is seen, dots are none of it.
        let may_be_more = !is_done || runs.iter().any(|r| matches!(r.fate, Fate::Unread(_)));
        for (s, lines) in streams.iter().enumerate() {
            // The sum can be in the other stream. Nextest lists some once more
            // behind it.
            if ended(1 - s, by) > 0 || by == By::Nextest && ended(s, by) > 0 {
                continue;
            }
            let all = lines.open.iter().chain(&lines.before_cut);
            let of = all.filter(|((b, how), line)| {
                let counts = may_be_more || *how != How::Points || line.is_red;
                *b == by && hows.contains(how) && counts
            });
            found.extend(of.map(|(_, line)| (by, line.clone())));
        }
        found
    };
    let mut found = Vec::new();
    // Else it may be what a test of another runner started.
    let may_be_any = |r: &Run| matches!(r.by, By::Unittest | By::Ruby | By::Tap | By::Named);
    // What looks like points of pytest is none if all the runners that the
    // command names have ended, or pytest has, and no other run of it is seen.
    let shows_start = streams.iter().any(|s| s.starts_pytest);
    let has_ended = |r: &Run| match r.by {
        By::Named => !r.is_several() && ended(0, By::Other) + ended(1, By::Other) > 0,
        by => is_done(by),
    };
    let is_over = !runs.is_empty() && runs.iter().all(has_ended) && !shows_start
        || streams.iter().any(|s| s.is_over == Some(true));
    for by in [By::Unittest, By::Ruby, By::Pytest] {
        if by == By::Pytest && is_over {
            continue;
        }
        // A file of tests may start pytest: `pytest.main()`.
        let is_its = |r: &Run| r.by == by || r.by == By::Named || by == By::Pytest;
        if runs.iter().all(may_be_any) && (runs.is_empty() || runs.iter().any(is_its)) {
            found.extend(of(&[How::Sure], by));
            // The points are of pytest, if the output says that it was started.
            if by == By::Pytest && shows_start {
                let points = of(&[How::Points], by).into_iter();
                found.extend(points.filter(|(_, l)| l.is_red));
            }
        }
    }
    // Points up to 100 % without a sum are all that a run prints which is due
    // none (`pytest -q a && pytest -qq b`).
    let quiet = || runs.iter().filter(|r| r.by == By::Pytest && is_quiet(r));
    let alone: usize = streams
        .iter()
        .map(|s| s.alone + usize::from(s.is_full))
        .sum();
    let is_whole = alone <= taken(quiet()) || quiet().any(Run::is_several);
    let mut counted = BTreeSet::new();
    for run in runs.iter().filter(|r| !r.is_several() && !r.is_gone()) {
        let by = run.by;
        // Of `pytest $t` in a loop it is seen that it prints one.
        let prints = is_only && runs.len() == 1 && sums(by) > 0;
        if !has_sum(run) && !prints {
            // It has none to print. The points of pytest tell all the same; of
            // others, a test may have printed the line, and also of pytest if
            // the points of each run went up to 100 %.
            let full: usize = streams.iter().map(|s| s.full).sum();
            if by == By::Pytest && full < taken(runs.iter().filter(|r| r.by == by)) {
                let points = of(&[How::Points, How::Full], by).into_iter();
                found.extend(points.filter(|(_, l)| l.is_red));
                found.extend(of(&[How::Sure], by));
            }
            continue;
        }
        found.extend(of(&[How::Sure, How::Own, How::Indented], by));
        // A filter may leave out the sum, but it adds no points.
        if run.is_shown() || by == By::Pytest {
            found.extend(of(&[How::Points], by));
        }
        if run.is_shown() {
            let full = of(&[How::Full], by).into_iter();
            found.extend(full.filter(|(_, l)| l.is_red || !is_whole));
        }
        // Its titles are any text. That it was asked for them says enough.
        let words: Vec<&str> = run.text.split_whitespace().collect();
        let tells = by == By::Rspec && !run.is_away() && reporters(by, &words) == Some(true);
        let first = streams.iter().find_map(|s| s.first.clone());
        if let Some(text) = first.filter(|_| tells && sums(by) == 0) {
            found.push((
                by,
                Line {
                    text,
                    is_red: false,
                    is_missing: false,
                },
            ));
        }
        // Each that surely ran has a sum.
        let is_due = |r: &Run| {
            let is_sure = r.fate == Fate::Own && r.asked.is_none() && r.way.is_none();
            is_sure && !r.again && r.is_shown()
        };
        let due = runs
            .iter()
            .filter(|r| r.by == by && is_due(r) && has_sum(r));
        if counted.insert(by)
            && !by.has_many_sums()
            && !streams.iter().any(|s| s.is_part)
            && due.clone().count() > sums(by)
            // `| tail -1` shows no more of the sum than that.
            && !(due.clone().all(|r| r.is_cut) && streams.iter().any(|s| s.is_ok))
        {
            let mut seen = streams.iter().flat_map(|s| &s.seen);
            let seen = seen.find(|((b, _), _)| *b == by).map(|(_, l)| l.clone());
            // Of others, a configuration that is not read may say that they
            // print none.
            let is_certain = |r: &&Run| by == By::Pytest || r.text.contains("unittest");
            let certain: Vec<&Run> = due.clone().filter(is_certain).collect();
            let mute = || (!certain.is_empty()).then(|| Line::none_of(&certain));
            found.extend(seen.or_else(mute).map(|line| {
                let is_red = false;
                (by, Line { is_red, ..line })
            }));
        }
    }
    let at = found.iter().position(|(_, l)| l.is_red).unwrap_or(0);
    found.into_iter().nth(at)
}
