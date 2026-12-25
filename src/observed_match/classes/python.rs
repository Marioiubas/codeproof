//! Python modules: what each name in them is bound to.

use super::super::parts;
use super::super::paths::Ends;
use super::{Class, Family, Parts, Steps, texts};
use crate::language::Language;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// What a name of a module stands for.
#[derive(Clone, Debug, PartialEq)]
enum Bound {
    Class(usize),
    /// `from module import name`.
    From(String, String),
    /// `import module`.
    Module(String),
    /// `TestB = base.TestA`.
    Same(String),
    /// A function, or a value that is not known.
    Own,
}

#[derive(Default)]
struct Module {
    names: HashMap<String, Vec<Bound>>,
    /// The modules of `from module import *`.
    stars: Vec<String>,
}

impl Module {
    /// Gives `name` a meaning. When it is not `sure` that the line runs, what
    /// it meant before can still stand.
    fn bind(&mut self, name: &str, to: Bound, sure: bool) {
        let of = self.names.entry(name.to_string()).or_default();
        if sure {
            of.clear();
        }
        if !of.contains(&to) {
            of.push(to);
        }
    }
}

/// The project's Python files and what they import from each other.
#[derive(Default)]
pub(in super::super) struct Modules {
    /// By the place in the list of files; none for other files.
    all: Vec<Option<Module>>,
    /// The files that `ends` has the dotted names of.
    names: Vec<usize>,
    ends: Option<Ends>,
    /// The paths of all files, and where each is in the list.
    paths: Vec<String>,
    files: HashMap<String, usize>,
    /// The files that declare a function of a name.
    functions: OnceCell<HashMap<String, Vec<usize>>>,
}

/// What a name is found to be.
#[derive(Clone, PartialEq, Debug)]
enum Target {
    Class(usize),
    File(usize),
    /// A function that this file declares.
    Function(usize),
}

/// The parts of a module's dotted name: `a/v1.2/b.py` is `a.v1.2.b`.
pub(in super::super) fn dotted(file: &str) -> Vec<&str> {
    let mut out: Vec<&str> = parts(file.strip_suffix(".py").unwrap_or(file));
    if out.last() == Some(&"__init__") {
        out.pop();
    }
    out.iter().flat_map(|p| p.split('.')).collect()
}

/// A statement without its strings and comments, on one line.
struct Line {
    indent: usize,
    text: String,
}

/// The statements of a file.
fn statements(source: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut text = String::new();
    let mut indent = 0;
    let mut depth = 0usize;
    let mut starts = true;
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        if starts {
            let own = rest.trim_start_matches([' ', '\t', '\u{c}']);
            indent = rest[..rest.len() - own.len()]
                .chars()
                .map(|c| if c == '\t' { 8 } else { 1 })
                .sum();
            starts = false;
            if own.len() < rest.len() {
                rest = own;
                continue;
            }
        }
        match c {
            '#' => len = rest.find('\n').unwrap_or(rest.len()),
            '"' | '\'' => {
                let three = &rest[..rest.len().min(3)];
                let long = three.len() == 3 && three.bytes().all(|b| b == c as u8);
                let from = if long { 3 } else { 1 };
                let mut escaped = false;
                let end = rest[from..].char_indices().find(|&(i, d)| {
                    if escaped {
                        escaped = false;
                        return false;
                    }
                    escaped = d == '\\';
                    if long {
                        d == c && rest[from + i..].starts_with(three)
                    } else {
                        d == c || d == '\n'
                    }
                });
                len = match end {
                    Some((i, '\n')) if !long => from + i,
                    Some((i, _)) => from + i + from,
                    None => rest.len(),
                };
                text.push_str("\"\"");
            }
            '\\' if rest[1..].starts_with('\n') => len = 2,
            '\\' if rest[1..].starts_with("\r\n") => len = 3,
            '\n' | ';' if depth == 0 => {
                if !text.trim().is_empty() {
                    let text = std::mem::take(&mut text);
                    out.push(Line { indent, text });
                }
                text.clear();
                starts = c == '\n';
            }
            _ => {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                text.push(if c.is_whitespace() { ' ' } else { c });
            }
        }
        rest = &rest[len..];
    }
    if !text.trim().is_empty() {
        out.push(Line { indent, text });
    }
    out
}

