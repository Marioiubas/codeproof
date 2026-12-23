//! A run that ended well although no test ran.
//!
//! Runners say so in many ways, and exit 0 when a pattern matches nothing.
//! Only what a runner states counts: many set-ups print no numbers at all
//! (`mvn -q`, a silent reporter, a wrapper), and that says nothing. And the
//! whole output counts, as one module without tests is no news beside
//! another that ran some.
//!
//! Tests that were only listed or compiled did not run either, whether the
//! output says so (`1 test collected`), or the command, as it is given or as
//! npm repeats it (`> jest --listTests`).

use crate::listing::{Asked, asked_all};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// What a line says of the tests that ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Ran,
    NoneRan,
}

fn some(ran: bool) -> Option<Says> {
    Some(if ran { Says::Ran } else { Says::NoneRan })
}

/// What a whole output says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Said {
    pub ran: bool,
    pub none: bool,
}

/// Whether the output says that no test ran, and nothing in it that some did.
pub(crate) fn no_test_ran(stdout: &str, stderr: &str) -> bool {
    let said = said(None, stdout, stderr);
    said.none && !said.ran
}

/// The same of the output of `command`, run in `root`, by what was asked for
/// too.
pub(crate) fn no_test_ran_by(
    command: &str,
    root: Option<&Path>,
    stdout: &str,
    stderr: &str,
) -> bool {
    none_ran(command, said(root, stdout, stderr)) || go_named_no_test(command, stdout, stderr)
}

/// Whether no test ran, by what was asked for and what was said of it.
pub(crate) fn none_ran(command: &str, said: Said) -> bool {
    match asked_all(command) {
        Asked::Nothing => true,
        Asked::NoTests => !said.ran,
        Asked::ToRun | Asked::Unknown => said.none && !said.ran,
    }
}

/// Whether one line, taken alone, says that tests ran, or that none did.
pub(crate) fn line_says(line: &str) -> Said {
    let text = crate::term::strip_ansi(line);
    let mut said = Said::default();
    for (_, says) in says_with_name(text.trim()) {
        said.ran |= says == Says::Ran;
        said.none |= says == Says::NoneRan;
    }
    // Of TAP, a sum below may only know those that were skipped.
    said.ran |= TAP_POINT.is_match(&text) && !TAP_SKIP.is_match(&text);
    said
}

/// What a line says, and whether it does so behind the name of a package:
/// with several, that may stand before it.
fn says_with_name(line: &str) -> impl Iterator<Item = (bool, Says)> {
    let without_name = [&*PACKAGE, &*PACKAGE_TASK]
        .into_iter()
        .filter_map(move |p| p.find(line).map(|m| (true, &line[m.end()..])));
    std::iter::once((false, line))
        .chain(without_name)
        .filter_map(|(named, l)| Some((named, says(l)?)))
}

/// Reads what a run printed. `root` is where it ran.
pub(crate) fn said(root: Option<&Path>, stdout: &str, stderr: &str) -> Said {
    let mut said = Said::default();
    let (mut surefire, mut surefire_counts) = (false, false);
    let mut node = NodeFiles::new(root);
    for text in [stdout, stderr] {
        let text = crate::term::strip_ansi(text);
        let mut tap = Tap::default();
        let mut go = GoList::default();
        // The command that npm, yarn and others print first only lists.
        let mut listing = false;
        for raw in text.lines() {
            let from_go = go_json(raw.trim());
            let line = from_go.as_deref().unwrap_or(raw).trim();
            // The logs of a task that ran before are not shown again.
            if line.contains("cache hit, suppressing logs") {
                said.ran = true;
            }
            if let Some(command) = raw.strip_prefix("> ").or(raw.strip_prefix("$ ")) {
                listing = asked_all(command) == Asked::Nothing;
                said.none |= listing;
            }
            surefire |= SUREFIRE_GOAL.is_match(line);
            surefire_counts |= line.contains("Tests run:");
            node.read(raw);
            tap.read(raw, &node);
            let listed = go.only_listed(line);
            for (named, says) in says_with_name(line) {
                match says {
                    Says::NoneRan => said.none = true,
                    // Node counts a file as a test if nothing in it ran.
                    Says::Ran if node.only_files(line) => said.none = true,
                    Says::Ran if !named && (listing || listed) => said.none = true,
                    Says::Ran => said.ran = true,
                }
            }
        }
        match tap.said() {
            Some(Says::Ran) if !listing => said.ran = true,
            Some(_) => said.none = true,
            None => {}
        }
    }
    // Maven names the goal, and Surefire that finds no test says no more.
    said.none |= surefire && !surefire_counts;
    said.none |= only_a_list(stdout, stderr);
    said
}

