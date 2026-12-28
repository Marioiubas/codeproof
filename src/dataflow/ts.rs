//! TypeScript / JavaScript test data-flow (CP009, CP012, CP013) and
//! cross-file test-helper summaries.

use super::changed::{JsChanged, decides_itself};
use super::js_stand_ins::{FileStandIns, TestStandIns};
use super::*;

/// Information collected about module-level symbols in a TS/JS file.
#[derive(Debug, Default)]
pub(super) struct FileSymbolTable {
    /// Local identifier name -> imported module specifier (e.g. `verifyToken` -> `./auth`).
    imported_symbols: BTreeMap<String, String>,
    /// Local identifier name -> original exported name when aliased (e.g. `mk` -> `makeStaticUser`).
    imported_original_names: BTreeMap<String, String>,
    /// Namespace imports (e.g. `import * as auth from "./auth"` -> `auth`).
    namespace_imports: BTreeMap<String, String>,
    /// Top-level helper function names declared in this same file whose bodies reference production symbols.
    local_prod_helpers: BTreeSet<String>,
    /// Top-level pure/non-prod helper names declared in this file.
    local_decl_helpers: BTreeSet<String>,
    /// Module specifiers explicitly mocked via `vi.mock(...)` / `jest.mock(...)`.
    mocked_modules: BTreeSet<String>,
    /// What the names of assertion modules stand for.
    names: super::js_names::JsNames,
}

impl FileSymbolTable {
    /// A callee by its library's name: `expect` for `chai.expect`.
    fn dealias<'s>(&self, text: &'s str) -> std::borrow::Cow<'s, str> {
        super::helpers::js_dealias(&self.names.aliases, text)
    }
}

/// Runs conservative intraprocedural data-flow analysis on TypeScript/JS test files.
pub fn analyze_ts_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let empty_helpers = BTreeMap::new();
    analyze_ts_dataflow_with_helpers(root, source, file, out, &empty_helpers, None);
}

/// Runs TS/JS assertion data-flow analysis with cross-file test-helper export provenance.
pub fn analyze_ts_dataflow_with_helpers(
    root: Node<'_>,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
    helper_exports: &BTreeMap<(String, String), ValueOrigin>,
    package: Option<&super::helpers::FileHelpers>,
) {
    let stand_ins = FileStandIns::new(root, source);
    let symbols = collect_file_symbols(root, source, &stand_ins);
    visit_tests(
        root,
        source,
        file,
        &symbols,
        &stand_ins,
        helper_exports,
        package.map(|p| &p.shapes),
        out,
    );
}

pub(super) fn collect_file_symbols(
    root: Node<'_>,
    source: &str,
    stand_ins: &FileStandIns<'_, '_>,
) -> FileSymbolTable {
    let mut table = FileSymbolTable {
        names: super::js_names::read(root, source),
        mocked_modules: stand_ins.modules.clone(),
        ..FileSymbolTable::default()
    };
    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        match child.kind() {
            "import_statement" => parse_import_statement(child, source, &mut table),
            "lexical_declaration" | "variable_declaration" => {
                parse_require_declaration(child, source, &mut table);
            }
            "function_declaration" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = node_text(name_node, source).trim().to_string();
                    table.local_decl_helpers.insert(name);
                }
            }
            _ => {}
        }
    }

    // Second pass: mark any local top-level helper that calls an imported symbol as `local_prod_helpers`.
    let mut cursor2 = root.walk();
    for child in root.children(&mut cursor2) {
        if child.kind() == "function_declaration"
            && let Some(name_node) = child.child_by_field_name("name")
        {
            let name = node_text(name_node, source).trim().to_string();
            let body_text = node_text(child, source);
            if table
                .imported_symbols
                .keys()
                .chain(table.namespace_imports.keys())
                .any(|sym| contains_identifier_token(body_text, sym))
            {
                table.local_prod_helpers.insert(name);
            }
        }
    }

    table
}

pub(super) fn is_test_framework_module(specifier: &str) -> bool {
    let s = specifier.trim();
    matches!(
        s,
        "vitest"
            | "jest"
            | "@jest/globals"
            | "node:test"
            | "node:assert"
            | "node:assert/strict"
            | "assert"
            | "chai"
            | "sinon"
            | "mocha"
            | "uvu"
            | "ava"
    ) || s.starts_with("@testing-library/")
}

pub(super) fn is_relative_or_src_module(specifier: &str) -> bool {
    let s = specifier.trim();
    if is_test_framework_module(s) {
        return false;
    }
    s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with("@/")
        || s.starts_with("~/")
        || s.starts_with("src/")
}

pub(super) fn parse_import_statement(node: Node<'_>, source: &str, table: &mut FileSymbolTable) {
    let Some(src_node) = node.child_by_field_name("source") else {
        return;
    };
    let module_spec = node_text(src_node, source)
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string();
    if is_test_framework_module(&module_spec) {
        return;
    }

    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        match cur.kind() {
            "import_specifier" => {
                let alias_node = cur.child_by_field_name("alias");
                let name_node = cur.child_by_field_name("name");
                let target = alias_node.or(name_node);
                if let Some(id_node) = target {
                    let sym = node_text(id_node, source).trim().to_string();
                    let orig = name_node
                        .map(|n| node_text(n, source).trim().to_string())
                        .unwrap_or_else(|| sym.clone());
                    if !sym.is_empty() {
                        table
                            .imported_symbols
                            .insert(sym.clone(), module_spec.clone());
                        table.imported_original_names.insert(sym, orig);
                    }
                }
            }
            "namespace_import" => {
                let mut w = cur.walk();
                for ch in cur.named_children(&mut w) {
                    if ch.kind() == "identifier" {
                        let sym = node_text(ch, source).trim().to_string();
                        if !sym.is_empty() {
                            table.namespace_imports.insert(sym, module_spec.clone());
                        }
                    }
                }
            }
            "import_clause" => {
                let mut w = cur.walk();
                for ch in cur.named_children(&mut w) {
                    if ch.kind() == "identifier" {
                        let sym = node_text(ch, source).trim().to_string();
                        if !sym.is_empty() {
                            table.namespace_imports.insert(sym, module_spec.clone());
                        }
                    } else {
                        stack.push(ch);
                    }
                }
                continue;
            }
            _ => {}
        }
        let mut w = cur.walk();
        for ch in cur.children(&mut w) {
            stack.push(ch);
        }
    }
}

pub(super) fn parse_require_declaration(node: Node<'_>, source: &str, table: &mut FileSymbolTable) {
    let mut w = node.walk();
    for decl in node.named_children(&mut w) {
        if decl.kind() != "variable_declarator" {
            continue;
        }
        let Some(value) = decl.child_by_field_name("value") else {
            continue;
        };
        if value.kind() != "call_expression" {
            continue;
        }
        let Some(func) = value.child_by_field_name("function") else {
            continue;
        };
        if node_text(func, source).trim() != "require" {
            continue;
        }
        let Some(args) = value.child_by_field_name("arguments") else {
            continue;
        };
        let mut arg_w = args.walk();
        let Some(first_arg) = args.named_children(&mut arg_w).next() else {
            continue;
        };
        let module_spec = node_text(first_arg, source)
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_string();
        if is_test_framework_module(&module_spec) {
            continue;
        }
        if let Some(name_node) = decl.child_by_field_name("name") {
            let mut bound = Vec::new();
            collect_pattern_identifiers(name_node, source, &mut bound);
            if name_node.kind() == "identifier" {
                for sym in bound {
                    table.namespace_imports.insert(sym, module_spec.clone());
                }
            } else {
                for sym in bound {
                    table.imported_symbols.insert(sym, module_spec.clone());
                }
            }
        }
    }
}

