//! What a body hands to the tested code and does not call itself: an object
//! of a class of the tests, or what a variable of the tests holds.
//!
//! `Do(wantStore{t: t, want: 6}, 10)` checks when the tested code calls the
//! `Put` of that store. Nobody sees here whether it does, so what the methods
//! of such an object can do to the test makes the subtest one of which it is
//! not known whether it checks: never one that checks, and never one that
//! certainly does not.
//!
//! What a body has is found by the names in its text. A name of which only a
//! method is called, `kit.left(6)`, hands nothing over: that call is followed.

use super::inert::{Span, named, span};
use super::subtest_changes::{Changes, FILE};
use super::subtest_checks::Helpers;
use crate::language::Language;
use std::collections::HashMap;
use tree_sitter::Node;

/// The declarations of a file that can stand for something with methods.
#[derive(Default)]
pub(super) struct Made<'s> {
    /// The bodies of classes and objects, in the order in which they begin.
    classes: Vec<Span>,
    /// The classes, objects and enums, and in Go the methods of each type.
    types: HashMap<&'s str, Vec<Span>>,
    /// The variables, and whether each is one of the file or of a class.
    variables: HashMap<&'s str, Vec<(Span, bool)>>,
    /// Where a class extends another one, or a struct of Go has a type in it,
    /// and which: what it does not have itself is done by that.
    embeds: Vec<(usize, &'s str)>,
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    &source[n.byte_range()]
}

fn name_of<'t>(n: Node<'t>) -> Option<Node<'t>> {
    n.child_by_field_name("name").or_else(|| {
        let is = |c: &Node<'_>| matches!(c.kind(), "type_identifier" | "simple_identifier");
        named(n).into_iter().find(is)
    })
}

/// What a declaration gives a name, and the name.
fn variables<'t>(n: Node<'t>, depth: usize, source: &str, out: &mut Vec<(Node<'t>, Node<'t>)>) {
    let field = |f: &str| n.child_by_field_name(f);
    match n.kind() {
        "export_statement"
        | "expression_statement"
        | "lexical_declaration"
        | "variable_declaration"
        | "var_declaration"
        | "var_spec_list"
        | "field_declaration"
        | "local_variable_declaration"
            if depth < 4 =>
        {
            for c in named(n) {
                variables(c, depth + 1, source, out);
            }
        }
        "variable_declarator" => {
            out.extend(field("name").zip(field("value")));
        }
        // `var store wantStore`: an empty one.
        "var_spec" => out.extend(field("name").zip(field("value").or(field("type")))),
        "field_definition" | "public_field_definition" => {
            out.extend(field("property").or(field("name")).zip(field("value")));
        }
        "short_var_declaration"
        | "assignment"
        | "assignment_expression"
        | "assignment_statement" => {
            let Some((left, right)) = field("left").zip(field("right")) else {
                return;
            };
            match left.kind() {
                "expression_list" => {
                    let names = named(left).into_iter();
                    out.extend(names.map(|name| (name, right)));
                }
                // `self.gateway = Four()`
                "attribute" | "member_expression" | "field_access" | "navigation_expression" => {
                    let of = left.named_child(0);
                    let own = of.is_some_and(|o| matches!(text(o, source), "this" | "self"));
                    out.extend(named(left).pop().filter(|_| own).map(|name| (name, right)));
                }
                _ => out.push((left, right)),
            }
        }
        // Kotlin: `val held = Four()`, `val six get() = …`.
        "property_declaration" => {
            let parts = named(n);
            let of = parts.iter().find(|c| c.kind() == "variable_declaration");
            let name = of.and_then(|v| named(*v).first().copied());
            out.extend(name.zip(parts.last().copied().filter(|v| Some(v) != of)));
        }
        _ => {}
    }
}