/// Whether there is nothing in the output but a list of files or what else a
/// runner prints in place of a run: its help, or its version. A line of its
/// configuration file is enough for either.
fn only_a_list(stdout: &str, stderr: &str) -> bool {
    let texts = [stdout, stderr].map(crate::term::strip_ansi);
    let lines = || {
        let lines = texts.iter().flat_map(|t| t.lines());
        lines
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("> ") && !l.starts_with("$ "))
    };
    let Some(first) = lines().next() else {
        return false;
    };
    USAGE.is_match(first)
        || VERSION.is_match(first) && lines().nth(1).is_none()
        // `pytest --co -qq`.
        || lines().all(|l| PYTEST_FILE.is_match(l))
        // `jest --listTests`.
        || lines().all(|l| {
            NODE_FILE.is_match(l) && Path::new(l).is_absolute() && Path::new(l).is_file()
        })
}

/// `go test -list`: names, and below them the package, without `PASS`.
#[derive(Default)]
struct GoList {
    names: usize,
    other: usize,
}

impl GoList {
    /// Whether the package on this line had its tests listed.
    fn only_listed(&mut self, line: &str) -> bool {
        if GO_PACKAGE.is_match(line) || line.starts_with("?   \t") {
            let before = std::mem::take(self);
            return before.names > 0 && before.other == 0;
        }
        if GO_NAME.is_match(line) {
            self.names += 1;
        } else if !line.is_empty() && !line.starts_with("{\"") {
            self.other += 1;
        }
        false
    }
}

/// The points of a TAP stream. Many producers print no sum.
#[derive(Default)]
struct Tap {
    plan: bool,
    empty_plan: bool,
    skipped: bool,
    ran: bool,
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
        if line == "}" {
            self.indent = indent;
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
        if TAP_SKIP.is_match(rest) {
            self.skipped = true;
        } else if !sum && !(indent == 0 && node.last_was_a_file()) {
            self.ran = true;
        }
    }

    fn said(&self) -> Option<Says> {
        if self.plan && self.ran {
            return Some(Says::Ran);
        }
        (self.plan && (self.empty_plan || self.skipped)).then_some(Says::NoneRan)
    }
}

/// Files that Node's runner counts as a test each, because nothing in them
/// was one, or because a pattern left out all that they hold. The reports
/// are the same: which it is, the file tells.
struct NodeFiles<'a> {
    root: Option<&'a Path>,
    /// Points for such files since the last sum.
    files: usize,
    last_was_one: bool,
    /// Whether something ran within the point that comes next.
    inner: bool,
    /// The files below `root` by their last name, once they are needed.
    known: Option<BTreeMap<std::ffi::OsString, Vec<PathBuf>>>,
    /// What was found of each name, and how many had to be looked for.
    left_out: BTreeMap<String, bool>,
    looked_for: usize,
}

