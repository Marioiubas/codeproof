//! C# test data flow (CP009, CP012, CP013): xUnit, NUnit and MSTest
//! methods.
//!
//! A value is **production-derived** when it comes from a name the file
//! resolves to the repository's production code: through the symbol index
//! when the whole repository is analysed (`helpers.production`), and from
//! the file alone otherwise (the class its test class is named after, the
//! classes it constructs). A value is **mocked** when a Moq, NSubstitute or
//! FakeItEasy mock that the file stubs returns it. Anything else that is
//! not a literal is unknown, and unknown abstains.

use super::*;
use crate::analyzer::common::Assertion;
use crate::analyzer::csharp::{assertion_in, written_callee};
use crate::walk::Links;

/// Runs CP009, CP012 and CP013 over the C# tests the analyzer found.
pub fn analyze_csharp_tests(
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
    let cx = Cs::new(root, &links, source, h);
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
        cx.seed_enclosing(t.node, &links, &mut st);
        collect_escaped(&cx, t.body, &links, &mut st.escaped);
        cx.body(t.body, &mut st);
        // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
        if st.budget.exceeded() {
            continue;
        }
        // `[ExpectedException(typeof(E))]`: the call is expected to throw.
        if t.checked_outside
            || has_unseen_assertion(t.body, &st.flow, &|d| {
                cx.is_assertion(d) || written_callee(d, source).is_some_and(|c| h.asserts_at(&c, d))
            })
        {
            st.flow.ignored.clear();
        }
        st.flow.ignored.retain(|(at, sym, _)| {
            let base = sym.rsplit('.').next().unwrap_or(sym);
            // `await Check(x);` is noted by its statement.
            let mut call = *at;
            while call.kind() != "invocation_expression"
                && let Some(inner) = call.named_child(0)
            {
                call = inner;
            }
            !h.nothing_at(base, call)
        });
        report_flow(
            &st.flow,
            "C#",
            assertion::Family::CSharp,
            file,
            &t.name,
            source,
            out,
        );
    }
}

struct Cs<'a> {
    source: &'a str,
    h: &'a helpers::FileHelpers,
    /// Names of production classes.
    production: BTreeSet<String>,
    /// Mocks (or Moq `Mock<T>` holders) given behaviour anywhere in the
    /// file: `m.Setup(…)`, `sub.Find(1).Returns(x)`,
    /// `A.CallTo(() => fake.Find(1)).Returns(x)`, `Mock.Of<T>(x => …)`.
    stubs: Vec<(String, usize)>,
    /// Mocks made to run their real code (see [`collect_real`]) anywhere
    /// in the file: where that applies, nothing they return is a stubbed
    /// value.
    real: Vec<(String, usize)>,
    /// The members those stubs give behaviour: (mock, member, position).
    members: Vec<(String, String, usize)>,
    /// What [`Cs::seed_enclosing`] found for a class, by the mocks stubbed
    /// where the test runs and the innermost class body around it (which
    /// fixes the classes around that): computed once per class, not once
    /// per test.
    seeds: std::cell::RefCell<BTreeMap<BTreeSet<String>, std::collections::HashMap<usize, Seed>>>,
    /// Chain walks of [`assertion_in`], shared across the file's nodes.
    chains: crate::analyzer::common::ChainMemo,
}

/// How deep the classes are nested of which each has its seed kept.
const KEPT_CLASSES: usize = 32;

/// The bindings a test starts from (see [`Cs::seed_enclosing`]).
#[derive(Clone)]
struct Seed {
    env: BTreeMap<String, ValueOrigin>,
    mocks: BTreeMap<String, String>,
    holders: BTreeSet<String>,
    /// Working them out went past the depth bound (see [`MAX_EVAL_DEPTH`]).
    too_deep: bool,
}

#[derive(Default)]
struct St<'a> {
    env: BTreeMap<String, ValueOrigin>,
    /// Names bound to a mock object (`Substitute.For<T>()`,
    /// `A.Fake<T>()`, `Mock.Of<T>()`, `holder.Object`), mapped to the name
    /// whose stubbing gives it behaviour.
    mocks: BTreeMap<String, String>,
    /// Names bound to a Moq `Mock<T>` holder.
    holders: BTreeSet<String>,
    escaped: BTreeSet<String>,
    /// Mocks given behaviour where this test runs: in its own body, or
    /// outside every test (set-up methods, property initialisers).
    stubbed: BTreeSet<String>,
    /// Spies (partial mocks running their real code) where this test runs,
    /// with the members stubbed there: only those return stubbed values.
    spies: BTreeMap<String, BTreeSet<String>>,
    /// Every name bound so far, in order (see the branch statements).
    bound: Vec<String>,
    flow: Flow<'a>,
    budget: Budget,
}

/// Classes of the base class library and test libraries: constructing one
/// is not calling the code under test.
const LIBRARY_TYPES: &[&str] = &[
    "List",
    "Dictionary",
    "HashSet",
    "SortedSet",
    "SortedDictionary",
    "Queue",
    "Stack",
    "LinkedList",
    "ConcurrentDictionary",
    "ConcurrentQueue",
    "ConcurrentBag",
    "StringBuilder",
    "Uri",
    "DateTime",
    "DateTimeOffset",
    "TimeSpan",
    "Guid",
    "Random",
    "Stopwatch",
    "CancellationTokenSource",
    "CancellationToken",
    "MemoryStream",
    "StreamReader",
    "StreamWriter",
    "StringReader",
    "StringWriter",
    "HttpClient",
    "HttpRequestMessage",
    "HttpResponseMessage",
    "StringContent",
    "Task",
    "TaskCompletionSource",
    "Mock",
    "Fixture",
    "Object",
    "String",
    "Exception",
    "Version",
    "Regex",
    "Tuple",
    "KeyValuePair",
    "Lazy",
    "Thread",
    "SemaphoreSlim",
    "ManualResetEvent",
    "AutoResetEvent",
    "Decimal",
    "BigInteger",
    "ServiceCollection",
    "ConfigurationBuilder",
    "WebApplicationFactory",
    "DbContextOptionsBuilder",
];

/// Methods and properties whose result, on a constant, is a constant.
const PURE_METHODS: &[&str] = &[
    "Length",
    "Count",
    "ToString",
    "ToUpper",
    "ToLower",
    "ToUpperInvariant",
    "ToLowerInvariant",
    "Trim",
    "TrimStart",
    "TrimEnd",
    "Substring",
    "Contains",
    "StartsWith",
    "EndsWith",
    "IndexOf",
    "Replace",
    "Split",
    "PadLeft",
    "PadRight",
    "Equals",
    "CompareTo",
    "First",
    "Last",
    "ToList",
    "ToArray",
    "Sum",
    "Max",
    "Min",
    "Reverse",
    "Concat",
    "Format",
    "Join",
    "Parse",
    "Abs",
    "Round",
    "Floor",
    "Ceiling",
];

