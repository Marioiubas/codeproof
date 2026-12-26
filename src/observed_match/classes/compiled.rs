//! The classes of Java, Kotlin and C#, by their packages and imports.

use super::super::parts;
use super::{Class, Family, Parts, Steps, plain, texts};
use crate::language::Language;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Token<'t> {
    Word(&'t str),
    Text(&'t str),
    Sign(char),
    /// The end of a line, which can end a declaration in Kotlin.
    Line,
}

/// Reads a source without its comments. `lines`: ends of lines count.
fn tokens(text: &str, lines: bool) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let len = if c == '\n' {
            if lines {
                out.push(Token::Line);
            }
            1
        } else if c.is_whitespace() {
            c.len_utf8()
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(inner) = rest.strip_prefix("/*") {
            inner.find("*/").map_or(rest.len(), |i| i + 4)
        } else if let Some(inner) = rest.strip_prefix("\"\"\"") {
            let end = inner.find("\"\"\"").map_or(rest.len(), |i| i + 6);
            out.push(Token::Text(&rest[..end]));
            end
        } else if rest.starts_with("@\"") {
            // C#: a quote in it is written twice.
            let mut end = 2;
            while let Some(i) = rest[end..].find('"') {
                end += i + 1;
                if !rest[end..].starts_with('"') {
                    break;
                }
                end += 1;
            }
            out.push(Token::Text(rest.get(2..end.max(3) - 1).unwrap_or_default()));
            end
        } else if matches!(c, '"' | '\'') {
            let mut escaped = false;
            let end = rest[1..].char_indices().find(|&(_, d)| {
                let ends = !escaped && (d == c || d == '\n');
                escaped = d == '\\' && !escaped;
                ends
            });
            let end = end.map_or(rest.len(), |(i, d)| if d == '\n' { i + 1 } else { i + 2 });
            if c == '"' {
                out.push(Token::Text(rest[1..end].trim_end_matches('"')));
            }
            end
        } else if c == '`' {
            let end = rest[1..].find(['`', '\n']).map_or(rest.len(), |i| i + 2);
            out.push(Token::Word(rest[1..end].trim_end_matches(['`', '\n'])));
            end
        } else if c.is_alphanumeric() || c == '_' {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            out.push(Token::Word(&rest[..end]));
            end
        } else {
            out.push(Token::Sign(c));
            c.len_utf8()
        };
        at += len;
    }
    out
}

/// What a file says about the names in it.
#[derive(Default)]
struct Imports {
    /// The class that a name is imported for, by its whole name.
    names: HashMap<String, Vec<String>>,
    /// Packages all of whose classes are known by their names.
    all: Vec<Vec<String>>,
}

#[derive(Default)]
struct Reader {
    classes: Vec<Class>,
    /// The types that each extends, as written.
    bases: Vec<Vec<Vec<String>>>,
    /// Of the packages that a path has, how many of its parts are one.
    packages: Vec<usize>,
    files: HashMap<usize, (Language, Imports)>,
    /// `global using` of C#.
    global: Vec<Vec<String>>,
}

/// The dotted name that starts at `i`, and where it ends.
fn dotted<'t>(tokens: &[Token<'t>], mut i: usize) -> (Vec<&'t str>, usize) {
    let mut out = Vec::new();
    while let Some(Token::Word(w)) = tokens.get(i) {
        out.push(*w);
        i += 1;
        if tokens.get(i) != Some(&Token::Sign('.'))
            || !matches!(tokens.get(i + 1), Some(Token::Word(_)))
        {
            break;
        }
        i += 1;
    }
    (out, i)
}

fn owned(path: &[&str]) -> Vec<String> {
    path.iter().map(|p| (*p).to_string()).collect()
}

