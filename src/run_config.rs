//! What a command runs by the files it reads.
//!
//! One rule: words that a file of the project adds to a command count as if
//! they stood in it. `addopts = "--co"` makes of `pytest` what `pytest --co`
//! is, and the script `echo ok` of a package makes `npm test` a command that
//! starts no test (1.0.0-rc.8 audit).
//!
//! Only what can be told is told. A file that is not read (outside the
//! project, too large), a Makefile with rules this does not follow, a script
//! that calls another program: then the command may run anything, and only its
//! output counts.

use crate::listing::{Plan, Word, name_of, plan_at, words_of};
use regex::Regex;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

/// Where a command runs, and what is set for it.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    /// Nothing outside of it is read; without one, nothing at all.
    root: Option<PathBuf>,
    dir: PathBuf,
    /// The variables that the command itself sets.
    pub vars: BTreeMap<String, String>,
    /// How much may still be read, in all: scripts can call each other.
    left: Rc<Cell<usize>>,
    depth: usize,
}

const MAX_FILE: u64 = 1024 * 1024;
const BUDGET: usize = 4096;
const MAX_DEPTH: usize = 12;

impl Place {
    pub(crate) fn new(root: Option<&Path>) -> Self {
        let root = root.and_then(|r| crate::paths::canonicalize(r).ok());
        Self {
            dir: root.clone().unwrap_or_default(),
            root,
            vars: BTreeMap::new(),
            left: Rc::new(Cell::new(BUDGET)),
            depth: 0,
        }
    }

    /// `cd to`. If that leads out, or cannot be told, nothing is read there.
    pub(crate) fn go(&mut self, to: Option<&str>) {
        let Some(root) = &self.root else { return };
        let to = to.filter(|t| !t.contains(['$', '~', '*', '?']) && *t != "-");
        let next = to.and_then(|t| crate::paths::canonicalize(self.dir.join(t)).ok());
        match next.filter(|d| d.starts_with(root)) {
            Some(dir) => self.dir = dir,
            None => self.root = None,
        }
    }

    /// The text of a file of the project.
    fn read(&self, path: &Path) -> Option<String> {
        let root = self.root.as_ref()?;
        let real = crate::paths::canonicalize(path).ok()?;
        let meta = std::fs::metadata(&real).ok()?;
        if !real.starts_with(root) || !meta.is_file() || meta.len() > MAX_FILE {
            return None;
        }
        let cost = 1 + meta.len() as usize / 4096;
        self.left.set(self.left.get().checked_sub(cost)?);
        let raw = std::fs::read(real).ok()?;
        Some(String::from_utf8_lossy(&raw).into_owned())
    }

    /// The directory and those above it, up to the root of the project.
    fn above<'a>(&'a self, dir: &'a Path) -> impl Iterator<Item = &'a Path> {
        let root = self.root.as_deref();
        dir.ancestors()
            .take_while(move |d| root.is_some_and(|r| d.starts_with(r)))
    }

    /// For what a command calls in turn; `None` if that goes on for too long.
    fn deeper(&self, dir: &Path) -> Option<Self> {
        self.left.set(self.left.get().checked_sub(1)?);
        (self.depth < MAX_DEPTH).then(|| Self {
            dir: dir.to_path_buf(),
            depth: self.depth + 1,
            ..self.clone()
        })
    }

    fn var(&self, name: &str) -> Vec<Word> {
        self.vars.get(name).map_or(Vec::new(), |v| words_of(v))
    }
}

/// A program in whose place nothing is run.
pub(crate) fn is_idle(program: &str) -> bool {
    matches!(name_of(program), "true" | ":" | "echo" | "printf")
}

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