/// Static classes whose methods compute their result from their arguments.
const PURE_CLASSES: &[&str] = &["Math", "string", "String", "Convert", "int", "decimal"];

/// NUnit constraint roots: `Is.EqualTo(5)`, `Has.Count.EqualTo(2)`.
const CONSTRAINT_ROOTS: &[&str] = &[
    "Is", "Has", "Does", "Throws", "Contains", "Iz", "Not", "Text",
];

/// Calls that give a mock behaviour: never production calls.
const STUBBING: &[&str] = &[
    "Setup",
    "SetupGet",
    "SetupSet",
    "SetupSequence",
    "SetupProperty",
    "SetupAllProperties",
    "Returns",
    "ReturnsAsync",
    "ReturnsForAnyArgs",
    "ReturnsNull",
    "Throws",
    "ThrowsAsync",
    "ThrowsForAnyArgs",
    "Callback",
    "CallTo",
    "CallsBaseMethod",
    "Invokes",
    "DoesNothing",
    "When",
    "Do",
    "Raise",
    "Raises",
    "ClearReceivedCalls",
    "Reset",
];

/// Statement-level names of methods called for their effect.
fn is_side_effect_name(name: &str) -> bool {
    [
        "Set",
        "Add",
        "Put",
        "Clear",
        "Close",
        "Reset",
        "Register",
        "Init",
        "Start",
        "Stop",
        "Shutdown",
        "Dispose",
        "Remove",
        "Delete",
        "Save",
        "Store",
        "Update",
        "Insert",
        "Write",
        "Send",
        "Publish",
        "Emit",
        "Subscribe",
        "Flush",
        "Print",
        "Log",
        "Configure",
        "Seed",
        "Enqueue",
        "Push",
        "Load",
        "Open",
        "Initialize",
        "Apply",
        "Handle",
        "Execute",
        "Run",
        "Process",
        "Invoke",
        "Wait",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    node_text(n, source).trim()
}

/// A name without its type arguments (`For<IRepo>` → `For`).
fn simple_name<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    let t = text(n, source);
    t.split('<').next().unwrap_or(t).trim()
}

/// The name of an invocation and the receiver it is called on.
fn inv_parts<'t, 's>(n: Node<'t>, source: &'s str) -> Option<(&'s str, Option<Node<'t>>)> {
    if n.kind() != "invocation_expression" {
        return None;
    }
    let f = n.child_by_field_name("function")?;
    match f.kind() {
        "member_access_expression" => Some((
            simple_name(f.child_by_field_name("name")?, source),
            f.child_by_field_name("expression"),
        )),
        "identifier" | "generic_name" => Some((simple_name(f, source), None)),
        _ => None,
    }
}

/// The argument expressions of an invocation or object creation.
fn args_of(n: Node<'_>) -> Vec<Node<'_>> {
    let Some(list) = n.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut w = list.walk();
    for a in list.named_children(&mut w) {
        if a.kind() == "argument" {
            let mut w2 = a.walk();
            // `name: value`, `ref x`, `out var x`: the value is last.
            if let Some(e) = a.named_children(&mut w2).last() {
                out.push(e);
            }
        }
    }
    out
}

fn is_lambda(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "lambda_expression" | "anonymous_method_expression"
    )
}

/// The local or field a receiver chain starts from (`repo` for
/// `repo.Find(1).Name`, `this._repo.Find(1)`).
fn root_ident(n: Node<'_>, source: &str) -> Option<String> {
    let mut n = n;
    while crate::walk::count(1) {
        match n.kind() {
            "identifier" => return Some(text(n, source).to_string()),
            "member_access_expression" => {
                let e = n.child_by_field_name("expression")?;
                if e.kind() == "this_expression" {
                    return n
                        .child_by_field_name("name")
                        .map(|x| text(x, source).to_string());
                }
                n = e;
            }
            "invocation_expression" => n = n.child_by_field_name("function")?,
            "parenthesized_expression" | "await_expression" | "postfix_unary_expression" => {
                n = n.named_child(0)?;
            }
            "element_access_expression" => n = n.child_by_field_name("expression")?,
            _ => return None,
        }
    }
    None
}

/// `x` or `this.x`: the name, when `n` is exactly a local or field.
fn plain_name(n: Node<'_>, source: &str) -> Option<String> {
    match n.kind() {
        "identifier" => Some(text(n, source).to_string()),
        "member_access_expression"
            if n.child_by_field_name("expression")
                .is_some_and(|e| e.kind() == "this_expression") =>
        {
            n.child_by_field_name("name")
                .map(|x| text(x, source).to_string())
        }
        _ => None,
    }
}

/// `new Mock<T>(…)`.
fn is_holder_creation(n: Node<'_>, source: &str) -> bool {
    n.kind() == "object_creation_expression"
        && n.child_by_field_name("type")
            .is_some_and(|t| simple_name(t, source) == "Mock")
}

/// `Substitute.For<T>()`, `A.Fake<T>()`, `Mock.Of<T>()`.
fn is_mock_creation(n: Node<'_>, source: &str) -> bool {
    let n = if n.kind() == "cast_expression" {
        match n.child_by_field_name("value") {
            Some(v) => v,
            None => return false,
        }
    } else {
        n
    };
    match inv_parts(n, source) {
        Some((name, Some(r))) => matches!(
            (text(r, source), name),
            ("Substitute", "For" | "ForPartsOf" | "ForTypeForwardingTo")
                | ("A", "Fake")
                | ("Mock", "Of")
        ),
        _ => false,
    }
}

/// The declared names and initial values of a variable declaration.
fn declarators<'t>(decl: Node<'t>, source: &str) -> Vec<(String, Option<Node<'t>>)> {
    let mut out = Vec::new();
    let mut w = decl.walk();
    for d in decl.named_children(&mut w) {
        if d.kind() != "variable_declarator" {
            continue;
        }
        let Some(name) = d.child_by_field_name("name") else {
            continue;
        };
        let mut value = None;
        let mut after_eq = false;
        let mut w2 = d.walk();
        for c in d.children(&mut w2) {
            if c.kind() == "=" {
                after_eq = true;
            } else if after_eq && c.is_named() {
                value = Some(c);
                break;
            }
        }
        out.push((text(name, source).to_string(), value));
    }
    out
}

fn attribute_names(n: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = n.walk();
    for l in n.children(&mut w) {
        if l.kind() != "attribute_list" {
            continue;
        }
        let mut w2 = l.walk();
        for a in l.named_children(&mut w2) {
            if a.kind() == "attribute"
                && let Some(name) = a.child_by_field_name("name")
            {
                let t = simple_name(name, source);
                let t = t.rsplit('.').next().unwrap_or(t);
                out.push(t.trim_end_matches("Attribute").to_string());
            }
        }
    }
    out
}

