//! What other reporters say of skips, on the console: Jest, Vitest, Mocha,
//! gotestsum, `dotnet test`, Gradle and Maven, and `cargo test -q`.
//!
//! None of it is evidence that a test ran: a program prints what it likes,
//! and most of these list only some tests. It is held against one, by two
//! rules. A test that a line says was skipped was, when the output shows one
//! run of it: with several projects, browsers or frameworks it ran in
//! another. All other skips are only counted, and [`super::skips`] says what
//! that means, as for pytest and Minitest.

use crate::language::Language;
use crate::model::{LocatedResult, ObservedTests, ReportedSkips, ResultHints};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

pub(super) const SCRIPTS: &[Language] =
    &[Language::JavaScript, Language::TypeScript, Language::Tsx];

macro_rules! regexes {
    ($($name:ident = $pattern:expr;)*) => {$(
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a valid pattern"));
    )*};
}

regexes! {
    // `PASS node test/a.test.ts (5 s)`, with the name of a project.
    JEST_FILE = r"^(?:PASS|FAIL)\s+(?:(\S+)\s+)?(\S+\.[cm]?[jt]sx?)(?: \([^)]*\))?$";
    // ` ✓ |node| test/a.test.ts (2 tests | 1 skipped) 2ms`.
    VITEST_FILE = r"^\s*[✓✔❯↓×] +(?:\|([^|]+)\| +)?(\S+\.[cm]?[jt]sx?) +\(\d+ tests?.*?\)";
    // `   ✓ pay (2)`: a suite of Vitest.
    VITEST_SUITE = r"^(\s*)[✓✔❯↓×] (.+) \(\d+(?: tests?)?(?: \| [^)]*)?\)(?: \d+m?s)?$";
    // `  ○ skipped adds`, `  ✓ subs (2 ms)`, ` ↓ |node| test/a.test.ts > pay > adds`.
    MARKED = r"^(\s*)(✓|√|✔|✕|×|↓|○ skipped|✎ todo|-) +(?:\|([^|]+)\| +)?(.+?)(?: +(?:\(\d[\d.]* ?m?s\)|\d[\d.]*m?s|\[\d[^\]]*\]|\[skipped\]))*$";
    // Jest and Vitest.
    SUM = r"^(?:Tests:\s+(.*\d+) total|\s*Tests\s\s+(.*) \(\d+\))$";
    PART = r"(\d+) (passed|passing|failed|failing|skipped|skip|pending|todo|pass|fail|flaky)\b";
    // Mocha, and also Bun and Playwright.
    PART_LINE = r"^\s+\d+ (?:passing|pending|failing|pass|skip|todo|fail|passed|skipped|flaky)(?: \([^)]*\))?$";
    GOTESTSUM = r"^(?:=== )?(PASS|SKIP|FAIL):? (\S*?)[ .]?((?:Test|Fuzz|Example)\S*).* \(\d[\d.]*s\)$";
    GOTESTSUM_SUM = r"^DONE (?:\d+ runs, )?(\d+) tests?(?:, (\d+) skipped)?.* in \d";
    DOTNET = r"^\s*(Passed|Skipped|Failed) (\S.*?) \[[<\d][^\]]*\]$";
    DOTNET_RUN = r"^\s*Test run for (?:.*[/\\])?(\S+\.dll)\b";
    DOTNET_SUM = r"- Failed: +\d+, Passed: +\d+, Skipped: +(\d+), Total: +(\d+)(?:.* - (\S+\.dll)\b)?";
    GRADLE = r"^(\S.*?) > (\S.*) (PASSED|SKIPPED|FAILED)(?: \(.*\))?$";
    // `> Task :pay:testDebugUnitTest`, a task that runs tests.
    GRADLE_TASK = r"^> Task (\S*:)(test|\w+Test|test\w*Test)(?: .*)?$";
    // The sum of a module, and not that of each class.
    MAVEN = r"^(?:\[\w+\] +)?Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)$";
    LIBTEST_SUM = r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;";
}

/// Results of one family of languages while they are read.
#[derive(Default)]
struct Reader {
    results: BTreeSet<LocatedResult>,
    /// The tests that each run has and those that it skipped.
    sums: Vec<(usize, usize)>,
    /// The files, or what else has tests, with the project that ran them and
    /// how many runs had ended before.
    seen: BTreeSet<(String, String, usize)>,
}

impl Reader {
    /// `said` is the word or the mark of the runner, `class` can be a package.
    fn result(&mut self, said: &str, name: &str, file: &str, class: &str, suites: Vec<String>) {
        let outcome = match said {
            "-" | "↓" | "○ skipped" | "✎ todo" => "ignored",
            "✕" | "×" => "failed",
            _ if said.eq_ignore_ascii_case("fail") || said.eq_ignore_ascii_case("failed") => {
                "failed"
            }
            _ if said.to_ascii_lowercase().starts_with("skip") => "ignored",
            _ => "passed",
        };
        let within = Some(class.to_string()).filter(|c| !c.is_empty());
        self.results.insert(LocatedResult {
            name: name.trim().to_string(),
            file: file.to_string(),
            outcome: outcome.to_string(),
            within: within.into_iter().collect(),
            suites,
            line: None,
            times: 1,
        });
    }