// `dryRun: true`, `"dry-run": true`, `dry_run = yes`, in any format.
pattern!(
    DRY_RUN,
    r#"(?m)^[^#/\n]*(?:\bdry[-_]?[rR]un\b['"]?\s*[:=]\s*['"]?(?:true|yes|on|1)\b|--dry-run\b)"#
);
pattern!(
    COLLECT_ONLY,
    r"(?m)^\s*collect[-_]only\s*[:=]\s*(?:true|yes|on|1)\b"
);
pattern!(
    IDLE_RUNNER,
    r#"\brunner\s*=\s*\[?\s*['"](?:[^'"\s]*/)?(?:true|:|echo)['"\s]"#
);

/// The words that the files `name` reads put before `words`, those it is
/// given.
pub(crate) fn words_for(name: &str, words: &[Word], place: &Place) -> Vec<Word> {
    let read = |file: &str| place.read(&place.dir.join(file));
    let says = |files: &[&str], what: &Regex| {
        let mut texts = files.iter().filter_map(|f| read(f));
        texts.any(|t| what.is_match(&t))
    };
    let option = |o: &str| vec![Word::new(o)];
    let all_of = |files: &[&str], var: &str| {
        let mut all: Vec<Word> = Vec::new();
        for text in files.iter().filter_map(|f| read(f)) {
            let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
            all.extend(lines.flat_map(words_of));
        }
        all.extend(place.var(var));
        all
    };
    match name {
        "pytest" | "py.test" => pytest_words(words, place),
        "go" => place.var("GOFLAGS"),
        "make" | "gmake" => {
            let mut all = place.var("GNUMAKEFLAGS");
            all.extend(place.var("MAKEFLAGS"));
            for w in &mut all {
                // `MAKEFLAGS=n`
                if !w.text.starts_with('-') && !w.text.contains('=') {
                    w.text.insert(0, '-');
                }
            }
            all
        }
        "rspec" => all_of(&[".rspec", ".rspec-local"], "SPEC_OPTS"),
        "prove" => all_of(&[".proverc"], ""),
        "mvn" | "mvnw" => {
            let up = place.above(&place.dir).find(|d| d.join(".mvn").is_dir());
            let mut all = place.var("MAVEN_ARGS");
            let text = up.and_then(|d| place.read(&d.join(".mvn/maven.config")));
            all.extend(text.iter().flat_map(|t| words_of(t)));
            all
        }
        "mocha" => {
            const OWN: &[&str] = &[
                ".mocharc.js",
                ".mocharc.cjs",
                ".mocharc.mjs",
                ".mocharc.yaml",
                ".mocharc.yml",
                ".mocharc.jsonc",
                ".mocharc.json",
            ];
            let in_package = || {
                let package = read("package.json")?;
                let package: serde_json::Value = serde_json::from_str(&package).ok()?;
                let own = package.get("mocha")?;
                ["dry-run", "dryRun"]
                    .iter()
                    .any(|k| own.get(k) == Some(&serde_json::Value::Bool(true)))
                    .then_some(())
            };
            if says(OWN, &DRY_RUN) || in_package().is_some() {
                option("--dry-run")
            } else {
                Vec::new()
            }
        }
        "cucumber-js" | "cucumber" | "behave" => {
            const OWN: &[&str] = &[
                "cucumber.js",
                "cucumber.cjs",
                "cucumber.mjs",
                "cucumber.json",
                "cucumber.yaml",
                "cucumber.yml",
                "config/cucumber.yml",
                "behave.ini",
                ".behaverc",
            ];
            if says(OWN, &DRY_RUN) {
                option("--dry-run")
            } else {
                Vec::new()
            }
        }
        "nose2" | "nosetests" if says(&["setup.cfg", "unittest.cfg", ".noserc"], &COLLECT_ONLY) => {
            option("--collect-only")
        }
        _ => Vec::new(),
    }
}

