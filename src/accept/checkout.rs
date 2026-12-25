//! What decides which bytes a checkout gives a file, beside its content.
//!
//! The rule: a protected file counts as changed when its content, **or
//! anything in the repository that decides which bytes a checkout writes for
//! it**, is not what it was at the base. Git's list of changed files has only
//! the first: `*.sh text eol=crlf` in a new `.gitattributes` breaks a
//! protected `ci/check.sh` in every fresh clone, and the list names
//! `.gitattributes` alone (1.0.0-rc.8 audit).
//!
//! Git itself is asked what it would do with each protected file, at the base
//! and now, and the answers are compared. No line of an attributes file is
//! interpreted here, so a macro, a file in any directory above, an attribute
//! that was removed and one that another line overrides need no rule of their
//! own, and an edit that is about other files changes nothing. What is
//! compared, for a file:
//!
//! - its attributes `text`, `eol`, `crlf`, `working-tree-encoding`, `ident`
//!   and `filter`, once with patterns read in their letter case and once
//!   without it (`core.ignorecase`, as on Windows and macOS);
//! - the attributes files whose name or directory differs from the real one
//!   only as Windows or macOS do not tell apart (`.GitAttributes`), and those
//!   that are symbolic links: some systems, and older versions of git, read
//!   them and others do not, so any change of one counts;
//! - with a `filter`, `.lfsconfig`, which can tell Git LFS to leave the
//!   pointer in place of the content (`lfs.fetchexclude`);
//!
//! and for a submodule its `path`, `url`, `branch` and `update` in
//! `.gitmodules`: `update = none` leaves its directory empty.
//!
//! "Now" is the commit that is checked out, the index and the work tree: what
//! differs from the base in any of them counts. The machine's own settings
//! (`core.autocrlf`, `.git/info/attributes`, the user's attributes file) are
//! no part of a change and are left out, so that the approver's machine and
//! the gate's agree.
//!
//! Without the base (a list of changed files) what an attributes file said
//! before is not known. Then every protected file below it counts.

use crate::git::{checkout_attributes, hardened_git, input};
use crate::matcher::Folded;
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

/// A protected file that a checkout writes in another way than before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutChange {
    pub path: String,
    /// Digest of the file's object and of all that decides how it is
    /// written now: what an approval binds.
    pub state: String,
}

/// The protected files that a change has checked out in another way.
#[derive(Debug, Clone, Default)]
pub struct CheckoutChanges {
    pub files: Vec<CheckoutChange>,
    /// The files that decide it and that the change touches.
    pub inputs: Vec<String>,
}

/// What a file of the repository decides about others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decides {
    Attributes,
    Submodules,
    Lfs,
}

/// Code points that HFS+ leaves out when it compares names, as git's own
/// `is_hfs_dotgit` has them.
fn unseen_in_names(c: char) -> bool {
    matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
}

/// What `path` decides, on any system. Windows also drops dots and spaces at
/// the end of a name, and `:` begins the name of a stream.
fn decides(path: &str) -> Option<Decides> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let plain: String = name.chars().filter(|c| !unseen_in_names(*c)).collect();
    let plain = plain.split(':').next().unwrap_or_default();
    let plain = Folded::new(plain.trim_end_matches(['.', ' ']));
    let is = |name: &str| plain.same(&Folded::new(name));
    if is(".gitattributes") {
        Some(Decides::Attributes)
    } else if !dir.is_empty() {
        None
    } else if is(".gitmodules") {
        Some(Decides::Submodules)
    } else {
        is(".lfsconfig").then_some(Decides::Lfs)
    }
}

/// Whether a list of changed files names one that may decide how others are
/// checked out.
pub(super) fn any_input(changed: &[String]) -> bool {
    changed.iter().any(|c| decides(c).is_some())
}

