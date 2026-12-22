//! Which test of the source a runner's result is about.
//!
//! Runners name tests in many ways, and two tests may share a name. Each
//! result is given to the test it fits best, by the file, package, module,
//! class or suite it names: a test that did not run must not take the pass
//! of another one with its name. A result that fits several tests equally
//! credits them only when there is a pass for each.

use crate::language::Language;
use crate::model::{LocatedResult, ObservedTests, TestCase, TestKind};
use crate::observed::Observation;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// One result, whatever it was read from.
struct Seen<'a> {
    name: &'a str,
    file: &'a str,
    within: &'a [String],
    suites: &'a [String],
    line: Option<usize>,
    outcome: Outcome,
    times: usize,
    /// From the lists of plain names, not [`ObservedTests::located`]. The
    /// same run can be reported both ways, so the two are not added up.
    plain: bool,
}

/// What each test of the source did, by its place in the list given.
pub struct Matches {
    by_test: Vec<Observation>,
    index: HashMap<(String, usize, String), usize>,
}

impl Matches {
    /// What `test` did. A test that is not in the list was not observed.
    pub fn of(&self, test: &TestCase) -> Observation {
        self.index
            .get(&(test.file.clone(), test.line, test.name.clone()))
            .map_or(Observation::NotObserved, |&i| self.by_test[i])
    }
}

/// Whether relative paths in the results start at the repository's root.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rooted {
    Yes,
    No,
    Unknown,
}

/// Matches `obs` against every test of the source.
pub fn match_results(obs: &ObservedTests, tests: &[TestCase]) -> Matches {
    let langs: Vec<Option<Language>> = tests
        .iter()
        .map(|t| Language::from_path(Path::new(&t.file)))
        .collect();
    let seen = all_results(obs);
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_line: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut patterns: Vec<(usize, Vec<String>)> = Vec::new();
    for (i, t) in tests.iter().enumerate() {
        by_line.entry(t.line).or_default().push(i);
        let mut names = vec![squeeze(&t.name)];
        names.extend(t.titles.iter().map(|s| squeeze(s)));
        names.extend(t.reported_as.iter().map(|s| squeeze(s)));
        for n in names.into_iter().collect::<BTreeSet<_>>() {
            by_name.entry(n).or_default().push(i);
        }
        if let Some(p) = title_pattern(t) {
            patterns.push((i, p));
        }
    }
    let rooted = rooted(&seen, tests);
    // Which tests each result fits best.
    let fits: Vec<BTreeSet<usize>> = seen
        .iter()
        .map(|r| {
            let mut candidates: BTreeSet<usize> = BTreeSet::new();
            for key in keys(r.name) {
                candidates.extend(by_name.get(&key).into_iter().flatten());
            }
            if let Some(line) = r.line {
                candidates.extend(by_line.get(&line).into_iter().flatten());
            }
            if candidates.is_empty() {
                candidates.extend(
                    patterns
                        .iter()
                        .filter(|(_, p)| fits_pattern(&squeeze(r.name), p))
                        .map(|(i, _)| *i),
                );
            }
            best(r, &candidates, tests, &langs, rooted)
        })
        .collect();

    let mut own: Vec<Vec<usize>> = vec![Vec::new(); tests.len()];
    let mut shared: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (r, fit) in fits.iter().enumerate() {
        if fit.len() == 1 {
            own[*fit.first().expect("one")].push(r);
        }
    }
    // A result that fits a test with results of its own is about one of the
    // others.
    for (r, fit) in fits.iter().enumerate() {
        if fit.len() > 1 {
            let open: Vec<usize> = fit.iter().copied().filter(|&t| own[t].is_empty()).collect();
            if !open.is_empty() {
                shared.entry(open).or_default().push(r);
            }
        }
    }
    let mut by_test: Vec<Observation> = own.iter().map(|rs| of_one(rs, &seen)).collect();
    for (members, rs) in &shared {
        let said = of_several(members, rs, &seen, tests);
        for &t in members {
            by_test[t] = match by_test[t] {
                Observation::NotObserved => said,
                before if before == said => said,
                _ => Observation::Ambiguous,
            };
        }
    }
    unnamed_invocations(&seen, tests, &langs, &mut by_test);
    let index = tests
        .iter()
        .enumerate()
        .map(|(i, t)| ((t.file.clone(), t.line, t.name.clone()), i))
        .collect();
    Matches { by_test, index }
}

