//! What the results say of the subtests that a tag is about.

use super::{Outcome, Own, Seen, is_subtest, is_unknown_subtest, squeeze};
use crate::analyzer::subtests::{Checks, Focus, Handed, Path, Row, Subtest, Unread, go_name};
use crate::analyzer::table_rows::{Case, Table, last_parts, words};
use crate::language::Language;
use crate::model::TestCase;
use crate::observed::Observation;
use regex::Regex;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

/// Between the names of a path.
pub(super) const SEP: char = '\u{1f}';

/// What is said of a requirement of a test, where it is not what the test
/// itself says.
pub(super) type Said = HashMap<(usize, String), (Observation, String)>;

/// What is not known of a requirement of a test that is credited.
pub(super) type Notes = HashMap<(usize, String), String>;

/// Where a result is: the file, what is around it and its name, with Go's
/// `TestA/b` as `b` in `TestA`.
pub(super) fn path_of(r: &Seen<'_>) -> String {
    let mut out = r.file.to_string();
    for w in r.within.iter().chain(r.suites) {
        out.push(SEP);
        out.push_str(w);
    }
    out.push(SEP);
    let go = r.name.split_once('/').is_some_and(|(head, _)| {
        ["Test", "Fuzz", "Example"]
            .iter()
            .any(|p| head.starts_with(p))
            && head.chars().all(|c| c.is_alphanumeric() || c == '_')
    });
    if go {
        out.extend(r.name.chars().map(|c| if c == '/' { SEP } else { c }));
    } else {
        out.push_str(r.name);
    }
    out
}

/// A subtest that was reported.
struct Reported {
    /// Its name below the test.
    path: String,
    outcome: Outcome,
    /// It passed, and every subtest of its own was skipped.
    hollow: bool,
    times: usize,
}

/// The subtests of a test that the results name, and whether they name all
/// that ran.
#[derive(Default)]
struct Children {
    of: Vec<Reported>,
    all: bool,
    /// They have numbers for names: `payments()[2]`.
    numbered: bool,
    /// Their places by path, and by its letters and digits alone.
    exact: HashMap<String, Vec<usize>>,
    loose: HashMap<String, Vec<usize>>,
    /// Those with a name that the source writes.
    written: Vec<bool>,
    /// How often the source writes a name.
    times: HashMap<String, usize>,
    /// Their places by each part of their path, and by its letters.
    parts: OnceCell<HashMap<String, Vec<usize>>>,
    /// The first that the source does not name and that did not run.
    lost: OnceCell<Option<usize>>,
    /// Those at the paths that were asked for.
    asked: RefCell<HashMap<(Path, bool), Vec<usize>>>,
}

/// A path as one text, `None` when a part of it is computed.
fn joined(path: &[Option<String>], go: bool) -> Option<String> {
    let parts: Option<Vec<String>> = path
        .iter()
        .map(|p| Some(reported_as(p.as_ref()?, go)))
        .collect();
    Some(parts?.join(&SEP.to_string()))
}

/// What Go calls a subtest with an empty name, the first in its test.
const NAMELESS: &str = "#00";

/// A `/` in a name looks like a subtest of a subtest in Go.
fn reported_as(name: &str, go: bool) -> String {
    if go && name.is_empty() {
        NAMELESS.to_string()
    } else if go {
        go_name(name).replace('/', &SEP.to_string())
    } else {
        name.to_string()
    }
}

/// `a#01/b#02` as `a/b`: Go numbers those with the same name.
fn without_numbers(path: &str) -> String {
    let part = |p: &str| {
        let number = p
            .rsplit_once('#')
            .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        match number {
            Some(("", _)) => NAMELESS.to_string(),
            Some((name, _)) => name.to_string(),
            None => p.to_string(),
        }
    };
    path.split(SEP)
        .map(part)
        .collect::<Vec<_>>()
        .join(&SEP.to_string())
}

/// What reporters leave of a name whatever they escape or replace.
pub(super) fn letters(path: &str) -> String {
    path.chars()
        .filter(|c| c.is_alphanumeric() || *c == SEP)
        .collect()
}

/// Whether a name can be found however a reporter writes it: by its letters
/// and digits, or by signs that all of them write as they are. A line break
/// or a tab is written with a letter, `\n`, by some.
fn is_told(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(char::is_control)
        && (name.chars().any(char::is_alphanumeric)
            || name
                .chars()
                .all(|c| " _-.,:;!?+=/*()<>&%#@$~^|".contains(c)))
}

