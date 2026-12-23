//! What the results say of the subtests that a tag is about.

use super::{Outcome, Own, Seen, is_subtest, is_unknown_subtest, squeeze};
use crate::analyzer::subtests::{Focus, Subtest, go_name};
use crate::language::Language;
use crate::observed::Observation;
use std::collections::{BTreeMap, HashMap};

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
    times: usize,
}

/// The subtests of `test` that the results name, and whether they name all
/// that ran.
struct Children {
    of: Vec<Reported>,
    all: bool,
}

pub(super) struct Results<'a> {
    pub seen: &'a [Seen<'a>],
    pub hollow: &'a [bool],
    /// The paths of `seen`, sorted, with their places.
    pub paths: Vec<(String, usize)>,
    /// The runner prints every subtest: `go test -v`, TAP.
    pub lists_all: bool,
}

impl Results<'_> {
    fn children(&self, own: &Own, language: Option<Language>) -> Children {
        let mut out = Children {
            of: Vec::new(),
            all: false,
        };
        let results = [&own.sure, &own.heirs, &own.weak, &own.subtests];
        for &r in results.into_iter().flatten() {
            let r = &self.seen[r];
            let mut add = |path: &str| {
                out.of.push(Reported {
                    path: path.to_string(),
                    outcome: r.outcome,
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
        out.all = match language {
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
                // One whose own subtests were all skipped is told by those.
                let outcome = if self.hollow[*r] {
                    Outcome::Ignored
                } else {
                    s.outcome
                };
                out.of.push(Reported {
                    path: p[below.len()..].to_string(),
                    outcome,
                    times: s.times,
                });
            }
            last = Some(below);
        }
        out.all = self.lists_all || !out.of.is_empty();
        out
    }
}

/// Whether a reported path is that of the subtest `path`; Go numbers those
/// with the same name (`a#01`).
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
            // A `/` in a name looks like a subtest of a subtest.
            let name = if go {
                go_name(name).replace('/', &SEP.to_string())
            } else {
                name.clone()
            };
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
        let known = children
            .entry(f.test)
            .or_insert_with(|| results.children(own, language));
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
        .then(|| format!("no assertion was found in {}", called(f)))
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
    // One that is told by those in it.
    let passed = |c: &Reported| c.outcome == Outcome::Passed;
    let of = |s: &Subtest| -> Vec<&Reported> {
        let named = s.path.iter().all(Option::is_some);
        let exact: Vec<&Reported> = children
            .of
            .iter()
            .filter(|c| is_at(&s.path, &c.path, go))
            .filter(|c| named || !f.written.iter().any(|w| is_at(w, &c.path, go)))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        // JUnit names some by their number.
        let number = s.nth.map(|n| format!("[{}]", n + 1));
        let by_number = |c: &&Reported| Some(&c.path) == number.as_ref();
        children.of.iter().filter(by_number).collect()
    };
    // The row of a table that says its name.
    if !f.row.is_empty() {
        for text in &f.row {
            let text = squeeze(text);
            let named: Vec<&Reported> = checked()
                .flat_map(|s| {
                    let mut path = s.path.clone();
                    if let Some(last) = path.last_mut() {
                        *last = Some(text.clone());
                    }
                    let at = move |c: &&Reported| is_at(&path, &c.path, go);
                    children.of.iter().filter(at).collect::<Vec<_>>()
                })
                .collect();
            if !named.is_empty() {
                return if named.iter().all(|c| passed(c)) {
                    None
                } else if named.iter().any(|c| passed(c)) {
                    unclear()
                } else {
                    let why = format!(
                        "the subtest `{}` that the tag is about did not run",
                        crate::exec::redact_secrets(&text)
                    );
                    Some((Observation::Ignored, why))
                };
            }
        }
    }
    let mut any = false;
    let mut all = true;
    let mut found = false;
    let mut twice = false;
    for s in checked() {
        let of = of(s);
        found |= !of.is_empty();
        any |= of.iter().any(|c| passed(c));
        all &= of.iter().all(|c| passed(c));
        // Two that the source gives the same name.
        twice |= s.path.iter().all(Option::is_some)
            && f.written.iter().filter(|w| **w == s.path).count() > 1
            && of.iter().map(|c| c.times).sum::<usize>() > 0;
    }
    if any && (all || !twice) {
        return None;
    }
    if any {
        return unclear();
    }
    if found || children.all {
        return skipped();
    }
    // Nothing names them: what cannot skip ran with its test.
    checked().any(|s| s.may_skip).then(unclear).flatten()
}
