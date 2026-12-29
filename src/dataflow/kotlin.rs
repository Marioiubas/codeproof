//! Kotlin test data flow (CP009, CP012, CP013): JUnit 4/5 and
//! `kotlin.test` methods, and Kotest specs.
//!
//! A value is **production-derived** when it comes from a name the file
//! resolves to the repository's production code: through the symbol index
//! when the whole repository is analysed (`helpers.production`), and from
//! the file alone otherwise (its project imports, the class its test class
//! is named after, the classes it constructs). A value is **mocked** when a
//! stubbed MockK or Mockito mock returns it. Anything else that is not a
//! literal is unknown, and unknown abstains.

use super::*;
use crate::analyzer::common::Assertion;
use crate::analyzer::kotlin::{assertion_in, call_parts, written_callee};
use crate::walk::Links;

/// Runs CP009, CP012 and CP013 over the Kotlin tests the analyzer found.
pub fn analyze_kotlin_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    h: &helpers::FileHelpers,
    tests: &[DfTest<'_>],
    out: &mut FileAnalysis,
) {
    if tests.is_empty() {
        return;
    }
    let links = Links::new(root);
    let cx = Kt::new(root, &links, source, h);
    // Stubbing outside every test (set-up, property and field
    // initialisers) applies to all of them; stubbing inside a test, to
    // that test.
    let bodies: Vec<std::ops::Range<usize>> = tests
        .iter()
        .map(|t| t.body.start_byte()..t.body.end_byte())
        .collect();
    let placed = |list: &[(String, usize)]| {
        let positions: Vec<usize> = list.iter().map(|(_, pos)| *pos).collect();
        Placed::new(&positions, &bodies)
    };
    let (stubs_placed, real_placed) = (placed(&cx.stubs), placed(&cx.real));
    let members_positions: Vec<usize> = cx.members.iter().map(|(_, _, pos)| *pos).collect();
    let members_placed = Placed::new(&members_positions, &bodies);
    // By what they stand in: not looked for among all tests by each of them.
    let mut properties: Properties<'_> = Default::default();
    crate::walk::preorder(root, |n, _| {
        if n.kind() == "property_declaration"
            && let Some(scope) = links.parent(n)
        {
            properties.entry(scope.id()).or_default().push(n);
        }
        Visit::Descend
    });
    let mut unclear = BTreeSet::new();
    for (t, body) in tests.iter().zip(&bodies) {
        let mut st = St::default();
        let applies = |list: &[(String, usize)], placed: &Placed| -> BTreeSet<String> {
            placed
                .applying(body.clone())
                .map(|i| list[i].0.clone())
                .collect()
        };
        let real = applies(&cx.real, &real_placed);
        st.stubbed = applies(&cx.stubs, &stubs_placed)
            .into_iter()
            .filter(|m| !real.contains(m))
            .collect();
        for r in &real {
            st.spies.insert(r.clone(), BTreeSet::new());
        }
        for i in members_placed.applying(body.clone()) {
            let (m, member, _) = &cx.members[i];
            if let Some(set) = st.spies.get_mut(m) {
                set.insert(member.clone());
            }
        }
        cx.seed_enclosing(t.node, &links, &properties, &mut st);
        collect_escaped(&cx, t.body, &links, &mut st.escaped);
        // The mocks of the class, unless its set-up may have asked them too, and
        // what they were told there.
        let open = cx.in_open(t.node.start_byte());
        let (mut fields, mut told) = (BTreeSet::new(), BTreeSet::new());
        if real.is_empty() && !open {
            fields.clone_from(&st.mocks);
            let of = members_placed
                .applying(body.clone())
                .map(|i| &cx.members[i]);
            told.extend(
                of.filter(|(m, ..)| fields.contains(m))
                    .map(|(m, member, _)| (m.clone(), member.clone())),
            );
        }
        st.own_questions = cx.own_questions(t.body, fields, told).unwrap_or_default();
        cx.body(t.body, &mut st);
        // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
        if st.budget.exceeded() {
            continue;
        }
        st.ignored_void(h);
        // `@Test(expected = E::class)`; an assertion the flow did not follow.
        if t.checked_outside
            || has_unseen_assertion(t.body, &st.flow, &|d| {
                cx.is_assertion(d) || written_callee(d, source).is_some_and(|c| h.asserts_at(&c, d))
            })
        {
            st.flow.ignored.clear();
        }
        report_flow(
            &st.flow,
            "Kotlin",
            assertion::Family::Kotlin,
            file,
            &t.name,
            source,
            out,
        );
        if cx.is_unclear(t.body, &st) {
            unclear.insert(t.node.start_position().row + 1);
        }
    }
    super::unclear::note(&unclear, out);
}

/// What the file tells about the names its tests use.
struct Kt<'a> {
    source: &'a str,
    h: &'a helpers::FileHelpers,
    /// Classes, objects and functions this file declares.
    declared: BTreeSet<String>,
    /// What it imports that is of no known library.
    imported: BTreeSet<String>,
    /// Names of production classes, objects and functions.
    production: BTreeSet<String>,
    /// Mocks given behaviour (`every { m.f() } returns x`,
    /// `whenever(m.f()).thenReturn(x)`) anywhere in the file.
    stubs: Vec<(String, usize)>,
    /// Mocks made to run their real code (`thenCallRealMethod()`,
    /// `answers { callOriginal() }`) anywhere in the file: where that
    /// applies, nothing they return is a stubbed value.
    real: Vec<(String, usize)>,
    /// The members those stubs give behaviour: (mock, member, position).
    members: Vec<(String, String, usize)>,
    /// What the set-up of each class does, by the class's body.
    set_up: std::collections::HashMap<usize, SetUp>,
    /// Where the outermost classes are whose set-up is [`SetUp::open`].
    open: Vec<std::ops::Range<usize>>,
    /// What [`Kt::seed_enclosing`] found (the environment and the mocks),
    /// by the mocks stubbed where the test runs and the innermost scope
    /// around it (which fixes the scopes around that).
    seeds: std::cell::RefCell<BTreeMap<BTreeSet<String>, std::collections::HashMap<usize, Seed>>>,
    /// Chain walks of [`assertion_in`], shared across the file's nodes.
    chains: crate::analyzer::common::ChainMemo,
}

/// What the `@BeforeEach` functions of a class do.
#[derive(Default)]
struct SetUp {
    /// The properties they give a mock: `repo = mockk()`.
    made: BTreeSet<String>,
    /// They do more than make mocks and tell them what to answer, or may: the
    /// class extends another. What a mock was asked is then not known.
    open: bool,
}

/// How deep the scopes are nested of which each has its seed kept.
const KEPT_SCOPES: usize = 32;

/// The properties of each scope, by its node.
type Properties<'t> = std::collections::HashMap<usize, Vec<Node<'t>>>;

/// The environment and the mocks a test starts from, and whether working
/// them out went past the depth bound (see [`MAX_EVAL_DEPTH`]).
type Seed = (BTreeMap<String, ValueOrigin>, BTreeSet<String>, bool);

#[derive(Default)]
struct St<'a> {
    env: BTreeMap<String, ValueOrigin>,
    /// Names bound to a MockK or Mockito mock.
    mocks: BTreeSet<String>,
    /// Locals mutated or handed to other code: a constant they were
    /// initialised with may no longer be their value.
    escaped: BTreeSet<String>,
    /// Mocks given behaviour where this test runs: in its own body, or
    /// outside every test (set-up methods, property initialisers).
    stubbed: BTreeSet<String>,
    /// Mocks running their real code where this test runs, with the
    /// members stubbed there: only those return stubbed values.
    spies: BTreeMap<String, BTreeSet<String>>,
    /// Every name bound so far, in order (see the branch statements).
    bound: Vec<String>,
    /// The calls the test has given a value of its own, as they are written
    /// (see [`Kt::written`]). After any statement that is not a declaration,
    /// a stub or an assertion they may answer something else.
    given: BTreeSet<String>,
    /// See [`Kt::own_questions`].
    own_questions: BTreeSet<usize>,
    flow: Flow<'a>,
    budget: Budget,
}

impl St<'_> {
    /// A call to a function declared with no return value discards nothing.
    fn ignored_void(&mut self, h: &helpers::FileHelpers) {
        self.flow.ignored.retain(|(call, sym, _)| {
            let base = sym.rsplit('.').next().unwrap_or(sym);
            !h.nothing_at(base, *call)
        });
    }
}

/// Packages whose classes and functions are libraries, never the code
/// under test.
const LIBRARY_PACKAGES: &[&str] = &[
    "kotlin",
    "kotlinx",
    "java",
    "javax",
    "jakarta",
    "android",
    "androidx",
    "org.junit",
    "junit",
    "io.mockk",
    "io.kotest",
    "org.mockito",
    "com.nhaarman",
    "org.assertj",
    "org.hamcrest",
    "com.google",
    "strikt",
    "io.strikt",
    "org.jetbrains",
    "org.spekframework",
    "org.springframework",
    "org.testcontainers",
    "org.opentest4j",
    "app.cash",
    "com.squareup",
    "okhttp3",
    "retrofit2",
    "io.reactivex",
    "reactor",
    "com.fasterxml",
    "org.slf4j",
    "io.ktor",
    "org.json",
    "net.bytebuddy",
];

fn is_library_import(path: &str) -> bool {
    LIBRARY_PACKAGES
        .iter()
        .any(|p| path == *p || path.starts_with(&format!("{p}.")))
}