/// Adds the subtests that are known only by what is reported in them, as
/// node's JUnit and `spec` reporters have those with subtests of their own.
/// They passed, or the run would have failed, unless they were skipped in the
/// end or are still to be done, which that does not say.
fn add_those_around(of: &mut Vec<Reported>) {
    let known: HashSet<&str> = of.iter().map(|c| c.path.as_str()).collect();
    // Whether something in them ran.
    let mut around: BTreeMap<&str, bool> = BTreeMap::new();
    for c in of.iter() {
        let live = c.outcome != Outcome::Ignored && !c.hollow;
        let mut path = c.path.as_str();
        while let Some((above, _)) = path.rsplit_once(SEP) {
            match around.get_mut(above) {
                Some(ran) if *ran || !live => break,
                Some(ran) => *ran = true,
                None => drop(around.insert(above, live)),
            }
            path = above;
        }
    }
    around.retain(|path, _| !known.contains(path));
    let around: Vec<Reported> = around
        .into_iter()
        .map(|(path, ran)| Reported {
            path: path.to_string(),
            outcome: Outcome::Passed,
            hollow: !ran,
            times: 1,
        })
        .collect();
    of.extend(around);
}

impl Children {
    /// Makes the lists of names, for the paths that the source writes.
    fn index(&mut self, written: &[Path], go: bool) {
        for path in written.iter().filter_map(|p| joined(p, go)) {
            *self.times.entry(path).or_default() += 1;
        }
        for (i, c) in self.of.iter().enumerate() {
            let mut add = |key: String| {
                let of = self.exact.entry(key).or_default();
                if of.last() != Some(&i) {
                    of.push(i);
                }
            };
            add(c.path.clone());
            if go && c.path.contains('#') {
                // `t.Run("a#01")` is no second `a`, unless there are two.
                let name = without_numbers(&c.path);
                let twice = self.times.get(&name).is_some_and(|n| *n > 1);
                if twice || !self.times.contains_key(&c.path) {
                    add(name);
                }
            }
            let loose = letters(&c.path);
            if !loose.is_empty() {
                self.loose.entry(loose).or_default().push(i);
            }
        }
        self.written = vec![false; self.of.len()];
        for (path, times) in &self.times {
            // One more than are written has a name that is computed.
            for &i in self.exact.get(path).into_iter().flatten().take(*times) {
                self.written[i] = true;
            }
        }
    }

    fn parts(&self, go: bool) -> &HashMap<String, Vec<usize>> {
        self.parts.get_or_init(|| {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, c) in self.of.iter().enumerate() {
                let path = match go {
                    true => without_numbers(&c.path),
                    false => c.path.clone(),
                };
                for p in path.split(SEP) {
                    out.entry(p.to_string()).or_default().push(i);
                    let near = letters(p);
                    if near != p {
                        out.entry(near).or_default().push(i);
                    }
                }
            }
            out
        })
    }

    /// Those at a path of which a part is computed; `new` leaves out those
    /// with a name that is written. The rows of a table all ask for one.
    fn computed(&self, path: &[Option<String>], new: bool, go: bool) -> Vec<&Reported> {
        let mut known = self.asked.borrow_mut();
        let of = known.entry((path.to_vec(), new)).or_insert_with(|| {
            let all = self.of.iter().zip(&self.written).enumerate();
            all.filter(|(_, (c, written))| !(new && **written) && is_at(path, &c.path, go))
                .map(|(i, _)| i)
                .collect()
        });
        of.iter().map(|&i| &self.of[i]).collect()
    }

    /// Whether the reporter would have written `name` so that it is found, or
    /// has written no other name than those of the source.
    fn tells(&self, name: &str) -> bool {
        is_told(name)
            || (!name.is_empty()
                && !name.contains(char::is_control)
                && self.written.iter().all(|w| *w))
    }

    /// Those that are called `path`, however the reporter writes it. One
    /// that has another name of the source, `a b` for `a-b`, is that other.
    fn called(&self, path: &str) -> Vec<&Reported> {
        if let Some(all) = self.exact.get(path) {
            return all.iter().map(|&i| &self.of[i]).collect();
        }
        let near = self.loose.get(&letters(path)).into_iter().flatten();
        near.filter(|&&i| !self.written[i])
            .map(|&i| &self.of[i])
            .collect()
    }
}

/// The paths of the subtests in these passes that passed themselves, and had
/// subtests of their own, by their letters.
pub(super) fn with_subtests(
    passes: &[usize],
    seen: &[Seen<'_>],
    paths: &[(String, usize)],
) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for &r in passes
        .iter()
        .filter(|&&r| seen[r].outcome == Outcome::Passed)
    {
        let top = format!("{}{SEP}", path_of(&seen[r]));
        let from = paths.partition_point(|(p, _)| p.as_str() < top.as_str());
        let below = paths[from..]
            .iter()
            .take_while(|(p, _)| p.starts_with(&top));
        let mut around: HashSet<&str> = HashSet::new();
        let mut skipped: HashSet<&str> = HashSet::new();
        for (path, r) in below {
            let mut path = &path[top.len()..];
            if seen[*r].outcome == Outcome::Ignored {
                skipped.insert(path);
            }
            while let Some((above, _)) = path.rsplit_once(SEP).filter(|(p, _)| around.insert(p)) {
                path = above;
            }
        }
        let ran = around.difference(&skipped);
        out.extend(ran.map(|p| letters(p)));
    }
    out
}

