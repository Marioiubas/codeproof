//! What the project's own files say about where a test is and which build has
//! it: Cargo's packages and `#[path]` modules, and whether a test asserts
//! outside its subtests.

use super::parts;
use crate::language::Language;
use crate::model::TestCase;
use regex::Regex;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

/// Files read at most, and the most of each.
const MOST_FILES: usize = 50_000;
const MOST_BYTES: u64 = 1 << 20;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

pub(super) fn read(root: &Path, rel: &str) -> Option<String> {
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
/// Files that were read for one run: many tests ask for the same.
#[derive(Default)]
pub(super) struct Texts<'a> {
    root: Option<&'a Path>,
    known: RefCell<HashMap<String, Rc<Text>>>,
    /// The Go helpers of a directory that were looked into.
    helpers: RefCell<HashMap<(String, String), bool>>,
    /// The shared group of each test, and the files that include one.
    groups: RefCell<HashMap<(String, usize), Option<String>>>,
    users: RefCell<HashMap<(String, String), bool>>,
}

#[derive(Default)]
pub(super) struct Text {
    pub whole: String,
    /// Where each line starts, and the end.
    starts: Vec<usize>,
}

impl Text {
    /// The lines `from` to `to`, counted from 1.
    pub fn lines(&self, from: usize, to: usize) -> &str {
        let at = |line: usize| self.starts.get(line).copied().unwrap_or(self.whole.len());
        let from = at(from.saturating_sub(1));
        &self.whole[from..at(to).max(from)]
    }

    pub fn of(&self, t: &TestCase) -> &str {
        self.lines(t.line, t.end_line.max(t.line))
    }
}

impl<'a> Texts<'a> {
    pub fn new(root: Option<&'a Path>) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }

    /// [`shared_group`] of a test.
    pub fn group_of(&self, t: &TestCase) -> Option<String> {
        let key = (t.file.clone(), t.line);
        let mut known = self.groups.borrow_mut();
        let of = known.entry(key);
        of.or_insert_with(|| shared_group(self, t)).clone()
    }

    /// Whether a spec file includes the shared group `name`.
    pub fn includes(&self, file: &str, name: &str) -> bool {
        let key = (file.to_string(), name.to_string());
        let mut known = self.users.borrow_mut();
        let of = known.entry(key);
        *of.or_insert_with(|| includes_group(self, file, name))
    }

    /// The text of a file, empty when it cannot be read.
    pub fn get(&self, file: &str) -> Rc<Text> {
        if let Some(text) = self.known.borrow().get(file) {
            return text.clone();
        }
        let whole = self.root.and_then(|r| read(r, file)).unwrap_or_default();
        let ends = whole.match_indices('\n').map(|(i, _)| i + 1);
        let starts = std::iter::once(0).chain(ends).collect();
        let text = Rc::new(Text { whole, starts });
        self.known
            .borrow_mut()
            .insert(file.to_string(), text.clone());
        text
    }
}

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

/// The paths that a script can mean by an import of `path`.
pub(super) fn beside(file: &str, path: &str) -> Vec<String> {
    let Some(at) = join(&dir_of(file), path) else {
        return Vec::new();
    };
    let ends = ["ts", "tsx", "mts", "cts", "js", "mjs", "cjs", "jsx"];
    let mut out = vec![at.clone()];
    // TypeScript imports `./a.ts` as `./a.js`.
    if let Some(stem) = at.strip_suffix("js") {
        out.extend([format!("{stem}ts"), format!("{stem}tsx")]);
    }
    out.extend(ends.map(|e| format!("{at}.{e}")));
    out.extend(ends.map(|e| format!("{at}/index.{e}")));
    out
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

/// The commands of a shell line, apart at `&&`, `||`, `;`, `|`, `&` and line
/// ends outside quotes.
pub(super) fn simple_commands(line: &str) -> Vec<String> {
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

/// A check for an error of what comes before the test's own work.
static GUARD: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"\bif\b[^{}]*\berr\w*\s*!=\s*nil[^{}]*\{[^{}]*\}|\b(?:assert|require)\.(?:NoError|Nil)f?\s*\([^,()]*,\s*err\b",
    )
});
/// What fails a Go test by itself.
static GO: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\b\w+\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(|\b(?:assert|require)\.\w+\s*\(")
});
/// A helper that sounds like a check: `requireEqual(t, a, b)`.
static HELPER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\b((?i:assert|require|check|expect|verify|compare|want|equal|ensure)\w*)\s*\(\s*t\s*,")
});

