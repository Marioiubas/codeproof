//! Rust `#[test]` data-flow (CP009, CP012).

use super::*;

// ============================================================================
// Rust Intraprocedural Assertion Data-Flow Analysis (CP009, CP012)
// ============================================================================

/// Runs conservative intraprocedural data-flow analysis on Rust `#[test]` functions.
pub fn analyze_rust_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    analyze_rust_dataflow_with_package(root, source, file, None, out);
}

/// [`analyze_rust_dataflow`] with the helpers of the file's package.
pub fn analyze_rust_dataflow_with_package(
    root: Node<'_>,
    source: &str,
    file: &str,
    package: Option<&helpers::FileHelpers>,
    out: &mut FileAnalysis,
) {
    let has_prod_context = has_rust_prod_context(root, source);
    let helpers = helpers::rust_file_helpers(root, source).with_package(package);
    visit_rust_tests(root, source, file, has_prod_context, &helpers, out);
}

pub(super) fn has_rust_prod_context(root: Node<'_>, source: &str) -> bool {
    let links = crate::walk::Links::new(root);
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "use_declaration" => return true,
            "mod_item" => {
                let mut w = node.walk();
                let is_cfg_test = rust_preceding_attrs(node, &links, source)
                    .iter()
                    .any(|a| crate::language::rust_cfg_is_test(a));
                if !is_cfg_test {
                    for ch in node.children(&mut w) {
                        stack.push(ch);
                    }
                }
                continue;
            }
            "function_item" => {
                let is_test = rust_preceding_attrs(node, &links, source)
                    .iter()
                    .any(|a| crate::analyzer::decl::rust_test_attribute(a).is_some());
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

pub(super) fn rust_preceding_attrs<'t>(
    node: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
) -> Vec<String> {
    let mut attrs = Vec::new();
    let mut cur = links.prev_sibling(node);
    while let Some(sib) = cur {
        match sib.kind() {
            "attribute_item" => attrs.push(node_text(sib, source).trim().to_string()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        cur = links.prev_sibling(sib);
    }
    attrs
}

/// Analyses every `#[test]` function under `root`, in document order.
/// Iterative: a function is not searched for nested tests.
pub(super) fn visit_rust_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    has_prod_context: bool,
    helpers: &helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    let links = crate::walk::Links::new(root);
    crate::walk::preorder(root, |node, _| {
        if node.kind() != "function_item" {
            return Visit::Descend;
        }
        let attrs = rust_preceding_attrs(node, &links, source);
        let is_test = attrs
            .iter()
            .any(|a| crate::analyzer::decl::rust_test_attribute(a).is_some());
        let is_ignored = attrs
            .iter()
            .any(|a| crate::analyzer::decl::rust_ignore_attribute(a));
        // A property returning its verdict is checked through the result.
        let should_panic = attrs.iter().any(|a| a.contains("should_panic")) || {
            let returns = node.child_by_field_name("return_type").is_some();
            attrs
                .iter()
                .any(|a| crate::analyzer::rust::attribute_checks(a, returns))
        };
        if is_test
            && !is_ignored
            && !should_panic
            && let Some(body) = node.child_by_field_name("body")
        {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim().to_string())
                .unwrap_or_else(|| "<unnamed>".to_string());
            analyze_rust_test_body(body, source, file, &fn_name, has_prod_context, helpers, out);
        }
        Visit::Skip
    });
}

pub(super) struct RustTestState<'a> {
    helpers: &'a helpers::FileHelpers,
    env: BTreeMap<String, ValueOrigin>,
    /// Locals that code outside the test's straight-line flow can change:
    /// borrowed `&mut`, or assigned inside a closure.
    escaped: BTreeSet<String>,
    /// Closures the test keeps in a local and that assert
    /// (`let check = |x| assert_eq!(f(x), 1);`): calling one is a check.
    checks: BTreeSet<String>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
    budget: Budget,
}

