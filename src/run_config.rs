//! What a command runs by the files it reads.
//!
//! One rule: a file of the project withdraws the credit of a run only where
//! one key says plainly that nothing is run, and nothing else can say
//! otherwise unread. These do: `addopts = "--co"` of pytest, `dry-run` of
//! Mocha and RSpec, and the script `echo ok` of a package. Where a language
//! would have to be interpreted (a Makefile, a configuration that is a program), or an order
//! of files that overrule each other, nothing is read, and only the output
//! counts: `docs/EVIDENCE_MODEL.md` lists these limits.
//!
//! All that is read here goes through [`Place`], which has one limit for the
//! size of a file and one for all of the work.

use crate::listing::{Plan, Word, only_lists, plan_at, words_of};
use regex::Regex;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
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
    /// It may set more, in a way that is not read: `set -a`.
    pub may_set_more: bool,
    /// How much may still be read, in all: scripts can call each other.
    left: Rc<Cell<usize>>,
    depth: usize,
    /// It was left for one that is not known.
    is_lost: bool,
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
            may_set_more: false,
            left: Rc::new(Cell::new(BUDGET)),
            depth: 0,
            is_lost: false,
        }
    }

    /// `cd to`. If that leads out, or cannot be told, nothing is read there.
    pub(crate) fn go(&mut self, to: Option<&str>) {
        let Some(root) = &self.root else { return };
        let to = to.filter(|t| !t.contains(['$', '~', '*', '?']) && *t != "-");
        let next = to.and_then(|t| crate::paths::canonicalize(self.dir.join(t)).ok());
        match next.filter(|d| d.starts_with(root)) {
            Some(dir) => self.dir = dir,
            None => (self.root, self.is_lost) = (None, true),
        }
    }

    /// Takes the variables that these words set.
    pub(crate) fn set(&mut self, words: &[Word]) {
        let sets = words.iter().filter_map(crate::listing::setting);
        self.vars
            .extend(sets.map(|(name, value)| (name.to_string(), value.to_string())));
    }

    /// The same of `A=1` alone: it is handed on only if `A` was before.
    pub(crate) fn set_again(&mut self, words: &[Word]) {
        for (name, value) in words.iter().filter_map(crate::listing::setting) {
            if let Some(known) = self.vars.get_mut(name) {
                *known = value.to_string();
            }
        }
    }

    pub(crate) fn is_at(&self, other: &Self) -> bool {
        (&self.root, &self.dir) == (&other.root, &other.dir)
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.is_lost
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

/// The words that a runner is given beside those of its command, before them.
/// Each file is read as its runner reads it: `docs/EVIDENCE_MODEL.md` has how.
pub(crate) fn more_words(name: &str, words: &[Word], place: &Place) -> Vec<Word> {
    match name {
        "pytest" | "py.test" => pytest_words(words, place),
        "mocha" => mocha_words(words, place),
        "rspec" => rspec_words(words, place),
        "mvn" | "mvnw" if words.iter().all(|w| w.text.starts_with('-')) => default_goals(place),
        "robot" => {
            let mut all = place.var("ROBOT_OPTIONS");
            let given = [&all, words].concat();
            let files = option_values(&given, "-A", |o| robot_option(o).starts_with("arg"));
            // One option in each line.
            for text in files.iter().filter_map(|f| place.read(&place.dir.join(f))) {
                all.extend(text.lines().map(|l| Word::new(l.trim())));
            }
            all
        }
        _ => Vec::new(),
    }
}

/// `--Dry-Run` as Robot Framework knows it, without its dashes.
pub(crate) fn robot_option(word: &str) -> String {
    let own = word.strip_prefix("--").unwrap_or("");
    own.to_ascii_lowercase().replace('-', "")
}

/// An option of a Ruby program as it is read there: in any case, with `_` for
/// `-`, and by its start.
pub(crate) fn is_ruby_option(word: &str, name: &str, least: usize) -> bool {
    let own = word.to_ascii_lowercase().replace('_', "-");
    own.len() >= least && name.starts_with(&own)
}

/// The values of an option: `-O x`, `-Ox`, `--options x`, `--options=x`.
fn option_values(words: &[Word], short: &str, is_long: impl Fn(&str) -> bool) -> Vec<String> {
    let next = words.iter().skip(1).map(Some).chain([None]);
    let all = words.iter().zip(next).filter_map(|(w, next)| {
        let text = w.text.as_str();
        let (name, value) = match text.split_once('=') {
            Some((name, value)) if text.starts_with("--") => (name, Some(value)),
            _ => (text, None),
        };
        if text.starts_with("--") && is_long(name) || text == short {
            let value = value.map(str::to_string);
            return value.or_else(|| next.map(|n| n.text.clone()));
        }
        let rest = text.strip_prefix(short).filter(|r| !r.is_empty());
        rest.map(str::to_string)
    });
    all.collect()
}

/// `.rspec` and `.rspec-local`, or only the file that the command names, and
/// `SPEC_OPTS`. Nothing takes the option back.
fn rspec_words(words: &[Word], place: &Place) -> Vec<Word> {
    let named = option_values(words, "-O", |o| is_ruby_option(o, "--options", 5));
    let files = match named.last() {
        Some(own) => vec![own.clone()],
        None => vec![".rspec".to_string(), ".rspec-local".to_string()],
    };
    let mut all = Vec::new();
    for text in files.iter().filter_map(|f| place.read(&place.dir.join(f))) {
        // Only a whole line is a comment.
        let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
        all.extend(lines.flat_map(|l| words_of(&l.replace('#', "\\#"))));
    }
    all.extend(place.var("SPEC_OPTS"));
    all
}

/// What these words tell Mocha of `--dry-run`: the last one counts, and
/// `=false`, `false` and `--no-` take it back.
pub(crate) fn mocha_says<'a>(words: impl Iterator<Item = &'a str>) -> Option<bool> {
    let mut words = words.peekable();
    let mut says = None;
    while let Some(word) = words.next() {
        let (name, value) = word.split_once('=').unwrap_or((word, "true"));
        match name {
            "--dry-run" | "--dryRun" => {
                says = Some(value == "true" && words.peek() != Some(&"false"));
            }
            "--no-dry-run" | "--no-dryRun" => says = Some(false),
            _ => {}
        }
    }
    says
}