impl<'a> NodeFiles<'a> {
    fn new(root: Option<&'a Path>) -> Self {
        Self {
            root,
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
            .find_map(|p| p.captures(raw))
            .map(|c| c.extract::<1>().1[0].to_string());
        let Some(name) = name else {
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
        self.last_was_one = !inner && NODE_FILE.is_match(&name) && self.is_left_out(root, &name);
        self.files += usize::from(self.last_was_one);
    }

    fn last_was_a_file(&self) -> bool {
        self.last_was_one
    }

    /// Whether this line is Node's sum, and counts nothing but such files.
    fn only_files(&mut self, line: &str) -> bool {
        let Some(c) = NODE.captures(line).filter(|c| &c[1] == "pass") else {
            return false;
        };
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
        let direct = root.join(&name);
        let files: Vec<PathBuf> = if direct.is_file() {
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
        };
        let left_out = !files.is_empty() && files.iter().all(|f| declares_node_tests(f));
        self.left_out.insert(name, left_out);
        left_out
    }
}

/// How many names of files that are not where the run started are looked for:
/// each is compared with every file of its last name.
const MAX_LOOKED_FOR: usize = 1000;

/// Whether the file takes from `node:test` what declares a test.
fn declares_node_tests(file: &Path) -> bool {
    let Ok(source) = crate::analyzer::read_source_lossy(file) else {
        return false;
    };
    NODE_IMPORT.captures_iter(&source).any(|c| {
        let names = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
        names
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .any(|w| {
                !matches!(
                    w,
                    "" | "type" | "mock" | "before" | "after" | "run" | "assert" | "snapshot"
                )
            })
    })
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
        let text = crate::term::strip_ansi(text);
        for line in text.lines() {
            let line = line.trim();
            let from_go = go_json(line);
            let line = from_go.as_deref().unwrap_or(line).trim();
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

/// What Go would have printed without `-json`.
fn go_json(line: &str) -> Option<String> {
    if !(line.starts_with('{') && line.contains("\"Output\"")) {
        return None;
    }
    let event: serde_json::Value = serde_json::from_str(line).ok()?;
    Some(event.get("Output")?.as_str()?.to_string())
}

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

// `api:test: ` of Turborepo, `[api]: ` of Yarn, `api-1  | ` of Docker Compose,
// and `packages/api test: ` of pnpm.
pattern!(PACKAGE, r"^(?:\[[^\]]+\]:?|\S+:|\S+ +\|) +");
pattern!(PACKAGE_TASK, r"^\S+ \S+: +");
// unittest. How many it skipped, which it says below, does not tell whether
// others ran: a class or a subtest that is skipped is not counted here.
pattern!(UNITTEST, r"^Ran (\d+) tests? in ");
pattern!(
    SUREFIRE_GOAL,
    r"^(\[INFO\] )?--- (maven-)?(surefire|failsafe)(-plugin)?:\S+:(test|integration-test)\b"
);
// Cargo.
pattern!(CARGO, r"^test result: \w+\. (\d+) passed; (\d+) failed\b");
pattern!(NEXTEST, r"^Summary \[.*\] +(\d+)(?:/\d+)? tests? run:");
// Go: `ok  	pkg	0.1s`, and `--- PASS: TestA`.
pattern!(GO_PACKAGE, r"^ok\s*\t\S+\t");
pattern!(GO_TEST, r"^--- (PASS|FAIL): \S");
// Node's own runner: in TAP `# pass 1`, in its spec reporter `ℹ pass 1`.
// Its JUnit reporter has the TAP sum in comments.
pattern!(NODE, r"^(?:#|ℹ|<!--) (pass|fail) +(\d+)(?: -->)?$");
// A point that is in no other: of a test or of a file.
pattern!(NODE_SPEC_POINT, r"^✔ (.+) \(\d+(?:\.\d+)?ms\)$");
pattern!(NODE_TAP_POINT, r"^ok \d+ - (.+)$");
pattern!(NODE_JUNIT_POINT, r#"^\t<testcase name="([^"]+)""#);
pattern!(NODE_FILE, r"\.[cm]?[jt]sx?$");
pattern!(
    NODE_IMPORT,
    r#"(?:import\s+([^;'"]*?)\s+from\s*|(?:const|let|var)\s+([^;=]*?)\s*=\s*(?:await\s+)?(?:require|import)\s*\(\s*)['"]node:test['"]"#
);
pattern!(TAP_POINT, r"^\s*(?:not )?ok \d+\b");
pattern!(TAP_SKIP, r"(?i)#\s*skip");
// Mocha: `1 passing (5ms)`.
pattern!(MOCHA, r"^(\d+) (passing|failing)\b");
// Jest: `Tests: 1 skipped, 2 passed, 3 total`; Vitest: `Tests  1 passed (1)`.
pattern!(JEST, r"^Tests:\s+(.*)\b\d+ total$");
pattern!(VITEST, r"^Tests  +(.*)\(\d+\)$");
pattern!(
    PASSED_OR_FAILED,
    r"\b(\d+) (?:passed|failed|errors?|xfailed|xpassed)\b"
);
// Both in JSON: `"numPassedTests":1`.
pattern!(JEST_JSON, r#""numPassedTests": ?(\d+)"#);
// Pytest: `=== 1 passed, 2 deselected in 0.01s ===`.
pattern!(
    PYTEST,
    r"^(?:=+ )?(\d+ [a-z]+(?:, \d+ [a-z]+)*) in \d[\d.:]*s?\b"
);
// `1 test collected in 0.01s`: with `--collect-only`, and then none ran.
// `collected 1 item` is printed before any run.
pattern!(
    PYTEST_COLLECTED,
    r"^(?:=+ )?(?:no|\d+(?:/\d+)?) tests? collected\b.* in \d"
);
pattern!(PYTEST_FILE, r"^\S+\.py: \d+$");
pattern!(PLAYWRIGHT, r"^(\d+) (?:passed \(|flaky$)");
// Playwright and AVA, if nothing passed: `2 skipped`, `1 test skipped`.
pattern!(SKIPPED, r"^\d+ (?:tests? )?skipped$");
pattern!(AVA, r"^(\d+) tests? (?:passed|failed)$");
// Mocha's reporters for programs.
pattern!(
    MOCHA_JSON,
    r#"^(?:\["end",\{.*)?"passes": ?(\d+),?(?:$|"pending")"#
);
// JUnit's format on the console.
pattern!(SUITE, r"<testsuites?\b([^>]*)>");
pattern!(SUITE_TESTS, r#"\btests="(\d+)""#);
pattern!(SUITE_SKIPPED, r#"\b(?:skipped|disabled)="(\d+)""#);
pattern!(KARMA, r"^Executed (\d+) of \d+ ");
pattern!(CUCUMBER, r"^(\d+) scenarios?(?: \((.*)\))?$");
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
pattern!(GO_NAME, r"^(?:Test|Benchmark|Fuzz|Example)\w*$");
pattern!(GRADLE_DRY, r"^:(?:\S+:)?(?:test|\w+Tests?) SKIPPED$");
pattern!(CTEST_LISTED, r"^Total Tests: \d+$");
pattern!(PLAYWRIGHT_LISTED, r"^Total: \d+ tests? in \d+ files?$");
pattern!(
    PHPUNIT_LISTED,
    r"^Available tests?(?:\(s\)| suites?| suite\(s\)| groups?| group\(s\)| files?)?:$"
);
pattern!(TURBO, r"^Tasks: +0 successful, 0 total$");
// Of a runner by its name: a script may well check what the program under
// test prints for `--help` or `--version`.
pattern!(
    USAGE,
    r"^(?i:usage): (?:\S*python\S* -m )?(?:pytest|py\.test|unittest|jest|mocha|vitest|rspec|phpunit|ctest|nose2)\b"
);
pattern!(
    VERSION,
    r"^(?i)(?:pytest|jest|mocha|vitest|rspec|phpunit|ctest version|playwright)[ /@]v?\d+\.\d+"
);
// `No tests found related to files changed since last commit.` and the like.
// Not `No tests ran longer than 5 s`.
pattern!(
    NO_TESTS,
    r"(?xi) ^\W* (?: (?:error|info|warn(?:ing)?|note|there\ (?:are|were)) \b :? \ * )?
      no\ (?: (?:matching|related|stale|unit|e2e|integration|relevant|new|changed|affected)\ )?
      (?: tests? | specs? | examples? | scenarios?
        | tests?\ (?:files?|suites?|cases?|targets?|classes|modules?) )
      (?: \ (?:were|was|are|have\ been) )?
      \ (?: (?:found|executed|collected|selected|discovered|matched|matching|match|available)\b
        | to\ (?:run|execute)\b
        | (?:ran|run) (?: \W*$ | [.,!;:(] | \ (?:in|for|because)\ ) )"
);
pattern!(NONE_FOUND, r"^No .+ found, exiting with code 0");
// Minitest and test-unit.
pattern!(
    RUBY,
    r"^(\d+) (?:runs|tests), \d+ assertions, \d+ failures, \d+ errors(?:, (\d+) pendings, (\d+) omissions|, (\d+) skips)?"
);
pattern!(
    RSPEC,
    r"^(\d+) examples?, \d+ failures?(?:, (\d+) pending)?"
);
pattern!(
    PHPUNIT,
    r"^(?:OK \((\d+) tests?, |Tests: (\d+), Assertions: \d+(?:.*\bSkipped: (\d+))?)"
);
// Maven, without the counts of a single class being told from the sum.
pattern!(
    SUREFIRE,
    r"Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)"
);
pattern!(GRADLE, r"^> Task :(?:\S+:)?(?:test|\w+Tests?)\b *(\S*)$");
pattern!(DOTNET, r"\bPassed: +(\d+)\b");
pattern!(DENO, r"^(?:ok|FAILED) \| (\d+) passed.* \| (\d+) failed\b");
pattern!(BUN, r"^Ran (\d+) tests? across ");
pattern!(XCTEST, r"^Executed (\d+) tests?, with ");
pattern!(SWIFT_TESTING, r"Test run with (\d+) tests? ");
pattern!(GTEST, r"^\[==========\] Running (\d+) tests? from ");
pattern!(CTEST, r"\d+ tests failed out of (\d+)$");
pattern!(
    SCALA,
    r"^(?:\[info\] )?Tests: succeeded (\d+), failed (\d+)"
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
    "No failed test found.",
    "All tests skipped.",
    "The following Tests are available:",
    "Listing tests:",
    // `pytest --markers`.
    "@pytest.mark.filterwarnings(warning): ",
    "Result: NOTESTS",
    // Turborepo, Nx and pnpm, if a change touches no package.
    "No tasks were executed",
    "No tasks were run",
    "No projects matched the filters",
];

/// Whether one of the numbers of `passed` and `failed` in `counts` is not 0.
fn any(counts: &str) -> bool {
    PASSED_OR_FAILED
        .captures_iter(counts)
        .any(|c| c[1].bytes().any(|b| b != b'0'))
}

fn says(line: &str) -> Option<Says> {
    if NONE.iter().any(|s| line.contains(s)) {
        return Some(Says::NoneRan);
    }
    for p in [
        &*NO_TESTS,
        &*NONE_FOUND,
        &*PYTEST_COLLECTED,
        &*SKIPPED,
        &*EXUNIT_NONE,
        &*CARGO_COMPILED,
        &*CARGO_LISTED,
        &*GRADLE_DRY,
        &*CTEST_LISTED,
        &*PLAYWRIGHT_LISTED,
        &*PHPUNIT_LISTED,
        &*TURBO,
    ] {
        if p.is_match(line) {
            return Some(Says::NoneRan);
        }
    }
    let number = |c: &regex::Captures<'_>, i: usize| -> usize {
        c.get(i).map_or(0, |m| m.as_str().parse().unwrap_or(1))
    };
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
        &*AVA,
        &*KARMA,
        &*PROVE,
        &*JEST_JSON,
        &*MOCHA_JSON,
    ] {
        if let Some(c) = p.captures(line) {
            return some(number(&c, 1) > 0);
        }
    }
    // Any of them is.
    for p in [&*CARGO, &*DENO, &*SCALA, &*BEHAVE, &*BUSTED] {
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
        return some(number(&c, 1) + number(&c, 2) > number(&c, 3));
    }
    if let Some(c) = CUCUMBER.captures(line) {
        let how = c.get(2).map(|m| m.as_str());
        return match how {
            Some(how) => some(any(how)),
            None => (number(&c, 1) == 0).then_some(Says::NoneRan),
        };
    }
    let mut suites = SUITE.captures_iter(line).filter_map(|c| {
        let tests: usize = SUITE_TESTS.captures(&c[1])?[1].parse().ok()?;
        let skipped = SUITE_SKIPPED.captures_iter(&c[1]);
        let skipped: usize = skipped.filter_map(|s| s[1].parse::<usize>().ok()).sum();
        Some(tests > skipped)
    });
    if let Some(first) = suites.next() {
        return some(first || suites.any(|ran| ran));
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
