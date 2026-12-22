//! Where in a test body a failing assertion cannot fail the test.
//!
//! An assertion is evidence only when the test fails if it does not hold.
//! Written in code that never runs, or where its failure is caught and
//! dropped, it checks nothing, so the analyzers of every language withhold
//! the credit for it ([`Inert::covers`]) and a test holding no other
//! assertion is CP003. Four shapes are recognised, each read from the
//! syntax alone:
//!
//! - after an unconditional `return` (Ruby `next`), or an unconditional
//!   call that ends the test as skipped or passed, in the same block;
//! - under a condition written as the literal `false`, or in a loop over an
//!   empty literal;
//! - in a `try` whose handler catches assertion failures and drops them:
//!   it does not rethrow, fail, assert or skip, does nothing with the error
//!   but log it, and leaves no result behind (`contextlib.suppress`, a
//!   dropped `catch_unwind` or `runCatching`, and `.catch(() => {})`
//!   likewise);
//! - in a function or closure declared in the test and never named again.
//!
//! Anything undecided keeps its credit: a handler that stores the error,
//! passes it on or returns a value to a caller, a closure passed somewhere, a
//! condition that is not a literal, a statement the build may leave out.

use super::decl::{encloses, outermost};
use super::node_text;
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::walk::preorder_with;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

type Span = (usize, usize);

/// The spans of one test body in which an assertion earns no credit.
pub(crate) struct Inert(Vec<Span>);

fn span(n: Node<'_>) -> Span {
    (n.start_byte(), n.end_byte())
}

/// The end of a callee's text: enough to read its last names, whatever the
/// length of the chain before them.
fn tail<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    let end = n.end_byte().min(source.len());
    let mut start = n.start_byte().max(end.saturating_sub(64)).min(end);
    while !source.is_char_boundary(start) {
        start += 1;
    }
    source.get(start..end).unwrap_or("").trim()
}

/// The text of a short node, `""` for a long one.
fn short<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    if n.end_byte() - n.start_byte() > 200 {
        return "";
    }
    node_text(n, source).trim()
}

fn named<'t>(n: Node<'t>) -> Vec<Node<'t>> {
    let mut w = n.walk();
    n.named_children(&mut w)
        .filter(|c| !c.kind().contains("comment"))
        .collect()
}

/// The node a call names, for every grammar's spelling of a call.
fn callee<'t>(n: Node<'t>) -> Option<Node<'t>> {
    match n.kind() {
        "call_expression"
        | "invocation_expression"
        | "call"
        | "method_invocation"
        | "macro_invocation" => n
            .child_by_field_name("function")
            .or_else(|| n.child_by_field_name("macro"))
            .or_else(|| n.child_by_field_name("method"))
            .or_else(|| n.child_by_field_name("name"))
            .or_else(|| n.named_child(0)),
        _ => None,
    }
}

/// `Some(true)` or `Some(false)` for a condition that is that literal.
fn literal_condition(n: Node<'_>, source: &str) -> Option<bool> {
    match short(n, source).trim_matches(|c: char| c == '(' || c == ')' || c.is_whitespace()) {
        "false" | "False" => Some(false),
        "true" | "True" => Some(true),
        _ => None,
    }
}

const IFS: &[&str] = &[
    "if_statement",
    "if_expression",
    "if",
    "if_modifier",
    "elif_clause",
    "elsif",
];

/// The parts of a conditional: what runs when it holds, and what runs when
/// it does not.
fn branches<'t>(n: Node<'t>) -> (Option<Node<'t>>, Vec<Node<'t>>) {
    let mut w = n.walk();
    let alternatives: Vec<Node<'t>> = n.children_by_field_name("alternative", &mut w).collect();
    let consequence = n.child_by_field_name("consequence").or_else(|| {
        // Ruby's modifier form.
        (n.kind() == "if_modifier")
            .then(|| n.child_by_field_name("body"))
            .flatten()
    });
    if consequence.is_some() {
        return (consequence, alternatives);
    }
    // Kotlin names only the condition: what follows is the consequence,
    // then, after `else`, the alternative.
    let Some(cond) = n.child_by_field_name("condition") else {
        return (None, alternatives);
    };
    let (mut then, mut other, mut past_else) = (None, Vec::new(), false);
    let mut w = n.walk();
    for c in n.children(&mut w) {
        if c.start_byte() < cond.end_byte() || c.kind().contains("comment") {
            continue;
        }
        if c.kind() == "else" {
            past_else = true;
        } else if c.is_named() && past_else {
            other.push(c);
        } else if c.is_named() && then.is_none() {
            then = Some(c);
        }
    }
    (then, other)
}

