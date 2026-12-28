//! Where pytest starts the ids of its tests.
//!
//! It writes the id of a file below its `rootdir` from there. The id of any
//! other file starts at the directory it was given that the file is in, so
//! `pytest tests ../b` calls the test in `../b/tests/test_app.py` just as that
//! in `tests/test_app.py`. The `rootdir` is found here as pytest finds it: by
//! `--rootdir` or `-c`, or else by the configuration at or above what it was
//! given. `addopts` and `testpaths` of that configuration give it more.

use super::starts::{Start, files_or_dirs, go, read};
use crate::listing::Word;
use crate::run_config::{CONFIGURES_PYTEST, pytest_setting};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What stands behind these is no test.
const VALUES: &[&str] = &[
    "-k",
    "-m",
    "-n",
    "-p",
    "-r",
    "-W",
    "--basetemp",
    "--capture",
    "--color",
    "--confcutdir",
    "--cov",
    "--cov-config",
    "--cov-report",
    "--deselect",
    "--dist",
    "--durations",
    "--ignore",
    "--ignore-glob",
    "--import-mode",
    "--junit-prefix",
    "--junit-xml",
    "--junitxml",
    "--log-file",
    "--maxfail",
    "--timeout",
    "--tb",
];

#[derive(Default)]
struct Given {
    tests: Vec<Word>,
    config: Option<Word>,
    rootdir: Option<Word>,
    /// `-o testpaths=…`
    over: Option<Word>,
    settings: Vec<Word>,
}

impl Given {
    /// `None` where one can be anything.
    fn add(&mut self, dir: &Path, words: &[Word]) -> Option<()> {
        let mut left = words.iter();
        while let Some(w) = left.next() {
            self.settings.extend(self.over.take());
            let long = w.text.split_once('=').filter(|(f, _)| f.starts_with("--"));
            let (flag, value) = long.map_or((w.text.as_str(), None), |(f, v)| (f, Some(v)));
            let short = flag.strip_prefix("-c").filter(|v| !v.is_empty());
            let value = value.or(short).map(Word::new);
            let to = match flag {
                "--rootdir" => &mut self.rootdir,
                "--config-file" => &mut self.config,
                "-o" | "--override-ini" => &mut self.over,
                // Packages that can be anywhere.
                "--pyargs" => return None,
                f if f.starts_with("-c") => &mut self.config,
                f if VALUES.contains(&f) => {
                    if value.is_none() {
                        left.next();
                    }
                    continue;
                }
                f if f.starts_with('-') => continue,
                _ if w.expands => return None,
                // A file with an argument in each line.
                f if f.starts_with('@') => {
                    let text = read(&dir.join(&f[1..]))?;
                    let lines: Vec<Word> = text.lines().map(Word::new).collect();
                    // None of them is read again: pytest does not, either.
                    let lines: Vec<Word> = { lines.into_iter() }
                        .filter(|l| !l.text.starts_with('@'))
                        .collect();
                    self.add(dir, &lines)?;
                    continue;
                }
                _ => {
                    self.tests.push(w.clone());
                    continue;
                }
            };
            *to = Some(value.or_else(|| left.next().cloned())?);
        }
        self.settings.extend(self.over.take());
        Some(())
    }
}

/// The directory of the configuration that pytest takes for these, and that
/// file. A `pyproject.toml` that says nothing of pytest is the last resort.
fn configured(dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    let mut other = None;
    let mut seen = BTreeSet::new();
    let all = dirs.iter().flat_map(|d| d.ancestors());
    for d in all.filter(|d| seen.insert(*d)) {
        for file in CONFIGURES_PYTEST
            .map(|f| d.join(f))
            .iter()
            .filter(|f| f.is_file())
        {
            let text = read(file).unwrap_or_default();
            if pytest_setting(file, &text, "addopts").is_some() {
                return Some((d.to_path_buf(), file.clone()));
            }
            if file.ends_with("pyproject.toml") && other.is_none() {
                other = Some((d.to_path_buf(), file.clone()));
            }
        }
    }
    other
}

fn shared(dirs: &[PathBuf]) -> Option<PathBuf> {
    let is = |a: &&Path| dirs.iter().all(|d| d.starts_with(a));
    dirs.first()?.ancestors().find(is).map(Path::to_path_buf)
}

fn dir_of(path: &Path) -> PathBuf {
    let above = path.parent().filter(|_| !path.is_dir());
    above.unwrap_or(path).to_path_buf()
}

/// pytest in `dir` with these `words` and those of `PYTEST_ADDOPTS`. `None`
/// where a word could be any.
pub(super) fn start(dir: &Path, words: &[Word], more: &str) -> Option<Start> {
    let mut given = Given::default();
    given.add(dir, &crate::listing::words_of(more))?;
    given.add(dir, words)?;
    let found = |words: &[Word], from: &Path| -> Vec<PathBuf> {
        { words.iter() }
            .flat_map(|w| files_or_dirs(from, &w.text))
            .collect()
    };
    let mut tests = found(&given.tests, dir);
    let dirs: Vec<PathBuf> = tests.iter().map(|t| dir_of(t)).collect();
    let above = shared(&dirs).unwrap_or_else(|| dir.to_path_buf());
    let config = match &given.config {
        Some(file) => {
            let file = crate::paths::canonicalize(dir.join(&file.text)).ok()?;
            Some((file.parent()?.to_path_buf(), file))
        }
        None => configured(std::slice::from_ref(&above)),
    };
    let setup = above.ancestors().find(|d| d.join("setup.py").is_file());
    let setup = setup.map(Path::to_path_buf);
    let config = config.or_else(|| {
        let apart = dirs.iter().any(|d| *d != above) && setup.is_none();
        apart.then(|| configured(&dirs))?
    });
    let rootdir = match (&given.rootdir, &config) {
        (Some(to), _) => go(dir, to)?,
        (None, Some((at, _))) => at.clone(),
        (None, None) => match setup {
            Some(at) => at,
            None => shared(&[dir.to_path_buf(), above.clone()])
                .filter(|d| d.parent().is_some())
                .unwrap_or(above),
        },
    };
    let setting = |key: &str| {
        let over = given.settings.iter().rev();
        let mut over = over.filter_map(|w| w.text.split_once('=').filter(|(k, _)| *k == key));
        if let Some((_, value)) = over.next() {
            return Some(crate::listing::words_of(value));
        }
        let file = config.as_ref().map(|(_, file)| file)?;
        pytest_setting(file, &read(file)?, key)
    };
    let mut more = Given::default();
    more.add(dir, &setting("addopts").unwrap_or_default())?;
    tests.extend(found(&more.tests, dir));
    if tests.is_empty() && dir == rootdir {
        tests = found(&setting("testpaths").unwrap_or_default(), dir);
    }
    Some(Start {
        dir: Some(dir.to_path_buf()),
        given: tests,
        from: vec![rootdir],
        ..Start::default()
    })
}
