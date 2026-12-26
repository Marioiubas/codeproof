//! Assertions that are written, and run or not, without the test failing:
//! a loop over a table nobody filled in, code handed to a thread nobody
//! waits for, soft assertions nobody collects, a `finally` that returns.
//!
//! Part of [`super::inert`], which reads the body once and asks here about
//! each node. Whatever is undecided keeps its credit: a table that anything
//! but a loop mentions may be filled, and a thread is taken for awaited as
//! soon as the test waits for something. In Rust a thread or a task fails the
//! test through its handle alone: one that nothing awaits or joins, or whose
//! result nobody reads, checks nothing, whatever else the test awaits. Where
//! the test goes on to use something that the task has too ([`Peers`]), it may
//! wait for the task by that, and nothing is said.

use super::inert::{Span, callee, is, is_block, is_closure, named, said, short, span, tail};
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
pub(crate) const WEB_FIRST: &[&str] = &[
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
    handles: Handles<'t>,
    /// C#: FluentAssertions' scopes that nothing disposes, by variable, and
    /// the assertions, whose failures such a scope keeps to itself.
    scopes: Vec<(&'t str, usize)>,
    fluent: Vec<Span>,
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
            "call_expression" if is(n, source, "expect.assertions(0)") => {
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
                let made = short(value, source).unwrap_or("");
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
            Family::Rust => self.handles.read(n, statement, source, &mut self.dead),
            Family::CSharp => {
                let dropped = statement || discarded.is_some();
                self.unread_result(n, dropped, source);
                self.scoped(n, statement, source);
                // xUnit's gives what went wrong to who awaits it; NUnit
                // records it.
                if dropped
                    && !helpers.records_failures
                    && callee(discarded.unwrap_or(n))
                        .is_some_and(|f| is(f, source, "Assert.MultipleAsync"))
                {
                    self.dead.push(span(n));
                }
            }
            _ => {}
        }
        self.threads(n, statement, source, family);
    }

    /// C#: an exception recorded, or a task started, that the test never
    /// looks at again.
    fn unread_result(&mut self, n: Node<'t>, dropped: bool, source: &'t str) {
        let of = |v: Node<'_>| callee(v).and_then(|f| short(f, source)).unwrap_or("");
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

    /// C#: `var scope = new AssertionScope();`, without `using`.
    fn scoped(&mut self, n: Node<'t>, statement: bool, source: &'t str) {
        if statement
            && n.kind() == "invocation_expression"
            && callee(n).is_some_and(|f| tail(f, source).contains(".Should()."))
        {
            self.fluent.push(span(n));
        } else if n.kind() == "local_declaration_statement" {
            let text = said(n, source).unwrap_or_default();
            // `new FluentAssertions.Execution.AssertionScope()`
            let made = |(at, _): (usize, &str)| {
                let path = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | ':');
                let own = text[..at].ends_with([' ', '.', ':']);
                own && text[..at].trim_end_matches(path).ends_with("new ")
            };
            if text.match_indices("AssertionScope(").any(made)
                && !text.trim_start_matches("await ").starts_with("using")
            {
                let made = named(n)
                    .into_iter()
                    .flat_map(named)
                    .find_map(|d| binding(d, source));
                self.scopes
                    .extend(made.map(|(name, _)| (name, n.end_byte())));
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
        let given = matches!(
            short(f, source),
            Some("self.assertTrue" | "self.assertIsNotNone")
        )
        .then(|| named_arguments(call).first().copied())
        .flatten()
        .and_then(callee);
        let f = given.unwrap_or(f);
        let Some(text) = short(f, source) else {
            return;
        };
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
            (Family::CSharp, "Run" | "StartNew")
                if statement && matches!(receiver, "Task" | "Task.Factory") =>
            {
                closures(&mut found);
                &["Wait"]
            }
            // A query that nobody reads runs nothing.
            (Family::CSharp, "Select" | "Where" | "SelectMany") if statement => {
                closures(&mut found);
                &[]
            }
            (Family::Java, "map" | "filter" | "peek" | "flatMap")
                if statement && receiver.ends_with("stream()") =>
            {
                closures(&mut found);
                &[]
            }
            (Family::Rust, "map" | "filter" | "inspect")
                if statement
                    && ["iter()", "iter_mut()", "into_iter()"]
                        .iter()
                        .any(|i| receiver.ends_with(i)) =>
            {
                closures(&mut found);
                &[]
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
    pub(super) fn settle(&mut self, body: Node<'_>, source: &str, family: Family) {
        if family == Family::Python {
            let (named, lambdas) = super::pools::unread(body, source);
            self.targets
                .extend(named.into_iter().map(|at| (at, &[][..])));
            self.dead.extend(lambdas);
        }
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
        self.handles.finish(body, source, leaves, &mut dead);
        if let Some(from) = self
            .scopes
            .iter()
            .filter(|(name, _)| uses(name) == 1)
            .map(|(_, at)| *at)
            .min()
        {
            dead.extend(self.fluent.iter().filter(|s| s.0 >= from));
        }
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

/// Rust: the handles of the threads and tasks a test starts, by the variable
/// that holds one or many, and what the test does with them. The panic of a
/// failed assertion is in what waiting for the handle gives, and nowhere else:
/// a test that drops that passes, and so does one that never waits, whatever
/// else it waits for. Any use not known here may look at it.
#[derive(Default)]
struct Handles<'t> {
    /// Those whose handle nobody takes: `spawn(…);`, `let _ = spawn(…);`.
    detached: Vec<Span>,
    /// Uses that end the wait for a handle: `drop(h);`, `h.abort();`.
    given_up: HashSet<usize>,
    /// Variables for what waiting gave, and the handles waited for: a use of
    /// each, or the thread itself. `let _res = h.await;`
    results: Vec<(Vec<&'t str>, Vec<usize>, Option<Span>)>,
    /// Whether a bare `spawn` is one of a library's, asked once for a name.
    imported: HashMap<String, bool>,
    /// Every thread or task started, in document order.
    spawned: Vec<Span>,
    /// The variable, and what the threads whose handles it holds run.
    held: Vec<(&'t str, Span)>,
    /// Variables bound to many: `(0..3).map(|i| spawn(…)).collect()`.
    collected: Vec<(&'t str, Span)>,
    /// `let mut set = JoinSet::new();`
    sets: HashSet<&'t str>,
    /// Uses that only add to a collection (`hs.push(…)`).
    fills: HashSet<usize>,
    /// Handles put in a collection: where, and in which.
    moved: HashMap<usize, &'t str>,
    /// Uses that wait and drop what comes of it.
    ignored: HashSet<usize>,
    /// Loops over handles, or over what they gave: the uses they are read
    /// from, the variable and the loop's body.
    loops: Vec<(Vec<usize>, &'t str, Span)>,
}

impl<'t> Handles<'t> {
    fn read(&mut self, n: Node<'t>, statement: bool, source: &'t str, dead: &mut Vec<Span>) {
        let kind = n.kind();
        if spawns(n, source) {
            self.spawned.push(span(n));
        }
        let mut dropped = statement.then_some(n);
        if statement {
            self.give_up(n, source);
        }
        match kind {
            "let_declaration" => {
                if let Some((name, value)) = binding(n, source) {
                    self.bind(name, value, source);
                }
                // `let (a, b) = (tokio::spawn(…), tokio::spawn(…));`
                let all = n.child_by_field_name("value");
                if let Some(all) = all.filter(|v| v.kind() == "tuple_expression")
                    && let Some(names) = plain_names(n, source)
                    && names.len() == all.named_child_count()
                {
                    let mut w = all.walk();
                    for (name, value) in names.into_iter().zip(all.named_children(&mut w)) {
                        self.bind(name, value, source);
                    }
                }
                let value = n.child_by_field_name("value");
                dropped = value.filter(|_| drops_value(n, source));
                if let (Some(value), Some(names), None) = (value, plain_names(n, source), dropped) {
                    let call = waited_spawn(value, source);
                    let uses = waited(value, source, true).filter(|_| call.is_none());
                    if call.is_some() || uses.is_some() {
                        self.results.push((names, uses.unwrap_or_default(), call));
                    }
                }
            }
            "assignment_expression" => {
                dropped = n
                    .child_by_field_name("left")
                    .filter(|l| node_text(*l, source) == "_")
                    .and_then(|_| n.child_by_field_name("right"));
            }
            "call_expression" => self.call(n, source),
            "for_expression" => {
                if let (Some(p), Some(over), Some(body)) = (
                    n.child_by_field_name("pattern"),
                    n.child_by_field_name("value"),
                    n.child_by_field_name("body"),
                ) && let Some(name) = short(p, source)
                {
                    self.over(over, name, body, source);
                }
            }
            // `while set.join_next().await.is_some() {}`,
            // `while let Some(_) = set.join_next().await {}`,
            // `if let Ok(n) = handle.join() { … }`.
            "while_expression" | "if_expression" => {
                let Some(condition) = n.child_by_field_name("condition") else {
                    return;
                };
                let (Some(p), Some(value)) = (
                    condition.child_by_field_name("pattern"),
                    condition.child_by_field_name("value"),
                ) else {
                    if kind == "while_expression" {
                        dropped = Some(condition);
                        self.drop_result(dropped, source, dead);
                    }
                    return;
                };
                let pattern = node_text(p, source).split_whitespace();
                let pattern: String = pattern.collect();
                if kind == "if_expression" {
                    if pattern.starts_with("Ok(") && n.child_by_field_name("alternative").is_none()
                    {
                        self.drop_result(Some(value), source, dead);
                    }
                    return;
                }
                let inner = pattern
                    .strip_prefix("Some(")
                    .and_then(|r| r.strip_suffix(')'));
                match (inner, n.child_by_field_name("body")) {
                    // The first failure ends the loop, and nothing else.
                    (Some(i), _) if i == "_" || i.starts_with("Ok(") => {
                        self.drop_result(Some(value), source, dead);
                    }
                    (Some(_), Some(body)) => {
                        if let Some(name) = bound_name(p, source)
                            && let Some(uses) = waited(value, source, false)
                        {
                            self.loops.push((uses, name, span(body)));
                        }
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }
        self.drop_result(dropped, source, dead);
    }

    fn bind(&mut self, name: &'t str, value: Node<'t>, source: &'t str) {
        if spawns(value, source) {
            self.held.push((name, span(value)));
            return;
        }
        let text = short(value, source).unwrap_or("");
        if text.starts_with("JoinSet::") || text.contains("task::JoinSet::") {
            self.sets.insert(name);
        }
        let many = match value.kind() {
            "macro_invocation" => callee(value).is_some_and(|m| is(m, source, "vec")),
            "array_expression" => true,
            "call_expression" => callee(value).is_some_and(|f| {
                let f = match f.kind() {
                    "generic_function" => f.child_by_field_name("function").unwrap_or(f),
                    _ => f,
                };
                tail(f, source).ends_with(".collect")
            }),
            _ => false,
        };
        if many {
            self.collected.push((name, span(value)));
            for (_, at) in listed(value, source) {
                self.moved.insert(at, name);
            }
        }
    }

    /// `hs.push(spawn(…))`, `hs.push(h)`, `set.spawn(…)`,
    /// `hs.into_iter().for_each(|h| …)`.
    fn call(&mut self, n: Node<'t>, source: &'t str) {
        let Some(f) = callee(n).filter(|f| f.kind() == "field_expression") else {
            return;
        };
        let (Some(on), Some(method)) = (
            f.child_by_field_name("value"),
            f.child_by_field_name("field"),
        ) else {
            return;
        };
        let arguments = named_arguments(n);
        let method = node_text(method, source);
        if method == "for_each" {
            if let Some(closure) = arguments.first().filter(|a| is_closure(**a, source))
                && let (Some(p), Some(body)) = (
                    closure.child_by_field_name("parameters"),
                    closure.child_by_field_name("body"),
                )
                && let Some(name) = short(p, source)
            {
                let name = name.trim_matches('|').trim();
                self.over(on, name, body, source);
            }
            return;
        }
        if on.kind() != "identifier" {
            return;
        }
        let name = node_text(on, source);
        match method {
            "push" | "push_back" | "push_front" | "extend" | "reserve" => {
                self.fills.insert(on.start_byte());
                if let Some(given) = arguments.first() {
                    if given.kind() == "identifier" {
                        self.moved.insert(given.start_byte(), name);
                    } else {
                        self.collected.push((name, span(*given)));
                    }
                }
            }
            m if m.starts_with("spawn") && self.sets.contains(name) => {
                self.fills.insert(on.start_byte());
                self.held.push((name, span(n)));
            }
            _ => {}
        }
    }

    /// Something run for each of `over`, by the name of each.
    fn over(&mut self, over: Node<'t>, name: &'t str, body: Node<'t>, source: &'t str) {
        let uses = waited(over, source, false)
            .or_else(|| handles_in(over, source).map(|(_, at)| vec![at]));
        if let Some(uses) = uses {
            self.loops.push((uses, name, span(body)));
        }
    }

    /// `let _ = handle.join();`, `handle.await.ok();`, `join_all(hs).await;`.
    fn drop_result(&mut self, value: Option<Node<'t>>, source: &str, dead: &mut Vec<Span>) {
        let Some(value) = value else { return };
        if spawns(value, source) {
            // One that catches keeps what went wrong for the test to look at.
            let keeps = node_text(value, source).contains("catch_unwind");
            if !keeps && self.is_of_library(value, source) {
                self.detached.push(span(value));
            }
        } else if let Some(call) = waited_spawn(value, source) {
            dead.push(call);
        } else if let Some(uses) = waited(value, source, true) {
            self.ignored.extend(uses);
        }
    }

    /// Whether a call that is written `spawn(…)` is one of a library's: a
    /// project may have its own, which waits.
    fn is_of_library(&mut self, call: Node<'_>, source: &str) -> bool {
        let Some(name) = callee(call).filter(|f| f.kind() == "identifier") else {
            return true;
        };
        let name = node_text(name, source);
        if let Some(known) = self.imported.get(name) {
            return *known;
        }
        let word = |c: char| !c.is_alphanumeric() && c != '_';
        let mut uses = source.match_indices("use ").map(|(i, u)| {
            let rest = &source[i + u.len()..];
            rest[..rest.find(';').unwrap_or(0).min(400)].trim_start()
        });
        let known = uses.any(|u| {
            ["std::thread", "std::{", "tokio", "rayon"]
                .iter()
                .any(|l| u.starts_with(l))
                && u.split(word).any(|w| w == name)
        });
        self.imported.insert(name.to_string(), known);
        known
    }

    /// `drop(h);`, `h.abort();`: nobody waits for that one any more.
    fn give_up(&mut self, n: Node<'t>, source: &'t str) {
        let Some(f) = callee(n).filter(|_| n.kind() == "call_expression") else {
            return;
        };
        let on = match f.kind() {
            "field_expression" => {
                let method = f.child_by_field_name("field");
                let ends = method.is_some_and(|m| node_text(m, source) == "abort");
                f.child_by_field_name("value").filter(|_| ends)
            }
            _ => {
                let drops = matches!(
                    short(f, source),
                    Some("drop" | "mem::drop" | "std::mem::drop")
                );
                named_arguments(n).first().copied().filter(|_| drops)
            }
        };
        if let Some(on) = on.filter(|on| on.kind() == "identifier") {
            self.given_up.insert(on.start_byte());
        }
    }

    fn finish(
        mut self,
        body: Node<'t>,
        source: &'t str,
        leaves: &HashMap<&'t str, Vec<usize>>,
        dead: &mut Vec<Span>,
    ) {
        if self.spawned.is_empty() && self.held.is_empty() {
            return;
        }
        for (names, uses, call) in std::mem::take(&mut self.results) {
            let unread = |name: &&str| leaves.get(name).map_or(0, Vec::len) <= 1;
            if names.iter().all(unread) {
                self.ignored.extend(uses);
                dead.extend(call);
            }
        }
        for (uses, name, body) in &self.loops {
            let seen = *name != "_"
                && leaves.get(name).is_some_and(|at| {
                    at[at.partition_point(|p| *p < body.0)..]
                        .iter()
                        .take_while(|p| **p < body.1)
                        .any(|p| !self.ignored.contains(p))
                });
            if !seen {
                self.ignored.extend(uses.iter().copied());
            }
        }
        for (name, value) in std::mem::take(&mut self.collected) {
            let from = self.spawned.partition_point(|s| s.0 < value.0);
            let inside = self.spawned[from..].iter().take_while(|s| s.0 < value.1);
            self.held.extend(inside.map(|s| (name, *s)));
        }
        let peers = std::cell::LazyCell::new(|| Peers::read(body, source, leaves, &self.spawned));
        // Named where it is bound, where it is filled and where what it gives
        // is dropped; or put into another of which that holds. Says whether
        // it was waited for.
        let lost = |name: &str, into: &dyn Fn(&str) -> Option<bool>| {
            let at = leaves.get(name).map_or(&[][..], Vec::as_slice);
            let waited = at.iter().filter(|p| self.ignored.contains(*p)).count();
            let moved = at.iter().filter_map(|p| into(self.moved.get(p)?));
            let moved: Vec<bool> = moved.collect();
            let known = |p: &&usize| self.fills.contains(*p) || self.given_up.contains(*p);
            let known = at.iter().filter(known).count();
            // Of one that the test did not make, others may look at it.
            let all = peers.is_bound(name) && at.len() == waited + moved.len() + known + 1;
            all.then_some(waited > 0 || moved.contains(&true))
        };
        let names: HashSet<&str> = self
            .held
            .iter()
            .map(|(name, _)| *name)
            .chain(self.moved.values().copied())
            .collect();
        let whole: HashMap<&str, bool> = names
            .iter()
            .filter_map(|name| Some((*name, lost(name, &|_| None)?)))
            .collect();
        let gone: HashMap<&str, bool> = names
            .iter()
            .filter_map(|name| Some((*name, lost(name, &|to| whole.get(to).copied())?)))
            .collect();
        let of = |(name, s): &(&str, Span)| {
            let waited = *gone.get(name)?;
            (waited || !peers.goes_on(*s)).then_some(*s)
        };
        dead.extend(self.held.iter().filter_map(of));
        dead.extend(self.detached.iter().filter(|s| !peers.goes_on(**s)));
    }
}

/// Rust: which variables of a test are of one thing, by the statements that
/// name them together: `let c = done.clone()`, `let (tx, rx) = channel()`,
/// `let addr = listener.local_addr()`. A test that uses one of them after it
/// started a task that has another may see by it that the task is done.
struct Peers<'t> {
    /// The place of each variable in `of`.
    names: HashMap<&'t str, usize>,
    /// Another of the same thing, or itself; in the end the same for all.
    of: Vec<usize>,
    /// Where the variables stand, in order.
    at: Vec<(usize, usize)>,
    /// Where each thing is used last, but to make another of it.
    last: Vec<usize>,
}

impl<'t> Peers<'t> {
    fn read(
        body: Node<'t>,
        source: &'t str,
        leaves: &HashMap<&'t str, Vec<usize>>,
        spawned: &[Span],
    ) -> Self {
        let mut out = Self {
            names: HashMap::new(),
            of: Vec::new(),
            at: Vec::new(),
            last: Vec::new(),
        };
        // `static DONE: AtomicBool`
        let shared = |name: &&str| {
            name.len() > 1 && name.chars().all(|c| c == '_' || c.is_ascii_uppercase())
        };
        leaves.keys().filter(|n| shared(n)).for_each(|n| out.add(n));
        let given = body
            .parent()
            .and_then(|f| f.child_by_field_name("parameters"));
        given.into_iter().for_each(|p| out.bind(p, source));
        let mut together: Vec<Span> = Vec::new();
        let mut copies: Vec<Span> = Vec::new();
        preorder(body, |n, _| {
            let field = |f: &str| n.child_by_field_name(f);
            match n.kind() {
                "closure_parameters" => out.bind(n, source),
                _ => field("pattern")
                    .into_iter()
                    .for_each(|p| out.bind(p, source)),
            }
            let starts = {
                let i = spawned.partition_point(|s| s.0 < n.start_byte());
                spawned.get(i).is_some_and(|s| s.0 < n.end_byte())
            };
            match (n.kind(), field("value")) {
                ("for_expression", Some(value)) => {
                    together.push((n.start_byte(), value.end_byte()));
                }
                ("let_declaration", Some(value)) if !starts => {
                    let text = node_text(value, source);
                    if text.ends_with(".clone()") || text.contains("::clone(&") {
                        copies.push(span(n));
                    }
                    together.push(span(n));
                }
                ("let_condition", _) if !starts => together.push(span(n)),
                ("expression_statement", _) if !starts => {
                    let has_block = |c: Node<'_>| {
                        let kind = c.kind();
                        kind.ends_with("block")
                            || kind == "if_expression"
                            || c.child_by_field_name("body").is_some()
                    };
                    if !n.named_child(0).is_some_and(has_block) {
                        together.push(span(n));
                    }
                }
                _ => {}
            }
            Visit::Descend
        });
        for (name, i) in &out.names {
            out.at
                .extend(leaves.get(name).into_iter().flatten().map(|at| (*at, *i)));
        }
        out.at.sort_unstable();
        let mut done = 0;
        for (from, to) in together {
            // Those in one that was read are read with it.
            if to <= done {
                continue;
            }
            done = to;
            let first = out.at.partition_point(|(at, _)| *at < from);
            let mut all = out.at[first..].iter().take_while(|(at, _)| *at < to);
            let Some(one) = all.next().map(|(_, i)| *i) else {
                continue;
            };
            for other in all.map(|(_, i)| *i).collect::<Vec<_>>() {
                let (a, b) = (out.thing(one), out.thing(other));
                out.of[a] = b;
            }
        }
        out.last = vec![0; out.of.len()];
        for at in 0..out.at.len() {
            let (at, i) = out.at[at];
            let thing = out.thing(i);
            out.of[i] = thing;
            let near = copies.partition_point(|s| s.0 <= at);
            if near == 0 || copies[near - 1].1 <= at {
                out.last[thing] = at;
            }
        }
        out
    }

    fn add(&mut self, name: &'t str) {
        let next = self.of.len();
        if *self.names.entry(name).or_insert(next) == next {
            self.of.push(next);
        }
    }

    /// The names that a pattern gives.
    fn bind(&mut self, pattern: Node<'t>, source: &'t str) {
        preorder(pattern, |n, _| {
            let name = node_text(n, source);
            let is_name = n.kind().ends_with("identifier")
                && name.starts_with(|c: char| c == '_' || c.is_lowercase());
            if is_name {
                self.add(name);
            }
            Visit::Descend
        });
    }

    fn is_bound(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    fn thing(&mut self, mut i: usize) -> usize {
        while self.of[i] != i {
            self.of[i] = self.of[self.of[i]];
            i = self.of[i];
        }
        i
    }

    /// Whether the test uses what the task at `task` has after it started it.
    fn goes_on(&self, task: Span) -> bool {
        let from = self.at.partition_point(|(at, _)| *at < task.0);
        let mut has = self.at[from..].iter().take_while(|(at, _)| *at < task.1);
        has.any(|(_, i)| self.last[self.of[*i]] >= task.1)
    }
}

/// The variables of `let a = …;` and `let (a, b) = …;`; `None` where the
/// pattern can fail to match.
fn plain_names<'t>(declaration: Node<'_>, source: &'t str) -> Option<Vec<&'t str>> {
    if declaration.child_by_field_name("alternative").is_some() {
        return None;
    }
    let pattern = short(declaration.child_by_field_name("pattern")?, source)?;
    let names = pattern.split(|c: char| matches!(c, '(' | ')' | ',') || c.is_whitespace());
    let names: Vec<&str> = names.filter(|w| !matches!(*w, "" | "_" | "mut")).collect();
    let is_name = |w: &&str| {
        let first = w.chars().next();
        first.is_some_and(|c| c == '_' || c.is_lowercase())
            && w.chars().all(|c| c == '_' || c.is_alphanumeric())
    };
    (!names.is_empty() && names.iter().all(is_name)).then_some(names)
}

/// A call that starts a thread or a task and gives its handle.
fn spawns(n: Node<'_>, source: &str) -> bool {
    if n.kind() != "call_expression" {
        return false;
    }
    let Some(f) = callee(n) else { return false };
    if f.kind() != "field_expression" {
        return short(f, source).is_some_and(is_spawn);
    }
    // `thread::Builder::new().name(…).spawn(…)`, and what unwraps that.
    let of = |f: Node<'_>, names: &[&str]| {
        let name = f.child_by_field_name("field");
        name.is_some_and(|m| names.contains(&node_text(m, source)))
    };
    let on = f.child_by_field_name("value");
    let spawn = match of(f, &["unwrap", "expect"]) {
        true => on
            .and_then(callee)
            .filter(|f| f.kind() == "field_expression"),
        false => Some(f),
    };
    spawn.is_some_and(|f| of(f, &["spawn"]))
        && [
            "thread::Builder::",
            "std::thread::Builder::",
            "Builder::new()",
        ]
        .iter()
        .any(|b| node_text(n, source).starts_with(b))
}

fn is_spawn(path: &str) -> bool {
    matches!(
        path,
        "thread::spawn"
            | "std::thread::spawn"
            | "tokio::spawn"
            | "tokio::task::spawn"
            | "task::spawn"
            | "spawn"
            | "tokio::task::spawn_blocking"
            | "task::spawn_blocking"
            | "tokio::task::spawn_local"
            | "task::spawn_local"
            | "spawn_blocking"
            | "spawn_local"
            | "rayon::spawn"
            | "rayon::spawn_fifo"
    )
}

/// The one variable a pattern binds: `r` in `Some(r)`.
fn bound_name<'t>(pattern: Node<'_>, source: &'t str) -> Option<&'t str> {
    let mut names = short(pattern, source)?
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty() && !matches!(*w, "Some" | "mut" | "ref"));
    let name = names.next()?;
    names.next().is_none().then_some(name)
}

/// The variable a collection of handles is read from: `hs`,
/// `hs.into_iter()`, `hs.drain(..)`, `&mut hs`.
fn handles_in<'t>(n: Node<'_>, source: &'t str) -> Option<(&'t str, usize)> {
    let mut n = n;
    for _ in 0..4 {
        n = match n.kind() {
            "identifier" => return Some((node_text(n, source), n.start_byte())),
            "reference_expression" => n.child_by_field_name("value")?,
            "call_expression" => {
                let f = callee(n).filter(|f| f.kind() == "field_expression")?;
                let method = node_text(f.child_by_field_name("field")?, source);
                if !matches!(method, "into_iter" | "iter_mut" | "drain" | "rev") {
                    return None;
                }
                f.child_by_field_name("value")?
            }
            _ => return None,
        };
    }
    None
}

/// The variables that a list names, each as a whole item: `vec![a, b]`,
/// `[a, b]`, `tokio::join!(a, b)`.
fn listed<'t>(n: Node<'t>, source: &'t str) -> Vec<(&'t str, usize)> {
    let mut out = Vec::new();
    for item in items(n) {
        if let [one] = item[..]
            && one.kind() == "identifier"
        {
            out.push((node_text(one, source), one.start_byte()));
        }
    }
    out
}

/// What stands between the commas of a macro's tokens or an array.
fn items<'t>(n: Node<'t>) -> Vec<Vec<Node<'t>>> {
    let list = match n.kind() {
        "macro_invocation" => named(n).into_iter().find(|c| c.kind() == "token_tree"),
        "array_expression" => Some(n),
        _ => None,
    };
    let Some(list) = list else {
        return Vec::new();
    };
    let mut w = list.walk();
    let mut out = vec![Vec::new()];
    for c in list.children(&mut w) {
        match c.kind() {
            "," => out.push(Vec::new()),
            "(" | ")" | "[" | "]" | "{" | "}" => {}
            _ => {
                if let Some(last) = out.last_mut() {
                    last.push(c);
                }
            }
        }
    }
    out.retain(|i| !i.is_empty());
    out
}

/// Down from what is made of a result to the call or variable that is waited
/// for, and whether anything waits: `h.join()` of `h.join().ok()`.
fn down_to_handle<'t>(value: Node<'t>, source: &str) -> Option<(Node<'t>, bool)> {
    let (mut value, mut waits) = (value, false);
    for _ in 0..8 {
        value = match value.kind() {
            "await_expression" => {
                waits = true;
                value.named_child(0)?
            }
            "call_expression" if !spawns(value, source) => {
                let Some(f) = callee(value).filter(|f| f.kind() == "field_expression") else {
                    break;
                };
                match node_text(f.child_by_field_name("field")?, source) {
                    "join" | "join_next" => waits = true,
                    "ok" | "err" | "is_ok" | "is_err" | "is_some" | "is_none" | "unwrap_or"
                    | "unwrap_or_default" | "next" => {}
                    _ => return None,
                }
                f.child_by_field_name("value")?
            }
            _ => break,
        };
    }
    Some((value, waits))
}

/// The thread that `value` starts and waits for: `spawn(…).join().ok()`.
fn waited_spawn(value: Node<'_>, source: &str) -> Option<Span> {
    let (on, waits) = down_to_handle(value, source)?;
    let on = within_timeout(on, source).filter(|_| waits).unwrap_or(on);
    if waits && spawns(on, source) {
        return Some(span(on));
    }
    // `tokio::join!(tokio::spawn(…), tokio::spawn(…));`
    let started = joins(on, source) && {
        let items = items(on);
        !items.is_empty()
            && items.iter().all(|item| {
                let (Some(first), Some(last)) = (item.first(), item.last()) else {
                    return false;
                };
                let text = source.get(first.start_byte()..last.start_byte());
                text.is_some_and(|t| is_spawn(t.trim()))
            })
    };
    started.then(|| span(on))
}

/// What `timeout(limit, …)` waits for.
fn within_timeout<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let f = callee(n).filter(|_| n.kind() == "call_expression")?;
    let name = short(f, source)?.rsplit("::").next()?;
    let of = named_arguments(n).get(1).copied();
    let of = of.filter(|_| matches!(name, "timeout" | "timeout_at"))?;
    match of.kind() {
        "reference_expression" => of.child_by_field_name("value"),
        _ => Some(of),
    }
}

/// `tokio::join!(…)`, which waits by itself.
fn joins(n: Node<'_>, source: &str) -> bool {
    n.kind() == "macro_invocation"
        && callee(n).is_some_and(|m| {
            matches!(
                short(m, source).and_then(|m| m.rsplit("::").next()),
                Some("join" | "try_join")
            )
        })
}

/// Where `value` names the handles it waits for. `one` when a variable may
/// hold a handle itself, not only several.
fn waited(value: Node<'_>, source: &str, one: bool) -> Option<Vec<usize>> {
    let (on, waits) = down_to_handle(value, source)?;
    let places = |n| listed(n, source).into_iter().map(|(_, at)| at).collect();
    if joins(on, source) {
        return Some(places(on));
    }
    if !waits {
        return None;
    }
    let on = within_timeout(on, source).unwrap_or(on);
    match on.kind() {
        "identifier" => {
            let next = one || value.id() != on.id();
            next.then(|| vec![on.start_byte()])
        }
        // `join_all(hs)`, `join_all(hs.into_iter())`, `join_all([a, b])`.
        "call_expression" => {
            let f = callee(on)?;
            if !matches!(
                short(f, source).and_then(|f| f.rsplit("::").next()),
                Some("join_all" | "try_join_all")
            ) {
                return None;
            }
            let given = *named_arguments(on).first()?;
            match handles_in(given, source) {
                Some((_, at)) => Some(vec![at]),
                None => Some(places(given)),
            }
        }
        _ => None,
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
    let lets = empty_lets(root, source);
    empty.extend(lets.iter().copied());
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
        // `let` names its table by a symbol.
        .filter(|name| match lets.contains(name) {
            true => uses.get(name) == Some(&0),
            false => uses.get(name) == Some(&1),
        })
        .map(str::to_string)
        .collect()
}

/// RSpec's `let(:cases) { [] }`: the tables with nothing in them that no
/// other `let` of the file fills, nor a group that includes this one.
fn empty_lets<'t>(root: Node<'t>, source: &'t str) -> BTreeSet<&'t str> {
    let mut found: HashMap<&str, bool> = HashMap::new();
    if !source.contains("let(:") || source.contains("shared_") {
        return BTreeSet::new();
    }
    preorder(root, |n, _| {
        if n.kind() == "call"
            && n.child_by_field_name("method")
                .is_some_and(|m| matches!(node_text(m, source), "let" | "let!"))
            && let Some(name) = named_arguments(n)
                .first()
                .and_then(|a| short(*a, source)?.strip_prefix(':'))
        {
            let body = n
                .child_by_field_name("block")
                .and_then(|b| b.child_by_field_name("body"));
            let empty =
                body.is_some_and(|b| matches!(named(b)[..], [one] if is_empty_table(one, source)));
            found
                .entry(name)
                .and_modify(|e| *e = false)
                .or_insert(empty);
        }
        Visit::Descend
    });
    found
        .into_iter()
        .filter_map(|(name, empty)| empty.then_some(name))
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
    n.child_by_field_name("pattern").is_some_and(|p| {
        let text = short(p, source).unwrap_or("");
        // `let (_, _) = …;`
        text.contains('_')
            && text
                .chars()
                .all(|c| matches!(c, '_' | '(' | ')' | ',' | ' '))
    }) || node_text(n, source)
        .trim_start()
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
        // Go's `for range 0`.
        "int_literal" => node_text(n, source) == "0",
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
            let table = n.child_by_field_name("type").is_some_and(|t| {
                // `[2]int{}` has two; so may one of a length that is named.
                let length = t.child_by_field_name("length");
                match t.kind() {
                    "slice_type" | "map_type" | "implicit_length_array_type" => true,
                    "array_type" => length.is_some_and(|l| node_text(l, source) == "0"),
                    _ => false,
                }
            });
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
                .unwrap_or("")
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
                    | "range(0)"
            ) || (said.starts_with("make([]") && said.ends_with(",0)"))
                || (said.starts_with("make(map[") && !said.contains(','))
                || (said.starts_with("new") && (said.ends_with("[0]") || said.ends_with("[]{}")))
        }
        _ => false,
    }
}

/// A variable and what it is first given.
pub(super) fn binding<'t>(n: Node<'t>, source: &'t str) -> Option<(&'t str, Node<'t>)> {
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
    let mut names = short(n, source)?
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