/// A node whose children are statements run in order.
fn is_block(kind: &str) -> bool {
    matches!(
        kind,
        "block" | "statement_block" | "statement_list" | "body_statement" | "block_body" | "then"
    )
}

/// Declarations a language hoists or does not run in order: written after
/// a `return`, they are still in force.
fn is_declaration(kind: &str) -> bool {
    kind.ends_with("function_declaration")
        || matches!(
            kind,
            "class_declaration" | "function_item" | "local_function_statement"
        )
        || kind.contains("label")
}

/// What reading one test body needs to know.
struct Reader<'s, 'h> {
    source: &'s str,
    family: Family,
    helpers: &'h FileHelpers,
    /// The test's own context parameter (`it("…", (ctx) => …)`).
    context: Option<String>,
    /// NUnit records a failed assertion even when its exception is caught.
    records_failures: bool,
}

impl Reader<'_, '_> {
    /// A statement after which nothing in its block runs, and which does
    /// not itself fail the test.
    fn ends_block(&self, stmt: Node<'_>) -> bool {
        let mut n = stmt;
        // `if (true) { { return; } }`: down through what always runs.
        for _ in 0..16 {
            match n.kind() {
                "return_statement" | "return_expression" => return true,
                "return" | "next" if n.is_named() => return true,
                "expression_statement" => match n.named_child(0) {
                    Some(c) => n = c,
                    None => return false,
                },
                k if IFS.contains(&k) => {
                    let holds = n
                        .child_by_field_name("condition")
                        .and_then(|c| literal_condition(c, self.source));
                    match (holds, branches(n).0) {
                        (Some(true), Some(then)) => n = then,
                        _ => return false,
                    }
                }
                k if is_block(k) => match named(n).first() {
                    Some(c) => n = *c,
                    None => return false,
                },
                _ => return self.ends_test(n),
            }
        }
        false
    }

    /// A call that ends the test there, reported as skipped or as passed:
    /// `ctx.skip()`, `Assert.Ignore("…")`, `assumeTrue(false)`.
    fn ends_test(&self, call: Node<'_>) -> bool {
        let text = short(call, self.source);
        let Some((name, args)) = text.split_once('(') else {
            return false;
        };
        let (name, args) = (name.trim(), args.trim_start());
        match self.family {
            Family::JavaScript => {
                let unconditional = args.starts_with([')', '"', '\'', '`'])
                    || args
                        .strip_prefix("true")
                        .is_some_and(|r| r.trim_start().starts_with([')', ',']));
                unconditional
                    && name.strip_suffix(".skip").is_some_and(|recv| {
                        matches!(recv, "this" | "test" | "it")
                            || self.context.as_deref() == Some(recv)
                    })
            }
            Family::CSharp => matches!(
                name,
                "Assert.Ignore" | "Assert.Inconclusive" | "Assert.Pass" | "Assert.Skip"
            ),
            Family::Java | Family::Kotlin => {
                let last = name.rsplit('.').next().unwrap_or(name);
                let literal = |l: &str| {
                    args.strip_prefix(l)
                        .is_some_and(|r| r.trim_start().starts_with([')', ',']))
                };
                (last == "assumeTrue" && literal("false"))
                    || (last == "assumeFalse" && literal("true"))
                    || name == "Assumptions.abort"
            }
            _ => false,
        }
    }

