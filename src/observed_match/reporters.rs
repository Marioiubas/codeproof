//! What other reporters say of skips, on the console: Jest, Vitest, Mocha,
//! Bun, Deno and Playwright, gotestsum, `dotnet test`, Gradle and Maven,
//! `cargo test -q` and nextest.
//!
//! None of it is evidence that a test ran: a program prints what it likes,
//! and most of these list only some tests. It is held against one. A test
//! that a line says was skipped was; where a run only counts its skips, those
//! that the source can skip are the ones that it can be about.

use super::{Skipped, class_fit, class_parts, is_js_file};
use crate::analyzer::ScannedFile;
use crate::language::Language;
use crate::model::{
    LocatedResult, ObservedTests, ReportedSkips, ResultHints, SkipGroup, TestCase, TestKind,
};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

pub(super) const SCRIPTS: &[Language] =
    &[Language::JavaScript, Language::TypeScript, Language::Tsx];
const JVM: &[Language] = &[Language::Java, Language::Kotlin];

macro_rules! regexes {
    ($($name:ident = $pattern:expr;)*) => {$(
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a valid pattern"));
    )*};
}

regexes! {
    // `PASS test/a.test.ts (5 s)`, with the name of a project before it.
    JEST_FILE = r"^(?:PASS|FAIL)\s+(?:\S+\s+)?(\S+\.[cm]?[jt]sx?)(?: \([^)]*\))?$";
    // ` ✓ |node| test/a.test.ts (2 tests | 1 skipped) 2ms`.
    VITEST_FILE = r"^\s*[✓✔❯↓×] +(?:\|[^|]+\| +)?(\S+\.[cm]?[jt]sx?) +\((\d+) tests?(.*?)\)";
    // `   ✓ pay (2)`: a suite of Vitest.
    VITEST_SUITE = r"^(\s*)[✓✔❯↓×] (.+) \(\d+(?: tests?)?(?: \| [^)]*)?\)(?: \d+m?s)?$";
    BUN_FILE = r"^(\S+\.[cm]?[jt]sx?):$";
    // `  ○ skipped adds`, `  ✓ subs (2 ms)`, ` ↓ test/a.test.ts > pay > adds`.
    MARKED = r"^(\s*)(✓|√|✔|✕|×|↓|○ skipped|✎ todo|-|\((?:pass|skip|todo|fail)\)) +(?:\|[^|]+\| +)?(.+?)(?: +(?:\(\d[\d.]* ?m?s\)|\d[\d.]*m?s|\[\d[^\]]*\]|\[skipped\]))*$";
    PLAYWRIGHT = r"^\s*[✓✘-] +\d+ (?:\[[^\]]*\] › )?(\S+):(\d+):\d+ › (.+?)(?: \(\d[\d.]*m?s\))?$";
    DENO = r"^(\S.*?) \.\.\. (ok|ignored|FAILED) \(\d.*\)$";
    JEST_SUM = r"^Tests:\s+(.*\d+ total)$";
    VITEST_SUM = r"^\s*Tests\s\s+(.*) \(\d+\)$";
    PART = r"(\d+) (passed|passing|failed|failing|skipped|skip|pending|todo|ignored|pass|fail|succeeded|flaky)\b";
    PART_LINE = r"^\s+\d+ (?:passing|pending|failing|pass|skip|todo|fail|passed|skipped|flaky)(?: \([^)]*\))?$";
    DENO_SUM = r"^(?:ok|FAILED) \| (\d+ passed.*)$";
    GOTESTSUM = r"^(?:=== )?(PASS|SKIP|FAIL):? (\S*?)[ .]?((?:Test|Fuzz|Example)\S*).* \(\d[\d.]*s\)$";
    GOTESTSUM_SUM = r"^DONE (?:\d+ runs, )?(\d+) tests?(?:, (\d+) skipped)?.* in \d";
    DOTNET = r"^\s*(Passed|Skipped|Failed) (\S.*?) \[[<\d][^\]]*\]$";
    XUNIT = r"^\[xUnit\.net [\d:.]+\]\s+(\S.*?) \[SKIP\]$";
    DOTNET_SUM = r"- Failed: +(\d+), Passed: +(\d+), Skipped: +(\d+), Total: +(\d+)";
    DOTNET_PART = r"^\s*(?i:(total)(?: tests)?|(skipped)): (\d+)$";
    GRADLE = r"^(\S.*?) > (\S.*) (PASSED|SKIPPED|FAILED)(?: \(.*\))?$";
    MAVEN = r"^(?:\[\w+\] +)?Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)(?:.*? in (\S+)$)?";
    LIBTEST_SUM = r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;";
    NEXTEST = r"^\s+(PASS|SKIP|FAIL) \[[^\]]*\](?: +\([^)]*\))? (\S+) (\S+)$";
    NEXTEST_SUM = r"^\s+Summary \[[^\]]*\] +(\d+) tests? run: .*?(?:, (\d+) skipped)?$";
}

