//! What a project's set-up says about how its tests run.
//!
//! Some tests can fail under one runner and not under another: an `expect` in
//! an RxJS subscriber fails a test on Node and is only printed under jsdom;
//! pytest collects `price_tests.py` when `python_files` or the command names
//! it, and never otherwise. What says so is read here, from the
//! `test_command` and from the configuration files between a source file and
//! the project's root. A test counts as one that does not run only when all
//! that could say otherwise was read and says no; where something was not
//! read, or not understood, nothing is held against the tests.

use super::ScannedFile;
use super::jest::{self, Project};
use crate::config::CodeProofConfig;
use crate::earlier;
use crate::language::Language;
use crate::matcher::path_matches;
use serde_json::Value;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What is known for one file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileSetup {
    /// Jest runs it in jsdom, which reports what is thrown outside a test to
    /// its window and carries on.
    pub jsdom: bool,
    /// The project depends on RxJS.
    pub rxjs: bool,
    /// On one before 7.
    pub rxjs_ends: bool,
    /// pytest runs the project's tests, and does not collect this file.
    pub uncollected: bool,
    /// pytest runs the project's tests, with nothing that awaits an
    /// `async def` test which does not ask for it.
    pub unawaited: bool,
    /// A `conftest.py` may do something before each Python test.
    pub prepared: bool,
    /// Maven runs the tests: Surefire leaves out the classes in classes,
    /// but for those JUnit finds in them itself.
    pub maven: bool,
    /// Maven, Gradle or `java -ea` runs the tests, which switch Java's
    /// `assert` on, and nothing that was read says otherwise.
    pub asserts_on: bool,
    /// Bun may run the tests.
    pub bun: bool,
    /// Rust: the system the tests are built for, where that is the one this
    /// runs on; empty where it may be another.
    pub host: &'static str,
}

/// What one directory's configuration files say.
#[derive(Debug, Default)]
struct Directory {
    /// What Jest runs by what is configured here.
    jest: Vec<Project>,
    rxjs: bool,
    rxjs_ends: bool,
    bun: bool,
    /// Runs tests that are not Jest's.
    not_jest: bool,
    /// Something may await every `async` test.
    awaits: bool,
    /// Something says, or may say, which files pytest collects.
    names_files: bool,
    /// The Python files that are named.
    named: BTreeSet<String>,
    /// Something that runs commands (a Makefile, `tox.ini`) runs pytest.
    pytest: bool,
    /// It does so in a way that is not understood.
    pytest_unread: bool,
    /// See [`FileSetup::prepared`].
    prepared: bool,
    maven: bool,
    /// Its `pom.xml`, or one that this inherits from, says which classes are
    /// run, or was not read.
    maven_unread: bool,
    /// A build file says something of the keyword `assert`, or has parts that
    /// were not read.
    asserts_unsure: bool,
    gradle: bool,
}

/// What a project's set-up says, by directory.
#[derive(Debug, Default)]
pub struct Setup {
    command: String,
    /// What Jest runs by the environment or the configuration that the command
    /// names, and whether it also starts it without either.
    named: Option<Vec<Project>>,
    plain: bool,
    directories: BTreeMap<PathBuf, Directory>,
    /// The Python modules, of those pytest does not collect by their name,
    /// that another file mentions.
    imported: BTreeSet<String>,
    /// Some file imports modules by what is in a directory.
    imports_found: bool,
    /// RxJS is told to throw what a subscriber throws to who subscribes.
    throws_at_once: bool,
    /// The files that a requirement is about, of those whose directories could
    /// be there for tests by their names.
    products: BTreeSet<String>,
    /// Rust: the tests are built for the system this runs on.
    here: bool,
    /// The Go files whose build condition is decided: whether the run has each.
    go: BTreeMap<String, bool>,
}

const LARGEST: u64 = 1 << 20;

pub(super) fn read(path: &Path) -> Option<String> {
    earlier::read_text(path, LARGEST - 1)
}

fn is_js(l: Language) -> bool {
    matches!(
        l,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    )
}

fn is_jvm(l: Language) -> bool {
    matches!(l, Language::Java | Language::Kotlin)
}

/// `tests/price_tests.py` → `price_tests.py`.
fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether pytest collects a file of this name when nothing else is said.
fn collected_by_name(path: &str) -> bool {
    let name = base(path);
    name.starts_with("test_") || name.ends_with("_test.py") || name == "conftest.py"
}

