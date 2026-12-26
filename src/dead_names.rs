//! Entries in the `tests` of a requirement that match no test.
//!
//! Such an entry was a test once, or is a mistake, and the other entries hide
//! it: the requirement stays VERIFIED although a part of its evidence is gone
//! (1.0.0-rc.9 audit). It is always named. The requirement becomes
//! INCONCLUSIVE only where the runner named every test that it ran, and this
//! one is not among them. The source does not show that: names are made by
//! macros, `setattr` or a file of cases. So:
//!
//! - the command starts one runner that is known, and it named the tests that
//!   passed, and none like it;
//! - the entry can only be the name of a test: no glob, path, `file::name` or
//!   tag. Of those it cannot be told whether they have to match;
//! - no test has a name that is put together when it runs and may be this one,
//!   none has a name that is a part of it (`test_a[1]` is a case), and it is
//!   no title of a suite;
//! - and it stands in no file that is not analysed: another language, another
//!   member of the workspace, or what `exclude` leaves out may well have it.

use crate::analyzer::ScannedFile;
use crate::config::RequirementSpec;
use crate::model::{ObservedTests, TestCase, TestRunSummary};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The entries that match nothing, and of each whether that is certain.
pub(crate) type DeadNames = BTreeMap<String, bool>;

/// An id as they are given to requirements: `AUTH-01`, `REQ_7`, `auth-7`. Not
/// `test_7` or `TestAdd2`.
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Z][A-Z0-9_-]*|[A-Za-z][A-Za-z0-9_-]*-)\d+$").expect("a pattern")
});

/// A larger file is data, and is not looked through.
const MAX_FILE: u64 = 8 * 1024 * 1024;

pub(crate) fn dead_names(
    root: &Path,
    specs: &[RequirementSpec],
    tests: &[TestCase],
    scanned: &[ScannedFile],
    run: Option<&TestRunSummary>,
) -> DeadNames {
    let observed = run.and_then(|r| r.observed_tests.as_ref());
    let names_all = run.is_some_and(crate::run_outcome::names_all);
    let entries: BTreeSet<&str> = specs
        .iter()
        .flat_map(|s| s.tests.iter().filter(|t| !t.eq_ignore_ascii_case(&s.id)))
        .map(String::as_str)
        .collect();
    let mut dead: DeadNames = BTreeMap::new();
    for entry in entries {
        let is_there = tests
            .iter()
            .any(|t| crate::matcher::entry_matches(t, entry))
            || observed.is_some_and(|o| names_it(o, entry));
        if !is_there {
            let is_id = ID.is_match(entry) || specs.iter().any(|s| s.id == *entry);
            let is_plain = !entry.contains(['*', '?', '/', '.'])
                && !entry.contains("::")
                && !entry.starts_with('@');
            dead.insert(
                entry.to_string(),
                names_all && is_plain && is_name(entry) && !is_id,
            );
        }
    }
    if dead.values().any(|certain| *certain) {
        leave_doubtful(root, &mut dead, tests, scanned, observed);
    }
    dead
}

/// Whether it can only be the name of a test. `slow` or `login` may be a tag, a
/// marker or a group, too.
fn is_name(entry: &str) -> bool {
    entry.contains(['_', ' ']) || entry.to_ascii_lowercase().contains("test")
}

/// Whether the results have this name: as it is, or behind the file, class or
/// suites that the runner puts before it.
fn names_it(o: &ObservedTests, entry: &str) -> bool {
    let ends = |name: &str| {
        name.strip_suffix(entry).is_some_and(|before| {
            !before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-'))
        })
    };
    let entry_is = format!(" {}", plain(entry));
    let listed = [&o.passed, &o.failed, &o.ignored].into_iter().flatten();
    let same = |name: &str| format!(" {}", plain(name)).ends_with(&entry_is);
    listed.map(String::as_str).any(|n| ends(n) || same(n))
        || o.located.iter().any(|r| {
            let whole = r.suites.iter().chain(&r.within).chain([&r.name]);
            let whole: Vec<&str> = whole.map(String::as_str).collect();
            ends(&r.name) || same(&whole.join(" "))
        })
}