/// Results of one family of languages while they are read.
#[derive(Default)]
struct Reader {
    results: BTreeSet<LocatedResult>,
    groups: Vec<SkipGroup>,
    /// Passes that no line has.
    assumed: BTreeSet<LocatedResult>,
}

impl Reader {
    fn lists(&self) -> bool {
        self.results.iter().any(|r| r.outcome == "passed")
    }

    fn result(&mut self, outcome: &str, name: &str, place: LocatedResult) {
        self.results.insert(LocatedResult {
            name: name.trim().to_string(),
            outcome: outcome.to_string(),
            times: 1,
            ..place
        });
    }

    fn count(&mut self, place: &str, total: usize, skipped: usize) {
        self.groups.push(SkipGroup {
            place: place.to_string(),
            total,
            skipped,
        });
    }

    fn end(mut self, of: &[Language], format: &str) -> Option<ReportedSkips> {
        // A case that was skipped says nothing of the others when those that
        // passed are not listed. A line can be there for it all the same.
        let lists = self.lists();
        let is_case = |r: &LocatedResult| {
            r.outcome == "ignored" && r.name.ends_with([')', ']']) && !r.name.ends_with("()")
        };
        if !lists {
            let cases: Vec<LocatedResult> = self
                .results
                .iter()
                .filter(|r| is_case(r))
                .cloned()
                .collect();
            for r in cases {
                self.results.remove(&r);
                if self.groups.is_empty() {
                    let class = r.within.first().map_or("", String::as_str);
                    self.count(class, usize::MAX, 1);
                }
            }
        }
        if self.results.is_empty() && self.groups.iter().all(|g| g.skipped == 0) {
            return None;
        }
        // Those of each class or file say more than the sum of them all.
        if self.groups.iter().any(|g| !g.place.is_empty()) {
            self.groups.retain(|g| !g.place.is_empty());
        }
        let assumed: HashSet<&str> = self.assumed.iter().map(|r| r.name.as_str()).collect();
        let is_assumed = |r: &LocatedResult| {
            let of = r.name.split_once('/').map(|(t, _)| t);
            of.is_some_and(|t| assumed.contains(t))
        };
        let skipped = self.results.iter().filter(|r| r.outcome == "ignored");
        let any = skipped.clone().next().is_some();
        let named = skipped.filter(|r| !is_assumed(r)).count();
        let obs = ObservedTests {
            formats: vec![format.to_string()],
            complete: false,
            passed: Vec::new(),
            failed: Vec::new(),
            ignored: Vec::new(),
            located: Vec::new(),
            hints: ResultHints::default(),
        };
        let results = any.then(|| {
            let mut obs = obs;
            for r in self.results.into_iter().chain(self.assumed) {
                let list = match r.outcome.as_str() {
                    "passed" => &mut obs.passed,
                    "ignored" => &mut obs.ignored,
                    _ => continue,
                };
                if r.file.is_empty() && r.within.is_empty() && r.suites.is_empty() {
                    list.push(r.name);
                } else {
                    list.push(r.name.clone());
                    obs.located.push(r);
                }
            }
            obs
        });
        Some(ReportedSkips {
            of: of.to_vec(),
            results,
            named,
            lists,
            groups: self.groups,
        })
    }
}

fn nowhere() -> LocatedResult {
    LocatedResult {
        name: String::new(),
        file: String::new(),
        outcome: String::new(),
        within: Vec::new(),
        suites: Vec::new(),
        line: None,
        times: 1,
    }
}

