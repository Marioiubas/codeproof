//! What one file defines and what it calls, by scope, so that a call can be
//! judged by the definition it names ([`super::nearest`]) and not by any
//! function of the package that shares its name.
//!
//! A file is a tree of scopes: the file, its types (classes, objects, Rust
//! modules, RSpec groups), its functions and Kotlin's lambdas. Each holds the
//! functions it declares, what a function does being worked out by the
//! language's own reader ([`Judged`]), and the variables whose type is shown.

use super::assertion::Family;
use super::helpers::{as_written, receiver_as_written};
use super::owners::LONGEST;
use super::*;
use std::rc::Rc;

/// Any number of arguments, or a number that was not counted.
pub(crate) const ANY: u8 = u8::MAX;

/// What the reader of a language found in the body of a function.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Judged {
    /// It asserts by its own code.
    pub asserts: bool,
    /// What it calls that is an assertion going by its name: one unless the
    /// function it names is known, and cannot fail.
    pub named: BTreeSet<String>,
    /// How it can fail a test ([`super::helpers::FileHelpers::fails_by`]), as
    /// written; `None` where a language does not credit names.
    pub ways: Option<BTreeSet<String>>,
    /// What it calls, as written, and with how many arguments.
    pub calls: BTreeSet<(String, u8)>,
    /// Python: it catches what a function it wraps raises, and goes on.
    pub swallows: bool,
}

impl Judged {
    /// For the languages where a name earns nothing: what is not known to
    /// assert has no `ways` to look into.
    pub(crate) fn plain(asserts: bool, sites: BTreeSet<String>) -> Self {
        Self {
            asserts,
            calls: sites.into_iter().map(|s| (s, ANY)).collect(),
            ..Self::default()
        }
    }
}

/// The verdict on the definition a call names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Verdict {
    /// Calling it checks something.
    pub asserts: bool,
    /// Something in it can fail a test: not for an `assertPaid` left empty.
    pub fails: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Kind {
    #[default]
    File,
    /// A class, an object, a trait, an RSpec group: its functions are
    /// members.
    Type,
    /// An inline Rust module: a scope that does not see the one around it.
    Module,
    Function,
    /// A lambda of Kotlin's, which may have a receiver.
    Lambda,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Scope {
    pub kind: Kind,
    /// The name of a type or a module.
    pub name: String,
    pub parent: u32,
    /// What a type extends, or a module opens; for a lambda, the callee it is
    /// given to and that call's first argument.
    pub bases: Vec<String>,
    pub names: BTreeMap<String, Vec<u32>>,
    /// Variables, and what shows their type: see [`shown`].
    pub vars: BTreeMap<String, String>,
    pub types: BTreeMap<String, Vec<u32>>,
    /// An abstract class, a trait: what is called on it is a function of a
    /// type that extends it, where that has one.
    pub partial: bool,
}

/// A parameter that nothing is known of.
pub(crate) const PARAM: &str = "@";

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Def {
    /// The scope its body is in: for an alias, the one it is written in.
    pub scope: u32,
    /// The least and the most arguments it takes.
    pub takes: (u8, u8),
    pub judged: Option<Judged>,
    /// What shows the type of what it returns.
    pub returns: String,
    /// It is another name for this function: `same = check`.
    pub of: String,
    /// Python: its decorators.
    pub decorators: Vec<String>,
    /// Python: a generator, whose body runs only when it is asked for a value.
    pub lazy: bool,
    /// Python: a pytest fixture.
    pub fixture: bool,
    /// Defined under a condition, beside others.
    unsure: bool,
    /// An extension function: called on a value of another type.
    pub extension: bool,
    /// Kotlin: the receiver of the function it takes, `Robot` in `f:
    /// Robot.() -> Unit`.
    pub gives: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Call {
    pub span: (u32, u32),
    pub callee: String,
    pub args: u8,
    pub scope: u32,
    /// A statement of its own: what it returns is dropped.
    pub alone: bool,
    /// Python: what a `with` enters.
    pub entered: bool,
}

/// What a file defines and calls.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Defs {
    pub(crate) family: Option<Family>,
    pub(crate) scopes: Vec<Scope>,
    pub(crate) defs: Vec<Def>,
    pub(crate) calls: Vec<Call>,
    /// JavaScript: what the module exports, where that is not a function of
    /// the file under its own name.
    pub(crate) exports: BTreeMap<String, Vec<u32>>,
    /// Go: the package clause.
    pub(crate) clause: String,
}

/// The key of a function in a table of [`Judged`]: where its body starts, or
/// where it does itself when it need not have one (Ruby).
pub(crate) fn key(function: Node<'_>, body: Option<Node<'_>>) -> usize {
    body.unwrap_or(function).start_byte()
}

/// How a type is written down for [`super::nearest`]: `:Robot`; an
/// expression that makes one is kept as it is.
fn shown(ty: &str) -> String {
    let ty = ty.trim().trim_start_matches([':', '&', '*', '?']).trim();
    let ty = ty.strip_prefix("mut ").unwrap_or(ty);
    if ty.is_empty() {
        String::new()
    } else {
        format!(":{}", short(ty))
    }
}

fn short(text: &str) -> String {
    if text.len() > LONGEST {
        String::new()
    } else {
        as_written(text)
    }
}

/// The types a list of supertypes names, with their packages.
fn supertypes(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '<' | '(' | '{' => depth += 1,
            '>' | ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
        .split(|c: char| c == ',' || c == ':' || c.is_whitespace())
        .filter(|n| {
            let last = n.rsplit('.').next().unwrap_or(n);
            last.starts_with(char::is_uppercase)
        })
        .map(str::to_string)
        .collect()
}

#[derive(Clone)]
struct At {
    scope: u32,
    /// Under an `if` or a `try`.
    unsure: bool,
    /// The decorators of a Python function.
    decorators: Option<Rc<[String]>>,
    /// The name the next function or object gets from what holds it.
    given: Option<Rc<str>>,
    /// The scope it is declared in, when that is not the one it is in.
    into: Option<u32>,
    /// It is exported under `given`, not declared.
    exported: bool,
    /// Kotlin: the call the next lambda is given to.
    call: Option<Rc<[String]>>,
    alone: bool,
    entered: bool,
}

struct Reader<'s> {
    d: Defs,
    source: &'s str,
    judged: BTreeMap<usize, Judged>,
    family: Family,
    /// Scopes of functions whose calls are to be read from the walk.
    derived: BTreeMap<u32, u32>,
    /// The definition whose body each scope is.
    body_of: BTreeMap<u32, u32>,
}

