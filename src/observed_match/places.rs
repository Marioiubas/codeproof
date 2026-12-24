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

/// Where a test in a Rust file can be.
#[derive(Default, Clone)]
pub(super) struct Crate {
    pub package: Option<usize>,
    /// How many of `roots` are where Cargo looks by itself.
    pub usual: usize,
    pub roots: Vec<RootFile>,
}

/// A root file that has the test's file, or the start of its path.
#[derive(Clone)]
pub(super) struct RootFile {
    /// The directory of the package.
    pub krate: String,
    pub root: String,
    pub modules: Vec<String>,
    /// See [`Cargo::crates`].
    pub names: Option<BTreeSet<String>>,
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

    /// The package that `file` is in, by its place in the list.
    fn package(&self, file: &str) -> Option<usize> {
        let p = parts(file);
        self.packages
            .iter()
            .enumerate()
            .filter(|(_, k)| p.starts_with(&parts(&k.dir)))
            .max_by_key(|(_, k)| parts(&k.dir).len())
            .map(|(i, _)| i)
    }

    /// Where a test in `file` can be, `usual` being Cargo's own places.
    pub fn places(&self, file: &str, usual: Vec<(String, String, Vec<String>)>) -> Crate {
        let package = self.package(file);
        let own = package.map(|k| self.under_own_paths(&self.packages[k], file));
        let count = usual.len();
        let own = own.into_iter().flatten();
        let roots = usual
            .into_iter()
            .chain(own.map(|(root, modules)| (String::new(), root, modules)))
            .map(|(krate, root, modules)| RootFile {
                names: self.crates(package, &root),
                krate,
                root,
                modules,
            })
            .collect();
        Crate {
            package,
            usual: count,
            roots,
        }
    }

    /// The names that a crate built from `root_file` of a package has in
    /// results; `None` when no manifest tells.
    pub fn crates(&self, package: Option<usize>, root_file: &str) -> Option<BTreeSet<String>> {
        let package = self.packages.get(package?)?;
        let mut out = BTreeSet::from([package.name.clone()]);
        let by_path = package.targets.iter().filter(|(p, _)| p == root_file);
        out.extend(by_path.map(|(_, n)| n.clone()));
        if root_file.starts_with("src/") || out.len() > 1 {
            out.extend(package.of_src.iter().cloned());
        }
        Some(out)
    }

    /// Whether some package has a crate of this name.
    pub fn has(&self, krate: &str) -> bool {
        self.names.contains(krate)
    }