/// Analyses every active test declared under `root`, in document order.
/// Iterative: a test's callback is not searched for nested tests.
#[allow(clippy::too_many_arguments)]
pub(super) fn visit_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    symbols: &FileSymbolTable,
    stand_ins: &FileStandIns<'_, '_>,
    helper_exports: &BTreeMap<(String, String), ValueOrigin>,
    shapes: Option<&super::shapes::Shapes>,
    out: &mut FileAnalysis,
) {
    let js = crate::analyzer::decl::JsFile::new(root, source);
    let inactive = crate::analyzer::decl::js_inactive_suites(root, source, &js);
    let mut unclear = BTreeSet::new();
    // A possible hook of tape is a test where the analyzer took it for one.
    let tests: BTreeSet<usize> = out.tests.iter().map(|t| t.line).collect();
    crate::walk::preorder(root, |node, _| {
        if node.kind() == "call_expression"
            && let Some(test_info) = extract_active_test_callback(node, source, &js, &inactive)
            && (!test_info.may_be_hook || tests.contains(&(node.start_position().row + 1)))
        {
            let is_unclear = analyze_test_body(
                test_info.callback,
                source,
                file,
                &test_info.name,
                symbols,
                &stand_ins.test(test_info.callback),
                helper_exports,
                shapes,
                out,
            );
            unclear.extend(is_unclear.then(|| node.start_position().row + 1));
            return Visit::Skip;
        }
        Visit::Descend
    });
    super::unclear::note(&unclear, out);
}

pub(super) struct TestBlock<'a> {
    name: String,
    callback: Node<'a>,
    may_be_hook: bool,
}

/// The test `node` declares, if it runs. `js` and `inactive` are the
/// file's [`crate::analyzer::decl::JsFile`] and
/// [`crate::analyzer::decl::js_inactive_suites`].
pub(super) fn extract_active_test_callback<'a>(
    node: Node<'a>,
    source: &str,
    js: &crate::analyzer::decl::JsFile,
    inactive: &[(usize, usize)],
) -> Option<TestBlock<'a>> {
    // The same declarations the analyzer reads: tables, `.concurrent`,
    // `fit`, and a body after a Vitest options object all count; skipped
    // and placeholder tests do not run, so there is nothing to follow.
    use crate::analyzer::decl::{js_declaration, js_in_inactive_suite};
    let decl = js_declaration(node, source, js)?;
    if decl.suite || !decl.active() || js_in_inactive_suite(node, inactive) {
        return None;
    }
    let callback = decl.body?;
    Some(TestBlock {
        may_be_hook: js.may_be_hook(&decl),
        name: decl.name,
        callback,
    })
}

#[derive(Debug)]
pub(super) struct AssertionRecord<'a> {
    pub(super) node: Node<'a>,
    pub(super) origin: ValueOrigin,
    pub(super) text: &'a str,
}

#[derive(Debug)]
pub(super) struct IgnoredProdCall<'a> {
    pub(super) node: Node<'a>,
    pub(super) symbol: String,
    pub(super) receivers_or_captures: Vec<String>,
}

pub(super) struct DataflowState<'a> {
    file: &'a str,
    helper_exports: &'a BTreeMap<(String, String), ValueOrigin>,
    env: BTreeMap<String, ValueOrigin>,
    /// What each variable was last set to, as written.
    written: super::outcome::Written<'a>,
    mock_vars: BTreeSet<String>,
    /// The parameters of the test's function.
    params: BTreeSet<String>,
    /// What the test, its hooks and its file replace; none in a helper file.
    stand_ins: Option<&'a TestStandIns<'a, 'a, 'a>>,
    tainted_by_callback_or_receiver: BTreeSet<String>,
    /// What else may have changed a local, and what each loop writes.
    changed: std::rc::Rc<JsChanged<'a>>,
    /// A statement that the test alone decides.
    own: std::ops::Range<usize>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_prod_calls: Vec<IgnoredProdCall<'a>>,
    budget: Budget,
    /// While one expression is read, the bytes of a chain of calls in it, and
    /// [`asks_own`] of that: each call of the chain asks.
    chain: std::cell::Cell<Option<(usize, usize, bool)>>,
}