static FAILS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(?:t|tb)\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\b|\bpanic\("));
static SOUNDS: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^(?i:assert|require|check|expect|verify|compare|want|equal|ensure|must|should)")
});

/// Whether the Go function `name` of the package in `dir` can fail its test.
/// `requireDocker(t, url)` may only log. One that is not found is taken at
/// its name.
fn helper_can_fail(texts: &Texts<'_>, dir: &str, name: &str) -> bool {
    /// Any that is given the test.
    static GIVEN: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?:^|[^.\w])(\w+)\s*\(\s*(?:t|tb)\s*[,)]"));
    let Some(root) = texts.root else { return true };
    let key = (dir.to_string(), name.to_string());
    if let Some(&said) = texts.helpers.borrow().get(&key) {
        return said;
    }
    let mut files: Vec<String> = match std::fs::read_dir(root.join(dir)) {
        Ok(all) => all
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".go"))
            .collect(),
        Err(_) => return true,
    };
    files.sort();
    let mut open = vec![name.to_string()];
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut said = false;
    while let Some(name) = open.pop() {
        if !done.insert(name.clone()) {
            continue;
        }
        let head = regex(&format!(r"(?m)^func\s+{}\s*[\[(]", regex::escape(&name)));
        let mut found = false;
        for file in &files {
            let rel = if dir.is_empty() {
                file.clone()
            } else {
                format!("{dir}/{file}")
            };
            let text = texts.get(&rel);
            let Some(m) = head.find(&text.whole) else {
                continue;
            };
            found = true;
            let body = &text.whole[m.end()..];
            let body = &body[..body.find("\n}").unwrap_or(body.len())];
            // What its subtests check is not known to have run.
            let body = without_calls(body, &[".Run"], false);
            let body = GUARD.replace_all(&body, " ");
            // `fail := t.Errorf` too.
            said |= FAILS.is_match(&body) || GO.is_match(&body);
            open.extend(GIVEN.captures_iter(&body).map(|c| c[1].to_string()));
        }
        said |= !found && SOUNDS.is_match(&name);
        if said {
            break;
        }
    }
    texts.helpers.borrow_mut().insert(key, said);
    said
}

/// Whether `t` asserts something outside its subtests. When they are all
/// skipped, that is all it can have checked.
pub(super) fn asserts_itself(texts: &Texts<'_>, t: &TestCase, lang: Option<Language>) -> bool {
    let text = texts.get(&t.file);
    asserts_outside(texts, &t.file, text.of(t), lang)
}

