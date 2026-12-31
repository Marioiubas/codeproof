//! Java and Kotlin: assertions in the functions given to a lazy or
//! asynchronous pipeline that nobody waits for.
//!
//! An assertion in `thenAccept`, `doOnNext`, `map` or `subscribe` fails
//! inside the future, publisher or stream: the failure becomes its result.
//! The test sees it only when the result is asked for. As in
//! [`super::chains`], one question decides it, [`Chains::value`]: where does
//! the value of the pipeline go? It is dropped as a statement, in a variable
//! nothing reads, and by `subscribe`, whose own failure goes to a global
//! hook. Any call that is not known to give the pipeline back (`block`,
//! `join`, `get`, `test`, `collect`, a helper's name) consumes it.
//!
//! Undecided is consumed. So is a callback that, after its assertion, tells
//! the code around it (`latch.countDown()`, `seen.set(p)`), and an error
//! handler that keeps the error.

use super::inert::{Span, named};
use super::node_text;
use crate::walk::{Links, Visit, fact, preorder, preorder_with};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Operators of futures, publishers and streams that no eager type shares.
const LAZY: &[&str] = &[
    // CompletionStage
    "acceptEither",
    "acceptEitherAsync",
    "applyToEither",
    "applyToEitherAsync",
    "exceptionally",
    "exceptionallyAsync",
    "exceptionallyCompose",
    "runAfterBoth",
    "runAfterBothAsync",
    "runAfterEither",
    "runAfterEitherAsync",
    "thenAccept",
    "thenAcceptAsync",
    "thenAcceptBoth",
    "thenAcceptBothAsync",
    "thenApply",
    "thenApplyAsync",
    "thenCombine",
    "thenCombineAsync",
    "thenCompose",
    "thenComposeAsync",
    "thenRun",
    "thenRunAsync",
    "whenComplete",
    "whenCompleteAsync",
    // Reactor, RxJava, Mutiny
    "concatMap",
    "concatMapEager",
    "concatMapSingle",
    "doAfterNext",
    "doAfterSuccess",
    "doAfterTerminate",
    "doFinally",
    "doOnCancel",
    "doOnComplete",
    "doOnDispose",
    "doOnEach",
    "doOnError",
    "doOnEvent",
    "doOnNext",
    "doOnRequest",
    "doOnSubscribe",
    "doOnSuccess",
    "doOnTerminate",
    "flatMapCompletable",
    "flatMapMany",
    "flatMapMaybe",
    "flatMapPublisher",
    "flatMapSequential",
    "flatMapSingle",
    "flatMapObservable",
    "onErrorMap",
    "onErrorResume",
    "onErrorResumeNext",
    "onErrorReturn",
    "switchMap",
    "zipWhen",
    // Streams
    "peek",
];

/// Operators whose name an eager type may have too (`Optional.map`): these
/// need to be known to belong to a pipeline.
const SHARED: &[&str] = &[
    "call",
    // Gradle's `task.doFirst(…)`.
    "doFirst",
    "filter",
    "flatMap",
    "flatMapIterable",
    "handle",
    "handleAsync",
    "invoke",
    "map",
    "mapNotNull",
    "mapToInt",
    "mapToLong",
    "mapToDouble",
    "mapToObj",
    "onCompletion",
    "onEach",
    "onStart",
    "transform",
    "zipWith",
    "takeWhile",
    "dropWhile",
    "takeUntil",
    "scan",
];

/// Operators that take no assertion, but give the pipeline back.
const PASSES: &[&str] = &[
    "boxed",
    "cache",
    "cast",
    "checkpoint",
    "collectList",
    "collectMap",
    "completeOnTimeout",
    "concatWith",
    "contextWrite",
    "defaultIfEmpty",
    "delayElement",
    "delayElements",
    "delaySubscription",
    "distinct",
    "distinctUntilChanged",
    "flowOn",
    "limit",
    "limitRate",
    "log",
    "mergeWith",
    "name",
    "observeOn",
    "ofType",
    "onBackpressureBuffer",
    "onBackpressureDrop",
    "onBackpressureLatest",
    "onErrorComplete",
    "onErrorContinue",
    "onErrorStop",
    "onItem",
    "onFailure",
    "orTimeout",
    "parallel",
    "publishOn",
    "repeat",
    "retry",
    "retryWhen",
    "sequential",
    "skip",
    "sorted",
    "startWith",
    "subscribeOn",
    "switchIfEmpty",
    "tag",
    "take",
    "then",
    "thenEmpty",
    "thenMany",
    "thenReturn",
    "timeout",
    "toFlowable",
    "toFlux",
    "toMono",
    "toObservable",
    "unordered",
];

/// Where a pipeline is started and its result given to a hook.
const ENDS: &[&str] = &["subscribe", "blockingSubscribe", "addCallback"];

/// Types a pipeline starts from.
const TYPES: &[&str] = &[
    "Completable",
    "CompletableFuture",
    "CompletionStage",
    "ConnectableFlowable",
    "ConnectableFlux",
    "ConnectableObservable",
    "DoubleStream",
    "Flow",
    "Flowable",
    "Flux",
    "IntStream",
    "LongStream",
    "Maybe",
    "Mono",
    "Multi",
    "Observable",
    "ParallelFlux",
    "Publisher",
    "Sequence",
    "SharedFlow",
    "Single",
    "StateFlow",
    "Stream",
    "Uni",
];

/// Calls that start one from something else.
const STARTS: &[&str] = &[
    "asFlow",
    "asSequence",
    "flow",
    "flowOf",
    "generateSequence",
    "parallelStream",
    "sequenceOf",
    "stream",
];

/// Functions that make one of others.
const JOINS: &[&str] = &[
    "allOf",
    "anyOf",
    "concat",
    "first",
    "firstWithSignal",
    "firstWithValue",
    "merge",
    "when",
    "zip",
];

