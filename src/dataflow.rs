use crate::analyzer::{ScannedFile, extract_requirement_ids, make_finding, node_text};
use crate::language::Language;
use crate::model::{Confidence, FileAnalysis, FindingKind, Severity};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::{Node, Parser};

/// Provenance of a value inside a test block across TS/JS, Rust, and Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueOrigin {
    /// Derived from calling/referencing a real production symbol.
    ProductionDerived,
    /// Derived from a mocked/patched production symbol or module (`vi.mock`, `jest.mock`, `@patch`).
    MockedProduction,
    /// Provably derived only from literals, pure local constants, or pure operations on them.
    LocalPure,
    /// Unknown or dynamic provenance (unresolved helpers, side-effect callbacks, branches).
    Unknown,
}

impl ValueOrigin {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::ProductionDerived, _) | (_, Self::ProductionDerived) => Self::ProductionDerived,
            (Self::MockedProduction, _) | (_, Self::MockedProduction) => Self::MockedProduction,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::LocalPure, Self::LocalPure) => Self::LocalPure,
        }
    }
}

/// Information collected about module-level symbols in a TS/JS file.
#[derive(Debug, Default)]
struct FileSymbolTable {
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
}

/// Runs conservative intraprocedural data-flow analysis on TypeScript/JS test files.
pub fn analyze_ts_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let empty_helpers = BTreeMap::new();
    analyze_ts_dataflow_with_helpers(root, source, file, out, &empty_helpers);
}

/// Runs TS/JS assertion data-flow analysis with cross-file test-helper export provenance.
pub fn analyze_ts_dataflow_with_helpers(
    root: Node<'_>,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
    helper_exports: &BTreeMap<(String, String), ValueOrigin>,
) {
    let symbols = collect_file_symbols(root, source);
    visit_tests(root, source, file, &symbols, helper_exports, out);
}

fn collect_file_symbols(root: Node<'_>, source: &str) -> FileSymbolTable {
    let mut table = FileSymbolTable::default();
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
            "expression_statement" => {
                let text = node_text(child, source);
                collect_mock_calls(text, &mut table.mocked_modules);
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

fn is_test_framework_module(specifier: &str) -> bool {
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

fn is_relative_or_src_module(specifier: &str) -> bool {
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

fn parse_import_statement(node: Node<'_>, source: &str, table: &mut FileSymbolTable) {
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

fn parse_require_declaration(node: Node<'_>, source: &str, table: &mut FileSymbolTable) {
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

fn collect_mock_calls(text: &str, out: &mut BTreeSet<String>) {
    for prefix in ["vi.mock(", "jest.mock("] {
        let mut idx = 0;
        while let Some(rel) = text[idx..].find(prefix) {
            let start = idx + rel + prefix.len();
            let rest = text[start..].trim_start();
            if let Some(quote) = rest.chars().next()
                && (quote == '"' || quote == '\'')
                && let Some(end) = rest[1..].find(quote)
            {
                out.insert(rest[1..1 + end].to_string());
            }
            idx = start;
        }
    }
}

fn visit_tests(
    node: Node<'_>,
    source: &str,
    file: &str,
    symbols: &FileSymbolTable,
    helper_exports: &BTreeMap<(String, String), ValueOrigin>,
    out: &mut FileAnalysis,
) {
    if node.kind() == "call_expression"
        && let Some(test_info) = extract_active_test_callback(node, source)
    {
        analyze_test_body(
            test_info.callback,
            source,
            file,
            &test_info.name,
            symbols,
            helper_exports,
            out,
        );
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit_tests(child, source, file, symbols, helper_exports, out);
    }
}

struct TestBlock<'a> {
    name: String,
    callback: Node<'a>,
}

fn extract_active_test_callback<'a>(node: Node<'a>, source: &str) -> Option<TestBlock<'a>> {
    let callee = node.child_by_field_name("function")?;
    let callee_text = node_text(callee, source).trim();
    if !matches!(callee_text, "test" | "it" | "test.only" | "it.only") {
        return None;
    }
    let args = node.child_by_field_name("arguments")?;
    let mut named_args = Vec::new();
    let mut cursor = args.walk();
    for child in args.named_children(&mut cursor) {
        named_args.push(child);
    }
    let test_name = named_args
        .first()
        .map(|n| {
            node_text(*n, source)
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == '`')
                .to_string()
        })
        .unwrap_or_else(|| "<unnamed test>".to_string());
    let callback = *named_args.get(1)?;
    let _ = extract_requirement_ids(&test_name);
    Some(TestBlock {
        name: test_name,
        callback,
    })
}

#[derive(Debug)]
struct AssertionRecord<'a> {
    node: Node<'a>,
    origin: ValueOrigin,
    text: &'a str,
}

#[derive(Debug)]
struct IgnoredProdCall<'a> {
    node: Node<'a>,
    symbol: String,
    receivers_or_captures: Vec<String>,
}

struct DataflowState<'a> {
    file: &'a str,
    helper_exports: &'a BTreeMap<(String, String), ValueOrigin>,
    env: BTreeMap<String, ValueOrigin>,
    mock_vars: BTreeSet<String>,
    test_mocked_modules: BTreeSet<String>,
    tainted_by_callback_or_receiver: BTreeSet<String>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_prod_calls: Vec<IgnoredProdCall<'a>>,
}

fn analyze_test_body<'a>(
    callback: Node<'a>,
    source: &'a str,
    file: &'a str,
    test_name: &str,
    symbols: &FileSymbolTable,
    helper_exports: &'a BTreeMap<(String, String), ValueOrigin>,
    out: &mut FileAnalysis,
) {
    let body = callback.child_by_field_name("body").unwrap_or(callback);
    let mut test_mocked_modules = BTreeSet::new();
    collect_mock_calls(node_text(body, source), &mut test_mocked_modules);

    let mut state = DataflowState {
        file,
        helper_exports,
        env: BTreeMap::new(),
        mock_vars: BTreeSet::new(),
        test_mocked_modules,
        tainted_by_callback_or_receiver: BTreeSet::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_prod_calls: Vec::new(),
    };

    // Function parameters in a test callback (e.g. Playwright fixtures `{ page }`) start Unknown.
    if let Some(params) = callback.child_by_field_name("parameters") {
        let mut param_ids = Vec::new();
        collect_pattern_identifiers(params, source, &mut param_ids);
        for p in param_ids {
            state.env.insert(p, ValueOrigin::Unknown);
        }
    }

    if body.kind() == "statement_block" {
        analyze_statement_sequence(body, source, symbols, &mut state);
    } else {
        let _ = eval_expr(body, source, symbols, &state);
        collect_assertions_in_node(body, source, symbols, &mut state);
    }

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    let mut has_real_prod_assertion = false;
    let mut mocked_assertions = Vec::new();

    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                // Avoid double-reporting tautological assertions already owned by CP004.
                if is_already_tautological_for_cp004(rec.text) {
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
            ValueOrigin::ProductionDerived => {
                has_non_pure_assertion = true;
                has_real_prod_assertion = true;
            }
            ValueOrigin::MockedProduction => {
                has_non_pure_assertion = true;
                mocked_assertions.push(rec);
            }
            ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    // CP013: CriticalBehaviorHiddenBehindMocks
    if !has_real_prod_assertion && let Some(first_mock) = mocked_assertions.first() {
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first_mock.node,
            test_name,
            format!(
                "Test `{test_name}` mocks the module under test and asserts only mocked return values without unmocked production evidence"
            ),
            source,
        );
        finding.confidence = Confidence::High;
        out.findings.push(finding);
    }

    // CP012: IgnoredProductionReturn
    // Emit only when a bare production call discards its return value AND neither a side-effect
    // receiver/callback variable nor a ProductionDerived/Unknown assertion validates it.
    if !state.ignored_prod_calls.is_empty() && !has_non_pure_assertion {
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
}

fn analyze_statement_sequence<'a>(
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

fn analyze_statement<'a>(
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
        | "try_statement" | "catch_clause" | "statement_block" => {
            // Conservatively collect assertions and mark reassigned variables inside branches as Unknown.
            let before_env = state.env.clone();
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
        }
        "return_statement" => {
            collect_assertions_in_node(stmt, source, symbols, state);
        }
        _ => {
            collect_assertions_in_node(stmt, source, symbols, state);
        }
    }
}

