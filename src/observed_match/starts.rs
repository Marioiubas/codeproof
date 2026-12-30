//! Where a command starts its runners, and what it gives them.
//!
//! This is read from the command itself, and from the shell scripts,
//! Makefiles and scripts of `package.json` that it runs. It is no shell: what
//! is put together when it runs, or a loop leaves the place unknown
//! ([`Start::dir`] is `None`). Functions, sourced scripts and `eval` are
//! followed step by step.

use crate::language::Language;
use crate::listing::{
    Call, directory, in_shell, name_of, script_call, setting, unwrapped, words_of,
};
use crate::run_outcome::{By, tests_of};
use crate::shell::{Chain, Command, Word, commands};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// A runner that a command starts, or a program that can start one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Start {
    /// The directory it starts in, `None` if that cannot be told.
    pub dir: Option<PathBuf>,
    /// It is a runner that is known, and not a program that may start any.
    pub known: bool,
    /// It is none, but its tests are of `dir` all the same.
    pub sure: bool,
    pub by: Option<By>,
    /// The files and directories that it is given, as far as they are there.
    pub given: BTreeSet<PathBuf>,
    /// The directories outside of the project among them.
    pub away: Vec<PathBuf>,
    /// What it is given is put together when it runs.
    pub open: bool,
    /// And what the command says of it names a place outside.
    pub strays: bool,
    /// It can run a file more than once.
    pub repeats: bool,
    /// The directories that a path in its results can start in. Of pytest it
    /// is the `rootdir`: see [`super::rootdir`].
    pub from: Vec<PathBuf>,
    /// A Makefile that was not read whole: it can start any runner.
    pub unread: bool,
    /// It runs all that is there, and that alone.
    pub is_whole: bool,
}

/// How deep commands call each other, and how many texts are read.
const MAX_CALLS: usize = 8;
const MAX_TEXTS: usize = 60;
const MAX_PLACES: usize = 16;
/// The most bodies of one function that are kept.
const MAX_BODIES: usize = 4;
const MAX_FILE: u64 = 512 * 1024;
/// How many directories beside the project are looked at.
pub(super) const MAX_BESIDE: usize = 2000;
/// How many bytes the variables of a Makefile can become. One that doubles
/// another, forty times, is more than any machine has.
const MAX_MADE: usize = 1 << 20;

/// What `command` starts in `root`.
pub(super) fn starts_of(command: &str, root: &Path) -> Vec<Start> {
    let mut walk = Walk {
        root: root.to_path_buf(),
        args: Some(String::new()),
        ..Walk::default()
    };
    walk.text(command, false, Some(root.to_path_buf()), 0);
    walk.starts
}

impl Start {
    pub fn runs(&self, lang: Language) -> bool {
        let by = self.by;
        by.is_some_and(|by| super::outside::languages(by).contains(&lang))
    }

    /// Whether it has tests outside of `root`, as far as that is certain.
    pub fn is_outside(&self, root: &Path) -> bool {
        (self.known || self.sure) && self.leaves(root)
    }

    /// Two of a run that lead to one directory are run twice.
    pub fn give(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            let is_away = self.dir.as_ref().is_some_and(|d| !p.starts_with(d));
            self.repeats |= !self.given.insert(p) && is_away;
        }
    }

    /// Whether it starts outside of `root`, going by what it is given.
    pub fn leaves(&self, root: &Path) -> bool {
        match self.given.is_empty() {
            true => self.dir.as_ref().is_some_and(|d| !d.starts_with(root)),
            // They are sorted: what is in `root` stands together.
            false => {
                let is_away = |g: &PathBuf| !g.starts_with(root);
                self.given.first().is_some_and(is_away) || self.given.last().is_some_and(is_away)
            }
        }
    }
}

#[derive(Default)]
struct Walk {
    root: PathBuf,
    texts: usize,
    starts: Vec<Start>,
    /// The packages of each workspace: their names and directories.
    packages: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    /// The variables that the command sets for all that comes after. With two
    /// values, a variable has both here.
    vars: BTreeMap<String, String>,
    /// Those that have two.
    many: BTreeSet<String>,
    /// The functions of the files and texts that the shell read, each with all
    /// that is said of it: which one holds can depend on a condition.
    functions: BTreeMap<String, Vec<String>>,
    /// What `$@` and `$1` are. `None` in a text with a loop or a function: no
    /// variable is known there.
    args: Option<String>,
    /// The commands of this pipe name a place outside (`find .. | xargs`).
    fed: bool,
    /// Why the place is not known, where it is not: a `cd` to a variable that
    /// can be a place outside, going by what sets it, or a text that was read
    /// and may go to one.
    astray: bool,
    /// Or a file or a text that the shell read, which may have left it there.
    unread: bool,
}

type Dir = Option<PathBuf>;

/// Where a shell can be: its directory if that is known, the one before (`cd
/// -`), and those that `popd` goes back to.
#[derive(Default, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    dir: Dir,
    last: Dir,
    left: Vec<Dir>,
}

/// Programs that run no test, and get or look at something.
const NO_TESTS: &[&str] = &[
    "git", "pip", "pip3", "apt", "apt-get", "apk", "ls", "find", "sed", "awk", "which", "command",
    "env", "trap", "unset", "local", "readonly", "return", "shift", "[[", "diff", "chmod", "chown",
    "ln", "tar", "curl", "wget", "wait", "kill", "umask", "ulimit", "pwd", "false", "dirname",
    "basename", "sort", "wc", "xmllint", "eslint", "ruff", "black", "mypy",
];

/// Programs that run no test when they are to install or build something.
const INSTALLS: &str = "npm npx pnpm yarn bun corepack pip pip3 pipx uv poetry pdm pipenv hatch \
    conda mamba bundle gem cargo go dotnet composer brew apt apt-get rustup swift bazel docker \
    podman helm playwright pre-commit tsc vite next nuxt astro ng webpack";

impl Walk {
    fn unknown(&mut self) {
        self.starts.push(Start::default());
    }

    fn text(&mut self, text: &str, is_bash: bool, here: Dir, depth: usize) {
        self.texts += 1;
        if depth > MAX_CALLS || self.texts > MAX_TEXTS {
            return self.unknown();
        }
        match commands(text, is_bash) {
            Ok((list, lost)) => {
                let (args, from) = (self.args.clone(), self.starts.len());
                let why = (self.astray, self.unread);
                if here.is_some() {
                    (self.astray, self.unread) = (false, false);
                }
                if lost.as_ref().is_some_and(|l| !l.is_plain) {
                    self.args = None;
                }
                self.list(&list, here, depth);
                // `t() { pytest "$@"; }; t ../b`
                let mut words = text.split(|c: char| c.is_whitespace() || "()'\";=".contains(c));
                let is_out = |w: &str| w.contains("..") && self.strays(&self.root, w);
                if (self.args.is_none() || text.contains("[@]")) && words.any(is_out) {
                    let open = self.starts[from..].iter_mut().filter(|s| s.open);
                    open.for_each(|s| s.strays = true);
                }
                self.args = args;
                (self.astray, self.unread) = why;
                if lost.is_some() {
                    self.unknown();
                }
            }
            Err(_) => self.unknown(),
        }
    }

    /// Where a file that this shell reads (`. ./env.sh`) can leave it.
    fn sourced(&mut self, file: Option<&Word>, from: Vec<Place>, depth: usize) -> Vec<Place> {
        // The script of a virtual environment stays.
        if file.is_some_and(|f| name_of(&f.text) == "activate") {
            return from;
        }
        let dir = from.first().and_then(|p| p.dir.clone());
        let is_one = from.iter().all(|p| p.dir == dir);
        let path = dir.filter(|_| is_one).zip(file);
        match path.and_then(|(d, f)| read(&d.join(&f.text))) {
            Some(text) => self.after(&text, from, depth + 1),
            None => vec![Place::default()],
        }
    }

    /// Where a text can leave the shell that reads it. The variables and the
    /// functions that it sets are kept.
    fn after(&mut self, text: &str, from: Vec<Place>, depth: usize) -> Vec<Place> {
        self.texts += 1;
        if depth > MAX_CALLS || self.texts > MAX_TEXTS {
            return vec![Place::default()];
        }
        let text = self.without_functions(text);
        let Ok((list, lost)) = commands(&text, true) else {
            return vec![Place::default()];
        };
        let mut to = self.places(&list, from.clone(), depth);
        // `while …; do cd ..; done`
        if lost.is_some_and(|l| !l.is_plain) && to != from {
            to.push(Place::default());
        }
        to
    }

