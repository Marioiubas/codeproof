//! Python test data-flow (CP009, CP012, CP013).

use super::py_stand_ins::TestStandIns;
use super::stand_in::Says;
use super::*;

// ============================================================================
// Python Intraprocedural Assertion Data-Flow Analysis (CP009, CP012, CP013)
// ============================================================================

/// Runs conservative intraprocedural data-flow analysis on Python test files.
pub fn analyze_python_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let h = helpers::python_file_helpers(root, source).with_package(None);
    analyze_python_dataflow_with_helpers(root, source, file, h, out);
}

/// [`analyze_python_dataflow`], with the helpers the file sees from its
/// package and imports: a call to an asserting helper is an assertion, not
/// a discarded return value.
pub fn analyze_python_dataflow_with_helpers(
    root: Node<'_>,
    source: &str,
    file: &str,
    mut h: helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    let mut imports = collect_python_imports(root, source);
    h.imported_asserting
        .extend(helpers::python_testing_imports(root, source));
    imports.helpers = Some(h);
    visit_python_tests(root, source, file, &imports, out);
}

#[derive(Debug, Default)]
pub(super) struct PyImportTable {
    symbols: BTreeMap<String, String>,
    modules: BTreeSet<String>,
    helpers: Option<helpers::FileHelpers>,
}

impl PyImportTable {
    fn names(&self) -> &super::py_names::Names {
        static NONE: super::py_names::Names = super::py_names::Names::new();
        self.helpers.as_ref().map_or(&NONE, |h| &h.py_names)
    }

    /// Whether `name` is imported from something that is not test code.
    pub(super) fn is_code(&self, name: &str) -> bool {
        (self.symbols.contains_key(name) || self.modules.contains(name))
            && !matches!(name, "conftest" | "test" | "tests" | "testing")
            && !(self.helpers.as_ref()).is_some_and(|h| h.of_tests.contains(name))
    }
}

pub(super) fn is_python_stdlib_or_test_mod(mod_name: &str) -> bool {
    let top = mod_name
        .trim_start_matches('.')
        .split('.')
        .next()
        .unwrap_or("");
    super::helpers::is_python_stdlib(top)
}