/// `PYTEST_ADDOPTS`, and `addopts` of the file that pytest is configured by:
/// the first that has a section for it, from the directory of what it is
/// given upwards.
fn pytest_words(words: &[Word], place: &Place) -> Vec<Word> {
    let mut all = place.var("PYTEST_ADDOPTS");
    let texts = || words.iter().map(|w| w.text.as_str());
    // `-o addopts=`, and `-c other.ini`.
    let given = |long: &str, short: &str| {
        let mut last = None;
        let mut words = texts();
        while let Some(w) = words.next() {
            let value = match w.strip_prefix(long).or_else(|| w.strip_prefix(short)) {
                Some("") => words.next(),
                Some(v) if w.starts_with(long) => v.strip_prefix('='),
                other => other.map(|v| v.trim_start_matches('=')),
            };
            last = value
                .filter(|v| long != "--override-ini" || v.starts_with("addopts="))
                .or(last);
        }
        last.map(str::to_string)
    };
    if let Some(own) = given("--override-ini", "-o") {
        all.extend(words_of(own.trim_start_matches("addopts=")));
        return all;
    }
    let addopts = if let Some(file) = given("--config-file", "-c") {
        let path = place.dir.join(file);
        place.read(&path).and_then(|t| addopts_in(&path, &t))
    } else {
        // Of several, what they have in common.
        let mut from: Option<PathBuf> = None;
        for w in texts().filter(|w| !w.starts_with('-')) {
            let path = place.dir.join(w.split("::").next().unwrap_or(w));
            let Ok(real) = crate::paths::canonicalize(&path) else {
                continue;
            };
            from = Some(match from {
                None => real,
                Some(f) => {
                    let common = f.components().zip(real.components());
                    let same = common.take_while(|(a, b)| a == b);
                    same.map(|(a, _): (Component<'_>, _)| a).collect()
                }
            });
        }
        let from = from.unwrap_or_else(|| place.dir.clone());
        place.above(&from).find_map(|d| pytest_config(place, d))
    };
    all.extend(addopts.unwrap_or_default());
    all
}

/// `addopts` in the file of `dir` that configures pytest, if there is one.
fn pytest_config(place: &Place, dir: &Path) -> Option<Vec<Word>> {
    const OWN: &[&str] = &[
        "pytest.toml",
        ".pytest.toml",
        "pytest.ini",
        ".pytest.ini",
        "pyproject.toml",
        "tox.ini",
        "setup.cfg",
    ];
    OWN.iter().map(|f| dir.join(f)).find_map(|path| {
        let text = place.read(&path)?;
        addopts_in(&path, &text)
    })
}

/// The words of `addopts` in a file, or `None` if it has no section for
/// pytest, and pytest would go on to the next.
fn addopts_in(path: &Path, text: &str) -> Option<Vec<Word>> {
    let name = path.file_name()?.to_string_lossy();
    if name.ends_with(".toml") {
        let table: toml::Table = text.parse().ok()?;
        let own = if name == "pyproject.toml" {
            let tool = table.get("tool")?.get("pytest")?;
            tool.get("ini_options").unwrap_or(tool)
        } else {
            table.get("pytest")?
        };
        return Some(match own.get("addopts") {
            Some(toml::Value::String(s)) => words_of(s),
            Some(toml::Value::Array(all)) => {
                let all = all.iter().filter_map(toml::Value::as_str);
                all.map(Word::new).collect()
            }
            _ => Vec::new(),
        });
    }
    let section = if name.ends_with(".cfg") {
        "[tool:pytest]"
    } else {
        "[pytest]"
    };
    // A file of its own configures pytest even if it is empty.
    let mut found = name.ends_with("pytest.ini");
    let (mut inside, mut taken) = (false, false);
    let mut value = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') {
            inside = line.trim_end() == section;
            found |= inside;
            taken = false;
        } else if inside && line.starts_with(char::is_whitespace) {
            if taken {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if inside && let Some((key, v)) = line.split_once(['=', ':']) {
            taken = key.trim() == "addopts";
            if taken {
                value = v.trim().to_string();
            }
        }
    }
    found.then(|| words_of(&value))
}

/// Whether pytest, wherever it is started in the project, only lists tests.
pub(crate) fn pytest_only_lists(root: Option<&Path>) -> bool {
    let place = Place::new(root);
    root.is_some() && crate::listing::only_lists("pytest", &pytest_words(&[], &place))
}

/// What replaces a test binary of Cargo when it would be run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runner {
    /// The binary runs itself.
    Itself,
    /// `runner = "true"`: it never runs.
    Idle,
    /// Another program, which may print anything.
    Other,
}

pub(crate) fn cargo_runner(words: &[Word], place: &Place) -> Runner {
    let of = |program: &str| {
        if is_idle(program.split_whitespace().next().unwrap_or("")) {
            Runner::Idle
        } else {
            Runner::Other
        }
    };
    if let Some(w) = words.iter().find(|w| w.text.contains("runner")) {
        return if IDLE_RUNNER.is_match(&w.text) {
            Runner::Idle
        } else {
            Runner::Other
        };
    }
    let mut vars = place.vars.iter();
    if let Some((_, v)) =
        vars.find(|(k, _)| k.starts_with("CARGO_TARGET_") && k.ends_with("_RUNNER"))
    {
        return of(v);
    }
    let files = place
        .above(&place.dir)
        .flat_map(|d| [d.join(".cargo/config.toml"), d.join(".cargo/config")]);
    for text in files.filter_map(|f| place.read(&f)) {
        let Ok(table) = text.parse::<toml::Table>() else {
            return Runner::Other;
        };
        let targets = table.get("target").and_then(toml::Value::as_table);
        let mut runners = targets.into_iter().flatten().filter_map(|(_, t)| {
            let runner = t.get("runner")?;
            runner
                .as_str()
                .or_else(|| runner.as_array()?.first()?.as_str())
        });
        if let Some(program) = runners.next() {
            return of(program);
        }
    }
    Runner::Itself
}

/// Whether a manifest of the project speaks of a harness of its own: such a
/// test prints what it likes.
pub(crate) fn has_own_harness(root: &Path) -> bool {
    let files = crate::artifact::project_files(root).unwrap_or_default();
    let place = Place::new(Some(root));
    let mut manifests = files
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n == "Cargo.toml"));
    // One that cannot be read may.
    manifests.any(|f| {
        place
            .read(&root.join(f))
            .is_none_or(|t| t.contains("harness"))
    })
}

