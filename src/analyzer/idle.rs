//! Assertions that are written, and run or not, without the test failing:
//! a loop over a table nobody filled in, code handed to a thread nobody
//! waits for, soft assertions nobody collects, a `finally` that returns.
//!
//! Part of [`super::inert`], which reads the body once and asks here about
//! each node. Whatever is undecided keeps its credit: a table that anything
//! but a loop mentions may be filled, and a thread is taken for awaited as
//! soon as the test waits for something.

use super::inert::{Span, callee, is_block, is_closure, named, short, span, tail};
use super::node_text;
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

/// What waits for work a test started elsewhere.
const WAITS: &[&str] = &[
    "<-",
    "Wait(",
    "select ",
    "Sleep(",
    "Eventually",
    "range ",
    "synctest",
];

#[derive(Default)]
pub(super) struct Idle<'t> {
    tables: Tables<'t>,
    /// Never able to fail the test.
    dead: Vec<Span>,
    /// Go's `go func() { … }()`.
    goroutines: Vec<Span>,
    /// Work started on a thread or task: dead unless one of these words is
    /// in the body.
    started: Vec<(Span, &'static [&'static str])>,
    /// `Thread(target=run)`: the name it runs, and where that is said.
    targets: HashSet<usize>,
    /// Calls of a coroutine that nobody awaits.
    dropped: HashSet<usize>,
    /// AssertJ's `SoftAssertions`, by variable.
    soft: Vec<&'t str>,
    /// Statements, by the variable they start with.
    statements: Vec<(&'t str, Span)>,
}

impl<'t> Idle<'t> {
    /// Reads one node of the body. `statement` when its value is dropped.
    pub(super) fn read(
        &mut self,
        n: Node<'t>,
        statement: bool,
        source: &'t str,
        family: Family,
        helpers: &FileHelpers,
    ) {
        self.tables.read(n, source);
        if family == Family::Python && !helpers.coroutines.is_empty() {
            self.unawaited(n, statement, source, &helpers.coroutines);
        }
        let kind = n.kind();
        match kind {
            // `let _ = async { … };` is dropped before it runs.
            "let_declaration"
                if n.child_by_field_name("value")
                    .is_some_and(|v| v.kind() == "async_block")
                    && node_text(n, source)
                        .strip_prefix("let")
                        .and_then(|r| r.trim_start().strip_prefix('_'))
                        .is_some_and(|r| r.trim_start().starts_with('=')) =>
            {
                self.dead.push(span(n));
            }
            // `expect.assertions(0)` expects nothing.
            "call_expression" if short(n, source) == "expect.assertions(0)" => {
                self.dead.push(span(n));
            }
            "go_statement" => self.goroutines.push(span(n)),
            "try_statement"
            | "try_with_resources_statement"
            | "try_expression"
            | "begin"
            | "body_statement" => {
                if let Some(end) = returning_finally(n) {
                    self.dead.push((n.start_byte(), end));
                }
            }
            _ => {}
        }
        if matches!(family, Family::Java | Family::Kotlin) {
            if statement {
                let head = head(n, source);
                // A statement and the expression it is start together.
                if self
                    .statements
                    .last()
                    .is_none_or(|s| s.1.0 != n.start_byte())
                {
                    self.statements.push((head, span(n)));
                }
                if head == "StepVerifier"
                    && last_call(n, source).is_some_and(|l| !l.starts_with("verify"))
                {
                    self.dead.push(span(n));
                }
            }
            if let Some((name, value)) = binding(n, source) {
                let made = short(value, source);
                let made = made.strip_prefix("new ").unwrap_or(made).trim_start();
                if ["SoftAssertions(", "BDDSoftAssertions(", "SoftAssert("]
                    .iter()
                    .any(|c| made.starts_with(c))
                {
                    self.soft.push(name);
                }
            }
        }
        self.threads(n, statement, source, family);
    }