impl Setup {
    /// Reads the set-up of `files`, whose tests `command` runs.
    pub fn read(files: &[ScannedFile], command: Option<&str>) -> Self {
        let mut out = Self {
            command: command.unwrap_or_default().to_string(),
            ..Self::default()
        };
        let root = files.first().and_then(|f| {
            let depth = f.rel_path.split('/').count();
            f.abs_path.ancestors().nth(depth)
        });
        if let Some(root) = root {
            (out.named, out.plain) = jest::commanded(&out.command, root);
        }
        if let Some(root) = root.filter(|_| files.iter().any(|f| f.language == Language::Rust)) {
            out.here = is_built_here(&out.command, root);
        }
        // Each directory is asked about once in each language.
        let mut asked: BTreeSet<(PathBuf, u8)> = BTreeSet::new();
        for f in files {
            let kind = match f.language {
                Language::Python => 0,
                l if is_js(l) => 1,
                l if is_jvm(l) => 2,
                _ => continue,
            };
            let depth = f.rel_path.split('/').count();
            for dir in f.abs_path.ancestors().skip(1).take(depth) {
                if !asked.insert((dir.to_path_buf(), kind)) {
                    break;
                }
                let d = out.directories.entry(dir.to_path_buf()).or_default();
                match kind {
                    0 => python(dir, d),
                    1 => {
                        let command = (Some(dir) == root).then_some(out.command.as_str());
                        javascript(dir, command, d);
                    }
                    _ => jvm(dir, d),
                }
            }
        }
        out.throws_at_once = files.iter().any(|f| {
            is_js(f.language) && f.source.contains("useDeprecatedSynchronousErrorHandling")
        });
        out.imported = imported(files);
        out.imports_found = files
            .iter()
            .filter(|f| f.language == Language::Python)
            .any(|f| {
                ["import_module(", "__import__("]
                    .iter()
                    .any(|w| f.source.contains(w))
                    && ["glob(", "iterdir(", "listdir(", "iter_modules(", "walk("]
                        .iter()
                        .any(|w| f.source.contains(w))
            });
        out
    }

    /// The same, with what the requirements say of the files. A pattern says
    /// that code in a directory called for tests is what is tested only where
    /// it names that directory, or the file: `**/*.js` is about neither.
    pub fn about(mut self, files: &[ScannedFile], config: &CodeProofConfig) -> Self {
        let patterns: BTreeSet<&String> =
            config.requirements.iter().flat_map(|r| &r.files).collect();
        let named = |f: &&ScannedFile| {
            let mut dirs: Vec<&str> = f.rel_path.split('/').collect();
            let file = dirs.pop().unwrap_or_default();
            dirs.retain(|d| {
                let d = d.to_ascii_lowercase();
                d.contains("test") || d.contains("spec")
            });
            let names = |p: &str| {
                let has = |name: &str| p.split('/').any(|s| s.eq_ignore_ascii_case(name));
                has(file) || dirs.iter().all(|d| has(d))
            };
            !dirs.is_empty() && (patterns.iter()).any(|p| names(p) && path_matches(&f.rel_path, p))
        };
        let products = files.iter().filter(named).map(|f| f.rel_path.clone());
        self.products = products.collect();
        let command = config.project.test_command.as_deref();
        self.go = crate::observed_match::conditions(files, command);
        self
    }

    /// Whether the run has a Go file that is built under a condition.
    pub fn is_built(&self, path: &str) -> Option<bool> {
        self.go.get(path).copied()
    }

    /// The same of all, as a part of a key; empty where there is none.
    pub fn built_key(&self) -> String {
        let digest = || crate::analysis_cache::digest_debug(&self.go);
        (!self.go.is_empty()).then(digest).unwrap_or_default()
    }

    /// Whether a requirement is about `file`, and not about what tests it.
    pub fn is_product(&self, file: &ScannedFile) -> bool {
        self.products.contains(&file.rel_path)
    }

