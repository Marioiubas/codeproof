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
use crate::dataflow::helpers::{FileHelpers, js_dealias};
use crate::dataflow::py_names::canonical;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

/// What waits for work a test started elsewhere, in lower case.
const WAITS: &[&str] = &[
    "<-",
    "wait",
    "select ",
    "sleep(",
    "eventually",
    "synctest",
    // What a test stops may first wait for the work, and a pipe's reader
    // waits for its writer.
    "stop(",
    "shutdown(",
    "pipe(",
];

/// Playwright's assertions that wait, and so return a promise.
const WEB_FIRST: &[&str] = &[
    "toBeAttached",
    "toBeChecked",
    "toBeDisabled",
    "toBeEditable",
    "toBeEmpty",
    "toBeEnabled",
    "toBeFocused",
    "toBeHidden",
    "toBeInViewport",
    "toBeVisible",
    "toContainText",
    "toHaveAttribute",
    "toHaveClass",
    "toHaveCount",
    "toHaveCSS",
    "toHaveId",
    "toHaveText",
    "toHaveTitle",
    "toHaveURL",
    "toHaveValue",
    "toHaveValues",
    "toBeOK",
    "toContainClass",
    "toHaveAccessibleDescription",
    "toHaveAccessibleErrorMessage",
    "toHaveAccessibleName",
    "toHaveJSProperty",
    "toHaveRole",
    "toHaveScreenshot",
    "toMatchAriaSnapshot",
    "toPass",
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
    /// `Thread(target=run)`: where the name it runs is said, and the words
    /// that make its failures seen.
    targets: HashMap<usize, &'static [&'static str]>,
    /// Go's `go check()`.
    named_goroutines: Vec<usize>,
    /// Whether the file imports a library, asked once.
    imports: HashMap<&'static str, bool>,
    /// Calls of a coroutine that nobody awaits.
    dropped: HashSet<usize>,
    /// AssertJ's `SoftAssertions`, by variable.
    soft: Vec<&'t str>,
    /// What a variable that is never looked at would have said, by the
    /// variable: C#'s `var ex = Record.Exception(…)`, `var t = Task.Run(…)`.
    unread: Vec<(&'t str, Span)>,
    /// Rust: the handles of threads and tasks, and what each runs.
    handles: Vec<(&'t str, Span)>,
    /// How often a handle is waited for and its result dropped.
    ignored: HashMap<&'t str, usize>,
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
        if matches!(family, Family::Python | Family::Rust) && !helpers.coroutines.is_empty() {
            self.unawaited(n, statement, source, &helpers.coroutines);
        }
        let playwright = match family {
            _ if !statement => None,
            Family::Python => Some(("playwright.async_api", ".to_")),
            Family::JavaScript => Some(("@playwright/test", ".to")),
            _ => None,
        };
        if let Some((library, matcher)) = playwright
            && let Some(f) = callee(n)
        {
            // By the library's own name, whatever the file calls it.
            let text = node_text(f, source);
            let (named, known) = if family == Family::Python {
                let named = canonical(&helpers.py_names, text, f.start_byte());
                match named.strip_prefix("playwright.async_api.") {
                    Some(rest) => (rest.to_string().into(), true),
                    None => (named, false),
                }
            } else {
                (js_dealias(&helpers.js_names.aliases, text), false)
            };
            if named.starts_with("expect") {
                let last = tail(f, source).rsplit('.').next().unwrap_or("");
                let waits = family == Family::Python && named.contains(matcher)
                    || WEB_FIRST.contains(&last)
                    || named.starts_with("expect.poll(");
                if waits && (known || self.imports(library, source)) {
                    self.dead.push(span(n));
                }
            }
        }
        // `_ = act.Should().ThrowAsync<E>();`, `void waitFor(…);`.
        let discarded = match n.kind() {
            "assignment_expression" if family == Family::CSharp => n
                .child_by_field_name("left")
                .filter(|l| node_text(*l, source) == "_")
                .and_then(|_| n.child_by_field_name("right")),
            "unary_expression" if node_text(n, source).starts_with("void ") => {
                n.child_by_field_name("argument")
            }
            _ => None,
        };
        if let Some(value) = discarded {
            self.threads(value, true, source, family);
        }
        let kind = n.kind();
        match kind {
            // `let _ = async { … };` is dropped before it runs.
            "let_declaration"
                if n.child_by_field_name("value")
                    .is_some_and(|v| v.kind() == "async_block")
                    && drops_value(n, source) =>
            {
                self.dead.push(span(n));
            }
            // `expect.assertions(0)` expects nothing.
            "call_expression" if short(n, source) == "expect.assertions(0)" => {
                self.dead.push(span(n));
            }
            "go_statement" => {
                self.goroutines.push(span(n));
                self.named_goroutines.extend(
                    n.named_child(0)
                        .and_then(callee)
                        .filter(|f| f.kind() == "identifier")
                        .map(|f| f.start_byte()),
                );
            }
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
                if head == "StepVerifier" && !node_text(n, source).contains(".verify") {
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
        match family {
            Family::Rust => self.ignored_result(n, statement, source),
            Family::CSharp => self.unread_result(n, statement || discarded.is_some(), source),
            _ => {}
        }
        self.threads(n, statement, source, family);
    }

    /// `let _ = handle.join();`, `handle.await.ok();`: the panic of a failed
    /// assertion is in the result nobody looks at.
    fn ignored_result(&mut self, n: Node<'t>, statement: bool, source: &'t str) {
        let spawns = |v: Node<'_>| {
            v.kind() == "call_expression"
                && callee(v).is_some_and(|f| {
                    matches!(
                        short(f, source),
                        "thread::spawn"
                            | "std::thread::spawn"
                            | "tokio::spawn"
                            | "tokio::task::spawn"
                            | "task::spawn"
                            | "spawn"
                            | "tokio::task::spawn_blocking"
                            | "task::spawn_blocking"
                    )
                })
        };
        let dropped = match n.kind() {
            "let_declaration" => {
                if let Some((name, value)) = binding(n, source)
                    && spawns(value)
                {
                    self.handles.push((name, span(value)));
                }
                drops_value(n, source)
                    .then(|| n.child_by_field_name("value"))
                    .flatten()
            }
            "assignment_expression" => n
                .child_by_field_name("left")
                .filter(|l| node_text(*l, source) == "_")
                .and_then(|_| n.child_by_field_name("right")),
            _ => statement.then_some(n),
        };
        let Some(mut value) = dropped else { return };
        // Down to the handle, through what only turns the result over.
        let mut waited = false;
        for _ in 0..8 {
            value = match value.kind() {
                "await_expression" => {
                    waited = true;
                    match value.named_child(0) {
                        Some(v) => v,
                        None => return,
                    }
                }
                "call_expression" if !spawns(value) => {
                    let Some(f) = callee(value).filter(|f| f.kind() == "field_expression") else {
                        return;
                    };
                    let (Some(on), Some(method)) = (
                        f.child_by_field_name("value"),
                        f.child_by_field_name("field"),
                    ) else {
                        return;
                    };
                    match node_text(method, source) {
                        "join" => waited = true,
                        "ok" | "err" | "is_ok" | "is_err" | "unwrap_or" | "unwrap_or_default" => {}
                        _ => return,
                    }
                    on
                }
                _ => break,
            };
        }
        if waited && spawns(value) {
            self.dead.push(span(value));
        } else if waited && value.kind() == "identifier" {
            *self.ignored.entry(node_text(value, source)).or_default() += 1;
        }
    }

    /// C#: an exception recorded, or a task started, that the test never
    /// looks at again.
    fn unread_result(&mut self, n: Node<'t>, dropped: bool, source: &'t str) {
        let of = |v: Node<'_>| callee(v).map_or("", |f| short(f, source));
        let records = |v| matches!(of(v), "Record.Exception" | "Record.ExceptionAsync");
        if dropped {
            let call = match n.kind() {
                "assignment_expression" => n.child_by_field_name("right"),
                _ => Some(n),
            };
            let call = call.map(|c| match c.kind() {
                "await_expression" => c.named_child(0).unwrap_or(c),
                _ => c,
            });
            self.dead.extend(call.filter(|c| records(*c)).map(span));
        }
        if let Some((name, value)) = binding(n, source) {
            let value = match value.kind() {
                "await_expression" => value.named_child(0).unwrap_or(value),
                _ => value,
            };
            if records(value) || matches!(of(value), "Task.Run" | "Task.Factory.StartNew") {
                self.unread.push((name, span(value)));
            }
        }
    }

    fn imports(&mut self, library: &'static str, source: &str) -> bool {
        *self
            .imports
            .entry(library)
            .or_insert_with(|| source.contains(library))
    }

    /// Python: `self.check()` with `check` an `async def` only makes a
    /// coroutine, and `assert ready()` finds that there is one. Rust: the
    /// same of `check();` and `let _ = check();`.
    fn unawaited(
        &mut self,
        n: Node<'t>,
        statement: bool,
        source: &str,
        coroutines: &BTreeSet<String>,
    ) {
        let call = match n.kind() {
            "call" if statement => n,
            "call_expression" if statement => n,
            "let_declaration" if drops_value(n, source) => match n.child_by_field_name("value") {
                Some(v) => v,
                None => return,
            },
            "assert_statement" => match n.named_child(0).filter(|c| c.kind() == "call") {
                Some(c) => c,
                None => return,
            },
            _ => return,
        };
        let Some(f) = callee(call) else { return };
        // `self.assertTrue(ready())`.
        let given = matches!(short(f, source), "self.assertTrue" | "self.assertIsNotNone")
            .then(|| named_arguments(call).first().copied())
            .flatten()
            .and_then(callee);
        let f = given.unwrap_or(f);
        let text = short(f, source);
        let name = text
            .strip_prefix("self.")
            .or_else(|| text.strip_prefix("cls."))
            .unwrap_or(text);
        // `@patch("app.ready", return_value=True)` puts something else there.
        let patched = || {
            ['"', '\'']
                .iter()
                .any(|q| source.contains(&format!(".{name}{q}")))
        };
        // Python's methods are kept apart from its functions.
        let known = if call.kind() == "call" && name.len() < text.len() {
            coroutines.contains(&format!("self.{name}"))
        } else {
            coroutines.contains(name)
        };
        if known && !patched() {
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
            (Family::Java | Family::Kotlin, "startVirtualThread") => {
                closures(&mut found);
                &["ncaughtExceptionHandler"]
            }
            (Family::Java, "start") if node_text(n, source).starts_with("Thread.of") => {
                closures(&mut found);
                &["ncaughtExceptionHandler"]
            }
            (Family::Kotlin, "launch" | "async")
                if receiver == "GlobalScope" || receiver.starts_with("CoroutineScope(") =>
            {
                closures(&mut found);
                &[".join", ".await", "joinAll"]
            }
            (Family::Java, "submit" | "execute")
                if statement && {
                    let r = receiver.to_ascii_lowercase();
                    ["exec", "pool", "service", "thread"]
                        .iter()
                        .any(|w| r.contains(w))
                } =>
            {
                closures(&mut found);
                &[".get(", "join(", "invokeAll", "ncaughtExceptionHandler"]
            }
            (Family::Java, "runAsync" | "supplyAsync") if statement => {
                closures(&mut found);
                &[".get(", "join("]
            }
            (Family::Python, "create_task" | "ensure_future" | "submit") if statement => {
                let first = named_arguments(n).first().copied();
                // `create_task(check())`, `pool.submit(check)`.
                let runs = first.map(|a| callee(a).unwrap_or(a));
                if let Some(name) = runs.filter(|r| r.kind() == "identifier") {
                    self.targets.insert(name.start_byte(), &[]);
                }
                &[]
            }
            (Family::Python, "Thread" | "Process")
                if matches!(receiver, "" | "threading" | "multiprocessing" | "mp") =>
            {
                const SEEN: &[&str] = &["excepthook", "ThreadExceptionWarning", "exitcode"];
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
                        self.targets.insert(v.start_byte(), SEEN);
                    } else if is_closure(v, source) {
                        found.push(span(v));
                    }
                }
                SEEN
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
                // Its handle dropped, nothing can await it.
                if statement {
                    &["join", "recv", "rx", ".wait(", "notified", "closed("]
                } else {
                    &["join", "recv", "wait"]
                }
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
                    && !matches!(last, "Wait" | "GetResult")
                    && !node_text(f, source).contains("await ")
                    && node_text(f, source)
                        .split_once(".Should()")
                        .is_some_and(|(_, said)| {
                            ["ThrowAsync", "ExactlyAsync", "WithinAsync"]
                                .iter()
                                .any(|w| said.contains(w))
                        }) =>
            {
                found.push(span(n));
                &[]
            }
            // Testing Library's and Vitest's, whose promise nobody awaits.
            (Family::JavaScript, "waitFor")
                if statement && matches!(receiver, "" | "vi" | "rtl" | "RTL") =>
            {
                // A project's own `waitFor` may just call what it is given.
                if receiver.is_empty() && own_wait_for(source) {
                    return;
                }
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

    /// Forgets the threads whose failures the test sees. To be called once
    /// the body is read.
    pub(super) fn settle(&mut self, body: Node<'_>, source: &str) {
        if !self.targets.is_empty() {
            // With the decorators: `@pytest.mark.filterwarnings("error::…")`.
            let whole = body
                .parent()
                .map(|f| {
                    f.parent()
                        .filter(|d| d.kind() == "decorated_definition")
                        .unwrap_or(f)
                })
                .unwrap_or(body);
            let text = node_text(whole, source);
            self.targets
                .retain(|_, until| !until.iter().any(|w| text.contains(w)));
        }
        if !self.goroutines.is_empty() && self.waits(body, source) {
            self.goroutines.clear();
            self.named_goroutines.clear();
        }
    }

    /// Whether the test waits for anything outside its goroutines, which
    /// send what it waits for.
    fn waits(&self, body: Node<'_>, source: &str) -> bool {
        let text = node_text(body, source);
        // A channel or `WaitGroup` handed to a function, which may wait.
        let channels: Vec<&str> = ["make(chan", "sync.WaitGroup"]
            .iter()
            .flat_map(|w| text.match_indices(w))
            .take(16)
            .filter_map(|(i, _)| {
                let line = text[..i].rsplit('\n').next()?.trim();
                let line = line.strip_prefix("var ").unwrap_or(line);
                let name = line.split([' ', ',', ':', '=']).next()?;
                (!name.is_empty()).then_some(name)
            })
            .collect();
        let handed = |between: &str| {
            channels.iter().any(|c| {
                ["(", "(&", ", ", ", &"].iter().any(|open| {
                    [")", ","]
                        .iter()
                        .any(|close| between.contains(&format!("{open}{c}{close}")))
                })
            })
        };
        let mut from = body.start_byte();
        let ends = [(body.end_byte(), body.end_byte())];
        for (i, (start, end)) in self.goroutines.iter().copied().chain(ends).enumerate() {
            let between = source.get(from..start).unwrap_or("");
            let lower = between.to_ascii_lowercase().replace("waitgroup", "");
            if WAITS.iter().any(|w| lower.contains(w))
                || handed(between)
                // Over a channel; before the first, over a table.
                || (i > 0 && lower.contains("range "))
            {
                return true;
            }
            from = from.max(end);
        }
        false
    }

    /// Whether a function is only ever run by a thread, whose failures the
    /// test does not see.
    pub(super) fn only_threaded(&self, at: usize) -> bool {
        self.targets.contains_key(&at) || self.named_goroutines.contains(&at)
    }

    /// The spans in which no assertion can fail the test.
    pub(super) fn finish(
        self,
        body: Node<'_>,
        source: &str,
        leaves: &HashMap<&'t str, Vec<usize>>,
        helpers: &FileHelpers,
    ) -> Vec<Span> {
        let mut dead = self.dead;
        let uses = |name: &str| leaves.get(name).map_or(0, Vec::len);
        // Named where it is bound, and nowhere else.
        dead.extend(
            self.unread
                .iter()
                .filter(|(name, _)| uses(name) == 1)
                .map(|(_, s)| *s),
        );
        dead.extend(
            self.handles
                .iter()
                .filter(|(name, _)| {
                    self.ignored
                        .get(name)
                        .is_some_and(|waits| uses(name) == waits + 1)
                })
                .map(|(_, s)| *s),
        );
        let text = node_text(body, source);
        // Asked once for each kind of thread, not for each thread.
        let mut seen: HashMap<*const &'static str, bool> = HashMap::new();
        for (s, until) in self.started {
            if !*seen
                .entry(until.as_ptr())
                .or_insert_with(|| until.iter().any(|w| text.contains(w)))
            {
                dead.push(s);
            }
        }
        dead.extend(self.goroutines);
        // Not in a comment.
        let collected = || {
            text.lines()
                .filter_map(|l| l.split("//").next())
                .any(|l| l.contains("assertAll") || l.contains("rrorsCollected"))
        };
        if !self.soft.is_empty() && !collected() {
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
        self.tables.finish(leaves, helpers, &mut dead);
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
        helpers: &FileHelpers,
        dead: &mut Vec<Span>,
    ) {
        dead.extend(self.literal);
        let mut looped: HashMap<&str, usize> = HashMap::new();
        for (name, _) in &self.loops {
            *looped.entry(name).or_default() += 1;
        }
        for (name, runs) in &self.loops {
            // One in the loop itself, `tests[i]`, fills nothing.
            let uses = leaves.get(name).map_or(0, |at| {
                at.iter().filter(|p| **p < runs.0 || **p >= runs.1).count()
            });
            // Its declaration is the one other place that names it.
            if (self.empty.contains(name) && uses == looped[name] + 1)
                || helpers.is_empty_table(name)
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
            && !filled_elsewhere(n, value, source)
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
    // Signed: a loop may stand before the declaration.
    let mut uses: HashMap<&str, isize> = HashMap::new();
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

/// Whether the file's first word on `waitFor` is that it is the project's:
/// a function of its own, or an import by a relative path.
fn own_wait_for(source: &str) -> bool {
    let Some((before, after)) = source.split_once("waitFor") else {
        return false;
    };
    let line = before.rsplit('\n').next().unwrap_or("");
    let rest = after.split([';', '(']).next().unwrap_or("");
    line.trim_end().ends_with("function")
        || rest.trim_start().starts_with('=')
        || rest.split_once("from").is_some_and(|(_, m)| {
            m.trim_start()
                .trim_start_matches(['"', '\''])
                .starts_with('.')
        })
}

/// `let _ = …;`
fn drops_value(n: Node<'_>, source: &str) -> bool {
    n.child_by_field_name("pattern")
        .is_some_and(|p| node_text(p, source) == "_")
        || short(n, source)
            .strip_prefix("let")
            .and_then(|r| r.trim_start().strip_prefix('_'))
            .is_some_and(|r| r.trim_start().starts_with('='))
}

/// Whether a table that can grow is in reach of another file: a field that a
/// subclass fills, an exported list.
fn filled_elsewhere(n: Node<'_>, value: Node<'_>, source: &str) -> bool {
    let mut decl = n;
    for _ in 0..2 {
        match decl.parent() {
            Some(p) if p.kind().ends_with("_declaration") || p.kind() == "export_statement" => {
                decl = p;
            }
            _ => break,
        }
    }
    let said = source
        .get(decl.start_byte()..value.start_byte())
        .unwrap_or("");
    match decl.kind() {
        "export_statement" => true,
        "field_declaration" | "property_declaration" => {
            let made = node_text(value, source);
            !said.contains("private") && (made.starts_with("new") || made.starts_with("mutable"))
        }
        _ => false,
    }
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
            let said = said.replacen("newjava.util.", "new", 1);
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
                    | "newArray()"
                    | "[].freeze"
                    | "{}.freeze"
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
            ) || (said.starts_with("make([]") && said.ends_with(",0)"))
                || (said.starts_with("make(map[") && !said.contains(','))
                || (said.starts_with("new") && (said.ends_with("[0]") || said.ends_with("[]{}")))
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
