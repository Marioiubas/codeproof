//! The single definition of which files and tests belong to a requirement.
//!
//! Verdicts, coverage attribution and the execution graph must agree on this.
//! Before v0.7.2 the runtime path used substring matching (`CP-1` also matched
//! `CP-10`), so coverage evidence could be credited to the wrong requirement.

use crate::config::RequirementSpec;
use crate::model::TestCase;
use globset::Glob;

/// True when `file_path` is covered by the requirement file `pattern`.
///
/// Supports globs (`src/**/*.rs`), directory prefixes (`src/auth/` or
/// `src/auth`), and exact paths. Absolute paths (as written by some coverage
/// tools) match on a path-segment suffix, never on an arbitrary substring.
pub fn path_matches(file_path: &str, pattern: &str) -> bool {
    let file = file_path.replace('\\', "/");
    let file = file.trim_start_matches("./");
    let pat = pattern.replace('\\', "/");
    let pat = pat.trim_start_matches("./");
    if pat.is_empty() {
        return false;
    }
    if pat.contains('*') || pat.contains('?') {
        return Glob::new(pat).ok().is_some_and(|g| {
            let m = g.compile_matcher();
            m.is_match(file) || (file.starts_with('/') && suffixes(file).any(|s| m.is_match(s)))
        });
    }
    let dir = pat.trim_end_matches('/');
    let direct = |f: &str| f == pat || f == dir || f.starts_with(&format!("{dir}/"));
    direct(file) || (file.starts_with('/') && suffixes(file).any(direct))
}

/// Every proper path-segment suffix of an absolute path: `/a/b/c` → `a/b/c`, `b/c`, `c`.
fn suffixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(i, _)| &path[i + 1..])
}

/// True when any of `patterns` covers `file_path`.
pub fn path_matches_any(file_path: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| path_matches(file_path, p))
}

/// True when test `tc` is mapped to requirement `spec`.
///
/// A test maps when it is tagged with the requirement id, or when one of the
/// requirement's `tests` entries is: a tag the test carries, the test's exact
/// name or `file::name`, a path covering the test file, or a glob over name
/// or file. Exact names are tried first, so a name containing `.`, `/` or
/// `*` ("parses a.b tokens") is never read as a path or glob.
pub fn test_matches(tc: &TestCase, spec: &RequirementSpec) -> bool {
    is_tagged(tc, &spec.id) || spec.tests.iter().any(|p| is_tagged(tc, p)) || is_named(tc, spec)
}

fn is_tagged(tc: &TestCase, id: &str) -> bool {
    tc.requirement_ids
        .iter()
        .any(|t| t.eq_ignore_ascii_case(id))
}

/// The ids by which `spec` has this test, when it is only by its tags.
pub(crate) fn only_tags<'a>(tc: &TestCase, spec: &'a RequirementSpec) -> Option<Vec<&'a str>> {
    let ids: Vec<&str> = std::iter::once(&spec.id)
        .chain(&spec.tests)
        .map(String::as_str)
        .filter(|id| is_tagged(tc, id))
        .collect();
    (!ids.is_empty() && !is_named(tc, spec)).then_some(ids)
}

/// Whether `spec` names the test itself, or its file.
fn is_named(tc: &TestCase, spec: &RequirementSpec) -> bool {
    spec.tests.iter().any(|pat| {
        if tc.name == *pat || is_qualified_name(tc, pat) {
            true
        } else if pat.contains('*') || pat.contains('?') {
            Glob::new(pat).ok().is_some_and(|g| {
                let m = g.compile_matcher();
                m.is_match(&tc.name) || m.is_match(&tc.file)
            })
        } else if pat.contains('/') || pat.contains('.') {
            path_matches(&tc.file, pat)
        } else {
            tc.name == *pat
        }
    })
}

/// `pat` is `file::name` for this test (the form `discover` writes).
fn is_qualified_name(tc: &TestCase, pat: &str) -> bool {
    pat.split_once("::").is_some_and(|(file, name)| {
        name == tc.name && file.trim_start_matches("./") == tc.file.trim_start_matches("./")
    })
}

/// The exact `file::name` reference for a test.
pub fn qualified_name(tc: &TestCase) -> String {
    format!("{}::{}", tc.file, tc.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_table() {
        let cases = [
            ("src/auth.rs", "src/auth.rs", true),
            ("src/auth.rs", "./src/auth.rs", true),
            ("src/auth/mod.rs", "src/auth", true),
            ("src/auth/mod.rs", "src/auth/", true),
            ("src/authz.rs", "src/auth", false),
            ("src/auth.rs.bak", "src/auth.rs", false),
            ("xsrc/auth.rs", "src/auth.rs", false),
            ("src/a/b.rs", "src/**/*.rs", true),
            ("/home/ci/repo/src/auth.rs", "src/auth.rs", true),
            ("/home/ci/repo/src/auth.rs", "src/**/*.rs", true),
            ("/home/ci/repo/xsrc/auth.rs", "src/auth.rs", false),
            ("src\\win\\a.rs", "src/win/", true),
            ("src/auth.rs", "", false),
        ];
        for (file, pat, want) in cases {
            assert_eq!(path_matches(file, pat), want, "{file} vs {pat}");
        }
    }

    fn tc(name: &str, file: &str, ids: &[&str]) -> TestCase {
        TestCase {
            reported_as: Vec::new(),
            scope: Vec::new(),
            titles: Vec::new(),
            name: name.into(),
            file: file.into(),
            line: 1,
            end_line: 1,
            assertions: 1,
            skipped: false,
            requirement_ids: ids.iter().map(|s| s.to_string()).collect(),
            kind: Default::default(),
        }
    }

    fn spec(id: &str, tests: &[&str]) -> RequirementSpec {
        let mut s: RequirementSpec =
            toml::from_str(&format!("id = \"{id}\"\ntitle = \"t\"")).unwrap();
        s.tests = tests.iter().map(|s| s.to_string()).collect();
        s
    }

    #[test]
    fn test_table() {
        assert!(test_matches(
            &tc("t", "tests/a.rs", &["CP-1"]),
            &spec("CP-1", &[])
        ));
        assert!(!test_matches(
            &tc("t", "tests/a.rs", &["CP-10"]),
            &spec("CP-1", &["CP-1"])
        ));
        assert!(test_matches(
            &tc("t", "tests/a.rs", &["SHARED"]),
            &spec("CP-1", &["SHARED"])
        ));
        assert!(test_matches(
            &tc("adds", "tests/a.rs", &[]),
            &spec("CP-1", &["adds"])
        ));
        assert!(!test_matches(
            &tc("adds_more", "tests/a.rs", &[]),
            &spec("CP-1", &["adds"])
        ));
        assert!(test_matches(
            &tc("x", "tests/auth/a.rs", &[]),
            &spec("CP-1", &["tests/auth/"])
        ));
        assert!(test_matches(
            &tc("auth_ok", "t.rs", &[]),
            &spec("CP-1", &["auth_*"])
        ));
    }
}