/// Whether it cannot be told if the test says anything of the code (see
/// [`super::unclear`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_test_body<'a>(
    callback: Node<'a>,
    source: &'a str,
    file: &'a str,
    test_name: &str,
    symbols: &FileSymbolTable,
    stand_ins: &'a TestStandIns<'a, 'a, 'a>,
    helper_exports: &'a BTreeMap<(String, String), ValueOrigin>,
    shapes: Option<&'a super::shapes::Shapes>,
    out: &mut FileAnalysis,
) -> bool {
    let body = callback.child_by_field_name("body").unwrap_or(callback);

    let mut state = DataflowState {
        file,
        helper_exports,
        env: BTreeMap::new(),
        written: BTreeMap::new(),
        mock_vars: BTreeSet::new(),
        params: BTreeSet::new(),
        stand_ins: Some(stand_ins),
        tainted_by_callback_or_receiver: BTreeSet::new(),
        changed: Default::default(),
        own: 0..0,
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_prod_calls: Vec::new(),
        budget: Budget::default(),
        chain: Default::default(),
    };

    // A local written inside a nested callback (`server.on('x', () => { got = v })`,
    // `items.forEach(i => seen.push(i))`) takes values the callback receives
    // from whatever calls it, at a time the statement order does not show:
    // never a pure local, wherever it is asserted.
    collect_callback_written_locals(
        body,
        source,
        false,
        &mut state.tainted_by_callback_or_receiver,
    );

    let checks = |n: Node<'_>| is_assertion_call(n, source, symbols);
    state.changed = JsChanged::new(body, source, &checks).into();

    // Function parameters in a test callback (e.g. Playwright fixtures `{ page }`) start Unknown.
    if let Some(params) = callback.child_by_field_name("parameters") {
        let mut param_ids = Vec::new();
        collect_pattern_identifiers(params, source, &mut param_ids);
        for p in param_ids {
            state.params.insert(p.clone());
            state.env.insert(p, ValueOrigin::Unknown);
        }
    }

    if body.kind() == "statement_block" {
        analyze_statement_sequence(body, source, symbols, &mut state);
    } else {
        let _ = eval_expr(body, source, symbols, &state);
        collect_assertions_in_node(body, source, symbols, &mut state);
    }
    // Too deep to evaluate (see `MAX_EVAL_DEPTH`), or calls a helper that
    // was: not judged.
    if state.budget.exceeded() {
        return false;
    }

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    // One of something else than a stand-in: of the code, or not known.
    let mut has_other_assertion = false;
    // `expect(send).toHaveBeenCalled()`, which says something when the code
    // may have called it.
    let mut asks_a_mock = false;
    let mut mocked_assertions = Vec::new();

    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                // CP004 reports the tautologies; `assert(false)` marks a line not to reach.
                if is_constant_js_text(&symbols.dealias(rec.text)) {
                    continue;
                }
                emitted_disconnected = true;
                let mut finding = make_finding(
                    FindingKind::DisconnectedAssertion,
                    Severity::High,
                    file,
                    rec.node,
                    test_name,
                    format!(
                        "Assertion `{}` in `{test_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            // The method of a real object that the test replaced.
            ValueOrigin::ProductionDerived
                if asks_for_calls(rec.node, source)
                    && asserted(rec.node, source, symbols)
                        .is_some_and(|a| stand_ins.is_mock(a)) =>
            {
                has_non_pure_assertion = true;
                asks_a_mock = true;
            }
            ValueOrigin::ProductionDerived => {
                has_non_pure_assertion = true;
                has_other_assertion = true;
            }
            ValueOrigin::MockedProduction => {
                has_non_pure_assertion = true;
                asks_a_mock |= asks_for_calls(rec.node, source);
                mocked_assertions.push(rec);
            }
            ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
                match asserted(rec.node, source, symbols) {
                    Some(a) if stand_ins.is_mock(a) => asks_a_mock = true,
                    _ => has_other_assertion = true,
                }
            }
        }
    }

    // CP013: CriticalBehaviorHiddenBehindMocks
    let first_mock = mocked_assertions.first().map(|rec| (rec.node, false));
    let is_given = || {
        let made = stand_ins.made(callback.byte_range());
        let (path, before) = (|c| stand_ins.path(c), |n: &str| stand_ins.made_before(n));
        super::shapes::only_given(shapes, "js", made, &[body], source, path, before)
    };
    let dead =
        first_mock.filter(|_| !has_other_assertion && !(asks_a_mock && stand_ins.code_runs()));
    let all = state.assertions.iter().map(|rec| rec.node);
    let nothing = match stand_ins.is_empty() {
        true => None,
        false => {
            let (data, dead) = (BTreeSet::new(), dead.is_some());
            let defines = |name: &str| super::shapes::defines(shapes, "js", name);
            let all = all.clone();
            let names = super::js_stand_ins::Known::new(stand_ins, &defines);
            super::unclear::says_nothing(body, source, data, all, &names, &defines, dead)
        }
    };
    // Nothing but the stand-ins is called, and one is asked how often.
    let counts = || {
        let asks = |n: &Node<'a>| asks_for_calls(*n, source) || stand_ins.asks_for_a_record(*n);
        let first = all.clone().find(asks)?;
        let alone = stand_ins.is_alone() && nothing == Some(true);
        alone.then(|| (first, all.clone().all(|n| asks(&n))))
    };
    let certain = dead.filter(|_| is_given()).or_else(counts);
    let unclear = certain.is_none() && nothing.is_some();
    if let Some((first_mock, only_asks)) = certain {
        let what = super::plain::what(only_asks);
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first_mock,
            test_name,
            format!(
                "Test `{test_name}` {what}: call the real code, and mock only what it depends on"
            ),
            source,
        );
        finding.confidence = Confidence::High;
        out.findings.push(finding);
    }

    // CP012: IgnoredProductionReturn
    // Emit only when a bare production call discards its return value AND neither a side-effect
    // receiver/callback variable nor a ProductionDerived/Unknown assertion validates it.
    if !state.ignored_prod_calls.is_empty()
        && !has_non_pure_assertion
        && !super::counted_more_than_seen(out, test_name, callback, source, state.assertions.len())
    {
        for ignored in &state.ignored_prod_calls {
            let captured_and_asserted = ignored
                .receivers_or_captures
                .iter()
                .any(|id| state.asserted_identifiers.contains(id));
            if captured_and_asserted {
                continue;
            }
            let mut finding = make_finding(
                FindingKind::IgnoredProductionReturn,
                Severity::Medium,
                file,
                ignored.node,
                &ignored.symbol,
                format!(
                    "Test `{test_name}` invokes production symbol `{}` but discards its return value without asserting production-derived state",
                    ignored.symbol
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
    unclear
}

pub(super) fn analyze_statement_sequence<'a>(
    block: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    let mut cursor = block.walk();
    for stmt in block.children(&mut cursor) {
        analyze_statement(stmt, source, symbols, state);
    }
}

/// Analyses one statement, following nested statements within the test's
/// [`Budget`].
pub(super) fn analyze_statement<'a>(
    stmt: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    if !state.budget.enter() {
        return;
    }
    statement(stmt, source, symbols, state);
    state.budget.leave();
}

fn statement<'a>(
    stmt: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    match stmt.kind() {
        "lexical_declaration" | "variable_declaration" => {
            let mut cursor = stmt.walk();
            for decl in stmt.named_children(&mut cursor) {
                if decl.kind() == "variable_declarator" {
                    let Some(name_node) = decl.child_by_field_name("name") else {
                        continue;
                    };
                    let origin = if let Some(val) = decl.child_by_field_name("value") {
                        let val_text = node_text(val, source);
                        if val_text.contains("vi.fn(") || val_text.contains("jest.fn(") {
                            let mut ids = Vec::new();
                            collect_pattern_identifiers(name_node, source, &mut ids);
                            for id in ids {
                                state.mock_vars.insert(id);
                            }
                            ValueOrigin::Unknown
                        } else {
                            eval_expr(val, source, symbols, state)
                        }
                    } else {
                        ValueOrigin::LocalPure
                    };
                    let mut ids = Vec::new();
                    collect_pattern_identifiers(name_node, source, &mut ids);
                    for id in ids {
                        state.env.insert(id, origin);
                    }
                    if name_node.kind() == "identifier" {
                        let value = decl.child_by_field_name("value");
                        state.written.insert(
                            node_text(name_node, source).trim(),
                            value.map_or("undefined", |v| node_text(v, source).trim()),
                        );
                    }
                    if let Some(val) = decl.child_by_field_name("value") {
                        mark_callback_captures(val, source, state);
                        collect_assertions_in_node(val, source, symbols, state);
                    }
                }
            }
        }
        "expression_statement" => {
            let mut w = stmt.walk();
            if let Some(expr) = stmt.named_children(&mut w).next() {
                handle_expression_statement(stmt, expr, source, symbols, state);
            }
        }
        "if_statement" | "for_statement" | "for_in_statement" | "while_statement"
        | "do_statement" | "labeled_statement" | "try_statement" | "catch_clause"
        | "statement_block" => {
            state.is_own(stmt, source, symbols);
            let runs = runs_as(stmt, source, symbols, state);
            // What the round before left is there at the start of this one.
            if !matches!(stmt.kind(), "if_statement" | "try_statement") {
                state.join_writes(stmt, runs);
            }
            // Conservatively collect assertions and mark reassigned variables inside branches as Unknown.
            let before_env = state.env.clone();
            // `thrown`, set where the calls of the `try` threw, is theirs.
            let told = if stmt.kind() == "try_statement" {
                super::outcome::told(stmt, source, &state.written)
            } else {
                Vec::new()
            };
            let decided = if told.is_empty() {
                ValueOrigin::LocalPure
            } else {
                try_origin(stmt, source, symbols, state)
            };
            let mut cursor = stmt.walk();
            for child in stmt.named_children(&mut cursor) {
                if child.kind() == "statement_block" {
                    analyze_statement_sequence(child, source, symbols, state);
                } else {
                    analyze_statement(child, source, symbols, state);
                }
            }
            for (k, prev) in before_env {
                if let Some(cur) = state.env.get_mut(&k)
                    && *cur != prev
                {
                    *cur = prev.join(*cur);
                }
            }
            for name in told {
                if let Some(cur) = state.env.get_mut(name) {
                    *cur = cur.join(decided);
                }
            }
            state.join_writes(stmt, runs);
        }
        "return_statement" => {
            collect_assertions_in_node(stmt, source, symbols, state);
        }
        // `switch (queue.next()) { case 1: n++; }`: not followed, and nor are
        // `else` and `finally`.
        _ => {
            state.is_own(stmt, source, symbols);
            state.join_writes(stmt, ValueOrigin::Unknown);
            collect_assertions_in_node(stmt, source, symbols, state);
        }
    }
}

/// What decides whether, and how often, what is in a statement runs.
fn runs_as<'a>(
    stmt: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> ValueOrigin {
    if state.is_in_own(stmt) || state.changed.flow.written(stmt.byte_range()).is_empty() {
        return ValueOrigin::LocalPure;
    }
    let decides = match stmt.kind() {
        "if_statement" => stmt.child_by_field_name("condition"),
        "for_statement" | "while_statement" | "do_statement" | "for_in_statement"
            if state.changed.flow.is_left_early(stmt.byte_range()) =>
        {
            return ValueOrigin::Unknown;
        }
        // Its names are declared after this is asked.
        "for_statement" => {
            let own = |id: &str| {
                let names = stmt.child_by_field_name("initializer");
                contains_identifier_token(names.map_or("", |n| node_text(n, source)), id)
                    || state.is_pure(id, stmt, symbols)
            };
            let condition = stmt.child_by_field_name("condition");
            let is_plain = condition.is_some_and(|c| decides_itself(c, source, own));
            return match is_plain {
                true => ValueOrigin::LocalPure,
                false => ValueOrigin::Unknown,
            };
        }
        "while_statement" | "do_statement" => stmt.child_by_field_name("condition"),
        "for_in_statement" => stmt.child_by_field_name("right"),
        // What a `try` tells is worked out where it is read.
        _ => return ValueOrigin::LocalPure,
    };
    decides.map_or(ValueOrigin::Unknown, |d| {
        eval_expr(d, source, symbols, state)
    })
}

impl DataflowState<'_> {
    fn is_pure(&self, name: &str, at: Node<'_>, symbols: &FileSymbolTable) -> bool {
        resolve_identifier(name, at.start_byte(), symbols, self) == ValueOrigin::LocalPure
    }

    fn is_in_own(&self, node: Node<'_>) -> bool {
        self.own.start <= node.start_byte() && node.end_byte() <= self.own.end
    }

    /// Notes whether a statement that writes is decided by the test alone:
    /// `finally { done = true; }`.
    fn is_own(&mut self, stmt: Node<'_>, source: &str, symbols: &FileSymbolTable) {
        if !self.is_in_own(stmt)
            && !self.changed.flow.written(stmt.byte_range()).is_empty()
            && decides_itself(stmt, source, |id| self.is_pure(id, stmt, symbols))
        {
            self.own = stmt.byte_range();
        }
    }

    /// `origin` decides whether, or how often, `node` runs, and so what is
    /// in the locals it writes.
    fn join_writes(&mut self, node: Node<'_>, origin: ValueOrigin) {
        if origin == ValueOrigin::LocalPure || self.is_in_own(node) {
            return;
        }
        let changed = self.changed.clone();
        for (_, name) in changed.flow.written(node.byte_range()) {
            if let Some(cur) = self.env.get_mut(*name) {
                *cur = cur.join(origin);
            }
        }
    }
}