/// Passed, skipped and all together of `1 passed | 2 skipped`.
fn parts(text: &str) -> (usize, usize) {
    let (mut all, mut skipped) = (0, 0);
    for c in PART.captures_iter(text) {
        let n = c[1].parse().unwrap_or(0);
        all += n;
        if matches!(&c[2], "skipped" | "skip" | "pending" | "todo" | "ignored") {
            skipped += n;
        }
    }
    (all, skipped)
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
    // The numbers of Mocha, Bun and Playwright are on lines of their own.
    let mut sum = (0, 0);
    for line in lines {
        if line.is_empty() {
            open.clear();
        } else if let Some(c) = [&JEST_FILE, &BUN_FILE]
            .iter()
            .find_map(|r| r.captures(line))
        {
            file = c[1].to_string();
            open.clear();
        } else if let Some(c) = VITEST_FILE.captures(line) {
            file = c[1].to_string();
            open.clear();
            out.count(&file, c[2].parse().unwrap_or(0), parts(&c[3]).1);
        } else if let Some(c) = [&JEST_SUM, &VITEST_SUM, &DENO_SUM]
            .iter()
            .find_map(|r| r.captures(line))
        {
            let (all, skipped) = parts(&c[1]);
            out.count("", all, skipped);
        } else if PART_LINE.is_match(line) {
            let (all, skipped) = parts(line);
            sum = (sum.0 + all, sum.1 + skipped);
        } else if let Some(c) = PLAYWRIGHT.captures(line) {
            let mut titles: Vec<&str> = c[3].split(" › ").collect();
            let name = titles.pop().unwrap_or_default();
            let skipped = line.trim_start().starts_with('-');
            let place = LocatedResult {
                file: c[1].to_string(),
                suites: titles.into_iter().map(str::to_string).collect(),
                line: c[2].parse().ok(),
                ..nowhere()
            };
            out.result(if skipped { "ignored" } else { "passed" }, name, place);
        } else if let Some(c) = VITEST_SUITE.captures(line).filter(|_| !file.is_empty()) {
            open.retain(|(i, _)| *i < c[1].len());
            open.push((c[1].len(), c[2].to_string()));
        } else if let Some(c) = MARKED.captures(line) {
            let outcome = match &c[2] {
                "-" if !by_mocha || !file.is_empty() => continue,
                "-" | "↓" | "○ skipped" | "✎ todo" | "(skip)" | "(todo)" => "ignored",
                "✕" | "×" | "(fail)" => "failed",
                _ => "passed",
            };
            open.retain(|(i, _)| *i < c[1].len());
            let mut suites: Vec<String> = open.iter().map(|(_, s)| s.clone()).collect();
            let mut titles: Vec<&str> = vec![&c[3]];
            let mut of = file.clone();
            // `test/a.test.ts > pay > adds`, `(skip) pay > adds`.
            if c[2].starts_with('(') || c[3].split(" > ").next().is_some_and(is_js_file) {
                titles = c[3].split(" > ").collect();
                if is_js_file(titles[0]) {
                    of = titles.remove(0).to_string();
                }
            }
            let Some(name) = titles.pop() else { continue };
            suites.extend(titles.into_iter().map(str::to_string));
            let place = LocatedResult {
                file: of,
                suites,
                ..nowhere()
            };
            out.result(outcome, name, place);
        } else if let Some(c) = DENO.captures(line) {
            let outcome = if &c[2] == "ignored" {
                "ignored"
            } else {
                "passed"
            };
            out.result(outcome, &c[1], nowhere());
        } else if line.starts_with("  ") && (by_mocha || !file.is_empty()) {
            let indent = line.len() - line.trim_start().len();
            open.retain(|(i, _)| *i < indent);
            open.push((indent, line.trim().to_string()));
        }
    }
    if sum.0 > 0 {
        out.count("", sum.0, sum.1);
    }
    // Node's `spec` has these marks, and neither a file nor such a sum.
    let is_known = !out.groups.is_empty() || !file.is_empty();
    is_known.then(|| out.end(SCRIPTS, "console")).flatten()
}

fn go(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    for line in lines {
        if let Some(c) = GOTESTSUM_SUM.captures(line) {
            let skipped = c.get(2).map_or(0, |n| n.as_str().parse().unwrap_or(0));
            out.count("", c[1].parse().unwrap_or(0), skipped);
        } else if let Some(c) = GOTESTSUM.captures(line) {
            // `=== SKIP: pay TestAdd (0.00s)`, `SKIP pay.TestAdd (0.00s)`.
            let package = if c[2].is_empty() { "." } else { &c[2] };
            let outcome = match &c[1] {
                "PASS" => "passed",
                "SKIP" => "ignored",
                _ => "failed",
            };
            let place = LocatedResult {
                within: vec![package.to_string()],
                ..nowhere()
            };
            out.result(outcome, &c[3], place);
        }
    }
    // A summary of the skips has a test that was skipped itself: one that is
    // there only for a subtest ran, and what else is in it is not known.
    if !out.lists() {
        let of = |r: &LocatedResult| r.name.split_once('/').map(|(t, _)| t.to_string());
        let alone: Vec<LocatedResult> = out
            .results
            .iter()
            .filter_map(|r| Some((of(r)?, r)))
            .map(|(name, r)| LocatedResult { name, ..r.clone() })
            .filter(|r| !out.results.contains(r))
            .collect();
        for r in alone {
            let other = format!("{}/ ", r.name);
            for name in [r.name.clone(), other] {
                out.assumed.insert(LocatedResult {
                    name,
                    outcome: "passed".to_string(),
                    ..r.clone()
                });
            }
        }
    }
    out.end(&[Language::Go], "go-test")
}