/// Classes of the standard library and common libraries: constructing one
/// is not calling the code under test.
const LIBRARY_TYPES: &[&str] = &[
    "String",
    "StringBuilder",
    "Int",
    "Long",
    "Double",
    "Float",
    "Boolean",
    "Char",
    "Byte",
    "Short",
    "Any",
    "Unit",
    "Pair",
    "Triple",
    "Regex",
    "Exception",
    "RuntimeException",
    "IllegalStateException",
    "IllegalArgumentException",
    "UnsupportedOperationException",
    "NoSuchElementException",
    "IndexOutOfBoundsException",
    "NullPointerException",
    "Error",
    "Throwable",
    "ArrayList",
    "HashMap",
    "HashSet",
    "LinkedHashMap",
    "LinkedHashSet",
    "TreeMap",
    "TreeSet",
    "ArrayDeque",
    "File",
    "BigDecimal",
    "BigInteger",
    "Thread",
    "Random",
    "Object",
    "CountDownLatch",
    "AtomicInteger",
    "AtomicLong",
    "AtomicBoolean",
    "AtomicReference",
    "ByteArray",
    "IntArray",
    "CharArray",
    "Array",
    "Mutex",
    "Locale",
    "Date",
    "URI",
    "URL",
];

/// Standard-library functions whose result is built only from their
/// arguments.
const PURE_FUNCTIONS: &[&str] = &[
    "listOf",
    "setOf",
    "mapOf",
    "arrayOf",
    "mutableListOf",
    "mutableSetOf",
    "mutableMapOf",
    "hashMapOf",
    "hashSetOf",
    "linkedMapOf",
    "linkedSetOf",
    "arrayListOf",
    "sequenceOf",
    "listOfNotNull",
    "setOfNotNull",
    "emptyList",
    "emptySet",
    "emptyMap",
    "emptyArray",
    "intArrayOf",
    "longArrayOf",
    "doubleArrayOf",
    "floatArrayOf",
    "charArrayOf",
    "booleanArrayOf",
    "byteArrayOf",
    "minOf",
    "maxOf",
    "Pair",
    "Triple",
    "String",
    "Regex",
    "BigDecimal",
    "BigInteger",
];

/// Methods and properties whose result, on a constant, is a constant.
const PURE_METHODS: &[&str] = &[
    "length",
    "size",
    "isEmpty",
    "isNotEmpty",
    "isBlank",
    "isNotBlank",
    "uppercase",
    "lowercase",
    "toUpperCase",
    "toLowerCase",
    "trim",
    "substring",
    "toString",
    "toInt",
    "toLong",
    "toDouble",
    "toFloat",
    "toBigDecimal",
    "toList",
    "toSet",
    "toMap",
    "toMutableList",
    "toTypedArray",
    "first",
    "last",
    "get",
    "getOrNull",
    "contains",
    "containsKey",
    "startsWith",
    "endsWith",
    "plus",
    "minus",
    "times",
    "div",
    "rem",
    "compareTo",
    "equals",
    "format",
    "repeat",
    "reversed",
    "sorted",
    "sum",
    "count",
    "split",
    "replace",
    "padStart",
    "padEnd",
    "take",
    "drop",
    "keys",
    "values",
    "entries",
    "indexOf",
    "toCharArray",
    "toByteArray",
    "lines",
    "abs",
];

/// Assertion functions of the standard library and test libraries
/// (JUnit, `kotlin.test`, AssertJ, Truth, Hamcrest, Strikt, assertk,
/// Kotest, MockK).
const LIBRARY_ASSERTIONS: &[&str] = &[
    "assertEquals",
    "assertNotEquals",
    "assertTrue",
    "assertFalse",
    "assertNull",
    "assertNotNull",
    "assertSame",
    "assertNotSame",
    "assertThat",
    "assertContentEquals",
    "assertIs",
    "assertIsNot",
    "assertArrayEquals",
    "assertIterableEquals",
    "assertLinesMatch",
    "assertContains",
    "assertWithMessage",
    "assertAbout",
    "assertFailsWith",
    "assertFails",
    "assertThrows",
    "assertDoesNotThrow",
    "assertTimeout",
    "assertTimeoutPreemptively",
    "assertAll",
    "assertSoftly",
    "assertInstanceOf",
    "assertThatThrownBy",
    "assertThatCode",
    "assertThatExceptionOfType",
    "assert",
    "check",
    "require",
    "checkNotNull",
    "requireNotNull",
    "expectThat",
    "expectThrows",
    "expectCatching",
    "expect",
    "shouldThrow",
    "shouldThrowAny",
    "shouldThrowExactly",
    "shouldNotThrow",
    "shouldNotThrowAny",
    "verify",
    "coVerify",
    "verifyAll",
    "verifyOrder",
    "verifySequence",
    "coVerifyAll",
    "coVerifyOrder",
    "confirmVerified",
    "verifyNoInteractions",
    "verifyNoMoreInteractions",
    "verifyZeroInteractions",
];

/// Calls whose trailing lambda runs in place, as part of the test.
const INLINE_SCOPES: &[&str] = &[
    "runBlocking",
    "runTest",
    "run",
    "coroutineScope",
    "supervisorScope",
    "withContext",
    "with",
    "apply",
    "also",
    "let",
    "use",
    "repeat",
    "forEach",
    "forEachIndexed",
    "onEach",
    "assertSoftly",
    "assertAll",
    "all",
];

/// Calls that give a mock behaviour or manage mocks: never production
/// calls.
const STUBBING: &[&str] = &[
    "every",
    "coEvery",
    "whenever",
    "when",
    "given",
    "doReturn",
    "doThrow",
    "doAnswer",
    "doNothing",
    "doCallRealMethod",
    "justRun",
    "coJustRun",
    "mockkStatic",
    "mockkObject",
    "mockkConstructor",
    "unmockkAll",
    "unmockkStatic",
    "unmockkObject",
    "clearMocks",
    "clearAllMocks",
    "init",
    "openMocks",
    "initMocks",
];

/// `verify { … }` and its kind: how a mock was called.
pub(super) fn asks_a_mock(name: &str) -> bool {
    ["verify", "coVerify", "confirmVerified"]
        .iter()
        .any(|p| name.starts_with(p))
}

/// `verify(exactly = 1)` of `verify(exactly = 1) { … }`, which the grammar
/// takes for a call of what the first gives back.
fn asked<'t>(n: Node<'t>, source: &str) -> Node<'t> {
    let of = n.child(0).filter(|_| n.kind() == "call_expression");
    of.filter(|c| call_parts(*c, source).is_some_and(|(f, r)| r.is_none() && asks_a_mock(f)))
        .unwrap_or(n)
}

/// The name that an assignment sets, and whether it sets it to a mock.
fn assigned(n: Node<'_>, source: &str) -> (Option<String>, bool) {
    let mut w = n.walk();
    let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
    let (Some(l), Some(r)) = (kids.first(), kids.last()) else {
        return (None, false);
    };
    let name = node_text(*l, source).trim();
    let name = name.strip_prefix("this.").unwrap_or(name);
    (Some(name.to_string()), is_mock_creation(*r, source))
}

/// See [`SetUp`].
fn set_up_of<'t>(class_body: Node<'t>, links: &Links<'t>, source: &str) -> SetUp {
    // What only makes mocks, or tells them something.
    const TELLS: &[&str] = &[
        "clearAllMocks",
        "clearMocks",
        "coEvery",
        "every",
        "given",
        "initMocks",
        "init",
        "openMocks",
        "reset",
        "unmockkAll",
        "when",
        "whenever",
    ];
    let mut of = SetUp::default();
    let mut above = links.parent(class_body).into_iter().flat_map(children_of);
    of.open = above.any(|c| c.kind() == "delegation_specifiers");
    for f in children_of(class_body).filter(|f| f.kind() == "function_declaration") {
        let marks = annotations_of(f, source);
        let sets_up = marks.iter().any(|a| a.starts_with("Before"));
        let body = children_of(f).find(|c| c.kind() == "function_body");
        for s in body.filter(|_| sets_up).map(statements).unwrap_or_default() {
            if s.kind() == "assignment" {
                match assigned(s, source) {
                    (Some(name), true) => drop(of.made.insert(name)),
                    // `service = PriceService(repo)` asks a mock nothing.
                    _ => {
                        let made = children_of(s).last().and_then(|v| call_parts(v, source));
                        of.open |= !made.is_some_and(|(name, on)| {
                            on.is_none() && name.starts_with(char::is_uppercase)
                        });
                    }
                }
                continue;
            }
            let mut first = s;
            while let Some(c) = first
                .named_child(0)
                .filter(|_| first.kind() != "call_expression")
            {
                first = c;
            }
            let mut names = Vec::new();
            while let Some((name, _)) = call_parts(first, source) {
                names.push(name.trim_matches('`').to_string());
                let Some(on) = first.child(0).and_then(|f| f.child(0)) else {
                    break;
                };
                first = on;
            }
            of.open |= !names.last().is_some_and(|n| TELLS.contains(&n.as_str()));
        }
    }
    of
}

/// Whether a `verify` asks for another number of calls than one.
fn counts(question: Node<'_>, source: &str) -> bool {
    let text = node_text(question, source);
    let head = text.split('{').next().unwrap_or(text);
    let has = |all: &[&str]| all.iter().any(|w| head.contains(w));
    has(&["exactly", "times(", "atLeast", "atMost", "inverse"])
        && !has(&["exactly = 1)", "times(1)", "atLeastOnce"])
}

