//! The single definition of which files and tests belong to a requirement.
//!
//! Verdicts, coverage attribution and the execution graph must agree on this.
//! Before v0.7.2 the runtime path used substring matching (`CP-1` also matched
//! `CP-10`), so coverage evidence could be credited to the wrong requirement.

use crate::config::RequirementSpec;
use crate::model::TestCase;
use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use regex::Regex;
use regex_automata::hybrid::{LazyStateID, dfa::Cache, dfa::DFA};
use std::cell::{OnceCell, RefCell};
use std::sync::LazyLock;

/// `pattern` with its brackets and braces read as the characters they are:
/// `app/[id]/*.ts` also names files in a directory called `[id]`, as web
/// frameworks and templates have them (1.0.0-rc.6 audit). `None` without any.
pub fn literal_brackets(pattern: &str) -> Option<String> {
    pattern.contains(['[', ']', '{', '}']).then(|| {
        let mut out = String::with_capacity(pattern.len() + 8);
        for c in pattern.chars() {
            match c {
                '[' | ']' | '{' | '}' => out.extend(['[', c, ']']),
                c => out.push(c),
            }
        }
        out
    })
}

/// Whether a file or a test called `name` matches the glob `pattern`, read
/// as a glob or with its brackets read literally.
fn glob_matches(pattern: &str, name: impl Fn(&GlobMatcher) -> bool) -> bool {
    let read = |p: &str| Glob::new(p).is_ok_and(|g| name(&g.compile_matcher()));
    read(pattern) || literal_brackets(pattern).is_some_and(|p| read(&p))
}

static ACCENTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[^/*?\p{M}\u{1160}-\u{11FF}][\p{M}\u{1160}-\u{11FF}]+|[^\x00-\x7F]")
        .expect("a valid pattern")
});
static SEPARATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{M}\u{1160}-\u{11FF}]").expect("a valid pattern"));
/// A class of a glob; also `[[]`, which is how a glob spells `[`.
static CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[!^]?\]?[^\]]*\]").expect("a valid pattern"));

/// Stands for any accented or non-ASCII letter. One byte, because `?` and a
/// class of a glob match one: `golden/caf?` protected no `golden/café`
/// (1.0.0-rc.7 review).
const LETTER: &str = "\u{1}";

/// A name as macOS and Windows compare it with others. Both ignore the case
/// of letters, and macOS also whether an accent is part of its letter (`é`)
/// or a character of its own after it.
pub struct Folded {
    lower: String,
    /// The name with every accented or non-ASCII letter alike, and whether
    /// an accent in it stands alone. Which letter such a pair makes is not
    /// worked out: two names that differ in no more count as the same.
    alike: String,
    separate: bool,
}

impl Folded {
    pub fn new(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.is_ascii() {
            return Self {
                alike: lower.clone(),
                lower,
                separate: false,
            };
        }
        Self {
            alike: ACCENTED.replace_all(&lower, LETTER).into_owned(),
            separate: SEPARATE.is_match(&lower),
            lower,
        }
    }

    /// The forms to compare with `other`: as they are, and where one of them
    /// has a separate accent, with accented letters alike.
    fn compare(&self, other: &Self, how: impl Fn(&str, &str) -> bool) -> bool {
        how(&self.lower, &other.lower)
            || ((self.separate || other.separate) && how(&self.alike, &other.alike))
    }

    /// Names that are the [`same`](Self::same) have the same key; a few
    /// others do as well.
    pub fn key(&self) -> &str {
        &self.alike
    }

    pub fn same(&self, other: &Self) -> bool {
        self.compare(other, |a, b| a == b)
    }

    pub fn starts_with(&self, prefix: &Self) -> bool {
        self.compare(prefix, |a, b| a.starts_with(b))
    }

    /// Whether this is `dir` or lies below it.
    pub fn within(&self, dir: &Self) -> bool {
        self.compare(dir, |a, b| {
            a.strip_prefix(b)
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
        })
    }
}

/// A path pattern in the forms of [`Folded`].
struct FoldedGlob {
    lower: Glob,
    alike: Glob,
    separate: bool,
    /// Has a `?` or a class, which match a byte and not a letter.
    single: bool,
}

impl FoldedGlob {
    fn new(pattern: &str) -> Result<Self, globset::Error> {
        let glob = |p: &str| GlobBuilder::new(p).case_insensitive(true).build();
        // Not within a class: `[Z-a]` and `[A-z]` are ranges, and `[z-a]` is
        // none (1.0.0-rc.7 review). The matcher ignores their case itself.
        let mut lower = String::with_capacity(pattern.len());
        let mut single = false;
        let mut at = 0;
        for class in CLASS.find_iter(pattern) {
            lower.push_str(&pattern[at..class.start()].to_lowercase());
            lower.push_str(class.as_str());
            at = class.end();
            single |= !matches!(
                class.as_str(),
                "[[]" | "[]]" | "[{]" | "[}]" | "[*]" | "[?]"
            );
        }
        lower.push_str(&pattern[at..].to_lowercase());
        single |= CLASS.replace_all(pattern, "").contains('?');
        let alike = ACCENTED.replace_all(&lower, LETTER);
        // Which letters a class then holds or excludes is not known.
        let alike = CLASS.replace_all(&alike, |c: &regex::Captures| {
            let class = &c[0];
            if class.contains(LETTER) { "?" } else { class }.to_string()
        });
        Ok(Self {
            separate: SEPARATE.is_match(pattern),
            single,
            alike: glob(&alike).or_else(|_| glob(&lower))?,
            lower: glob(&lower)?,
        })
    }

    /// Whether `name` is also compared with accented letters alike.
    fn loosely(&self, name: &Folded) -> bool {
        name.separate || self.separate || (self.single && !name.lower.is_ascii())
    }
}

/// Reads how names begin, to tell whether a glob can still match them.
struct Reader(DFA, RefCell<Cache>);

impl Reader {
    fn new(glob: &Glob) -> Option<Self> {
        use regex_automata::{nfa::thompson, util::syntax};
        let config = DFA::config()
            // A state is known by its number for as long as none is dropped.
            // One with more states than fit here has too many to go through.
            .cache_capacity(1 << 20)
            .minimum_cache_clear_count(Some(0));
        let dfa = DFA::builder()
            .configure(config)
            // As globset compiles its patterns.
            .syntax(syntax::Config::new().utf8(false).dot_matches_new_line(true))
            .thompson(thompson::Config::new().utf8(false))
            .build(glob.regex())
            .ok()?;
        let cache = RefCell::new(dfa.create_cache());
        Some(Self(dfa, cache))
    }

    /// The state after `prefix`; `None` if it cannot be worked out.
    fn read(&self, prefix: &str) -> Option<LazyStateID> {
        use regex_automata::{Anchored, Input};
        let (dfa, cache) = (&self.0, &mut *self.1.borrow_mut());
        let start = Input::new("").anchored(Anchored::Yes);
        let mut state = dfa.start_state_forward(cache, &start).ok()?;
        for b in prefix.bytes() {
            if state.is_dead() {
                break;
            }
            state = dfa.next_state(cache, state, b).ok()?;
        }
        Some(state)
    }
}

/// What patterns can still match after the beginning of a name. After two
/// beginnings for which this is equal they match the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ahead {
    states: Vec<LazyStateID>,
    separate: bool,
    ascii: bool,
}

/// Path patterns that match a name however a file system would spell it.
pub struct FoldedSet {
    globs: Vec<FoldedGlob>,
    lower: GlobSet,
    alike: GlobSet,
    /// Of both forms of each pattern.
    readers: OnceCell<Option<Vec<[Reader; 2]>>>,
}

impl FoldedSet {
    pub fn new(patterns: &[String]) -> Result<Self, globset::Error> {
        let globs = patterns.iter().map(|p| FoldedGlob::new(p));
        let globs = globs.collect::<Result<Vec<_>, _>>()?;
        let set = |form: fn(&FoldedGlob) -> &Glob| {
            let mut set = GlobSetBuilder::new();
            for g in &globs {
                set.add(form(g).clone());
            }
            set.build()
        };
        Ok(Self {
            lower: set(|g| &g.lower)?,
            alike: set(|g| &g.alike)?,
            readers: OnceCell::new(),
            globs,
        })
    }

    /// The positions of the patterns that match `name`.
    pub fn matches(&self, name: &Folded) -> Vec<usize> {
        let mut out = self.lower.matches(&name.lower);
        if self.globs.iter().any(|g| g.loosely(name)) {
            let more = self.alike.matches(&name.alike);
            out.extend(more.iter().filter(|i| self.globs[**i].loosely(name)));
        }
        out
    }

    /// What can still match of the names that start with `prefix`: `Some(None)`
    /// for nothing, `None` if that cannot be worked out.
    pub fn ahead(&self, prefix: &Folded) -> Option<Option<Ahead>> {
        let (states, any) = self.states(prefix)?;
        Some(any.then(|| Ahead {
            states,
            separate: prefix.separate,
            ascii: prefix.lower.is_ascii(),
        }))
    }

    /// Whether names that start with `prefix` match more or less than others,
    /// whose directories have names as long: `golden/` does for
    /// `**/golden/*`, and nothing does for `*.lock`.
    pub fn told_apart(&self, prefix: &Folded) -> bool {
        let mask = |name: &str| -> String {
            let no_name = |b| if b == b'/' { '/' } else { '\u{2}' };
            name.bytes().map(no_name).collect()
        };
        let other = Folded {
            lower: mask(&prefix.lower),
            alike: mask(&prefix.alike),
            separate: prefix.separate,
        };
        self.states(prefix) != self.states(&other)
    }

    /// The states after `prefix`, and whether anything can match after it.
    fn states(&self, prefix: &Folded) -> Option<(Vec<LazyStateID>, bool)> {
        let both = |g: &FoldedGlob| Some([Reader::new(&g.lower)?, Reader::new(&g.alike)?]);
        let readers = self
            .readers
            .get_or_init(|| self.globs.iter().map(both).collect());
        let mut states = Vec::with_capacity(2 * self.globs.len());
        let mut any = false;
        for (glob, [lower, alike]) in self.globs.iter().zip(readers.as_ref()?) {
            let (lower, alike) = (lower.read(&prefix.lower)?, alike.read(&prefix.alike)?);
            // A dead state has no match ahead of it, whatever follows.
            any |= !lower.is_dead() || (glob.loosely(prefix) && !alike.is_dead());
            states.extend([lower, alike]);
        }
        Some((states, any))
    }
}

/// True when `file_path` is covered by the requirement file `pattern`.
///
/// Supports globs (`src/**/*.rs`), directory prefixes (`src/auth/` or
/// `src/auth`), exact paths, and `.` for all. Brackets are read as a glob
/// (`src/{a,b}.py`) and literally. Absolute paths (as written by some coverage
/// tools) match on a path-segment suffix, never on an arbitrary substring.
pub fn path_matches(file_path: &str, pattern: &str) -> bool {
    let file = file_path.replace('\\', "/");
    let file = file.trim_start_matches("./");
    let pat = pattern.replace('\\', "/");
    if pat.trim_end_matches('/') == "." {
        return true;
    }
    let pat = pat.trim_start_matches("./");
    if pat.is_empty() {
        return false;
    }
    let as_glob = |pat: &str| {
        glob_matches(pat, |m| {
            m.is_match(file) || (file.starts_with('/') && suffixes(file).any(|s| m.is_match(s)))
        })
    };
    if pat.contains(['*', '?']) {
        return as_glob(pat);
    }
    let dir = pat.trim_end_matches('/');
    if pat.contains(['[', '{']) && (as_glob(dir) || as_glob(&format!("{dir}/**"))) {
        return true;
    }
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
    spec.tests.iter().any(|pat| is_named_by(tc, pat))
}

/// Whether one entry of a requirement's `tests` has this test.
pub(crate) fn entry_matches(tc: &TestCase, entry: &str) -> bool {
    is_tagged(tc, entry) || is_named_by(tc, entry)
}

fn is_named_by(tc: &TestCase, pat: &str) -> bool {
    if tc.name == pat || is_qualified_name(tc, pat) {
        true
    } else if pat.contains('*') || pat.contains('?') {
        glob_matches(pat, |m| m.is_match(&tc.name) || m.is_match(&tc.file))
    } else {
        (pat.contains('/') || pat.contains('.')) && path_matches(&tc.file, pat)
    }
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
            ("app/[id]/page.tsx", "app/[id]/*", true),
            ("app/i/page.tsx", "app/[id]/*", true),
            ("app/x/page.tsx", "app/[id]/*", false),
            ("app/[user-id]/page.tsx", "app/[user-id]/**", true),
            ("calc.py", "{calc,x}.py", true),
            ("src/b.py", "src/{a,b}.py", true),
            ("src/c.py", "src/{a,b}.py", false),
            ("calc.py", "[c]alc.py", true),
            ("src/a/x.py", "src/{a,b}", true),
            ("src/a/x.py", "src/[ab]/", true),
            ("/ci/repo/src/a.py", "src/[ab].py", true),
            ("app/[id]/page.tsx", "app/[id]", true),
            ("app/[id]/page.tsx", "app/[id]/page.tsx", true),
            ("app/x/page.tsx", "app/[id]/page.tsx", false),
            ("app/[id/page.tsx", "app/[id", true),
            ("src/auth.rs", ".", true),
            ("src/auth.rs", "./", true),
            ("src/auth.rs", "..", false),
        ];
        for (file, pat, want) in cases {
            assert_eq!(path_matches(file, pat), want, "{file} vs {pat}");
        }
    }

    #[test]
    fn what_can_still_match() {
        let set = |p: &str| FoldedSet::new(&[p.to_string()]).unwrap();
        // (pattern, two beginnings, whether anything can match after the
        // first, whether the same can after both)
        for (pattern, one, other, any, same) in [
            ("**/x.lock", "a/", "b/c/", true, true),
            ("a/**/x", "a/b/", "a/b/c/", true, true),
            ("a/**/x", "b/", "c/d/", false, true),
            ("a/b/x", "a/", "a/b/", true, false),
            ("*/b/x", "a/", "c/", true, true),
            ("Caf\u{e9}/x", "cafe\u{301}/", "caf\u{e9}/", true, false),
            ("golden/x", "GOLDEN/", "golden/", true, true),
        ] {
            let set = set(pattern);
            let after = |name: &str| set.ahead(&Folded::new(name)).unwrap();
            assert_eq!(after(one).is_some(), any, "{pattern} {one}");
            assert_eq!(after(one) == after(other), same, "{pattern} {one}");
        }
    }

    fn tc(name: &str, file: &str, ids: &[&str]) -> TestCase {
        TestCase {
            only_stand_ins: false,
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