/// How many scopes out a name is looked for: none is nested deeper by hand.
pub(crate) const DEEPEST: usize = 256;

impl Defs {
    /// Reads a file, given what the reader of its language found in each
    /// function.
    pub(crate) fn read(
        family: Family,
        root: Node<'_>,
        source: &str,
        judged: BTreeMap<usize, Judged>,
    ) -> Self {
        let mut r = Reader {
            d: Defs {
                family: Some(family),
                scopes: vec![Scope::default()],
                ..Defs::default()
            },
            source,
            judged,
            family,
            derived: BTreeMap::new(),
            body_of: BTreeMap::new(),
        };
        let start = At {
            scope: 0,
            unsure: false,
            decorators: None,
            given: None,
            into: None,
            exported: false,
            call: None,
            alone: false,
            entered: false,
        };
        crate::walk::preorder_with(root, start, |n, at| r.node(n, at));
        let Reader { mut d, derived, .. } = r;
        // A lambda calls what is called in it.
        for c in &d.calls {
            if let Some(def) = derived.get(&c.scope)
                && let Some(j) = &mut d.defs[*def as usize].judged
            {
                j.calls.insert((c.callee.clone(), c.args));
            }
        }
        d
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.defs.is_empty() && self.scopes.iter().all(|s| s.types.is_empty())
    }
}

/// The arguments of a call, and one more for a lambda written after them.
pub(crate) fn count_args(args: Option<Node<'_>>, trailing: bool) -> u8 {
    let n = args.map_or(0, |a| {
        let mut w = a.walk();
        a.named_children(&mut w)
            .filter(|c| !c.kind().contains("comment"))
            .count()
    });
    u8::try_from(n + usize::from(trailing)).unwrap_or(ANY)
}

/// The arguments of a Kotlin call, and the first of them.
pub(crate) fn kotlin_args<'t>(call: Node<'t>) -> (u8, Option<Node<'t>>) {
    if call.kind() == "infix_expression" {
        return (1, None);
    }
    let mut w = call.walk();
    let (mut args, mut trailing) = (None, false);
    for c in call.children(&mut w) {
        match c.kind() {
            "value_arguments" => args = Some(c),
            "annotated_lambda" => trailing = true,
            _ => {}
        }
    }
    (
        count_args(args, trailing),
        args.and_then(|a| a.named_child(0)),
    )
}