/// What the calls in the body of a `try` come from.
fn try_origin<'a>(
    stmt: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> ValueOrigin {
    let mut origin = ValueOrigin::LocalPure;
    let Some(body) = stmt.child_by_field_name("body") else {
        return origin;
    };
    crate::walk::preorder(body, |n, _| match n.kind() {
        // An assertion's operands are what it is about.
        "call_expression" | "new_expression" if !is_assertion_call(n, source, symbols) => {
            origin = origin.join(eval_expr(n, source, symbols, state));
            Visit::Skip
        }
        "throw_statement" => Visit::Skip,
        _ => Visit::Descend,
    });
    origin
}

pub(super) fn handle_expression_statement<'a>(
    stmt: Node<'a>,
    expr: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    let inner = unwrap_await_parens(expr);
    if inner.kind() == "assignment_expression"
        && let (Some(left), Some(right)) = (
            inner.child_by_field_name("left"),
            inner.child_by_field_name("right"),
        )
    {
        let rhs_origin = eval_expr(right, source, symbols, state);
        if left.kind() == "identifier" {
            state.written.insert(
                node_text(left, source).trim(),
                node_text(right, source).trim(),
            );
        }
        let mut lhs_ids = Vec::new();
        collect_pattern_identifiers(left, source, &mut lhs_ids);
        // `obj.k = v` changes one part of `obj`: the rest keeps its origin.
        let partial = matches!(left.kind(), "member_expression" | "subscript_expression");
        // `bus.onEvent = seen.push.bind(seen)`
        if let Some(id) = bound_mutator(right, source).filter(|_| partial) {
            state.env.insert(id.clone(), ValueOrigin::Unknown);
            state.tainted_by_callback_or_receiver.insert(id);
        }
        for id in lhs_ids {
            let origin = if partial {
                resolve_identifier(&id, left.start_byte(), symbols, state).join(rhs_origin)
            } else {
                rhs_origin
            };
            state.env.insert(id, origin);
        }
        collect_assertions_in_node(right, source, symbols, state);
        return;
    }

    if is_assertion_call(inner, source, symbols) {
        collect_assertions_in_node(inner, source, symbols, state);
        return;
    }

    // `sum += x`, `seen.push(x)`: the local keeps what it had, and gets that.
    let put = match inner.kind() {
        "augmented_assignment_expression" => inner
            .child_by_field_name("left")
            .zip(inner.child_by_field_name("right")),
        "call_expression" => inner
            .child_by_field_name("function")
            .filter(|f| {
                f.child_by_field_name("property")
                    .is_some_and(|p| MUTATORS.contains(&node_text(p, source)))
            })
            .and_then(|f| f.child_by_field_name("object"))
            .zip(inner.child_by_field_name("arguments")),
        "update_expression" => None,
        // `queue.next() && n++`
        _ => {
            state.join_writes(inner, ValueOrigin::Unknown);
            None
        }
    };
    if let Some((place, what)) = put
        && let Some(name) = root_identifier(place, source)
        && state.env.contains_key(&name)
        && !state.is_in_own(stmt)
    {
        let mut w = what.walk();
        let all: Vec<Node<'_>> = match what.kind() {
            "arguments" => what.named_children(&mut w).collect(),
            _ => vec![what],
        };
        for what in all {
            let origin = eval_expr(what, source, symbols, state);
            if let Some(cur) = state.env.get_mut(&name) {
                *cur = cur.join(origin);
            }
        }
    }

    // Check bare call whose return value is ignored.
    if inner.kind() == "call_expression" {
        if let Some(prod_sym) = bare_call_production_symbol(inner, source, symbols, state) {
            let mut captures = Vec::new();
            collect_identifiers_in_subtree(inner, source, &mut captures);
            for id in &captures {
                if state.env.get(id) == Some(&ValueOrigin::LocalPure) {
                    state.env.insert(id.clone(), ValueOrigin::Unknown);
                    state.tainted_by_callback_or_receiver.insert(id.clone());
                }
            }
            state.ignored_prod_calls.push(IgnoredProdCall {
                node: stmt,
                symbol: prod_sym,
                receivers_or_captures: captures,
            });
            return;
        }
        mark_callback_captures(inner, source, state);
    }

    collect_assertions_in_node(inner, source, symbols, state);
}

/// Methods that change the receiver in place (arrays, maps, sets, dates).
pub(super) const MUTATORS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "set",
    "add",
    "delete",
    "clear",
    "append",
    "assign",
    "setTime",
    "setFullYear",
    "setMonth",
    "setDate",
    "setHours",
    "setMinutes",
    "setSeconds",
    "setMilliseconds",
    "resolve",
    "reject",
    "next",
    "write",
    "emit",
];

/// Identifiers assigned, updated or mutated (`x.push(..)`, `x.k = ..`)
/// inside a function nested in `node`.
fn collect_callback_written_locals(
    node: Node<'_>,
    source: &str,
    in_callback: bool,
    out: &mut BTreeSet<String>,
) {
    // Iterative, never bounded: a write missed here would leave a local
    // looking constant (a CP009 false positive).
    crate::walk::preorder_with(node, in_callback, |node, &in_callback| {
        let nested = in_callback
            || matches!(
                node.kind(),
                "arrow_function"
                    | "function_expression"
                    | "function_declaration"
                    | "method_definition"
            );
        if nested {
            let target = match node.kind() {
                "assignment_expression" | "augmented_assignment_expression" => {
                    node.child_by_field_name("left")
                }
                "update_expression" => node.child_by_field_name("argument"),
                // Only a mutating method writes: `want.join(",")` or
                // `n.toFixed()` inside a callback leaves the local as it was.
                "call_expression" => node
                    .child_by_field_name("function")
                    .filter(|f| f.kind() == "member_expression")
                    .filter(|f| {
                        f.child_by_field_name("property")
                            .is_some_and(|p| MUTATORS.contains(&node_text(p, source)))
                    })
                    .and_then(|f| f.child_by_field_name("object")),
                _ => None,
            };
            if let Some(mut t) = target {
                while matches!(t.kind(), "member_expression" | "subscript_expression") {
                    match t.child_by_field_name("object") {
                        Some(o) => t = o,
                        None => break,
                    }
                }
                if t.kind() == "identifier" {
                    out.insert(node_text(t, source).to_string());
                } else if node.kind() == "assignment_expression" {
                    let mut ids = Vec::new();
                    collect_pattern_identifiers(t, source, &mut ids);
                    out.extend(ids);
                }
            }
        }
        Some(nested)
    });
}

/// What an assertion is about: `value` of `expect(value).toBe(1)`.
fn asserted<'t>(assertion: Node<'t>, source: &str, symbols: &FileSymbolTable) -> Option<Node<'t>> {
    find_root_expect_call(assertion, source, symbols)?
        .child_by_field_name("arguments")?
        .named_child(0)
}

/// Whether an assertion asks how a mock was called, not what it gives back:
/// `expect(repo.save).toHaveBeenCalledWith(1)`.
fn asks_for_calls(assertion: Node<'_>, source: &str) -> bool {
    let call = match assertion.kind() {
        "expression_statement" => assertion.named_child(0),
        _ => Some(assertion),
    };
    call.map(unwrap_await_parens)
        .and_then(|c| c.child_by_field_name("function"))
        .and_then(|f| f.child_by_field_name("property"))
        .is_some_and(|m| {
            let name = node_text(m, source).trim();
            [
                "toHaveBeen",
                "toBeCalled",
                "toHaveReturned",
                "toHaveLastReturned",
            ]
            .iter()
            .any(|p| name.starts_with(p))
        })
}

