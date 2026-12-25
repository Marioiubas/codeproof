//! Files as they were at the base of a change (1.0.0-rc.9).
//!
//! What a test is worth depends on more than the sources: `pytest.ini`,
//! `package.json`, `pom.xml` and `codeproof.toml` say how it runs. The base
//! side of a comparison has to be read entirely from the base, whichever
//! file the analysis comes to ask for. So the analysis reads every file but
//! the sources that it was handed through this module, and never through
//! `std::fs`: within [`scope`] a file that the change touches has what it had
//! at the base, and any other what it has now. The analysis threads inherit
//! the scope, as they do the deadline ([`crate::deadline`]).

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

/// The largest file read: no reader wants a larger one.
const LARGEST: u64 = 4 << 20;
/// How much of all files is kept in memory. Of the many that a change can
/// touch only a few are asked for: git is asked again for one of the rest.
const MOST_KEPT: u64 = 16 << 20;

#[derive(Debug, Clone)]
enum Was {
    Absent,
    /// There, and too large or not readable.
    Unread,
    File(Vec<u8>),
    /// The object that git has it as, and its size.
    Stored(String, u64),
}

/// The files that a change touches, as they were before it.
#[derive(Debug, Default)]
pub struct Earlier {
    /// Where git is asked for an object.
    root: PathBuf,
    files: BTreeMap<PathBuf, Was>,
    /// Changed submodules, whose files are all among `files`.
    replaced: Vec<PathBuf>,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Earlier>>> = const { RefCell::new(None) };
}