    /// Python: `self.check()` with `check` an `async def` only makes a
    /// coroutine, and `assert ready()` finds that there is one.
    fn unawaited(
        &mut self,
        n: Node<'t>,
        statement: bool,
        source: &str,
        coroutines: &BTreeSet<String>,
    ) {
        let call = match n.kind() {
            "call" if statement => n,
            "assert_statement" => match n.named_child(0).filter(|c| c.kind() == "call") {
                Some(c) => c,
                None => return,
            },
            _ => return,
        };
        let Some(f) = callee(call) else { return };
        let text = short(f, source);
        let name = text
            .strip_prefix("self.")
            .or_else(|| text.strip_prefix("cls."))
            .unwrap_or(text);
        if coroutines.contains(name) {
            self.dead.push(span(n));
            self.dropped.insert(f.start_byte());
        }
    }

    /// Whether the call named here never runs the function.
    pub(super) fn never_runs(&self, at: usize) -> bool {
        self.dropped.contains(&at)
    }

    fn threads(&mut self, n: Node<'t>, statement: bool, source: &'t str, family: Family) {
        // `new Thread(() -> …)` is an expression of its own.
        let made = (n.kind() == "object_creation_expression")
            .then(|| n.child_by_field_name("type"))
            .flatten();
        let Some(f) = made.or_else(|| callee(n)) else {
            return;
        };
        let text = tail(f, source);
        let last = text.rsplit(['.', ':']).next().unwrap_or(text);
        let receiver = match n.child_by_field_name("object") {
            Some(o) if n.kind() == "method_invocation" => tail(o, source),
            _ => text
                .strip_suffix(last)
                .unwrap_or("")
                .trim_end_matches(['.', ':']),
        };
        // Work that keeps what went wrong for the test to look at.
        let keeps = |c: Node<'_>| {
            let t = node_text(c, source);
            ["catch", "except", "rescue", "Catching"]
                .iter()
                .any(|w| t.contains(w))
        };
        let closures = |out: &mut Vec<Span>| {
            for a in closures_of(n, source) {
                if !keeps(a) {
                    out.push(span(a));
                }
            }
        };
        let mut found = Vec::new();
        let until: &'static [&'static str] = match (family, last) {
            (Family::Java, "Thread") if made.is_some() => {
                closures(&mut found);
                &["ncaughtExceptionHandler"]
            }
            (Family::Kotlin, "Thread" | "thread") => {
                closures(&mut found);
                &["ncaughtExceptionHandler"]
            }
            (Family::Kotlin, "launch" | "async") if receiver == "GlobalScope" => {
                closures(&mut found);
                &[".join", ".await", "joinAll"]
            }
            (Family::Java, "submit")
                if statement && {
                    let r = receiver.to_ascii_lowercase();
                    ["exec", "pool", "service"].iter().any(|w| r.contains(w))
                } =>
            {
                closures(&mut found);
                &[".get(", "join(", "invokeAll"]
            }
            (Family::Java, "runAsync" | "supplyAsync") if statement => {
                closures(&mut found);
                &[".get(", "join("]
            }
            (Family::Python, "Thread") if matches!(receiver, "" | "threading") => {
                for a in named_arguments(n) {
                    let (Some(k), Some(v)) = (
                        a.child_by_field_name("name"),
                        a.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    if node_text(k, source) != "target" {
                        continue;
                    }
                    if v.kind() == "identifier" {
                        self.targets.insert(v.start_byte());
                    } else if is_closure(v, source) {
                        found.push(span(v));
                    }
                }
                &["excepthook"]
            }
            (Family::Ruby, "new") if ruby_thread(n, source) => {
                found.extend(n.child_by_field_name("block").map(span));
                &["join", "value", "abort_on_exception"]
            }
            (Family::Rust, "spawn")
                if receiver.ends_with("thread")
                    || matches!(receiver, "tokio" | "tokio::task" | "task") =>
            {
                closures(&mut found);
                &["join", "recv", "wait"]
            }
            (Family::CSharp, "Run" | "StartNew")
                if statement && matches!(receiver, "Task" | "Task.Factory") =>
            {
                closures(&mut found);
                &["Wait"]
            }
            // FluentAssertions' `act.Should().ThrowAsync<E>()`, not awaited.
            (Family::CSharp, _)
                if statement
                    && last.split('<').next().is_some_and(|l| {
                        l.ends_with("Async") && (l.contains("Throw") || l.contains("Complete"))
                    })
                    && node_text(f, source).contains(".Should()") =>
            {
                found.push(span(n));
                &[]
            }
            // Testing Library's and Vitest's, whose promise nobody awaits.
            (Family::JavaScript, "waitFor")
                if statement && matches!(receiver, "" | "vi" | "jest") =>
            {
                let args = named_arguments(n);
                let promise = args.first().is_some_and(|a| is_closure(*a, source))
                    && args.len() <= 2
                    && args.get(1).is_none_or(|a| a.kind() == "object");
                if promise {
                    found.push(span(n));
                }
                &[]
            }
            _ => return,
        };
        self.started.extend(found.into_iter().map(|s| (s, until)));
    }

    /// Whether a function is only ever run by a thread, whose failures the
    /// test does not see.
    pub(super) fn only_threaded(&self, at: usize) -> bool {
        self.targets.contains(&at)
    }

    /// The spans in which no assertion can fail the test.
    pub(super) fn finish(
        self,
        body: Node<'_>,
        source: &str,
        leaves: &HashMap<&'t str, Vec<usize>>,
        file_tables: &BTreeSet<String>,
    ) -> Vec<Span> {
        let mut dead = self.dead;
        let text = node_text(body, source);
        dead.extend(
            self.started
                .into_iter()
                .filter(|(_, until)| !until.iter().any(|w| text.contains(w)))
                .map(|(s, _)| s),
        );
        if !self.goroutines.is_empty() {
            // Outside the goroutines, which send what the test waits for.
            let (mut from, mut waits) = (body.start_byte(), false);
            for (start, end) in self
                .goroutines
                .iter()
                .copied()
                .chain([(body.end_byte(), body.end_byte())])
            {
                let between = source.get(from..start).unwrap_or("");
                waits |= WAITS.iter().any(|w| between.contains(w));
                from = from.max(end);
            }
            if !waits {
                dead.extend(self.goroutines);
            }
        }
        if !self.soft.is_empty() && !text.contains("assertAll") {
            for name in &self.soft {
                let own: Vec<Span> = self
                    .statements
                    .iter()
                    .filter(|(head, _)| head == name)
                    .map(|(_, s)| *s)
                    .collect();
                // Handed to anything else, it may be collected there.
                let uses = leaves.get(name).map_or(0, Vec::len);
                if uses == own.len() + 1 {
                    dead.extend(own);
                }
            }
        }
        self.tables.finish(leaves, file_tables, &mut dead);
        dead
    }
}