pub(super) struct Results<'a> {
    pub seen: &'a [Seen<'a>],
    pub hollow: &'a [bool],
    /// The paths of `seen`, sorted, with their places.
    pub paths: Vec<(String, usize)>,
    /// The runner prints every subtest: `go test -v`, TAP.
    pub lists_all: bool,
    /// One that is not among the results did not run.
    pub whole: bool,
    /// No file or output that was read counts more tests than it lists.
    pub complete: bool,
    /// Those that Gradle reports without their test.
    pub cases: super::Unnamed<'a>,
}

impl Results<'_> {
    fn children(&self, own: &Own, language: Option<Language>) -> Children {
        let mut out = Children::default();
        let results = [&own.sure, &own.heirs, &own.weak, &own.subtests];
        for &r in results.into_iter().flatten() {
            let r = &self.seen[r];
            let mut add = |path: &str| {
                out.of.push(Reported {
                    path: path.to_string(),
                    outcome: r.outcome,
                    hollow: false,
                    times: r.times,
                });
            };
            match language {
                // `test_a[subtest x]`
                Some(Language::Python) if is_subtest(r) && !is_unknown_subtest(r) => {
                    if let Some((_, title)) = r.name.rsplit_once("[subtest ") {
                        add(title.trim_end_matches(']'));
                    }
                }
                // `payments()[2]`
                Some(Language::Java | Language::Kotlin) => {
                    if let Some(at) = r.name.rfind('[').filter(|_| r.name.ends_with(']')) {
                        add(&r.name[at..]);
                    }
                }
                _ => {}
            }
        }
        // A pass is only listed when each is.
        let number = |c: &Reported| c.path.trim_matches(['[', ']']).parse::<u32>().is_ok();
        out.numbered = matches!(language, Some(Language::Java | Language::Kotlin))
            && out.of.iter().all(number);
        out.all = self.whole
            && match language {
                Some(Language::Python) => out.of.iter().any(|c| c.outcome == Outcome::Passed),
                _ => !out.of.is_empty(),
            };
        if !matches!(
            language,
            Some(Language::Go | Language::JavaScript | Language::TypeScript | Language::Tsx)
        ) {
            return out;
        }
        let results = [&own.sure, &own.heirs, &own.weak];
        let mut tops: Vec<String> = results
            .into_iter()
            .flatten()
            .map(|&r| path_of(&self.seen[r]))
            .collect();
        tops.sort();
        // Go's subtests are results of the test too: only the test is wanted.
        let mut last: Option<String> = None;
        for top in tops {
            let below = format!("{top}{SEP}");
            if last.as_ref().is_some_and(|l| below.starts_with(l.as_str())) {
                continue;
            }
            let from = self
                .paths
                .partition_point(|(p, _)| p.as_str() < below.as_str());
            for (p, r) in self.paths[from..]
                .iter()
                .take_while(|(p, _)| p.starts_with(&below))
            {
                let s = &self.seen[*r];
                out.of.push(Reported {
                    path: p[below.len()..].to_string(),
                    outcome: s.outcome,
                    hollow: self.hollow[*r],
                    times: s.times,
                });
            }
            last = Some(below);
        }
        if language != Some(Language::Go) {
            add_those_around(&mut out.of);
        }
        out.all = self.whole && (self.lists_all || !out.of.is_empty());
        out
    }
}

/// Whether a reported path is that of the subtest `path`, of which a part is
/// computed.
fn is_at(path: &[Option<String>], reported: &str, go: bool) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return reported.is_empty();
    };
    let after = |tail: &str| match tail.strip_prefix(SEP) {
        Some(tail) => !rest.is_empty() && is_at(rest, tail, go),
        None => tail.is_empty() && rest.is_empty(),
    };
    match first {
        Some(name) => {
            let name = reported_as(name, go);
            reported.strip_prefix(name.as_str()).is_some_and(|tail| {
                let number = tail.strip_prefix('#').filter(|_| go);
                let number = number.map(|n| n.trim_start_matches(|c: char| c.is_ascii_digit()));
                (!(name.is_empty() && number.is_none()) && after(tail)) || number.is_some_and(after)
            })
        }
        None => {
            let ends = reported.match_indices(SEP).map(|(i, _)| i);
            ends.chain([reported.len()])
                .any(|end| end > 0 && after(&reported[end..]))
        }
    }
}

