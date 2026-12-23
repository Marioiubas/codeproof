//! What a project's set-up says about how its tests run.
//!
//! Some tests can fail under one runner and not under another: an `expect` in
//! an RxJS subscriber fails a test on Node and is only printed under jsdom;
//! pytest collects `price_tests.py` when `python_files` or the command names
//! it, and never otherwise. What says so is read here, from the
//! `test_command` and from the configuration files between a source file and
//! the project's root. Where they leave it open, nothing is held against the
//! tests.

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
    /// Something says which files pytest collects.
    names_files: bool,
    /// The Python files that are named.
    named: BTreeSet<String>,
    pytest: bool,
    maven: bool,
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
        out.imported = imported(files);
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
                && !elsewhere.iter().any(|w| imports(&file.source, w))
                && !any(|d| d.not_jest)
                && self.root_env.or_else(own) == Some(true);
        } else if file.language == Language::Python {
            const CALLERS: &[&str] = &["tox", "nox", "make", "just", "hatch", "invoke", "pdm"];
            let words = || self.command.split(|c: char| !c.is_alphanumeric());
            let pytest = words().any(|w| w == "pytest")
                || self.command.contains("py.test")
                || (words().any(|w| CALLERS.contains(&w)) && any(|d| d.pytest));
            // `pytest -c other.ini`
            let elsewhere = self.command.contains(" -c ") || self.command.contains("--confcutdir");
            if pytest && !elsewhere {
                out.unawaited = !any(|d| d.awaits) && !awaits(&self.command);
                let name = base(&file.rel_path);
                let stem = name.strip_suffix(".py").unwrap_or(name);
                out.uncollected = !collected_by_name(name)
                    && !any(|d| d.names_files)
                    && !self.above(file).any(|d| d.named.contains(name))
                    && !self.command.contains(stem)
                    && !self.command.contains("python_files")
                    && !(self.command.contains('*') && self.command.contains(".py"))
                    && !self.imported.contains(stem);
            }
        } else if is_jvm(file.language) {
            out.maven = self.command.contains("mvn")
                || (!self.command.contains("gradle") && any(|d| d.maven) && !any(|d| d.gradle));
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

/// Whether a Jest configuration's environment is jsdom, if it says.
fn configured(text: &str) -> Option<bool> {
    let mut jsdom = None;
    for (i, w) in text.match_indices("testEnvironment") {
        let rest = &text[i + w.len()..];
        // `testEnvironmentOptions`
        if rest.starts_with(|c: char| c.is_alphanumeric()) {
            continue;
        }
        let value = rest.split([',', '\n', '}']).next().unwrap_or("");
        // Projects of both kinds: which one this file is in is not known.
        jsdom = Some(jsdom.unwrap_or(true) && value.contains("jsdom"));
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
                .or_else(|| s.contains("react-scripts test").then_some(true));
            d.jsdom = d.jsdom.or(own);
        }
        if let Some(own) = json.get("jest") {
            texts.push(own.to_string());
        }
    }
    for ext in ["js", "cjs", "mjs", "ts", "cts", "mts", "json"] {
        texts.extend(read(&dir.join(format!("jest.config.{ext}"))));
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
    d.gradle = [
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
    ]
    .iter()
    .any(|f| dir.join(f).is_file());
}

fn python(dir: &Path, d: &mut Directory) {
    const FILES: &[&str] = &[
        "pytest.ini",
        ".pytest.ini",
        "pytest.toml",
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "tox.ini",
        "noxfile.py",
        "tasks.py",
        "Makefile",
        "justfile",
        "Pipfile",
        "environment.yml",
        "requirements.txt",
        "requirements-dev.txt",
        "requirements-test.txt",
        "requirements-tests.txt",
        "requirements_dev.txt",
        "requirements_test.txt",
        "dev-requirements.txt",
        "test-requirements.txt",
        "requirements/dev.txt",
        "requirements/test.txt",
        "requirements/tests.txt",
        "requirements/local.txt",
    ];
    for text in FILES.iter().filter_map(|f| read(&dir.join(f))) {
        d.pytest |= text.contains("pytest");
        d.awaits |= awaits(&text);
        d.names_files |= text.contains("python_files");
        d.named.extend(
            text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '=' | ':'))
                .filter(|w| w.ends_with(".py"))
                .map(|w| base(w).to_string()),
        );
    }
    if let Some(text) = read(&dir.join("conftest.py")) {
        d.names_files |= text.contains("pytest_collect_file");
        d.awaits |= [
            "pytest_plugins",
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
            let value = text[i + mode.len()..].split(['\n', ',']).next();
            if value.is_some_and(|v| v.contains("auto") || v.contains("true")) {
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
}
