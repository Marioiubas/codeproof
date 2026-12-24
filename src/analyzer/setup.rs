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
use crate::language::Language;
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
    /// Maven runs the tests: Surefire leaves out the classes in classes,
    /// but for those JUnit finds in them itself.
    pub maven: bool,
}

/// What one directory's configuration files say.
#[derive(Debug, Default)]
struct Directory {
    /// Whether Jest's environment is jsdom, where it is configured.
    jsdom: Option<bool>,
    rxjs: bool,
    rxjs_ends: bool,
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
    maven: bool,
    /// Its `pom.xml`, or one that this inherits from, says which classes are
    /// run, or was not read.
    maven_unread: bool,
    gradle: bool,
}

/// What a project's set-up says, by directory.
#[derive(Debug, Default)]
pub struct Setup {
    command: String,
    root_env: Option<bool>,
    directories: BTreeMap<PathBuf, Directory>,
    /// The Python modules, of those pytest does not collect by their name,
    /// that another file mentions.
    imported: BTreeSet<String>,
    /// Some file imports modules by what is in a directory.
    imports_found: bool,
    /// RxJS is told to throw what a subscriber throws to who subscribes.
    throws_at_once: bool,
}

const LARGEST: u64 = 1 << 20;

fn read(path: &Path) -> Option<String> {
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() < LARGEST);
    small.then(|| std::fs::read_to_string(path).ok()).flatten()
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
            root_env: environment_option(command.unwrap_or_default()),
            ..Self::default()
        };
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
                    1 => javascript(dir, d),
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
            let elsewhere = ["vitest", "mocha", "karma", "jasmine", "node:test"];
            let other_command = !self.command.contains("jest")
                && elsewhere.iter().any(|w| self.command.contains(w));
            let own = || self.above(file).find_map(|d| d.jsdom);
            out.jsdom = !other_command
                && !self.throws_at_once
                && (self.root_env.is_some() || !other_config(&self.command))
                && !elsewhere.iter().any(|w| imports(&file.source, w))
                && !any(|d| d.not_jest)
                && self.root_env.or_else(own) == Some(true);
        } else if file.language == Language::Python {
            let pytest = match runs_pytest(&self.command) {
                Runs::Pytest => true,
                Runs::Caller => any(|d| d.pytest) && !any(|d| d.pytest_unread),
                Runs::Unknown => false,
            };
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
            out.maven = maven && !named && any(|d| d.maven) && !any(|d| d.maven_unread);
        }
        out
    }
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

/// `--env=jsdom` in a command that runs Jest: whether it is jsdom.
fn environment_option(command: &str) -> Option<bool> {
    let i = ["--env", "--testEnvironment", "--test-environment"]
        .iter()
        .find_map(|o| {
            let i = command.find(o)? + o.len();
            command[i..].starts_with(['=', ' ']).then_some(i)
        })?;
    let value = command[i + 1..].trim_start();
    let value = value.split_whitespace().next().unwrap_or("");
    Some(value.contains("jsdom"))
}

/// Whether a command names the configuration file for Jest to use.
fn other_config(command: &str) -> bool {
    command.contains("jest") && (command.contains("--config") || command.contains(" -c "))
}

/// JavaScript, or JSON that allows them, without its comments.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == '\\' {
                    out.extend(chars.next());
                } else if c == q || (c == '\n' && q != '`') {
                    quote = None;
                }
            }
            None if matches!(c, '"' | '\'' | '`') => {
                quote = Some(c);
                out.push(c);
            }
            None if c == '/' && chars.peek() == Some(&'/') => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            None if c == '/' && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            None => out.push(c),
        }
    }
    out
}