fn dotnet(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let mut sum = (0, 0);
    let add = |out: &mut Reader, outcome: &str, name: &str| {
        // `Pay.Tests.PayTests.Doubles(n: 1.5)`.
        let end = name.find('(').unwrap_or(name.len());
        let (class, method) = match name[..end].rfind('.') {
            Some(at) => (&name[..at], &name[at + 1..]),
            None => ("", name),
        };
        let within = (!class.is_empty()).then(|| class.to_string());
        let place = LocatedResult {
            within: within.into_iter().collect(),
            ..nowhere()
        };
        out.result(outcome, method, place);
    };
    for line in lines {
        if let Some(c) = DOTNET.captures(line) {
            let outcome = match &c[1] {
                "Passed" => "passed",
                "Skipped" => "ignored",
                _ => "failed",
            };
            add(&mut out, outcome, &c[2]);
        } else if let Some(c) = XUNIT.captures(line) {
            add(&mut out, "ignored", &c[1]);
        } else if let Some(c) = DOTNET_SUM.captures(line) {
            out.count("", c[4].parse().unwrap_or(0), c[3].parse().unwrap_or(0));
        } else if let Some(c) = DOTNET_PART.captures(line) {
            let n: usize = c[3].parse().unwrap_or(0);
            match c.get(1) {
                Some(_) => sum.0 += n,
                None => sum.1 += n,
            }
        }
    }
    if sum.0 > 0 {
        out.count("", sum.0, sum.1);
    }
    out.end(&[Language::CSharp], "console")
}

fn jvm(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let mut classes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for line in lines {
        if let Some(c) = MAVEN.captures(line) {
            // Surefire counts the tests of a class with those of one in it,
            // under the name of either.
            let class = c.get(3).map_or("", |m| m.as_str());
            let of = classes.entry(class.split('$').next().unwrap_or(class));
            let (total, skipped) = of.or_default();
            *total += c[1].parse().unwrap_or(0);
            *skipped += c[2].parse().unwrap_or(0);
        } else if let Some(c) = GRADLE.captures(line) {
            let outcome = match &c[3] {
                "PASSED" => "passed",
                "SKIPPED" => "ignored",
                _ => "failed",
            };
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
            let place = LocatedResult {
                within: vec![class],
                ..nowhere()
            };
            out.result(outcome, &name, place);
        }
    }
    for (class, (total, skipped)) in classes {
        out.count(class, total, skipped);
    }
    out.end(JVM, "console")
}

fn rust(lines: &[&str]) -> Option<ReportedSkips> {
    let mut out = Reader::default();
    let number = |c: Option<regex::Match<'_>>| c.map_or(0, |n| n.as_str().parse().unwrap_or(0));
    for line in lines {
        if let Some(c) = LIBTEST_SUM.captures(line) {
            let (passed, failed, ignored) = (number(c.get(1)), number(c.get(2)), number(c.get(3)));
            out.count("", passed + failed + ignored, ignored);
        } else if let Some(c) = NEXTEST_SUM.captures(line) {
            let (ran, skipped) = (number(c.get(1)), number(c.get(2)));
            out.count("", ran + skipped, skipped);
        } else if let Some(c) = NEXTEST.captures(line) {
            let outcome = match &c[1] {
                "PASS" => "passed",
                "SKIP" => "ignored",
                _ => "failed",
            };
            let krate = c[2].split("::").next().unwrap_or_default();
            let place = LocatedResult {
                within: vec![krate.replace('-', "_")],
                ..nowhere()
            };
            out.result(outcome, &c[3], place);
        }
    }
    out.end(&[Language::Rust], "libtest")
}