impl<'s> Made<'s> {
    /// Notes what `n` declares; called for every node in document order.
    pub fn note(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        if matches!(
            n.kind(),
            "object"
                | "object_literal"
                | "class_body"
                | "enum_body"
                | "enum_class_body"
                | "class_definition"
        ) && n.is_named()
        {
            self.classes.push(span(n));
        }
        match n.kind() {
            "method_declaration" if language == Language::Go => {
                let of = n.child_by_field_name("receiver").map(named);
                let of = of.and_then(|r| r.first()?.child_by_field_name("type"));
                if let Some(of) = of {
                    let name = text(of, source).trim_start_matches(['*', '(', ' ']);
                    let name = name.split(['[', ')']).next().unwrap_or(name);
                    self.types.entry(name).or_default().push(span(n));
                }
            }
            "type_spec" => {
                let of = n.child_by_field_name("type");
                let Some(of) = of.filter(|t| t.kind() == "struct_type") else {
                    return;
                };
                let fields = named(of).into_iter().flat_map(named);
                let inner = fields.filter(|f| f.child_by_field_name("name").is_none());
                let mut has = false;
                for f in inner.filter(|f| f.kind() == "field_declaration") {
                    let Some(ty) = f.child_by_field_name("type") else {
                        continue;
                    };
                    let ty = text(ty, source).trim_start_matches('*');
                    if !ty.starts_with("sync.") {
                        has = true;
                        self.embeds.push((f.start_byte(), ty));
                    }
                }
                if let Some(name) = n.child_by_field_name("name").filter(|_| has) {
                    let of = self.types.entry(text(name, source)).or_default();
                    of.push(span(n));
                }
            }
            "class_declaration"
            | "abstract_class_declaration"
            | "class_definition"
            | "class"
            | "object_declaration"
            | "record_declaration"
            | "enum_declaration"
            | "interface_declaration" => {
                let bases = n.child_by_field_name("superclasses");
                for of in bases.map(named).into_iter().flatten() {
                    let name = text(of, source);
                    let name = name.rsplit('.').next().unwrap_or(name);
                    let plain = ["object", "Protocol", "ABC", "Generic"];
                    if of.kind() != "keyword_argument" && !plain.contains(&name) {
                        self.embeds.push((of.start_byte(), name));
                    }
                }
                if let Some(name) = name_of(n).filter(|_| n.is_named()) {
                    let of = self.types.entry(text(name, source)).or_default();
                    of.push(span(n));
                }
            }
            // `class Fake extends Base`, `class Fake : Base()`, `class Fake(Base)`
            "class_heritage" | "superclass" | "delegation_specifier" => {
                let of = named(n).into_iter().find(|c| c.kind() != "comment");
                // An interface has nothing in it, and in Kotlin no brackets.
                let kotlin = n.kind() == "delegation_specifier";
                let of = of.filter(|c| match kotlin {
                    true => c.kind() == "constructor_invocation",
                    false => c.kind() != "implements_clause",
                });
                if let Some(of) = of {
                    let name = text(of, source).trim_start_matches("extends").trim();
                    let name = name.split(['<', '(', ' ']).next().unwrap_or(name);
                    let name = name.rsplit('.').next().unwrap_or(name);
                    self.embeds.push((n.start_byte(), name));
                }
            }
            "program" | "module" | "source_file" | "class_body" | "enum_body_declarations" => {
                for c in named(n) {
                    self.note_variables(c, true, source);
                }
            }
            "lexical_declaration"
            | "variable_declaration"
            | "short_var_declaration"
            | "var_declaration"
            | "assignment"
            | "assignment_statement"
            | "local_variable_declaration"
            | "property_declaration" => {
                self.note_variables(n, false, source);
            }
            // `this.gateway = new Four()`
            "assignment_expression" => self.note_variables(n, false, source),
            _ => {}
        }
    }

    fn note_variables(&mut self, n: Node<'_>, outer: bool, source: &'s str) {
        let mut all = Vec::new();
        variables(n, 0, source, &mut all);
        for (name, value) in all {
            let kind = value.kind();
            // A number has no methods, and a name those of what it stands for.
            let is_name = matches!(kind, "identifier" | "simple_identifier" | "type_identifier");
            let nothing = value.named_child_count() == 0 && !is_name;
            if nothing || kind.contains("string") || text(name, source) == "_" {
                continue;
            }
            let own = name.kind().contains("property")
                || n.kind() == "assignment" && {
                    let left = n.child_by_field_name("left");
                    left.is_some_and(|l| l.kind() == "attribute")
                };
            let of = self.variables.entry(text(name, source)).or_default();
            let new = (span(value), outer || own);
            match of.last_mut() {
                // One of a file is met once more by itself.
                Some(last) if last.0 == new.0 => last.1 |= new.1,
                _ => of.push(new),
            }
        }
    }