/// The dotted names in an expression: `base.StoreBase`, and of a call that
/// makes a class those of its arguments too.
fn names_in(expression: &str) -> Vec<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(from) = expression[at..].find(word).map(|i| at + i) {
        let end = expression[from..]
            .find(|c| !word(c))
            .map_or(expression.len(), |i| from + i);
        let name = expression[from..end].trim_matches('.');
        // `metaclass=ABCMeta` is no base.
        let key = expression[end..].trim_start();
        let is_key = key.starts_with('=') && !key.starts_with("==");
        let is_value = expression[..from].trim_end().ends_with('=');
        if !is_key && !is_value && !name.is_empty() && !name.starts_with(char::is_numeric) {
            out.push(name.to_string());
        }
        at = end;
    }
    out
}

/// `expression` in parts at the commas that stand in no brackets.
fn split(expression: &str) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0usize, 0);
    for (i, c) in expression.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&expression[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&expression[from..]);
    out.into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// What stands in the brackets that `text` begins with.
fn bracketed(text: &str) -> &str {
    let Some(rest) = text.trim_start().strip_prefix('(') else {
        return "";
    };
    let mut depth = 1usize;
    for (i, c) in rest.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return &rest[..i];
                }
            }
            _ => {}
        }
    }
    rest
}

/// `name`, when `text` is that and nothing else.
fn identifier(text: &str) -> Option<&str> {
    let text = text.trim();
    let is = !text.is_empty()
        && !text.starts_with(char::is_numeric)
        && text.chars().all(|c| c.is_alphanumeric() || c == '_');
    is.then_some(text)
}

/// A base as it is written, and what its first name stood for there.
type Written = (String, Option<Vec<Bound>>);

#[derive(Default)]
struct Reader {
    classes: Vec<Class>,
    bases: Vec<Vec<Written>>,
    modules: Vec<Option<Module>>,
}