    /// True for a node that, run in a handler, makes the failure count: a
    /// rethrow, a failure or an assertion, a skip the runner reports, or the
    /// error handed to a callback.
    fn reports_failure(&self, n: Node<'_>) -> bool {
        match n.kind() {
            "throw_statement" | "throw_expression" | "raise_statement" | "assert_statement"
            // Ruby: the test cannot end before the assertion holds.
            | "retry" => {
                return true;
            }
            // Ruby's bare `raise`, `skip` and `flunk`.
            "identifier" if self.family == Family::Ruby => {
                return matches!(node_text(n, self.source), "raise" | "skip" | "flunk");
            }
            _ => {}
        }
        let Some(f) = callee(n) else {
            return false;
        };
        let text = tail(f, self.source);
        let last = text
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(text)
            .trim_end_matches('!')
            .to_ascii_lowercase();
        let lower = text.to_ascii_lowercase();
        ["assert", "fail", "expect", "reject"]
            .iter()
            .any(|w| lower.contains(w))
            || [
                "raise",
                "throw",
                "rethrow",
                "done",
                "next",
                "cb",
                "callback",
                "skip",
                "skiptest",
                "abort",
                "exit",
                "_exit",
                "panic",
                "should",
                "verify",
                "flunk",
                "resume_unwind",
                "iferror",
            ]
            .contains(&last.as_str())
            || lower == "t.error"
            || self.helpers.is_asserting_call(text)
    }

    /// A call that only writes its arguments out (`console.log(e)`,
    /// `e.printStackTrace()`): an error given to it is still dropped.
    fn is_log_call(&self, n: Node<'_>) -> bool {
        let Some(f) = callee(n) else {
            return false;
        };
        let text = tail(f, self.source).to_ascii_lowercase();
        let (receiver, last) = text.rsplit_once(['.', ':']).unwrap_or(("", &text));
        matches!(
            last.trim_end_matches('!'),
            "log"
                | "print"
                | "println"
                | "printf"
                | "print_exc"
                | "printstacktrace"
                | "puts"
                | "pp"
                | "write"
                | "writeline"
                | "debug"
                | "info"
                | "warn"
                | "warning"
                | "trace"
                | "exception"
        ) || (last == "error" && (receiver.contains("log") || receiver.ends_with("console")))
    }

    /// The name a handler gives the error it caught.
    fn caught<'t>(&self, handler: Node<'t>) -> Option<Node<'t>> {
        let named_kind = |n: Node<'t>, kind: &str| named(n).into_iter().find(|c| c.kind() == kind);
        let name = match self.family {
            Family::JavaScript => handler.child_by_field_name("parameter").or_else(|| {
                let params = handler.child_by_field_name("parameters")?;
                let first = params.named_child(0)?;
                first.child_by_field_name("pattern").or(Some(first))
            }),
            Family::Python => named_kind(handler, "as_pattern")
                .or_else(|| handler.child_by_field_name("value"))
                .filter(|p| p.kind() == "as_pattern")
                .and_then(|p| p.child_by_field_name("alias"))
                .and_then(|a| a.named_child(0).or(Some(a))),
            Family::Java => named_kind(handler, "catch_formal_parameter")
                .and_then(|p| p.child_by_field_name("name")),
            Family::Kotlin => named(handler)
                .into_iter()
                .find(|c| c.kind().ends_with("identifier")),
            Family::CSharp => {
                named_kind(handler, "catch_declaration").and_then(|d| d.child_by_field_name("name"))
            }
            Family::Ruby => handler
                .child_by_field_name("variable")
                .and_then(|v| v.named_child(0)),
            _ => None,
        };
        name.filter(|n| n.child_count() == 0)
    }

    /// Whether a handler for these exception types receives a failed
    /// assertion. `None` is a handler for anything.
    fn catches_assertions(&self, types: Option<&str>) -> bool {
        let Some(types) = types else {
            // A bare Ruby `rescue` is `StandardError`, which RSpec's and
            // Minitest's failures are not.
            return self.family != Family::Ruby;
        };
        types
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|t| match self.family {
                Family::Python => {
                    matches!(t, "AssertionError" | "Exception" | "BaseException")
                }
                // An `AssertionError` is an `Error`, not an `Exception`.
                Family::Java | Family::Kotlin => {
                    matches!(
                        t,
                        "Throwable"
                            | "Error"
                            | "AssertionError"
                            | "AssertionFailedError"
                            | "ComparisonFailure"
                            | "MultipleFailuresError"
                    )
                }
                Family::CSharp => {
                    matches!(t, "Exception" | "XunitException" | "AssertFailedException")
                }
                Family::Ruby => {
                    matches!(
                        t,
                        "Exception"
                            | "ExpectationNotMetError"
                            | "Assertion"
                            | "AssertionFailedError"
                    )
                }
                _ => true,
            })
    }

    /// The types a handler names, when it names any.
    fn handler_types<'a>(&'a self, handler: Node<'_>) -> Option<&'a str> {
        let node = match self.family {
            Family::Python => handler
                .child_by_field_name("value")
                .or_else(|| named(handler).into_iter().find(|c| c.kind() != "block")),
            Family::Java => named(handler)
                .into_iter()
                .find(|c| c.kind() == "catch_formal_parameter")
                .and_then(|p| named(p).into_iter().find(|c| c.kind() == "catch_type")),
            Family::Kotlin => named(handler)
                .into_iter()
                .find(|c| c.kind().ends_with("_type")),
            Family::CSharp => named(handler)
                .into_iter()
                .find(|c| c.kind() == "catch_declaration")
                .and_then(|d| d.child_by_field_name("type")),
            Family::Ruby => handler.child_by_field_name("exceptions"),
            _ => None,
        };
        node.map(|n| short(n, self.source))
    }
}