/// Tables with nothing in them, and the loops over them.
#[derive(Default)]
struct Tables<'t> {
    /// Names bound to an empty literal.
    empty: HashSet<&'t str>,
    /// Loops by the name they go over, and what they run.
    loops: Vec<(&'t str, Span)>,
    /// Loops over an empty literal.
    literal: Vec<Span>,
}

impl<'t> Tables<'t> {
    fn read(&mut self, n: Node<'t>, source: &'t str) {
        if let Some((name, value)) = binding(n, source)
            && is_empty_table(value, source)
        {
            self.empty.insert(name);
        } else if n.kind() == "var_spec"
            && n.child_by_field_name("value").is_none()
            && let (Some(name), Some(ty)) =
                (n.child_by_field_name("name"), n.child_by_field_name("type"))
            && matches!(ty.kind(), "slice_type" | "map_type")
        {
            // Go's `var tests []struct{…}`.
            self.empty.insert(node_text(name, source));
        }
        let Some((over, runs)) = loop_over(n, source) else {
            return;
        };
        if is_empty_table(over, source) {
            self.literal.push(runs);
        } else if let Some(name) = table_name(over, source) {
            self.loops.push((name, runs));
        }
    }

    fn finish(
        self,
        leaves: &HashMap<&'t str, Vec<usize>>,
        file_tables: &BTreeSet<String>,
        dead: &mut Vec<Span>,
    ) {
        dead.extend(self.literal);
        let mut looped: HashMap<&str, usize> = HashMap::new();
        for (name, _) in &self.loops {
            *looped.entry(name).or_default() += 1;
        }
        for (name, runs) in &self.loops {
            let uses = leaves.get(name).map_or(0, Vec::len);
            // Its declaration is the one other place that names it.
            if (self.empty.contains(name) && uses == looped[name] + 1)
                || file_tables.contains(*name)
            {
                dead.push(*runs);
            }
        }
    }
}