impl Reader {
    /// Reads what one file declares and imports.
    fn read(&mut self, file: usize, source: &str) {
        #[derive(Clone, Copy)]
        enum Around {
            Class(usize),
            Function,
            /// `if`, `try`, `with`: what is in it is of what is around it.
            Block,
        }
        let mut module = Module::default();
        let mut open: Vec<(usize, Around)> = Vec::new();
        for line in statements(source) {
            while open.last().is_some_and(|(at, _)| line.indent <= *at) {
                open.pop();
            }
            let around = open.iter().rev().map(|(_, a)| *a);
            let inner = around.clone().find(|a| !matches!(a, Around::Block));
            let sure = !matches!(around.clone().next(), Some(Around::Block));
            let text = line.text.trim();
            let (first, rest) = text.split_at(
                text.find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(text.len()),
            );
            let rest = rest.trim_start();
            match first {
                "class" => {
                    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                    let (name, head) = rest.split_at(end.unwrap_or(rest.len()));
                    if matches!(inner, Some(Around::Function)) {
                        open.push((line.indent, Around::Function));
                        continue;
                    }
                    let mut path = match inner {
                        Some(Around::Class(c)) => self.classes[c].path.clone(),
                        _ => Vec::new(),
                    };
                    path.push(name.to_string());
                    let id = self.classes.len();
                    let bases = split(bracketed(head)).into_iter().flat_map(names_in);
                    let bases = bases.map(|b| {
                        let first = b.split('.').next().unwrap_or_default();
                        let known = module.names.get(first).cloned();
                        (b, known)
                    });
                    self.bases.push(bases.collect());
                    self.classes.push(Class {
                        file,
                        path,
                        ..Class::default()
                    });
                    match inner {
                        Some(Around::Class(c)) => {
                            self.classes[c].own.insert(name.to_string());
                        }
                        _ => {
                            module.bind(name, Bound::Class(id), sure);
                        }
                    }
                    open.push((line.indent, Around::Class(id)));
                }
                "def" | "async" => {
                    let rest = rest.strip_prefix("def ").unwrap_or(rest).trim_start();
                    let name = rest.split(|c: char| !(c.is_alphanumeric() || c == '_'));
                    let name = name.into_iter().next().unwrap_or_default();
                    match inner {
                        Some(Around::Class(c)) => {
                            self.classes[c].own.insert(name.to_string());
                        }
                        None => module.bind(name, Bound::Own, sure),
                        _ => {}
                    }
                    open.push((line.indent, Around::Function));
                }
                _ if matches!(inner, Some(Around::Function)) => {}
                "from" => {
                    let Some((from, what)) = rest.split_once(" import") else {
                        continue;
                    };
                    let from: String = from.split_whitespace().collect();
                    let what = what.trim().trim_matches(['(', ')']).trim();
                    if what == "*" {
                        module.stars.push(from);
                        continue;
                    }
                    for item in split(what) {
                        let mut words = item.split_whitespace();
                        let Some(name) = words.next() else { continue };
                        let own = words.nth(1).unwrap_or(name);
                        let to = Bound::From(from.clone(), name.to_string());
                        match inner {
                            Some(Around::Class(c)) => {
                                self.classes[c].own.insert(own.to_string());
                            }
                            _ => module.bind(own, to, sure),
                        }
                    }
                }
                "import" => {
                    for item in split(rest) {
                        let mut words = item.split_whitespace();
                        let Some(name) = words.next() else { continue };
                        match words.nth(1) {
                            Some(own) => {
                                module.bind(own, Bound::Module(name.to_string()), sure);
                            }
                            None => {
                                // `import a.b` and `import a.c` both stand.
                                let first = name.split('.').next().unwrap_or(name);
                                let of = module.names.entry(first.to_string()).or_default();
                                of.retain(|b| matches!(b, Bound::Module(_)));
                                of.push(Bound::Module(name.to_string()));
                            }
                        }
                    }
                }
                "if" | "elif" | "else" | "try" | "except" | "finally" | "with" | "for"
                | "while" | "match" | "case"
                    if !rest.starts_with('=') =>
                {
                    open.push((line.indent, Around::Block));
                }
                _ => {
                    // `a = b = value`, `a: T = value`.
                    let mut left = text;
                    let mut names: Vec<&str> = Vec::new();
                    while let Some((name, value)) = left.split_once('=') {
                        let name = name.split(':').next().unwrap_or(name);
                        let Some(name) = identifier(name).filter(|_| !value.starts_with('='))
                        else {
                            break;
                        };
                        names.push(name);
                        left = value.trim();
                    }
                    if names.is_empty() {
                        continue;
                    }
                    if let Some(Around::Class(c)) = inner {
                        let of = names.iter().map(|n| n.to_string());
                        self.classes[c].own.extend(of);
                        continue;
                    }
                    let is_name = !left.is_empty()
                        && !left.starts_with(char::is_numeric)
                        && left
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
                    let made = left
                        .strip_prefix("types.new_class")
                        .or_else(|| left.strip_prefix("new_class"))
                        .or_else(|| left.strip_prefix("type"));
                    let made = made.filter(|r| r.trim_start().starts_with('('));
                    for name in names {
                        let to = if is_name {
                            Bound::Same(left.to_string())
                        } else if let Some(call) = made {
                            // `type("TestA", (Contract,), {…})`.
                            let id = self.classes.len();
                            let of = split(bracketed(call)).get(1).copied().unwrap_or("");
                            let of = names_in(of).into_iter().map(|b| {
                                let first = b.split('.').next().unwrap_or_default();
                                let known = module.names.get(first).cloned();
                                (b, known)
                            });
                            self.bases.push(of.collect());
                            self.classes.push(Class {
                                file,
                                path: vec![name.to_string()],
                                ..Class::default()
                            });
                            Bound::Class(id)
                        } else {
                            Bound::Own
                        };
                        module.bind(name, to, sure);
                    }
                }
            }
        }
        self.modules[file] = Some(module);
    }
}

/// Names are followed through so many modules at most.
const DEEPEST: usize = 40;

impl Modules {
    /// The files that `module` can be for an import in `file`.
    fn files_of(&self, file: usize, module: &str) -> Vec<usize> {
        let dots = module.len() - module.trim_start_matches('.').len();
        let name: Vec<&str> = module[dots..]
            .split('.')
            .filter(|p| !p.is_empty())
            .collect();
        if dots > 0 {
            let Some(own) = self.paths.get(file) else {
                return Vec::new();
            };
            let mut dir = parts(own);
            for _ in 0..dots {
                if dir.pop().is_none() {
                    return Vec::new();
                }
            }
            dir.extend(name);
            return self.file_at(&dir).into_iter().collect();
        }
        let Some(ends) = self.ends.as_ref().filter(|_| !name.is_empty()) else {
            return Vec::new();
        };
        let of = ends.at_the_end(&name);
        if of.len() > 1
            && let Some(own) = self.in_own_package(file, &name)
        {
            return vec![own];
        }
        of.into_iter().map(|i| self.names[i]).collect()
    }