    /// A text without the functions that it declares, which are noted.
    fn without_functions(&mut self, text: &str) -> String {
        static HEAD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            let head = r"(?m)(?:^|[;{]|&&|\|\||\bthen\b|\belse\b|\bdo\b)[ \t]*(?:function[ \t]+([\w:.-]+)[ \t]*(?:\(\))?|([\w:.-]+)[ \t]*\(\))\s*\{";
            regex::Regex::new(head).expect("a valid pattern")
        });
        let (mut out, mut at) = (String::new(), 0);
        while let Some(c) = HEAD.captures_at(text, at) {
            let (Some(all), Some(name)) = (c.get(0), c.get(1).or(c.get(2))) else {
                break;
            };
            let mut open = 0usize;
            let end = text[all.end()..].char_indices().find(|(_, c)| {
                match c {
                    '{' => open += 1,
                    '}' if open == 0 => return true,
                    '}' => open -= 1,
                    _ => {}
                }
                false
            });
            let Some((len, _)) = end else { break };
            let body = &text[all.end()..all.end() + len];
            let of = self.functions.entry(name.as_str().into()).or_default();
            if of.len() < MAX_BODIES && !of.iter().any(|b| b == body) {
                of.push(body.into());
            }
            // What is before it on the line stays.
            let head = all.as_str().trim_end_matches('{').trim_end();
            let head = head.trim_end_matches("()").trim_end();
            let head = head.strip_suffix(name.as_str()).unwrap_or("");
            out += &text[at..all.start()];
            out += head.trim_end().trim_end_matches("function");
            out += " :";
            at = all.end() + len + 1;
        }
        out + &text[at..]
    }

    /// Where these commands can leave the shell: each `cd` in turn, taken or
    /// not where that is not sure.
    fn places(&mut self, list: &[Chain], mut at: Vec<Place>, depth: usize) -> Vec<Place> {
        for chain in list {
            for (i, pipe) in chain.pipes.iter().enumerate() {
                let mut to = at.clone();
                for command in &pipe.commands {
                    match command {
                        Command::Simple(words) => to = self.step(words, to, depth),
                        Command::Block(b) if b.own_shell => {}
                        Command::Block(b) => to = self.places(&b.list, to, depth),
                    }
                }
                let dir = at.first().and_then(|p| p.dir.as_deref());
                let sure = |p| is_sure(p, dir);
                let is_plain = chain.way.is_none() && !chain.beside && !pipe.or;
                if to == at {
                    continue;
                }
                if !is_plain || pipe.commands.len() > 1 || !chain.pipes[..i].iter().all(sure) {
                    to.extend(at);
                }
                to.sort();
                to.dedup();
                if to.len() > MAX_PLACES {
                    to.truncate(MAX_PLACES);
                    to.push(Place::default());
                }
                at = to;
            }
        }
        at
    }

    /// One command, from each of these places.
    fn step(&mut self, all: &[Word], from: Vec<Place>, depth: usize) -> Vec<Place> {
        let words: Vec<Word> = all.iter().filter(|w| !w.redirects).cloned().collect();
        let sets = words.iter().take_while(|w| setting(w).is_some()).count();
        let own = match &words[sets..] {
            [first, rest @ ..] if first.text == "time" => rest,
            own => own,
        };
        let Some(first) = own.first() else {
            self.set(&words);
            return from;
        };
        // One can be called `cd`. In it, that is the shell's own: `command cd`
        // is read as `cd`.
        if let Some(bodies) = self.functions.remove(&first.text) {
            let args = self.joined(own[1..].iter());
            let args = self.args.replace(args);
            let mut to = Vec::new();
            for body in &bodies {
                to.extend(self.after(body, from.clone(), depth + 1));
            }
            // There may be more.
            if bodies.len() == MAX_BODIES {
                to.push(Place::default());
            }
            to.sort();
            to.dedup();
            self.args = args;
            self.functions.entry(first.text.clone()).or_insert(bodies);
            return to;
        }
        match first.text.as_str() {
            "export" | "local" | "declare" | "typeset" | "readonly" => self.set(own),
            "cd" | "pushd" => {
                let is_option = |w: &&Word| matches!(&*w.text, "--" | "-P" | "-L" | "-e" | "-n");
                let to = own[1..].iter().find(|w| !is_option(w));
                let push = first.text == "pushd";
                let of = from.iter();
                return of.flat_map(|p| self.gone(p, to, push)).collect();
            }
            "popd" => {
                let back = |mut p: Place| {
                    let dir = p.left.pop().flatten();
                    p.last = std::mem::replace(&mut p.dir, dir);
                    p
                };
                return from.into_iter().map(back).collect();
            }
            "." | "source" => return self.sourced(own.get(1), from, depth),
            "eval" => {
                let is_open = |w: &Word| w.expands && w.runs.is_empty();
                let made: Vec<Word> = own[1..].iter().flat_map(|w| self.put_in(w)).collect();
                // A variable with two values is one text or the other.
                let both = |w: &Word| self.many.iter().any(|n| w.text.contains(&**n));
                let of_two = own[1..].iter().any(both);
                let text: Vec<String> = made.iter().map(|w| w.text.clone()).collect();
                let mut to = self.after(&text.join(" "), from.clone(), depth + 1);
                if of_two || made.iter().any(is_open) {
                    let ends: Vec<Place> = from.iter().flat_map(|p| self.named(p, &made)).collect();
                    to.extend(ends.into_iter().filter(|_| of_two));
                    to.push(Place::default());
                }
                return to;
            }
            _ => {}
        }
        from
    }

    /// The directories that the words of a text name.
    fn named(&self, from: &Place, words: &[Word]) -> Vec<Place> {
        let text = words.iter().flat_map(|w| w.text.split_whitespace());
        text.flat_map(|w| self.gone(from, Some(&Word::new(w)), false))
            .filter(|p| p.dir.is_some())
            .collect()
    }

    /// Where `cd to` leads. A variable that the command sets can have another
    /// value by then.
    fn gone(&self, from: &Place, to: Option<&Word>, push: bool) -> Vec<Place> {
        let place = |dir: Dir| {
            let mut left = from.left.clone();
            if push {
                left.push(from.dir.clone());
            }
            let last = from.dir.clone();
            Place { dir, last, left }
        };
        let (Some(to), Some(here)) = (to, from.dir.as_ref()) else {
            // An absolute path leads there from any place.
            let to = to.filter(|w| Path::new(&w.text).is_absolute());
            return vec![place(to.and_then(|w| go(&self.root, w)))];
        };
        if to.text == "-" {
            return vec![place(from.last.clone())];
        }
        // It stays where such a directory is not there.
        if !to.expands {
            return vec![place(go(here, to))];
        }
        let is_here = |w: &Word| matches!(w.text.trim_end_matches('/'), "$PWD" | "${PWD}");
        if is_here(to) {
            return vec![place(Some(here.clone()))];
        }
        // `cd() { builtin cd "$@"; }`: the one argument, as it is written.
        let one = self.args.as_ref().filter(|a| {
            matches!(&*to.text, "$@" | "$1" | "${1}" | "$*")
                && !a.is_empty()
                && !a.contains(|c: char| c.is_whitespace() || "$`".contains(c))
        });
        if let Some(one) = one {
            return self.gone(from, Some(&Word::new(one)), push);
        }
        // `$2` is one of the arguments, and any of them here.
        let is_arg = |i: usize| {
            to.text[i + 1..]
                .trim_start_matches('{')
                .starts_with(|c: char| c.is_ascii_digit())
        };
        let is_two = self.many.iter().any(|n| to.text.contains(&**n))
            || to.text.match_indices('$').any(|(i, _)| is_arg(i));
        let quoted = to.quoted && !is_two;
        let made = self.put_in(&Word {
            quoted,
            ..to.clone()
        });
        let mut out: Vec<Place> = made.iter().map(|w| place(go(here, w))).collect();
        out.push(place(None));
        out
    }

    /// Goes to where a text or a file left the shell.
    fn arrive(&mut self, here: &mut Dir, to: &[Place]) {
        let is_out = |p: &Place| p.dir.as_ref().is_some_and(|d| !d.starts_with(&self.root));
        let first = to.first().and_then(|p| p.dir.clone());
        if first.is_some() && to.iter().all(|p| p.dir == first) {
            *here = first;
        } else {
            (self.astray, self.unread) = (to.iter().any(is_out), true);
            *here = None;
        }
    }

    fn set(&mut self, words: &[Word]) {
        for (name, value) in words.iter().filter_map(setting) {
            let is = self.vars.entry(name.to_string()).or_default();
            if is != value {
                if !is.is_empty() {
                    self.many.insert(name.to_string());
                }
                *is = format!("{is} {value}").trim().to_string();
            }
        }
    }

    /// What the shell makes of a word, as far as the command says: a variable
    /// that it sets or gives a default, and the files of a pattern that stays
    /// below. The word itself where nothing is known.
    fn put_in(&self, w: &Word) -> Vec<Word> {
        self.made_of(w).unwrap_or_else(|| vec![w.clone()])
    }

    fn made_of(&self, w: &Word) -> Option<Vec<Word>> {
        static VAR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            let var = r"\$(?:(\w+|[@*])|\{(\w+|[@*])(?::?([-=+])([^${}]*))?\})";
            regex::Regex::new(var).expect("a valid pattern")
        });
        let args = self.args.as_ref().filter(|_| w.expands)?;
        if let [run] = &w.runs[..] {
            let words = words_of(run);
            let text = |i: usize| words.get(i).map(|w| w.text.as_str());
            let n = match (text(0)?, text(1)) {
                ("wildcard", _) => 1,
                ("git", Some("ls-files")) => 2,
                _ => return None,
            };
            let leaves = |w: &Word| {
                w.expands || w.text.starts_with(['-', '/', '~', ':']) || w.text.contains("..")
            };
            let stays = w.text == format!("$({run})") && !words[n..].iter().any(leaves);
            return stays.then(|| words[n..].to_vec());
        }
        let mut left = 1 << 12;
        let mut text = w.text.clone();
        for _ in 0..4 {
            let made = VAR.replace_all(&text, |c: &regex::Captures<'_>| {
                let part = |i: usize| c.get(i).map(|p| p.as_str());
                let name = part(1).or(part(2)).unwrap_or_default();
                let is_arg = !name.contains(|c: char| c.is_alphabetic() || c == '_');
                let set = match is_arg {
                    true => Some(args).filter(|a| !a.is_empty()),
                    false => self.vars.get(name),
                };
                let set = set.filter(|_| part(3) != Some("+")).map(String::as_str);
                let set = set.or(part(4)).or(is_arg.then_some(""));
                let set = set.filter(|v| v.len() <= left).unwrap_or(&c[0]);
                left -= set.len().min(left);
                set.to_string()
            });
            text = made.into_owned();
        }
        let is_one = w.quoted && !w.text.contains('@');
        (text != w.text).then(|| match is_one {
            true => words_of(&format!("\"{text}\"")),
            false => words_of(&text),
        })
    }

    fn joined<'a>(&self, words: impl Iterator<Item = &'a Word>) -> String {
        let made: Vec<String> = words.flat_map(|w| self.put_in(w)).map(|w| w.text).collect();
        made.join(" ")
    }

    /// Whether what a runner in `dir` is given leads out of the project.
    fn strays(&self, dir: &Path, given: &str) -> bool {
        let found = files_or_dirs(dir, given);
        let is_there = !found.is_empty();
        found.iter().any(|f| !f.starts_with(&self.root))
            || !is_there && (given.contains("..") || Path::new(given).is_absolute())
    }

    /// The directory after these commands.
    fn list(&mut self, list: &[Chain], mut here: Dir, depth: usize) -> Dir {
        for chain in list {
            let start = here.clone();
            // `[ -d ../b ] && cd ../b; pytest`: it is there or not.
            let mut by_chance = chain.way.is_some() || chain.beside;
            for (i, pipe) in chain.pipes.iter().enumerate() {
                let before = here.clone();
                let fed = pipe.commands.iter().any(|c| match c {
                    Command::Simple(words) => {
                        let mut made = words.iter().flat_map(|w| self.put_in(w));
                        made.any(|w| w.text.contains(".."))
                    }
                    Command::Block(_) => false,
                });
                for command in &pipe.commands {
                    self.fed = fed;
                    match command {
                        Command::Simple(words) => self.simple(words, &mut here, depth),
                        Command::Block(block) => {
                            let after = self.list(&block.list, here.clone(), depth);
                            if !block.own_shell {
                                here = after;
                            }
                        }
                    }
                }
                if here != before {
                    by_chance |= pipe.or || pipe.commands.len() > 1;
                    let sure = |p| is_sure(p, start.as_deref());
                    by_chance |= !chain.pipes[..i].iter().all(sure);
                }
            }
            if by_chance && here != start {
                here = None;
            }
        }
        here
    }

    fn simple(&mut self, all: &[Word], here: &mut Dir, depth: usize) {
        let words: Vec<Word> = all.iter().filter(|w| !w.redirects).cloned().collect();
        let sets = words.iter().take_while(|w| setting(w).is_some()).count();
        let own = &words[sets..];
        match own.first().map(|w| w.text.as_str()) {
            None => return self.set(&words),
            // `set -- tests ../b`
            Some("set") if own.iter().any(|w| w.text == "--") => return self.args = None,
            Some(name @ ("cd" | "pushd")) if !self.functions.contains_key(name) => {
                let to = own.iter().skip(1);
                let to = to.clone().find(|w| !matches!(&*w.text, "--" | "-P" | "-L"));
                let there = to.zip(here.as_ref()).and_then(|(to, h)| go(h, to));
                if let (None, Some(to), Some(h)) = (&there, to, here.clone()) {
                    let from = Place {
                        dir: Some(h),
                        ..Place::default()
                    };
                    let is_out = |d: &PathBuf| !d.starts_with(&self.root);
                    let to = self.gone(&from, Some(to), false);
                    self.astray = to.iter().any(|p| p.dir.as_ref().is_some_and(is_out));
                    self.unread = false;
                }
                *here = there;
                return;
            }
            // A function of that name.
            Some("cd" | "pushd") => {
                if here.is_some() {
                    let from = Place {
                        dir: here.clone(),
                        ..Place::default()
                    };
                    let args = self.args.clone();
                    self.args.get_or_insert_default();
                    let to = self.step(own, vec![from], depth);
                    self.args = args;
                    self.arrive(here, &to);
                }
                return;
            }
            Some("popd") => {
                *here = None;
                return;
            }
            Some("export") => return self.set(own),
            _ => {}
        }
        let bare = &mut unwrapped(&words).to_vec()[..];
        if bare.is_empty() {
            // `python3 -c '…'` can start any.
            let is_code = words.iter().any(|w| w.text == "-c");
            if is_code {
                self.other(here.clone());
            }
            return;
        }
        let mut at = here.clone();
        if let Some((to, rest)) = selected(&words[..], words.len() - bare.len()) {
            let before = directory(&words[..to.at]).map(str::to_string);
            for dir in [before, to.dir.clone()].into_iter().flatten() {
                at = at.and_then(|h| go(&h, &Word::new(&dir)));
            }
            if !to.names.is_empty() {
                return self.select(&to, &rest, &at, depth);
            }
            at = None;
        } else if let Some(dir) = directory(&words[..words.len() - bare.len()]) {
            at = at.and_then(|h| go(&h, &Word::new(dir)));
        }
        // `$PYTHON -m pytest`
        if bare[0].expands && bare.get(1).is_some_and(|w| w.text == "-m") {
            bare[0] = Word::new("python3");
        } else if bare[0].expands {
            return self.unknown();
        }
        // `go -C ../b test`
        if name_of(&bare[0].text) == "go" && bare.len() > 1 && bare[1].text.starts_with("-C") {
            let len = if bare[1].text == "-C" { 2 } else { 1 };
            let to = (len + 2).min(bare.len());
            bare[1..to].rotate_left(len.min(to - 1));
        }
        let sets = &words[..words.len() - bare.len()];
        if tests_of(bare).is_none() {
            self.set(sets);
        }
        let first = &bare[0];
        let name = name_of(&first.text);
        // Nothing is known of where it was, and why stays.
        let is_known = self.functions.contains_key(&first.text);
        if matches!(name, "." | "source" | "eval") || is_known {
            if let Some(bodies) = self.functions.remove(&first.text) {
                // It can start the tests as well.
                let args = self.joined(bare[1..].iter());
                let args = self.args.replace(args);
                for body in &bodies {
                    self.text(body, true, at.clone(), depth + 1);
                }
                self.args = args;
                self.functions.entry(first.text.clone()).or_insert(bodies);
            }
            if at.is_some() {
                let from = Place {
                    dir: at,
                    ..Place::default()
                };
                // What is set in there is followed.
                let args = self.args.clone();
                self.args.get_or_insert_default();
                let to = self.step(bare, vec![from], depth);
                self.args = args;
                self.arrive(here, &to);
            }
            return;
        }
        if let Some((script, _)) = in_shell(bare) {
            return match script {
                Some(script) => {
                    let args = bare[1..].iter().filter(|w| !w.text.starts_with('-'));
                    let args = self.args.replace(self.joined(args.skip(1)));
                    self.text(&script, name == "bash", at, depth + 1);
                    self.args = args;
                }
                None => {
                    let file = bare[1..].iter().find(|w| !w.text.starts_with(['-', '+']));
                    match file {
                        Some(file) => self.script(file, bare, at, depth),
                        None => self.other(at),
                    }
                }
            };
        }
        if matches!(name, "make" | "gmake") {
            return self.make(&bare[1..], at, depth);
        }
        if let Some(Call::One { name, dir, more }) = script_call(bare) {
            if let Some(dir) = dir {
                at = at.and_then(|h| go(&h, &Word::new(&dir)));
            }
            if self.package((&name, &more), &at, depth) {
                return;
            }
            if tests_of(bare).is_none() {
                return self.other(at);
            }
        }
        // A script of the project is read, whatever it is called and given.
        let script = at.as_ref().filter(|_| first.text.contains('/'));
        let script = script.filter(|_| !is_installed(&first.text));
        let script = script.is_some_and(|d| shell_script(&d.join(&first.text)).is_some());
        let asks = |w: &Word| matches!(&*w.text, "--version" | "--help");
        if !script && bare[1..].iter().any(asks) {
            return;
        }
        if let Some(by) = tests_of(bare) {
            let var = |name: &str| {
                let own = sets.iter().filter_map(setting).rfind(|(n, _)| *n == name);
                let set = self.vars.get(name).map(String::as_str);
                own.map(|(_, value)| value).or(set).unwrap_or_default()
            };
            let of = bare[1..].iter().flat_map(|w| self.put_in(w));
            let words: Vec<Word> = bare[..1].iter().cloned().chain(of).collect();
            let dir = at.as_ref().unwrap_or(&self.root);
            let strays = !dir.starts_with(&self.root)
                || at.is_none() && self.astray
                || at.is_none() && !self.unread && bare.iter().any(|w| w.expands)
                || words[1..].iter().any(|w| self.strays(dir, &w.text));
            let start = at.clone().and_then(|dir| match by {
                By::Pytest => super::rootdir::start(&dir, &words[1..], var("PYTEST_ADDOPTS")),
                By::Unittest => of_unittest(&dir, &words),
                _ => given(by, &words, dir),
            });
            let known = start.is_some();
            let there = Start {
                dir: at.clone(),
                ..Start::default()
            };
            return self.starts.push(Start {
                known,
                open: !known && (at.is_some() || strays),
                strays: !known && strays,
                by: Some(by),
                is_whole: is_whole(by, &words),
                ..start.unwrap_or(there)
            });
        }
        let is_own = first.text.contains('/') && !is_plain_program(&first.text);
        if script {
            self.script(first, bare, at.clone(), depth);
        }
        // A program that is not known names one that is: `docker compose run b
        // pytest` runs it in some place, and `poetry add pytest` does not.
        let is_quiet = crate::listing::QUIET.contains(&name) || NO_TESTS.contains(&name);
        let is_quiet = is_quiet && !is_own;
        let of = |i: &usize| {
            tests_of(&bare[*i..]).is_some_and(|by| !super::outside::languages(by).is_empty())
        };
        let runner = (1..bare.len()).find(of);
        if let Some(i) = runner.filter(|_| matches!(name, "xargs" | "find")) {
            let strays = self.fed || at.as_ref().is_none_or(|d| !d.starts_with(&self.root));
            return self.starts.push(Start {
                dir: at,
                by: tests_of(&bare[i..]),
                open: true,
                strays,
                ..Start::default()
            });
        }
        if let Some(i) = runner.filter(|_| !is_quiet) {
            let from = self.starts.len();
            self.simple(&bare[i..], &mut at, depth);
            for s in &mut self.starts[from..] {
                s.known &= !s.given.is_empty() && s.leaves(&self.root);
            }
            return;
        }
        // `find .. -name b -exec sh -c '…' {} \;`
        if name == "find" && bare.iter().any(|w| w.text.starts_with("-exec")) {
            return self.unknown();
        }
        // A program that is known can install something, and run nothing.
        let next = bare.get(1).map_or("", |w| w.text.as_str());
        let installs = matches!(next, "install" | "ci" | "i" | "add" | "sync" | "build")
            && INSTALLS.split(' ').any(|known| known == name)
            && !is_own;
        if !(is_quiet || script || installs) {
            self.other(at);
        }
    }

    /// Something that may start a runner where it is.
    fn other(&mut self, dir: Dir) {
        self.starts.push(Start {
            dir,
            ..Start::default()
        });
    }

    /// What is run in the packages of a workspace that npm, pnpm or Yarn is
    /// told to go to. One that cannot be told can be any.
    fn select(&mut self, to: &Selected, rest: &[Word], here: &Dir, depth: usize) {
        for name in &to.names {
            let Some(dir) = here.as_ref().and_then(|h| self.member(h, name, to.by)) else {
                self.unknown();
                continue;
            };
            let before = self.starts.len();
            self.simple(rest, &mut Some(dir.clone()), depth);
            for s in &mut self.starts[before..] {
                if !s.known {
                    s.dir.get_or_insert_with(|| dir.clone());
                    s.sure = true;
                }
            }
        }
    }

    /// The directory of the one package that `name` can be: its name, or its
    /// directory.
    fn member(&mut self, here: &Path, name: &str, by: Manager) -> Dir {
        let is_plain = |c: char| c.is_alphanumeric() || "@/._-".contains(c);
        if name.is_empty() || name.contains("...") || !name.chars().all(is_plain) {
            return None;
        }
        let is_top = |d: &&Path| {
            let package =
                || read(&d.join("package.json")).is_some_and(|t| t.contains("\"workspaces\""));
            d.join("pnpm-workspace.yaml").is_file() || package()
        };
        let top = here.ancestors().find(is_top)?.to_path_buf();
        let is_path = match by {
            Manager::Npm => true,
            Manager::Pnpm => name.starts_with('.'),
            Manager::Yarn => false,
        };
        let by_path = [here, &top]
            .into_iter()
            .filter(|_| is_path)
            .filter_map(|from| {
                let dir = go(from, &Word::new(name))?;
                dir.join("package.json").is_file().then_some(dir)
            });
        let mut found: BTreeSet<PathBuf> = by_path.collect();
        let all = self
            .packages
            .entry(top)
            .or_insert_with_key(|top| packages_of(top));
        let named = |is: &dyn Fn(&str) -> bool| {
            let of = all.iter().filter(|(n, _)| is(n));
            of.map(|(_, dir)| dir.clone()).collect::<Vec<_>>()
        };
        found.extend(named(&|n| n == name));
        // pnpm finds `@shop/web` as `web`, too.
        if found.is_empty() && by == Manager::Pnpm && !name.contains('/') {
            let end = format!("/{name}");
            found.extend(named(&|n| n.starts_with('@') && n.ends_with(&end)));
        }
        let mut found = found.into_iter();
        found.next().filter(|_| found.next().is_none())
    }

    /// A script that a shell runs, which is given what stands behind it in `all`.
    fn script(&mut self, file: &Word, all: &[Word], here: Dir, depth: usize) {
        let path = here.as_ref().map(|h| h.join(&file.text));
        let Some(text) = path.as_deref().and_then(shell_script) else {
            return self.other(here);
        };
        // `cd "$(dirname "$0")/.."` goes to a place that is known.
        let own = path.as_ref().and_then(|p| p.parent());
        let own = own.map_or(String::new(), |d| d.to_string_lossy().into_owned());
        let mut text = text;
        for itself in [
            "$(dirname \"$0\")",
            "$(dirname $0)",
            "$(dirname -- \"$0\")",
            "$(dirname \"${BASH_SOURCE[0]}\")",
            "$(dirname -- \"${BASH_SOURCE[0]}\")",
            "${0%/*}",
        ] {
            text = text.replace(itself, &own);
        }
        let args = self.joined(all.iter().skip_while(|w| *w != file).skip(1));
        let before = self.args.replace(args);
        self.text(&text, true, here, depth + 1);
        self.args = before;
    }

    /// Whether the package of `here` has the script `name`, which is followed.
    /// npm and Yarn run `pretest` and `posttest` with it.
    fn package(&mut self, (name, more): (&str, &str), here: &Dir, depth: usize) -> bool {
        let Some(here) = here else { return false };
        let is_there = |d: &&Path| d.join("package.json").is_file();
        let Some(dir) = here.ancestors().find(is_there) else {
            return false;
        };
        let text = read(&dir.join("package.json"));
        let package: Option<serde_json::Value> = text.and_then(|t| serde_json::from_str(&t).ok());
        let script = |name: &str| package.as_ref()?.get("scripts")?.get(name)?.as_str();
        let Some(own) = script(name) else {
            return false;
        };
        let (before, after) = (
            script(&format!("pre{name}")),
            script(&format!("post{name}")),
        );
        let own = format!("{own}{more}");
        for text in [before, Some(own.as_str()), after].into_iter().flatten() {
            self.text(text, false, Some(dir.to_path_buf()), depth + 1);
        }
        true
    }

    /// The recipes of what `make` is to make.
    fn make(&mut self, words: &[Word], here: Dir, depth: usize) {
        /// Those that change nothing of what is run where, and those with a
        /// directory or a file.
        static OPTIONS: std::sync::LazyLock<[regex::Regex; 2]> = std::sync::LazyLock::new(|| {
            let long = "silent|quiet|keep-going|always-make|trace|jobs|(no-)?print-directory";
            [
                format!(r"^(-[skBiwrRS]*(j\d*|O\w*)?|--({long}|output-sync)(=.*)?|\d+)$"),
                "^(?:-[skBiwrRS]*|--)(C|directory|f|file|makefile)=?(.*)$".to_string(),
            ]
            .map(|p| regex::Regex::new(&p).expect("a valid pattern"))
        });
        let (mut here, mut files, mut goals) = (here, Vec::new(), Vec::new());
        let (mut vars, mut is_known) = (BTreeMap::new(), true);
        let mut words = words.iter();
        while let Some(w) = words.next() {
            if OPTIONS[0].is_match(&w.text) {
                continue;
            }
            if let Some(c) = OPTIONS[1].captures(&w.text) {
                let mut value = w.clone();
                match &c[2] {
                    "" => value = words.next().cloned().unwrap_or_default(),
                    rest => value.text = rest.to_string(),
                }
                match c[1].starts_with('f') || &c[1] == "makefile" {
                    true => files.push(value.text),
                    false => here = here.and_then(|h| go(&h, &value)),
                }
            } else if let Some((name, value)) = setting(w) {
                vars.insert(name.to_string(), value.to_string());
            } else if w.text.starts_with('-') {
                is_known = false;
            } else {
                goals.push(w.text.clone());
            }
        }
        self.texts += 1;
        let Some(dir) = here.filter(|_| self.texts <= MAX_TEXTS) else {
            return self.unknown();
        };
        let names = ["GNUmakefile", "makefile", "Makefile"];
        let texts: Option<Vec<String>> = match files.is_empty() {
            true => names
                .iter()
                .find_map(|n| read(&dir.join(n)))
                .map(|t| vec![t]),
            false => files.iter().map(|f| read(&dir.join(f))).collect(),
        };
        vars.insert("CURDIR".to_string(), dir.to_string_lossy().into_owned());
        let made = texts.map(|t| Makefile::read(&dir, &t, vars, &self.vars));
        let recipes = made.as_ref().and_then(|m| m.recipes(&goals));
        let is_over = made.as_ref().is_some_and(|m| m.left.get() == 0);
        let unread = is_over || !is_known || made.as_ref().is_some_and(|m| m.unread.get());
        self.starts.extend(unread.then(|| Start {
            unread,
            ..Start::default()
        }));
        if is_over {
            return;
        }
        let Some(recipes) = recipes else {
            return self.other(Some(dir));
        };
        let before = self.vars.clone();
        self.vars
            .extend(made.map(|m| m.exported).unwrap_or_default());
        // A shell of its own.
        let args = self.args.replace(String::new());
        for line in recipes {
            self.text(&line, false, Some(dir.clone()), depth + 1);
        }
        (self.vars, self.args) = (before, args);
    }
}

