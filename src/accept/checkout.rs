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
//!   that are symbolic links, with what they lead to: some systems, and older
//!   versions of git, read them and others do not, so any change of one counts;
//! - with a `filter`, `.lfsconfig`, which can tell Git LFS to leave the
//!   pointer in place of the content (`lfs.fetchexclude`);
//!
//! and for a submodule its `path`, `url`, `branch` and `update` in
//! `.gitmodules`: `update = none` leaves its directory empty.
//!
//! Git reads an attributes file from the index when it clones and from the
//! work tree when it restores one file, and not in the same way: only the
//! latter skips a byte order mark and reads on after a NUL. Both readings are
//! compared. Paths are bytes throughout, as git has them; they become text
//! only to be shown and to be matched with `[protect]`.
//!
//! "Now" is the commit that is checked out, the index and the work tree: what
//! differs from the base in any of them counts. The machine's own settings
//! (`core.autocrlf`, `.git/info/attributes`, the user's attributes file, an
//! ignored `.gitattributes`) are no part of a change and are left out, so
//! that the approver's machine and the gate's agree.
//!
//! Without the base (a list of changed files) what an attributes file said
//! before is not known. Then every protected file below it counts. So it is
//! when a base is given at which a listed file was as it is now: then it is
//! not the one that the list was made against.

use crate::git::{checkout_attributes, exact_os_string, hardened_git, input};
use crate::matcher::Folded;
use anyhow::{Context, Result, bail};
use std::borrow::Cow;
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
    /// They were compared with the base. Otherwise whatever they decide
    /// about counts.
    pub compared: bool,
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

/// `path` as the systems see it that tell the fewest names apart: Windows
/// drops dots and spaces at the end of a name, HFS+ the code points above.
/// With `streams`, `:` ends a name, as on NTFS, where a stream follows.
pub(super) fn as_seen(path: &str, streams: bool) -> Cow<'_, str> {
    let plain = |name: &str| {
        !name.ends_with(['.', ' '])
            && !name.contains(|c| unseen_in_names(c) || (streams && c == ':'))
    };
    if path.split('/').all(plain) {
        return path.into();
    }
    let seen = path.split('/').map(|name| {
        let end = if streams { name.find(':') } else { None };
        let seen: String = name[..end.unwrap_or(name.len())]
            .chars()
            .filter(|c| !unseen_in_names(*c))
            .collect();
        match seen.trim_end_matches(['.', ' ']) {
            // `..` is no name.
            "" => name.to_string(),
            seen => seen.to_string(),
        }
    });
    seen.collect::<Vec<_>>().join("/").into()
}

/// What `path` decides, on any system.
fn decides(path: &str) -> Option<Decides> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let plain = Folded::new(&as_seen(name, true));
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

/// A path as git has it: any bytes. Two names that are no text are the same
/// text (1.0.0-rc.9 review).
type Name = Vec<u8>;

/// A path to show, or to match with a pattern.
fn text(path: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(path)
}

fn kind(path: &[u8]) -> Option<Decides> {
    decides(&text(path))
}

/// Whether the file at `path` may decide how others are checked out.
pub(super) fn decides_checkout(path: &str) -> bool {
    decides(path).is_some()
}

/// For a file that one which decides is a link to: which one that is.
type Behind<'a> = &'a dyn Fn(&str) -> Option<&'a str>;

/// The directory whose files `path` decides about, when it decides anything;
/// empty for all of them.
pub(super) fn governed_directory(path: &str) -> Option<Cow<'_, str>> {
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    decides(path).map(|_| as_seen(dir, true))
}

fn directory(path: &[u8]) -> &[u8] {
    let end = path.iter().rposition(|b| *b == b'/');
    &path[..end.unwrap_or(0)]
}

/// A directory, to be compared with others. Bytes that are no text are named:
/// as one and the same character, they made `a\xfe` another spelling of
/// `a\xff`.
fn folded(dir: &[u8]) -> Folded {
    let mut name = String::with_capacity(dir.len());
    for chunk in dir.utf8_chunks() {
        name.push_str(chunk.valid());
        for byte in chunk.invalid() {
            name.push_str(&format!("{}{byte:02x}", char::REPLACEMENT_CHARACTER));
        }
    }
    Folded::new(&as_seen(&name, true))
}