/// The statements of a block or an embedded statement.
fn statements(n: Node<'_>) -> Vec<Node<'_>> {
    match n.kind() {
        "block" => {
            let mut w = n.walk();
            n.named_children(&mut w).collect()
        }
        "arrow_expression_clause" => n.named_child(0).into_iter().collect(),
        _ => vec![n],
    }
}

impl<'a> Cs<'a> {
    fn new<'t>(
        root: Node<'t>,
        links: &Links<'t>,
        source: &'a str,
        h: &'a helpers::FileHelpers,
    ) -> Self {
        let mut declared = BTreeSet::new();
        let mut production = BTreeSet::new();
        let mut stubs = Vec::new();
        let mut real = Vec::new();
        let mut members = Vec::new();
        for n in crate::analyzer::common::descendants(root) {
            match n.kind() {
                "class_declaration"
                | "struct_declaration"
                | "record_declaration"
                | "interface_declaration"
                | "enum_declaration"
                | "method_declaration"
                | "local_function_statement" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        let name = text(name, source);
                        declared.insert(name.to_string());
                        // `CalculatorTests` tests `Calculator`.
                        if !h.production_indexed && n.kind() == "class_declaration" {
                            for sfx in ["Tests", "Test", "Should", "Facts", "Specs", "Spec"] {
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
                "object_creation_expression" if !h.production_indexed => {
                    if let Some(t) = n.child_by_field_name("type")
                        && matches!(t.kind(), "identifier" | "generic_name" | "qualified_name")
                    {
                        let name = simple_name(t, source);
                        let name = name.rsplit('.').next().unwrap_or(name);
                        if name.starts_with(|c: char| c.is_ascii_uppercase())
                            && !is_library_type(name)
                        {
                            production.insert(name.to_string());
                        }
                    }
                }
                "invocation_expression" => {
                    let mut names = BTreeSet::new();
                    collect_stubbed(n, links, source, &mut names);
                    // `m.Setup(…).CallBase()`: the stub runs the real
                    // method; it gives no stubbed value.
                    if !names.is_empty() && !chain_calls_base(n, links, source) {
                        stubs.extend(names.into_iter().map(|m| (m, n.start_byte())));
                        members.extend(
                            stubbed_members(n, source)
                                .into_iter()
                                .map(|(r, m)| (r, m, n.start_byte())),
                        );
                    }
                }
                _ => {}
            }
            let mut names = BTreeSet::new();
            collect_real(n, links, source, &mut names);
            real.extend(names.into_iter().map(|m| (m, n.start_byte())));
        }
        if h.production_indexed {
            production = h.production.clone();
        }
        production.retain(|n| !declared.contains(n));
        Cs {
            source,
            h,
            production,
            stubs,
            real,
            members,
            seeds: Default::default(),
            chains: Default::default(),
        }
    }

    /// Fields of the test class, and what its constructor and set-up
    /// methods assign to them: production objects and mocks the test can
    /// use. Anything else stays unknown.
    fn seed_enclosing<'t>(&self, test: Node<'t>, links: &Links<'t>, st: &mut St<'_>) {
        // The seed depends only on the classes and on which mocks and spy
        // members are stubbed (a field read from a stubbed mock is a
        // mocked value). The classes are read outermost first, each from
        // the seed of the classes around it: a class's seed is worked out
        // once (per behaviour) and extended for the classes nested in it,
        // not worked out again from the top for every test.
        let mut behaviour = st.stubbed.clone();
        for (spy, members) in &st.spies {
            behaviour.insert(format!("\0{spy}"));
            behaviour.extend(members.iter().map(|m| format!("\0{spy}.{m}")));
        }
        // The class bodies still to read, innermost first, up to the
        // nearest one already seeded.
        let mut pending: Vec<Node<'t>> = Vec::new();
        let start = {
            let seeds = self.seeds.borrow();
            let known = seeds.get(&behaviour);
            let mut start = None;
            for p in links
                .ancestors(test)
                .filter(|p| p.kind() == "declaration_list")
            {
                if let Some(seed) = known.and_then(|k| k.get(&p.id())) {
                    start = Some(seed.clone());
                    break;
                }
                pending.push(p);
            }
            start
        };
        if let Some(seed) = start {
            st.env = seed.env;
            st.mocks = seed.mocks;
            st.holders = seed.holders;
            if seed.too_deep {
                st.budget.abstain();
            }
        }
        // Kept for each: classes that hold one test each share that around
        // them. Of those nested deeper than any that is written, the last.
        for (i, class) in pending.iter().rev().enumerate() {
            self.seed_classes(&[*class], st);
            if i < KEPT_CLASSES || i + 1 == pending.len() {
                let seed = Seed {
                    env: st.env.clone(),
                    mocks: st.mocks.clone(),
                    holders: st.holders.clone(),
                    too_deep: st.budget.exceeded(),
                };
                let mut seeds = self.seeds.borrow_mut();
                let known = seeds.entry(behaviour.clone()).or_default();
                known.insert(class.id(), seed);
            }
        }
    }

    fn seed_classes(&self, classes: &[Node<'_>], st: &mut St<'_>) {
        let source = self.source;
        for &list in classes.iter().rev() {
            let mut w = list.walk();
            let members: Vec<Node<'_>> = list.named_children(&mut w).collect();
            // The attributes of each are read, for each test with its own mocks.
            crate::walk::count(members.len() * 8);
            for m in &members {
                if !matches!(m.kind(), "field_declaration" | "property_declaration") {
                    continue;
                }
                let mut w2 = m.walk();
                if let Some(decl) = m
                    .named_children(&mut w2)
                    .find(|c| c.kind() == "variable_declaration")
                {
                    let holder_type = decl
                        .child_by_field_name("type")
                        .is_some_and(|t| simple_name(t, source) == "Mock");
                    for (name, value) in declarators(decl, source) {
                        if holder_type {
                            st.holders.insert(name);
                            continue;
                        }
                        if let Some(v) = value {
                            self.seed_binding(name, v, st);
                        }
                    }
                } else if m.kind() == "property_declaration"
                    && let (Some(name), Some(v)) = (
                        m.child_by_field_name("name"),
                        m.child_by_field_name("value"),
                    )
                {
                    self.seed_binding(text(name, source).to_string(), v, st);
                }
            }
            // Constructors and `[SetUp]`/`[TestInitialize]` methods.
            for m in &members {
                let setup = m.kind() == "constructor_declaration"
                    || (m.kind() == "method_declaration"
                        && attribute_names(*m, source).iter().any(|a| {
                            matches!(a.as_str(), "SetUp" | "TestInitialize" | "OneTimeSetUp")
                        }));
                if !setup {
                    continue;
                }
                let Some(body) = m.child_by_field_name("body") else {
                    continue;
                };
                for s in statements(body) {
                    let Some(e) = (s.kind() == "expression_statement")
                        .then(|| s.named_child(0))
                        .flatten()
                        .filter(|e| e.kind() == "assignment_expression")
                    else {
                        continue;
                    };
                    if let (Some(l), Some(r)) = (
                        e.child_by_field_name("left"),
                        e.child_by_field_name("right"),
                    ) && let Some(name) = plain_name(l, source)
                    {
                        self.seed_binding(name, r, st);
                    }
                }
            }
        }
    }

    fn seed_binding(&self, name: String, v: Node<'_>, st: &mut St<'_>) {
        if is_holder_creation(v, self.source) {
            st.holders.insert(name);
            return;
        }
        if let Some(target) = self.stand_in_target(v, st) {
            st.mocks.insert(name, target);
            return;
        }
        let o = self.eval(v, st);
        if matches!(
            o,
            ValueOrigin::ProductionDerived | ValueOrigin::MockedProduction
        ) {
            let o = match st.env.get(&name) {
                Some(prev) => join_strict(*prev, o),
                None => o,
            };
            st.env.insert(name, o);
        }
    }

    /// The name whose stubbing gives `v` behaviour, when `v` is a mock
    /// object: `Substitute.For<T>()` (the bound name itself, marked by an
    /// empty target), `holder.Object`, or an alias of a mock.
    fn stand_in_target(&self, v: Node<'_>, st: &St<'_>) -> Option<String> {
        let source = self.source;
        if is_mock_creation(v, source) {
            return Some(String::new());
        }
        if v.kind() == "member_access_expression"
            && v.child_by_field_name("name")
                .is_some_and(|n| text(n, source) == "Object")
            && let Some(h) = v
                .child_by_field_name("expression")
                .and_then(|e| plain_name(e, source))
            && st.holders.contains(&h)
        {
            return Some(h);
        }
        let n = plain_name(v, source)?;
        st.mocks
            .get(&n)
            .map(|t| if t.is_empty() { n } else { t.clone() })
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

    fn bind<'t>(&self, name: String, v: Node<'t>, at: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        if is_holder_creation(v, source) {
            st.env.remove(&name);
            st.mocks.remove(&name);
            st.holders.insert(name);
            return;
        }
        if let Some(target) = self.stand_in_target(v, st) {
            let target = if target.is_empty() {
                name.clone()
            } else {
                target
            };
            st.env.remove(&name);
            st.mocks.insert(name, target);
            return;
        }
        // `var ex = Assert.Throws<E>(() => …)`: an assertion whose result
        // is bound.
        let inner = if v.kind() == "await_expression" {
            v.named_child(0).unwrap_or(v)
        } else {
            v
        };
        let origin = if self.is_assertion(inner) {
            self.record_assertion(inner, at, st);
            ValueOrigin::Unknown
        } else {
            self.eval(v, st)
        };
        st.mocks.remove(&name);
        st.holders.remove(&name);
        st.bound.push(name.clone());
        st.env.insert(name, origin);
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
        self.stmt_at(n, st);
        st.budget.leave();
    }

    fn stmt_at<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        match n.kind() {
            "local_declaration_statement" | "using_statement" | "fixed_statement" => {
                let mut w = n.walk();
                let kids: Vec<Node<'t>> = n.named_children(&mut w).collect();
                for c in &kids {
                    if c.kind() == "variable_declaration" {
                        for (name, value) in declarators(*c, source) {
                            match value {
                                Some(v) => self.bind(name, v, n, st),
                                None => {
                                    st.bound.push(name.clone());
                                    st.env.insert(name, ValueOrigin::Unknown);
                                }
                            }
                        }
                    }
                }
                if n.kind() != "local_declaration_statement"
                    && let Some(b) = n.child_by_field_name("body")
                {
                    self.branch(&[b], false, st);
                }
            }
            "expression_statement" => {
                let Some(e) = n.named_child(0) else { return };
                self.expr_stmt(e, n, st);
            }
            "block" => self.body(n, st),
            "if_statement" | "for_statement" | "foreach_statement" | "while_statement"
            | "do_statement" | "lock_statement" | "checked_statement" | "unsafe_statement"
            | "switch_statement" => {
                let mut parts = Vec::new();
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if c.kind().ends_with("_statement") || c.kind() == "block" {
                        parts.push(c);
                    } else if c.kind() == "switch_body" {
                        let mut w2 = c.walk();
                        for sec in c.named_children(&mut w2) {
                            let mut w3 = sec.walk();
                            parts.extend(sec.named_children(&mut w3).filter(|x| {
                                x.kind().ends_with("_statement") || x.kind() == "block"
                            }));
                        }
                    }
                }
                self.branch(&parts, false, st);
            }
            "try_statement" => {
                let mut parts = Vec::new();
                let mut has_catch = false;
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    match c.kind() {
                        "block" => parts.push(c),
                        "catch_clause" | "finally_clause" => {
                            has_catch |= c.kind() == "catch_clause";
                            let mut w2 = c.walk();
                            parts.extend(c.named_children(&mut w2).filter(|x| x.kind() == "block"));
                        }
                        _ => {}
                    }
                }
                self.branch(&parts, has_catch, st);
            }
            _ => {}
        }
    }

    /// Statements that may or may not run: a name they rebind joins its
    /// old and new origins. With `try_catch`, the first block's discarded
    /// calls are expected to throw.
    fn branch<'t>(&self, parts: &[Node<'t>], try_catch: bool, st: &mut St<'t>)
    where
        'a: 't,
    {
        let before = st.env.clone();
        let bound_mark = st.bound.len();
        for (i, p) in parts.iter().enumerate() {
            let ignored_before = st.flow.ignored.len();
            if p.kind() == "block" {
                self.body(*p, st);
            } else {
                self.stmt(*p, st);
            }
            if try_catch && i == 0 {
                st.flow.ignored.truncate(ignored_before);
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

    fn is_assertion(&self, n: Node<'_>) -> bool {
        matches!(assertion_in(n, self.source, &self.chains), Assertion::Yes)
            && !crate::analyzer::csharp::is_hollow(n, self.source, self.h)
    }

    fn expr_stmt<'t>(&self, e: Node<'t>, at: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        // `await f()` is the statement `f()`.
        let mut e = e;
        while e.kind() == "await_expression" {
            match e.named_child(0) {
                Some(inner) => e = inner,
                None => return,
            }
        }
        match e.kind() {
            "assignment_expression" => {
                let op = e
                    .child_by_field_name("operator")
                    .map(|o| text(o, source))
                    .unwrap_or("=");
                if let (Some(l), Some(r)) = (
                    e.child_by_field_name("left"),
                    e.child_by_field_name("right"),
                ) && let Some(name) = plain_name(l, source)
                {
                    if op == "=" {
                        self.bind(name, r, at, st);
                    } else {
                        st.bound.push(name.clone());
                        st.env.insert(name, ValueOrigin::Unknown);
                    }
                }
                return;
            }
            "invocation_expression" => {}
            _ => return,
        }
        // `Assert.Multiple(() => { … })` runs its assertions in place.
        if let Some(("Multiple" | "MultipleAsync", Some(r))) = inv_parts(e, source)
            && text(r, source).ends_with("Assert")
        {
            for a in args_of(e) {
                if is_lambda(a)
                    && let Some(b) = a.child_by_field_name("body")
                {
                    self.body_conditionally(b, st);
                }
            }
            return;
        }
        if self.is_assertion(e) {
            self.record_assertion(e, at, st);
            return;
        }
        if let Some(callee) = written_callee(e, source)
            && self.h.asserts_at(&callee, e)
        {
            self.record_unknown_assertion(e, st);
            return;
        }
        if self
            .chain_names(e)
            .iter()
            .any(|f| STUBBING.contains(&f.as_str()))
        {
            return;
        }
        let Some((name, recv)) = inv_parts(e, source) else {
            return;
        };
        if args_of(e)
            .into_iter()
            .any(|a| is_lambda(a) && self.asserts_within(a))
        {
            self.record_unknown_assertion(e, st);
            return;
        }
        if let Some(sym) = self.production_call(e, name, recv, st) {
            let mut ids = Vec::new();
            collect_identifiers(e, source, &mut ids);
            st.flow.ignored.push((at, sym, ids));
        }
    }

    /// The names of the calls of a chain, outermost first.
    fn chain_names(&self, n: Node<'_>) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = Some(n);
        while let Some(c) = cur {
            match c.kind() {
                "invocation_expression" => {
                    let Some((f, r)) = inv_parts(c, self.source) else {
                        break;
                    };
                    out.push(f.to_string());
                    cur = r;
                }
                "member_access_expression" => cur = c.child_by_field_name("expression"),
                _ => break,
            }
        }
        out
    }

    fn asserts_within(&self, n: Node<'_>) -> bool {
        crate::analyzer::common::descendants(n)
            .into_iter()
            .any(|d| {
                self.is_assertion(d)
                    || written_callee(d, self.source).is_some_and(|c| self.h.asserts_at(&c, d))
            })
    }

    /// A discarded call to production code: a method of a production
    /// object or class. Setters, commands and methods declared `void`
    /// return nothing worth asserting.
    fn production_call(
        &self,
        n: Node<'_>,
        name: &str,
        recv: Option<Node<'_>>,
        st: &St<'_>,
    ) -> Option<String> {
        // A callback or configuration lambda: registered, not computed.
        if is_side_effect_name(name) || args_of(n).into_iter().any(is_lambda) {
            return None;
        }
        let r = recv?;
        if self.stand_in_target(r, st).is_some()
            || root_ident(r, self.source)
                .is_some_and(|m| st.mocks.contains_key(&m) || st.holders.contains(&m))
        {
            return None;
        }
        (self.eval(r, st) == ValueOrigin::ProductionDerived)
            .then(|| format!("{}.{name}", receiver_as_written(text(r, self.source))))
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
        // `Assert.Fail("…")` fails unconditionally: no value is checked.
        if let Some(("Fail", Some(r))) = inv_parts(n, source)
            && text(r, source).ends_with("Assert")
        {
            return;
        }
        let mut ids = Vec::new();
        collect_identifiers(n, source, &mut ids);
        st.flow.asserted_identifiers.extend(ids);
        let origin = self.assertion_origin(n, st);
        st.flow.assertions.push(AssertionRecord {
            node: at,
            origin,
            text: node_text(n, source).trim(),
        });
    }

    /// What an assertion checks: every argument along its chain and the
    /// subject the chain starts from. A lambda (`Assert.Throws(() => …)`)
    /// and mock verification check behaviour, not a value: unknown.
    fn assertion_origin(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        let mut out = ValueOrigin::LocalPure;
        let mut saw = false;
        let mut cur = n;
        loop {
            match cur.kind() {
                "invocation_expression" => {
                    let Some((name, recv)) = inv_parts(cur, source) else {
                        return ValueOrigin::Unknown;
                    };
                    if name.starts_with("Verify")
                        || name.starts_with("Received")
                        || name.starts_with("DidNotReceive")
                        || name.starts_with("MustHaveHappened")
                        || name.starts_with("MustNotHaveHappened")
                        || name == "EnsureSuccessStatusCode"
                    {
                        return ValueOrigin::Unknown;
                    }
                    for a in args_of(cur) {
                        if is_lambda(a) {
                            return ValueOrigin::Unknown;
                        }
                        saw = true;
                        out = join_strict(out, self.eval_operand(a, st));
                    }
                    match recv {
                        Some(r) => cur = r,
                        None => break,
                    }
                }
                // `.And.Be(3)`, `.Which.Name`.
                "member_access_expression"
                    if cur.child_by_field_name("name").is_some_and(|x| {
                        matches!(text(x, source), "And" | "Which" | "Subject" | "Not")
                    }) =>
                {
                    match cur.child_by_field_name("expression") {
                        Some(e) => cur = e,
                        None => break,
                    }
                }
                _ => {
                    // `Assert`, `ClassicAssert`, `Should`: the class, not a
                    // value.
                    let t = text(cur, source);
                    let last = t.rsplit('.').next().unwrap_or(t);
                    if !matches!(
                        last,
                        "Assert"
                            | "ClassicAssert"
                            | "CollectionAssert"
                            | "StringAssert"
                            | "FileAssert"
                            | "DirectoryAssert"
                            | "Should"
                    ) {
                        saw = true;
                        out = join_strict(out, self.eval_operand(cur, st));
                    }
                    break;
                }
            }
        }
        if saw { out } else { ValueOrigin::Unknown }
    }

    /// An assertion operand: an NUnit constraint (`Is.EqualTo(5)`,
    /// `Is.Not.Null`) is built from its arguments.
    fn eval_operand(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        if !st.budget.enter() {
            return ValueOrigin::Unknown;
        }
        let o = self.operand(n, st);
        st.budget.leave();
        o
    }

    fn operand(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        if matches!(
            n.kind(),
            "invocation_expression" | "member_access_expression"
        ) {
            // Down the chain to the root.
            let mut args = Vec::new();
            let mut cur = n;
            loop {
                match cur.kind() {
                    "invocation_expression" => {
                        args.extend(args_of(cur));
                        match cur.child_by_field_name("function") {
                            Some(f) => cur = f,
                            None => break,
                        }
                    }
                    "member_access_expression" => match cur.child_by_field_name("expression") {
                        Some(e) => cur = e,
                        None => break,
                    },
                    _ => break,
                }
            }
            if cur.kind() == "identifier"
                && CONSTRAINT_ROOTS.contains(&text(cur, source))
                && !self.production.contains(text(cur, source))
            {
                return args.into_iter().fold(ValueOrigin::LocalPure, |o, a| {
                    if is_lambda(a) {
                        ValueOrigin::Unknown
                    } else {
                        join_strict(o, self.eval_operand(a, st))
                    }
                });
            }
        }
        self.eval(n, st)
    }

    /// The origin of an expression. Iterative over operators, brackets,
    /// interpolated strings, casts and `await` (see [`eval_joined`]); a
    /// receiver and a call recurse within the test's [`Budget`].
    fn eval(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        eval_joined(&st.budget, n, join_strict, |n, work| {
            self.eval_step(n, st, work)
        })
    }

    /// One node of [`Cs::eval`]: its value, or [`ValueOrigin::LocalPure`]
    /// after pushing the operands whose join it is.
    fn eval_step<'t>(&self, n: Node<'t>, st: &St<'_>, work: &mut Vec<Node<'t>>) -> ValueOrigin {
        let source = self.source;
        // `n`'s value is the operand's, when there is one.
        let forward = |c: Option<Node<'t>>, work: &mut Vec<Node<'t>>| match c {
            Some(c) => {
                work.push(c);
                ValueOrigin::LocalPure
            }
            None => ValueOrigin::Unknown,
        };
        match n.kind() {
            "integer_literal"
            | "real_literal"
            | "character_literal"
            | "string_literal"
            | "verbatim_string_literal"
            | "raw_string_literal"
            | "boolean_literal"
            | "null_literal"
            | "typeof_expression"
            | "default_expression"
            | "sizeof_expression" => ValueOrigin::LocalPure,
            "interpolated_string_expression" => {
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if c.kind() == "interpolation" {
                        let mut w2 = c.walk();
                        work.extend(c.named_children(&mut w2).filter(|e| {
                            !matches!(
                                e.kind(),
                                "interpolation_brace"
                                    | "interpolation_alignment_clause"
                                    | "interpolation_format_clause"
                            )
                        }));
                    }
                }
                ValueOrigin::LocalPure
            }
            "identifier" => {
                let name = text(n, source);
                if st.mocks.contains_key(name) || st.holders.contains(name) {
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
            "parenthesized_expression" | "binary_expression" | "conditional_expression" => {
                let mut w = n.walk();
                work.extend(n.named_children(&mut w));
                ValueOrigin::LocalPure
            }
            "prefix_unary_expression" => {
                if n.child(0)
                    .is_some_and(|o| matches!(text(o, source), "++" | "--"))
                {
                    return ValueOrigin::Unknown;
                }
                forward(n.named_child(0), work)
            }
            "cast_expression" => forward(n.child_by_field_name("value"), work),
            "await_expression" | "checked_expression" => forward(n.named_child(0), work),
            "member_access_expression" => {
                let (Some(e), Some(name)) = (
                    n.child_by_field_name("expression"),
                    n.child_by_field_name("name"),
                ) else {
                    return ValueOrigin::Unknown;
                };
                if e.kind() == "this_expression" {
                    let name = text(name, source);
                    if st.mocks.contains_key(name) || st.holders.contains(name) {
                        return ValueOrigin::Unknown;
                    }
                    return st.env.get(name).copied().unwrap_or(ValueOrigin::Unknown);
                }
                match self.eval(e, st) {
                    ValueOrigin::LocalPure if !PURE_METHODS.contains(&text(name, source)) => {
                        ValueOrigin::Unknown
                    }
                    o => o,
                }
            }
            "object_creation_expression" => {
                let Some(t) = n.child_by_field_name("type") else {
                    return ValueOrigin::Unknown;
                };
                let name = simple_name(t, source);
                let name = name.rsplit('.').next().unwrap_or(name);
                if self.production.contains(name) {
                    ValueOrigin::ProductionDerived
                } else {
                    ValueOrigin::Unknown
                }
            }
            "invocation_expression" => self.eval_call(n, st),
            _ => ValueOrigin::Unknown,
        }
    }

    fn eval_call(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        let Some((name, recv)) = inv_parts(n, source) else {
            return ValueOrigin::Unknown;
        };
        let args = args_of(n);
        let join_args = |init: ValueOrigin| {
            args.iter().fold(init, |o, a| {
                if is_lambda(*a) {
                    ValueOrigin::Unknown
                } else {
                    join_strict(o, self.eval(*a, st))
                }
            })
        };
        let Some(r) = recv else {
            if name == "nameof" {
                return ValueOrigin::LocalPure;
            }
            return if self.production.contains(name) {
                ValueOrigin::ProductionDerived
            } else {
                ValueOrigin::Unknown
            };
        };
        if is_mock_creation(n, source) {
            return ValueOrigin::Unknown;
        }
        // A call on a mock itself (`repo.Find(1)`, `_repo.Object.Find(1)`).
        if let Some(target) = self.stand_in_target(r, st) {
            let target = if target.is_empty() {
                plain_name(r, source).unwrap_or_default()
            } else {
                target
            };
            // A spy runs its real code except where a member is stubbed.
            if let Some(members) = st.spies.get(&target) {
                return if members.contains(name) {
                    ValueOrigin::MockedProduction
                } else {
                    ValueOrigin::Unknown
                };
            }
            return if st.stubbed.contains(&target) {
                ValueOrigin::MockedProduction
            } else {
                ValueOrigin::Unknown
            };
        }
        if PURE_CLASSES.contains(&text(r, source)) {
            return join_args(ValueOrigin::LocalPure);
        }
        match self.eval(r, st) {
            ValueOrigin::ProductionDerived => ValueOrigin::ProductionDerived,
            ValueOrigin::MockedProduction => ValueOrigin::MockedProduction,
            ValueOrigin::LocalPure if PURE_METHODS.contains(&name) => {
                join_args(ValueOrigin::LocalPure)
            }
            _ => ValueOrigin::Unknown,
        }
    }
}

/// A receiver as written, on one line: whitespace dropped except the one
/// space between two words (`new Calc()`, `await client`).
fn receiver_as_written(t: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '@';
    let mut out = String::new();
    let mut gap = false;
    for c in t.chars() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && out.chars().last().is_some_and(word) && word(c) {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out.replace("?.", ".")
}

fn is_library_type(name: &str) -> bool {
    LIBRARY_TYPES.contains(&name)
        || name.ends_with("Exception")
        || name.ends_with("Builder")
        || name.ends_with("Fixture")
        || name.ends_with("Stub")
        || name.ends_with("Fake")
        || name.ends_with("Dummy")
        || name.ends_with("Spy")
        || name.ends_with("Options")
        || name.ends_with("EventArgs")
        || name.ends_with("Attribute")
        || crate::analyzer::common::is_mock_name(name)
}

/// Mocks given behaviour by this call: `holder.Setup(…)`,
/// `sub.Find(1).Returns(x)`, `A.CallTo(() => fake.Find(1)).Returns(x)`,
/// and `var m = Mock.Of<T>(x => …)`.
fn collect_stubbed<'t>(n: Node<'t>, links: &Links<'t>, source: &str, out: &mut BTreeSet<String>) {
    let Some((name, recv)) = inv_parts(n, source) else {
        return;
    };
    match name {
        "Setup" | "SetupGet" | "SetupSequence" | "SetupProperty" | "SetupAllProperties" => {
            if let Some(r) = recv.and_then(|r| root_ident(r, source)) {
                out.insert(r);
            }
        }
        "Returns" | "ReturnsAsync" | "ReturnsForAnyArgs" | "ReturnsLazily" => {
            let Some(r) = recv else { return };
            // FakeItEasy: `A.CallTo(() => fake.Find(1)).Returns(x)`.
            if let Some(("CallTo", Some(a))) = inv_parts(r, source)
                && text(a, source) == "A"
            {
                for l in args_of(r) {
                    for d in crate::analyzer::common::descendants(l) {
                        if let Some((_, Some(rr))) = inv_parts(d, source)
                            && let Some(root) = root_ident(rr, source)
                        {
                            out.insert(root);
                        }
                    }
                }
                return;
            }
            if let Some(root) = root_ident(r, source) {
                out.insert(root);
            }
        }
        "Of" if recv.is_some_and(|r| text(r, source) == "Mock") && !args_of(n).is_empty() => {
            // `var repo = Mock.Of<IRepo>(r => r.Find(1) == user)`.
            out.extend(bound_name(n, links, source));
        }
        _ => {}
    }
}

/// True when the stubbing chain around `n` makes the stub run the real
/// method (`m.Setup(…).CallBase()`, `A.CallTo(…).CallsBaseMethod()`).
fn chain_calls_base<'t>(n: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    let mut top = n;
    while let Some(p) = links.parent(top).filter(|p| {
        matches!(
            p.kind(),
            "member_access_expression" | "invocation_expression"
        )
    }) {
        top = p;
    }
    crate::analyzer::common::descendants(top)
        .into_iter()
        .any(|d| {
            matches!(
                inv_parts(d, source),
                Some((
                    "CallBase" | "CallsBaseMethod" | "CallsWrappedMethod",
                    Some(_)
                ))
            )
        })
}

