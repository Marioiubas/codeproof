//! Per-test results read from the files a test runner writes: JUnit XML
//! (Gradle, Maven Surefire, pytest `--junitxml`, Jest/Vitest reporters,
//! `dotnet test --logger junit`), CTRF JSON, Visual Studio TRX and RSpec
//! JSON. Any runner that can write one of these yields `observed`
//! evidence, whatever its console output looks like.
//!
//! Only files written by this run count: a file last modified before the
//! test command started is a leftover from an earlier run and is refused,
//! so a stale green report can never stand in for this run's results.
//!
//! ```toml
//! [project]
//! test_command = "gradle test"
//! results = ["build/test-results/test/*.xml"]
//! ```

use crate::model::{LocatedResult, ObservedTests, ResultHints};
use crate::results_xml::{self, Event, attr};
use globset::{Glob, GlobSet, GlobSetBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Largest results file read.
const MAX_RESULTS_BYTES: u64 = 64 * 1024 * 1024;
/// Most files read for one run.
const MAX_RESULTS_FILES: usize = 10_000;

/// What reading the configured results files found.
#[derive(Debug, Default)]
pub struct Imported {
    pub observed: Option<ObservedTests>,
    /// Files that matched but predate the run, or could not be read or
    /// parsed, each with the reason.
    pub refused: Vec<String>,
    /// A file says that a test passed which it does not list
    /// ([`Parsed::says_some_passed`]).
    pub says_some_passed: bool,
}

/// The results files that were there before a run, so that the ones it left
/// alone are not taken for its own.
#[derive(Debug, Default)]
pub struct Before(BTreeMap<String, Stamp>);

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    digest: String,
}

/// Notes the files under `root` that match `patterns`.
pub fn before(root: &Path, patterns: &[String]) -> Before {
    let mut out = BTreeMap::new();
    if let Some(set) = pattern_set(patterns, &mut Vec::new()) {
        for (path, rel) in matching(root, &set).take(MAX_RESULTS_FILES) {
            if let Some(s) = stamp(root, &path) {
                out.insert(rel, s);
            }
        }
    }
    Before(out)
}

fn stamp(root: &Path, path: &Path) -> Option<Stamp> {
    let modified = std::fs::symlink_metadata(path).ok()?.modified().ok();
    let bytes = crate::confined::read_confined(root, path, MAX_RESULTS_BYTES).ok()?;
    Some(Stamp {
        modified,
        digest: crate::accept::evidence::sha256_hex(&bytes),
    })
}

pub(crate) fn pattern_set(patterns: &[String], refused: &mut Vec<String>) -> Option<GlobSet> {
    if patterns.is_empty() {
        return None;
    }
    let mut builder = GlobSetBuilder::new();
    for p in patterns {
        match Glob::new(p.trim_start_matches("./")) {
            Ok(g) => {
                builder.add(g);
            }
            Err(e) => refused.push(format!("{p}: invalid pattern ({e})")),
        }
    }
    builder.build().ok()
}

