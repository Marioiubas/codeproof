//! The modules of a Rust crate and the file of each.
//!
//! The rule: a test's path is that of the module its file is, as the crate
//! declares it, from the root file on: by `mod`, by every `path` attribute
//! that applies here, and by `include!`. A file that no declaration reaches
//! has no results. Where two files can be one module, neither is known to be.

use super::parts;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Sign(char),
}

/// Reads a source without its comments, lifetimes and characters.
fn tokens(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            let mut depth = 0usize;
            loop {
                match bytes.get(at..at + 2) {
                    Some(b"/*") => (depth, at) = (depth + 1, at + 2),
                    Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                    Some(_) => at += 1,
                    None => {
                        at = bytes.len();
                        break;
                    }
                }
                if depth == 0 {
                    break;
                }
            }
        } else if c.is_alphabetic() || c == '_' {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let (word, after) = rest.split_at(end);
            let hashes = after.len() - after.trim_start_matches('#').len();
            if matches!(word, "r" | "br" | "cr") && after[hashes..].starts_with('"') {
                let from = hashes + 1;
                let close = format!("\"{}", "#".repeat(hashes));
                let len = after[from..].find(&close);
                let len = len.unwrap_or(after.len() - from);
                out.push(Token::Text(after[from..from + len].to_string()));
                at += (end + from + len + close.len()).min(rest.len());
            } else if word == "r" && hashes == 1 {
                // `r#mod` is a name.
                let name = &after[1..];
                let end = name.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                let name = &name[..end.unwrap_or(name.len())];
                out.push(Token::Word(format!("r#{name}")));
                at += 2 + name.len();
            } else {
                out.push(Token::Word(word.to_string()));
                at += end;
            }
        } else if c == '"' {
            let mut escaped = false;
            let end = rest[1..].char_indices().find(|&(_, c)| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            let end = end.map_or(rest.len(), |(i, _)| i + 1);
            out.push(Token::Text(rest[1..end].to_string()));
            at += (end + 1).min(rest.len());
        } else if c == '\'' {
            // `'a'`, `'\n'`, and the lifetime `'a`.
            let mut chars = rest[1..].char_indices();
            let first = chars.next().map(|(_, c)| c);
            let next = chars.next();
            at += match (first, next) {
                (Some('\\'), _) => {
                    let end = rest.get(3..).and_then(|r| r.find('\''));
                    end.map_or(rest.len(), |i| i + 4)
                }
                (Some(_), Some((i, '\''))) => i + 2,
                _ => 1,
            };
        } else {
            out.push(Token::Sign(c));
            at += c.len_utf8();
        }
    }
    out
}

/// Whether something is built here; `None` when the source does not say.
type Built = Option<bool>;