fn all_results(obs: &ObservedTests) -> Vec<Seen<'_>> {
    let mut out = Vec::new();
    // Results that say where they are, and are in the lists of names too.
    let mut placed: HashMap<(&str, &str), usize> = HashMap::new();
    for r in &obs.located {
        *placed.entry((&r.name, &r.outcome)).or_default() += r.times.max(1) as usize;
    }
    for (list, outcome, word) in [
        (&obs.passed, Outcome::Passed, "passed"),
        (&obs.failed, Outcome::Failed, "failed"),
        (&obs.ignored, Outcome::Ignored, "ignored"),
    ] {
        let mut times: BTreeMap<&str, usize> = BTreeMap::new();
        for n in list {
            *times.entry(n).or_default() += 1;
        }
        let left = times.into_iter().filter_map(|(name, n)| {
            let with_place = placed.get(&(name, word)).copied().unwrap_or(0);
            (n > with_place).then(|| (name, n - with_place))
        });
        out.extend(left.map(|(name, times)| {
            // `tests/test_a.py::TestX::test_b[1]` names its file.
            let (file, name) = pytest_id(name).unwrap_or(("", name));
            Seen {
                name,
                file,
                within: &[],
                suites: &[],
                line: None,
                outcome,
                times,
                plain: true,
            }
        }));
    }
    out.extend(obs.located.iter().map(|r: &LocatedResult| Seen {
        name: &r.name,
        file: &r.file,
        within: &r.within,
        suites: &r.suites,
        line: r.line,
        outcome: match r.outcome.as_str() {
            "passed" => Outcome::Passed,
            "failed" => Outcome::Failed,
            _ => Outcome::Ignored,
        },
        times: r.times.max(1) as usize,
        plain: false,
    }));
    out
}

/// The file and the rest of a pytest id.
fn pytest_id(name: &str) -> Option<(&str, &str)> {
    let (file, rest) = name.split_once("::")?;
    file.ends_with(".py").then_some((file, rest))
}