/// What a walk of the body found, judged once the whole of it is read.
#[derive(Default)]
struct Found<'t> {
    inert: Vec<Span>,
    /// Starts of the nodes that report a failure, in document order.
    reports: Vec<usize>,
    guarded: Vec<Guarded<'t>>,
    /// Uses of a name other than to log it, by the name.
    uses: HashMap<&'t str, Vec<usize>>,
    /// Where a handler names the error it caught, which is no use of it.
    caught: HashSet<usize>,
    /// Variables assigned, in document order.
    assigned: Vec<(usize, &'t str)>,
    /// Starts of `return`s in a function of the body's own that give their
    /// caller a value.
    results: Vec<usize>,
    /// Starts of all `return`s.
    returns: Vec<usize>,
    /// Functions and closures declared here: name, and their whole span.
    declared: Vec<(&'t str, Span)>,
    /// Leaves by text, so a name's uses are found.
    leaves: HashMap<&'t str, Vec<usize>>,
    /// Leaves that only discard a value (`_ = check`).
    discards: Vec<usize>,
}

/// Code whose failure a handler receives, and drops if nothing it does says
/// otherwise.
struct Guarded<'t> {
    code: Span,
    handler: Span,
    /// The handler's name for the error.
    error: Option<&'t str>,
}

impl Guarded<'_> {
    /// True when the handler may let the failure count: undecided is yes.
    fn may_report(&self, f: &Found<'_>) -> bool {
        let (start, end) = self.handler;
        // The first of `at` (in document order) inside the handler.
        let inside = |at: &[usize]| {
            let i = at.partition_point(|&p| p < start);
            at.get(i).is_some_and(|&p| p < end)
        };
        let after = |at: &[usize]| at.last().is_some_and(|&p| p >= end);
        if inside(&f.reports) || inside(&f.results) {
            return true;
        }
        if self
            .error
            .and_then(|e| f.uses.get(e))
            .is_some_and(|at| inside(at))
        {
            return true;
        }
        // Reaching the end is what fails this test, so an assertion that
        // fails, and returns early, is what it expects.
        if inside(&f.returns) && after(&f.reports) {
            return true;
        }
        // `failed = true`, read once the `try` is over.
        let i = f.assigned.partition_point(|&(p, _)| p < start);
        f.assigned[i..]
            .iter()
            .take_while(|&&(p, _)| p < end)
            .take(64)
            .any(|(_, name)| f.uses.get(name).is_some_and(|at| after(at)))
    }
}

#[derive(Clone, Copy)]
struct At {
    /// Directly in a class or object body: its functions are methods, which
    /// something may call by reflection or through a supertype.
    in_class: bool,
    /// Under a decorator, which may register the function.
    decorated: bool,
    /// A statement of a block: its value is dropped.
    statement: bool,
    /// In a call that only logs.
    logged: bool,
    /// In a function or closure declared in the body.
    nested: bool,
}