/// The names a file binds to an empty table outside any function, and uses
/// only to loop over: nothing in the file fills them.
pub(crate) fn empty_tables(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut empty: BTreeSet<&str> = BTreeSet::new();
    preorder(root, |n, _| {
        if super::inert::is_function(n.kind()) || is_closure(n, source) {
            return Visit::Skip;
        }
        if let Some((name, value)) = binding(n, source)
            && is_empty_table(value, source)
        {
            empty.insert(name);
        } else if n.kind() == "var_spec"
            && n.child_by_field_name("value").is_none()
            && let (Some(name), Some(ty)) =
                (n.child_by_field_name("name"), n.child_by_field_name("type"))
            && matches!(ty.kind(), "slice_type" | "map_type")
        {
            empty.insert(node_text(name, source));
        }
        Visit::Descend
    });
    if empty.is_empty() {
        return BTreeSet::new();
    }
    let mut uses: HashMap<&str, usize> = HashMap::new();
    preorder(root, |n, _| {
        if n.child_count() == 0 {
            if n.is_named()
                && let Some(name) = empty.get(node_text(n, source))
            {
                *uses.entry(name).or_default() += 1;
            }
            return Visit::Skip;
        }
        // Each loop, and each table of parameters, is a use that fills
        // nothing.
        let mut reads = Vec::new();
        reads.extend(loop_over(n, source).map(|(over, _)| over));
        if callee(n).is_some_and(|f| {
            let t = tail(f, source);
            t.ends_with(".each") || t.ends_with("parametrize")
        }) {
            reads.extend(named_arguments(n));
        }
        for r in reads {
            if let Some(name) = table_name(r, source).filter(|t| empty.contains(t)) {
                *uses.entry(name).or_default() -= 1;
            }
        }
        Visit::Descend
    });
    empty
        .into_iter()
        .filter(|name| uses.get(name) == Some(&1))
        .map(str::to_string)
        .collect()
}

/// Whether `n` is a table with nothing in it, or names one of `tables`.
pub(crate) fn holds_nothing(n: Node<'_>, source: &str, tables: &BTreeSet<String>) -> bool {
    is_empty_table(n, source) || (n.child_count() == 0 && tables.contains(node_text(n, source)))
}