/// What the results say of each requirement that a tag gives to subtests:
/// only what is not simply that they passed.
pub(super) fn judge(
    focuses: &[Focus],
    results: &Results<'_>,
    own: &[Own],
    tests: &[TestCase],
    languages: &[Option<Language>],
) -> (Said, Notes) {
    let mut notes = Notes::new();
    let mut children: BTreeMap<usize, Children> = BTreeMap::new();
    let mut rows: BTreeMap<usize, (Rows, OnceCell<bool>, OnceCell<Missing>)> = BTreeMap::new();
    let mut unnamed: BTreeMap<super::Place<'_>, Rows> = BTreeMap::new();
    let mut out = Said::new();
    for f in focuses {
        let (Some(own), Some(&language)) = (own.get(f.test), languages.get(f.test)) else {
            continue;
        };
        if let Row::Case(case) = &f.row {
            let of = [&own.sure, &own.heirs, &own.weak];
            let of = || of.into_iter().flatten().map(|&r| &results.seen[r]);
            let test = Some(&tests[f.test]);
            let new = || (Rows::new(of(), test), OnceCell::new(), OnceCell::new());
            let (own, others, missing) = &*rows.entry(f.test).or_insert_with(new);
            let places = results.cases.of.get(&f.test).into_iter().flatten();
            for p in places.clone() {
                let of = || {
                    results
                        .cases
                        .at
                        .get(p)
                        .into_iter()
                        .flatten()
                        .map(|&r| &results.seen[r])
                };
                unnamed.entry(*p).or_insert_with(|| Rows::new(of(), None));
            }
            let all: Vec<&Rows> = [own]
                .into_iter()
                .chain(places.map(|p| &unnamed[p]))
                .collect();
            // What a tag that may be about the test asks of the row is only
            // what the results show of it.
            let shown = || case.or_test.is_none() || all.iter().any(|r| r.name_rows(&case.table));
            let key = || (f.test, f.id.to_ascii_lowercase());
            if let Some((said, why)) = says_of_row(case, &all, others) {
                let known = said == Observation::Ignored || case.skipped && shown();
                match case.or_test.is_none() || known {
                    true => put(&mut out, f, (said, why)),
                    false => drop(notes.insert(key(), why)),
                }
            } else if results.whole && !all.iter().any(|r| r.of_row(case).is_some()) {
                match missing.get_or_init(|| Missing::of(&case.table, &all)) {
                    Missing::None if !case.unread => {}
                    // A tag on `[MemberData]` is about all that are more.
                    _ if case.words.is_empty() && case.table.elsewhere && !case.unread => {}
                    Missing::Only(line) if *line == case.line && results.complete => {
                        put(&mut out, f, (Observation::Ignored, did_not_run(case)));
                    }
                    _ if !shown() => {}
                    _ => {
                        let why = format!(
                            "The results name fewer cases of the table than it has rows, or it has rows from elsewhere, and they do not tell whether the row on line {} that the tag is about ran. Put its values in the title of the test, or give the row a test of its own{}",
                            case.line,
                            or_test(case)
                        );
                        notes.insert(key(), why);
                    }
                }
            }
            continue;
        }
        let known = children.entry(f.test).or_insert_with(|| {
            let mut of = results.children(own, language);
            of.index(&f.written, language == Some(Language::Go));
            of
        });
        let said = match (&f.row, unchecked(f)) {
            (Row::Inputs(line, seeded), _) => says_of_inputs((*line, *seeded), known),
            (Row::Handed(of), _) => says_of_handed(of, known, language == Some(Language::Go)),
            (_, Some(why)) => Some((Observation::Ambiguous, why)),
            (_, None) => says(f, known, language),
        };
        if let Some(said) = said {
            put(&mut out, f, said);
        }
    }
    (out, notes)
}

/// What the results say of a fuzz target. `go test` runs it once for each of
/// its inputs, as a subtest, and passes it without any.
fn says_of_inputs((line, seeded): (usize, bool), of: &Children) -> Option<(Observation, String)> {
    if of.of.iter().any(|c| c.outcome == Outcome::Passed) || !of.all && seeded {
        return None;
    }
    let what = format!("the fuzz target on line {line} that the tag is about");
    Some(match (of.all, seeded && of.of.is_empty()) {
        (true, false) => (
            Observation::Ignored,
            format!("{what} did not run with any input. Give it one with `f.Add`"),
        ),
        (true, true) => (
            Observation::Ambiguous,
            format!(
                "the results name no input that {what} ran with. Run its inputs with `go test -v`, without `-fuzz`"
            ),
        ),
        (false, _) => (Observation::Ambiguous, no_input(line)),
    })
}

/// What the results say of a subtest that is started by the function which the
/// line of a tag calls. Only those can be it that the test does not write
/// itself.
fn says_of_handed(of: &Handed, all: &Children, go: bool) -> Option<(Observation, String)> {
    let line = of.line;
    let others = || all.of.iter().zip(&all.written).filter(|(_, own)| !**own);
    let ran = |c: &Reported| c.outcome == Outcome::Passed && !c.hollow;
    // By a part of their path that is one of the names.
    let mut at: BTreeSet<usize> = BTreeSet::new();
    for name in &of.names {
        let name = reported_as(name, go);
        let near = letters(&name);
        let parts = all.parts(go);
        at.extend(parts.get(&name).into_iter().flatten());
        at.extend(
            parts
                .get(&near)
                .filter(|_| !near.is_empty())
                .into_iter()
                .flatten(),
        );
    }
    let named: Vec<&Reported> = at
        .into_iter()
        .filter(|i| !all.written[*i])
        .map(|i| &all.of[i])
        .collect();
    let advice = "Start the subtest in the test itself, or make it a test of its own";
    if !named.is_empty() {
        let count = named.iter().filter(|c| ran(c)).count();
        return match count {
            0 => Some((
                Observation::Ignored,
                format!(
                    "the subtest `{}` that is started from line {line}, which the tag is about, did not run",
                    crate::exec::redact_secrets(&named[0].path)
                ),
            )),
            _ if count == named.len() || of.perhaps => None,
            _ => Some((
                Observation::Ambiguous,
                format!(
                    "the results name several subtests that line {line}, which the tag is about, can have started, and not all of them ran. {advice}"
                ),
            )),
        };
    }
    // That it starts one at all is not known, and nothing says so.
    if of.perhaps {
        return None;
    }
    let unclear = |what: &str| {
        let why = format!(
            "line {line}, which the tag is about, leaves it to a function to start the subtest, and {what}. {advice}"
        );
        Some((Observation::Ambiguous, why))
    };
    let lost = all.lost.get_or_init(|| {
        let mut all = all.of.iter().zip(&all.written);
        all.position(|(c, own)| !own && !ran(c))
    });
    if let Some(c) = lost.map(|i| &all.of[i]) {
        return unclear(&format!(
            "the subtest `{}`, which can be that one, did not run",
            crate::exec::redact_secrets(&c.path)
        ));
    }
    if others().next().is_some() {
        return None;
    }
    match all.all {
        true if of.surely => unclear("the results name none that it can have started"),
        false if of.may_skip => unclear("the results do not say whether it ran"),
        _ => None,
    }
}