/// Whether one of the subtests of `t` at these paths, which passed, asserts
/// something outside its own subtests. Only where the whole path is written:
/// each call that the path can be of has to assert, so one with a computed
/// title that can have subtests speaks against all it can be. That an
/// assertion is there does not show that it ran: this is no evidence, and
/// only keeps a run whose exit code is the evidence from being refused.
pub(super) fn subtest_asserts_itself(
    texts: &Texts<'_>,
    t: &TestCase,
    lang: Option<Language>,
    ran: &HashSet<String>,
) -> bool {
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r#"(\.\s*)?\b(?:Run|test|it|describe|suite)(?:\.\w+)?\s*\(\s*(?:"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`([^`$\\]*)`)?\s*([,+])?"#,
        )
    });
    // `/^a/i` before `.test(`: no subtest.
    let after_pattern = |before: &str| {
        let before = before.trim_end_matches(|c: char| c.is_ascii_lowercase());
        let before = before.strip_suffix('/').unwrap_or_default();
        before.ends_with(|c: char| !c.is_whitespace() && !matches!(c, '/' | '*'))
    };
    let script = match lang {
        Some(Language::Go) => false,
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => true,
        _ => return false,
    };
    if ran.is_empty() {
        return false;
    }
    let text = texts.get(&t.file);
    let body = text.of(t);
    // Those in each other are looked at again.
    let mut left = 16 * body.len();
    // The calls around, by their ends: the path of each, `None` when a part
    // of it is computed.
    let mut open: Vec<(usize, Option<String>)> = Vec::new();
    // What the calls of a path say.
    let mut said: HashMap<String, bool> = HashMap::new();
    // Whether one that is not known by its path can be a group.
    let mut computed = false;
    let mut is_test = true;
    for c in CALL.captures_iter(body) {
        let at = c.get(0).expect("the whole match");
        let member = c.get(1).is_some();
        if !member && (!script || std::mem::take(&mut is_test)) {
            // The test itself, or a function of the project.
            continue;
        }
        if member && after_pattern(&body[..at.start()]) {
            continue;
        }
        let call = call_at(&body[at.start()..]);
        let Some(rest) = left.checked_sub(call.len()) else {
            return false;
        };
        left = rest;
        while open.last().is_some_and(|(end, _)| *end <= at.start()) {
            open.pop();
        }
        let title = c.get(2).or(c.get(3)).or(c.get(4));
        let title = title.filter(|_| c.get(5).is_some_and(|m| m.as_str() == ","));
        let title = title.map(|t| super::subtests::letters(t.as_str()));
        let title = title.filter(|t| !t.is_empty());
        let path = match (open.last(), title) {
            (None, Some(title)) => Some(title),
            (Some((_, Some(above))), Some(title)) => {
                Some(format!("{above}{}{title}", super::subtests::SEP))
            }
            _ => None,
        };
        open.push((at.start() + call.len(), path.clone()));
        let Some(path) = path else {
            // One that only checks something is no group.
            computed |= !call.contains(['{', '>']) || CALL.find_iter(call).nth(1).is_some();
            continue;
        };
        if !ran.contains(&path) {
            continue;
        }
        // What Go runs is its function alone.
        let from = if script {
            Some(0)
        } else {
            call.find("func")
                .and_then(|f| Some(f + call[f..].find('{')?))
        };
        let asserts = from.is_some_and(|f| asserts_outside(texts, &t.file, &call[f..], lang));
        *said.entry(path).or_insert(true) &= asserts;
    }
    !computed && said.values().any(|asserts| *asserts)
}

/// The call that `text` begins with, to the bracket that ends it.
fn call_at(text: &str) -> &str {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut comment_to = 0;
    for (i, c) in text.char_indices() {
        if i < comment_to {
            continue;
        }
        if quote.is_none() && c == '/' {
            let ends = match text.as_bytes().get(i + 1) {
                Some(b'/') => "\n",
                Some(b'*') => "*/",
                _ => continue,
            };
            comment_to = text[i + 2..].find(ends).map_or(text.len(), |e| i + 2 + e);
            continue;
        }
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(q) if c == q || (c == '\n' && q != '`') => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '(' => depth += 1,
                ')' if depth <= 1 => return &text[..=i],
                ')' => depth -= 1,
                _ => {}
            },
        }
    }
    text
}

/// What declares a test or subtest in a script.
const SCRIPT_CALLS: &[&str] = &[
    "test",
    "it",
    "describe",
    "suite",
    "test.skip",
    "test.only",
    "test.todo",
    "it.skip",
    "it.only",
    "it.todo",
    "describe.skip",
    "describe.only",
    "describe.todo",
];

/// Whether the text of a test asserts something outside its subtests.
fn asserts_outside(texts: &Texts<'_>, file: &str, body: &str, lang: Option<Language>) -> bool {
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
    match lang {
        Some(Language::Go) => {
            let own = without_calls(body, &[".Run"], false);
            let own = without_functions(&own, false);
            let own = GUARD.replace_all(&own, " ");
            HELPER.captures_iter(&own).any(|c| {
                let dir = file.rsplit_once('/').map_or("", |(d, _)| d);
                helper_can_fail(texts, dir, &c[1])
            }) || GO.is_match(&own)
        }
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
            let own = without_calls(body, SCRIPT_CALLS, true);
            JS.is_match(&without_functions(&own, true))
        }
        Some(Language::Python) => PY.is_match(&without_subtests(&body.lines().collect::<Vec<_>>())),
        _ => false,
    }
}

