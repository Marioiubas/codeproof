//! Whose function a call names (Java, Kotlin, C#, Ruby).
//!
//! `verify(repo).save(x)` is Mockito's although a fake in the same package
//! has an empty `verify`: a class's functions are called by their bare name
//! only in the class, in what extends it or is nested in it, and where an
//! import brings them in. On a receiver a call is to the receiver's type,
//! where the file shows it. A helper is judged by its own body
//! ([`super::helpers::FileHelpers::is_hollow_call`]) only when this module
//! finds that the call is to it.

use super::*;
use crate::walk::preorder_with;

/// Declared outside any type, or an extension function: called by its bare
/// name anywhere.
const NO_TYPE: &str = "";
/// Declared in a class without a name, `new Signer() { … }`.
const UNNAMED: &str = "?";
/// The longest receiver that is read for its type: a chain is asked about at
/// each of its links.
pub(crate) const LONGEST: usize = 1_024;
/// How far up what a type extends is followed.
const ANCESTORS: usize = 64;
/// Between the type a function is in and a callee in its body.
const IN: char = '\u{1f}';

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Owners {
    /// The types that declare each function.
    of: BTreeMap<String, BTreeSet<String>>,
    /// What each type extends, implements, includes or is nested in.
    bases: BTreeMap<String, BTreeSet<String>>,
    /// The type each function returns, by its last name.
    returns: BTreeMap<String, BTreeSet<String>>,
    /// Functions that return something and in which nothing can fail:
    /// `assertThat(order)`, where a chain starts.
    starts: BTreeSet<String>,
    /// The types whose tests this file has. Per file, like what follows.
    tests: BTreeSet<String>,
    /// Functions imported by name, and from where.
    imported: BTreeMap<String, String>,
    /// Types all of whose functions are imported.
    opened: BTreeSet<String>,
    /// The types this file declares its variables with.
    vars: BTreeMap<String, BTreeSet<String>>,
    /// The types whose functions this file's tests call by their bare name.
    visible: BTreeSet<String>,
}