fn no_input(line: usize) -> String {
    format!(
        "the results do not say whether the fuzz target on line {line} that the tag is about had an input. Call `f.Add` first in it, without a condition, or run `go test -v`"
    )
}

/// Keeps the worst of several tags.
fn put(out: &mut Said, f: &Focus, said: (Observation, String)) {
    let key = (f.test, f.id.to_ascii_lowercase());
    match out.get(&key) {
        Some((Observation::Ignored, _)) => {}
        _ => drop(out.insert(key, said)),
    }
}

/// What the results say of a row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowState {
    Ran,
    Skipped,
    /// It has the values of two rows, and one of these was skipped.
    Unclear,
}

/// Results of the rows of a test's table, or of all tables of a class.
struct Rows {
    /// Each name, and what became of it.
    names: Vec<Name>,
    /// By their values, and by these with the last part of a constant alone.
    by_words: HashMap<Vec<String>, RowState>,
    /// By the number of the row, where each name has one.
    by_number: HashMap<usize, RowState>,
}

/// The name of a result.
struct Name {
    /// The values in it, as each reporter would write them.
    values: Vec<Vec<String>>,
    /// All of its words, but for the number of the row.
    words: HashSet<String>,
    number: Option<usize>,
    /// It was skipped, and did not run in another run either.
    skipped: bool,
    /// How many results have it.
    times: usize,
}

/// The number of a row in its name: `case_2`, `[2] 5, 0`.
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\b|\btest_)case_\d+|^\[\d+\]|#\d+").expect("a pattern"));

/// `case_2` and `case_2_large` of rstest, `test_case_2_large` of test_case,
/// behind the name of the test.
static CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:test_)?case_(\d+)(?:_|::|$)").expect("a pattern"));

/// `case_2` in `tests::refunds::case_2`: what stands behind the name of a test
/// in Rust. A module or the test can be called `case_1` as well.
fn behind<'a>(name: &'a str, test: &TestCase) -> Option<&'a str> {
    let own = [test.scope.as_slice(), std::slice::from_ref(&test.name)].concat();
    let own = own.join("::") + "::";
    let mut at = name.rmatch_indices(own.as_str());
    let (at, _) = at.find(|(at, _)| *at == 0 || name[..*at].ends_with("::"))?;
    Some(&name[at + own.len()..])
}

