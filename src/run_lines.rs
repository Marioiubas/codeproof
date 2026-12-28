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
//! - A runner that is told to be quiet (`mvn -q`) or to report in a form that
//!   has no sum (`mocha -R xunit`) says nothing by leaving it out.
//! - pytest, Cargo and Playwright say how many tests they have when they
//!   begin, and are read by that: see `run_outcome`.

use crate::exit_path::{Fate, Run};
use crate::listing::{name_of, unwrapped};
use crate::run_outcome::{By, taken};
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
}

/// Every such line. It names a failure if `red` is there.
pub(crate) static ROWS: LazyLock<Vec<(By, How, Regex)>> = LazyLock::new(|| {
    use By::*;
    use How::*;
    [
        (Unittest, Sure, r"^(?:test|setUp|tearDown)\w* \(\w+(?:\.\w+)+\)(?: \[.*\]| \(.*\))* \.\.\.(?: (?P<red>FAIL|ERROR|unexpected success)$| |$)"),
        // Its docstring and the result are in the next line.
        (Unittest, Own, r"^test\w* \(\w+(?:\.\w+)+\)$"),
        (Unittest, Points, r"^[.sxuFE]+$"),
        (Ruby, Sure, r"^\S.*#test_\S.* = \d+\.\d+ s = (?:[.S]|(?P<red>[FE]))$"),
        (Ruby, Sure, r"^Run options: (?:.* )?--seed \d+$"),
        (Ruby, Points, r"^[.SFE]+$"),
        (Rspec, Own, r"\((?P<red>FAILED) - \d+\)$"),
        (Rspec, Points, r"^[.*F]+$"),
        (Phpunit, Own, r"^PHPUnit \d+\.\d+.* by Sebastian Bergmann"),
        (Jest, Own, r"^(?:PASS|(?P<red>FAIL)) +(?:\S+ +)?\S+\.[cm]?[jt]sx?(?: \(.*\))?$"),
        (Vitest, Own, r"^(?:RUN|DEV) +v\d+\.\d+"),
        (Vitest, Own, r"^[✓✔√] +(?:\|.*\| +)?\S+\.[cm]?[jt]sx? +(?:>|\(\d+ tests?)"),
        (Vitest, Own, r"^(?P<red>×|FAIL) +(?:\|.*\| +)?\S+\.[cm]?[jt]sx?(?: .*)?$"),
        (Vitest, Own, r"^❯ +(?:\|.*\| +)?\S+\.[cm]?[jt]sx? +\(.*(?P<red>\d+ failed)"),
        (Mocha, Indented, r"^[✓✔√] \S"),
        (Mocha, Indented, r"^(?P<red>\d+\)) \S"),
        (Tap, Own, r"^[✓✔√] .+ \(\d+(?:\.\d+)?ms\)$"),
        (Tap, Own, r"^TAP version \d+$"),
        // Not its first line: that goes to the other stream, and can come late.
        (Bun, Own, r"^\((?:pass|(?P<red>fail))\) \S"),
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

/// A line, and whether it names a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    pub is_red: bool,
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
        let new = || Line {
            text: line.chars().take(200).collect(),
            is_red,
        };
        for lines in [&mut self.open, &mut self.seen] {
            let known = lines.entry((*by, *how)).or_insert_with(new);
            if is_red && !known.is_red {
                *known = new();
            }
        }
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
    }

    /// A run of this runner ended with its sum.
    pub(crate) fn end(&mut self, by: By) {
        self.open.retain(|(b, _), _| !ends(by, *b));
        self.before_cut.retain(|(b, _), _| !ends(by, *b));
    }

    pub(crate) fn cut_here(&mut self) {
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
        self.empty += part.empty;
        self.is_part |= !all_read;
        if !all_read {
            self.before_cut.clear();
            return;
        }
        let mut open = std::mem::take(&mut self.open);
        let empty = [By::Vitest, By::Phpunit].into_iter();
        for by in ended.chain(empty.filter(|_| part.empty > 0)) {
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
        By::Unittest => matches!(name_of(name), "unittest" | "nose2" | "nosetests" | "trial"),
        By::Ruby => matches!(name_of(name), "rails"),
        By::Tap => given.contains(&"--test"),
        _ => true,
    };
    is_runner && !is_told_none(run)
}

/// Whether it is told to print no sum, or does something else than to test.
fn is_told_none(run: &Run) -> bool {
    let words: Vec<&str> = run.text.split_whitespace().collect();
    let given = unwrapped(&words).get(1..).unwrap_or_default();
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
/// whose output comes late, or it is shown again (`grep PASS log`).
pub(crate) fn without_sum(
    runs: &[Run],
    streams: [&Lines; 2],
    ended: impl Fn(usize, By) -> usize,
) -> Option<(By, Line)> {
    // A run that said it had no test ended, too.
    let empty: usize = streams.iter().map(|s| s.empty).sum();
    let empty = |by: By| match by {
        By::Vitest | By::Phpunit | By::Jest => empty,
        _ => 0,
    };
    let sums = |by: By| ended(0, by) + ended(1, by) + empty(by);
    let is_done = |by: By| {
        let of = || runs.iter().filter(|r| r.by == by);
        let started = taken(of().filter(|r| !r.again && !is_told_none(r)));
        // Of each module Maven has one, and one of the build.
        let end = if by.ignores_failures() { By::Build } else { by };
        started > 0 && !of().any(Run::is_several) && sums(end) >= started
    };
    let of = |hows: &[How], by: By| -> Vec<(By, Line)> {
        let mut found = Vec::new();
        if is_done(by) {
            return found;
        }
        for (s, lines) in streams.iter().enumerate() {
            // The sum can be in the other stream. Nextest lists some once more
            // behind it.
            if ended(1 - s, by) > 0 || by == By::Nextest && ended(s, by) > 0 {
                continue;
            }
            let all = lines.open.iter().chain(&lines.before_cut);
            let of = all.filter(|((b, how), _)| *b == by && hows.contains(how));
            found.extend(of.map(|(_, line)| (by, line.clone())));
        }
        found
    };
    let mut found = Vec::new();
    // Else it may be what a test of another runner started.
    let may_be_any = |r: &Run| matches!(r.by, By::Unittest | By::Ruby | By::Tap | By::Named);
    for by in [By::Unittest, By::Ruby] {
        let is_its = |r: &Run| r.by == by || r.by == By::Named;
        if runs.iter().all(may_be_any) && (runs.is_empty() || runs.iter().any(is_its)) {
            found.extend(of(&[How::Sure], by));
        }
    }
    let mut counted = BTreeSet::new();
    let named = |r: &&Run| !r.is_several() && !r.gone && has_sum(r);
    for run in runs.iter().filter(named) {
        let by = run.by;
        found.extend(of(&[How::Sure, How::Own, How::Indented], by));
        if !run.away {
            found.extend(of(&[How::Points], by));
        }
        // Its titles are any text. That it was asked for them says enough.
        let words: Vec<&str> = run.text.split_whitespace().collect();
        let tells = by == By::Rspec && !run.away && reporters(by, &words) == Some(true);
        let first = streams.iter().find_map(|s| s.first.clone());
        if let Some(text) = first.filter(|_| tells && sums(by) == 0) {
            found.push((
                by,
                Line {
                    text,
                    is_red: false,
                },
            ));
        }
        // Each that surely ran has a sum.
        let is_due = |r: &Run| {
            r.fate == Fate::Own && r.asked.is_none() && r.way.is_none() && !r.again && !r.away
        };
        let all = runs.iter().filter(|r| r.by == by);
        if counted.insert(by)
            && !by.has_many_sums()
            && all.clone().all(|r| is_due(r) && has_sum(r))
            && !streams.iter().any(|s| s.is_part)
            && all.count() > sums(by)
        {
            let mut seen = streams.iter().flat_map(|s| &s.seen);
            let seen = seen.find(|((b, how), _)| *b == by && *how != How::Points);
            found.extend(seen.map(|(_, line)| {
                let text = line.text.clone();
                (
                    by,
                    Line {
                        text,
                        is_red: false,
                    },
                )
            }));
        }
    }
    let at = found.iter().position(|(_, l)| l.is_red).unwrap_or(0);
    found.into_iter().nth(at)
}