/// The last name of a type, without its arguments: `a.b.Foo<Bar>` → `Foo`.
/// Kept once for each of its functions, so of a very long one the start only.
fn type_name(text: &str) -> &str {
    let end = text.find(['<', '(', '?', '[']).unwrap_or(text.len());
    let name = text[..end].rsplit(['.', ':']).next().unwrap_or("").trim();
    let mut end = name.len().min(LONGEST);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

/// Ruby: the module that Minitest's tests have their assertions of. One of the
/// project's may be called `Assertions` too.
const ASSERTIONS: &str = "Minitest::Assertions";

fn is_minitest(module: &str) -> bool {
    matches!(module.trim_start_matches(':'), "Minitest" | "MiniTest")
}

fn is_type(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// The types a list of supertypes names, without their arguments.
fn supertypes(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '<' | '(' | '{' if depth > 0 || !plain.trim().is_empty() => depth += 1,
            '>' | ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
        .split([',', ' ', '\n', '\t'])
        .map(type_name)
        .filter(|n| is_type(n))
        .map(str::to_string)
        .collect()
}

/// The libraries whose functions are imported by name.
fn is_library(path: &str) -> bool {
    [
        "org.mockito",
        "io.mockk",
        "org.junit",
        "junit.",
        "kotlin.test",
        "io.kotest",
        "org.assertj",
        "com.google.common.truth",
        "org.hamcrest",
        "org.testng",
        "io.strikt",
        "strikt.",
        "assertk",
    ]
    .iter()
    .any(|l| path.starts_with(l))
}

impl Owners {
    /// Reads a file, given which functions are tests; and, by the node of
    /// each function, the type it is in.
    pub(crate) fn read<'t>(
        root: Node<'t>,
        source: &str,
        is_test: impl Fn(Node<'t>) -> bool,
    ) -> (Self, BTreeMap<usize, String>) {
        let mut o = Self::default();
        let mut within = BTreeMap::new();
        // `alias old_equal assert_equal`: what is written in its place may still
        // do what that does.
        let renames = source.contains("alias") || source.contains("instance_method");
        // The types of the file, each with the one around it.
        let mut types: Vec<(String, Option<usize>)> = Vec::new();
        let mut tested: BTreeSet<usize> = BTreeSet::new();
        let text = |n: Node<'_>| node_text(n, source).trim();
        let field = |n: Node<'t>, name: &str| n.child_by_field_name(name);
        preorder_with(root, None, |n, at: &Option<usize>| {
            let name = field(n, "name").map(text);
            match n.kind() {
                "import_declaration" | "using_directive" | "import" => o.read_import(text(n)),
                "class_declaration"
                | "interface_declaration"
                | "enum_declaration"
                | "record_declaration"
                | "struct_declaration"
                | "object_declaration"
                | "class" => {
                    let name = type_name(name.unwrap_or("")).to_string();
                    // Ruby's `class` keyword is a node of its own.
                    if name.is_empty() {
                        return Some(*at);
                    }
                    let mut w = n.walk();
                    let above = n
                        .children(&mut w)
                        .filter(|c| {
                            matches!(
                                c.kind(),
                                "superclass"
                                    | "super_interfaces"
                                    | "extends_interfaces"
                                    | "delegation_specifiers"
                                    | "base_list"
                            )
                        })
                        .flat_map(|c| supertypes(text(c).trim_start_matches([':', '<', ' '])));
                    let bases = o.bases.entry(name.clone()).or_default();
                    bases.extend(above);
                    bases.extend(at.map(|i| types[i].0.clone()));
                    // What `Minitest::Test` includes, where the project opens
                    // that again.
                    let base = field(n, "superclass").map_or("", text);
                    let base = base.trim_start_matches(['<', ' ', ':']);
                    let of = base.split_once("::").map(|(of, _)| of);
                    let rails = |of: &str| of.starts_with("Action") || of.starts_with("Active");
                    if of.is_some_and(|of| is_minitest(of) || rails(of)) {
                        bases.insert(ASSERTIONS.to_string());
                    }
                    types.push((name, *at));
                    return Some(Some(types.len() - 1));
                }
                "module" if n.id() != root.id() && name.is_some() => {
                    let name = name.unwrap_or("");
                    let around = at.map_or("", |i| types[i].0.as_str());
                    let around = name.rsplit_once("::").map_or(around, |(of, _)| of);
                    let name = match type_name(name) {
                        "Assertions" if is_minitest(around) && !renames => ASSERTIONS.to_string(),
                        name => name.to_string(),
                    };
                    o.bases.entry(name.clone()).or_default();
                    types.push((name, *at));
                    return Some(Some(types.len() - 1));
                }
                // `new Signer() { … }`, `object : Signer { … }`: nothing
                // else can name what it declares.
                "object_creation_expression" | "enum_constant" | "object_literal" => {
                    types.push((UNNAMED.to_string(), *at));
                    return Some(Some(types.len() - 1));
                }
                "method_declaration" | "function_declaration" | "method" | "singleton_method" => {
                    if is_test(n) {
                        let mut up = *at;
                        while let Some(i) = up.filter(|i| tested.insert(*i)) {
                            up = types[i].1;
                        }
                    }
                    let Some(name) = name else {
                        return Some(*at);
                    };
                    let extends = o.read_function(n, name, source);
                    let owner = match at {
                        Some(i) if !extends => types[*i].0.as_str(),
                        _ => NO_TYPE,
                    };
                    let name = name.trim_matches('`');
                    o.of.entry(name.to_string())
                        .or_default()
                        .insert(owner.to_string());
                    within.insert(n.id(), owner.to_string());
                }
                // `include Checks` in a class, a `describe` or the file;
                // `Minitest::Test.include Checks`, `config.include Checks`.
                "call" => {
                    let call = field(n, "method").map(text);
                    let args = field(n, "arguments");
                    if let (Some("include" | "prepend"), Some(of)) = (call, args) {
                        let into = match field(n, "receiver").map(|r| type_name(text(r))) {
                            Some(r) if is_type(r) => r.to_string(),
                            Some(_) => NO_TYPE.to_string(),
                            None => at.map_or(NO_TYPE.to_string(), |i| types[i].0.clone()),
                        };
                        let of = text(of).trim_start_matches('(');
                        let bases = o.bases.entry(into).or_default();
                        bases.extend(supertypes(of));
                        if of.contains("nitest::Assertions") || of.contains("niTest::Assertions") {
                            bases.insert(ASSERTIONS.to_string());
                        }
                    }
                }
                _ => o.read_variable(n, source),
            }
            Some(*at)
        });
        if tested.is_empty() {
            // Tests of another form (a Kotest spec, inherited ones). A fake
            // beside them is not where they run.
            let named = |n: &str| n.contains("Test") || n.contains("Spec");
            let bases = |n: &str| o.bases.get(n).is_some_and(|b| b.iter().any(|b| named(b)));
            tested.extend((0..types.len()).filter(|i| named(&types[*i].0) || bases(&types[*i].0)));
        }
        o.tests = tested.into_iter().map(|i| types[i].0.clone()).collect();
        (o, within)
    }

    /// Notes what a function returns; whether it is an extension function.
    fn read_function(&mut self, n: Node<'_>, name: &str, source: &str) -> bool {
        let Some(at) = n.child_by_field_name("name") else {
            return false;
        };
        let head = source.get(n.start_byte()..at.start_byte()).unwrap_or("");
        let returned = n
            .child_by_field_name("type")
            .or_else(|| n.child_by_field_name("returns"))
            .map(|t| node_text(t, source));
        let after = source.get(at.end_byte()..n.end_byte()).unwrap_or("");
        // Kotlin: `fun assertThat(o: Order): OrderAssert = …`.
        let kotlin = || {
            let mut w = n.walk();
            let params = n
                .children(&mut w)
                .find(|c| c.kind() == "function_value_parameters")?;
            let rest = source.get(params.end_byte()..n.end_byte())?;
            let rest = rest.lines().next()?.trim_start();
            let named = rest.strip_prefix(':').or_else(|| rest.strip_prefix('='))?;
            let named = named.trim_start().split([' ', '=', '{']).next()?;
            // `fun prices() = flow { … }`
            let start = named.split(['<', '(']).next().unwrap_or(named);
            Some(match start {
                "flow" | "flowOf" | "channelFlow" | "callbackFlow" => "Flow",
                _ => named,
            })
        };
        if let Some(t) = returned
            .or_else(kotlin)
            .map(type_name)
            .filter(|t| is_type(t))
        {
            self.returns
                .entry(name.to_string())
                .or_default()
                .insert(t.to_string());
        }
        head.trim_end().ends_with('.') || after.trim_start().starts_with("(this ")
    }

    /// `PayChecker c`, `val c = PayChecker()`, `var c = new PayChecker()`,
    /// `@c = PayChecker.new`.
    fn read_variable(&mut self, n: Node<'_>, source: &str) {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut note = |name: &str, ty: &str| {
            let ty = type_name(ty.trim());
            if is_type(ty) {
                self.vars
                    .entry(name.trim_start_matches('@').to_string())
                    .or_default()
                    .insert(ty.to_string());
            }
        };
        match n.kind() {
            // Java, C#.
            "field_declaration"
            | "local_variable_declaration"
            | "variable_declaration"
            | "formal_parameter"
            | "parameter"
                if n.child_by_field_name("type").is_some() =>
            {
                let ty = n.child_by_field_name("type").map_or("", text);
                if let Some(name) = n.child_by_field_name("name") {
                    note(text(name), ty);
                }
                let mut w = n.walk();
                for d in n
                    .children(&mut w)
                    .filter(|c| c.kind() == "variable_declarator")
                {
                    let Some(name) = d.child_by_field_name("name") else {
                        continue;
                    };
                    if ty != "var" {
                        note(text(name), ty);
                    } else if let Some((_, value)) = text(d).split_once('=')
                        && let Some(value) = value.trim_start().strip_prefix("new ")
                    {
                        note(text(name), value);
                    }
                }
            }
            // Kotlin.
            "property_declaration" | "class_parameter" | "parameter" => {
                let line = text(n).lines().next().unwrap_or("");
                let (left, value) = match line.split_once('=') {
                    Some((l, v)) => (l, Some(v)),
                    None => (line, None),
                };
                let (left, ty) = match left.split_once(':') {
                    Some((l, t)) => (l, Some(t)),
                    None => (left, None),
                };
                let name = left.split_whitespace().next_back().unwrap_or("");
                if let Some(ty) = ty.or(value.filter(|v| v.contains('('))) {
                    note(name, ty);
                }
            }
            // Ruby.
            "assignment" => {
                if let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) && let Some((ty, _)) = text(r).split_once(".new")
                    && ty
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
                {
                    note(text(l), ty);
                }
            }
            _ => {}
        }
    }

    /// `import static a.Checks.assertPaid;`, `import a.Checks.*`, `using
    /// static A.Checks;`.
    fn read_import(&mut self, line: &str) {
        let line = line.trim_end_matches(';').trim();
        if let Some(ty) = line.strip_prefix("using static ") {
            self.opened.insert(type_name(ty.trim()).to_string());
            return;
        }
        let Some(path) = line.strip_prefix("import ") else {
            return;
        };
        let path = path.trim().trim_start_matches("static ").trim();
        let (path, alias) = match path.split_once(" as ") {
            Some((p, a)) => (p.trim(), Some(a.trim())),
            None => (path, None),
        };
        let Some((from, name)) = path.rsplit_once('.') else {
            return;
        };
        if name == "*" {
            if is_type(type_name(from)) {
                self.opened.insert(type_name(from).to_string());
            }
        } else if !is_type(name) {
            self.imported
                .insert(alias.unwrap_or(name).to_string(), from.to_string());
        }
    }

    /// Adds what another file of the package declares.
    pub(super) fn extend(&mut self, other: &Self) {
        self.starts.extend(other.starts.iter().cloned());
        for (own, theirs) in [
            (&mut self.of, &other.of),
            (&mut self.bases, &other.bases),
            (&mut self.returns, &other.returns),
        ] {
            for (k, v) in theirs {
                own.entry(k.clone()).or_default().extend(v.iter().cloned());
            }
        }
    }

    /// The part that a file with the words `used` can ask about: the types it
    /// names and what those extend, those its functions return, and who
    /// declares what it calls.
    pub(super) fn seen_with(&self, used: &BTreeSet<&str>) -> Self {
        // `only` asks whether there is one; more say no more.
        const RETURNED: usize = 16;
        let mut out = Self::default();
        let mut named: BTreeSet<&str> = BTreeSet::new();
        for word in used {
            if let Some((name, _)) = self.bases.get_key_value(*word) {
                named.insert(name);
            }
            if self.starts.contains(*word) {
                out.starts.insert(word.to_string());
            }
            if let Some(types) = self.returns.get(*word) {
                let types = types.iter().take(RETURNED);
                named.extend(types.clone().map(String::as_str));
                out.returns
                    .insert(word.to_string(), types.cloned().collect());
            }
        }
        let types = self.above(named);
        for t in &types {
            if let Some(bases) = self.bases.get(*t) {
                out.bases.insert(t.to_string(), bases.clone());
            }
        }
        for word in used {
            let Some(of) = self.of.get(*word) else {
                continue;
            };
            let of = if of.len() < types.len() {
                of.iter()
                    .filter(|t| types.contains(t.as_str()))
                    .cloned()
                    .collect()
            } else {
                let of = types.iter().filter(|t| of.contains(**t));
                of.map(|t| t.to_string()).collect()
            };
            out.of.insert(word.to_string(), of);
        }
        out
    }

    /// Ruby: leaves out what a file that no other one requires says of
    /// Minitest's own assertions.
    pub(crate) fn close_minitest(&mut self) {
        for owners in self.of.values_mut() {
            owners.remove(ASSERTIONS);
        }
        self.of.retain(|_, owners| !owners.is_empty());
    }

    pub(super) fn is_empty(&self) -> bool {
        self.of.is_empty() && self.bases.is_empty() && self.returns.is_empty()
    }

    /// Notes that `name` starts a chain: see [`Self::starts`].
    pub(crate) fn note_start(&mut self, name: &str) {
        self.starts.insert(name.to_string());
    }

    /// Whether a bare `callee` is imported by name, but not from the language
    /// itself (`java.util.Objects.requireNonNull` is no check of a test).
    pub(crate) fn imports(&self, callee: &str) -> bool {
        self.imported.get(callee).is_some_and(|from| {
            !["java.", "kotlin."].iter().any(|l| from.starts_with(l)) || is_library(from)
        })
    }

    /// How `callee` is written down in the body of a function of `owner`,
    /// for another file to ask [`Self::own_in`] about.
    pub(crate) fn way(&self, owner: &str, callee: &str) -> String {
        let callee = callee.trim();
        let Some((receiver, name)) = callee.rsplit_once('.') else {
            return match self.imported.get(callee) {
                Some(from) if is_library(from) => super::helpers::BY_ITSELF.to_string(),
                Some(from) if is_type(type_name(from)) => {
                    format!("{owner}{IN}{}.{callee}", type_name(from))
                }
                _ => format!("{owner}{IN}{callee}"),
            };
        };
        if receiver == "super" {
            return super::helpers::BY_ITSELF.to_string();
        }
        if matches!(receiver, "this" | "self") {
            return format!("{owner}{IN}{callee}");
        }
        let here = self.above([owner]);
        let ty = self.type_of(receiver, &|t| here.contains(t));
        format!("{owner}{IN}{}.{name}", ty.unwrap_or(UNNAMED))
    }

    /// The function of the project that a way calls, if it is one.
    /// `above` keeps what each type extends, from one way to the next.
    pub(super) fn own_in<'a, 'o>(
        &'o self,
        way: &'a str,
        above: &mut BTreeMap<&'a str, BTreeSet<&'o str>>,
    ) -> Option<&'a str>
    where
        'a: 'o,
    {
        let (owner, callee) = way.split_once(IN)?;
        let here = above.entry(owner).or_insert_with(|| self.above([owner]));
        self.own(callee, &|t| here.contains(t))
    }

    /// The function of the project that `callee` names in this file's tests.
    pub(super) fn own_in_tests<'a>(&self, callee: &'a str) -> Option<&'a str> {
        if self.imported.contains_key(callee) {
            return self.is_own_import(callee).then_some(callee);
        }
        self.own(callee, &|t| self.visible.contains(t))
    }

    /// Whether a name this file imports is a function of the project.
    fn is_own_import(&self, name: &str) -> bool {
        self.imported.get(name).is_some_and(|from| {
            let ty = type_name(from);
            if is_type(ty) {
                self.declares_in(name, ty)
            } else {
                !is_library(from) && self.has(name, NO_TYPE)
            }
        })
    }

    /// The functions of the file, and the types they return.
    pub(crate) fn returned(&self) -> impl Iterator<Item = (&str, &str)> {
        self.returns
            .iter()
            .flat_map(|(name, types)| types.iter().map(move |t| (name.as_str(), t.as_str())))
    }

    /// Whether some function called `name` starts a chain.
    pub(super) fn is_start(&self, name: &str) -> bool {
        self.starts.contains(name)
    }

    /// Whether `callee` only starts a chain on a type of the project.
    pub(super) fn starts_own_chain(&self, callee: &str) -> bool {
        self.own_in_tests(callee).is_some_and(|name| {
            self.starts.contains(name)
                && self
                    .returns
                    .get(name)
                    .is_some_and(|t| t.iter().all(|t| self.bases.contains_key(t)))
        })
    }

    /// Works out what the tests of this file see, now that the package's
    /// types are known.
    pub(super) fn settle(&mut self) {
        self.visible = self
            .above(self.tests.iter().chain(&self.opened).map(String::as_str))
            .into_iter()
            .map(str::to_string)
            .collect();
    }

    /// `types` and all they extend, and what is included everywhere.
    fn above<'a>(&'a self, types: impl IntoIterator<Item = &'a str>) -> BTreeSet<&'a str> {
        let mut open: Vec<&str> = types.into_iter().chain([NO_TYPE]).collect();
        let mut seen = BTreeSet::new();
        for _ in 0..ANCESTORS {
            let mut next = Vec::new();
            for t in open {
                if seen.insert(t) {
                    next.extend(self.bases.get(t).into_iter().flatten().map(String::as_str));
                }
            }
            if next.is_empty() {
                break;
            }
            open = next;
        }
        seen
    }

    fn has(&self, name: &str, owner: &str) -> bool {
        self.of.get(name).is_some_and(|o| o.contains(owner))
    }

    fn declares(&self, name: &str, here: &dyn Fn(&str) -> bool) -> bool {
        self.of.get(name).is_some_and(|o| o.iter().any(|t| here(t)))
    }

    /// Whether `ty`, or what it extends, declares `name`.
    fn declares_in(&self, name: &str, ty: &str) -> bool {
        let types = self.above([ty]);
        self.declares(name, &|t| types.contains(t))
    }

    fn own<'a>(&self, callee: &'a str, here: &dyn Fn(&str) -> bool) -> Option<&'a str> {
        let callee = callee.trim();
        let Some((receiver, name)) = callee.rsplit_once('.') else {
            let name = callee.trim_matches('`');
            return (self.has(name, NO_TYPE) || self.declares(name, here)).then_some(name);
        };
        let name = name.trim_matches('`');
        if !self.of.contains_key(name) || receiver == "super" {
            return None;
        }
        if matches!(receiver, "this" | "self") {
            return self.declares(name, here).then_some(name);
        }
        let own = match self.type_of(receiver, here) {
            Some(t) => self.declares_in(name, t),
            None => false,
        };
        // Or an extension function.
        (own || self.has(name, NO_TYPE)).then_some(name)
    }

    /// The type of what a call is made on, where the file shows it:
    /// `PayChecker`, `checker`, `new PayChecker()`, `assertThat(order).isOpen()`.
    fn type_of<'a>(&'a self, receiver: &'a str, here: &dyn Fn(&str) -> bool) -> Option<&'a str> {
        if receiver.len() > LONGEST {
            return None;
        }
        let only = |types: Option<&'a BTreeSet<String>>| {
            types
                .filter(|t| t.len() == 1)
                .and_then(|t| t.first())
                .map(String::as_str)
        };
        let mut ty: Option<&str> = None;
        let mut first = true;
        for (name, called) in links(receiver) {
            if first && matches!(name, "this" | "self") {
                continue;
            }
            // `as_written` took the space out of `new PayChecker()`.
            let made = name.strip_prefix("new").filter(|n| is_type(n));
            ty = match ty {
                Some(t) if name == "new" => Some(t),
                Some(t) if called => self
                    .declares_in(name, t)
                    .then(|| only(self.returns.get(name)))
                    .flatten(),
                _ if made.is_some() && called => made,
                _ if is_type(name) => Some(name),
                None if first && called => self
                    .is_own_import(name)
                    .then_some(name)
                    .or_else(|| self.own(name, here))
                    .and_then(|name| only(self.returns.get(name))),
                None if first => only(self.vars.get(name.trim_start_matches('@'))),
                _ => return None,
            };
            first = false;
            ty?;
        }
        ty
    }
}

/// The links of a chain, `a.b(c.d()).e`: each name, and whether it is called.
pub(super) fn links(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let (mut from, mut name_end, mut depth) = (0, None, 0usize);
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some(_), '\\') => escaped = true,
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '{' | '[' | '<') => {
                if depth == 0 && name_end.is_none() {
                    name_end = Some(i);
                }
                depth += 1;
            }
            (None, ')' | '}' | ']' | '>') => depth = depth.saturating_sub(1),
            (None, '.' | ':') if depth == 0 => {
                if i > from {
                    out.push((&text[from..name_end.unwrap_or(i)], name_end.is_some()));
                }
                (from, name_end) = (i + 1, None);
            }
            _ => {}
        }
    }
    if text.len() > from {
        out.push((
            &text[from..name_end.unwrap_or(text.len())],
            name_end.is_some(),
        ));
    }
    out
}