/// The local whose own method is handed over, for who gets it to call:
/// `seen` of `seen.push.bind(seen)`.
fn bound_mutator(n: Node<'_>, source: &str) -> Option<String> {
    // The object and the name of `a.b`.
    fn member<'t>(n: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
        n.child_by_field_name("object")
            .zip(n.child_by_field_name("property"))
            .filter(|_| n.kind() == "member_expression")
    }
    let n = unwrap_await_parens(n);
    let method = match n.kind() {
        "call_expression" => {
            let (method, name) = member(n.child_by_field_name("function")?)?;
            (node_text(name, source) == "bind").then_some(method)?
        }
        _ => n,
    };
    let (of, name) = member(method)?;
    (of.kind() == "identifier" && MUTATORS.contains(&node_text(name, source)))
        .then(|| node_text(of, source).trim().to_string())
}

pub(super) fn mark_callback_captures(node: Node<'_>, source: &str, state: &mut DataflowState<'_>) {
    if node.kind() != "call_expression" {
        return;
    }
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let mut ids = Vec::new();
    let mut w = args.walk();
    // The test's own list, asked to call it back, is the test itself.
    let own = node
        .child_by_field_name("function")
        .and_then(|f| f.child_by_field_name("object"))
        .is_some_and(|o| match o.kind() {
            "array" => true,
            "identifier" => {
                state.env.get(node_text(o, source).trim()) == Some(&ValueOrigin::LocalPure)
            }
            _ => false,
        });
    for arg in args.named_children(&mut w) {
        if matches!(arg.kind(), "arrow_function" | "function_expression") {
            collect_identifiers_in_subtree(arg, source, &mut ids);
        } else if !own {
            ids.extend(bound_mutator(arg, source));
        }
    }
    for id in ids {
        if state.env.get(&id) == Some(&ValueOrigin::LocalPure) {
            state.env.insert(id.clone(), ValueOrigin::Unknown);
            state.tainted_by_callback_or_receiver.insert(id);
        }
    }
}

pub(super) fn bare_call_production_symbol<'a>(
    call_node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> Option<String> {
    let func = call_node.child_by_field_name("function")?;
    let callee_text = node_text(func, source).trim();
    if is_test_utility_call(callee_text) {
        return None;
    }
    if func.kind() == "identifier"
        && let Some(mod_spec) = symbols.imported_symbols.get(callee_text)
        && !symbols.mocked_modules.contains(mod_spec)
        && is_relative_or_src_module(mod_spec)
    {
        let export_name = symbols
            .imported_original_names
            .get(callee_text)
            .map(String::as_str)
            .unwrap_or(callee_text);
        match lookup_ts_helper_export(state.file, mod_spec, export_name, state.helper_exports) {
            Some(ValueOrigin::LocalPure) => return None,
            Some(ValueOrigin::Unknown) => {
                state.budget.abstain();
                return None;
            }
            _ => {}
        }
        return Some(callee_text.to_string());
    }
    if func.kind() == "member_expression"
        && let Some(obj) = func.child_by_field_name("object")
    {
        let root = root_identifier(obj, source);
        if let Some(root_name) = root
            && let Some(mod_spec) = symbols.namespace_imports.get(&root_name)
            && !symbols.mocked_modules.contains(mod_spec)
            && is_relative_or_src_module(mod_spec)
        {
            if let Some(prop) = func.child_by_field_name("property") {
                let prop_name = node_text(prop, source).trim();
                match lookup_ts_helper_export(state.file, mod_spec, prop_name, state.helper_exports)
                {
                    Some(ValueOrigin::LocalPure) => return None,
                    Some(ValueOrigin::Unknown) => {
                        state.budget.abstain();
                        return None;
                    }
                    _ => {}
                }
            }
            return Some(callee_text.to_string());
        }
    }
    if func.kind() == "identifier" && symbols.local_prod_helpers.contains(callee_text) {
        return Some(callee_text.to_string());
    }
    None
}

pub(super) fn is_assertion_call(node: Node<'_>, source: &str, symbols: &FileSymbolTable) -> bool {
    if node.kind() != "call_expression" {
        return false;
    }
    let Some(func) = node.child_by_field_name("function") else {
        return false;
    };
    let fn_text = symbols.dealias(node_text(func, source).trim());
    if fn_text.starts_with("expect(") || symbols.names.checks(node) {
        return true;
    }
    fn_text == "assert"
        || fn_text.starts_with("assert.")
        || (fn_text.starts_with("expect.") && fn_text.contains("assertions"))
}

/// Records every assertion call under `node` (not looking inside one).
/// Iterative, never bounded: an assertion missed here could let CP012
/// report a call whose result the test does check.
pub(super) fn collect_assertions_in_node<'a>(
    node: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    crate::walk::preorder(node, |node, _| {
        if record_assertion_call(node, source, symbols, state) {
            Visit::Skip
        } else {
            Visit::Descend
        }
    });
}

/// Records `node` when it is an assertion call; true when the walk of
/// [`collect_assertions_in_node`] must not look inside it.
fn record_assertion_call<'a>(
    node: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) -> bool {
    if is_assertion_call(node, source, symbols)
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_text = symbols.dealias(node_text(func, source).trim());
        let full_text = node_text(node, source);
        let mut ids = Vec::new();
        collect_identifiers_in_subtree(node, source, &mut ids);
        for id in ids {
            state.asserted_identifiers.insert(id);
        }

        if fn_text.starts_with("expect.") && fn_text.contains("assertions") {
            return true;
        }

        if symbols.names.checks(node) {
            state.assertions.push(AssertionRecord {
                node,
                origin: ValueOrigin::Unknown,
                text: full_text,
            });
            return true;
        }

        if fn_text.starts_with("expect(") {
            if let Some(expect_call) = find_root_expect_call(node, source, symbols)
                && let Some(args) = expect_call.child_by_field_name("arguments")
            {
                let mut w = args.walk();
                let mut combined = ValueOrigin::LocalPure;
                let mut count = 0usize;
                for arg in args.named_children(&mut w) {
                    let o = eval_expr(arg, source, symbols, state);
                    combined = if count == 0 { o } else { combined.join(o) };
                    count += 1;
                }
                // Also inspect matcher arguments if the outer subject was LocalPure (e.g. rare custom matchers)
                if count == 0 {
                    combined = ValueOrigin::Unknown;
                }
                if combined == ValueOrigin::LocalPure
                    && let Some(outer_args) = node.child_by_field_name("arguments")
                {
                    let mut ow = outer_args.walk();
                    for oarg in outer_args.named_children(&mut ow) {
                        if eval_expr(oarg, source, symbols, state) == ValueOrigin::ProductionDerived
                        {
                            combined = ValueOrigin::ProductionDerived;
                        }
                    }
                }
                state.assertions.push(AssertionRecord {
                    node,
                    origin: combined,
                    text: full_text,
                });
                return true;
            }
        } else if (fn_text == "assert" || fn_text.starts_with("assert."))
            && let Some(args) = node.child_by_field_name("arguments")
        {
            let mut w = args.walk();
            let mut named: Vec<Node<'_>> = args.named_children(&mut w).collect();
            // For `assert.equal(actual, expected, msg?)`, skip trailing failure message literal if 3+ args.
            if (fn_text.contains("equal") || fn_text.contains("Equal")) && named.len() >= 3 {
                named.pop();
            }
            if fn_text == "assert.fail" || super::helpers::js_only_runs(&fn_text) {
                return true;
            }
            let origins = named.iter().map(|arg| {
                let origin = eval_expr(*arg, source, symbols, state);
                (*arg, origin)
            });
            let origins: Vec<_> = origins.collect();
            // Beside what a stand-in gives back, the test's own data
            // (`want`, a column of its table) is as good as a constant.
            let mocked = origins
                .iter()
                .any(|(_, o)| *o == ValueOrigin::MockedProduction);
            let combined = origins
                .iter()
                .filter(|(arg, o)| {
                    !(mocked
                        && *o == ValueOrigin::Unknown
                        && state.params.contains(node_text(*arg, source).trim()))
                })
                .map(|(_, o)| *o)
                .reduce(join_strict)
                // What was handed to `assert.step(…)` until then.
                .filter(|_| fn_text != "assert.verifySteps")
                .unwrap_or(ValueOrigin::Unknown);
            state.assertions.push(AssertionRecord {
                node,
                origin: combined,
                text: full_text,
            });
            return true;
        }
    }
    false
}