/// The first named child that is no comment.
fn first_named(n: Node<'_>) -> Option<Node<'_>> {
    named(n).first().copied()
}

/// A list, map or set written with nothing in it.
fn is_empty_table(n: Node<'_>, source: &str) -> bool {
    let mut n = n;
    // A loop: source nests parentheses as deep as it likes.
    while matches!(
        n.kind(),
        "as_expression"
            | "satisfies_expression"
            | "parenthesized_expression"
            | "reference_expression"
            | "expression_list"
            | "equals_value_clause"
    ) {
        let Some(inner) = first_named(n) else {
            return false;
        };
        n = inner;
    }
    match n.kind() {
        // Comments do not count: `[ // TODO`.
        "list"
        | "tuple"
        | "dictionary"
        | "array"
        | "object"
        | "hash"
        | "array_expression"
        | "array_initializer"
        | "collection_literal"
        | "collection_expression" => named(n).is_empty(),
        "composite_literal" => {
            let table = n
                .child_by_field_name("type")
                .is_some_and(|t| matches!(t.kind(), "slice_type" | "map_type" | "array_type"));
            table
                && n.child_by_field_name("body")
                    .is_some_and(|b| named(b).is_empty())
        }
        "call"
        | "call_expression"
        | "invocation_expression"
        | "method_invocation"
        | "macro_invocation"
        | "new_expression"
        | "object_creation_expression"
        | "array_creation_expression" => {
            let mut depth = 0usize;
            let said: String = short(n, source)
                .chars()
                .filter(|c| {
                    match c {
                        '<' => depth += 1,
                        '>' => {
                            depth = depth.saturating_sub(1);
                            return false;
                        }
                        _ => {}
                    }
                    depth == 0 && !c.is_whitespace()
                })
                .collect();
            matches!(
                said.trim_start_matches("java.util."),
                "vec![]"
                    | "Vec::new()"
                    | "Vec::::new()"
                    | "HashMap::new()"
                    | "List.of()"
                    | "Set.of()"
                    | "Map.of()"
                    | "Stream.of()"
                    | "Arrays.asList()"
                    | "Collections.emptyList()"
                    | "Collections.emptyMap()"
                    | "newArrayList()"
                    | "newLinkedList()"
                    | "newHashMap()"
                    | "newList()"
                    | "newDictionary()"
                    | "newList{}"
                    | "newList(){}"
                    | "newMap()"
                    | "newSet()"
                    | "Array.Empty()"
                    | "emptyList()"
                    | "emptyMap()"
                    | "emptyArray()"
                    | "listOf()"
                    | "arrayOf()"
                    | "mapOf()"
                    | "mutableListOf()"
                    | "list()"
                    | "tuple()"
                    | "dict()"
                    | "set()"
            ) || (said.starts_with("new") && (said.ends_with("[0]") || said.ends_with("[]{}")))
        }
        _ => false,
    }
}

/// A variable and what it is first given.
fn binding<'t>(n: Node<'t>, source: &'t str) -> Option<(&'t str, Node<'t>)> {
    if !matches!(
        n.kind(),
        "variable_declarator"
            | "assignment"
            | "let_declaration"
            | "short_var_declaration"
            | "var_spec"
            | "property_declaration"
            | "static_item"
            | "const_item"
            | "const_spec"
    ) {
        return None;
    }
    let parts = named(n);
    let one = |v: Node<'t>| {
        if v.kind() == "expression_list" && v.named_child_count() == 1 {
            v.named_child(0).unwrap_or(v)
        } else {
            v
        }
    };
    let value = one(*parts.last()?);
    let bound = n
        .child_by_field_name("name")
        .or_else(|| n.child_by_field_name("left"))
        .or_else(|| n.child_by_field_name("pattern"))
        .or_else(|| {
            parts
                .iter()
                .find(|c| c.kind() == "variable_declaration")
                .and_then(|d| d.named_child(0))
        })
        .map(one)?;
    (bound.child_count() == 0 && bound.id() != value.id())
        .then(|| (node_text(bound, source), value))
}