/// Whether a Python test does nothing but open one subtest, once: outside it
/// are only values, and calls that a value is taken from.
pub(super) fn is_one_subtest(texts: &Texts<'_>, t: &TestCase) -> bool {
    static AGAIN: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(?:for|while)\b"));
    static VALUE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*[\w.]+(?:\s*:[^=]+)?\s*=[^=]"));
    let text = texts.get(&t.file);
    let lines: Vec<&str> = text.of(t).lines().collect();
    let opened = lines.iter().filter(|l| OPENS_SUBTEST.is_match(l)).count();
    let outside = without_subtests(&lines);
    // The head can be over several lines, and has a docstring below it.
    let mut rest = outside.lines().skip_while(|l| !l.trim_end().ends_with(':'));
    opened == 1
        && rest.next().is_some()
        && !AGAIN.is_match(&outside)
        && rest.all(|l| {
            let l = l.trim();
            VALUE.is_match(l) || l == "pass" || l == "return" || l.starts_with(['"', '\''])
        })
}

/// The group of shared examples that `t` stands in, by its name.
fn shared_group(texts: &Texts<'_>, t: &TestCase) -> Option<String> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r#"^\s*(?:RSpec\.)?(?:shared_examples|shared_examples_for|shared_context)[\s(]+(?:"([^"]+)"|'([^']+)'|:(\w+))"#,
        )
    });
    let text = texts.get(&t.file);
    let lines: Vec<&str> = text.lines(1, t.line).lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut around = lines.last().map(|l| indent(l))?;
    for line in lines.iter().rev().filter(|l| !l.trim().is_empty()) {
        if indent(line) >= around {
            continue;
        }
        around = indent(line);
        if let Some(c) = GROUP.captures(line) {
            let name = c.get(1).or(c.get(2)).or(c.get(3))?;
            return Some(name.as_str().to_string());
        }
    }
    None
}

/// Whether a spec file has the shared examples of the group `name`.
fn includes_group(texts: &Texts<'_>, file: &str, name: &str) -> bool {
    let text = texts.get(file.trim_start_matches("./"));
    let includes = regex(&format!(
        r#"\b(?:include_examples|include_context|it_behaves_like|it_should_behave_like)[\s(]+["':]{}(?:["']|\b)"#,
        regex::escape(name)
    ));
    includes.is_match(&text.whole)
}

/// Whether the text of a Python test opens a subtest of pytest or unittest.
pub(super) fn has_subtests(text: &str) -> bool {
    text.lines().any(|l| OPENS_SUBTEST.is_match(l))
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

/// What each class of a Python file has of its own, methods and what it sets
/// (`test_a = None`), by where its first line starts.
pub(super) fn python_members(text: &str) -> HashMap<usize, BTreeSet<String>> {
    static MEMBER: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\s*(?:(?:async\s+)?def\s+(\w+)|(\w+)\s*(?::[^=]*)?=[^=])"));
    let mut out: HashMap<usize, BTreeSet<String>> = HashMap::new();
    // The blocks around a line: where a class starts, or none for others.
    let mut open: Vec<(usize, Option<usize>)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let own = line.trim_start();
        if own.is_empty() || own.starts_with(['#', ')']) {
            continue;
        }
        let indent = line.len() - own.len();
        while open.last().is_some_and(|(i, _)| indent <= *i) {
            open.pop();
        }
        if own.starts_with("class ") {
            open.push((indent, Some(start)));
            out.entry(start).or_default();
            continue;
        }
        let member = MEMBER.captures(line);
        if let (Some((_, Some(class))), Some(c)) = (open.last(), &member)
            && let Some(name) = c.get(1).or(c.get(2))
        {
            let of = out.entry(*class).or_default();
            of.insert(name.as_str().to_string());
        }
        if own.starts_with("def ") || own.starts_with("async def ") {
            open.push((indent, None));
        }
    }
    out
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