fn children_of(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut w = n.walk();
    let all: Vec<Node<'_>> = n.named_children(&mut w).collect();
    all.into_iter()
}

/// Calls creating a mock (not a spy: a spy runs the real code).
fn is_mock_creation(n: Node<'_>, source: &str) -> bool {
    // `mock(T::class.java, CALLS_REAL_METHODS)` runs the real code.
    if n.kind() == "call_expression" && node_text(n, source).contains("CALLS_REAL_METHODS") {
        return false;
    }
    match call_parts(n, source) {
        Some((name, None)) => matches!(name, "mockk" | "mock" | "mockkClass"),
        Some((name, Some(recv))) => {
            name == "mock" && matches!(recv, "Mockito" | "org.mockito.Mockito")
        }
        None => false,
    }
}

/// The local or property a receiver chain starts from (`repo` for
/// `repo.find(1).name`, `this.repo.find(1)`, `repo!!.find(1)`).
fn root_ident(n: Node<'_>, source: &str) -> Option<String> {
    let mut n = n;
    while crate::walk::count(1) {
        match n.kind() {
            "identifier" => return Some(node_text(n, source).trim().trim_matches('`').to_string()),
            "navigation_expression" => {
                let first = n.child(0)?;
                if first.kind() == "this_expression" {
                    let mut w = n.walk();
                    return n
                        .named_children(&mut w)
                        .find(|c| c.kind() == "identifier")
                        .map(|c| node_text(c, source).trim().to_string());
                }
                n = first;
            }
            "call_expression" | "parenthesized_expression" => n = n.child(0)?,
            "unary_expression" => n = n.child_by_field_name("argument")?,
            _ => return None,
        }
    }
    None
}

/// The expressions of a call's arguments, and its trailing lambda if any.
fn call_args<'t>(call: Node<'t>) -> (Vec<Node<'t>>, Option<Node<'t>>) {
    let mut args = Vec::new();
    let mut lambda = None;
    let mut w = call.walk();
    for c in call.children(&mut w) {
        match c.kind() {
            "value_arguments" => {
                let mut w2 = c.walk();
                for a in c.named_children(&mut w2) {
                    if a.kind() == "value_argument" {
                        // `name = value`: the value is the last child.
                        let mut w3 = a.walk();
                        if let Some(v) = a.named_children(&mut w3).last() {
                            args.push(v);
                        }
                    }
                }
            }
            "annotated_lambda" => lambda = Some(c),
            _ => {}
        }
    }
    (args, lambda)
}

/// The statements of a block, a lambda or a function body.
fn statements(n: Node<'_>) -> Vec<Node<'_>> {
    let mut n = n;
    loop {
        match n.kind() {
            "function_body" => match n.named_child(0) {
                Some(b) if b.kind() == "block" => n = b,
                Some(e) => return vec![e],
                None => return Vec::new(),
            },
            "annotated_lambda" => match n.named_child(0) {
                Some(l) => n = l,
                None => return Vec::new(),
            },
            "control_structure_body" => {
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
                match kids.as_slice() {
                    [b] if b.kind() == "block" => n = *b,
                    _ => return kids,
                }
            }
            _ => {
                let mut w = n.walk();
                return n
                    .named_children(&mut w)
                    .filter(|c| !matches!(c.kind(), "lambda_parameters" | "label"))
                    .collect();
            }
        }
    }
}

/// The parts of a statement that run as code: the statements of a block,
/// every branch of an `if` (a block or a single statement), the body of a
/// loop, the body of each `when` entry, and the blocks of a `try`.
/// Conditions, subjects and loop variables are left out.
fn named_after<'t>(tok: &str, kids: &[Node<'t>]) -> Vec<Node<'t>> {
    kids.iter()
        .skip_while(|c| c.kind() != tok)
        .filter(|c| c.is_named() && c.kind() != "comment")
        .copied()
        .collect()
}