/// `dir` and the directories above it, from the top (`""`) down.
fn from_top(dir: &[u8]) -> impl Iterator<Item = &[u8]> {
    let ends = dir.iter().enumerate().filter(|(_, b)| **b == b'/');
    let inner = ends.map(|(at, _)| &dir[..at]);
    let itself = (!dir.is_empty()).then_some(dir);
    std::iter::once(&b""[..]).chain(inner).chain(itself)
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

fn names(git: Command, args: &[&str]) -> Result<Vec<Name>> {
    let out = output(git, args)?;
    let names = out.split(|b| *b == 0).filter(|n| !n.is_empty());
    Ok(names.map(<[u8]>::to_vec).collect())
}

/// `bytes` before and after the first `at`.
fn split_at_byte(bytes: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let i = bytes.iter().position(|b| *b == at)?;
    Some((&bytes[..i], &bytes[i + 1..]))
}

/// `<mode> … <object>[ <stage>]` TAB `<path>`, of `ls-tree` or `ls-files`.
pub(super) struct Entry {
    pub(super) mode: String,
    pub(super) object: String,
    pub(super) path: Name,
}

pub(super) fn entries(git: Command, args: &[&str]) -> Result<Vec<Entry>> {
    let of_tree = args[0] == "ls-tree";
    let entry = |line: &Name| {
        let (meta, path) = split_at_byte(line, b'\t')?;
        let mut meta = std::str::from_utf8(meta).ok()?.split(' ');
        let mode = meta.next()?.to_string();
        let object = meta.nth(usize::from(of_tree))?.to_string();
        // Of a conflict, the side that is checked out.
        let stage = meta.next().unwrap_or("0");
        matches!(stage, "0" | "2").then(|| Entry {
            mode,
            object,
            path: path.to_vec(),
        })
    };
    Ok(names(git, args)?.iter().filter_map(entry).collect())
}

/// The files that decide, in one state of the repository, by their path.
type Inputs = BTreeMap<Name, Input>;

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
    fn is_plain(&self, path: &[u8]) -> bool {
        let name = path.rsplit(|b| *b == b'/').next().unwrap_or_default();
        !self.link && matches!(name, b".gitattributes" | b".gitmodules" | b".lfsconfig")
    }
}

/// With those that a link among them leads to: its own content is only where
/// that is.
fn inputs_of(entries: &[Entry], behind: Behind) -> Inputs {
    entries
        .iter()
        .filter(|e| e.mode.starts_with("100") || e.mode == "120000")
        .filter(|e| kind(&e.path).is_some() || behind(&text(&e.path)).is_some())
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
    /// For the attributes files that git reads in another way from the work
    /// tree than from the index: an object that it reads from the index as it
    /// does the file.
    as_file: HashMap<String, String>,
}

/// The attributes in `content` as git reads them from a file, written so that
/// it reads the same from the index: it skips a byte order mark, and a NUL
/// ends the line there and not all of it.
fn read_as_file(content: &[u8]) -> Vec<u8> {
    let content = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
    let lines = content.split(|b| *b == b'\n');
    let lines = lines.map(|l| l.split(|b| *b == 0).next().unwrap_or_default());
    lines.collect::<Vec<_>>().join(&b'\n')
}

/// How git answers for one file: read from the index and from the file, and
/// with patterns in their letter case and without it.
type Readings = [[String; 6]; 4];

