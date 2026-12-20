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
use crate::analyzer::kotlin::{assertion_at, call_parts, written_callee};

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
    let cx = Kt::new(root, source, h);
    for t in tests {
        let mut st = St::default();
        let in_test =
            |pos: usize, body: &Node<'_>| (body.start_byte()..body.end_byte()).contains(&pos);
        st.stubbed = cx
            .stubs
            .iter()
            .filter(|(_, pos)| {
                in_test(*pos, &t.body) || !tests.iter().any(|o| in_test(*pos, &o.body))
            })
            .map(|(m, _)| m.clone())
            .collect();
        cx.seed_enclosing(t.node, &mut st);
        collect_escaped(&cx, t.body, &mut st.escaped);
        cx.body(t.body, &mut st);
        st.ignored_void(h);
        // `@Test(expected = E::class)`; an assertion the flow did not follow.
        if t.checked_outside
            || has_unseen_assertion(t.body, &st.flow, &|d| {
                cx.is_assertion(d)
                    || written_callee(d, source).is_some_and(|c| h.is_asserting_call(&c))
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
    }
}

/// What the file tells about the names its tests use.
struct Kt<'a> {
    source: &'a str,
    h: &'a helpers::FileHelpers,
    /// Classes, objects and functions this file declares.
    declared: BTreeSet<String>,
    /// Names of production classes, objects and functions.
    production: BTreeSet<String>,
    /// Mocks given behaviour (`every { m.f() } returns x`,
    /// `whenever(m.f()).thenReturn(x)`) anywhere in the file.
    stubs: Vec<(String, usize)>,
}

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
    /// Every name bound so far, in order (see the branch statements).
    bound: Vec<String>,
    flow: Flow<'a>,
}