    /// Where the targets with a `path` of their own have `file`: the root
    /// file and the modules below it.
    fn under_own_paths(&self, package: &Package, file: &str) -> Vec<(String, Vec<String>)> {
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

/// Whether a Go file is built for one system or machine alone, by its name:
/// `x_windows_test.go`, `x_linux_arm64.go`.
pub fn is_for_one_platform(file: &str) -> bool {
    let name = parts(file).pop().unwrap_or_default();
    let stem = name.strip_suffix(".go").unwrap_or(name);
    let stem = stem.strip_suffix("_test").unwrap_or(stem);
    let last = stem.split('_').skip(1).last();
    last.is_some_and(|w| SYSTEMS.contains(&w) || MACHINES.contains(&w))
}

/// How `go test` was called, as far as the command says.
#[derive(Default)]
pub(super) struct GoRun {
    /// `None` when the command does not tell: a script or `make` runs it.
    tags: Option<BTreeSet<String>>,
}

impl GoRun {
    /// Reads the flags of the one `go test` in `command`: those of a
    /// `go vet` before it are not its own.
    pub fn new(command: Option<&str>) -> Self {
        static TAGS: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"(?:^|\s)--?tags[= ]\s*(?:"([^"]*)"|'([^']*)'|(\S+))"#));
        let Some(command) = command else {
            return Self::default();
        };
        let runs = |c: &str| c.matches("go test").count() + c.matches("gotestsum").count();
        let commands = simple_commands(command);
        let mut tested = commands.iter().filter(|c| runs(c) > 0);
        let (Some(run), None) = (tested.next(), tested.next()) else {
            return Self::default();
        };
        // What comes after `-args` is for the tests.
        let end = ["-args", "--args"]
            .iter()
            .filter_map(|a| run.find(&format!(" {a} ")))
            .min();
        let run = &run[..end.unwrap_or(run.len())];
        // `$(go list ./...)` gives packages; another variable may be a flag.
        static PACKAGES: LazyLock<Regex> =
            LazyLock::new(|| regex(r"\$\(\s*go list\b[^()]*\)|`\s*go list\b[^`]*`"));
        let run = PACKAGES.replace_all(run, " ");
        let set = std::env::var("GOFLAGS").unwrap_or_default();
        let other = ["GOOS", "GOARCH", "GOFLAGS"]
            .iter()
            .any(|v| command.contains(v));
        if runs(&run) != 1 || other || run.contains(['$', '`']) || set.contains("tags") {
            return Self::default();
        }
        let tags = TAGS
            .captures_iter(&run)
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

/// The commands of a shell line, apart at `&&`, `||`, `;`, `|`, `&` and line
/// ends outside quotes.
fn simple_commands(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quote = None;
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            escaped = false;
            if c == '\n' {
                // A command goes on in the next line.
                out.last_mut().expect("never empty").pop();
                out.last_mut().expect("never empty").push(' ');
                continue;
            }
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '"' | '\'') {
            quote = Some(c);
        } else if quote.is_none() && matches!(c, '&' | '|' | ';' | '\n') {
            out.push(String::new());
            continue;
        }
        out.last_mut().expect("never empty").push(c);
    }
    out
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

fn is_script(p: &Path) -> bool {
    matches!(
        Language::from_path(p),
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx)
    )
}

/// The titles that tests in JavaScript files can have.
#[derive(Default)]
pub(super) struct Titles {
    /// Those in files without a test in the list: left out by the
    /// configuration, or without one that is recognised.
    unlisted: BTreeMap<String, Vec<String>>,
    /// Files with a test whose title is computed: `test(name, …)` in a loop.
    computed: BTreeSet<String>,
    /// Other strings, which such a title may be, and the file of each;
    /// `None` when several have it. Only read when some title is computed.
    strings: BTreeMap<String, Option<String>>,
    /// Files that were asked about their suites.
    asked: std::cell::RefCell<BTreeMap<String, ScriptFile>>,
}

impl Titles {
    /// Reads the files of `root`, of which `own` have a test in the list.
    pub fn new(root: &Path, own: &BTreeSet<&str>) -> Self {
        static TITLE: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r#"\b(?:it|test|specify)(?:\.\w+)*\s*\(\s*(?:"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`((?:[^`\\]|\\.)*)`)"#,
            )
        });
        static COMPUTED: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r#"\b(?:it|test|specify)(?:\.\w+)*\s*\(\s*[A-Za-z_$][\w$.]*(?:\[[^\]\n]*\]|\([^()\n]*\))*\s*[,+]|\.each\b[^;]{0,4000}?\)\s*\(\s*["'`]\s*[%$]"#,
            )
        });
        static STRING: LazyLock<Regex> = LazyLock::new(|| {
            regex(r#""((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`((?:[^`\\]|\\.)*)`"#)
        });
        let text = |c: &regex::Captures<'_>| {
            let m = c.get(1).or(c.get(2)).or(c.get(3));
            super::squeeze(&m.map_or("", |m| m.as_str()).replace('\\', ""))
        };
        let mut out = Self::default();
        let mut listed = Vec::new();
        for rel in files(root, is_script) {
            let Some(source) = read(root, &rel) else {
                continue;
            };
            if COMPUTED.is_match(&source) {
                out.computed.insert(rel.clone());
            }
            if !own.contains(rel.as_str()) {
                for title in TITLE.captures_iter(&source).map(|c| text(&c)) {
                    let files = out.unlisted.entry(title).or_default();
                    if files.last() != Some(&rel) {
                        files.push(rel.clone());
                    }
                }
            }
            listed.push(rel);
        }
        if out.computed.is_empty() {
            return out;
        }
        for rel in listed {
            let Some(source) = read(root, &rel) else {
                continue;
            };
            // A title is no other test's.
            let rest = TITLE.replace_all(&source, " ");
            for s in STRING.captures_iter(&rest).map(|c| text(&c)) {
                out.strings
                    .entry(s)
                    .and_modify(|f| *f = f.take().filter(|f| *f == rel))
                    .or_insert_with(|| Some(rel.clone()));
            }
        }
        out
    }

    /// Whether a test that is not in the list, or one of a file other than
    /// `file` that computes its title, can have this title in these suites.
    pub fn may_be_elsewhere(&self, root: &Path, title: &str, suites: &[&str], file: &str) -> bool {
        let has_suites = |f: &String| {
            suites.is_empty()
                || self
                    .asked
                    .borrow_mut()
                    .entry(f.clone())
                    .or_insert_with(|| ScriptFile::new(Some(root), f))
                    .has_all(suites.iter().copied())
        };
        self.unlisted
            .get(title)
            .is_some_and(|files| files.iter().any(has_suites))
            || (self
                .strings
                .get(title)
                .is_some_and(|f| f.as_deref() != Some(file))
                && self.computed.iter().any(|f| f != file && has_suites(f)))
    }
}