/// The members a stubbing call gives behaviour, with the mock they belong
/// to: `m.Setup(x => x.Find(1))`, `sub.Find(1).Returns(x)`,
/// `A.CallTo(() => fake.Find(1)).Returns(x)`.
fn stubbed_members(n: Node<'_>, source: &str) -> Vec<(String, String)> {
    let Some((name, Some(recv))) = inv_parts(n, source) else {
        return Vec::new();
    };
    // The member a lambda (`x => x.Find(1)`) or an expression reaches.
    let member_of = |e: Node<'_>| -> Option<String> {
        match e.kind() {
            "invocation_expression" => inv_parts(e, source).map(|(m, _)| m.to_string()),
            "member_access_expression" => e
                .child_by_field_name("name")
                .map(|x| simple_name(x, source).to_string()),
            _ => None,
        }
    };
    let mut out = Vec::new();
    match name {
        "Setup" | "SetupGet" | "SetupSequence" | "SetupProperty" => {
            if let Some(root) = root_ident(recv, source) {
                for a in args_of(n) {
                    if let Some(b) = a.child_by_field_name("body").and_then(member_of) {
                        out.push((root.clone(), b));
                    }
                }
            }
        }
        "Returns" | "ReturnsAsync" | "ReturnsForAnyArgs" | "ReturnsLazily" => {
            if let Some(("CallTo", Some(a))) = inv_parts(recv, source)
                && text(a, source) == "A"
            {
                for l in args_of(recv) {
                    if let Some(b) = l.child_by_field_name("body")
                        && let Some(m) = member_of(b)
                        && let Some(root) = b
                            .child_by_field_name("function")
                            .or_else(|| b.child_by_field_name("expression"))
                            .and_then(|f| f.child_by_field_name("expression").or(Some(f)))
                            .and_then(|r| root_ident(r, source))
                    {
                        out.push((root, m));
                    }
                }
            } else if let (Some(m), Some(root)) = (member_of(recv), root_ident(recv, source)) {
                out.push((root, m));
            }
        }
        _ => {}
    }
    out
}