/// The files under `root` that match, with their relative paths. Results
/// directories are usually ignored by git: they are walked anyway.
fn matching<'a>(root: &'a Path, set: &'a GlobSet) -> impl Iterator<Item = (PathBuf, String)> + 'a {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .git_exclude(false)
        .git_global(false)
        .ignore(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules")))
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(move |e| {
            let rel = e.path().strip_prefix(root).ok()?;
            let rel = rel.to_string_lossy().replace('\\', "/");
            set.is_match(&rel).then(|| (e.into_path(), rel))
        })
}

/// Reads the results files under `root` matching `patterns` that were
/// written at or after `since`.
pub fn import(root: &Path, patterns: &[String], since: SystemTime) -> Imported {
    import_new(root, patterns, since, &Before::default())
}

/// [`import`], leaving out the files that are as they were in `before`: a
/// file written just before the run started has a time within its second.
pub fn import_new(
    root: &Path,
    patterns: &[String],
    since: SystemTime,
    before: &Before,
) -> Imported {
    import_of_copy(root, patterns, since, before, |text| text)
}

/// [`import_new`] of a run in a copy of the project: `in_project` puts the paths
/// of the project in the place of those of the copy, in what says where a test is.
pub(crate) fn import_of_copy(
    root: &Path,
    patterns: &[String],
    since: SystemTime,
    before: &Before,
    in_project: impl Fn(String) -> String,
) -> Imported {
    // The run is over when its results are read: a later timestamp cannot
    // have been written by it.
    let until = SystemTime::now();
    let mut out = Imported::default();
    let Some(set) = pattern_set(patterns, &mut out.refused) else {
        return out;
    };
    let (mut passed, mut failed, mut ignored) = (Vec::new(), Vec::new(), Vec::new());
    let mut located: BTreeMap<LocatedResult, u32> = BTreeMap::new();
    let mut formats = BTreeSet::new();
    let mut hints = ResultHints::default();
    let mut complete = true;
    let mut read = 0usize;
    for (path, rel_s) in matching(root, &set) {
        if read >= MAX_RESULTS_FILES {
            out.refused.push(format!(
                "more than {MAX_RESULTS_FILES} results files; the rest were not read"
            ));
            complete = false;
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            out.refused.push(format!("{rel_s}: unreadable"));
            continue;
        };
        if meta.len() > MAX_RESULTS_BYTES {
            out.refused
                .push(format!("{rel_s}: larger than {MAX_RESULTS_BYTES} bytes"));
            complete = false;
            continue;
        }
        match meta.modified() {
            Ok(m) if is_fresh(m, since) && !is_future(m, until) => {}
            Ok(m) if is_future(m, until) => {
                out.refused.push(format!(
                    "{rel_s}: modified after this run ended (clock skew or a restored file)"
                ));
                continue;
            }
            Ok(_) => {
                out.refused
                    .push(format!("{rel_s}: written before this test run (stale)"));
                continue;
            }
            Err(_) => {
                out.refused
                    .push(format!("{rel_s}: modification time unavailable"));
                continue;
            }
        }
        if let Some(old) = before.0.get(&rel_s)
            && stamp(root, &path).as_ref() == Some(old)
        {
            out.refused
                .push(format!("{rel_s}: this test run did not write it (stale)"));
            continue;
        }
        // The walk never follows links; the read does not either (at any
        // component), takes only a regular file, and is capped: in isolated
        // mode the container wrote this tree (`crate::confined`).
        let text = match crate::confined::read_confined(root, &path, MAX_RESULTS_BYTES)
            .map(String::from_utf8)
        {
            Ok(Ok(text)) => text,
            Ok(Err(_)) => {
                out.refused.push(format!("{rel_s}: not UTF-8 text"));
                continue;
            }
            Err(e) => {
                out.refused.push(format!("{rel_s}: unreadable ({e:#})"));
                continue;
            }
        };
        read += 1;
        let mut parsed = parse(&text);
        for r in parsed.iter_mut().flat_map(|p| &mut p.results) {
            let place = &mut r.place;
            let all = place.suites.iter_mut().chain(&mut place.class);
            for path in all.chain([&mut place.file]) {
                *path = in_project(std::mem::take(path));
            }
        }
        if let Some(p) = &mut parsed
            && let Some((n, last)) = without_old(&mut p.results, since)
        {
            let at = last.strftime("%Y-%m-%d %H:%M");
            if p.results.is_empty() {
                out.refused.push(format!(
                    "{rel_s}: it says that its tests ran at {at}, more than a day before this test run (stale)"
                ));
                continue;
            }
            out.refused.push(format!(
                "{rel_s}: {n} of its results were not read: their suites say that they ran at {at} or before, more than a day before this test run (stale)"
            ));
            complete = false;
        }
        match parsed {
            Some(parsed) => {
                formats.insert(parsed.format);
                hints.flaky_in_files += parsed.flaky;
                out.says_some_passed |= parsed.says_some_passed && parsed.contradiction.is_none();
                if let Some(why) = &parsed.contradiction {
                    out.refused
                        .push(format!("{rel_s}: only its failures were read: {why}"));
                    hints
                        .failed_in_files
                        .extend(parsed.counts_more.then(|| format!("{rel_s} ({why})")));
                    complete = false;
                } else if let Some((listed, total)) = parsed.short {
                    out.refused.push(format!(
                        "{rel_s}: it lists {listed} of the {total} tests it counts"
                    ));
                    complete = false;
                }
                if let Some((listed, counted)) = parsed.hides_skips {
                    out.refused.push(format!(
                        "{rel_s}: a suite counts {counted} skipped test(s) and lists {listed}, so its passes were not read"
                    ));
                    complete = false;
                }
                let both = with_a_skip(&parsed);
                // By class and place in this report.
                let mut first: BTreeMap<(String, Vec<String>, Option<usize>), u32> =
                    BTreeMap::new();
                // By name and place in one run that it reports.
                let mut passes: BTreeMap<(String, Option<usize>), u32> = BTreeMap::new();
                let paths = parsed.results.iter().map(|r| r.place.file.clone());
                let paths: BTreeSet<String> = paths.collect();
                let of_one_run =
                    parsed.of_one_run && parsed.contradiction.is_none() && !paths.contains("");
                if of_one_run {
                    hints.sessions.push(paths.clone());
                }
                for (mut r, both) in parsed.results.into_iter().zip(both) {
                    if !of_one_run {
                        hints.other_paths.insert(r.place.file.clone());
                    }
                    settle(root, &rel_s, &mut r.place);
                    if !paths.contains(&r.place.file) {
                        hints.other_paths.insert(r.place.file.clone());
                    }
                    let around = r.place.class.iter().chain(&r.place.suites);
                    let scripts = around.filter(|n| crate::observed_match::is_js_file(n));
                    hints.other_paths.extend(scripts.cloned());
                    if parsed.contradiction.is_some() && r.outcome != Outcome::Failed {
                        continue;
                    }
                    let (list, outcome) = match r.outcome {
                        Outcome::Passed => (&mut passed, "passed"),
                        Outcome::Failed => (&mut failed, "failed"),
                        Outcome::Ignored => (&mut ignored, "ignored"),
                    };
                    // A pass of the same name beside it is another test (a
                    // row of a data provider): what is tried again is marked.
                    if r.outcome == Outcome::Failed {
                        hints.failed_in_files.push(r.name.clone());
                    }
                    // Every name is listed, but for the results that say
                    // which file they are from.
                    if r.place.file.is_empty() {
                        list.push(r.name.clone());
                    }
                    if outcome == "passed" && crate::observed_match::case_number(&r.name) == Some(1)
                    {
                        let class = r.place.class.iter().cloned().collect();
                        let key = (r.place.file.clone(), class, r.suite);
                        *first.entry(key).or_default() += 1;
                    }
                    let is_placed = r.place != Place::default();
                    let suite = r.suite;
                    let flaky = r.flaky && outcome == "passed";
                    let key = r.located(outcome);
                    if flaky {
                        let of = (key.name.clone(), key.within.clone());
                        hints.flaky.insert(of);
                    }
                    if outcome == "passed" {
                        let at = key.within.first().unwrap_or(&key.file);
                        let of = (format!("{at}::{}", key.name), suite);
                        *passes.entry(of).or_default() += 1;
                    }
                    if let Some(depths) = both {
                        let of = hints.both.entry(key.clone()).or_default();
                        *of = (of.0 + 1, depths);
                    }
                    if is_placed {
                        *located.entry(key).or_default() += 1;
                    }
                }
                for ((of, _), n) in passes.into_iter().filter(|(_, n)| *n > 1) {
                    let most = hints.passes.entry(of).or_default();
                    *most = n.max(*most);
                }
                for ((file, class, _), n) in first {
                    let most = hints.first_cases.entry((file, class)).or_default();
                    *most = n.max(*most);
                }
            }
            None => {
                out.refused
                    .push(format!("{rel_s}: not a recognised results format"));
                complete = false;
            }
        }
    }
    if !formats.is_empty() {
        for list in [&mut passed, &mut failed, &mut ignored] {
            list.sort();
        }
        out.observed = Some(ObservedTests {
            formats: formats.into_iter().map(str::to_string).collect(),
            complete,
            passed,
            failed,
            ignored,
            located: located
                .into_iter()
                .map(|(r, times)| LocatedResult { times, ..r })
                .collect(),
            hints,
        });
    }
    out
}

/// A project below the root writes paths relative to itself. When there is no
/// such file at the root and one beside the results file or above it, that
/// is the one.
fn settle(root: &Path, results: &str, place: &mut Place) {
    let is = |p: &str| root.join(p).is_file();
    // Vitest and Jest may write the file as the class or the suite.
    let script = place
        .class
        .iter()
        .chain(&place.suites)
        .find(|n| crate::observed_match::is_js_file(n))
        .filter(|_| place.file.is_empty());
    // pytest's class name: `tests.test_m.TestA` is in `tests/test_m.py`.
    let mut names: Vec<String> = Vec::new();
    if !place.file.is_empty() {
        names.push(place.file.replace('\\', "/"));
    } else if let Some(file) = script {
        names.push(file.replace('\\', "/"));
    } else if let Some(class) = place.class.as_deref().filter(|c| c.contains('.')) {
        let parts: Vec<&str> = class.split('.').collect();
        if parts.iter().all(|p| !p.is_empty() && !p.contains('/')) {
            names.extend((1..=parts.len()).map(|n| format!("{}.py", parts[..n].join("/"))));
        }
    }
    if names.iter().any(|n| Path::new(n).is_absolute() || is(n)) {
        // Where the report is in a package that has a file of that path too,
        // the command says whose it is, or nothing does: see
        // `crate::observed_match`.
        return;
    }
    // Two modules of a build may each have a class of this name, and each
    // writes its reports below itself.
    let class = place.class.clone().filter(|_| place.file.is_empty());
    let class = class.as_deref().and_then(jvm_class);
    let mut dir = results;
    while let Some((above, _)) = dir.rsplit_once('/') {
        dir = above;
        if let Some(n) = names.iter().find(|n| is(&format!("{dir}/{n}"))) {
            place.file = format!("{dir}/{n}");
            return;
        }
        if let Some(file) = class
            .as_ref()
            .and_then(|(package, class)| jvm_source(root, dir, results, package, class))
        {
            place.file = file;
            return;
        }
    }
    // The root's own build writes below `build` or `target`.
    if results.starts_with("build/") || results.starts_with("target/") {
        let own = class.and_then(|(package, class)| jvm_source(root, "", results, &package, class));
        if let Some(file) = own {
            place.file = file;
        }
    }
}

/// `com.shop.PayTest$Refunds` as `com/shop` and `PayTest`.
fn jvm_class(name: &str) -> Option<(String, &str)> {
    let name = name.split('$').next().unwrap_or(name);
    let ident = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '_');
    if !name.split('.').all(ident) {
        return None;
    }
    let (package, class) = name.rsplit_once('.').unwrap_or(("", name));
    Some((package.replace('.', "/"), class))
}