impl<'s> Reader<'s> {
    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn field(&self, n: Node<'_>, name: &str) -> &'s str {
        n.child_by_field_name(name).map_or("", |c| self.text(c))
    }

    /// Notes that a type cannot be made as it is.
    fn partial(&mut self, scope: u32, n: Node<'_>) {
        let head = match n.child_by_field_name("body") {
            Some(b) => self.source.get(n.start_byte()..b.start_byte()),
            None => self.source.get(n.start_byte()..n.end_byte()),
        };
        let head = head.unwrap_or("");
        self.d.scopes[scope as usize].partial = n.kind().contains("interface")
            || n.kind().contains("abstract")
            || head.split(['(', '{']).next().is_some_and(|h| {
                h.split_whitespace()
                    .any(|w| matches!(w, "abstract" | "interface" | "sealed"))
            });
    }

    fn open(&mut self, kind: Kind, name: &str, parent: u32, bases: Vec<String>) -> u32 {
        let id = self.d.scopes.len() as u32;
        self.d.scopes.push(Scope {
            kind,
            name: name.to_string(),
            parent,
            bases,
            ..Scope::default()
        });
        if matches!(kind, Kind::Type | Kind::Module) && !name.is_empty() {
            let last = name.rsplit([':', '.']).next().unwrap_or(name).to_string();
            let types = &mut self.d.scopes[parent as usize].types;
            types.entry(last).or_default().push(id);
        }
        id
    }

    /// The scope of the functions written for `name` outside its
    /// declaration: Go's methods, Rust's `impl` blocks.
    fn type_in(&mut self, scope: u32, name: &str) -> u32 {
        let known = self.d.scopes[scope as usize].types.get(name);
        match known.and_then(|t| t.first()) {
            Some(t) => *t,
            None => self.open(Kind::Type, name, scope, Vec::new()),
        }
    }

    /// Adds a definition to a scope. The last of a name is the one a call
    /// finds, except where the language has overloads or one of them is
    /// defined only under a condition.
    fn declare(&mut self, scope: u32, name: &str, def: Def) -> u32 {
        let id = self.d.defs.len() as u32;
        let overloads = matches!(self.family, Family::Java | Family::Kotlin | Family::CSharp);
        let unsure = def.unsure;
        self.d.defs.push(def);
        let s = &mut self.d.scopes[scope as usize];
        let all = s.names.entry(name.to_string()).or_default();
        if !overloads && !unsure {
            all.clear();
        }
        all.push(id);
        if !unsure {
            s.vars.remove(name);
        }
        id
    }

    /// A name that stands for another function: `same = check`.
    fn alias(&mut self, at: &At, of: &str) -> Def {
        Def {
            scope: at.scope,
            takes: (0, ANY),
            of: as_written(of),
            unsure: at.unsure,
            ..Def::default()
        }
    }

    fn variable(&mut self, scope: u32, name: &str, value: String) {
        if name.is_empty() {
            return;
        }
        let s = &mut self.d.scopes[scope as usize];
        // One name with two types is a name with none.
        let known = s.vars.get(name).filter(|v| **v != value);
        let value = if known.is_some() {
            String::new()
        } else {
            value
        };
        s.vars.insert(name.to_string(), value);
        s.names.remove(name);
    }

    /// The nearest type around `scope`, for `self.page = …`.
    fn around(&self, mut scope: u32) -> Option<u32> {
        for _ in 0..DEEPEST {
            let s = &self.d.scopes[scope as usize];
            if s.kind == Kind::Type {
                return Some(scope);
            }
            if scope == 0 {
                break;
            }
            scope = s.parent;
        }
        None
    }

    fn call(&mut self, n: Node<'_>, callee: Option<String>, args: u8, at: &At) {
        let Some(callee) =
            callee.filter(|c| !c.is_empty() && !c.starts_with('…') && c.len() <= LONGEST)
        else {
            return;
        };
        self.d.calls.push(Call {
            span: (n.start_byte() as u32, n.end_byte() as u32),
            callee,
            args,
            scope: at.scope,
            alone: at.alone,
            entered: at.entered,
        });
    }

    /// Opens the scope of a function and declares it.
    fn function(&mut self, n: Node<'_>, body: Option<Node<'_>>, owner: u32, at: &At) -> u32 {
        let inner = self.open(Kind::Function, "", at.scope, Vec::new());
        let owner = at.into.unwrap_or(owner);
        // What a function is called: its own name, or what holds it.
        let own = n.child_by_field_name("name").map(|c| self.text(c));
        let own = own.map(|o| o.trim_matches('`'));
        let judged = self.judged.remove(&key(n, body));
        let name = own.or(at.given.as_deref());
        let def = Def {
            scope: inner,
            takes: (0, ANY),
            judged,
            fixture: (at.decorators.iter().flat_map(|d| d.iter())).any(|d| d.contains("fixture")),
            decorators: at.decorators.as_deref().unwrap_or_default().to_vec(),
            unsure: at.unsure,
            ..Def::default()
        };
        if let Some(name) = name.map(str::to_string) {
            self.body_of.insert(inner, self.d.defs.len() as u32);
            if at.exported && own.is_none() {
                let id = self.d.defs.len() as u32;
                self.d.defs.push(def);
                self.d.exports.insert(name, vec![id]);
            } else {
                // A named function expression is known by that name only to
                // itself.
                let into = if n.kind() == "function_expression" {
                    match &at.given {
                        Some(given) => {
                            let given = given.to_string();
                            self.declare(owner, &given, def);
                            return inner;
                        }
                        None => inner,
                    }
                } else {
                    owner
                };
                self.declare(into, &name, def);
            }
        }
        inner
    }

    /// The definition whose body opens `scope`, the last one added.
    fn last(&mut self, scope: u32) -> Option<&mut Def> {
        self.d.defs.last_mut().filter(|d| d.scope == scope)
    }

    fn node(&mut self, n: Node<'_>, at: &At) -> Option<At> {
        // What holds a node says something about it alone.
        let down = At {
            given: None,
            into: None,
            exported: false,
            decorators: None,
            alone: false,
            entered: false,
            ..at.clone()
        };
        if n.child_count() == 0 {
            return None;
        }
        match self.family {
            Family::Python => self.python(n, at, down),
            Family::JavaScript => self.javascript(n, at, down),
            Family::Java => self.java(n, at, down),
            Family::Kotlin => self.kotlin(n, at, down),
            Family::CSharp => self.csharp(n, at, down),
            Family::Ruby => self.ruby(n, at, down),
            Family::Go => self.go(n, at, down),
            Family::Rust => self.rust(n, at, down),
        }
    }

    fn python(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "decorated_definition" => {
                let mut w = n.walk();
                let decorators = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "decorator")
                    .map(|c| self.text(c).trim_start_matches('@'))
                    .map(|c| short(c.split('(').next().unwrap_or(c)));
                down.decorators = Some(decorators.collect());
                down.unsure = at.unsure;
            }
            "class_definition" => {
                let mut bases = Vec::new();
                if let Some(s) = n.child_by_field_name("superclasses") {
                    let mut w = s.walk();
                    bases.extend(
                        s.named_children(&mut w)
                            .filter(|b| matches!(b.kind(), "identifier" | "attribute"))
                            .map(|b| as_written(self.text(b))),
                    );
                }
                let name = self.field(n, "name");
                // Not one that pytest or unittest runs as it is.
                let run = name.starts_with("Test")
                    || bases.iter().any(|b: &String| b.ends_with("TestCase"));
                down.scope = self.open(Kind::Type, name, at.scope, bases);
                self.d.scopes[down.scope as usize].partial = !run;
                down.unsure = false;
            }
            "function_definition" => {
                let body = n.child_by_field_name("body");
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(self.field(n, "return_type"));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                self.python_parameters(n, inner);
                down.scope = inner;
                down.unsure = false;
            }
            "lambda" => {
                let inner = self.function(n, n.child_by_field_name("body"), at.scope, at);
                if let Some(d) = self.last(inner) {
                    d.judged = Some(Judged::default());
                    let id = self.d.defs.len() as u32 - 1;
                    self.derived.insert(inner, id);
                }
                self.python_parameters(n, inner);
                down.scope = inner;
            }
            "yield" => {
                if let Some(d) = self.body_of.get(&at.scope) {
                    let d = &mut self.d.defs[*d as usize];
                    d.lazy = !d.fixture;
                }
            }
            "return_statement" => {
                if let Some(v) = n.named_child(0) {
                    self.returned(at.scope, v);
                }
            }
            "if_statement" | "try_statement" | "match_statement" => down.unsure = true,
            "assignment" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let ty = shown(self.field(n, "type"));
                match l.kind() {
                    "identifier" => {
                        let name = self.text(l);
                        let partial = r.kind() == "call"
                            && matches!(self.field(r, "function"), "partial" | "functools.partial");
                        if r.kind() == "lambda" {
                            down.given = Some(name.into());
                        } else if partial
                            && let Some(of) = r
                                .child_by_field_name("arguments")
                                .and_then(|a| a.named_child(0))
                        {
                            let def = self.alias(at, self.text(of));
                            self.declare(at.scope, name, def);
                        } else {
                            let value = if ty.is_empty() {
                                short(self.text(r))
                            } else {
                                ty
                            };
                            self.variable(at.scope, name, value.clone());
                            if matches!(r.kind(), "identifier" | "attribute")
                                && self.text(r) != name
                            {
                                let def = self.alias(at, self.text(r));
                                self.declare(at.scope, name, def);
                                let vars = &mut self.d.scopes[at.scope as usize].vars;
                                vars.insert(name.to_string(), value);
                            }
                        }
                    }
                    "attribute" if matches!(self.field(l, "object"), "self" | "cls") => {
                        if let Some(t) = self.around(at.scope) {
                            let name = self.field(l, "attribute");
                            self.variable(t, name, short(self.text(r)));
                        }
                    }
                    _ => {
                        let mut w = l.walk();
                        let names: Vec<_> = l
                            .named_children(&mut w)
                            .filter(|c| c.kind() == "identifier")
                            .map(|c| self.text(c))
                            .collect();
                        for name in names {
                            self.variable(at.scope, name, String::new());
                        }
                    }
                }
            }
            "for_statement" => {
                let l = n.child_by_field_name("left");
                if let Some(l) = l.filter(|l| l.kind() == "identifier") {
                    self.variable(at.scope, self.text(l), String::new());
                }
            }
            "with_item" => down.entered = true,
            "as_pattern" => {
                down.entered = at.entered;
                if let (Some(v), Some(a)) = (n.named_child(0), n.child_by_field_name("alias")) {
                    self.variable(at.scope, self.text(a), short(self.text(v)));
                }
            }
            "expression_statement" => down.alone = true,
            "call" => {
                let callee = n.child_by_field_name("function");
                let callee = callee.map(|f| short(self.text(f)));
                self.call(n, callee, ANY, at);
            }
            _ => {}
        }
        Some(down)
    }

    fn python_parameters(&mut self, n: Node<'_>, inner: u32) {
        let Some(params) = n.child_by_field_name("parameters") else {
            return;
        };
        let mut w = params.walk();
        let params: Vec<Node<'_>> = params.named_children(&mut w).collect();
        for p in params {
            let name = match p.kind() {
                "identifier" => self.text(p),
                "typed_parameter" => p.named_child(0).map_or("", |c| self.text(c)),
                _ => self.field(p, "name"),
            };
            if matches!(name, "self" | "cls") {
                continue;
            }
            let ty = shown(self.field(p, "type").trim_matches(['"', '\'']));
            let ty = if ty.is_empty() { PARAM.into() } else { ty };
            self.variable(inner, name, ty);
        }
    }

    /// `return LoginPage(page)`, in a function that does not say its type.
    fn returned(&mut self, scope: u32, value: Node<'_>) {
        let value = short(self.text(value));
        let Some(d) = self.body_of.get(&scope) else {
            return;
        };
        let d = &mut self.d.defs[*d as usize];
        if d.returns.is_empty() {
            d.returns = value;
        } else if !d.returns.starts_with(':') && d.returns != value {
            // More than one thing: none is known.
            d.returns = ":".into();
        }
    }

    fn javascript(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let is_function = |v: Node<'_>| {
            matches!(
                v.kind(),
                "arrow_function" | "function_expression" | "function" | "generator_function"
            )
        };
        match n.kind() {
            "class_declaration" | "abstract_class_declaration" | "class" => {
                let name = match n.child_by_field_name("name") {
                    Some(name) => self.text(name),
                    None => at.given.as_deref().unwrap_or(""),
                };
                let mut w = n.walk();
                let bases = n
                    .children(&mut w)
                    .filter(|c| c.kind() == "class_heritage")
                    .filter_map(|c| self.text(c).strip_prefix("extends"))
                    .map(|b| {
                        let end = b.find(['{', '<', '(', ' ']).filter(|i| *i > 1);
                        let b = b.trim_start();
                        let end = end
                            .map_or(b.len(), |_| b.find(['{', '<', '(', ' ']).unwrap_or(b.len()));
                        b[..end].to_string()
                    })
                    .collect();
                let scope = self.open(Kind::Type, name, at.scope, bases);
                if at.exported {
                    let types = &mut self.d.scopes[0].types;
                    types.entry("default".into()).or_default().push(scope);
                }
                self.partial(scope, n);
                down.scope = scope;
                down.unsure = false;
            }
            "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function"
            | "generator_function"
            | "arrow_function"
            | "method_definition" => {
                let body = n.child_by_field_name("body");
                let own = n.child_by_field_name("name").map(|c| self.text(c));
                let inner = self.function(n, body, at.scope, at);
                if at.exported
                    && let Some(own) = own
                    && let Some(given) = &at.given
                {
                    let def = self.alias(at, own);
                    let id = self.d.defs.len() as u32;
                    self.d.defs.push(def);
                    self.d.exports.insert(given.to_string(), vec![id]);
                }
                let returns = shown(self.field(n, "return_type"));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                if let Some(b) = body.filter(|b| b.kind() != "statement_block") {
                    self.returned(inner, b);
                }
                self.javascript_parameters(n, inner);
                down.scope = inner;
                down.unsure = false;
            }
            "return_statement" => {
                if let Some(v) = n.named_child(0) {
                    self.returned(at.scope, v);
                }
            }
            "if_statement" | "try_statement" => down.unsure = true,
            "field_definition" | "public_field_definition" => {
                let name = n
                    .child_by_field_name("property")
                    .or_else(|| n.child_by_field_name("name"))
                    .map_or("", |c| self.text(c));
                match n.child_by_field_name("value") {
                    Some(v) if is_function(v) => down.given = Some(name.into()),
                    v => {
                        let ty = shown(self.field(n, "type"));
                        let value = match v {
                            Some(v) if ty.is_empty() => short(self.text(v)),
                            _ => ty,
                        };
                        self.variable(at.scope, name, value);
                    }
                }
            }
            "variable_declarator" => {
                let Some(l) = n.child_by_field_name("name") else {
                    return Some(down);
                };
                let name = self.text(l);
                let value = n.child_by_field_name("value");
                if l.kind() != "identifier" {
                    let mut names = Vec::new();
                    crate::walk::preorder(l, |c, _| {
                        if matches!(
                            c.kind(),
                            "identifier" | "shorthand_property_identifier_pattern"
                        ) {
                            names.push(self.text(c));
                        }
                        Visit::Descend
                    });
                    // `const {check} = require("./helpers")` is an import.
                    let imported = value.is_some_and(|v| self.text(v).starts_with("require("));
                    for name in names.into_iter().filter(|_| !imported) {
                        self.variable(at.scope, name, String::new());
                    }
                    return Some(down);
                }
                let ty = shown(self.field(n, "type"));
                match value {
                    Some(v) if is_function(v) || v.kind() == "class" => {
                        down.given = Some(name.into());
                    }
                    Some(v) if v.kind() == "object" => {
                        down.given = Some(name.into());
                        self.variable(at.scope, name, format!(":{name}"));
                    }
                    Some(v) if self.text(v).starts_with("require(") && at.scope == 0 => {}
                    Some(v) if matches!(v.kind(), "identifier" | "member_expression") => {
                        let def = self.alias(at, self.text(v));
                        self.declare(at.scope, name, def);
                        let value = if ty.is_empty() {
                            short(self.text(v))
                        } else {
                            ty
                        };
                        let vars = &mut self.d.scopes[at.scope as usize].vars;
                        vars.insert(name.to_string(), value);
                    }
                    Some(v) if ty.is_empty() => {
                        self.variable(at.scope, name, short(self.text(v)));
                    }
                    _ => self.variable(at.scope, name, ty),
                }
            }
            "object" => {
                // `module.exports = { check, same: other }`.
                if at.exported && at.given.is_none() {
                    self.exported_object(n, at);
                }
                let name = at.given.as_deref().unwrap_or("");
                down.scope = self.open(Kind::Type, name, at.scope, Vec::new());
                let mut w = n.walk();
                let short: Vec<&str> = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "shorthand_property_identifier")
                    .map(|c| self.text(c))
                    .collect();
                for name in short {
                    let def = self.alias(at, name);
                    self.declare(down.scope, name, def);
                }
            }
            "pair" => {
                let key = self.field(n, "key").trim_matches(['"', '\'']);
                match n.child_by_field_name("value") {
                    Some(v) if is_function(v) => down.given = Some(key.into()),
                    Some(v) if matches!(v.kind(), "identifier" | "member_expression") => {
                        let outer = At {
                            scope: self.d.scopes[at.scope as usize].parent,
                            ..at.clone()
                        };
                        let def = self.alias(&outer, self.text(v));
                        self.declare(at.scope, key, def);
                    }
                    _ => {}
                }
            }
            "assignment_expression" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let left = as_written(self.text(l));
                let export = left
                    .strip_prefix("module.exports")
                    .or_else(|| left.strip_prefix("exports"));
                if let Some(name) = export {
                    let name = name.trim_start_matches('.');
                    down.exported = true;
                    let whole = name.is_empty();
                    if is_function(r) || r.kind() == "class" {
                        down.given = Some(if whole { "default" } else { name }.into());
                    } else if r.kind() == "identifier" {
                        self.export(if whole { "default" } else { name }, self.text(r), at);
                    } else if !whole {
                        down.exported = false;
                    }
                } else if let Some(name) = left.strip_prefix("this.") {
                    if let Some(t) = self.around(at.scope)
                        && !name.contains('.')
                    {
                        self.variable(t, name, short(self.text(r)));
                    }
                } else if l.kind() == "identifier" {
                    if is_function(r) {
                        // Declared further out: `let check;`.
                        let mut holds = at.scope;
                        for _ in 0..DEEPEST {
                            let s = &self.d.scopes[holds as usize];
                            if holds == 0 || s.vars.contains_key(&left) {
                                break;
                            }
                            holds = s.parent;
                        }
                        down.given = Some(left.into());
                        down.unsure = true;
                        down.into = Some(holds);
                    } else {
                        self.variable(at.scope, &left, short(self.text(r)));
                    }
                }
            }
            "export_statement" => {
                let whole = n
                    .child(1)
                    .is_some_and(|c| c.kind() == "default" || self.text(c) == "default");
                if whole {
                    let what = n
                        .child_by_field_name("value")
                        .or_else(|| n.child_by_field_name("declaration"));
                    match what {
                        Some(v) if v.kind() == "identifier" => {
                            self.export("default", self.text(v), at);
                        }
                        _ => {
                            down.exported = true;
                            down.given = Some("default".into());
                        }
                    }
                } else if n.child_by_field_name("source").is_none() {
                    let mut pairs = Vec::new();
                    crate::walk::preorder(n, |c, depth| {
                        if c.kind() == "export_specifier" {
                            pairs.push((self.field(c, "name"), self.field(c, "alias")));
                        }
                        if depth > 2 {
                            Visit::Skip
                        } else {
                            Visit::Descend
                        }
                    });
                    for (name, alias) in pairs {
                        self.export(if alias.is_empty() { name } else { alias }, name, at);
                    }
                }
            }
            "expression_statement" => down.alone = true,
            "call_expression" => {
                let callee = n.child_by_field_name("function");
                let callee = callee.map(|f| short(self.text(f)));
                self.call(n, callee, ANY, at);
            }
            _ => {}
        }
        Some(down)
    }

    /// `exports.same = check`.
    fn export(&mut self, name: &str, of: &str, at: &At) {
        let def = self.alias(at, of);
        let id = self.d.defs.len() as u32;
        self.d.defs.push(def);
        self.d.exports.insert(name.to_string(), vec![id]);
    }

    fn exported_object(&mut self, object: Node<'_>, at: &At) {
        let mut w = object.walk();
        let kids: Vec<Node<'_>> = object.named_children(&mut w).collect();
        for c in kids {
            match c.kind() {
                "shorthand_property_identifier" => self.export(self.text(c), self.text(c), at),
                "pair" => {
                    let value = c.child_by_field_name("value");
                    if let Some(v) =
                        value.filter(|v| matches!(v.kind(), "identifier" | "member_expression"))
                    {
                        self.export(
                            self.field(c, "key").trim_matches(['"', '\'']),
                            self.text(v),
                            at,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn javascript_parameters(&mut self, n: Node<'_>, inner: u32) {
        if let Some(p) = n.child_by_field_name("parameter") {
            self.variable(inner, self.text(p), String::new());
        }
        let Some(params) = n.child_by_field_name("parameters") else {
            return;
        };
        let mut w = params.walk();
        let params: Vec<Node<'_>> = params.named_children(&mut w).collect();
        for p in params {
            let pattern = p.child_by_field_name("pattern").unwrap_or(p);
            if pattern.kind() == "identifier" {
                let ty = shown(self.field(p, "type"));
                let name = self.text(pattern);
                // `constructor(private page: Page)` declares a field too.
                if p.child(0)
                    .is_some_and(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"))
                    && let Some(t) = self.around(inner)
                {
                    self.variable(t, name, ty.clone());
                }
                self.variable(inner, name, ty);
                continue;
            }
            let mut names = Vec::new();
            crate::walk::preorder(pattern, |c, _| {
                if matches!(
                    c.kind(),
                    "identifier" | "shorthand_property_identifier_pattern"
                ) {
                    names.push(self.text(c));
                }
                Visit::Descend
            });
            for name in names {
                self.variable(inner, name, String::new());
            }
        }
    }

    fn java(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                let mut w = n.walk();
                let bases = n
                    .children(&mut w)
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            "superclass" | "super_interfaces" | "extends_interfaces"
                        )
                    })
                    .flat_map(|c| supertypes(self.text(c)))
                    .collect();
                down.scope = self.open(Kind::Type, self.field(n, "name"), at.scope, bases);
                self.partial(down.scope, n);
            }
            "object_creation_expression" => {
                let mut w = n.walk();
                if n.children(&mut w).any(|c| c.kind() == "class_body") {
                    let base = as_written(self.field(n, "type"));
                    down.scope = self.open(Kind::Type, "", at.scope, vec![base]);
                }
            }
            "method_declaration" => {
                let body = n.child_by_field_name("body");
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(self.field(n, "type"));
                let takes = n.child_by_field_name("parameters").map_or((0, ANY), |p| {
                    let least = count_args(Some(p), false);
                    let mut w = p.walk();
                    if p.named_children(&mut w)
                        .any(|c| c.kind() == "spread_parameter")
                    {
                        (least.saturating_sub(1), ANY)
                    } else {
                        (least, least)
                    }
                });
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    d.takes = takes;
                }
                down.scope = inner;
            }
            "constructor_declaration" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "field_declaration" | "local_variable_declaration" => {
                let ty = self.field(n, "type");
                let mut w = n.walk();
                let all: Vec<Node<'_>> = n.children_by_field_name("declarator", &mut w).collect();
                for d in all {
                    let value = if ty == "var" {
                        short(self.field(d, "value"))
                    } else {
                        shown(ty)
                    };
                    self.variable(at.scope, self.field(d, "name"), value);
                }
            }
            "formal_parameter" | "enhanced_for_statement" => {
                let ty = shown(self.field(n, "type"));
                self.variable(at.scope, self.field(n, "name"), ty);
            }
            "method_invocation" => {
                let name = self.field(n, "name");
                let callee = match n.child_by_field_name("object") {
                    Some(o) => format!("{}.{name}", receiver_as_written(self.text(o))),
                    None => name.to_string(),
                };
                let args = count_args(n.child_by_field_name("arguments"), false);
                self.call(n, Some(callee), args, at);
            }
            _ => {}
        }
        Some(down)
    }

    fn kotlin(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let child = |n: Node<'_>, kind: &str| {
            let mut w = n.walk();
            let found = n.children(&mut w).find(|c| c.kind() == kind);
            found.map(|c| (c.start_byte(), c.end_byte()))
        };
        match n.kind() {
            "class_declaration" | "object_declaration" | "object_literal" => {
                let bases = child(n, "delegation_specifiers")
                    .and_then(|(from, to)| self.source.get(from..to))
                    .map(supertypes)
                    .unwrap_or_default();
                let name = self.field(n, "name").trim_matches('`');
                down.scope = self.open(Kind::Type, name, at.scope, bases);
                self.partial(down.scope, n);
            }
            "function_declaration" => {
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.children(&mut w).collect();
                let body = kids.iter().find(|c| c.kind() == "function_body").copied();
                let inner = self.function(n, body, at.scope, at);
                let head = n
                    .child_by_field_name("name")
                    .and_then(|name| self.source.get(n.start_byte()..name.start_byte()))
                    .unwrap_or("");
                let params = kids
                    .iter()
                    .find(|c| c.kind() == "function_value_parameters")
                    .copied();
                let mut takes = (0u8, 0u8);
                let mut gives = String::new();
                if let Some(p) = params {
                    let mut w = p.walk();
                    let all: Vec<Node<'_>> = p.children(&mut w).collect();
                    let mut spread = false;
                    for (i, c) in all.iter().enumerate() {
                        if c.kind() == "parameter_modifiers" {
                            spread |= self.text(*c).contains("vararg");
                        }
                        if c.kind() != "parameter" {
                            continue;
                        }
                        let optional = all.get(i + 1).is_some_and(|c| c.kind() == "=");
                        takes.1 = takes.1.saturating_add(1);
                        takes.0 += u8::from(!optional && !spread);
                        let text = self.text(*c);
                        let (name, ty) = text.split_once(':').unwrap_or((text, ""));
                        if let Some((of, _)) = ty.split_once(".(") {
                            gives = shown(of.trim_start_matches(['(', ' ']));
                        }
                        self.variable(inner, name.trim(), shown(ty));
                    }
                    if spread {
                        takes.1 = ANY;
                    }
                }
                // `: LoginResult`, or `= LoginRobot().apply(f)`.
                let returns = params
                    .and_then(|p| self.source.get(p.end_byte()..n.end_byte()))
                    .map(|rest| {
                        let to = body.map_or(rest.len(), |b| {
                            b.start_byte() - params.map_or(0, |p| p.end_byte())
                        });
                        let ty = rest.get(..to).unwrap_or("").trim();
                        if ty.starts_with(':') {
                            return shown(ty);
                        }
                        let body = rest.get(to..).unwrap_or("").trim();
                        body.strip_prefix('=').map(short).unwrap_or_default()
                    })
                    .unwrap_or_default();
                if let Some(d) = self.last(inner) {
                    d.takes = takes;
                    d.gives = gives;
                    d.returns = returns;
                    d.extension = head.trim_end().ends_with('.');
                }
                down.scope = inner;
            }
            "secondary_constructor" | "anonymous_initializer" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "property_declaration" | "class_parameter" => {
                let line = self.text(n);
                let line = &line[..line.find('\n').unwrap_or(line.len())];
                let (left, value) = match line.split_once('=') {
                    Some((l, v)) => (l, short(v)),
                    None => (line, String::new()),
                };
                let (left, ty) = left.split_once(':').unwrap_or((left, ""));
                let name = left.split_whitespace().next_back().unwrap_or("");
                let ty = shown(ty);
                self.variable(at.scope, name, if ty.is_empty() { value } else { ty });
            }
            "lambda_literal" => {
                let bases = at.call.as_deref().unwrap_or_default().to_vec();
                down.scope = self.open(Kind::Lambda, "", at.scope, bases);
                down.call = None;
            }
            "infix_expression" => {
                let (Some(l), Some(op)) = (n.child(0), n.child(1)) else {
                    return Some(down);
                };
                let callee = format!("{}.{}", receiver_as_written(self.text(l)), self.text(op));
                down.call = Some(Rc::new([callee.clone(), String::new()]));
                self.call(n, Some(callee), 1, at);
            }
            "call_expression" => {
                let callee = crate::analyzer::kotlin::written_callee(n, self.source)
                    .filter(|c| c.len() <= LONGEST);
                let (args, first) = kotlin_args(n);
                let first = first.map(|a| short(self.text(a))).unwrap_or_default();
                down.call = callee.clone().map(|c| Rc::from([c, first]));
                self.call(n, callee, args, at);
            }
            // A statement in a lambda is given to nothing.
            "statements" | "block" => down.call = None,
            _ => {}
        }
        Some(down)
    }

    fn csharp(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class_declaration"
            | "struct_declaration"
            | "record_declaration"
            | "record_struct_declaration"
            | "interface_declaration" => {
                let mut w = n.walk();
                let bases = n
                    .children(&mut w)
                    .filter(|c| c.kind() == "base_list")
                    .flat_map(|c| supertypes(self.text(c).trim_start_matches(':')))
                    .collect();
                down.scope = self.open(Kind::Type, self.field(n, "name"), at.scope, bases);
                self.partial(down.scope, n);
            }
            "method_declaration" | "local_function_statement" => {
                let mut w = n.walk();
                let body = n.child_by_field_name("body").or_else(|| {
                    n.children(&mut w)
                        .find(|c| c.kind() == "arrow_expression_clause")
                });
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(match n.child_by_field_name("returns") {
                    Some(r) => self.text(r),
                    None => self.field(n, "type"),
                });
                let params = n.child_by_field_name("parameters");
                let mut takes = (0u8, 0u8);
                let extension = params.is_some_and(|p| self.text(p).starts_with("(this "));
                if let Some(p) = params {
                    let text = self.text(p);
                    let mut w = p.walk();
                    for c in p.named_children(&mut w).filter(|c| c.kind() == "parameter") {
                        takes.1 = takes.1.saturating_add(1);
                        takes.0 += u8::from(!self.text(c).contains('='));
                    }
                    if text.contains("params ") {
                        takes = (takes.0.saturating_sub(1), ANY);
                    }
                }
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    d.takes = takes;
                    d.extension = extension;
                }
                down.scope = inner;
            }
            "constructor_declaration" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "variable_declaration" => {
                let ty = self.field(n, "type");
                let mut w = n.walk();
                let all: Vec<Node<'_>> = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "variable_declarator")
                    .collect();
                for d in all {
                    let value = if ty == "var" {
                        let v = self.text(d).split_once('=').map_or("", |(_, v)| v);
                        short(v)
                    } else {
                        shown(ty)
                    };
                    self.variable(at.scope, self.field(d, "name"), value);
                }
            }
            "parameter" | "property_declaration" => {
                let ty = shown(self.field(n, "type"));
                self.variable(at.scope, self.field(n, "name"), ty);
            }
            "invocation_expression" => {
                let callee = crate::analyzer::csharp::written_callee(n, self.source);
                let args = count_args(n.child_by_field_name("arguments"), false);
                self.call(n, callee, args, at);
            }
            _ => {}
        }
        Some(down)
    }

    fn ruby(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class" | "module" => {
                let Some(name) = n.child_by_field_name("name") else {
                    return Some(down);
                };
                let bases = n
                    .child_by_field_name("superclass")
                    .map(|s| as_written(self.text(s).trim_start_matches('<')))
                    .into_iter()
                    .collect();
                down.scope = self.open(Kind::Type, self.text(name), at.scope, bases);
                self.d.scopes[down.scope as usize].partial = n.kind() == "module";
            }
            "method" | "singleton_method" => {
                let inner = self.function(n, None, at.scope, at);
                if let Some(p) = n.child_by_field_name("parameters") {
                    let mut w = p.walk();
                    let names: Vec<&str> = p
                        .named_children(&mut w)
                        .map(|c| match c.child_by_field_name("name") {
                            Some(name) => self.text(name),
                            None => self.text(c),
                        })
                        .collect();
                    for name in names {
                        self.variable(inner, name, String::new());
                    }
                }
                down.scope = inner;
            }
            "assignment" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let name = self.text(l);
                match name.strip_prefix('@') {
                    Some(field) => {
                        let t = self.around(at.scope).unwrap_or(0);
                        self.variable(t, field, short(self.text(r)));
                    }
                    None if l.kind() == "identifier" => {
                        self.variable(at.scope, name, short(self.text(r)));
                    }
                    None => {}
                }
            }
            "call" => {
                let method = self.field(n, "method");
                let receiver = n.child_by_field_name("receiver");
                let block = n.child_by_field_name("block");
                let args = n.child_by_field_name("arguments");
                if matches!(method, "include" | "prepend" | "extend")
                    && receiver.is_none_or(|r| {
                        r.child_count() == 0
                            && !self.text(r).starts_with(|c: char| c.is_uppercase())
                    })
                    && let Some(of) = args
                {
                    let into = if receiver.is_some() { 0 } else { at.scope };
                    let of = self.text(of).trim_matches(['(', ')']);
                    let names = of.split(',').map(as_written);
                    self.d.scopes[into as usize].bases.extend(names);
                }
                // `let(:page) { LoginPage.new }`.
                if matches!(method, "let" | "let!" | "subject")
                    && let (Some(name), Some(b)) = (args.and_then(|a| a.named_child(0)), block)
                {
                    let made = self.text(b).trim_start_matches(['{', ' ']);
                    let made = made.trim_start_matches("do").trim_end_matches(['}', ' ']);
                    let name = self.text(name).trim_start_matches(':');
                    self.variable(at.scope, name, short(made));
                }
                let callee = crate::analyzer::ruby::written_callee(n, self.source);
                self.call(n, callee, ANY, at);
                let group = matches!(
                    method,
                    "describe"
                        | "context"
                        | "feature"
                        | "shared_examples"
                        | "shared_examples_for"
                        | "shared_context"
                        | "fdescribe"
                        | "fcontext"
                        | "xdescribe"
                        | "xcontext"
                );
                if group && block.is_some() {
                    down.scope = self.open(Kind::Type, "", at.scope, Vec::new());
                } else if block.is_some() && matches!(method, "new" | "define") {
                    // `Class.new(Base) do … end`.
                    down.scope = self.open(Kind::Type, "", at.scope, Vec::new());
                }
            }
            _ => {}
        }
        Some(down)
    }

    fn go(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let bare = |ty: &str| {
            let ty = ty.trim().trim_start_matches(['*', '&', ' ']);
            ty.split('[').next().unwrap_or(ty).trim().to_string()
        };
        match n.kind() {
            "package_clause" => {
                self.d.clause = self
                    .text(n)
                    .trim_start_matches("package")
                    .trim()
                    .to_string();
            }
            "function_declaration" | "method_declaration" => {
                let owner = match n
                    .child_by_field_name("receiver")
                    .and_then(|r| r.named_child(0))
                {
                    Some(r) => {
                        let ty = bare(self.field(r, "type"));
                        self.type_in(0, &ty)
                    }
                    None => at.scope,
                };
                // Its receiver is a parameter of it.
                let within = At {
                    scope: owner,
                    ..at.clone()
                };
                let inner = self.function(n, n.child_by_field_name("body"), owner, &within);
                let returns = shown(&bare(self.field(n, "result")));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                down.scope = inner;
            }
            "func_literal" => down.scope = self.open(Kind::Function, "", at.scope, Vec::new()),
            "type_spec" => {
                let t = self.type_in(at.scope, self.field(n, "name"));
                let mut bases = Vec::new();
                if let Some(s) = n
                    .child_by_field_name("type")
                    .filter(|t| t.kind() == "struct_type")
                    .and_then(|t| t.named_child(0))
                {
                    let mut w = s.walk();
                    let fields: Vec<Node<'_>> = s.named_children(&mut w).collect();
                    for f in fields {
                        let ty = bare(self.field(f, "type"));
                        let mut w = f.walk();
                        let names: Vec<&str> = f
                            .children_by_field_name("name", &mut w)
                            .map(|c| self.text(c))
                            .collect();
                        if names.is_empty() {
                            bases.push(ty);
                            continue;
                        }
                        for name in names {
                            self.variable(t, name, shown(&ty));
                        }
                    }
                }
                self.d.scopes[t as usize].bases = bases;
                down.scope = t;
            }
            "short_var_declaration" | "assignment_statement" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let list = |n: Node<'_>| {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .map(|c| (c.kind() == "identifier", self.text(c).to_string()))
                        .collect::<Vec<_>>()
                };
                let (names, values) = (list(l), list(r));
                for (i, (plain, name)) in names.iter().enumerate() {
                    if *plain {
                        let value = values.get(i).filter(|_| values.len() == names.len());
                        let value = value.map_or("", |(_, v)| v.trim_start_matches(['&', '*']));
                        self.variable(at.scope, name, short(value));
                    }
                }
            }
            "var_spec" | "parameter_declaration" => {
                let ty = bare(self.field(n, "type"));
                let value = if ty.is_empty() {
                    short(self.field(n, "value").trim_start_matches(['&', '*']))
                } else {
                    shown(&ty)
                };
                let mut w = n.walk();
                let names: Vec<&str> = n
                    .children_by_field_name("name", &mut w)
                    .map(|c| self.text(c))
                    .collect();
                for name in names {
                    self.variable(at.scope, name, value.clone());
                }
            }
            "call_expression" => {
                let callee = n.child_by_field_name("function");
                let callee = callee.map(|f| short(self.text(f)));
                self.call(n, callee, ANY, at);
            }
            _ => {}
        }
        Some(down)
    }

    fn rust(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let bare = |ty: &str| {
            let ty = ty.split('<').next().unwrap_or(ty);
            ty.rsplit("::").next().unwrap_or(ty).trim().to_string()
        };
        match n.kind() {
            // `mod common;` is a file of its own.
            "mod_item" if n.child_by_field_name("body").is_some() => {
                down.scope = self.open(Kind::Module, self.field(n, "name"), at.scope, Vec::new());
            }
            "use_declaration" => {
                let text = as_written(self.field(n, "argument"));
                let s = &mut self.d.scopes[at.scope as usize];
                if text.starts_with("super::*")
                    || text.starts_with("super::{") && text.contains('*')
                {
                    s.bases.push("super".into());
                }
                // Those of the file itself are imports.
                if s.kind == Kind::Module
                    && let Some(path) = text.strip_prefix("super::")
                {
                    let names: Vec<(String, String)> = path
                        .trim_matches(['{', '}'])
                        .split(',')
                        .filter(|p| !p.is_empty() && !p.contains(['*', '{', '}']))
                        .map(|p| {
                            // `as_written` left no space around `as`.
                            let last = p.rsplit("::").next().unwrap_or(p);
                            (last.to_string(), format!("super::{p}"))
                        })
                        .collect();
                    for (name, of) in names {
                        let def = self.alias(at, &of);
                        self.declare(at.scope, &name, def);
                    }
                }
            }
            "impl_item" => {
                let name = bare(self.field(n, "type"));
                let t = self.type_in(at.scope, &name);
                let of = bare(self.field(n, "trait"));
                if !of.is_empty() {
                    self.d.scopes[t as usize].bases.push(of);
                }
                down.scope = t;
            }
            "trait_item" => {
                down.scope = self.type_in(at.scope, self.field(n, "name"));
                self.d.scopes[down.scope as usize].partial = true;
            }
            "function_item" => {
                let inner = self.function(n, n.child_by_field_name("body"), at.scope, at);
                let ty = self.field(n, "return_type");
                let returns = if ty == "Self" {
                    "self".to_string()
                } else {
                    shown(ty)
                };
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                down.scope = inner;
            }
            "macro_definition" => {
                let judged = self.judged.remove(&n.start_byte());
                let def = Def {
                    scope: at.scope,
                    takes: (0, ANY),
                    judged,
                    ..Def::default()
                };
                let name = format!("{}!", self.field(n, "name"));
                self.declare(at.scope, &name, def);
                return None;
            }
            "parameter" => {
                let ty = shown(self.field(n, "type"));
                let name = self.field(n, "pattern").trim_start_matches("mut ");
                self.variable(at.scope, name, ty);
            }
            "let_declaration" => {
                let name = self.field(n, "pattern").trim_start_matches("mut ");
                let ty = shown(self.field(n, "type"));
                let value = if ty.is_empty() {
                    short(self.field(n, "value").trim_start_matches(['&', '*']))
                } else {
                    ty
                };
                if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    self.variable(at.scope, name, value);
                }
            }
            "expression_statement" => down.alone = true,
            "macro_invocation" => {
                let callee = format!("{}!", as_written(self.field(n, "macro")));
                self.call(n, Some(callee), ANY, at);
            }
            "call_expression" => {
                let callee = short(self.field(n, "function"));
                let callee = callee.split("::<").next().unwrap_or("").to_string();
                self.call(n, Some(callee), ANY, at);
            }
            _ => {}
        }
        Some(down)
    }
}