impl Inert {
    /// Reads a test body (or, for JavaScript, the test's callback).
    pub(crate) fn of(body: Node<'_>, source: &str, family: Family, helpers: &FileHelpers) -> Self {
        // `t.skip()` ends only the subtest, or nothing, under node:test,
        // tape, tap and AVA.
        let context = (family == Family::JavaScript && !helpers.skip_returns)
            .then(|| {
                body.child_by_field_name("parameter").or_else(|| {
                    let params = body.child_by_field_name("parameters")?;
                    let first = params.named_child(0)?;
                    // TypeScript wraps the name with its annotation.
                    first.child_by_field_name("pattern").or(Some(first))
                })
            })
            .flatten()
            .map(|p| short(p, source).to_string());
        let r = Reader {
            source,
            family,
            helpers,
            context,
            records_failures: helpers.records_failures,
        };
        let mut f = Found::default();
        let top = At {
            in_class: false,
            // `it("adds", checkAdd)`: the body itself is what runs, though
            // nothing in it names it.
            decorated: true,
            statement: true,
            logged: false,
            nested: false,
        };
        preorder_with(body, top, |n, at: &At| {
            if n.child_count() == 0 {
                if n.is_named() {
                    let name = node_text(n, source);
                    f.leaves.entry(name).or_default().push(n.start_byte());
                    if !at.logged && !f.caught.contains(&n.start_byte()) {
                        f.uses.entry(name).or_default().push(n.start_byte());
                    }
                }
                if r.reports_failure(n) {
                    f.reports.push(n.start_byte());
                }
                return Some(*at);
            }
            if r.reports_failure(n) {
                f.reports.push(n.start_byte());
            }
            read(n, *at, &r, &mut f);
            let kind = n.kind();
            Some(At {
                in_class: matches!(
                    kind,
                    "class_body"
                        | "class_definition"
                        | "class_declaration"
                        | "declaration_list"
                        | "object_literal"
                        | "class"
                ) || (at.in_class && kind == "block"),
                decorated: kind == "decorated_definition",
                statement: is_block(kind) || (at.statement && kind == "expression_statement"),
                logged: at.logged || r.is_log_call(n),
                nested: at.nested
                    || (n.id() != body.id() && (is_closure(n, source) || is_function(kind))),
            })
        });
        let dropped: Vec<Span> = f
            .guarded
            .iter()
            .filter(|g| !g.may_report(&f))
            .map(|g| g.code)
            .collect();
        let Found {
            mut inert,
            declared,
            leaves,
            discards,
            ..
        } = f;
        inert.extend(dropped);
        // `for name, case in locals().items()`: Python finds them by name.
        let reflected = family == Family::Python && leaves.contains_key("locals");
        for (name, whole) in declared.into_iter().filter(|_| !reflected) {
            // Its own declaration, and a call to itself, are not uses.
            let used = leaves.get(name).is_some_and(|at| {
                at.iter()
                    .any(|&p| (p < whole.0 || p >= whole.1) && discards.binary_search(&p).is_err())
            });
            if !used {
                inert.push(whole);
            }
        }
        Inert(outermost(inert))
    }

    /// True when a failure at `n` cannot fail the test.
    pub(crate) fn covers(&self, n: Node<'_>) -> bool {
        encloses(&self.0, n, false)
    }

    /// `count` assertions at `n`, less those that cannot fail the test.
    pub(crate) fn credit(&self, n: Node<'_>, count: usize) -> usize {
        if count > 0 && self.covers(n) {
            0
        } else {
            count
        }
    }
}