/// Results that all belong to one test: a parametrised test passes when a
/// case did and none failed.
fn of_one(rs: &[usize], seen: &[Seen<'_>]) -> Observation {
    let any = |o: Outcome| rs.iter().any(|&r| seen[r].outcome == o);
    if any(Outcome::Failed) {
        Observation::Failed
    } else if any(Outcome::Passed) {
        Observation::Passed
    } else if any(Outcome::Ignored) {
        Observation::Ignored
    } else {
        Observation::NotObserved
    }
}

/// Results that fit several tests equally.
fn of_several(
    members: &[usize],
    rs: &[usize],
    seen: &[Seen<'_>],
    tests: &[TestCase],
) -> Observation {
    if members.len() == 1 {
        return of_one(rs, seen);
    }
    let count = |o: Outcome| {
        let of = |plain: bool| -> usize {
            rs.iter()
                .map(|&r| &seen[r])
                .filter(|r| r.outcome == o && r.plain == plain)
                .map(|r| r.times)
                .sum()
        };
        of(true).max(of(false))
    };
    let (passed, failed, ignored) = (
        count(Outcome::Passed),
        count(Outcome::Failed),
        count(Outcome::Ignored),
    );
    // The source says that some of them are skipped: those account for as
    // many ignored results.
    let skipped = members.iter().filter(|&&t| tests[t].skipped).count();
    let left = members.len() - skipped;
    // One of these reports several results, so counting tells nothing.
    let many = members
        .iter()
        .any(|&t| tests[t].kind == TestKind::Parameterised);
    if failed == 0 && ignored <= skipped && passed >= left && !many {
        Observation::Passed
    } else if passed == 0 && failed == 0 {
        Observation::Ignored
    } else if passed == 0 && ignored == 0 {
        Observation::Failed
    } else {
        Observation::Ambiguous
    }
}

/// Gradle reports a case of a `@ParameterizedTest` as `[1] 5, 10`, with its
/// class and not its method. The first case of each is there when all ran.
fn unnamed_invocations(
    seen: &[Seen<'_>],
    tests: &[TestCase],
    langs: &[Option<Language>],
    by_test: &mut [Observation],
) {
    let mut classes: BTreeMap<(&str, &[String]), Vec<usize>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        if t.kind == TestKind::Parameterised
            && !t.skipped
            && matches!(langs[i], Some(Language::Java | Language::Kotlin))
            && by_test[i] == Observation::NotObserved
        {
            classes.entry((&t.file, &t.scope)).or_default().push(i);
        }
    }
    for ((file, scope), members) in classes {
        let cases: Vec<&Seen<'_>> = seen
            .iter()
            .filter(|r| {
                r.name.starts_with('[')
                    && r.name
                        .split_once(']')
                        .is_some_and(|(n, _)| n[1..].parse::<u32>().is_ok())
                    && class_fit(&class_parts(r.within), scope, file) > INHERITED
            })
            .collect();
        if cases.is_empty() {
            continue;
        }
        let first: usize = cases
            .iter()
            .filter(|r| r.name.starts_with("[1]") && r.outcome == Outcome::Passed)
            .map(|r| r.times)
            .sum();
        let said = if cases.iter().any(|r| r.outcome == Outcome::Failed) {
            Observation::Failed
        } else if first >= members.len() {
            Observation::Passed
        } else {
            Observation::Ambiguous
        };
        for t in members {
            by_test[t] = said;
        }
    }
}

/// The names a test may have for a result called `name`: all of it, or what
/// is left when its suite, module or class comes first and its parameters
/// last.
fn keys(name: &str) -> BTreeSet<String> {
    let whole = squeeze(name);
    let mut out = BTreeSet::new();
    let mut add = |s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            out.insert(s.to_string());
        }
    };
    let mut forms = vec![whole.as_str()];
    // `test_x[a b]`, `param(int)[1]`, `Adds(x: 1)`, `adds()`.
    for cut in ['[', '('] {
        if let Some(i) = whole.find(cut).filter(|&i| i > 0) {
            forms.push(&whole[..i]);
        }
    }
    for form in forms {
        add(form);
        for (i, c) in form.char_indices() {
            if matches!(c, ' ' | ':' | '.' | '/' | '#') {
                add(&form[i + c.len_utf8()..]);
            }
            // `tests::adds::case_1` (rstest), `TestAdd/zero` (Go).
            if matches!(c, ':' | '/') {
                let head = &form[..i];
                add(head.rsplit([':', '/']).next().unwrap_or(head));
                add(head);
            }
        }
    }
    // Minitest's `it` blocks: `test_0001_adds two numbers`.
    if let Some(rest) = whole.strip_prefix("test_")
        && let Some((n, title)) = rest.split_once('_')
        && n.len() == 4
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        add(title);
    }
    out
}

/// White space as one space, as XML attributes and reporters write it.
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The fixed parts of a title with placeholders (`adds %i and $b`,
/// `` `adds ${n}` ``, `"adds #{n}"`), `None` when it has none or too little
/// text to tell it by.
fn title_pattern(t: &TestCase) -> Option<Vec<String>> {
    let name = squeeze(&t.name);
    let mut parts = vec![String::new()];
    let mut held = false;
    let mut rest = name.as_str();
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let len = match c {
            '$' | '#' if after.starts_with('{') => after.find('}').map(|i| i + 2),
            '$' if after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => Some(
                1 + after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "_.#".contains(c)))
                    .unwrap_or(after.len()),
            ),
            '%' if after.starts_with(['s', 'd', 'i', 'f', 'j', 'o', 'p', '#', '$', 'c']) => Some(2),
            _ => None,
        };
        match len {
            Some(n) => {
                held = true;
                parts.push(String::new());
                rest = &rest[n..];
            }
            None => {
                parts.last_mut().expect("never empty").push(c);
                rest = after;
            }
        }
    }
    let text = parts
        .iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .count();
    (held && text >= 3).then_some(parts)
}