fn handle_expression_statement<'a>(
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
        let mut lhs_ids = Vec::new();
        collect_pattern_identifiers(left, source, &mut lhs_ids);
        for id in lhs_ids {
            state.env.insert(id, rhs_origin);
        }
        collect_assertions_in_node(right, source, symbols, state);
        return;
    }

    if is_assertion_call(inner, source) {
        collect_assertions_in_node(inner, source, symbols, state);
        return;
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

fn mark_callback_captures(node: Node<'_>, source: &str, state: &mut DataflowState<'_>) {
    if node.kind() != "call_expression" {
        return;
    }
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let mut ids = Vec::new();
    let mut w = args.walk();
    for arg in args.named_children(&mut w) {
        if matches!(arg.kind(), "arrow_function" | "function_expression") {
            collect_identifiers_in_subtree(arg, source, &mut ids);
        }
    }
    for id in ids {
        if state.env.get(&id) == Some(&ValueOrigin::LocalPure) {
            state.env.insert(id.clone(), ValueOrigin::Unknown);
            state.tainted_by_callback_or_receiver.insert(id);
        }
    }
}

fn bare_call_production_symbol(
    call_node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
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
        if lookup_ts_helper_export(state.file, mod_spec, export_name, state.helper_exports)
            == Some(ValueOrigin::LocalPure)
        {
            return None;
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
                if lookup_ts_helper_export(state.file, mod_spec, prop_name, state.helper_exports)
                    == Some(ValueOrigin::LocalPure)
                {
                    return None;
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

fn is_assertion_call(node: Node<'_>, source: &str) -> bool {
    if node.kind() != "call_expression" {
        return false;
    }
    let Some(func) = node.child_by_field_name("function") else {
        return false;
    };
    let fn_text = node_text(func, source).trim();
    if fn_text.starts_with("expect(") {
        return true;
    }
    fn_text == "assert"
        || fn_text.starts_with("assert.")
        || (fn_text.starts_with("expect.") && fn_text.contains("assertions"))
}

fn collect_assertions_in_node<'a>(
    node: Node<'a>,
    source: &'a str,
    symbols: &FileSymbolTable,
    state: &mut DataflowState<'a>,
) {
    if is_assertion_call(node, source)
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_text = node_text(func, source).trim();
        let full_text = node_text(node, source);
        let mut ids = Vec::new();
        collect_identifiers_in_subtree(node, source, &mut ids);
        for id in ids {
            state.asserted_identifiers.insert(id);
        }

        if fn_text.starts_with("expect.") && fn_text.contains("assertions") {
            return;
        }

        if fn_text.starts_with("expect(") {
            if let Some(expect_call) = find_root_expect_call(node, source)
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
                return;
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
            if fn_text == "assert.fail" {
                return;
            }
            let mut combined = ValueOrigin::LocalPure;
            if named.is_empty() {
                combined = ValueOrigin::Unknown;
            } else {
                for (idx, arg) in named.iter().enumerate() {
                    let o = eval_expr(*arg, source, symbols, state);
                    combined = if idx == 0 { o } else { combined.join(o) };
                }
            }
            state.assertions.push(AssertionRecord {
                node,
                origin: combined,
                text: full_text,
            });
            return;
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_assertions_in_node(child, source, symbols, state);
    }
}

fn find_root_expect_call<'a>(mut node: Node<'a>, source: &str) -> Option<Node<'a>> {
    loop {
        if node.kind() == "call_expression"
            && let Some(func) = node.child_by_field_name("function")
        {
            let txt = node_text(func, source).trim();
            if txt == "expect" {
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

fn eval_expr(
    node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> ValueOrigin {
    let cur = unwrap_await_parens(node);
    match cur.kind() {
        "number" | "string" | "true" | "false" | "null" | "undefined" | "regex" => {
            ValueOrigin::LocalPure
        }
        "template_string" => {
            let mut origin = ValueOrigin::LocalPure;
            let mut w = cur.walk();
            for ch in cur.named_children(&mut w) {
                if ch.kind() == "template_substitution" {
                    let mut sw = ch.walk();
                    for inner in ch.named_children(&mut sw) {
                        origin = origin.join(eval_expr(inner, source, symbols, state));
                    }
                }
            }
            origin
        }
        "array" | "object" => {
            let mut origin = ValueOrigin::LocalPure;
            let mut w = cur.walk();
            for ch in cur.named_children(&mut w) {
                if ch.kind() == "pair" {
                    if let Some(val) = ch.child_by_field_name("value") {
                        origin = origin.join(eval_expr(val, source, symbols, state));
                    }
                } else if ch.kind() == "shorthand_property_identifier" {
                    let name = node_text(ch, source).trim();
                    origin = origin.join(resolve_identifier(name, symbols, state));
                } else if ch.kind() == "spread_element" {
                    let mut sw = ch.walk();
                    for inner in ch.named_children(&mut sw) {
                        origin = origin.join(eval_expr(inner, source, symbols, state));
                    }
                } else {
                    origin = origin.join(eval_expr(ch, source, symbols, state));
                }
            }
            origin
        }
        "unary_expression" | "binary_expression" | "ternary_expression" => {
            let mut origin = ValueOrigin::LocalPure;
            let mut w = cur.walk();
            for ch in cur.named_children(&mut w) {
                origin = origin.join(eval_expr(ch, source, symbols, state));
            }
            origin
        }
        "identifier" | "shorthand_property_identifier" => {
            let name = node_text(cur, source).trim();
            resolve_identifier(name, symbols, state)
        }
        "member_expression"
        | "subscript_expression"
        | "non_null_expression"
        | "as_expression"
        | "type_assertion"
        | "satisfies_expression" => {
            if let Some(obj) = cur.child_by_field_name("object") {
                return eval_expr(obj, source, symbols, state);
            }
            let mut w = cur.walk();
            if let Some(first) = cur.named_children(&mut w).next() {
                eval_expr(first, source, symbols, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "call_expression" | "new_expression" => eval_call_expr(cur, source, symbols, state),
        "arrow_function" | "function_expression" => {
            let text = node_text(cur, source);
            if contains_production_call(cur, source, symbols, state) {
                ValueOrigin::ProductionDerived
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

fn eval_call_expr(
    node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> ValueOrigin {
    let Some(func) = node
        .child_by_field_name("function")
        .or_else(|| node.child_by_field_name("constructor"))
    else {
        return ValueOrigin::Unknown;
    };
    let callee_text = node_text(func, source).trim();

    if func.kind() == "identifier" {
        if let Some(mod_spec) = symbols.imported_symbols.get(callee_text) {
            if symbols.mocked_modules.contains(mod_spec)
                || state.test_mocked_modules.contains(mod_spec)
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
                return if helper_origin == ValueOrigin::LocalPure {
                    eval_arguments_origin(node, source, symbols, state)
                } else {
                    helper_origin
                };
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
            return eval_arguments_origin(node, source, symbols, state);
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
            return eval_arguments_origin(node, source, symbols, state);
        }
        if is_pure_namespace_builtin(obj_text) {
            return eval_arguments_origin(node, source, symbols, state);
        }
        if let Some(root_name) = root_identifier(obj, source)
            && let Some(mod_spec) = symbols.namespace_imports.get(&root_name)
        {
            if symbols.mocked_modules.contains(mod_spec)
                || state.test_mocked_modules.contains(mod_spec)
            {
                return ValueOrigin::MockedProduction;
            }
            if let Some(prop) = func.child_by_field_name("property") {
                let prop_name = node_text(prop, source).trim();
                if let Some(helper_origin) =
                    lookup_ts_helper_export(state.file, mod_spec, prop_name, state.helper_exports)
                {
                    return if helper_origin == ValueOrigin::LocalPure {
                        eval_arguments_origin(node, source, symbols, state)
                    } else {
                        helper_origin
                    };
                }
            }
            return ValueOrigin::ProductionDerived;
        }
        return eval_expr(obj, source, symbols, state);
    }

    ValueOrigin::Unknown
}

fn eval_arguments_origin(
    call_node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> ValueOrigin {
    let Some(args) = call_node.child_by_field_name("arguments") else {
        return ValueOrigin::LocalPure;
    };
    let mut origin = ValueOrigin::LocalPure;
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        origin = origin.join(eval_expr(ch, source, symbols, state));
    }
    origin
}

fn resolve_identifier(
    name: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> ValueOrigin {
    if state.mock_vars.contains(name) || state.tainted_by_callback_or_receiver.contains(name) {
        return ValueOrigin::Unknown;
    }
    if let Some(origin) = state.env.get(name) {
        return *origin;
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

fn contains_production_call(
    node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
) -> bool {
    if node.kind() == "call_expression"
        && eval_call_expr(node, source, symbols, state) == ValueOrigin::ProductionDerived
    {
        return true;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        if contains_production_call(ch, source, symbols, state) {
            return true;
        }
    }
    false
}

fn contains_any_call(node: Node<'_>) -> bool {
    if matches!(node.kind(), "call_expression" | "new_expression") {
        return true;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        if contains_any_call(ch) {
            return true;
        }
    }
    false
}

fn is_pure_builtin_call(name: &str) -> bool {
    matches!(
        name,
        "Number" | "String" | "Boolean" | "BigInt" | "Array" | "parseInt" | "parseFloat"
    )
}

fn is_pure_namespace_builtin(name: &str) -> bool {
    matches!(
        name,
        "Math" | "JSON" | "Object" | "Array" | "Number" | "String"
    )
}

fn is_test_utility_call(name: &str) -> bool {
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

fn unwrap_await_parens<'a>(mut node: Node<'a>) -> Node<'a> {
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

fn root_identifier(mut node: Node<'_>, source: &str) -> Option<String> {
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

fn collect_pattern_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => {
            let name = node_text(node, source).trim();
            if !name.is_empty() && !out.iter().any(|existing| existing == name) {
                out.push(name.to_string());
            }
        }
        "pair_pattern" => {
            if let Some(val) = node.child_by_field_name("value") {
                collect_pattern_identifiers(val, source, out);
            }
        }
        "object_assignment_pattern" | "assignment_pattern" => {
            if let Some(left) = node.child_by_field_name("left") {
                collect_pattern_identifiers(left, source, out);
            }
        }
        _ => {
            let mut w = node.walk();
            for ch in node.named_children(&mut w) {
                collect_pattern_identifiers(ch, source, out);
            }
        }
    }
}

fn collect_identifiers_in_subtree(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if matches!(node.kind(), "identifier" | "shorthand_property_identifier") {
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|existing| existing == name) {
            out.push(name.to_string());
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_identifiers_in_subtree(ch, source, out);
    }
}

fn contains_identifier_token(haystack: &str, ident: &str) -> bool {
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

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn is_already_tautological_for_cp004(expr: &str) -> bool {
    let compact: String = expr.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(after) = compact.strip_prefix("expect(")
        && let Some((actual, rest)) = after.split_once(").")
    {
        for matcher in ["toBe(", "toEqual(", "toStrictEqual("] {
            if let Some(m_rest) = rest.strip_prefix(matcher)
                && let Some(expected) = m_rest.strip_suffix(')')
            {
                return actual == expected || (actual == "true" && expected == "true");
            }
        }
    }
    compact.contains("assert(true")
}

// ============================================================================
// Rust Intraprocedural Assertion Data-Flow Analysis (CP009, CP012)
// ============================================================================

/// Runs conservative intraprocedural data-flow analysis on Rust `#[test]` functions.
pub fn analyze_rust_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let has_prod_context = has_rust_prod_context(root, source);
    visit_rust_tests(root, source, file, has_prod_context, out);
}

fn has_rust_prod_context(root: Node<'_>, source: &str) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "use_declaration" => return true,
            "mod_item" => {
                let mut w = node.walk();
                let is_cfg_test = rust_preceding_attrs(node, source)
                    .iter()
                    .any(|a| a.contains("cfg") && a.contains("test"));
                if !is_cfg_test {
                    for ch in node.children(&mut w) {
                        stack.push(ch);
                    }
                }
                continue;
            }
            "function_item" => {
                let is_test = rust_preceding_attrs(node, source).iter().any(|a| {
                    let inner = a.trim_start_matches("#[").trim_end_matches(']').trim();
                    inner == "test" || inner.ends_with("::test")
                });
                if !is_test {
                    return true;
                }
            }
            _ => {}
        }
        let mut w = node.walk();
        for ch in node.children(&mut w) {
            stack.push(ch);
        }
    }
    false
}

fn rust_preceding_attrs(node: Node<'_>, source: &str) -> Vec<String> {
    let mut attrs = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(sib) = cur {
        match sib.kind() {
            "attribute_item" => attrs.push(node_text(sib, source).trim().to_string()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        cur = sib.prev_sibling();
    }
    attrs
}

fn visit_rust_tests(
    node: Node<'_>,
    source: &str,
    file: &str,
    has_prod_context: bool,
    out: &mut FileAnalysis,
) {
    if node.kind() == "function_item" {
        let attrs = rust_preceding_attrs(node, source);
        let is_test = attrs.iter().any(|a| {
            let inner = a.trim_start_matches("#[").trim_end_matches(']').trim();
            inner == "test" || inner.ends_with("::test")
        });
        let is_ignored = attrs.iter().any(|a| a.contains("ignore"));
        let should_panic = attrs.iter().any(|a| a.contains("should_panic"));
        if is_test
            && !is_ignored
            && !should_panic
            && let Some(body) = node.child_by_field_name("body")
        {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim().to_string())
                .unwrap_or_else(|| "<unnamed>".to_string());
            analyze_rust_test_body(body, source, file, &fn_name, has_prod_context, out);
        }
        return;
    }

    let mut w = node.walk();
    for ch in node.children(&mut w) {
        visit_rust_tests(ch, source, file, has_prod_context, out);
    }
}

struct RustTestState<'a> {
    env: BTreeMap<String, ValueOrigin>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
}

fn analyze_rust_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    has_prod_context: bool,
    out: &mut FileAnalysis,
) {
    let mut state = RustTestState {
        env: BTreeMap::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
    };

    analyze_rust_block(body, source, &mut state);

    let mut has_non_pure_assertion = false;
    let mut emitted_disconnected = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if !has_prod_context || is_tautological_rust_text(rec.text) {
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
                        "Assertion `{}` in Rust test `{fn_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::ProductionDerived
            | ValueOrigin::MockedProduction
            | ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    if !state.ignored_calls.is_empty() && !has_non_pure_assertion {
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
                    "Rust test `{fn_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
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

fn analyze_rust_block<'a>(block: Node<'a>, source: &'a str, state: &mut RustTestState<'a>) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        match stmt.kind() {
            "let_declaration" => {
                let Some(pat) = stmt.child_by_field_name("pattern") else {
                    continue;
                };
                let pat_text = node_text(pat, source).trim();
                let val_node = stmt.child_by_field_name("value");
                if pat_text == "_"
                    && let Some(val) = val_node
                    && let Some(sym) = rust_ignored_call_symbol(val, source)
                {
                    let mut captures = Vec::new();
                    collect_rust_identifiers(val, source, &mut captures);
                    taint_rust_mutated_vars(val, source, state);
                    state.ignored_calls.push((stmt, sym, captures));
                    continue;
                }
                let origin = val_node
                    .map(|v| eval_rust_expr(v, source, state))
                    .unwrap_or(ValueOrigin::LocalPure);
                let mut bound = Vec::new();
                collect_rust_identifiers(pat, source, &mut bound);
                for id in bound {
                    if id != "_" {
                        state.env.insert(id, origin);
                    }
                }
                if let Some(val) = val_node {
                    taint_rust_mutated_vars(val, source, state);
                }
            }
            "expression_statement" => {
                let mut ew = stmt.walk();
                if let Some(expr) = stmt.named_children(&mut ew).next() {
                    handle_rust_expr_stmt(stmt, expr, source, state);
                }
            }
            "macro_invocation" => {
                collect_rust_assert_macro(stmt, source, state);
            }
            _ => {}
        }
    }
}

fn handle_rust_expr_stmt<'a>(
    stmt: Node<'a>,
    expr: Node<'a>,
    source: &'a str,
    state: &mut RustTestState<'a>,
) {
    if expr.kind() == "macro_invocation" {
        collect_rust_assert_macro(expr, source, state);
        return;
    }
    if expr.kind() == "assignment_expression"
        && let (Some(left), Some(right)) = (
            expr.child_by_field_name("left"),
            expr.child_by_field_name("right"),
        )
    {
        let origin = eval_rust_expr(right, source, state);
        let mut ids = Vec::new();
        collect_rust_identifiers(left, source, &mut ids);
        for id in ids {
            state.env.insert(id, origin);
        }
        return;
    }
    taint_rust_mutated_vars(expr, source, state);
    if let Some(sym) = rust_ignored_call_symbol(expr, source) {
        let mut captures = Vec::new();
        collect_rust_identifiers(expr, source, &mut captures);
        state.ignored_calls.push((stmt, sym, captures));
    }
}

fn collect_rust_assert_macro<'a>(node: Node<'a>, source: &'a str, state: &mut RustTestState<'a>) {
    let Some(macro_node) = node.child_by_field_name("macro") else {
        return;
    };
    let name = node_text(macro_node, source).trim();
    if !matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
    ) {
        return;
    }
    let text = node_text(node, source);
    let mut ids = Vec::new();
    collect_rust_identifiers(node, source, &mut ids);
    for id in ids {
        state.asserted_identifiers.insert(id);
    }

    let origin = eval_rust_macro_assert_origin(name, node, source, state);
    state
        .assertions
        .push(AssertionRecord { node, origin, text });
}

fn eval_rust_macro_assert_origin(
    macro_name: &str,
    node: Node<'_>,
    source: &str,
    state: &RustTestState<'_>,
) -> ValueOrigin {
    let mut w = node.walk();
    let Some(tt) = node.children(&mut w).find(|c| c.kind() == "token_tree") else {
        return ValueOrigin::Unknown;
    };
    let mut inner_origin = ValueOrigin::LocalPure;
    let mut saw_any = false;
    let mut parser = tree_sitter::Parser::new();
    let _ = parser.set_language(&tree_sitter_rust::LANGUAGE.into());

    let raw = node_text(tt, source).trim();
    let unwrapped = raw
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .or_else(|| raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .unwrap_or(raw);
    let parts = split_rust_args_top_level(unwrapped);
    let check_count = if macro_name.ends_with("_eq") || macro_name.ends_with("_ne") {
        parts.len().min(2)
    } else {
        parts.len().min(1)
    };

    for part in &parts[..check_count] {
        saw_any = true;
        let snippet = format!("fn __probe() {{ let _ = {part}; }}");
        if let Some(tree) = parser.parse(&snippet, None) {
            let probe_root = tree.root_node();
            if let Some(val_node) = find_first_kind(probe_root, "let_declaration")
                .and_then(|ld| ld.child_by_field_name("value"))
            {
                let o = eval_rust_expr(val_node, &snippet, state);
                inner_origin = inner_origin.join(o);
            } else {
                inner_origin = inner_origin.join(ValueOrigin::Unknown);
            }
        } else {
            inner_origin = ValueOrigin::Unknown;
        }
    }

    if saw_any {
        inner_origin
    } else {
        ValueOrigin::Unknown
    }
}

fn find_first_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    if node.kind() == kind {
        return Some(node);
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        if let Some(found) = find_first_kind(ch, kind) {
            return Some(found);
        }
    }
    None
}

fn eval_rust_expr(node: Node<'_>, source: &str, state: &RustTestState<'_>) -> ValueOrigin {
    match node.kind() {
        "integer_literal" | "float_literal" | "string_literal" | "raw_string_literal"
        | "char_literal" | "boolean_literal" => ValueOrigin::LocalPure,
        "identifier" => {
            let name = node_text(node, source).trim();
            state.env.get(name).copied().unwrap_or(ValueOrigin::Unknown)
        }
        "parenthesized_expression"
        | "unary_expression"
        | "binary_expression"
        | "tuple_expression"
        | "array_expression"
        | "type_cast_expression" => {
            let mut out = ValueOrigin::LocalPure;
            let mut w = node.walk();
            for ch in node.named_children(&mut w) {
                out = out.join(eval_rust_expr(ch, source, state));
            }
            out
        }
        "reference_expression" => {
            if node_text(node, source).trim_start().starts_with("&mut") {
                return ValueOrigin::Unknown;
            }
            let mut w = node.walk();
            if let Some(inner) = node.named_children(&mut w).next() {
                eval_rust_expr(inner, source, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "field_expression" | "index_expression" => {
            if let Some(val) = node.child_by_field_name("value") {
                eval_rust_expr(val, source, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function") {
                let fn_txt = node_text(func, source).trim();
                if fn_txt == "String::from"
                    && let Some(args) = node.child_by_field_name("arguments")
                {
                    let mut out = ValueOrigin::LocalPure;
                    let mut w = args.walk();
                    for arg in args.named_children(&mut w) {
                        out = out.join(eval_rust_expr(arg, source, state));
                    }
                    return out;
                }
                if func.kind() == "field_expression"
                    && let Some(field) = func.child_by_field_name("field")
                    && matches!(
                        node_text(field, source).trim(),
                        "to_string" | "to_owned" | "len" | "is_empty"
                    )
                    && let Some(recv) = func.child_by_field_name("value")
                    && eval_rust_expr(recv, source, state) == ValueOrigin::LocalPure
                {
                    return ValueOrigin::LocalPure;
                }
            }
            ValueOrigin::ProductionDerived
        }
        "await_expression" | "try_expression" => ValueOrigin::ProductionDerived,
        _ => ValueOrigin::Unknown,
    }
}

fn rust_ignored_call_symbol(expr: Node<'_>, source: &str) -> Option<String> {
    let mut cur = expr;
    while matches!(
        cur.kind(),
        "parenthesized_expression" | "await_expression" | "try_expression"
    ) {
        let mut w = cur.walk();
        cur = cur.named_children(&mut w).next()?;
    }
    if cur.kind() != "call_expression" {
        return None;
    }
    let func = cur.child_by_field_name("function")?;
    let fn_txt = node_text(func, source).trim();
    if fn_txt.starts_with("std::")
        || fn_txt.starts_with("fs::")
        || fn_txt.starts_with("thread::")
        || matches!(fn_txt, "drop" | "Some" | "Ok" | "Err")
    {
        return None;
    }
    if func.kind() == "field_expression"
        && let Some(field) = func.child_by_field_name("field")
    {
        let method = node_text(field, source).trim();
        if matches!(
            method,
            "push"
                | "push_str"
                | "insert"
                | "remove"
                | "clear"
                | "extend"
                | "write"
                | "write_all"
                | "flush"
                | "join"
                | "unwrap"
                | "expect"
        ) {
            return None;
        }
    }
    Some(fn_txt.to_string())
}

fn taint_rust_mutated_vars(node: Node<'_>, source: &str, state: &mut RustTestState<'_>) {
    if node.kind() == "reference_expression"
        && node_text(node, source).trim_start().starts_with("&mut")
    {
        let mut ids = Vec::new();
        collect_rust_identifiers(node, source, &mut ids);
        for id in ids {
            state.env.insert(id, ValueOrigin::Unknown);
        }
    }
    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
        && func.kind() == "field_expression"
        && let Some(recv) = func.child_by_field_name("value")
        && recv.kind() == "identifier"
    {
        let recv_name = node_text(recv, source).trim().to_string();
        state.env.insert(recv_name, ValueOrigin::Unknown);
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        taint_rust_mutated_vars(ch, source, state);
    }
}

fn collect_rust_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_rust_identifiers(ch, source, out);
    }
}

fn split_rust_args_top_level(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev_escape = false;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if in_str {
            if prev_escape {
                prev_escape = false;
            } else if ch == '\\' {
                prev_escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(s[start..].trim());
    }
    out
}

fn is_tautological_rust_text(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == "assert!(true)" || compact == "debug_assert!(true)" {
        return true;
    }
    for prefix in ["assert_eq!(", "debug_assert_eq!("] {
        if let Some(rest) = compact.strip_prefix(prefix)
            && let Some(inner) = rest.strip_suffix(')')
            && let Some((lhs, rhs)) = inner.split_once(',')
        {
            return lhs == rhs;
        }
    }
    false
}

// ============================================================================
// Python Intraprocedural Assertion Data-Flow Analysis (CP009, CP012, CP013)
// ============================================================================

/// Runs conservative intraprocedural data-flow analysis on Python test files.
pub fn analyze_python_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let imports = collect_python_imports(root, source);
    visit_python_tests(root, source, file, &imports, out);
}

#[derive(Debug, Default)]
struct PyImportTable {
    symbols: BTreeMap<String, String>,
    modules: BTreeSet<String>,
}

fn is_python_stdlib_or_test_mod(mod_name: &str) -> bool {
    let top = mod_name
        .trim_start_matches('.')
        .split('.')
        .next()
        .unwrap_or("");
    matches!(
        top,
        "pytest"
            | "unittest"
            | "mock"
            | "typing"
            | "dataclasses"
            | "os"
            | "sys"
            | "json"
            | "re"
            | "math"
            | "time"
            | "datetime"
            | "pathlib"
            | "collections"
            | "itertools"
            | "functools"
            | "tempfile"
            | "io"
            | "sqlite3"
    )
}

fn collect_python_imports(root: Node<'_>, source: &str) -> PyImportTable {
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

fn visit_python_tests(
    node: Node<'_>,
    source: &str,
    file: &str,
    imports: &PyImportTable,
    out: &mut FileAnalysis,
) {
    if node.kind() == "function_definition" {
        let fn_name = node
            .child_by_field_name("name")
            .map(|n| node_text(n, source).trim().to_string())
            .unwrap_or_default();
        if fn_name.starts_with("test_")
            && let Some(body) = node.child_by_field_name("body")
        {
            let mut decorators = Vec::new();
            if let Some(parent) = node.parent()
                && parent.kind() == "decorated_definition"
            {
                let mut dw = parent.walk();
                for ch in parent.children(&mut dw) {
                    if ch.kind() == "decorator" {
                        decorators.push(node_text(ch, source).trim().to_string());
                    }
                }
            }
            let is_skipped = decorators
                .iter()
                .any(|d| d.contains("pytest.mark.skip") || d.contains("unittest.skip"));
            if !is_skipped {
                analyze_python_test_body(body, source, file, &fn_name, &decorators, imports, out);
            }
            return;
        }
    }

    let mut w = node.walk();
    for ch in node.children(&mut w) {
        visit_python_tests(ch, source, file, imports, out);
    }
}

struct PyTestState<'a> {
    env: BTreeMap<String, ValueOrigin>,
    patched_symbols: BTreeSet<String>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
}

fn analyze_python_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    decorators: &[String],
    imports: &PyImportTable,
    out: &mut FileAnalysis,
) {
    let mut patched_symbols = BTreeSet::new();
    for dec in decorators {
        extract_python_patched_targets(dec, &mut patched_symbols);
    }
    extract_python_monkeypatch_targets(node_text(body, source), &mut patched_symbols);

    let mut state = PyTestState {
        env: BTreeMap::new(),
        patched_symbols,
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
    };

    if let Some(params) = body
        .parent()
        .and_then(|fn_n| fn_n.child_by_field_name("parameters"))
    {
        let mut pw = params.walk();
        for p in params.named_children(&mut pw) {
            if p.kind() == "identifier" {
                let p_name = node_text(p, source).trim().to_string();
                let origin = if p_name.starts_with("mock_")
                    || (!state.patched_symbols.is_empty()
                        && decorators.iter().any(|d| d.contains("patch")))
                {
                    ValueOrigin::MockedProduction
                } else {
                    ValueOrigin::Unknown
                };
                state.env.insert(p_name, origin);
            }
        }
    }

    analyze_python_block(body, source, imports, &mut state);

    let mut has_non_pure_assertion = false;
    let mut has_real_prod_assertion = false;
    let mut emitted_disconnected = false;
    let mut mocked_assertions = Vec::new();

    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                let expr = rec
                    .text
                    .strip_prefix("assert")
                    .unwrap_or(rec.text)
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim();
                let is_taut = expr == "True"
                    || expr
                        .split_once("==")
                        .is_some_and(|(l, r)| !l.trim().is_empty() && l.trim() == r.trim());
                if is_taut {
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
                has_real_prod_assertion = true;
            }
            ValueOrigin::MockedProduction => {
                has_non_pure_assertion = true;
                mocked_assertions.push(rec);
            }
            ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    if !has_real_prod_assertion
        && !state.patched_symbols.is_empty()
        && let Some(first_mock) = mocked_assertions.first()
    {
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first_mock.node,
            fn_name,
            format!(
                "Python test `{fn_name}` patches the target behavior and asserts only patched/mocked results without unmocked production evidence"
            ),
            source,
        );
        finding.confidence = Confidence::High;
        out.findings.push(finding);
    }

    if !state.ignored_calls.is_empty() && !has_non_pure_assertion {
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

fn analyze_python_block<'a>(
    block: Node<'a>,
    source: &'a str,
    imports: &PyImportTable,
    state: &mut PyTestState<'a>,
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
                            let mut ids = Vec::new();
                            collect_py_identifiers(left, source, &mut ids);
                            for id in ids {
                                state.env.insert(id, origin);
                            }
                        }
                    } else if expr.kind() == "call" {
                        let txt = node_text(expr, source).trim();
                        if txt.starts_with("self.assert") {
                            let mut ids = Vec::new();
                            collect_py_identifiers(expr, source, &mut ids);
                            for id in ids {
                                state.asserted_identifiers.insert(id);
                            }
                            let origin = eval_py_call_args_origin(expr, source, imports, state);
                            state.assertions.push(AssertionRecord {
                                node: stmt,
                                origin,
                                text: txt,
                            });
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
                let mut aw = stmt.walk();
                let mut combined = ValueOrigin::LocalPure;
                let mut count = 0usize;
                for ch in stmt.named_children(&mut aw) {
                    let o = eval_py_expr(ch, source, imports, state);
                    combined = if count == 0 { o } else { combined.join(o) };
                    count += 1;
                    if count == 1 {
                        break;
                    }
                }
                if count == 0 {
                    combined = ValueOrigin::Unknown;
                }
                state.assertions.push(AssertionRecord {
                    node: stmt,
                    origin: combined,
                    text,
                });
            }
            "with_statement" => {
                let txt = node_text(stmt, source);
                if txt.contains("pytest.raises") || txt.contains("assertRaises") {
                    state.assertions.push(AssertionRecord {
                        node: stmt,
                        origin: ValueOrigin::ProductionDerived,
                        text: txt,
                    });
                } else {
                    extract_python_patched_targets(txt, &mut state.patched_symbols);
                    if let Some(body) = stmt.child_by_field_name("body") {
                        analyze_python_block(body, source, imports, state);
                    }
                }
            }
            _ => {}
        }
    }
}

fn eval_py_expr(
    node: Node<'_>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'_>,
) -> ValueOrigin {
    match node.kind() {
        "integer" | "float" | "string" | "true" | "false" | "none" => ValueOrigin::LocalPure,
        "identifier" => {
            let name = node_text(node, source).trim();
            if state.patched_symbols.contains(name) {
                return ValueOrigin::MockedProduction;
            }
            if let Some(o) = state.env.get(name) {
                return *o;
            }
            if imports.symbols.contains_key(name) || imports.modules.contains(name) {
                return ValueOrigin::ProductionDerived;
            }
            ValueOrigin::Unknown
        }
        "binary_operator"
        | "unary_operator"
        | "boolean_operator"
        | "comparison_operator"
        | "parenthesized_expression"
        | "list"
        | "tuple"
        | "dictionary"
        | "set"
        | "pair" => {
            let mut out = ValueOrigin::LocalPure;
            let mut w = node.walk();
            for ch in node.named_children(&mut w) {
                out = out.join(eval_py_expr(ch, source, imports, state));
            }
            out
        }
        "attribute" | "subscript" => {
            if let Some(obj) = node
                .child_by_field_name("object")
                .or_else(|| node.child_by_field_name("value"))
            {
                eval_py_expr(obj, source, imports, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "call" => {
            let Some(func) = node.child_by_field_name("function") else {
                return ValueOrigin::Unknown;
            };
            let fn_txt = node_text(func, source).trim();
            let leaf = fn_txt.rsplit('.').next().unwrap_or(fn_txt);
            if matches!(
                fn_txt,
                "len" | "str" | "int" | "float" | "bool" | "list" | "dict"
            ) {
                return eval_py_call_args_origin(node, source, imports, state);
            }
            if state.patched_symbols.contains(leaf)
                || state.patched_symbols.contains(fn_txt)
                || state.env.get(fn_txt) == Some(&ValueOrigin::MockedProduction)
            {
                return ValueOrigin::MockedProduction;
            }
            if imports.symbols.contains_key(fn_txt)
                || fn_txt
                    .split('.')
                    .next()
                    .is_some_and(|root_mod| imports.modules.contains(root_mod))
            {
                return ValueOrigin::ProductionDerived;
            }
            ValueOrigin::Unknown
        }
        _ => ValueOrigin::Unknown,
    }
}

fn eval_py_call_args_origin(
    call_node: Node<'_>,
    source: &str,
    imports: &PyImportTable,
    state: &PyTestState<'_>,
) -> ValueOrigin {
    let Some(args) = call_node.child_by_field_name("arguments") else {
        return ValueOrigin::Unknown;
    };
    let mut out = ValueOrigin::LocalPure;
    let mut saw = false;
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        saw = true;
        out = out.join(eval_py_expr(ch, source, imports, state));
    }
    if saw { out } else { ValueOrigin::Unknown }
}

fn py_ignored_prod_call(node: Node<'_>, source: &str, imports: &PyImportTable) -> Option<String> {
    let func = node.child_by_field_name("function")?;
    let fn_txt = node_text(func, source).trim();
    if matches!(fn_txt, "print" | "setattr") || fn_txt.starts_with("monkeypatch.") {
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

fn extract_python_patched_targets(text: &str, out: &mut BTreeSet<String>) {
    for pat in ["patch(\"", "patch('"] {
        let mut idx = 0;
        while let Some(rel) = text[idx..].find(pat) {
            let start = idx + rel + pat.len();
            let quote = pat.chars().last().unwrap_or('"');
            if let Some(end) = text[start..].find(quote) {
                let target = &text[start..start + end];
                if let Some(leaf) = target.rsplit('.').next()
                    && !leaf.is_empty()
                {
                    out.insert(leaf.to_string());
                }
                idx = start + end + 1;
            } else {
                break;
            }
        }
    }
}

fn extract_python_monkeypatch_targets(text: &str, out: &mut BTreeSet<String>) {
    let mut idx = 0;
    while let Some(rel) = text[idx..].find("monkeypatch.setattr(") {
        let start = idx + rel + "monkeypatch.setattr(".len();
        let rest = &text[start..];
        if let Some(end) = rest.find(')') {
            let args = &rest[..end];
            for token in args.split(',').take(2) {
                let cleaned = token.trim().trim_matches(|c| c == '"' || c == '\'');
                if let Some(leaf) = cleaned.rsplit('.').next()
                    && !leaf.is_empty()
                {
                    out.insert(leaf.to_string());
                }
            }
            idx = start + end;
        } else {
            break;
        }
    }
}

fn collect_py_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_py_identifiers(ch, source, out);
    }
}

fn is_ts_test_helper_path(rel_path: &str) -> bool {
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

fn normalize_posix_join(base_dir: &str, rel_spec: &str) -> Option<String> {
    if !rel_spec.starts_with("./") && !rel_spec.starts_with("../") {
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

fn resolve_ts_specifier_candidates(from_file: &str, specifier: &str) -> Vec<String> {
    let dir = Path::new(from_file)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let Some(joined) = normalize_posix_join(&dir, specifier) else {
        return Vec::new();
    };
    let mut out = vec![joined.clone()];
    for ext in [".ts", ".tsx", ".js", ".mjs", ".cjs"] {
        out.push(format!("{joined}{ext}"));
        out.push(format!("{joined}/index{ext}"));
    }
    out
}

fn lookup_ts_helper_export(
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
            let mut parser = Parser::new();
            if parser.set_language(&file.language.ts_language()).is_err() {
                continue;
            }
            let Some(tree) = parser.parse(&file.source, None) else {
                continue;
            };
            let root = tree.root_node();
            let symbols = collect_file_symbols(root, &file.source);
            collect_exported_helper_origins(
                root,
                &file.source,
                &file.rel_path,
                &symbols,
                &prev,
                &mut exports,
            );
        }
    }
    exports
}

fn collect_exported_helper_origins(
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

fn classify_ts_exported_helper_fn(
    body: Node<'_>,
    source: &str,
    rel_path: &str,
    symbols: &FileSymbolTable,
    prev_exports: &BTreeMap<(String, String), ValueOrigin>,
) -> Option<ValueOrigin> {
    let mut state = DataflowState {
        file: rel_path,
        helper_exports: prev_exports,
        env: BTreeMap::new(),
        mock_vars: BTreeSet::new(),
        test_mocked_modules: BTreeSet::new(),
        tainted_by_callback_or_receiver: BTreeSet::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_prod_calls: Vec::new(),
    };

    if body.kind() == "statement_block" {
        analyze_statement_sequence(body, source, symbols, &mut state);
        let mut saw_return = false;
        let mut combined = ValueOrigin::LocalPure;
        collect_return_origins(
            body,
            source,
            symbols,
            &state,
            &mut saw_return,
            &mut combined,
        );
        if contains_production_call(body, source, symbols, &state) {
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

    match eval_expr(body, source, symbols, &state) {
        ValueOrigin::ProductionDerived => Some(ValueOrigin::ProductionDerived),
        ValueOrigin::LocalPure => Some(ValueOrigin::LocalPure),
        _ => None,
    }
}

fn collect_return_origins(
    node: Node<'_>,
    source: &str,
    symbols: &FileSymbolTable,
    state: &DataflowState<'_>,
    saw_return: &mut bool,
    combined: &mut ValueOrigin,
) {
    if node.kind() == "return_statement" {
        let mut w = node.walk();
        for ch in node.named_children(&mut w) {
            let o = eval_expr(ch, source, symbols, state);
            *combined = if !*saw_return { o } else { combined.join(o) };
            *saw_return = true;
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_return_origins(ch, source, symbols, state, saw_return, combined);
    }
}

/// Runs conservative intraprocedural assertion data-flow analysis on Go `_test.go` files.
pub fn analyze_go_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    visit_go_tests(root, source, file, out);
}

fn visit_go_tests(node: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    if matches!(node.kind(), "function_declaration" | "method_declaration") {
        let fn_name = node
            .child_by_field_name("name")
            .map(|n| node_text(n, source).trim())
            .unwrap_or("");
        let is_go_test = (file.ends_with("_test.go") || Language::is_test_file(Path::new(file)))
            && fn_name.starts_with("Test")
            && node
                .child_by_field_name("parameters")
                .is_some_and(|p| node_text(p, source).contains("testing.T"));

        if is_go_test && let Some(body) = node.child_by_field_name("body") {
            analyze_go_test_body(body, source, file, fn_name, out);
            return;
        }
    }

    let mut w = node.walk();
    for ch in node.children(&mut w) {
        visit_go_tests(ch, source, file, out);
    }
}

struct GoTestState<'a> {
    env: BTreeMap<String, ValueOrigin>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
}

fn analyze_go_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    out: &mut FileAnalysis,
) {
    let mut state = GoTestState {
        env: BTreeMap::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
    };
    analyze_go_block(body, source, &mut state);

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if is_tautological_go_text(rec.text) {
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
                        "Go assertion `{}` in `{fn_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::ProductionDerived
            | ValueOrigin::MockedProduction
            | ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    if !state.ignored_calls.is_empty() && !has_non_pure_assertion {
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
                    "Go test `{fn_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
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

fn analyze_go_block<'a>(block: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        analyze_go_stmt(stmt, source, state);
    }
}

fn analyze_go_stmt<'a>(stmt: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) {
    match stmt.kind() {
        "short_var_declaration" | "assignment_statement" => {
            let (Some(left), Some(right)) = (
                stmt.child_by_field_name("left"),
                stmt.child_by_field_name("right"),
            ) else {
                return;
            };
            let mut rhs_exprs = Vec::new();
            let mut rw = right.walk();
            for ch in right.named_children(&mut rw) {
                rhs_exprs.push(ch);
            }
            let mut lhs_names = Vec::new();
            collect_go_lhs_names(left, source, &mut lhs_names);

            if lhs_names.iter().all(|n| n == "_") {
                for rhs in &rhs_exprs {
                    if rhs.kind() == "call_expression"
                        && let Some(sym) = go_ignored_prod_symbol(*rhs, source)
                    {
                        let mut captures = Vec::new();
                        collect_go_identifiers(*rhs, source, &mut captures);
                        state.ignored_calls.push((stmt, sym, captures));
                    }
                }
                return;
            }

            let joined = rhs_exprs
                .iter()
                .map(|r| eval_go_expr(*r, source, state))
                .reduce(ValueOrigin::join)
                .unwrap_or(ValueOrigin::Unknown);

            for (idx, name) in lhs_names.into_iter().enumerate() {
                if name == "_" {
                    continue;
                }
                let origin = rhs_exprs
                    .get(idx)
                    .map(|r| eval_go_expr(*r, source, state))
                    .unwrap_or(joined);
                state.env.insert(name, origin);
            }
        }
        "var_declaration" => {
            let mut w = stmt.walk();
            for ch in stmt.named_children(&mut w) {
                if ch.kind() == "var_spec"
                    && let Some(name_node) = ch.child_by_field_name("name")
                {
                    let origin = ch
                        .child_by_field_name("value")
                        .map(|v| eval_go_expr(v, source, state))
                        .unwrap_or(ValueOrigin::LocalPure);
                    let mut names = Vec::new();
                    collect_go_lhs_names(name_node, source, &mut names);
                    for n in names {
                        state.env.insert(n, origin);
                    }
                }
            }
        }
        "call_expression" => {
            if is_go_assert_call(stmt, source) {
                record_go_call_assertion(stmt, stmt, source, state);
            } else if let Some(sym) = go_ignored_prod_symbol(stmt, source) {
                let mut captures = Vec::new();
                collect_go_identifiers(stmt, source, &mut captures);
                state.ignored_calls.push((stmt, sym, captures));
            }
        }
        "expression_statement" => {
            let mut w = stmt.walk();
            if let Some(expr) = stmt.named_children(&mut w).next()
                && expr.kind() == "call_expression"
            {
                if is_go_assert_call(expr, source) {
                    record_go_call_assertion(expr, stmt, source, state);
                } else if let Some(sym) = go_ignored_prod_symbol(expr, source) {
                    let mut captures = Vec::new();
                    collect_go_identifiers(expr, source, &mut captures);
                    state.ignored_calls.push((stmt, sym, captures));
                }
            }
        }
        "if_statement" => {
            let before = state.env.clone();
            if let Some(init) = stmt.child_by_field_name("initializer") {
                analyze_go_stmt(init, source, state);
            }
            if let Some(cond) = stmt.child_by_field_name("condition")
                && let Some(conseq) = stmt.child_by_field_name("consequence")
            {
                if block_contains_go_t_failure(conseq, source) {
                    let mut ids = Vec::new();
                    collect_go_identifiers(cond, source, &mut ids);
                    for id in ids {
                        state.asserted_identifiers.insert(id);
                    }
                    let origin = eval_go_expr(cond, source, state);
                    state.assertions.push(AssertionRecord {
                        node: stmt,
                        origin,
                        text: node_text(stmt, source).trim(),
                    });
                } else {
                    analyze_go_block(conseq, source, state);
                }
            }
            if let Some(alt) = stmt.child_by_field_name("alternative") {
                analyze_go_stmt(alt, source, state);
            }
            for (k, prev) in before {
                if let Some(cur) = state.env.get_mut(&k)
                    && *cur != prev
                {
                    *cur = prev.join(*cur);
                }
            }
        }
        "statement_list" | "for_statement" | "block" => {
            analyze_go_block(stmt, source, state);
        }
        _ => {}
    }
}

fn block_contains_go_t_failure(node: Node<'_>, source: &str) -> bool {
    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
        && matches!(
            node_text(func, source).trim(),
            "t.Error" | "t.Errorf" | "t.Fatal" | "t.Fatalf" | "t.Fail" | "t.FailNow"
        )
    {
        return true;
    }
    let mut w = node.walk();
    node.children(&mut w)
        .any(|c| block_contains_go_t_failure(c, source))
}

fn is_go_assert_call(call: Node<'_>, source: &str) -> bool {
    let Some(func) = call.child_by_field_name("function") else {
        return false;
    };
    let fn_txt = node_text(func, source).trim();
    fn_txt.starts_with("assert.") || fn_txt.starts_with("require.")
}

fn record_go_call_assertion<'a>(
    call: Node<'a>,
    stmt: Node<'a>,
    source: &'a str,
    state: &mut GoTestState<'a>,
) {
    let mut ids = Vec::new();
    collect_go_identifiers(call, source, &mut ids);
    for id in ids {
        state.asserted_identifiers.insert(id);
    }
    let Some(args) = call.child_by_field_name("arguments") else {
        return;
    };
    let mut aw = args.walk();
    let named: Vec<Node<'_>> = args.named_children(&mut aw).collect();
    // Skip leading `t` parameter in `assert.Equal(t, actual, expected)` / `require.True(t, cond)`.
    let value_args = if named
        .first()
        .is_some_and(|n| node_text(*n, source).trim() == "t")
    {
        &named[1..]
    } else {
        &named[..]
    };
    let mut combined = ValueOrigin::LocalPure;
    if value_args.is_empty() {
        combined = ValueOrigin::Unknown;
    } else {
        for (i, arg) in value_args.iter().enumerate() {
            let o = eval_go_expr(*arg, source, state);
            combined = if i == 0 { o } else { combined.join(o) };
        }
    }
    state.assertions.push(AssertionRecord {
        node: stmt,
        origin: combined,
        text: node_text(call, source).trim(),
    });
}

fn is_tautological_go_text(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if (compact.starts_with("assert.True(") || compact.starts_with("require.True("))
        && compact.ends_with(",true)")
    {
        return true;
    }
    if (compact.starts_with("assert.Equal(") || compact.starts_with("require.Equal("))
        && let Some(start) = compact.find('(')
        && let Some(end) = compact.rfind(')')
    {
        let args: Vec<&str> = compact[start + 1..end].split(',').collect();
        if args.len() >= 3 && !args[1].is_empty() && args[1] == args[2] {
            return true;
        }
    }
    false
}

fn eval_go_expr(node: Node<'_>, source: &str, state: &GoTestState<'_>) -> ValueOrigin {
    match node.kind() {
        "int_literal"
        | "float_literal"
        | "imaginary_literal"
        | "rune_literal"
        | "interpreted_string_literal"
        | "raw_string_literal"
        | "true"
        | "false"
        | "nil" => ValueOrigin::LocalPure,
        "binary_expression"
        | "unary_expression"
        | "parenthesized_expression"
        | "type_conversion_expression"
        | "composite_literal"
        | "literal_value"
        | "literal_element"
        | "keyed_element"
        | "slice_expression" => {
            let mut out = ValueOrigin::LocalPure;
            let mut w = node.walk();
            for ch in node.named_children(&mut w) {
                if matches!(
                    ch.kind(),
                    "type_identifier" | "slice_type" | "map_type" | "struct_type"
                ) {
                    continue;
                }
                out = out.join(eval_go_expr(ch, source, state));
            }
            out
        }
        "identifier" => {
            let name = node_text(node, source).trim();
            state.env.get(name).copied().unwrap_or(ValueOrigin::Unknown)
        }
        "selector_expression" | "index_expression" => {
            if let Some(op) = node
                .child_by_field_name("operand")
                .or_else(|| node.child_by_field_name("expression"))
            {
                eval_go_expr(op, source, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "call_expression" => {
            let Some(func) = node.child_by_field_name("function") else {
                return ValueOrigin::Unknown;
            };
            let fn_txt = node_text(func, source).trim();
            if matches!(
                fn_txt,
                "len"
                    | "cap"
                    | "make"
                    | "new"
                    | "append"
                    | "copy"
                    | "delete"
                    | "min"
                    | "max"
                    | "clear"
                    | "int"
                    | "int64"
                    | "int32"
                    | "uint"
                    | "uint64"
                    | "float64"
                    | "string"
                    | "bool"
                    | "byte"
                    | "rune"
            ) {
                return eval_go_args(node, source, state);
            }
            if let Some((pkg, _)) = fn_txt.split_once('.') {
                if pkg == "t" || pkg == "assert" || pkg == "require" {
                    return ValueOrigin::Unknown;
                }
                if matches!(
                    pkg,
                    "fmt"
                        | "strings"
                        | "strconv"
                        | "math"
                        | "bytes"
                        | "errors"
                        | "sort"
                        | "slices"
                        | "maps"
                ) {
                    return eval_go_args(node, source, state);
                }
            }
            ValueOrigin::ProductionDerived
        }
        _ => ValueOrigin::Unknown,
    }
}

fn eval_go_args(call: Node<'_>, source: &str, state: &GoTestState<'_>) -> ValueOrigin {
    let Some(args) = call.child_by_field_name("arguments") else {
        return ValueOrigin::LocalPure;
    };
    let mut out = ValueOrigin::LocalPure;
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        out = out.join(eval_go_expr(ch, source, state));
    }
    out
}

fn go_ignored_prod_symbol(call: Node<'_>, source: &str) -> Option<String> {
    let func = call.child_by_field_name("function")?;
    let fn_txt = node_text(func, source).trim();
    if let Some((pkg, method)) = fn_txt.split_once('.') {
        if matches!(pkg, "t" | "fmt" | "log" | "assert" | "require" | "testing") {
            return None;
        }
        let lower_m = method.to_ascii_lowercase();
        if lower_m.starts_with("set")
            || lower_m.starts_with("add")
            || lower_m.starts_with("push")
            || lower_m.starts_with("register")
            || lower_m.starts_with("close")
            || lower_m.starts_with("reset")
            || lower_m.starts_with("cleanup")
        {
            return None;
        }
        return Some(fn_txt.to_string());
    }
    if matches!(
        fn_txt,
        "len"
            | "make"
            | "new"
            | "append"
            | "copy"
            | "delete"
            | "close"
            | "panic"
            | "recover"
            | "print"
            | "println"
    ) {
        return None;
    }
    Some(fn_txt.to_string())
}

fn collect_go_lhs_names(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        out.push(node_text(node, source).trim().to_string());
        return;
    }
    let mut w = node.walk();
    for ch in node.named_children(&mut w) {
        collect_go_lhs_names(ch, source, out);
    }
}

fn collect_go_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_go_identifiers(ch, source, out);
    }
}

/// Runs conservative intraprocedural assertion data-flow analysis on Java `@Test` methods.
pub fn analyze_java_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    visit_java_tests(root, source, file, false, out);
}

fn visit_java_tests(
    node: Node<'_>,
    source: &str,
    file: &str,
    in_interface: bool,
    out: &mut FileAnalysis,
) {
    if node.kind() == "interface_declaration" {
        let mut w = node.walk();
        for ch in node.children(&mut w) {
            visit_java_tests(ch, source, file, true, out);
        }
        return;
    }
    if !in_interface && node.kind() == "method_declaration" {
        let anns = collect_java_method_annotations(node, source);
        let is_test = anns.iter().any(|a| a.starts_with("@Test"));
        let is_skipped = anns
            .iter()
            .any(|a| a.starts_with("@Disabled") || a.starts_with("@Ignore"));
        if is_test && !is_skipped {
            let method_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim())
                .unwrap_or("<anonymous>");
            if let Some(body) = node.child_by_field_name("body") {
                analyze_java_test_body(body, source, file, method_name, out);
            }
            return;
        }
    }

    let mut w = node.walk();
    for ch in node.children(&mut w) {
        visit_java_tests(ch, source, file, in_interface, out);
    }
}

fn collect_java_method_annotations(method: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = method.walk();
    for ch in method.children(&mut w) {
        if ch.kind() == "modifiers" {
            let mut mw = ch.walk();
            for m in ch.children(&mut mw) {
                if m.kind() == "marker_annotation" || m.kind() == "annotation" {
                    out.push(node_text(m, source).trim().to_string());
                }
            }
        }
    }
    out
}

struct JavaTestState<'a> {
    env: BTreeMap<String, ValueOrigin>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
}

fn analyze_java_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    method_name: &str,
    out: &mut FileAnalysis,
) {
    let mut state = JavaTestState {
        env: BTreeMap::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
    };
    analyze_java_block(body, source, &mut state);

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if is_tautological_java_text(rec.text) {
                    continue;
                }
                emitted_disconnected = true;
                let mut finding = make_finding(
                    FindingKind::DisconnectedAssertion,
                    Severity::High,
                    file,
                    rec.node,
                    method_name,
                    format!(
                        "Java assertion `{}` in `{method_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::ProductionDerived
            | ValueOrigin::MockedProduction
            | ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    if !state.ignored_calls.is_empty() && !has_non_pure_assertion {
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
                    "Java test `{method_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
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

fn analyze_java_block<'a>(block: Node<'a>, source: &'a str, state: &mut JavaTestState<'a>) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        analyze_java_stmt(stmt, source, state);
    }
}

fn analyze_java_stmt<'a>(stmt: Node<'a>, source: &'a str, state: &mut JavaTestState<'a>) {
    match stmt.kind() {
        "local_variable_declaration" => {
            let mut w = stmt.walk();
            for ch in stmt.named_children(&mut w) {
                if ch.kind() == "variable_declarator"
                    && let Some(name_node) = ch.child_by_field_name("name")
                {
                    let name = node_text(name_node, source).trim().to_string();
                    let origin = ch
                        .child_by_field_name("value")
                        .map(|v| eval_java_expr(v, source, state))
                        .unwrap_or(ValueOrigin::LocalPure);
                    state.env.insert(name, origin);
                }
            }
        }
        "expression_statement" => {
            let mut w = stmt.walk();
            if let Some(expr) = stmt.named_children(&mut w).next() {
                match expr.kind() {
                    "assignment_expression" => {
                        if let (Some(left), Some(right)) = (
                            expr.child_by_field_name("left"),
                            expr.child_by_field_name("right"),
                        ) {
                            let origin = eval_java_expr(right, source, state);
                            let name = node_text(left, source).trim().to_string();
                            state.env.insert(name, origin);
                        }
                    }
                    "method_invocation" => {
                        if let Some(name_node) = expr.child_by_field_name("name") {
                            let call_name = node_text(name_node, source).trim();
                            if is_java_assertion_name(call_name) {
                                let mut ids = Vec::new();
                                collect_java_identifiers(expr, source, &mut ids);
                                for id in ids {
                                    state.asserted_identifiers.insert(id);
                                }
                                let origin = eval_java_args(expr, source, state);
                                state.assertions.push(AssertionRecord {
                                    node: stmt,
                                    origin,
                                    text: node_text(expr, source).trim(),
                                });
                            } else if let Some(sym) = java_ignored_prod_call(expr, source) {
                                let mut captures = Vec::new();
                                collect_java_identifiers(expr, source, &mut captures);
                                state.ignored_calls.push((stmt, sym, captures));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        "if_statement"
        | "for_statement"
        | "enhanced_for_statement"
        | "while_statement"
        | "try_statement"
        | "block" => {
            let before = state.env.clone();
            let mut w = stmt.walk();
            for ch in stmt.named_children(&mut w) {
                if ch.kind() == "block" {
                    analyze_java_block(ch, source, state);
                } else {
                    analyze_java_stmt(ch, source, state);
                }
            }
            for (k, prev) in before {
                if let Some(cur) = state.env.get_mut(&k)
                    && *cur != prev
                {
                    *cur = prev.join(*cur);
                }
            }
        }
        _ => {}
    }
}

fn is_java_assertion_name(name: &str) -> bool {
    matches!(
        name,
        "assertEquals"
            | "assertNotEquals"
            | "assertTrue"
            | "assertFalse"
            | "assertNotNull"
            | "assertNull"
            | "assertSame"
            | "assertNotSame"
            | "assertThrows"
            | "assertDoesNotThrow"
            | "assertArrayEquals"
            | "assertThat"
    )
}

fn is_tautological_java_text(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.ends_with("assertTrue(true)") {
        return true;
    }
    if compact.contains("assertEquals(")
        && let Some(start) = compact.find('(')
        && let Some(end) = compact.rfind(')')
    {
        let args: Vec<&str> = compact[start + 1..end].split(',').collect();
        if args.len() == 2 && !args[0].is_empty() && args[0] == args[1] {
            return true;
        }
    }
    false
}

fn eval_java_expr(node: Node<'_>, source: &str, state: &JavaTestState<'_>) -> ValueOrigin {
    match node.kind() {
        "decimal_integer_literal"
        | "hex_integer_literal"
        | "octal_integer_literal"
        | "binary_integer_literal"
        | "decimal_floating_point_literal"
        | "hex_floating_point_literal"
        | "true"
        | "false"
        | "character_literal"
        | "string_literal"
        | "text_block"
        | "null_literal"
        | "class_literal" => ValueOrigin::LocalPure,
        "binary_expression"
        | "unary_expression"
        | "parenthesized_expression"
        | "cast_expression"
        | "ternary_expression"
        | "array_initializer"
        | "array_creation_expression" => {
            let mut out = ValueOrigin::LocalPure;
            let mut w = node.walk();
            for ch in node.named_children(&mut w) {
                if ch.kind() == "type_identifier" {
                    continue;
                }
                out = out.join(eval_java_expr(ch, source, state));
            }
            out
        }
        "lambda_expression" => {
            if let Some(body) = node.child_by_field_name("body") {
                eval_java_expr(body, source, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "identifier" => {
            let name = node_text(node, source).trim();
            state.env.get(name).copied().unwrap_or(ValueOrigin::Unknown)
        }
        "field_access" | "array_access" => {
            if let Some(obj) = node
                .child_by_field_name("object")
                .or_else(|| node.child_by_field_name("array"))
            {
                eval_java_expr(obj, source, state)
            } else {
                ValueOrigin::Unknown
            }
        }
        "object_creation_expression" => {
            let ty = node
                .child_by_field_name("type")
                .map(|n| node_text(n, source).trim())
                .unwrap_or("");
            let base_ty = ty.split('<').next().unwrap_or(ty).trim();
            if matches!(
                base_ty,
                "String"
                    | "StringBuilder"
                    | "StringBuffer"
                    | "Integer"
                    | "Long"
                    | "Double"
                    | "Float"
                    | "Boolean"
                    | "ArrayList"
                    | "LinkedList"
                    | "HashMap"
                    | "HashSet"
                    | "TreeMap"
                    | "TreeSet"
                    | "BigDecimal"
                    | "BigInteger"
            ) {
                eval_java_args(node, source, state)
            } else {
                ValueOrigin::ProductionDerived
            }
        }
        "method_invocation" => {
            let method_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim())
                .unwrap_or("");
            if is_java_assertion_name(method_name) {
                return eval_java_args(node, source, state);
            }
            if let Some(obj) = node.child_by_field_name("object") {
                let obj_txt = node_text(obj, source).trim();
                if matches!(
                    obj_txt,
                    "Math"
                        | "Objects"
                        | "Arrays"
                        | "Collections"
                        | "List"
                        | "Map"
                        | "Set"
                        | "Optional"
                        | "String"
                        | "Integer"
                        | "Long"
                        | "Double"
                        | "Boolean"
                        | "Assertions"
                        | "Assert"
                ) {
                    return eval_java_args(node, source, state);
                }
                let obj_origin = eval_java_expr(obj, source, state);
                if obj_origin == ValueOrigin::LocalPure
                    && matches!(
                        method_name,
                        "length"
                            | "size"
                            | "isEmpty"
                            | "equals"
                            | "toString"
                            | "charAt"
                            | "substring"
                            | "trim"
                            | "get"
                            | "contains"
                            | "toUpperCase"
                            | "toLowerCase"
                    )
                {
                    return eval_java_args(node, source, state);
                }
            }
            ValueOrigin::ProductionDerived
        }
        _ => ValueOrigin::Unknown,
    }
}

fn eval_java_args(call: Node<'_>, source: &str, state: &JavaTestState<'_>) -> ValueOrigin {
    let Some(args) = call.child_by_field_name("arguments") else {
        return ValueOrigin::LocalPure;
    };
    let mut out = ValueOrigin::LocalPure;
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        out = out.join(eval_java_expr(ch, source, state));
    }
    out
}

fn java_ignored_prod_call(call: Node<'_>, source: &str) -> Option<String> {
    let name = call
        .child_by_field_name("name")
        .map(|n| node_text(n, source).trim())?;
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("set")
        || lower.starts_with("add")
        || lower.starts_with("put")
        || lower.starts_with("clear")
        || lower.starts_with("close")
        || lower.starts_with("reset")
        || lower.starts_with("register")
        || lower.starts_with("init")
        || matches!(name, "println" | "print" | "fail")
    {
        return None;
    }
    if let Some(obj) = call.child_by_field_name("object") {
        let obj_txt = node_text(obj, source).trim();
        if obj_txt.starts_with("System.")
            || obj_txt == "Mockito"
            || obj_txt == "Assertions"
            || obj_txt == "Assert"
        {
            return None;
        }
        return Some(format!("{obj_txt}.{name}"));
    }
    Some(name.to_string())
}

fn collect_java_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        return;
    }
    let mut w = node.walk();
    for ch in node.children(&mut w) {
        collect_java_identifiers(ch, source, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::analyze_source;
    use crate::language::Language;

    #[test]
    fn detects_test_a_disconnected_assertion_cp009() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", () => {
    const a = 2 + 2;
    expect(a).toBe(4);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );
    }

    #[test]
    fn detects_test_b_ignored_production_return_cp012() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", () => {
    verifyToken("expired");
    expect(2 + 2).toBe(4);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );
    }

    #[test]
    fn accepts_test_c_behavioral_assertion_and_destructuring_async() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", async () => {
    const { valid, error } = await verifyToken("expired");
    expect(valid).toBe(false);
    expect(error).toBe("TOKEN_EXPIRED");
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn accepts_throw_and_rejects_and_side_effect_callbacks() {
        let src = r#"
import { verifyToken, registerHook, emitLogin } from "../src/auth";

test("rejects via promise rejection", async () => {
    await expect(verifyToken("bad")).rejects.toThrow("expired");
});

test("records side effect via callback", () => {
    const events: string[] = [];
    registerHook((ev: string) => events.push(ev));
    emitLogin("alice");
    expect(events.length).toBe(1);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn abstains_on_unknown_local_helper_without_false_positive() {
        let src = r#"
function buildFixture() {
    return { status: 200 };
}

test("checks fixture status", () => {
    const res = buildFixture();
    expect(res.status).toBe(200);
});
"#;
        let analysis = analyze_source("tests/helper.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn detects_ts_mocked_behavior_cp013() {
        let src = r#"
import { chargeCard } from "../src/billing";
vi.mock("../src/billing");
test("charges card only via mock", () => {
    const res = chargeCard(100);
    expect(res).toBe(true);
});
"#;
        let analysis = analyze_source("tests/billing.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
        );
    }

    #[test]
    fn analyzes_rust_cp009_cp012_and_clean_mut_tests() {
        let bad_a = r#"
use crate::auth::verify_token;
#[test]
fn test_a() {
    let sum = 2 + 2;
    assert_eq!(sum, 4);
}
"#;
        let a = analyze_source("tests/a_test.rs", Language::Rust, bad_a).unwrap();
        assert!(
            a.findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );

        let bad_b = r#"
use crate::auth::verify_token;
#[test]
fn test_b() {
    verify_token("expired");
    assert_eq!(2 + 2, 4);
}
"#;
        let b = analyze_source("tests/b_test.rs", Language::Rust, bad_b).unwrap();
        assert!(
            b.findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );

        let clean = r#"
use crate::auth::verify_token;
#[test]
fn test_c() {
    let mut items = vec![];
    items.push(verify_token("ok"));
    assert_eq!(items.len(), 1);
}
"#;
        let c = analyze_source("tests/c_test.rs", Language::Rust, clean).unwrap();
        assert!(
            c.findings.is_empty(),
            "unexpected findings: {:?}",
            c.findings
        );
    }

    #[test]
    fn analyzes_python_cp009_cp012_cp013_and_clean_tests() {
        let bad_a = r#"
from app.auth import verify_token

def test_a():
    expected = 2 + 2
    assert expected == 4
"#;
        let a = analyze_source("tests/test_a.py", Language::Python, bad_a).unwrap();
        assert!(
            a.findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );

        let bad_b = r#"
from app.auth import verify_token

def test_b():
    verify_token("expired")
    assert 2 + 2 == 4
"#;
        let b = analyze_source("tests/test_b.py", Language::Python, bad_b).unwrap();
        assert!(
            b.findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );

        let bad_mock = r#"
from unittest.mock import patch
from app.billing import charge_card

@patch("app.billing.charge_card")
def test_mocked(mock_charge):
    res = charge_card(100)
    assert res == True
"#;
        let m = analyze_source("tests/test_mock.py", Language::Python, bad_mock).unwrap();
        assert!(
            m.findings
                .iter()
                .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
        );

        let clean = r#"
from app.auth import verify_token

def test_c():
    res = verify_token("expired")
    assert res["valid"] is False
"#;
        let c = analyze_source("tests/test_c.py", Language::Python, clean).unwrap();
        assert!(
            c.findings.is_empty(),
            "unexpected findings: {:?}",
            c.findings
        );
    }
}