/// The types in the head of a class, from after its name to its body.
fn extended(head: &[Token<'_>], lang: Language) -> Vec<Vec<String>> {
    let java = lang == Language::Java;
    let mut first: Vec<Vec<String>> = Vec::new();
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut depth = 0usize;
    // Whether what comes next is a type that the class extends.
    let mut open = false;
    let mut i = 0;
    while let Some(t) = head.get(i) {
        match t {
            Token::Sign('(' | '<' | '[') => depth += 1,
            Token::Sign(')' | '>' | ']') => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            Token::Word("extends" | "implements") if java => open = true,
            Token::Word("permits") if java => break,
            Token::Word("where") if !java => break,
            Token::Sign(':') if !java => open = true,
            Token::Sign(',') if !out.is_empty() || !first.is_empty() => open = true,
            Token::Word(_) if open => {
                let (name, end) = dotted(head, i);
                // Kotlin calls the constructor of the class, and an
                // interface has none.
                let mut after = end;
                if head.get(after) == Some(&Token::Sign('<')) {
                    let mut angles = 0usize;
                    while let Some(t) = head.get(after) {
                        match t {
                            Token::Sign('<') => angles += 1,
                            Token::Sign('>') => angles -= 1,
                            _ => {}
                        }
                        after += 1;
                        if angles == 0 {
                            break;
                        }
                    }
                }
                let called = head.get(after) == Some(&Token::Sign('('));
                if lang == Language::Kotlin && called {
                    first.push(owned(&name));
                } else {
                    out.push(owned(&name));
                }
                open = false;
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    first.extend(out);
    first
}

impl Reader {
    fn read(&mut self, file: usize, lang: Language, path: &str, text: &str) {
        #[derive(Clone, Copy, PartialEq)]
        enum Around {
            Class(usize),
            Namespace(usize),
            Other,
        }
        let kotlin = lang == Language::Kotlin;
        let sharp = lang == Language::CSharp;
        let tokens = tokens(text, kotlin);
        let mut imports = Imports::default();
        let mut package: Vec<String> = Vec::new();
        let mut open: Vec<Around> = Vec::new();
        // The brackets that each block of `open` stands in.
        let mut inside: Vec<usize> = Vec::new();
        let mut round = 0usize;
        let mut facade: Option<usize> = None;
        let stem = parts(path).pop().unwrap_or_default();
        let mut called = format!("{}Kt", stem.strip_suffix(".kt").unwrap_or(stem));
        // What stands before a class: its annotations and modifiers.
        let (mut shown, mut again, mut part) = (None, false, false);
        // After a `=`, a word before a bracket is called and not declared.
        let mut value = false;
        // `("name"`
        let given = |i: usize| match tokens.get(i..i + 2) {
            Some([Token::Sign('('), Token::Text(name)]) => Some(*name),
            _ => None,
        };
        let mut i = 0;
        while let Some(&t) = tokens.get(i) {
            let here = open.last().copied();
            let outside = !open.contains(&Around::Other);
            let before = i.checked_sub(1).map(|b| tokens[b]);
            i += 1;
            match t {
                Token::Sign('(') => {
                    if round == 0
                        && !value
                        && !kotlin
                        && let Some(Around::Class(c)) = here
                    {
                        // `void name(`, `void name<T>(`.
                        let mut at = i - 1;
                        if before == Some(Token::Sign('>')) {
                            let mut angles = 0usize;
                            while at > 0 {
                                at -= 1;
                                match tokens[at] {
                                    Token::Sign('>') => angles += 1,
                                    Token::Sign('<') => angles = angles.saturating_sub(1),
                                    _ => {}
                                }
                                if angles == 0 {
                                    break;
                                }
                            }
                        }
                        let name = at.checked_sub(1).map(|n| tokens[n]);
                        let kind = at.checked_sub(2).map(|n| tokens[n]);
                        if let (
                            Some(Token::Word(name)),
                            Some(Token::Word(_) | Token::Sign('>' | ']' | '?')),
                        ) = (name, kind)
                        {
                            self.classes[c].own.insert(plain(name));
                        }
                    }
                    round += 1;
                }
                Token::Sign(')') => round = round.saturating_sub(1),
                Token::Sign('{') => {
                    open.push(Around::Other);
                    inside.resize(open.len() - 1, 0);
                    inside.push(round);
                    // `@ValueSource(ints = {1, 2})` is before the class still.
                    if round == 0 {
                        (shown, again, part, value) = (None, false, false, false);
                    }
                    round = 0;
                }
                Token::Sign('}') => {
                    if let Some(Around::Namespace(n)) = open.pop() {
                        package.truncate(n);
                    }
                    round = inside.get(open.len()).copied().unwrap_or(0);
                    inside.truncate(open.len());
                    if round == 0 {
                        (shown, again, part, value) = (None, false, false, false);
                    }
                }
                Token::Sign(';') => (shown, again, part, value) = (None, false, false, false),
                Token::Sign('=') if round == 0 => value = true,
                Token::Line if round == 0 => value = false,
                Token::Word("DisplayName")
                    if before == Some(Token::Sign('@')) && given(i).is_some() =>
                {
                    let name = given(i).unwrap_or_default();
                    shown = Some(plain(&name.replace("\\\"", "\"")));
                }
                Token::Word("ParameterizedClass" | "ClassTemplate") => again = true,
                Token::Word("partial") if sharp => part = true,
                Token::Word("JvmName") if open.is_empty() && given(i).is_some() => {
                    let name = given(i).unwrap_or_default();
                    called = name.to_string();
                }
                Token::Word("package") if open.is_empty() && !sharp => {
                    let (name, end) = dotted(&tokens, i);
                    package = owned(&name);
                    i = end;
                }
                Token::Word("namespace") if sharp && outside => {
                    let (name, end) = dotted(&tokens, i);
                    let n = package.len();
                    package.extend(owned(&name));
                    i = end;
                    if tokens.get(i) == Some(&Token::Sign('{')) {
                        open.push(Around::Namespace(n));
                        i += 1;
                    }
                }
                Token::Word("import") if open.is_empty() && !sharp => {
                    let is_static = tokens.get(i) == Some(&Token::Word("static"));
                    let (name, end) = dotted(&tokens, i + usize::from(is_static));
                    i = end;
                    let mut name = owned(&name);
                    if tokens.get(i..i + 2) == Some(&[Token::Sign('.'), Token::Sign('*')]) {
                        // Of a static one, the class of the members.
                        imports.all.push(name);
                        i += 2;
                        continue;
                    }
                    let mut own = name.last().cloned().unwrap_or_default();
                    if let Some([Token::Word("as"), Token::Word(other)]) = tokens.get(i..i + 2) {
                        own = (*other).to_string();
                        i += 2;
                    }
                    if is_static {
                        name.pop();
                        own = name.last().cloned().unwrap_or_default();
                    }
                    imports.names.insert(own, name);
                }
                Token::Word("using") if sharp && outside && here != Some(Around::Other) => {
                    let is_static = tokens.get(i) == Some(&Token::Word("static"));
                    let (name, end) = dotted(&tokens, i + usize::from(is_static));
                    let global = before == Some(Token::Word("global"));
                    i = end;
                    if tokens.get(i) == Some(&Token::Sign('=')) {
                        let (of, end) = dotted(&tokens, i + 1);
                        i = end;
                        imports.names.insert(name.concat(), owned(&of));
                    } else if global {
                        self.global.push(owned(&name));
                    } else {
                        imports.all.push(owned(&name));
                    }
                }
                Token::Word("fun") if kotlin && round == 0 => {
                    // `fun <T> Store.saves(`: the last name before it.
                    let mut angles = 0usize;
                    let mut name = None;
                    for t in &tokens[i..tokens.len().min(i + 200)] {
                        match t {
                            Token::Sign('<') => angles += 1,
                            Token::Sign('>') => angles = angles.saturating_sub(1),
                            Token::Word(w) if angles == 0 => name = Some(*w),
                            Token::Sign('(' | '{' | '=') if angles == 0 => break,
                            _ => {}
                        }
                    }
                    let class = match here {
                        Some(Around::Class(c)) => Some(c),
                        None => Some(*facade.get_or_insert_with(|| {
                            let mut path = package.clone();
                            path.push(called.clone());
                            self.bases.push(Vec::new());
                            self.packages.push(package.len());
                            self.classes.push(Class {
                                file,
                                path,
                                facade: true,
                                ..Class::default()
                            });
                            self.classes.len() - 1
                        })),
                        _ => None,
                    };
                    if let Some((c, name)) = class.zip(name) {
                        self.classes[c].own.insert(plain(name));
                    }
                }
                Token::Word("class" | "interface" | "record" | "enum" | "struct" | "object")
                    if round == 0
                        && outside
                        && !value
                        && !matches!(before, Some(Token::Sign('.' | ':')))
                        && matches!(tokens.get(i), Some(Token::Word(name))
                            if !matches!(*name, "class" | "interface" | "struct")) =>
                {
                    let Some(&Token::Word(name)) = tokens.get(i) else {
                        break;
                    };
                    i += 1;
                    // Its head: to the body, or the end of the line.
                    let start = i;
                    let mut depth = 0usize;
                    let mut body = false;
                    while let Some(t) = tokens.get(i) {
                        match t {
                            Token::Sign('(') => depth += 1,
                            Token::Sign(')') => depth = depth.saturating_sub(1),
                            Token::Sign('{') if depth == 0 => {
                                body = true;
                                break;
                            }
                            Token::Sign(';' | '}') if depth == 0 => break,
                            Token::Line if depth == 0 => {
                                let goes_on = |t: Option<&Token<'_>>| {
                                    matches!(t, Some(Token::Sign(':' | ',' | '{' | '(')))
                                };
                                let mut after = tokens[i..].iter();
                                let next = after.find(|t| **t != Token::Line);
                                let last = tokens[start..i].iter().rev();
                                let last = last.clone().find(|t| **t != Token::Line);
                                if !goes_on(next)
                                    && !goes_on(
                                        last.filter(|t| !matches!(t, Token::Sign('{' | '('))),
                                    )
                                {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                    let mut path = match here {
                        Some(Around::Class(c)) => self.classes[c].path.clone(),
                        _ => package.clone(),
                    };
                    path.push(name.to_string());
                    if let Some(Around::Class(c)) = here {
                        self.classes[c].own.insert(name.to_string());
                    }
                    self.bases.push(extended(&tokens[start..i], lang));
                    self.packages.push(package.len());
                    self.classes.push(Class {
                        file,
                        path,
                        shown: shown.take(),
                        again,
                        part,
                        ..Class::default()
                    });
                    (again, part) = (false, false);
                    if body {
                        open.push(Around::Class(self.classes.len() - 1));
                        i += 1;
                    }
                }
                _ => {}
            }
        }
        self.files.insert(file, (lang, imports));
    }
}

/// Finds the classes that the written types mean.
struct Types<'a> {
    family: &'a Family,
    reader: &'a Reader,
    whole: HashMap<Vec<String>, Vec<usize>>,
    files: &'a [String],
}

impl Types<'_> {
    /// Where the packages of its file start: the directory that has them.
    fn source_root(&self, class: usize) -> Vec<&str> {
        let c = &self.family.all[class];
        let mut dir = parts(&self.files[c.file]);
        dir.pop();
        for p in c.path[..self.reader.packages[class]].iter().rev() {
            if dir.last() != Some(&p.as_str()) {
                break;
            }
            dir.pop();
        }
        dir
    }

    /// The classes of this whole name. Of several modules that have one, the
    /// module of `from` is nearest to it.
    fn whole(&self, path: &[String], from: usize) -> Vec<Parts> {
        let all = self.whole.get(path).cloned().unwrap_or_default();
        let of = self.family.as_classes(all);
        if of.len() > 1 {
            let own = self.source_root(from);
            let mut near = of.iter().filter(|p| self.source_root(p[0]) == own);
            if let (Some(one), None) = (near.next(), near.next()) {
                return vec![one.clone()];
            }
        }
        of
    }

    /// What the type `name` means in the declaration of `class`.
    fn find(&self, class: usize, name: &[String]) -> Vec<Parts> {
        let (Some(first), Some(last)) = (name.first(), name.last()) else {
            return Vec::new();
        };
        let c = &self.family.all[class];
        let (lang, imports) = &self.reader.files[&c.file];
        let package = self.reader.packages[class];
        let other = |of: Vec<Parts>| -> Vec<Parts> {
            of.into_iter().filter(|p| !p.contains(&class)).collect()
        };
        let within = |n: usize| {
            let path = [&c.path[..n], name].concat();
            Some(other(self.whole(&path, class))).filter(|of| !of.is_empty())
        };
        // In the classes around it, then by an import, in its package, by an
        // import of a whole package, and by its whole name.
        for n in (package + 1..c.path.len()).rev() {
            if let Some(of) = within(n) {
                return of;
            }
        }
        if let Some(whole) = imports.names.get(first) {
            let path = [&whole[..], &name[1..]].concat();
            return self.whole(&path, class);
        }
        let outer = if *lang == Language::CSharp {
            1
        } else {
            package
        };
        for n in (outer..=package).rev() {
            if let Some(of) = within(n) {
                return of;
            }
        }
        let global = self
            .reader
            .global
            .iter()
            .filter(|_| *lang == Language::CSharp);
        let mut out: Vec<Parts> = Vec::new();
        for p in imports.all.iter().chain(global) {
            for of in self.whole(&[&p[..], name].concat(), class) {
                if !out.contains(&of) {
                    out.push(of);
                }
            }
        }
        if out.is_empty() {
            out = other(self.whole(name, class));
        }
        if out.is_empty() {
            // The project has the name once.
            let all = self.family.called(last).iter().copied();
            let of = all.filter(|&o| o != class && self.family.all[o].path.ends_with(name));
            out = self.family.as_classes(of.collect());
        }
        out
    }
}

/// Reads the Java, Kotlin and C# files among `files`.
pub(super) fn read(root: &Path, files: &[String]) -> Family {
    let mut reader = Reader::default();
    let langs = [Language::Java, Language::Kotlin, Language::CSharp];
    for (i, lang, text) in texts(root, files, &langs) {
        reader.read(i, lang, &files[i], &text);
    }
    let mut family = Family::new(std::mem::take(&mut reader.classes));
    let mut whole: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, c) in family.all.iter().enumerate().filter(|(_, c)| !c.facade) {
        whole.entry(c.path.clone()).or_default().push(i);
    }
    let types = Types {
        family: &family,
        reader: &reader,
        whole,
        files,
    };
    let steps: Vec<Steps> = reader
        .bases
        .iter()
        .enumerate()
        .map(|(i, bases)| bases.iter().map(|b| types.find(i, b)).collect())
        .collect();
    family.steps = steps;
    family
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kotlin_class_needs_no_body() {
        let text = "class A : B(C())\nclass D(\n    private val e: E,\n) : F(e)\n\n@Tag(\"x\")\nclass G :\n    H() {\n    fun i() {}\n}\nobject J : K()";
        let mut reader = Reader::default();
        reader.read(0, Language::Kotlin, "A.kt", text);
        let found = reader.classes.iter().zip(&reader.bases);
        let found: Vec<(&str, String)> = found
            .map(|(c, b)| (c.name(), b.concat().join(" ")))
            .collect();
        let expected = [("A", "B"), ("D", "F"), ("G", "H"), ("J", "K")];
        assert_eq!(found, expected.map(|(n, b)| (n, b.to_string())));
        assert!(reader.classes[2].own.contains("i"));
    }
}
