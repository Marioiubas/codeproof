//! What other reporters say of skips, on the console: Jest, Vitest, Mocha,
//! Bun, Deno, gotestsum, `dotnet test`, Gradle and Maven, `cargo test -q` and
//! nextest. A runner that is not known here is read in `run_outcome`, for the
//! numbers in its sum alone.
//!
//! None of it is evidence that a test ran: a program prints what it likes,
//! and most of these list only some tests. It is held against one. A test
//! that a line says was skipped was, unless a pass of the same test is listed
//! beside it or it has more runs than skips: then that is a note
//! ([`ReportedSkips::doubtful`]). All other skips are only counted, and
//! [`super::skips`] says what that means.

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
    // `(pass) pay > adds [0.08ms]` of Bun, or in colour `✓ pay > adds`, below
    // the name of the file, and what a filter left out.
    BUN = r"^(\((?:pass|fail|skip|todo)\)|[✓✗»✎]) (.+?)(?: \[\d[\d.]*m?s\])?$";
    BUN_FILE = r"^(\S(?:.*\S)?\.[cm]?[jt]sx?):$";
    BUN_FILTERED = r"^ \d+ filtered out$";
    // Jest and Vitest.
    SUM = r"^(?:Tests:\s+(.*\d+) total|\s*Tests\s\s+(.*) \(\d+\))$";
    PART = r"(\d+) (passed|passing|failed|failing|skipped|skip|pending|todo|pass|fail|flaky)\b";
    // Mocha, and also Bun and Playwright.
    PART_LINE = r"^\s+\d+ (?:passing|pending|failing|pass|skip|todo|fail|passed|skipped|flaky)(?: \([^)]*\))?$";
    GOTESTSUM = r"^(?:=== )?(PASS|SKIP|FAIL):? (\S*?)[ .]?((?:Test|Fuzz|Example)\S*).* \(\d[\d.]*s\)$";
    GOTESTSUM_SUM = r"^DONE (?:\d+ runs, )?(\d+) tests?(?:, (\d+) skipped)?.* in \d";
    // Mocha's TAP 12, which has no line for the version: `ok 1 pay adds`,
    // `ok 2 pay subs # SKIP -`, and at the end `# pass 1`.
    TAP_12 = r"^ok \d+ (.*?)(?: # (SKIP|TODO)\b.*)?$";
    TAP_PLAN = r"^1\.\.\d+$";
    TAP_PASSES = r"^# pass \d+$";
    // `Skipped Shop.PayTests.Db [1 ms]`; Microsoft.Testing.Platform has
    // `skipped Shop.PayTests.Db (0ms)`.
    DOTNET = r"^\s*([Pp]assed|[Ss]kipped|[Ff]ailed) (\S.*?) (?:\[[<\d][^\]]*\]|\([<\d][^()]*s\))$";
    // `[xUnit.net 00:00:00.50]     Shop.PayTests.Db [SKIP]`.
    XUNIT = r"^\s*(?:\[xUnit\.net [\d:.]+\]\s+)?([\w.+]+\.\w+(?:\(.*\))?) \[SKIP\]$";
    XUNIT_SUM = r"^\s+\S+\s+Total: (\d+), Errors: \d+, Failed: \d+, Skipped: (\d+), Not Run: \d+, Time: ";
    // The terminal logger, and Microsoft.Testing.Platform on several lines
    // below `Test run summary: Passed!`.
    TERMINAL_SUM = r"^\s*Test summary: total: (\d+), failed: \d+, succeeded: \d+, skipped: (\d+)\b";
    PLATFORM_SUM = r"^\s*Test run summary: ";
    PLATFORM_PART = r"^\s+(total|failed|succeeded|skipped): (\d+)$";
    DOTNET_RUN = r"^\s*Test run for (?:.*[/\\])?(\S+\.dll)\b";
    DOTNET_SUM = r"- Failed: +\d+, Passed: +\d+, Skipped: +(\d+), Total: +(\d+)(?:.* - (\S+\.dll)\b)?";
    GRADLE = r"^(\S.*?) > (\S.*) (PASSED|SKIPPED|FAILED)(?: \(.*\))?$";
    // `> Task :pay:testDebugUnitTest`, a task that runs tests.
    GRADLE_TASK = r"^> Task (\S*:)(test|\w+Test|test\w*Test)(?: FAILED)?$";
    // The sum of a module, and that of a class.
    MAVEN = r"^(?:\[\w+\] +)?Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)(?:, Flakes: \d+)?$";
    MAVEN_RUNNING = r"^(?:\[\w+\] +)?Running (\S+)$";
    MAVEN_CLASS = r"^(?:\[\w+\] +)?Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+), (?:Flakes: \d+, )?Time elapsed: [^-]*(?:<<< \w+! )?(?:--? in (\S+))?";
    // `Summary [ 0.005s] 1 test run: 1 passed, 1 skipped`.
    NEXTEST_SUM = r"^\s*Summary \[.*\] +(\d+)(?:/\d+)? tests? run: .*?\b(\d+) skipped$";
    // `ok | 1 passed | 0 failed | 1 ignored (5ms)`.
    DENO_SUM = r"^(?:ok|FAILED) \| (\d+) passed.* \| (\d+) ignored\b";
    LIBTEST_SUM = r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;";
}