pub(super) fn analyze_rust_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    has_prod_context: bool,
    helpers: &'a helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    let mut escaped = BTreeSet::new();
    collect_rust_escaped(body, source, false, &mut escaped);
    let mut state = RustTestState {
        helpers,
        env: BTreeMap::new(),
        escaped,
        checks: BTreeSet::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
        budget: Budget::default(),
    };

    analyze_rust_block(body, source, &mut state);
    // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
    if state.budget.exceeded() {
        return;
    }

    let mut has_non_pure_assertion = false;
    let mut emitted_disconnected = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if !has_prod_context || is_constant_rust_text(rec.text) {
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

pub(super) fn analyze_rust_block<'a>(
    block: Node<'a>,
    source: &'a str,
    state: &mut RustTestState<'a>,
) {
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
                    && let Some(sym) = rust_ignored_call_symbol(val, source, state.helpers)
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
                let checks = val_node.is_some_and(|v| is_asserting_closure(v, source, state));
                for id in bound {
                    if checks {
                        state.checks.insert(id.clone());
                    } else {
                        state.checks.remove(&id);
                    }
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

/// A closure with an assertion of its own, outside closures within it.
fn is_asserting_closure(value: Node<'_>, source: &str, state: &RustTestState<'_>) -> bool {
    if value.kind() != "closure_expression" {
        return false;
    }
    let mut found = false;
    crate::walk::preorder(value, |n, depth| {
        let name = |field: &str| {
            n.child_by_field_name(field)
                .map_or("", |m| node_text(m, source).trim())
        };
        found = match n.kind() {
            "closure_expression" | "function_item" if depth > 0 => return Visit::Skip,
            "macro_invocation" => {
                let m = name("macro");
                m.starts_with("assert")
                    || m.starts_with("debug_assert")
                    || state.helpers.asserting_macros.contains(m)
            }
            "call_expression" => state.helpers.is_asserting_call(name("function")),
            _ => false,
        };
        if found { Visit::Stop } else { Visit::Descend }
    });
    found
}

pub(super) fn handle_rust_expr_stmt<'a>(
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
    // `total += out.len()`: the local now also carries the right side's
    // origin, so a counter fed by production values is not a constant.
    if expr.kind() == "compound_assignment_expr"
        && let (Some(left), Some(right)) = (
            expr.child_by_field_name("left"),
            expr.child_by_field_name("right"),
        )
    {
        let origin = eval_rust_expr(right, source, state);
        let mut ids = Vec::new();
        collect_rust_identifiers(left, source, &mut ids);
        for id in ids {
            let before = state
                .env
                .get(id.as_str())
                .copied()
                .unwrap_or(ValueOrigin::Unknown);
            state.env.insert(id, before.join(origin));
        }
        return;
    }
    taint_rust_mutated_vars(expr, source, state);
    if expr.kind() == "call_expression"
        && let Some(func) = expr.child_by_field_name("function")
        && let name = node_text(func, source).trim()
        && (state.checks.contains(name) || state.helpers.is_asserting_call(name))
    {
        // A same-file helper that asserts (`assert_paths(&dir, ..)`), or a
        // closure of the test that does: an assertion whose relation to production values is unknown.
        let mut ids = Vec::new();
        collect_rust_identifiers(expr, source, &mut ids);
        state.asserted_identifiers.extend(ids);
        state.assertions.push(AssertionRecord {
            node: stmt,
            origin: ValueOrigin::Unknown,
            text: node_text(expr, source),
        });
        return;
    }
    // `cmd.assert().success().stdout("hi")`, `m.expect_save().times(1)`: a
    // library's own check, whatever is chained on it.
    let mut link = Some(expr);
    while let Some(c) = link {
        if c.kind() == "call_expression"
            && crate::analyzer::rust::is_library_check(c, source, &state.helpers.rust_libs)
        {
            state.assertions.push(AssertionRecord {
                node: stmt,
                origin: ValueOrigin::Unknown,
                text: node_text(expr, source),
            });
            return;
        }
        link = c
            .child_by_field_name("function")
            .or_else(|| c.child_by_field_name("value"));
    }
    if let Some(sym) = rust_ignored_call_symbol(expr, source, state.helpers) {
        let mut captures = Vec::new();
        collect_rust_identifiers(expr, source, &mut captures);
        state.ignored_calls.push((stmt, sym, captures));
    }
}

pub(super) fn collect_rust_assert_macro<'a>(
    node: Node<'a>,
    source: &'a str,
    state: &mut RustTestState<'a>,
) {
    let Some(macro_node) = node.child_by_field_name("macro") else {
        return;
    };
    let name = node_text(macro_node, source).trim();
    if state.helpers.asserting_macros.contains(name) {
        let mut ids = Vec::new();
        collect_rust_identifiers(node, source, &mut ids);
        state.asserted_identifiers.extend(ids);
        state.assertions.push(AssertionRecord {
            node,
            origin: ValueOrigin::Unknown,
            text: node_text(node, source),
        });
        return;
    }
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

pub(super) fn eval_rust_macro_assert_origin(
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

pub(super) fn find_first_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut found = None;
    crate::walk::preorder(node, |n, _| {
        if n.kind() == kind {
            found = Some(n);
            Visit::Stop
        } else {
            Visit::Descend
        }
    });
    found
}

/// The origin of a Rust expression. Iterative over operators, brackets,
/// references, field and index accesses and `String::from` (see
/// [`eval_joined`]); a `.to_string()`-like call on a local constant
/// recurses into its receiver, within the test's [`Budget`].
pub(super) fn eval_rust_expr(
    node: Node<'_>,
    source: &str,
    state: &RustTestState<'_>,
) -> ValueOrigin {
    eval_joined(&state.budget, node, ValueOrigin::join, |n, work| {
        eval_rust_step(n, source, state, work)
    })
}

/// One node of [`eval_rust_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing the operands whose join it is.
fn eval_rust_step<'t>(
    node: Node<'t>,
    source: &str,
    state: &RustTestState<'_>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
    match node.kind() {
        "integer_literal" | "float_literal" | "string_literal" | "raw_string_literal"
        | "char_literal" | "boolean_literal" => ValueOrigin::LocalPure,
        "identifier" => {
            let name = node_text(node, source).trim();
            match state.env.get(name).copied() {
                // `let mut called = false;` set by a callback: the value
                // asserted is whatever production code left there.
                Some(ValueOrigin::LocalPure) if state.escaped.contains(name) => {
                    ValueOrigin::Unknown
                }
                Some(o) => o,
                None => ValueOrigin::Unknown,
            }
        }
        "parenthesized_expression"
        | "unary_expression"
        | "binary_expression"
        | "tuple_expression"
        | "array_expression"
        | "type_cast_expression" => {
            let mut w = node.walk();
            work.extend(node.named_children(&mut w));
            ValueOrigin::LocalPure
        }
        "reference_expression" => {
            if node_text(node, source).trim_start().starts_with("&mut") {
                return ValueOrigin::Unknown;
            }
            let mut w = node.walk();
            if let Some(inner) = node.named_children(&mut w).next() {
                work.push(inner);
                ValueOrigin::LocalPure
            } else {
                ValueOrigin::Unknown
            }
        }
        "field_expression" | "index_expression" => {
            if let Some(val) = node.child_by_field_name("value") {
                work.push(val);
                ValueOrigin::LocalPure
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
                    let mut w = args.walk();
                    work.extend(args.named_children(&mut w));
                    return ValueOrigin::LocalPure;
                }
                // A test helper that hands back its receiver
                // (`fn tagged(mut self) -> Self { self }`, a `&mut Self`
                // builder): the value is the receiver's.
                if func.kind() == "field_expression"
                    && let Some(field) = func.child_by_field_name("field")
                    && state
                        .helpers
                        .returns_its_receiver(node_text(field, source).trim())
                    && let Some(recv) = func.child_by_field_name("value")
                {
                    work.push(recv);
                    return ValueOrigin::LocalPure;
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

pub(super) fn rust_ignored_call_symbol(
    expr: Node<'_>,
    source: &str,
    helpers: &helpers::FileHelpers,
) -> Option<String> {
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
    if helpers.returns_nothing(fn_txt) {
        return None;
    }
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

pub(super) fn taint_rust_mutated_vars(node: Node<'_>, source: &str, state: &mut RustTestState<'_>) {
    crate::walk::preorder(node, |node, _| {
        // An assignment nested in a loop, branch or block (`for .. { n += out.len() }`):
        // the local may now hold the right side's value as well as its own.
        // Locals bound inside the nested block are not tracked, so a right
        // side built from them is unknown, never constant.
        if matches!(
            node.kind(),
            "compound_assignment_expr" | "assignment_expression"
        ) && let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) && left.kind() == "identifier"
        {
            let origin = eval_rust_expr(right, source, state);
            let id = node_text(left, source).trim().to_string();
            let before = state
                .env
                .get(id.as_str())
                .copied()
                .unwrap_or(ValueOrigin::Unknown);
            state.env.insert(id, before.join(origin));
        }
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
        Visit::Descend
    });
}

/// The distinct identifiers under `node`, in document order.
pub(super) fn collect_rust_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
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

/// Splits macro arguments at top-level commas. String, raw string
/// (`r"..."`, `r#"..."#`, `br"..."`) and char literals (`','`, `'"'`,
/// `'\\''`) are skipped whole: a backslash ends a raw string's text, not
/// escapes its quote, and a quote or comma in a char literal is not syntax.
/// Lifetimes (`'a`) are not char literals.
pub(super) fn split_rust_args_top_level(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut i = 0usize;
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < b.len() {
        let c = b[i];
        match c {
            b'r' if i == 0
                || !ident(b[i - 1])
                || (i == 1 && b[0] == b'b')
                || (i >= 2 && b[i - 1] == b'b' && !ident(b[i - 2])) =>
            {
                // A raw string starts `r`, any number of `#`, then `"`.
                let mut j = i + 1;
                while j < b.len() && b[j] == b'#' {
                    j += 1;
                }
                if j < b.len() && b[j] == b'"' {
                    let hashes = j - i - 1;
                    let mut k = j + 1;
                    loop {
                        if k >= b.len() {
                            i = b.len();
                            break;
                        }
                        let closes = b[k] == b'"'
                            && b.get(k + 1..k + 1 + hashes)
                                .is_some_and(|h| h.iter().all(|&x| x == b'#'));
                        if closes {
                            i = k + 1 + hashes;
                            break;
                        }
                        k += 1;
                    }
                    continue;
                }
            }
            b'"' => {
                let mut k = i + 1;
                while k < b.len() && b[k] != b'"' {
                    k += if b[k] == b'\\' { 2 } else { 1 };
                }
                i = k + 1;
                continue;
            }
            b'\'' => {
                // A char literal: `'x'` (any one char) or an escape:
                // `'\u{…}'`, `'\x..'`, or a backslash and one char
                // (`'\''` is a quote, not the end of the literal).
                if b.get(i + 1) == Some(&b'\\') {
                    let j = i + 2;
                    let end = match b.get(j) {
                        Some(b'u') if b.get(j + 1) == Some(&b'{') => {
                            b[j..].iter().position(|&x| x == b'}').map(|o| j + o + 1)
                        }
                        Some(b'x') => Some(j + 3),
                        Some(_) => s[j..].chars().next().map(|e| j + e.len_utf8()),
                        None => None,
                    };
                    if let Some(end) = end
                        && b.get(end) == Some(&b'\'')
                    {
                        i = end + 1;
                        continue;
                    }
                } else if let Some(ch) = s[i + 1..].chars().next() {
                    let after = i + 1 + ch.len_utf8();
                    if b.get(after) == Some(&b'\'') {
                        i = after + 1;
                        continue;
                    }
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < s.len() {
        out.push(s[start..].trim());
    }
    out
}

pub(super) fn is_constant_rust_text(text: &str) -> bool {
    super::assertion::is_constant(super::assertion::Family::Rust, text)
}

/// Collects the locals of a Rust test that something other than the
/// test's own statements can change: those borrowed `&mut` (passed to
/// production code that may write through the reference) and those
/// assigned inside a closure (a callback production code may run).
pub(super) fn collect_rust_escaped(
    node: Node<'_>,
    source: &str,
    in_closure: bool,
    out: &mut BTreeSet<String>,
) {
    let root_ident = |n: Node<'_>| {
        let mut cur = n;
        loop {
            let next = match cur.kind() {
                "field_expression" => cur.child_by_field_name("value"),
                "index_expression" | "parenthesized_expression" => cur.named_child(0),
                _ => None,
            };
            match next {
                Some(c) => cur = c,
                None => break,
            }
        }
        (cur.kind() == "identifier").then(|| node_text(cur, source).trim().to_string())
    };
    // Iterative, never bounded: a write missed here would leave a local
    // looking constant (a CP009 false positive).
    crate::walk::preorder_with(node, in_closure, |node, &in_closure| {
        match node.kind() {
            "reference_expression" if node_text(node, source).trim_start().starts_with("&mut") => {
                if let Some(id) = node.child_by_field_name("value").and_then(root_ident) {
                    out.insert(id);
                }
            }
            "assignment_expression" | "compound_assignment_expr" if in_closure => {
                if let Some(id) = node.child_by_field_name("left").and_then(root_ident) {
                    out.insert(id);
                }
            }
            _ => {}
        }
        Some(in_closure || node.kind() == "closure_expression")
    });
}
