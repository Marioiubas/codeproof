//! JavaScript and TypeScript: the stand-ins of a test file (see
//! [`super::stand_in`]): a module that is mocked, whole or in part, a spy
//! with a value of its own (Jest, Vitest, Sinon, Jasmine, `node:test`,
//! testdouble), a member that is assigned; put in place by the test, by its
//! suite or file, or by a hook.

use super::node_text;
use super::stand_in::{Index, Kind, LOCAL, Place, SEP, Says, only_called, other_names};
use crate::walk::{Visit, preorder, preorder_with};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

mod own;

/// How many steps a name is followed.
const DEEP: usize = 6;

/// What a variable of a function holds.
#[derive(Debug, Clone)]
enum Bound<'t> {
    Is(Node<'t>),
    /// A spy, on what.
    Spy(String),
    /// `const { verify } = require("./auth")`: the member it was then.
    Member(String),
    Other,
}

#[derive(Debug, Default)]
struct Scope<'t, 's> {
    locals: BTreeMap<&'s str, Vec<(usize, Bound<'t>)>>,
    index: Index,
    /// Stand-ins for so many calls only: `mockReturnValueOnce`.
    once: BTreeMap<String, usize>,
    /// Those that may run the code for some calls, whatever they are told
    /// for all: `mockImplementationOnce(real)`.
    mixed: BTreeSet<String>,
    /// The calls whose spy is known by a name, or thrown away.
    kept: BTreeSet<usize>,
    /// Where the modules are loaded anew: only what mocks a module is left.
    fresh: Option<usize>,
    /// The statements of a file or suite, whose variables the tests see.
    top: bool,
    /// So are those a hook sets that are not its own.
    hook: bool,
    /// Where it puts back what a hook may have replaced.
    restored: Option<usize>,
}

/// What a file replaces, and what its names stand for.
#[derive(Default)]
pub(super) struct FileStandIns<'t, 's> {
    source: &'s str,
    /// Local names, what they import, and whether they are bound to that for
    /// good: `const { verify } = require("./auth")` keeps the function that
    /// was there.
    imports: BTreeMap<&'s str, (String, bool)>,
    /// Those of them that are the project's own.
    code: BTreeSet<&'s str>,
    /// What the variables outside of the tests are given.
    vars: BTreeMap<&'s str, Node<'t>>,
    functions: BTreeMap<&'s str, Node<'t>>,
    everywhere: Index,
    /// Of these, what mocks a module, however often that is loaded.
    mocked: Index,
    /// The names that the file, a suite or a hook knows a stand-in by.
    links: Index,
    /// The modules that are mocked as a whole for every test.
    pub(super) modules: BTreeSet<String>,
    /// Whether a hook runs the code.
    set_up_runs: bool,
    /// Whether one does more with it than to make objects, once that is asked.
    set_up_uses: OnceCell<bool>,
    hooks: Vec<Node<'t>>,
    /// How many mocks in one another are being read.
    within: Cell<usize>,
    /// What is known to be the test's own (see [`own`]), by node.
    owns: RefCell<BTreeMap<usize, Option<bool>>>,
    /// Where such a value makes an object of the project.
    given: RefCell<BTreeSet<usize>>,
    /// Where the last chain of calls begins, and where its first name ends.
    rooted: Cell<Option<(usize, usize)>>,
}

pub(super) struct TestStandIns<'f, 't, 's> {
    file: &'f FileStandIns<'t, 's>,
    scope: Scope<'t, 's>,
    /// The modules this test mocks.
    pub(super) modules: BTreeSet<String>,
    /// The function of the test, and whether it runs any of the code.
    callback: Node<'t>,
    calls: OnceCell<(Calls, Vec<usize>)>,
}

/// What a test calls.
#[derive(Debug, Clone, Copy, Default)]
struct Calls {
    code: bool,
    mocks: bool,
    /// Something not known, which may run the code too.
    other: bool,
}

/// How a module is mocked: as a whole or not, and what these exports are.
struct Mocked {
    whole: bool,
    parts: Vec<(String, Kind)>,
    /// An export, and the variable of the file that it calls or is.
    links: Vec<(String, String)>,
}

impl Mocked {
    fn new(whole: bool) -> Self {
        Self {
            whole,
            parts: Vec::new(),
            links: Vec::new(),
        }
    }

    /// Nothing of the code is left in it.
    fn is_whole(&self) -> bool {
        self.whole && !self.parts.iter().any(|(_, k)| *k == Kind::Open)
    }
}

/// What a call that makes a spy does.
struct Spy {
    path: String,
    /// `None`: the code still runs.
    kind: Option<Kind>,
    /// For how many calls, when not for all.
    once: Option<usize>,
    /// The code may run for some calls.
    mixed: bool,
}

/// `../src/auth.js` and `../src/auth` are one module.
fn module_path(spec: &str) -> String {
    let spec = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"]
        .iter()
        .find_map(|e| spec.strip_suffix(e))
        .unwrap_or(spec);
    spec.strip_suffix("/index").unwrap_or(spec).to_string()
}

fn is_function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
    )
}

fn arguments<'t>(call: Node<'t>) -> Vec<Node<'t>> {
    let Some(args) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let mut w = args.walk();
    args.named_children(&mut w)
        .filter(|a| a.kind() != "comment")
        .collect()
}