    /// The module `name` when it is in the outermost package that `file` is
    /// in: a module of a package has that one loaded under its name.
    fn in_own_package(&self, file: usize, name: &[&str]) -> Option<usize> {
        let mut dir = parts(self.paths.get(file)?);
        dir.pop();
        let is_package = |d: &[&str]| {
            let start = format!("{}/__init__.py", d.join("/"));
            !d.is_empty() && self.files.contains_key(&start)
        };
        let mut top = None;
        while is_package(&dir) {
            top = dir.pop();
        }
        if top? != name[0] {
            return None;
        }
        dir.extend(name);
        self.file_at(&dir)
    }

    /// The module or package at a path without its ending.
    fn file_at(&self, path: &[&str]) -> Option<usize> {
        let path = path.join("/");
        let package = if path.is_empty() {
            "__init__.py".to_string()
        } else {
            format!("{path}/__init__.py")
        };
        let one = self.files.get(&format!("{path}.py"));
        one.or_else(|| self.files.get(&package)).copied()
    }

    /// The module `name` in the package that `file` is the start of.
    fn below(&self, file: usize, name: &str) -> Option<usize> {
        let own = self.paths.get(file)?;
        let dir = own.strip_suffix("__init__.py")?;
        let mut path = parts(dir);
        path.push(name);
        self.file_at(&path)
    }

    /// What `name` is in the module `file`.
    fn lookup(
        &self,
        file: usize,
        name: &str,
        classes: &Family,
        done: &mut HashSet<(usize, String)>,
    ) -> Vec<Target> {
        if done.len() > DEEPEST || !done.insert((file, name.to_string())) {
            return Vec::new();
        }
        let Some(Some(module)) = self.all.get(file) else {
            return Vec::new();
        };
        let mut out = match module.names.get(name) {
            Some(bound) => self.targets(file, bound, classes, done),
            None => {
                let stars = module.stars.iter();
                let from = stars.flat_map(|m| self.files_of(file, m));
                let mut out = Vec::new();
                for f in from {
                    out.extend(self.lookup(f, name, classes, done));
                }
                out
            }
        };
        if out.is_empty() {
            out.extend(self.below(file, name).map(Target::File));
        }
        out.dedup();
        out
    }