/// A runner in `dir`, and which of its words are files or directories. `None`
/// where a word could be any.
fn given(by: By, words: &[Word], mut dir: PathBuf) -> Option<Start> {
    /// What stands behind these is no test.
    const VALUES: &str = " -c -k -m -o -p -t -n -r -I -e -W -X -u -g --config --import --require \
        --loader --reporter --test-reporter --test-reporter-destination --outputFile --out \
        --format --package --testNamePattern --test-name-pattern --grep --pattern --timeout \
        --workers --maxWorkers --project ";
    // Of those of packages, the other words are names of packages and tasks.
    let (moves, by_package): (&[&str], bool) = match by {
        By::Go => (&["-C"], true),
        By::Cargo | By::Nextest => (&["-C", "--manifest-path"], true),
        By::Surefire => (&["-f", "--file"], true),
        By::Gradle => (&["-p", "--project-dir"], true),
        _ => (&["--root", "--rootDir", "--dir", "--cwd"], false),
    };
    let mut given = Vec::new();
    let is_file = [".py", ".rb"].iter().any(|e| words[0].text.ends_with(e));
    let mut i = usize::from(!is_file);
    while i < words.len() && !(by_package && words[i].text == "--") {
        let w = &words[i];
        i += 1;
        let (flag, value) = match w.text.split_once('=') {
            Some((flag, value)) => (flag, Some(Word::new(value))),
            None => (w.text.as_str(), None),
        };
        if moves.contains(&flag) {
            i += usize::from(value.is_none());
            let to = value.or_else(|| words.get(i - 1).cloned())?;
            // A manifest is in the directory that is meant.
            dir = match go(&dir, &to) {
                None if !to.expands => {
                    let file = crate::paths::canonicalize(dir.join(&to.text)).ok()?;
                    file.parent().filter(|_| by_package)?.to_path_buf()
                }
                to => to?,
            };
        } else if by_package || VALUES.contains(&format!(" {flag} ")) {
            i += usize::from(value.is_none() && !by_package);
        } else if w.expands && !w.text.starts_with('-') {
            return None;
        } else if !w.text.starts_with('-') {
            given.extend(files_or_dirs(&dir, &w.text));
        }
    }
    let mut start = Start {
        from: vec![dir.clone()],
        dir: Some(dir),
        ..Start::default()
    };
    start.give(given);
    Some(start)
}