/// What a JavaScript file with tests says about its suites.
#[derive(Default)]
pub(super) struct ScriptFile {
    text: String,
    /// Names that are given as a title: `describe(NAME, () => …)`.
    names: BTreeSet<String>,
}

impl ScriptFile {
    pub fn new(root: Option<&Path>, file: &str) -> Self {
        static NAMED: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\(\s*([A-Za-z_$][\w$]*)\s*,\s*(?:\{[^{}]*\}\s*,\s*)?(?:async\b\s*)?(?:function\b|\([^()]*\)\s*(?::[^=]*)?=>|\w+\s*=>)",
            )
        });
        let text = root.and_then(|r| read(r, file)).unwrap_or_default();
        let names = NAMED.captures_iter(&text).map(|c| c[1].to_string());
        Self {
            names: names.collect(),
            text: super::squeeze(&text),
        }
    }

    /// Whether `name` is a variable that holds the title of a suite.
    pub fn names_a_suite(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Whether each of these titles is written in the file.
    pub fn has_all<'t>(&self, titles: impl Iterator<Item = &'t str>) -> bool {
        titles
            .map(str::trim)
            .filter(|t| t.contains(char::is_alphanumeric))
            .all(|t| {
                ['"', '\'', '`']
                    .iter()
                    .any(|q| self.text.contains(&format!("{q}{t}{q}")))
            })
    }
}

// -------------------------------------------------------------- Kotlin

/// The classes that Kotlin source declares, each with what comes between
/// its name and its body: `class A(b: B) : C(b)` needs no body.
pub(super) fn kotlin_classes(text: &str) -> Vec<(&str, &str)> {
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| regex(r"\b(?:class|interface|object)[ \t]+(\w+)"));
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^\s*(?:$|@|//|/\*|\}|(?:class|interface|object|fun|val|var|abstract|open|final|sealed|data|enum|annotation|value|inline|internal|private|public|protected|typealias|import)\b)",
        )
    });
    let mut out = Vec::new();
    for c in CLASS.captures_iter(text) {
        let name = c.get(1).expect("the group always matches");
        let rest = &text[name.end()..];
        let mut depth = 0usize;
        let end = rest.char_indices().find(|&(i, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            match c {
                '{' | '}' | ';' => true,
                '\n' if depth == 0 => {
                    let line = rest[i + 1..].lines().next().unwrap_or_default();
                    NEXT.is_match(line)
                }
                _ => false,
            }
        });
        out.push((name.as_str(), &rest[..end.map_or(rest.len(), |(i, _)| i)]));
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
            r"\b\w+\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(|\b(?:assert|require)\.\w+\s*\(|\b(?i:assert|require|check|expect|verify|compare|want|equal|ensure)\w*\s*\(\s*t\s*,",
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
            GO.is_match(&GUARD.replace_all(&without_functions(&own, false), " "))
        }
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
            let own = without_calls(&body.join("\n"), &["test", "it", "describe"], true);
            JS.is_match(&without_functions(&own, true))
        }
        Some(Language::Python) => PY.is_match(&without_subtests(body)),
        _ => false,
    }
}