    /// The directories above `file`, the nearest first.
    fn above<'a>(&'a self, file: &'a ScannedFile) -> impl Iterator<Item = &'a Directory> + 'a {
        let depth = file.rel_path.split('/').count();
        let dirs = file.abs_path.ancestors().skip(1).take(depth);
        dirs.filter_map(|d| self.directories.get(d))
    }

    /// What is known for `file`.
    pub fn of(&self, file: &ScannedFile) -> FileSetup {
        let mut out = FileSetup::default();
        let any = |is: fn(&Directory) -> bool| self.above(file).any(is);
        if is_js(file.language) {
            out.rxjs = any(|d| d.rxjs);
            out.rxjs_ends = any(|d| d.rxjs_ends);
            out.bun = names_bun(&self.command) || any(|d| d.bun);
            let elsewhere = ["vitest", "mocha", "karma", "jasmine", "node:test"];
            let other_command = !self.command.contains("jest")
                && elsewhere.iter().any(|w| self.command.contains(w));
            let own = || {
                let mut above = self.above(file).map(|d| &d.jest);
                let all = above.find(|j| !j.is_empty());
                all.is_some_and(|all| jest::in_jsdom(all, &file.abs_path))
            };
            let named = self.named.as_ref();
            out.jsdom = !other_command
                && !self.throws_at_once
                && !elsewhere.iter().any(|w| imports(&file.source, w))
                && (self.command.contains("jest") || !any(|d| d.not_jest))
                && named.is_none_or(|all| jest::in_jsdom(all, &file.abs_path))
                && (named.is_some() && !self.plain || own());
        } else if file.language == Language::Python {
            let pytest = match runs_pytest(&self.command) {
                Runs::Pytest => true,
                Runs::Caller => any(|d| d.pytest) && !any(|d| d.pytest_unread),
                Runs::Unknown => false,
            };
            out.prepared = any(|d| d.prepared);
            let name = base(&file.rel_path);
            // A function of the program's own may be called `test_connection`.
            let tests = collected_by_name(name) || looks_like_tests(&file.rel_path);
            if pytest && tests {
                out.unawaited = !any(|d| d.awaits);
                let stem = name.strip_suffix(".py").unwrap_or(name);
                out.uncollected = !collected_by_name(name)
                    && !any(|d| d.names_files)
                    && !self.above(file).any(|d| d.named.contains(name))
                    && !self.command.contains(stem)
                    && !self.imports_found
                    && !self.imported.contains(stem)
                    // It can be run by itself.
                    && !file.source.contains("__main__");
            }
        } else if is_jvm(file.language) {
            let maven = self.command.contains("mvn")
                || (!self.command.contains("gradle") && any(|d| d.maven) && !any(|d| d.gradle));
            // `-Dtest='PriceTest$Totals'`, `-Dsurefire.includes=…`
            let named = ["-Dtest", "-Dsurefire", "-Dit.test", " -f", "--file"]
                .iter()
                .any(|o| self.command.contains(o));
            out.asserts_on = runs_with_asserts(&self.command)
                && !names_asserts(&self.command)
                && !any(|d| d.asserts_unsure);
            out.maven = maven && !named && any(|d| d.maven) && !any(|d| d.maven_unread);
        } else if file.language == Language::Rust {
            out.host = if self.here { std::env::consts::OS } else { "" };
        }
        out
    }
}

/// Whether Cargo is certain to build for the system this runs on: the command
/// is a plain `cargo test`, and no configuration of Cargo's from the project's
/// directory up says more of it. What a script or another tool does with it is
/// not known.
fn is_built_here(command: &str, root: &Path) -> bool {
    static PLAIN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        let plain = r"^\s*(\w+=[\w./:-]*[ \t]+)*cargo[ \t]+(\+\w+[ \t]+)?(test|t|nextest[ \t]+run)([ \t]+[\w./:=,*-]+)*\s*$";
        regex::Regex::new(plain).expect("a constant pattern")
    });
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let home = home.or_else(|| Some(std::env::home_dir()?.join(".cargo")));
    let own = root.ancestors().map(|d| d.join(".cargo"));
    let says_more = |dir: PathBuf| {
        ["config.toml", "config"].iter().any(|name| {
            read(&dir.join(name)).is_some_and(|text| {
                let config = text.parse::<toml::Table>();
                let has = |c: &toml::Table, k: &str, of: &str| c.get(k)?.get(of).map(|_| ());
                config.map_or(true, |c| {
                    let renamed = ["test", "t", "nextest"].map(|of| has(&c, "alias", of));
                    c.contains_key("include")
                        || has(&c, "build", "target").is_some()
                        || renamed.iter().any(Option::is_some)
                })
            })
        })
    };
    // `channel = "stable-x86_64-pc-windows-gnu"`: a toolchain for another system.
    let other_host = |dir: &Path| {
        let of = ["rust-toolchain.toml", "rust-toolchain"].map(|name| read(&dir.join(name)));
        let systems = ["-linux", "-windows", "-apple", "-unknown", "-pc-"];
        of.iter()
            .flatten()
            .any(|text| systems.iter().any(|s| text.contains(s)))
    };
    PLAIN.is_match(command)
        && !root.ancestors().any(other_host)
        && !["--target", "--config", "CARGO_", "RUSTUP_", "-C"]
            .iter()
            .any(|w| command.contains(w))
        && std::env::var_os("CARGO_BUILD_TARGET").is_none()
        && !own.chain(home).any(says_more)
}