    /// To be called when every node was noted: what a hook gives to a variable
    /// of the file (`gateway = { … }`) is one of the file.
    pub fn finish(&mut self, changes: &Changes<'_>) {
        for (name, all) in &mut self.variables {
            for (value, outer) in all.iter_mut().filter(|v| !v.1) {
                *outer = changes.scope(name, value.0) == FILE;
            }
        }
    }

    /// Where the types of this name, or their methods, are.
    pub fn types(&self, name: &str) -> &[Span] {
        self.types.get(name).map_or(&[], Vec::as_slice)
    }

    /// What the variables of this name hold: of the file or a class, or
    /// declared inside `within`.
    pub fn variables(&self, name: &str, within: Span) -> impl Iterator<Item = Span> + '_ {
        let all = self.variables.get(name).into_iter().flatten();
        let seen = move |s: Span, outer: bool| outer || within.0 <= s.0 && s.1 <= within.1;
        all.filter(move |(s, outer)| seen(*s, *outer))
            .map(|(s, _)| *s)
    }

    /// The innermost class around `of`.
    pub fn around(&self, of: Span) -> Option<Span> {
        const MOST_BEFORE: usize = 200;
        let before = self.classes.partition_point(|c| c.0 < of.0);
        let near = self.classes[..before].iter().rev().take(MOST_BEFORE);
        near.copied().find(|c| of.1 <= c.1)
    }

    /// What the classes and structs inside `of` are made of.
    pub fn embeds(&self, of: Span) -> &[(usize, &'s str)] {
        let first = self.embeds.partition_point(|(at, _)| *at < of.0);
        let last = self.embeds.partition_point(|(at, _)| *at < of.1);
        &self.embeds[first..last.max(first)]
    }
}

/// What a method calls the object that it belongs to.
pub(super) struct Own<'s> {
    /// Go: `k`, and its type.
    name: Option<&'s str>,
    pub ty: Option<&'s str>,
    words: &'static [&'static str],
}

impl Own<'_> {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.name.into_iter().chain(self.words.iter().copied())
    }
}

/// How the function in `text` calls the object that it is a method of.
pub(super) fn own<'s>(language: Language, text: &'s str) -> Own<'s> {
    let mut own = Own {
        name: None,
        ty: None,
        words: match language {
            Language::Go => &[],
            Language::Python => &["self"],
            _ => &["this"],
        },
    };
    let receiver = text
        .strip_prefix("func (")
        .and_then(|t| t.split(')').next());
    if let Some((name, ty)) = receiver
        .filter(|_| language == Language::Go)
        .and_then(|r| r.split_once(' '))
    {
        let ty = ty.trim_start_matches([' ', '*']);
        own.name = Some(name);
        own.ty = ty.split('[').next();
    }
    own
}

/// A name in the text of a body that may be handed to someone.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mention<'s> {
    pub name: &'s str,
    /// Of what it is a member: `fakes.NEVER`, `self.gateway`.
    pub of: Option<&'s str>,
    /// It is called: `Fake(4)`, `new Fake()`.
    pub called: bool,
    pub used: Used,
    /// Where it stands in the text.
    pub at: usize,
}

impl<'s> Mention<'s> {
    /// An object of a class.
    pub fn class(name: &'s str) -> Self {
        Mention {
            name,
            of: None,
            called: true,
            used: Used::Whole,
            at: 0,
        }
    }
}

/// What is done with a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Used {
    /// It may be handed to someone.
    Whole,
    /// A method of something that it has is called: `group.kit.left(6)`.
    Inner,
    /// Only a method of it is called.
    Method,
    /// It is given a value, or it is a key.
    Set,
}