pub(super) fn find_root_expect_call<'a>(
    mut node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
) -> Option<Node<'a>> {
    loop {
        if node.kind() == "call_expression"
            && let Some(func) = node.child_by_field_name("function")
        {
            let func = match func.kind() {
                "await_expression" => func.named_child(0).unwrap_or(func),
                _ => func,
            };
            if symbols.dealias(node_text(func, source)) == "expect" {
                return Some(node);
            }
            node = func;
            continue;
        }
        if let Some(obj) = node.child_by_field_name("object") {
            node = obj;
            continue;
        }
        return None;
    }
}

/// The origin of a JS/TS expression. Iterative over brackets, `await`,
/// templates, array and object literals, operators, member accesses and
/// calls whose value is their arguments' or their receiver's (see
/// [`eval_joined`]); a function literal is searched for production calls
/// within the test's [`Budget`].
pub(super) fn eval_expr<'a>(
    node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> ValueOrigin {
    state.chain.set(None);
    eval_joined(&state.budget, node, join_strict, |n, work| {
        eval_step(n, source, symbols, state, work)
    })
}

/// One node of [`eval_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing the operands whose join it is.
fn eval_step<'t>(
    node: Node<'t>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'t>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
    let cur = unwrap_await_parens(node);
    match cur.kind() {
        "number" | "string" | "true" | "false" | "null" | "undefined" | "regex" => {
            ValueOrigin::LocalPure
        }
        "template_string" => {
            let mut w = cur.walk();
            for ch in cur.named_children(&mut w) {
                if ch.kind() == "template_substitution" {
                    let mut sw = ch.walk();
                    work.extend(ch.named_children(&mut sw));
                }
            }
            ValueOrigin::LocalPure
        }
        "array" | "object" => {
            let mut origin = ValueOrigin::LocalPure;
            let mut w = cur.walk();
            for ch in cur.named_children(&mut w) {
                if ch.kind() == "pair" {
                    if let Some(val) = ch.child_by_field_name("value") {
                        work.push(val);
                    }
                } else if ch.kind() == "shorthand_property_identifier" {
                    let name = node_text(ch, source).trim();
                    origin = origin.join(resolve_identifier(name, ch.start_byte(), symbols, state));
                } else if ch.kind() == "spread_element" {
                    let mut sw = ch.walk();
                    work.extend(ch.named_children(&mut sw));
                } else {
                    work.push(ch);
                }
            }
            origin
        }
        "unary_expression" | "binary_expression" | "ternary_expression" => {
            let mut w = cur.walk();
            work.extend(cur.named_children(&mut w));
            ValueOrigin::LocalPure
        }
        "identifier" | "shorthand_property_identifier" => {
            let name = node_text(cur, source).trim();
            resolve_identifier(name, cur.start_byte(), symbols, state)
        }
        "member_expression" if asked_of_a_mock(cur, state).is_some() => {
            asked_of_a_mock(cur, state).unwrap_or(ValueOrigin::Unknown)
        }
        "member_expression"
        | "subscript_expression"
        | "non_null_expression"
        | "as_expression"
        | "type_assertion"
        | "satisfies_expression" => {
            if let Some(obj) = cur.child_by_field_name("object") {
                work.push(obj);
                // `want[name]`, of a name that the code gave.
                work.extend(cur.child_by_field_name("index"));
                return ValueOrigin::LocalPure;
            }
            let mut w = cur.walk();
            if let Some(first) = cur.named_children(&mut w).next() {
                work.push(first);
                ValueOrigin::LocalPure
            } else {
                ValueOrigin::Unknown
            }
        }
        "call_expression" | "new_expression" => call_step(cur, source, symbols, state, work),
        "arrow_function" | "function_expression" => {
            let text = node_text(cur, source);
            if contains_production_call(cur, source, symbols, state) {
                ValueOrigin::ProductionDerived
            } else if only_asks_stand_ins(cur, source, symbols, state) {
                ValueOrigin::MockedProduction
            } else if contains_any_call(cur)
                || state.env.keys().any(|k| {
                    contains_identifier_token(text, k)
                        && state.env.get(k) != Some(&ValueOrigin::LocalPure)
                })
            {
                ValueOrigin::Unknown
            } else {
                ValueOrigin::LocalPure
            }
        }
        _ => ValueOrigin::Unknown,
    }
}

/// The origin of a member of something the test replaced: what the test put
/// there, or how the code called it.
fn asked_of_a_mock<'t>(member: Node<'t>, state: &DataflowState<'t>) -> Option<ValueOrigin> {
    let stand_ins = state.stand_ins?;
    match stand_ins.reads_calls_of_code(member) {
        Some(true) => Some(ValueOrigin::ProductionDerived),
        Some(false) => Some(ValueOrigin::MockedProduction),
        None => (stand_ins.holds(member)).then_some(ValueOrigin::MockedProduction),
    }
}

/// The origin of a call or `new` expression (see [`eval_expr`]).
pub(super) fn eval_call_expr<'a>(
    node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> ValueOrigin {
    let mut first = true;
    state.chain.set(None);
    eval_joined(&state.budget, node, join_strict, |n, work| {
        if std::mem::take(&mut first) {
            call_step(n, source, symbols, state, work)
        } else {
            eval_step(n, source, symbols, state, work)
        }
    })
}

/// One call of [`eval_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing its arguments or its receiver, whose join it is.
fn call_step<'t>(
    node: Node<'t>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'t>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
    // The join of the arguments; none is a constant.
    let join_args = |work: &mut Vec<Node<'t>>| {
        if let Some(args) = node.child_by_field_name("arguments") {
            let mut w = args.walk();
            work.extend(args.named_children(&mut w));
        }
        ValueOrigin::LocalPure
    };
    // What a helper file's export gives back; past the depth bound there
    // it is unknown, and so is any test that calls it.
    let helper = |helper_origin: ValueOrigin, work: &mut Vec<Node<'t>>| match helper_origin {
        ValueOrigin::LocalPure => join_args(work),
        ValueOrigin::Unknown => {
            state.budget.abstain();
            ValueOrigin::Unknown
        }
        o => o,
    };
    let Some(func) = node
        .child_by_field_name("function")
        .or_else(|| node.child_by_field_name("constructor"))
    else {
        return ValueOrigin::Unknown;
    };
    let callee_text = node_text(func, source).trim();
    if let Some(s) = state.stand_ins
        && let Some(own) = s.gives_back(func)
    {
        // `send.getCall(0)` asks how the code called it.
        return match s.reads_calls_of_code(func) {
            Some(true) => ValueOrigin::ProductionDerived,
            _ if own => ValueOrigin::MockedProduction,
            // Something else is in its place, and what is not known.
            _ => ValueOrigin::Unknown,
        };
    }

    if func.kind() == "identifier" {
        if let Some(mod_spec) = symbols.imported_symbols.get(callee_text) {
            if symbols.mocked_modules.contains(mod_spec)
                || state
                    .stand_ins
                    .is_some_and(|s| s.modules.contains(mod_spec))
            {
                return ValueOrigin::MockedProduction;
            }
            let export_name = symbols
                .imported_original_names
                .get(callee_text)
                .map(String::as_str)
                .unwrap_or(callee_text);
            if let Some(helper_origin) =
                lookup_ts_helper_export(state.file, mod_spec, export_name, state.helper_exports)
            {
                return helper(helper_origin, work);
            }
            return ValueOrigin::ProductionDerived;
        }
        if symbols.local_prod_helpers.contains(callee_text) {
            return ValueOrigin::ProductionDerived;
        }
        if state.mock_vars.contains(callee_text) {
            return ValueOrigin::Unknown;
        }
        if is_pure_builtin_call(callee_text) {
            return join_args(work);
        }
        if state.env.get(callee_text) == Some(&ValueOrigin::LocalPure) {
            return ValueOrigin::LocalPure;
        }
        // Any unknown/unresolved function or local helper defaults conservatively to Unknown.
        return ValueOrigin::Unknown;
    }

    if func.kind() == "member_expression"
        && let Some(obj) = func.child_by_field_name("object")
    {
        let obj_text = node_text(obj, source).trim();
        if obj_text == "Promise"
            && let Some(prop) = func.child_by_field_name("property")
            && matches!(
                node_text(prop, source).trim(),
                "all" | "race" | "allSettled" | "resolve"
            )
        {
            return join_args(work);
        }
        if is_pure_namespace_builtin(obj_text) {
            return join_args(work);
        }
        if let Some(root_name) = root_identifier(obj, source)
            && let Some(mod_spec) = symbols.namespace_imports.get(&root_name)
        {
            if symbols.mocked_modules.contains(mod_spec)
                || state
                    .stand_ins
                    .is_some_and(|s| s.modules.contains(mod_spec))
            {
                return ValueOrigin::MockedProduction;
            }
            if let Some(prop) = func.child_by_field_name("property") {
                let prop_name = node_text(prop, source).trim();
                if let Some(helper_origin) =
                    lookup_ts_helper_export(state.file, mod_spec, prop_name, state.helper_exports)
                {
                    return helper(helper_origin, work);
                }
            }
            return ValueOrigin::ProductionDerived;
        }
        work.push(obj);
        // `[1, 2].map((x) => double(x))`, `/total/.test(out)`
        if asks_own(obj, source, state)
            && let Some(args) = node.child_by_field_name("arguments")
        {
            let mut w = args.walk();
            let is_js = |a: &Node<'_>| is_pure_builtin_call(node_text(*a, source).trim());
            work.extend(args.named_children(&mut w).filter(|a| !is_js(a)));
        }
        return ValueOrigin::LocalPure;
    }

    ValueOrigin::Unknown
}