/// unittest, or what takes its options: the names of its modules start in the
/// directory that it looks from (`-t`, or else `-s`), and without one where it
/// is started.
fn of_unittest(dir: &Path, words: &[Word]) -> Option<Start> {
    let is_file = words[0].text.ends_with(".py");
    let mut plain: Vec<&Word> = Vec::new();
    let (mut from, mut top) = (None, None);
    let mut left = words[usize::from(!is_file)..].iter();
    while let Some(w) = left.next() {
        let long = w.text.split_once('=').filter(|(f, _)| f.starts_with("--"));
        let (flag, value) = long.map_or((w.text.as_str(), None), |(f, v)| (f, Some(v)));
        let short = |f: &str| flag.strip_prefix(f).filter(|v| !v.is_empty());
        let value = value.or(short("-s")).or(short("-t")).map(Word::new);
        let mut value = || value.clone().or_else(|| left.next().cloned());
        match flag {
            "-k" | "-p" | "--pattern" | "--settings" | "--tag" => drop(value()),
            f if f == "--start-directory" || f.starts_with("-s") => from = Some(value()?),
            f if f == "--top-level-directory" || f.starts_with("-t") => top = Some(value()?),
            f if f.starts_with('-') => {}
            _ if w.expands => return None,
            _ => plain.push(w),
        }
    }
    let mut start = Start {
        dir: Some(dir.to_path_buf()),
        from: vec![dir.to_path_buf()],
        ..Start::default()
    };
    // `discover start pattern top`
    if words.get(1).is_some_and(|w| w.text == "discover") || from.is_some() {
        let from = from.as_ref().or(plain.get(1).copied());
        // The start can be the name of a package.
        let from = from.filter(|w| w.expands || dir.join(&w.text).exists());
        let from = from.map_or(Some(dir.into()), |w| go(dir, w))?;
        let top = top.as_ref().or(plain.get(3).copied());
        start.from = vec![top.map_or(Some(from.clone()), |w| go(dir, w))?];
        start.give(vec![from]);
        return Some(start);
    }
    for w in plain {
        start.give(files_or_dirs(dir, &w.text));
        start.give(module(dir, &w.text).into_iter().collect());
    }
    Some(start)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Manager {
    Npm,
    Pnpm,
    Yarn,
}

/// The packages of a workspace that a command names: `npm test -w web`, `pnpm
/// --filter web test`, `yarn workspace web test`.
struct Selected {
    by: Manager,
    /// Where it stands among the words.
    at: usize,
    /// The directory that it is sent to before.
    dir: Option<String>,
    /// None if they are all, or those that are not named.
    names: Vec<String>,
}

/// These, and the command as it is run in each. The words before `end` stand
/// before what is run. `None` if it says nothing of packages.
fn selected(words: &[Word], end: usize) -> Option<(Selected, Vec<Word>)> {
    let manager = |w: &Word| match name_of(&w.text) {
        "npm" | "npx" => Some(Manager::Npm),
        "pnpm" | "pnpx" => Some(Manager::Pnpm),
        "yarn" => Some(Manager::Yarn),
        _ => None,
    };
    let at = words
        .iter()
        .take(end + 1)
        .position(|w| manager(w).is_some())?;
    let by = manager(&words[at])?;
    let mut to = Selected {
        by,
        at,
        dir: None,
        names: Vec::new(),
    };
    let mut rest = vec![words[at].clone()];
    let mut several = false;
    let mut left = words[at + 1..].iter();
    while let Some(w) = left.next() {
        let (flag, value) = match w.text.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => (flag, Some(value.to_string())),
            _ => (w.text.as_str(), None),
        };
        let mut value = || match w.expands {
            true => Some(String::new()),
            false => value.clone().or_else(|| {
                let next = left.next()?;
                // One that is put together is no name.
                Some(if next.expands {
                    String::new()
                } else {
                    next.text.clone()
                })
            }),
        };
        match (by, flag) {
            (Manager::Npm, "-w" | "--workspace")
            | (Manager::Pnpm, "-F" | "--filter")
            | (Manager::Yarn, "workspace") => to.names.push(value()?),
            (Manager::Npm, "--prefix" | "-C") | (Manager::Pnpm, "-C" | "--dir") => {
                to.dir = Some(value()?);
            }
            (Manager::Yarn, "--cwd") => to.dir = Some(value()?),
            (Manager::Npm, "-ws" | "--workspaces")
            | (Manager::Pnpm, "-r" | "--recursive" | "recursive" | "-w" | "--workspace-root")
            | (Manager::Yarn, "workspaces") => several = true,
            (_, "--") => {
                rest.push(w.clone());
                break;
            }
            // pnpm and Yarn hand on what stands behind the name.
            _ => {
                rest.push(w.clone());
                let is_name = !flag.starts_with('-') && !matches!(flag, "run" | "exec" | "x");
                if is_name && (by != Manager::Npm || name_of(&words[at].text) == "npx") {
                    break;
                }
            }
        }
    }
    rest.extend(left.cloned());
    (several || !to.names.is_empty()).then_some((to, rest))
}