/// What the script `name` of the package runs, with those before and after
/// it; or `None` if it cannot be told.
pub(crate) fn script(
    manager: &str,
    name: &str,
    options: &[&str],
    more: &str,
    place: &Place,
) -> Option<Plan> {
    let dir = place
        .above(&place.dir)
        .find(|d| d.join("package.json").is_file())?
        .to_path_buf();
    let package = place.read(&dir.join("package.json"))?;
    let package: serde_json::Value = serde_json::from_str(&package).ok()?;
    let scripts = package.get("scripts").and_then(|s| s.as_object());
    let text = |name: &str| scripts.and_then(|s| s.get(name)).and_then(|s| s.as_str());
    let mut all = Plan::default();
    let Some(own) = text(name) else {
        // Else it is an error, or a program of that name.
        return options.contains(&"--if-present").then_some(Plan::idle());
    };
    // What the scripts are given to instead of `sh`.
    let shell = {
        let given = options
            .iter()
            .find_map(|o| o.strip_prefix("--script-shell="));
        let set = ["npm_config_script_shell", "NPM_CONFIG_SCRIPT_SHELL"]
            .iter()
            .find_map(|v| place.vars.get(*v).cloned());
        let read = || {
            let text = place.read(&dir.join(".npmrc"))?;
            let mut set = text.lines().filter_map(|l| l.split_once('='));
            let (_, last) = set.rfind(|(k, _)| k.trim() == "script-shell")?;
            Some(last.trim().trim_matches(['"', '\'']).to_string())
        };
        given.map(str::to_string).or(set).or_else(read)
    };
    if shell.is_some_and(|s| is_idle(&s)) {
        return Some(Plan::idle());
    }
    let around = manager != "pnpm" && !options.contains(&"--ignore-scripts");
    let before = around.then(|| text(&format!("pre{name}"))).flatten();
    let after = around.then(|| text(&format!("post{name}"))).flatten();
    let own = format!("{own}{more}");
    for part in [before, Some(own.as_str()), after].into_iter().flatten() {
        let mut inner = place.deeper(&dir)?;
        all.add(plan_at(part, &mut inner));
    }
    Some(all.of_a_script())
}