pub(super) fn collect_python_imports(root: Node<'_>, source: &str) -> PyImportTable {
    let mut table = PyImportTable::default();
    let mut w = root.walk();
    for ch in root.children(&mut w) {
        match ch.kind() {
            "import_statement" => {
                let raw = node_text(ch, source);
                if let Some(rest) = raw.strip_prefix("import ") {
                    for part in rest.split(',') {
                        let p = part.trim();
                        if let Some((m, alias)) = p.split_once(" as ") {
                            let m_clean = m.trim();
                            if !is_python_stdlib_or_test_mod(m_clean) {
                                table.modules.insert(alias.trim().to_string());
                            }
                        } else if !is_python_stdlib_or_test_mod(p) {
                            let leaf = p.split('.').next().unwrap_or(p).trim();
                            table.modules.insert(leaf.to_string());
                        }
                    }
                }
            }
            "import_from_statement" => {
                if let Some(mod_node) = ch.child_by_field_name("module_name") {
                    let mod_name = node_text(mod_node, source).trim().to_string();
                    if is_python_stdlib_or_test_mod(&mod_name) {
                        continue;
                    }
                    let text = node_text(ch, source);
                    if let Some((_, rhs)) = text.split_once(" import ") {
                        for item in rhs.trim().trim_matches(|c| c == '(' || c == ')').split(',') {
                            let item = item.trim();
                            if item.is_empty() || item == "*" {
                                continue;
                            }
                            let name = item
                                .split_once(" as ")
                                .map(|(_, a)| a.trim())
                                .unwrap_or(item);
                            table.symbols.insert(name.to_string(), mod_name.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    table
}

/// Analyses every test function under `root`, in document order.
/// Iterative: a test function is not searched for nested tests.
pub(super) fn visit_python_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    imports: &PyImportTable,
    out: &mut FileAnalysis,
) {
    let fam = crate::walk::Links::new(root);
    static NONE: super::shapes::Shapes = super::shapes::Shapes::new();
    let shapes = imports.helpers.as_ref().map_or(&NONE, |h| &h.shapes);
    let stand_ins = super::py_stand_ins::FileStandIns::new(root, source, file, shapes);
    crate::walk::preorder(root, |node, _| {
        if node.kind() != "function_definition" {
            return Visit::Descend;
        }
        let fn_name = node
            .child_by_field_name("name")
            .map(|n| node_text(n, source).trim().to_string())
            .unwrap_or_default();
        let Some(body) = node
            .child_by_field_name("body")
            .filter(|_| helpers::python_is_test_function(node, &fam, source, file))
        else {
            return Visit::Descend;
        };
        let mut decorators = Vec::new();
        let mut above = Vec::new();
        if let Some(parent) = fam.parent(node)
            && parent.kind() == "decorated_definition"
        {
            let mut dw = parent.walk();
            for ch in parent.children(&mut dw) {
                if ch.kind() == "decorator" {
                    decorators.push(helpers::python_decorator(ch, source).to_string());
                    let mut w = ch.walk();
                    above.extend(ch.named_children(&mut w).find(|c| c.kind() != "comment"));
                }
            }
        }
        let is_skipped = decorators
            .iter()
            .any(|d| d.contains("pytest.mark.skip") || d.contains("unittest.skip"))
            || helpers::python_unconditional_skip(node, &fam, source).is_some();
        if !is_skipped {
            // The class of a method: its body, perhaps a decoration between.
            let class = fam
                .ancestors(node)
                .find(|a| matches!(a.kind(), "class_definition" | "function_definition"))
                .filter(|a| a.kind() == "class_definition");
            // The nearest first, as they are applied.
            above.reverse();
            let stand_ins = stand_ins.test(node, body, &above, class);
            analyze_python_test_body(
                node, body, source, file, &fn_name, &above, &stand_ins, imports, out,
            );
        }
        Visit::Skip
    });
}

pub(super) struct PyTestState<'a, 'f> {
    /// Locals assigned or mutated where this analysis does not follow
    /// (nested functions and lambdas, loops, branches, `try`): their value
    /// may come from production code (`cleanup.append(exc)` in a teardown
    /// callback the app calls).
    escaped: BTreeSet<String>,
    env: BTreeMap<String, ValueOrigin>,
    /// What the test replaces.
    stand_ins: &'f TestStandIns<'f, 'a, 'a>,
    /// Whether it calls something of that itself.
    calls_stand_in: bool,
    /// Where the test makes the first object of a class that only keeps what
    /// it is given.
    first_object: usize,
    /// Whether it calls something that may run the code: a fixture.
    calls_unknown: bool,
    /// The names that only hold the test's own data: the columns of a table,
    /// the variable of a loop over a list. They are unknown values, but
    /// beside a stand-in's they say nothing of the code.
    data: BTreeSet<&'a str>,
    /// What is the test's own is read as if it were written out: its data,
    /// and an object it makes of a plain class.
    own_is_known: std::cell::Cell<bool>,
    /// The variables that hold what a stand-in gave: since when, and whether
    /// that is something nothing can change.
    mocked: BTreeMap<String, (usize, bool)>,
    /// Where the test calls something that may run the code, in order.
    ran: Vec<usize>,
    /// The first of these of which it is not known what it does with a mock.
    ran_unknown: Option<usize>,
    /// Where the test first calls the code under test: what its mocks
    /// recorded before that is the test's own.
    called_by_code: Option<usize>,
    /// The names of mocks the test calls, sets or hands on itself.
    called_by_test: BTreeSet<&'a str>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
    budget: Budget,
}

impl<'a> PyTestState<'a, '_> {
    /// Whether what a stand-in says at `at` is certain to be the test's own.
    fn certain(&self, says: Option<Says>, at: usize) -> Option<bool> {
        Some(match says? {
            Says::Yes => true,
            Says::No | Says::Lost => false,
            Says::Since(from) => !self.ran_between(from, at),
        })
    }

    fn ran_between(&self, from: usize, at: usize) -> bool {
        let next = self.ran.partition_point(|r| *r < from);
        self.ran.get(next).is_some_and(|r| *r < at)
    }

    /// Whether what a mock recorded until `at` is certain to be the test's: no
    /// code ran since the first stand-in was put in place. That making an
    /// `Order` sends no mail is said of the code, where the test sends none.
    fn only_test_called(&self, at: usize) -> bool {
        !self.ran_between(self.stand_ins.first, at)
            && !self.stand_ins.is_set_up_by_code()
            && (self.calls_stand_in || self.first_object > at)
    }

    /// Whether what a stand-in gave is still the test's own at `at`, and asking
    /// it runs nothing of the code.
    fn is_as_given(&self, given: usize, at: usize) -> bool {
        let since = given.min(self.stand_ins.made_since());
        !self.ran_between(since, at)
    }

    /// Whether the variable `name` holds a value of the test's own, that a
    /// stand-in gave, as a whole.
    fn is_whole(&self, name: &str, at: usize) -> bool {
        self.mocked.get(name).is_none_or(|(given, fixed)| {
            *fixed || (self.is_as_given(*given, at) && !self.stand_ins.answers_itself())
        })
    }

    /// The same for what a call of the stand-in `callee` gives.
    fn gives_whole(&self, callee: Node<'a>) -> bool {
        self.stand_ins.answers(callee) == Some(Says::Yes)
            || self.is_as_given(usize::MAX, callee.start_byte()) && !self.stand_ins.answers_itself()
    }

    /// Whether a call of `callee` gives back what the test itself put there;
    /// `None` where nothing is replaced.
    fn gives_back(&self, callee: Node<'a>) -> Option<bool> {
        self.certain(self.stand_ins.answers(callee), callee.start_byte())
    }

    /// Whether the record `n` is the test's own, though the code ran, too: the
    /// test called the mock or wrote the record, or nothing ran before.
    fn made_its_calls(&self, n: Node<'a>, source: &str) -> bool {
        let at = n.start_byte();
        let mock = root_name(n, source);
        let nothing_ran = self.only_test_called(at);
        if self.stand_ins.of_a_fixture(mock) {
            return false;
        }
        nothing_ran
            || (self.called_by_test.contains(mock) && self.ran_unknown.is_none_or(|r| r > at))
    }

    /// The origin of a member of something the test replaced: what it set
    /// there itself. What else a mock has, the code may have put there, and
    /// how it was called is not known here.
    fn of_a_stand_in(&self, member: Node<'a>, source: &str) -> Option<ValueOrigin> {
        if self.stand_ins.is_empty() {
            return None;
        }
        let at = member.start_byte();
        if self.certain(self.stand_ins.holds(member), at) == Some(true) {
            return Some(ValueOrigin::MockedProduction);
        }
        let object = member
            .child_by_field_name("object")
            .or_else(|| member.child_by_field_name("value"))?;
        // `m.called`, or a part of a record: `m.call_args.args`.
        let mut of = member;
        for _ in 0..12 {
            if is_call_record(of, source) {
                return Some(if reads_calls_of_test(of, source, self) {
                    ValueOrigin::MockedProduction
                } else if reads_calls_of_code(of, source, self) {
                    ValueOrigin::ProductionDerived
                } else if self.made_its_calls(of, source) {
                    // As good as the mock itself.
                    let mock = self.env.get(root_name(of, source))?;
                    if *mock != ValueOrigin::MockedProduction {
                        return None;
                    }
                    ValueOrigin::MockedProduction
                } else {
                    ValueOrigin::Unknown
                });
            }
            match of
                .child_by_field_name("object")
                .or_else(|| of.child_by_field_name("value"))
            {
                Some(o) => of = o,
                None => break,
            }
        }
        // `result == verify.return_value`
        let given = member.child_by_field_name("attribute");
        if given.is_some_and(|a| node_text(a, source) == "return_value")
            && self.gives_back(member) == Some(true)
        {
            return Some(ValueOrigin::MockedProduction);
        }
        if self.stand_ins.answers(object).is_some() {
            return Some(ValueOrigin::Unknown);
        }
        // Of a value it gave: the code may have changed that since.
        let mut of = object;
        let mut members = vec![given];
        for _ in 0..12 {
            match of.kind() {
                "attribute" => {
                    members.push(of.child_by_field_name("attribute"));
                    of = of.child_by_field_name("object")?;
                }
                "subscript" => of = of.child_by_field_name("value")?,
                _ => break,
            }
        }
        let since = match of.kind() {
            "identifier" => {
                let name = node_text(of, source).trim();
                let mocked = self.env.get(name) == Some(&ValueOrigin::MockedProduction);
                mocked.then(|| self.mocked.get(name).map_or(0, |(given, _)| *given))
            }
            "call" => {
                let f = of.child_by_field_name("function");
                f.filter(|f| self.gives_back(*f) == Some(true)).map(|_| at)
            }
            _ => None,
        }?;
        // A field that the test gave a value, or a property?
        let of_code = |m: Node<'_>| self.stand_ins.code_has(node_text(m, source).trim());
        let own = self.is_as_given(since, at) && !members.into_iter().flatten().any(of_code);
        Some(match own {
            true => ValueOrigin::MockedProduction,
            false => ValueOrigin::Unknown,
        })
    }

    /// Whether `n` is the test's own object beside what a stand-in gives.
    fn is_own_object(&self, n: Node<'a>, source: &str) -> bool {
        let (of, member) = match n.child_by_field_name("attribute") {
            Some(m) if n.kind() == "attribute" => (n.child_by_field_name("object"), Some(m)),
            _ => (Some(n), None),
        };
        let member = member.map(|m| node_text(m, source).trim());
        of.and_then(|of| self.stand_ins.is_own(of, member))
            .is_some_and(|since| !self.ran_between(since, n.start_byte()))
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_python_test_body<'a>(
    func: Node<'a>,
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    decorators: &[Node<'a>],
    stand_ins: &TestStandIns<'_, 'a, 'a>,
    imports: &PyImportTable,
    out: &mut FileAnalysis,
) {
    let mut escaped = BTreeSet::new();
    collect_py_escaped(body, source, false, &mut escaped);
    let mut state = PyTestState {
        escaped,
        env: BTreeMap::new(),
        stand_ins,
        calls_stand_in: false,
        first_object: usize::MAX,
        calls_unknown: false,
        data: table_columns(decorators, source),
        own_is_known: Default::default(),
        mocked: BTreeMap::new(),
        ran: Vec::new(),
        ran_unknown: None,
        called_by_code: None,
        called_by_test: BTreeSet::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
        budget: Budget::default(),
    };

    if let Some(params) = func.child_by_field_name("parameters") {
        let mut pw = params.walk();
        for p in params.named_children(&mut pw) {
            if p.kind() == "identifier" {
                let p_name = node_text(p, source).trim().to_string();
                let origin = if stand_ins.given.contains(p_name.as_str()) {
                    ValueOrigin::MockedProduction
                } else {
                    ValueOrigin::Unknown
                };
                state.env.insert(p_name, origin);
            }
        }
    }

    if !stand_ins.is_empty() {
        note_calls(body, source, imports, &mut state);
    }
    analyze_python_block(body, source, imports, &mut state);
    // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
    if state.budget.exceeded() {
        return;
    }

    let mut has_non_pure_assertion = false;
    // One of something else than a stand-in: of the code, or not known.
    let mut has_other_assertion = false;
    // `m.assert_called_once()`, when only the test called it.
    let mut only_asks: Option<&AssertionRecord<'_>> = None;
    let mut emitted_disconnected = false;
    let mut mocked_assertions = Vec::new();

    let filled = std::cell::OnceCell::new();
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if super::assertion::is_constant(super::assertion::Family::Python, rec.text) {
                    continue;
                }
                // That says nothing of what the other calls give back.
                let of = || super::py_filled::Filled::new(body, source, stand_ins, imports);
                if filled.get_or_init(of).checks(rec.node) {
                    continue;
                }
                emitted_disconnected = true;
                let mut finding = make_finding(
                    FindingKind::DisconnectedAssertion,
                    Severity::High,
                    file,
                    rec.node,
                    fn_name,
                    format!(
                        "Assertion `{}` in Python test `{fn_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::ProductionDerived => {
                has_non_pure_assertion = true;
                has_other_assertion = true;
            }
            ValueOrigin::MockedProduction => {
                has_non_pure_assertion = true;
                mocked_assertions.push(rec);
            }
            ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
                match asks_a_mock(rec.node, source) {
                    Some(_) if !state.only_test_called(rec.node.start_byte()) => {
                        has_other_assertion = true;
                    }
                    Some(mock) => {
                        let known = |m| stand_ins.answers(m).is_some_and(|s| s != Says::No);
                        if state.calls_stand_in && mock.is_some_and(known) {
                            only_asks.get_or_insert(rec);
                        }
                    }
                    None => has_other_assertion = true,
                }
            }
        }
    }

    if !has_other_assertion
        && !stand_ins.is_empty()
        && let Some(first_mock) = mocked_assertions.first().copied().or(only_asks)
    {
        let what = match mocked_assertions.is_empty() {
            true => "calls a stand-in of its own and asserts only how that was called",
            false => {
                "replaces what it calls with a stand-in of its own and asserts only what that gives back"
            }
        };
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first_mock.node,
            fn_name,
            format!(
                "Python test `{fn_name}` {what}: call the real code, and replace only what it depends on"
            ),
            source,
        );
        finding.confidence = Confidence::High;
        out.findings.push(finding);
    }

    if !state.ignored_calls.is_empty()
        && !has_non_pure_assertion
        && !super::counted_more_than_seen(out, fn_name, body, source, state.assertions.len())
    {
        for (stmt_node, sym, captures) in &state.ignored_calls {
            if captures
                .iter()
                .any(|id| state.asserted_identifiers.contains(id))
            {
                continue;
            }
            let mut finding = make_finding(
                FindingKind::IgnoredProductionReturn,
                Severity::Medium,
                file,
                *stmt_node,
                sym,
                format!(
                    "Python test `{fn_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
                ),
                source,
            );
            finding.confidence = if emitted_disconnected || state.assertions.is_empty() {
                Confidence::High
            } else {
                Confidence::Medium
            };
            out.findings.push(finding);
        }
    }
}

/// The columns of the tables of a test: `code` and `want` of
/// `@pytest.mark.parametrize("code, want", …)`.
fn table_columns<'s>(decorators: &[Node<'_>], source: &'s str) -> BTreeSet<&'s str> {
    let mut out = BTreeSet::new();
    for d in decorators {
        let (Some(f), Some(args)) = (
            d.child_by_field_name("function"),
            d.child_by_field_name("arguments"),
        ) else {
            continue;
        };
        if !node_text(f, source).ends_with("parametrize")
            // Given to a fixture of that name, which may do anything.
            || node_text(args, source).contains("indirect")
        {
            continue;
        }
        if let Some(names) = args.named_child(0) {
            crate::walk::preorder(names, |n, _| {
                if n.kind() == "string" {
                    let all = node_text(n, source).trim_matches(['"', '\'']).split(',');
                    out.extend(all.map(str::trim).filter(|n| !n.is_empty()));
                }
                Visit::Descend
            });
        }
    }
    out
}

/// The mock that an assertion asks for its calls; `Some(None)` for one that
/// asks nothing at all (`pytest.fail(…)`).
fn asks_a_mock<'t>(assertion: Node<'t>, source: &str) -> Option<Option<Node<'t>>> {
    let call = match assertion.kind() {
        "expression_statement" => assertion.named_child(0),
        _ => Some(assertion),
    };
    let f = call?.child_by_field_name("function")?;
    let name = node_text(f.child_by_field_name("attribute")?, source).trim();
    let asks = [
        "assert_called",
        "assert_not_called",
        "assert_any_",
        "assert_has_",
        "assert_awaited",
        "assert_not_awaited",
    ];
    match name == "fail" {
        true => Some(None),
        false => {
            (asks.iter().any(|p| name.starts_with(p))).then(|| f.child_by_field_name("object"))
        }
    }
}

/// The name that an expression starts with: `client` of
/// `client.get("/").json()`.
pub(super) fn root_name<'s>(mut n: Node<'_>, source: &'s str) -> &'s str {
    while let Some(o) = match n.kind() {
        "attribute" => n.child_by_field_name("object"),
        "call" => n.child_by_field_name("function"),
        "subscript" => n.child_by_field_name("value"),
        "await" | "parenthesized_expression" => n.named_child(0),
        _ => None,
    } {
        n = o;
    }
    match n.kind() {
        "identifier" => node_text(n, source).trim(),
        _ => "",
    }
}

/// [`root_name`] for each call of a tree: those of a chain begin at one place,
/// and with one name, which is looked for once.
#[derive(Default)]
pub(super) struct Roots(std::cell::Cell<Option<(usize, usize)>>);

impl Roots {
    pub(super) fn of<'s>(&self, n: Node<'_>, source: &'s str) -> &'s str {
        let at = n.start_byte();
        let link = matches!(n.kind(), "attribute" | "call" | "identifier");
        if let Some((_, end)) = self.0.get().filter(|(last, _)| link && *last == at) {
            return &source[at..end];
        }
        let root = root_name(n, source);
        // Not in brackets.
        if link && source[at..].starts_with(root) {
            self.0.set(Some((at, at + root.len())));
        }
        root
    }
}

/// The variables of `body` that only ever hold what the code under test
/// made: `service` of `service = Service()`.
pub(super) fn made_by_code<'s>(
    body: Node<'_>,
    source: &'s str,
    imports: &PyImportTable,
) -> BTreeSet<&'s str> {
    let mut made: BTreeSet<&str> = BTreeSet::new();
    let mut other: BTreeSet<&str> = BTreeSet::new();
    crate::walk::preorder(body, |n, _| {
        let (name, value) = match n.kind() {
            "assignment" => (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ),
            // `with Service() as service:`
            "as_pattern" => (
                n.child_by_field_name("alias")
                    .and_then(|a| a.named_child(0)),
                n.named_child(0),
            ),
            "for_statement" | "for_in_clause" | "named_expression" => (
                n.child_by_field_name("left")
                    .or_else(|| n.child_by_field_name("name")),
                None,
            ),
            _ => return Visit::Descend,
        };
        if let Some(name) = name.filter(|n| n.kind() == "identifier") {
            let name = node_text(name, source).trim();
            let root = value.map_or("", |v| root_name(v, source));
            match imports.is_code(root) || made.contains(root) {
                true => made.insert(name),
                false => other.insert(name),
            };
        }
        Visit::Descend
    });
    made.retain(|n| !other.contains(n));
    made
}