impl Rows {
    /// The results of `test`. Of those without one, two of one name can be of
    /// two tests.
    fn new<'a>(all: impl Iterator<Item = &'a Seen<'a>>, test: Option<&TestCase>) -> Self {
        let unnamed = test.is_none();
        let mut by_name: BTreeMap<&str, (bool, bool, bool)> = BTreeMap::new();
        let mut times: BTreeMap<&str, usize> = BTreeMap::new();
        for r in all {
            *times.entry(r.name).or_default() += r.times.max(1);
            let (ran, skipped, both) = by_name.entry(r.name).or_default();
            *ran |= r.outcome != Outcome::Ignored && r.both.is_none();
            *skipped |= r.outcome == Outcome::Ignored;
            *both |= r.both.is_some();
        }
        let mut out = Self {
            names: Vec::new(),
            by_words: HashMap::new(),
            by_number: HashMap::new(),
        };
        for (name, (ran, skipped, both)) in by_name {
            let state = match ran {
                true => RowState::Ran,
                false if unnamed && both => RowState::Unclear,
                false => RowState::Skipped,
            };
            // `refunds(2, 4)`, `[2] 2, 4`, `refunds::two`.
            let values = [
                name.split_once(['(', '[']).filter(|_| !unnamed),
                name.split_once("] "),
                name.rsplit_once("::").filter(|_| !unnamed),
            ];
            let mut all: Vec<Vec<String>> = Vec::new();
            for (_, v) in values.into_iter().flatten() {
                let words = words(v);
                let last = last_parts(&words);
                if last != words {
                    all.push(last);
                }
                all.push(words);
            }
            let add = |known: &mut RowState| {
                if *known != state {
                    *known = match unnamed {
                        true => RowState::Unclear,
                        false => RowState::Skipped,
                    };
                }
            };
            for words in &all {
                add(out.by_words.entry(words.clone()).or_insert(state));
            }
            let number = test.and_then(|t| CASE.captures(behind(name, t)?));
            let number = number.and_then(|c| c[1].parse().ok());
            if let Some(n) = number {
                add(out.by_number.entry(n).or_insert(state));
            }
            out.names.push(Name {
                values: all,
                words: words(&NUMBER.replace(name, " ")).into_iter().collect(),
                number,
                skipped: skipped && !ran,
                times: times.get(name).copied().unwrap_or(1),
            });
        }
        // Before 3.4, test_case gave no numbers, and a case can be called so.
        if out.names.iter().any(|n| n.number.is_none()) {
            out.by_number.clear();
        }
        out
    }

    /// What became of a row, by its number or its values.
    fn of_row(&self, case: &Case) -> Option<RowState> {
        match case.number.filter(|_| !self.by_number.is_empty()) {
            Some(n) => self.by_number.get(&n).copied(),
            None => self.of(&case.words),
        }
    }

    fn of(&self, words: &Vec<String>) -> Option<RowState> {
        let of = self.by_words.get(words);
        let of = of.or_else(|| self.by_words.get(&last_parts(words)));
        of.filter(|_| !words.is_empty()).copied()
    }

    /// Whether one of the results is seen to be a row of the table.
    fn name_rows(&self, table: &Table) -> bool {
        let is_row = |words: &Vec<String>| table.known.contains(words);
        !self.by_number.is_empty() || self.names.iter().any(|n| n.values.iter().any(is_row))
    }

    /// Whether the source tells that those that were skipped are other rows
    /// than one that is not found here: they have the values of these, or as
    /// many are marked, and nobody knows which it was when a marked one ran.
    fn are_others(&self, table: &Table) -> bool {
        let ran = |words: &Vec<String>| self.of(words) == Some(RowState::Ran);
        let mut skipped = self.names.iter().filter(|n| n.skipped);
        let count = skipped.clone().count();
        skipped.all(|n| n.values.iter().any(|w| table.known.contains(w)))
            || !table.unsure && count == table.marked.len() && !table.marked.iter().any(ran)
    }
}

fn did_not_run(case: &Case) -> String {
    format!(
        "the row on line {} that the tag is about did not run{}",
        case.line,
        or_test(case)
    )
}

/// What to do when a tag above the first row is about the test.
fn or_test(case: &Case) -> String {
    case.or_test.map_or_else(String::new, |place| {
        format!(
            ". A tag above the first row can be about that row alone; if it is about the whole test, put it {place}"
        )
    })
}

/// Which rows of a table the results do not name.
enum Missing {
    /// There are as many results as rows, whatever they are called.
    None,
    /// Only the row on this line: the results name each other one once, by
    /// values that no second row has, and nothing else.
    Only(usize),
    /// Some, or rows from elsewhere are among the results.
    Some,
}

impl Missing {
    fn of(table: &Table, all: &[&Rows]) -> Self {
        let rows = &table.rows;
        let by_number = table.by_number && all.iter().all(|r| !r.by_number.is_empty());
        // The row that alone has these values, or this word.
        let mut of_values: HashMap<Vec<String>, Option<usize>> = HashMap::new();
        let mut of_word: HashMap<&str, Option<usize>> = HashMap::new();
        for (i, (_, words)) in rows.iter().enumerate() {
            let alone = |of: &mut Option<usize>| *of = of.filter(|of| *of == i);
            alone(of_values.entry(last_parts(words)).or_insert(Some(i)));
            for w in words {
                alone(of_word.entry(w).or_insert(Some(i)));
            }
        }
        let row_of = |name: &Name| -> Option<usize> {
            if by_number {
                return name.number.and_then(|n| n.checked_sub(1));
            }
            let by_values = |v: &Vec<String>| of_values.get(&last_parts(v)).copied().flatten();
            let by_word = || {
                let of = name.words.iter().filter_map(|w| *of_word.get(w.as_str())?);
                let of: HashSet<usize> = of.collect();
                of.iter().next().copied().filter(|_| of.len() == 1)
            };
            let known = name.values.iter().filter(|v| !v.is_empty());
            let known = known.filter_map(by_values).next().or_else(by_word);
            known.filter(|_| !table.numbered)
        };
        let names: Vec<(Option<usize>, usize)> = all
            .iter()
            .flat_map(|r| r.names.iter().map(|n| (row_of(n), n.times)))
            .collect();
        // One title for all, and not one row in two shards.
        let results = match names[..] {
            [] => return Self::None,
            [(None, times)] => times,
            _ => names.len(),
        };
        if results >= rows.len() && !table.elsewhere {
            return Self::None;
        }
        // Each other row has one result.
        let mut left: HashSet<usize> = (0..rows.len()).collect();
        let is_one = |&(row, times): &(Option<usize>, usize)| {
            times == 1 && row.is_some_and(|row| left.remove(&row))
        };
        match names
            .iter()
            .all(is_one)
            .then(|| Vec::from_iter(left))
            .as_deref()
        {
            Some([row]) => Self::Only(rows[*row].0),
            _ => Self::Some,
        }
    }
}