fn branch_parts(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    let kids: Vec<Node<'_>> = n.children(&mut w).collect();
    match n.kind() {
        "block" => kids.into_iter().filter(|c| c.is_named()).collect(),
        "try_expression" => kids
            .into_iter()
            .filter(|c| matches!(c.kind(), "block" | "catch_block" | "finally_block"))
            .collect(),
        "if_expression" | "for_statement" | "while_statement" => named_after(")", &kids)
            .into_iter()
            .filter(|c| n.child_by_field_name("condition") != Some(*c))
            .collect(),
        "do_while_statement" => kids
            .into_iter()
            .take_while(|c| c.kind() != "while")
            .filter(|c| c.is_named() && c.kind() != "comment")
            .collect(),
        "when_expression" => kids
            .into_iter()
            .filter(|c| c.kind() == "when_entry")
            .flat_map(|e| {
                let mut w2 = e.walk();
                let parts: Vec<Node<'_>> = e.children(&mut w2).collect();
                named_after("->", &parts)
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The declared names and the initial value of a `val`/`var`.
fn property_parts<'t>(p: Node<'t>, source: &str) -> (Vec<String>, Option<Node<'t>>) {
    let mut names = Vec::new();
    let mut value = None;
    let mut after_eq = false;
    let mut w = p.walk();
    for c in p.children(&mut w) {
        match c.kind() {
            "variable_declaration" => {
                let mut w2 = c.walk();
                if let Some(id) = c.named_children(&mut w2).find(|x| x.kind() == "identifier") {
                    names.push(node_text(id, source).trim().trim_matches('`').to_string());
                }
            }
            "multi_variable_declaration" => {
                let mut w2 = c.walk();
                for v in c.named_children(&mut w2) {
                    let mut w3 = v.walk();
                    if let Some(id) = v.named_children(&mut w3).find(|x| x.kind() == "identifier") {
                        names.push(node_text(id, source).trim().to_string());
                    }
                }
            }
            "=" => after_eq = true,
            _ if after_eq && c.is_named() && value.is_none() => value = Some(c),
            _ => {}
        }
    }
    (names, value)
}

fn annotations_of(p: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = p.walk();
    for c in p.children(&mut w) {
        if c.kind() == "modifiers" {
            let mut w2 = c.walk();
            for a in c.children(&mut w2) {
                if a.kind() == "annotation" {
                    let t = node_text(a, source).trim().trim_start_matches('@');
                    let name = t.split(['(', ' ']).next().unwrap_or(t);
                    out.push(name.rsplit('.').next().unwrap_or(name).to_string());
                }
            }
        }
    }
    out
}

fn is_val(p: Node<'_>) -> bool {
    let mut w = p.walk();
    p.children(&mut w).any(|c| c.kind() == "val")
}

/// Matchers whose result is built from their arguments
/// (`x shouldBe beGreaterThan(3)`, `assertThat(x, is(3))`).
fn is_matcher_name(name: &str) -> bool {
    name.starts_with("be")
        || name.starts_with("have")
        || name.starts_with("contain")
        || name.starts_with("startWith")
        || name.starts_with("endWith")
        || matches!(
            name,
            "is" | "equalTo" | "not" | "greaterThan" | "lessThan" | "closeTo" | "hasSize"
        )
}

impl<'a> Kt<'a> {
    fn new<'t>(
        root: Node<'t>,
        links: &Links<'t>,
        source: &'a str,
        h: &'a helpers::FileHelpers,
    ) -> Self {
        let mut declared = BTreeSet::new();
        let mut imported = BTreeSet::new();
        let mut production = BTreeSet::new();
        let mut stubs = Vec::new();
        let mut real = Vec::new();
        let mut members = Vec::new();
        let mut set_up: std::collections::HashMap<usize, SetUp> = Default::default();
        let mut set_again: BTreeSet<String> = BTreeSet::new();
        let mut open: Vec<std::ops::Range<usize>> = Vec::new();
        let all = crate::analyzer::common::descendants(root);
        for n in &all {
            match n.kind() {
                "class_declaration" | "object_declaration" | "function_declaration" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        let name = node_text(name, source).trim().trim_matches('`');
                        declared.insert(name.to_string());
                        // `CalculatorTest` tests `Calculator`.
                        if !h.production_indexed && n.kind() == "class_declaration" {
                            for sfx in ["Tests", "Test", "Spec", "IT"] {
                                if let Some(base) = name.strip_suffix(sfx)
                                    && base.starts_with(|c: char| c.is_ascii_uppercase())
                                {
                                    production.insert(base.to_string());
                                    break;
                                }
                            }
                        }
                    }
                }
                // A property set to anything but a mock may be the code: in
                // whichever class of the file, not to climb from each.
                "assignment" => {
                    if let (Some(name), false) = assigned(*n, source) {
                        set_again.insert(name);
                    }
                }
                "class_body" => {
                    let of = set_up_of(*n, links, source);
                    if of.open {
                        open.push(n.byte_range());
                    }
                    if !of.made.is_empty() {
                        set_up.insert(n.id(), of);
                    }
                }
                "import" => {
                    let mut w = n.walk();
                    let kids: Vec<Node<'_>> = n.children(&mut w).collect();
                    if kids.iter().any(|c| c.kind() == "*") {
                        continue;
                    }
                    let Some(q) = kids.iter().find(|c| c.kind() == "qualified_identifier") else {
                        continue;
                    };
                    let path: String = node_text(*q, source)
                        .chars()
                        .filter(|c| !c.is_whitespace() && *c != '`')
                        .collect();
                    if is_library_import(&path) {
                        continue;
                    }
                    let alias = kids
                        .iter()
                        .skip_while(|c| c.kind() != "as")
                        .find(|c| c.kind() == "identifier")
                        .map(|a| node_text(*a, source).trim().to_string());
                    let last = path.rsplit('.').next().unwrap_or(&path).to_string();
                    let name = alias.unwrap_or(last);
                    if !h.production_indexed {
                        production.insert(name.clone());
                    }
                    imported.insert(name);
                }
                "call_expression" => {
                    if !h.production_indexed
                        && let Some((name, None)) = call_parts(*n, source)
                        && name.starts_with(|c: char| c.is_ascii_uppercase())
                        && !LIBRARY_TYPES.contains(&name)
                        && !PURE_FUNCTIONS.contains(&name)
                        && !crate::analyzer::common::is_mock_name(name)
                    {
                        production.insert(name.to_string());
                    }
                    let mut names = BTreeSet::new();
                    collect_stubbed(*n, links, source, &mut names);
                    // `thenCallRealMethod()`, `answers { callOriginal() }`,
                    // `doCallRealMethod()`: the mock runs real code, so
                    // nothing it returns is known to be stubbed.
                    if names.is_empty() {
                        continue;
                    }
                    if calls_real_method(*n, links, source) {
                        real.extend(names.into_iter().map(|m| (m, n.start_byte())));
                    } else {
                        stubs.extend(names.into_iter().map(|m| (m, n.start_byte())));
                        members.extend(
                            stubbed_members(*n, links, source)
                                .into_iter()
                                .map(|(r, m)| (r, m, n.start_byte())),
                        );
                    }
                }
                _ => {}
            }
        }
        if h.production_indexed {
            production = h.production.clone();
        }
        production.retain(|n| !declared.contains(n));
        open.sort_unstable_by_key(|o| o.start);
        open.dedup_by(|inner, o| inner.end <= o.end);
        for of in set_up.values_mut() {
            of.made.retain(|name| !set_again.contains(name));
        }
        Kt {
            source,
            h,
            declared,
            imported,
            production,
            stubs,
            real,
            members,
            set_up,
            open,
            seeds: Default::default(),
            chains: Default::default(),
        }
    }

    /// Whether what is at `at` is in a class whose set-up is open.
    fn in_open(&self, at: usize) -> bool {
        let i = self.open.partition_point(|o| o.start <= at);
        i > 0 && at < self.open[i - 1].end
    }

    /// The properties of the classes, specs and groups around a test:
    /// production objects and mocks it can use. Only `val`s initialised
    /// with a production object or a mock, or annotated as mocks, are
    /// read; anything else stays unknown.
    fn seed_enclosing<'t>(
        &self,
        test: Node<'t>,
        links: &Links<'t>,
        properties: &Properties<'t>,
        st: &mut St<'_>,
    ) {
        // The seed depends only on the scopes and on which mocks are
        // stubbed. The scopes are read outermost first, each from the
        // seed of the scopes around it: a scope's seed is worked out once
        // (per behaviour) and extended for the scopes nested in it, not
        // worked out again from the top for every test.
        let mut behaviour = st.stubbed.clone();
        for (spy, members) in &st.spies {
            behaviour.insert(format!("\0{spy}"));
            behaviour.extend(members.iter().map(|m| format!("\0{spy}.{m}")));
        }
        // The scopes still to read, innermost first, up to the nearest
        // one already seeded.
        let mut pending: Vec<Node<'t>> = Vec::new();
        let start = {
            let seeds = self.seeds.borrow();
            let known = seeds.get(&behaviour);
            let mut start = None;
            for p in links
                .ancestors(test)
                .filter(|p| matches!(p.kind(), "class_body" | "lambda_literal" | "block"))
            {
                if let Some(seed) = known.and_then(|k| k.get(&p.id())) {
                    start = Some(seed.clone());
                    break;
                }
                pending.push(p);
            }
            start
        };
        if let Some((env, mocks, too_deep)) = start {
            st.env = env;
            st.mocks = mocks;
            if too_deep {
                st.budget.abstain();
            }
        }
        // The seed of each scope is kept: of tests that each have a
        // `context` to themselves, all share the scope around those. Of the
        // scopes nested deeper than any that is written, only the last.
        for (i, scope) in pending.iter().rev().enumerate() {
            let own = properties.get(&scope.id());
            self.seed_scope(own.into_iter().flatten().copied(), st);
            let made = self.set_up.get(&scope.id()).map(|s| &s.made);
            st.mocks.extend(made.into_iter().flatten().cloned());
            if i < KEPT_SCOPES || i + 1 == pending.len() {
                let seed = (st.env.clone(), st.mocks.clone(), st.budget.exceeded());
                let mut seeds = self.seeds.borrow_mut();
                let known = seeds.entry(behaviour.clone()).or_default();
                known.insert(scope.id(), seed);
            }
        }
    }

    fn seed_scope<'t>(&self, properties: impl Iterator<Item = Node<'t>>, st: &mut St<'_>) {
        for p in properties {
            crate::walk::count(1);
            let (names, value) = property_parts(p, self.source);
            let anns = annotations_of(p, self.source);
            for name in &names {
                if anns.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "MockK" | "RelaxedMockK" | "Mock" | "MockBean" | "MockkBean"
                    )
                }) {
                    st.mocks.insert(name.clone());
                } else if anns
                    .iter()
                    .any(|a| matches!(a.as_str(), "InjectMockKs" | "InjectMocks"))
                {
                    st.env.insert(name.clone(), ValueOrigin::ProductionDerived);
                }
            }
            let Some(v) = value else { continue };
            if is_mock_creation(v, self.source) {
                st.mocks.extend(names);
                continue;
            }
            if !is_val(p) {
                continue;
            }
            let o = self.eval(v, st);
            if matches!(
                o,
                ValueOrigin::ProductionDerived | ValueOrigin::MockedProduction
            ) {
                for n in names {
                    st.env.insert(n, o);
                }
            }
        }
    }

    /// A block or lambda that runs in place but may run any number of
    /// times (`each`, `forEach`, `Assert.Multiple`): what it binds depends
    /// on the code that calls it.
    fn body_conditionally<'t>(&self, body: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let mark = st.bound.len();
        self.body(body, st);
        for name in st.bound.split_off(mark) {
            if let Some(cur) = st.env.get_mut(&name) {
                *cur = join_strict(*cur, ValueOrigin::Unknown);
            }
            st.bound.push(name);
        }
    }

    fn body<'t>(&self, body: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        for s in statements(body) {
            self.stmt(s, st);
        }
    }

    /// One statement, following nested statements within the test's
    /// [`Budget`].
    fn stmt<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        if !st.budget.enter() {
            return;
        }
        let known = st.given.is_empty()
            || self.stubs(n, st).is_some()
            || asks_a_mock(self.chain_names(n).last().map_or("", String::as_str))
            || (n.kind() == "property_declaration" || self.is_assertion(n)) && self.is_plain(n, st);
        if !known {
            st.given.clear();
        }
        if n.kind() == "property_declaration" && !st.given.is_empty() {
            // What holds the answer is known as that, and no more.
            let given = std::mem::take(&mut st.given);
            self.stmt_at(n, st);
            st.given = given;
            let (names, v) = property_parts(n, self.source);
            let is_given = v.is_some_and(|v| self.is_given(v, st));
            for name in names {
                match is_given {
                    true => st.given.insert(name),
                    false => st.given.remove(&name),
                };
            }
        } else {
            self.stmt_at(n, st);
        }
        if !known {
            st.given.clear();
        }
        st.budget.leave();
    }

    fn stmt_at<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        match n.kind() {
            "property_declaration" => {
                let (names, value) = property_parts(n, source);
                let Some(v) = value else {
                    for name in names {
                        st.bound.push(name.clone());
                        st.env.insert(name, ValueOrigin::Unknown);
                    }
                    return;
                };
                if is_mock_creation(v, source) {
                    for name in names {
                        st.env.remove(&name);
                        st.mocks.insert(name);
                    }
                    return;
                }
                // `val e = assertFailsWith<E> { … }`: an assertion whose
                // result is bound.
                let origin = if self.is_assertion(v) {
                    self.record_assertion(v, n, st);
                    ValueOrigin::Unknown
                } else {
                    self.eval(v, st)
                };
                for name in names {
                    st.mocks.remove(&name);
                    st.bound.push(name.clone());
                    st.env.insert(name, origin);
                }
            }
            "assignment" => {
                let op = n
                    .child_by_field_name("operator")
                    .map(|o| node_text(o, source).trim())
                    .unwrap_or("=");
                if let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) && l.kind() == "identifier"
                {
                    let name = node_text(l, source).trim().to_string();
                    let o = if op == "=" {
                        self.eval(r, st)
                    } else {
                        ValueOrigin::Unknown
                    };
                    st.bound.push(name.clone());
                    st.env.insert(name, o);
                }
            }
            "call_expression" | "infix_expression" | "binary_expression" => {
                self.expr_stmt(n, st);
            }
            "if_expression" | "for_statement" | "while_statement" | "do_while_statement"
            | "when_expression" | "try_expression" | "block" => {
                let before = st.env.clone();
                let bound_mark = st.bound.len();
                let ignored_before = st.flow.ignored.len();
                let has_catch = n.kind() == "try_expression" && {
                    let mut w = n.walk();
                    n.named_children(&mut w).any(|c| c.kind() == "catch_block")
                };
                let mut first_block = true;
                for c in branch_parts(n) {
                    match c.kind() {
                        "block" => self.body(c, st),
                        "catch_block" | "finally_block" => {
                            let mut w2 = c.walk();
                            let b = c.named_children(&mut w2).find(|x| x.kind() == "block");
                            if let Some(b) = b {
                                self.body(b, st);
                            }
                        }
                        _ => self.stmt(c, st),
                    }
                    // `try { call(); fail() } catch (e: E) { }`
                    // expects `call` to throw.
                    if has_catch && first_block && c.kind() == "block" {
                        st.flow.ignored.truncate(ignored_before);
                    }
                    if c.kind() == "block" {
                        first_block = false;
                    }
                }
                // A name bound under a condition, a loop or a `try` holds a
                // value that depends on which way the code under test went.
                for name in st.bound.split_off(bound_mark) {
                    let prev = before.get(&name).copied().unwrap_or(ValueOrigin::Unknown);
                    if let Some(cur) = st.env.get_mut(&name) {
                        *cur = join_strict(join_strict(prev, *cur), ValueOrigin::Unknown);
                    }
                    st.bound.push(name);
                }
            }
            _ => {}
        }
    }

    fn is_assertion(&self, n: Node<'_>) -> bool {
        matches!(assertion_in(n, self.source, &self.chains), Assertion::Yes)
            && !crate::analyzer::kotlin::is_hollow(n, self.source, self.h)
    }

    fn expr_stmt<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        let asked = asked(n, source);
        if asked.id() != n.id() || self.is_assertion(n) {
            self.record_assertion(asked, n, st);
            return;
        }
        if let Some(callee) = written_callee(n, source)
            && self.h.asserts_at(&callee, n)
        {
            self.record_unknown_assertion(n, st);
            return;
        }
        self.note_given(n, st);
        if n.kind() != "call_expression" {
            // `every { … } returns x`, `x shouldNotBe y` read above.
            if n.kind() == "infix_expression"
                && n.child(0)
                    .and_then(|l| call_parts(l, source))
                    .is_some_and(|(f, _)| STUBBING.contains(&f))
            {
                return;
            }
            return;
        }
        let Some((name, recv)) = call_parts(n, source) else {
            return;
        };
        // The chain's first call: `doReturn(x).whenever(m).f()`,
        // `whenever(m.f()).thenReturn(x)`.
        if self
            .chain_names(n)
            .iter()
            .any(|f| STUBBING.contains(&f.as_str()))
        {
            return;
        }
        let (_, lambda) = call_args(n);
        if let Some(l) = lambda {
            if INLINE_SCOPES.contains(&name) {
                self.body_conditionally(l, st);
                return;
            }
            if self.lambda_asserts(l) {
                self.record_unknown_assertion(n, st);
                return;
            }
        }
        if let Some(sym) = self.production_call(n, name, recv, st) {
            let mut ids = Vec::new();
            collect_identifiers(n, source, &mut ids);
            st.flow.ignored.push((n, sym, ids));
        }
    }

    /// Without a lambda, a call of a function of the test file, which may do
    /// anything, and a member of an answer, which may be an extension.
    fn is_plain(&self, n: Node<'_>, st: &St<'_>) -> bool {
        let mut plain = true;
        crate::walk::preorder(n, |c, _| {
            let known = |(f, r): (&str, Option<_>)| r.is_some() || !self.declared.contains(f);
            plain &= c.kind() != "lambda_literal"
                && (c.kind() != "call_expression" || call_parts(c, self.source).is_none_or(known))
                && (c.kind() != "navigation_expression"
                    || c.child(0).is_none_or(|of| !self.is_given(of, st))
                    || node_text(c, self.source).contains(".should"));
            if plain { Visit::Descend } else { Visit::Stop }
        });
        plain
    }

    /// `every { CALL } returns 7`, `whenever(CALL).thenReturn(7)`: the call,
    /// and whether it answers a value of the test's own from here on.
    fn stubs<'t>(&self, n: Node<'t>, st: &St<'_>) -> Option<(Option<Node<'t>>, bool)> {
        let source = self.source;
        let mut own = true;
        let mut cur = n;
        loop {
            if cur.kind() == "infix_expression" {
                let mut w = cur.walk();
                let kids: Vec<Node<'_>> = cur.named_children(&mut w).collect();
                let [l, op, r] = kids[..] else { return None };
                own &= node_text(op, source).trim() == "returns"
                    && self.eval(r, st) == ValueOrigin::LocalPure;
                cur = l;
                continue;
            }
            let (name, recv) = call_parts(cur, source)?;
            let (args, lambda) = call_args(cur);
            // `every { CALL }` by itself says nothing.
            let says = own && cur.id() != n.id();
            match (name.trim_matches('`'), recv) {
                ("every" | "coEvery", None) => {
                    let of = lambda.map(statements).unwrap_or_default();
                    return Some((of.first().copied().filter(|_| of.len() == 1), says));
                }
                ("whenever" | "when" | "given", _) => return Some((args.first().copied(), says)),
                (_, Some(_)) => {
                    let mut args = args.iter();
                    own &= matches!(name, "thenReturn" | "willReturn")
                        && args.all(|a| self.eval(*a, st) == ValueOrigin::LocalPure);
                    cur = cur.child(0)?.child(0)?;
                }
                _ => return None,
            }
        }
    }

    /// Whether `n` is a call that the test has answered, or holds that.
    fn is_given(&self, n: Node<'_>, st: &St<'_>) -> bool {
        let known = |n: String| st.given.contains(&n);
        !st.given.is_empty()
            && match n.kind() {
                "identifier" => known(node_text(n, self.source).trim().to_string()),
                _ => [false, true]
                    .into_iter()
                    .any(|anys| self.written(n, anys).is_some_and(known)),
            }
    }

    fn note_given(&self, n: Node<'_>, st: &mut St<'_>) {
        match self.stubs(n, st) {
            Some((Some(call), true)) => st.given.extend(self.written(call, false)),
            // Which calls run the real code again is not followed.
            Some(_) => st.given.clear(),
            None => {}
        }
    }

    /// A call as it is written: `repo.find(1)`, `getOrder(1)`, and
    /// `Repo().find(1)` for that of any `Repo`, however made; with `any()` in
    /// the place of each argument if `anys`.
    fn written(&self, call: Node<'_>, anys: bool) -> Option<String> {
        let (name, recv) = call_parts(call, self.source)?;
        let (args, None) = call_args(call) else {
            return None;
        };
        let on = match recv {
            None => String::new(),
            Some(r) => match call_parts(call.child(0)?.child(0)?, self.source) {
                Some(("anyConstructed", None)) => {
                    let class = r.trim().strip_prefix("anyConstructed<")?;
                    format!("{}().", class.strip_suffix(">()")?)
                }
                Some((c, None)) if c.starts_with(|c: char| c.is_ascii_uppercase()) => {
                    format!("{c}().")
                }
                Some(_) => return None,
                None => format!("{}.", r.trim()),
            },
        };
        let args = args.iter().map(|a| match anys {
            true => "any()",
            false => node_text(*a, self.source).trim(),
        });
        Some(format!(
            "{on}{name}({})",
            args.collect::<Vec<_>>().join(",")
        ))
    }

    /// The `verify` calls of a test that ask only how it called a mock itself.
    /// That is certain of a test that does nothing else: it makes mocks and
    /// tells them what to answer, calls them, and asserts what they answered.
    /// In any other, or where it calls something of a mock that it neither
    /// stubs nor asks for (which may be an extension of it), it is not known
    /// who called what.
    fn own_questions(
        &self,
        body: Node<'_>,
        fields: BTreeSet<String>,
        mut known: BTreeSet<(String, String)>,
    ) -> Option<BTreeSet<usize>> {
        let source = self.source;
        let mut mocks = fields.clone();
        let mut all = statements(body);
        // `= runTest { … }`
        while let [one] = all[..]
            && call_parts(one, source).is_some_and(|(f, _)| INLINE_SCOPES.contains(&f))
        {
            all = statements(call_args(one).1?);
        }
        let mut st = St::default();
        let (mut out, mut called) = (BTreeSet::new(), BTreeSet::new());
        for n in all {
            if n.kind() == "property_declaration" {
                let (names, v) = property_parts(n, source);
                match v? {
                    v if is_mock_creation(v, source) && self.is_plain(v, &st) => {
                        mocks.extend(names)
                    }
                    v if self.eval(v, &st) == ValueOrigin::LocalPure => {
                        let pure = names.into_iter().map(|n| (n, ValueOrigin::LocalPure));
                        st.env.extend(pure);
                    }
                    _ => return None,
                }
            } else if let Some((call, own)) = self.stubs(n, &st) {
                known.insert(self.called(call.filter(|_| own)?)?);
            } else if asks_a_mock(self.chain_names(asked(n, source)).last()?) {
                let asks = self.asks_of(n, &st)?;
                // How often a mock of the class is asked for may count what the
                // constructor of the code did: `val eager = Eager(repo)`.
                if asks.iter().any(|(on, _)| fields.contains(on)) && counts(n, source) {
                    return None;
                }
                if !asks.is_empty() && asks.is_subset(&called) {
                    out.insert(n.id());
                }
                known.extend(asks);
            } else {
                let mut w = n.walk();
                let parts = match self.is_assertion(n) {
                    false => vec![n],
                    true if !self.is_plain(n, &st) => return None,
                    // `repo.find(1) shouldBe 7`
                    true if n.kind() == "infix_expression" => {
                        n.named_children(&mut w).step_by(2).collect()
                    }
                    true if call_parts(n, source)?.1.is_none() => call_args(n).0,
                    // `assertThat(repo.find(1)).isEqualTo(7)`
                    true => return None,
                };
                for part in parts {
                    if self.eval(part, &st) == ValueOrigin::LocalPure {
                        continue;
                    }
                    let (args, _) = call_args(part);
                    let mut args = args.into_iter();
                    if !args.all(|a| self.eval(a, &st) == ValueOrigin::LocalPure) {
                        return None;
                    }
                    called.insert(self.called(part)?);
                }
            }
        }
        let own = |(on, _): &(String, String)| mocks.contains(on);
        (called.is_subset(&known) && known.iter().all(own)).then_some(out)
    }

    /// Whether a test asserts what a mock answers and otherwise only how one
    /// was called, by whom is not known, and visibly calls no code itself.
    fn is_unclear(&self, body: Node<'_>, st: &St<'_>) -> bool {
        let (mut mocked, mut asks) = (false, false);
        for r in &st.flow.assertions {
            match r.origin {
                ValueOrigin::LocalPure => {}
                ValueOrigin::MockedProduction => mocked = true,
                _ if asks_a_mock(r.text) => asks = true,
                _ => return false,
            }
        }
        mocked
            && asks
            && !crate::analyzer::common::descendants(body)
                .into_iter()
                .any(|c| match call_parts(c, self.source) {
                    Some((f, None)) => {
                        let known = self.production.contains(f) || self.declared.contains(f);
                        known && !f.starts_with(|c: char| c.is_ascii_uppercase())
                    }
                    Some((_, Some(_))) => {
                        let on = c.child(0).and_then(|f| f.child(0));
                        on.is_some_and(|on| self.eval(on, st) == ValueOrigin::ProductionDerived)
                    }
                    None => false,
                })
    }

    /// `repo` and `find` of `repo.find(1)`.
    fn called(&self, call: Node<'_>) -> Option<(String, String)> {
        let (name, on) = call_parts(call, self.source)?;
        // `fun Repo.find(name: String)` is no member of the mock.
        let extends = self.declared.contains(name) || self.imported.contains(name);
        (call_args(call).1.is_none() && !extends).then_some(())?;
        Some((on?.trim().to_string(), name.to_string()))
    }

    /// What `verify { repo.find(1) }` asks for: the mocks and their members;
    /// `None` where what it compares with may be of the code.
    fn asks_of(&self, question: Node<'_>, st: &St<'_>) -> Option<BTreeSet<(String, String)>> {
        let source = self.source;
        let mut out = BTreeSet::new();
        // `verify(repo).find(1)`
        let mut member = None;
        for d in crate::analyzer::common::descendants(question) {
            let Some((f, recv)) = call_parts(d, source) else {
                continue;
            };
            let mut args = call_args(d).0;
            match recv {
                None if asks_a_mock(f) => {
                    let on = args.first().filter(|a| a.kind() == "identifier").copied();
                    if let Some(on) = on {
                        let on = node_text(on, source).trim().to_string();
                        out.insert((on, member.take()?));
                        args.remove(0);
                    }
                }
                None if matches!(f, "any" | "eq" | "times") || PURE_FUNCTIONS.contains(&f) => {}
                None => return None,
                Some(r) if asks_a_mock(r) => member = Some(f.to_string()),
                Some(_) => drop(out.insert(self.called(d)?)),
            }
            let known = |a: &Node<'_>| {
                call_parts(*a, source)
                    .is_some_and(|(f, r)| r.is_none() && matches!(f, "any" | "eq" | "times"))
                    || self.eval(*a, st) == ValueOrigin::LocalPure
            };
            if !args.iter().all(known) {
                return None;
            }
        }
        Some(out)
    }

    /// The names of the calls of a chain, outermost last.
    fn chain_names(&self, n: Node<'_>) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = Some(n);
        while let Some(c) = cur.filter(|c| c.kind() == "call_expression") {
            if let Some((f, _)) = call_parts(c, self.source) {
                out.push(f.to_string());
            }
            cur = c
                .child(0)
                .filter(|f| f.kind() == "navigation_expression")
                .and_then(|f| f.child(0));
        }
        out
    }

    fn lambda_asserts(&self, l: Node<'_>) -> bool {
        crate::analyzer::common::descendants(l)
            .into_iter()
            .any(|d| {
                self.is_assertion(d)
                    || written_callee(d, self.source).is_some_and(|c| self.h.asserts_at(&c, d))
            })
    }

    /// A discarded call to production code: a production function, or a
    /// method of a production object. Setters, builders and functions
    /// declared without a return value return nothing worth asserting.
    fn production_call(
        &self,
        n: Node<'_>,
        name: &str,
        recv: Option<&str>,
        st: &St<'_>,
    ) -> Option<String> {
        // A callback or configuration lambda: registered, not computed.
        let (args, lambda) = call_args(n);
        if is_side_effect_name(name)
            || lambda.is_some()
            || args
                .iter()
                .any(|a| matches!(a.kind(), "lambda_literal" | "callable_reference"))
        {
            return None;
        }
        match recv {
            None => (self.production.contains(name)
                && !name.starts_with(|c: char| c.is_ascii_uppercase()))
            .then(|| name.to_string()),
            Some(r) => {
                let callee = n.child(0)?;
                let recv_node = callee.child(0)?;
                if root_ident(recv_node, self.source).is_some_and(|m| st.mocks.contains(&m)) {
                    return None;
                }
                (self.eval(recv_node, st) == ValueOrigin::ProductionDerived)
                    .then(|| format!("{}.{name}", helpers::as_written(r)))
            }
        }
    }

    fn record_unknown_assertion<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let mut ids = Vec::new();
        collect_identifiers(n, self.source, &mut ids);
        st.flow.asserted_identifiers.extend(ids);
        st.flow.assertions.push(AssertionRecord {
            node: n,
            origin: ValueOrigin::Unknown,
            text: node_text(n, self.source).trim(),
        });
    }

    fn record_assertion<'t>(&self, n: Node<'t>, at: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        let names = self.chain_names(n);
        // `fail("…")`, `error("…")` fail unconditionally: no value is checked.
        if n.kind() == "call_expression"
            && names.len() == 1
            && matches!(names[0].as_str(), "fail" | "error" | "TODO")
        {
            return;
        }
        let mut ids = Vec::new();
        collect_identifiers(n, source, &mut ids);
        st.flow.asserted_identifiers.extend(ids);
        // A helper of the project's own (`assertLog()`, `assertParses("x")`)
        // checks whatever it computes from its arguments: unknown.
        let origin = if st.own_questions.contains(&at.id()) {
            ValueOrigin::MockedProduction
        } else if self.library_assertion(n) {
            self.assertion_origin(n, st)
        } else {
            ValueOrigin::Unknown
        };
        st.flow.assertions.push(AssertionRecord {
            node: at,
            origin,
            text: node_text(n, source).trim(),
        });
    }

    /// True when the chain starts from a value or from an assertion
    /// function of a test library.
    fn library_assertion(&self, n: Node<'_>) -> bool {
        if n.kind() != "call_expression" {
            return true;
        }
        let mut cur = n;
        loop {
            let next = cur
                .child(0)
                .filter(|f| f.kind() == "navigation_expression")
                .and_then(|f| f.child(0));
            match next {
                Some(c) if c.kind() == "call_expression" => cur = c,
                Some(_) => return true,
                None => break,
            }
        }
        match call_parts(cur, self.source) {
            Some((name, None)) => {
                !self.declared.contains(name)
                    && LIBRARY_ASSERTIONS.contains(&name.trim_matches('`'))
            }
            _ => true,
        }
    }

    /// What an assertion checks: every operand of its chain or infix
    /// matcher. A lambda subject (`assertFailsWith<E> { … }`) and mock
    /// verification (`verify { … }`) check behaviour, not a value: unknown.
    fn assertion_origin(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        match n.kind() {
            "infix_expression" => {
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
                match kids.as_slice() {
                    // `x shouldBe beGreaterThan(3)`: only the right side of
                    // a `should…` matcher is a matcher.
                    [l, op, r] => {
                        let right = if node_text(*op, source).trim().starts_with("should") {
                            self.eval_operand(*r, st)
                        } else {
                            self.eval(*r, st)
                        };
                        join_strict(self.eval(*l, st), right)
                    }
                    _ => ValueOrigin::Unknown,
                }
            }
            "call_expression" => {
                let mut out = ValueOrigin::LocalPure;
                let mut saw = false;
                let mut cur = n;
                loop {
                    let Some((name, _)) = call_parts(cur, source) else {
                        return ValueOrigin::Unknown;
                    };
                    if name.starts_with("verify")
                        || name.starts_with("coVerify")
                        || name == "confirmVerified"
                        || name.starts_with("expect") && name != "expectThat"
                    {
                        return ValueOrigin::Unknown;
                    }
                    let (args, lambda) = call_args(cur);
                    if lambda.is_some() {
                        return ValueOrigin::Unknown;
                    }
                    // Matcher position: the last argument of
                    // `assertThat(x, is(3))`, the arguments of `x.shouldBe(…)`.
                    // Elsewhere a call is a value, even one named like a
                    // matcher (`haversine(…)`, `best(xs)`).
                    let matcher_at = if name.starts_with("should") {
                        Some(0)
                    } else if matches!(name, "assertThat" | "expectThat" | "assumeThat")
                        && args.len() >= 2
                    {
                        Some(args.len() - 1)
                    } else {
                        None
                    };
                    for (i, a) in args.into_iter().enumerate() {
                        saw = true;
                        let o = if matcher_at.is_some_and(|m| i >= m) {
                            self.eval_operand(a, st)
                        } else {
                            self.eval(a, st)
                        };
                        out = join_strict(out, o);
                    }
                    let callee = cur.child(0);
                    match callee.filter(|c| c.kind() == "navigation_expression") {
                        Some(nav) => {
                            let recv = nav.child(0);
                            match recv {
                                Some(r) if r.kind() == "call_expression" => cur = r,
                                Some(r) => {
                                    saw = true;
                                    out = join_strict(out, self.eval(r, st));
                                    break;
                                }
                                None => break,
                            }
                        }
                        None => break,
                    }
                }
                if saw { out } else { ValueOrigin::Unknown }
            }
            _ => ValueOrigin::Unknown,
        }
    }

    /// An assertion operand: a matcher (`beGreaterThan(3)`) is built from
    /// its arguments.
    fn eval_operand(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        if !st.budget.enter() {
            return ValueOrigin::Unknown;
        }
        let o = self.operand(n, st);
        st.budget.leave();
        o
    }

    fn operand(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        if let Some((name, None)) = call_parts(n, self.source)
            && is_matcher_name(name)
            && !self.production.contains(name)
        {
            let (args, lambda) = call_args(n);
            if lambda.is_some() {
                return ValueOrigin::Unknown;
            }
            return args.into_iter().fold(ValueOrigin::LocalPure, |o, a| {
                join_strict(o, self.eval_operand(a, st))
            });
        }
        self.eval(n, st)
    }

    /// The origin of an expression. Iterative over operators, brackets,
    /// string templates, collection literals, branches and casts (see
    /// [`eval_joined`]); a receiver, a call and an infix call recurse
    /// within the test's [`Budget`].
    fn eval(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        eval_joined(&st.budget, n, join_strict, |n, work| {
            self.eval_step(n, st, work)
        })
    }

    /// One node of [`Kt::eval`]: its value, or [`ValueOrigin::LocalPure`]
    /// after pushing the operands whose join it is.
    fn eval_step<'t>(&self, n: Node<'t>, st: &St<'_>, work: &mut Vec<Node<'t>>) -> ValueOrigin {
        let source = self.source;
        match n.kind() {
            "number_literal" | "float_literal" | "character_literal" | "boolean_literal"
            | "null_literal" => ValueOrigin::LocalPure,
            "string_literal" | "multiline_string_literal" => {
                let mut spans = Vec::new();
                let mut parts = Vec::new();
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if c.kind() == "interpolation" {
                        spans.push(c.start_byte()..c.end_byte());
                        let mut w2 = c.walk();
                        parts.extend(c.named_children(&mut w2));
                    }
                }
                // A template the grammar did not parse as an interpolation
                // (`"v=$n"` comes out as plain content): its value is
                // unknown, whatever the parts.
                if has_unparsed_template(n, source, &spans) {
                    return ValueOrigin::Unknown;
                }
                work.extend(parts);
                ValueOrigin::LocalPure
            }
            "identifier" => {
                let name = node_text(n, source).trim().trim_matches('`');
                if matches!(name, "true" | "false" | "null") {
                    return ValueOrigin::LocalPure;
                }
                if st.mocks.contains(name) {
                    return ValueOrigin::Unknown;
                }
                if self.is_given(n, st) {
                    return ValueOrigin::MockedProduction;
                }
                if let Some(o) = st.env.get(name) {
                    if *o == ValueOrigin::LocalPure && st.escaped.contains(name) {
                        return ValueOrigin::Unknown;
                    }
                    return *o;
                }
                if self.production.contains(name) {
                    return ValueOrigin::ProductionDerived;
                }
                ValueOrigin::Unknown
            }
            "parenthesized_expression"
            | "binary_expression"
            | "unary_expression"
            | "range_expression"
            | "collection_literal"
            | "if_expression"
            | "control_structure_body"
            | "block" => {
                if n.kind() == "unary_expression"
                    && n.child_by_field_name("operator")
                        .is_some_and(|o| matches!(node_text(o, source), "++" | "--"))
                {
                    return ValueOrigin::Unknown;
                }
                let mut w = n.walk();
                work.extend(n.named_children(&mut w));
                ValueOrigin::LocalPure
            }
            "as_expression" => match n.child_by_field_name("left") {
                Some(l) => {
                    work.push(l);
                    ValueOrigin::LocalPure
                }
                None => ValueOrigin::Unknown,
            },
            "infix_expression" => {
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
                match kids.as_slice() {
                    [l, op, r]
                        if matches!(
                            node_text(*op, source).trim(),
                            "to" | "until"
                                | "downTo"
                                | "step"
                                | "and"
                                | "or"
                                | "xor"
                                | "shl"
                                | "shr"
                                | "ushr"
                        ) =>
                    {
                        work.extend([*l, *r]);
                        ValueOrigin::LocalPure
                    }
                    _ => ValueOrigin::Unknown,
                }
            }
            "navigation_expression" => {
                let Some(first) = n.child(0) else {
                    return ValueOrigin::Unknown;
                };
                if first.kind() == "this_expression" {
                    return root_ident(n, source)
                        .and_then(|p| st.env.get(&p).copied())
                        .unwrap_or(ValueOrigin::Unknown);
                }
                let recv = self.eval(first, st);
                let member = {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .filter(|c| c.kind() == "identifier")
                        .last()
                        .map(|c| node_text(c, source).trim())
                        .unwrap_or("")
                };
                match recv {
                    ValueOrigin::LocalPure if !PURE_METHODS.contains(&member) => {
                        ValueOrigin::Unknown
                    }
                    o => o,
                }
            }
            "call_expression" => self.eval_call(n, st),
            _ => ValueOrigin::Unknown,
        }
    }

    fn eval_call(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        let Some((name, recv)) = call_parts(n, source) else {
            return ValueOrigin::Unknown;
        };
        if self.is_given(n, st) {
            return ValueOrigin::MockedProduction;
        }
        let (args, lambda) = call_args(n);
        let join_args = |init: ValueOrigin| {
            if lambda.is_some() {
                return ValueOrigin::Unknown;
            }
            args.iter()
                .fold(init, |o, a| join_strict(o, self.eval(*a, st)))
        };
        if recv.is_none() {
            if is_mock_creation(n, source) {
                return ValueOrigin::Unknown;
            }
            if self.production.contains(name) {
                return ValueOrigin::ProductionDerived;
            }
            if PURE_FUNCTIONS.contains(&name) {
                return join_args(ValueOrigin::LocalPure);
            }
            return ValueOrigin::Unknown;
        }
        let Some(recv_node) = n.child(0).and_then(|c| c.child(0)) else {
            return ValueOrigin::Unknown;
        };
        // A call on the mock itself (`repo.find(1)`, `this.repo.find(1)`).
        let on_mock = recv_node.kind() == "identifier"
            || (recv_node.kind() == "navigation_expression"
                && recv_node
                    .child(0)
                    .is_some_and(|c| c.kind() == "this_expression"));
        if on_mock
            && let Some(root) = root_ident(recv_node, source)
            && st.mocks.contains(&root)
        {
            // A mock running its real code except where a member is stubbed.
            if let Some(members) = st.spies.get(&root) {
                return if members.contains(name) {
                    ValueOrigin::MockedProduction
                } else {
                    ValueOrigin::Unknown
                };
            }
            return if st.stubbed.contains(&root) {
                ValueOrigin::MockedProduction
            } else {
                ValueOrigin::Unknown
            };
        }
        match self.eval(recv_node, st) {
            ValueOrigin::ProductionDerived => ValueOrigin::ProductionDerived,
            ValueOrigin::MockedProduction => ValueOrigin::MockedProduction,
            ValueOrigin::LocalPure if PURE_METHODS.contains(&name) => {
                join_args(ValueOrigin::LocalPure)
            }
            _ => ValueOrigin::Unknown,
        }
    }
}

