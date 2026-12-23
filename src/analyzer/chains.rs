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
//! Whatever is undecided is consumed: the promise is an argument of an
//! unknown function, is stored in a field, or a callback calls a parameter
//! of the function around it (`done`, `resolve`, tape's `t`) or changes a
//! variable that is read later.

use super::inert::{Span, is_function, named};
use super::node_text;
use crate::walk::{Links, Visit, preorder, preorder_with};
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
    tells: Vec<Tell<'s>>,
    /// The file's functions whose value is a promise, by name.
    promising: HashMap<&'s str, Node<'t>>,
    known: HashMap<(usize, bool), Value>,
    /// How many variables and functions deep [`Chains::value`] is.
    depth: usize,
}

/// Where a chain of variables is taken for consumed. A call in more functions
/// than this is not asked about: to read each function whole, however deep
/// they nest, would take time in the square of the depth.
const DEPTH: usize = 64;

/// The spans of a file's assertions that no test waits for, in order.
pub(crate) fn lost(root: Node<'_>, source: &str) -> Vec<Span> {
    if ![".then(", ".expect(", "async", ".catch("]
        .iter()
        .any(|w| source.contains(w))
    {
        return Vec::new();
    }
    let mut c = Chains {
        source,
        links: Links::new(root),
        names: HashMap::new(),
        declared: HashMap::new(),
        tells: Vec::new(),
        promising: HashMap::new(),
        known: HashMap::new(),
        depth: 0,
    };
    let calls = c.index(root);
    // Cypress and Protractor queue what they are given and wait for it.
    let queued = ["cy.", "Cypress", "protractor", "browser."]
        .iter()
        .any(|w| source.contains(w));
    let mut lost = Vec::new();
    for call in calls {
        c.read(call, queued, &mut lost);
    }
    super::decl::outermost(lost)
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

fn parameters(f: Node<'_>) -> Vec<Node<'_>> {
    match f.child_by_field_name("parameter") {
        Some(p) => vec![p],
        None => f
            .child_by_field_name("parameters")
            .map(named)
            .unwrap_or_default(),
    }
}

/// The identifiers a parameter or declared pattern binds.
fn bound<'s>(pattern: Node<'_>, source: &'s str) -> Vec<&'s str> {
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
                _ => {}
            }
            Some(depth)
        });
        // A name declared twice says nothing.
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (name, _) in &functions {
            *seen.entry(name).or_default() += 1;
        }
        for (name, f) in functions {
            if seen[name] == 1 && (is_async(f) || self.gives_expectation(f)) {
                self.promising.insert(name, f);
            }
        }
        calls
    }

    /// Whether a function returns a request with an expectation:
    /// `(path) => request(app).get(path).expect(200)`.
    fn gives_expectation(&self, f: Node<'t>) -> bool {
        let Some(body) = f.child_by_field_name("body") else {
            return false;
        };
        let given = if body.kind() == "statement_block" {
            named(body)
                .last()
                .filter(|s| s.kind() == "return_statement")
                .and_then(|s| s.named_child(0))
        } else {
            Some(body)
        };
        given.is_some_and(|g| self.is_expectation(g))
    }

    /// Records what is lost with the value of `call`.
    fn read(&mut self, call: Node<'t>, queued: bool, lost: &mut Vec<Span>) {
        let Some(f) = call.child_by_field_name("function") else {
            return;
        };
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
                let handlers: Vec<Node<'t>> =
                    arguments(call).into_iter().filter_map(function).collect();
                if !handlers.is_empty() && self.value(call, false) == Value::Dropped {
                    for h in handlers {
                        lost.extend(self.untold(h));
                    }
                }
            }
            "forEach" | "map" | "flatMap" => {
                if method != "forEach" && self.value(call, true) == Value::Consumed {
                    return;
                }
                for h in arguments(call).into_iter().filter_map(function) {
                    if is_async(h) {
                        lost.extend(self.untold(h));
                    }
                }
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

    /// Whether `n` is a supertest expectation: `.expect(…)` on a chain that
    /// sends a request, or on a variable that holds one.
    fn is_expectation(&self, n: Node<'t>) -> bool {
        let method = |c: Node<'t>| {
            (c.kind() == "call_expression")
                .then(|| c.child_by_field_name("function"))
                .flatten()
                .filter(|f| f.kind() == "member_expression")
                .and_then(|f| Some((f.child_by_field_name("object")?, f)))
                .and_then(|(o, f)| Some((o, self.text(f.child_by_field_name("property")?))))
        };
        let Some((mut below, "expect")) = method(n) else {
            return false;
        };
        loop {
            let Some((object, name)) = method(below) else {
                return below.kind() == "identifier" && self.holds_request(self.text(below));
            };
            if VERBS.contains(&name) {
                let path = arguments(below).first().copied();
                let quoted = path.is_some_and(|p| {
                    let t = self.text(p);
                    matches!(p.kind(), "string" | "template_string")
                        && (t.contains('/') || t.len() <= 2)
                });
                return quoted || self.is_factory(object);
            }
            if !BUILDS.contains(&name) {
                return false;
            }
            below = object;
        }
    }

    /// `request(app)`, `chai.request(app)`, `request.agent(app)`, or a
    /// variable for one.
    fn is_factory(&self, n: Node<'t>) -> bool {
        let t = self.text(n);
        if [
            "request(",
            "supertest(",
            "request.agent(",
            "supertest.agent(",
            "chai.request(",
        ]
        .iter()
        .any(|p| t.starts_with(p))
        {
            return true;
        }
        n.kind() == "identifier"
            && self.names.get(t).into_iter().flatten().take(64).any(|u| {
                self.links
                    .parent(*u)
                    .filter(|p| p.kind() == "variable_declarator")
                    .and_then(|p| p.child_by_field_name("value"))
                    .filter(|v| v.kind() == "call_expression")
                    .is_some_and(|v| self.is_factory(v))
            })
    }

    /// Whether a variable of this name is declared as a request to be sent.
    fn holds_request(&self, name: &str) -> bool {
        self.names
            .get(name)
            .into_iter()
            .flatten()
            .take(64)
            .any(|u| {
                self.links
                    .parent(*u)
                    .filter(|p| {
                        p.kind() == "variable_declarator"
                            && p.child_by_field_name("name").is_some_and(|n| n == *u)
                    })
                    .and_then(|p| p.child_by_field_name("value"))
                    .is_some_and(|v| {
                        let t = self.text(v);
                        ["request(", "supertest(", "request.agent(", "chai.request("]
                            .iter()
                            .any(|p| t.starts_with(p))
                    })
            })
    }

    /// The variable whose request `call` adds an expectation to.
    fn request_variable(&self, call: Node<'t>) -> Option<Node<'t>> {
        let mut n = call;
        loop {
            let f = n.child_by_field_name("function")?;
            let object = f.child_by_field_name("object")?;
            if VERBS.contains(&self.text(f.child_by_field_name("property")?)) {
                return None;
            }
            match object.kind() {
                "identifier" => return Some(object),
                "call_expression" => n = object,
                _ => return None,
            }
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
        v
    }

    fn follow(&mut self, n: Node<'t>, list: bool) -> Value {
        let mut path = Vec::new();
        let (mut n, mut list) = (n, list);
        let v = loop {
            if let Some(v) = self.known.get(&(n.id(), list)) {
                break *v;
            }
            path.push((n.id(), list));
            // A variable that is defined by itself is read by nothing else.
            self.known.insert((n.id(), list), Value::Consumed);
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
                "unary_expression" if self.text(p).starts_with("void") => break Value::Dropped,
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
                    if !matches!(
                        to,
                        "Promise.all"
                            | "Promise.allSettled"
                            | "Promise.race"
                            | "Promise.any"
                            | "Promise.resolve"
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
        for k in path {
            self.known.insert(k, v);
        }
        v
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
                    .any(|a| function(*a).is_none() && !matches!(a.kind(), "null" | "undefined"));
                let told = args
                    .iter()
                    .filter_map(|a| function(*a))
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

    fn sends(&self, n: Node<'t>) -> bool {
        n.kind() == "identifier" && self.holds_request(self.text(n))
            || n.kind() == "call_expression" && {
                // The chain up to here holds an `.expect(…)`.
                let mut c = n;
                loop {
                    if self.is_expectation(c) {
                        break true;
                    }
                    match c
                        .child_by_field_name("function")
                        .and_then(|f| f.child_by_field_name("object"))
                    {
                        Some(o) if o.kind() == "call_expression" => c = o,
                        _ => break false,
                    }
                }
            }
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
    fn unwaited_end(&self, call: Node<'t>) -> Option<Span> {
        let mut n = call;
        loop {
            let member = self
                .links
                .parent(n)
                .filter(|p| p.kind() == "member_expression")?;
            let next = self
                .links
                .parent(member)
                .filter(|c| c.kind() == "call_expression")?;
            let method = self.text(member.child_by_field_name("property")?);
            if method == "end" {
                return self.untold(function(*arguments(next).first()?)?);
            }
            n = next;
        }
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

    /// What becomes of the promise in a variable, over all its uses but the
    /// one in `except`.
    fn variable(&mut self, name: Node<'t>, except: usize, list: bool) -> Value {
        let text = self.text(name);
        // The function it is a variable of.
        let declared = self.declared.get(text);
        let Some(scope) = self.around(name).into_iter().find(|f| {
            declared.is_some_and(|at| {
                let i = at.partition_point(|p| *p < f.start_byte());
                at.get(i).is_some_and(|p| *p < f.end_byte())
            })
        }) else {
            return Value::Consumed;
        };
        let uses: Vec<Node<'t>> = self.names.get(text).map_or(Vec::new(), |at| {
            let i = at.partition_point(|u| u.start_byte() < scope.start_byte());
            at[i..]
                .iter()
                .take_while(|u| u.start_byte() < scope.end_byte())
                .copied()
                .collect()
        });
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
        self.links
            .ancestors(n)
            .filter(|p| function_kind(p.kind()))
            .collect()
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