/// The directory whose files `path` decides about, when it decides anything;
/// empty for all of them.
pub(super) fn governed_directory(path: &str) -> Option<&str> {
    decides(path).map(|_| directory(path))
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// `dir` and the directories above it, from the top (`""`) down.
fn from_top(dir: &str) -> impl Iterator<Item = &str> {
    let inner = dir.match_indices('/').map(|(at, _)| &dir[..at]);
    let itself = (!dir.is_empty()).then_some(dir);
    std::iter::once("").chain(inner).chain(itself)
}

fn output(mut git: Command, args: &[&str]) -> Result<Vec<u8>> {
    let o = git.args(args).output().context("git could not be run")?;
    if !o.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(o.stdout)
}

fn names(git: Command, args: &[&str]) -> Result<Vec<String>> {
    let out = output(git, args)?;
    let text = String::from_utf8_lossy(&out);
    let names = text.split('\0').filter(|n| !n.is_empty());
    Ok(names.map(String::from).collect())
}

/// `<mode> … <object>[ <stage>]` TAB `<path>`, of `ls-tree` or `ls-files`.
struct Entry {
    mode: String,
    object: String,
    path: String,
}

fn entries(git: Command, args: &[&str]) -> Result<Vec<Entry>> {
    let of_tree = args[0] == "ls-tree";
    let entry = |line: &String| {
        let (meta, path) = line.split_once('\t')?;
        let mut meta = meta.split(' ');
        let mode = meta.next()?.to_string();
        let object = meta.nth(usize::from(of_tree))?.to_string();
        // Of a conflict, the side that is checked out.
        let stage = meta.next().unwrap_or("0");
        matches!(stage, "0" | "2").then(|| Entry {
            mode,
            object,
            path: path.to_string(),
        })
    };
    Ok(names(git, args)?.iter().filter_map(entry).collect())
}

/// The files that decide, in one state of the repository, by their path.
type Inputs = BTreeMap<String, Input>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Input {
    /// The object that is its content.
    object: String,
    /// It is a symbolic link, and its content the target. Git follows one
    /// before 2.32 and does not since.
    link: bool,
}

impl Input {
    /// Whether every git reads the settings in it, on every system.
    fn is_plain(&self, path: &str) -> bool {
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        !self.link && matches!(name, ".gitattributes" | ".gitmodules" | ".lfsconfig")
    }
}

fn inputs_of(entries: &[Entry]) -> Inputs {
    entries
        .iter()
        .filter(|e| e.mode.starts_with("100") || e.mode == "120000")
        .filter(|e| decides(&e.path).is_some())
        .map(|e| {
            let input = Input {
                object: e.object.clone(),
                link: e.mode == "120000",
            };
            (e.path.clone(), input)
        })
        .collect()
}

/// A repository of its own beside the one under review, whose objects it can
/// read. Attributes are looked up here: no setting of the other one, and no
/// attributes file that lies in its `.git`, has a say in it.
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(top: &Path) -> Result<Self> {
        let text = |out: Vec<u8>| {
            String::from_utf8_lossy(&out)
                .trim_end_matches(['\n', '\r'])
                .to_string()
        };
        let objects = output(hardened_git(top), &["rev-parse", "--git-path", "objects"])?;
        let objects = std::path::absolute(top.join(text(objects)))?;
        // Git before 2.29 knows one format and not the question.
        let format = output(hardened_git(top), &["rev-parse", "--show-object-format"]);
        let format = format.map(text).unwrap_or_default();
        let dir = tempfile::tempdir()?;
        let mut init = vec!["init", "-q", "--template="];
        let option = format!("--object-format={format}");
        if ["sha1", "sha256"].contains(&format.as_str()) {
            init.push(&option);
        }
        output(hardened_git(dir.path()), &init)?;
        let info = dir.path().join(".git/objects/info");
        std::fs::create_dir_all(&info)?;
        let mut line = crate::paths::to_slash(&objects).into_bytes();
        line.push(b'\n');
        std::fs::write(info.join("alternates"), line)?;
        Ok(Self { dir })
    }

    fn git(&self) -> Command {
        let mut git = hardened_git(self.dir.path());
        git.env_remove("GIT_ATTR_SOURCE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .args(["-c", "core.attributesFile=/dev/null"]);
        git
    }

    /// Writes `contents` as objects, and says which they are.
    fn store(&self, contents: &[Vec<u8>]) -> Result<Vec<String>> {
        if contents.is_empty() {
            return Ok(Vec::new());
        }
        let mut list = String::new();
        for (i, content) in contents.iter().enumerate() {
            let name = format!("content-{i}");
            std::fs::write(self.dir.path().join(&name), content)?;
            list.push_str(&name);
            list.push('\n');
        }
        let mut git = self.git();
        git.stdin(input(list.as_bytes())?);
        let args = ["hash-object", "-w", "--no-filters", "--stdin-paths"];
        let out = output(git, &args)?;
        let ids: Vec<String> = String::from_utf8_lossy(&out)
            .lines()
            .map(String::from)
            .collect();
        if ids.len() != contents.len() {
            bail!("git hash-object did not answer for every file");
        }
        Ok(ids)
    }

    /// An attributes file git cannot read is one without a line to it.
    fn check_present(&self, sides: &[&Inputs]) -> Result<()> {
        let by_object: BTreeMap<&str, &str> = sides
            .iter()
            .flat_map(|s| s.iter())
            .map(|(path, input)| (input.object.as_str(), path.as_str()))
            .collect();
        let mut list = String::new();
        for object in by_object.keys() {
            list.push_str(object);
            list.push('\n');
        }
        let mut git = self.git();
        git.stdin(input(list.as_bytes())?);
        let out = output(git, &["cat-file", "--batch-check=%(objecttype)"])?;
        let out = String::from_utf8_lossy(&out);
        if out.lines().count() != by_object.len() {
            bail!("git cat-file did not answer for every file");
        }
        for ((_, path), answer) in by_object.iter().zip(out.lines()) {
            if answer != "blob" {
                bail!(
                    "{path} decides how protected files are checked out, and this clone does not have its content in every state that is compared (a partial clone): fetch it (`git cat-file -p COMMIT:{path}`), or clone without --filter"
                );
            }
        }
        Ok(())
    }

    /// The attributes of `files` as git reads them where `side` is checked
    /// out, one line for each.
    fn attributes(&self, side: &Inputs, files: &[&str]) -> Result<Vec<Treatment>> {
        let index = self.dir.path().join("index");
        match std::fs::remove_file(&index) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let mut list = String::new();
        for (path, input) in side {
            if decides(path) == Some(Decides::Attributes) && input.is_plain(path) {
                list.push_str(&format!("100644 {}\t{path}\0", input.object));
            }
        }
        let git = |ignore_case: &str| {
            let mut git = self.git();
            git.env("GIT_INDEX_FILE", &index)
                .args(["-c", &format!("core.ignorecase={ignore_case}")]);
            git
        };
        let mut update = git("false");
        update.stdin(input(list.as_bytes())?);
        output(update, &["update-index", "-z", "--index-info"])?;
        let exact = checkout_attributes(git("false"), &["--cached"], files)?;
        let folded = checkout_attributes(git("true"), &["--cached"], files)?;
        let plain = |v: &str| matches!(v, "unspecified" | "unset");
        Ok(exact
            .iter()
            .zip(&folded)
            .map(|(exact, folded)| Treatment {
                filtered: !plain(&exact[5]) || !plain(&folded[5]),
                text: if exact == folded {
                    exact.join("\0")
                } else {
                    [exact.join("\0"), folded.join("\0")].join("\0\0")
                },
            })
            .collect())
    }

    /// The settings in the `.gitmodules` with the content `object` that
    /// decide what is checked out, by the path they are for.
    fn submodules(&self, object: &str) -> Result<HashMap<String, String>, String> {
        let args = ["config", "-z", "--list", "--no-includes", "--blob", object];
        // Git reads none of it either.
        let listed = names(self.git(), &args).map_err(|_| format!("unreadable {object}"))?;
        let mut by_name: BTreeMap<&str, (Option<&str>, String)> = BTreeMap::new();
        for setting in &listed {
            let (key, value) = setting.split_once('\n').unwrap_or((setting, ""));
            let Some((name, key)) = key
                .strip_prefix("submodule.")
                .and_then(|k| k.rsplit_once('.'))
            else {
                continue;
            };
            if ["path", "url", "branch", "update"].contains(&key) {
                let of = by_name.entry(name).or_default();
                if key == "path" {
                    of.0 = Some(value);
                }
                of.1.push_str(&format!("{key}={value}\0"));
            }
        }
        let mut out: HashMap<String, String> = HashMap::new();
        for (path, settings) in by_name.into_values() {
            if let Some(path) = path {
                out.entry(path.to_string()).or_default().push_str(&settings);
            }
        }
        Ok(out)
    }

    /// All that decides how each of `files` and `modules` is checked out
    /// where the repository is in the state `side`.
    fn describe(&self, side: &Inputs, files: &[&str], modules: &[&str]) -> Result<Vec<Treatment>> {
        let of = |kind: Decides| {
            side.iter()
                .filter(move |(path, _)| decides(path) == Some(kind))
        };
        let lines = |inputs: Vec<(&String, &Input)>| {
            let lines = inputs
                .iter()
                .map(|(path, input)| format!("{path}={} {}\0", input.object, input.link));
            lines.collect::<String>()
        };
        // The attributes files that only some systems take for one of a
        // directory, by that directory.
        let mut by_key: HashMap<String, Vec<(Folded, &String, &Input)>> = HashMap::new();
        for (path, input) in of(Decides::Attributes) {
            let dir = Folded::new(directory(path));
            let key = dir.key().to_string();
            by_key.entry(key).or_default().push((dir, path, input));
        }
        let respelled = |dir: &str| {
            let folded = Folded::new(dir);
            let found = by_key.get(folded.key()).into_iter().flatten();
            let found = found.filter(|(of, path, input)| {
                of.same(&folded) && !(directory(path) == dir && input.is_plain(path))
            });
            let found = lines(found.map(|(_, path, input)| (*path, *input)).collect());
            if found.is_empty() {
                found
            } else {
                super::evidence::sha256_hex(found.as_bytes())
            }
        };
        let mut own: HashMap<&str, String> = HashMap::new();
        let mut above: HashMap<&str, String> = HashMap::new();
        let lfs = lines(of(Decides::Lfs).collect());
        let mut out = Vec::with_capacity(files.len() + modules.len());
        for (path, attributes) in files.iter().zip(self.attributes(side, files)?) {
            let dir = directory(path);
            let respelled = above.entry(dir).or_insert_with(|| {
                let mut all = String::new();
                for d in from_top(dir) {
                    all.push_str(own.entry(d).or_insert_with(|| respelled(d)));
                }
                all
            });
            let lfs = if attributes.filtered { &lfs } else { "" };
            out.push(Treatment {
                text: [&attributes.text, respelled, lfs].join("\0\0"),
                ..attributes
            });
        }
        let (mut settings, mut others) = (Ok(HashMap::new()), Vec::new());
        if !modules.is_empty() {
            for (path, input) in of(Decides::Submodules) {
                if input.is_plain(path) {
                    settings = self.submodules(&input.object);
                } else {
                    others.push((path, input));
                }
            }
        }
        let others = lines(others);
        for path in modules {
            let of = match &settings {
                Ok(by_path) => by_path.get(*path).cloned().unwrap_or_default(),
                Err(why) => why.clone(),
            };
            out.push(Treatment {
                text: [of.as_str(), &others].join("\0\0"),
                filtered: false,
            });
        }
        Ok(out)
    }
}

/// How one file is checked out.
struct Treatment {
    text: String,
    /// It has a filter.
    filtered: bool,
}

/// The protected files of the repository at `top` that are checked out in
/// another way than at the commit `base`, although the change need not touch
/// them. `changed` are the paths that it touches; `protected` says of a path,
/// and whether that is a submodule, if it is protected.
///
/// Every step is one git command for each state of the repository, however
/// many files there are.
pub fn changes(
    top: &Path,
    base: Option<&str>,
    changed: &[String],
    protected: &dyn Fn(&str, bool) -> bool,
) -> Result<CheckoutChanges> {
    let head = crate::git::resolve_commit(top, "HEAD").ok();
    let mut touched: BTreeSet<String> = changed.iter().cloned().collect();
    if let Some(base) = base {
        // The work tree may have been put back to what it was at the base,
        // after the files in it were written.
        let args = ["diff", "--name-only", "-z", "--no-renames"];
        let from = [crate::git::IGNORE_SUBMODULE_TREES, base];
        for now in [head.as_deref(), Some("--cached")].into_iter().flatten() {
            let mut git = hardened_git(top);
            git.args(args);
            let rest = if now == "--cached" {
                [now, from[0], from[1], "--"]
            } else {
                [from[0], from[1], now, "--"]
            };
            touched.extend(names(git, &rest)?);
        }
    }
    touched.retain(|path| decides(path).is_some());
    if touched.is_empty() {
        return Ok(CheckoutChanges::default());
    }

    let staged = entries(hardened_git(top), &["ls-files", "-s", "-z", "--full-name"])?;
    let (mut files, mut modules, mut objects) = (Vec::new(), Vec::new(), Vec::new());
    for e in &staged {
        // Attributes are not about links.
        let module = e.mode == "160000";
        if (module || e.mode.starts_with("100")) && protected(&e.path, module) {
            let list = if module { &mut modules } else { &mut files };
            list.push((e.path.as_str(), e.object.as_str()));
        }
    }
    for list in [&mut files, &mut modules] {
        list.sort_unstable();
        list.dedup_by_key(|(path, _)| *path);
        objects.extend(list.iter().map(|(_, object)| *object));
    }
    if objects.is_empty() {
        return Ok(CheckoutChanges::default());
    }
    let files: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
    let modules: Vec<&str> = modules.iter().map(|(path, _)| *path).collect();

    let scratch = Scratch::new(top)?;
    let at_commit = |commit: &str| -> Result<Inputs> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", commit];
        Ok(inputs_of(&entries(hardened_git(top), &args)?))
    };
    let index = inputs_of(&staged);
    let mut now = vec![in_work_tree(top, &scratch, &index, changed)?, index];
    if let Some(head) = &head {
        now.push(at_commit(head)?);
    }
    now.sort();
    now.dedup();
    let before = base.map(at_commit).transpose()?;
    scratch.check_present(&now.iter().chain(&before).collect::<Vec<_>>())?;

    let before = before
        .map(|side| scratch.describe(&side, &files, &modules))
        .transpose()?;
    let now: Vec<Vec<Treatment>> = now
        .iter()
        .map(|side| scratch.describe(side, &files, &modules))
        .collect::<Result<_>>()?;
    // Without the base: whatever a touched file decides about.
    let below: HashSet<String> = touched
        .iter()
        .filter(|path| decides(path) == Some(Decides::Attributes))
        .map(|path| Folded::new(directory(path)).key().to_string())
        .collect();
    let touches = |kind: Decides| touched.iter().any(|path| decides(path) == Some(kind));
    let (lfs, submodules) = (touches(Decides::Lfs), touches(Decides::Submodules));
    let mut governed: HashMap<&str, bool> = HashMap::new();
    let mut may_differ = |i: usize| match files.get(i) {
        Some(path) => {
            let dir = directory(path);
            (lfs && now.iter().any(|side| side[i].filtered))
                || *governed
                    .entry(dir)
                    .or_insert_with(|| from_top(dir).any(|d| below.contains(Folded::new(d).key())))
        }
        None => submodules,
    };

    let mut out = CheckoutChanges {
        files: Vec::new(),
        inputs: touched.into_iter().collect(),
    };
    for (i, path) in files.iter().chain(&modules).enumerate() {
        let mut states: Vec<&str> = now.iter().map(|side| side[i].text.as_str()).collect();
        match &before {
            Some(before) => states.retain(|now| *now != before[i].text),
            None if may_differ(i) => {}
            None => continue,
        }
        if states.is_empty() {
            continue;
        }
        states.sort_unstable();
        states.dedup();
        let state = [&[objects[i]], &states[..]].concat().join("\0\0\0");
        out.files.push(CheckoutChange {
            path: path.to_string(),
            state: format!("sha256:{}", super::evidence::sha256_hex(state.as_bytes())),
        });
    }
    Ok(out)
}

