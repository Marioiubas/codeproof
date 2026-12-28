//! What pytest is given, and where it starts the ids of its tests.
//!
//! It writes the id of a file below its `rootdir` from there. The id of any
//! other file starts at the directory it was given that the file is in, so
//! `pytest tests ../b` calls the test in `../b/tests/test_app.py` just as that
//! in `tests/test_app.py`. The header says the `rootdir`; without one it is
//! that of the first configuration at or above what is given.

use super::starts::{Start, files_or_dirs, go, read};
use crate::listing::{Word, words_of};
use crate::run_config::{CONFIGURES_PYTEST, pytest_setting};
use std::path::{Path, PathBuf};

/// What stands behind these is no test.
const VALUES: &str = " -k -m -n -p -r -W --basetemp --confcutdir --cov --cov-config --cov-report \
    --deselect --ignore --ignore-glob --import-mode --junit-xml --junitxml --log-file --maxfail \
    --timeout --tb ";

#[derive(Default)]
struct Given {
    tests: Vec<Word>,
    config: Option<Word>,
    rootdir: Option<Word>,
    /// It can run one file twice.
    repeats: bool,
}

impl Given {
    /// `None` where one can be anything.
    fn add(&mut self, dir: &Path, words: &[Word]) -> Option<()> {
        let mut left = words.iter();
        while let Some(w) = left.next() {
            let long = w.text.split_once('=').filter(|(f, _)| f.starts_with("--"));
            let (flag, value) = long.map_or((w.text.as_str(), None), |(f, v)| (f, Some(v)));
            let short = flag.strip_prefix("-c").filter(|v| !v.is_empty());
            let value = value.or(short).map(Word::new);
            let mut value = || value.clone().or_else(|| left.next().cloned());
            match flag {
                "--rootdir" => self.rootdir = Some(value()?),
                "--config-file" => self.config = Some(value()?),
                "-o" | "--override-ini" => {
                    let set = value()?;
                    if let Some(("addopts" | "testpaths", of)) = set.text.split_once('=') {
                        self.add(dir, &words_of(of))?;
                    }
                }
                "--keep-duplicates" | "--dist" => {
                    self.repeats |= flag != "--dist" || value()?.text == "each";
                }
                f if f.starts_with("-c") => self.config = Some(value()?),
                f if VALUES.contains(&format!(" {f} ")) => drop(value()),
                f if f.starts_with('-') => {}
                _ if w.expands => return None,
                // A file with an argument in each line.
                f if f.starts_with('@') => {
                    let text = read(&dir.join(&f[1..]))?;
                    let lines = text.lines().filter(|l| !l.starts_with('@'));
                    self.add(dir, &lines.map(Word::new).collect::<Vec<_>>())?;
                }
                _ => self.tests.push(w.clone()),
            }
        }
        Some(())
    }
}

/// The first directory at or above these with a configuration of pytest, and
/// that file. A `pyproject.toml` that says nothing of pytest is the last resort.
fn configured<'a>(dirs: impl Iterator<Item = &'a PathBuf>) -> Option<(PathBuf, PathBuf)> {
    let mut other = None;
    let mut seen = std::collections::BTreeSet::new();
    for d in dirs.flat_map(|d| d.ancestors()).filter(|d| seen.insert(*d)) {
        for file in CONFIGURES_PYTEST.map(|f| d.join(f)) {
            let Some(text) = read(&file) else { continue };
            if pytest_setting(&file, &text, "addopts").is_some() {
                return Some((d.to_path_buf(), file));
            }
            if file.ends_with("pyproject.toml") {
                other.get_or_insert((d.to_path_buf(), file));
            }
        }
    }
    other
}

/// pytest in `dir` with these `words` and those of `PYTEST_ADDOPTS`. `None`
/// where a word could be any.
pub(super) fn start(dir: &Path, words: &[Word], more: &str) -> Option<Start> {
    let mut given = Given::default();
    given.add(dir, &words_of(more))?;
    given.add(dir, words)?;
    let found = |words: &[Word], from: &Path| -> Vec<PathBuf> {
        let of = words.iter().flat_map(|w| files_or_dirs(from, &w.text));
        of.collect()
    };
    let mut tests = found(&given.tests, dir);
    let dirs = tests.iter().map(|t| match t.is_dir() {
        true => t.clone(),
        false => t.parent().unwrap_or(t).to_path_buf(),
    });
    // What all are in, and then each of them.
    let mut dirs: Vec<PathBuf> = dirs.collect();
    let is_above = |a: &&Path| dirs.iter().all(|d| d.starts_with(a));
    let above = dirs.first().and_then(|d| d.ancestors().find(is_above));
    let above = above.unwrap_or(dir).to_path_buf();
    dirs.insert(0, above.clone());
    let config = match &given.config {
        Some(file) => {
            let file = crate::paths::canonicalize(dir.join(&file.text)).ok()?;
            Some((file.parent()?.to_path_buf(), file))
        }
        None => configured(dirs.iter()),
    };
    let rootdir = match (&given.rootdir, &config) {
        (Some(to), _) => go(dir, to)?,
        (None, Some((at, _))) => at.clone(),
        (None, None) => {
            let mut of = dir.ancestors();
            of.find(|d| above.starts_with(d))?.to_path_buf()
        }
    };
    let setting = |key: &str| {
        let file = config.as_ref().map(|(_, file)| file)?;
        pytest_setting(file, &read(file)?, key)
    };
    let had = given.tests.len();
    given.add(dir, &setting("addopts").unwrap_or_default())?;
    tests.extend(found(&given.tests[had..], dir));
    if tests.is_empty() && dir == rootdir {
        tests = found(&setting("testpaths").unwrap_or_default(), dir);
    }
    let mut start = Start {
        dir: Some(dir.to_path_buf()),
        from: vec![rootdir],
        repeats: given.repeats,
        ..Start::default()
    };
    start.give(tests);
    Some(start)
}