impl Scratch {
    /// `git` makes a command that runs in the repository at `top`.
    fn new(top: &Path, git: fn(&Path) -> Command) -> Result<Self> {
        let text = |out: Vec<u8>| {
            String::from_utf8_lossy(&out)
                .trim_end_matches(['\n', '\r'])
                .to_string()
        };
        let objects = output(git(top), &["rev-parse", "--git-path", "objects"])?;
        let objects = std::path::absolute(top.join(text(objects)))?;
        // Git before 2.29 knows one format and not the question.
        let format = output(git(top), &["rev-parse", "--show-object-format"]);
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
        Ok(Self {
            dir,
            as_file: HashMap::new(),
        })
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

    /// Reads the files that decide in `sides`. One that git cannot read, it
    /// takes for one without a line.
    fn read(&mut self, sides: &[&Inputs]) -> Result<()> {
        let by_object: BTreeMap<&str, &[u8]> = sides
            .iter()
            .flat_map(|s| s.iter())
            .map(|(path, input)| (input.object.as_str(), path.as_slice()))
            .collect();
        let list = |objects: &mut dyn Iterator<Item = &str>| {
            let lines = objects.flat_map(|o| [o, "\n"]);
            input(lines.collect::<String>().as_bytes())
        };
        let mut git = self.git();
        git.stdin(list(&mut by_object.keys().copied())?);
        let out = output(git, &["cat-file", "--batch-check=%(objecttype)"])?;
        let out = String::from_utf8_lossy(&out);
        if out.lines().count() != by_object.len() {
            bail!("git cat-file did not answer for every file");
        }
        for ((_, path), answer) in by_object.iter().zip(out.lines()) {
            if answer != "blob" {
                let path = text(path);
                bail!(
                    "{path} decides how protected files are checked out, and this clone does not have its content in every state that is compared (a partial clone): fetch it (`git cat-file -p COMMIT:{path}`), or clone without --filter"
                );
            }
        }
        let attributes = by_object
            .iter()
            .filter(|(_, path)| kind(path) == Some(Decides::Attributes))
            .map(|(object, _)| *object);
        let attributes: Vec<&str> = attributes.collect();
        let mut git = self.git();
        git.stdin(list(&mut attributes.iter().copied())?);
        let out = output(git, &["cat-file", "--batch=%(objectsize)"])?;
        let (mut objects, mut contents) = (Vec::new(), Vec::new());
        let mut rest = &out[..];
        for object in attributes {
            // `<size>` LF `<content>` LF
            let content = split_at_byte(rest, b'\n').and_then(|(size, after)| {
                let size: usize = std::str::from_utf8(size).ok()?.parse().ok()?;
                rest = after.get(size + 1..)?;
                Some(&after[..size])
            });
            let content = content.context("git cat-file did not answer for every file")?;
            let read = read_as_file(content);
            if read != content {
                objects.push(object.to_string());
                contents.push(read);
            }
        }
        self.as_file = objects.into_iter().zip(self.store(&contents)?).collect();
        Ok(())
    }

    /// The attributes of `files` as git reads them where `side` is checked
    /// out, one entry for each.
    fn attributes(&self, side: &Inputs, files: &[&[u8]]) -> Result<Vec<Readings>> {
        let index = self.dir.path().join("index");
        let plain = side.iter().filter(|(path, input)| {
            kind(path) == Some(Decides::Attributes) && input.is_plain(path)
        });
        let plain: Vec<(&Name, &str)> = plain.map(|(p, i)| (p, i.object.as_str())).collect();
        let git = |ignore_case: &str| {
            let mut git = self.git();
            git.env("GIT_INDEX_FILE", &index)
                .args(["-c", &format!("core.ignorecase={ignore_case}")]);
            git
        };
        let read = |inputs: &[(&Name, &str)]| -> Result<[Vec<[String; 6]>; 2]> {
            match std::fs::remove_file(&index) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            let mut list = Vec::new();
            for (path, object) in inputs {
                list.extend_from_slice(format!("100644 {object}\t").as_bytes());
                list.extend_from_slice(path);
                list.push(0);
            }
            let mut update = git("false");
            update.stdin(input(&list)?);
            output(update, &["update-index", "-z", "--index-info"])?;
            Ok([
                checkout_attributes(git("false"), &["--cached"], files)?,
                checkout_attributes(git("true"), &["--cached"], files)?,
            ])
        };
        let [exact, folded] = read(&plain)?;
        let of_file = |(path, object): &(&'_ Name, &'_ str)| {
            let object = self.as_file.get(*object).map(String::as_str);
            object.map(|object| ((*path).clone(), object.to_string()))
        };
        let of_files: HashMap<Name, String> = plain.iter().filter_map(of_file).collect();
        let as_files = if of_files.is_empty() {
            None
        } else {
            let other = |(path, object): &(&'_ Name, &'_ str)| {
                of_files.get(*path).cloned().unwrap_or(object.to_string())
            };
            let objects: Vec<String> = plain.iter().map(other).collect();
            let inputs = plain.iter().zip(&objects);
            let inputs: Vec<(&Name, &str)> =
                inputs.map(|((path, _), o)| (*path, o.as_str())).collect();
            Some(read(&inputs)?)
        };
        let all = exact.into_iter().zip(folded).enumerate();
        Ok(all
            .map(|(i, (exact, folded))| match &as_files {
                Some([e, f]) => [exact, folded, e[i].clone(), f[i].clone()],
                None => [exact.clone(), folded.clone(), exact, folded],
            })
            .collect())
    }

    /// The settings in the configuration file with the content `object`, as
    /// `<key>` LF `<value>`: not its comments and how it is written.
    fn settings(&self, object: &str) -> Result<Vec<Name>, String> {
        let args = ["config", "-z", "--list", "--no-includes", "--blob", object];
        // Git reads none of it either.
        names(self.git(), &args).map_err(|_| format!("unreadable {object}"))
    }

    /// The settings in the `.gitmodules` with the content `object` that
    /// decide what is checked out, by the path they are for.
    fn submodules(&self, object: &str) -> Result<HashMap<Name, String>, String> {
        let listed = self.settings(object)?;
        let mut by_name: BTreeMap<&[u8], (Option<&[u8]>, String)> = BTreeMap::new();
        for setting in &listed {
            let (key, value) = split_at_byte(setting, b'\n').unwrap_or((setting, b""));
            let Some(rest) = key.strip_prefix(b"submodule.") else {
                continue;
            };
            let Some(dot) = rest.iter().rposition(|b| *b == b'.') else {
                continue;
            };
            let (name, key) = (&rest[..dot], text(&rest[dot + 1..]));
            if ["path", "url", "branch", "update"].contains(&&*key) {
                let of = by_name.entry(name).or_default();
                if key == "path" {
                    of.0 = Some(value);
                }
                of.1.push_str(&format!("{key}={}\0", value.escape_ascii()));
            }
        }
        let mut out: HashMap<Name, String> = HashMap::new();
        for (path, settings) in by_name.into_values() {
            if let Some(path) = path {
                out.entry(path.to_vec()).or_default().push_str(&settings);
            }
        }
        Ok(out)
    }

    /// All that decides how each of `files` and `modules` is checked out
    /// where the repository is in the state `side`.
    fn describe(
        &self,
        side: &Inputs,
        files: &[&[u8]],
        modules: &[&[u8]],
    ) -> Result<Vec<Treatment>> {
        let of = |kind: Decides| {
            side.iter()
                .filter(move |(path, _)| self::kind(path) == Some(kind))
        };
        let line = |path: &Name, input: &Input| {
            format!("{}={} {}\0", path.escape_ascii(), input.object, input.link)
        };
        // What those that are links lead to. It is not worked out which of
        // them: any change of it counts.
        let behind: String = side
            .iter()
            .filter(|(path, _)| kind(path).is_none())
            .map(|(path, input)| line(path, input))
            .collect();
        let lines = |inputs: Vec<(&Name, &Input)>| {
            let lines = inputs.iter().map(|(path, input)| line(path, input));
            lines.collect::<String>()
        };
        // The attributes files that only some systems take for one of a
        // directory, by that directory.
        let mut by_key: HashMap<String, Vec<(Folded, &Name, &Input)>> = HashMap::new();
        for (path, input) in of(Decides::Attributes) {
            let dir = folded(directory(path));
            let key = dir.key().to_string();
            by_key.entry(key).or_default().push((dir, path, input));
        }
        let respelled = |dir: &[u8]| {
            let folded = folded(dir);
            let found = by_key.get(folded.key()).into_iter().flatten();
            let found = found.filter(|(of, path, input)| {
                of.same(&folded) && !(directory(path) == dir && input.is_plain(path))
            });
            let found: Vec<_> = found.map(|(_, path, input)| (*path, *input)).collect();
            let linked = found.iter().any(|(_, input)| input.link);
            let found = lines(found) + if linked { &behind } else { "" };
            if found.is_empty() {
                found
            } else {
                super::evidence::sha256_hex(found.as_bytes())
            }
        };
        let mut own: HashMap<&[u8], String> = HashMap::new();
        let mut above: HashMap<&[u8], String> = HashMap::new();
        let mut lfs = String::new();
        for (path, input) in of(Decides::Lfs) {
            if !input.is_plain(path) {
                lfs.push_str(&line(path, input));
                lfs.push_str(if input.link { &behind } else { "" });
                continue;
            }
            match self.settings(&input.object) {
                Ok(all) => all
                    .iter()
                    .for_each(|s| lfs.push_str(&format!("{}\0", s.escape_ascii()))),
                Err(why) => lfs.push_str(&why),
            }
        }
        let mut out = Vec::with_capacity(files.len() + modules.len());
        for (path, readings) in files.iter().zip(self.attributes(side, files)?) {
            let dir = directory(path);
            let respelled = above.entry(dir).or_insert_with(|| {
                let mut all = String::new();
                for d in from_top(dir) {
                    all.push_str(own.entry(d).or_insert_with(|| respelled(d)));
                }
                all
            });
            let absent = |v: &str| matches!(v, "unspecified" | "unset");
            let filtered = readings.iter().any(|r| !absent(&r[5]));
            let attributes = if readings.iter().all(|r| *r == readings[0]) {
                readings[0].join("\0")
            } else {
                readings.map(|r| r.join("\0")).join("\0\0")
            };
            let lfs = if filtered { &lfs } else { "" };
            out.push(Treatment {
                text: [&attributes, respelled, lfs].join("\0\0"),
                filtered,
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
        let linked = others.iter().any(|(_, input)| input.link);
        let others = lines(others) + if linked { &behind } else { "" };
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

/// The attributes that the index of the repository at `top` gives each of
/// `files`, in every way that git reads them there. What only this machine is
/// told has no say in them.
pub(crate) fn tracked_attributes(
    top: &Path,
    git: fn(&Path) -> Command,
    files: &[&[u8]],
) -> Result<Vec<Readings>> {
    let staged = entries(git(top), &["ls-files", "-s", "-z", "--full-name"])?;
    let index = inputs_of(&staged, &|_| None);
    let mut scratch = Scratch::new(top, git)?;
    scratch.read(&[&index])?;
    scratch.attributes(&index, files)
}

/// The protected files of the repository at `top` that are checked out in
/// another way than at the commit `base`, although the change need not touch
/// them. `changed` are the paths that it touches; `protected` says of a path,
/// and whether that is a submodule, if it is protected. `behind` knows the
/// files that those which decide are links to.
///
/// Every step is one git command for each state of the repository, however
/// many files there are.
pub fn changes(
    top: &Path,
    base: Option<&str>,
    changed: &[String],
    protected: &dyn Fn(&str, bool) -> bool,
    behind: Behind,
) -> Result<CheckoutChanges> {
    let counts = |path: &str| decides(path).is_some() || behind(path).is_some();
    let head = crate::git::resolve_commit(top, "HEAD").ok();
    let index = crate::git::OpenIndex::new(top)?;
    let deciding = |git_args: &[&str]| -> Result<BTreeSet<Name>> {
        let mut git = hardened_git(top);
        index.use_in(&mut git);
        let all = names(git, git_args)?;
        Ok(all.into_iter().filter(|p| counts(&text(p))).collect())
    };
    let trees = crate::git::IGNORE_SUBMODULE_TREES;
    let differ = |between: &[&str]| {
        let args = ["diff", "--name-only", "-z", "--no-renames", trees];
        deciding(&[&args[..], between, &["--"]].concat())
    };
    // What the work tree has beside the index.
    let mut own = differ(&[])?;
    let new = ["ls-files", "-z", "--full-name", "--others"];
    own.extend(deciding(&[&new[..], &["--exclude-standard"]].concat())?);
    let listed: BTreeSet<Name> = changed
        .iter()
        .map(|path| path.trim_start_matches("./"))
        .filter(|path| counts(path))
        .map(|path| path.as_bytes().to_vec())
        .collect();
    let mut touched = listed.clone();
    let mut compared = None;
    if let Some(base) = base {
        // The work tree may have been put back to what it was at the base,
        // after the files in it were written.
        let mut found = own.clone();
        found.extend(differ(&["--cached", base])?);
        if let Some(head) = &head {
            found.extend(differ(&[base, head])?);
        }
        let shown: HashSet<Cow<str>> = found.iter().map(|path| text(path)).collect();
        if listed.iter().all(|path| shown.contains(&text(path))) {
            compared = Some(base);
            touched.clear();
        }
        drop(shown);
        touched.append(&mut found);
    }
    // The link has another content too.
    let links = touched.iter().filter_map(|path| behind(&text(path)));
    let links: Vec<Name> = links.map(|link| link.as_bytes().to_vec()).collect();
    touched.extend(links);
    let base = compared;
    if touched.is_empty() {
        return Ok(CheckoutChanges::default());
    }

    let staged = entries(hardened_git(top), &["ls-files", "-s", "-z", "--full-name"])?;
    let (mut files, mut modules, mut objects) = (Vec::new(), Vec::new(), Vec::new());
    for e in &staged {
        // Attributes are not about links.
        let module = e.mode == "160000";
        if (module || e.mode.starts_with("100")) && protected(&text(&e.path), module) {
            let list = if module { &mut modules } else { &mut files };
            list.push((e.path.as_slice(), e.object.as_str()));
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
    let files: Vec<&[u8]> = files.iter().map(|(path, _)| *path).collect();
    let modules: Vec<&[u8]> = modules.iter().map(|(path, _)| *path).collect();

    let mut scratch = Scratch::new(top, hardened_git)?;
    let at_commit = |commit: &str| -> Result<Inputs> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", commit];
        Ok(inputs_of(&entries(hardened_git(top), &args)?, behind))
    };
    let index = inputs_of(&staged, behind);
    own.extend(listed.into_iter().filter(|path| !index.contains_key(path)));
    let mut now = vec![in_work_tree(top, &scratch, &index, own)?, index];
    if let Some(head) = &head {
        now.push(at_commit(head)?);
    }
    now.sort();
    now.dedup();
    let before = base.map(at_commit).transpose()?;
    scratch.read(&now.iter().chain(&before).collect::<Vec<_>>())?;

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
        .filter(|path| kind(path) == Some(Decides::Attributes))
        .map(|path| folded(directory(path)).key().to_string())
        .collect();
    let touches = |what: Decides| touched.iter().any(|path| kind(path) == Some(what));
    let (lfs, submodules) = (touches(Decides::Lfs), touches(Decides::Submodules));
    let mut governed: HashMap<&[u8], bool> = HashMap::new();
    let mut may_differ = |i: usize| match files.get(i) {
        Some(path) => {
            let dir = directory(path);
            (lfs && now.iter().any(|side| side[i].filtered))
                || *governed
                    .entry(dir)
                    .or_insert_with(|| from_top(dir).any(|d| below.contains(folded(d).key())))
        }
        None => submodules,
    };

    let mut out = CheckoutChanges {
        files: Vec::new(),
        inputs: touched.iter().map(|path| text(path).into_owned()).collect(),
        compared: base.is_some(),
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
            path: text(path).into_owned(),
            state: format!("sha256:{}", super::evidence::sha256_hex(state.as_bytes())),
        });
    }
    Ok(out)
}

/// The deciding files as they lie in the work tree: those of the index, but
/// for `own`, which differ from it or are not in it.
fn in_work_tree(
    top: &Path,
    scratch: &Scratch,
    index: &Inputs,
    own: BTreeSet<Name>,
) -> Result<Inputs> {
    let mut side = index.clone();
    let (mut paths, mut contents) = (Vec::new(), Vec::new());
    for path in own {
        side.remove(&path);
        let Some(name) = exact_os_string(&path) else {
            bail!("{} is no name on this system", text(&path));
        };
        let full = top.join(name);
        let (content, link) = match std::fs::symlink_metadata(&full) {
            Ok(m) if m.is_file() => {
                let content = std::fs::read(&full)
                    .with_context(|| format!("Failed to read {}", full.display()))?;
                (content, false)
            }
            Ok(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&full)?;
                (target.into_os_string().into_encoded_bytes(), true)
            }
            _ => continue,
        };
        paths.push((path, link));
        contents.push(content);
    }
    for ((path, link), object) in paths.into_iter().zip(scratch.store(&contents)?) {
        side.insert(path, Input { object, link });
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
            ("..", None),
        ] {
            assert_eq!(decides(path), want, "{path:?}");
        }
        let above = |dir: &'static str| from_top(dir.as_bytes()).map(text).collect::<Vec<_>>();
        assert_eq!(above("a/b"), ["", "a", "a/b"]);
        assert_eq!(above(""), [""]);
        for (path, streams, want) in [
            ("a/b.c", true, "a/b.c"),
            ("gol\u{200c}den./x ", false, "golden/x"),
            ("a/../b", false, "a/../b"),
            ("golden::$INDEX_ALLOCATION/x", true, "golden/x"),
            ("Foo::Bar.3pm", false, "Foo::Bar.3pm"),
        ] {
            assert_eq!(as_seen(path, streams), want, "{path:?}");
        }
    }

    #[test]
    fn attributes_are_read_as_from_a_file() {
        for (content, want) in [
            ("a b\n", "a b\n"),
            ("\u{feff}a b\r\nc", "a b\r\nc"),
            ("#\0x\na\0\n\u{feff}b\n", "#\na\n\u{feff}b\n"),
        ] {
            assert_eq!(read_as_file(content.as_bytes()), want.as_bytes());
        }
    }
}
