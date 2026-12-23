//! What the project's own files say about where a test is and which build has
//! it: Cargo's packages and `#[path]` modules, Go's build constraints, the
//! titles of JavaScript tests that are not in the list, and whether a test
//! asserts outside its subtests.

use super::parts;
use crate::language::Language;
use crate::model::TestCase;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

/// Files read at most, and the most of each.
const MOST_FILES: usize = 50_000;
const MOST_BYTES: u64 = 1 << 20;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn read(root: &Path, rel: &str) -> Option<String> {
    crate::confined::read_confined(root, &root.join(rel), MOST_BYTES)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The project's files that `wanted` takes, by their paths from the root.
pub(super) fn files(root: &Path, wanted: impl Fn(&Path) -> bool) -> Vec<String> {
    ignore::WalkBuilder::new(root)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules")))
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()) && wanted(e.path()))
        .take(MOST_FILES)
        .filter_map(|e| {
            let rel = e.path().strip_prefix(root).ok()?;
            Some(rel.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

/// `a/b` and `../c.rs` as `a/c.rs`, `None` above the root.
fn join(dir: &[&str], path: &str) -> Option<String> {
    let mut out: Vec<&str> = dir.to_vec();
    for p in parts(path) {
        if p == ".." {
            out.pop()?;
        } else {
            out.push(p);
        }
    }
    Some(out.join("/"))
}

fn dir_of(file: &str) -> Vec<&str> {
    let mut p = parts(file);
    p.pop();
    p
}

// ---------------------------------------------------------------- Cargo

/// A Cargo package.
struct Package {
    dir: String,
    name: String,
    /// What its library and its programs are called.
    of_src: BTreeSet<String>,
    /// Targets with a `path` of their own, and their names.
    targets: Vec<(String, String)>,
}

/// The packages below the root, and the files that a `#[path]` attribute or
/// an `include!` puts somewhere else.
#[derive(Default)]
pub(super) struct Cargo {
    packages: Vec<Package>,
    names: BTreeSet<String>,
    moved: std::cell::OnceCell<BTreeMap<String, BTreeSet<String>>>,
}

impl Cargo {
    pub fn new(root: &Path) -> Self {
        let mut packages = Vec::new();
        let under = |s: &str| s.replace('-', "_");
        for rel in files(root, |p| p.file_name().is_some_and(|n| n == "Cargo.toml")) {
            let Some(toml) = read(root, &rel).and_then(|t| t.parse::<toml::Table>().ok()) else {
                continue;
            };
            let text = |v: &toml::Value, k: &str| v.get(k)?.as_str().map(str::to_string);
            let Some(name) = toml.get("package").and_then(|p| text(p, "name")) else {
                continue;
            };
            let name = under(&name);
            let mut of_src = BTreeSet::from([name.clone()]);
            let mut targets = Vec::new();
            let lib = toml.get("lib").into_iter().map(|t| ("lib", t));
            let lists = ["bin", "test", "bench", "example"]
                .into_iter()
                .flat_map(|k| {
                    let list = toml.get(k).and_then(|v| v.as_array());
                    list.into_iter().flatten().map(move |t| (k, t))
                });
            for (kind, t) in lib.chain(lists) {
                let called = text(t, "name").map_or_else(|| name.clone(), |n| under(&n));
                if matches!(kind, "lib" | "bin") {
                    of_src.insert(called.clone());
                }
                if let Some(path) = text(t, "path") {
                    targets.push((parts(&path).join("/"), called));
                }
            }
            packages.push(Package {
                dir: dir_of(&rel).join("/"),
                name,
                of_src,
                targets,
            });
        }
        let names = packages
            .iter()
            .flat_map(|p| p.of_src.iter().cloned().chain([p.name.clone()]))
            .collect();
        Self {
            packages,
            names,
            moved: Default::default(),
        }
    }

    fn package(&self, file: &str) -> Option<&Package> {
        let p = parts(file);
        self.packages
            .iter()
            .filter(|k| p.starts_with(&parts(&k.dir)))
            .max_by_key(|k| parts(&k.dir).len())
    }

    /// The names that a crate built from `root_file` of `file`'s package has
    /// in results; `None` when no manifest tells.
    pub fn crates(&self, file: &str, root_file: &str) -> Option<BTreeSet<&str>> {
        let package = self.package(file)?;
        let mut out = BTreeSet::from([package.name.as_str()]);
        let by_path = package.targets.iter().filter(|(p, _)| p == root_file);
        out.extend(by_path.map(|(_, n)| n.as_str()));
        if root_file.starts_with("src/") || out.len() > 1 {
            out.extend(package.of_src.iter().map(String::as_str));
        }
        Some(out)
    }

    /// Whether some package has a crate of this name.
    pub fn has(&self, krate: &str) -> bool {
        self.names.contains(krate)
    }

    /// Where the targets with a `path` of their own have `file`: the root
    /// file and the modules below it.
    pub fn under_own_paths(&self, file: &str) -> Vec<(String, Vec<String>)> {
        let Some(package) = self.package(file) else {
            return Vec::new();
        };
        let p = parts(file);
        let within = p[parts(&package.dir).len()..].join("/");
        let mut out = Vec::new();
        for (path, _) in &package.targets {
            if within == *path {
                out.push((path.clone(), Vec::new()));
                continue;
            }
            let dir = dir_of(path);
            let w = parts(&within);
            let usual = matches!(w.first(), Some(&("src" | "tests" | "benches" | "examples")));
            if dir.is_empty() || usual || !w.starts_with(&dir) {
                continue;
            }
            let mut modules: Vec<String> = w[dir.len()..].iter().map(|s| s.to_string()).collect();
            let last = modules.pop().unwrap_or_default();
            let stem = last.strip_suffix(".rs").unwrap_or(&last);
            if stem != "mod" {
                modules.push(stem.to_string());
            }
            out.push((path.clone(), modules));
        }
        out
    }

    /// Whether `file` can be the module that ends in `said`: one that an
    /// attribute or an `include!` names, or one in its directory.
    pub fn moved_to(&self, root: &Path, file: &str, said: &[&str]) -> bool {
        let moved = self.moved.get_or_init(|| moved_files(root));
        if let Some(names) = moved.get(file) {
            // An included file has no module name of its own.
            return names
                .iter()
                .any(|n| n.is_empty() || said.contains(&n.as_str()));
        }
        let p = parts(file);
        moved.keys().any(|m| {
            let mut dir = dir_of(m);
            let stem = parts(m).pop().and_then(|n| n.strip_suffix(".rs"));
            if let Some(s) = stem.filter(|s| *s != "mod") {
                dir.push(s);
            }
            !dir.is_empty() && p.len() > dir.len() && p.starts_with(&dir)
        })
    }
}

/// Files that a `path = "…"` attribute or an `include!` names, each with the
/// names of the modules it becomes; an empty name for an included one.
fn moved_files(root: &Path) -> BTreeMap<String, BTreeSet<String>> {
    static PATH: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r#"\bpath\s*=\s*"([^"]+\.rs)"\s*\)?\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?:r#)?(\w+)"#,
        )
    });
    static INCLUDE: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"\binclude!\s*[({\[][^;]{0,200}?"([^"]+\.rs)""#));
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for rel in files(root, |p| p.extension().is_some_and(|e| e == "rs")) {
        let Some(text) = read(root, &rel) else {
            continue;
        };
        if !text.contains("path") && !text.contains("include!") {
            continue;
        }
        let named = PATH.captures_iter(&text).map(|c| {
            let name = c.get(2).map_or("", |m| m.as_str());
            (
                c.get(1).map_or("", |m| m.as_str()).to_string(),
                name.to_string(),
            )
        });
        let included = INCLUDE.captures_iter(&text).map(|c| {
            let path = c.get(1).map_or("", |m| m.as_str());
            (path.trim_start_matches('/').to_string(), String::new())
        });
        let here = dir_of(&rel);
        // Inside an inline module the directory of the file's own modules.
        let mut below = here.clone();
        below.extend(parts(&rel).pop().and_then(|n| n.strip_suffix(".rs")));
        for (path, name) in named.chain(included) {
            // `concat!(env!("CARGO_MANIFEST_DIR"), "/x.rs")`: any directory
            // above.
            let mut dirs = vec![below.clone()];
            dirs.extend((0..=here.len()).rev().map(|n| here[..n].to_vec()));
            if let Some(file) = dirs
                .iter()
                .filter_map(|d| join(d, &path))
                .find(|f| root.join(f).is_file())
            {
                out.entry(file).or_default().insert(name);
            }
        }
    }
    out
}

/// The crate that Cargo makes of a root file by itself: `tests/api.rs`,
/// `tests/api/main.rs` and `src/bin/api.rs` are each `api`.
pub(super) fn crate_of_root(root: &str) -> String {
    let p = parts(root);
    let stem = match p[..] {
        [_, .., dir, "main.rs"] => dir,
        [.., last] => last.strip_suffix(".rs").unwrap_or(last),
        [] => "",
    };
    stem.replace('-', "_")
}

// ------------------------------------------------------------------- Go

const SYSTEMS: &[&str] = &[
    "aix",
    "android",
    "darwin",
    "dragonfly",
    "freebsd",
    "hurd",
    "illumos",
    "ios",
    "js",
    "linux",
    "nacl",
    "netbsd",
    "openbsd",
    "plan9",
    "solaris",
    "wasip1",
    "windows",
    "zos",
];
const MACHINES: &[&str] = &[
    "386", "amd64", "arm", "arm64", "loong64", "mips", "mips64", "mips64le", "mipsle", "ppc64",
    "ppc64le", "riscv64", "s390x", "wasm",
];

/// How `go test` was called, as far as the command says.
#[derive(Default)]
pub(super) struct GoRun {
    /// `None` when the command does not tell: a script or `make` runs it.
    tags: Option<BTreeSet<String>>,
}

impl GoRun {
    pub fn new(command: Option<&str>) -> Self {
        static TAGS: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"(?:^|\s)--?tags[= ]\s*(?:"([^"]*)"|'([^']*)'|(\S+))"#));
        let Some(command) = command else {
            return Self::default();
        };
        let runs = command.matches("go test").count() + command.matches("gotestsum").count();
        let set = std::env::var("GOFLAGS").unwrap_or_default();
        let other = ["GOOS", "GOARCH", "GOFLAGS"]
            .iter()
            .any(|v| command.contains(v));
        if runs != 1 || other || set.contains("tags") {
            return Self::default();
        }
        let tags = TAGS
            .captures_iter(command)
            .filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)))
            .flat_map(|m| m.as_str().split([',', ' ']))
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        Self { tags: Some(tags) }
    }

    /// Whether a build tag is set, when that can be told.
    fn is_set(&self, tag: &str) -> Option<bool> {
        let host = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };
        let on = |os: &str| match tag {
            "unix" => !matches!(os, "windows" | "js" | "plan9" | "wasip1"),
            _ => tag == os,
        };
        if tag == "unix" || SYSTEMS.contains(&tag) {
            // A container runs Linux, whatever the host is.
            return (on(host) == on("linux")).then(|| on(host));
        }
        if MACHINES.contains(&tag) {
            let machine = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                "x86" => "386",
                other => other,
            };
            return Some(tag == machine);
        }
        match tag {
            "gc" => Some(true),
            "gccgo" => Some(false),
            "cgo" | "race" | "msan" | "asan" => None,
            _ if tag.starts_with("go1.") => Some(true),
            _ => self.tags.as_ref().map(|t| t.contains(tag)),
        }
    }

    /// Whether the build has `file`, and the package it says it is.
    pub fn builds(&self, root: &Path, file: &str) -> (Option<bool>, String) {
        let name = parts(file).pop().unwrap_or_default();
        let stem = name.strip_suffix(".go").unwrap_or(name);
        let stem = stem.strip_suffix("_test").unwrap_or(stem);
        let words: Vec<&str> = stem.split('_').skip(1).collect();
        // `x_windows_test.go`, `x_linux_arm64.go`.
        let mut built = Some(true);
        if let Some(last) = words.last() {
            let before = words.len().checked_sub(2).map(|i| words[i]);
            if MACHINES.contains(last) {
                built = self.is_set(last);
                if let Some(system) = before.filter(|w| SYSTEMS.contains(w)) {
                    built = and(built, self.is_set(system));
                }
            } else if SYSTEMS.contains(last) {
                built = self.is_set(last);
            }
        }
        let Some(text) = read(root, file) else {
            return (None, String::new());
        };
        let mut package = String::new();
        for line in text.lines().map(str::trim) {
            if let Some(expr) = line.strip_prefix("//go:build ") {
                built = and(built, self.holds(expr));
            } else if line.starts_with("// +build ") && !text.contains("//go:build ") {
                built = and(built, None);
            } else if let Some(p) = line.strip_prefix("package ") {
                package = p.split_whitespace().next().unwrap_or_default().to_string();
                break;
            }
        }
        (built, package)
    }

    /// The value of a `//go:build` expression.
    fn holds(&self, expr: &str) -> Option<bool> {
        let expr = expr.split("//").next().unwrap_or(expr);
        let spaced = ["(", ")", "!", "&&", "||"]
            .iter()
            .fold(expr.to_string(), |s, op| s.replace(op, &format!(" {op} ")));
        let words: Vec<&str> = spaced.split_whitespace().collect();
        // Each open parenthesis has an `or` of an `and`, and its negation.
        let start = (Some(false), Some(true), false);
        let mut open = vec![start];
        let mut not = false;
        for w in words {
            let value = match w {
                "!" => {
                    not = !not;
                    continue;
                }
                "(" => {
                    open.push((Some(false), Some(true), not));
                    not = false;
                    continue;
                }
                "&&" => continue,
                "||" => {
                    let top = open.last_mut()?;
                    top.0 = or(top.0, top.1);
                    top.1 = Some(true);
                    continue;
                }
                ")" => {
                    let (any, all, negated) = open.pop()?;
                    let v = or(any, all);
                    if negated { v.map(|v| !v) } else { v }
                }
                tag => {
                    let v = self.is_set(tag);
                    let v = if not { v.map(|v| !v) } else { v };
                    not = false;
                    v
                }
            };
            let top = open.last_mut()?;
            top.1 = and(top.1, value);
        }
        let (any, all, _) = open.pop()?;
        or(any, all)
    }
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    and(a.map(|v| !v), b.map(|v| !v)).map(|v| !v)
}