/// The source of a class in the module at `dir`, where Maven and Gradle
/// look for it: `src/test/java/com/shop/PayTest.java`. When several source
/// sets have one, the directory of the `results` may tell which of them ran;
/// the file is empty when it does not.
fn jvm_source(root: &Path, dir: &str, results: &str, package: &str, class: &str) -> Option<String> {
    let sets = std::fs::read_dir(root.join(dir).join("src")).ok()?;
    let sets = sets
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok());
    let mut found: Vec<(String, String)> = Vec::new();
    let above = if dir.is_empty() { "" } else { "/" };
    for set in sets {
        for (lang, ext) in [("java", "java"), ("kotlin", "kt"), ("java", "kt")] {
            let sep = if package.is_empty() { "" } else { "/" };
            let file = format!("{dir}{above}src/{set}/{lang}/{package}{sep}{class}.{ext}");
            if root.join(&file).is_file() {
                found.push((set.clone(), file));
            }
        }
    }
    if let [(_, file)] = &found[..] {
        return Some(file.clone());
    }
    // `test-results/integrationTest`, `surefire-reports`, Android's
    // `test-results/testDebugUnitTest`.
    let ran = |set: &str| {
        results.split('/').any(|p| {
            p == set
                || (set == "test"
                    && (p == "surefire-reports"
                        || (p.starts_with("test") && p.ends_with("UnitTest"))))
        })
    };
    let mut of: Vec<String> = Vec::new();
    of.extend(found.iter().filter(|(s, _)| ran(s)).map(|(_, f)| f.clone()));
    match (found.len(), of.len()) {
        (0, _) => None,
        (_, 1) => of.pop(),
        _ => Some(String::new()),
    }
}

/// True for the formats this module reads (as opposed to runner output).
pub fn is_file_format(format: &str) -> bool {
    matches!(format, "junit-xml" | "ctrf" | "trx" | "rspec-json")
}

/// Modified more than a second after `until`.
fn is_future(modified: SystemTime, until: SystemTime) -> bool {
    modified
        .duration_since(until)
        .is_ok_and(|d| d > std::time::Duration::from_secs(1))
}

/// How far a file's time can lie behind the clock that gave the start: the
/// system stamps files with the time of its last tick, which is up to 10 ms
/// old on Linux and up to 16 ms on Windows.
const TICK: std::time::Duration = std::time::Duration::from_millis(20);

/// Written at or after `since`, to the second: file systems with coarse
/// timestamps round down, so the start is compared at the same precision,
/// less a [`TICK`]. Without it a file written right after a full second
/// began could count as written in the second before the run.
fn is_fresh(modified: SystemTime, since: SystemTime) -> bool {
    let since = since.checked_sub(TICK).unwrap_or(since);
    let secs = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    secs(modified) >= secs(since)
}