/// What the results say of one row: nothing when it ran, whatever its mark
/// says, or when no row was skipped that it can be.
/// `others` is what [`Rows::are_others`] says of them all, once for a table.
fn says_of_row(
    case: &Case,
    all: &[&Rows],
    others: &OnceCell<bool>,
) -> Option<(Observation, String)> {
    let is = |state| all.iter().any(|r| r.of_row(case) == Some(state));
    if is(RowState::Ran) && case.checks != Checks::Nothing {
        return None;
    }
    if let Some(why) = marked(case).or_else(|| nothing_in(case)) {
        return Some((Observation::Ambiguous, why));
    }
    if is(RowState::Skipped) {
        return Some((Observation::Ignored, did_not_run(case)));
    }
    let others = || {
        // Each name has its number, and none that of this row.
        case.number.is_some() && all.iter().all(|r| !r.by_number.is_empty())
            || *others.get_or_init(|| all.iter().all(|r| r.are_others(&case.table)))
    };
    if !is(RowState::Unclear) && others() {
        return None;
    }
    Some((
        Observation::Ambiguous,
        format!(
            "a row of its table was skipped, and the results do not tell whether that is the one on line {} that the tag is about. Give the row a test of its own, or {}",
            case.line,
            match case.or_test {
                Some(place) => format!("put the tag {place}, when any row is enough"),
                None => "put the tag above the test when any row is enough".into(),
            }
        ),
    ))
}

/// Why a row that is not seen to have run is no evidence.
fn marked(case: &Case) -> Option<String> {
    case.skipped.then(|| {
        format!(
            "the row on line {} that the tag is about is marked as skipped. Let it run, or put the tag on a row that does{}",
            case.line,
            or_test(case)
        )
    })
}

/// Why a row whose function checks nothing is no evidence.
fn nothing_in(case: &Case) -> Option<String> {
    (case.checks == Checks::Nothing).then(|| {
        format!(
            "no check was found in what runs for the row on line {} that the tag is about. Assert in its function or in a helper that it calls, or put the tag above the test when any row is enough",
            case.line
        )
    })
}

/// What the tag is about, for people.
fn called(f: &Focus) -> String {
    let name = |s: &Subtest| {
        let names: Option<Vec<&str>> = s.path.iter().map(Option::as_deref).collect();
        names.map(|n| format!("`{}`", crate::exec::redact_secrets(&n.join("/"))))
    };
    if let Row::Case(case) = &f.row {
        return format!("the row on line {} that the tag is about", case.line);
    }
    match &f.of[..] {
        [one] => match name(one) {
            Some(name) => format!("the subtest {name} that the tag is about"),
            None => format!("the subtest on line {} that the tag is about", one.line),
        },
        [first, ..] => format!(
            "the subtests from line {} on that the tag is about",
            first.line
        ),
        [] => String::new(),
    }
}

/// Why the subtests of a tag are no evidence whatever their result, if so.
pub(super) fn unchecked(f: &Focus) -> Option<String> {
    if let Row::Inputs(line, false) = f.row {
        return Some(no_input(line));
    }
    if let Row::Case(case) = &f.row {
        // Without results of rows, one that may be about the test is.
        let marked = marked(case).filter(|_| case.or_test.is_none());
        return marked.or_else(|| nothing_in(case));
    }
    (!f.of.is_empty() && f.of.iter().all(|s| s.checks == Checks::Nothing))
        .then(|| {
            format!(
                "no check was found in {}. Assert in the subtest or in a helper that it calls, or put the tag above the test when the test checks the result",
                called(f)
            )
        })
}

/// What is not known of the subtests of a tag: whether one that counts for it
/// can fail at all.
pub(super) fn unread(f: &Focus) -> Option<String> {
    let of = |s: &Subtest| match (&s.checks, &s.outside) {
        (Checks::Unknown(what), _) => Some(what.clone()),
        // Its own subtests can all have been skipped.
        (Checks::Found, Some(Checks::Unknown(what))) if s.may_skip => Some(what.clone()),
        _ => None,
    };
    let of_row = match &f.row {
        Row::Case(case) => match &case.checks {
            Checks::Unknown(what) => Some(what.clone()),
            _ => None,
        },
        _ => f.of.iter().find_map(of),
    };
    let what = of_row?;
    let called = called(f);
    Some(match what {
        Unread::Body => format!(
            "what {called} runs was not found, so it is not known whether it checks anything. Write its body in the subtest, or name one function of this project there"
        ),
        Unread::Within(what) => format!(
            "no check was found in {called}, and it is not known whether `{}` can fail it. Assert in the subtest, or in a function of this project that it calls by its name",
            crate::exec::redact_secrets(&what)
        ),
        Unread::Beside(what, path) => format!(
            "no check was found in {called} but `{}` in {path}, and it is not known whether that is a helper of the tests or a part of what they test. Assert in the subtest, or keep the helpers of the tests where test code is (`test/`, `tests/`)",
            crate::exec::redact_secrets(&what)
        ),
        Unread::TooMuch(what) => format!(
            "{called} runs more than {what}, so it is not known whether it checks anything. Assert in the subtest itself"
        ),
    })
}