/// Whether the body of `t` opens a subtest of pytest or unittest.
pub(super) fn has_subtests(root: Option<&Path>, t: &TestCase) -> bool {
    let Some(text) = root.and_then(|r| read(r, &t.file)) else {
        return false;
    };
    let from = t.line.saturating_sub(1);
    text.lines()
        .skip(from)
        .take(t.end_line.saturating_sub(from))
        .any(|l| OPENS_SUBTEST.is_match(l))
}

/// `text`, from [`without_calls`], without the functions that are only
/// declared in it: a check that every subtest would have called asserts
/// nothing when they are skipped. One that is called outside them stays, and
/// what a loop or a cleanup is given. The first function `script` has is the
/// test itself.
fn without_functions(text: &str, script: bool) -> String {
    static GO: LazyLock<Regex> = LazyLock::new(|| regex(r"\bfunc\s*\("));
    static JS: LazyLock<Regex> =
        LazyLock::new(|| regex(r"=>\s*|\bfunction\b\s*\*?\s*\w*\s*\([^()]*\)[^{\n]*"));
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(\w+)\s*(?::=|[:=])\s*(?:async\b\s*)?(?:\([^()]*\)|\w+)?\s*$|\bfunction\b\s*\*?\s*(\w+)",
        )
    });
    static RUNS: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"\b(?:forEach|map|each|times|then|Do|Go|Cleanup|Test)\s*\([^()]*(?:\([^()]*\)\s*)?$")
    });
    let pattern: &Regex = if script { &JS } else { &GO };
    let mut out = String::with_capacity(text.len());
    let mut bodies: Vec<(Option<String>, &str)> = Vec::new();
    let mut at = 0;
    let mut first = script;
    while let Some(m) = pattern.find_at(text, at) {
        // Go's `func (s *Suite) TestA(` is the test.
        if std::mem::take(&mut first) || (!script && text[..m.start()].trim().is_empty()) {
            out.push_str(&text[at..m.end()]);
            at = m.end();
            continue;
        }
        let Some(body) = body_after(text, if script { m.end() } else { m.end() - 1 }, script)
        else {
            out.push_str(&text[at..m.end()]);
            at = m.end();
            continue;
        };
        let head = &text[..if m.as_str().starts_with("function") {
            m.end()
        } else {
            m.start()
        }];
        let line = head.rfind('\n').map_or(0, |i| i + 1);
        let called_here = text[body.end..]
            .trim_start_matches([')', ' '])
            .starts_with('(');
        if called_here || RUNS.is_match(&head[line..]) {
            out.push_str(&text[at..body.start]);
            at = body.start;
            continue;
        }
        let name = NAME.captures(&head[line..]);
        let name = name.and_then(|c| c.get(1).or(c.get(2)).map(|n| n.as_str().to_string()));
        bodies.push((name, &text[body.clone()]));
        out.push_str(&text[at..head.len().max(at)]);
        out.push(' ');
        at = body.end;
    }
    out.push_str(&text[at..]);
    // A function that is called may call the next one.
    while let Some(i) = bodies.iter().position(|(name, _)| {
        name.as_ref().is_some_and(|n| {
            out.match_indices(n.as_str()).any(|(i, _)| {
                let before = out[..i].chars().next_back();
                let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
                !before.is_some_and(word)
                    && !out[..i].trim_end().ends_with("function")
                    && out[i + n.len()..].trim_start().starts_with('(')
            })
        })
    }) {
        let (_, body) = bodies.swap_remove(i);
        out.push('\n');
        out.push_str(&without_functions(body, false));
    }
    out
}

