//! Ruby test data flow (CP009, CP012, CP013): RSpec examples, Minitest
//! methods and `test "…" do` blocks.
//!
//! A value is **production-derived** when it comes from a constant the
//! file resolves to the repository's production code: through the symbol
//! index when the whole repository is analysed (`helpers.production`), and
//! from the file alone otherwise (the described class, the class a Minitest
//! case is named after, the classes it instantiates). A value is **mocked**
//! when a stubbed double, or a production object whose method is stubbed
//! (`allow(obj).to receive(:m)`), returns it. Anything else that is not a
//! literal is unknown, and unknown abstains.

use super::*;
use crate::analyzer::common::Assertion;
use crate::analyzer::ruby::{assertion_at, call_parts};

/// Runs CP009, CP012 and CP013 over the Ruby tests the analyzer found.
pub fn analyze_ruby_tests(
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
    let cx = Rb::new(root, source, h);
    let links = crate::walk::Links::new(root);
    let mut groups = Groups::default();
    for t in tests {
        let mut st = St::default();
        cx.seed_enclosing(t.node, &links, &mut groups, &mut st);
        collect_escaped(&cx, t.body, &links, &mut st.escaped);
        cx.body(t.body, &mut st);
        if groups.steps > MOST_SEEDED {
            out.unanalyzed = Some(format!(
                "its example groups hold too many `let`s and hooks for each other to go through (more than {MOST_SEEDED} in all), so what the tests from line {} on compare was not judged: split the file",
                t.node.start_position().row + 1
            ));
            break;
        }
        // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
        if st.budget.exceeded() {
            continue;
        }
        if st.hook_asserts
            || t.checked_outside
            || has_unseen_assertion(t.body, &st.flow, &|d| {
                cx.is_assertion(d)
                    || crate::analyzer::ruby::written_callee(d, source)
                        .is_some_and(|c| h.asserts_at(&c, d))
            })
        {
            st.flow.ignored.clear();
        }
        report_flow(
            &st.flow,
            "Ruby",
            assertion::Family::Ruby,
            file,
            &t.name,
            source,
            out,
        );
    }
}

struct Rb<'a> {
    source: &'a str,
    h: &'a helpers::FileHelpers,
    /// Production constants (`Calculator`, `Billing::Invoice`).
    production: BTreeSet<String>,
    /// The constants the file's example groups describe.
    described: Vec<String>,
    /// What [`Rb::seed_enclosing`] found for the groups around an example,
    /// by those groups.
    seeds: std::cell::RefCell<BTreeMap<Vec<usize>, Seed>>,
}

/// What the example groups of a file say for all that is in them, read once
/// for each: a group can hold thousands of others, and each of those starts
/// from what it says.
#[derive(Default)]
struct Groups<'t> {
    read: BTreeMap<usize, std::rc::Rc<Group<'t>>>,
    /// How many of their statements were gone through, for the whole file.
    steps: usize,
}

/// How many that may be. A file past it is said to be not analysed: what its
/// tests compare was not looked at any more.
const MOST_SEEDED: usize = 1_000_000;

#[derive(Default)]
struct Group<'t> {
    /// `let(:cart) { … }`: the names, and what they are.
    lets: Vec<(Vec<String>, Node<'t>)>,
    /// `before { … }`, `def setup`, and whether it asserts.
    hooks: Vec<(Node<'t>, bool)>,
}

/// The bindings an example starts from (see [`Rb::seed_enclosing`]).
#[derive(Clone)]
struct Seed {
    env: BTreeMap<String, ValueOrigin>,
    mocks: BTreeMap<String, bool>,
    partial: BTreeSet<(String, String)>,
    hook_asserts: bool,
    /// Working them out went past the depth bound (see [`MAX_EVAL_DEPTH`]).
    too_deep: bool,
}

#[derive(Default)]
struct St<'a> {
    env: BTreeMap<String, ValueOrigin>,
    /// Names bound to a double, and whether it was given behaviour.
    mocks: BTreeMap<String, bool>,
    /// `allow(obj).to receive(:m)`: (receiver as written, method).
    partial: BTreeSet<(String, String)>,
    escaped: BTreeSet<String>,
    /// A `before` hook of an enclosing group asserts (sets a message
    /// expectation): the example is checked there.
    hook_asserts: bool,
    /// Every name bound so far, in order (see the branch statements).
    bound: Vec<String>,
    flow: Flow<'a>,
    budget: Budget,
}

/// Classes of the core and standard libraries, and of test libraries.
const LIBRARY_CONSTANTS: &[&str] = &[
    "String",
    "Array",
    "Hash",
    "Struct",
    "Data",
    "Object",
    "BasicObject",
    "Class",
    "Module",
    "Set",
    "Time",
    "Date",
    "DateTime",
    "StringIO",
    "File",
    "Dir",
    "IO",
    "Tempfile",
    "OpenStruct",
    "Mutex",
    "Queue",
    "Thread",
    "Proc",
    "Random",
    "BigDecimal",
    "Logger",
    "URI",
    "Pathname",
    "Rational",
    "Complex",
    "Range",
    "Regexp",
    "Integer",
    "Float",
    "Comparable",
    "Enumerator",
    "Fiber",
    "ConditionVariable",
    "Monitor",
    "Exception",
    "Minitest",
    "RSpec",
    "Rails",
    "ActiveSupport",
    "ActiveRecord",
    "FactoryBot",
    "Faker",
    "JSON",
    "YAML",
    "Timecop",
    "WebMock",
    "VCR",
    "Mocha",
    "Kernel",
    "Process",
    "Signal",
    "ENV",
    "Digest",
    "SecureRandom",
    "Base64",
    "CSV",
    "ERB",
    "Net",
    "Socket",
    "OptionParser",
    "Benchmark",
    "Concurrent",
];