/// Without what changes nothing of a value: `(x as jest.Mock)`, `await x`.
pub(super) fn bare(mut n: Node<'_>) -> Node<'_> {
    loop {
        let inner = match n.kind() {
            "parenthesized_expression"
            | "await_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression" => n.named_child(0),
            // `<jest.Mock>x`
            "type_assertion" => n.named_child(n.named_child_count().saturating_sub(1)),
            _ => None,
        };
        match inner {
            Some(c) => n = c,
            None => return n,
        }
    }
}

/// The methods called on `n` one after the other, first to last, and what
/// they are called on: `jest.fn()` of `jest.fn().mockReturnValue(1)`.
fn chain<'t, 's>(n: Node<'t>, source: &'s str) -> (Node<'t>, Vec<(&'s str, Node<'t>)>) {
    let mut links = Vec::new();
    let mut n = bare(n);
    while n.kind() == "call_expression" && links.len() < 64 {
        let Some(f) = n
            .child_by_field_name("function")
            .filter(|f| f.kind() == "member_expression")
        else {
            break;
        };
        let (Some(mut on), Some(name)) = (
            f.child_by_field_name("object"),
            f.child_by_field_name("property"),
        ) else {
            break;
        };
        // Jasmine's `.and.returnValue(…)`.
        if on.kind() == "member_expression"
            && let (Some(o), Some(p)) = (
                on.child_by_field_name("object"),
                on.child_by_field_name("property"),
            )
            && matches!(node_text(p, source), "and" | "mock")
        {
            on = o;
        }
        let on = bare(on);
        if on.kind() != "call_expression" {
            break;
        }
        links.push((node_text(name, source), n));
        n = on;
    }
    links.reverse();
    (n, links)
}

/// Whether a method of a mock says what it gives back, and for one call.
fn says_what(name: &str) -> Option<bool> {
    let once = name.ends_with("Once");
    let of = name.strip_suffix("Once").unwrap_or(name);
    matches!(
        of,
        "mockReturnValue"
            | "mockImplementation"
            | "mockResolvedValue"
            | "mockRejectedValue"
            | "mockThrow"
            | "returns"
            | "returnsArg"
            | "returnsThis"
            | "resolves"
            | "resolvesArg"
            | "rejects"
            | "throws"
            | "callsFake"
            | "returnValue"
            | "returnValues"
            | "callFake"
            | "throwError"
            | "resolveTo"
            | "rejectWith"
            | "value"
            | "get"
    )
    .then_some(once)
}

/// Whether a method of a mock is for some calls of it only.
fn is_for_some(name: &str) -> bool {
    name == "withArgs"
        || name == "withExactArgs"
        || (name.starts_with("on") && name.ends_with("Call"))
}

/// Whether a method of a mock asks it for something, and changes nothing.
fn asks_a_mock(name: &str) -> bool {
    name.starts_with("called")
        || matches!(
            name,
            "apply"
                | "call"
                | "getCall"
                | "getCalls"
                | "getMockImplementation"
                | "getMockName"
                | "mockClear"
                | "mockName"
                | "resetHistory"
        )
}

impl<'t, 's> FileStandIns<'t, 's> {
    pub(super) fn new(root: Node<'t>, source: &'s str) -> Self {
        let mut out = Self {
            source,
            everywhere: Index::new(source.len()),
            ..Self::default()
        };
        let text = |n: Node<'_>| node_text(n, source).trim();
        // The hooks, and the bodies of suites, each with the range it is for.
        let mut hooks: Vec<(Node<'t>, (usize, usize), bool)> = Vec::new();
        let mut suites: Vec<(Node<'t>, (usize, usize))> = vec![(root, (0, source.len()))];
        preorder_with(root, ((0, source.len()), true), |n, &(range, outside)| {
            match n.kind() {
                "import_statement" => {
                    out.import(n);
                    return None;
                }
                "function_declaration" if outside => {
                    if let Some(name) = n.child_by_field_name("name") {
                        out.functions.insert(text(name), n);
                    }
                }
                "variable_declarator" if outside => {
                    if let (Some(name), Some(value)) = (
                        n.child_by_field_name("name"),
                        n.child_by_field_name("value"),
                    ) && !out.requires(name, value)
                        && name.kind() == "identifier"
                    {
                        out.vars.insert(text(name), value);
                    }
                }
                "call_expression" => {
                    let callee = n.child_by_field_name("function").map_or("", |f| {
                        // Long only when it is a table's.
                        match f.end_byte() - f.start_byte() > 64 {
                            true => source
                                .get(f.start_byte()..f.start_byte() + 64)
                                .unwrap_or(""),
                            false => text(f),
                        }
                    });
                    let given = arguments(n).into_iter().rfind(|a| is_function(*a));
                    let word = callee.split(['.', '(', '`']).next().unwrap_or("");
                    let last = callee.rsplit('.').next().unwrap_or("");
                    if let Some(g) = given {
                        let is_hook = |w: &str| {
                            matches!(
                                w,
                                "beforeEach"
                                    | "beforeAll"
                                    | "before"
                                    | "setup"
                                    | "suiteSetup"
                                    | "aroundEach"
                            )
                        };
                        if outside && (is_hook(word) || is_hook(last)) {
                            let once = |w: &str| matches!(w, "beforeAll" | "before" | "suiteSetup");
                            hooks.push((g, range, !once(word) && !once(last)));
                            return Some((range, false));
                        }
                        if outside
                            && matches!(
                                word.trim_start_matches(['f', 'x']),
                                "describe" | "context" | "suite"
                            )
                        {
                            let range = (g.start_byte(), g.end_byte());
                            suites.push((g, range));
                            return Some((range, true));
                        }
                    }
                }
                // `limiter = new RateLimiter(3)` in a hook.
                "assignment_expression" => {
                    if let (Some(l), Some(r)) = (
                        n.child_by_field_name("left"),
                        n.child_by_field_name("right"),
                    ) && l.kind() == "identifier"
                        && matches!(bare(r).kind(), "new_expression" | "call_expression")
                    {
                        out.vars.insert(text(l), r);
                    }
                }
                _ => {}
            }
            // A suite's function is one that runs at once.
            Some((
                range,
                outside && !(is_function(n) && range.0 != n.start_byte()),
            ))
        });
        let mut mocked = Index::new(source.len());
        // By suite: what is in place when a test of it begins. What a hook
        // sets is new, with all its members.
        let mut by_range: BTreeMap<(usize, usize), BTreeMap<String, Kind>> = BTreeMap::new();
        let mut leaves = |range: (usize, usize), mut index: Index, links: &mut Index| {
            for a in index.named() {
                for b in other_names(&[&index], &a, usize::MAX - 1, false).unwrap_or_default() {
                    if !a.contains('@') && !b.contains('@') {
                        links.link(&a, &b, 0, usize::MAX);
                    }
                }
            }
            index.close();
            let of = by_range.entry(range).or_default();
            for (path, kind) in index.active(usize::MAX - 1) {
                if path.starts_with(LOCAL) && path.contains('@') {
                    continue;
                }
                let first = format!("{path}{SEP}");
                let members = of.range(first.clone()..);
                let members = members.take_while(|(p, _)| p.starts_with(&first));
                let members: Vec<String> = members.map(|(p, _)| p.clone()).collect();
                for m in members {
                    of.remove(&m);
                }
                of.insert(path, kind);
            }
        };
        let mut links = Index::new(source.len());
        for (body, range) in suites {
            let mut scope = Scope {
                index: Index::new(usize::MAX),
                top: true,
                ..Scope::default()
            };
            out.read(body, &mut scope, false);
            for (spec, how) in out.mocked_modules(body, false) {
                let whole = how.is_whole();
                replaces(&mut mocked, &mut links, &module_path(&spec), how, range);
                if whole && range.0 == 0 {
                    out.modules.insert(spec);
                }
            }
            leaves(range, scope.index, &mut links);
        }
        out.hooks = hooks.iter().map(|(h, ..)| *h).collect();
        out.set_up_runs = hooks.iter().any(|(h, ..)| out.runs_code(*h));
        // `beforeAll` goes first, else they run as they are written.
        hooks.sort_by_key(|(_, _, each)| *each);
        out.links = links;
        for (hook, range, _) in hooks {
            let mut scope = Scope {
                index: Index::new(usize::MAX),
                hook: true,
                ..Scope::default()
            };
            out.read(hook, &mut scope, true);
            let mut links = std::mem::take(&mut out.links);
            for (spec, how) in out.mocked_modules(hook, true) {
                replaces(&mut mocked, &mut links, &module_path(&spec), how, range);
            }
            leaves(range, scope.index, &mut links);
            out.links = links;
        }
        let mut all = Index::new(source.len());
        for (range, of) in by_range {
            for (path, kind) in of {
                all.put(&path, kind, range);
            }
        }
        all.close();
        mocked.close();
        out.everywhere = all;
        out.mocked = mocked;
        out
    }

    fn note(&mut self, local: &'s str, spec: &str, path: String, fixed: bool) {
        if !super::ts::is_test_framework_module(spec) {
            self.code.insert(local);
        }
        self.imports.insert(local, (path, fixed));
    }

    fn import(&mut self, n: Node<'t>) {
        let source = self.source;
        let Some(from) = n.child_by_field_name("source") else {
            return;
        };
        let spec = node_text(from, source).trim().trim_matches(['"', '\'']);
        let module = module_path(spec);
        let mut found = Vec::new();
        preorder(n, |c, _| match c.kind() {
            "import_specifier" => {
                let name = c.child_by_field_name("name");
                if let Some(name) = name {
                    let local = c.child_by_field_name("alias").unwrap_or(name);
                    let what = node_text(name, source).trim();
                    found.push((
                        node_text(local, source).trim(),
                        format!("{module}{SEP}{what}"),
                    ));
                }
                Visit::Skip
            }
            "namespace_import" => {
                let name = c.named_child(0).map(|n| node_text(n, source).trim());
                found.extend(name.map(|n| (n, module.clone())));
                Visit::Skip
            }
            "import_clause" => {
                let default = c.named_child(0).filter(|d| d.kind() == "identifier");
                found.extend(default.map(|d| {
                    let name = node_text(d, source).trim();
                    (name, format!("{module}{SEP}default"))
                }));
                Visit::Descend
            }
            _ => Visit::Descend,
        });
        for (local, path) in found {
            self.note(local, spec, path, false);
        }
    }

    /// `const auth = require("./auth")`, `const { verify } = require("./auth")`.
    fn requires(&mut self, name: Node<'t>, value: Node<'t>) -> bool {
        let source = self.source;
        let Some(spec) = required(bare(value), source) else {
            return false;
        };
        let module = module_path(spec);
        if name.kind() == "identifier" {
            self.note(node_text(name, source).trim(), spec, module, false);
            return true;
        }
        for (what, local) in unpacked(name, source) {
            self.note(local, spec, format!("{module}{SEP}{what}"), true);
        }
        true
    }

    /// The modules that calls in `body` mock: with `inside`, also those in
    /// functions within it.
    fn mocked_modules(&self, body: Node<'t>, inside: bool) -> Vec<(String, Mocked)> {
        let mut out = Vec::new();
        preorder(body, |n, _| {
            if n.id() != body.id() && !inside && is_function(n) {
                return Visit::Skip;
            }
            if n.kind() == "call_expression" {
                out.extend(self.mocks_module(n));
            }
            Visit::Descend
        });
        out
    }

    /// Whether a hook calls anything of the code.
    fn runs_code(&self, hook: Node<'t>) -> bool {
        let mut found = false;
        preorder(hook, |c, _| {
            if matches!(c.kind(), "call_expression" | "new_expression") {
                found |= self.code.contains(self.root(c));
            }
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// `jest.mock("./auth", () => ({ … }))`, also the next in a chain of them.
    fn mocks_module(&self, n: Node<'t>) -> Option<(String, Mocked)> {
        let source = self.source;
        let f = n
            .child_by_field_name("function")
            .filter(|f| f.kind() == "member_expression")?;
        if !matches!(
            node_text(f.child_by_field_name("property")?, source),
            "mock" | "doMock" | "unstable_mockModule" | "module" | "setMock"
        ) {
            return None;
        }
        let mut on = f.child_by_field_name("object")?;
        for _ in 0..256 {
            if on.kind() != "call_expression" {
                break;
            }
            on = on
                .child_by_field_name("function")?
                .child_by_field_name("object")?;
        }
        if !matches!(
            node_text(on, source).trim(),
            "jest" | "vi" | "vitest" | "mock"
        ) {
            return None;
        }
        let args = arguments(n);
        let first = bare(*args.first()?);
        let spec = match first.kind() {
            "string" => node_text(first, source).trim().trim_matches(['"', '\'']),
            // `vi.mock(import("./auth"), …)`
            _ => required(first, source)?,
        };
        let spec = spec.to_string();
        let Some(factory) = args.get(1).map(|a| bare(*a)) else {
            return Some((spec, Mocked::new(true)));
        };
        let empty = Scope::default();
        if factory.kind() == "object" {
            // `vi.mock("./auth", { spy: true })` calls through.
            let spies = members(factory, source).iter().any(|(k, _)| *k == "spy");
            return Some((spec, Mocked::new(!spies)));
        }
        if !is_function(factory) {
            return Some((spec, Mocked::new(false)));
        }
        // Does it start from the module as it is?
        let original = factory
            .child_by_field_name("parameters")
            .and_then(|p| p.named_child(0))
            .or_else(|| factory.child_by_field_name("parameter"))
            .map(|p| p.child_by_field_name("pattern").unwrap_or(p))
            .map(|p| node_text(p, source).trim());
        let inside = factory
            .child_by_field_name("body")
            .map_or(0, |b| b.start_byte());
        let mut real = false;
        let mut objects: Vec<Node<'t>> = Vec::new();
        let mut parts = Vec::new();
        let mut links = Vec::new();
        let mut calls_what = |name: &str, value: Node<'t>| {
            let all = self.stand_ins_of(value, &empty, usize::MAX);
            links.extend(all.into_iter().map(|own| (name.to_string(), own)));
        };
        preorder(factory, |c, _| {
            match c.kind() {
                // Named, not called: the grammar takes the call with
                // `<typeof import("./auth")>` for a comparison.
                "identifier" | "member_expression" => {
                    let name = node_text(c, source).trim();
                    real |= matches!(
                        name,
                        "jest.requireActual" | "vi.importActual" | "vi.importOriginal"
                    ) || (Some(name) == original && c.start_byte() >= inside);
                }
                "object" => {
                    objects.push(c);
                }
                // `actual.verify = jest.fn()`
                "assignment_expression" => {
                    if let (Some(l), Some(r)) = (
                        c.child_by_field_name("left"),
                        c.child_by_field_name("right"),
                    ) && let Some(name) = l.child_by_field_name("property")
                    {
                        let kind = self.put_by(r, &empty, usize::MAX);
                        calls_what(node_text(name, source), r);
                        parts.push((node_text(name, source).to_string(), kind));
                    }
                }
                _ => {}
            }
            Visit::Descend
        });
        if !real && objects.is_empty() && self.own(factory, &empty, usize::MAX, 0).is_none() {
            return Some((spec, Mocked::new(false)));
        }
        // The outermost: what is within another is a member of it.
        let mut end = 0;
        for o in objects {
            if o.start_byte() < end {
                continue;
            }
            end = o.end_byte();
            for (name, value) in members(o, source) {
                calls_what(name, value);
                parts.push((name.to_string(), self.put_by(value, &empty, usize::MAX)));
            }
        }
        // Data of a module that is mocked as a whole is part of the whole.
        parts.retain(|(_, k)| real || *k != Kind::Set);
        Some((
            spec,
            Mocked {
                whole: !real,
                parts,
                links,
            },
        ))
    }

    /// The stand-ins of one test.
    pub(super) fn test(&self, callback: Node<'t>) -> TestStandIns<'_, 't, 's> {
        let mut scope = Scope {
            index: Index::new(callback.end_byte()),
            ..Scope::default()
        };
        let mut modules = BTreeSet::new();
        for (spec, how) in self.mocked_modules(callback, true) {
            let range = (callback.start_byte(), callback.end_byte());
            let whole = how.is_whole();
            let mut links = Index::new(0);
            let module = module_path(&spec);
            replaces(&mut scope.index, &mut links, &module, how, range);
            for a in links.named() {
                for b in other_names(&[&links], &a, 0, false).unwrap_or_default() {
                    scope.index.link(&a, &b, 0, usize::MAX);
                }
            }
            if whole {
                modules.insert(spec);
            }
        }
        self.read(callback, &mut scope, true);
        scope.index.close();
        TestStandIns {
            file: self,
            scope,
            modules,
            callback,
            calls: OnceCell::new(),
        }
    }

    /// Reads what a function does: with `inside`, also what those within it
    /// do, which it calls or hands on.
    fn read(&self, body: Node<'t>, scope: &mut Scope<'t, 's>, inside: bool) {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        // The blocks that end what `using` declares in them.
        let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
        let mut around: Vec<usize> = Vec::new();
        preorder(body, |n, _| {
            while let Some((end, start, mark)) = blocks.pop_if(|b| b.0 <= n.start_byte()) {
                scope.index.undo(mark, start, end);
            }
            while around.pop_if(|end| *end <= n.start_byte()).is_some() {}
            if n.id() != body.id() && is_function(n) {
                if !inside {
                    return Visit::Skip;
                }
                for p in ["parameters", "parameter"] {
                    if let Some(p) = n.child_by_field_name(p) {
                        self.binds(p, n.start_byte(), scope);
                    }
                }
            }
            let at = n.end_byte();
            match n.kind() {
                "statement_block" => around.push(at),
                "lexical_declaration" | "using_declaration" | "variable_declaration"
                    if text(n).starts_with("using ") || text(n).starts_with("await using ") =>
                {
                    let end = around.last().copied().unwrap_or(body.end_byte());
                    blocks.push((end, n.start_byte(), scope.index.mark()));
                }
                // Thrown away, or given to whoever runs the hook.
                "expression_statement" | "return_statement" => {
                    scope.kept.extend(n.named_child(0).map(|c| bare(c).id()));
                }
                "arrow_function" => {
                    let gives = n.child_by_field_name("body");
                    scope.kept.extend(gives.map(|c| bare(c).id()));
                }
                "unary_expression" | "update_expression" | "augmented_assignment_expression" => {
                    let changes = n.kind() != "unary_expression"
                        || n.child_by_field_name("operator")
                            .is_some_and(|o| o.kind() == "delete");
                    let of = n
                        .child_by_field_name("argument")
                        .or_else(|| n.child_by_field_name("left"));
                    if let Some(of) = of.filter(|_| changes) {
                        self.changes_what(bare(of), scope, at);
                    }
                }
                "variable_declarator" => {
                    let Some(name) = n.child_by_field_name("name") else {
                        return Visit::Descend;
                    };
                    match n.child_by_field_name("value") {
                        Some(value) if name.kind() == "identifier" => {
                            let own = scope.local(text(name), at);
                            self.gives(text(name), &own, value, at, scope);
                        }
                        value => {
                            let from = value.and_then(|v| required(bare(v), self.source));
                            for (what, local) in unpacked(name, self.source) {
                                let held = from.map_or(Bound::Other, |spec| {
                                    Bound::Member(format!("{}{SEP}{what}", module_path(spec)))
                                });
                                bind(scope, local, at, held);
                            }
                        }
                    }
                }
                "for_in_statement" => {
                    if let Some(l) = n.child_by_field_name("left") {
                        self.binds(l, n.start_byte(), scope);
                    }
                    // `for (const m of [send, load])`
                    let from = n.child_by_field_name("right").map(bare);
                    let calls = || {
                        let name = n.child_by_field_name("left")?;
                        let body = n.child_by_field_name("body")?;
                        let name = node_text(name, self.source).trim();
                        Some(only_called(body, name, self.source))
                    };
                    if let Some(from) = from.filter(|f| f.kind() == "array")
                        && !calls().unwrap_or(false)
                    {
                        self.gives_away(from, scope, from.end_byte());
                    }
                }
                "assignment_expression" => self.assigns(n, scope),
                // The calls a chain goes on from are read with it.
                "call_expression" if self.calls(n, scope) => return Visit::Skip,
                _ => {}
            }
            Visit::Descend
        });
        while let Some((end, start, mark)) = blocks.pop() {
            scope.index.undo(mark, start, end);
        }
    }

    /// The variables that hold a mock and that `value` is, or calls when it
    /// is called.
    fn stand_ins_of(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Vec<String> {
        let mut out = Vec::new();
        let value = bare(value);
        if value.kind() != "identifier" && !is_function(value) {
            return out;
        }
        let mut left = 512;
        preorder(value, |n, _| {
            if n.kind() == "identifier"
                && let Some(p) = self.place(n, scope, at, 0)
                && p.own.starts_with(LOCAL)
                && !p.own.starts_with(NEW)
            {
                let mock = || match self.vars.get(node_text(n, self.source).trim()) {
                    Some(v) if self.bound(n, scope, at).is_none() => {
                        self.kind_of_mock(*v, scope, at).is_some()
                            || self.spies(*v, scope, at).is_some()
                    }
                    _ => false,
                };
                if n.id() == value.id()
                    || self.now(&p, scope, at).is_some_and(Kind::is_stand_in)
                    || self.spied(n, scope, at).is_some()
                    || mock()
                {
                    out.push(p.own);
                }
            }
            left -= 1;
            if left == 0 {
                Visit::Stop
            } else {
                Visit::Descend
            }
        });
        out
    }

    /// `value` is known as `path` too.
    fn shares(&self, value: Node<'t>, path: &str, scope: &mut Scope<'t, 's>, at: usize) {
        for own in self.stand_ins_of(value, scope, at) {
            scope.index.link(path, &own, at, usize::MAX);
        }
    }

    /// All other names of `path`, those of a hook too.
    fn others(
        &self,
        path: &str,
        scope: &Scope<'t, 's>,
        at: usize,
        members: bool,
    ) -> Option<Vec<String>> {
        other_names(&[&scope.index, &self.links], path, at, members)
    }

    /// From `at` on `path` is this, under all its names.
    fn changes(&self, path: &str, kind: Kind, scope: &mut Scope<'t, 's>, at: usize) {
        let members = matches!(kind, Kind::Lost | Kind::Open);
        match self.others(path, scope, at, members) {
            Some(all) => {
                for p in all {
                    let kind = scope.index.with(&p, kind);
                    scope.index.change(&p, kind, at);
                }
                scope.index.change(path, kind, at);
            }
            // Too many to follow.
            None => {
                scope.index.end_all(at);
                scope.restored.get_or_insert(at);
            }
        }
    }

    /// `path` is used in a way that may change what is in place there.
    fn loses(&self, path: &str, scope: &mut Scope<'t, 's>, at: usize) {
        if !path.starts_with(NEW) {
            self.changes(path, Kind::Lost, scope, at);
        }
    }

    /// `delete limiter.allow`, `limiter.count += 1`, `table[key] = fake`.
    fn changes_what(&self, n: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        if !matches!(n.kind(), "member_expression" | "subscript_expression") {
            return;
        }
        match self.place(n, scope, at, 0) {
            Some(p) => self.loses(&p.own, scope, at),
            None => {
                if let Some(of) = n.child_by_field_name("object") {
                    self.gives_away(of, scope, at);
                }
            }
        }
    }

    /// All that `n` names may be changed from here on: it is handed to
    /// something not known, or kept under a name that is not followed.
    fn gives_away(&self, n: Node<'t>, scope: &mut Scope<'t, 's>, at: usize) {
        let mut given = Vec::new();
        preorder(n, |a, _| match a.kind() {
            "identifier" | "member_expression" | "shorthand_property_identifier" => {
                given.push(a);
                Visit::Skip
            }
            "subscript_expression" => {
                given.extend(a.child_by_field_name("object"));
                Visit::Skip
            }
            // `Object.assign(limiter, fakes)` gives `limiter`.
            "call_expression" => {
                if self.place(a, scope, at, 0).is_some() {
                    given.push(a);
                }
                Visit::Skip
            }
            "new_expression" | "template_string" | "string" => Visit::Skip,
            _ if is_function(a) => Visit::Skip,
            _ => Visit::Descend,
        });
        for a in given {
            if let Some(p) = self.place(a, scope, at, 0) {
                self.loses(&p.own, scope, at);
            }
        }
    }

    /// What is in the place of `place` as far as `scope` was read, or what a
    /// hook left there.
    fn now(&self, place: &Place, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        let here = scope.index.now(place, at);
        here.or_else(|| self.everywhere.kind(place, at))
            .or_else(|| self.mocked.kind(place, at))
    }

    fn binds(&self, pattern: Node<'t>, at: usize, scope: &mut Scope<'t, 's>) {
        for (_, local) in unpacked(pattern, self.source) {
            bind(scope, local, at, Bound::Other);
        }
    }

    /// `name` is given a value; `own` is its path from here on.
    fn gives(
        &self,
        name: &'s str,
        own: &str,
        value: Node<'t>,
        at: usize,
        scope: &mut Scope<'t, 's>,
    ) {
        // A variable that the tests see holds something new.
        let shared = !own.contains('@');
        if shared {
            scope.index.unlink(own);
        }
        if let Some(spy) = self.spies(value, scope, at) {
            scope.kept.insert(bare(value).id());
            scope.index.link(own, &spy.path, at, usize::MAX);
            bind(scope, name, at, Bound::Spy(spy.path));
            return;
        }
        if let Some(kind) = self.kind_of_mock(value, scope, at) {
            bind(scope, name, at, Bound::Other);
            scope.index.change(own, kind, at);
            return;
        }
        if shared {
            scope.index.change(own, Kind::Made, at);
        }
        // `{ allow: jest.fn() } as unknown as RateLimiter`
        let made = bare(value);
        if made.kind() == "object" {
            for (member, v) in members(made, self.source) {
                let path = format!("{own}{SEP}{member}");
                match self.kind_of_mock(v, scope, at) {
                    Some(kind) => scope.index.begin(&path, kind, at),
                    None => self.shares(v, &path, scope, at),
                }
            }
        } else if is_function(made) {
            self.shares(made, own, scope, at);
        } else if made.kind() == "array" {
            self.gives_away(made, scope, at);
        }
        bind(scope, name, at, Bound::Is(value));
    }

    fn assigns(&self, n: Node<'t>, scope: &mut Scope<'t, 's>) {
        let (Some(left), Some(right)) = (
            n.child_by_field_name("left").map(bare),
            n.child_by_field_name("right"),
        ) else {
            return;
        };
        let at = n.end_byte();
        match left.kind() {
            "identifier" => {
                let name = node_text(left, self.source).trim();
                // A hook sets what the tests see.
                let shared = (scope.top || scope.hook) && !scope.locals.contains_key(name);
                let own = match shared {
                    true => format!("{LOCAL}{name}"),
                    false => local(name, at),
                };
                let top = std::mem::replace(&mut scope.top, shared);
                self.gives(name, &own, right, at, scope);
                scope.top = top;
            }
            "member_expression" | "subscript_expression" => match self.place(left, scope, at, 0) {
                Some(p) => self.sets(&p.own, right, at, scope),
                None => self.changes_what(left, scope, at),
            },
            _ => {}
        }
    }

    /// A member is given a value.
    fn sets(&self, path: &str, value: Node<'t>, at: usize, scope: &mut Scope<'t, 's>) {
        scope.index.unlink(path);
        if let Some(spy) = self.spies(value, scope, at) {
            scope.kept.insert(bare(value).id());
            self.changes(path, spy.kind.unwrap_or(Kind::Open), scope, at);
            scope.index.link(path, &spy.path, at, usize::MAX);
            return;
        }
        let kind = self.put_by(value, scope, at);
        self.changes(path, kind, scope, at);
        self.shares(value, path, scope, at);
        if bare(value).kind() == "array" {
            self.gives_away(value, scope, at);
        }
    }

    fn put_by(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Kind {
        let kind = self.stands_in(value, scope, at, 0);
        let made = bare(value);
        let of_code = made.kind() == "new_expression" && self.code.contains(self.root(made));
        kind.unwrap_or_else(|| match of_code {
            true => Kind::Made,
            false if self.own(value, scope, at, 0).is_some() => Kind::Set,
            false => Kind::Open,
        })
    }

    /// What a mock is that gives back `value`: what the code can change, it
    /// may have changed once it ran.
    fn gives_kind(&self, value: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        self.own(value, scope, at, 0)?;
        Some(match self.is_fixed(value, scope, at, 0) {
            true => Kind::Whole,
            false => Kind::Fake,
        })
    }

    /// What a mock gives back that is told so by its method `name`; `None`
    /// where the code may run in it.
    fn told(
        &self,
        name: &str,
        value: Option<Node<'t>>,
        scope: &Scope<'t, 's>,
        at: usize,
    ) -> Option<Kind> {
        let Some(value) = value else {
            return Some(Kind::Whole);
        };
        match name.strip_suffix("Once").unwrap_or(name) {
            "mockImplementation" | "callsFake" | "callFake" | "get" => {
                self.does(value, scope, at, 0)
            }
            _ => self.gives_kind(value, scope, at),
        }
    }

    /// Reads a call; true for one that makes a spy, with all it is told.
    fn calls(&self, n: Node<'t>, scope: &mut Scope<'t, 's>) -> bool {
        let at = n.end_byte();
        let source = self.source;
        let Some(f) = n.child_by_field_name("function") else {
            return false;
        };
        if let Some(spy) = self.spies(n, scope, at) {
            if let Some(kind) = spy.kind {
                // One that goes where it is not followed may be told more.
                let kind = match scope.kept.contains(&n.id()) {
                    true => kind,
                    false => Kind::Open,
                };
                if spy.mixed {
                    scope.mixed.insert(spy.path.clone());
                }
                scope.index.change(&spy.path, kind, at);
                match spy.once {
                    Some(times) => drop(scope.once.insert(spy.path, times)),
                    None => drop(scope.once.remove(&spy.path)),
                }
            }
            return true;
        }
        // Those that were for so many calls only.
        if !scope.once.is_empty()
            && let Some(p) = self.place(f, scope, at, 0)
        {
            let others = self.others(&p.own, scope, at, false).unwrap_or_default();
            for path in std::iter::once(p.own).chain(p.class).chain(others) {
                if let Some(left) = scope.once.get_mut(&path) {
                    *left -= 1;
                    if *left == 0 {
                        scope.once.remove(&path);
                        scope.index.end(&path, at);
                    }
                }
            }
        }
        let args = arguments(n);
        if f.kind() == "member_expression"
            && let (Some(on), Some(name)) = (
                f.child_by_field_name("object"),
                f.child_by_field_name("property"),
            )
        {
            let name = node_text(name, source);
            // The mock that is told: that of `spy.and`, `m.mock`.
            let told = match on.kind() {
                "member_expression"
                    if on
                        .child_by_field_name("property")
                        .is_some_and(|p| matches!(node_text(p, source), "and" | "mock")) =>
                {
                    on.child_by_field_name("object").unwrap_or(on)
                }
                _ => on,
            };
            match name {
                "restoreAllMocks" | "restoreAll" | "resetAllMocks" => {
                    scope.index.end_all(at);
                    scope.restored.get_or_insert(at);
                }
                // What is loaded from here on is another object.
                "resetModules" | "isolateModules" | "isolateModulesAsync" => {
                    scope.index.end_all(f.end_byte());
                    scope.fresh.get_or_insert(f.end_byte());
                    return false;
                }
                "restore" | "mockRestore" | "mockReset" | "callThrough" => {
                    let of = self.place(told, scope, at, 0).map(|p| p.own);
                    let known = of.filter(|p| scope.index.is_open(p).is_some());
                    match self.spied(told, scope, at).or(known) {
                        // What was there before it.
                        Some(path) => self.changes(&path, Kind::Open, scope, at),
                        // `auth.verify.mockRestore()` of a hook's, `sinon.restore()`
                        None if name != "mockReset" => {
                            scope.index.end_all(at);
                            scope.restored.get_or_insert(at);
                        }
                        None => {}
                    }
                    return false;
                }
                _ => {}
            }
            // What it says for some calls is read with those it says it for.
            if says_what(name).is_some() {
                let (base, links) = chain(n, source);
                let some = base
                    .child_by_field_name("function")
                    .and_then(|f| f.child_by_field_name("property"));
                if some.is_some_and(|p| is_for_some(node_text(p, source))) {
                    let own = links.iter().all(|(link, call)| {
                        let first = arguments(*call).first().copied();
                        is_for_some(link) || self.told(link, first, scope, at).is_some()
                    });
                    if own {
                        scope.kept.insert(base.id());
                        scope.kept.extend(links.iter().map(|(_, call)| call.id()));
                    }
                }
            }
            // `spy.mockReturnValue(1)`, `auth.verify.mockReturnValue(1)`,
            // `spy.and.returnValue(1)`.
            if let Some(once) = says_what(name) {
                let kind = self.told(name, args.first().copied(), scope, at);
                let path = self.spied(told, scope, at).or_else(|| {
                    let path = self.place(told, scope, at, 0)?.own;
                    // `limiter.get(1)`, `store.value(…)`, `done.resolves(1)`
                    // may be methods of anything.
                    let a_mock = name.starts_with("mock")
                        || told.id() != on.id()
                        || scope.index.is_open(&path).is_some()
                        || (kind.is_none() && !matches!(name, "get" | "value"));
                    a_mock.then_some(path)
                });
                if let Some(path) = path {
                    if once && kind.is_none() {
                        scope.mixed.insert(path.clone());
                    }
                    let kind = kind.filter(|_| !scope.mixed.contains(&path));
                    let kind = kind.unwrap_or(Kind::Open);
                    if !once || kind == Kind::Open {
                        self.changes(&path, kind, scope, at);
                        return false;
                    }
                    let all = self.others(&path, scope, at, false).unwrap_or_default();
                    for path in std::iter::once(path).chain(all) {
                        let before = scope.index.is_open(&path).is_some();
                        scope.index.begin(&path, kind, at);
                        // What comes after is that of before.
                        if !before {
                            scope.once.insert(path, 1);
                        }
                    }
                }
                return false;
            }
            // `send.withArgs(1).returns(2)`
            if is_for_some(name)
                && let Some(path) = self.spied(told, scope, at).or_else(|| {
                    let p = self.place(told, scope, at, 0)?;
                    self.now(&p, scope, at)?.is_stand_in().then_some(p.own)
                })
            {
                if !scope.kept.contains(&n.id()) {
                    scope.mixed.insert(path.clone());
                    self.changes(&path, Kind::Open, scope, at);
                }
                return false;
            }
            let on = node_text(on, source).trim();
            if on == "Object" && matches!(name, "assign" | "defineProperty") {
                let of = args.first().and_then(|a| self.place(*a, scope, at, 0));
                let Some(of) = of else { return false };
                match (name, &args[1..]) {
                    ("assign", all) => {
                        for o in all {
                            if o.kind() != "object" {
                                self.loses(&of.own, scope, at);
                                continue;
                            }
                            for (member, v) in members(*o, source) {
                                self.sets(&of.clone().member(member).own, v, at, scope);
                            }
                        }
                    }
                    (_, [name, how, ..]) if how.kind() == "object" => {
                        let Some(name) = string(*name, source) else {
                            self.loses(&of.own, scope, at);
                            return false;
                        };
                        let path = of.member(name).own;
                        for (k, v) in members(*how, source) {
                            match k {
                                "value" => self.sets(&path, v, at, scope),
                                "get" if self.stands_in(v, scope, at, 0).is_some() => {
                                    scope.index.begin(&path, Kind::Read, at);
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => self.loses(&of.own, scope, at),
                }
                return false;
            }
        }
        self.uses(n, f, &args, scope, at);
        false
    }

    /// What a call may do to a stand-in: to those it is given, and to those
    /// of the object it is a method of. A call of the stand-in itself does
    /// nothing.
    fn uses(
        &self,
        n: Node<'t>,
        f: Node<'t>,
        args: &[Node<'t>],
        scope: &mut Scope<'t, 's>,
        at: usize,
    ) {
        let source = self.source;
        let callee = node_text(f, source);
        if callee.starts_with("expect") || callee.starts_with("assert") {
            return;
        }
        let object = match f.kind() {
            "member_expression" => f.child_by_field_name("object").map(bare),
            _ => None,
        };
        let name = f.child_by_field_name("property");
        let name = name.map_or("", |p| node_text(p, source).trim());
        let place = self.place(f, scope, at, 0);
        let now = place.and_then(|p| self.now(&p, scope, at));
        let changes = matches!(name, "setPrototypeOf" | "defineProperties");
        if now.is_some_and(Kind::is_stand_in) || (self.is_a_tool(self.root(n), scope) && !changes) {
            return;
        }
        let of = object.and_then(|o| self.place(o, scope, at, 0));
        match (object, of) {
            // Of a module nothing but its functions is called.
            (Some(_), Some(of)) if of.own.starts_with(LOCAL) || of.own.contains(SEP) => {
                if !asks_a_mock(name) {
                    self.loses(&of.own, scope, at);
                }
            }
            (Some(o), None) if o.kind() != "call_expression" => self.gives_away(o, scope, at),
            _ => {}
        }
        for a in args {
            self.gives_away(*a, scope, at);
        }
    }

    /// Whether `name` is a tool of the test or the language, and no variable
    /// called like one: `const t = new Till()`.
    fn is_a_tool(&self, name: &str, scope: &Scope<'t, 's>) -> bool {
        let made = self.vars.get(name);
        own::is_no_code(name)
            && !scope.locals.contains_key(name)
            && made.is_none_or(|v| v.kind() != "new_expression")
    }

    /// What the spy in a variable is on.
    fn spied(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<String> {
        match self.bound(n, scope, at) {
            Some((_, Bound::Spy(path))) => Some(path.clone()),
            Some(_) => None,
            // Made by the file or a hook.
            None => {
                let made = self.vars.get(node_text(bare(n), self.source).trim())?;
                self.spies(*made, scope, at).map(|s| s.path)
            }
        }
    }

    /// A call that puts a spy or stub on a member of something.
    fn spies(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Spy> {
        let source = self.source;
        let (base, links) = chain(n, source);
        let f = base
            .child_by_field_name("function")
            .filter(|_| base.kind() == "call_expression")?;
        let (root, method) = match f.kind() {
            "identifier" => ("", node_text(f, source)),
            "member_expression" => (
                node_text(f.child_by_field_name("object")?, source).trim(),
                node_text(f.child_by_field_name("property")?, source),
            ),
            _ => return None,
        };
        let args = arguments(base);
        let [on, name, ..] = args[..] else {
            return None;
        };
        // Whether it replaces the member by itself.
        let (given, replaces) = match method {
            "spyOn" if matches!(root, "jest" | "vi" | "vitest") => (None, false),
            // Jasmine's own; Bun's is imported, and like Jest's.
            "spyOn" | "spyOnProperty" if root.is_empty() || root == "jasmine" => {
                (None, !self.imports.contains_key("spyOn"))
            }
            "stub" if !root.is_empty() && !root.starts_with("cy") => (args.get(2), true),
            "replace" | "replaceGetter" | "replaceProperty" if !root.is_empty() => {
                (args.get(2), true)
            }
            "method" | "getter" if root == "mock" || root.ends_with(".mock") => {
                (args.get(2).filter(|a| a.kind() != "object"), args.len() > 2)
            }
            _ => return None,
        };
        let name = string(name, source)?;
        let path = self.place(on, scope, at, 0)?.member(name).own;
        // What it is given: a function, or for a property its value.
        let mut does = match given {
            Some(g) => self
                .does(*g, scope, at, 0)
                .or_else(|| Some(self.stands_in(*g, scope, at, 0)?.max(Kind::Whole))),
            None => Some(Kind::Whole),
        };
        let mut says = replaces;
        let mut once = 0;
        let mut mixed = false;
        for (link, call) in &links {
            if matches!(
                *link,
                "callThrough" | "mockRestore" | "wrappedMethod" | "restore"
            ) {
                does = None;
            } else if let Some(o) = says_what(link) {
                let first = arguments(*call).first().copied();
                let told = self.told(link, first, scope, at);
                mixed |= o && told.is_none();
                does = does.zip(told).map(|(a, b)| a.max(b));
                once += usize::from(o);
                says |= !o;
            }
        }
        let property = matches!(method, "getter" | "replaceGetter" | "spyOnProperty")
            || args.get(2).and_then(|a| string(*a, source)) == Some("get")
            || links.iter().any(|(l, _)| *l == "get");
        let kind = match () {
            () if !(says || once > 0) => None,
            () if mixed => Some(Kind::Open),
            () if property => does.map(|_| Kind::Read),
            () => does,
        };
        Some(Spy {
            path,
            kind,
            once: (!says && once > 0 && !mixed).then_some(once),
            mixed,
        })
    }

    /// What a mock made on its own stands for: `jest.fn(() => 1)`,
    /// `mock<RateLimiter>()`.
    fn kind_of_mock(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        // `jest.fn(jest.fn(…))`: each asks for what is in it.
        let within = self.within.get();
        if within > DEEP {
            return None;
        }
        self.within.set(within + 1);
        let kind = self.kind_of_made(n, scope, at);
        self.within.set(within);
        kind
    }

    fn kind_of_made(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize) -> Option<Kind> {
        let source = self.source;
        let (base, links) = chain(n, source);
        let f = base
            .child_by_field_name("function")
            .filter(|_| base.kind() == "call_expression")?;
        let callee = node_text(f, source).trim();
        let args = arguments(base);
        let typed = base.child_by_field_name("type_arguments").is_some();
        let makes = matches!(
            callee,
            "jest.fn"
                | "vi.fn"
                | "vitest.fn"
                | "mock.fn"
                | "t.mock.fn"
                | "sinon.stub"
                | "sinon.fake"
                | "sinon.fake.returns"
                | "sinon.fake.resolves"
                | "sinon.fake.rejects"
                | "sinon.fake.throws"
                | "sinon.createStubInstance"
                | "sandbox.stub"
                | "sandbox.fake"
                | "sandbox.createStubInstance"
                | "jasmine.createSpy"
                | "jasmine.createSpyObj"
                | "td.func"
                | "td.function"
                | "td.object"
                | "td.instance"
        ) || (typed
            && matches!(
                callee,
                "mock" | "mockDeep" | "createMock" | "createStubInstance" | "stub"
            ));
        if !makes || (matches!(callee, "sinon.stub" | "sandbox.stub") && args.len() > 1) {
            return None;
        }
        let mut kind = Kind::Whole;
        // `createStubInstance(RateLimiter)` names what it is like.
        let like = callee.ends_with("StubInstance") || callee.starts_with("td.");
        if let Some(first) = args.first().filter(|_| !like) {
            kind = kind.max(match is_function(bare(*first)) {
                true => self.does(*first, scope, at, 0)?,
                false if callee.ends_with("fn") || callee.ends_with("fake") => {
                    self.does(*first, scope, at, 0)?
                }
                false => {
                    self.own(*first, scope, at, 0)?;
                    Kind::Whole
                }
            });
        }
        for (link, call) in &links {
            if *link == "callThrough" {
                return None;
            }
            if says_what(link).is_some() {
                let first = arguments(*call).first().copied();
                kind = kind.max(self.told(link, first, scope, at)?);
            }
        }
        Some(kind)
    }

    /// What a value stands for in the place of a member of the code, `None`
    /// where that is not known to be the test's own.
    fn stands_in(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<Kind> {
        if depth > DEEP {
            return None;
        }
        let n = bare(n);
        match n.kind() {
            _ if is_function(n) => {
                let steady = self.own(n, scope, at, depth)?;
                Some(if steady { Kind::Call } else { Kind::Acts })
            }
            "identifier" => {
                let name = node_text(n, self.source).trim();
                if let Some(p) = self.place(n, scope, at, 0)
                    && p.own.starts_with(LOCAL)
                    && let Some(kind) = scope.index.is_open(&p.own)
                {
                    return Some(kind);
                }
                match self.bound(n, scope, at) {
                    Some((when, Bound::Is(v))) => self.stands_in(*v, scope, *when, depth + 1),
                    Some(_) => None,
                    None => {
                        let known = self.functions.get(name).or_else(|| self.vars.get(name))?;
                        self.stands_in(*known, &Scope::default(), 0, depth + 1)
                    }
                }
            }
            "call_expression" => self.kind_of_mock(n, scope, at),
            _ => None,
        }
    }

    fn bound<'a>(
        &self,
        n: Node<'_>,
        scope: &'a Scope<'t, 's>,
        at: usize,
    ) -> Option<&'a (usize, Bound<'t>)> {
        let n = bare(n);
        if !matches!(n.kind(), "identifier" | "shorthand_property_identifier") {
            return None;
        }
        let all = scope.locals.get(node_text(n, self.source).trim())?;
        let i = all.partition_point(|(when, _)| *when <= at);
        all.get(i.checked_sub(1)?)
    }

    /// What an expression names.
    fn place(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<Place> {
        if depth > DEEP {
            return None;
        }
        let source = self.source;
        let mut members: Vec<&'s str> = Vec::new();
        let mut n = bare(n);
        while members.len() <= 2 * DEEP {
            match n.kind() {
                "member_expression" => {
                    members.push(node_text(n.child_by_field_name("property")?, source).trim());
                }
                // `auth["verify"]`
                "subscript_expression" => {
                    members.push(string(n.child_by_field_name("index")?, source)?);
                }
                _ => break,
            }
            n = bare(n.child_by_field_name("object")?);
        }
        let mut place = match n.kind() {
            "identifier" | "shorthand_property_identifier" => self.names(n, scope, at, depth)?,
            "this" => Place::of(format!("{LOCAL}this")),
            "new_expression" => {
                let of = self.place(n.child_by_field_name("constructor")?, scope, at, depth + 1)?;
                Place {
                    own: format!("{NEW}{}", n.start_byte()),
                    class: Some(format!("{}{SEP}prototype", of.own)),
                    bound: of.bound,
                }
            }
            "call_expression" => match required(n, source) {
                Some(spec) => Place::of(module_path(spec)),
                // `jest.mocked(auth.verify)`
                None => {
                    let f = n.child_by_field_name("function")?;
                    if !matches!(
                        node_text(f, source),
                        "jest.mocked" | "vi.mocked" | "mocked" | "Object.assign"
                    ) {
                        return None;
                    }
                    self.place(*arguments(n).first()?, scope, at, depth + 1)?
                }
            },
            _ => return None,
        };
        while let Some(m) = members.pop() {
            place = place.member(m);
        }
        Some(place)
    }

    fn names(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<Place> {
        let name = node_text(n, self.source).trim();
        let follow = |own: String, value: Node<'t>, at: usize| {
            match self.place(value, scope, at, depth + 1) {
                // Another name of something that has one; not of a member,
                // which may be replaced since.
                Some(p) if !p.own.starts_with(NEW) && bare(value).kind() != "member_expression" => {
                    p
                }
                Some(p) if p.own.starts_with(NEW) => Place { own, ..p },
                _ => Place::of(own),
            }
        };
        if let Some((when, held)) = self.bound(n, scope, at) {
            let own = local(name, *when);
            return Some(match held {
                Bound::Is(v) => follow(own, *v, *when),
                Bound::Member(path) => Place::of(path.clone()).bound(*when, false),
                _ => Place::of(own),
            });
        }
        let own = format!("{LOCAL}{name}");
        if let Some(v) = self.vars.get(name) {
            return Some(follow(own, *v, at));
        }
        Some(match self.imports.get(name) {
            // Only a mock of the whole module reaches it.
            Some((path, true)) => Place::of(format!("{FIXED}{path}")),
            Some((path, false)) => Place::of(path.clone()),
            None => Place::of(own),
        })
    }
}

const NEW: &str = "$new@";
/// Before the path of a name that keeps what the module had when it was
/// loaded.
const FIXED: &str = "$kept\u{1f}";

fn local(name: &str, at: usize) -> String {
    format!("{LOCAL}{name}@{at}")
}

fn replaces(
    index: &mut Index,
    links: &mut Index,
    module: &str,
    how: Mocked,
    range: (usize, usize),
) {
    for (name, own) in how.links {
        links.link(&format!("{module}{SEP}{name}"), &own, 0, usize::MAX);
    }
    // What a factory gives that is not known is not that of before.
    let kind = if how.whole { Kind::Whole } else { Kind::Open };
    if how.whole || how.parts.is_empty() {
        index.put(module, kind, range);
    }
    for (name, kind) in how.parts {
        index.put(&format!("{module}{SEP}{name}"), kind, range);
    }
}

impl Scope<'_, '_> {
    fn local(&self, name: &str, at: usize) -> String {
        match self.top {
            true => format!("{LOCAL}{name}"),
            false => local(name, at),
        }
    }
}

fn bind<'t, 's>(scope: &mut Scope<'t, 's>, name: &'s str, at: usize, held: Bound<'t>) {
    if scope.top && !matches!(held, Bound::Spy(_)) {
        return;
    }
    let of = scope.locals.entry(name).or_default();
    let i = of.partition_point(|(when, _)| *when <= at);
    of.insert(i, (at, held));
}

fn string<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let text = node_text(n, source).trim();
    let inner = text.trim_matches(['"', '\'', '`']);
    (matches!(n.kind(), "string" | "template_string") && !inner.contains(['$', '\\']))
        .then_some(inner)
}

/// The module that `require("./auth")` or `import("./auth")` loads.
fn required<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let f = n
        .child_by_field_name("function")
        .filter(|_| n.kind() == "call_expression")?;
    if !matches!(node_text(f, source).trim(), "require" | "import") {
        return None;
    }
    string(*arguments(n).first()?, source)
}

/// The members of an object that is written out.
fn members<'t, 's>(object: Node<'t>, source: &'s str) -> Vec<(&'s str, Node<'t>)> {
    let mut w = object.walk();
    object
        .named_children(&mut w)
        .filter_map(|m| match m.kind() {
            "pair" => Some((
                node_text(m.child_by_field_name("key")?, source).trim_matches(['"', '\'']),
                m.child_by_field_name("value")?,
            )),
            "method_definition" => Some((node_text(m.child_by_field_name("name")?, source), m)),
            _ => None,
        })
        .collect()
}

/// What a pattern takes apart: the name there, and the name here.
fn unpacked<'s>(pattern: Node<'_>, source: &'s str) -> Vec<(&'s str, &'s str)> {
    let mut out = Vec::new();
    preorder(pattern, |n, _| {
        let text = |n: Node<'_>| node_text(n, source).trim();
        match n.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                out.push((text(n), text(n)));
            }
            "pair_pattern" => {
                if let (Some(k), Some(v)) =
                    (n.child_by_field_name("key"), n.child_by_field_name("value"))
                    && v.kind() == "identifier"
                {
                    out.push((text(k), text(v)));
                    return Visit::Skip;
                }
            }
            "type_annotation" => return Visit::Skip,
            _ => {}
        }
        Visit::Descend
    });
    out
}

impl<'t> TestStandIns<'_, 't, '_> {
    /// Whether a call of `callee` gives back what the test itself put there;
    /// `None` where nothing is known to be replaced.
    pub(super) fn gives_back(&self, callee: Node<'t>) -> Option<bool> {
        Some(self.certain(self.asks(callee, Index::answers)?))
    }

    /// Whether `n` reads a member the test itself set.
    pub(super) fn holds(&self, n: Node<'t>) -> bool {
        self.asks(n, Index::holds)
            .is_some_and(|says| self.certain(says))
    }

    /// Where the objects of the project that stand-ins are given in `range`
    /// are made: they may work out what is asked of them. An error is thrown
    /// as it is.
    pub(super) fn made(&self, range: std::ops::Range<usize>) -> BTreeSet<usize> {
        self.file.given.borrow().range(range).copied().collect()
    }

    /// The object of the project that the file has by `name`, if a stand-in
    /// is given it.
    pub(super) fn made_before(&self, name: &str) -> Option<Node<'t>> {
        let made = self.file.vars.get(name).copied()?;
        let given = self.file.given.borrow();
        given.contains(&made.start_byte()).then_some(made)
    }

    /// Where a name comes from that the file imports.
    pub(super) fn path(&self, n: Node<'t>) -> Option<String> {
        let place = self.file.place(n, &self.scope, n.start_byte(), 0)?;
        let path = place.own.trim_start_matches(FIXED);
        (!path.starts_with(LOCAL)).then(|| path.to_string())
    }

    /// Whether `n` asks anywhere how often or with what a mock was called.
    pub(super) fn asks_for_a_record(&self, n: Node<'t>) -> bool {
        let mut found = false;
        preorder(n, |c, _| {
            found |= c.kind() == "member_expression" && self.is_of_a_record(c);
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// Whether nothing is in place, or was run, before the test begins.
    pub(super) fn is_alone(&self) -> bool {
        self.file.everywhere.is_empty()
            && self.file.mocked.is_empty()
            && self.modules.is_empty()
            && !self.file.set_up_runs
    }

    fn certain(&self, says: Says) -> bool {
        match says {
            Says::Yes => true,
            Says::No | Says::Lost => false,
            // Also after the assertion, which may be in a loop.
            Says::Since(from) => {
                let ran = &self.reads_calls().1;
                ran.last().is_none_or(|last| *last < from)
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.scope.index.is_empty()
            && self.file.everywhere.is_empty()
            && self.file.mocked.is_empty()
    }

    fn asks(&self, n: Node<'t>, ask: Ask) -> Option<Says> {
        self.asks_after(n, ask, self.file.set_up_runs)
    }

    /// `ran`: whether the code ran before the test begins.
    fn asks_after(&self, n: Node<'t>, ask: Ask, ran: bool) -> Option<Says> {
        if self.is_empty() {
            return None;
        }
        let at = n.start_byte();
        let place = self.file.place(n, &self.scope, at, 0)?;
        // What the test itself does is the last word.
        match ask(&self.scope.index, &place, at) {
            // It is another object, but of a class that may be mocked.
            Some(Says::Lost) => {
                let class = place.class.clone();
                let class = class.filter(|_| self.scope.index.is_new(&place, at));
                let class = class.and_then(|c| self.outside(&Place::of(c), at, ask, ran));
                class.or_else(|| self.outside(&place, at, ask, ran).map(|_| Says::No))
            }
            None => self.outside(&place, at, ask, ran),
            here => here,
        }
    }

    /// The same by what was in place before the test.
    fn outside(&self, place: &Place, at: usize, ask: Ask, ran: bool) -> Option<Says> {
        let hooks = ask(&self.file.everywhere, place, at);
        let module = || ask(&self.file.mocked, place, at).filter(|s| *s != Says::Lost);
        let all = match hooks {
            Some(Says::Lost) => module().map(|_| Says::No),
            Some(_) if self.scope.fresh.is_some_and(|f| f <= at) => Some(Says::No),
            Some(says) => Some(says),
            None => module(),
        }?;
        let restored = self.scope.restored.is_some_and(|r| r <= at);
        Some(match all {
            _ if restored => Says::No,
            Says::Since(_) if ran => Says::No,
            Says::Since(_) => Says::Since(0),
            says => says,
        })
    }

    /// Whether a mock of the test may have been called by the code: the test
    /// calls none itself, or it calls something of the project too that it
    /// did not replace.
    pub(super) fn code_runs(&self) -> bool {
        let calls = self.what_it_calls();
        calls.code || !calls.mocks
    }

    fn what_it_calls(&self) -> Calls {
        self.reads_calls().0
    }

    /// With where the calls are that may run the code.
    fn reads_calls(&self) -> &(Calls, Vec<usize>) {
        self.calls.get_or_init(|| self.read_calls())
    }

    fn read_calls(&self) -> (Calls, Vec<usize>) {
        let mut out = Calls::default();
        let mut ran = Vec::new();
        // The calls of a chain begin at one place, and with one name.
        let mut last: Option<(usize, Node<'t>)> = None;
        preorder(self.callback, |n, _| {
            if n.kind() == "call_expression"
                && let Some(f) = n.child_by_field_name("function")
            {
                // `new Carts(repo).save(1)` begins with `Carts`.
                let known = last.filter(|(at, _)| *at == n.start_byte());
                let mut root = known.map_or(f, |(_, root)| root);
                while let Some(o) = match root.kind() {
                    "member_expression" => root.child_by_field_name("object"),
                    "call_expression" => root.child_by_field_name("function"),
                    "new_expression" => root.child_by_field_name("constructor"),
                    _ => None,
                } {
                    root = bare(o);
                }
                last = Some((n.start_byte(), root));
                let name = match root.kind() {
                    "identifier" => node_text(root, self.file.source).trim(),
                    _ => {
                        if f.kind() == "member_expression" {
                            out.other = true;
                            ran.push(n.start_byte());
                        }
                        return Visit::Descend;
                    }
                };
                let says = self.asks(f, Index::answers);
                let replaced = self.mocks(name) || says.is_some_and(|s| s != Says::No);
                out.mocks |= replaced && !self.is_about_calls(f);
                let code = !replaced && (self.file.code.contains(name) || self.is_of_code(f));
                let other = !replaced && !self.file.is_a_tool(name, &self.scope);
                out.code |= code;
                out.other |= other;
                if code || other {
                    ran.push(n.start_byte());
                }
            }
            Visit::Descend
        });
        (out, ran)
    }

    fn part(&self, n: Node<'t>, field: &str) -> &str {
        n.child_by_field_name(field)
            .map_or("", |c| node_text(c, self.file.source).trim())
    }

    /// Whether `n` is a member that tells a mock what to do or asks it what
    /// was done: `send.mockReturnValue`, `send.getCall`.
    fn is_about_calls(&self, n: Node<'t>) -> bool {
        let name = self.part(n, "property");
        name.starts_with("mock")
            || name.starts_with("reset")
            || name.starts_with("yields")
            || name.starts_with("callsArg")
            || (name.starts_with("on") && name.ends_with("Call"))
            || matches!(name, "callThrough" | "restore" | "withArgs")
            || (says_what(name).is_some() && !matches!(name, "get" | "value"))
            || self.is_of_a_record(n)
    }

    /// The mock whose record of calls the member `n` is: `send` of
    /// `send.mock.calls`, `send.firstCall` and `send.calls.mostRecent`.
    fn record_of(&self, n: Node<'t>) -> Option<Node<'t>> {
        let of = bare(n.child_by_field_name("object")?);
        let within = |of: Node<'t>, name: &str| {
            (of.kind() == "member_expression" && self.part(of, "property") == name)
                .then(|| of.child_by_field_name("object"))
                .flatten()
        };
        match self.part(n, "property") {
            "contexts" | "instances" | "invocationCallOrder" => within(of, "mock"),
            "all" | "allArgs" | "any" | "argsFor" | "count" | "first" | "mostRecent" => {
                within(of, "calls")
            }
            "alwaysCalledWith" | "args" | "callCount" | "calls" | "firstCall" | "getCall"
            | "getCalls" | "lastCall" | "neverCalledWith" | "notCalled" | "secondCall"
            | "thirdCall" => Some(within(of, "mock").unwrap_or(of)),
            name if name.starts_with("called") => Some(of),
            _ => None,
        }
    }

    /// Whether `n` reads such a record, or something of it: `send.args.map`,
    /// `send.mock.calls[0][0].id`.
    fn is_of_a_record(&self, n: Node<'t>) -> bool {
        let mut n = n;
        for _ in 0..DEEP {
            if self.record_of(n).is_some_and(|m| self.is_mock(m)) {
                return true;
            }
            let of = n.child_by_field_name("object");
            match of.or_else(|| n.child_by_field_name("function")) {
                Some(of) => n = bare(of),
                None => break,
            }
        }
        false
    }

    /// For `n` that reads how a mock was called, whether code that the test
    /// runs may have called it. What it gives back is the test's own, how it
    /// was called is not.
    pub(super) fn reads_calls_of_code(&self, n: Node<'t>) -> Option<bool> {
        self.is_of_a_record(n).then(|| self.code_runs())
    }

    /// Whether `callee` is a method of a class of the project that is not
    /// mocked, called on a variable that holds one.
    fn is_of_code(&self, callee: Node<'t>) -> bool {
        let place = self
            .file
            .place(callee, &self.scope, callee.start_byte(), 0)
            .and_then(|p| p.class);
        place.is_some_and(|class| {
            self.file.code.iter().any(|name| {
                let of = self.file.imports.get(name);
                of.and_then(|(path, _)| class.strip_prefix(path.as_str()))
                    .is_some_and(|rest| rest.starts_with(SEP))
                    && !self.mocks(name)
            })
        })
    }

    /// Whether `n` is a mock or a spy itself: `expect(send)` asks how it was
    /// called.
    pub(super) fn is_mock(&self, n: Node<'t>) -> bool {
        self.asks(n, Index::answers).is_some_and(|s| s != Says::No)
            || self.file.spied(n, &self.scope, n.start_byte()).is_some()
            || (n.kind() == "identifier" && self.mocks(node_text(n, self.file.source).trim()))
    }

    /// Whether a name is of a module that is mocked as a whole.
    fn mocks(&self, name: &str) -> bool {
        self.file.imports.get(name).is_some_and(|(path, _)| {
            let module = path.split(SEP).next().unwrap_or(path);
            let mut all = self.file.modules.iter().chain(&self.modules);
            all.any(|m| module_path(m) == module)
        })
    }
}

/// What is known of the names of a test, for the note that nothing is known of
/// the code from what it asserts.
pub(super) struct Known<'a, 'f, 't, 's> {
    test: &'a TestStandIns<'f, 't, 's>,
    /// Whether a hook runs the code, and does not only make things.
    ran: bool,
}

impl<'a, 'f, 't, 's> Known<'a, 'f, 't, 's> {
    pub(super) fn new(test: &'a TestStandIns<'f, 't, 's>, defines: &dyn Fn(&str) -> bool) -> Self {
        let file = test.file;
        let ran = file.set_up_runs
            && *file.set_up_uses.get_or_init(|| {
                file.hooks.iter().any(|hook| {
                    let body = hook.child_by_field_name("body").unwrap_or(*hook);
                    let test = file.test(*hook);
                    let names = Known {
                        test: &test,
                        ran: false,
                    };
                    !super::unclear::only_makes(body, file.source, &names, defines)
                })
            });
        Self { test, ran }
    }

    fn asks(&self, n: Node<'t>, ask: Ask) -> Option<Says> {
        self.test.asks_after(n, ask, self.ran)
    }
}

impl<'t> super::unclear::Names<'t> for Known<'_, '_, 't, '_> {
    fn is_replaced(&self, callee: Node<'t>) -> bool {
        let says = self.asks(callee, Index::answers);
        matches!(says, Some(Says::Yes | Says::Since(_)))
    }

    fn is_own(&self, n: Node<'t>) -> bool {
        self.asks(n, Index::answers).is_some_and(|s| s != Says::No)
            || self.test.is_mock(n)
            || self
                .asks(n, Index::holds)
                .is_some_and(|says| self.test.certain(says))
    }

    fn is_code(&self, name: &str) -> bool {
        self.test.file.code.contains(name)
    }

    /// What a hook made is in a variable of the file, which is no code.
    fn is_made(&self, _: Node<'t>) -> bool {
        false
    }

    fn is_tool(&self, callee: Node<'t>) -> bool {
        let file = self.test.file;
        let root = file.root(callee);
        file.is_a_tool(root, &self.test.scope) && !file.functions.contains_key(root)
    }

    fn of_text(&self) -> &'static [&'static str] {
        own::OF_TEXT
    }
}

type Ask = fn(&Index, &Place, usize) -> Option<Says>;