/// Whether what a chain of calls starts with is a literal or a constant of
/// the test, so that only what it is given can bring something else in.
fn asks_own(chain: Node<'_>, source: &str, state: &DataflowState<'_>) -> bool {
    // The calls of one chain begin where it begins.
    let (start, end) = (chain.start_byte(), chain.end_byte());
    if let Some((from, to, own)) = state.chain.get()
        && from == start
        && end <= to
    {
        return own;
    }
    let own = starts_with_own(chain, source, state);
    state.chain.set(Some((start, end, own)));
    own
}

fn starts_with_own(chain: Node<'_>, source: &str, state: &DataflowState<'_>) -> bool {
    let mut cur = chain;
    loop {
        crate::walk::count(1);
        cur = unwrap_await_parens(cur);
        let next = cur
            .child_by_field_name("function")
            .or_else(|| cur.child_by_field_name("object"));
        match next {
            Some(n) => cur = n,
            None if cur.kind() == "non_null_expression" => match cur.named_child(0) {
                Some(n) => cur = n,
                None => return false,
            },
            None => break,
        }
    }
    match cur.kind() {
        "array" | "object" | "string" | "template_string" | "regex" => true,
        "identifier" => {
            state.env.get(node_text(cur, source).trim()) == Some(&ValueOrigin::LocalPure)
        }
        _ => false,
    }
}

pub(super) fn resolve_identifier(
    name: &str,
    at: usize,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> ValueOrigin {
    if state.mock_vars.contains(name) || state.tainted_by_callback_or_receiver.contains(name) {
        return ValueOrigin::Unknown;
    }
    if let Some(origin) = state.env.get(name) {
        return match origin {
            ValueOrigin::LocalPure if state.changed.is_changed(name, at) => ValueOrigin::Unknown,
            _ => *origin,
        };
    }
    if let Some(mod_spec) = symbols
        .imported_symbols
        .get(name)
        .or_else(|| symbols.namespace_imports.get(name))
    {
        if symbols.mocked_modules.contains(mod_spec) {
            return ValueOrigin::Unknown;
        }
        return ValueOrigin::ProductionDerived;
    }
    // Unresolved identifiers (module-level fixtures, outer variables, globals) abstain as Unknown.
    ValueOrigin::Unknown
}

/// True when a call under `node` (`node` included) is production-derived.
pub(super) fn contains_production_call<'a>(
    node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> bool {
    let mut found = false;
    crate::walk::preorder(node, |n, _| {
        if n.kind() == "call_expression"
            && eval_call_expr(n, source, symbols, state) == ValueOrigin::ProductionDerived
        {
            found = true;
            return Visit::Stop;
        }
        Visit::Descend
    });
    found
}

/// True when all that a function calls is the test's own stand-ins:
/// `expect(() => auth.verify("x")).toThrow()`.
fn only_asks_stand_ins<'a>(
    function: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
) -> bool {
    if state.stand_ins.is_none_or(TestStandIns::is_empty) {
        return false;
    }
    let (mut any, mut all) = (false, true);
    crate::walk::preorder(function, |n, _| {
        if !matches!(n.kind(), "call_expression" | "new_expression") {
            return Visit::Descend;
        }
        any = true;
        all &= eval_call_expr(n, source, symbols, state) == ValueOrigin::MockedProduction;
        Visit::Skip
    });
    any && all
}

/// True when `node` is or holds a call or `new` expression.
pub(super) fn contains_any_call(node: Node<'_>) -> bool {
    let mut found = false;
    crate::walk::preorder(node, |n, _| {
        if matches!(n.kind(), "call_expression" | "new_expression") {
            found = true;
            return Visit::Stop;
        }
        Visit::Descend
    });
    found
}

pub(super) fn is_pure_builtin_call(name: &str) -> bool {
    matches!(
        name,
        "Number" | "String" | "Boolean" | "BigInt" | "Array" | "parseInt" | "parseFloat"
    )
}

pub(super) fn is_pure_namespace_builtin(name: &str) -> bool {
    matches!(
        name,
        "Math" | "JSON" | "Object" | "Array" | "Number" | "String"
    )
}

pub(super) fn is_test_utility_call(name: &str) -> bool {
    matches!(
        name,
        "console.log"
            | "console.warn"
            | "console.error"
            | "vi.fn"
            | "vi.spyOn"
            | "vi.mock"
            | "vi.clearAllMocks"
            | "vi.resetAllMocks"
            | "vi.useFakeTimers"
            | "vi.useRealTimers"
            | "jest.fn"
            | "jest.spyOn"
            | "jest.mock"
            | "jest.clearAllMocks"
            | "jest.resetAllMocks"
            | "beforeEach"
            | "afterEach"
            | "setTimeout"
    )
}

pub(super) fn unwrap_await_parens<'a>(mut node: Node<'a>) -> Node<'a> {
    loop {
        match node.kind() {
            "await_expression" | "parenthesized_expression" => {
                let mut w = node.walk();
                if let Some(inner) = node.named_children(&mut w).next() {
                    node = inner;
                    continue;
                }
                return node;
            }
            _ => return node,
        }
    }
}

pub(super) fn root_identifier(mut node: Node<'_>, source: &str) -> Option<String> {
    loop {
        match node.kind() {
            "identifier" => return Some(node_text(node, source).trim().to_string()),
            "member_expression" | "subscript_expression" | "non_null_expression" => {
                node = node.child_by_field_name("object")?;
            }
            _ => return None,
        }
    }
}

/// The distinct names a binding pattern binds, in document order.
pub(super) fn collect_pattern_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                let name = node_text(node, source).trim();
                if !name.is_empty() && !out.iter().any(|existing| existing == name) {
                    out.push(name.to_string());
                }
            }
            "pair_pattern" => {
                if let Some(val) = node.child_by_field_name("value") {
                    stack.push(val);
                }
            }
            "object_assignment_pattern" | "assignment_pattern" => {
                if let Some(left) = node.child_by_field_name("left") {
                    stack.push(left);
                }
            }
            _ => {
                let mut w = node.walk();
                let kids: Vec<Node<'_>> = node.named_children(&mut w).collect();
                stack.extend(kids.into_iter().rev());
            }
        }
    }
}

/// The distinct identifiers under `node`, in document order.
pub(super) fn collect_identifiers_in_subtree(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    crate::walk::preorder(node, |node, _| {
        if !matches!(node.kind(), "identifier" | "shorthand_property_identifier") {
            return Visit::Descend;
        }
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|existing| existing == name) {
            out.push(name.to_string());
        }
        Visit::Skip
    });
}