fn is_library_constant(c: &str) -> bool {
    let first = c.split("::").next().unwrap_or(c);
    LIBRARY_CONSTANTS.contains(&first)
        || c.ends_with("Error")
        || c.ends_with("Exception")
        || c.ends_with("Factory")
        || c.ends_with("Helper")
        || c.ends_with("Helpers")
        || c.ends_with("Support")
        || c.ends_with("Fixture")
        || c.ends_with("Builder")
        || c.ends_with("Double")
        || c.ends_with("Stub")
        || c.ends_with("Fake")
        || c.ends_with("Spy")
        || c.ends_with("Mock")
}

/// Methods whose result, on a constant, is a constant.
const PURE_METHODS: &[&str] = &[
    "length",
    "size",
    "count",
    "empty?",
    "any?",
    "none?",
    "nil?",
    "zero?",
    "positive?",
    "negative?",
    "even?",
    "odd?",
    "upcase",
    "downcase",
    "capitalize",
    "strip",
    "lstrip",
    "rstrip",
    "chomp",
    "chars",
    "bytes",
    "lines",
    "split",
    "to_s",
    "to_i",
    "to_f",
    "to_r",
    "to_sym",
    "to_a",
    "to_h",
    "to_str",
    "first",
    "last",
    "min",
    "max",
    "sum",
    "sort",
    "reverse",
    "uniq",
    "flatten",
    "compact",
    "include?",
    "start_with?",
    "end_with?",
    "key?",
    "has_key?",
    "keys",
    "values",
    "fetch",
    "dig",
    "abs",
    "round",
    "floor",
    "ceil",
    "succ",
    "pred",
    "freeze",
    "dup",
    "frozen?",
    "join",
    "+",
    "-",
    "*",
    "/",
    "%",
    "==",
    "eql?",
    "equal?",
    "sub",
    "gsub",
    "tr",
    "center",
    "ljust",
    "rjust",
    "slice",
    "take",
    "drop",
    "zip",
    "inspect",
    "hash",
];

/// Calls whose block runs in place, as part of the example.
const INLINE_BLOCKS: &[&str] = &[
    "aggregate_failures",
    "travel_to",
    "travel",
    "freeze_time",
    "freeze",
    "within",
    "tap",
    "then",
    "times",
    "each",
    "each_with_index",
    "each_pair",
    "stub",
    "with_env",
    "with_options",
    "silence",
    "capture_io",
];

/// Minitest's and Test::Unit's assertions (and Rails' `assert_not_*`).
fn is_library_assertion(m: &str) -> bool {
    let base = m
        .strip_prefix("refute")
        .or_else(|| m.strip_prefix("assert_not"))
        .or_else(|| m.strip_prefix("assert"))
        .unwrap_or(m);
    matches!(
        base,
        "" | "_equal"
            | "_equals"
            | "_nil"
            | "_empty"
            | "_includes"
            | "_include"
            | "_in_delta"
            | "_in_epsilon"
            | "_instance_of"
            | "_kind_of"
            | "_match"
            | "_no_match"
            | "_operator"
            | "_predicate"
            | "_respond_to"
            | "_same"
            | "_true"
            | "_false"
            | "_block"
            | "_path_exists"
            | "_raises"
            | "_raise"
            | "_nothing_raised"
            | "_mock"
            | "_received"
            | "_called"
            | "_output"
            | "_silent"
            | "_throws"
            | "_difference"
            | "_no_difference"
            | "_changes"
            | "_no_changes"
            | "_enqueued_jobs"
            | "_performed_jobs"
            | "_emails"
            | "_response"
            | "_redirected_to"
            | "_select"
            | "_template"
            | "_not_equal"
            | "_not_nil"
            | "_not_same"
    )
}

/// RSpec message-expectation matchers: they check behaviour, not a value.
const BEHAVIOUR_MATCHERS: &[&str] = &[
    "receive",
    "receive_messages",
    "receive_message_chain",
    "have_received",
    "raise_error",
    "raise_exception",
    "change",
    "output",
    "yield_control",
    "yield_with_args",
    "yield_with_no_args",
    "yield_successive_args",
    "throw_symbol",
    "satisfy",
    "make_request",
    "have_enqueued_job",
    "have_been_enqueued",
    "have_enqueued_mail",
    "have_broadcasted_to",
    "perform_under",
];

/// Names of RSpec matchers and argument matchers, as they appear nested
/// inside another matcher.
fn is_matcher_like(m: &str) -> bool {
    m == "be"
        || m.starts_with("be_")
        || m.starts_with("a_")
        || m.starts_with("an_")
        || m.starts_with("have_")
        || m.starts_with("contain_")
        || matches!(
            m,
            "eq" | "eql"
                | "equal"
                | "include"
                | "match"
                | "match_array"
                | "start_with"
                | "end_with"
                | "hash_including"
                | "array_including"
                | "including"
                | "anything"
                | "cover"
                | "all"
                | "exist"
                | "kind_of"
                | "instance_of"
                | "respond_to"
                | "and"
                | "or"
        )
}

/// Discarded calls whose result is the point: predicates, conversions and
/// computations. Ruby methods all return something, so any other name may
/// be a command run for its effect.
fn is_query_name(m: &str) -> bool {
    m.ends_with('?')
        || m.starts_with("to_")
        || [
            "calculate",
            "compute",
            "parse",
            "format",
            "convert",
            "find",
            "total",
            "sum",
            "average",
            "count",
            "price",
            "score",
        ]
        .iter()
        .any(|p| m.starts_with(p))
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    node_text(n, source).trim()
}