/// What the recipes for the goals run, or `None` if this does not follow the
/// Makefile.
pub(crate) fn make(asked: &Make, place: &Place) -> Option<Plan> {
    let names = asked
        .file
        .as_deref()
        .map_or(vec!["GNUmakefile", "makefile", "Makefile"], |f| vec![f]);
    let path = names
        .iter()
        .map(|n| place.dir.join(n))
        .find(|p| p.is_file())?;
    let makefile = Makefile::parse(&place.read(&path)?, asked, &place.vars)?;
    let mut place = place.clone();
    for name in makefile.vars.keys() {
        if (makefile.exports_all || makefile.exported.contains(name))
            && let Some(value) = makefile.expand(&format!("$({name})"), "")
        {
            place.vars.insert(name.clone(), value);
        }
    }
    let mut all = Plan::default();
    let mut seen = BTreeSet::new();
    let mut open: Vec<&str> = asked.goals.iter().map(String::as_str).collect();
    if open.is_empty() {
        open.push(makefile.default.as_deref()?);
    }
    while let Some(target) = open.pop() {
        if !seen.insert(target) {
            continue;
        }
        let there = place.dir.join(target).exists();
        let Some(rule) = makefile.rules.get(target) else {
            // A file is all that is asked for; else a rule that is built in.
            if there {
                continue;
            }
            return None;
        };
        // A file of that name (`test/`) that nothing can be newer than.
        let phony = makefile.phony.contains(target);
        if there && rule.needs.is_empty() && !phony && !asked.always {
            continue;
        }
        if rule.recipe.is_empty() && !phony && makefile.loose {
            return None;
        }
        open.extend(rule.needs.iter().map(String::as_str));
        for line in &rule.recipe {
            let line = makefile.expand(line, target)?;
            let mut inner = place.deeper(&place.dir)?;
            for (name, value) in &rule.exports {
                inner.vars.insert(name.clone(), value.clone());
            }
            all.add(plan_at(
                line.trim_start_matches(['@', '-', '+', ' ', '\t']),
                &mut inner,
            ));
        }
    }
    Some(all.of_a_script())
}

/// What `make` is given.
#[derive(Debug, Default)]
pub(crate) struct Make {
    pub goals: Vec<String>,
    /// `-f FILE`
    pub file: Option<String>,
    /// `-B`
    pub always: bool,
    /// `make test PYTEST=true`: before what the Makefile says.
    pub vars: BTreeMap<String, String>,
}

#[derive(Default)]
struct Rule {
    needs: Vec<String>,
    recipe: Vec<String>,
    /// `test: export PYTEST_ADDOPTS = -q`
    exports: Vec<(String, String)>,
}

enum Shell {
    Runs,
    Idle,
}

/// A Makefile of plain rules and variables. One with conditions, or that
/// takes in other files, is not followed.
#[derive(Default)]
struct Makefile {
    rules: BTreeMap<String, Rule>,
    phony: BTreeSet<String>,
    vars: BTreeMap<String, String>,
    exported: BTreeSet<String>,
    exports_all: bool,
    /// It has rules for patterns, or for names that are not known.
    loose: bool,
    default: Option<String>,
}