/// Whether `name` has the fixed parts in order, ending in the last one. A
/// suite's title may come first.
fn fits_pattern(name: &str, parts: &[String]) -> bool {
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return false;
    };
    let starts = name.starts_with(first.as_str()) || name.contains(&format!(" {first}"));
    let mut at = 0;
    for p in parts {
        let Some(i) = name[at..].find(p.as_str()) else {
            return false;
        };
        at += i + p.len();
    }
    starts && name.ends_with(last.as_str())
}

/// The candidates that `r` fits best.
fn best(
    r: &Seen<'_>,
    candidates: &BTreeSet<usize>,
    tests: &[TestCase],
    langs: &[Option<Language>],
    rooted: Rooted,
) -> BTreeSet<usize> {
    let mut top = 0;
    let mut out = BTreeSet::new();
    for &i in candidates {
        let s = fit(r, &tests[i], langs[i], rooted);
        if s == 0 || s < top {
            continue;
        }
        if s > top {
            top = s;
            out.clear();
        }
        out.insert(i);
    }
    out
}

/// A method that a class in another place may have inherited.
const INHERITED: u32 = 1;

fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
}

/// How well a reported path names `file`: 0 when it names another file.
fn file_fit(reported: &str, file: &str, rooted: Rooted) -> u32 {
    path_fit(&parts(reported), &parts(file), rooted)
}

fn path_fit(r: &[&str], f: &[&str], rooted: Rooted) -> u32 {
    if r.is_empty() || f.is_empty() {
        return 0;
    }
    if r == f {
        // From a subdirectory the same path is of another file.
        return if rooted == Rooted::No { 90 } else { 95 };
    }
    if r.ends_with(f) {
        return 50 + f.len().min(40) as u32;
    }
    if f.ends_with(r) {
        return match rooted {
            Rooted::Yes => 40,
            Rooted::No | Rooted::Unknown => 95,
        };
    }
    0
}