/// Functions given to these run when the pipeline does, or on a pool.
const MAKES: &[&str] = &[
    "defer",
    "fromAction",
    "fromCallable",
    "fromRunnable",
    "fromSupplier",
    "runAsync",
    "supplyAsync",
];

const SCHEDULES: &[&str] = &[
    "execute",
    "schedule",
    "scheduleAtFixedRate",
    "scheduleWithFixedDelay",
    "submit",
];

/// Operators that run after a failure as well.
const ALWAYS: &[&str] = &[
    "doAfterTerminate",
    "doFinally",
    "doFirst",
    "doOnRequest",
    "doOnSubscribe",
    "doOnTerminate",
];

/// Methods through which a callback tells the test something.
const TELLS: &[&str] = &[
    "accept",
    "add",
    "addAll",
    "append",
    "arrive",
    "arriveAndDeregister",
    "cancel",
    "compareAndSet",
    "complete",
    "completeExceptionally",
    "completeNow",
    "countDown",
    "failNow",
    "flag",
    "getAndIncrement",
    "getAndSet",
    "incrementAndGet",
    "increment",
    "interrupt",
    "notify",
    "notifyAll",
    "offer",
    "onComplete",
    "onNext",
    "plusAssign",
    "put",
    "push",
    "release",
    "resume",
    "send",
    "set",
    "signal",
    "signalAll",
    "tryEmitValue",
    "trySend",
    "tryEmitNext",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Dropped,
    Consumed,
}

/// What a chain of calls is known to be of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pipeline,
    Eager,
    Unknown,
}

struct Call<'t, 's> {
    node: Node<'t>,
    object: Option<Node<'t>>,
    name: &'s str,
    args: Vec<Node<'t>>,
}

struct Tell<'t, 's> {
    node: Node<'t>,
    name: &'s str,
}

struct Declared<'s> {
    at: usize,
    /// Its type as written, or how its value starts.
    ty: &'s str,
}

struct Chains<'t, 's> {
    source: &'s str,
    links: Links<'t>,
    names: HashMap<&'s str, Vec<Node<'t>>>,
    declared: HashMap<&'s str, Vec<Declared<'s>>>,
    tells: Vec<Tell<'t, 's>>,
    /// The type of what each method of the file returns; empty when two of
    /// one name differ.
    returns: HashMap<&'s str, &'s str>,
    known: HashMap<usize, Value>,
    /// What the question now asked has come by: to come back to it adds
    /// nothing.
    seen: HashSet<usize>,
    kinds: RefCell<HashMap<usize, Kind>>,
    depth: usize,
    /// The file imports a reactive library.
    reactive: bool,
    futures: bool,
    kotest: bool,
    /// What a `subscribe` drops is kept: a hook of Reactor or RxJava that
    /// the file sets takes it, or RxJava 1 throws it.
    hooked: bool,
    /// The names that were asked about, and whether each is an executor.
    executors: RefCell<HashMap<&'s str, bool>>,
}

/// How many variables deep a value is followed, and in how many lambdas a
/// call may be to be asked about (each is read whole, to its end).
const DEPTH: usize = 64;

/// What is lost if the function it starts from, of another file, returns a
/// flow: `prices().map { assertEquals(3, it) }` is one step of a flow that
/// nobody collects, or the whole of a list.
pub(crate) type Unsettled = Vec<(String, Span)>;

/// Whether a function that returns `ty` returns something that runs when it
/// is asked for.
pub(crate) fn is_pipeline(ty: &str) -> bool {
    TYPES.contains(&ty) || ty.ends_with("Flow")
}

/// The spans of a file's assertions that no test waits for, in order, and
/// those for which another file decides.
pub(crate) fn lost(root: Node<'_>, source: &str) -> (Vec<Span>, Unsettled) {
    let used = |list: &[&str]| list.iter().any(|w| source.contains(w));
    if !(used(LAZY) || used(ENDS) || used(MAKES) || used(SCHEDULES) || used(TYPES) || used(STARTS))
    {
        return Default::default();
    }
    let mut c = Chains {
        source,
        links: Links::new(root),
        names: HashMap::new(),
        declared: HashMap::new(),
        tells: Vec::new(),
        returns: HashMap::new(),
        known: HashMap::new(),
        seen: HashSet::new(),
        kinds: RefCell::default(),
        depth: 0,
        reactive: used(&[
            "reactor.",
            "io.reactivex",
            "io.smallrye.mutiny",
            "coroutines.flow",
        ]),
        futures: used(&[
            "java.util.concurrent",
            "CompletableFuture",
            "CompletionStage",
        ]),
        kotest: used(&["io.kotest."]),
        hooked: source.lines().any(|l| {
            l.trim_start()
                .strip_prefix("import ")
                .is_some_and(|i| i.trim_start().starts_with("rx."))
        }),
        executors: RefCell::default(),
    };
    let mut lost = Vec::new();
    let mut unsettled = Vec::new();
    let calls = c.index(root);
    c.hooked |= calls.iter().any(|n| c.hooks(*n));
    for call in calls {
        c.read(call, &mut lost, &mut unsettled);
    }
    (super::decl::outermost(lost), unsettled)
}

fn is_lambda(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "lambda_expression" | "lambda_literal" | "anonymous_function"
    )
}

/// The value of a Kotlin argument: `x`, `onNext = x`.
fn argument(n: Node<'_>) -> Node<'_> {
    match n.kind() {
        "value_argument" | "annotated_lambda" => named(n).last().copied().unwrap_or(n),
        _ => n,
    }
}

/// The names a lambda gives what it takes.
fn takes<'s>(lambda: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let given = lambda.child_by_field_name("parameters").or_else(|| {
        named(lambda)
            .into_iter()
            .find(|c| c.kind() == "lambda_parameters")
    });
    let Some(given) = given else {
        return vec!["it"];
    };
    let mut out = Vec::new();
    preorder(given, |n, _| {
        if n.kind() == "identifier" {
            out.push(node_text(n, source));
        }
        Visit::Descend
    });
    out
}