    fn see(&mut self, what: &str, project: &str) {
        let run = self.sums.len();
        self.seen
            .insert((what.to_string(), project.to_string(), run));
    }

    fn sum(&mut self, total: usize, skipped: usize) {
        // The documentation tests of a crate without any.
        if total > 0 {
            self.sums.push((total, skipped));
        }
    }

    fn end(mut self, of: &[Language], format: &str) -> Option<ReportedSkips> {
        let mut runs: BTreeMap<&str, usize> = BTreeMap::new();
        for (what, _, _) in &self.seen {
            *runs.entry(what).or_default() += 1;
        }
        let several = runs.values().any(|n| *n > 1);
        let lists = self.results.iter().any(|r| r.outcome == "passed");
        // A case or a subtest that was skipped says nothing of the others
        // when those that passed are not listed.
        let is_part = |r: &LocatedResult| {
            r.name.contains('/') && of == [Language::Go]
                || r.name.ends_with([')', ']']) && !r.name.ends_with("()")
        };
        let passed = |r: &LocatedResult| LocatedResult {
            outcome: "passed".to_string(),
            ..r.clone()
        };
        let (skipped, others): (BTreeSet<_>, BTreeSet<_>) = std::mem::take(&mut self.results)
            .into_iter()
            .filter(|r| r.outcome != "failed")
            .partition(|r| r.outcome == "ignored");
        let all = skipped.len();
        let counts = |r: &LocatedResult| match lists {
            true => !(several && others.contains(&passed(r))),
            false => !several && !is_part(r),
        };
        let named: Vec<LocatedResult> = skipped.into_iter().filter(counts).collect();
        let sum = self.sums.iter().map(|s| s.1).sum::<usize>().max(all);
        let counted = sum - named.len();
        if sum == 0 {
            return None;
        }
        let results = (!named.is_empty()).then(|| ObservedTests {
            formats: vec![format.to_string()],
            complete: false,
            passed: others.iter().map(|r| r.name.clone()).collect(),
            failed: Vec::new(),
            ignored: named.iter().map(|r| r.name.clone()).collect(),
            located: others
                .into_iter()
                .chain(named)
                .filter(|r| !(r.file.is_empty() && r.within.is_empty() && r.suites.is_empty()))
                .collect(),
            hints: ResultHints::default(),
        });
        Some(ReportedSkips {
            of: of.to_vec(),
            results,
            lists,
            counted,
            total: self.sums.iter().map(|s| s.0).sum(),
            one_run: self.sums.len() == 1 && !several,
        })
    }
}

/// All and the skipped of `1 passed | 2 skipped`.
fn parts(text: &str) -> (usize, usize) {
    let (mut all, mut skipped) = (0, 0);
    for c in PART.captures_iter(text) {
        let n = c[1].parse().unwrap_or(0);
        all += n;
        if matches!(&c[2], "skipped" | "skip" | "pending" | "todo") {
            skipped += n;
        }
    }
    (all, skipped)
}

fn number(c: &regex::Captures<'_>, i: usize) -> usize {
    c.get(i).map_or(0, |n| n.as_str().parse().unwrap_or(0))
}