/// Whether each name in `n` is a stand-in or in `made`; what is called there is
/// looked at by itself.
fn only_stand_ins<'a>(
    n: Node<'a>,
    source: &str,
    made: &BTreeSet<&str>,
    state: &PyTestState<'a, '_>,
) -> bool {
    let mut only = true;
    crate::walk::preorder(n, |n, _| match n.kind() {
        "call" => Visit::Skip,
        "identifier" | "attribute" => {
            only &= made.contains(root_name(n, source))
                || (state.stand_ins.answers(n)).is_some_and(|s| s != Says::No);
            Visit::Skip
        }
        "lambda" => {
            only = false;
            Visit::Stop
        }
        _ => Visit::Descend,
    });
    only
}

/// The variables of `body` that hold only lists of stand-ins, what is in them,
/// or what a stand-in gave.
fn made_by_test<'a>(
    body: Node<'a>,
    source: &'a str,
    state: &PyTestState<'a, '_>,
) -> BTreeSet<&'a str> {
    let mut made: BTreeSet<&str> = BTreeSet::new();
    let mut other: BTreeSet<&str> = BTreeSet::new();
    crate::walk::preorder(body, |n, _| {
        if matches!(n.kind(), "assignment" | "for_statement" | "for_in_clause")
            && let Some(name) = n
                .child_by_field_name("left")
                .filter(|l| l.kind() == "identifier")
        {
            let own = n
                .child_by_field_name("right")
                .is_some_and(|r| match r.kind() {
                    "list" | "tuple" => only_stand_ins(r, source, &made, state),
                    "identifier" => made.contains(node_text(r, source).trim()),
                    "call" => r.child_by_field_name("function").is_some_and(|f| {
                        (state.stand_ins.answers(f)).is_some_and(|s| s != Says::No)
                    }),
                    _ => false,
                });
            let to = if own { &mut made } else { &mut other };
            to.insert(node_text(name, source).trim());
        }
        Visit::Descend
    });
    made.retain(|n| !other.contains(n));
    made
}