// ----------------------------------------------------------- JavaScript

/// The titles of tests in JavaScript files that are not among `own`: left
/// out by the configuration, or without a test that is recognised.
pub(super) fn titles_elsewhere(root: &Path, own: &BTreeSet<&str>) -> BTreeSet<String> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r#"\b(?:it|test|specify)(?:\.\w+)*\s*\(\s*(?:"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`((?:[^`\\]|\\.)*)`)"#,
        )
    });
    let mut out = BTreeSet::new();
    let wanted = |p: &Path| {
        matches!(
            Language::from_path(p),
            Some(Language::JavaScript | Language::TypeScript | Language::Tsx)
        )
    };
    for rel in files(root, wanted) {
        if own.contains(rel.as_str()) {
            continue;
        }
        let Some(text) = read(root, &rel) else {
            continue;
        };
        for c in TITLE.captures_iter(&text) {
            if let Some(m) = c.get(1).or(c.get(2)).or(c.get(3)) {
                out.insert(super::squeeze(&m.as_str().replace('\\', "")));
            }
        }
    }
    out
}

// ------------------------------------------------------------- Subtests

/// Whether `t` asserts something outside its subtests. When they are all
/// skipped, that is all it can have checked.
pub(super) fn asserts_itself(root: Option<&Path>, t: &TestCase, lang: Option<Language>) -> bool {
    static GUARD: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"\bif\b[^{}]*\berr\w*\s*!=\s*nil[^{}]*\{[^{}]*\}|\b(?:assert|require)\.(?:NoError|Nil)f?\s*\([^,()]*,\s*err\b",
        )
    });
    static GO: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"\b\w+\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(|\b(?:assert|require)\.\w+\s*\(",
        )
    });
    static JS: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"\b(?:assert|expect)\b\s*[.(]|\b(?:strictEqual|deepStrictEqual|deepEqual)\s*\(|\.assert\.\w+\s*\(|\bt\.(?:equal|equals|is|ok|same|true|false|throws|like|not|truthy|falsy)\s*\(",
        )
    });
    static PY: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?m)^\s*assert\b|\bself\.(?:assert\w+|fail)\s*\(|\bpytest\.(?:raises|fail|warns)\s*\(",
        )
    });
    let Some(text) = root.and_then(|r| read(r, &t.file)) else {
        return false;
    };
    let lines: Vec<&str> = text.lines().collect();
    let from = t.line.saturating_sub(1).min(lines.len());
    let body = &lines[from..t.end_line.clamp(from, lines.len())];
    match lang {
        Some(Language::Go) => {
            let own = without_calls(&body.join("\n"), &[".Run"], false);
            GO.is_match(&GUARD.replace_all(&own, " "))
        }
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
            let own = without_calls(&body.join("\n"), &["test", "it", "describe"], true);
            JS.is_match(&own)
        }
        Some(Language::Python) => PY.is_match(&without_subtests(body)),
        _ => false,
    }
}