/// The modules of [`Setup::imported`].
fn imported(files: &[ScannedFile]) -> BTreeSet<String> {
    let python = || files.iter().filter(|f| f.language == Language::Python);
    let stem = |f: &ScannedFile| {
        let name = base(&f.rel_path).to_string();
        name.strip_suffix(".py").unwrap_or(&name).to_string()
    };
    let odd: BTreeSet<String> = python()
        .filter(|f| !collected_by_name(&f.rel_path) && f.source.contains("def test"))
        .map(stem)
        .collect();
    let mut out = BTreeSet::new();
    if odd.is_empty() {
        return out;
    }
    for f in python() {
        let own = stem(f);
        let words = f.source.split(|c: char| !(c.is_alphanumeric() || c == '_'));
        out.extend(
            words
                .filter(|w| *w != own && odd.contains(*w))
                .map(str::to_string),
        );
    }
    out
}

/// Whether a JavaScript file imports a module.
fn imports(source: &str, module: &str) -> bool {
    ["\"", "'"].iter().any(|q| {
        ["from ", "from", "require(", "import "]
            .iter()
            .any(|w| source.contains(&format!("{w}{q}{module}{q}")))
    })
}

fn names_bun(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "bun" | "bunx"))
}

fn javascript(dir: &Path, command: Option<&str>, d: &mut Directory) {
    let text = read(&dir.join("package.json"));
    d.bun = text.as_deref().is_some_and(names_bun)
        || ["bun.lock", "bun.lockb", "bunfig.toml"]
            .iter()
            .any(|f| earlier::is_file(&dir.join(f)));
    let json: Value = text
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for deps in ["dependencies", "devDependencies", "peerDependencies"] {
        let version = json.get(deps).and_then(|v| v.get("rxjs"));
        d.rxjs |= version.is_some();
        d.rxjs_ends |= version.and_then(Value::as_str).is_some_and(|v| {
            let major = v.trim_start_matches(|c: char| !c.is_ascii_digit());
            major.starts_with(['5', '6'])
        });
    }
    (d.jest, d.not_jest) = jest::configured(dir, &json, command);
}

/// Whether a build file or command says something of the keyword `assert`
/// that is not a plain `true`: `<enableAssertions>${ea}<`, `-da`.
fn names_asserts(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let is_word = |c: char| c.is_alphanumeric() || c == '-';
    let is_true = |v: &str| {
        let v = v.trim_start().trim_start_matches(".set");
        let v = v.trim_start_matches(|c: char| c.is_whitespace() || "=(>\"'".contains(c));
        let after = v.strip_prefix("true").and_then(|v| v.split('\n').next());
        after.is_some_and(|v| {
            v.trim().is_empty() || v.trim().starts_with(['<', ')', '}', ';', '"', '\''])
        })
    };
    lower.contains("disableassertions")
        || lower.split(|c| !is_word(c)).any(|w| w == "-da")
        || !(lower
            .replace("</enableassertions", "<")
            .split("enableassertions"))
        .skip(1)
        .all(is_true)
}

/// Whether `command` runs tests with the keyword `assert` switched on: each
/// part of it has to be understood.
fn runs_with_asserts(command: &str) -> bool {
    const OPTIONS: &[&str] = &[
        "-q",
        "--quiet",
        "-B",
        "--batch-mode",
        "-ntp",
        "--no-transfer-progress",
        "-o",
        "--offline",
        "-U",
        "-e",
        "-pl",
        "-am",
        "--no-daemon",
        "--info",
        "--stacktrace",
        "--tests",
        "--continue",
        "--rerun-tasks",
    ];
    let mut runs = false;
    for part in command.split("&&") {
        let mut words = part.split_whitespace();
        let known = match words.next().unwrap_or("") {
            "cd" => true,
            "mvn" | "./mvnw" | "mvnw" | "gradle" | "./gradlew" | "gradlew" => {
                runs = true;
                words.all(|w| !w.starts_with('-') || w.starts_with("-D") || OPTIONS.contains(&w))
            }
            // What comes after the class is the program's.
            "java" => {
                runs = true;
                words
                    .next()
                    .is_some_and(|w| matches!(w, "-ea" | "-enableassertions"))
            }
            _ => false,
        };
        if !known || part.contains(['|', ';', '`', '$', '\n']) {
            return false;
        }
    }
    runs
}

fn jvm(dir: &Path, d: &mut Directory) {
    let mut builds = vec![
        dir.join("pom.xml"),
        dir.join("gradle.properties"),
        dir.join(".mvn/maven.config"),
        dir.join(".mvn/jvm.config"),
    ];
    builds.extend(earlier::list(dir).filter(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.ends_with(".gradle") || name.ends_with(".gradle.kts")
    }));
    d.asserts_unsure = earlier::is_dir(&dir.join("buildSrc"))
        || builds.iter().filter(|p| earlier::is_file(p)).any(|p| {
            let elsewhere = ["apply from", "apply(from", "includeBuild", "buildFile"];
            read(p).is_none_or(|t| names_asserts(&t) || elsewhere.iter().any(|w| t.contains(w)))
        });
    d.maven = earlier::is_file(&dir.join("pom.xml"));
    if d.maven {
        let poms = poms(dir);
        d.maven_unread = maven_unread(dir, &poms);
        d.asserts_unsure |= poms.0.iter().any(|t| names_asserts(t));
    }
    d.gradle = [
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
    ]
    .iter()
    .any(|f| earlier::is_file(&dir.join(f)));
}