/// Records what one node says about the code it holds.
fn read<'t>(n: Node<'t>, at: At, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let source = r.source;
    let kind = n.kind();
    if is_block(kind) {
        let (mut ended, mut attributed) = (false, false);
        for c in named(n) {
            if ended && !is_declaration(c.kind()) {
                f.inert.push(span(c));
            } else if c.kind().contains("label") {
                // A `goto` may enter here.
                ended = false;
            }
            // `#[cfg(miri)] return;`: the build decides whether it is there.
            ended = ended || (!attributed && r.ends_block(c));
            attributed = c.kind() == "attribute_item";
        }
    }
    if IFS.contains(&kind) && n.is_named() {
        match n
            .child_by_field_name("condition")
            .and_then(|c| literal_condition(c, source))
        {
            Some(false) => f.inert.extend(branches(n).0.map(span)),
            Some(true) => f.inert.extend(branches(n).1.into_iter().map(span)),
            None => {}
        }
    }
    match kind {
        "return_statement" | "return" | "jump_expression" | "return_expression" => {
            f.returns.push(n.start_byte());
            if at.nested && n.named_child_count() > 0 {
                f.results.push(n.start_byte());
            }
        }
        "while_statement" | "while_expression" => {
            if let (Some(c), Some(b)) = (
                n.child_by_field_name("condition"),
                n.child_by_field_name("body"),
            ) && literal_condition(c, source) == Some(false)
            {
                f.inert.push(span(b));
            }
        }
        // `for x in []:`, `for (const x of []) { … }`.
        "for_statement" | "for_in_statement" => {
            if let (Some(over), Some(b)) = (
                n.child_by_field_name("right"),
                n.child_by_field_name("body"),
            ) && matches!(short(over, source), "[]" | "()" | "{}")
            {
                f.inert.push(span(b));
            }
        }
        "try_statement"
        | "try_with_resources_statement"
        | "try_expression"
        | "begin"
        | "body_statement"
            if !r.records_failures =>
        {
            guarded_try(n, r, f);
        }
        "with_statement" if r.family == Family::Python => {
            let suppresses = named(n)
                .into_iter()
                .filter(|c| c.kind() == "with_clause")
                .flat_map(named)
                .any(|item| {
                    let t = short(item, source);
                    let t = t.strip_prefix("contextlib.").unwrap_or(t);
                    t.strip_prefix("suppress(")
                        .is_some_and(|types| r.catches_assertions(Some(types)))
                });
            if suppresses && let Some(b) = n.child_by_field_name("body") {
                f.inert.push(span(b));
            }
        }
        // `let _ = catch_unwind(|| …);`: what it caught is dropped.
        "let_declaration" if r.family == Family::Rust => {
            if let (Some(p), Some(v)) = (
                n.child_by_field_name("pattern"),
                n.child_by_field_name("value"),
            ) {
                let dropped = short(p, source) == "_"
                    || (n.child_by_field_name("pattern").is_none() && at.statement);
                if dropped && is_catch_unwind(v, source) {
                    f.inert.push(span(v));
                }
                if short(p, source) == "_" && v.kind() == "identifier" {
                    f.discards.push(v.start_byte());
                }
            } else if let Some(v) = n.child_by_field_name("value")
                && is_catch_unwind(v, source)
            {
                // The grammar leaves `_` unnamed.
                f.inert.push(span(v));
            } else if let Some(v) = n.child_by_field_name("value")
                && v.kind() == "identifier"
            {
                f.discards.push(v.start_byte());
            }
        }
        "call_expression" => {
            // Without a `;` it is the block's value, which someone may use.
            if at.statement
                && r.family == Family::Rust
                && is_catch_unwind(n, source)
                && n.parent()
                    .is_some_and(|p| p.kind() == "expression_statement")
            {
                f.inert.push(span(n));
            }
            if at.statement
                && r.family == Family::Kotlin
                && callee(n).is_some_and(|c| short(c, source) == "runCatching")
            {
                f.inert.push(span(n));
            }
            if r.family == Family::JavaScript
                && let Some(m) = n
                    .child_by_field_name("function")
                    .filter(|m| m.kind() == "member_expression")
                && let (Some(object), Some(property)) = (
                    m.child_by_field_name("object"),
                    m.child_by_field_name("property"),
                )
                && let Some(args) = n.child_by_field_name("arguments")
            {
                match node_text(property, source) {
                    // `promise.then(…).catch(() => {})`.
                    "catch" => {
                        if let Some(handler) = args.named_child(0)
                            && matches!(handler.kind(), "arrow_function" | "function_expression")
                        {
                            guard(span(object), handler, r, f);
                        }
                    }
                    "forEach" | "map" if short(object, source) == "[]" => {
                        f.inert.push(span(args));
                    }
                    _ => {}
                }
            }
        }
        // `_ = check`, `_ = func() { … }`.
        "assignment_statement" | "assignment" | "assignment_expression" => {
            if let (Some(l), Some(v)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ) && short(l, source) == "_"
            {
                let v = unwrap_list(v);
                if v.kind() == "identifier" {
                    f.discards.push(v.start_byte());
                } else if is_closure(v, source) {
                    f.inert.push(span(v));
                }
            }
        }
        _ => {}
    }
    if kind.starts_with("assignment")
        && let Some(l) = n
            .child_by_field_name("left")
            .or_else(|| n.named_child(0))
            .map(unwrap_list)
            .filter(|l| l.child_count() == 0)
    {
        f.assigned.push((n.start_byte(), node_text(l, source)));
    }
    if let Some(name) = declares_function(n, at, r) {
        f.declared.push((name, span(n)));
    }
}