/// The type a variable's declaration makes evident: `Bus` of `Bus bus`,
/// `var bus = new Bus()` and `val bus = Bus()`; none of `var x = bus.next()`.
fn evident(ty: &str) -> Option<&str> {
    let ty = base_type(ty.strip_prefix("new ").unwrap_or(ty));
    ty.starts_with(char::is_uppercase).then_some(ty)
}

/// Whether a type is one of `java.util.concurrent` that runs what it is given
/// on another thread, or a value is made by one: `Executors.newFixedThreadPool(2)`.
fn is_executor_type(text: &str) -> bool {
    const EXECUTORS: &str = "AbstractExecutorService CompletionService ExecutorCompletionService \
         ExecutorService Executors ForkJoinPool ScheduledExecutorService \
         ScheduledThreadPoolExecutor ThreadPoolExecutor Timer";
    let text = text.strip_prefix("new ").unwrap_or(text);
    let text = text.strip_prefix("java.util.concurrent.").unwrap_or(text);
    let name = text.split(|c: char| !c.is_alphanumeric()).next();
    EXECUTORS.split_whitespace().any(|e| Some(e) == name)
}

/// `Mono<Integer>` and `reactor.core.publisher.Mono<Integer>` are `Mono`.
fn base_type(ty: &str) -> &str {
    let ty = ty.split(['<', '(', '?']).next().unwrap_or(ty).trim();
    ty.rsplit('.').next().unwrap_or(ty)
}