/// The packages below `top` that have a name, and where they are.
fn packages_of(top: &Path) -> Vec<(String, PathBuf)> {
    const MAX_DEPTH: usize = 5;
    let mut out = Vec::new();
    let mut open = vec![(top.to_path_buf(), 0)];
    let mut left = MAX_BESIDE;
    while let Some((dir, depth)) = open.pop() {
        let package = read(&dir.join("package.json"));
        let package = package.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if let Some(name) = package.as_ref().and_then(|p| p.get("name")?.as_str()) {
            out.push((name.to_string(), dir.clone()));
        }
        if depth == MAX_DEPTH {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let skipped = name.starts_with('.') || matches!(&*name, "node_modules" | "target");
            if left > 0 && !skipped && e.file_type().is_ok_and(|t| t.is_dir()) {
                left -= 1;
                open.push((e.path(), depth + 1));
            }
        }
    }
    out
}

/// Whether a runner of packages is told nothing of which: `cargo test`, `go
/// test ./...`.
fn is_whole(by: By, words: &[Word]) -> bool {
    let of = words.iter().skip(1).take_while(|w| w.text != "--");
    match by {
        By::Go => {
            const VALUE: &[&str] = &[
                "-run",
                "-skip",
                "-bench",
                "-fuzz",
                "-fuzztime",
                "-timeout",
                "-count",
                "-tags",
                "-p",
                "-cpu",
                "-parallel",
                "-coverprofile",
                "-C",
            ];
            let mut before = "";
            of.skip(1).all(|w| {
                let value = VALUE
                    .contains(&std::mem::replace(&mut before, &w.text).trim_start_matches("--"));
                value || w.text.starts_with('-') || matches!(w.text.as_str(), "." | "./...")
            })
        }
        By::Cargo | By::Nextest => of.into_iter().all(|w| {
            let flag = w.text.split('=').next().unwrap_or_default();
            let named = ["-p", "--package", "--workspace", "--all"];
            !w.expands && !named.contains(&flag) && !flag.starts_with("-p")
        }),
        _ => false,
    }
}

