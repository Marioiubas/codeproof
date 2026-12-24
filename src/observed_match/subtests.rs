//! What the results say of the subtests that a tag is about.

use super::{ONLY_AS_SUITE, Outcome, Own, Seen, is_subtest, is_unknown_subtest, squeeze};
use crate::analyzer::subtests::{Focus, Path, Row, Subtest, go_name};
use crate::language::Language;
use crate::observed::Observation;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Between the names of a path.
pub(super) const SEP: char = '\u{1f}';

/// What is said of a requirement of a test, where it is not what the test
/// itself says.
pub(super) type Said = HashMap<(usize, String), (Observation, String)>;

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
    /// Still to be done.
    todo: bool,
    /// Whether it was skipped itself is not known.
    unsure: bool,
}

/// The subtests of a test that the results name, and whether they name all
/// that ran.
#[derive(Default)]
struct Children {
    of: Vec<Reported>,
    all: bool,
    /// They have numbers for names: `payments()[2]`.
    numbered: bool,
    /// Nothing else shows that their test ran.
    as_suite: bool,
    /// Their places by path, and by its letters and digits alone.
    exact: HashMap<String, Vec<usize>>,
    loose: HashMap<String, Vec<usize>>,
    /// Those with a name that the source writes.
    written: Vec<bool>,
    /// How often the source writes a name.
    times: HashMap<String, usize>,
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

/// A `/` in a name looks like a subtest of a subtest in Go.
fn reported_as(name: &str, go: bool) -> String {
    if go {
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
        number.map_or(p, |(name, _)| name).to_string()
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
/// end or are still to be done (`told`: none was).
fn add_those_around(of: &mut Vec<Reported>, told: bool) {
    let known: HashSet<&str> = of.iter().map(|c| c.path.as_str()).collect();
    // Whether something in them ran, or else is still to be done.
    let mut around: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for c in of.iter() {
        let live = c.outcome != Outcome::Ignored && !c.hollow;
        let mut path = c.path.as_str();
        while let Some((above, _)) = path.rsplit_once(SEP) {
            match around.get_mut(above) {
                Some((ran, todo)) if (*ran || !live) && (*todo || !c.todo) => break,
                Some((ran, todo)) => {
                    *ran |= live;
                    *todo |= c.todo;
                }
                None => drop(around.insert(above, (live, c.todo))),
            }
            path = above;
        }
    }
    around.retain(|path, _| !known.contains(path));
    let around: Vec<Reported> = around
        .into_iter()
        .map(|(path, (ran, todo))| Reported {
            path: path.to_string(),
            outcome: Outcome::Passed,
            hollow: !ran,
            times: 1,
            todo: false,
            unsure: !told || (todo && !ran),
        })
        .collect();
    of.extend(around);
}

impl Children {
    /// Makes the lists of names, for the paths that the source writes.
    fn index(&mut self, written: &[Path], go: bool) {
        for (i, c) in self.of.iter().enumerate() {
            let mut add = |key: String| {
                let of = self.exact.entry(key).or_default();
                if of.last() != Some(&i) {
                    of.push(i);
                }
            };
            add(c.path.clone());
            if go && c.path.contains('#') {
                add(without_numbers(&c.path));
            }
            let loose = letters(&c.path);
            if !loose.is_empty() {
                self.loose.entry(loose).or_default().push(i);
            }
        }
        for path in written.iter().filter_map(|p| joined(p, go)) {
            *self.times.entry(path).or_default() += 1;
        }
        self.written = vec![false; self.of.len()];
        for (path, times) in &self.times {
            // One more than are written has a name that is computed.
            for &i in self.exact.get(path).into_iter().flatten().take(*times) {
                self.written[i] = true;
            }
        }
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
    /// Node's JUnit reports list each test that was skipped.
    pub tells_suites: bool,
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
                    todo: false,
                    unsure: false,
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
        let mut mine = own.sure.iter().chain(&own.heirs).peekable();
        out.as_suite = mine.peek().is_some() && mine.all(|&r| self.seen[r].as_suite);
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
                    todo: s.todo,
                    unsure: s.unsure,
                });
            }
            last = Some(below);
        }
        if language != Some(Language::Go) {
            add_those_around(&mut out.of, self.tells_suites);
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
    languages: &[Option<Language>],
) -> Said {
    let mut children: BTreeMap<usize, Children> = BTreeMap::new();
    let mut out = Said::new();
    for f in focuses {
        let (Some(own), Some(&language)) = (own.get(f.test), languages.get(f.test)) else {
            continue;
        };
        let known = children.entry(f.test).or_insert_with(|| {
            let mut of = results.children(own, language);
            of.index(&f.written, language == Some(Language::Go));
            of
        });
        let said = match unchecked(f) {
            Some(why) => Some((Observation::Ambiguous, why)),
            None => says(f, known, language),
        };
        if let Some(said) = said {
            // The worst of several tags.
            let key = (f.test, f.id.to_ascii_lowercase());
            match out.get(&key) {
                Some((Observation::Ignored, _)) => {}
                _ => drop(out.insert(key, said)),
            }
        }
    }
    out
}

/// What the tag is about, for people.
fn called(f: &Focus) -> String {
    let name = |s: &Subtest| {
        let names: Option<Vec<&str>> = s.path.iter().map(Option::as_deref).collect();
        names.map(|n| format!("`{}`", crate::exec::redact_secrets(&n.join("/"))))
    };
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
    (!f.of.is_empty() && f.of.iter().all(|s| s.checks == Some(false)))
        .then(|| {
            format!(
                "no check was found in {}. Assert in the subtest or in a helper that it calls, or put the tag above the test when the test checks the result",
                called(f)
            )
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
    let checked = || f.of.iter().filter(|s| s.checks != Some(false));
    // One whose own subtests were all skipped did what it checks itself.
    let passed = |s: &Subtest, c: &Reported| {
        c.outcome == Outcome::Passed && !c.unsure && !(c.hollow && s.only_holds)
    };
    let only_as_suite = || {
        let why = format!("{}: {ONLY_AS_SUITE}", called(f));
        Some((Observation::Ambiguous, why))
    };
    let at = |path: &[Option<String>], computed: bool| match joined(path, go) {
        Some(path) => children.called(&path),
        None => children.computed(path, computed, go),
    };
    // The row of a table that says its name.
    let mut of_row: Vec<(&Subtest, &Reported)> = Vec::new();
    let (name, names) = match &f.row {
        Row::Named(name) => (&**name, vec![&**name]),
        Row::Has(names) => ("", names.iter().map(String::as_str).collect()),
        Row::Unknown => ("", Vec::new()),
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
            0 if of_row.iter().any(|(_, c)| c.unsure) => only_as_suite(),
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
        return if children.tells(name) && !children.numbered {
            of_that_name()
        } else if children.as_suite {
            unclear()
        } else {
            None
        };
    }
    let mut any = false;
    let mut all = true;
    let mut found = false;
    let mut twice = false;
    let mut gone = true;
    let mut unsure = false;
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
        unsure |= of.iter().any(|c| c.unsure);
        // The runner names its siblings and not this one. A name without
        // letters that it may write in another way proves nothing.
        let told = || {
            (!children.numbered || s.nth.is_some())
                && s.path.iter().flatten().all(|n| children.tells(n))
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
    if unsure {
        return only_as_suite();
    }
    if found || (gone && checked().next().is_some()) {
        return skipped();
    }
    // Nothing names them: what cannot skip ran with its test, where that is
    // listed.
    (children.as_suite && checked().next().is_some()
        || !children.all && checked().any(|s| s.may_skip))
    .then(unclear)
    .flatten()
}