/// Whether it is plain what a call that is not one of the code does with a
/// mock: it calls what the test made, or a builtin or a function of the file
/// that only calls what it is given, and that is nothing but stand-ins.
fn is_plain_call<'a>(
    call: Node<'a>,
    source: &str,
    made: &BTreeSet<&str>,
    state: &PyTestState<'a, '_>,
) -> bool {
    let (Some(f), Some(args)) = (
        call.child_by_field_name("function"),
        call.child_by_field_name("arguments"),
    ) else {
        return false;
    };
    if !only_stand_ins(args, source, made, state) {
        return false;
    }
    if made.contains(root_name(f, source)) {
        return true;
    }
    if f.kind() != "identifier" {
        return false;
    }
    let name = node_text(f, source).trim();
    let Some(helper) = state.stand_ins.helper(name) else {
        return matches!(
            name,
            "all" | "any" | "filter" | "map" | "next" | "sorted" | "tuple"
        );
    };
    let mut given: BTreeSet<&str> = BTreeSet::new();
    let mut only = true;
    crate::walk::preorder(helper, |n, _| {
        match n.kind() {
            "parameters" => {
                let mut w = n.walk();
                given.extend(n.named_children(&mut w).map(|p| {
                    let p = p.child_by_field_name("name").unwrap_or(p);
                    node_text(p, source).trim()
                }));
                return Visit::Skip;
            }
            "call" => {
                let root = n
                    .child_by_field_name("function")
                    .map_or("", |f| root_name(f, source));
                only &= given.contains(root) || OF_THE_TEST.contains(&root);
            }
            _ => {}
        }
        if only { Visit::Descend } else { Visit::Stop }
    });
    only
}

/// What a node of a test is part of.
#[derive(Clone, Copy, PartialEq)]
enum In {
    /// What the code under test is given.
    Code,
    /// What a stand-in is given, or an assertion.
    Mock,
    /// What Python's own library is given: it may call it.
    Library,
    Else,
}

/// The variables that hold an object that the test makes of the code, and the
/// class of it, where that is known.
fn objects<'a>(
    body: Node<'a>,
    source: &'a str,
    imports: &PyImportTable,
    state: &PyTestState<'a, '_>,
) -> BTreeMap<&'a str, Option<&'a super::shapes::Shape>> {
    let mut out: BTreeMap<&str, Option<&super::shapes::Shape>> = BTreeMap::new();
    crate::walk::preorder(body, |n, _| {
        let (name, value) = match n.kind() {
            "assignment" => (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ),
            "as_pattern" => (
                n.child_by_field_name("alias")
                    .and_then(|a| a.named_child(0)),
                n.named_child(0),
            ),
            _ => return Visit::Descend,
        };
        if let Some(name) = name.filter(|n| n.kind() == "identifier")
            && let Some(f) = value
                .filter(|v| v.kind() == "call")
                .and_then(|v| v.child_by_field_name("function"))
            && imports.is_code(root_name(f, source))
            && (state.stand_ins.answers(f)).is_none_or(|s| s == Says::No)
        {
            let shape = state.stand_ins.shape(f);
            let had = out.entry(node_text(name, source).trim()).or_insert(shape);
            if *had != shape {
                *had = None;
            }
        }
        Visit::Descend
    });
    out
}