/// Results of one family of languages while they are read.
#[derive(Default)]
struct Reader {
    /// How often each is there, by what ran it: a project, as `seen` has it.
    results: BTreeMap<(LocatedResult, String), usize>,
    /// The tests that each run has and those that it skipped.
    sums: Vec<(usize, usize)>,
    /// The files, or what else has tests, with the project that ran them and
    /// how many runs had ended before.
    seen: BTreeSet<(String, String, usize)>,
    /// The sums of classes, by their names.
    classes: BTreeMap<String, Vec<(usize, usize)>>,
    /// A filter left some out, so those that are listed matter without a skip.
    filtered: bool,
}

impl Reader {
    /// `said` is the word or the mark of the runner, `class` can be a package.
    fn result(
        &mut self,
        said: &str,
        name: &str,
        (file, class, by): (&str, &str, &str),
        suites: Vec<String>,
    ) {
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
        let result = LocatedResult {
            name: name.trim().to_string(),
            file: file.to_string(),
            outcome: outcome.to_string(),
            within: within.into_iter().collect(),
            suites,
            line: None,
            times: 1,
        };
        *self.results.entry((result, by.to_string())).or_default() += 1;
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

    fn end(self, of: &[Language], format: &str) -> Option<ReportedSkips> {
        let mut runs: BTreeMap<&str, usize> = BTreeMap::new();
        for (what, _, _) in &self.seen {
            *runs.entry(what).or_default() += 1;
        }
        let most = runs.values().copied().max().unwrap_or(1);
        let lists = self.results.keys().any(|(r, _)| r.outcome == "passed");
        // The test of a case or a subtest. One that was skipped says nothing
        // of the others when those that passed are not listed.
        let part_of = |name: &str| {
            let end = match of[0] {
                Language::Go => name.find('/'),
                // `adds(int)` has cases, and is none.
                Language::Java => name.find('(').filter(|_| name.ends_with(']')),
                Language::CSharp => name.find('(').filter(|_| name.ends_with(')')),
                _ => name.ends_with([')', ']']).then_some(name.len()),
            };
            end.map(|end| name[..end].to_string())
        };
        let mut named: BTreeSet<LocatedResult> = BTreeSet::new();
        let mut doubtful: BTreeSet<LocatedResult> = BTreeSet::new();
        let mut others: BTreeSet<LocatedResult> = BTreeSet::new();
        let mut lines = 0;
        for ((r, by), n) in &self.results {
            if r.outcome != "ignored" {
                others.extend((r.outcome == "passed").then(|| r.clone()));
                continue;
            }
            lines += *n.min(&self.sums.len().max(most));
            let pass = LocatedResult {
                outcome: "passed".to_string(),
                ..r.clone()
            };
            let part = part_of(&r.name);
            let sure = match lists {
                true => !self.results.contains_key(&(pass, by.clone())),
                false => part.is_none() && *n >= *runs.get(by.as_str()).unwrap_or(&most),
            };
            if sure {
                named.insert(r.clone());
            } else {
                let name = part.unwrap_or_else(|| r.name.clone());
                doubtful.insert(LocatedResult { name, ..r.clone() });
            }
        }
        let in_classes: usize = self.classes.values().flatten().map(|c| c.1).sum();
        let sum = self.sums.iter().map(|s| s.1).sum::<usize>();
        let counted = sum.saturating_sub(lines + in_classes);
        if counted + lines + in_classes == 0 && !(self.filtered && lists) {
            return None;
        }
        let results = |ignored: BTreeSet<LocatedResult>, others: BTreeSet<LocatedResult>| {
            (!(ignored.is_empty() && others.is_empty())).then(|| ObservedTests {
                formats: vec![format.to_string()],
                complete: false,
                passed: others.iter().map(|r| r.name.clone()).collect(),
                failed: Vec::new(),
                ignored: ignored.iter().map(|r| r.name.clone()).collect(),
                located: others
                    .into_iter()
                    .chain(ignored)
                    .filter(|r| !(r.file.is_empty() && r.within.is_empty() && r.suites.is_empty()))
                    .collect(),
                hints: ResultHints::default(),
            })
        };
        Some(ReportedSkips {
            of: of.to_vec(),
            doubtful: results(doubtful, BTreeSet::new()),
            results: results(named, others),
            lists,
            counted,
            runs: self.sums.len().max(most),
            classes: self.classes,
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
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    [
        scripts(&lines),
        go(&lines),
        dotnet(&lines),
        tap_12(&lines),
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
    let mut by_bun = false;
    let mut open: Vec<(usize, String)> = Vec::new();
    // The numbers of Mocha are on lines of their own, one after the other.
    let mut sum = (0, 0);
    for line in lines.iter().chain([&""]) {
        if PART_LINE.is_match(line) {
            let (all, skipped) = parts(line);
            sum = (sum.0 + all, sum.1 + skipped);
            continue;
        }
        // It stands between the numbers.
        if BUN_FILTERED.is_match(line) {
            out.filtered = true;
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
        } else if let Some(c) = BUN_FILE.captures(line) {
            file = c[1].to_string();
            by_bun = true;
            open.clear();
            let nth = out.seen.len().to_string();
            out.see(&file, &nth);
        } else if let Some(c) = BUN.captures(line).filter(|_| by_bun) {
            let mark = match &c[1] {
                "(skip)" | "»" | "(todo)" | "✎" => "skipped",
                "(fail)" | "✗" => "failed",
                _ => "passed",
            };
            let mut titles: Vec<String> = c[2].split(" > ").map(str::to_string).collect();
            let Some(name) = titles.pop() else { continue };
            out.result(mark, &name, (&file, "", &file), titles);
        } else if let Some(c) = SUM.captures(line) {
            let (all, skipped) = parts(c.get(1).or(c.get(2)).map_or("", |m| m.as_str()));
            out.sum(all, skipped);
        } else if let Some(c) = DENO_SUM.captures(line) {
            out.sum(number(&c, 1) + number(&c, 2), number(&c, 2));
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
            let by = if by_mocha { "" } else { &of };
            out.result(&c[2], name, (&of, "", by), suites);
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

/// What Mocha's `tap` reporter prints. Any other TAP says its version.
fn tap_12(lines: &[&str]) -> Option<ReportedSkips> {
    let has = |r: &Regex| lines.iter().any(|l| r.is_match(l));
    let has_version = lines.iter().any(|l| l.starts_with("TAP version "));
    if has_version || !has(&TAP_PLAN) || !has(&TAP_PASSES) {
        return None;
    }
    let mut out = Reader::default();
    let (mut all, mut skipped) = (0, 0);
    for c in lines.iter().filter_map(|l| TAP_12.captures(l)) {
        let is_skip = c.get(2).is_some();
        all += 1;
        skipped += usize::from(is_skip);
        let mark = if is_skip { "-" } else { "✓" };
        out.see("", "");
        out.result(mark, &c[1], ("", "", ""), Vec::new());
    }
    out.sum(all, skipped);
    out.end(SCRIPTS, "console")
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
            out.result(&c[1], &c[3], ("", package, ""), Vec::new());
        }
    }
    out.end(&[Language::Go], "go-test")
}

fn class_and_method(name: &str) -> (&str, &str) {
    let end = name.find('(').unwrap_or(name.len());
    match name[..end].rfind('.') {
        Some(at) => (&name[..at], &name[at + 1..]),
        None => ("", name),
    }
}

fn dotnet(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let mut dll = String::new();
    // All and the skipped of a sum that has a line for each number.
    let mut sum: Option<(usize, usize)> = None;
    for line in lines.iter().chain([&""]) {
        if let Some((all, skipped)) = &mut sum {
            if let Some(c) = PLATFORM_PART.captures(line) {
                match &c[1] {
                    "total" => *all = number(&c, 2),
                    "skipped" => *skipped = number(&c, 2),
                    _ => {}
                }
                continue;
            }
            out.sum(*all, *skipped);
            sum = None;
        }
        if PLATFORM_SUM.is_match(line) {
            out.see("", "");
            sum = Some((0, 0));
        } else if let Some(c) = [&TERMINAL_SUM, &XUNIT_SUM]
            .iter()
            .find_map(|r| r.captures(line))
        {
            out.see("", "");
            out.sum(number(&c, 1), number(&c, 2));
        } else if let Some(c) = DOTNET.captures(line) {
            // `Pay.Tests.PayTests.Doubles(n: 1.5)`.
            let (class, method) = class_and_method(&c[2]);
            out.result(&c[1], method, ("", class, &dll), Vec::new());
        } else if let Some(c) = XUNIT.captures(line) {
            let (class, method) = class_and_method(c.get(1).map_or("", |m| m.as_str()));
            out.result("skipped", method, ("", class, &dll), Vec::new());
        } else if let Some(c) = DOTNET_RUN.captures(line) {
            // One for each target framework, and so are the sums.
            let nth = out.seen.len().to_string();
            dll = format!("run {}", &c[1]);
            out.see(&dll, &nth);
        } else if let Some(c) = DOTNET_SUM.captures(line) {
            out.see(c.get(3).map_or("", |m| m.as_str()), "");
            out.sum(number(&c, 2), number(&c, 1));
        }
    }
    out.end(&[Language::CSharp], "console")
}

fn jvm(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let (mut builds, mut project, mut running) = (0, String::new(), "");
    for line in lines {
        if let Some(c) = MAVEN.captures(line) {
            out.see("", "");
            out.sum(number(&c, 1), number(&c, 2));
        } else if let Some(c) = MAVEN_RUNNING.captures(line) {
            running = c.get(1).map_or("", |m| m.as_str());
        } else if let Some(c) = MAVEN_CLASS.captures(line) {
            let class = c.get(3).map_or(running, |m| m.as_str()).to_string();
            let sum = (number(&c, 1), number(&c, 2));
            out.classes.entry(class).or_default().push(sum);
        } else if line.starts_with("BUILD ") {
            builds += 1;
        } else if let Some(c) = GRADLE_TASK.captures(line) {
            // Those of one project have the same tests, as for each variant.
            project = c[1].to_string();
            out.see(&project, &format!("{builds} {}", &c[2]));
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
            out.result(&c[3], &name, ("", &class, &project), Vec::new());
        }
    }
    out.end(&[Language::Java, Language::Kotlin], "console")
}

fn rust(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    for c in lines.iter().filter_map(|l| LIBTEST_SUM.captures(l)) {
        out.sum(number(&c, 1) + number(&c, 2) + number(&c, 3), number(&c, 3));
    }
    for c in lines.iter().filter_map(|l| NEXTEST_SUM.captures(l)) {
        out.sum(number(&c, 1) + number(&c, 2), number(&c, 2));
    }
    out.end(&[Language::Rust], "libtest")
}