/// `MOCHA_OPTIONS`, then the configuration: the first of these files that is
/// there, or the one that the command names, and `package.json` for what that
/// one does not say. One that is a program is not read.
fn mocha_words(words: &[Word], place: &Place) -> Vec<Word> {
    const FILES: [&str; 7] = [
        ".mocharc.cjs",
        ".mocharc.js",
        ".mocharc.mjs",
        ".mocharc.yaml",
        ".mocharc.yml",
        ".mocharc.jsonc",
        ".mocharc.json",
    ];
    let has = |o: &str| words.iter().any(|w| w.text == o);
    let own = |long: &str, no: &str, files: &[&str]| -> Option<PathBuf> {
        if has(no) {
            return None;
        }
        if let Some(own) = option_values(words, long, |o| o == long).last() {
            return Some(place.dir.join(own));
        }
        let mut all = place
            .above(&place.dir)
            .flat_map(|d| files.iter().map(move |f| d.join(f)));
        all.find(|p| p.is_file())
    };
    let file = own("--config", "--no-config", &FILES).and_then(|path| {
        let end = path.extension().unwrap_or_default().to_string_lossy();
        match &*end {
            // What it says is not known, so `package.json` cannot speak for it.
            "js" | "cjs" | "mjs" => Some(false),
            "yaml" | "yml" => yaml_says(&place.read(&path)?),
            _ => {
                let text = without_comments(&place.read(&path)?);
                json(&text).map_or_else(|| names_it(&text), |all| json_says(&all))
            }
        }
    });
    let package = || {
        let path = own("--package", "--no-package", &["package.json"])?;
        json_says(json(&place.read(&path)?)?.get("mocha")?)
    };
    let mut all = Vec::new();
    if file.or_else(package) == Some(true) {
        all.push(Word::new("--dry-run"));
    }
    all.extend(place.var("MOCHA_OPTIONS"));
    all
}

/// The goals of Maven where the command names none.
fn default_goals(place: &Place) -> Vec<Word> {
    let pom = place.read(&place.dir.join("pom.xml")).unwrap_or_default();
    let own = pom.split_once("<defaultGoal>").map_or("", |(_, rest)| rest);
    words_of(own.split_once('<').map_or("", |(goals, _)| goals))
}

/// JSON as Node and npm read it: a mark at its start is no part of it.
fn json(text: &str) -> Option<serde_json::Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn json_says(of: &serde_json::Value) -> Option<bool> {
    let value = of.get("dry-run").or_else(|| of.get("dryRun"))?;
    Some(match value {
        serde_json::Value::String(s) => s == "true",
        serde_json::Value::Number(n) => n.as_f64() != Some(0.0),
        other => other.as_bool()?,
    })
}