/// Reads what the reporters of a run printed.
pub(super) fn read(text: &str) -> Vec<ReportedSkips> {
    let text = crate::term::strip_ansi(text);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    [
        scripts(&lines),
        go(&lines),
        dotnet(&lines),
        jvm(&lines),
        rust(&lines),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn scripts(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    // Mocha marks a skip with `-`, as anybody marks an item of a list, and no
    // line of its output names a file.
    let by_mocha = lines
        .iter()
        .any(|l| l.ends_with(" pending") && PART_LINE.is_match(l));
    let mut file = String::new();
    let mut open: Vec<(usize, String)> = Vec::new();
    // The numbers of Mocha are on lines of their own, one after the other.
    let mut sum = (0, 0);
    for line in lines.iter().chain([&""]) {
        if PART_LINE.is_match(line) {
            let (all, skipped) = parts(line);
            sum = (sum.0 + all, sum.1 + skipped);
            continue;
        }
        let (all, skipped) = std::mem::take(&mut sum);
        out.sum(all, skipped);
        if line.is_empty() {
            open.clear();
        } else if let Some(c) = [&JEST_FILE, &VITEST_FILE]
            .iter()
            .find_map(|r| r.captures(line))
        {
            file = c[2].to_string();
            open.clear();
            // A file has one such line in each run, and Jest does not always
            // say of which project.
            let nth = out.seen.len().to_string();
            out.see(&file, &nth);
        } else if let Some(c) = SUM.captures(line) {
            let (all, skipped) = parts(c.get(1).or(c.get(2)).map_or("", |m| m.as_str()));
            out.sum(all, skipped);
        } else if let Some(c) = VITEST_SUITE.captures(line).filter(|_| !file.is_empty()) {
            open.retain(|(i, _)| *i < c[1].len());
            open.push((c[1].len(), c[2].to_string()));
        } else if let Some(c) = MARKED.captures(line) {
            if &c[2] == "-" && (!by_mocha || !file.is_empty()) {
                continue;
            }
            open.retain(|(i, _)| *i < c[1].len());
            let mut suites: Vec<String> = open.iter().map(|(_, s)| s.clone()).collect();
            let mut titles: Vec<&str> = vec![&c[4]];
            let mut of = file.clone();
            // `test/a.test.ts > pay > adds`.
            if c[4].split(" > ").next().is_some_and(super::is_js_file) {
                titles = c[4].split(" > ").collect();
                of = titles.remove(0).to_string();
                out.see(&of, c.get(3).map_or("", |m| m.as_str()));
            } else if by_mocha {
                out.see("", "");
            }
            let Some(name) = titles.pop() else { continue };
            suites.extend(titles.into_iter().map(str::to_string));
            out.result(&c[2], name, &of, "", suites);
        } else if line.starts_with("  ") && (by_mocha || !file.is_empty()) {
            let indent = line.len() - line.trim_start().len();
            open.retain(|(i, _)| *i < indent);
            open.push((indent, line.trim().to_string()));
        }
    }
    // Node's `spec` has these marks, and neither a file nor such a sum.
    let is_known = !out.sums.is_empty() || !file.is_empty();
    is_known.then(|| out.end(SCRIPTS, "console")).flatten()
}

fn go(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    for line in lines {
        if let Some(c) = GOTESTSUM_SUM.captures(line) {
            out.see("", "");
            out.sum(number(&c, 1), number(&c, 2));
        } else if let Some(c) = GOTESTSUM.captures(line) {
            // `=== SKIP: pay TestAdd (0.00s)`, `SKIP pay.TestAdd (0.00s)`.
            let package = if c[2].is_empty() { "." } else { &c[2] };
            out.result(&c[1], &c[3], "", package, Vec::new());
        }
    }
    out.end(&[Language::Go], "go-test")
}

fn dotnet(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    for line in lines {
        if let Some(c) = DOTNET.captures(line) {
            // `Pay.Tests.PayTests.Doubles(n: 1.5)`.
            let name = &c[2];
            let end = name.find('(').unwrap_or(name.len());
            let (class, method) = match name[..end].rfind('.') {
                Some(at) => (&name[..at], &name[at + 1..]),
                None => ("", name),
            };
            out.result(&c[1], method, "", class, Vec::new());
        } else if let Some(c) = DOTNET_RUN.captures(line) {
            // One for each target framework, and so are the sums.
            let nth = out.seen.len().to_string();
            out.see(&format!("run {}", &c[1]), &nth);
        } else if let Some(c) = DOTNET_SUM.captures(line) {
            out.see(c.get(3).map_or("", |m| m.as_str()), "");
            out.sum(number(&c, 2), number(&c, 1));
        }
    }
    out.end(&[Language::CSharp], "console")
}

fn jvm(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let mut builds = 0;
    for line in lines {
        if let Some(c) = MAVEN.captures(line) {
            out.see("", "");
            out.sum(number(&c, 1), number(&c, 2));
        } else if line.starts_with("BUILD ") {
            builds += 1;
        } else if let Some(c) = GRADLE_TASK.captures(line) {
            // Those of one project have the same tests, as for each variant.
            out.see(&c[1], &format!("{builds} {}", &c[2]));
        } else if let Some(c) = GRADLE.captures(line) {
            // `PayTest > Inner > adds(int) > [1] 1 SKIPPED`.
            let said: Vec<&str> = c[2].split(" > ").collect();
            let method = said.iter().position(|s| s.contains('('));
            let method = method.unwrap_or(said.len() - 1);
            let mut class = c[1].to_string();
            for inner in &said[..method] {
                class = format!("{class}${inner}");
            }
            let name = match said.last().filter(|_| method + 1 < said.len()) {
                Some(case) => format!("{}[{case}]", said[method]),
                None => said[method].to_string(),
            };
            out.result(&c[3], &name, "", &class, Vec::new());
        }
    }
    out.end(&[Language::Java, Language::Kotlin], "console")
}

fn rust(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    for c in lines.iter().filter_map(|l| LIBTEST_SUM.captures(l)) {
        out.sum(number(&c, 1) + number(&c, 2) + number(&c, 3), number(&c, 3));
    }
    out.end(&[Language::Rust], "libtest")
}