/// Relative paths that name a file of a test exactly, and no other one by
/// its end, say that the run started at the root; and the reverse.
fn rooted(seen: &[Seen<'_>], tests: &[TestCase]) -> Rooted {
    let mut files: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for t in tests {
        let name = t.file.rsplit('/').next().unwrap_or(&t.file);
        files.entry(name).or_default().insert(&t.file);
    }
    let (mut exact, mut suffix) = (false, false);
    for path in seen
        .iter()
        .map(|r| r.file)
        .filter(|f| !f.is_empty() && !f.starts_with('/') && !f.ends_with(".rs"))
        .collect::<BTreeSet<_>>()
    {
        let r = parts(path);
        let Some(same) = r.last().and_then(|n| files.get(n)) else {
            continue;
        };
        let is = same.iter().any(|f| parts(f) == r);
        let ends = same
            .iter()
            .any(|f| parts(f) != r && parts(f).ends_with(&r[..]));
        exact |= is && !ends;
        suffix |= ends && !is;
    }
    match (exact, suffix) {
        (true, false) => Rooted::Yes,
        (false, true) => Rooted::No,
        _ => Rooted::Unknown,
    }
}

fn class_parts(within: &[String]) -> Vec<&str> {
    within
        .iter()
        .flat_map(|w| w.split(['.', '$', '+', '/', '\\', ':']))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// How well a reported class names the one a test is in.
fn class_fit(class: &[&str], scope: &[String], file: &str) -> u32 {
    if class.is_empty() {
        return 10;
    }
    let scope: Vec<&str> = scope.iter().map(String::as_str).collect();
    if scope.is_empty() {
        return INHERITED;
    }
    if class == scope {
        return 40;
    }
    // Without its package, the class of a file in the package's directory.
    let dirs = parts(file);
    let dirs = &dirs[..dirs.len().saturating_sub(1)];
    let common = scope
        .iter()
        .rev()
        .zip(class.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return INHERITED;
    }
    let package = &class[..class.len() - common];
    if common == scope.len() && dirs.ends_with(package) {
        return 35;
    }
    15 + common.min(10) as u32
}

/// How well result `r` fits test `t`: 0 when it is about another one.
fn fit(r: &Seen<'_>, t: &TestCase, lang: Option<Language>, rooted: Rooted) -> u32 {
    match lang {
        Some(Language::Python) => fit_python(r, t, rooted),
        Some(Language::Rust) => fit_rust(r, t),
        Some(Language::Go) => fit_go(r, t),
        Some(Language::Java | Language::Kotlin | Language::CSharp) => fit_class(r, t, rooted),
        Some(Language::Ruby) => fit_ruby(r, t, rooted),
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => fit_js(r, t, rooted),
        None => u32::from(squeeze(r.name) == squeeze(&t.name)),
    }
}

/// The file part of a score and the rest: files weigh more than names.
fn with_file(file: u32, rest: u32) -> u32 {
    if rest == 0 { 0 } else { file * 100 + rest }
}

fn fit_python(r: &Seen<'_>, t: &TestCase, rooted: Rooted) -> u32 {
    let id = r.name.trim();
    // Parameters may hold anything, `::` included.
    let bare = match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    };
    let mut names: Vec<&str> = bare.split("::").collect();
    let last = names.pop().unwrap_or_default();
    // `TestX.test_y` (absl), and a display of the whole name.
    let last = last.rsplit('.').next().unwrap_or(last).trim();
    if last != t.name {
        return 0;
    }
    let scope: Vec<&str> = t.scope.iter().map(String::as_str).collect();
    // A method may run in a class that inherits it.
    let class = |said: &[&str]| match (said.is_empty(), scope.is_empty()) {
        _ if said == scope => 20,
        (false, false) => INHERITED,
        _ => 0,
    };
    if !r.file.is_empty() {
        let by_class = if names.is_empty() && !r.within.is_empty() {
            let c = class_parts(r.within);
            let n = scope.len().min(c.len());
            if c[c.len() - n..] == scope[..] {
                20
            } else {
                INHERITED
            }
        } else {
            class(&names)
        };
        return match file_fit(r.file, &t.file, rooted) {
            0 if by_class == INHERITED => INHERITED,
            0 => 0,
            f => with_file(f, by_class),
        };
    }
    if r.within.is_empty() {
        return if names.is_empty() { 10 } else { class(&names) };
    }
    // JUnit XML: `tests.test_m.TestA`, the file and the class in one.
    let said = class_parts(r.within);
    let module = t.file.strip_suffix(".py").unwrap_or(&t.file);
    let mut own = parts(module);
    if own.last() == Some(&"__init__") {
        own.pop();
    }
    own.extend(&scope);
    match path_fit(&said, &own, rooted) {
        0 if !scope.is_empty() && said.ends_with(&scope) => 5,
        0 if !scope.is_empty() => INHERITED,
        0 if said.last() == Some(&"__main__") => 5,
        0 => 0,
        f => with_file(f, 20),
    }
}

/// A test's module path, given where its crate's root file is.
fn rust_paths(file: &str) -> Vec<(String, String, Vec<String>)> {
    let p = parts(file);
    let mut out = Vec::new();
    for (i, dir) in p.iter().enumerate() {
        if !matches!(*dir, "src" | "tests" | "benches" | "examples") || i + 1 >= p.len() {
            continue;
        }
        let krate = p[..i].last().map_or(String::new(), |s| s.replace('-', "_"));
        let mut rest: Vec<String> = p[i + 1..].iter().map(|s| s.to_string()).collect();
        let last = rest.pop().unwrap_or_default();
        let stem = last.strip_suffix(".rs").unwrap_or(&last).to_string();
        let root = |r: &str| format!("{dir}/{r}");
        if *dir == "src" {
            if rest.first().is_some_and(|b| b == "bin") {
                out.push((
                    krate,
                    root(&format!("bin/{}", p[i + 2..].join("/"))),
                    vec![],
                ));
                continue;
            }
            if !(rest.is_empty() && matches!(stem.as_str(), "lib" | "main")) && stem != "mod" {
                rest.push(stem);
            }
            out.push((krate, "src/".to_string(), rest));
        } else if rest.is_empty() {
            // A crate of its own, or a module of its siblings.
            out.push((krate.clone(), root(&last), vec![]));
            out.push((krate, format!("{dir}/"), vec![stem]));
        } else {
            // `tests/suite/main.rs` is a crate and `tests/common/mod.rs` a
            // module; `tests/suite/a.rs` is a module of either kind.
            let first = rest.remove(0);
            if rest.is_empty() && stem == "main" {
                out.push((krate, root(&format!("{first}/main.rs")), vec![]));
                continue;
            }
            if stem != "mod" {
                rest.push(stem);
            }
            out.push((
                krate.clone(),
                root(&format!("{first}/main.rs")),
                rest.clone(),
            ));
            rest.insert(0, first);
            out.push((krate, format!("{dir}/"), rest));
        }
    }
    out
}

fn fit_rust(r: &Seen<'_>, t: &TestCase) -> u32 {
    let said: Vec<&str> = r
        .name
        .split("::")
        .map(|s| s.trim().trim_start_matches("r#"))
        .collect();
    let name = t.name.trim_start_matches("r#");
    let mut tail: Vec<&str> = t.scope.iter().map(String::as_str).collect();
    tail.push(name);
    // rstest and test_case add a segment for the case.
    let is = |own: &[&str]| said == own || (said.len() == own.len() + 1 && said.starts_with(own));
    let krate = r
        .within
        .first()
        .map(|c| c.split("::").next().unwrap_or(c).replace('-', "_"));
    let mut top = 0;
    for (own, root, modules) in rust_paths(&t.file) {
        let mut full: Vec<&str> = modules.iter().map(String::as_str).collect();
        full.extend(&tail);
        if !is(&full) {
            continue;
        }
        let place = if r.file.is_empty() {
            // nextest: `crate::binary`.
            let bin = r.within.first().and_then(|c| c.split_once("::"));
            match bin {
                Some((_, b)) if root.ends_with(&format!("/{b}.rs")) => 30,
                Some((_, b)) if root.ends_with(&format!("/{b}/main.rs")) => 30,
                _ => 20,
            }
        } else if r.file == root || (root.ends_with('/') && r.file.starts_with(&root)) {
            30
        } else {
            continue;
        };
        // Two packages may each have the test; their names tell.
        let same = krate
            .as_deref()
            .is_some_and(|k| !own.is_empty() && k == own);
        top = top.max(place + if same { 5 } else { 0 });
    }
    if top > 0 {
        return top;
    }
    // A root file or module under a `path` of its own.
    if !r.file.is_empty() && parts(&t.file).ends_with(&parts(r.file)) {
        return if is(&tail) { 25 } else { 0 };
    }
    let n = tail.len();
    let ends = said.ends_with(&tail) || (said.len() > n && said[..said.len() - 1].ends_with(&tail));
    // A file in `tests/` that is its own crate has no module of that name.
    let own_crate = !r.file.is_empty()
        && !r.file.starts_with("src/")
        && rust_paths(&t.file)
            .iter()
            .all(|(_, _, m)| said.len() <= m.len() + n);
    if ends && said.len() > n && !own_crate {
        5
    } else {
        0
    }
}

fn fit_go(r: &Seen<'_>, t: &TestCase) -> u32 {
    let name = r.name.trim();
    let is = |own: &str| name == own || name.strip_prefix(own).is_some_and(|x| x.starts_with('/'));
    let named = if t.reported_as.is_empty() {
        is(&t.name)
    } else {
        t.reported_as.iter().any(|n| is(n))
    };
    if !named {
        return 0;
    }
    let dir = parts(&t.file);
    let dir = &dir[..dir.len().saturating_sub(1)];
    if !r.file.is_empty() {
        // The package's directory, found through its go.mod.
        return if parts(r.file) == dir { 90 } else { 0 };
    }
    let Some(package) = r.within.first() else {
        return 10;
    };
    let package = parts(package);
    let common = dir
        .iter()
        .rev()
        .zip(package.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if dir.is_empty() {
        15
    } else {
        INHERITED + 10 * common.min(8) as u32
    }
}

fn fit_class(r: &Seen<'_>, t: &TestCase, rooted: Rooted) -> u32 {
    let whole = squeeze(r.name);
    let bare = match whole.find('(') {
        // `adds()`, `param(int)[1]`, `Adds(x: 1)`: no space before it.
        Some(i) if !whole[..i].ends_with(' ') => &whole[..i],
        _ => whole.as_str(),
    };
    let bare = match bare.find('[') {
        Some(i) if whole.ends_with(']') => &bare[..i],
        _ => bare,
    };
    let titled = t
        .titles
        .iter()
        .map(|s| squeeze(s))
        .any(|s| s == whole || (!s.is_empty() && whole.strip_suffix("()") == Some(&s)));
    let own = squeeze(&t.name);
    if !titled && bare != own && whole != own {
        return 0;
    }
    let class = class_fit(&class_parts(r.within), &t.scope, &t.file);
    if r.file.is_empty() {
        return class;
    }
    match file_fit(r.file, &t.file, rooted) {
        0 if class == INHERITED => INHERITED,
        0 => 0,
        f => with_file(f, class),
    }
}

fn fit_ruby(r: &Seen<'_>, t: &TestCase, rooted: Rooted) -> u32 {
    let close = |s: &str| s.split_whitespace().collect::<String>();
    let own = close(&t.name);
    let name = close(r.name);
    let mut full: String = t.scope.iter().map(|s| close(s)).collect();
    full.push_str(&own);
    let minitest = r
        .name
        .strip_prefix("test_")
        .and_then(|s| s.get(4..))
        .and_then(|s| s.strip_prefix('_'))
        .is_some_and(|s| close(s) == own);
    let mut by_name = if name == own || minitest {
        let class = class_parts(r.within);
        match class.last() {
            None => 10,
            Some(c) if t.scope.iter().any(|s| s == c) => 20,
            Some(_) => 5,
        }
    } else if name == full {
        20
    } else {
        0
    };
    if r.file.is_empty() {
        return by_name;
    }
    let file = file_fit(r.file, &t.file, rooted);
    if file == 0 {
        // An example group shared from another file reports that file.
        return 0;
    }
    if let Some(line) = r.line {
        // The line of the example settles which one it is.
        by_name = if line == t.line {
            40
        } else if (t.line..=t.end_line).contains(&line) && by_name > 0 {
            30
        } else {
            by_name.min(1)
        };
    }
    with_file(file, by_name)
}

pub(crate) fn is_js_file(s: &str) -> bool {
    let ext = s.rsplit('.').next().unwrap_or_default();
    s.contains('.')
        && matches!(
            ext,
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts"
        )
}

fn fit_js(r: &Seen<'_>, t: &TestCase, rooted: Rooted) -> u32 {
    // Vitest puts the file in the class or suite name.
    let file = if r.file.is_empty() {
        r.within
            .iter()
            .chain(r.suites)
            .map(String::as_str)
            .find(|w| is_js_file(w))
            .unwrap_or_default()
    } else {
        r.file
    };
    let suites: Vec<String> = r
        .within
        .iter()
        .chain(r.suites)
        .filter(|w| !is_js_file(w))
        .map(|w| squeeze(w))
        .collect();
    let name = squeeze(r.name);
    let own = squeeze(&t.name);
    let scope: Vec<String> = t.scope.iter().map(|s| squeeze(s)).collect();
    let joined = |from: usize, sep: &str| {
        let mut p: Vec<&str> = scope[from..].iter().map(String::as_str).collect();
        p.push(&own);
        p.join(sep)
    };
    let seps = [" ", " > ", " › ", " - ", ": ", " / "];
    let by_name = if scope.is_empty() && name == own {
        20
    } else if seps.iter().any(|s| name == joined(0, s)) {
        20
    } else if name == own {
        // The suites it reports, when it does, tell whose it is.
        let all = suites.join(" ");
        let path = scope.join(" ");
        if suites.is_empty() {
            10
        } else if all.contains(&path) || scope.iter().all(|s| suites.contains(s)) {
            20
        } else {
            5
        }
    } else if (1..scope.len()).any(|i| seps.iter().any(|s| name == joined(i, s))) {
        15
    } else if title_pattern(t).is_some_and(|p| fits_pattern(&name, &p)) {
        8
    } else {
        0
    };
    if file.is_empty() {
        return by_name;
    }
    match file_fit(file, &t.file, rooted) {
        0 => 0,
        f => with_file(f, by_name),
    }
}