/// Whether a text that cannot be read holds the option: then it is taken to be
/// set, as no run can be shown to be one.
fn names_it(text: &str) -> Option<bool> {
    (text.contains("dry-run") || text.contains("dryRun")).then_some(true)
}

/// The text without `/* … */` and `// …`, except in strings.
fn without_comments(text: &str) -> String {
    static PART: LazyLock<Regex> = LazyLock::new(|| {
        let string = r#""(?:[^"\\]|\\.)*""#;
        Regex::new(&format!(r"(?s)({string})|/\*.*?\*/|//[^\n]*")).expect("a pattern")
    });
    let kept = PART.replace_all(text, |c: &regex::Captures<'_>| {
        c.get(1).map_or(" ", |s| s.as_str()).to_string()
    });
    kept.into_owned()
}

/// What a YAML file says of `dry-run`, as a key of the whole: one that stands
/// as far in as the first. A map in `{…}`, merges and aliases are not read: see
/// [`names_it`].
fn yaml_says(text: &str) -> Option<bool> {
    let text = text.trim_start_matches('\u{feff}');
    let lines = text.lines().map(|l| {
        let mut marks = l.match_indices('#').map(|(i, _)| &l[..i]);
        let comment = marks.find(|b| b.is_empty() || b.ends_with([' ', '\t']));
        comment.unwrap_or(l).trim_end()
    });
    let mut lines = lines.filter(|l| !l.is_empty() && *l != "---" && !l.starts_with('%'));
    let far = |l: &str| l.len() - l.trim_start().len();
    let bare = |s: &str| s.trim().trim_matches(['"', '\'']).to_string();
    if text.contains("<<:") || text.trim_start().starts_with('{') {
        return names_it(text);
    }
    let mut first = None;
    while let Some(line) = lines.next() {
        if far(line) != *first.get_or_insert(far(line)) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(bare(key).as_str(), "dry-run" | "dryRun") {
            let value = if value.is_empty() {
                lines.next()?
            } else {
                value
            };
            let value = value.trim();
            // `!!bool true`, `&name true`
            let value = match value.split_once(' ') {
                Some((mark, value)) if mark.starts_with(['!', '&']) => value,
                _ => value,
            };
            return Some(
                value.starts_with('*') || matches!(&*bare(value), "true" | "True" | "TRUE" | "1"),
            );
        }
    }
    None
}

/// The words that pytest is given beside those of its command: by
/// `PYTEST_ADDOPTS`, which nothing can take back, and by `addopts`, if all the
/// files that may configure it only list tests. Which of them does is not
/// asked, nor anything if the command says so itself (`-c`, `-o`).
pub(crate) fn pytest_words(words: &[Word], place: &Place) -> Vec<Word> {
    let mut all = place.var(PYTEST_ADDOPTS);
    all.extend(configured(words.iter().chain(&all), place).unwrap_or_default());
    all
}

fn configured<'a>(words: impl Iterator<Item = &'a Word>, place: &Place) -> Option<Vec<Word>> {
    let mut dirs: BTreeSet<PathBuf> = place.above(&place.dir).map(Path::to_path_buf).collect();
    for w in words.map(|w| w.text.as_str()) {
        let names_file = match w.strip_prefix("--") {
            Some(long) => ["config-file", "override-ini", "rootdir"]
                .iter()
                .any(|o| long.starts_with(o)),
            // Up to the first letter that takes the rest: `-Werror`.
            None => w.strip_prefix('-').is_some_and(|letters| {
                let own = letters.split(['k', 'm', 'n', 'p', 'r', 'W']).next();
                own.is_some_and(|l| l.contains(['c', 'o']))
            }),
        };
        // Of the files `tests/test_*.py`, the directory.
        let (dir, last) = w.rsplit_once('/').unwrap_or(("", w));
        let some_files = !w.starts_with('-') && last.contains('*') && last.ends_with(".py");
        let w = if some_files { dir } else { w };
        if names_file || w.contains(['$', '*', '?', '[', '{', '~']) && !w.contains("::") {
            return None;
        }
        let path = place.dir.join(w.split("::").next().unwrap_or(w));
        if !w.starts_with('-')
            && let Ok(real) = crate::paths::canonicalize(&path)
        {
            dirs.extend(place.above(&real).map(Path::to_path_buf));
        }
    }
    let mut found = None;
    for path in dirs
        .iter()
        .flat_map(|d| CONFIGURES_PYTEST.map(|f| d.join(f)))
    {
        if !path.exists() {
            continue;
        }
        if let Some(own) = pytest_setting(&path, &place.read(&path)?, "addopts") {
            if !only_lists("pytest", &own) {
                return None;
            }
            found.get_or_insert(own);
        }
    }
    found
}

