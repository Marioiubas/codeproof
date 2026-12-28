//! Runs that ended, by their sums: whose tests ran beside those that another
//! run names.
//!
//! A command or a script that mentions a runner shows nothing. This takes the
//! sum that a runner prints at its end, with at least one test that passed.
//! Sums of reporters that name each test are left out by
//! [`super::is_unlisted`], which knows what was read of their names.

use super::reporters::SCRIPTS;
use crate::language::Language;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// The languages, and the line. `n` tests passed, or it has them `all` and
/// some of them were `not` run.
static SUMS: LazyLock<Vec<(&[Language], Regex)>> = LazyLock::new(|| {
    use Language::*;
    const JVM: &[Language] = &[Java, Kotlin];
    [
        (&[Python][..], r"^(?:=+ )?(?:\d+ \w+, )*(?<n>\d+) passed\b.* in \d[\d.]*s"),
        // Node's, in TAP and in `spec`.
        (SCRIPTS, r"^[#ℹ] pass (?<n>\d+)$"),
        // Jest and Vitest.
        (SCRIPTS, r"^Tests:\s+(?:.*, )?(?<n>\d+) passed, .*\d+ total$"),
        (SCRIPTS, r"^\s*Tests  +(?:.* )?(?<n>\d+) passed\b.*\(\d+\)$"),
        // Mocha, Bun and Playwright.
        (SCRIPTS, r"^\s+(?<n>\d+) (?:passing|pass|passed)(?: \([^)]*\))?$"),
        (SCRIPTS, r"^ok \| (?<n>\d+) passed\b"),
        // It says so if there were none.
        (&[Go], r"^ok\s*\t\S+\t[^\[]*$"),
        (&[Go], r"^DONE (?:\d+ runs, )?(?<all>\d+) tests?(?:, (?<not>\d+) skipped)? in \d"),
        (&[Rust], r"^test result: ok\. (?<n>\d+) passed;"),
        (&[Rust], r"^\s*Summary \[.*\] .*tests? run: (?<n>\d+) passed\b"),
        (&[Ruby], r"^(?<all>\d+) (?:runs|tests), \d+ assertions, 0 failures, 0 errors(?:, (?<not>\d+) skips)?"),
        (&[Ruby], r"^(?<all>\d+) examples?, 0 failures(?:, (?<not>\d+) pending)?"),
        (JVM, r"^(?:\[\w+\] +)?Tests run: (?<all>\d+), Failures: 0, Errors: 0, Skipped: (?<not>\d+)"),
        (&[CSharp], r"^\s*Passed! +- Failed: +0, Passed: +(?<n>\d+)"),
        (&[CSharp], r"^\s*Test summary: total: \d+, failed: 0, succeeded: (?<n>\d+)"),
    ]
    .into_iter()
    .map(|(of, p)| (of, Regex::new(p).expect("a valid pattern")))
    .collect()
});

/// The languages of such runs in `text`. unittest runs only what is in a
/// class, and its `Ran 3 tests in 0.1s` comes before `OK (skipped=1)`: that it
/// ended is the second of these.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finished {
    pub of: BTreeSet<Language>,
    pub by_unittest: bool,
}

pub(super) fn read_into(text: &str, out: &mut Finished) {
    static RAN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^Ran (\d+) tests? in \d").expect("a valid pattern"));
    static OK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^OK(?: \((.*)\))?$").expect("a valid pattern"));
    let number = |m: Option<regex::Match<'_>>| {
        m.and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(0)
    };
    static LISTED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:Test|Benchmark|Example|Fuzz)\w*$").expect("a valid pattern")
    });
    let mut ran = 0;
    // `go test -list` ends with `ok`, too.
    let mut is_list = false;
    for line in text.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        // No sum is that long.
        if line.len() > 300 {
            continue;
        }
        if let Some(c) = RAN.captures(line) {
            ran = number(c.get(1));
            continue;
        }
        if let Some(c) = OK.captures(line) {
            // `skipped=1, expected failures=2`: none of these passed.
            let not = c.get(1).map_or("", |m| m.as_str()).split(", ");
            let not = not.filter_map(|part| part.split_once('=')?.1.parse::<usize>().ok());
            out.by_unittest |= ran > not.fold(0, usize::saturating_add);
        }
        ran = 0;
        for (of, sum) in SUMS.iter() {
            let Some(c) = sum.captures(line) else {
                continue;
            };
            let passed = match (c.name("n"), c.name("all")) {
                (None, None) => 1,
                (None, all) => number(all).saturating_sub(number(c.name("not"))),
                (n, _) => number(n),
            };
            if passed > 0 && !(is_list && of.contains(&Language::Go)) {
                out.of.extend(of.iter().copied());
            }
        }
        is_list = LISTED.is_match(line);
    }
}