regexes! {
    CAN_SKIP_SCRIPT = r"\.(?:skip|skipIf|runIf|todo|only|fixme|ignore)\b|\bskip\s*[(:]|\bignore\s*:|\b(?:xit|xtest|xdescribe|xcontext|fit|fdescribe|pending)\(";
    CAN_SKIP_GO = r"\.Skip(?:f|Now)?\(";
    CAN_SKIP_JVM = r"@(?:Disabled|Enabled|Ignore|DisabledIf|EnabledIf)\w*|\bassum\w*|\bAssum\w*|\bTestAborted\w*|\bSkipException\b|\benabled\s*=|\babort\w*\(";
    CAN_SKIP_CSHARP = r"\bSkip\s*=|\bSkip\.\w|\bAssert\.(?:Ignore|Inconclusive|Skip)|\bAssume\.|\[(?:Ignore|Explicit)|\bSkipException\b|\bSkippable";
    CAN_SKIP_RUST = r"\bignore\b";
    LOOP = r"\bfor\s*\(|\bforEach\(|\.each\b|\.map\(";
    SUBTEST = r"\.Run\(|\bdynamicTest\b|\.(?:test|step)\(";
}

/// The tests of one file that the source can skip, and whether one of them
/// can be counted more than once.
struct OfFile {
    tests: Vec<usize>,
    /// It has no test, and something that skips one: a helper, or a base.
    helper: bool,
    several: bool,
}

/// Which tests something in the source can skip when they run, in the
/// languages of these reporters: in the test, or right above it. What stands
/// in no test is about all tests of its file, and in a file without any it
/// can be about each test of the language.
pub(super) struct Sources {
    can: HashSet<usize>,
    several: bool,
}

impl Sources {
    pub fn read(of: &[Language], files: &[ScannedFile], tests: &[TestCase]) -> Self {
        let mut by_file: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, t) in tests.iter().enumerate() {
            by_file.entry(&t.file).or_default().push(i);
        }
        let mut out = Self {
            can: HashSet::new(),
            several: false,
        };
        let mut all = false;
        for f in files.iter().filter(|f| of.contains(&f.language)) {
            let mine = by_file
                .get(f.rel_path.as_str())
                .map_or(&[][..], Vec::as_slice);
            let found = of_file(f, mine, tests);
            all |= found.helper;
            out.several |= found.several;
            out.can.extend(found.tests);
        }
        if all {
            let each = tests.iter().enumerate();
            let each = each.filter(|(_, t)| super::language(t).is_some_and(|l| of.contains(&l)));
            out.can.extend(each.map(|(i, _)| i));
        }
        out
    }
}

fn of_file(f: &ScannedFile, mine: &[usize], tests: &[TestCase]) -> OfFile {
    let mut out = OfFile {
        tests: Vec::new(),
        helper: false,
        several: false,
    };
    let can_skip = match f.language {
        Language::Go => &*CAN_SKIP_GO,
        Language::Java | Language::Kotlin => &*CAN_SKIP_JVM,
        Language::CSharp => &*CAN_SKIP_CSHARP,
        Language::Rust => &*CAN_SKIP_RUST,
        _ => &*CAN_SKIP_SCRIPT,
    };
    if !can_skip.is_match(&f.source) {
        return out;
    }
    let lines: Vec<&str> = f.source.lines().collect();
    let spans = mine.iter().map(|&t| (tests[t].line, tests[t].end_line));
    let inside = super::skips::innermost(lines.len(), spans);
    let is_note = |text: &str| {
        ["//", "*", "import ", "using ", "use "]
            .iter()
            .any(|w| text.starts_with(w))
    };
    let is_above = |text: &str| {
        text.is_empty() || is_note(text) || text.starts_with(['@', '[', '#', ')', ']'])
    };
    let mut found: BTreeSet<usize> = BTreeSet::new();
    // Looked at from below: what is right above a test is about it.
    let mut next: Option<usize> = None;
    for (i, line) in lines.iter().enumerate().rev() {
        let text = line.trim_start();
        let of = match inside[i + 1] {
            Some(t) => Some(t),
            None if is_above(text) => next,
            None => None,
        };
        next = of;
        if is_note(text) || !can_skip.is_match(line) {
            continue;
        }
        match of {
            Some(t) => drop(found.insert(mine[t])),
            None if mine.is_empty() => {
                // A program can have a `skip()` of its own.
                let path = f.rel_path.to_ascii_lowercase();
                out.helper = path.contains("test") || path.contains("spec");
                return out;
            }
            None => found.extend(mine),
        }
    }
    // A title in a loop is that of several tests.
    let in_loops = SCRIPTS.contains(&f.language) && LOOP.is_match(&f.source);
    out.several = found.iter().any(|&t| {
        let t = &tests[t];
        let rows = t.line.saturating_sub(1)..t.end_line.min(lines.len());
        let own = lines.get(rows).unwrap_or_default();
        in_loops || t.kind == TestKind::Parameterised || own.iter().any(|l| SUBTEST.is_match(l))
    });
    out.tests = found.into_iter().collect();
    out
}