/// What this thread reads files as of; `None` for now.
pub fn current() -> Option<Arc<Earlier>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` with files read as of `earlier`, and as before afterwards (also
/// when `f` panics).
pub fn scope<T>(earlier: Option<Arc<Earlier>>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<Earlier>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            CURRENT.with(|c| *c.borrow_mut() = previous);
        }
    }
    let _restore = Restore(CURRENT.with(|c| c.replace(earlier)));
    f()
}

/// Whether the analysis may ask for a file of this name besides the sources.
pub fn may_configure(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.trim_start_matches('.').rsplit_once('.') {
        // `Makefile`, `justfile`, `Pipfile`, `Dockerfile`
        None => true,
        Some((_, ext)) => matches!(
            ext.to_ascii_lowercase().as_str(),
            "toml"
                | "ini"
                | "cfg"
                | "txt"
                | "in"
                | "yml"
                | "yaml"
                | "json"
                | "xml"
                | "mod"
                | "work"
                | "lock"
                | "config"
                | "gradle"
                | "kts"
                | "py"
                | "js"
                | "cjs"
                | "mjs"
                | "ts"
                | "cts"
                | "mts"
                | "groovy"
                | "scala"
                | "clj"
        ),
    }
}

impl Earlier {
    /// Reads the `changed` files, by their paths from `root`, as `commit` had
    /// them. A link that was there is followed as reading it would.
    pub fn read(root: &Path, commit: &str, changed: &[&str]) -> Result<Self> {
        let mut out = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };
        let mut kept = 0;
        // One git for all of them, which is asked for a file on each line.
        let (asked, odd): (Vec<&str>, Vec<&str>) =
            changed.iter().partition(|p| !p.contains(['\n', '\r']));
        for p in odd {
            out.files.insert(plain(&root.join(p)), Was::Unread);
        }
        if asked.is_empty() {
            return Ok(out);
        }
        let mut child = crate::git::hardened_git(root)
            .args(["cat-file", "--batch", "--follow-symlinks"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to invoke `git cat-file`")?;
        let mut input = child.stdin.take().context("git has no input")?;
        let mut output = std::io::BufReader::new(child.stdout.take().context("git has no output")?);
        let lines: String = asked.iter().map(|p| format!("{commit}:./{p}\n")).collect();
        std::thread::scope(|s| -> Result<()> {
            // Both ends at once: neither waits for the other.
            s.spawn(move || {
                let _ = input.write_all(lines.as_bytes());
            });
            for p in &asked {
                let was = answer(&mut output, &mut kept)
                    .with_context(|| format!("git did not say what {p} was at {commit}"))?;
                out.files.insert(plain(&root.join(p)), was);
            }
            Ok(())
        })?;
        let _ = child.wait();
        Ok(out)
    }

    /// Below `dir` there was nothing but what is added: a submodule.
    pub fn replace(&mut self, dir: &Path) {
        self.replaced.push(plain(dir));
    }

    pub fn add(&mut self, path: &Path, content: Vec<u8>) {
        self.files.insert(plain(path), Was::File(content));
    }

    /// Whether the change touches a file.
    fn touches(&self, path: &Path) -> bool {
        self.files.contains_key(path) || self.is_replaced(path)
    }

    fn is_replaced(&self, path: &Path) -> bool {
        self.replaced.iter().any(|d| path.starts_with(d))
    }

    fn get(&self, path: &Path) -> Option<&Was> {
        let path = plain(path);
        if self.is_replaced(&path) {
            return Some(self.files.get(&path).unwrap_or(&Was::Absent));
        }
        self.files.get(&path).or_else(|| {
            // A link that the change leaves alone, to a file that it does not.
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if !meta.file_type().is_symlink() {
                return None;
            }
            self.files.get(&std::fs::canonicalize(&path).ok()?)
        })
    }

    fn below<'a>(&'a self, dir: &'a Path) -> impl Iterator<Item = (&'a PathBuf, &'a Was)> {
        self.files
            .range(dir.to_path_buf()..)
            .take_while(move |(p, _)| p.starts_with(dir))
    }
}

/// One answer of `git cat-file --batch --follow-symlinks`; `kept` counts the
/// bytes that are kept of them.
fn answer(from: &mut impl std::io::BufRead, kept: &mut u64) -> Result<Was> {
    let mut line = String::new();
    from.read_line(&mut line)?;
    let line = line.trim_end();
    anyhow::ensure!(!line.is_empty(), "no answer");
    // `<object> blob <size>`, `<name> missing`, `symlink <size>` and the like.
    let words: Vec<&str> = line.split(' ').collect();
    if line.ends_with(" missing") || line.ends_with(" submodule") {
        return Ok(Was::Absent);
    }
    let size: u64 = words[words.len() - 1]
        .parse()
        .with_context(|| format!("not understood: {}", crate::term::sanitize(line)))?;
    let kind = words[words.len().saturating_sub(2)];
    if kind == "blob" && size <= LARGEST && *kept + size <= MOST_KEPT {
        *kept += size;
        let mut bytes = vec![0; size as usize];
        from.read_exact(&mut bytes)?;
        from.read_exact(&mut [0])?;
        return Ok(Was::File(bytes));
    }
    std::io::copy(&mut from.take(size + 1), &mut std::io::sink())?;
    Ok(match kind {
        // A submodule or a directory was no file.
        "commit" | "tree" => Was::Absent,
        "blob" if size <= LARGEST => Was::Stored(words[0].to_string(), size),
        _ => Was::Unread,
    })
}

/// The text of an object of git's.
fn stored(root: &Path, object: &str, size: u64) -> Option<String> {
    let out = crate::git::hardened_git(root)
        .args(["cat-file", "blob", object])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let whole = out.status.success() && out.stdout.len() as u64 == size;
    whole.then(|| String::from_utf8(out.stdout).ok()).flatten()
}

/// `a/b/../c` → `a/c`
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// The text of a regular file of at most `most` bytes.
pub fn read_text(path: &Path, most: u64) -> Option<String> {
    if let Some(earlier) = current()
        && let Some(was) = earlier.get(path)
    {
        return match was {
            Was::File(bytes) if bytes.len() as u64 <= most => String::from_utf8(bytes.clone()).ok(),
            Was::Stored(object, size) if *size <= most => stored(&earlier.root, object, *size),
            _ => None,
        };
    }
    // A FIFO or a device is never opened.
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= most)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten()
}

/// Whether there is a file at `path`.
pub fn is_file(path: &Path) -> bool {
    match current().as_ref().and_then(|e| e.get(path)) {
        Some(was) => !matches!(was, Was::Absent),
        None => path.is_file(),
    }
}

/// Whether there is a directory at `path`, with something in it that is kept
/// in the repository when files are read as of a base.
pub fn is_dir(path: &Path) -> bool {
    let Some(earlier) = current() else {
        return path.is_dir();
    };
    let path = plain(path);
    let touched: Vec<_> = earlier.below(&path).collect();
    if touched.is_empty() && !earlier.is_replaced(&path) {
        return path.is_dir();
    }
    touched.iter().any(|(_, was)| !matches!(was, Was::Absent)) || {
        // Whether the change added all that is there.
        let mut open = vec![path];
        let mut found = false;
        while let (Some(dir), false) = (open.pop(), found) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match e.file_type() {
                    Ok(t) if t.is_dir() => open.push(e.path()),
                    _ => found |= !earlier.touches(&e.path()),
                }
            }
        }
        found
    }
}

/// What is directly in a directory; nothing where there is none.
pub fn list(dir: &Path) -> Box<dyn Iterator<Item = PathBuf>> {
    let now = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let now = now.map(|e| e.path());
    let Some(earlier) = current() else {
        return Box::new(now);
    };
    let dir = plain(dir);
    let before: Vec<PathBuf> = earlier
        .below(&dir)
        .filter(|(p, was)| p.parent() == Some(&dir) && !matches!(was, Was::Absent))
        .map(|(p, _)| p.clone())
        .collect();
    let kept = now.filter(move |p| !earlier.touches(&plain(p)));
    Box::new(before.into_iter().chain(kept))
}