/// How much pytest prints: one less for each `-q`, one more for each `-v`. From
/// 0 on it has a frame around its sum, at -1 it has none, and below that it
/// prints no sum, nor with `-p no:terminal`. `None` if that cannot be told: a
/// variable among its words, a file that is not read, a place that is not
/// known.
///
/// `addopts`, `PYTEST_ADDOPTS` and the command add up. Which of the files that
/// may configure it does is not asked: the one that makes it print the least
/// counts, as a run that prints nothing by such a file is no crash.
pub(crate) fn pytest_level(words: &[Word], place: &Place) -> Option<i32> {
    if place.may_set_more && !place.vars.contains_key(PYTEST_ADDOPTS) {
        return None;
    }
    let mut given = place.var(PYTEST_ADDOPTS);
    given.extend(words.iter().cloned());
    let told = Told::by(&given)?;
    let mut all: Vec<Vec<Word>> = Vec::new();
    if let Some(own) = told.addopts {
        all.push(words_of(&own));
    } else if let Some(file) = told.file {
        let path = place.dir.join(file);
        all.extend(pytest_setting(&path, &place.read(&path)?, "addopts"));
    } else {
        place.root.as_ref()?;
        let mut dirs: BTreeSet<&Path> = place.above(&place.dir).collect();
        let named = given.iter().filter(|w| !w.text.starts_with('-'));
        let named = named.filter_map(|w| {
            let path = w.text.split("::").next().unwrap_or(&w.text);
            crate::paths::canonicalize(place.dir.join(path)).ok()
        });
        let named: Vec<PathBuf> = named.collect();
        dirs.extend(named.iter().flat_map(|path| place.above(path)));
        let files = dirs
            .iter()
            .flat_map(|d| CONFIGURES_PYTEST.map(|f| d.join(f)));
        for path in files.filter(|p| p.exists()) {
            all.extend(pytest_setting(&path, &place.read(&path)?, "addopts"));
        }
    }
    if all.is_empty() {
        all.push(Vec::new());
    }
    let mut least = i32::MAX;
    for mut words in all {
        words.extend(given.iter().cloned());
        least = least.min(Told::by(&words)?.level);
    }
    Some(least)
}

/// What the words of pytest say of how much it prints.
#[derive(Default)]
struct Told {
    level: i32,
    /// `-c FILE`
    file: Option<String>,
    /// `-o addopts=…`
    addopts: Option<String>,
}