/// Notes who calls what in a test with patches: where the code under test
/// runs, and which mocks the test calls, sets or hands on itself. A class that
/// only keeps what it is given ([`super::shapes`]) runs nothing, and no more
/// does Python's own library, unless it is handed the code.
fn note_calls<'a>(
    body: Node<'a>,
    source: &'a str,
    imports: &PyImportTable,
    state: &mut PyTestState<'a, '_>,
) {
    let made = made_by_code(body, source, imports);
    let own = made_by_test(body, source, state);
    let objects = objects(body, source, imports, state);
    let roots = Roots::default();
    // Identifiers that hand nothing on: `m` of `m.called` and of `m = …`.
    let mut plain: BTreeSet<usize> = BTreeSet::new();
    let runs = |state: &mut PyTestState<'a, '_>, n: Node<'a>| {
        // Before there is a stand-in, nothing is recorded.
        if n.start_byte() >= state.stand_ins.first {
            state.called_by_code.get_or_insert(n.end_byte());
        }
        state.ran.push(n.start_byte());
    };
    crate::walk::preorder_with(body, In::Else, |n, &given| {
        match n.kind() {
            "call" => {
                let f = n.child_by_field_name("function")?;
                let root = roots.of(f, source);
                let text = node_text(f, source).trim();
                let leaf = text.rsplit('.').next().unwrap_or(text);
                plain.insert(f.id());
                if state.stand_ins.answers(f).is_some_and(|s| s != Says::No) {
                    state.calls_stand_in = true;
                    state.called_by_test.insert(root);
                    return Some(In::Mock);
                } else if imports.is_code(root) || made.contains(root) {
                    match state.stand_ins.shape(f) {
                        Some(s) if s.quiet => {
                            state.first_object = state.first_object.min(n.start_byte())
                        }
                        _ => runs(state, n),
                    }
                    return Some(In::Code);
                } else if leaf.starts_with("assert_") {
                    return Some(In::Mock);
                } else if leaf != "reset_mock" {
                    state.called_by_test.insert(root);
                    if !OF_THE_TEST.contains(&root) && !leaf.starts_with("assert") {
                        if state.stand_ins.is_library(f) {
                            return Some(In::Library);
                        }
                        state.calls_unknown |= n.start_byte() >= state.stand_ins.first;
                        if state.ran_unknown.is_none() && !is_plain_call(n, source, &own, state) {
                            state.ran_unknown = Some(n.start_byte());
                        }
                        state.ran.push(n.start_byte());
                    }
                }
                Some(In::Else)
            }
            // `send.called = True`
            "assignment" | "augmented_assignment" => {
                let left = n.child_by_field_name("left");
                if let Some(l) = left.filter(|l| is_call_record(*l, source)) {
                    state.called_by_test.insert(root_name(l, source));
                }
                plain.extend(left.map(|l| l.id()));
                Some(given)
            }
            "attribute" | "keyword_argument" | "as_pattern_target" => {
                // `cart.total`, a property; `map(shop.price, …)`
                let of = n.child_by_field_name("object");
                let of = of.filter(|_| n.kind() == "attribute" && !plain.contains(&n.id()));
                if let Some(of) = of
                    && given != In::Code
                    && state.stand_ins.answers(n).is_none()
                    && state.stand_ins.holds(n).is_none()
                {
                    let name = node_text(of, source).trim();
                    let member = n.child_by_field_name("attribute");
                    let member = member.map_or("", |a| node_text(a, source).trim());
                    let property = |s: &Option<&super::shapes::Shape>| {
                        s.is_none_or(|s| s.other.contains(member))
                    };
                    if objects.get(name).is_some_and(property)
                        || given == In::Library && is_code_itself(n, name, imports, state)
                    {
                        runs(state, n);
                    }
                }
                let parts = ["object", "attribute", "name"];
                let parts = parts.iter().filter_map(|p| n.child_by_field_name(p));
                plain.extend(parts.chain(n.named_child(0)).map(|p| p.id()));
                Some(given)
            }
            // `notify(send)`, `for f in [send]`: under another name from here.
            "identifier" if given != In::Code && !plain.contains(&n.id()) => {
                let name = node_text(n, source).trim();
                let asks = |s: &Option<&super::shapes::Shape>| {
                    s.is_none_or(super::shapes::Shape::answers_itself)
                };
                let object = objects.get(name).filter(|_| given != In::Mock);
                if object.is_some_and(asks)
                    || given == In::Library && is_code_itself(n, name, imports, state)
                {
                    runs(state, n);
                }
                state.called_by_test.insert(name);
                None
            }
            _ => Some(given),
        }
    });
}

/// Whether `n` is a function of the code or one that may run it, handed to
/// something that calls what it is given.
fn is_code_itself<'a>(
    n: Node<'a>,
    root: &str,
    imports: &PyImportTable,
    state: &PyTestState<'a, '_>,
) -> bool {
    let stand_in = state.stand_ins.answers(n).is_some_and(|s| s != Says::No);
    imports.is_code(root) && !stand_in && !state.stand_ins.shape(n).is_some_and(|s| s.quiet)
}

/// What a test calls that does not run the code: its tools, and Python's own.
pub(super) const OF_THE_TEST: &[&str] = &[
    "AsyncMock",
    "MagicMock",
    "Mock",
    "call",
    "dict",
    "int",
    "isinstance",
    "len",
    "list",
    "mock",
    "mocker",
    "monkeypatch",
    "patch",
    "print",
    "pytest",
    "range",
    "repr",
    "str",
    "unittest",
];

/// What a mock keeps of its calls.
pub(super) const CALL_RECORDS: &[&str] = &[
    "await_args",
    "await_args_list",
    "await_count",
    "call_args",
    "call_args_list",
    "call_count",
    "called",
    "method_calls",
    "mock_calls",
];

fn is_call_record(node: Node<'_>, source: &str) -> bool {
    node.child_by_field_name("attribute")
        .is_some_and(|a| CALL_RECORDS.contains(&node_text(a, source).trim()))
}

/// Whether `node` reads how the code under test called a mock (`m.called`,
/// `m.call_args[0]`): what a mock returns is the test's own, how it was
/// called is not, unless the test called it.
fn reads_calls_of_code(node: Node<'_>, source: &str, state: &PyTestState<'_, '_>) -> bool {
    if !is_call_record(node, source) || state.called_by_code.is_none_or(|at| at > node.start_byte())
    {
        return false;
    }
    // A mock under a parameter's name: which patch it is of is not known.
    let patched = state.calls_stand_in
        || (state.stand_ins.names.iter()).any(|p| state.called_by_test.contains(p.as_str()));
    !patched && !state.called_by_test.contains(root_name(node, source))
}

/// `m.called_once_with(3)`: an attribute like any other, meant for a check.
fn asks_by_a_misspelt_check(node: Node<'_>, source: &str) -> bool {
    node.child_by_field_name("attribute")
        .is_some_and(|a| crate::analyzer::hollow::looks_like_a_check(node_text(a, source).trim()))
}

/// Whether `node` reads how a stand-in was called that only the test calls.
fn reads_calls_of_test<'a>(node: Node<'a>, source: &str, state: &PyTestState<'a, '_>) -> bool {
    is_call_record(node, source)
        && state.calls_stand_in
        && state.called_by_code.is_none()
        && !state.calls_unknown
        && node
            .child_by_field_name("object")
            .is_some_and(|o| state.gives_back(o) == Some(true))
}

/// `send.called is not None`, `send.called in (True, False)`: what is asked
/// of a mock's record, where that says little or nothing.
fn asks_little<'t>(comparison: Node<'t>, source: &str) -> Option<Node<'t>> {
    let record = comparison
        .named_child(0)
        .filter(|r| is_call_record(*r, source))?;
    let mut w = comparison.walk();
    let little = comparison.children(&mut w).any(|c| match c.kind() {
        "in" | "not in" => true,
        "is" | "is not" => comparison
            .named_child(1)
            .is_some_and(|o| o.kind() == "none"),
        _ => false,
    });
    record.child_by_field_name("object").filter(|_| little)
}

/// Whether a `try` statement is the expected-exception idiom: its body ends
/// in `pytest.fail(..)` or `self.fail(..)`, and it has an `except` clause.
fn py_try_expects_raise(stmt: Node<'_>, source: &str, names: &super::py_names::Names) -> bool {
    let Some(body) = stmt.child_by_field_name("body") else {
        return false;
    };
    let mut w = body.walk();
    let last_fails = body.named_children(&mut w).last().is_some_and(|last| {
        let t = node_text(last, source).trim();
        let callee = t.split('(').next().unwrap_or("");
        matches!(
            &*super::py_names::canonical(names, callee, last.start_byte()),
            "pytest.fail" | "self.fail"
        )
    });
    let mut cw = stmt.walk();
    let has_except = stmt
        .named_children(&mut cw)
        .any(|c| c.kind() == "except_clause" || c.kind() == "except_group_clause");
    last_fails && has_except
}