/// The body of the function whose parameters, or in a script whose body,
/// start at `from`.
fn body_after(text: &str, from: usize, script: bool) -> Option<std::ops::Range<usize>> {
    let closed = |open: usize| -> usize {
        let mut depth = 0usize;
        for (i, c) in text[open..].char_indices() {
            match c {
                '(' | '{' | '[' => depth += 1,
                ')' | '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return open + i + 1;
                    }
                }
                _ => {}
            }
        }
        text.len()
    };
    if script {
        if text[from..].starts_with('{') {
            return Some(from..closed(from));
        }
        // `(got) => assert.equal(got, 4)`.
        let mut at = from;
        while let Some(c) = text[at..].chars().next() {
            match c {
                '(' | '{' | '[' => at = closed(at),
                ')' | '}' | ']' | ',' | ';' | '\n' => break,
                _ => at += c.len_utf8(),
            }
        }
        return Some(from..at);
    }
    let mut at = closed(from);
    while let Some(c) = text[at..].chars().next() {
        match c {
            '{' if ["interface", "struct"]
                .iter()
                .any(|w| text[..at].trim_end().ends_with(w)) =>
            {
                at = closed(at);
            }
            '{' => return Some(at..closed(at)),
            '(' | '[' => at = closed(at),
            // Only a type.
            ')' | '}' | ']' | ',' | ';' | '\n' | '=' => return None,
            _ => at += c.len_utf8(),
        }
    }
    None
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