impl Told {
    /// `None` if one of them can stand for others.
    fn by(words: &[Word]) -> Option<Self> {
        let mut told = Self::default();
        let mut is_mute = false;
        let mut words = words.iter().map(|w| w.text.as_str());
        while let Some(word) = words.next().filter(|w| *w != "--") {
            if word.starts_with(['$', '`', '@']) {
                return None;
            }
            if let Some(long) = word.strip_prefix("--") {
                let (name, value) = match long.split_once('=') {
                    Some((name, value)) => (name, Some(value)),
                    None => (long, None),
                };
                match name {
                    "quiet" => told.level -= 1,
                    "verbose" => told.level += 1,
                    "verbosity" => told.level = value.or_else(|| words.next())?.parse().ok()?,
                    "config-file" => told.file = Some(value.or_else(|| words.next())?.into()),
                    "override-ini" => told.set(value.or_else(|| words.next())?),
                    _ => {}
                }
                continue;
            }
            let letters = word.strip_prefix('-').unwrap_or("");
            for (i, letter) in letters.char_indices() {
                match letter {
                    'q' => told.level -= 1,
                    'v' => told.level += 1,
                    '$' | '`' => return None,
                    // These take the rest, or else the next word.
                    'c' | 'k' | 'm' | 'n' | 'o' | 'p' | 'r' | 'W' => {
                        let value = match &letters[i + 1..] {
                            "" => words.next()?,
                            rest => rest,
                        };
                        match letter {
                            'c' => told.file = Some(value.into()),
                            'o' => told.set(value),
                            'p' => is_mute |= value.starts_with("no:terminal"),
                            _ => {}
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
        if is_mute {
            told.level = i32::MIN;
        }
        Some(told)
    }

    fn set(&mut self, value: &str) {
        let own = value.strip_prefix("addopts=").map(str::to_string);
        self.addopts = own.or(self.addopts.take());
    }
}

/// The options of pytest in a variable.
pub(crate) const PYTEST_ADDOPTS: &str = "PYTEST_ADDOPTS";

pub(crate) const CONFIGURES_PYTEST: [&str; 7] = [
    "pytest.toml",
    ".pytest.toml",
    "pytest.ini",
    ".pytest.ini",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
];

/// The words of a setting of pytest (`addopts`, `testpaths`) in a file, or
/// `None` if that has no section for pytest, and pytest would go on to the
/// next.
pub(crate) fn pytest_setting(path: &Path, text: &str, setting: &str) -> Option<Vec<Word>> {
    let name = path.file_name()?.to_string_lossy();
    if name.ends_with(".toml") {
        let table: toml::Table = text.parse().ok()?;
        let tool = table.get("tool").and_then(|tool| tool.get("pytest"));
        let own = match tool {
            Some(tool) => tool.get("ini_options").unwrap_or(tool),
            None => table.get("pytest").filter(|_| name != "pyproject.toml")?,
        };
        return Some(match own.get(setting) {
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
            taken = key.trim() == setting;
            if taken {
                value = v.trim().to_string();
            }
        }
    }
    found.then(|| words_of(&value))
}

/// Whether a file of the project may make the tests of Cargo print what they
/// like: a manifest that speaks of a harness, a configuration of a runner.
/// One that cannot be read may.
pub(crate) fn has_own_harness(root: &Path) -> bool {
    let files = crate::artifact::project_files(root).unwrap_or_default();
    let place = Place::new(Some(root));
    files.iter().any(|f| {
        let what = if f.file_name().is_some_and(|n| n == "Cargo.toml") {
            "harness"
        } else if f.ends_with(".cargo/config.toml") || f.ends_with(".cargo/config") {
            "runner"
        } else {
            return false;
        };
        place
            .read(&root.join(f))
            .is_none_or(|text| text.contains(what))
    })
}

/// What the script `name` of the package runs, with those before and after
/// it; or `None` if it cannot be told.
pub(crate) fn script(name: &str, options: &[&str], more: &str, place: &Place) -> Option<Plan> {
    let dir = place
        .above(&place.dir)
        .find(|d| d.join("package.json").is_file())?
        .to_path_buf();
    // These run it elsewhere, or by another program.
    let npmrc = place.read(&dir.join(".npmrc")).unwrap_or_default();
    if ["workspace", "script-shell"]
        .iter()
        .any(|w| npmrc.contains(w))
    {
        return None;
    }
    let package = place.read(&dir.join("package.json"))?;
    let package = json(&package)?;
    let scripts = package.get("scripts").and_then(|s| s.as_object());
    let text = |name: &str| scripts.and_then(|s| s.get(name)).and_then(|s| s.as_str());
    let Some(own) = text(name) else {
        // Else it is an error, or a program of that name.
        return options.contains(&"--if-present").then(Plan::idle);
    };
    // Not every manager runs those around it, nor always: then they can only
    // speak for the run.
    let before = text(&format!("pre{name}"));
    let after = text(&format!("post{name}"));
    let own = format!("{own}{more}");
    let mut all = Plan::default();
    for part in [before, Some(own.as_str()), after].into_iter().flatten() {
        all.add(plan_at(part, &mut place.deeper(&dir)?));
    }
    Some(all.of_a_script())
}

/// Whether another program than `sh` may read the scripts.
pub(crate) fn has_script_shell(place: &Place) -> bool {
    let mut files = place
        .above(&place.dir)
        .filter_map(|d| place.read(&d.join(".npmrc")));
    let set = |n: &str| std::env::var_os(n).is_some();
    files.any(|text| text.contains("script-shell"))
        || set("npm_config_script_shell")
        || set("NPM_CONFIG_SCRIPT_SHELL")
}

/// The scripts of the package that the place is in.
pub(crate) fn scripts_at(place: &Place) -> Option<BTreeMap<String, String>> {
    let dir = place
        .above(&place.dir)
        .find(|d| d.join("package.json").is_file())?;
    let package = place.read(&dir.join("package.json"))?;
    let package = json(&package)?;
    let scripts = package.get("scripts")?.as_object()?.iter();
    let scripts = scripts.filter_map(|(name, s)| Some((name.clone(), s.as_str()?.to_string())));
    Some(scripts.collect())
}