impl<'t, 's> Chains<'t, 's> {
    fn text(&self, n: Node<'t>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn index(&mut self, root: Node<'t>) -> Vec<Node<'t>> {
        let source = self.source;
        let mut calls = Vec::new();
        preorder_with(root, 0usize, |n, &depth| {
            let depth = depth + usize::from(is_lambda(n));
            match n.kind() {
                "identifier" => self.names.entry(node_text(n, source)).or_default().push(n),
                // Java. `var m = Mono.just(1)` tells its type by its value.
                "variable_declarator" | "formal_parameter" | "resource" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        let ty = n
                            .child_by_field_name("type")
                            .or_else(|| self.links.parent(n)?.child_by_field_name("type"))
                            .filter(|t| node_text(*t, source) != "var")
                            .or_else(|| n.child_by_field_name("value"));
                        self.declare(name, ty);
                    }
                }
                // Kotlin.
                "variable_declaration" | "parameter" | "class_parameter" => {
                    let kids = named(n);
                    if let Some(name) = kids.iter().find(|c| c.kind() == "identifier") {
                        let ty = kids.iter().find(|c| c.kind().ends_with("type")).copied();
                        let value = || {
                            let p = self.links.parent(n)?;
                            let last = named(p).last().copied()?;
                            (p.kind() == "property_declaration" && last != n).then_some(last)
                        };
                        let ty = ty.or_else(value);
                        self.declare(*name, ty);
                    }
                }
                "method_declaration" | "function_declaration" => {
                    let ty = n.child_by_field_name("type").or_else(|| {
                        named(n)
                            .into_iter()
                            .skip_while(|c| c.kind() != "function_value_parameters")
                            .skip(1)
                            .find(|c| c.kind().ends_with("type"))
                    });
                    if let Some(name) = n.child_by_field_name("name") {
                        let ty = ty.map_or("", |t| base_type(node_text(t, source).trim()));
                        self.returns
                            .entry(node_text(name, source))
                            .and_modify(|t| {
                                if *t != ty {
                                    *t = "";
                                }
                            })
                            .or_insert(ty);
                    }
                }
                "assignment_expression" | "assignment" | "update_expression" => {
                    let target = n.child_by_field_name("left").or_else(|| n.named_child(0));
                    if let Some(name) = target.and_then(|t| self.root(t)) {
                        self.tells.push(Tell { node: n, name });
                    }
                }
                "method_invocation" | "call_expression" => {
                    if depth <= DEPTH {
                        calls.push(n);
                    }
                    if let Some(c) = self.call(n)
                        && TELLS.contains(&c.name)
                        && let Some(name) = c.object.and_then(|o| self.root(o))
                    {
                        self.tells.push(Tell { node: n, name });
                    }
                }
                _ => {}
            }
            Some(depth)
        });
        calls
    }

    fn declare(&mut self, name: Node<'t>, ty: Option<Node<'t>>) {
        let ty = ty.map_or("", |t| {
            let t = self.text(t);
            t.lines().next().unwrap_or(t)
        });
        self.declared
            .entry(self.text(name))
            .or_default()
            .push(Declared {
                at: name.start_byte(),
                ty,
            });
    }

    /// The name an expression starts with: `err` of `err.set`, `seen[0]`;
    /// `this.err` is `err`.
    fn root(&self, n: Node<'t>) -> Option<&'s str> {
        let mut n = n;
        loop {
            n = match n.kind() {
                "identifier" => return Some(self.text(n)),
                "field_access" | "navigation_expression" => {
                    let kids = named(n);
                    let first = *kids.first()?;
                    if matches!(first.kind(), "this" | "this_expression") {
                        return kids.get(1).map(|k| self.text(*k));
                    }
                    first
                }
                "array_access"
                | "index_expression"
                | "parenthesized_expression"
                | "directly_assignable_expression" => n.named_child(0)?,
                "method_invocation" => n.child_by_field_name("object")?,
                "call_expression" => n.named_child(0)?,
                _ => return None,
            };
        }
    }

    fn call(&self, n: Node<'t>) -> Option<Call<'t, 's>> {
        if n.kind() == "method_invocation" {
            return Some(Call {
                node: n,
                object: n.child_by_field_name("object"),
                name: self.text(n.child_by_field_name("name")?),
                args: named(n.child_by_field_name("arguments")?),
            });
        }
        if n.kind() != "call_expression" {
            return None;
        }
        let kids = named(n);
        let mut f = *kids.first()?;
        let mut args: Vec<Node<'t>> = Vec::new();
        let mut given = |list: &[Node<'t>]| {
            for k in list {
                match k.kind() {
                    "value_arguments" => args.extend(named(*k).into_iter().map(argument)),
                    "annotated_lambda" => args.push(argument(*k)),
                    _ => {}
                }
            }
        };
        // `f(a) { … }` is `f(a)` called with the lambda.
        if f.kind() == "call_expression"
            && kids.get(1).is_some_and(|k| k.kind() == "annotated_lambda")
        {
            let inner = named(f);
            given(&inner[1..]);
            f = *inner.first()?;
        }
        given(&kids[1..]);
        let (object, name) = match f.kind() {
            "navigation_expression" => {
                let parts = named(f);
                (parts.first().copied(), *parts.last()?)
            }
            "identifier" => (None, f),
            _ => return None,
        };
        Some(Call {
            node: n,
            object,
            name: self.text(name),
            args,
        })
    }

    /// Whether a call sets a hook that keeps the errors a `subscribe` drops:
    /// `Hooks.onErrorDropped(errors::add)`, `RxJavaPlugins.setErrorHandler(…)`,
    /// `Thread.setDefaultUncaughtExceptionHandler(…)`.
    fn hooks(&self, node: Node<'t>) -> bool {
        let Some(call) = self.call(node) else {
            return false;
        };
        let owner = match call.name {
            "onErrorDropped" => "Hooks",
            "setErrorHandler" => "RxJavaPlugins",
            "setDefaultUncaughtExceptionHandler" | "setUncaughtExceptionHandler" => "Thread",
            _ => return false,
        };
        let owned = match call.object {
            Some(o) if owner == "Thread" => {
                let text = self.text(o);
                base_type(text) == owner
                    || text.ends_with("currentThread()")
                    || self.declared_type(o).is_some_and(|t| t == owner)
            }
            Some(o) => base_type(self.text(o)) == owner,
            // Imported by its own name.
            None => self.source.lines().any(|l| {
                l.trim_start().starts_with("import ") && l.contains(owner) && l.contains(call.name)
            }),
        };
        // One that only prints keeps nothing.
        owned
            && call.args.iter().any(|a| {
                !is_lambda(*a)
                    || self.last_tell(*a).is_some()
                    || ["throw", "fail(", "assert"]
                        .iter()
                        .any(|w| self.text(*a).contains(w))
            })
    }

    /// The type of a variable, or of what a method of the file returns,
    /// when that is evident.
    fn declared_type(&self, o: Node<'t>) -> Option<&'s str> {
        if let Some(c) = self.call(o) {
            let own = c
                .object
                .is_none_or(|x| matches!(x.kind(), "this" | "this_expression"));
            return match self.returns.get(c.name).filter(|_| own) {
                Some(ty) => evident(ty),
                // `Bus()`, `new Bus()`.
                None if own => evident(c.name),
                None => None,
            };
        }
        if o.kind() == "object_creation_expression" {
            return o
                .child_by_field_name("type")
                .and_then(|t| evident(self.text(t)));
        }
        let name = self.root(o)?;
        evident(self.declaration(name, o.start_byte())?.ty)
    }

    /// The last declaration of a name before `at`, or that of a field below
    /// it.
    fn declaration(&self, name: &str, at: usize) -> Option<&Declared<'s>> {
        let all = self.declared.get(name)?;
        all[..all.partition_point(|x| x.at < at)]
            .last()
            .or_else(|| all.last())
    }

    /// Records what is lost of the functions given to `node`.
    fn read(&mut self, node: Node<'t>, lost: &mut Vec<Span>, unsettled: &mut Unsettled) {
        // Read as part of the call around it.
        if self.links.parent(node).is_some_and(|p| {
            p.kind() == "call_expression"
                && p.named_child(0) == Some(node)
                && p.named_child(1)
                    .is_some_and(|k| k.kind() == "annotated_lambda")
        }) {
            return;
        }
        let Some(call) = self.call(node) else { return };
        let lambdas: Vec<Node<'t>> = call
            .args
            .iter()
            .copied()
            .filter(|a| is_lambda(*a))
            .collect();
        if lambdas.is_empty() {
            return;
        }
        let ends = ENDS.contains(&call.name)
            || (call.name == "with"
                && call
                    .object
                    .and_then(|o| self.call(o))
                    .is_some_and(|c| c.name == "subscribe"));
        let holds = if ends {
            !self.hooked && self.of_pipeline(&call)
        } else {
            LAZY.contains(&call.name)
                || (SHARED.contains(&call.name) && self.of_pipeline(&call))
                || self.makes(&call)
        };
        let by = if holds { None } else { self.source_of(&call) };
        if !(holds || by.is_some()) || self.runs_at_once(node) {
            return;
        }
        for l in &lambdas {
            // `.subscribe(p -> …, err::set)`
            let others: Vec<Node<'t>> = call.args.iter().copied().filter(|a| a != l).collect();
            let kept = ends && self.told(call.name, &others);
            if !kept && (ends || self.value(node) == Value::Dropped) {
                let from = self.last_tell(*l).unwrap_or(l.start_byte());
                if from < l.end_byte() {
                    let span = (from, l.end_byte());
                    match by {
                        Some(function) => unsettled.push((function.to_string(), span)),
                        None => lost.push(span),
                    }
                }
            }
        }
    }

    /// Kotlin: the function that says whether `call` is a step of a flow,
    /// where nothing in this file does.
    fn source_of(&self, call: &Call<'t, 's>) -> Option<&'s str> {
        let kotlin = call.node.kind() == "call_expression";
        if !kotlin || !self.reactive || !SHARED.contains(&call.name) {
            return None;
        }
        let mut o = call.object?;
        if self.kind(o) != Kind::Unknown {
            return None;
        }
        // Down the steps that give the same kind back.
        for _ in 0..DEPTH {
            let Some(c) = self.call(o) else {
                // `val prices = service.prices()`
                let is = (o.kind() == "identifier")
                    .then(|| self.declaration(self.text(o), o.start_byte()))??
                    .ty;
                let (callee, _) = is.split_once('(')?;
                return callee.rsplit('.').next().map(str::trim);
            };
            if !(SHARED.contains(&c.name) || PASSES.contains(&c.name)) {
                return Some(c.name);
            }
            o = c.object?;
        }
        None
    }

    /// `Mono.fromCallable(() -> …)`, `pool.submit(() -> …)`.
    fn makes(&self, call: &Call<'t, 's>) -> bool {
        let Some(object) = call.object.map(|o| self.text(o)) else {
            return false;
        };
        if MAKES.contains(&call.name) {
            return TYPES.contains(&base_type(object));
        }
        SCHEDULES.contains(&call.name)
            // A handler of what no thread caught sees what `execute` runs.
            && !(call.name == "execute" && self.hooked)
            && call.object.is_some_and(|o| self.is_executor(o))
    }

    /// Whether an object runs what it is given on another thread: by its type
    /// where the file declares it, else by its name. Not where the file gives
    /// it something that runs it at once.
    fn is_executor(&self, o: Node<'t>) -> bool {
        let text = self.text(o);
        let by_name = || {
            let text = text.to_ascii_lowercase();
            let words = ["exec", "pool", "service", "scheduler", "timer"];
            words.iter().any(|w| text.contains(w))
        };
        if self.is_direct(o) {
            return false;
        }
        if is_executor_type(text) {
            return true;
        }
        if self.call(o).is_some() {
            return self.own_type(o).map_or_else(by_name, is_executor_type);
        }
        let Some(name) = self.root(o) else {
            return false;
        };
        let Some(all) = self.declared.get(name) else {
            return by_name();
        };
        if let Some(known) = self.executors.borrow().get(name) {
            return *known;
        }
        let given = self.names.get(name).into_iter().flatten();
        let given = given.filter_map(|n| {
            let mut of = self.links.parent(*n)?;
            if matches!(
                of.kind(),
                "field_access" | "navigation_expression" | "variable_declaration"
            ) {
                of = self.links.parent(of)?;
            }
            let sets = matches!(
                of.kind(),
                "assignment_expression"
                    | "assignment"
                    | "variable_declarator"
                    | "resource"
                    | "property_declaration"
            );
            named(of)
                .last()
                .copied()
                .filter(|v| sets && v.start_byte() >= n.end_byte())
        });
        let given: Vec<_> = given.collect();
        let is_one = |v: &Node<'t>| {
            is_executor_type(self.text(*v)) || self.own_type(*v).is_some_and(is_executor_type)
        };
        let is = !given.iter().any(|v| self.is_direct(*v))
            && (all.iter().any(|d| is_executor_type(d.ty)) || given.iter().any(is_one));
        self.executors.borrow_mut().insert(name, is);
        is
    }

    /// The type of what a call of a method of the file gives.
    fn own_type(&self, call: Node<'t>) -> Option<&'s str> {
        let call = self.call(call).filter(|c| c.object.is_none())?;
        self.returns.get(call.name).copied()
    }

    /// `Runnable::run`, a lambda, an object of a class of the project's own,
    /// Guava's `directExecutor()`.
    fn is_direct(&self, value: Node<'t>) -> bool {
        let text = self.text(value);
        match value.kind() {
            "lambda_expression" | "method_reference" | "lambda_literal" | "callable_reference"
            | "object_literal" => true,
            "object_creation_expression" => {
                named(value).iter().any(|c| c.kind() == "class_body") || !is_executor_type(text)
            }
            // `SyncExecutor()` in Kotlin.
            "call_expression" if text.starts_with(char::is_uppercase) => {
                let name = text.split('(').next().unwrap_or(text);
                !name.contains('.') && !is_executor_type(name)
            }
            _ => text.contains("irectExecutor"),
        }
    }

    /// What the chain of calls that ends with `o` is known to be of.
    fn kind(&self, o: Node<'t>) -> Kind {
        let mut path = Vec::new();
        let mut o = o;
        let kind = loop {
            if let Some(k) = self.kinds.borrow().get(&o.id()) {
                break *k;
            }
            path.push(o.id());
            if let Some(c) = self.call(o) {
                if LAZY.contains(&c.name)
                    || STARTS.contains(&c.name)
                    || matches!(c.name, "onItem" | "onFailure" | "publishOn" | "subscribeOn")
                    || self.declared_type(o).is_some_and(|t| TYPES.contains(&t))
                {
                    break Kind::Pipeline;
                }
                if matches!(
                    c.name,
                    "listOf" | "setOf" | "mapOf" | "arrayOf" | "toList" | "toSet"
                ) {
                    break Kind::Eager;
                }
                match c.object {
                    Some(object) => o = object,
                    None => break Kind::Unknown,
                }
                continue;
            }
            let text = self.text(o);
            let name = self.root(o).unwrap_or(text);
            if TYPES.contains(&base_type(text)) || TYPES.contains(&base_type(name)) {
                break Kind::Pipeline;
            }
            if text.contains("Optional") {
                break Kind::Eager;
            }
            let ty = self
                .declaration(name, o.start_byte())
                .map_or("", |d| base_type(d.ty));
            break if TYPES.contains(&ty) || ty.ends_with("Subject") || ty.ends_with("Processor") {
                Kind::Pipeline
            } else if ty.contains("Optional") {
                Kind::Eager
            } else {
                Kind::Unknown
            };
        };
        self.kinds
            .borrow_mut()
            .extend(path.into_iter().map(|k| (k, kind)));
        kind
    }

    /// Whether the receiver of `call` is known to be a future, a publisher
    /// or a stream.
    fn of_pipeline(&self, call: &Call<'t, 's>) -> bool {
        let Some(object) = call.object else {
            return false;
        };
        match self.kind(object) {
            Kind::Pipeline => return true,
            Kind::Eager => return false,
            Kind::Unknown => {}
        }
        // What a call gives, itself or through a variable (`var p =
        // service.price()`): with a library of these in the file, most
        // likely one.
        let given = self.call(object).is_some()
            || self
                .root(object)
                .and_then(|r| self.declaration(r, object.start_byte()))
                .is_some_and(|d| d.ty.contains('(') && evident(d.ty).is_none());
        let kotlin = call.node.kind() == "call_expression";
        match call.name {
            "map" | "filter" | "flatMap" => self.reactive && !kotlin && given,
            "onEach" | "doFirst" => self.reactive && given,
            "handle" | "handleAsync" => {
                self.futures
                    && given
                    && call
                        .args
                        .iter()
                        .any(|a| is_lambda(*a) && takes(*a, self.source).len() == 2)
            }
            // The project's own `subscribe` may call back at once.
            n if ENDS.contains(&n) => {
                self.reactive && given && self.declared_type(object).is_none()
            }
            _ => false,
        }
    }

    /// `Schedulers.immediate()` anywhere in the chain around `n`.
    fn runs_at_once(&self, n: Node<'t>) -> bool {
        self.source.contains("Schedulers.immediate(") && {
            let mut top = n;
            while let Some(p) = self.links.parent(top).filter(|p| {
                matches!(
                    p.kind(),
                    "method_invocation" | "call_expression" | "navigation_expression"
                )
            }) {
                top = p;
            }
            self.text(top).contains("Schedulers.immediate(")
        }
    }

    fn value(&mut self, n: Node<'t>) -> Value {
        if self.depth > DEPTH {
            return Value::Consumed;
        }
        self.depth += 1;
        let v = self.follow(n);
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

    /// What becomes of the pipeline `n` is.
    fn follow(&mut self, n: Node<'t>) -> Value {
        let mut path = Vec::new();
        let mut n = n;
        let v = loop {
            if let Some(v) = self.known.get(&n.id()) {
                break *v;
            }
            // `p = p.map(…)` is read by nothing new.
            if !self.seen.insert(n.id()) {
                break Value::Dropped;
            }
            path.push(n.id());
            let Some(p) = self.links.parent(n) else {
                break Value::Consumed;
            };
            let next = match p.kind() {
                "parenthesized_expression" => Ok(p),
                "expression_statement" => Err(Value::Dropped),
                "method_invocation" if p.child_by_field_name("object") == Some(n) => self.step(p),
                "navigation_expression" if p.named_child(0) == Some(n) => {
                    match self
                        .links
                        .parent(p)
                        .filter(|c| c.kind() == "call_expression" && c.named_child(0) == Some(p))
                    {
                        // `x.subscribe(a) { … }`
                        Some(c) => {
                            let outer = self.links.parent(c).filter(|o| {
                                o.kind() == "call_expression" && o.named_child(0) == Some(c)
                            });
                            self.step(outer.unwrap_or(c))
                        }
                        None => Err(Value::Consumed),
                    }
                }
                "variable_declarator" if p.child_by_field_name("value") == Some(n) => {
                    match p.child_by_field_name("name") {
                        Some(name) => Err(self.variable(name)),
                        None => Err(Value::Consumed),
                    }
                }
                "assignment_expression" | "assignment" => {
                    let kids = named(p);
                    match kids.first() {
                        Some(name) if kids.last() == Some(&n) && name.kind() == "identifier" => {
                            match self.variable(*name) {
                                Value::Consumed => Err(Value::Consumed),
                                // Kotlin's is a statement.
                                Value::Dropped if p.kind() == "assignment" => Err(Value::Dropped),
                                Value::Dropped => Ok(p),
                            }
                        }
                        _ => Err(Value::Consumed),
                    }
                }
                // `CompletableFuture.allOf(a, b)`, `Mono.when(a, b)`.
                "argument_list" | "value_argument" => {
                    let of = self
                        .links
                        .parent(p)
                        .filter(|l| l.kind() == "value_arguments")
                        .unwrap_or(p);
                    match self.links.parent(of).map(|c| (c, self.call(c))) {
                        Some((c, Some(call)))
                            if JOINS.contains(&call.name)
                                && call
                                    .object
                                    .is_some_and(|o| TYPES.contains(&base_type(self.text(o)))) =>
                        {
                            Ok(c)
                        }
                        _ => Err(Value::Consumed),
                    }
                }
                "property_declaration" => {
                    let declared = named(p)
                        .into_iter()
                        .find(|c| c.kind() == "variable_declaration")
                        .filter(|d| *d != n)
                        .and_then(|d| d.named_child(0));
                    match declared {
                        Some(name) => Err(self.variable(name)),
                        None => Err(Value::Consumed),
                    }
                }
                "lambda_expression" => self.lambda_value(p),
                "lambda_literal" => {
                    if self.is_last(n) {
                        self.lambda_value(p)
                    } else {
                        Err(Value::Dropped)
                    }
                }
                // Kotlin: a statement, or the value of what is around it.
                "block" => {
                    let last = self.is_last(n);
                    match self.links.parent(p) {
                        Some(q)
                            if last
                                && matches!(
                                    q.kind(),
                                    "if_expression" | "when_entry" | "try_expression"
                                ) =>
                        {
                            Ok(q)
                        }
                        _ => Err(Value::Dropped),
                    }
                }
                "if_expression" if p.child_by_field_name("condition") != Some(n) => Ok(p),
                "when_entry" => self.links.parent(p).ok_or(Value::Consumed),
                _ => Err(Value::Consumed),
            };
            match next {
                Ok(q) => n = q,
                Err(v) => break v,
            }
        };
        if v == Value::Consumed {
            self.known.extend(path.into_iter().map(|k| (k, v)));
        }
        v
    }

    /// Whether nothing but comments comes after `n` in its block. Not by the
    /// list of what is there: each of its statements may ask.
    fn is_last(&self, n: Node<'t>) -> bool {
        let next = |n: &Node<'t>| self.links.next_sibling(*n);
        !std::iter::successors(next(&n), next).any(|s| s.is_named() && !s.is_extra())
    }

    /// What calling a method on a pipeline does with its failure: `Ok` when
    /// the result of the call stands for it.
    fn step(&mut self, node: Node<'t>) -> Result<Node<'t>, Value> {
        let Some(call) = self.call(node) else {
            return Err(Value::Consumed);
        };
        // Mutiny's `subscribe().with(…)`.
        if call.name == "subscribe" && call.args.is_empty() {
            let after = self
                .links
                .parent(node)
                .and_then(|p| {
                    if p.kind() == "navigation_expression" {
                        self.links.parent(p)
                    } else {
                        Some(p)
                    }
                })
                .and_then(|p| self.call(p))
                .filter(|c| c.object == Some(node));
            return Err(match after {
                Some(c) if c.name == "with" && !self.told(c.name, &c.args) => Value::Dropped,
                Some(c) if c.name == "dispose" => Value::Dropped,
                Some(_) => Value::Consumed,
                None => Value::Dropped,
            });
        }
        let known =
            LAZY.contains(&call.name) || SHARED.contains(&call.name) || PASSES.contains(&call.name);
        let ends = ENDS.contains(&call.name);
        // Done says nothing of how.
        if matches!(call.name, "isDone" | "cancel") {
            return Err(Value::Dropped);
        }
        if self.replaced(node, &call) {
            return Err(Value::Dropped);
        }
        if (!known && !ends) || (ends && self.hooked) || self.told(call.name, &call.args) {
            return Err(Value::Consumed);
        }
        if ends { Err(Value::Dropped) } else { Ok(node) }
    }

    /// Whether a future's `exceptionally(e -> null)` or `handle((v, e) ->
    /// null)` puts a value in the place of the error, and nobody looks at the
    /// value: `.join()` is a statement. A function that names the error, or
    /// that throws or calls anything, may pass it on.
    fn replaced(&self, node: Node<'t>, call: &Call<'t, 's>) -> bool {
        let nth = match call.name {
            "exceptionally" | "exceptionallyAsync" => 0,
            "handle" | "handleAsync" => 1,
            _ => return false,
        };
        let Some(f) = call.args.first().filter(|f| is_lambda(**f)) else {
            return false;
        };
        let error = takes(*f, self.source).get(nth).copied();
        // `it` is not written where it is declared.
        let mut named_so = usize::from(error == Some("it"));
        let mut silent = self.futures && error.is_some();
        preorder(*f, |n, _| {
            // Only prints it.
            let prints = self.text(n).strip_suffix(".printStackTrace()");
            if prints.is_some() && prints == error {
                return Visit::Skip;
            }
            named_so += usize::from(n.child_count() == 0 && Some(self.text(n)) == error);
            silent &= named_so < 2
                && !matches!(
                    n.kind(),
                    "method_invocation"
                        | "call_expression"
                        | "throw_statement"
                        | "throw_expression"
                );
            if silent { Visit::Descend } else { Visit::Stop }
        });
        let around = |n: Node<'t>| {
            let p = self.links.parent(n)?;
            match p.kind() {
                "navigation_expression" => self.links.parent(p),
                _ => Some(p),
            }
        };
        let ends = |n: Node<'t>| {
            around(n).filter(|p| {
                self.call(*p)
                    .is_some_and(|c| c.object == Some(n) && matches!(c.name, "join" | "get"))
            })
        };
        silent
            && ends(node)
                .and_then(|j| self.links.parent(j))
                .is_some_and(|p| {
                    matches!(p.kind(), "expression_statement" | "block" | "statements")
                })
    }

    /// Whether one of the functions given to an operator tells the test
    /// that the pipeline came through, or what went wrong.
    fn told(&self, method: &str, args: &[Node<'t>]) -> bool {
        if ALWAYS.contains(&method) {
            return false;
        }
        args.iter().any(|a| {
            if is_lambda(*a) {
                let Some(_) = self.last_tell(*a) else {
                    return false;
                };
                // Given the result or the error, it has to look at the error.
                let both = matches!(
                    method,
                    "whenComplete" | "whenCompleteAsync" | "handle" | "handleAsync" | "doOnEvent"
                );
                return !both
                    || takes(*a, self.source).get(1).is_some_and(|e| {
                        self.names.get(e).is_some_and(|at| {
                            let i = at.partition_point(|u| u.start_byte() < a.start_byte());
                            at[i..]
                                .iter()
                                .take_while(|u| u.start_byte() < a.end_byte())
                                .nth(1)
                                .is_some()
                        })
                    });
            }
            match a.kind() {
                "method_reference" | "callable_reference" | "navigation_expression" => {
                    let kids = named(*a);
                    let first = kids.first().map_or("", |k| self.text(*k));
                    let last = kids.last().map_or("", |k| self.text(*k));
                    // `this::keep` may do anything.
                    kids.len() < 2
                        || matches!(first, "this" | "super")
                        || (TELLS.contains(&last) && !first.starts_with(char::is_uppercase))
                }
                // A subscriber or a consumer of the test's own; but not the
                // stream an operator is given to join.
                "identifier" | "object_creation_expression" | "object_literal" => {
                    ENDS.contains(&method) || method == "with"
                }
                "method_invocation" | "call_expression" => ENDS.contains(&method),
                _ => false,
            }
        })
    }

    /// The value of a lambda whose last expression it is.
    fn lambda_value(&mut self, lambda: Node<'t>) -> Result<Node<'t>, Value> {
        let mut e = lambda;
        while let Some(p) = self.links.parent(e).filter(|p| {
            matches!(
                p.kind(),
                "argument_list" | "value_arguments" | "value_argument" | "annotated_lambda"
            )
        }) {
            e = p;
        }
        let Some(node) = self.links.parent(e) else {
            return Err(Value::Consumed);
        };
        match self.call(node).map_or("", |c| c.name) {
            // JUnit's `Executable` gives nothing back.
            "forEach" | "forEachOrdered" | "runTest" | "repeat" | "apply" | "also" | "launch"
            | "dynamicTest" => Err(Value::Dropped),
            // A leaf of Kotest's.
            "test" | "it" | "should" if self.kotest => Err(Value::Dropped),
            "run" | "let" | "with" | "runBlocking" | "withContext" | "coroutineScope" => Ok(node),
            _ => Err(Value::Consumed),
        }
    }

    fn variable(&mut self, name: Node<'t>) -> Value {
        let text = self.text(name);
        let Some(scope) = self.method(name) else {
            return Value::Consumed;
        };
        // A field may be read by any method.
        let Some(at) = self
            .declaration(text, name.end_byte())
            .map(|d| d.at)
            .filter(|at| (scope.start_byte()..scope.end_byte()).contains(at))
        else {
            return Value::Consumed;
        };
        let uses: Vec<Node<'t>> = self.uses(text, at + 1, scope.end_byte());
        if uses.len() > 256 {
            return Value::Consumed;
        }
        for u in uses {
            // `m = other()` reads nothing.
            let written = self.links.parent(u).is_some_and(|p| {
                matches!(p.kind(), "assignment_expression" | "assignment")
                    && p.named_child(0) == Some(u)
                    && p.child_by_field_name("operator")
                        .is_none_or(|o| self.text(o) == "=")
            });
            // `x.m`: something else.
            if !written && self.value(u) == Value::Consumed {
                return Value::Consumed;
            }
        }
        Value::Dropped
    }

    fn uses(&self, name: &str, from: usize, until: usize) -> Vec<Node<'t>> {
        self.names.get(name).map_or(Vec::new(), |at| {
            let i = at.partition_point(|u| u.start_byte() < from);
            at[i..]
                .iter()
                .take_while(|u| u.start_byte() < until)
                .copied()
                .collect()
        })
    }

    /// The method around `n`; not a field's initialiser.
    fn method(&self, n: Node<'t>) -> Option<Node<'t>> {
        self.links.nearest(fact::JVM_METHOD, n, |p| {
            matches!(
                p.kind(),
                "method_declaration" | "function_declaration" | "constructor_declaration"
            )
        })
    }

    /// Whether the test looks at `name` after `n`. Waiting for it and
    /// ignoring the answer (`latch.await(1, SECONDS);`) is not looking.
    fn used_after(&self, name: &str, n: Node<'t>) -> bool {
        let Some(scope) = self.method(n) else {
            return true;
        };
        self.uses(name, n.end_byte(), scope.end_byte())
            .into_iter()
            .take(64)
            .any(|u| {
                let ignored = self
                    .links
                    .ancestors(u)
                    .take(2)
                    .filter_map(|c| self.call(c))
                    .find(|c| c.name == "await" && c.object == Some(u) && !c.args.is_empty())
                    .and_then(|c| self.links.parent(c.node))
                    .is_some_and(|p| matches!(p.kind(), "expression_statement" | "block"));
                !ignored
            })
    }

    /// Whether a call works out what an assertion is given, and so comes
    /// before it: `assertEquals(3, Calc.add(1, 2))`. A function that is given
    /// to one (`assertDoesNotThrow(() -> …)`) tells what it tells.
    fn is_asserted(&self, node: Node<'t>) -> bool {
        let around = self.links.ancestors(node);
        around
            .take_while(|p| {
                // Kotlin's calls stand in their block without a statement.
                let ends = ["statement", "statements", "block", "body", "declaration"];
                !is_lambda(*p) && !ends.iter().any(|e| p.kind().ends_with(e))
            })
            .any(|p| p != node && self.call(p).is_some_and(|c| c.name.starts_with("assert")))
    }

    /// Where in `lambda` it last tells the test something.
    fn last_tell(&self, lambda: Node<'t>) -> Option<usize> {
        let (start, end) = (lambda.start_byte(), lambda.end_byte());
        let from = self.tells.partition_point(|t| t.node.start_byte() < start);
        let until = self.tells.partition_point(|t| t.node.start_byte() < end);
        if from == until {
            return None;
        }
        let own = takes(lambda, self.source);
        self.tells[from..until]
            .iter()
            .rev()
            .take(4096)
            .filter(|t| {
                if own.contains(&t.name)
                    // Run whether the assertion held or not.
                    || self
                        .links
                        .ancestors(t.node)
                        .take_while(|p| *p != lambda)
                        .any(|p| matches!(p.kind(), "finally_clause" | "finally_block"))
                    || self.is_asserted(t.node)
                {
                    return false;
                }
                let declared = self.declared.get(t.name).and_then(|d| {
                    let i = d.partition_point(|x| x.at < t.node.start_byte());
                    d[..i].last().map(|x| x.at)
                });
                let method = self.method(lambda);
                match (declared, method) {
                    (Some(at), _) if at >= start => false,
                    // The test's own variable: read once this ran?
                    (Some(at), Some(m))
                        if at >= m.start_byte()
                            && m.child_by_field_name("body")
                                .or_else(|| {
                                    named(m).into_iter().find(|c| c.kind() == "function_body")
                                })
                                .is_some_and(|b| at >= b.start_byte()) =>
                    {
                        self.used_after(t.name, lambda)
                    }
                    // A parameter, a field, or inherited.
                    _ => true,
                }
            })
            .map(|t| t.node.end_byte())
            .max()
    }
}
