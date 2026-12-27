//! What a command runs by the files it reads.
//!
//! One rule: a file of the project withdraws the credit of a run only where
//! one key says plainly that nothing is run, and nothing else can say
//! otherwise unread. Two do: `addopts = "--co"` of pytest, and the script
//! `echo ok` of a package (1.0.0-rc.8 audit). Where a language would have to
//! be interpreted (a Makefile, a configuration that is a program), or an order
//! of files that overrule each other, nothing is read, and only the output
//! counts: `docs/EVIDENCE_MODEL.md` lists these limits.
//!
//! All that is read here goes through [`Place`], which has one limit for the
//! size of a file and one for all of the work.

use crate::listing::{Plan, Word, only_lists, plan_at, words_of};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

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

    /// The directory, if it is known.
    pub(crate) fn here(&self) -> Option<PathBuf> {
        self.root.as_ref().map(|_| self.dir.clone())
    }

    pub(crate) fn at(&self, dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            ..self.clone()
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

/// The words that pytest is given beside those of its command: by
/// `PYTEST_ADDOPTS`, which nothing can take back, and by `addopts`, if all the
/// files that may configure it only list tests. Which of them does is not
/// asked, nor anything if the command says so itself (`-c`, `-o`).
pub(crate) fn pytest_words(words: &[Word], place: &Place) -> Vec<Word> {
    let mut all = place.var("PYTEST_ADDOPTS");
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
        if let Some(own) = addopts_in(&path, &place.read(&path)?) {
            if !only_lists("pytest", &own) {
                return None;
            }
            found.get_or_insert(own);
        }
    }
    found
}

const CONFIGURES_PYTEST: [&str; 7] = [
    "pytest.toml",
    ".pytest.toml",
    "pytest.ini",
    ".pytest.ini",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
];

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
    let package: serde_json::Value = serde_json::from_str(&package).ok()?;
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

/// The scripts of a package.
#[derive(Debug, Clone)]
pub(crate) struct Package {
    /// Where they run.
    pub dir: PathBuf,
    pub name: String,
    pub scripts: BTreeMap<String, String>,
}

/// Those of the package that the place is in.
pub(crate) fn scripts_at(place: &Place) -> Option<Package> {
    let dir = place
        .above(&place.dir)
        .find(|d| d.join("package.json").is_file())?;
    let package = place.read(&dir.join("package.json"))?;
    let package: serde_json::Value = serde_json::from_str(&package).ok()?;
    let scripts = package.get("scripts")?.as_object()?.iter();
    let scripts = scripts.filter_map(|(name, s)| Some((name.clone(), s.as_str()?.to_string())));
    Some(Package {
        dir: dir.to_path_buf(),
        name: package["name"].as_str().unwrap_or_default().to_string(),
        scripts: scripts.collect(),
    })
}

/// Those of every package of the project.
pub(crate) fn all_scripts(place: &Place) -> Vec<Package> {
    let Some(root) = &place.root else {
        return Vec::new();
    };
    let files = crate::artifact::project_files(root).unwrap_or_default();
    let of = files.iter().filter(|f| f.ends_with("package.json"));
    of.filter_map(|f| scripts_at(&place.at(&root.join(f.parent()?))))
        .collect()
}