/// XML without its comments.
fn without_xml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out
}

/// Whether the `pom.xml` of a directory, or one it inherits from, says which
/// classes Surefire runs, or was not read. What Surefire leaves out when
/// nothing is said, it runs when either list is given.
fn maven_unread(dir: &Path, poms: &(Vec<String>, bool)) -> bool {
    const SAYS: &[&str] = &[
        "<include",
        "<exclude",
        "<test>",
        "surefire.",
        "suiteXmlFile",
    ];
    let options = read(&dir.join(".mvn/maven.config")).unwrap_or_default();
    let says = |t: &String| SAYS.iter().any(|w| t.contains(w));
    options.contains("test") || options.contains("surefire") || poms.1 || poms.0.iter().any(says)
}

/// The `pom.xml` of a directory and those it inherits from, without their
/// comments, and whether one of them was not read.
fn poms(dir: &Path) -> (Vec<String>, bool) {
    let (mut all, mut at) = (Vec::new(), dir.join("pom.xml"));
    while all.len() < 8 {
        let Some(text) = read(&at) else {
            return (all, true);
        };
        let text = without_xml_comments(&text);
        all.push(text.clone());
        let Some((_, parent)) = text.split_once("<parent>") else {
            return (all, false);
        };
        let parent = parent.split("</parent>").next().unwrap_or(parent);
        let tag = |name: &str| {
            let (_, v) = parent.split_once(&format!("<{name}>"))?;
            Some(v.split('<').next().unwrap_or(v).trim())
        };
        let path = tag("relativePath").unwrap_or("../pom.xml");
        if path.is_empty()
            || ["<relativePath/>", "<relativePath />"]
                .iter()
                .any(|w| parent.contains(w))
        {
            break;
        }
        let mut next = at.parent().unwrap_or(dir).join(path);
        if earlier::is_dir(&next) {
            next = next.join("pom.xml");
        }
        // One from a repository, whatever is in the directory above.
        let own = tag("artifactId").map(|a| format!("<artifactId>{a}</artifactId>"));
        if !read(&next).is_some_and(|t| own.is_some_and(|a| t.contains(&a))) {
            break;
        }
        at = next;
    }
    (all, true)
}

/// What a command has to do with pytest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    /// It runs pytest, and all it tells it was understood.
    Pytest,
    /// It runs something that has its commands in a file.
    Caller,
    Unknown,
}

/// How `command` runs pytest: each part of it has to be understood.
fn runs_pytest(command: &str) -> Runs {
    const CALLERS: &[&str] = &["tox", "nox", "make", "just"];
    let mut runs = Runs::Unknown;
    for part in command.split("&&").map(str::trim) {
        let first = part.split_whitespace().next().unwrap_or("");
        if first == "cd" {
            continue;
        }
        if CALLERS.contains(&first) && runs == Runs::Unknown && is_plain(part) {
            runs = Runs::Caller;
        } else if plain_pytest(part) && runs != Runs::Caller {
            runs = Runs::Pytest;
        } else {
            return Runs::Unknown;
        }
    }
    runs
}

/// Nothing in a command stands for something else.
fn is_plain(command: &str) -> bool {
    !command.contains([
        '*', '?', '[', '{', '$', '`', '(', '@', '|', '<', '>', ';', '%', '&', '\n',
    ])
}

/// Whether a command is pytest, told nothing that says which files it
/// collects or where it is configured, or how `async` tests run.
fn plain_pytest(command: &str) -> bool {
    /// What goes before it.
    const LEAD: &[&str] = &[
        "py", "coverage", "run", "uv", "poetry", "pipenv", "pdm", "rye", "hatch", "env", "time",
        "exec", "-m",
    ];
    const SAYS: &[&str] = &[
        "-c",
        "--config-file",
        "-o",
        "--override-ini",
        "--rootdir",
        "--confcutdir",
        "--asyncio-mode",
        "--pyargs",
    ];
    if !is_plain(command) {
        return false;
    }
    let mut words = command.split_whitespace().skip_while(|w| {
        // `.venv/bin/python3.12 -m pytest`, `CI=1 pytest`
        let name = base(w);
        LEAD.contains(&name)
            || name.starts_with("python")
            || w.contains('=') && !w.starts_with('-') && !w.contains("PYTEST")
    });
    let program = words.next().unwrap_or("");
    if !matches!(base(program), "pytest" | "py.test") {
        return false;
    }
    while let Some(w) = words.next() {
        // `-p no:cacheprovider` only takes a plugin away.
        if let Some(plugin) = w.strip_prefix("-p") {
            let plugin = if plugin.is_empty() {
                words.next().unwrap_or("")
            } else {
                plugin
            };
            if !plugin.starts_with("no:") {
                return false;
            }
            continue;
        }
        // `-cother.ini`
        let short = ["-c", "-o"].iter().any(|o| w.starts_with(o));
        if short || SAYS.contains(&w.split('=').next().unwrap_or(w)) {
            return false;
        }
    }
    true
}