fn args_of(call: Node<'_>) -> Vec<Node<'_>> {
    let Some(a) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let mut w = a.walk();
    a.named_children(&mut w).collect()
}

fn block_of(call: Node<'_>) -> Option<Node<'_>> {
    call.child_by_field_name("block")
}

/// The statements of a body, a block or a method.
fn statements(n: Node<'_>) -> Vec<Node<'_>> {
    let mut n = n;
    loop {
        match n.kind() {
            "do_block" | "block" | "method" | "singleton_method" => {
                match n.child_by_field_name("body") {
                    // `do … rescue … ensure … end`: the body is walked as a
                    // `begin`, its rescue clauses as code that may run.
                    Some(b) if has_rescue(b) => return vec![b],
                    Some(b) => n = b,
                    None => return Vec::new(),
                }
            }
            "body_statement" if has_rescue(n) => return vec![n],
            _ => {
                let mut w = n.walk();
                return n
                    .named_children(&mut w)
                    .filter(|c| {
                        !matches!(
                            c.kind(),
                            "block_parameters" | "comment" | "rescue" | "ensure" | "else"
                        )
                    })
                    .collect();
            }
        }
    }
}

/// A body with `rescue` or `ensure` clauses.
fn has_rescue(n: Node<'_>) -> bool {
    let mut w = n.walk();
    n.named_children(&mut w)
        .any(|c| matches!(c.kind(), "rescue" | "ensure"))
}

/// The local, instance variable or constant a receiver chain starts from.
fn root_name(n: Node<'_>, source: &str) -> Option<String> {
    let mut n = n;
    loop {
        match n.kind() {
            "identifier" | "instance_variable" | "constant" | "scope_resolution" => {
                return Some(text(n, source).to_string());
            }
            "call" => n = n.child_by_field_name("receiver")?,
            "element_reference" => n = n.child_by_field_name("object")?,
            "parenthesized_statements" => n = n.named_child(0)?,
            _ => return None,
        }
    }
}

/// `double(…)`, `instance_double(…)`, `spy(…)`, `Minitest::Mock.new`,
/// mocha's `mock(…)`/`stub(…)`; and whether it comes with behaviour
/// (`instance_double(Repo, find: user)`).
fn creates_double(n: Node<'_>, source: &str) -> Option<bool> {
    let (m, recv) = call_parts(n, source)?;
    match recv {
        None if matches!(
            m,
            "double"
                | "instance_double"
                | "class_double"
                | "object_double"
                | "spy"
                | "instance_spy"
                | "class_spy"
                | "object_spy"
                | "mock"
                | "stub"
                | "stub_everything"
        ) =>
        {
            Some(
                args_of(n)
                    .iter()
                    .any(|a| matches!(a.kind(), "pair" | "hash")),
            )
        }
        Some(r) if m == "new" && text(r, source) == "Minitest::Mock" => Some(false),
        _ => None,
    }
}

impl<'a> Rb<'a> {
    fn new(root: Node<'_>, source: &'a str, h: &'a helpers::FileHelpers) -> Self {
        let mut declared = BTreeSet::new();
        let mut production = BTreeSet::new();
        let mut described = Vec::new();
        for n in crate::analyzer::common::descendants(root) {
            match n.kind() {
                "class" | "module" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        let name = text(name, source);
                        declared.insert(name.to_string());
                        if !h.production_indexed && n.kind() == "class" {
                            // `CalculatorTest`, `TestCalculator`.
                            let last = name.rsplit("::").next().unwrap_or(name);
                            let base = last
                                .strip_suffix("Test")
                                .or_else(|| last.strip_suffix("Spec"))
                                .or_else(|| last.strip_prefix("Test"));
                            if let Some(b) = base
                                && b.starts_with(|c: char| c.is_ascii_uppercase())
                                && !is_library_constant(b)
                            {
                                production.insert(b.to_string());
                            }
                        }
                    }
                }
                "call" => {
                    let Some((m, recv)) = call_parts(n, source) else {
                        continue;
                    };
                    let on_rspec = recv.is_none_or(|r| text(r, source) == "RSpec");
                    if on_rspec
                        && matches!(m, "describe" | "context" | "feature")
                        && let Some(first) = args_of(n).first()
                        && matches!(first.kind(), "constant" | "scope_resolution")
                    {
                        let c = text(*first, source).trim_start_matches("::").to_string();
                        if !is_library_constant(&c) {
                            described.push(c.clone());
                            if !h.production_indexed {
                                production.insert(c);
                            }
                        }
                    }
                    if !h.production_indexed
                        && m == "new"
                        && let Some(r) = recv
                        && matches!(r.kind(), "constant" | "scope_resolution")
                    {
                        let c = text(r, source).trim_start_matches("::");
                        if !is_library_constant(c) {
                            production.insert(c.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        if h.production_indexed {
            production = h.production.clone();
        }
        production.retain(|n| !declared.contains(n));
        // `Billing::Invoice` also answers to `Invoice` inside its module.
        Rb {
            source,
            h,
            production,
            described,
            seeds: Default::default(),
        }
    }

    fn is_production_constant(&self, c: &str) -> bool {
        let c = c.trim_start_matches("::");
        self.production.contains(c)
            || c.rsplit("::")
                .next()
                .is_some_and(|last| last != c && self.production.contains(last))
    }

    /// `let`/`subject` definitions and `before`/`setup` assignments of
    /// the groups around an example: production objects and doubles it
    /// can use. Anything else stays unknown.
    fn seed_enclosing<'t>(
        &self,
        test: Node<'t>,
        links: &crate::walk::Links<'t>,
        groups: &mut Groups<'t>,
        st: &mut St<'_>,
    ) {
        let mut bodies: Vec<Node<'t>> = links
            .ancestors(test)
            .filter(|p| matches!(p.kind(), "body_statement" | "block_body"))
            .take(MAX_EVAL_DEPTH + 1)
            .collect();
        // Every group is read for the examples of each one inside it, which
        // takes time by the square of the nesting: not judged past a bound.
        if bodies.len() > MAX_EVAL_DEPTH {
            st.budget.abstain();
            return;
        }
        bodies.reverse();
        // The seed depends only on the groups around the example: computed
        // once per group, not once per example.
        let key: Vec<usize> = bodies.iter().map(|b| b.id()).collect();
        if let Some(seed) = self.seeds.borrow().get(&key) {
            st.env = seed.env.clone();
            st.mocks = seed.mocks.clone();
            st.partial = seed.partial.clone();
            st.hook_asserts = seed.hook_asserts;
            if seed.too_deep {
                st.budget.abstain();
            }
            return;
        }
        let all: Vec<_> = bodies.iter().map(|b| self.group(*b, groups)).collect();
        // The names are gone through twice, see `seed_groups`.
        let steps: usize = all.iter().map(|g| 2 * g.lets.len() + g.hooks.len()).sum();
        groups.steps += steps;
        crate::walk::count(steps);
        if groups.steps > MOST_SEEDED {
            return;
        }
        self.seed_groups(&all, st);
        self.seeds.borrow_mut().insert(
            key,
            Seed {
                env: st.env.clone(),
                mocks: st.mocks.clone(),
                partial: st.partial.clone(),
                hook_asserts: st.hook_asserts,
                too_deep: st.budget.exceeded(),
            },
        );
    }

    /// What the group with this body says itself.
    fn group<'t>(&self, body: Node<'t>, groups: &mut Groups<'t>) -> std::rc::Rc<Group<'t>> {
        if let Some(known) = groups.read.get(&body.id()) {
            return known.clone();
        }
        let source = self.source;
        let mut group = Group::default();
        let mut w = body.walk();
        for c in body.named_children(&mut w) {
            crate::walk::count(1);
            let call = call_parts(c, source).filter(|(_, on)| on.is_none());
            let m = call.map_or("", |(m, _)| m);
            if matches!(m, "let" | "let!" | "subject" | "subject!") {
                let value = block_of(c).and_then(|b| statements(b).last().copied());
                let Some(value) = value else { continue };
                let mut names = Vec::new();
                if let Some(first) = args_of(c).first() {
                    names.push(text(*first, source).trim_start_matches(':').to_string());
                }
                if m.starts_with("subject") {
                    names.push("subject".to_string());
                }
                group.lets.push((names, value));
                continue;
            }
            let setup = c.kind() == "method"
                && (c.child_by_field_name("name")).is_some_and(|n| text(n, source) == "setup");
            let hook = match m {
                "before" => block_of(c),
                _ => setup.then_some(c),
            };
            if let Some(hook) = hook {
                group.hooks.push((hook, self.asserts_within(hook)));
            }
        }
        let group = std::rc::Rc::new(group);
        groups.read.insert(body.id(), group.clone());
        group
    }

    fn seed_groups(&self, groups: &[std::rc::Rc<Group<'_>>], st: &mut St<'_>) {
        let source = self.source;
        // Lets are lazy and may name each other: two passes.
        for _ in 0..2 {
            for (names, value) in groups.iter().flat_map(|g| &g.lets) {
                if let Some(stubbed) = creates_double(*value, source) {
                    for n in names {
                        let s = st.mocks.get(n).copied().unwrap_or(false) || stubbed;
                        st.mocks.insert(n.clone(), s);
                    }
                    continue;
                }
                let o = self.eval(*value, st);
                if matches!(
                    o,
                    ValueOrigin::ProductionDerived | ValueOrigin::MockedProduction
                ) {
                    for n in names {
                        st.env.insert(n.clone(), o);
                    }
                }
            }
        }
        // `before { allow(x).to receive(:m) }`, `before { @calc = … }`,
        // and Minitest's `def setup`.
        for (hook, asserts) in groups.iter().flat_map(|g| &g.hooks) {
            st.hook_asserts |= asserts;
            for s in statements(*hook) {
                match s.kind() {
                    "assignment" => {
                        if let (Some(l), Some(r)) = (
                            s.child_by_field_name("left"),
                            s.child_by_field_name("right"),
                        ) && l.kind() == "instance_variable"
                        {
                            let name = text(l, source).to_string();
                            if let Some(stubbed) = creates_double(r, source) {
                                st.mocks.insert(name, stubbed);
                                continue;
                            }
                            let o = self.eval(r, st);
                            if matches!(
                                o,
                                ValueOrigin::ProductionDerived | ValueOrigin::MockedProduction
                            ) {
                                st.env.insert(name, o);
                            }
                        }
                    }
                    "call" => {
                        self.note_stub(s, st);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Records the behaviour a stubbing statement gives: `allow(x).to
    /// receive(:m)`, `x.stub(:m, v)`, `x.stubs(:m)`, `x.expect(:m, v)`.
    /// True when the statement stubs.
    fn note_stub(&self, n: Node<'_>, st: &mut St<'_>) -> bool {
        let source = self.source;
        let Some((m, recv)) = call_parts(n, source) else {
            return false;
        };
        let target_methods = |n: Node<'_>| -> Vec<String> {
            // `receive(:m)`, `receive(:m).and_return(v)`, `receive_messages(a: 1)`.
            let mut out = Vec::new();
            for d in crate::analyzer::common::descendants(n) {
                if let Some((dm, None)) = call_parts(d, source) {
                    match dm {
                        "receive" => {
                            if let Some(a) = args_of(d).first() {
                                out.push(text(*a, source).trim_start_matches(':').to_string());
                            }
                        }
                        "receive_messages" => {
                            for a in args_of(d) {
                                for p in crate::analyzer::common::descendants(a) {
                                    if p.kind() == "pair"
                                        && let Some(k) = p.child_by_field_name("key")
                                    {
                                        out.push(
                                            text(k, source)
                                                .trim_start_matches(':')
                                                .trim_end_matches(':')
                                                .to_string(),
                                        );
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            out
        };
        match (m, recv) {
            ("to", Some(r)) => {
                let Some(("allow", None)) = call_parts(r, source) else {
                    return false;
                };
                // `receive(:m).and_call_original`, `.and_wrap_original`:
                // the real method still runs, nothing is stubbed.
                let t = text(n, source);
                if t.contains("and_call_original") || t.contains("and_wrap_original") {
                    return true;
                }
                let Some(target) = args_of(r).first().copied() else {
                    return true;
                };
                let t = text(target, source).to_string();
                if let Some(s) = st.mocks.get_mut(&t) {
                    *s = true;
                    return true;
                }
                for method in args_of(n).into_iter().flat_map(target_methods) {
                    st.partial.insert((t.clone(), method));
                }
                true
            }
            ("stub" | "stubs" | "expects" | "expect", Some(r)) => {
                let t = text(r, source).to_string();
                if let Some(s) = st.mocks.get_mut(&t) {
                    *s = true;
                    return true;
                }
                if m == "expect" {
                    return false;
                }
                if let Some(a) = args_of(n).first() {
                    st.partial
                        .insert((t, text(*a, source).trim_start_matches(':').to_string()));
                }
                true
            }
            _ => false,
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
        self.stmt_at(n, st);
        st.budget.leave();
    }

    fn stmt_at<'t>(&self, n: Node<'t>, st: &mut St<'t>)
    where
        'a: 't,
    {
        let source = self.source;
        match n.kind() {
            "assignment" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return;
                };
                if !matches!(l.kind(), "identifier" | "instance_variable") {
                    return;
                }
                let name = text(l, source).to_string();
                if let Some(stubbed) = creates_double(r, source) {
                    st.env.remove(&name);
                    st.mocks.insert(name, stubbed);
                    return;
                }
                let origin = if self.is_assertion(r) {
                    self.record_assertion(r, n, st);
                    ValueOrigin::Unknown
                } else {
                    self.eval(r, st)
                };
                st.mocks.remove(&name);
                st.bound.push(name.clone());
                st.env.insert(name, origin);
            }
            "operator_assignment" => {
                if let Some(l) = n.child_by_field_name("left") {
                    st.bound.push(text(l, source).to_string());
                    st.env
                        .insert(text(l, source).to_string(), ValueOrigin::Unknown);
                }
            }
            "call" => self.expr_stmt(n, st),
            "if"
            | "unless"
            | "while"
            | "until"
            | "for"
            | "case"
            | "begin"
            | "if_modifier"
            | "unless_modifier"
            | "while_modifier"
            | "until_modifier"
            | "then"
            | "else"
            | "when"
            | "body_statement"
            | "parenthesized_statements" => {
                let before = st.env.clone();
                let bound_mark = st.bound.len();
                let ignored_before = st.flow.ignored.len();
                let rescues = matches!(n.kind(), "begin" | "body_statement") && {
                    let mut w = n.walk();
                    n.named_children(&mut w).any(|c| c.kind() == "rescue")
                };
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    match c.kind() {
                        "then" | "else" | "when" | "if" | "unless" | "elsif" | "begin"
                        | "body_statement" => self.stmt(c, st),
                        // Runs after any part of the body: what the body
                        // bound may or may not have been bound.
                        "ensure" => {
                            for name in &st.bound[bound_mark..] {
                                if let Some(cur) = st.env.get_mut(name) {
                                    *cur = join_strict(*cur, ValueOrigin::Unknown);
                                }
                            }
                            self.body(c, st)
                        }
                        // Runs only when the code under test raises.
                        "rescue" => {
                            if let Some(b) = c.child_by_field_name("body") {
                                self.body_conditionally(b, st);
                            }
                        }
                        _ if matches!(
                            n.kind(),
                            "begin"
                                | "then"
                                | "else"
                                | "body_statement"
                                | "parenthesized_statements"
                        ) || (n.kind().ends_with("_modifier")
                            && Some(c) == n.child_by_field_name("body")) =>
                        {
                            self.stmt(c, st)
                        }
                        "do" if matches!(n.kind(), "for" | "while" | "until") => self.body(c, st),
                        _ => {}
                    }
                }
                // `begin; call; rescue E; end` expects `call` to raise.
                if rescues {
                    st.flow.ignored.truncate(ignored_before);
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
            "elsif" => {
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if matches!(c.kind(), "then" | "else" | "elsif") {
                        self.stmt(c, st);
                    }
                }
            }
            _ => {}
        }
    }

    fn is_assertion(&self, n: Node<'_>) -> bool {
        matches!(assertion_at(n, self.source), Assertion::Yes)
            && !crate::analyzer::ruby::written_callee(n, self.source)
                .is_some_and(|c| self.h.hollow_at(&c, n))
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
        if self.note_stub(n, st) {
            return;
        }
        let Some((m, recv)) = call_parts(n, source) else {
            return;
        };
        if let Some(callee) = crate::analyzer::ruby::written_callee(n, source)
            && self.h.asserts_at(&callee, n)
        {
            self.record_unknown_assertion(n, st);
            return;
        }
        if let Some(b) = block_of(n) {
            if INLINE_BLOCKS.contains(&m) {
                // `Calc.stub(:rate, 2) do … end` stubs while its block runs.
                let mut added = None;
                if m == "stub"
                    && let (Some(r), Some(a)) = (recv, args_of(n).first())
                {
                    let key = (
                        text(r, source).to_string(),
                        text(*a, source).trim_start_matches(':').to_string(),
                    );
                    if st.partial.insert(key.clone()) {
                        added = Some(key);
                    }
                }
                self.body_conditionally(b, st);
                if let Some(k) = added {
                    st.partial.remove(&k);
                }
                return;
            }
            if self.asserts_within(b) {
                self.record_unknown_assertion(n, st);
                return;
            }
        }
        if let Some(sym) = self.production_call(n, m, recv, st) {
            let mut ids = Vec::new();
            collect_identifiers(n, source, &mut ids);
            st.flow.ignored.push((n, sym, ids));
        }
    }

    fn asserts_within(&self, n: Node<'_>) -> bool {
        crate::analyzer::common::descendants(n)
            .into_iter()
            .any(|d| {
                self.is_assertion(d)
                    || crate::analyzer::ruby::written_callee(d, self.source)
                        .is_some_and(|c| self.h.asserts_at(&c, d))
            })
    }

    /// A discarded query on a production object or class: a predicate,
    /// a conversion or a computation (see [`is_query_name`]).
    fn production_call(
        &self,
        n: Node<'_>,
        m: &str,
        recv: Option<Node<'_>>,
        st: &St<'_>,
    ) -> Option<String> {
        let r = recv?;
        if !is_query_name(m) || m.ends_with('!') || m.ends_with('=') || block_of(n).is_some() {
            return None;
        }
        if root_name(r, self.source).is_some_and(|x| st.mocks.contains_key(&x)) {
            return None;
        }
        (self.eval(r, st) == ValueOrigin::ProductionDerived)
            .then(|| format!("{}.{m}", helpers::as_written(text(r, self.source))))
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
        if let Some(("flunk" | "fail", None)) = call_parts(n, source) {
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

    /// What an assertion checks: its subject and the arguments of its
    /// matcher. A block subject (`expect { … }`, `assert_raises { … }`)
    /// and message expectations check behaviour, not a value: unknown.
    fn assertion_origin(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        let Some((m, recv)) = call_parts(n, source) else {
            return ValueOrigin::Unknown;
        };
        if block_of(n).is_some() {
            return ValueOrigin::Unknown;
        }
        let args = args_of(n);
        match m {
            "to" | "not_to" | "to_not" | "should" | "should_not" => {
                let subject = match recv {
                    Some(r) if r.kind() == "identifier" && text(r, source) == "is_expected" => {
                        self.lookup("subject", st)
                    }
                    Some(r) => match call_parts(r, source) {
                        Some(("expect", None)) if m.starts_with("to") || m.starts_with("not") => {
                            if block_of(r).is_some() {
                                return ValueOrigin::Unknown;
                            }
                            let a = args_of(r);
                            if a.is_empty() {
                                return ValueOrigin::Unknown;
                            }
                            a.iter().fold(ValueOrigin::LocalPure, |o, x| {
                                join_strict(o, self.eval(*x, st))
                            })
                        }
                        _ if m.starts_with("should") => self.eval(r, st),
                        _ => return ValueOrigin::Unknown,
                    },
                    None => return ValueOrigin::Unknown,
                };
                if args.is_empty() {
                    return ValueOrigin::Unknown;
                }
                args.iter()
                    .fold(subject, |o, a| join_strict(o, self.eval_matcher(*a, st)))
            }
            _ if m.starts_with("must_") || m.starts_with("wont_") => {
                let subject = match recv {
                    Some(r) => match call_parts(r, source) {
                        Some(("_" | "value" | "expect", None)) => {
                            if block_of(r).is_some() {
                                return ValueOrigin::Unknown;
                            }
                            args_of(r).iter().fold(ValueOrigin::LocalPure, |o, x| {
                                join_strict(o, self.eval(*x, st))
                            })
                        }
                        _ => self.eval(r, st),
                    },
                    None => return ValueOrigin::Unknown,
                };
                if matches!(
                    m,
                    "must_raise" | "must_output" | "must_be_silent" | "must_throw"
                ) {
                    return ValueOrigin::Unknown;
                }
                args.iter()
                    .fold(subject, |o, a| join_strict(o, self.eval(*a, st)))
            }
            // A helper of the project's own (`assert_query "a=1", "a" => "1"`)
            // checks whatever it computes from its arguments.
            _ if (m.starts_with("assert") || m.starts_with("refute"))
                && recv.is_none()
                && !is_library_assertion(m) =>
            {
                ValueOrigin::Unknown
            }
            _ if (m.starts_with("assert") || m.starts_with("refute")) && recv.is_none() => {
                if matches!(
                    m,
                    "assert_raises"
                        | "assert_raise"
                        | "assert_nothing_raised"
                        | "assert_mock"
                        | "assert_received"
                        | "assert_called"
                        | "assert_not_called"
                        | "assert_output"
                        | "assert_silent"
                        | "assert_throws"
                        | "assert_difference"
                        | "assert_no_difference"
                        | "assert_changes"
                        | "assert_no_changes"
                        | "assert_enqueued_jobs"
                        | "assert_performed_jobs"
                        | "assert_emails"
                        | "assert_response"
                        | "assert_redirected_to"
                        | "assert_select"
                        | "assert_template"
                ) || args.is_empty()
                {
                    return ValueOrigin::Unknown;
                }
                // The trailing message is not a checked value.
                let checked: Vec<Node<'_>> = match m {
                    "assert" | "refute" | "assert_nil" | "refute_nil" | "assert_empty"
                    | "refute_empty" | "assert_predicate" => args.iter().take(1).copied().collect(),
                    _ => args.clone(),
                };
                checked.iter().fold(ValueOrigin::LocalPure, |o, a| {
                    if a.kind() == "pair" {
                        o
                    } else {
                        join_strict(o, self.eval(*a, st))
                    }
                })
            }
            _ => ValueOrigin::Unknown,
        }
    }

    /// A matcher: built from its arguments (`eq(5)`, `be_within(1).of(3)`,
    /// `be > 3`, `be_valid`), except message expectations.
    fn eval_matcher(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        if !st.budget.enter() {
            return ValueOrigin::Unknown;
        }
        let o = self.matcher(n, st);
        st.budget.leave();
        o
    }

    fn matcher(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        match n.kind() {
            "identifier" => {
                let name = text(n, source);
                if st.env.contains_key(name) || st.mocks.contains_key(name) {
                    self.eval(n, st)
                } else {
                    ValueOrigin::LocalPure
                }
            }
            "call" => {
                let Some((m, recv)) = call_parts(n, source) else {
                    return ValueOrigin::Unknown;
                };
                if BEHAVIOUR_MATCHERS.contains(&m) || block_of(n).is_some() {
                    return ValueOrigin::Unknown;
                }
                if recv.is_none() && (st.env.contains_key(m) || st.mocks.contains_key(m)) {
                    return self.eval(n, st);
                }
                let mut out = match recv {
                    // `eq(1).and eq(2)`, `be_within(1).of(3)`.
                    Some(r) => self.eval_matcher_part(r, st),
                    None => ValueOrigin::LocalPure,
                };
                for a in args_of(n) {
                    out = join_strict(
                        out,
                        if a.kind() == "pair" {
                            a.child_by_field_name("value")
                                .map(|v| self.eval_matcher_part(v, st))
                                .unwrap_or(ValueOrigin::Unknown)
                        } else {
                            self.eval_matcher_part(a, st)
                        },
                    );
                }
                out
            }
            "binary" => {
                let mut out = ValueOrigin::LocalPure;
                for side in ["left", "right"] {
                    if let Some(c) = n.child_by_field_name(side) {
                        out = join_strict(out, self.eval_matcher_part(c, st));
                    }
                }
                out
            }
            _ => self.eval(n, st),
        }
    }

    /// A receiver or argument inside a matcher: a nested matcher
    /// (`eq(1).and eq(2)`, `include(a_hash_including(a: 1))`, `be > 3`) is
    /// built from its arguments; anything else is a value, evaluated as
    /// one (`eq(helper.compute)` reads `helper`, unknown when unknown).
    fn eval_matcher_part(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        // A matcher's name: not a local, a `let` or a double.
        let matcher =
            |m: &str| is_matcher_like(m) && !st.env.contains_key(m) && !st.mocks.contains_key(m);
        let nested = match n.kind() {
            "identifier" => {
                if matcher(text(n, source)) {
                    return ValueOrigin::LocalPure;
                }
                false
            }
            "call" => match call_parts(n, source) {
                Some((m, None)) => matcher(m),
                // A chained matcher: `be_within(1).of(3)`.
                Some((_, Some(r))) => {
                    call_parts(r, source).is_some_and(|(rm, rr)| rr.is_none() && matcher(rm))
                }
                None => false,
            },
            _ => false,
        };
        if nested {
            self.eval_matcher(n, st)
        } else {
            self.eval(n, st)
        }
    }

    fn lookup(&self, name: &str, st: &St<'_>) -> ValueOrigin {
        if st.mocks.contains_key(name) {
            return ValueOrigin::Unknown;
        }
        match st.env.get(name) {
            Some(o) if *o == ValueOrigin::LocalPure && st.escaped.contains(name) => {
                ValueOrigin::Unknown
            }
            Some(o) => *o,
            None => ValueOrigin::Unknown,
        }
    }

    /// The origin of an expression. Iterative over operators, brackets,
    /// string interpolations and collection literals (see
    /// [`eval_joined`]); a receiver and a call recurse within the test's
    /// [`Budget`].
    fn eval(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        eval_joined(&st.budget, n, join_strict, |n, work| {
            self.eval_step(n, st, work)
        })
    }

    /// One node of [`Rb::eval`]: its value, or [`ValueOrigin::LocalPure`]
    /// after pushing the operands whose join it is.
    fn eval_step<'t>(&self, n: Node<'t>, st: &St<'_>, work: &mut Vec<Node<'t>>) -> ValueOrigin {
        let source = self.source;
        match n.kind() {
            "integer" | "float" | "rational" | "complex" | "true" | "false" | "nil"
            | "simple_symbol" | "character" | "hash_key_symbol" => ValueOrigin::LocalPure,
            "string" | "delimited_symbol" | "heredoc_body" => {
                let mut w = n.walk();
                for c in n.named_children(&mut w) {
                    if c.kind() == "interpolation" {
                        let mut w2 = c.walk();
                        work.extend(c.named_children(&mut w2));
                    }
                }
                ValueOrigin::LocalPure
            }
            "array"
            | "hash"
            | "pair"
            | "range"
            | "parenthesized_statements"
            | "binary"
            | "unary"
            | "conditional" => {
                let mut w = n.walk();
                work.extend(n.named_children(&mut w).filter(|c| c.kind() != "comment"));
                ValueOrigin::LocalPure
            }
            "identifier" | "instance_variable" => {
                let name = text(n, source);
                if name == "described_class" {
                    return if self
                        .described
                        .last()
                        .is_some_and(|c| self.is_production_constant(c))
                    {
                        ValueOrigin::ProductionDerived
                    } else {
                        ValueOrigin::Unknown
                    };
                }
                self.lookup(name, st)
            }
            "constant" | "scope_resolution" => {
                if self.is_production_constant(text(n, source)) {
                    ValueOrigin::ProductionDerived
                } else {
                    ValueOrigin::Unknown
                }
            }
            "call" => self.eval_call(n, st),
            _ => ValueOrigin::Unknown,
        }
    }

    fn eval_call(&self, n: Node<'_>, st: &St<'_>) -> ValueOrigin {
        let source = self.source;
        let Some((m, recv)) = call_parts(n, source) else {
            return ValueOrigin::Unknown;
        };
        let Some(r) = recv else {
            // A `let` read with parentheses, or `subject`.
            if args_of(n).is_empty() && block_of(n).is_none() {
                return self.lookup(m, st);
            }
            return ValueOrigin::Unknown;
        };
        if creates_double(n, source).is_some() {
            return ValueOrigin::Unknown;
        }
        let rt = text(r, source);
        if let Some(stubbed) = st.mocks.get(rt) {
            return if *stubbed {
                ValueOrigin::MockedProduction
            } else {
                ValueOrigin::Unknown
            };
        }
        let recv_origin = self.eval(r, st);
        if recv_origin == ValueOrigin::ProductionDerived
            && st.partial.contains(&(rt.to_string(), m.to_string()))
        {
            return ValueOrigin::MockedProduction;
        }
        let block = block_of(n).is_some();
        match recv_origin {
            ValueOrigin::ProductionDerived => ValueOrigin::ProductionDerived,
            ValueOrigin::MockedProduction => ValueOrigin::MockedProduction,
            ValueOrigin::LocalPure if PURE_METHODS.contains(&m) && !block => {
                args_of(n).into_iter().fold(ValueOrigin::LocalPure, |o, a| {
                    join_strict(o, self.eval(a, st))
                })
            }
            _ => ValueOrigin::Unknown,
        }
    }
}

/// Locals mutated or handed to other code within the example: compound
/// assignments, `<<`, assignments inside blocks, call arguments and
/// receivers of calls that are not assertions or pure methods.
fn collect_escaped<'t>(
    cx: &Rb<'_>,
    body: Node<'t>,
    links: &crate::walk::Links<'t>,
    out: &mut BTreeSet<String>,
) {
    let source = cx.source;
    // (node, inside a block that may run later, inside an assertion,
    // inside an argument of a call or a container that may keep it)
    let mut stack = vec![(body, false, false, false)];
    while let Some((n, in_block, in_assert, kept)) = stack.pop() {
        // `f(x)`, `f(key: x)`, `f([x])`, `{ list: a }`, `[a]`: `x` and `a`
        // are reachable through the call or the container. Not the name
        // of a method called (`f(g.h)`).
        if kept
            && matches!(n.kind(), "identifier" | "instance_variable")
            && links.parent(n).is_none_or(|p| {
                p.kind() != "call"
                    || p.child_by_field_name("method")
                        .is_none_or(|m| m.id() != n.id())
            })
        {
            out.insert(text(n, source).to_string());
        }
        // The child whose whole subtree is kept, if any.
        let mut keeps: Option<Node<'t>> = None;
        match n.kind() {
            // A block captures what it reads.
            "identifier" | "instance_variable" if in_block => {
                out.insert(text(n, source).to_string());
            }
            "operator_assignment" => {
                if let Some(r) = n
                    .child_by_field_name("left")
                    .and_then(|l| root_name(l, source))
                {
                    out.insert(r);
                }
            }
            "assignment" => {
                let (left, right) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                );
                // `a, b = …`: a multiple assignment; and an assignment the
                // statement walk does not follow (`ok and called = true`).
                if let Some(l) = left
                    && (l.kind() == "left_assignment_list"
                        || !assigned_in_place(n, body, links, source))
                {
                    for d in std::iter::once(l).chain(crate::analyzer::common::descendants(l)) {
                        if matches!(d.kind(), "identifier" | "instance_variable") {
                            out.insert(text(d, source).to_string());
                        }
                    }
                }
                // `b = a`: `a` is now reachable through `b`.
                if let Some(r) = right
                    && matches!(r.kind(), "identifier" | "instance_variable")
                {
                    out.insert(text(r, source).to_string());
                }
            }
            // `{ list: a }`, `[a]`: `a` is reachable through the container.
            "array" | "hash" if !in_assert => keeps = Some(n),
            "binary" => {
                if n.child_by_field_name("operator")
                    .is_some_and(|o| text(o, source) == "<<")
                    && let Some(r) = n
                        .child_by_field_name("left")
                        .and_then(|l| root_name(l, source))
                {
                    out.insert(r);
                }
            }
            "element_reference" if !in_assert => {
                // `h[:k] = v` reaches here through its assignment.
                if links.parent(n).is_some_and(|p| {
                    matches!(p.kind(), "assignment" | "operator_assignment")
                        && p.child_by_field_name("left")
                            .is_some_and(|l| l.id() == n.id())
                }) && let Some(r) = root_name(n, source)
                {
                    out.insert(r);
                }
            }
            // An assertion reads its operands.
            "call" if !in_assert && !cx.is_assertion(n) => {
                // Every argument (the argument list holds nothing else
                // that names a variable).
                keeps = n.child_by_field_name("arguments");
                if let Some((m, Some(r))) = call_parts(n, source)
                    && !PURE_METHODS.contains(&m)
                    && let Some(root) = root_name(r, source)
                {
                    out.insert(root);
                }
            }
            _ => {}
        }
        let assert = in_assert || cx.is_assertion(n);
        let nested = in_block
            || (matches!(n.kind(), "block" | "do_block" | "lambda")
                && n.id() != body.id()
                && !runs_in_place(n, links, source));
        let kept_here = kept || keeps == Some(n);
        let mut w = n.walk();
        for c in n.children(&mut w) {
            stack.push((c, nested, assert, kept_here || keeps == Some(c)));
        }
    }
}

/// True when the assignment `n` is a statement the statement walk of
/// `body` reaches: every node between them is a body, a branch, loop,
/// `begin`/`rescue`/`ensure` clause or modifier (as its body, not its
/// condition), or the block of an in-place call made as a statement.
fn assigned_in_place<'t>(
    n: Node<'t>,
    body: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
) -> bool {
    let mut cur = n;
    while let Some(p) = links.parent(cur) {
        if cur.id() == body.id() {
            return true;
        }
        let ok = match p.kind() {
            "body_statement"
            | "then"
            | "else"
            | "ensure"
            | "begin"
            | "block_body"
            | "do"
            | "parenthesized_statements"
            | "elsif"
            | "case"
            | "when" => {
                !matches!(cur.kind(), "pattern")
                    && p.child_by_field_name("value") != Some(cur)
                    && p.child_by_field_name("condition") != Some(cur)
            }
            "rescue" => p.child_by_field_name("body") == Some(cur),
            "if" | "unless" | "while" | "until" | "for" | "if_modifier" | "unless_modifier"
            | "while_modifier" | "until_modifier" => {
                p.child_by_field_name("condition") != Some(cur)
                    && p.child_by_field_name("value") != Some(cur)
            }
            "do_block" | "block" => p.id() == body.id() || runs_in_place(p, links, source),
            // The call owning an in-place block, itself a statement.
            "call" => {
                p.child_by_field_name("block") == Some(cur)
                    && links.parent(p).is_some_and(|g| {
                        matches!(
                            g.kind(),
                            "body_statement" | "then" | "else" | "ensure" | "begin" | "block_body"
                        )
                    })
            }
            _ => false,
        };
        if !ok {
            return false;
        }
        cur = p;
    }
    false
}

/// The block of `aggregate_failures`, `travel_to`, `each`, …: run in place.
fn runs_in_place<'t>(block: Node<'t>, links: &crate::walk::Links<'t>, source: &str) -> bool {
    links
        .parent(block)
        .and_then(|c| call_parts(c, source))
        .is_some_and(|(m, _)| INLINE_BLOCKS.contains(&m))
}

fn collect_identifiers(n: Node<'_>, source: &str, out: &mut Vec<String>) {
    for d in crate::analyzer::common::descendants(n) {
        if matches!(d.kind(), "identifier" | "instance_variable") {
            let t = text(d, source).to_string();
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
}