/// Whether a Jest configuration's environment is jsdom, if it says.
fn configured(text: &str) -> Option<bool> {
    let text = &without_comments(text);
    let mut jsdom = None;
    for (i, w) in text.match_indices("testEnvironment") {
        // The key: `testEnvironment: …`, `"testEnvironment": …`; neither
        // `testEnvironmentOptions` nor a word in some text.
        let starts = !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let rest = text[i + w.len()..].trim_start_matches(['"', '\'']);
        let Some(value) = rest.trim_start().strip_prefix(':').filter(|_| starts) else {
            continue;
        };
        let value = value
            .trim_start()
            .split([',', '\n', '}'])
            .next()
            .unwrap_or("");
        // Projects of both kinds: which one this file is in is not known.
        // `CI ? "node" : "jsdom"` is neither.
        let is = value.contains("jsdom") && !value.contains('?');
        jsdom = Some(jsdom.unwrap_or(true) && is);
    }
    jsdom.or_else(|| {
        ["jest-preset-angular", "@angular-builders/jest"]
            .iter()
            .any(|p| text.contains(p))
            .then_some(true)
    })
}

fn javascript(dir: &Path, d: &mut Directory) {
    let mut texts = Vec::new();
    if let Some(text) = read(&dir.join("package.json"))
        && let Ok(json) = serde_json::from_str::<Value>(&text)
    {
        for deps in ["dependencies", "devDependencies", "peerDependencies"] {
            let version = json.get(deps).and_then(|v| v.get("rxjs"));
            d.rxjs |= version.is_some();
            d.rxjs_ends |= version.and_then(Value::as_str).is_some_and(|v| {
                let major = v.trim_start_matches(|c: char| !c.is_ascii_digit());
                major.starts_with(['5', '6'])
            });
        }
        let scripts: Vec<&str> = json
            .get("scripts")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.contains("test"))
            .filter_map(|(_, v)| v.as_str())
            .collect();
        let jest = |s: &&&str| s.contains("jest") || s.contains("react-scripts test");
        d.not_jest = !scripts.iter().any(|s| jest(&s))
            && scripts
                .iter()
                .any(|s| ["vitest", "mocha", "karma"].iter().any(|w| s.contains(w)));
        for s in scripts.iter().filter(jest) {
            let own = environment_option(s)
                // Its own default.
                .or_else(|| s.contains("react-scripts test").then_some(true))
                // One that is not read.
                .or_else(|| other_config(s).then_some(false));
            // Of two scripts, which one runs a file is not known.
            d.jsdom = match (d.jsdom, own) {
                (Some(a), Some(b)) => Some(a && b),
                (a, b) => a.or(b),
            };
        }
        if let Some(own) = json.get("jest") {
            texts.push(own.to_string());
        }
    }
    for ext in ["js", "cjs", "mjs", "ts", "cts", "mts", "json"] {
        let text = read(&dir.join(format!("jest.config.{ext}")));
        texts.extend(text.map(|t| without_comments(&t)));
    }
    let given = !texts.is_empty();
    // `preset: "../jest.preset.js"`, `...require("./jest.base")`
    let shared: Vec<String> = texts
        .iter()
        .flat_map(|t| t.split(['"', '\'', '`']))
        .filter(|p| p.starts_with("./") || p.starts_with("../"))
        .take(8)
        .flat_map(|p| ["", ".js", ".cjs", ".ts", ".json"].map(|ext| dir.join(format!("{p}{ext}"))))
        .filter_map(|p| read(&p))
        .collect();
    d.jsdom = d
        .jsdom
        .or_else(|| texts.iter().find_map(|t| configured(t)))
        .or_else(|| shared.iter().find_map(|t| configured(t)))
        .or_else(|| {
            read(&dir.join("angular.json"))
                .filter(|t| t.contains("@angular-builders/jest"))
                .map(|_| true)
        })
        // Jest's own default is Node.
        .or_else(|| given.then_some(false));
}