/// The local, field or property the value around `n` is bound to.
fn bound_name<'t>(n: Node<'t>, links: &Links<'t>, source: &str) -> Option<String> {
    let mut p = links.parent(n);
    while let Some(x) = p {
        match x.kind() {
            "variable_declarator" => {
                return x
                    .child_by_field_name("name")
                    .map(|name| text(name, source).to_string());
            }
            "assignment_expression" => {
                return x
                    .child_by_field_name("left")
                    .and_then(|l| plain_name(l, source));
            }
            "expression_statement" | "block" | "declaration_list" => return None,
            _ => p = links.parent(x),
        }
    }
    None
}

/// Mocks made to run the real code of the class they stand in for:
/// `Substitute.ForPartsOf<T>()`, `Substitute.ForTypeForwardingTo<I, T>()`,
/// `new Mock<T> { CallBase = true }`, `m.CallBase = true`,
/// `m.Setup(…).CallBase()`, `A.CallTo(…).CallsBaseMethod()`,
/// `A.Fake<T>(o => o.CallsBaseMethods())`. They are spies: what they return
/// is not a stubbed value.
fn collect_real<'t>(n: Node<'t>, links: &Links<'t>, source: &str, out: &mut BTreeSet<String>) {
    match n.kind() {
        "object_creation_expression" => {
            if is_holder_creation(n, source)
                && n.child_by_field_name("initializer")
                    .is_some_and(|i| text(i, source).contains("CallBase"))
            {
                out.extend(bound_name(n, links, source));
            }
        }
        "assignment_expression" => {
            if let Some(l) = n.child_by_field_name("left")
                && l.kind() == "member_access_expression"
                && l.child_by_field_name("name")
                    .is_some_and(|x| text(x, source) == "CallBase")
                && let Some(r) = l
                    .child_by_field_name("expression")
                    .and_then(|e| root_ident(e, source))
            {
                out.insert(r);
            }
        }
        "invocation_expression" => match inv_parts(n, source) {
            Some(("ForPartsOf" | "ForTypeForwardingTo", Some(r)))
                if text(r, source) == "Substitute" =>
            {
                out.extend(bound_name(n, links, source));
            }
            Some(("CallsBaseMethods", _)) => {
                // `A.Fake<T>(o => o.CallsBaseMethods())`.
                let mut p = links.parent(n);
                while let Some(x) = p {
                    if matches!(inv_parts(x, source), Some(("Fake", Some(_)))) {
                        out.extend(bound_name(x, links, source));
                        break;
                    }
                    p = links.parent(x);
                }
            }
            Some(("CallBase" | "CallsBaseMethod" | "CallsWrappedMethod", Some(r))) => {
                let mut names = BTreeSet::new();
                // The receiver chain's stubbing: `m.Setup(…)`,
                // `A.CallTo(() => fake.F())`, `sub.When(…)`.
                let mut cur = Some(r);
                while let Some(c) = cur.filter(|c| c.kind() == "invocation_expression") {
                    if let Some(("CallTo", Some(a))) = inv_parts(c, source)
                        && text(a, source) == "A"
                    {
                        for l in args_of(c) {
                            for d in crate::analyzer::common::descendants(l) {
                                if let Some((_, Some(rr))) = inv_parts(d, source)
                                    && let Some(root) = root_ident(rr, source)
                                {
                                    names.insert(root);
                                }
                            }
                        }
                    }
                    cur = inv_parts(c, source).and_then(|(_, r)| r);
                }
                if names.is_empty()
                    && let Some(root) = root_ident(r, source)
                {
                    names.insert(root);
                }
                out.extend(names);
            }
            _ => {}
        },
        _ => {}
    }
}