/// True when the string literal `n` holds a `$name` or `${…}` template
/// outside the interpolations the grammar parsed (`spans`). An escaped
/// `\$` in a plain string is text.
fn has_unparsed_template(n: Node<'_>, source: &str, spans: &[std::ops::Range<usize>]) -> bool {
    let start = n.start_byte();
    let bytes = node_text(n, source).as_bytes();
    let raw = n.kind() == "multiline_string_literal";
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !raw => i += 2,
            b'$' => {
                let next = bytes.get(i + 1).copied().unwrap_or(b' ');
                if (next == b'{'
                    || next == b'_'
                    || next == b'`'
                    || next.is_ascii_alphabetic()
                    || next >= 0x80)
                    && !spans.iter().any(|r| r.contains(&(start + i)))
                {
                    return true;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

/// The members a stubbing call gives behaviour, with the mock they belong
/// to: `every { m.f() }`, `whenever(m.f())`, `doReturn(x).whenever(m).f()`.
fn stubbed_members<'t>(n: Node<'t>, links: &Links<'t>, source: &str) -> Vec<(String, String)> {
    let Some((name, recv)) = call_parts(n, source) else {
        return Vec::new();
    };
    let member_of = |c: Node<'_>| -> Option<(String, String)> {
        let (f, _) = call_parts(c, source)?;
        let r = c
            .child(0)
            .filter(|x| x.kind() == "navigation_expression")?
            .child(0)?;
        Some((root_ident(r, source)?, f.trim_matches('`').to_string()))
    };
    let (args, lambda) = call_args(n);
    let mut out = Vec::new();
    match name.trim_matches('`') {
        "every" | "coEvery" if recv.is_none() => {
            if let Some(l) = lambda {
                out.extend(
                    crate::analyzer::common::descendants(l)
                        .into_iter()
                        .filter(|d| d.kind() == "call_expression")
                        .filter_map(member_of),
                );
            }
        }
        "whenever" | "when" | "given" => {
            for a in args {
                if let Some(m) = member_of(a) {
                    out.push(m);
                } else if let Some(root) = root_ident(a, source)
                    // `doReturn(x).whenever(m).f()`: the call made on it.
                    && let Some(c) = links
                        .parent(n)
                        .filter(|p| p.kind() == "navigation_expression")
                        .and_then(|p| links.parent(p))
                        .filter(|p| p.kind() == "call_expression")
                    && let Some((f, _)) = call_parts(c, source)
                {
                    out.push((root, f.to_string()));
                }
            }
        }
        _ => {}
    }
    out
}

/// True when the stubbing statement around `n` calls the real method
/// (`whenever(m.f()).thenCallRealMethod()`,
/// `every { m.f() } answers { callOriginal() }`, `doCallRealMethod()`).
fn calls_real_method<'t>(n: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    let mut top = n;
    while let Some(p) = links.parent(top) {
        if STATEMENT_PARENTS.contains(&p.kind())
            || matches!(p.kind(), "source_file" | "class_body" | "statements")
        {
            break;
        }
        top = p;
        if p.kind() == "property_declaration" {
            break;
        }
    }
    let t = node_text(top, source);
    t.contains("CallRealMethod") || t.contains("callOriginal") || t.contains("CALLS_REAL_METHODS")
}