/// `text` without strings, comments and the calls of `names`; when `itself`,
/// the first of these is the test and its inside stays.
fn without_calls(text: &str, names: &[&str], itself: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // Depth at which a call that is left out began.
    let mut skipping: Option<usize> = None;
    let mut depth = 0usize;
    let mut first = itself;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        match c {
            '"' | '\'' | '`' => {
                let mut escaped = false;
                let end = rest[1..].char_indices().find(|&(_, d)| {
                    let ends = (d == c && !escaped) || (d == '\n' && c != '`');
                    escaped = d == '\\' && !escaped;
                    ends
                });
                len = end.map_or(rest.len(), |(i, d)| 1 + i + d.len_utf8());
                if skipping.is_none() {
                    out.push_str("\"\"");
                }
            }
            '/' if rest.starts_with("//") => len = rest.find('\n').unwrap_or(rest.len()),
            '/' if rest.starts_with("/*") => {
                len = rest.find("*/").map_or(rest.len(), |i| i + 2);
            }
            _ => {
                if c == '(' {
                    if skipping.is_none() && ends_in_call(&out, names) {
                        if first {
                            first = false;
                        } else {
                            skipping = Some(depth);
                        }
                    }
                    depth += 1;
                } else if c == ')' {
                    depth = depth.saturating_sub(1);
                    if skipping == Some(depth) {
                        skipping = None;
                    }
                }
                if skipping.is_none() {
                    out.push(c);
                }
            }
        }
        rest = &rest[len..];
    }
    out
}