/// What a loop goes over, and the code it runs for each.
fn loop_over<'t>(n: Node<'t>, source: &str) -> Option<(Node<'t>, Span)> {
    match n.kind() {
        "for_statement"
        | "for_in_statement"
        | "for_expression"
        | "enhanced_for_statement"
        | "foreach_statement"
        | "for_each_statement"
        | "for" => {
            let parts = named(n);
            let body = n
                .child_by_field_name("body")
                .or_else(|| parts.last().copied())?;
            let over = n
                .child_by_field_name("right")
                .or_else(|| n.child_by_field_name("value"))
                .or_else(|| {
                    parts
                        .iter()
                        .find(|c| c.kind() == "range_clause")
                        .and_then(|c| c.child_by_field_name("right"))
                })
                .or_else(|| {
                    // Kotlin names no part: the variable, what it goes
                    // over, the body.
                    (parts.len() == 3 && parts[0].kind().contains("variable")).then(|| parts[1])
                })?;
            // Ruby's `in cases`.
            let over = if over.kind() == "in" {
                over.named_child(0)?
            } else {
                over
            };
            (over.id() != body.id()).then(|| (over, span(body)))
        }
        _ => {
            let f = callee(n)?;
            let text = tail(f, source);
            if !matches!(
                text.rsplit(['.', ':']).next().unwrap_or(text),
                "forEach"
                    | "ForEach"
                    | "for_each"
                    | "each"
                    | "each_with_index"
                    | "each_pair"
                    | "forEachIndexed"
            ) {
                return None;
            }
            let over = n
                .child_by_field_name("receiver")
                .or_else(|| n.child_by_field_name("object"))
                .or_else(|| f.named_child(0))?;
            (over.end_byte() < n.end_byte()).then(|| (over, (over.end_byte(), n.end_byte())))
        }
    }
}

/// The one name an expression reads a table from: `cases`, `enumerate(cases)`,
/// `cases.iter()`, `Object.entries(cases)`.
fn table_name<'t>(n: Node<'t>, source: &'t str) -> Option<&'t str> {
    const VIEWS: &[&str] = &[
        "enumerate",
        "iter",
        "into_iter",
        "entries",
        "items",
        "values",
        "keys",
        "Object",
        "reversed",
        "sorted",
        "withIndex",
        "stream",
        "asSequence",
        "copied",
        "cloned",
    ];
    let mut names = short(n, source)
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty() && !VIEWS.contains(w));
    let name = names.next()?;
    (names.next().is_none() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

/// The end of what a `finally` that returns silences.
fn returning_finally(n: Node<'_>) -> Option<usize> {
    let last = named(n)
        .into_iter()
        .find(|c| matches!(c.kind(), "finally_clause" | "finally_block" | "ensure"))?;
    let returns = |k: Node<'_>| {
        matches!(k.kind(), "return_statement" | "return")
            || (k.kind() == "jump_expression"
                && k.child(0).is_some_and(|c| c.kind().starts_with("return")))
            || (k.kind() == "return_expression")
    };
    let mut at = named(last);
    for _ in 0..3 {
        if at.iter().any(|k| returns(*k)) {
            return Some(last.start_byte());
        }
        at = at
            .into_iter()
            .filter(|k| is_block(k.kind()) || k.kind() == "statements")
            .flat_map(named)
            .collect();
    }
    None
}

fn named_arguments<'t>(call: Node<'t>) -> Vec<Node<'t>> {
    call.child_by_field_name("arguments")
        .or_else(|| {
            named(call)
                .into_iter()
                .find(|c| matches!(c.kind(), "argument_list" | "arguments" | "value_arguments"))
        })
        .map(named)
        .unwrap_or_default()
}

/// The closures given to a call, in or after its parentheses.
fn closures_of<'t>(call: Node<'t>, source: &str) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut at = named(call);
    for _ in 0..4 {
        let mut next = Vec::new();
        for c in at {
            if is_closure(c, source) || c.kind() == "async_block" {
                out.push(c);
            } else if matches!(
                c.kind(),
                "argument_list"
                    | "arguments"
                    | "value_arguments"
                    | "value_argument"
                    | "argument"
                    | "call_suffix"
                    | "annotated_lambda"
            ) {
                next.extend(named(c));
            }
        }
        at = next;
    }
    out
}

fn ruby_thread(n: Node<'_>, source: &str) -> bool {
    n.child_by_field_name("receiver")
        .is_some_and(|r| node_text(r, source) == "Thread")
}

/// The first name of a statement: `softly` in `softly.assertThat(x)…`.
fn head<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    let text = node_text(n, source);
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// The name of the last call of a chain.
fn last_call<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let mut n = n;
    if n.kind() == "expression_statement" {
        n = n.named_child(0)?;
    }
    let text = tail(callee(n)?, source);
    Some(text.rsplit('.').next().unwrap_or(text))
}