impl Makefile {
    fn parse(text: &str, asked: &Make, given: &BTreeMap<String, String>) -> Option<Self> {
        let mut m = Self {
            vars: asked.vars.clone(),
            exported: asked.vars.keys().cloned().collect(),
            ..Self::default()
        };
        let text = text.replace("\\\r\n", "\\\n");
        // In a recipe the shell joins the lines, elsewhere make does.
        let text = text.replace("\\\n", " ");
        let mut targets: Vec<String> = Vec::new();
        for line in text.lines() {
            if let Some(command) = line.strip_prefix('\t') {
                for t in &targets {
                    m.rules.get_mut(t)?.recipe.push(command.to_string());
                }
                continue;
            }
            let line = line.split_once('#').map_or(line, |(l, _)| l).trim();
            if line.is_empty() {
                continue;
            }
            let first = line.split_whitespace().next().unwrap_or("");
            if matches!(
                first,
                "include"
                    | "-include"
                    | "sinclude"
                    | "ifeq"
                    | "ifneq"
                    | "ifdef"
                    | "ifndef"
                    | "else"
                    | "endif"
                    | "define"
                    | "vpath"
                    | "load"
                    | "override"
                    | "unexport"
            ) || line.starts_with("$(")
            {
                return None;
            }
            let (export, line) = match line.strip_prefix("export") {
                Some("") => {
                    m.exports_all = true;
                    continue;
                }
                Some(rest) if rest.starts_with(char::is_whitespace) => (true, rest.trim()),
                _ => (false, line),
            };
            if let Some((name, how, value)) = assignment(line) {
                if matches!(name, "VPATH" | ".RECIPEPREFIX") {
                    return None;
                }
                if name == ".DEFAULT_GOAL" {
                    m.default = Some(value.to_string());
                    continue;
                }
                if !asked.vars.contains_key(name) {
                    m.set(name, how, value, given);
                }
                // Those of make itself are passed on.
                if export || name == "MAKEFLAGS" {
                    m.exported.insert(name.to_string());
                }
                continue;
            }
            if export {
                m.exported
                    .extend(line.split_whitespace().map(str::to_string));
                continue;
            }
            let (names, rest) = line.split_once(':')?;
            let rest = rest.trim_start_matches(':').trim();
            let (needs, inline) = match rest.split_once(';') {
                Some((n, r)) => (n, Some(r.trim())),
                None => (rest, None),
            };
            targets.clear();
            let names = m.expand(names, "").filter(|n| !n.contains('%'));
            let Some(names) = names.filter(|_| !needs.contains(['%', ':'])) else {
                m.loose = true;
                continue;
            };
            // A variable for one target.
            let (export, own) = match needs.strip_prefix("export ") {
                Some(own) => (true, own.trim()),
                None => (false, needs),
            };
            if let Some((name, _, value)) = assignment(own) {
                if !export && !m.exports_all && !m.exported.contains(name) {
                    // One that the recipe may use.
                    return None;
                }
                let value = m.expand(value, "")?;
                for t in names.split_whitespace() {
                    let rule = m.rules.entry(t.to_string()).or_default();
                    rule.exports.push((name.to_string(), value.clone()));
                }
                continue;
            }
            let needs = m.expand(needs, "")?;
            let needs: Vec<String> = needs
                .split_whitespace()
                .filter(|w| *w != "|")
                .map(str::to_string)
                .collect();
            targets = names.split_whitespace().map(str::to_string).collect();
            if targets.iter().any(|t| t == ".PHONY") {
                m.phony.extend(needs);
                targets.clear();
                continue;
            }
            for t in &targets {
                if !t.starts_with('.') && m.default.is_none() {
                    m.default = Some(t.clone());
                }
                let rule = m.rules.entry(t.clone()).or_default();
                rule.needs.extend(needs.iter().cloned());
                rule.recipe.extend(inline.map(str::to_string));
            }
        }
        // `MAKEFLAGS += -n`: no recipe runs at all.
        let mut place = Place::new(None);
        if let Some(flags) = m.vars.get("MAKEFLAGS") {
            place.vars.insert("MAKEFLAGS".to_string(), flags.clone());
        }
        if crate::listing::only_lists("make", &words_for("make", &[], &place)) {
            for rule in m.rules.values_mut() {
                rule.recipe = vec!["make -n".to_string()];
            }
        }
        match m.shell()? {
            Shell::Runs => {}
            Shell::Idle => {
                for rule in m.rules.values_mut() {
                    rule.recipe.clear();
                }
            }
        }
        Some(m)
    }