/// The words of a name, however a runner joins them: Go calls the case `adds
/// zero` `TestAdd/adds_zero`.
fn plain(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

/// Whether the entry stands in a name of the results.
fn has_part(o: &ObservedTests, entry: &str) -> bool {
    let mut listed = [&o.passed, &o.failed, &o.ignored].into_iter().flatten();
    listed.any(|n| n.contains(entry))
        || o.located
            .iter()
            .flat_map(|r| r.suites.iter().chain([&r.name]))
            .any(|n| n.contains(entry))
}

fn leave_doubtful(
    root: &Path,
    dead: &mut DeadNames,
    tests: &[TestCase],
    scanned: &[ScannedFile],
    observed: Option<&ObservedTests>,
) {
    // git names the top without links.
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let analysed: HashSet<PathBuf> = scanned.iter().map(|f| root.join(&f.rel_path)).collect();
    let words: Vec<String> = tests.iter().map(|t| plain(&t.name)).collect();
    for (entry, certain) in dead.iter_mut().filter(|(_, c)| **c) {
        let of_entry = format!(" {} ", plain(entry));
        let is_part = |name: &String| !name.is_empty() && of_entry.contains(&format!(" {name} "));
        // A title, of a suite too, is a string.
        let title = ['"', '\'', '`'].map(|q| format!("{q}{entry}{q}"));
        let is_title = |f: &ScannedFile| title.iter().any(|t| f.source.contains(t.as_str()));
        *certain = !observed.is_some_and(|o| has_part(o, entry))
            && !words.iter().any(is_part)
            && !tests
                .iter()
                .any(|t| crate::observed_match::may_be_called(t, entry))
            && !scanned.iter().any(is_title);
    }
    let left: Vec<String> = dead
        .iter()
        .filter(|(_, c)| **c)
        .map(|(e, _)| e.clone())
        .collect();
    if left.is_empty() {
        return;
    }
    // One search of each file for all of them.
    let words: Vec<String> = left.iter().map(|e| regex::escape(e)).collect();
    let mut found: BTreeSet<String> = BTreeSet::new();
    let search = regex::bytes::RegexSet::new(&words);
    // Of a member of a workspace, the others too.
    let top = crate::git::top_and_prefix(&root).map_or_else(|| root.clone(), |(top, _)| top);
    let files = crate::artifact::project_files(&top);
    let (Ok(search), Ok(files)) = (search, files) else {
        dead.values_mut().for_each(|c| *c = false);
        return;
    };
    for rel in files {
        let path = top.join(&rel);
        if analysed.contains(&path) || is_text(&rel) {
            continue;
        }
        let size = std::fs::symlink_metadata(&path).map_or(0, |m| m.len());
        if size > MAX_FILE {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            found.extend(search.matches(&bytes).iter().map(|i| left[i].clone()));
        }
        if found.len() == left.len() {
            break;
        }
    }
    for entry in found {
        dead.insert(entry, false);
    }
}

/// What can name a test and hold none.
fn is_text(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        end.to_ascii_lowercase().as_str(),
        "md" | "rst" | "adoc" | "toml" | "xml" | "log" | "lock" | "html" | "csv" | "snap"
    )
}

/// What a requirement says of its dead entries: a reason for INCONCLUSIVE,
/// and a limitation.
pub(crate) fn told(dead: &DeadNames, spec: &RequirementSpec) -> [Option<String>; 2] {
    let of = |wanted: bool| {
        let names = spec.tests.iter().filter(|t| dead.get(*t) == Some(&wanted));
        let names: BTreeSet<String> = names.map(|t| format!("`{t}`")).collect();
        (!names.is_empty()).then(|| names.into_iter().collect::<Vec<_>>().join(", "))
    };
    [
        of(true).map(|names| {
            format!(
                "`tests` of this requirement names test(s) that are not found, so what they checked is not shown: {names}. Name them as they are called now, or take them out"
            )
        }),
        of(false).map(|names| {
            format!(
                "In `tests` of this requirement, no test that was found matches {names}: write it as it is called now, or take it out if nothing has that name."
            )
        }),
    ]
}