/// What the counts of a run say of a test.
pub(super) enum Count {
    /// Every test of the run, or of its class or file, was skipped.
    All,
    /// As many as there are that can be, and this is one.
    Each(usize),
    Some(usize),
}

impl From<Count> for Skipped {
    fn from(count: Count) -> Self {
        match count {
            Count::All => Self::Named("the run skipped every test that it counts there".into()),
            Count::Each(n) => Self::Counted(n),
            Count::Some(n) => Self::Perhaps(n),
        }
    }
}

/// What the numbers of `skips` say of each test, for those that no line names.
pub(super) fn counted(
    skips: &ReportedSkips,
    sources: &Sources,
    tests: &[TestCase],
) -> Vec<Option<Count>> {
    // By the last part of the class or path.
    let last = |place: &str| place.rsplit(['/', '.', '$']).next().map(str::to_string);
    let mut near: HashMap<String, Vec<usize>> = HashMap::new();
    for (g, group) in skips.groups.iter().enumerate() {
        if group.place.is_empty() {
            continue;
        }
        let key = match is_js_file(&group.place) {
            true => group.place.rsplit('/').next().map(str::to_string),
            false => last(&group.place),
        };
        near.entry(key.unwrap_or_default()).or_default().push(g);
    }
    let mine: Vec<Vec<usize>> = tests
        .iter()
        .map(|t| {
            let file = t.file.rsplit('/').next().unwrap_or(&t.file);
            let facade = file.strip_suffix(".kt").map(|s| format!("{s}Kt"));
            let keys = [Some(file), facade.as_deref()].into_iter().flatten();
            // The class, or one around it.
            let keys = keys.chain(t.scope.iter().map(String::as_str));
            let all: BTreeSet<usize> = keys
                .filter_map(|k| near.get(k))
                .flatten()
                .copied()
                .collect();
            all.into_iter()
                .filter(|&g| {
                    let place = &skips.groups[g].place;
                    if is_js_file(place) {
                        let ends = |long: &str, short: &str| {
                            long.strip_suffix(short)
                                .is_some_and(|l| l.is_empty() || l.ends_with('/'))
                        };
                        return ends(&t.file, place) || ends(place, &t.file);
                    }
                    let class = std::slice::from_ref(place);
                    let class = class_parts(class);
                    (0..t.scope.len())
                        .any(|n| class_fit(&class, &t.scope[..=n], &t.file) > super::INHERITED)
                })
                .collect()
        })
        .collect();
    let mut can_in = vec![0usize; skips.groups.len()];
    for &t in &sources.can {
        mine[t].iter().for_each(|&g| can_in[g] += 1);
    }
    let all: Vec<usize> = (0..skips.groups.len()).collect();
    let one_place = skips.groups.iter().all(|g| g.place.is_empty());
    let of = |i: usize| {
        let placed = !mine[i].is_empty();
        let of = if placed { &mine[i] } else { &all };
        let skipped: usize = of.iter().map(|&g| skips.groups[g].skipped).sum();
        let total = of
            .iter()
            .fold(0usize, |n, &g| n.saturating_add(skips.groups[g].total));
        let whole = placed || one_place;
        if skipped == 0 {
            return None;
        }
        if whole && total == skipped {
            return Some(Count::All);
        }
        // Those that have a line are not this one.
        if skipped <= skips.named {
            return None;
        }
        let can = match placed {
            true => of.iter().map(|&g| can_in[g]).sum(),
            false => sources.can.len(),
        };
        if can == 0 {
            // The source does not say what was skipped: it can be each.
            return Some(Count::Some(skipped));
        }
        let each = whole && !sources.several && skipped >= can;
        sources.can.contains(&i).then_some(match each {
            true => Count::Each(skipped),
            false => Count::Some(skipped),
        })
    };
    let covers = |t: &TestCase| super::language(t).is_some_and(|l| skips.of.contains(&l));
    let each = tests.iter().enumerate();
    each.map(|(i, t)| covers(t).then(|| of(i)).flatten())
        .collect()
}