    /// What the recipes are given to. `None` if that is no known shell.
    fn shell(&self) -> Option<Shell> {
        let var = |name: &str| match self.vars.get(name) {
            Some(v) => self.expand(v, "").map(Some),
            None => Some(None),
        };
        if let Some(shell) = var("SHELL")? {
            let mut words = shell.split_whitespace();
            let program = words.next().unwrap_or("sh");
            let program = match name_of(program) {
                "env" => words.next().unwrap_or(""),
                _ => program,
            };
            if is_idle(program) {
                return Some(Shell::Idle);
            }
            if !matches!(name_of(program), "sh" | "bash" | "dash" | "ksh" | "zsh") {
                return None;
            }
        }
        // `-nc` reads the commands and runs none; `-o noexec` too.
        let flags = var(".SHELLFLAGS")?.unwrap_or_default();
        let idle = flags.split_whitespace().any(|w| {
            let letters = w.strip_prefix('-').filter(|w| !w.starts_with('-'));
            w == "noexec" || letters.is_some_and(|l| l.contains('n'))
        });
        Some(if idle { Shell::Idle } else { Shell::Runs })
    }

    fn set(&mut self, name: &str, how: &str, value: &str, given: &BTreeMap<String, String>) {
        let old = self.vars.get(name).or(given.get(name)).cloned();
        let value = match (how, old) {
            ("?", Some(old)) => old,
            ("+", Some(old)) => format!("{old} {value}"),
            _ => value.to_string(),
        };
        self.vars.insert(name.to_string(), value);
    }

    /// A line with its variables put in; `None` if one is not known, or is
    /// a function.
    fn expand(&self, line: &str, target: &str) -> Option<String> {
        let mut line = line.to_string();
        // A variable may hold others. One that holds itself is no Makefile.
        for _ in 0..8 {
            if !line.contains('$') {
                return Some(line);
            }
            let mut out = String::new();
            let mut rest = line.as_str();
            let mut again = false;
            while let Some((before, after)) = rest.split_once('$') {
                out.push_str(before);
                let first = after.chars().next()?;
                let (name, tail) = match first {
                    // For the shell: kept until the end.
                    '$' => {
                        out.push('\u{1}');
                        rest = &after[1..];
                        continue;
                    }
                    '(' | '{' => {
                        let end = after.find(if first == '(' { ')' } else { '}' })?;
                        (&after[1..end], &after[end + 1..])
                    }
                    c => after.split_at(c.len_utf8()),
                };
                match name {
                    "MAKE" => out.push_str("make"),
                    "@" => out.push_str(target),
                    _ => {
                        out.push_str(self.vars.get(name)?);
                        again = true;
                    }
                }
                rest = tail;
                if out.len() > MAX_FILE as usize {
                    return None;
                }
            }
            out.push_str(rest);
            line = out;
            if !again {
                return Some(line.replace('\u{1}', "$"));
            }
        }
        None
    }
}

/// `NAME = value`, with `:=`, `?=` and `+=` for it: the name, the sign before
/// the `=`, and the value.
fn assignment(line: &str) -> Option<(&str, &str, &str)> {
    pattern!(ASSIGNS, r"^([A-Za-z_.][\w.-]*)\s*(:{0,3}|\?|\+)=\s*(.*)$");
    let c = ASSIGNS.captures(line)?;
    let (_, [name, how, value]) = c.extract();
    Some((name, how, value))
}