/// Whether a configuration has pytest load a plugin by name: `-p tests.plug`.
fn loads_a_plugin(text: &str) -> bool {
    let mut words = text
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '='))
        .filter(|w| !w.is_empty());
    while let Some(w) = words.next() {
        if w == "-p" && words.next().is_some_and(|p| !p.starts_with("no:")) {
            return true;
        }
    }
    false
}

/// Whether a file is one of tests by its name or where it is.
fn looks_like_tests(path: &str) -> bool {
    path.split(['/', '.', '_', '-'])
        .any(|w| matches!(w, "test" | "tests" | "testing" | "spec" | "specs"))
}

/// The files of a directory that say what the project needs. Whether there
/// are more of them than are read here, or larger ones, comes second.
fn requirements(dir: &Path) -> (Vec<PathBuf>, bool) {
    const FILES: &[&str] = &[
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "tox.ini",
        "noxfile.py",
        "tasks.py",
        "Makefile",
        "justfile",
        "Pipfile",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
        "pdm.lock",
        "pixi.toml",
        "environment.yml",
        "environment.yaml",
        "Dockerfile",
        ".gitlab-ci.yml",
        ".travis.yml",
        "azure-pipelines.yml",
        ".circleci/config.yml",
    ];
    const MOST: usize = 256;
    let mut out: Vec<PathBuf> = FILES.iter().map(|f| dir.join(f)).collect();
    let mut unread = false;
    let listed = |of: PathBuf, all: bool, out: &mut Vec<PathBuf>, unread: &mut bool| {
        for (i, path) in earlier::list(&of).enumerate() {
            if i >= MOST * 16 || out.len() >= MOST {
                *unread = true;
                break;
            }
            let name = path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().to_lowercase();
            let kind = [".txt", ".in", ".yml", ".yaml"]
                .iter()
                .any(|x| name.ends_with(x));
            let own = ["require", "constraint", "deps", "dependencies"]
                .iter()
                .any(|w| name.contains(w));
            if kind && (all || own) {
                out.push(path);
            }
        }
    };
    listed(dir.to_path_buf(), false, &mut out, &mut unread);
    for sub in ["requirements", "reqs", "deps", ".github/workflows"] {
        listed(dir.join(sub), true, &mut out, &mut unread);
    }
    (out, unread)
}