/// Whether the call that opens after `before` is of one of `names`.
fn ends_in_call(before: &str, names: &[&str]) -> bool {
    let before = before.trim_end();
    names.iter().any(|n| {
        before.strip_suffix(n).is_some_and(|b| {
            n.starts_with('.') || !b.ends_with(|c: char| c.is_alphanumeric() || c == '_')
        })
    })
}

/// Python lines without comments and the blocks of `subTest` and `subtests`.
fn without_subtests(lines: &[&str]) -> String {
    static OPENS: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\s*(?:async\s+)?with\b.*\b(?:subTest|subtests\.test)\s*\("));
    let mut out = String::new();
    let mut inside: Option<usize> = None;
    for line in lines {
        let indent = line.len() - line.trim_start().len();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if inside.is_some_and(|i| indent > i) {
            continue;
        }
        inside = OPENS.is_match(line).then_some(indent);
        if inside.is_none() {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_constraint_is_worked_out() {
        let run = |c: &str| GoRun::new(Some(c));
        let plain = run("go test ./...");
        for (expr, expected) in [
            ("integration", Some(false)),
            ("!integration", Some(true)),
            ("integration || !slow", Some(true)),
            ("(integration || slow) && gc", Some(false)),
            ("!(integration || slow)", Some(true)),
            ("cgo", None),
            ("cgo && integration", Some(false)),
            ("go1.21", Some(true)),
        ] {
            assert_eq!(plain.holds(expr), expected, "{expr}");
        }
        assert_eq!(
            run("go test -tags=a,integration .").holds("integration"),
            Some(true)
        );
        assert_eq!(
            run("go test -tags 'a integration' .").holds("integration"),
            Some(true)
        );
        assert_eq!(run("make test").holds("integration"), None);
        assert_eq!(run("go test . && go test -tags x .").holds("x"), None);
        assert_eq!(GoRun::new(None).holds("integration"), None);
    }

    #[test]
    fn subtests_are_left_out() {
        let go = "func TestA(t *testing.T) {\n\tt.Run(\"x (y\", func(t *testing.T) {\n\t\tt.Fatal(1) // )\n\t})\n\tcheck()\n}";
        let own = without_calls(go, &[".Run"], false);
        assert!(own.contains("check()") && !own.contains("Fatal"), "{own}");
        let js = "test('a', async (t) => { await t.test('b', () => { assert(1) }); expect(2) })";
        let own = without_calls(js, &["test"], true);
        assert!(
            own.contains("expect(2)") && !own.contains("assert"),
            "{own}"
        );
        let py = [
            "def test_a(self):",
            "    with self.subTest(a=1):",
            "        assert 1",
            "    # assert 2",
            "    x = 3",
        ];
        assert!(!without_subtests(&py).contains("assert"));
    }
}