/// The local whose method is handed over, to be called by who gets it:
/// `seen` of `seen.Add`. A property is written the same way, so only the
/// methods that change a collection count.
fn method_group(n: Node<'_>, source: &str) -> Option<String> {
    const CHANGES: &[&str] = &[
        "Add",
        "AddFirst",
        "AddLast",
        "AddRange",
        "Append",
        "AppendLine",
        "Clear",
        "Enqueue",
        "Insert",
        "Push",
        "Remove",
        "SetResult",
        "TryAdd",
        "TryWrite",
        "Write",
        "WriteLine",
    ];
    if n.kind() != "member_access_expression" {
        return None;
    }
    let name = n.child_by_field_name("name")?;
    let of = n.child_by_field_name("expression")?;
    (of.kind() == "identifier" && CHANGES.contains(&text(name, source)))
        .then(|| text(of, source).to_string())
}

/// Locals mutated or handed to other code within the test: increments,
/// compound assignments, assignments inside lambdas, `ref`/`out`
/// arguments, call arguments and receivers of calls that are not
/// assertions or pure methods.
fn collect_escaped<'t>(cx: &Cs<'_>, body: Node<'t>, links: &Links<'t>, out: &mut BTreeSet<String>) {
    let source = cx.source;
    // (node, inside a lambda that may run later, inside an assertion)
    let mut stack = vec![(body, false, false)];
    while let Some((n, in_lambda, in_assert)) = stack.pop() {
        match n.kind() {
            // A lambda captures what it reads.
            "identifier" if in_lambda => {
                out.insert(text(n, source).to_string());
            }
            "prefix_unary_expression" | "postfix_unary_expression" => {
                if n.children(&mut n.walk())
                    .any(|o| matches!(text(o, source), "++" | "--"))
                    && let Some(r) = n.named_child(0).and_then(|a| root_ident(a, source))
                {
                    out.insert(r);
                }
            }
            "assignment_expression" => {
                let op = n
                    .child_by_field_name("operator")
                    .map(|o| text(o, source))
                    .unwrap_or("=");
                // An assignment the statement walk does not follow: in a
                // local function, inside an expression
                // (`_ = ok || (hit = true)`), or to a tuple (`(a, b) = …`).
                let left = n.child_by_field_name("left");
                if left.is_some_and(|l| l.kind() == "tuple_expression") {
                    for d in crate::analyzer::common::descendants(left.unwrap()) {
                        if d.kind() == "identifier" {
                            out.insert(text(d, source).to_string());
                        }
                    }
                }
                if (op != "=" || in_lambda || !assigned_in_place(n, body, links, source))
                    && let Some(r) = left.and_then(|l| root_ident(l, source))
                {
                    out.insert(r);
                }
                // `bus.Published += seen.Add`
                let given = n.child_by_field_name("right");
                out.extend(given.and_then(|r| method_group(r, source)));
            }
            "argument" => {
                // `ref x`, `out x`: the callee writes it.
                if n.children(&mut n.walk()).any(|c| {
                    matches!(c.kind(), "ref" | "out") || matches!(text(c, source), "ref" | "out")
                }) && let Some(r) = n
                    .named_children(&mut n.walk())
                    .last()
                    .and_then(|a| root_ident(a, source))
                {
                    out.insert(r);
                }
            }
            // An assertion reads its operands.
            "invocation_expression" | "object_creation_expression"
                if !in_assert && !cx.is_assertion(n) =>
            {
                for a in args_of(n) {
                    if a.kind() == "identifier" {
                        out.insert(text(a, source).to_string());
                    }
                    out.extend(method_group(a, source));
                }
                if let Some((name, Some(r))) = inv_parts(n, source)
                    && !PURE_METHODS.contains(&name)
                    && let Some(root) = root_ident(r, source)
                {
                    out.insert(root);
                }
            }
            _ => {}
        }
        let assert = in_assert || cx.is_assertion(n);
        let nested =
            in_lambda || (is_lambda(n) && n.id() != body.id() && !runs_in_place(n, links, source));
        let mut w = n.walk();
        for c in n.children(&mut w) {
            stack.push((c, nested, assert));
        }
    }
}