fn python(dir: &Path, d: &mut Directory) {
    /// Where pytest looks for its own configuration.
    const OWN: &[&str] = &[
        "pytest.toml",
        ".pytest.toml",
        "pytest.ini",
        ".pytest.ini",
        "pyproject.toml",
        "tox.ini",
        "setup.cfg",
    ];
    /// What runs commands.
    const CALLERS: &[&str] = &["tox.ini", "noxfile.py", "Makefile", "justfile"];
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '=' | ':'))
            .map(|w| w.trim_matches(['[', ']', '(', ')', ';']))
            .filter(|w| w.ends_with(".py") || w.starts_with('@'))
            .map(str::to_string)
            .collect()
    };
    let conftest = dir.join("conftest.py");
    d.prepared = match read(&conftest) {
        Some(text) => text.contains("autouse") || text.contains("pytest_"),
        None => earlier::is_file(&conftest),
    };
    for path in OWN.iter().map(|f| dir.join(f)) {
        let Some(text) = read(&path) else {
            // Too large, or no text.
            let there = earlier::is_file(&path);
            d.awaits |= there;
            d.names_files |= there;
            continue;
        };
        d.awaits |= awaits(&text);
        // A plugin of the project's own.
        let own = text.contains("pytest11") || loads_a_plugin(&text);
        d.awaits |= own;
        d.names_files |= own || text.contains("python_files");
        for w in words(&text) {
            // `addopts = @tests.txt`
            d.names_files |= w.contains(['*', '?']) || w.starts_with('@');
            d.named.insert(base(&w).to_string());
        }
        // `testpaths = tests/*`: what a pattern names is collected, whatever
        // it is called.
        let paths = text.split("testpaths").skip(1);
        d.names_files |= { paths }.any(|p| {
            let (first, rest) = p.split_once('\n').unwrap_or((p, ""));
            let more = rest
                .lines()
                .take_while(|l| !l.contains('=') && !l.starts_with('['));
            std::iter::once(first)
                .chain(more)
                .any(|l| l.contains(['*', '?']))
        });
        let options = text
            .lines()
            .filter(|l| l.trim_start().starts_with("addopts"));
        d.names_files |= options.filter_map(|l| l.split_once('=')).any(|(_, v)| {
            !plain_pytest(&format!("pytest {}", v.trim().trim_matches('"'))) && !v.contains('[')
        });
    }
    for name in CALLERS {
        let Some(text) = read(&dir.join(name)) else {
            continue;
        };
        for w in words(&text) {
            d.named.insert(base(&w).to_string());
        }
        d.pytest_unread |= text
            .lines()
            .any(|l| l.starts_with("include") || l.starts_with("-include"));
        for line in text.lines().map(str::trim) {
            let line = line.split_once("commands").map_or(line, |(_, l)| l);
            let line = line.trim_start_matches(['=', ' ', '@', '-']);
            // Not `deps = pytest`, `.PHONY: pytest`.
            let run = line
                .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ','))
                .any(|w| matches!(base(w), "pytest" | "py.test"));
            if !run || line.starts_with("deps") || line.starts_with('.') {
                continue;
            }
            d.pytest = true;
            d.pytest_unread |= runs_pytest(line) != Runs::Pytest;
        }
    }
    let (files, unread) = requirements(dir);
    d.awaits |= unread;
    for path in files {
        match read(&path) {
            Some(text) => d.awaits |= awaits(&text) || text.contains("pytest11"),
            None => d.awaits |= earlier::is_file(&path),
        }
    }
    let conftest = dir.join("conftest.py");
    match read(&conftest) {
        Some(text) => {
            // What else it brings in is not read.
            let more = text.contains("pytest_plugins") || text.contains("import *");
            d.names_files |= more
                || ["python_files", "pytest_collect", "pytest_pycollect"]
                    .iter()
                    .any(|w| text.contains(w));
            d.awaits |= more
                || [
                    "pytest_pyfunc_call",
                    "pytest_pycollect_makeitem",
                    "iscoroutinefunction",
                    "asyncio",
                    "anyio",
                    "trio",
                ]
                .iter()
                .any(|w| text.contains(w));
        }
        None => {
            let there = earlier::is_file(&conftest);
            d.awaits |= there;
            d.names_files |= there;
        }
    }
}