fn jvm(dir: &Path, d: &mut Directory) {
    d.maven = dir.join("pom.xml").is_file();
    d.maven_unread = d.maven && maven_unread(dir);
    d.gradle = [
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
    ]
    .iter()
    .any(|f| dir.join(f).is_file());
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
fn maven_unread(dir: &Path) -> bool {
    let options = read(&dir.join(".mvn/maven.config")).unwrap_or_default();
    if options.contains("test") || options.contains("surefire") {
        return true;
    }
    let mut at = dir.join("pom.xml");
    for _ in 0..8 {
        let Some(text) = read(&at) else { return true };
        let text = without_xml_comments(&text);
        const SAYS: &[&str] = &[
            "<include",
            "<exclude",
            "<test>",
            "surefire.",
            "suiteXmlFile",
        ];
        if SAYS.iter().any(|w| text.contains(w)) {
            return true;
        }
        let Some((_, parent)) = text.split_once("<parent>") else {
            return false;
        };
        let parent = parent.split("</parent>").next().unwrap_or(parent);
        let tag = |name: &str| {
            let (_, v) = parent.split_once(&format!("<{name}>"))?;
            Some(v.split('<').next().unwrap_or(v).trim())
        };
        if parent.contains("<relativePath/>") || parent.contains("<relativePath />") {
            return true;
        }
        let next = at.parent().unwrap_or(dir).join(match tag("relativePath") {
            Some("") => return true,
            Some(p) => p,
            None => "../pom.xml",
        });
        let next = if next.is_dir() {
            next.join("pom.xml")
        } else {
            next
        };
        // One from a repository, whatever is in the directory above.
        let own = tag("artifactId").map(|a| format!("<artifactId>{a}</artifactId>"));
        let found = read(&next).is_some_and(|t| own.is_some_and(|a| t.contains(&a)));
        if !found {
            return true;
        }
        at = next;
    }
    true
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
        let Ok(entries) = std::fs::read_dir(of) else {
            return;
        };
        for (i, e) in entries.flatten().enumerate() {
            if i >= MOST * 16 || out.len() >= MOST {
                *unread = true;
                break;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let kind = [".txt", ".in", ".yml", ".yaml"]
                .iter()
                .any(|x| name.ends_with(x));
            let own = ["require", "constraint", "deps", "dependencies"]
                .iter()
                .any(|w| name.contains(w));
            if kind && (all || own) {
                out.push(e.path());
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
    for path in OWN.iter().map(|f| dir.join(f)) {
        let Some(text) = read(&path) else {
            // Too large, or no text.
            let there = path.is_file();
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
            None => d.awaits |= path.is_file(),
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
            let there = conftest.is_file();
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
            maven: false,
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
pub(super) fn current() -> FileSetup {
    CURRENT.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_is_what_is_written() {
        for (text, is) in [
            ("module.exports = { testEnvironment: 'jsdom' }", Some(true)),
            (
                r#"{"testEnvironment":"jest-environment-jsdom"}"#,
                Some(true),
            ),
            ("{ testEnvironment: 'node' }", Some(false)),
            ("{ testEnvironmentOptions: { url: 'http://jsdom' } }", None),
            (
                "projects: [{ testEnvironment: 'node' }, { testEnvironment: 'jsdom' }]",
                Some(false),
            ),
            ("{ preset: 'jest-preset-angular' }", Some(true)),
            ("{ verbose: true }", None),
            // What `jest --init` writes, with jsdom chosen and with Node.
            (
                "const config = {\n  // The test environment that will be used for testing\n  \
                 testEnvironment: \"jsdom\",\n\n  // Options that will be passed to the \
                 testEnvironment\n  // testEnvironmentOptions: {},\n};",
                Some(true),
            ),
            (
                "const config = {\n  // The test environment that will be used for testing\n  \
                 // testEnvironment: \"jest-environment-node\",\n};",
                None,
            ),
            ("{\n  // testEnvironment: 'jsdom',\n  bail: 1 }", None),
            ("{ /* testEnvironment: 'jsdom', */ bail: 1 }", None),
            (
                "{ roots: ['http://x'], testEnvironment: 'jsdom' }",
                Some(true),
            ),
            ("{ testEnvironment: 'node' // not jsdom\n }", Some(false)),
            ("{ testEnvironment: ci ? 'node' : 'jsdom' }", Some(false)),
        ] {
            assert_eq!(configured(text), is, "{text}");
        }
        for (command, is) in [
            ("jest --env=jsdom", Some(true)),
            ("npx jest --env node src", Some(false)),
            ("jest --environment", None),
            ("jest", None),
        ] {
            assert_eq!(environment_option(command), is, "{command}");
        }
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