/// Notes that a failure in `code` ends up in `handler`.
fn guard<'t>(code: Span, handler: Node<'t>, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let error = r.caught(handler);
    f.caught.extend(error.map(|e| e.start_byte()));
    // Kotlin's `try` is an expression: `false` at the end of the handler is
    // what the reader of its value sees.
    if r.family == Family::Kotlin
        && let Some(last) = named(handler).last().map(|l| {
            named(*l)
                .last()
                .copied()
                .filter(|_| l.child_count() > 0)
                .unwrap_or(*l)
        })
        && matches!(short(last, r.source), "true" | "false" | "null")
    {
        f.results.push(last.start_byte());
    }
    f.guarded.push(Guarded {
        code,
        handler: span(handler),
        error: error.map(|e| node_text(e, r.source)),
    });
}

/// The parts of a `try`: its code, and the first handler that receives a
/// failed assertion.
fn guarded_try<'t>(n: Node<'t>, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let parts = named(n);
    let handler = parts.iter().find(|c| {
        matches!(
            c.kind(),
            "except_clause" | "catch_clause" | "catch_block" | "rescue"
        ) && r.catches_assertions(r.handler_types(**c))
            // `catch (Exception e) when (…)` may let it through.
            && !named(**c).iter().any(|k| k.kind() == "catch_filter_clause")
    });
    let Some(handler) = handler else {
        return;
    };
    match n.child_by_field_name("body") {
        Some(body) => guard(span(body), *handler, r, f),
        // Ruby and Kotlin: whatever comes before the first handler.
        None => {
            for c in parts.iter().take_while(|c| {
                !matches!(
                    c.kind(),
                    "rescue" | "ensure" | "else" | "catch_block" | "finally_block"
                )
            }) {
                guard(span(*c), *handler, r, f);
            }
        }
    }
}

/// A named function's declaration, in any grammar.
fn is_function(kind: &str) -> bool {
    matches!(
        kind,
        "function_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_item"
            | "local_function_statement"
            | "method_declaration"
            | "method_definition"
            | "method"
    )
}

fn is_catch_unwind(n: Node<'_>, source: &str) -> bool {
    n.kind() == "call_expression"
        && callee(n).is_some_and(|c| tail(c, source).ends_with("catch_unwind"))
}

/// Go wraps both sides of an assignment in lists.
fn unwrap_list(n: Node<'_>) -> Node<'_> {
    if n.kind() == "expression_list" && n.named_child_count() == 1 {
        return n.named_child(0).unwrap_or(n);
    }
    n
}

fn is_closure(n: Node<'_>, source: &str) -> bool {
    match n.kind() {
        "arrow_function"
        | "function_expression"
        | "function"
        | "lambda"
        | "closure_expression"
        | "func_literal"
        | "lambda_expression"
        | "anonymous_method_expression"
        | "lambda_literal"
        | "anonymous_function" => n.is_named(),
        // Ruby's `lambda { … }` and `proc { … }`.
        "call" => {
            n.child_by_field_name("block").is_some()
                && n.child_by_field_name("receiver").is_none()
                && n.child_by_field_name("method")
                    .is_some_and(|m| matches!(node_text(m, source), "lambda" | "proc"))
        }
        _ => false,
    }
}

/// The name of the function `n` declares, or of the variable it binds to a
/// closure, when only a later use of that name could run it.
fn declares_function<'t>(n: Node<'t>, at: At, r: &Reader<'t, '_>) -> Option<&'t str> {
    let source = r.source;
    let name = match n.kind() {
        "function_definition"
        | "function_declaration"
        | "generator_function_declaration"
        | "function_item"
        | "local_function_statement"
            if !at.in_class && !at.decorated =>
        {
            n.child_by_field_name("name")?
        }
        "variable_declarator"
        | "assignment"
        | "let_declaration"
        | "short_var_declaration"
        | "var_spec"
        | "property_declaration"
            if !at.in_class =>
        {
            let value = unwrap_list(*named(n).last()?);
            if !is_closure(value, source) {
                return None;
            }
            let bound = n
                .child_by_field_name("name")
                .or_else(|| n.child_by_field_name("left"))
                .or_else(|| n.child_by_field_name("pattern"))
                .or_else(|| {
                    named(n)
                        .into_iter()
                        .find(|c| c.kind() == "variable_declaration")
                        .and_then(|d| d.named_child(0))
                })?;
            unwrap_list(bound)
        }
        _ => return None,
    };
    (name.kind() == "identifier").then(|| node_text(name, source))
}
