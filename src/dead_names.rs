//! Entries in the `tests` of a requirement that match no test.
//!
//! Such an entry was a test once, or is a mistake, and the other entries hide
//! it: the requirement stays VERIFIED although a part of its evidence is gone
//! (1.0.0-rc.9 audit). It is always named. The requirement becomes
//! INCONCLUSIVE where it is certain that there is no such test:
//!
//! - the entry is the plain name of a test: no glob, path, `file::name` or
//!   tag. Of those it cannot be told whether they have to match;
//! - the runner named the tests that passed, and none like it. Where it named
//!   none, the name stands in no source file either;
//! - no test has a name that is put together when it runs and may be this one,
//!   and none has a name that is a part of it (`test_a[1]` is a case);
//! - and it stands in no file that is not analysed: another language, another
//!   member of the workspace, or what `exclude` leaves out may well have it.

use crate::analyzer::ScannedFile;
use crate::config::RequirementSpec;
use crate::model::{ObservedTests, TestCase};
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
    observed: Option<&ObservedTests>,
) -> DeadNames {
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
            dead.insert(entry.to_string(), is_plain && !is_id);
        }
    }
    if dead.values().any(|certain| *certain) {
        leave_doubtful(root, &mut dead, tests, scanned, observed);
    }
    dead
}

/// Whether the results have this name: as it is, or behind the file, class or
/// suites that the runner puts before it.
fn names_it(o: &ObservedTests, entry: &str) -> bool {
    let ends = |name: &str| {
        name.strip_suffix(entry).is_some_and(|before| {
            !before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-'))
        })
    };
    let entry_is = plain(entry);
    let listed = [&o.passed, &o.failed, &o.ignored].into_iter().flatten();
    listed
        .map(String::as_str)
        .any(|n| ends(n) || plain(n) == entry_is)
        || o.located.iter().any(|r| {
            let whole = r.suites.iter().chain(&r.within).chain([&r.name]);
            let whole: Vec<&str> = whole.map(String::as_str).collect();
            ends(&r.name) || plain(&whole.join(" ")).ends_with(&entry_is)
        })
}

/// The words of a name, however a runner joins them.
fn plain(name: &str) -> String {
    let words = name.split(|c: char| !(c.is_alphanumeric() || c == '_'));
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join(" ")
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
    let names: Vec<&str> = observed.map_or_else(Vec::new, |o| {
        let listed = [&o.passed, &o.failed, &o.ignored].into_iter().flatten();
        let placed = o
            .located
            .iter()
            .flat_map(|r| r.suites.iter().chain([&r.name]));
        listed.chain(placed).map(String::as_str).collect()
    });
    let names_tests = observed.is_some_and(|o| o.complete && !o.passed.is_empty());
    let words: Vec<String> = tests.iter().map(|t| plain(&t.name)).collect();
    for (entry, certain) in dead.iter_mut().filter(|(_, c)| **c) {
        let of_entry = format!(" {} ", plain(entry));
        let is_part = |name: &String| !name.is_empty() && of_entry.contains(&format!(" {name} "));
        *certain = !names.iter().any(|n| n.contains(entry.as_str()))
            && !words.iter().any(is_part)
            && !tests
                .iter()
                .any(|t| crate::observed_match::may_be_called(t, entry))
            && (names_tests || !scanned.iter().any(|f| f.source.contains(entry.as_str())));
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
        "md" | "txt"
            | "rst"
            | "adoc"
            | "toml"
            | "json"
            | "jsonl"
            | "xml"
            | "log"
            | "lock"
            | "html"
            | "csv"
            | "snap"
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