/// The deciding files as they lie in the work tree: those of the index, but
/// for what is not committed.
fn in_work_tree(
    top: &Path,
    scratch: &Scratch,
    index: &Inputs,
    changed: &[String],
) -> Result<Inputs> {
    let args = [
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        crate::git::IGNORE_SUBMODULE_TREES,
        "--",
    ];
    let edited = names(hardened_git(top), &args)?;
    let new = changed.iter().filter(|path| !index.contains_key(*path));
    let mut side = index.clone();
    let (mut paths, mut contents) = (Vec::new(), Vec::new());
    for path in edited.iter().chain(new).filter(|p| decides(p).is_some()) {
        side.remove(path);
        let full = top.join(path);
        let (content, link) = match std::fs::symlink_metadata(&full) {
            Ok(m) if m.is_file() => {
                let content = std::fs::read(&full)
                    .with_context(|| format!("Failed to read {}", full.display()))?;
                (content, false)
            }
            Ok(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&full)?;
                (target.to_string_lossy().into_owned().into_bytes(), true)
            }
            _ => continue,
        };
        paths.push((path, link));
        contents.push(content);
    }
    for ((path, link), object) in paths.into_iter().zip(scratch.store(&contents)?) {
        side.insert(path.clone(), Input { object, link });
    }
    Ok(side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_some_system_takes_for_the_real_one() {
        for (path, want) in [
            (".gitattributes", Some(Decides::Attributes)),
            ("a/b/.gitattributes", Some(Decides::Attributes)),
            ("a/.GitAttributes", Some(Decides::Attributes)),
            (".git\u{200c}attributes", Some(Decides::Attributes)),
            (".gitattributes. .", Some(Decides::Attributes)),
            (".gitattributes::$DATA", Some(Decides::Attributes)),
            (".GITMODULES", Some(Decides::Submodules)),
            (".lfsconfig", Some(Decides::Lfs)),
            // Only at the top.
            ("a/.lfsconfig", None),
            ("a/.gitmodules", None),
            ("gitattributes", None),
            (".gitattributes.md", None),
            (".gitattributes/x", None),
            (".gitignore", None),
        ] {
            assert_eq!(decides(path), want, "{path:?}");
        }
        assert_eq!(from_top("a/b").collect::<Vec<_>>(), ["", "a", "a/b"]);
        assert_eq!(from_top("").collect::<Vec<_>>(), [""]);
    }
}
