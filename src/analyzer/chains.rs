//! JavaScript: assertions that run only inside a promise nobody waits for.
//!
//! An assertion made asynchronously (a supertest `.expect(200)`, an `expect`
//! in a `.then` callback, a call of an `async` helper) fails by rejecting a
//! promise. The test sees that only when the promise is consumed: awaited,
//! returned, handed on, or ended by a callback that passes the error on. One
//! rule decides it for all of them, [`Chains::value`]: where does the value
//! of the expression go? A statement, `void`, `forEach` or a variable that
//! nothing reads drops it, and the assertion with it.
//!
//! `Promise.allSettled` never rejects: what fails in it is in its result, so
//! there the question is whether anything reads that ([`Chains::settled`]).
//!
//! An RxJS subscriber is told of a value the same way, and what it throws
//! is thrown again outside the test, by a timer. A runner on Node fails with
//! it. So does Jest's jsdom if a test of the file is still running then: one
//! has to wait for a timer of its own. Where none does, the assertion is lost
//! too (see [`Chains::subscribed`] and [`Chains::last_wait`]).
//!
//! Whatever is undecided is consumed: the promise is an argument of an
//! unknown function, is stored in a field, or a callback calls a parameter
//! of the function around it (`done`, `resolve`, tape's `t`) or changes a
//! variable that is read later.

use super::inert::{Span, is_function, named};
use super::node_text;
use crate::walk::{Links, Visit, fact, preorder, preorder_with};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// The methods of a superagent request that give the request back.
const BUILDS: &[&str] = &[
    "accept",
    "agent",
    "attach",
    "auth",
    "buffer",
    "ca",
    "cert",
    "cookies",
    "disableTLSCerts",
    "expect",
    "field",
    "http2",
    "key",
    "ok",
    "on",
    "parse",
    "pfx",
    "query",
    "redirects",
    "responseType",
    "retry",
    "send",
    "serialize",
    "set",
    "sortQuery",
    "timeout",
    "trustLocalhost",
    "type",
    "unset",
    "use",
    "withCredentials",
];

const ALL_SETTLED: &str = "Promise.allSettled";

const VERBS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "del", "head", "options",
];

/// Methods that change something the test may read once the callback ran.
const TELLS: &[&str] = &[
    "add", "close", "complete", "done", "emit", "end", "next", "notify", "push", "reject",
    "release", "resolve", "set", "signal", "unshift",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Dropped,
    Consumed,
}

/// What a chain of calls starts from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start<'t> {
    /// `request(app).get("/")`, or a variable for it.
    Request,
    /// The same through a variable: the request is its own.
    Held(Node<'t>),
    /// `agent.get(PAY)`, where `agent` is not known.
    Verb,
    Other,
}

/// Something a callback does that code outside it can see.
struct Tell<'s> {
    at: Span,
    name: &'s str,
    /// The name itself is called (`done()`), or the first of a longer callee
    /// (`t.end()`); otherwise it is assigned, or a container that is filled.
    called: bool,
}

struct Chains<'t, 's> {
    source: &'s str,
    links: Links<'t>,
    /// Every identifier, by name, in document order.
    names: HashMap<&'s str, Vec<Node<'t>>>,
    /// Where each variable is declared.
    declared: HashMap<&'s str, Vec<usize>>,
    /// What each variable or field (`this.agent`) is given, there or later.
    given: HashMap<String, Vec<Node<'t>>>,
    /// The file's functions with a name of their own.
    functions: HashMap<&'s str, Node<'t>>,
    tells: Vec<Tell<'s>>,
    /// The file's functions whose value is a promise, by name.
    promising: HashMap<&'s str, Node<'t>>,
    known: HashMap<(usize, bool), Value>,
    /// What the question now asked has come by: to come back to it adds
    /// nothing.
    seen: HashSet<(usize, bool)>,
    /// What each chain of calls starts from.
    starts: RefCell<HashMap<usize, Start<'t>>>,
    /// Whether an expectation is made in the chain a call ends.
    expects: RefCell<HashMap<usize, bool>>,
    /// Whether an expression is a factory of requests.
    factories: RefCell<HashMap<usize, bool>>,
    /// The callback that ends the request of each chain.
    ends: HashMap<usize, Option<Span>>,
    /// The promises that Angular's and AngularJS' test helpers wait for.
    flushed: super::flushed::Flushed<'s>,
    /// How many variables and functions deep [`Chains::value`] is.
    depth: usize,
    /// The same for the questions that [`Chains::deeper`] asks.
    followed: Cell<usize>,
    /// What a subscriber throws is lost, unless something waits: up to where
    /// it is not.
    uncaught: bool,
    waits: usize,
    /// The file names Playwright.
    playwright: bool,
}

/// Where a chain of variables is taken for consumed. A call in more functions
/// than this is not asked about: to read each function whole, however deep
/// they nest, would take time in the square of the depth.
const DEPTH: usize = 64;

/// The spans of a file's assertions that no test waits for, in order.
pub(crate) fn lost(root: Node<'_>, source: &str) -> Vec<Span> {
    let uncaught = source.contains(".subscribe(") && super::setup::loses_uncaught(source);
    if !uncaught
        && ![".then(", ".expect(", "async", ".catch(", "allSettled"]
            .iter()
            .any(|w| source.contains(w))
    {
        return Vec::new();
    }
    let links = Links::new(root);
    let mut c = Chains {
        source,
        flushed: super::flushed::read(&links, source),
        links,
        names: HashMap::new(),
        declared: HashMap::new(),
        given: HashMap::new(),
        functions: HashMap::new(),
        tells: Vec::new(),
        promising: HashMap::new(),
        known: HashMap::new(),
        seen: HashSet::new(),
        starts: RefCell::default(),
        expects: RefCell::default(),
        factories: RefCell::default(),
        ends: HashMap::new(),
        depth: 0,
        followed: Cell::new(0),
        uncaught,
        playwright: source.contains("playwright"),
        waits: 0,
    };
    let calls = c.index(root);
    if uncaught {
        c.waits = c.last_wait(&calls);
    }
    let queued = c.queues();
    let mut lost = Vec::new();
    for call in calls {
        c.read(call, queued, &mut lost);
    }
    super::decl::outermost(lost)
}