impl St<'_> {
    /// A call to a function declared with no return value discards nothing.
    fn ignored_void(&mut self, h: &helpers::FileHelpers) {
        self.flow.ignored.retain(|(_, sym, _)| {
            let base = sym.rsplit('.').next().unwrap_or(sym);
            !h.returns_nothing(base)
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

/// Calls creating a mock (not a spy: a spy runs the real code).
fn is_mock_creation(n: Node<'_>, source: &str) -> bool {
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
    match n.kind() {
        "identifier" => Some(node_text(n, source).trim().trim_matches('`').to_string()),
        "navigation_expression" => {
            let first = n.child(0)?;
            if first.kind() == "this_expression" {
                let mut w = n.walk();
                return n
                    .named_children(&mut w)
                    .find(|c| c.kind() == "identifier")
                    .map(|c| node_text(c, source).trim().to_string());
            }
            root_ident(first, source)
        }
        "call_expression" | "parenthesized_expression" => root_ident(n.child(0)?, source),
        "unary_expression" => root_ident(n.child_by_field_name("argument")?, source),
        _ => None,
    }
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
    match n.kind() {
        "function_body" => match n.named_child(0) {
            Some(b) if b.kind() == "block" => statements(b),
            Some(e) => vec![e],
            None => Vec::new(),
        },
        "annotated_lambda" => n.named_child(0).map(|l| statements(l)).unwrap_or_default(),
        "control_structure_body" => {
            let mut w = n.walk();
            let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
            match kids.as_slice() {
                [b] if b.kind() == "block" => statements(*b),
                _ => kids,
            }
        }
        _ => {
            let mut w = n.walk();
            n.named_children(&mut w)
                .filter(|c| !matches!(c.kind(), "lambda_parameters" | "label"))
                .collect()
        }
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
    fn new(root: Node<'_>, source: &'a str, h: &'a helpers::FileHelpers) -> Self {
        let mut declared = BTreeSet::new();
        let mut production = BTreeSet::new();
        let mut stubs = Vec::new();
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
                "import" if !h.production_indexed => {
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
                    production.insert(alias.unwrap_or(last));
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
                    collect_stubbed(*n, source, &mut names);
                    stubs.extend(names.into_iter().map(|m| (m, n.start_byte())));
                }
                _ => {}
            }
        }
        if h.production_indexed {
            production = h.production.clone();
        }
        production.retain(|n| !declared.contains(n));
        Kt {
            source,
            h,
            declared,
            production,
            stubs,
        }
    }

    /// The properties of the classes, specs and groups around a test:
    /// production objects and mocks it can use. Only `val`s initialised
    /// with a production object or a mock, or annotated as mocks, are
    /// read; anything else stays unknown.
    fn seed_enclosing(&self, test: Node<'_>, st: &mut St<'_>) {
        let mut scopes = Vec::new();
        let mut cur = test.parent();
        while let Some(p) = cur {
            if matches!(p.kind(), "class_body" | "lambda_literal" | "block") {
                scopes.push(p);
            }
            cur = p.parent();
        }
        for scope in scopes.into_iter().rev() {
            let mut w = scope.walk();
            for p in scope.named_children(&mut w) {
                if p.kind() != "property_declaration" {
                    continue;
                }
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

    fn stmt<'t>(&self, n: Node<'t>, st: &mut St<'t>)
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
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    match c.kind() {
                        "block"
                        | "control_structure_body"
                        | "catch_block"
                        | "finally_block"
                        | "when_entry" => {
                            let target = if c.kind() == "when_entry" {
                                let mut w2 = c.walk();
                                c.named_children(&mut w2)
                                    .filter(|x| x.kind() == "control_structure_body")
                                    .last()
                            } else if matches!(c.kind(), "catch_block" | "finally_block") {
                                let mut w2 = c.walk();
                                c.named_children(&mut w2).find(|x| x.kind() == "block")
                            } else {
                                Some(c)
                            };
                            if let Some(t) = target {
                                self.body(t, st);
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
                        _ if n.kind() == "block" => self.stmt(c, st),
                        _ => {}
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
        matches!(assertion_at(n, self.source), Assertion::Yes)
    }

    fn expr_stmt<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        if self.is_assertion(n) {
            self.record_assertion(n, n, st);
            return;
        }
        if let Some(callee) = written_callee(n, source)
            && self.h.is_asserting_call(&callee)
        {
            self.record_unknown_assertion(n, st);
            return;
        }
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
                    || written_callee(d, self.source).is_some_and(|c| self.h.is_asserting_call(&c))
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
        let origin = if self.library_assertion(n) {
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
                    [l, _, r] => join_strict(self.eval_operand(*l, st), self.eval_operand(*r, st)),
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
                    for a in args {
                        saw = true;
                        out = join_strict(out, self.eval_operand(a, st));
                    }
                    let callee = cur.child(0);
                    match callee.filter(|c| c.kind() == "navigation_expression") {
                        Some(nav) => {
                            let recv = nav.child(0);
                            match recv {
                                Some(r) if r.kind() == "call_expression" => cur = r,
                                Some(r) => {
                                    saw = true;
                                    out = join_strict(out, self.eval_operand(r, st));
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

    fn eval(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        match n.kind() {
            "number_literal"
            | "float_literal"
            | "character_literal"
            | "multiline_string_literal"
            | "boolean_literal"
            | "null_literal" => ValueOrigin::LocalPure,
            "string_literal" => {
                let mut out = ValueOrigin::LocalPure;
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if c.kind() == "interpolation" {
                        let mut w2 = c.walk();
                        for e in c.named_children(&mut w2) {
                            out = join_strict(out, self.eval(e, st));
                        }
                    }
                }
                out
            }
            "identifier" => {
                let name = node_text(n, source).trim().trim_matches('`');
                if matches!(name, "true" | "false" | "null") {
                    return ValueOrigin::LocalPure;
                }
                if st.mocks.contains(name) {
                    return ValueOrigin::Unknown;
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
                let mut out = ValueOrigin::LocalPure;
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    out = join_strict(out, self.eval(c, st));
                }
                out
            }
            "as_expression" => n
                .child_by_field_name("left")
                .map(|l| self.eval(l, st))
                .unwrap_or(ValueOrigin::Unknown),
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
                        join_strict(self.eval(*l, st), self.eval(*r, st))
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

/// Mocks given behaviour by this call: `every { m.f() }`, `coEvery`,
/// `whenever(m.f())`, `` `when`(m.f()) ``, `given(m.f())`,
/// `doReturn(x).whenever(m)`, and `mock<T> { on { … } }`.
fn collect_stubbed(n: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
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
            let mut p = n.parent();
            while let Some(x) = p {
                if x.kind() == "property_declaration" {
                    let (names, _) = property_parts(x, source);
                    out.extend(names);
                    break;
                }
                p = x.parent();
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

/// Locals mutated or handed to other code within the test (see
/// [`St::escaped`]): increments, compound assignments, assignments inside
/// lambdas, call arguments and receivers of calls that are not assertions
/// or pure methods.
fn collect_escaped(cx: &Kt<'_>, body: Node<'_>, out: &mut BTreeSet<String>) {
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
                if (op != "=" || in_lambda)
                    && let Some(r) = n
                        .child_by_field_name("left")
                        .and_then(|l| root_ident(l, source))
                {
                    out.insert(r);
                }
            }
            // An assertion reads its operands.
            "call_expression" if !in_assert && !cx.is_assertion(n) => {
                let (args, _) = call_args(n);
                for a in args {
                    if a.kind() == "identifier" {
                        out.insert(node_text(a, source).trim().to_string());
                    }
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
            || (n.kind() == "lambda_literal" && n.id() != body.id() && !runs_in_place(n, source));
        let mut w = n.walk();
        for c in n.children(&mut w) {
            stack.push((c, nested, assert));
        }
    }
}

/// A lambda passed to a scope function (`runTest { … }`, `x.apply { … }`)
/// runs in place.
fn runs_in_place(lambda: Node<'_>, source: &str) -> bool {
    lambda
        .parent()
        .filter(|p| p.kind() == "annotated_lambda")
        .and_then(|p| p.parent())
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