/// Whether a configuration or a command may have something await every
/// `async def` test: a mode that says so, or a plugin of pytest's not known
/// to leave them alone.
fn awaits(text: &str) -> bool {
    /// Plugins that await what is marked, or nothing.
    const LEAVE: &[&str] = &[
        "alembic",
        "anyio",
        "asyncio",
        "bdd",
        "benchmark",
        "black",
        "check",
        "clarity",
        "cov",
        "datadir",
        "deadfixtures",
        "django",
        "docker",
        "dotenv",
        "env",
        "factoryboy",
        "fail-slow",
        "faulthandler",
        "flake8",
        "flask",
        "forked",
        "freezegun",
        "freezer",
        "html",
        "httpserver",
        "httpx",
        "icdiff",
        "instafail",
        "isort",
        "json-report",
        "lazy-fixture",
        "lazy-fixtures",
        "localserver",
        "memray",
        "metadata",
        "mock",
        "mypy",
        "mypy-plugins",
        "order",
        "ordering",
        "parallel",
        "picked",
        "postgresql",
        "pretty",
        "profiling",
        "pylint",
        "qt",
        "random-order",
        "randomly",
        "redis",
        "regressions",
        "repeat",
        "reportlog",
        "rerunfailures",
        "responses",
        "ruff",
        "runner",
        "sentry",
        "smtpd",
        "snapshot",
        "socket",
        "split",
        "subtests",
        "sugar",
        "testinfra",
        "testmon",
        "timeout",
        "tldr",
        "vcr",
        "watch",
        "watcher",
        "xdist",
        "xprocess",
    ];
    let text = text.to_lowercase();
    for mode in ["asyncio_mode", "asyncio-mode", "trio_mode", "anyio_mode"] {
        for (i, _) in text.match_indices(mode) {
            // `= "auto"`; `"--asyncio-mode", "auto"`, on two lines or one.
            let value = text[i + mode.len()..]
                .split(|c: char| !c.is_alphanumeric())
                .find(|w| !w.is_empty());
            if matches!(value, Some("auto" | "true")) {
                return true;
            }
        }
    }
    if text.contains("alt-pytest") || text.contains("alt_pytest") || text.contains("tornasync") {
        return true;
    }
    text.match_indices("pytest").any(|(i, w)| {
        let rest = &text[i + w.len()..];
        // `pytest_mock`; but not a hook, `def pytest_configure`.
        if !rest.starts_with(['-', '_']) || text[..i].ends_with("def ") {
            return false;
        }
        let name: String = rest[1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .map(|c| if c == '_' { '-' } else { c })
            .collect();
        !name.is_empty() && !LEAVE.contains(&name.as_str())
    })
}

/// The environment a file asks Jest for: `/** @jest-environment jsdom */`.
fn docblock(source: &str) -> Option<bool> {
    let first = source.trim_start().strip_prefix("/*")?;
    let first = first.split("*/").next()?;
    let (_, name) = first.split_once("@jest-environment")?;
    let name = name.split_whitespace().next()?;
    Some(name.contains("jsdom"))
}

thread_local! {
    /// The set-up of the file this thread reads.
    static CURRENT: Cell<FileSetup> = const {
        Cell::new(FileSetup {
            jsdom: false,
            rxjs: false,
            rxjs_ends: false,
            uncollected: false,
            unawaited: false,
            prepared: false,
            asserts_on: false,
            maven: false,
            bun: false,
            host: "",
        })
    };
}

/// While alive, what the thread reads is read as a file with this set-up.
#[must_use = "the set-up applies only while the guard is alive"]
pub struct Reading {
    previous: FileSetup,
}

impl Reading {
    pub fn enter(setup: FileSetup) -> Self {
        Self {
            previous: CURRENT.replace(setup),
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        CURRENT.set(self.previous);
    }
}

/// Whether what an RxJS subscriber of the file read now throws is lost.
pub(super) fn loses_uncaught(source: &str) -> bool {
    let setup = CURRENT.get();
    let other = imports(source, "vitest") || imports(source, "node:test");
    !other && docblock(source).unwrap_or(setup.jsdom)
}

/// The set-up of the file read now.
pub(crate) fn current() -> FileSetup {
    CURRENT.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_docblock_says_which_environment() {
        for (source, is) in [
            ("/** @jest-environment jsdom */\n", Some(true)),
            ("/**\n * @jest-environment node\n */\n", Some(false)),
            ("// @jest-environment jsdom\n", None),
            ("const a = 1; /** @jest-environment jsdom */", None),
        ] {
            assert_eq!(docblock(source), is, "{source}");
        }
    }

    #[test]
    fn a_plugin_that_is_not_known_may_await() {
        for (text, is) in [
            ("[pytest]\nasyncio_mode = auto", true),
            ("asyncio_mode = strict", false),
            ("pytest -o asyncio_mode=auto", true),
            ("pytest --asyncio-mode=auto", true),
            ("pytest>=8\npytest-cov\npytest_mock==3", false),
            ("pytest-aiohttp", true),
            ("[tool.pytest.ini_options]", false),
            ("def pytest_configure(config):", false),
        ] {
            assert_eq!(awaits(text), is, "{text}");
        }
    }

    #[test]
    fn a_command_is_pytest_when_all_of_it_is_understood() {
        for (command, is) in [
            ("pytest", Runs::Pytest),
            ("python3 -m pytest -q tests", Runs::Pytest),
            ("cd app && poetry run pytest -x --maxfail=1", Runs::Pytest),
            ("CI=1 pytest --cov=src", Runs::Pytest),
            ("coverage run -m pytest", Runs::Pytest),
            (".venv/bin/python3.12 -m pytest", Runs::Pytest),
            ("env CI=1 /usr/bin/pytest", Runs::Pytest),
            ("uv run --with x pytest", Runs::Unknown),
            ("tox -e py312", Runs::Caller),
            ("make test", Runs::Caller),
            ("pytest -c other.ini", Runs::Unknown),
            ("pytest --override-ini python_files=*.py", Runs::Unknown),
            ("pytest tests/*_tests.py", Runs::Unknown),
            ("pytest @files.txt", Runs::Unknown),
            ("pytest -p no:cacheprovider -v", Runs::Pytest),
            ("pytest -p no:cacheprovider -pmine", Runs::Unknown),
            ("pytest -p tests.plugin", Runs::Unknown),
            ("PYTEST_ADDOPTS=x pytest", Runs::Unknown),
            ("pytest && python3 -m unittest", Runs::Unknown),
            ("bash run_tests.sh", Runs::Unknown),
            ("find tests | xargs pytest", Runs::Unknown),
            ("python3 manage.py test", Runs::Unknown),
            ("", Runs::Unknown),
        ] {
            assert_eq!(runs_pytest(command), is, "{command}");
        }
    }
}