/// Mocks given behaviour by this call: `every { m.f() }`, `coEvery`,
/// `whenever(m.f())`, `` `when`(m.f()) ``, `given(m.f())`,
/// `doReturn(x).whenever(m)`, and `mock<T> { on { … } }`.
fn collect_stubbed<'t>(n: Node<'t>, links: &Links<'t>, source: &str, out: &mut BTreeSet<String>) {
    let Some((name, recv)) = call_parts(n, source) else {
        return;
    };
    let name = name.trim_matches('`');
    let (args, lambda) = call_args(n);
    match name {
        "every" | "coEvery" if recv.is_none() => {
            if let Some(l) = lambda {
                for d in crate::analyzer::common::descendants(l) {
                    if d.kind() == "call_expression"
                        && let Some(c) = d.child(0).filter(|c| c.kind() == "navigation_expression")
                        && let Some(r) = c.child(0).and_then(|r| root_ident(r, source))
                    {
                        out.insert(r);
                    }
                }
            }
        }
        "whenever" | "when" | "given" => {
            for a in args {
                if let Some(r) = root_ident(a, source) {
                    out.insert(r);
                }
            }
        }
        "mock" | "mockk" if recv.is_none() && lambda.is_some() => {
            // `val m = mock<T> { on { f() } doReturn x }`: the property
            // that receives it.
            let mut p = links.parent(n);
            while let Some(x) = p {
                if x.kind() == "property_declaration" {
                    let (names, _) = property_parts(x, source);
                    out.extend(names);
                    break;
                }
                p = links.parent(x);
            }
        }
        _ => {}
    }
}