    fn targets(
        &self,
        file: usize,
        bound: &[Bound],
        classes: &Family,
        done: &mut HashSet<(usize, String)>,
    ) -> Vec<Target> {
        let mut out: Vec<Target> = Vec::new();
        for b in bound {
            let of = match b {
                Bound::Class(c) => vec![Target::Class(*c)],
                Bound::Own => vec![Target::Function(file)],
                Bound::Module(m) => self
                    .files_of(file, m)
                    .into_iter()
                    .map(Target::File)
                    .collect(),
                Bound::Same(name) => self.resolve_in(file, name, None, classes, done),
                Bound::From(module, name) => {
                    let mut of = Vec::new();
                    for f in self.files_of(file, module) {
                        of.extend(self.lookup(f, name, classes, done));
                    }
                    if of.is_empty() {
                        // A package without an `__init__.py`.
                        let dot = if module.ends_with('.') { "" } else { "." };
                        let whole = self.files_of(file, &format!("{module}{dot}{name}"));
                        of.extend(whole.into_iter().map(Target::File));
                    }
                    of
                }
            };
            for t in of {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        out
    }

    /// What the dotted `name` is in `file`. `first`: what its first part
    /// stood for where it is written.
    fn resolve_in(
        &self,
        file: usize,
        name: &str,
        first: Option<&[Bound]>,
        classes: &Family,
        done: &mut HashSet<(usize, String)>,
    ) -> Vec<Target> {
        let of: Vec<&str> = name.split('.').collect();
        let known = self.all.get(file).and_then(Option::as_ref);
        let bound = first.or_else(|| Some(known?.names.get(of[0])?.as_slice()));
        // `import a.b` and then `a.b.C`.
        let modules = bound.into_iter().flatten().filter_map(|b| match b {
            Bound::Module(m) => Some((m, m.split('.').collect::<Vec<_>>())),
            _ => None,
        });
        let longest = modules
            .filter(|(_, m)| m.len() > 1 && of.starts_with(m))
            .max_by_key(|(_, m)| m.len());
        let (mut out, rest) = match longest {
            Some((m, parts)) => {
                let files = self.files_of(file, m).into_iter();
                (files.map(Target::File).collect(), &of[parts.len()..])
            }
            None => {
                let out = match first {
                    Some(bound) => self.targets(file, bound, classes, done),
                    None => self.lookup(file, of[0], classes, done),
                };
                (out, &of[1..])
            }
        };
        for part in rest {
            let mut next: Vec<Target> = Vec::new();
            for t in out {
                match t {
                    Target::File(f) => next.extend(self.lookup(f, part, classes, done)),
                    Target::Class(c) => {
                        let c = &classes.all[c];
                        let mut path = c.path.clone();
                        path.push((*part).to_string());
                        next.extend(classes.at(c.file, &path).iter().map(|c| Target::Class(*c)));
                    }
                    Target::Function(_) => {}
                }
            }
            out = next;
        }
        out
    }

    /// The classes that `path`, a class and those in it, can be in `file`.
    pub fn classes(&self, file: usize, path: &[&str], classes: &Family) -> Vec<Parts> {
        let found = self.resolve_in(file, &path.join("."), None, classes, &mut HashSet::new());
        let of = found.into_iter().filter_map(|t| match t {
            Target::Class(c) => Some(vec![c]),
            _ => None,
        });
        let of: Vec<Parts> = of.collect();
        match path.split_last() {
            // One in a class that the one around it extends.
            Some((last, around)) if of.is_empty() && !around.is_empty() => {
                let outer = self.classes(file, around, classes);
                outer.iter().flat_map(|o| classes.member(o, last)).collect()
            }
            _ => of,
        }
    }

    /// Whether `file` declares a function `name` outside any class.
    pub fn has_function(&self, file: usize, name: &str) -> bool {
        let module = self.all.get(file).and_then(Option::as_ref);
        module.is_some_and(|m| m.names.get(name).is_some_and(|b| b.contains(&Bound::Own)))
    }

    /// The files whose function `name` a run of the module `file` has.
    pub fn functions(&self, file: usize, name: &str, classes: &Family) -> Vec<usize> {
        let found = self.lookup(file, name, classes, &mut HashSet::new());
        let of = found.into_iter().filter_map(|t| match t {
            Target::Function(f) => Some(f),
            _ => None,
        });
        of.collect()
    }

    /// The classes that a run of the module `file` has.
    pub fn collected(&self, file: usize, classes: &Family) -> Vec<Parts> {
        let Some(Some(module)) = self.all.get(file) else {
            return Vec::new();
        };
        let mut out: Vec<Parts> = Vec::new();
        for name in module.names.keys() {
            for c in self.classes(file, &[name], classes) {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// The files that declare a function `name` outside any class.
    pub fn functions_called(&self, name: &str) -> &[usize] {
        let all = self.functions.get_or_init(|| {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, module) in self.all.iter().enumerate() {
                let names = module.iter().flat_map(|m| &m.names);
                for (name, _) in names.filter(|(_, b)| b.contains(&Bound::Own)) {
                    out.entry(name.clone()).or_default().push(i);
                }
            }
            out
        });
        all.get(name).map_or(&[], Vec::as_slice)
    }
}

/// Reads the Python files among `files`.
pub(super) fn read(root: &Path, files: &[String]) -> (Family, Modules) {
    let mut reader = Reader {
        modules: files.iter().map(|_| None).collect(),
        ..Reader::default()
    };
    for (i, _, text) in texts(root, files, &[Language::Python]) {
        reader.read(i, &text);
    }
    let names: Vec<usize> = (0..files.len())
        .filter(|&i| reader.modules[i].is_some())
        .collect();
    let modules = Modules {
        all: reader.modules,
        ends: Some(Ends::new(names.iter().map(|&i| dotted(&files[i])))),
        names,
        paths: files.to_vec(),
        files: files.iter().cloned().zip(0..).collect(),
        functions: OnceCell::new(),
    };
    let mut family = Family::new(reader.classes);
    let steps: Vec<Steps> = reader
        .bases
        .iter()
        .enumerate()
        .map(|(i, bases)| {
            let file = family.all[i].file;
            let of = bases.iter().map(|(name, first)| {
                let done = &mut HashSet::new();
                let found = modules.resolve_in(file, name, first.as_deref(), &family, done);
                let of = found.into_iter().filter_map(|t| match t {
                    // A class is not its own base.
                    Target::Class(c) if c != i => Some(vec![c]),
                    _ => None,
                });
                let mut of: Vec<Parts> = of.collect();
                // One beside it in the class around both.
                if of.is_empty() && first.is_none() {
                    let mut path = family.all[i].path.clone();
                    path.pop();
                    if !path.is_empty() {
                        path.extend(name.split('.').map(str::to_string));
                        of.extend(family.at(file, &path).iter().map(|c| vec![*c]));
                    }
                }
                of
            });
            of.collect()
        })
        .collect();
    family.steps = steps;
    (family, modules)
}