/// Combines runner-output observations with imported ones.
pub fn merge(a: Option<ObservedTests>, b: Option<ObservedTests>) -> Option<ObservedTests> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => {
            // Both report the same run: what each says is not added up.
            let join = |x: Vec<String>, y: Vec<String>| -> Vec<String> {
                let count = |v: Vec<String>| {
                    let mut m: BTreeMap<String, usize> = BTreeMap::new();
                    for s in v {
                        *m.entry(s).or_default() += 1;
                    }
                    m
                };
                let mut all = count(x);
                for (s, n) in count(y) {
                    let have = all.entry(s).or_default();
                    *have = n.max(*have);
                }
                all.into_iter()
                    .flat_map(|(s, n)| std::iter::repeat_n(s, n))
                    .collect()
            };
            let mut located: BTreeMap<LocatedResult, u32> = BTreeMap::new();
            for r in a.located.into_iter().chain(b.located) {
                let times = r.times;
                let have = located.entry(LocatedResult { times: 1, ..r }).or_default();
                *have = times.max(*have);
            }
            let mut hints = a.hints;
            hints.without_suites |= b.hints.without_suites;
            hints.moved_ids |= b.hints.moved_ids;
            hints.unplaced_ids |= b.hints.unplaced_ids;
            hints.rootdirs.extend(b.hints.rootdirs);
            hints.sessions.extend(b.hints.sessions);
            hints.flaky.extend(b.hints.flaky);
            hints.other_paths.extend(b.hints.other_paths);
            hints.passed_again.extend(b.hints.passed_again);
            hints.failed_in_files.extend(b.hints.failed_in_files);
            hints.flaky_in_files += b.hints.flaky_in_files;
            for (key, (n, depths)) in b.hints.both {
                let most = hints.both.entry(key).or_default();
                // Without depths the doubt is one of its own, and stays.
                let is_sure = most.0 > 0 && most.1.is_empty();
                *most = (n.max(most.0), if is_sure { Vec::new() } else { depths });
            }
            for (key, n) in b.hints.passes {
                let most = hints.passes.entry(key).or_default();
                *most = n.max(*most);
            }
            for (key, n) in b.hints.first_cases {
                let most = hints.first_cases.entry(key).or_default();
                *most = n.max(*most);
            }
            Some(ObservedTests {
                formats: join(a.formats, b.formats),
                // Either source alone lists every test it saw.
                complete: a.complete || b.complete,
                passed: join(a.passed, b.passed),
                failed: join(a.failed, b.failed),
                ignored: join(a.ignored, b.ignored),
                located: located
                    .into_iter()
                    .map(|(r, times)| LocatedResult { times, ..r })
                    .collect(),
                hints,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// One result as a file gives it.
struct Reported {
    name: String,
    outcome: Outcome,
    place: Place,
    /// Which of the file's suites it is in: a merged file has those of
    /// several runs one after the other. `None` when it is in none.
    suite: Option<usize>,
    /// What the report calls it, where `name` is that of its method: each row
    /// of a TRX file has a name of its own.
    shown: Option<String>,
    /// It failed first, and passed when it ran again.
    flaky: bool,
    /// When its suite ran, by the report's own word.
    ran_at: Option<jiff::Timestamp>,
}

impl Reported {
    fn located(self, outcome: &str) -> LocatedResult {
        LocatedResult {
            name: self.name,
            file: self.place.file,
            within: self.place.class.into_iter().collect(),
            suites: self.place.suites,
            line: self.place.line,
            outcome: outcome.to_string(),
            times: 1,
        }
    }
}

/// Which of a report's results have a name that was skipped and passed in one
/// suite. A suite element is one run of that suite: two tasks that run a class
/// write two, in one file or in two. Other formats have one run in a file, and
/// so does node, whose suites of one title are two files' that it does not name.
fn with_a_skip(p: &Parsed) -> Vec<Option<Vec<usize>>> {
    let both = crate::observed_match::both(p.results.iter().map(|r| {
        let nth = r.suite.filter(|_| !p.by_node).unwrap_or(0);
        // A method has its rows, which are told apart by what they are called.
        let method = r.shown.as_ref().map(|_| r.name.as_str());
        crate::observed_match::InRun {
            at: (nth, &r.place, method),
            name: r.shown.as_deref().unwrap_or(&r.name),
            passed: r.outcome == Outcome::Passed,
            skipped: r.outcome == Outcome::Ignored,
        }
    }));
    // Node lists a suite that was skipped like a test, without those in it.
    let path = |r: &Reported| [&r.place.suites[..], std::slice::from_ref(&r.name)].concat();
    let skipped = p.results.iter().filter(|r| r.outcome == Outcome::Ignored);
    let whole = skipped.filter(|_| p.by_node);
    let whole = whole.map(|r| (r.place.file.clone(), path(r))).collect();
    let of = p.results.iter().zip(both);
    let of = of.map(|(r, both)| {
        (
            r.outcome == Outcome::Passed,
            r.place.file.as_str(),
            path(r),
            both,
        )
    });
    crate::observed_match::in_doubt(of.collect(), &whole)
}

/// Where the format says that a test is.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
struct Place {
    file: String,
    class: Option<String>,
    suites: Vec<String>,
    line: Option<usize>,
}

type Results = Vec<Reported>;

/// What one results file says.
struct Parsed {
    format: &'static str,
    results: Results,
    /// Why the file's passes are not believed: it is damaged, or it says
    /// elsewhere that something failed. Only its failures then count.
    contradiction: Option<String>,
    /// It says so of a failure, and is not only damaged.
    counts_more: bool,
    /// How many failures it marks as made good by another try.
    flaky: usize,
    /// How many tests it lists and how many it counts, when it counts more.
    short: Option<(u64, u64)>,
    /// How many skips a suite lists and how many it counts, when it counts
    /// more: which of its tests did not run is not known, and none that it
    /// lists as passed is among the results.
    hides_skips: Option<(u64, u64)>,
    /// Node.js writes a test that has subtests as a suite and lists only the
    /// subtests. When all of those were skipped, only its own sum at the end,
    /// `<!-- pass 1 -->`, says that the test itself ran.
    says_some_passed: bool,
    /// Node wrote it: how long the run took is a comment at its end.
    by_node: bool,
    /// One run of one runner wrote it as a whole: see [`OneRun`].
    of_one_run: bool,
}

impl Parsed {
    /// `failed` and `total` are the file's own counts; `listed_failed` is
    /// how many failures its list holds.
    fn new(
        format: &'static str,
        results: Results,
        listed: u64,
        listed_failed: u64,
        failed: u64,
        total: u64,
    ) -> Self {
        Parsed {
            format,
            results,
            contradiction: (failed > listed_failed)
                .then(|| format!("it counts {failed} failure(s) and lists {listed_failed}")),
            counts_more: failed > listed_failed,
            flaky: 0,
            short: (total > listed).then_some((listed, total)),
            hides_skips: None,
            says_some_passed: false,
            by_node: false,
            of_one_run: false,
        }
    }
}

/// The JUnit reports in what a run printed (`--test-reporter=junit`): those
/// that node wrote, and those of others.
pub(crate) fn on_console(text: &str) -> [Option<ObservedTests>; 2] {
    let mut all = [None, None];
    let mut rest = text;
    while let Some(from) = rest.find("<testsuite") {
        let several = rest[from..].starts_with("<testsuites");
        let end = if several {
            rest[from..].find("</testsuites>").map(|i| i + 13)
        } else {
            rest[from..].rfind("</testsuite>").map(|i| i + 12)
        };
        // One that is cut off still says what it lists.
        let end = end.map_or(rest.len(), |i| from + i);
        let p = parse_junit(&rest[from..end]);
        rest = &rest[end..];
        let out: &mut Option<ObservedTests> = &mut all[usize::from(!p.by_node)];
        let out = out.get_or_insert_with(|| ObservedTests {
            formats: vec![p.format.to_string()],
            complete: true,
            passed: Vec::new(),
            failed: Vec::new(),
            ignored: Vec::new(),
            located: Vec::new(),
            hints: ResultHints::default(),
        });
        out.complete &= p.contradiction.is_none() && p.short.is_none() && p.hides_skips.is_none();
        let both = with_a_skip(&p);
        for (r, both) in p.results.into_iter().zip(both) {
            let (list, outcome) = match r.outcome {
                Outcome::Passed => (&mut out.passed, "passed"),
                Outcome::Failed => (&mut out.failed, "failed"),
                Outcome::Ignored => (&mut out.ignored, "ignored"),
            };
            if r.place.file.is_empty() {
                list.push(r.name.clone());
            }
            let is_placed = r.place != Place::default();
            let key = r.located(outcome);
            if let Some(depths) = both {
                let of = out.hints.both.entry(key.clone()).or_default();
                *of = (of.0 + 1, depths);
            }
            if is_placed {
                out.located.push(key);
            }
        }
    }
    all
}

/// Recognises the format by content and reads it.
fn parse(text: &str) -> Option<Parsed> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(t).ok()?;
        if let Some(tests) = v.pointer("/results/tests").and_then(|x| x.as_array()) {
            let count = |k: &str| v.pointer("/results/summary").map_or(0, |s| number(s, k));
            let mut p = json_results(
                "ctrf",
                tests,
                ("name", "filePath"),
                count("failed"),
                count("tests"),
            );
            let start = v.pointer("/results/summary/start");
            let start = start.and_then(|n| since_1970(n.as_f64()?));
            let start = start.filter(is_a_time);
            p.results.iter_mut().for_each(|r| r.ran_at = start);
            return Some(p);
        }
        if let Some(ex) = v.get("examples").and_then(|x| x.as_array()) {
            let count = |k: &str| v.get("summary").map_or(0, |s| number(s, k));
            let mut p = json_results(
                "rspec-json",
                ex,
                ("description", "file_path"),
                count("failure_count"),
                count("example_count"),
            );
            // A file that could not be loaded: its examples are missing.
            let outside = count("errors_outside_of_examples_count");
            if outside > 0 {
                p.contradiction = Some(format!("{outside} error(s) occurred outside its examples"));
                p.counts_more = true;
            }
            return Some(p);
        }
        return None;
    }
    if t.contains("<UnitTestResult") || t.contains("<TestRun") {
        return Some(parse_trx(t));
    }
    if t.contains("<testcase") || t.contains("<testsuite") {
        return Some(parse_junit(t));
    }
    None
}

fn number(v: &serde_json::Value, key: &str) -> u64 {
    v.get(key).and_then(|n| n.as_u64()).unwrap_or(0)
}

/// CTRF and RSpec: a list of objects with a name, a status and a file.
fn json_results(
    format: &'static str,
    list: &[serde_json::Value],
    (name_key, file_key): (&str, &str),
    failed: u64,
    total: u64,
) -> Parsed {
    let text =
        |t: &serde_json::Value, k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let mut results = Vec::new();
    let mut listed_failed = 0;
    for t in list {
        let outcome = match t.get("status").and_then(|s| s.as_str()) {
            Some("passed") => Outcome::Passed,
            Some("failed") => {
                listed_failed += 1;
                Outcome::Failed
            }
            Some(_) => Outcome::Ignored,
            None => continue,
        };
        let name = text(t, name_key).unwrap_or_default().trim().to_string();
        if !name.is_empty() {
            // CTRF: a string or a list.
            let suites = match t.get("suite") {
                Some(serde_json::Value::String(s)) => {
                    s.split(" > ").map(|p| p.trim().to_string()).collect()
                }
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .filter_map(|p| p.as_str().map(|p| p.trim().to_string()))
                    .collect(),
                _ => Vec::new(),
            };
            let line = t.get("line_number").and_then(|n| n.as_u64());
            results.push(Reported {
                name,
                outcome,
                place: Place {
                    file: text(t, file_key).unwrap_or_default().trim().to_string(),
                    class: None,
                    suites: suites
                        .into_iter()
                        .filter(|s: &String| !s.is_empty())
                        .collect(),
                    line: line.map(|n| n as usize),
                },
                suite: Some(0),
                shown: None,
                flaky: false,
                ran_at: None,
            });
        }
    }
    let listed = list.len() as u64;
    Parsed::new(format, results, listed, listed_failed, failed, total)
}

/// When a report says that something ran. Without a zone it is the time of a
/// place that is not known, less than a day from here. What is no time says
/// nothing.
fn time_of(text: &str) -> Option<jiff::Timestamp> {
    let text = text.trim();
    let local = || {
        let time = text.parse::<jiff::civil::DateTime>().ok()?;
        Some(time.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp())
    };
    text.parse()
        .ok()
        .or_else(local)
        .or_else(|| jiff::fmt::rfc2822::parse(text).ok().map(|t| t.timestamp()))
        // As JavaScript writes a `Date`: `Sun Dec 27 2026 10:00:00 GMT+0000 (UTC)`.
        .or_else(|| {
            let date = text.split(" (").next()?;
            jiff::Timestamp::strptime("%a %b %d %Y %H:%M:%S GMT%z", date).ok()
        })
        .or_else(|| since_1970(text.parse().ok()?))
        .filter(is_a_time)
}

/// A time in milliseconds, or, if that is of 1970, in seconds.
fn since_1970(n: f64) -> Option<jiff::Timestamp> {
    let of = |ms: f64| jiff::Timestamp::from_millisecond(ms as i64).ok();
    of(n).filter(is_a_time).or_else(|| of(n * 1000.0))
}

/// `1970-01-01T00:00:00` stands where a time was left out.
fn is_a_time(at: &jiff::Timestamp) -> bool {
    at.as_second() > 946_684_800
}

/// How long before the run a suite can say that it ran: a day for the zone
/// that it leaves out.
const DAY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Takes out the results of suites that ran more than a day before `since`:
/// such a report was copied, touched or checked out, and is of another run.
/// How many these were, and when the last of them ran.
fn without_old(results: &mut Results, since: SystemTime) -> Option<(usize, jiff::Timestamp)> {
    let limit = jiff::Timestamp::try_from(since.checked_sub(DAY)?).ok()?;
    let of_old = |r: &Reported| r.ran_at.filter(|at| *at < limit);
    let last = results.iter().filter_map(of_old).max()?;
    let before = results.len();
    results.retain(|r| of_old(r).is_none());
    Some((before - results.len(), last))
}

fn count_attr(tag: &str, name: &str) -> u64 {
    attr(tag, name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// `<UnitTestResult testName="Ns.Class.Method(1)" outcome="Passed">`.
fn parse_trx(text: &str) -> Parsed {
    let mut results = Vec::new();
    let (mut listed, mut listed_failed, mut failed, mut total) = (0, 0, 0, 0);
    let (mut summary, mut ran_at) = (None, None);
    // A test's own class and method, when its name is one for display.
    let mut unit: Option<(String, String)> = None;
    let mut methods: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut listed_as: Vec<(String, String, Outcome)> = Vec::new();
    let read = results_xml::read(text, &mut |e| match e {
        Event::Open("UnitTestResult", tag) => {
            listed += 1;
            let outcome = match attr(tag, "outcome").as_deref() {
                Some("Passed") | Some("Warning") => Outcome::Passed,
                Some("Failed") | Some("Error") | Some("Timeout") | Some("Aborted") => {
                    listed_failed += 1;
                    Outcome::Failed
                }
                // `PassedButRunAborted` among them: that run has no result.
                _ => Outcome::Ignored,
            };
            let full = attr(tag, "testName").unwrap_or_default();
            if !full.trim().is_empty() {
                let id = attr(tag, "testId").unwrap_or_default();
                listed_as.push((id, full.trim().to_string(), outcome));
            }
        }
        Event::Open("UnitTest", tag) => {
            unit = Some((
                attr(tag, "id").unwrap_or_default(),
                attr(tag, "name").unwrap_or_default().trim().to_string(),
            ));
        }
        Event::Open("TestMethod", tag) => {
            if let (Some((id, name)), Some(class), Some(method)) =
                (unit.take(), attr(tag, "className"), attr(tag, "name"))
            {
                // `Shop.PayTests, Shop.Tests, Version=…`.
                let class = class.split(',').next().unwrap_or_default().trim();
                let method = (class.to_string(), method.trim().to_string());
                for key in [id, name] {
                    if !key.is_empty() {
                        methods.insert(key, method.clone());
                    }
                }
            }
        }
        Event::Open("Counters", tag) => {
            total = count_attr(tag, "total");
            failed = ["failed", "error", "timeout", "aborted"]
                .iter()
                .map(|k| count_attr(tag, k))
                .fold(0, u64::saturating_add);
        }
        Event::Open("Times", tag) => ran_at = attr(tag, "start").and_then(|t| time_of(&t)),
        Event::Open("ResultSummary", tag) => summary = attr(tag, "outcome"),
        _ => {}
    });
    // One method with several results has cases, whatever they are called.
    let mut listed_of: BTreeMap<&(String, String), usize> = BTreeMap::new();
    for (id, full, _) in &listed_as {
        if let Some(of) = methods.get(id).or_else(|| methods.get(full)) {
            *listed_of.entry(of).or_default() += 1;
        }
    }
    for (id, full, outcome) in &listed_as {
        let of = methods.get(id).or_else(|| methods.get(full));
        let several = of.is_some_and(|of| listed_of[of] > 1);
        let (class, name) = match of {
            // NUnit's method name holds the arguments of a case.
            Some((class, method)) => {
                // xUnit and MSTest put them behind that of the method.
                let case = full
                    .find('(')
                    .filter(|_| !method.contains('('))
                    .and_then(|at| {
                        let before = full[..at].trim_end().strip_suffix(method.as_str())?;
                        let before = before.trim_end_matches('.');
                        let known = before.is_empty() || before == class;
                        known.then(|| format!("{method}{}", &full[at..]))
                    });
                let named = || match several && !method.contains('(') {
                    true => format!("{method}({full})"),
                    false => method.clone(),
                };
                (Some(class.clone()), case.unwrap_or_else(named))
            }
            None => {
                let end = full.find('(').unwrap_or(full.len());
                match full[..end].rfind('.') {
                    Some(i) if !full[..end].contains(' ') => {
                        (Some(full[..i].to_string()), full[i + 1..end].to_string())
                    }
                    _ => (None, full.clone()),
                }
            }
        };
        results.push(Reported {
            name,
            outcome: *outcome,
            place: Place {
                class: class.filter(|c| !c.is_empty()),
                ..Place::default()
            },
            suite: Some(0),
            shown: Some(full.clone()),
            flaky: false,
            ran_at,
        });
    }
    let mut p = Parsed::new("trx", results, listed, listed_failed, failed, total);
    if let Some(s) = summary
        && matches!(s.as_str(), "Failed" | "Error" | "Timeout" | "Aborted")
        && listed_failed == 0
    {
        p.contradiction = Some(format!("the run ended as `{s}` and no test failed"));
        p.counts_more = true;
    }
    if let Err(e) = read {
        p.contradiction = Some(e);
    }
    p
}

/// The name of a test or a suite. node's reporter escapes a double quote in
/// it twice, before Node 24.
fn title_of(tag: &str, by_node: bool) -> String {
    let name = attr(tag, "name").unwrap_or_default();
    let name = name.trim();
    if by_node {
        name.replace("&quot;", "\"")
    } else {
        name.to_string()
    }
}

/// The attributes of the suite that pytest writes, in their order.
const PYTEST_SUITE: &str = "name errors failures skipped tests time timestamp hostname";

/// Whether one run of a runner wrote a JUnit report as a whole.
///
/// Reports can be merged, and then the paths in one start in several
/// directories. The writers known here give the elements the same attributes
/// in the same order each time, count what they list, and have each test file
/// in one place. What merges reports writes a root of its own, or none of its
/// counts fits. A report of any other writer is not certain.
#[derive(Default)]
struct OneRun {
    root: Vec<String>,
    /// What the root counts, and what each suite does.
    total: u64,
    suites: Vec<Listed>,
    /// Something is not as any of these writers has it.
    other: bool,
}

/// A suite in [`OneRun`].
#[derive(Default)]
struct Listed {
    name: String,
    keys: Vec<String>,
    file: Option<String>,
    total: u64,
    cases: Vec<(Vec<String>, String, String, String)>,
}

impl OneRun {
    fn open(&mut self, depth: usize, name: &str, tag: &str) {
        let of = |key: &str| attr(tag, key).unwrap_or_default();
        match (depth, name) {
            (0, "testsuites") if self.suites.is_empty() && self.root.is_empty() => {
                self.root = keys(tag);
                self.total = count_attr(tag, "tests");
            }
            (1, "testsuite") => self.suites.push(Listed {
                name: of("name"),
                keys: keys(tag),
                file: attr(tag, "file"),
                total: count_attr(tag, "tests"),
                cases: Vec::new(),
            }),
            (2, "testcase") if !self.suites.is_empty() => {
                let case = (keys(tag), of("file"), of("classname"), of("name"));
                self.suites.last_mut().unwrap().cases.push(case);
            }
            (_, "testsuites" | "testsuite" | "testcase") => self.other = true,
            _ => {}
        }
    }

    fn is_sure(&self) -> bool {
        let listed: usize = self.suites.iter().map(|s| s.cases.len()).sum();
        let is = |keys: &[String], want: &str| keys.iter().eq(want.split(' '));
        let counted = self.suites.iter().all(|s| s.total == s.cases.len() as u64);
        let each = |keys: &str, case: &str| {
            let is_case = |c: &(Vec<String>, String, String, String)| is(&c.0, case);
            let mut all = self.suites.iter();
            all.all(|s| is(&s.keys, keys) && s.cases.iter().all(is_case))
        };
        if self.other || !counted || listed == 0 {
            return false;
        }
        // pytest, `junit_family=xunit1`: one suite, and no test twice.
        if let ([suite], [] | [_]) = (&self.suites[..], &self.root[..]) {
            let mut seen = BTreeSet::new();
            return self.root.iter().all(|k| k == "name")
                && each(PYTEST_SUITE, "classname name file line time")
                && suite.cases.iter().all(|c| seen.insert((&c.1, &c.2, &c.3)));
        }
        if self.total != listed as u64 {
            return false;
        }
        // jest-junit: one suite for each file.
        if is(&self.root, "name tests failures errors time") {
            let mut seen = BTreeSet::new();
            return each(
                "name errors failures skipped timestamp time tests",
                "classname name time file",
            ) && self.suites.iter().all(|s| {
                let mut files = s.cases.iter().map(|c| &c.1);
                files
                    .next()
                    .is_none_or(|first| files.all(|f| f == first) && seen.insert(first))
            });
        }
        // mocha-junit-reporter: the suites of a file one after another, below
        // one for all of them.
        let is_mocha = is(&self.root, "name time tests failures")
            || is(&self.root, "name time tests failures skipped");
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut last = "";
        is_mocha
            && self.suites[0].file.is_none()
            && self.suites.iter().enumerate().all(|(i, s)| {
                let left = s
                    .keys
                    .iter()
                    .filter(|k| !["file", "skipped"].contains(&&***k));
                let file = s.file.as_deref().unwrap_or(last);
                let goes_on = file == last || seen.insert(file);
                last = file;
                left.eq("name timestamp tests time failures".split(' '))
                    && s.cases.iter().all(|c| is(&c.0, "name time classname"))
                    && goes_on
                    && (i == 0 || s.file.is_some() || s.name != self.suites[0].name)
            })
    }
}

/// The names of a tag's attributes, in their order.
fn keys(tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = tag;
    while let Some((key, value)) = rest.split_once('=') {
        let value = value.trim_start();
        let Some(quote) = value.chars().next().filter(|q| matches!(q, '"' | '\'')) else {
            break;
        };
        out.push(key.trim().to_string());
        rest = value[1..].split_once(quote).map_or("", |(_, rest)| rest);
    }
    out
}

/// `<testcase name="adds()" classname="CalcTest">` with a `<failure>`,
/// `<error>` or `<skipped>` child, or none (passed). A suite's own counts
/// and errors must agree with the cases below it.
fn parse_junit(text: &str) -> Parsed {
    struct Suite {
        /// Not of `<testsuites>`, which holds the suites.
        nth: Option<usize>,
        name: String,
        by_node: bool,
        file: Option<String>,
        failed: u64,
        total: u64,
        skipped: u64,
        skips_before: u64,
        results_before: usize,
        cases_before: u64,
        failures_before: u64,
        by_pytest: bool,
        /// How many of its cases did not fail.
        stand: u64,
        ran_at: Option<jiff::Timestamp>,
    }
    struct Case {
        name: String,
        place: Place,
        outcome: Outcome,
        failures: u64,
        /// Marked as still to be done: that it fails is expected.
        todo: bool,
        /// Has the attribute that only node writes to a test that failed.
        by_node: bool,
        /// It failed when it was tried again. The last result stands beside.
        failed_again: bool,
        flaky: bool,
        /// How many times it is marked as skipped.
        skips: u64,
        ran_at: Option<jiff::Timestamp>,
    }
    let mut results = Vec::new();
    let mut suites: Vec<Suite> = Vec::new();
    let mut case: Option<Case> = None;
    let mut path: Vec<&str> = Vec::new();
    let (mut cases, mut failures, mut skips) = (0u64, 0u64, 0u64);
    let mut hides_skips = None;
    let mut flaky = 0;
    let mut block = 0;
    let mut contradiction = None;
    let mut only_planned = None;
    let mut short = None;
    let mut says_some_passed = false;
    let mut by_node = false;
    let mut one_run = OneRun::default();
    let read = results_xml::read(text, &mut |e| match e {
        Event::Comment(says) => {
            let passed = says.trim().strip_prefix("pass ");
            let at_the_end = path.as_slice() == ["testsuites"];
            says_some_passed |=
                at_the_end && passed.is_some_and(|n| n.parse().is_ok_and(|n: u64| n > 0));
            by_node |= at_the_end && says.trim().starts_with("duration_ms ");
        }
        Event::Open(name, tag) => {
            one_run.open(path.len(), name, tag);
            let parent = path.last().copied();
            path.push(name);
            match name {
                "testsuite" | "testsuites" => {
                    block += 1;
                    let by_node = attr(tag, "disabled").is_some();
                    suites.push(Suite {
                        nth: (name == "testsuite").then_some(block),
                        name: title_of(tag, by_node),
                        by_node,
                        file: attr(tag, "file"),
                        failed: count_attr(tag, "failures")
                            .saturating_add(count_attr(tag, "errors")),
                        total: count_attr(tag, "tests"),
                        skipped: count_attr(tag, "skipped").max(count_attr(tag, "disabled")),
                        skips_before: skips,
                        results_before: results.len(),
                        cases_before: cases,
                        failures_before: failures,
                        by_pytest: keys(tag).iter().eq(PYTEST_SUITE.split(' ')),
                        stand: 0,
                        ran_at: attr(tag, "timestamp").and_then(|t| time_of(&t)),
                    });
                }
                "testcase" if case.is_none() => {
                    cases += 1;
                    // bazel and absl write both: `run` and `skipped`.
                    let said = ["status", "result"]
                        .iter()
                        .filter_map(|k| attr(tag, k))
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect::<Vec<_>>();
                    let is = |words: &[&str]| said.iter().any(|s| words.contains(&s.as_str()));
                    let ran = |s: &String| {
                        matches!(
                            s.as_str(),
                            "" | "run"
                                | "ran"
                                | "completed"
                                | "complete"
                                | "executed"
                                | "passed"
                                | "pass"
                                | "success"
                                | "successful"
                                | "succeeded"
                                | "ok"
                        )
                    };
                    let outcome = if is(&[
                        "failed",
                        "failure",
                        "fail",
                        "error",
                        "errored",
                        "broken",
                        "timeout",
                        "timedout",
                        "timed_out",
                        "aborted",
                        "crashed",
                    ]) {
                        Outcome::Failed
                    } else if said.iter().all(ran) {
                        Outcome::Passed
                    } else {
                        // `skipped`, `notrun` (GoogleTest: disabled), and any
                        // word that does not say it passed.
                        Outcome::Ignored
                    };
                    let mut class = attr(tag, "classname")
                        .map(|c| c.trim().to_string())
                        .filter(|c| !c.is_empty());
                    // Node 24 names the file, and in the class the suites
                    // around the test, which was `test` before.
                    let file = attr(tag, "file");
                    if said.is_empty() && file.is_some() && suites.last().is_some_and(|s| s.by_node)
                    {
                        let around = suites.iter().map(|s| s.name.as_str());
                        let around: Vec<&str> = around.filter(|s| !s.is_empty()).collect();
                        if class.as_deref() == Some(around.join(".").as_str()) {
                            class = Some("test".to_string());
                        }
                    }
                    let near = suites.last().and_then(|s| s.file.clone());
                    case = Some(Case {
                        name: title_of(tag, file.is_none() && class.as_deref() == Some("test")),
                        place: Place {
                            file: file.or(near).unwrap_or_default().trim().to_string(),
                            suites: suites
                                .iter()
                                .map(|s| s.name.clone())
                                .filter(|s| !s.is_empty() && Some(s) != class.as_ref())
                                .collect(),
                            class,
                            line: None,
                        },
                        outcome,
                        failures: 0,
                        by_node: attr(tag, "failure").is_some(),
                        todo: false,
                        failed_again: false,
                        flaky: false,
                        skips: 0,
                        ran_at: attr(tag, "timestamp").and_then(|t| time_of(&t)),
                    });
                }
                "failure" | "error" if parent == Some("testcase") => {
                    if let Some(c) = &mut case {
                        c.outcome = Outcome::Failed;
                        c.failures += 1;
                    }
                }
                "flakyFailure" | "flakyError" if parent == Some("testcase") => {
                    flaky += 1;
                    case.iter_mut().for_each(|c| c.flaky = true);
                }
                "rerunFailure" | "rerunError" if parent == Some("testcase") => {
                    case.iter_mut().for_each(|c| c.failed_again = true);
                }
                "failure" | "error" if matches!(parent, Some("testsuite" | "testsuites")) => {
                    contradiction = Some("a suite reports an error outside its tests".to_string());
                }
                "skipped" if parent == Some("testcase") => {
                    if let Some(c) = &mut case {
                        c.skips += 1;
                        // Node counts a test that fails after its `skip()`
                        // as skipped.
                        c.todo |= attr(tag, "type").is_some_and(|t| t.eq_ignore_ascii_case("todo"))
                            || c.by_node;
                        if c.outcome == Outcome::Passed {
                            c.outcome = Outcome::Ignored;
                        }
                    }
                }
                _ => {}
            }
        }
        Event::Close(name) => {
            path.pop();
            match name {
                "testcase" if !path.contains(&"testcase") => {
                    let Some(c) = case.take() else { return };
                    if c.failed_again && c.outcome == Outcome::Passed {
                        contradiction = Some(format!(
                            "`{}` failed when it was run again, and has no last result",
                            c.name
                        ));
                    }
                    if c.outcome == Outcome::Failed {
                        failures += c.failures.max(1);
                    }
                    let outcome = if c.todo { Outcome::Ignored } else { c.outcome };
                    if let Some(s) = suites.last_mut().filter(|_| outcome != Outcome::Failed) {
                        s.stand += 1;
                    }
                    skips += c.skips.max(u64::from(outcome == Outcome::Ignored));
                    if !c.name.is_empty() {
                        results.push(Reported {
                            name: c.name,
                            outcome,
                            place: c.place,
                            suite: suites.iter().rev().find_map(|s| s.nth),
                            shown: None,
                            flaky: c.flaky,
                            ran_at: c
                                .ran_at
                                .or_else(|| suites.iter().rev().find_map(|s| s.ran_at)),
                        });
                    }
                }
                "testsuite" | "testsuites" => {
                    let Some(s) = suites.pop() else { return };
                    let (listed, failed) = (cases - s.cases_before, failures - s.failures_before);
                    if s.failed > failed {
                        contradiction = Some(format!(
                            "it counts {} failure(s) and lists {failed}",
                            s.failed
                        ));
                    }
                    // pytest counts a test when it is called, skipped or
                    // fails, and lists each that it set up (`--setup-only`,
                    // also from a `conftest.py`). Only of pytest: Surefire
                    // 3.5.4 writes `tests="0"` over the tests of a class
                    // with `@Nested` ones, which ran.
                    if s.by_pytest && s.stand > s.total {
                        only_planned = Some(format!(
                            "it lists {} test(s) that did not fail and counts {}: pytest set the others up and did not call them",
                            s.stand, s.total
                        ));
                    }
                    if s.total > listed {
                        short = Some((listed, s.total));
                    }
                    // Beside those that it does not list at all.
                    let (listed, unlisted) = (skips - s.skips_before, s.total.max(listed) - listed);
                    if s.skipped > listed.saturating_add(unlisted) {
                        hides_skips = Some((listed, s.skipped));
                        let of_suite = results.split_off(s.results_before);
                        let did_not_pass = |r: &Reported| r.outcome != Outcome::Passed;
                        results.extend(of_suite.into_iter().filter(did_not_pass));
                    }
                }
                _ => {}
            }
        }
    });
    Parsed {
        by_node,
        of_one_run: one_run.is_sure(),
        format: "junit-xml",
        results,
        counts_more: contradiction.is_some(),
        flaky,
        contradiction: read.err().or(contradiction).or(only_planned),
        short,
        hides_skips,
        says_some_passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observed::Observation;

    #[test]
    fn a_file_stamped_with_the_tick_before_a_full_second_is_fresh() {
        let at = |ms| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms);
        // The run started at 44.001; its file carries the tick at 43.998.
        assert!(is_fresh(at(43_998), at(44_001)));
        // A file system that keeps whole seconds.
        assert!(is_fresh(at(44_000), at(44_900)));
        // Written in an earlier second.
        assert!(!is_fresh(at(43_998), at(44_020)));
        assert!(!is_fresh(at(43_000), at(44_500)));
    }

    fn observed(text: &str) -> (&'static str, ObservedTests) {
        let p = parse(text).expect("recognised");
        assert_eq!((&p.contradiction, p.short), (&None, None));
        let (f, r) = (p.format, p.results);
        let mut o = ObservedTests {
            formats: vec![f.into()],
            complete: true,
            passed: vec![],
            failed: vec![],
            ignored: vec![],
            located: vec![],
            hints: Default::default(),
        };
        for r in r {
            match r.outcome {
                Outcome::Passed => o.passed.push(r.name),
                Outcome::Failed => o.failed.push(r.name),
                Outcome::Ignored => o.ignored.push(r.name),
            }
        }
        (f, o)
    }

    #[test]
    fn junit_xml_reads_outcomes_and_junit5_names() {
        let (f, o) = observed(
            r#"<?xml version="1.0"?><testsuites><testsuite name="CalcTest">
<testcase name="adds()" classname="CalcTest" time="0.01"/>
<testcase name="divides()" classname="CalcTest"><failure message="x">boom</failure></testcase>
<testcase name="slow()" classname="CalcTest"><skipped/></testcase>
<testcase name="a &amp; b" classname="X"></testcase>
</testsuite></testsuites>"#,
        );
        assert_eq!(f, "junit-xml");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("divides"), Observation::Failed);
        assert_eq!(o.observe("slow"), Observation::Ignored);
        assert_eq!(o.observe("a & b"), Observation::Passed);
    }

    #[test]
    fn trx_ctrf_and_rspec_are_read() {
        let (f, o) = observed(
            r#"<TestRun><Results>
<UnitTestResult testName="Billing.Tests.CalcTests.Adds" outcome="Passed" />
<UnitTestResult testName="Billing.Tests.CalcTests.Param(v: 1)" outcome="Failed"></UnitTestResult>
<UnitTestResult testName="Billing.Tests.CalcTests.Skipped" outcome="NotExecuted" />
</Results></TestRun>"#,
        );
        assert_eq!(f, "trx");
        assert_eq!(o.observe("Adds"), Observation::Passed);
        assert_eq!(o.observe("Param"), Observation::Failed);
        assert_eq!(o.observe("Skipped"), Observation::Ignored);

        let (f, o) = observed(
            r#"{"results":{"tool":{"name":"jest"},"tests":[{"name":"adds","status":"passed"},{"name":"divides","status":"failed"},{"name":"later","status":"skipped"}]}}"#,
        );
        assert_eq!(f, "ctrf");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("divides"), Observation::Failed);
        assert_eq!(o.observe("later"), Observation::Ignored);

        let (f, o) = observed(
            r#"{"version":"3.13","examples":[{"description":"adds","full_description":"Calc adds","status":"passed"},{"description":"later","status":"pending"}]}"#,
        );
        assert_eq!(f, "rspec-json");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("later"), Observation::Ignored);
    }

    #[test]
    fn unrecognised_content_is_not_a_result() {
        assert!(parse("{\"tests\": 3}").is_none());
        assert!(parse("<html></html>").is_none());
        assert!(parse("not json").is_none());
    }

    #[test]
    fn stale_files_are_refused_and_fresh_ones_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("out");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(
            p.join("old.xml"),
            r#"<testsuite><testcase name="adds"/></testsuite>"#,
        )
        .unwrap();
        // A run that started after the file was written refuses it.
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        let got = import(dir.path(), &["out/*.xml".into()], later);
        assert!(got.observed.is_none());
        assert!(
            got.refused.iter().any(|r| r.contains("stale")),
            "{:?}",
            got.refused
        );
        // A run that started before it reads it.
        let earlier = SystemTime::now() - std::time::Duration::from_secs(5);
        let got = import(dir.path(), &["out/*.xml".into()], earlier);
        let obs = got.observed.expect("fresh file read");
        assert_eq!(obs.observe("adds"), Observation::Passed);
        assert_eq!(obs.formats, vec!["junit-xml"]);
    }

    #[test]
    fn a_report_of_an_earlier_day_is_stale_however_new_its_file_is() {
        let now = SystemTime::now();
        let ago = |hours: i64| {
            let at = jiff::Timestamp::try_from(now).unwrap();
            at.checked_sub(jiff::SignedDuration::from_hours(hours))
                .unwrap()
                .to_string()
        };
        let old = "2024-03-01T10:00:00";
        let junit = |at: &str| {
            format!(r#"<testsuite timestamp="{at}"><testcase name="adds"/></testsuite>"#)
        };
        let trx = |at: &str| {
            format!(
                r#"<TestRun><Times creation="{at}" start="{at}" /><Results><UnitTestResult testName="A.B.adds" outcome="Passed" /></Results></TestRun>"#
            )
        };
        let ctrf = |ms: i64| {
            format!(
                r#"{{"results":{{"summary":{{"tests":1,"failed":0,"start":{ms}}},"tests":[{{"name":"adds","status":"passed"}}]}}}}"#
            )
        };
        let ms = jiff::Timestamp::try_from(now).unwrap().as_millisecond();
        let zoned = "2024-03-01T10:00:00.123456+02:00";
        let cases = [
            (junit(old), false),
            (junit(zoned), false),
            (junit(&ago(30)), false),
            (junit(&ago(20)), true),
            (junit(&ago(0)), true),
            // Another zone can be ahead.
            (junit(&ago(-14)), true),
            (junit("Fri Mar  1 10:00:00 2024"), true),
            (junit("1970-01-01T00:00:00"), true),
            (junit(""), true),
            (trx(old), false),
            (trx("2024-03-01T10:00:00.1234567+01:00"), false),
            (trx(&ago(1)), true),
            (ctrf(1_709_287_200_000), false),
            (ctrf(ms), true),
            // Seconds, and nothing.
            (ctrf(ms / 1000), true),
            (ctrf(0), true),
        ];
        for (text, is_read) in cases {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("r.out"), &text).unwrap();
            let got = import(dir.path(), &["r.out".into()], now);
            assert_eq!(got.observed.is_some(), is_read, "{text}");
            let stale = got.refused.iter().any(|r| r.contains("(stale)"));
            assert_eq!(stale, !is_read, "{text}: {:?}", got.refused);
        }
        // Of a merged report, the suite that is old.
        let dir = tempfile::tempdir().unwrap();
        let both = format!(
            r#"<testsuites>{}<testsuite timestamp="{old}"><testcase name="divides"/></testsuite></testsuites>"#,
            junit(&ago(0))
        );
        std::fs::write(dir.path().join("r.xml"), both).unwrap();
        let got = import(dir.path(), &["r.xml".into()], now);
        let obs = got.observed.expect("read");
        assert!(!obs.complete);
        assert_eq!(obs.passed, ["adds"]);
    }

    #[test]
    fn merge_unions_sources() {
        let a = ObservedTests {
            formats: vec!["libtest".into()],
            complete: false,
            passed: vec!["a".into()],
            failed: vec![],
            ignored: vec![],
            located: vec![],
            hints: Default::default(),
        };
        let b = ObservedTests {
            formats: vec!["junit-xml".into()],
            complete: true,
            passed: vec!["b".into()],
            failed: vec!["c".into()],
            ignored: vec![],
            located: vec![],
            hints: Default::default(),
        };
        let m = merge(Some(a), Some(b)).unwrap();
        assert_eq!(m.formats, vec!["junit-xml", "libtest"]);
        assert!(m.complete);
        assert_eq!(m.passed, vec!["a", "b"]);
        assert_eq!(m.failed, vec!["c"]);
    }
}