/// Setters, registrations and lifecycle calls: made for their effect.
fn is_side_effect_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "set",
        "add",
        "put",
        "clear",
        "close",
        "reset",
        "register",
        "init",
        "start",
        "stop",
        "shutdown",
        "dispose",
        "remove",
        "delete",
        "save",
        "store",
        "update",
        "insert",
        "write",
        "send",
        "publish",
        "emit",
        "subscribe",
        "flush",
        "print",
        "log",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
        || matches!(name, "forEach" | "forEachIndexed" | "onEach")
}

/// The local whose method is handed over: `seen` of `seen::add`.
fn referenced(n: Node<'_>, source: &str) -> Option<String> {
    let (of, _) = node_text(n, source).rsplit_once("::")?;
    matches!(n.kind(), "callable_reference" | "navigation_expression")
        .then(|| of.trim().trim_matches('`'))
        .filter(|of| !of.is_empty() && of.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .map(str::to_string)
}

/// Locals mutated or handed to other code within the test (see
/// [`St::escaped`]): increments, compound assignments, assignments inside
/// lambdas, call arguments and receivers of calls that are not assertions
/// or pure methods.
fn collect_escaped<'t>(cx: &Kt<'_>, body: Node<'t>, links: &Links<'t>, out: &mut BTreeSet<String>) {
    let source = cx.source;
    // (node, inside a lambda that may run later, inside an assertion)
    let mut stack = vec![(body, false, false)];
    while let Some((n, in_lambda, in_assert)) = stack.pop() {
        match n.kind() {
            // A lambda captures what it reads.
            "identifier" if in_lambda => {
                out.insert(node_text(n, source).trim().trim_matches('`').to_string());
            }
            "unary_expression" => {
                if n.child_by_field_name("operator")
                    .is_some_and(|o| matches!(node_text(o, source), "++" | "--"))
                    && let Some(r) = n
                        .child_by_field_name("argument")
                        .and_then(|a| root_ident(a, source))
                {
                    out.insert(r);
                }
            }
            "assignment" => {
                let op = n
                    .child_by_field_name("operator")
                    .map(|o| node_text(o, source).trim())
                    .unwrap_or("=");
                // An assignment the statement walk does not follow: in a
                // local or anonymous function, an object expression, or
                // inside an expression (`ok || run { hit = true }`).
                if (op != "=" || in_lambda || !assigned_in_place(n, body, links, source))
                    && let Some(r) = n
                        .child_by_field_name("left")
                        .and_then(|l| root_ident(l, source))
                {
                    out.insert(r);
                }
                // `bus.onEvent = seen::add`
                let given = n.child_by_field_name("right");
                out.extend(given.and_then(|r| referenced(r, source)));
            }
            // An assertion reads its operands.
            "call_expression" if !in_assert && !cx.is_assertion(n) => {
                let (args, _) = call_args(n);
                for a in args {
                    if a.kind() == "identifier" {
                        out.insert(node_text(a, source).trim().to_string());
                    }
                    out.extend(referenced(a, source));
                }
                if let Some((name, Some(_))) = call_parts(n, source)
                    && !PURE_METHODS.contains(&name)
                    && let Some(r) = n
                        .child(0)
                        .and_then(|c| c.child(0))
                        .and_then(|r| root_ident(r, source))
                {
                    out.insert(r);
                }
            }
            _ => {}
        }
        let assert = in_assert || cx.is_assertion(n);
        let nested = in_lambda
            || (n.kind() == "lambda_literal"
                && n.id() != body.id()
                && !runs_in_place(n, links, source));
        let mut w = n.walk();
        for c in n.children(&mut w) {
            stack.push((c, nested, assert));
        }
    }
}