/// Analyses the statements of a block, following nested blocks within the
/// test's [`Budget`].
pub(super) fn analyze_python_block<'a>(
    block: Node<'a>,
    source: &'a str,
    imports: &PyImportTable,
    state: &mut PyTestState<'a, '_>,
) {
    if !state.budget.enter() {
        return;
    }
    python_block(block, source, imports, state);
    state.budget.leave();
}

fn python_block<'a>(
    block: Node<'a>,
    source: &'a str,
    imports: &PyImportTable,
    state: &mut PyTestState<'a, '_>,
) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        match stmt.kind() {
            "expression_statement" => {
                let mut ew = stmt.walk();
                if let Some(expr) = stmt.named_children(&mut ew).next() {
                    if expr.kind() == "assignment" {
                        if let (Some(left), Some(right)) = (
                            expr.child_by_field_name("left"),
                            expr.child_by_field_name("right"),
                        ) {
                            let origin = eval_py_expr(right, source, imports, state);
                            if let Some(root) = py_mutated_root(left, source) {
                                // `obj.attr = v` / `obj[k] = v` changes `obj`
                                // in place: it keeps what it was, plus `v`.
                                if let Some(prev) = state.env.get(&root).copied() {
                                    state.env.insert(root, prev.join(origin));
                                }
                            } else {
                                let mut ids = Vec::new();
                                collect_py_identifiers(left, source, &mut ids);
                                let fixed = (right.child_by_field_name("function"))
                                    .and_then(|f| state.stand_ins.answers(f))
                                    == Some(Says::Yes);
                                for id in ids {
                                    if origin == ValueOrigin::MockedProduction {
                                        let at = (right.start_byte(), fixed);
                                        state.mocked.insert(id.clone(), at);
                                    }
                                    state.env.insert(id, origin);
                                }
                            }
                        }
                    } else if expr.kind() == "call" {
                        let txt = node_text(expr, source).trim();
                        let via_helper = expr.child_by_field_name("function").is_some_and(|f| {
                            imports
                                .helpers
                                .as_ref()
                                .is_some_and(|h| h.asserts_at(node_text(f, source).trim(), expr))
                        });
                        if via_helper || python_library_assertion(expr, source, imports.names()) {
                            // An asserting helper, or a library's own
                            // assertion: one whose subject is not known here.
                            state.assertions.push(AssertionRecord {
                                node: stmt,
                                origin: ValueOrigin::Unknown,
                                text: txt,
                            });
                        } else if txt.starts_with("self.assert") {
                            let mut ids = Vec::new();
                            collect_py_identifiers(expr, source, &mut ids);
                            for id in ids {
                                state.asserted_identifiers.insert(id);
                            }
                            let origin = asserted_origin(state, |state| {
                                eval_py_call_args_origin(expr, source, imports, state)
                            });
                            state.assertions.push(AssertionRecord {
                                node: stmt,
                                origin,
                                text: txt,
                            });
                        } else if let Some(root) = py_mutating_call_root(expr, source) {
                            // `items.append(v)`: `items` now also holds `v`.
                            let args = eval_py_call_args_origin(expr, source, imports, state);
                            if let Some(prev) = state.env.get(&root).copied() {
                                state.env.insert(root, prev.join(args));
                            }
                        } else if let Some(sym) = py_ignored_prod_call(expr, source, imports) {
                            let mut captures = Vec::new();
                            collect_py_identifiers(expr, source, &mut captures);
                            state.ignored_calls.push((stmt, sym, captures));
                        }
                    }
                }
            }
            "assert_statement" => {
                let text = node_text(stmt, source).trim();
                let mut ids = Vec::new();
                collect_py_identifiers(stmt, source, &mut ids);
                for id in ids {
                    state.asserted_identifiers.insert(id);
                }
                let combined = match stmt.named_child(0) {
                    Some(c) => asserted_origin(state, |s| eval_py_expr(c, source, imports, s)),
                    None => ValueOrigin::Unknown,
                };
                state.assertions.push(AssertionRecord {
                    node: stmt,
                    origin: combined,
                    text,
                });
            }
            "with_statement" => {
                let txt = node_text(stmt, source);
                let mut cw = stmt.walk();
                let clause = stmt.children(&mut cw).find(|c| c.kind() == "with_clause");
                let asks = node_text(clause.unwrap_or(stmt), source);
                if [
                    "pytest.raises",
                    "RaisesGroup",
                    "pytest.warns",
                    "assertRaises",
                    "assertWarns",
                ]
                .iter()
                .any(|m| asks.contains(m))
                    || super::py_names::checks_body(stmt, source, imports.names())
                {
                    // A body that only calls test helpers that always
                    // raise expects an exception production code never
                    // gets to raise.
                    let origin = if py_body_only_raises_locally(stmt, source, imports) {
                        ValueOrigin::LocalPure
                    } else if py_body_only_asks_stand_ins(stmt, source, imports, state) {
                        // Nor does what a stand-in raises; no more is the
                        // error in `as caught` the code's.
                        let mut caught = Vec::new();
                        crate::walk::preorder(clause.unwrap_or(stmt), |n, _| match n.kind() {
                            "as_pattern_target" => {
                                collect_py_identifiers(n, source, &mut caught);
                                Visit::Skip
                            }
                            "block" => Visit::Skip,
                            _ => Visit::Descend,
                        });
                        for name in caught {
                            state.env.insert(name, ValueOrigin::MockedProduction);
                        }
                        ValueOrigin::MockedProduction
                    } else {
                        ValueOrigin::ProductionDerived
                    };
                    state.assertions.push(AssertionRecord {
                        node: stmt,
                        origin,
                        text: txt,
                    });
                } else {
                    if let Some(body) = stmt.child_by_field_name("body") {
                        analyze_python_block(body, source, imports, state);
                    }
                }
            }
            // Statements inside a loop, a branch or a `try` run in the test
            // too: their assertions and discarded calls count. A loop
            // variable has no binding here, so values built from it are
            // Unknown, never production-derived by mistake.
            "for_statement" | "while_statement" | "if_statement" | "try_statement" => {
                // `try: call(); pytest.fail(..) except E: ..` expects `call`
                // to raise: its return value is never meant to be used.
                if let (Some(left), Some(right)) = (
                    stmt.child_by_field_name("left"),
                    stmt.child_by_field_name("right"),
                ) && eval_py_expr(right, source, imports, state) == ValueOrigin::LocalPure
                {
                    crate::walk::preorder(left, |n, _| {
                        if n.kind() == "identifier" {
                            state.data.insert(node_text(n, source).trim());
                        }
                        Visit::Descend
                    });
                }
                let expects_raise = stmt.kind() == "try_statement"
                    && py_try_expects_raise(stmt, source, imports.names());
                let mut cw = stmt.walk();
                for c in stmt.named_children(&mut cw) {
                    if c.kind() == "block" {
                        let before = state.ignored_calls.len();
                        analyze_python_block(c, source, imports, state);
                        if expects_raise {
                            state.ignored_calls.truncate(before);
                        }
                    } else if c.kind().ends_with("_clause") {
                        let mut kw = c.walk();
                        for b in c.named_children(&mut kw) {
                            if b.kind() == "block" {
                                analyze_python_block(b, source, imports, state);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The origin of what an assertion looks at. Beside what a stand-in gives
/// back, the test's own data (`== want`, a column of its table) and what it
/// makes itself (`== Order(1, 100)`) are as good as a constant.
fn asserted_origin<'a, 'f>(
    state: &PyTestState<'a, 'f>,
    eval: impl Fn(&PyTestState<'a, 'f>) -> ValueOrigin,
) -> ValueOrigin {
    let origin = eval(state);
    let open = matches!(
        origin,
        ValueOrigin::Unknown | ValueOrigin::ProductionDerived
    );
    if !open || state.stand_ins.is_empty() {
        return origin;
    }
    state.own_is_known.set(true);
    let known = eval(state);
    state.own_is_known.set(false);
    match known {
        ValueOrigin::MockedProduction => known,
        _ => origin,
    }
}

/// Whether all that the body of a `with pytest.raises(…)` calls is the
/// test's own stand-ins.
fn py_body_only_asks_stand_ins<'a>(
    with: Node<'a>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'a, '_>,
) -> bool {
    let Some(body) = with
        .child_by_field_name("body")
        .filter(|_| !state.stand_ins.is_empty())
    else {
        return false;
    };
    let (mut any, mut all) = (false, true);
    crate::walk::preorder(body, |n, _| {
        if n.kind() != "call" {
            return Visit::Descend;
        }
        any = true;
        all &= eval_py_expr(n, source, imports, state) == ValueOrigin::MockedProduction;
        Visit::Skip
    });
    any && all
}

/// The origin of a Python expression. Iterative over operators,
/// brackets, collections, attribute and subscript accesses, and builtin
/// conversions (see [`eval_joined`]).
pub(super) fn eval_py_expr<'a>(
    node: Node<'a>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'a, '_>,
) -> ValueOrigin {
    eval_joined(&state.budget, node, join_strict, |n, work| {
        eval_py_step(n, source, imports, state, work)
    })
}

/// One node of [`eval_py_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing the operands whose join it is.
fn eval_py_step<'t>(
    node: Node<'t>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'t, '_>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
    match node.kind() {
        "integer" | "float" | "string" | "true" | "false" | "none" => ValueOrigin::LocalPure,
        "identifier" => {
            let name = node_text(node, source).trim();
            if state.own_is_known.get() {
                let mocked = state.env.get(name) == Some(&ValueOrigin::MockedProduction);
                if state.data.contains(name) || !mocked && state.is_own_object(node, source) {
                    return ValueOrigin::LocalPure;
                }
            }
            if let Some(o) = state.env.get(name) {
                if *o == ValueOrigin::MockedProduction && !state.is_whole(name, node.start_byte()) {
                    return ValueOrigin::Unknown;
                }
                if *o == ValueOrigin::LocalPure && state.escaped.contains(name) {
                    return ValueOrigin::Unknown;
                }
                return *o;
            }
            if imports.symbols.contains_key(name) || imports.modules.contains(name) {
                return ValueOrigin::ProductionDerived;
            }
            ValueOrigin::Unknown
        }
        "comparison_operator" if asks_little(node, source).is_some() => {
            work.extend(asks_little(node, source));
            ValueOrigin::LocalPure
        }
        "binary_operator"
        | "unary_operator"
        | "not_operator"
        | "conditional_expression"
        | "boolean_operator"
        | "comparison_operator"
        | "parenthesized_expression"
        | "list"
        | "tuple"
        | "dictionary"
        | "set"
        | "pair" => {
            let mut w = node.walk();
            work.extend(node.named_children(&mut w));
            ValueOrigin::LocalPure
        }
        "attribute" if reads_calls_of_code(node, source, state) => ValueOrigin::ProductionDerived,
        // Checks nothing, which CP003 reports.
        "attribute" if asks_by_a_misspelt_check(node, source) => ValueOrigin::Unknown,
        "attribute" if reads_calls_of_test(node, source, state) => ValueOrigin::MockedProduction,
        "attribute" | "subscript" => {
            if let Some(origin) = state.of_a_stand_in(node, source) {
                return origin;
            }
            if state.own_is_known.get()
                && node.kind() == "attribute"
                && state.is_own_object(node, source)
            {
                return ValueOrigin::LocalPure;
            }
            if let Some(obj) = node
                .child_by_field_name("object")
                .or_else(|| node.child_by_field_name("value"))
            {
                work.push(obj);
                ValueOrigin::LocalPure
            } else {
                ValueOrigin::Unknown
            }
        }
        "await" => {
            work.extend(node.named_child(0));
            ValueOrigin::LocalPure
        }
        "call" => {
            let Some(func) = node.child_by_field_name("function") else {
                return ValueOrigin::Unknown;
            };
            let fn_txt = node_text(func, source).trim();
            let leaf = fn_txt.rsplit('.').next().unwrap_or(fn_txt);
            // The text of an object is its class's to say.
            if matches!(fn_txt, "str" | "repr")
                && state.stand_ins.gives_objects()
                && let Some(of) = node.child_by_field_name("arguments")
                && (of.named_child(0))
                    .is_some_and(|o| matches!(o.kind(), "call" | "identifier" | "await"))
            {
                return ValueOrigin::Unknown;
            }
            if matches!(
                fn_txt,
                "len" | "str" | "int" | "float" | "bool" | "list" | "dict" | "asyncio.run"
            ) || leaf == "run_until_complete"
            {
                // The join of the arguments; no argument is unknown (see
                // `eval_py_call_args_origin`).
                let Some(args) = node.child_by_field_name("arguments") else {
                    return ValueOrigin::Unknown;
                };
                let before = work.len();
                let mut w = args.walk();
                work.extend(args.named_children(&mut w));
                return if work.len() == before {
                    ValueOrigin::Unknown
                } else {
                    ValueOrigin::LocalPure
                };
            }
            if state.own_is_known.get()
                && let Some(args) = node.child_by_field_name("arguments")
            {
                // What it is, and not what of.
                if fn_txt == "isinstance" {
                    work.extend(args.named_child(0));
                    return ValueOrigin::LocalPure;
                }
                if func.kind() == "identifier" && state.stand_ins.is_library(func) {
                    let mut w = args.walk();
                    work.extend(args.named_children(&mut w));
                    return ValueOrigin::LocalPure;
                }
                if state.is_own_object(node, source) {
                    return ValueOrigin::LocalPure;
                }
            }
            if asks_by_a_misspelt_check(func, source) {
                return ValueOrigin::Unknown;
            }
            let replaced = state.gives_back(func);
            if replaced
                .unwrap_or_else(|| state.env.get(fn_txt) == Some(&ValueOrigin::MockedProduction))
            {
                return match replaced != Some(true) || state.gives_whole(func) {
                    true => ValueOrigin::MockedProduction,
                    false => ValueOrigin::Unknown,
                };
            }
            if imports.symbols.contains_key(fn_txt)
                || fn_txt
                    .split('.')
                    .next()
                    .is_some_and(|root_mod| imports.modules.contains(root_mod))
            {
                return ValueOrigin::ProductionDerived;
            }
            // `builder.with_x(1)` on a test helper that returns `self`: the
            // value is the receiver's.
            if let Some(h) = imports.helpers.as_ref()
                && func.kind() == "attribute"
                && h.returns_its_receiver(leaf)
                && let Some(recv) = func.child_by_field_name("object")
            {
                work.push(recv);
                return ValueOrigin::LocalPure;
            }
            ValueOrigin::Unknown
        }
        _ => ValueOrigin::Unknown,
    }
}

pub(super) fn eval_py_call_args_origin<'a>(
    call_node: Node<'a>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'a, '_>,
) -> ValueOrigin {
    let Some(args) = call_node.child_by_field_name("arguments") else {
        return ValueOrigin::Unknown;
    };
    let mut out = ValueOrigin::LocalPure;
    let mut saw = false;
    let asks = call_node
        .child_by_field_name("function")
        .map_or("", |f| node_text(f, source).trim());
    if matches!(
        asks,
        "self.assertIsNotNone" | "self.assertIsNone" | "self.assertIn" | "self.assertNotIn"
    ) && let Some(record) = args
        .named_child(0)
        .filter(|r| is_call_record(*r, source))
        .and_then(|r| r.child_by_field_name("object"))
    {
        return eval_py_expr(record, source, imports, state);
    }
    if state.own_is_known.get() && asks == "self.assertIsInstance" {
        return args.named_child(0).map_or(ValueOrigin::Unknown, |a| {
            eval_py_expr(a, source, imports, state)
        });
    }
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        saw = true;
        out = join_strict(out, eval_py_expr(ch, source, imports, state));
    }
    if saw { out } else { ValueOrigin::Unknown }
}

pub(super) fn py_ignored_prod_call(
    node: Node<'_>,
    source: &str,
    imports: &PyImportTable,
) -> Option<String> {
    let func = node.child_by_field_name("function")?;
    let fn_txt = node_text(func, source).trim();
    if matches!(fn_txt, "print" | "setattr") || fn_txt.starts_with("monkeypatch.") {
        return None;
    }
    // A test helper imported from a test module that returns nothing (or
    // only `self`): there is no return value to discard.
    if let Some(module) = imports.symbols.get(fn_txt)
        && is_python_test_module(module)
        && imports
            .helpers
            .as_ref()
            .is_some_and(|h| h.nothing_at(fn_txt, node))
    {
        return None;
    }
    if imports.symbols.contains_key(fn_txt)
        || fn_txt
            .split('.')
            .next()
            .is_some_and(|root_mod| imports.modules.contains(root_mod))
    {
        return Some(fn_txt.to_string());
    }
    None
}

/// A library assertion written as a call (`np.testing.assert_allclose(a, b)`,
/// `m.assert_called_once()`, `pytest.fail("…")`); `self.assert*` is read
/// with its operands.
fn python_library_assertion(call: Node<'_>, source: &str, names: &super::py_names::Names) -> bool {
    !node_text(call, source).starts_with("self.")
        && helpers::python_call_asserts(call, source, names)
}

/// True when every statement of a `with pytest.raises(...)` body calls a
/// test helper that always raises (see
/// [`helpers::FileHelpers::always_raises`]), and there is at least one.
fn py_body_only_raises_locally(with: Node<'_>, source: &str, imports: &PyImportTable) -> bool {
    let (Some(h), Some(body)) = (imports.helpers.as_ref(), with.child_by_field_name("body")) else {
        return false;
    };
    let mut w = body.walk();
    let stmts: Vec<Node<'_>> = body
        .named_children(&mut w)
        .filter(|s| s.kind() != "comment")
        .collect();
    !stmts.is_empty()
        && stmts.iter().all(|s| {
            s.kind() == "expression_statement"
                && s.named_child(0).is_some_and(|e| {
                    e.kind() == "call"
                        && e.child_by_field_name("function").is_some_and(|f| {
                            let callee = node_text(f, source).trim();
                            // Defined in this test tree, not imported
                            // from production code.
                            h.always_raises(callee)
                                && imports
                                    .symbols
                                    .get(callee)
                                    .is_none_or(|m| is_python_test_module(m))
                        })
                })
        })
}

/// A module of the test tree: relative (`.helpers`), or with a `test`,
/// `tests` or `conftest` segment, or one named `test_*`/`*_test`.
pub(super) fn is_python_test_module(module: &str) -> bool {
    module.starts_with('.')
        || module.split('.').any(|seg| {
            matches!(seg, "test" | "tests" | "testing" | "conftest")
                || seg.starts_with("test_")
                || seg.ends_with("_test")
        })
}

/// Methods that change their receiver in place.
pub(super) const PY_MUTATING_METHODS: &[&str] = &[
    "append",
    "extend",
    "insert",
    "add",
    "update",
    "setdefault",
    "pop",
    "popitem",
    "remove",
    "discard",
    "clear",
    "sort",
    "reverse",
    "appendleft",
    "extendleft",
    "put",
    "put_nowait",
    "write",
    "set",
];

/// The local an attribute or subscript target belongs to
/// (`s` for `s.cookies["k"]`); `None` for a plain name or pattern.
pub(super) fn py_mutated_root(target: Node<'_>, source: &str) -> Option<String> {
    if !matches!(target.kind(), "attribute" | "subscript") {
        return None;
    }
    let mut cur = target;
    while matches!(cur.kind(), "attribute" | "subscript") {
        cur = cur
            .child_by_field_name("object")
            .or_else(|| cur.child_by_field_name("value"))?;
    }
    (cur.kind() == "identifier").then(|| node_text(cur, source).trim().to_string())
}

/// The receiver of an in-place mutating method call (`items` for
/// `items.append(x)`).
pub(super) fn py_mutating_call_root(call: Node<'_>, source: &str) -> Option<String> {
    let func = call.child_by_field_name("function")?;
    if func.kind() != "attribute" {
        return None;
    }
    let method = node_text(func.child_by_field_name("attribute")?, source).trim();
    if !PY_MUTATING_METHODS.contains(&method) {
        return None;
    }
    let obj = func.child_by_field_name("object")?;
    if obj.kind() == "identifier" {
        Some(node_text(obj, source).trim().to_string())
    } else {
        py_mutated_root(obj, source)
    }
}

/// Collects locals assigned or mutated where the block analysis does not
/// follow: inside nested functions, lambdas, loops, branches and `try`
/// (`nested`), plus names declared `nonlocal` or `global`.
pub(super) fn collect_py_escaped(
    node: Node<'_>,
    source: &str,
    nested: bool,
    out: &mut BTreeSet<String>,
) {
    // Iterative, never bounded: a write missed here would leave a local
    // looking constant (a CP009 false positive).
    crate::walk::preorder_with(node, nested, |node, &nested| {
        match node.kind() {
            "nonlocal_statement" | "global_statement" => {
                let mut ids = Vec::new();
                collect_py_identifiers(node, source, &mut ids);
                out.extend(ids);
            }
            "assignment" | "augmented_assignment" if nested => {
                if let Some(left) = node.child_by_field_name("left") {
                    match py_mutated_root(left, source) {
                        Some(root) => {
                            out.insert(root);
                        }
                        None => {
                            let mut ids = Vec::new();
                            collect_py_identifiers(left, source, &mut ids);
                            out.extend(ids);
                        }
                    }
                }
            }
            "call" if nested => {
                if let Some(root) = py_mutating_call_root(node, source) {
                    out.insert(root);
                }
            }
            _ => {}
        }
        Some(
            nested
                || matches!(
                    node.kind(),
                    "function_definition"
                        | "lambda"
                        | "for_statement"
                        | "while_statement"
                        | "if_statement"
                        | "try_statement"
                        | "match_statement"
                ),
        )
    });
}

/// The distinct identifiers under `node`, in document order.
pub(super) fn collect_py_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    crate::walk::preorder(node, |node, _| {
        if node.kind() != "identifier" {
            return Visit::Descend;
        }
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        Visit::Skip
    });
}