pub(super) fn contains_identifier_token(haystack: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(ident) {
        let start = pos + rel;
        let end = start + ident.len();
        let left_ok = start == 0 || !is_ident_char(bytes[start - 1]);
        let right_ok = end >= bytes.len() || !is_ident_char(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = start + ident.len();
    }
    false
}

pub(super) fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

pub(super) fn is_constant_js_text(expr: &str) -> bool {
    super::assertion::is_constant(super::assertion::Family::JavaScript, expr)
}

pub(super) fn is_ts_test_helper_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/").to_ascii_lowercase();
    let file_name = Path::new(&norm)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if file_name.contains(".test.") || file_name.contains(".spec.") {
        return false;
    }
    norm.starts_with("tests/")
        || norm.contains("/tests/")
        || norm.starts_with("__tests__/")
        || norm.contains("/__tests__/")
        || norm.contains("helper")
        || norm.contains("fixture")
        || norm.contains("support")
        || norm.contains("test_utils")
        || norm.contains("test-utils")
}

pub(super) fn normalize_posix_join(base_dir: &str, rel_spec: &str) -> Option<String> {
    let relative = rel_spec.starts_with("./") || rel_spec.starts_with("../");
    if !relative && !matches!(rel_spec, "." | "..") {
        return None;
    }
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel_spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

pub(super) fn resolve_ts_specifier_candidates(from_file: &str, specifier: &str) -> Vec<String> {
    let dir = Path::new(from_file)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let Some(joined) = normalize_posix_join(&dir, specifier) else {
        return Vec::new();
    };
    let mut out = vec![joined.clone()];
    for ext in [".ts", ".tsx", ".mts", ".cts", ".js", ".mjs", ".cjs"] {
        out.push(format!("{joined}{ext}"));
        out.push(format!("{joined}/index{ext}"));
    }
    // TypeScript's ESM convention: `import "./a.js"` names `a.ts`, and
    // `.mjs`/`.cjs` name `.mts`/`.cts`.
    for (js, ts) in [
        (".js", ".ts"),
        (".js", ".tsx"),
        (".mjs", ".mts"),
        (".cjs", ".cts"),
    ] {
        if let Some(stem) = joined.strip_suffix(js) {
            out.push(format!("{stem}{ts}"));
        }
    }
    out
}

pub(super) fn lookup_ts_helper_export(
    from_file: &str,
    mod_spec: &str,
    export_name: &str,
    helper_exports: &BTreeMap<(String, String), ValueOrigin>,
) -> Option<ValueOrigin> {
    if helper_exports.is_empty() {
        return None;
    }
    for cand in resolve_ts_specifier_candidates(from_file, mod_spec) {
        if let Some(&origin) = helper_exports.get(&(cand, export_name.to_string())) {
            return Some(origin);
        }
    }
    None
}

/// Resolves cross-file TS/JS test-helper export provenance so pure fixture helpers are
/// distinguished from helpers invoking real production modules.
pub fn resolve_ts_helper_exports(files: &[ScannedFile]) -> BTreeMap<(String, String), ValueOrigin> {
    let mut exports: BTreeMap<(String, String), ValueOrigin> = BTreeMap::new();
    let helper_files: Vec<&ScannedFile> = files
        .iter()
        .filter(|f| {
            matches!(
                f.language,
                Language::TypeScript | Language::Tsx | Language::JavaScript
            ) && is_ts_test_helper_path(&f.rel_path)
        })
        .collect();

    if helper_files.is_empty() {
        return exports;
    }

    // Two-pass fixed point resolves helpers calling other helpers in helper files.
    for _pass in 0..2 {
        let prev = exports.clone();
        for file in &helper_files {
            let Ok(tree) = crate::analyzer::parse_guarded(file.language, &file.source) else {
                continue;
            };
            // One that takes more is not analysed for itself either.
            let mut found = BTreeMap::new();
            let whole = crate::walk::bounded(&file.source, || {
                let root = tree.root_node();
                let stand_ins = FileStandIns::new(root, &file.source);
                let symbols = collect_file_symbols(root, &file.source, &stand_ins);
                collect_exported_helper_origins(
                    root,
                    &file.source,
                    &file.rel_path,
                    &symbols,
                    &prev,
                    &mut found,
                );
            });
            if whole.is_some() {
                exports.extend(found);
            }
        }
    }
    exports
}

pub(super) fn collect_exported_helper_origins(
    root: Node<'_>,
    source: &str,
    rel_path: &str,
    symbols: &FileSymbolTable,
    prev_exports: &BTreeMap<(String, String), ValueOrigin>,
    out: &mut BTreeMap<(String, String), ValueOrigin>,
) {
    let mut w = root.walk();
    for child in root.children(&mut w) {
        if child.kind() != "export_statement" {
            continue;
        }
        let mut cw = child.walk();
        for inner in child.named_children(&mut cw) {
            match inner.kind() {
                "function_declaration" => {
                    if let Some(name_node) = inner.child_by_field_name("name")
                        && let Some(body) = inner.child_by_field_name("body")
                    {
                        let name = node_text(name_node, source).trim().to_string();
                        if let Some(origin) = classify_ts_exported_helper_fn(
                            body,
                            source,
                            rel_path,
                            symbols,
                            prev_exports,
                        ) {
                            out.insert((rel_path.to_string(), name), origin);
                        }
                    }
                }
                "lexical_declaration" | "variable_declaration" => {
                    let mut dw = inner.walk();
                    for decl in inner.named_children(&mut dw) {
                        if decl.kind() == "variable_declarator"
                            && let (Some(name_node), Some(val_node)) = (
                                decl.child_by_field_name("name"),
                                decl.child_by_field_name("value"),
                            )
                            && matches!(val_node.kind(), "arrow_function" | "function_expression")
                        {
                            let name = node_text(name_node, source).trim().to_string();
                            let body = val_node.child_by_field_name("body").unwrap_or(val_node);
                            if let Some(origin) = classify_ts_exported_helper_fn(
                                body,
                                source,
                                rel_path,
                                symbols,
                                prev_exports,
                            ) {
                                out.insert((rel_path.to_string(), name), origin);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

pub(super) fn classify_ts_exported_helper_fn<'a>(
    body: Node<'a>,
    source: &'a str,
    rel_path: &'a str,
    symbols: &FileSymbolTable,
    prev_exports: &'a BTreeMap<(String, String), ValueOrigin>,
) -> Option<ValueOrigin> {
    let mut state = DataflowState {
        file: rel_path,
        helper_exports: prev_exports,
        env: BTreeMap::new(),
        written: BTreeMap::new(),
        mock_vars: BTreeSet::new(),
        params: BTreeSet::new(),
        stand_ins: None,
        tainted_by_callback_or_receiver: BTreeSet::new(),
        changed: Default::default(),
        own: 0..0,
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_prod_calls: Vec::new(),
        budget: Budget::default(),
        chain: Default::default(),
    };

    let verdict = classify_helper_body(body, source, symbols, &mut state);
    // Past the depth bound the helper is unknown: [`ValueOrigin::Unknown`]
    // marks it, and a test calling it is not judged (see `call_step`).
    if state.budget.exceeded() {
        return Some(ValueOrigin::Unknown);
    }
    verdict
}

fn classify_helper_body<'a>(
    body: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) -> Option<ValueOrigin> {
    if body.kind() == "statement_block" {
        analyze_statement_sequence(body, source, symbols, state);
        let mut saw_return = false;
        let mut combined = ValueOrigin::LocalPure;
        collect_return_origins(body, source, symbols, state, &mut saw_return, &mut combined);
        if contains_production_call(body, source, symbols, state) {
            return Some(ValueOrigin::ProductionDerived);
        }
        if saw_return {
            return match combined {
                ValueOrigin::ProductionDerived => Some(ValueOrigin::ProductionDerived),
                ValueOrigin::LocalPure => Some(ValueOrigin::LocalPure),
                _ => None,
            };
        }
        return None;
    }

    match eval_expr(body, source, symbols, state) {
        ValueOrigin::ProductionDerived => Some(ValueOrigin::ProductionDerived),
        ValueOrigin::LocalPure => Some(ValueOrigin::LocalPure),
        _ => None,
    }
}

/// Joins the values every `return` under `node` gives back.
pub(super) fn collect_return_origins<'a>(
    node: Node<'a>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'a>,
    saw_return: &mut bool,
    combined: &mut ValueOrigin,
) {
    crate::walk::preorder(node, |node, _| {
        if node.kind() != "return_statement" {
            return Visit::Descend;
        }
        let mut w = node.walk();
        for ch in node.named_children(&mut w) {
            let o = eval_expr(ch, source, symbols, state);
            *combined = if !*saw_return { o } else { combined.join(o) };
            *saw_return = true;
        }
        Visit::Skip
    });
}