/// True when the assignment `n` is a statement the statement walk of
/// `body` reaches: every node between them is a block, a branch or loop
/// statement, a `when` entry, a `try` part, or the lambda of a scope
/// function called as a statement.
/// Nodes whose children in code position are statements.
const STATEMENT_PARENTS: &[&str] = &[
    "block",
    "lambda_literal",
    "function_body",
    "when_entry",
    "if_expression",
    "for_statement",
    "while_statement",
    "do_while_statement",
];

fn assigned_in_place<'t>(n: Node<'t>, body: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    let mut cur = n;
    while let Some(p) = links.parent(cur) {
        if cur.id() == body.id() {
            return true;
        }
        let ok = match p.kind() {
            "block" | "function_body" | "catch_block" | "finally_block" | "when_entry" => true,
            "if_expression" | "while_statement" | "for_statement" | "do_while_statement" => {
                p.child_by_field_name("condition") != Some(cur)
            }
            "when_expression" | "try_expression" => cur.kind() != "when_subject",
            "lambda_literal" => p.id() == body.id() || runs_in_place(p, links, source),
            "annotated_lambda" => true,
            // The call owning an in-place lambda, itself a statement.
            "call_expression" => {
                cur.kind() == "annotated_lambda"
                    && links
                        .parent(p)
                        .is_some_and(|g| STATEMENT_PARENTS.contains(&g.kind()))
            }
            _ => false,
        };
        // A statement-level `if`/`when`/`try` (not one whose value is used).
        let ok = ok
            && (!matches!(
                p.kind(),
                "if_expression" | "when_expression" | "try_expression"
            ) || links
                .parent(p)
                .is_some_and(|g| STATEMENT_PARENTS.contains(&g.kind())));
        if !ok {
            return false;
        }
        cur = p;
    }
    false
}

/// A lambda passed to a scope function (`runTest { … }`, `x.apply { … }`)
/// runs in place.
fn runs_in_place<'t>(lambda: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    links
        .parent(lambda)
        .filter(|p| p.kind() == "annotated_lambda")
        .and_then(|p| links.parent(p))
        .and_then(|c| call_parts(c, source))
        .is_some_and(|(name, _)| INLINE_SCOPES.contains(&name))
}

fn collect_identifiers(n: Node<'_>, source: &str, out: &mut Vec<String>) {
    for d in crate::analyzer::common::descendants(n) {
        if d.kind() == "identifier" {
            let t = node_text(d, source).trim().to_string();
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
}