/// The names in `text`: each once, and where a method is called every time.
pub(super) fn mentions<'s>(language: Language, text: &'s str, own: &Own<'_>) -> Vec<Mention<'s>> {
    let bytes = text.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    let python = language == Language::Python;
    let mut out: Vec<Mention<'s>> = Vec::new();
    let mut known = std::collections::HashSet::new();
    let mut last: Option<(usize, usize)> = None;
    let mut at = head_of(language, text);
    while at < bytes.len() {
        let b = bytes[at];
        let rest = &text.as_bytes()[at..];
        if b == b'"' || b == b'\'' || b == b'`' {
            at = after_string(bytes, at);
            continue;
        }
        if rest.starts_with(b"//") && !python || b == b'#' && python {
            at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with(b"/*") && !python {
            let end = rest.windows(2).position(|w| w == b"*/");
            at += end.map_or(rest.len(), |e| e + 2);
            continue;
        }
        if !is_word(b) {
            at += 1;
            continue;
        }
        let end = at + rest.iter().position(|b| !is_word(*b)).unwrap_or(rest.len());
        let of = last.filter(|(_, to)| text[*to..at].trim() == "." || &text[*to..at] == "?.");
        let mention = Mention {
            name: &text[at..end],
            of: of.map(|(from, to)| &text[from..to]),
            called: next(bytes, end) == b'(',
            used: Used::Whole,
            at,
        };
        last = Some((at, end));
        let start = at;
        at = end;
        let digit = b.is_ascii_digit();
        if digit || known.contains(&(mention.name, mention.of, Used::Whole)) {
            continue;
        }
        let itself = mention.of.is_none() && own.names().any(|n| n == mention.name);
        let used = match itself {
            true if is_itself_only_used(text, (start, end)) => Used::Method,
            true => Used::Whole,
            false => use_of(bytes, (start, end), mention.called),
        };
        let new = known.insert((mention.name, mention.of, used));
        if new || matches!(used, Used::Inner | Used::Method) {
            out.push(Mention { used, ..mention });
        }
    }
    out
}

/// Whether an object does nothing with itself but use what it has (`k.n += 1`),
/// or gives itself to who called it (`return k`), where it is followed.
fn is_itself_only_used(text: &str, (start, end): (usize, usize)) -> bool {
    let before = text[..start].trim_end();
    let after = text[end..].trim_start();
    // `def charge(self, cents)`
    let head = before.strip_suffix('(').is_some_and(|b| {
        let mut words = b.rsplit(|c: char| c.is_whitespace());
        words.next().is_some_and(|n| !n.is_empty()) && words.next() == Some("def")
    });
    head || before.ends_with("return") && !after.starts_with([',', '='])
        || after.starts_with('.')
        || after.starts_with("?.")
        || after.starts_with("::")
}

/// Where the body of a function begins, and 0 for all else: what its receiver
/// and its parameters are is said by who gives them.
fn head_of(language: Language, text: &str) -> usize {
    let line = text.split('{').next().unwrap_or("");
    let function = match language {
        Language::Go => text.starts_with("func"),
        Language::Kotlin => line.split(['(', '=']).next().is_some_and(|l| {
            let mut words = l.split_whitespace();
            words.any(|w| w == "fun")
        }),
        // `static Fake make(Fake inner) {`
        Language::Java => {
            let head = line.split('(').next().unwrap_or("");
            let kinds = ["class", "record", "enum", "interface", "new", "->", "="];
            line.contains('(')
                && !head.split_whitespace().any(|w| kinds.contains(&w))
                && head.split_whitespace().count() > 1
        }
        _ => false,
    };
    if !function {
        return 0;
    }
    let (mut depth, mut before) = (0usize, "");
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '=' if depth == 0 && language == Language::Kotlin => return i,
            '{' => {
                before = text[..i].trim_end();
                // `func(v interface{}) struct{ n int } {`
                let of_type = before.ends_with("interface") || before.ends_with("struct");
                if depth == 0 && !of_type {
                    return i;
                }
            }
            _ => {}
        }
    }
    before.len()
}