/// `cd` and what always goes on: what stands before a `cd` says nothing of
/// whether it is reached.
fn is_sure(pipe: &crate::shell::Pipe, here: Option<&Path>) -> bool {
    pipe.commands.iter().all(|c| match c {
        Command::Simple(words) => {
            // `[ -d ../b ]`
            if let [test, d, dir, ..] = &words[..]
                && matches!(test.text.as_str(), "[" | "[[" | "test")
                && matches!(d.text.as_str(), "-d" | "-e")
                && words.len() == if test.text == "test" { 3 } else { 4 }
            {
                return here.is_some_and(|h| go(h, dir).is_some());
            }
            let first = words.first().map_or("", |w| w.text.as_str());
            first == "cd" || !matches!(first, "[" | "[[" | "test" | "grep" | "command" | "which")
        }
        Command::Block(_) => false,
    })
}

/// A program that is installed: `/usr/bin/tool`, `.venv/bin/tool`.
fn is_plain_program(word: &str) -> bool {
    is_installed(word) || word.contains("/bin/")
}

/// One that is no script of a project, whatever it is written in.
fn is_installed(word: &str) -> bool {
    word.starts_with("/usr/") || word.starts_with("/bin/") || word.contains("node_modules/")
}

/// The text of a file that a shell runs. A launcher that pip writes for a long
/// path is Python behind its first two lines.
fn shell_script(path: &Path) -> Option<String> {
    let text = read(path)?;
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let is_shell = match first.strip_prefix("#!") {
        // `#!/bin/bash -eu`, `#!/usr/bin/env -S bash -e`
        Some(program) => program
            .split(['/', ' '])
            .any(|w| matches!(w.trim(), "sh" | "bash" | "dash" | "zsh" | "ash" | "ksh")),
        None => path
            .extension()
            .is_some_and(|e| e.to_string_lossy().ends_with("sh")),
    };
    let is_python = lines.next().is_some_and(|l| l.starts_with("'''exec'"));
    (is_shell && !is_python).then_some(text)
}

pub(super) fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// The directory that `cd to` leads to.
pub(super) fn go(here: &Path, to: &Word) -> Dir {
    if to.expands || to.text.is_empty() || to.text.starts_with('-') {
        return None;
    }
    if to.text.contains(['$', '~', '*', '?', '`']) {
        return None;
    }
    let dir = crate::paths::canonicalize(here.join(&to.text)).ok()?;
    dir.is_dir().then_some(dir)
}

/// What a word names below `dir`: a file, a directory, or all that a pattern
/// of the shell finds.
pub(super) fn files_or_dirs(dir: &Path, word: &str) -> Vec<PathBuf> {
    let word = word.split("::").next().unwrap_or(word);
    let real = |p: PathBuf| crate::paths::canonicalize(p).ok();
    if word.is_empty() {
        return Vec::new();
    }
    if let Some(found) = real(dir.join(word)) {
        return vec![found];
    }
    if !word.contains(['*', '?', '[', '{']) {
        // `tests:12` of RSpec has a line behind it.
        let file = word
            .rsplit_once(':')
            .filter(|(_, n)| n.parse::<usize>().is_ok());
        return file
            .and_then(|(f, _)| real(dir.join(f)))
            .into_iter()
            .collect();
    }
    let found = found_by(dir, word).into_iter();
    found.filter_map(|f| real(dir.join(f))).collect()
}

/// What a pattern of the shell finds, as it is written: from `dir`.
fn found_by(dir: &Path, word: &str) -> Vec<String> {
    let mut found = vec![dir.to_path_buf()];
    let mut left = MAX_BESIDE;
    for part in Path::new(word).components() {
        let name = part.as_os_str().to_string_lossy();
        // A runner that reads `**` itself is given all that is below.
        if name == "**" {
            break;
        }
        if !name.contains(['*', '?', '[', '{']) {
            found = found.iter().map(|d| d.join(part)).collect();
            continue;
        }
        let Ok(is) = globset::Glob::new(&name).map(|g| g.compile_matcher()) else {
            return Vec::new();
        };
        let below = found
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten());
        let below = below.take(left).filter(|e| is.is_match(e.file_name()));
        found = below.map(|e| e.path()).collect();
        left = left.saturating_sub(found.len());
    }
    let found = found.iter().filter(|f| f.exists());
    let found = found.map(|f| f.strip_prefix(dir).unwrap_or(f).to_string_lossy());
    found.map(|f| f.replace('\\', "/")).collect()
}

/// The file or package of a dotted name of Python, which can have a class and
/// a test behind it.
fn module(dir: &Path, name: &str) -> Option<PathBuf> {
    let of: Vec<&str> = name.split('.').collect();
    (1..=of.len()).rev().find_map(|n| {
        let path = dir.join(of[..n].join("/"));
        let file = path.with_extension("py");
        let found = if file.is_file() { file } else { path };
        crate::paths::canonicalize(found).ok()
    })
}