fn both(a: Built, b: Built) -> Built {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// `list` at the commas that stand in no brackets.
fn split(list: &[Token]) -> Vec<&[Token]> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0usize, 0);
    for (i, t) in list.iter().enumerate() {
        match t {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Token::Sign(',') if depth == 0 => {
                out.push(&list[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[from..]);
    out.retain(|p| !p.is_empty());
    out
}

/// What stands in the brackets after the first word of `call`.
fn arguments(call: &[Token]) -> Option<(&str, Vec<&[Token]>)> {
    let [
        Token::Word(name),
        Token::Sign('('),
        inner @ ..,
        Token::Sign(')'),
    ] = call
    else {
        return None;
    };
    Some((name, split(inner)))
}

/// Whether a condition of `cfg` holds for a test that is built on this
/// system.
fn holds(condition: &[Token], depth: usize) -> Built {
    if depth > 32 {
        return None;
    }
    if let Some((name, of)) = arguments(condition) {
        let of: Vec<Built> = of.iter().map(|c| holds(c, depth + 1)).collect();
        // One that is `Some(is)` settles it, whatever is not known.
        let settled = |is: bool| match of.contains(&Some(is)) {
            true => Some(is),
            false if of.contains(&None) => None,
            false => Some(!is),
        };
        return match name {
            "all" => settled(false),
            "any" => settled(true),
            "not" => of.first().copied().flatten().map(|c| !c),
            _ => None,
        };
    }
    match condition {
        [Token::Word(name)] => match name.as_str() {
            "test" | "true" => Some(true),
            "false" | "doctest" | "miri" | "loom" => Some(false),
            "unix" => Some(cfg!(unix)),
            "windows" => Some(cfg!(windows)),
            _ => None,
        },
        [Token::Word(name), Token::Sign('='), Token::Text(value)] => match name.as_str() {
            "target_os" => Some(value == std::env::consts::OS),
            "target_family" if value == "unix" => Some(cfg!(unix)),
            "target_family" if value == "windows" => Some(cfg!(windows)),
            "target_family" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// What the attributes before an item say.
#[derive(Default, Clone, Debug)]
struct Said {
    built: Vec<Built>,
    /// The files it can be in, and whether each `path` applies.
    paths: Vec<(String, Built)>,
    is_test: bool,
}

impl Said {
    fn add(&mut self, attribute: &[Token], when: Built, depth: usize) {
        if depth > 8 {
            return;
        }
        match arguments(attribute) {
            Some(("cfg", of)) => {
                let is = of.first().and_then(|c| holds(c, 0));
                // One that may not be there says less.
                self.built.push(match when {
                    Some(true) => is,
                    _ if is == Some(true) => is,
                    _ => None,
                });
                return;
            }
            Some(("cfg_attr", of)) => {
                let Some((condition, rest)) = of.split_first() else {
                    return;
                };
                let when = both(when, holds(condition, 0));
                if when != Some(false) {
                    rest.iter().for_each(|a| self.add(a, when, depth + 1));
                }
                return;
            }
            _ => {}
        }
        if let [Token::Word(name), Token::Sign('='), Token::Text(path)] = attribute
            && name == "path"
        {
            self.paths.push((path.clone(), when));
            return;
        }
        // `#[tokio::test(flavor = "…")]`, `#[rstest]`, `#[test_case(1)]`.
        let name = attribute
            .iter()
            .take_while(|t| matches!(t, Token::Word(_) | Token::Sign(':')));
        self.is_test |= name
            .last()
            .is_some_and(|t| matches!(t, Token::Word(w) if w.contains("test")));
    }

    fn built(&self) -> Built {
        self.built.iter().copied().fold(Some(true), both)
    }

    /// The paths that can apply; an empty one stands for the usual place.
    fn paths(&self) -> Vec<(String, Built)> {
        let mut out = Vec::new();
        let mut left = Some(true);
        for (path, when) in &self.paths {
            out.push((path.clone(), both(left, *when)));
            if *when == Some(true) {
                return out;
            }
            left = None;
        }
        out.push((String::new(), left));
        out
    }
}

/// One thing in a file that counts here, in the inline modules around it.
#[derive(Debug, Clone)]
struct Item {
    /// Each with the directory that a `path` gives it.
    around: Vec<(String, Option<String>)>,
    built: Built,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    /// `mod name;`, and the paths it can have.
    Module(String, Vec<(String, Built)>),
    /// `mod name { … }`: the last of those around.
    Inline,
    /// `include!("path")`; whether that starts at the package.
    Included(String, bool),
    Test(String),
}

fn plain(name: &str) -> String {
    name.trim_start_matches("r#").to_string()
}

/// The place after the group that opens at `i`.
fn after_group(tokens: &[Token], i: usize) -> usize {
    let mut depth = 0usize;
    for (at, t) in tokens.iter().enumerate().skip(i) {
        match t {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// Modules in more others than these are not read: each has the names of all
/// that are around it.
pub(super) const DEEPEST: usize = 64;

/// Reads one file.
fn items(text: &str) -> Vec<Item> {
    #[derive(Clone, Copy, PartialEq)]
    enum Around {
        Module,
        /// What a macro makes of it is not known.
        Macro,
        Other,
    }
    let tokens = tokens(text);
    let mut out: Vec<Item> = Vec::new();
    // The braces that are open. Each knows whether it is that of a module: a
    // second list of those got out of step with this one.
    let mut open: Vec<(Around, Built, bool)> = vec![(Around::Module, Some(true), false)];
    let mut around: Vec<(String, Option<String>)> = Vec::new();
    let mut said = Said::default();
    let mut i = 0;
    while let Some(t) = tokens.get(i) {
        let &(here, built, _) = open.last().expect("the file itself");
        i += 1;
        if here == Around::Other {
            match t {
                Token::Sign('{') => open.push((here, built, false)),
                Token::Sign('}') => drop(open.pop()),
                _ => {}
            }
            continue;
        }
        let mut add = |said: &Said, around: &[(String, Option<String>)], kind: Kind| {
            let is = both(said.built(), built);
            let is = if here == Around::Macro {
                both(is, None)
            } else {
                is
            };
            if is != Some(false) && around.len() <= DEEPEST {
                out.push(Item {
                    around: around.to_vec(),
                    built: is,
                    kind,
                });
            }
            is
        };
        match t {
            Token::Sign('#') => {
                let inner = tokens.get(i) == Some(&Token::Sign('!'));
                let from = i + usize::from(inner);
                if tokens.get(from) != Some(&Token::Sign('[')) {
                    continue;
                }
                let end = after_group(&tokens, from);
                let of = tokens.get(from + 1..end.saturating_sub(1));
                let of = of.unwrap_or_default();
                if inner {
                    // `#![cfg(unix)]`: of all that is around it.
                    let mut whole = Said::default();
                    whole.add(of, Some(true), 0);
                    let last = open.last_mut().expect("the file itself");
                    last.1 = both(last.1, whole.built());
                } else {
                    said.add(of, Some(true), 0);
                }
                i = end;
            }
            Token::Word(w) if w == "mod" => {
                let Some(Token::Word(name)) = tokens.get(i) else {
                    continue;
                };
                let name = plain(name);
                let said = std::mem::take(&mut said);
                match tokens.get(i + 1) {
                    Some(Token::Sign(';')) => {
                        add(&said, &around, Kind::Module(name, said.paths()));
                        i += 2;
                    }
                    Some(Token::Sign('{')) => {
                        let path = said.paths().swap_remove(0).0;
                        let path = Some(path).filter(|p| !p.is_empty());
                        around.push((name, path));
                        let is = add(&said, &around, Kind::Inline);
                        open.push((here, is, true));
                        i += 2;
                    }
                    _ => {}
                }
            }
            Token::Word(w) if w == "fn" => {
                let test = std::mem::take(&mut said);
                if let Some(Token::Word(name)) = tokens.get(i).filter(|_| test.is_test) {
                    add(&test, &around, Kind::Test(plain(name)));
                }
            }
            Token::Word(w) if tokens.get(i) == Some(&Token::Sign('!')) => {
                let named = usize::from(matches!(tokens.get(i + 1), Some(Token::Word(_))));
                let from = i + 1 + named;
                if !matches!(tokens.get(from), Some(Token::Sign('(' | '[' | '{'))) {
                    continue;
                }
                let end = after_group(&tokens, from);
                if w == "macro_rules" {
                    i = end;
                } else if w == "include" {
                    let of = &tokens[from..end];
                    let path = of.iter().rev().find_map(|t| match t {
                        Token::Text(path) if path.ends_with(".rs") => Some(path.clone()),
                        _ => None,
                    });
                    let at_package = of.contains(&Token::Text("CARGO_MANIFEST_DIR".into()));
                    let elsewhere = of.contains(&Token::Text("OUT_DIR".into()));
                    if let Some(path) = path.filter(|_| !elsewhere) {
                        add(&said, &around, Kind::Included(path, at_package));
                    }
                    i = end;
                } else if tokens[from] == Token::Sign('{') {
                    open.push((Around::Macro, both(built, said.built()), false));
                    i = from + 1;
                } else {
                    i = end;
                }
                said = Said::default();
            }
            Token::Sign('{') => {
                let next = if here == Around::Macro {
                    Around::Macro
                } else {
                    Around::Other
                };
                open.push((next, built, false));
                said = Said::default();
            }
            Token::Sign('}') => {
                if open.len() > 1 && open.pop().is_some_and(|(.., module)| module) {
                    around.pop();
                }
                said = Said::default();
            }
            Token::Sign(';') => said = Said::default(),
            _ => {}
        }
    }
    // The file's own condition.
    let whole = open[0].1;
    if whole == Some(false) {
        return Vec::new();
    }
    for item in &mut out {
        item.built = both(item.built, whole);
    }
    out
}

/// Where a crate has a file: from its root file, the modules down to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Place {
    /// The number of the crate.
    pub krate: usize,
    pub modules: Vec<String>,
}

/// A target that Cargo builds: the directory of its package and its root
/// file from there on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Target {
    pub package: Option<usize>,
    pub dir: String,
    pub root: String,
}

/// What was read of each file; nothing for one that the project does not have.
type Known = HashMap<String, Option<Rc<Vec<Item>>>>;

/// The modules of all crates.
#[derive(Default)]
pub(super) struct Trees {
    pub targets: Vec<Target>,
    /// Where each file is.
    files: HashMap<String, Vec<Place>>,
    /// The files that are, or hold, a module.
    modules: HashMap<Place, BTreeSet<String>>,
    /// The tests by their whole paths, with the crate and the file of each.
    tests: HashMap<String, BTreeSet<(usize, String)>>,
}

/// So many files are placed in one crate at most: each can be in many places.
const MOST_PLACES: usize = 50_000;

impl Trees {
    /// Reads the crates from their root files on. `read` gives the text of a
    /// file, and nothing for one that the project does not have.
    pub fn new(targets: Vec<Target>, read: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut out = Self::default();
        let mut known = Known::new();
        for (krate, target) in targets.iter().enumerate() {
            out.add(krate, target, &mut known, read);
        }
        out.targets = targets;
        out
    }

    fn add(
        &mut self,
        krate: usize,
        target: &Target,
        known: &mut Known,
        read: &dyn Fn(&str) -> Option<String>,
    ) {
        struct Open {
            file: String,
            /// Where its modules have their files.
            below: Vec<String>,
            modules: Vec<String>,
            built: Built,
            /// The files that it is reached by.
            from: Vec<String>,
        }
        type Found = (String, Built);
        let load = |known: &mut Known, file: &str| {
            let of = known.entry(file.to_string());
            of.or_insert_with(|| read(file).map(|t| items(&t).into()))
                .clone()
        };
        let strings = |p: &[&str]| -> Vec<String> { p.iter().map(|s| (*s).to_string()).collect() };
        let dir_of = |file: &str| -> Vec<String> {
            let mut p = parts(file);
            p.pop();
            strings(&p)
        };
        let root = [target.dir.as_str(), &target.root].join("/");
        let root = parts(&root).join("/");
        let mut open = vec![Open {
            below: dir_of(&root),
            file: root,
            modules: Vec::new(),
            built: Some(true),
            from: Vec::new(),
        }];
        let mut placed: Vec<(Vec<String>, String, Built)> = Vec::new();
        let mut tests: Vec<(Vec<String>, String, Found)> = Vec::new();
        let mut done: HashSet<(String, Vec<String>)> = HashSet::new();
        while let Some(of) = open.pop() {
            if placed.len() > MOST_PLACES
                || of.from.contains(&of.file)
                || of.modules.len() > DEEPEST
            {
                continue;
            }
            let Some(items) = load(known, &of.file) else {
                continue;
            };
            if !done.insert((of.file.clone(), of.modules.clone())) {
                continue;
            }
            placed.push((of.modules.clone(), of.file.clone(), of.built));
            let mut from = of.from.clone();
            from.push(of.file.clone());
            for item in items.iter() {
                let inside = item.around.iter().map(|(name, _)| name.clone());
                let modules: Vec<String> = of.modules.iter().cloned().chain(inside).collect();
                let built = both(of.built, item.built);
                // The directory of the inline modules around it.
                let mut dir = of.below.clone();
                for (name, path) in &item.around {
                    match path {
                        Some(path) => dir = join(&dir, path).unwrap_or_default(),
                        None => dir.push(name.clone()),
                    }
                }
                match &item.kind {
                    Kind::Inline => placed.push((modules, of.file.clone(), built)),
                    Kind::Test(name) => {
                        tests.push((modules, name.clone(), (of.file.clone(), built)));
                    }
                    Kind::Included(path, at_package) => {
                        let start = if *at_package {
                            strings(&parts(&target.dir))
                        } else {
                            dir_of(&of.file)
                        };
                        let Some(file) = join(&start, path.trim_start_matches('/')) else {
                            continue;
                        };
                        open.push(Open {
                            below: dir_of(&file.join("/")),
                            file: file.join("/"),
                            modules,
                            built,
                            from: from.clone(),
                        });
                    }
                    Kind::Module(name, paths) => {
                        let modules = [modules, vec![name.clone()]].concat();
                        for (path, when) in paths {
                            let built = both(built, *when);
                            if built == Some(false) {
                                continue;
                            }
                            let mut add = |file: Vec<String>, own: bool| {
                                let file = file.join("/");
                                if load(known, &file).is_none() {
                                    return false;
                                }
                                let mut below = dir_of(&file);
                                if own {
                                    below.push(name.clone());
                                }
                                open.push(Open {
                                    file,
                                    below,
                                    modules: modules.clone(),
                                    built,
                                    from: from.clone(),
                                });
                                true
                            };
                            if path.is_empty() {
                                let beside = |end: &str| {
                                    let mut file = dir.clone();
                                    file.extend(end.split('/').map(str::to_string));
                                    file
                                };
                                // Both would not compile.
                                if !add(beside(&format!("{name}.rs")), true) {
                                    add(beside(&format!("{name}/mod.rs")), false);
                                }
                                continue;
                            }
                            // From the directory of the file, or of the
                            // inline modules.
                            let start = if item.around.is_empty() {
                                dir_of(&of.file)
                            } else {
                                dir.clone()
                            };
                            if let Some(file) = join(&start, path) {
                                add(file, false);
                            }
                        }
                    }
                }
            }
        }
        // One that is surely there leaves no room for another.
        let sure: HashSet<Vec<String>> = placed
            .iter()
            .filter(|(m, _, built)| *built == Some(true) && !m.is_empty())
            .map(|(m, ..)| m.clone())
            .collect();
        let is = |modules: &Vec<String>, built: Built| {
            built == Some(true) || !(1..=modules.len()).any(|n| sure.contains(&modules[..n]))
        };
        let certain: BTreeSet<(Vec<String>, String)> = placed
            .iter()
            .filter(|(m, _, b)| *b == Some(true) || !sure.contains(m))
            .map(|(m, f, _)| (m.clone(), f.clone()))
            .collect();
        for (modules, file) in &certain {
            let place = Place {
                krate,
                modules: modules.clone(),
            };
            self.modules
                .entry(place.clone())
                .or_default()
                .insert(file.clone());
        }
        for (file, modules) in done {
            if certain.contains(&(modules.clone(), file.clone())) {
                self.files
                    .entry(file)
                    .or_default()
                    .push(Place { krate, modules });
            }
        }
        for (modules, name, (file, built)) in tests {
            if certain.contains(&(modules.clone(), file.clone())) || is(&modules, built) {
                let path = [modules.join("::"), name].join("::");
                let path = path.trim_start_matches("::").to_string();
                self.tests.entry(path).or_default().insert((krate, file));
            }
        }
        for places in self.files.values_mut() {
            places.sort();
            places.dedup();
        }
    }

    /// Where the crates have `file`.
    pub fn places(&self, file: &str) -> &[Place] {
        self.files.get(file).map_or(&[], Vec::as_slice)
    }

    /// Whether a crate has this module.
    pub fn has(&self, krate: usize, modules: &[&str]) -> bool {
        let modules = modules.iter().map(|m| (*m).to_string()).collect();
        self.modules.contains_key(&Place { krate, modules })
    }

    /// The crate and the file of every test with this whole path.
    pub fn tests(&self, path: &str) -> impl Iterator<Item = &(usize, String)> {
        self.tests.get(path).into_iter().flatten()
    }
}

/// `path` from the directory `dir` on, `None` above the root.
fn join(dir: &[String], path: &str) -> Option<Vec<String>> {
    let mut out = dir.to_vec();
    for p in parts(path) {
        if p == ".." {
            out.pop()?;
        } else {
            out.push(p.to_string());
        }
    }
    Some(out)
}

/// Reads a file that no other leads to.
#[cfg(test)]
pub(super) fn read_each(text: &str) {
    items(text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn trees(files: &[(&str, &str)]) -> Trees {
        let target = Target {
            package: None,
            dir: String::new(),
            root: "src/lib.rs".into(),
        };
        let files: BTreeMap<&str, &str> = files.iter().copied().collect();
        Trees::new(vec![target], &|f| files.get(f).map(|t| (*t).to_string()))
    }

    #[test]
    fn a_file_is_the_module_that_its_crate_declares() {
        let other = if cfg!(windows) { "unix" } else { "windows" };
        let own = if cfg!(windows) { "windows" } else { "unix" };
        let swap = |s: &str| s.replace("OTHER", other).replace("OWN", own);
        // What `src/lib.rs` says, and where that has each of the files.
        for (lib, at) in [
            ("mod pay;", &[("src/pay.rs", "pay")][..]),
            ("mod pay { mod deep; }", &[("src/pay/deep.rs", "pay::deep")]),
            ("// mod pay;\n/* mod pay; /* */ */", &[]),
            (
                "const A: &str = \"mod pay;\"; const B: char = '\"'; mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            ("fn a<'a>(x: &'a str) { mod pay; }", &[]),
            ("#[path = \"a.rs\"] mod pay;", &[("src/a.rs", "pay")]),
            (
                "#[path = r\"a.rs\"] pub(crate) mod pay;",
                &[("src/a.rs", "pay")],
            ),
            (
                "#[cfg_attr(all(), path = \"a.rs\")] mod pay;",
                &[("src/a.rs", "pay")],
            ),
            (
                "#[cfg_attr(any(), path = \"a.rs\")] mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "#[cfg_attr(OTHER, path = \"a.rs\")] #[cfg_attr(OWN, path = \"b.rs\")] mod pay;",
                &[("src/b.rs", "pay")],
            ),
            (
                "#[cfg_attr(OWN, path = \"b.rs\")] #[cfg_attr(OTHER, path = \"a.rs\")] mod pay;",
                &[("src/b.rs", "pay")],
            ),
            (
                "#[cfg(OTHER)] #[path = \"a.rs\"] mod pay; #[cfg(OWN)] #[path = \"b.rs\"] mod pay;",
                &[("src/b.rs", "pay")],
            ),
            (
                "#[cfg_attr(feature = \"x\", path = \"a.rs\")] mod pay;",
                &[("src/a.rs", "pay"), ("src/pay.rs", "pay")],
            ),
            ("#[cfg(not(test))] mod pay;", &[]),
            ("mod pay { include!(\"a.rs\"); }", &[("src/a.rs", "pay")]),
            (
                "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/a.rs\"));",
                &[("src/a.rs", "")],
            ),
            ("include!(concat!(env!(\"OUT_DIR\"), \"/a.rs\"));", &[]),
            ("macro_rules! m { () => { mod pay; } }", &[]),
            (
                "cfg_if! { if #[cfg(x)] { mod pay; } }",
                &[("src/pay.rs", "pay")],
            ),
            ("mod r#gen;", &[("src/gen/mod.rs", "gen")]),
            ("mod x { pub fn f() {} } mod pay;", &[("src/pay.rs", "pay")]),
            (
                "mod x { struct A { a: u8 } impl A { fn f() { if a { b } } } } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { mod y { fn f() { {} } } } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            ("m! { { a } { b } } mod pay;", &[("src/pay.rs", "pay")]),
            ("mod x { m! { { a } } } mod pay;", &[("src/pay.rs", "pay")]),
            ("m!({ a }); m![{ a }]; mod pay;", &[("src/pay.rs", "pay")]),
            (
                "mod x { const A: &str = \"}{{\"; const B: char = '}'; } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { const A: &str = r#\"}\"}\"#; const B: &[u8] = b\"{\"; const C: u8 = b'{'; } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { fn f<'a>(a: &'a str) { 'b: loop { break 'b; } } } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { /* } /* { */ } */ // {\n fn f() {} } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { const A: char = '\\''; const B: char = '\\u{7b}'; fn f() {} } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod x { const A: char = 'é'; const B: &str = \"é€😀}\"; } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "macro_rules! m { () => { { } } } mod x { fn f() {} } mod pay;",
                &[("src/pay.rs", "pay")],
            ),
            (
                "mod pay { fn f() { {} } m! { { a } } mod deep; }",
                &[("src/pay/deep.rs", "pay::deep")],
            ),
            (
                "mod x { fn f() {} } mod pay { fn f() {} mod deep; }",
                &[("src/pay/deep.rs", "pay::deep")],
            ),
        ] {
            let lib = swap(lib);
            let trees = trees(&[
                ("src/lib.rs", &lib),
                ("src/pay.rs", ""),
                ("src/pay/deep.rs", ""),
                ("src/a.rs", ""),
                ("src/b.rs", ""),
                ("src/gen/mod.rs", ""),
            ]);
            let mut found: Vec<(String, String)> = Vec::new();
            for (file, places) in &trees.files {
                found.extend(places.iter().map(|p| (file.clone(), p.modules.join("::"))));
            }
            found.retain(|(f, _)| f != "src/lib.rs");
            found.sort();
            let at: Vec<(String, String)> = at
                .iter()
                .map(|(f, m)| (f.to_string(), m.to_string()))
                .collect();
            assert_eq!(found, at, "{lib}");
        }
    }

    #[test]
    fn a_file_that_declares_itself_ends() {
        let own = "#[path = \"lib.rs\"] mod a; #[path = \"lib.rs\"] mod b; #[test] fn t() {}";
        let trees = trees(&[("src/lib.rs", own)]);
        assert_eq!(trees.places("src/lib.rs").len(), 1);
        assert_eq!(trees.tests("t").count(), 1);
    }
}