/// The byte behind the string that begins at `at`, or behind its mark when
/// it does not end where one has to.
fn after_string(bytes: &[u8], at: usize) -> usize {
    let mark = bytes[at];
    if bytes[at..].starts_with(&[mark; 3]) && mark != b'`' {
        let end = bytes[at + 3..].windows(3).position(|w| w == [mark; 3]);
        return end.map_or(bytes.len(), |e| at + 3 + e + 3);
    }
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if mark != b'`' => i += 1,
            b'\n' if mark != b'`' => return at + 1,
            b if b == mark => return i + 1,
            _ => {}
        }
        i += 1;
    }
    at + 1
}

/// The first byte from `at` on that is no blank.
fn next(bytes: &[u8], at: usize) -> u8 {
    let mut of = bytes[at..].iter().copied();
    of.find(|b| !matches!(b, b' ' | b'\t')).unwrap_or(0)
}

/// Whether a name that ends at `end` is there for a method of it that is
/// called, `kit.left(6)`, `new Kit(4).left(6)`, or for a value that it is
/// given, or as a key: `kit = …`, `kit: …`.
fn use_of(bytes: &[u8], (start, mut end): (usize, usize), called: bool) -> Used {
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    let skip = |mut i: usize| {
        while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        i
    };
    if !called {
        let i = skip(end);
        let two = &bytes[i..(i + 2).min(bytes.len())];
        // `quick ? never : idle`
        let before = bytes[..start].iter().rev();
        let either = before.copied().find(|b| !b.is_ascii_whitespace()) == Some(b'?');
        if matches!(two.first(), Some(b'=')) && !matches!(two, b"==" | b"=>")
            || matches!(two.first(), Some(b':')) && two != b"::" && !either
        {
            return Used::Set;
        }
    } else {
        // Behind the bracket that closes the call.
        let mut depth = 0usize;
        let mut i = skip(end);
        loop {
            match bytes.get(i) {
                None => return Used::Whole,
                Some(b'"' | b'\'' | b'`') => {
                    i = after_string(bytes, i);
                    continue;
                }
                Some(b'(' | b'[' | b'{') => depth += 1,
                Some(b')' | b']' | b'}') => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
        end = i;
    }
    let mut i = skip(end);
    if !matches!(bytes.get(i), Some(b'.')) {
        return Used::Whole;
    }
    let mut found = Used::Method;
    loop {
        i = skip(i + 1);
        let from = i;
        while bytes.get(i).copied().is_some_and(is_word) {
            i += 1;
        }
        if i == from {
            return Used::Whole;
        }
        match next(bytes, i) {
            b'(' => return found,
            b'.' if skip(i) < bytes.len() => {
                i = skip(i);
                found = Used::Inner;
            }
            _ => return Used::Whole,
        }
    }
}

/// Where a mention may be declared in another file: by the types, and the
/// values, that the tests of the project have.
pub(super) fn elsewhere<'f>(
    helpers: &Helpers<'f>,
    file: usize,
    m: &Mention<'_>,
    package: impl Fn(usize) -> bool,
    source: &str,
) -> Vec<(usize, bool)> {
    let go = helpers.language == Language::Go;
    let own = |of: Option<&str>| of.is_none_or(|o| matches!(o, "this" | "self"));
    let mut out = Vec::new();
    for &(other, is_type) in helpers.declared_in_tests(m.name) {
        // Go: the methods of a type can stand in another file than it.
        if other == file && !(go && is_type) {
            continue;
        }
        let near = other == file || package(other);
        let sees = match (go, is_type) {
            // `kit.Store{…}`
            (true, _) => near && m.of.is_none() || !near && !own(m.of),
            (false, true) => true,
            // `import { never } from "./fakes.js"`
            (false, false) => {
                let jvm = matches!(helpers.language, Language::Kotlin | Language::Java);
                jvm || super::subtests::has_word(source, helpers.stem(other))
            }
        };
        if sees && !out.contains(&(other, is_type)) {
            out.push((other, is_type));
        }
    }
    out
}