/// Where the targets of a rule end: at a `:` that is in no `$(…)`.
fn target_end(line: &str) -> Option<usize> {
    let mut open = 0_usize;
    line.char_indices().find_map(|(i, c)| {
        match c {
            '(' | '{' => open += 1,
            ')' | '}' => open = open.saturating_sub(1),
            // `C:/x` of Windows.
            ':' if open == 0 && !line[i + 1..].starts_with(['/', '\\']) => return Some(i),
            _ => {}
        }
        None
    })
}

/// What `%` of a pattern is in `word`.
fn stem_of<'a>(pattern: &str, word: &'a str) -> Option<&'a str> {
    let (before, after) = pattern.split_once('%')?;
    word.strip_prefix(before)?.strip_suffix(after)
}

/// What a target needs, its recipe, and what `$*` is in it.
type Rule = (Vec<String>, Vec<String>, String);

/// The rules of a Makefile. It is read as far as each line that is no recipe
/// has one of a few plain forms: a variable that is set, a rule, `include`,
/// `export`, a condition. With any other line it is not known what it does.
struct Makefile {
    dir: PathBuf,
    vars: BTreeMap<String, String>,
    /// Those that its recipes see.
    exported: BTreeMap<String, String>,
    rules: BTreeMap<String, Rule>,
    /// The targets with a `%`.
    patterns: BTreeSet<String>,
    first: Option<String>,
    /// Something in it, or that a goal needs, was not read.
    unread: Cell<bool>,
    /// In a recipe, `$(wildcard …)` is left for what looks at its words.
    in_recipe: Cell<bool>,
    /// How much of [`MAX_MADE`] is left. With none it is not known what it does.
    left: Cell<usize>,
}