static OPENS_SUBTEST: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*(?:async\s+)?with\b.*\b(?:subTest|subtests\.test)\s*\("));

/// Python lines without comments, the blocks of `subTest` and `subtests`,
/// and the functions that only those call.
fn without_subtests(lines: &[&str]) -> String {
    static NESTED: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(?:async\s+)?def\s+(\w+)"));
    static LAMBDA: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?:(\w+)\s*(?::[^=]*)?=\s*)?\blambda\b.*$"));
    enum In {
        Subtest(usize),
        Function(usize),
    }
    let mut out = String::new();
    let mut bodies: Vec<(String, String)> = Vec::new();
    let mut inside: Option<In> = None;
    let mut test = false;
    for line in lines {
        let indent = line.len() - line.trim_start().len();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        match inside {
            Some(In::Subtest(i)) if indent > i => continue,
            Some(In::Function(i)) if indent > i => {
                let body = &mut bodies.last_mut().expect("it was opened").1;
                body.push_str(line);
                body.push('\n');
                continue;
            }
            _ => inside = None,
        }
        if OPENS_SUBTEST.is_match(line) {
            inside = Some(In::Subtest(indent));
        } else if let Some(c) = NESTED
            .captures(line)
            .filter(|_| std::mem::replace(&mut test, true))
        {
            inside = Some(In::Function(indent));
            bodies.push((c[1].to_string(), String::new()));
        } else if let Some(c) = LAMBDA.captures(line) {
            let whole = c.get(0).expect("the whole match");
            let name = c.get(1).map_or("", |m| m.as_str()).to_string();
            bodies.push((name, whole.as_str().to_string()));
            out.push_str(&line[..whole.start()]);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    let called = |out: &str, name: &str| {
        !name.is_empty()
            && out.match_indices(name).any(|(i, _)| {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                !out[..i].chars().next_back().is_some_and(word)
                    && out[i + name.len()..].starts_with('(')
            })
    };
    while let Some(i) = bodies.iter().position(|(name, _)| called(&out, name)) {
        out.push_str(&bodies.swap_remove(i).1);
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
        // Only the flags of `go test` itself count.
        for (command, expected) in [
            ("go vet -tags=x ./... && go test ./...", Some(false)),
            (
                "go vet ./... ; go test -run 'A|B' -tags x ./...",
                Some(true),
            ),
            ("go test \\\n  -tags x \\\n  ./...", Some(true)),
            ("go test ./... | tee -tags x", Some(false)),
            ("go test ./... -args -tags x", Some(false)),
            ("gotestsum --junitfile r.xml -- -tags=x ./...", Some(true)),
            ("go test $(go list ./... | grep -v /gen/)", None),
            ("go test $(go list ./...)", Some(false)),
            ("go test $FLAGS ./...", None),
            ("go test -tags \"$TAGS\" ./...", None),
        ] {
            assert_eq!(run(command).holds("x"), expected, "{command}");
        }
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

    #[test]
    fn a_check_that_nothing_calls_is_left_out() {
        let go = |body: &str| {
            let text = format!("func TestA(t *testing.T) {{\n{body}\n}}");
            without_functions(&without_calls(&text, &[".Run"], false), false).contains("Fatal")
        };
        let check = "check := func(t *testing.T, n int) interface{} { t.Fatal(n) }\n";
        for (body, expected) in [
            ("t.Fatal(1)", true),
            (check, false),
            (
                &format!("{check}t.Run(\"a\", func(t *testing.T) {{ check(t, 1) }})"),
                false,
            ),
            (&format!("{check}check(t, 1)"), true),
            (
                "rows := []row{{\"a\", func(n int) { t.Fatal(n) }}, {\"b\", nil}}",
                false,
            ),
            ("func() { t.Fatal(1) }()", true),
            ("t.Cleanup(func() { t.Fatal(1) })", true),
            ("type row struct { check func(n int) }\nt.Fatal(1)", true),
        ] {
            assert_eq!(go(body), expected, "{body}");
        }
        let js = |body: &str| {
            let text = format!("test('a', async (t) => {{\n{body}\n}})");
            without_functions(&without_calls(&text, &["test"], true), true).contains("assert")
        };
        for (body, expected) in [
            ("assert(1);", true),
            ("const check = (n) => assert(n);\nfoo();", false),
            ("const check = (n) => { assert(n); };", false),
            ("function check(n) { assert(n); }", false),
            ("function check(n) { assert(n); }\ncheck(1);", true),
            ("const check = (n) => assert(n);\ncheck(1);", true),
            ("const rows = [{ check: (n) => assert(n) }];", false),
            ("rows.forEach((n) => { assert(n); });", true),
            ("const rows = [1].map((n) => n);\nassert(rows);", true),
        ] {
            assert_eq!(js(body), expected, "{body}");
        }
        let py = |body: &str| {
            let text = format!("def test_a(self):\n{body}");
            without_subtests(&text.lines().collect::<Vec<_>>()).contains("assert")
        };
        for (body, expected) in [
            ("    assert 1", true),
            ("    def check(n):\n        assert n", false),
            ("    def check(n):\n        assert n\n    check(1)", true),
            ("    check = lambda n: self.assertTrue(n)", false),
            (
                "    check = lambda n: self.assertTrue(n)\n    check(1)",
                true,
            ),
            (
                "    rows = [(1, lambda n: self.assertTrue(n))]\n    x = 2",
                false,
            ),
        ] {
            assert_eq!(py(body), expected, "{body}");
        }
    }

    #[test]
    fn a_kotlin_class_needs_no_body() {
        let text = "class A : B(C())\nclass D(\n    private val e: E,\n) : F(e)\n\n@Tag(\"x\")\nclass G :\n    H() {\n    fun i() {}\n}\nobject J : K()";
        let bases: Vec<(&str, String)> = kotlin_classes(text)
            .into_iter()
            .map(|(n, h)| (n, h.split_whitespace().collect()))
            .collect();
        let expected = [
            ("A", ":B(C())"),
            ("D", "(privatevale:E,):F(e)"),
            ("G", ":H()"),
            ("J", ":K()"),
        ];
        assert_eq!(bases, expected.map(|(n, h)| (n, h.to_string())));
    }
}