fn says(
    f: &Focus,
    children: &Children,
    language: Option<Language>,
) -> Option<(Observation, String)> {
    let go = language == Some(Language::Go);
    let skipped = || {
        let why = format!("{} did not run", called(f));
        Some((Observation::Ignored, why))
    };
    let unclear = || {
        let why = format!(
            "the results do not say whether {} ran. Use an output that names subtests, or make it a test of its own",
            called(f)
        );
        Some((Observation::Ambiguous, why))
    };
    let checked = || f.of.iter().filter(|s| s.checks != Checks::Nothing);
    // One whose own subtests were all skipped did what it checks itself.
    let passed = |s: &Subtest, c: &Reported| {
        c.outcome == Outcome::Passed && !(c.hollow && s.outside == Some(Checks::Nothing))
    };
    let at = |path: &[Option<String>], computed: bool| match joined(path, go) {
        Some(path) => children.called(&path),
        None => children.computed(path, computed, go),
    };
    // The row of a table that says its name.
    let mut of_row: Vec<(&Subtest, &Reported)> = Vec::new();
    let (name, names) = match &f.row {
        Row::Named(name) if go && name.is_empty() => (NAMELESS, vec![""]),
        Row::Named(name) => (&**name, vec![&**name]),
        Row::Has(names) => ("", names.iter().map(String::as_str).collect()),
        Row::Case(_) | Row::Inputs(..) | Row::Handed(_) | Row::Unknown => ("", Vec::new()),
    };
    for s in checked() {
        for text in &names {
            let mut path = s.path.clone();
            if let Some(last) = path.last_mut() {
                *last = Some(squeeze(text));
            }
            // What the source calls so elsewhere is not the row's.
            let written = || joined(&path, go).is_some_and(|p| children.times.contains_key(&p));
            if name.is_empty() && written() {
                continue;
            }
            of_row.extend(at(&path, false).into_iter().map(|c| (s, c)));
        }
    }
    let of_that_name = || {
        let why = format!(
            "the subtest `{}` that the tag is about did not run",
            crate::exec::redact_secrets(&squeeze(name))
        );
        Some((Observation::Ignored, why))
    };
    if !of_row.is_empty() {
        let ran = of_row.iter().filter(|(s, c)| passed(s, c)).count();
        return match ran {
            0 if name.is_empty() => skipped(),
            0 => of_that_name(),
            // Which of them is the row's is not known, or several are.
            _ if ran < of_row.len() => unclear(),
            _ => None,
        };
    }
    // The runner says that one around it was skipped.
    let below_a_skip = |s: &Subtest| {
        (1..s.path.len()).any(|n| {
            let around = at(&s.path[..n], true);
            !around.is_empty() && around.iter().all(|c| c.outcome == Outcome::Ignored)
        })
    };
    if !name.is_empty() && checked().all(below_a_skip) {
        return of_that_name();
    }
    if children.all && !name.is_empty() {
        return (children.tells(name) && !children.numbered)
            .then(of_that_name)
            .flatten();
    }
    let mut any = false;
    let mut all = true;
    let mut found = false;
    let mut twice = false;
    let mut gone = true;
    for s in checked() {
        let mut of = at(&s.path, true);
        if of.is_empty() {
            // JUnit names some by their number.
            let number = s.nth.map(|n| format!("[{}]", n + 1));
            let by_number = number.and_then(|n| children.exact.get(&n));
            of.extend(by_number.into_iter().flatten().map(|&i| &children.of[i]));
        }
        found |= !of.is_empty();
        any |= of.iter().any(|c| passed(s, c));
        all &= of.iter().all(|c| passed(s, c));
        // The runner names its siblings and not this one. A name without
        // letters that it may write in another way proves nothing.
        let told = || {
            (!children.numbered || s.nth.is_some())
                && (s.path.iter().flatten()).all(|n| go && n.is_empty() || children.tells(n))
        };
        gone &= !of.is_empty() || (children.all && told()) || below_a_skip(s);
        // Two that the source gives the same name.
        twice |= joined(&s.path, go)
            .and_then(|p| children.times.get(&p))
            .is_some_and(|n| *n > 1)
            && of.iter().map(|c| c.times).sum::<usize>() > 0;
    }
    if any && (all || !twice) {
        return None;
    }
    if any {
        return unclear();
    }
    if found || (gone && checked().next().is_some()) {
        return skipped();
    }
    // Nothing names them: what cannot skip ran with its test, where that is
    // listed.
    (!children.all && checked().any(|s| s.may_skip))
        .then(unclear)
        .flatten()
}