impl Makefile {
    /// `set` are the variables that the command gives it, and `env` those that
    /// were set before.
    fn read(
        dir: &Path,
        texts: &[String],
        set: BTreeMap<String, String>,
        env: &BTreeMap<String, String>,
    ) -> Self {
        /// `T ?= a`, `export T = a`, and `test: T = a` for one target.
        static SET: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            let set = r"^(?:([^=:]+):\s*)?(export\s+)?([\w.-]+)\s*(\+|\?|!|:{1,3})?=\s*(.*)$";
            regex::Regex::new(set).expect("a valid pattern")
        });
        let asked = |name: &str| format!("$${{{name}}}");
        let of_env = env.iter().map(|(name, is)| {
            let is_one = !is.contains([' ', '$', '`']);
            (name.clone(), if is_one { is.clone() } else { asked(name) })
        });
        let mut out = Self {
            dir: dir.to_path_buf(),
            vars: of_env.chain(set.clone()).collect(),
            exported: set.clone(),
            rules: BTreeMap::new(),
            patterns: BTreeSet::new(),
            first: None,
            unread: Cell::new(
                env.keys()
                    .any(|n| n.starts_with("MAKE") || n == "GNUMAKEFLAGS"),
            ),
            in_recipe: Cell::new(false),
            left: Cell::new(MAX_MADE),
        };
        // The next line is the last.
        let lines_of = |text: &String| -> Vec<String> {
            let text = text.replace("\\\r\n", " ").replace("\\\n", " ");
            text.lines().rev().map(String::from).collect()
        };
        let mut lines: Vec<String> = texts.iter().rev().flat_map(lines_of).collect();
        let mut files_left = MAX_TEXTS;
        let mut open: Vec<String> = Vec::new();
        // How many conditions are open, and what was set under one.
        let (mut ifs, mut by_chance) = (0_usize, BTreeSet::new());
        while let Some(line) = lines.pop() {
            if let Some(recipe) = line.strip_prefix('\t').filter(|_| !open.is_empty()) {
                for t in &open {
                    if !out.has(recipe.len()) {
                        return out;
                    }
                    let of = out.rules.entry(t.clone()).or_default();
                    of.1.push(recipe.trim().to_string());
                }
                continue;
            }
            let line = line.split(" #").next().unwrap_or(&line).trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let word = line.split([' ', '\t', '(']).next().unwrap_or_default();
            let rest = line[word.len()..].trim();
            match word {
                "ifdef" | "ifndef" | "ifeq" | "ifneq" => ifs += 1,
                "endif" => ifs = ifs.saturating_sub(1),
                "else" => {}
                _ => open.clear(),
            }
            if let Some(c) = SET.captures(line) {
                let (sign, name) = (c.get(4).map_or("", |s| s.as_str()), &c[3]);
                let value = &c[5];
                let is_plain = match name {
                    "SHELL" => value.ends_with("sh"),
                    ".DEFAULT_GOAL" | ".SHELLFLAGS" => true,
                    name => !name.starts_with('.') && name != "MAKEFLAGS",
                };
                if !is_plain || sign == "!" {
                    out.unread.set(true);
                }
                let (is_other, before) = (sign == "?", out.vars.get(name).cloned());
                if c.get(2).is_some() && !(is_other && before.is_some()) {
                    let value = out.put_in(value, ("", ""));
                    out.exported.entry(name.to_string()).or_insert(value);
                }
                let has_one = is_other && before.is_some() && !by_chance.contains(name);
                if has_one || set.contains_key(name) {
                    continue;
                }
                let more = before.as_ref().filter(|_| sign == "+");
                let value = format!("{} {value}", more.map_or("", String::as_str));
                let mut value = value.trim().to_string();
                let is_sure = ifs == 0 && c.get(1).is_none();
                // The shell is asked for it, with each value it can have.
                if let Some(before) = before.filter(|b| *b != value && (!is_sure || is_other)) {
                    let all = out.exported.get(name).cloned();
                    let all = all.unwrap_or_else(|| out.put_in(&before, ("", "")));
                    let all = format!("{all} {}", out.put_in(&value, ("", "")));
                    out.exported.insert(name.to_string(), all);
                    value = asked(name);
                }
                if !is_sure {
                    by_chance.insert(name.to_string());
                } else if !is_other {
                    by_chance.remove(name);
                }
                out.vars.insert(name.to_string(), value);
                continue;
            }
            match word {
                "ifdef" | "ifndef" | "ifeq" | "ifneq" | "else" | "endif" => continue,
                "include" | "-include" | "sinclude" => {
                    let names = out.put_in(rest, ("", ""));
                    let mut found: Vec<String> = Vec::new();
                    for name in names.split_whitespace().filter(|n| !is_unset(n)) {
                        let of = found_by(dir, name);
                        // One that is not there can be made by a rule.
                        if of.is_empty() && word == "include" || name.contains('$') {
                            out.unread.set(true);
                        }
                        found.extend(of);
                    }
                    for file in found.iter().rev() {
                        match read(&dir.join(file)).filter(|_| files_left > 0) {
                            Some(text) => lines.extend(lines_of(&text)),
                            None => out.unread.set(true),
                        }
                        files_left = files_left.saturating_sub(1);
                    }
                    continue;
                }
                "export" => {
                    let all = rest.is_empty().then(|| out.vars.keys().cloned().collect());
                    let names = rest.split_whitespace().map(String::from);
                    for name in all.unwrap_or_else(|| names.collect::<Vec<_>>()) {
                        if let Some(value) = out.vars.get(&name) {
                            let value = out.put_in(value, ("", ""));
                            out.exported.entry(name).or_insert(value);
                        }
                    }
                    continue;
                }
                "define" => while lines.pop().is_some_and(|l| l.trim() != "endef") {},
                _ => {}
            }
            let rule = target_end(line).map(|at| line.split_at(at));
            let Some((targets, needs)) = rule.filter(|_| word != "define") else {
                out.unread.set(true);
                continue;
            };
            let needs = needs.trim_start_matches(':');
            let (needs, recipe) = needs.split_once(';').unwrap_or((needs, ""));
            // `$(ALL): test-%: run-%`: what `%` is, each target says.
            let (pattern, needs) = match target_end(needs).map(|at| needs.split_at(at)) {
                Some((pattern, needs)) => (out.put_in(pattern, ("", "")), &needs[1..]),
                None => (String::new(), needs),
            };
            let targets = out.put_in(targets, ("", ""));
            let is_set = needs.split_once('=').is_some_and(|(n, _)| !n.contains('$'));
            if is_set || targets.ends_with('&') || targets.contains('$') {
                out.unread.set(true);
            }
            for t in targets.split_whitespace() {
                if !is_plain_target(t) {
                    out.unread.set(true);
                }
                if t == ".ONESHELL" {
                    // One shell then runs all lines, and those of one target only.
                    out.left.set(0);
                    return out;
                }
                if t.contains('%') {
                    out.patterns.insert(t.to_string());
                } else if out.first.is_none() && !t.starts_with('.') {
                    out.first = Some(t.to_string());
                }
                if !out.has(t.len()) {
                    return out;
                }
                let stem = stem_of(pattern.trim(), t).unwrap_or_default();
                let needs = out.put_in(needs, (t, ""));
                let needs = needs.split_whitespace().filter(|n| *n != "|");
                let filled = |n: &str| match pattern.is_empty() {
                    true => n.to_string(),
                    false => n.replacen('%', stem, 1),
                };
                let needs: Vec<String> = needs.map(filled).collect();
                if !out.has(needs.iter().map(String::len).sum()) {
                    return out;
                }
                let of = out.rules.entry(t.to_string()).or_default();
                if !stem.is_empty() {
                    of.2 = stem.to_string();
                }
                of.0.extend(needs);
                of.1.extend((!recipe.trim().is_empty()).then(|| recipe.trim().to_string()));
                open.push(t.to_string());
            }
        }
        out
    }

    /// Whether so much more can be made. If not, all is over.
    fn has(&self, bytes: usize) -> bool {
        let left = self.left.get().saturating_sub(bytes + 1);
        self.left.set(left);
        left > 0
    }

    /// With the variables that it sets in their places. `$$` is a `$` of the
    /// shell, `$@` the target and `$*` what `%` is in it.
    fn put_in(&self, text: &str, target: (&str, &str)) -> String {
        let mut out = String::new();
        self.expand(text, target, 0, &mut out);
        out
    }

    fn expand(&self, text: &str, (target, stem): (&str, &str), depth: usize, out: &mut String) {
        let mut rest = text;
        let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        while let Some(at) = rest.find('$') {
            if !self.has(at) {
                return;
            }
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            let plain = |mark: &str, value: &str, out: &mut String| {
                let is = rest.starts_with(mark) && self.has(value.len());
                if is {
                    out.push_str(value);
                }
                is
            };
            if plain("$", "$", out) || plain("@", target, out) || plain("*", stem, out) {
                rest = &rest[1..];
                continue;
            }
            let close = match rest.as_bytes().first() {
                Some(b'(') => ')',
                Some(b'{') => '}',
                _ => {
                    out.push('$');
                    continue;
                }
            };
            // No name is longer, and the end of one that is not closed is far.
            let mut start = rest[1..].char_indices().take(200);
            let name = start.find(|(_, c)| *c == close);
            let name = name.map(|(n, _)| &rest[1..=n]);
            let value = match name {
                Some("MAKE") => Some("make"),
                Some(name) => self.vars.get(name).map(String::as_str),
                None => None,
            };
            // `$(PKGS:%=test-%)`, `$(PKGS:=.test)`, `$(wildcard */x)`
            let changed = name.and_then(|n| {
                let (of, how) = n.split_once(':')?;
                Some((self.vars.get(of)?.as_str(), how.split_once('=')?))
            });
            let files = name.filter(|_| !self.in_recipe.get());
            let files = files.and_then(|n| n.strip_prefix("wildcard "));
            let of = files.or(changed.map(|c| c.0)).filter(|_| depth < 8);
            if let (Some(name), Some(of)) = (name, of) {
                let mut words = String::new();
                self.expand(of, (target, stem), depth + 1, &mut words);
                let whole = |s: &str| match s.contains('%') {
                    true => s.to_string(),
                    false => format!("%{s}"),
                };
                let how = changed.map(|(_, (from, to))| (whole(from), whole(to)));
                let made = |w: &str| match &how {
                    Some((from, to)) => {
                        let made = stem_of(from, w).map(|stem| to.replacen('%', stem, 1));
                        vec![made.unwrap_or_else(|| w.to_string())]
                    }
                    None => found_by(&self.dir, w),
                };
                // What is not read stays so.
                let is_open =
                    |(from, to): &(String, String)| from.contains('$') || to.contains('$');
                if !words.contains('$') && !how.as_ref().is_some_and(is_open) {
                    for made in words.split_whitespace().flat_map(made) {
                        if !self.has(made.len()) {
                            return;
                        }
                        *out += &(made + " ");
                    }
                    out.truncate(out.trim_end_matches(' ').len());
                    rest = &rest[name.len() + 2..];
                    continue;
                }
            }
            match (name, value) {
                (Some(name), Some(value)) if depth < 8 => {
                    self.expand(value, (target, stem), depth + 1, out);
                    rest = &rest[name.len() + 2..];
                }
                // One that is not set. The shell can have it.
                (Some(name), None) if name.bytes().all(is_name) => {
                    out.push_str(&format!("${{{name}:-}}"));
                    rest = &rest[name.len() + 2..];
                }
                // A function: it is no word that a shell can be asked for.
                _ => out.push('$'),
            }
        }
        if self.has(rest.len()) {
            out.push_str(rest);
        }
    }

    /// The lines that are run for these goals, `None` if one is not there.
    fn recipes(&self, goals: &[String]) -> Option<Vec<String>> {
        self.in_recipe.set(true);
        let mut out = Vec::new();
        let mut done = BTreeSet::new();
        let first = self.vars.get(".DEFAULT_GOAL");
        let first = first.map(|goal| self.put_in(goal, ("", "")));
        let first: Vec<String> = first.or(self.first.clone()).into_iter().collect();
        let goals = if goals.is_empty() { &first } else { goals };
        for goal in goals {
            if self.rules_of(goal).is_empty() {
                return None;
            }
            self.add(goal, &mut done, &mut out);
        }
        // One that is not known can be any that was not run, of which those that
        // go to another directory matter.
        let leaves = |line: &String| {
            ["cd ", "-C", "..", "--dir"]
                .iter()
                .any(|w| line.contains(w))
        };
        let mut others = self.rules.iter().filter(|(name, _)| !done.contains(*name));
        if done.contains("$") && others.any(|(_, rule)| rule.1.iter().any(leaves)) {
            self.unread.set(true);
        }
        (!goals.is_empty()).then_some(out)
    }

    /// The rules of a goal: its own, and where that has no recipe the pattern
    /// that it fits, `test-%` for `test-web`.
    fn rules_of<'a>(&'a self, goal: &'a str) -> Vec<(&'a Rule, &'a str)> {
        let own = self.rules.get(goal);
        let mut out: Vec<_> = own.iter().map(|rule| (*rule, &*rule.2)).collect();
        if own.is_none_or(|rule| rule.1.is_empty()) {
            let like = self.patterns.iter().filter_map(|p| {
                let stem = stem_of(p, goal).filter(|s| !s.is_empty())?;
                Some((self.rules.get(p)?, stem))
            });
            let before = out.len();
            out.extend(like);
            // Which of several `make` takes is not worked out.
            if out.len() > before + 1 {
                self.unread.set(true);
            }
        }
        out
    }

    /// What is run for `goal`. One without a rule is a file.
    fn add(&self, goal: &str, done: &mut BTreeSet<String>, out: &mut Vec<String>) {
        if done.contains(goal) {
            return;
        }
        let rules = self.rules_of(goal);
        if rules.is_empty() {
            return;
        }
        if done.len() > 200 {
            return self.unread.set(true);
        }
        done.insert(goal.to_string());
        for ((needs, _, _), stem) in &rules {
            for n in needs {
                let n = n.replace('%', stem);
                if n.contains('$') && !is_unset(&n) {
                    done.insert("$".to_string());
                }
                self.add(&n, done, out);
            }
        }
        for ((_, recipe, _), stem) in &rules {
            for line in recipe {
                let line = line.trim_start_matches(['@', '-', '+', ' ']);
                out.push(self.put_in(line, (goal, stem)));
            }
        }
    }
}

/// Whether a word is a variable that nothing sets: `${EXTRA:-}`.
fn is_unset(word: &str) -> bool {
    word.starts_with("${") && word.ends_with(":-}")
}

/// Whether a target has no meaning of its own for `make`, or one that changes
/// nothing of what is run: `.DEFAULT`, `.SECONDEXPANSION`, `.c.o` have one.
fn is_plain_target(name: &str) -> bool {
    const PLAIN: &str = " .PHONY .SILENT .PRECIOUS .INTERMEDIATE .SECONDARY .NOTPARALLEL \
        .DELETE_ON_ERROR .POSIX .IGNORE .SUFFIXES ";
    let Some(own) = name.strip_prefix('.').filter(|n| !n.contains('/')) else {
        return true;
    };
    let is_own = own.starts_with(|c: char| c.is_ascii_uppercase()) || own.contains('.');
    !is_own || PLAIN.contains(&format!(" {name} "))
}