/// True when the assignment `n` is an expression statement the statement
/// walk of `body` reaches: every node between them is a block, a branch,
/// loop, `try`, `using` or `switch` statement, or the in-place lambda of an
/// `Assert.Multiple` statement. A local function, any other lambda and any
/// enclosing expression are not followed.
fn assigned_in_place<'t>(n: Node<'t>, body: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    let Some(mut cur) = links
        .parent(n)
        .filter(|p| p.kind() == "expression_statement")
    else {
        return false;
    };
    loop {
        if cur.id() == body.id() {
            return true;
        }
        let Some(p) = links.parent(cur) else {
            return false;
        };
        let ok = match p.kind() {
            "block"
            | "if_statement"
            | "for_statement"
            | "foreach_statement"
            | "while_statement"
            | "do_statement"
            | "lock_statement"
            | "checked_statement"
            | "unsafe_statement"
            | "fixed_statement"
            | "using_statement"
            | "switch_section"
            | "switch_body"
            | "switch_statement"
            | "try_statement"
            | "catch_clause"
            | "finally_clause"
            | "expression_statement" => true,
            "lambda_expression" | "anonymous_method_expression" => runs_in_place(p, links, source),
            "argument" | "argument_list" => is_lambda(cur) || cur.kind() == "argument",
            "invocation_expression" => {
                cur.kind() == "argument_list"
                    && links
                        .parent(p)
                        .is_some_and(|g| g.kind() == "expression_statement")
            }
            _ => false,
        };
        if !ok {
            return false;
        }
        cur = p;
    }
}

/// `Assert.Multiple(() => { … })` runs its lambda in place.
fn runs_in_place<'t>(lambda: Node<'t>, links: &Links<'t>, source: &str) -> bool {
    links
        .parent(lambda)
        .filter(|p| p.kind() == "argument")
        .and_then(|p| links.parent(p))
        .and_then(|l| links.parent(l))
        .and_then(|c| inv_parts(c, source))
        .is_some_and(|(name, r)| {
            matches!(name, "Multiple" | "MultipleAsync")
                && r.is_some_and(|r| text(r, source).ends_with("Assert"))
        })
}

fn collect_identifiers(n: Node<'_>, source: &str, out: &mut Vec<String>) {
    for d in crate::analyzer::common::descendants(n) {
        if d.kind() == "identifier" {
            let t = text(d, source).to_string();
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
}