/// Whether `n` is a call of `Promise.allSettled`.
pub(super) fn settles(n: Node<'_>, source: &str) -> bool {
    n.kind() == "call_expression"
        && n.child_by_field_name("function")
            .is_some_and(|f| node_text(f, source) == ALL_SETTLED)
}

/// What a member is of: `test` of `test.step`.
fn call_on(member: Node<'_>) -> Option<Node<'_>> {
    member.child_by_field_name("object")
}

fn is_async(f: Node<'_>) -> bool {
    f.child(0).is_some_and(|c| c.kind() == "async")
}

fn function_kind(kind: &str) -> bool {
    is_function(kind)
        || matches!(
            kind,
            "arrow_function" | "function_expression" | "generator_function"
        )
}

/// A function written in place, whatever parentheses are around it.
fn function(n: Node<'_>) -> Option<Node<'_>> {
    let mut n = n;
    while n.kind() == "parenthesized_expression" {
        n = n.named_child(0)?;
    }
    (n.kind() == "arrow_function" || n.kind() == "function_expression").then_some(n)
}

fn arguments(call: Node<'_>) -> Vec<Node<'_>> {
    call.child_by_field_name("arguments")
        .map(named)
        .unwrap_or_default()
}

pub(super) fn parameters(f: Node<'_>) -> Vec<Node<'_>> {
    match f.child_by_field_name("parameter") {
        Some(p) => vec![p],
        None => f
            .child_by_field_name("parameters")
            .map(named)
            .unwrap_or_default(),
    }
}

/// The identifiers a parameter or declared pattern binds.
pub(super) fn bound<'s>(pattern: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let mut out = Vec::new();
    preorder(pattern, |n, _| {
        if n.kind().ends_with("type_annotation") {
            return Visit::Skip;
        }
        if matches!(
            n.kind(),
            "identifier" | "shorthand_property_identifier_pattern"
        ) {
            out.push(node_text(n, source));
        }
        Visit::Descend
    });
    out
}

impl<'t, 's> Chains<'t, 's> {
    fn text(&self, n: Node<'t>) -> &'s str {
        node_text(n, self.source).trim()
    }

    /// Reads the file's names once, and returns its calls.
    fn index(&mut self, root: Node<'t>) -> Vec<Node<'t>> {
        let mut calls = Vec::new();
        let mut functions: Vec<(&'s str, Node<'t>)> = Vec::new();
        let source = self.source;
        preorder_with(root, 0usize, |n, &depth| {
            let depth = depth + usize::from(function_kind(n.kind()));
            match n.kind() {
                "identifier" | "shorthand_property_identifier" => {
                    let name = node_text(n, source);
                    self.names.entry(name).or_default().push(n);
                }
                "variable_declarator" => {
                    if let Some(p) = n.child_by_field_name("name") {
                        for name in bound(p, source) {
                            self.declared.entry(name).or_default().push(p.start_byte());
                        }
                        if let Some(v) = n.child_by_field_name("value") {
                            self.give(p, v);
                        }
                        if p.kind() == "identifier"
                            && let Some(f) = n.child_by_field_name("value").and_then(function)
                        {
                            functions.push((node_text(p, source), f));
                        }
                    }
                }
                "function_declaration" => {
                    if let Some(p) = n.child_by_field_name("name") {
                        functions.push((node_text(p, source), n));
                    }
                }
                "assignment_expression"
                | "augmented_assignment_expression"
                | "update_expression" => {
                    let target = n
                        .child_by_field_name("left")
                        .or_else(|| n.child_by_field_name("argument"));
                    if let (Some(t), Some(v)) = (target, n.child_by_field_name("right")) {
                        self.give(t, v);
                    }
                    if let Some(name) = target.and_then(|t| first_name(t, source)) {
                        self.tells.push(Tell {
                            at: (n.start_byte(), n.end_byte()),
                            name,
                            called: false,
                        });
                    }
                }
                "call_expression" => {
                    if depth <= DEPTH {
                        calls.push(n);
                    }
                    if let Some(f) = n.child_by_field_name("function")
                        && let Some(name) = first_name(f, source)
                    {
                        let at = (n.start_byte(), n.end_byte());
                        self.tells.push(Tell {
                            at,
                            name,
                            called: true,
                        });
                        if f.child_by_field_name("property")
                            .is_some_and(|p| TELLS.contains(&node_text(p, source)))
                        {
                            self.tells.push(Tell {
                                at,
                                name,
                                called: false,
                            });
                        }
                    }
                }
                // `class Api { agent = request(app); }`
                "field_definition" | "public_field_definition" => {
                    let name = n
                        .child_by_field_name("property")
                        .or_else(|| n.child_by_field_name("name"));
                    if let (Some(k), Some(v)) = (name, n.child_by_field_name("value")) {
                        self.given
                            .entry(format!("this.{}", node_text(k, source)))
                            .or_default()
                            .push(v);
                    }
                }
                _ => {}
            }
            Some(depth)
        });
        // A name declared twice says nothing.
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (name, _) in &functions {
            *seen.entry(name).or_default() += 1;
        }
        functions.retain(|(name, _)| seen[name] == 1);
        self.functions = functions.iter().copied().collect();
        for (name, f) in functions {
            if is_async(f) || self.returned(f).is_some_and(|g| self.is_expectation(g)) {
                self.promising.insert(name, f);
            }
        }
        calls
    }

    /// Notes that `target` is given `value`; the fields of an object
    /// (`{ agent: request(app) }`) each their own.
    fn give(&mut self, target: Node<'t>, value: Node<'t>) {
        if !matches!(target.kind(), "identifier" | "member_expression") {
            return;
        }
        let target = self.text(target);
        if value.kind() == "object" {
            for p in named(value).into_iter().filter(|p| p.kind() == "pair") {
                if let (Some(k), Some(v)) =
                    (p.child_by_field_name("key"), p.child_by_field_name("value"))
                {
                    let field = format!("{target}.{}", self.text(k));
                    self.given.entry(field).or_default().push(v);
                }
            }
        } else if matches!(value.kind(), "call_expression" | "identifier") {
            self.given
                .entry(target.to_string())
                .or_default()
                .push(value);
        }
    }

    /// Whether the file is one of a runner that queues what it is given and
    /// waits for it: it uses `cy`, or the `browser` of Protractor and
    /// WebdriverIO, and they are not its own.
    fn queues(&self) -> bool {
        const RUNNERS: &[&str] = &["protractor", "webdriverio", "@wdio/", "cypress"];
        ["cy", "Cypress", "protractor", "browser"].iter().any(|w| {
            self.names.get(w).is_some_and(|at| {
                // An import comes first, a parameter anywhere. `typeof cy`
                // asks whether there is one.
                !self.declared.contains_key(w)
                    && at.iter().take(256).any(|u| {
                        !self
                            .links
                            .parent(*u)
                            .is_some_and(|p| self.text(p).starts_with("typeof "))
                    })
                    && at.iter().take(256).all(|u| {
                        !self.links.ancestors(*u).take(8).any(|p| {
                            matches!(
                                p.kind(),
                                "formal_parameters" | "required_parameter" | "optional_parameter"
                            ) || (p.kind() == "import_statement"
                                && !p.child_by_field_name("source").is_some_and(|s| {
                                    let from = self.text(s);
                                    RUNNERS.iter().any(|r| from.contains(r))
                                }))
                        }) && self.links.parent(*u).is_none_or(|p| {
                            p.kind() != "arrow_function"
                                || p.child_by_field_name("parameter").is_none_or(|x| x != *u)
                        })
                    })
            })
        })
    }

    /// The function that an argument is, or names: one of the file.
    fn runs(&self, a: Node<'t>) -> Option<Node<'t>> {
        function(a).or_else(|| {
            (a.kind() == "identifier")
                .then(|| self.functions.get(self.text(a)).copied())
                .flatten()
        })
    }

    /// What a function returns: `(path) => request(app).get(path)`.
    fn returned(&self, f: Node<'t>) -> Option<Node<'t>> {
        let body = f.child_by_field_name("body")?;
        if body.kind() != "statement_block" {
            return Some(body);
        }
        named(body)
            .last()
            .filter(|s| s.kind() == "return_statement")
            .and_then(|s| s.named_child(0))
    }

    /// Records what is lost with the value of `call`.
    fn read(&mut self, call: Node<'t>, queued: bool, lost: &mut Vec<Span>) {
        let Some(f) = call.child_by_field_name("function") else {
            return;
        };
        if self.flushed.waits(call) {
            return;
        }
        // `(async () => { … })();`
        if let Some(own) = function(f) {
            if is_async(own) && self.value(call, false) == Value::Dropped {
                lost.extend(self.untold(own));
            }
            return;
        }
        if f.kind() == "identifier" {
            let name = self.text(f);
            if let Some(&own) = self.promising.get(name)
                && self.value(call, false) == Value::Dropped
                && self.last_tell(own).is_none()
            {
                lost.push((call.start_byte(), call.end_byte()));
            }
            return;
        }
        let Some(method) = f.child_by_field_name("property").map(|p| self.text(p)) else {
            return;
        };
        match method {
            "then" | "catch" | "finally" if !queued => {
                let (own, named): (Vec<Node<'t>>, _) = arguments(call)
                    .into_iter()
                    .partition(|a| function(*a).is_some());
                let named: Vec<Node<'t>> = (named.into_iter())
                    .filter(|a| self.runs(*a).is_some())
                    .collect();
                if !(own.is_empty() && named.is_empty())
                    && self.value(call, false) == Value::Dropped
                {
                    for h in own.into_iter().filter_map(function) {
                        lost.extend(self.untold(h));
                    }
                    lost.extend(named.iter().map(|a| (a.start_byte(), a.end_byte())));
                }
            }
            "forEach" | "map" | "flatMap" => {
                if method != "forEach" && self.value(call, true) == Value::Consumed {
                    return;
                }
                for a in arguments(call) {
                    match (function(a), self.runs(a)) {
                        (Some(h), _) if is_async(h) => lost.extend(self.untold(h)),
                        (None, Some(h)) if is_async(h) => {
                            lost.push((a.start_byte(), a.end_byte()));
                        }
                        _ => {}
                    }
                }
            }
            // `Promise.allSettled([expect(load()).resolves.toBe(1)])`
            "allSettled" if self.text(f) == ALL_SETTLED => {
                let list = arguments(call).first().copied();
                let checks: Vec<Span> = list
                    .filter(|l| l.kind() == "array")
                    .map_or(Vec::new(), named)
                    .into_iter()
                    .filter(|e| {
                        let t = self.text(*e);
                        t.starts_with("expect(") || t.starts_with("assert.")
                    })
                    .map(|e| (e.start_byte(), e.end_byte()))
                    .collect();
                if !checks.is_empty() && self.settled(call, 0) == Value::Dropped {
                    lost.extend(checks);
                }
            }
            // Playwright's `test.step("pays", async () => { … })`: a step of
            // node's `t.test` that nobody awaits is waited for by its parent.
            "step" if self.playwright && call_on(f).is_some_and(|o| self.text(o) == "test") => {
                let own = arguments(call).into_iter().filter_map(function).next();
                if let Some(own) = own.filter(|_| self.value(call, false) == Value::Dropped) {
                    lost.extend(self.untold(own));
                }
            }
            "subscribe" if self.uncaught && call.end_byte() > self.waits => {
                self.subscribed(call, lost)
            }
            "expect" if self.is_expectation(call) => {
                // `req.expect(200); await req;`: the request is the
                // variable's.
                let of_variable = self.request_variable(call);
                let ended = arguments(call)
                    .get(1..)
                    .and_then(|rest| rest.last().copied())
                    .filter(|last| self.is_callback(*last))
                    .map(|last| self.ended(Some(last)));
                let dropped = ended.unwrap_or_else(|| self.value(call, false)) == Value::Dropped
                    && of_variable
                        .is_none_or(|v| self.variable(v, call.id(), false) == Value::Dropped);
                if dropped {
                    lost.push((call.start_byte(), call.end_byte()));
                    lost.extend(self.unwaited_end(call));
                }
            }
            _ => {}
        }
    }

    /// Where the file last waits for a timer, or for something that may take
    /// as long: what was thrown before that is seen by the test that waits.
    /// The end of the file for what a hook does after each test.
    fn last_wait(&self, calls: &[Node<'t>]) -> usize {
        const HOOKS: &[&str] = &["beforeEach", "afterEach", "afterAll"];
        const TESTS: &[&str] = &["test", "it", "beforeEach", "afterEach", "afterAll"];
        let mut by_name: HashMap<&'s str, Vec<Node<'t>>> = HashMap::new();
        for call in calls {
            let callee = call.child_by_field_name("function");
            let name = callee.and_then(|f| match f.kind() {
                "identifier" => Some(f),
                _ => f.child_by_field_name("property"),
            });
            if let Some(name) = name {
                by_name.entry(self.text(name)).or_default().push(*call);
            }
        }
        let named: HashMap<usize, &'s str> = self
            .functions
            .iter()
            .map(|(name, f)| (f.id(), *name))
            .collect();
        let mut last = 0;
        // The places that wait, and the file's functions that do.
        let mut open: Vec<Node<'t>> = Vec::new();
        let mut known: HashSet<&'s str> = HashSet::new();
        for (name, all) in &by_name {
            open.extend(
                all.iter()
                    .filter(|c| waits_for_a_timer(name, **c, self.source)),
            );
        }
        // `await new Promise(r => server.listen(0, r))`
        for n in self.names.get("Promise").into_iter().flatten() {
            let made = self
                .links
                .parent(*n)
                .filter(|p| p.kind() == "new_expression");
            let within = made.and_then(|m| self.links.parent(m));
            if within.is_some_and(|p| matches!(p.kind(), "await_expression" | "return_statement")) {
                open.extend(made);
            }
        }
        // `(done) => { server.close(done); }`
        for call in TESTS.iter().filter_map(|t| by_name.get(t)).flatten() {
            let body = arguments(*call)
                .into_iter()
                .filter_map(function)
                .next_back();
            let Some(f) = body else { continue };
            for done in parameters(f)
                .into_iter()
                .flat_map(|p| bound(p, self.source))
            {
                let all = self.names.get(done).map_or(&[][..], |all| all);
                let from = all.partition_point(|n| n.start_byte() < f.start_byte());
                let given = all[from..]
                    .iter()
                    .take_while(|n| n.end_byte() <= f.end_byte())
                    .filter_map(|n| self.links.parent(*n).filter(|p| p.kind() == "arguments"))
                    .filter_map(|args| self.links.parent(args))
                    .filter(|c| self.method(*c).is_none_or(|(_, m)| m != "subscribe"));
                open.extend(given);
            }
        }
        while let Some(n) = open.pop() {
            let around = self.around(n);
            if let Some(name) = around.iter().find_map(|f| named.get(&f.id())) {
                if known.insert(name) {
                    open.extend(by_name.get(name).into_iter().flatten());
                }
                continue;
            }
            // `setTimeout(poll, 5);` in a test that does not wait for it.
            let steps = self.method(n).map_or("", |(_, m)| m).contains("Timer")
                || n.child_by_field_name("function")
                    .is_some_and(|f| matches!(self.text(f), "tick" | "flush"));
            let waited = |f: &Node<'t>| {
                is_async(*f) || !parameters(*f).is_empty() || self.returned(*f).is_some()
            };
            if !steps && !around.iter().any(waited) {
                continue;
            }
            let hook = self.links.ancestors(n).any(|p| {
                p.kind() == "call_expression"
                    && p.child_by_field_name("function")
                        .is_some_and(|f| HOOKS.contains(&self.text(f)))
            });
            last = last.max(if hook { usize::MAX } else { n.end_byte() });
        }
        last
    }

    /// Records what the callbacks of an RxJS subscription lose: a subscriber
    /// that throws, and an operator that does (`tap(v => expect(v)…)`) when
    /// the subscriber tells nobody how it went.
    fn subscribed(&self, call: Node<'t>, lost: &mut Vec<Span>) {
        let Some((object, _)) = self.method(call) else {
            return;
        };
        // `client.subscribe("prices", message => …)`
        if arguments(call)
            .first()
            .is_some_and(|a| matches!(a.kind(), "string" | "template_string" | "number"))
        {
            return;
        }
        // The calls of the chain, `load().pipe(…)`.
        let chain: Vec<Node<'t>> = std::iter::successors(Some(object), |n| {
            self.method(*n).map(|(o, _)| o).or_else(|| {
                (n.kind() == "member_expression")
                    .then(|| n.child_by_field_name("object"))
                    .flatten()
            })
        })
        .take(DEPTH)
        .collect();
        if !self.observable(object, &chain) {
            return;
        }
        // The subscriber: `next, error, complete`, or an object with them.
        let mut next = Vec::new();
        let mut rest = Vec::new();
        for (i, a) in arguments(call).into_iter().enumerate() {
            if a.kind() != "object" {
                if i == 0 { &mut next } else { &mut rest }.push(a);
                continue;
            }
            for p in named(a) {
                let (name, value) = match p.kind() {
                    "pair" => (p.child_by_field_name("key"), p.child_by_field_name("value")),
                    "method_definition" => (p.child_by_field_name("name"), Some(p)),
                    // `{ ...observer }`, `{ next }`
                    _ => (None, Some(p)),
                };
                let first = name.is_some_and(|n| self.text(n) == "next");
                if first { &mut next } else { &mut rest }.extend(value);
            }
        }
        let inline = |n: Node<'t>| function(n).or((n.kind() == "method_definition").then_some(n));
        // Whether a callback says how it went, as far as can be seen.
        let tells = |n: &Node<'t>| match inline(*n) {
            Some(f) => self.last_tell(f).is_some(),
            None => !matches!(n.kind(), "null" | "undefined" | "comment"),
        };
        // Before RxJS 7 a subscriber that throws hears of nothing more.
        let ended = super::setup::current().rxjs_ends && rest.iter().any(tells);
        if !ended {
            for f in next.iter().chain(&rest).filter_map(|n| inline(*n)) {
                lost.extend(self.untold(f));
            }
        }
        if next.iter().chain(&rest).any(tells) {
            return;
        }
        for piped in chain {
            if !self.method(piped).is_some_and(|(_, m)| m == "pipe") {
                continue;
            }
            for operator in arguments(piped) {
                for f in arguments(operator).into_iter().filter_map(function) {
                    lost.extend(self.untold(f));
                }
            }
        }
    }

    /// Whether what is subscribed to is an RxJS observable: the file or the
    /// chain says so, or it is what a function of a project with RxJS gives
    /// back. A Redux store throws what its listener throws.
    fn observable(&self, object: Node<'t>, chain: &[Node<'t>]) -> bool {
        let name = self.text(object);
        let has = |words: &[&str]| words.iter().any(|w| self.source.contains(w));
        if name.to_lowercase().ends_with("store") && has(&["redux", "zustand", "createStore"]) {
            return false;
        }
        name.trim_end_matches("()").ends_with('$')
            || chain
                .iter()
                .any(|c| self.method(*c).is_some_and(|(_, m)| m == "pipe"))
            || has(&["\"rxjs", "'rxjs", "\"@angular/", "'@angular/"])
            || (super::setup::current().rxjs && object.kind() == "call_expression")
    }

    /// The object and the name of a method called.
    fn method(&self, call: Node<'t>) -> Option<(Node<'t>, &'s str)> {
        let f = (call.kind() == "call_expression")
            .then(|| call.child_by_field_name("function"))
            .flatten()
            .filter(|f| f.kind() == "member_expression")?;
        Some((
            f.child_by_field_name("object")?,
            self.text(f.child_by_field_name("property")?),
        ))
    }

    /// Whether `n` is a supertest expectation: `.expect(…)` on a chain that
    /// sends a request, or on a variable that holds one.
    fn is_expectation(&self, n: Node<'t>) -> bool {
        let Some((object, "expect")) = self.method(n) else {
            return false;
        };
        match self.start(object) {
            Start::Request | Start::Held(_) => true,
            // `agent.get(PAY).expect(200)`: whatever `agent` is, nothing
            // else is asked for a status in this way.
            Start::Verb => arguments(n).first().is_some_and(|a| a.kind() == "number"),
            Start::Other => false,
        }
    }

    /// What the chain that ends with `n` starts from.
    fn start(&self, n: Node<'t>) -> Start<'t> {
        self.deeper(|| self.start_of(n)).unwrap_or(Start::Other)
    }

    /// What `ask` says, unless that many variables were followed to it.
    fn deeper<T>(&self, ask: impl FnOnce() -> T) -> Option<T> {
        let depth = self.followed.get();
        (depth < DEPTH).then(|| {
            self.followed.set(depth + 1);
            let v = ask();
            self.followed.set(depth);
            v
        })
    }

    fn start_of(&self, n: Node<'t>) -> Start<'t> {
        let mut path = Vec::new();
        let mut n = n;
        let v = loop {
            if let Some(v) = self.starts.borrow().get(&n.id()) {
                break *v;
            }
            path.push(n.id());
            // A variable given itself.
            self.starts.borrow_mut().insert(n.id(), Start::Other);
            let Some((object, name)) = self.method(n) else {
                break if self.holds_request(n) {
                    Start::Held(n)
                } else if self.made_by(n, |g| self.start(g) != Start::Other) {
                    Start::Request
                } else {
                    Start::Other
                };
            };
            if VERBS.contains(&name) {
                let quoted = arguments(n).first().is_some_and(|p| {
                    let t = self.text(*p);
                    matches!(p.kind(), "string" | "template_string")
                        && (t.contains('/') || t.len() <= 2)
                });
                break if quoted || self.is_factory(object) {
                    Start::Request
                } else {
                    Start::Verb
                };
            }
            if !BUILDS.contains(&name) {
                break Start::Other;
            }
            n = object;
        };
        self.starts
            .borrow_mut()
            .extend(path.into_iter().map(|k| (k, v)));
        v
    }

    /// Whether `n` calls a function of the file whose value `is` accepts:
    /// `const api = () => request(app)`.
    fn made_by(&self, n: Node<'t>, is: impl Fn(Node<'t>) -> bool) -> bool {
        n.kind() == "call_expression"
            && n.child_by_field_name("function")
                .filter(|f| f.kind() == "identifier")
                .and_then(|f| self.functions.get(self.text(f)))
                .and_then(|f| self.returned(*f))
                .is_some_and(is)
    }

    /// Whether something a variable or field is given is what `is` accepts.
    fn is_given(&self, n: Node<'t>, is: impl Fn(Node<'t>) -> bool) -> bool {
        matches!(n.kind(), "identifier" | "member_expression")
            && self
                .given
                .get(self.text(n))
                .is_some_and(|all| all.iter().take(64).any(|v| is(*v)))
    }

    /// `request(app)`, `chai.request(app)`, `request.agent(app)`, or a
    /// variable for one.
    fn is_factory(&self, n: Node<'t>) -> bool {
        const MAKES: &[&str] = &[
            "request(",
            "supertest(",
            "request.agent(",
            "supertest.agent(",
            "chai.request(",
        ];
        let t = self.text(n);
        if MAKES.iter().any(|p| t.starts_with(p)) {
            return true;
        }
        if let Some(known) = self.factories.borrow().get(&n.id()) {
            return *known;
        }
        self.factories.borrow_mut().insert(n.id(), false);
        let v = self.deeper(|| {
            self.is_given(n, |v| v.kind() != "object" && self.is_factory(v))
                || self.made_by(n, |g| self.is_factory(g))
        });
        let v = v.unwrap_or(false);
        self.factories.borrow_mut().insert(n.id(), v);
        v
    }

    /// Whether a variable is given a request to be sent.
    fn holds_request(&self, n: Node<'t>) -> bool {
        self.is_given(n, |v| {
            self.is_factory(v) || !matches!(self.start(v), Start::Other | Start::Verb)
        })
    }

    /// The variable whose request `call` adds an expectation to.
    fn request_variable(&self, call: Node<'t>) -> Option<Node<'t>> {
        match self.start(call) {
            Start::Held(v) if v.kind() == "identifier" => Some(v),
            _ => None,
        }
    }

    /// What becomes of the value of `n`; `list` when that is an array of
    /// promises rather than one.
    fn value(&mut self, n: Node<'t>, list: bool) -> Value {
        if self.depth > DEPTH {
            return Value::Consumed;
        }
        self.depth += 1;
        let v = self.follow(n, list);
        self.depth -= 1;
        if self.depth == 0 {
            // Nothing that was come by is consumed either.
            let seen = std::mem::take(&mut self.seen);
            if v == Value::Dropped {
                self.known.extend(seen.into_iter().map(|k| (k, v)));
            }
        }
        v
    }

    fn follow(&mut self, n: Node<'t>, list: bool) -> Value {
        let mut path = Vec::new();
        let (mut n, mut list) = (n, list);
        let v = loop {
            if let Some(v) = self.known.get(&(n.id(), list)) {
                break *v;
            }
            // `p = p.then(…)` is read by nothing new.
            if !self.seen.insert((n.id(), list)) {
                break Value::Dropped;
            }
            path.push((n.id(), list));
            let Some(p) = self.links.parent(n) else {
                break Value::Consumed;
            };
            match p.kind() {
                "parenthesized_expression"
                | "as_expression"
                | "satisfies_expression"
                | "non_null_expression"
                | "type_assertion" => n = p,
                "binary_expression" | "ternary_expression"
                    if p.child_by_field_name("condition").is_none_or(|c| c != n)
                        && (p.kind() == "ternary_expression"
                            || p.child_by_field_name("right").is_some_and(|r| r == n)) =>
                {
                    n = p;
                }
                "expression_statement" => break Value::Dropped,
                // `void p`; and `!p`, which is false whatever becomes of it.
                "unary_expression" => break Value::Dropped,
                "if_statement" => break Value::Dropped,
                "sequence_expression" if named(p).last() == Some(&n) => n = p,
                "sequence_expression" => break Value::Dropped,
                "assignment_expression"
                    if p.child_by_field_name("right").is_some_and(|r| r == n) =>
                {
                    match p.child_by_field_name("left") {
                        Some(name) if name.kind() == "identifier" => {
                            if self.variable(name, usize::MAX, list) == Value::Consumed {
                                break Value::Consumed;
                            }
                        }
                        _ => break Value::Consumed,
                    }
                    n = p;
                }
                // `await [a, b]` waits for neither.
                "await_expression" if list => break Value::Dropped,
                "await_expression" | "return_statement" => break self.within(n),
                "arrow_function" => break self.function_value(p, n, list),
                "variable_declarator" => {
                    break match p.child_by_field_name("name") {
                        Some(name) if name.kind() == "identifier" => {
                            self.variable(name, usize::MAX, list)
                        }
                        _ => Value::Consumed,
                    };
                }
                "array" => {
                    n = p;
                    list = true;
                }
                "arguments" => {
                    let Some(call) = self.links.parent(p) else {
                        break Value::Consumed;
                    };
                    let to = call
                        .child_by_field_name("function")
                        .map_or("", |f| self.text(f));
                    if to == ALL_SETTLED {
                        break self.settled(call, 0);
                    }
                    if !matches!(
                        to,
                        "Promise.all" | "Promise.race" | "Promise.any" | "Promise.resolve"
                    ) {
                        break Value::Consumed;
                    }
                    n = call;
                    list = false;
                }
                "member_expression" => {
                    let Some(call) = self.links.parent(p).filter(|c| {
                        c.kind() == "call_expression"
                            && c.child_by_field_name("function").is_some_and(|f| f == p)
                    }) else {
                        break Value::Consumed;
                    };
                    let method = p
                        .child_by_field_name("property")
                        .map_or("", |m| self.text(m));
                    match self.step(n, method, call, list) {
                        Some(v) => break v,
                        None => n = call,
                    }
                }
                _ => break Value::Consumed,
            }
        };
        if v == Value::Consumed {
            self.known.extend(path.into_iter().map(|k| (k, v)));
        }
        v
    }

    /// What becomes of the result `n` of `Promise.allSettled`, or of the
    /// promise of it: consumed where something reads it, for only that tells
    /// what failed. To wait for it, or to return it from a test, does not.
    fn settled(&self, n: Node<'t>, depth: usize) -> Value {
        if depth > 8 {
            return Value::Consumed;
        }
        let mut n = n;
        loop {
            let Some(p) = self.links.parent(n) else {
                return Value::Consumed;
            };
            match p.kind() {
                "parenthesized_expression"
                | "await_expression"
                | "as_expression"
                | "satisfies_expression"
                | "non_null_expression" => n = p,
                "expression_statement" | "unary_expression" => return Value::Dropped,
                "variable_declarator" => {
                    let name = p.child_by_field_name("name");
                    let Some(name) = name.filter(|v| v.kind() == "identifier") else {
                        return Value::Consumed;
                    };
                    let Some((_, uses)) = self.uses(name) else {
                        return Value::Consumed;
                    };
                    let read =
                        |u: &Node<'t>| *u != name && self.settled(*u, depth + 1) == Value::Consumed;
                    return match uses.len() > 256 || uses.iter().any(read) {
                        true => Value::Consumed,
                        false => Value::Dropped,
                    };
                }
                // `.then(() => done())` is not told; `.then((all) => …)` is.
                "member_expression" => {
                    let method = p.child_by_field_name("property").map(|m| self.text(m));
                    let call = self
                        .links
                        .parent(p)
                        .filter(|c| c.child_by_field_name("function") == Some(p));
                    let (Some(method), Some(call)) = (method, call) else {
                        return Value::Consumed;
                    };
                    let unheard = arguments(call)
                        .iter()
                        .all(|a| function(*a).is_some_and(|h| parameters(h).is_empty()));
                    if !matches!(method, "then" | "catch" | "finally")
                        || method == "then" && !unheard
                    {
                        return Value::Consumed;
                    }
                    n = call;
                }
                "return_statement" | "arrow_function" => {
                    // A test's own function: the runner reads no result.
                    let f = if p.kind() == "arrow_function" {
                        Some(p)
                    } else {
                        self.around(p).first().copied()
                    };
                    let to = f
                        .and_then(|f| self.links.parent(f))
                        .filter(|a| a.kind() == "arguments")
                        .and_then(|a| self.links.parent(a))
                        .and_then(|c| c.child_by_field_name("function"));
                    let first =
                        to.map_or("", |t| self.text(t).split(['.', '(']).next().unwrap_or(""));
                    return match first {
                        "it" | "test" | "specify" | "beforeEach" | "afterEach" | "beforeAll"
                        | "afterAll" | "before" | "after" => Value::Dropped,
                        _ => Value::Consumed,
                    };
                }
                _ => return Value::Consumed,
            }
        }
    }

    /// What calling `method` on a promise or request does with its failure;
    /// `None` when the result of the call stands for it.
    fn step(&mut self, n: Node<'t>, method: &str, call: Node<'t>, list: bool) -> Option<Value> {
        let args = arguments(call);
        match method {
            _ if list => Some(Value::Consumed),
            "then" | "catch" | "finally" => {
                // `.then(done, done)`: what they do is unknown.
                let unknown = args
                    .iter()
                    .any(|a| self.runs(*a).is_none() && !matches!(a.kind(), "null" | "undefined"));
                let told = args
                    .iter()
                    .filter_map(|a| self.runs(*a))
                    .any(|h| self.last_tell(h).is_some());
                (unknown || told).then_some(Value::Consumed)
            }
            // Only a request has these.
            _ if !self.sends(n) => Some(Value::Consumed),
            "end" => Some(self.ended(args.first().copied())),
            "expect" => {
                let last = args.last().copied().filter(|_| args.len() > 1)?;
                self.is_callback(last).then(|| self.ended(Some(last)))
            }
            m if BUILDS.contains(&m) => None,
            _ => Some(Value::Consumed),
        }
    }

    /// Whether `n` holds a request with an `.expect(…)`.
    fn sends(&self, n: Node<'t>) -> bool {
        if n.kind() != "call_expression" {
            return self.holds_request(n);
        }
        let mut path = Vec::new();
        let mut c = n;
        let v = loop {
            if let Some(v) = self.expects.borrow().get(&c.id()) {
                break *v;
            }
            path.push(c.id());
            if self.is_expectation(c) {
                break true;
            }
            match self.method(c) {
                Some((o, _)) if o.kind() == "call_expression" => c = o,
                _ => break false,
            }
        };
        self.expects
            .borrow_mut()
            .extend(path.into_iter().map(|k| (k, v)));
        v
    }

    /// Whether the last argument of `.expect(200, x)` is a callback, not the
    /// expected body.
    fn is_callback(&self, n: Node<'t>) -> bool {
        if function(n).is_some() {
            return true;
        }
        let name = self.text(n);
        n.kind() == "identifier"
            && (matches!(
                name,
                "done" | "cb" | "callback" | "next" | "end" | "resolve"
            ) || self.around(n).iter().any(|f| {
                parameters(*f)
                    .iter()
                    .any(|p| bound(*p, self.source).contains(&name))
            }))
    }

    /// A request ended by a callback: it has to look at the failure, or the
    /// response, and tell something the test waits for.
    fn ended(&self, callback: Option<Node<'t>>) -> Value {
        let Some(callback) = callback else {
            return Value::Dropped;
        };
        let Some(f) = function(callback) else {
            return Value::Consumed;
        };
        let given = parameters(f).into_iter().map(|p| bound(p, self.source));
        let read = given.flatten().any(|e| {
            self.names.get(e).is_some_and(|at| {
                let i = at.partition_point(|u| u.start_byte() < f.start_byte());
                at[i..]
                    .iter()
                    .take_while(|u| u.start_byte() < f.end_byte())
                    .nth(1)
                    .is_some()
            })
        });
        if read && self.last_tell(f).is_some() {
            Value::Consumed
        } else {
            Value::Dropped
        }
    }

    /// The callback that ends the request `call` belongs to, when nothing
    /// waits for that callback either.
    fn unwaited_end(&mut self, call: Node<'t>) -> Option<Span> {
        let mut path = Vec::new();
        let mut n = call;
        let end = loop {
            if let Some(end) = self.ends.get(&n.id()) {
                break *end;
            }
            path.push(n.id());
            let next = self
                .links
                .parent(n)
                .filter(|p| p.kind() == "member_expression")
                .and_then(|m| self.links.parent(m))
                .filter(|c| c.kind() == "call_expression");
            let Some((next, (_, method))) = next.and_then(|c| Some((c, self.method(c)?))) else {
                break None;
            };
            if method == "end" {
                break arguments(next)
                    .first()
                    .and_then(|a| function(*a))
                    .and_then(|f| self.untold(f));
            }
            n = next;
        };
        self.ends.extend(path.into_iter().map(|k| (k, end)));
        end
    }

    /// What becomes of a promise awaited or returned at `n`, in the function
    /// around it.
    fn within(&mut self, n: Node<'t>) -> Value {
        match self.around(n).first() {
            Some(&f) => self.function_value(f, n, false),
            None => Value::Consumed,
        }
    }

    /// What becomes of the promise that the function `f` returns, for a
    /// failure at `n` in it.
    fn function_value(&mut self, f: Node<'t>, n: Node<'t>, list: bool) -> Value {
        // Its parameters' defaults are not its value.
        if f.child_by_field_name("body")
            .is_none_or(|b| n.start_byte() < b.start_byte())
        {
            return Value::Consumed;
        }
        let mut e = f;
        while let Some(p) = self
            .links
            .parent(e)
            .filter(|p| p.kind() == "parenthesized_expression")
        {
            e = p;
        }
        let Some(p) = self.links.parent(e) else {
            return Value::Consumed;
        };
        let outcome = if p.kind() == "call_expression" {
            // `(async () => { … })()`
            self.value(p, list)
        } else if p.kind() == "arguments"
            && let Some(call) = self.links.parent(p)
            && let Some(m) = call
                .child_by_field_name("function")
                .and_then(|c| c.child_by_field_name("property"))
        {
            match self.text(m) {
                "forEach" => Value::Dropped,
                "map" | "flatMap" => self.value(call, true),
                "then" | "catch" | "finally" => self.value(call, false),
                _ => Value::Consumed,
            }
        } else {
            Value::Consumed
        };
        let told = self.last_tell(f).is_some_and(|t| t > n.end_byte());
        if told { Value::Consumed } else { outcome }
    }

    /// The function `name` is a variable of, none for one of the file, and
    /// every place there that says it.
    #[allow(clippy::type_complexity)]
    fn uses(&self, name: Node<'t>) -> Option<(Option<Node<'t>>, Vec<Node<'t>>)> {
        let text = self.text(name);
        // The function it is a variable of.
        let declared = self.declared.get(text);
        let around = self.around(name).into_iter().find(|f| {
            declared.is_some_and(|at| {
                let i = at.partition_point(|p| *p < f.start_byte());
                at.get(i).is_some_and(|p| *p < f.end_byte())
            })
        });
        // Or of the file.
        let scope = around.or_else(|| declared.map(|_| self.links.root()))?;
        let uses: Vec<Node<'t>> = self.names.get(text).map_or(Vec::new(), |at| {
            let i = at.partition_point(|u| u.start_byte() < scope.start_byte());
            at[i..]
                .iter()
                .take_while(|u| u.start_byte() < scope.end_byte())
                .copied()
                .collect()
        });
        Some((around, uses))
    }

    /// What becomes of the promise in a variable, over all its uses but the
    /// one in `except`.
    fn variable(&mut self, name: Node<'t>, except: usize, list: bool) -> Value {
        let Some((around, uses)) = self.uses(name) else {
            return Value::Consumed;
        };
        if uses.len() > 256 {
            return Value::Consumed;
        }
        for u in uses {
            let Some(p) = self.links.parent(u) else {
                continue;
            };
            let declares = p.kind() == "variable_declarator"
                && p.child_by_field_name("name").is_some_and(|n| n == u);
            if declares {
                // `export const ready = load().then(…)`
                if around.is_none()
                    && self
                        .links
                        .ancestors(p)
                        .take(2)
                        .any(|e| e.kind() == "export_statement")
                {
                    return Value::Consumed;
                }
                continue;
            }
            // `r = other()` reads nothing.
            if p.kind() == "assignment_expression"
                && p.child_by_field_name("left").is_some_and(|l| l == u)
            {
                continue;
            }
            // The expectation asked about, `req.expect(200)`.
            let own = self.links.parent(p).is_some_and(|c| c.id() == except);
            if !own && self.value(u, list) == Value::Consumed {
                return Value::Consumed;
            }
        }
        Value::Dropped
    }

    /// The functions around `n`, innermost first.
    fn around(&self, n: Node<'t>) -> Vec<Node<'t>> {
        let nearest = |n: &Node<'t>| {
            self.links
                .nearest(fact::JS_FUNCTION, *n, |p| function_kind(p.kind()))
        };
        std::iter::successors(nearest(&n), nearest).collect()
    }

    /// Where in the callback `f` it last does something that the code around
    /// it can wait for.
    fn last_tell(&self, f: Node<'t>) -> Option<usize> {
        let (start, end) = (f.start_byte(), f.end_byte());
        let from = self.tells.partition_point(|t| t.at.0 < start);
        let until = self.tells.partition_point(|t| t.at.0 < end);
        if from == until {
            return None;
        }
        let around = self.around(f);
        let params: HashSet<&str> = around
            .iter()
            .flat_map(|g| parameters(*g))
            .flat_map(|p| bound(p, self.source))
            .collect();
        let own: HashSet<&str> = parameters(f)
            .into_iter()
            .flat_map(|p| bound(p, self.source))
            .collect();
        let outer = around.last().map_or(start, |o| o.start_byte());
        let local = |name: &str, from: usize, until: usize| {
            self.declared.get(name).is_some_and(|at| {
                let i = at.partition_point(|p| *p < from);
                at.get(i).is_some_and(|p| *p < until)
            })
        };
        self.tells[from..until]
            .iter()
            .rev()
            .take(4096)
            .filter(|t| {
                if own.contains(t.name) || local(t.name, start, end) {
                    return false;
                }
                if t.called {
                    return params.contains(t.name)
                        // `const { resolve } = deferred();`
                        || (local(t.name, outer, start) && !self.promising.contains_key(t.name)
                            && self.text_is_bare_call(t));
                }
                // Read again once the callback is over.
                self.names
                    .get(t.name)
                    .and_then(|at| at.last())
                    .is_some_and(|last| last.start_byte() >= end)
            })
            .map(|t| t.at.1)
            .max()
    }

    /// Whether a call is `name()` rather than `name.method()`.
    fn text_is_bare_call(&self, t: &Tell<'s>) -> bool {
        self.source
            .get(t.at.0 + t.name.len()..t.at.1)
            .is_some_and(|rest| rest.starts_with('('))
    }

    /// The part of a callback after the last thing it tells anyone.
    fn untold(&self, f: Node<'t>) -> Option<Span> {
        let from = self.last_tell(f).unwrap_or(f.start_byte());
        (from < f.end_byte()).then_some((from, f.end_byte()))
    }
}

/// Whether a call of this name takes a timer's time: `setTimeout(done, 5)`,
/// `await flushPromises()`, `jest.runAllTimers()`.
fn waits_for_a_timer(name: &str, call: Node<'_>, source: &str) -> bool {
    let on = call
        .child_by_field_name("function")
        .and_then(|f| f.child_by_field_name("object"));
    let lower = name.to_ascii_lowercase();
    let part = [
        "settimeout",
        "setinterval",
        "setimmediate",
        "delay",
        "flushpromises",
        "pause",
        "settle",
        "sleep",
        "timeout",
        "timer",
        "whenstable",
    ];
    // `jest.setTimeout(10000)`, `req.flush(prices)`
    let other = ["clear", "use", "micro"].iter().any(|w| lower.contains(w))
        || name == "setTimeout" && on.is_some_and(|o| node_text(o, source) == "jest")
        || name == "flush" && on.is_some();
    !other
        && (part.iter().any(|w| lower.contains(w))
            || lower.starts_with("wait")
            || matches!(
                lower.as_str(),
                "axios" | "fetch" | "flush" | "interval" | "request" | "supertest" | "tick"
            ))
}

/// The name a callee or an assigned expression starts with.
fn first_name<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let mut n = n;
    loop {
        match n.kind() {
            "identifier" => return Some(node_text(n, source)),
            "member_expression" | "subscript_expression" => n = n.child_by_field_name("object")?,
            "non_null_expression" | "parenthesized_expression" => n = n.named_child(0)?,
            _ => return None,
        }
    }
}
