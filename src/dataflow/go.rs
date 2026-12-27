//! Go `_test.go` data-flow (CP009, CP012).

use super::changed::{GoChanged, GoFile, Read, go_root};
use super::*;

/// Runs conservative intraprocedural assertion data-flow analysis on Go `_test.go` files.
pub fn analyze_go_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let h = helpers::go_file_helpers(root, source).with_package(None);
    analyze_go_dataflow_with_helpers(root, source, file, &h, out);
}

/// [`analyze_go_dataflow`] with the helpers the file sees, its
/// own and those of its package.
pub fn analyze_go_dataflow_with_helpers(
    root: Node<'_>,
    source: &str,
    file: &str,
    helpers: &helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    visit_go_tests(root, source, file, helpers, out);
}

/// Analyses every Go test function under `root`, in document order.
/// Iterative: a test is not searched for nested tests.
pub(super) fn visit_go_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    helpers: &helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    let go_names = crate::analyzer::decl::GoFileNames::new(root, source);
    let go_file = GoFile::new(root, source);
    crate::walk::preorder(root, |node, _| {
        if !matches!(node.kind(), "function_declaration" | "method_declaration") {
            return Visit::Descend;
        }
        let fn_name = node
            .child_by_field_name("name")
            .map(|n| node_text(n, source).trim())
            .unwrap_or("");
        let in_test_file = file.ends_with("_test.go") || Language::is_test_file(Path::new(file));
        let suite_receiver = in_test_file
            .then(|| {
                crate::analyzer::decl::go_suite_test_receiver(node, source, &helpers.go_suites)
            })
            .flatten();
        let is_go_test = in_test_file
            && fn_name.starts_with("Test")
            && (suite_receiver.is_some()
                || node
                    .child_by_field_name("parameters")
                    .is_some_and(|p| node_text(p, source).contains("testing.T")));

        if is_go_test && let Some(body) = node.child_by_field_name("body") {
            let names = go_names.of(node, source, suite_receiver, helpers);
            analyze_go_test_body(body, source, file, fn_name, helpers, &go_file, names, out);
            return Visit::Skip;
        }
        // A fuzz target that was read as a test: what it is given is not known.
        let line = node.start_position().row + 1;
        if in_test_file
            && fn_name.starts_with("Fuzz")
            && out
                .tests
                .iter()
                .any(|t| t.line == line && t.name == fn_name)
            && let Some(target) = go_fuzzed(node, source)
        {
            let names = go_names.of(node, source, None, helpers);
            analyze_go_test_body(target, source, file, fn_name, helpers, &go_file, names, out);
            return Visit::Skip;
        }
        Visit::Descend
    });
}

/// The body of the function that a fuzz target gives `f.Fuzz`.
fn go_fuzzed<'t>(func: Node<'t>, source: &str) -> Option<Node<'t>> {
    let mut body = None;
    crate::walk::preorder(func, |n, _| {
        if n.kind() == "call_expression"
            && let Some(f) = n.child_by_field_name("function")
            && node_text(f, source).trim().ends_with(".Fuzz")
        {
            body = n
                .child_by_field_name("arguments")
                .and_then(|a| a.named_child(0))
                .and_then(|a| a.child_by_field_name("body"));
            return Visit::Stop;
        }
        Visit::Descend
    });
    body
}

/// Whether an example prints to its output what the code gives, or leaves the
/// printing to the code; `Some(false)` where that is not certain. `None` when
/// nothing of the code is in it: `fmt.Println("2")`, or a result that goes to
/// `os.Stderr` or nowhere.
pub(crate) fn prints_what_code_gives<'a>(
    body: Node<'a>,
    source: &'a str,
    helpers: &'a helpers::FileHelpers,
    go_file: &'a GoFile,
    names: crate::analyzer::decl::GoTestNames,
) -> Option<bool> {
    let mut state = GoTestState::new(body, source, helpers, go_file, names);
    analyze_go_block(body, source, &mut state);
    let mut printed = ValueOrigin::LocalPure;
    // `w := os.Stdout`, `log.SetOutput(os.Stdout)`, a helper of the tests:
    // what these print is not followed.
    let (mut prints, mut of_code, mut other) = (false, false, false);
    let (mut elsewhere, mut known) = (false, 0);
    crate::walk::preorder(body, |n, _| {
        let (func, args) = (
            n.child_by_field_name("function"),
            n.child_by_field_name("arguments"),
        );
        let (Some(f), Some(args), "call_expression") = (func, args, n.kind()) else {
            return Visit::Descend;
        };
        let callee = node_text(f, source).trim();
        let to_writer = callee.starts_with("fmt.Fprint");
        let mut w = args.walk();
        let given: Vec<Node<'_>> = args.named_children(&mut w).collect();
        let to = given.first().map_or("", |a| node_text(*a, source));
        let mut what = given.iter().skip(usize::from(to_writer));
        if callee.starts_with("fmt.Print")
            || callee.starts_with("os.Stdout.Write")
            || to_writer && to == "os.Stdout"
        {
            prints = true;
            known += usize::from(!callee.starts_with("fmt.Print"));
            for a in what {
                let origin = eval_go_expr(*a, source, &state);
                of_code |= origin == ValueOrigin::ProductionDerived;
                printed = printed.join(origin);
            }
        } else if to_writer {
            elsewhere |= what.any(|a| eval_go_expr(*a, source, &state) != ValueOrigin::LocalPure);
        } else {
            other |= f.kind() == "identifier"
                && !super::changed::BUILTINS.contains(&callee)
                && go_ignored_prod_symbol(n, source, helpers).is_none();
        }
        Visit::Descend
    });
    if state.budget.exceeded() {
        return None;
    }
    other |= node_text(body, source).matches("os.Stdout").count() > known;
    // `Show()`, and not `_ = Refund(5, 3)`.
    let is_alone = |(n, ..): &(Node<'_>, String, Vec<String>)| n.kind() != "assignment_statement";
    let calls = state.ignored_calls.iter().any(is_alone);
    let sure = of_code || calls && !prints && !other;
    let unsure = printed != ValueOrigin::LocalPure || other && (elsewhere || calls);
    (sure || unsure).then_some(sure)
}

pub(super) struct GoTestState<'a> {
    helpers: &'a helpers::FileHelpers,
    /// Testing parameters and `assert.New(t)` objects.
    names: crate::analyzer::decl::GoTestNames,
    go_file: &'a GoFile,
    /// What code other than the test's own statements may have set: a
    /// literal initialiser says nothing about its final value.
    changed: std::rc::Rc<GoChanged<'a>>,
    /// A statement that the test alone decides: what it writes is as good a
    /// constant as what it was.
    own: std::ops::Range<usize>,
    env: BTreeMap<String, ValueOrigin>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
    /// What the conditions around a statement look at, and those that may
    /// have ended the test before it. `assert.Fail(t, "refunded")` compares
    /// nothing: it checks what decides whether it runs.
    decided_by: Option<ValueOrigin>,
    /// The same of those that may have ended the round of the loop.
    decided_in_loop: Option<ValueOrigin>,
    in_loop: bool,
    budget: Budget,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_go_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    fn_name: &str,
    helpers: &'a helpers::FileHelpers,
    go_file: &'a GoFile,
    names: crate::analyzer::decl::GoTestNames,
    out: &mut FileAnalysis,
) {
    let mut state = GoTestState::new(body, source, helpers, go_file, names);
    analyze_go_block(body, source, &mut state);
    // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
    if state.budget.exceeded() {
        return;
    }

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if is_constant_go_text(&state.names.canonical_assert_text(rec.text)) {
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

    // A test that is not judged gets no other finding instead.
    let undecided = state.names.undecided && state.assertions.is_empty();
    if !state.ignored_calls.is_empty()
        && !undecided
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

pub(super) fn analyze_go_block<'a>(block: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        analyze_go_stmt(stmt, source, state);
    }
}

/// Analyses one statement, following nested statements within the test's
/// [`Budget`].
pub(super) fn analyze_go_stmt<'a>(stmt: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) {
    if !state.budget.enter() {
        return;
    }
    go_stmt(stmt, source, state);
    state.budget.leave();
}

fn go_stmt<'a>(stmt: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) {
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
                        && let Some(sym) = go_ignored_prod_symbol(*rhs, source, state.helpers)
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

            let whole = stmt.kind() == "short_var_declaration"
                || stmt
                    .child_by_field_name("operator")
                    .is_some_and(|o| node_text(o, source) == "=");
            let mut lw = left.walk();
            for (idx, place) in left.named_children(&mut lw).enumerate() {
                let Some(name) = go_root(place).map(|n| node_text(n, source).trim()) else {
                    continue;
                };
                if name == "_" {
                    continue;
                }
                let origin = rhs_exprs
                    .get(idx)
                    .map(|r| eval_go_expr(*r, source, state))
                    .unwrap_or(joined);
                if whole && place.kind() == "identifier" {
                    // `called = false`: a variable of the package.
                    let origin = match state.changed.declared.contains(name) {
                        true => origin,
                        false => origin.join(ValueOrigin::Unknown),
                    };
                    state.env.insert(name.to_string(), origin);
                } else {
                    // `seen[key] = true` and `sum += n` keep what was there.
                    let origin = match place.child_by_field_name("index") {
                        Some(key) => origin.join(eval_go_expr(key, source, state)),
                        None => origin,
                    };
                    state.join(name, origin);
                }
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
            if is_go_assert_call(stmt, source, &state.names) {
                record_go_call_assertion(stmt, stmt, source, state);
            } else if record_go_helper_assertion(stmt, stmt, source, state) {
            } else if let Some(sym) = go_ignored_prod_symbol(stmt, source, state.helpers) {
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
                if is_go_assert_call(expr, source, &state.names) {
                    record_go_call_assertion(expr, stmt, source, state);
                } else if record_go_helper_assertion(expr, stmt, source, state) {
                } else if let Some(sym) = go_ignored_prod_symbol(expr, source, state.helpers) {
                    let mut captures = Vec::new();
                    collect_go_identifiers(expr, source, &mut captures);
                    state.ignored_calls.push((stmt, sym, captures));
                }
            }
        }
        "if_statement" => {
            state.is_own(stmt, source);
            let before = state.env.clone();
            if let Some(init) = stmt.child_by_field_name("initializer") {
                analyze_go_stmt(init, source, state);
            }
            if let Some(cond) = stmt.child_by_field_name("condition")
                && let Some(conseq) = stmt.child_by_field_name("consequence")
            {
                let around = state.decided_by;
                let origin = eval_go_expr(cond, source, state);
                let otherwise = stmt
                    .child_by_field_name("alternative")
                    .map(|alt| (alt, state.env.clone()));
                if block_contains_go_t_failure(conseq, source, &state.names) {
                    let mut ids = Vec::new();
                    collect_go_identifiers(cond, source, &mut ids);
                    for id in ids {
                        state.asserted_identifiers.insert(id);
                    }
                    // `if n == 256 { if err != io.EOF { t.Fatal(err) } }`: what
                    // is within decides too.
                    let within = || !fails_itself(conseq, source, &state.names);
                    let origin = match origin {
                        ValueOrigin::LocalPure if within() => ValueOrigin::Unknown,
                        _ => origin,
                    };
                    state.assertions.push(AssertionRecord {
                        node: stmt,
                        origin,
                        text: node_text(stmt, source).trim(),
                    });
                } else {
                    state.decide(origin);
                    analyze_go_block(conseq, source, state);
                }
                if let Some((alt, env)) = otherwise {
                    let after = std::mem::replace(&mut state.env, env);
                    state.decide(origin);
                    // A round before may have been in the other branch.
                    if state.in_loop && !state.is_in_own(stmt) {
                        for (_, name) in state.changed.clone().written(conseq.byte_range()) {
                            let other = after.get(*name).copied();
                            state.join(name, other.map_or(origin, |o| o.join(origin)));
                        }
                    }
                    analyze_go_stmt(alt, source, state);
                    for (name, origin) in after {
                        let other = state.env.get(&name).map_or(origin, |o| o.join(origin));
                        state.env.insert(name, other);
                    }
                }
                // `if err != nil { return }` decides about what follows, and
                // `if left == 6 { continue }` about the rest of the loop.
                let ends = ends(conseq);
                if ends != Some("return_statement") {
                    state.decided_by = around;
                }
                if matches!(ends, Some("continue_statement" | "break_statement")) {
                    let so_far = state.decided_in_loop;
                    state.decided_in_loop = Some(so_far.map_or(origin, |o| o.join(origin)));
                }
            }
            for (k, prev) in before {
                if let Some(cur) = state.env.get_mut(&k)
                    && *cur != prev
                {
                    *cur = prev.join(*cur);
                }
            }
            // `if refund() == 3 { found = true }`
            if let Some(cond) = stmt.child_by_field_name("condition") {
                let origin = eval_go_expr(cond, source, state);
                state.join_writes(stmt, origin);
            }
        }
        "for_statement" => {
            state.is_own(stmt, source);
            let around = state.decided_in_loop.take();
            let in_loop = std::mem::replace(&mut state.in_loop, true);
            let mut origin = go_loop_origin(stmt, source, state);
            // What the round before left is there at the start of this one.
            state.join_writes(stmt, origin);
            if let Some(body) = stmt.child_by_field_name("body") {
                analyze_go_block(body, source, state);
            }
            // `if x.done { continue }` decides about what follows it.
            origin = state.decided_in_loop.map_or(origin, |o| o.join(origin));
            state.join_writes(stmt, origin);
            state.decided_in_loop = around;
            state.in_loop = in_loop;
        }
        "statement_list" | "block" | "labeled_statement" => {
            analyze_go_block(stmt, source, state);
        }
        "inc_statement" | "dec_statement" => {}
        // `switch it.Next() { case true: n++ }`: not followed.
        _ => {
            state.is_own(stmt, source);
            state.join_writes(stmt, ValueOrigin::Unknown);
        }
    }
}

impl<'a> GoTestState<'a> {
    fn new(
        body: Node<'a>,
        source: &'a str,
        helpers: &'a helpers::FileHelpers,
        go_file: &'a GoFile,
        names: crate::analyzer::decl::GoTestNames,
    ) -> Self {
        let changed = GoChanged::new(body, source, go_file, &names).into();
        GoTestState {
            helpers,
            names,
            go_file,
            changed,
            own: 0..0,
            env: BTreeMap::new(),
            asserted_identifiers: BTreeSet::new(),
            assertions: Vec::new(),
            ignored_calls: Vec::new(),
            decided_by: None,
            decided_in_loop: None,
            in_loop: false,
            budget: Budget::default(),
        }
    }

    /// Notes that what follows runs only as `origin` decides.
    fn decide(&mut self, origin: ValueOrigin) {
        self.decided_by = Some(self.decided_by.map_or(origin, |o| o.join(origin)));
    }

    /// The local `name` now also holds something of `origin`.
    fn join(&mut self, name: &str, origin: ValueOrigin) {
        let before = self.env.get(name).copied();
        let origin = before.unwrap_or(ValueOrigin::Unknown).join(origin);
        self.env.insert(name.to_string(), origin);
    }

    fn is_in_own(&self, node: Node<'_>) -> bool {
        self.own.start <= node.start_byte() && node.end_byte() <= self.own.end
    }

    /// Notes whether a statement that writes is decided by the test alone.
    fn is_own(&mut self, stmt: Node<'_>, source: &str) {
        if !self.is_in_own(stmt) && !self.changed.written(stmt.byte_range()).is_empty() {
            let at = stmt.start_byte();
            let own = |name: &str| {
                self.env.get(name) == Some(&ValueOrigin::LocalPure)
                    && !self.changed.is_changed(name, at, Read::Whole)
            };
            if self.go_file.decides_itself(stmt, source, own) {
                self.own = stmt.byte_range();
            }
        }
    }

    /// The local `node`, read as `read`.
    fn local(&self, node: Node<'_>, read: Read<'_>, source: &str) -> ValueOrigin {
        let name = node_text(node, source).trim();
        match self.env.get(name).copied() {
            Some(ValueOrigin::LocalPure)
                if self.changed.is_changed(name, node.start_byte(), read) =>
            {
                ValueOrigin::Unknown
            }
            Some(o) => o,
            None => ValueOrigin::Unknown,
        }
    }

    /// `origin` decides whether, or how often, `node` runs, and so what is
    /// in the locals it writes.
    fn join_writes(&mut self, node: Node<'_>, origin: ValueOrigin) {
        if origin == ValueOrigin::LocalPure || self.is_in_own(node) {
            return;
        }
        let changed = self.changed.clone();
        for (_, name) in changed.written(node.byte_range()) {
            if self.env.contains_key(*name) {
                self.join(name, origin);
            }
        }
    }
}

/// What decides how often a loop runs: its condition, or what it ranges
/// over. The names it declares are different in each round.
fn go_loop_origin<'a>(stmt: Node<'a>, source: &'a str, state: &mut GoTestState<'a>) -> ValueOrigin {
    let mut w = stmt.walk();
    let head = stmt.named_children(&mut w).find(|c| c.kind() != "comment");
    let head = head.filter(|c| c.kind() != "block");
    let condition = match head {
        Some(range) if range.kind() == "range_clause" => {
            let origin = range
                .child_by_field_name("right")
                .map_or(ValueOrigin::Unknown, |r| eval_go_expr(r, source, state));
            let mut names = Vec::new();
            if let Some(left) = range.child_by_field_name("left") {
                collect_go_lhs_names(left, source, &mut names);
            }
            for name in names {
                state.env.insert(name, origin.join(ValueOrigin::Unknown));
            }
            Some(origin)
        }
        Some(clause) if clause.kind() == "for_clause" => {
            if let Some(init) = clause.child_by_field_name("initializer") {
                analyze_go_stmt(init, source, state);
            }
            if let Some(update) = clause.child_by_field_name("update") {
                analyze_go_stmt(update, source, state);
            }
            let origin = clause
                .child_by_field_name("condition")
                .map(|c| eval_go_expr(c, source, state));
            // Another number in each round, as with a range.
            for (_, name) in state.changed.clone().written(clause.byte_range()) {
                state.join(name, ValueOrigin::Unknown);
            }
            origin
        }
        Some(condition) => Some(eval_go_expr(condition, source, state)),
        None => None,
    };
    // One without end, or that is left before it, runs as its body says.
    condition
        .filter(|_| !state.changed.is_left_early(stmt.byte_range()))
        .unwrap_or(ValueOrigin::Unknown)
}

/// How a block leaves what is around it, itself.
fn ends(block: Node<'_>) -> Option<&'static str> {
    let mut w = block.walk();
    let list = block
        .named_children(&mut w)
        .find(|c| c.kind() == "statement_list");
    let within = list.unwrap_or(block);
    let mut w = within.walk();
    let ways = ["return_statement", "continue_statement", "break_statement"];
    within
        .named_children(&mut w)
        .find_map(|s| ways.into_iter().find(|k| *k == s.kind()))
}

pub(super) fn block_contains_go_t_failure(
    node: Node<'_>,
    source: &str,
    names: &crate::analyzer::decl::GoTestNames,
) -> bool {
    let mut found = false;
    crate::walk::preorder(node, |n, _| {
        if n.kind() == "call_expression"
            && let Some(func) = n.child_by_field_name("function")
            && let func = node_text(func, source).trim()
            && (names.is_failure_call(func) || names.is_outright_failure(func))
        {
            found = true;
            return Visit::Stop;
        }
        Visit::Descend
    });
    found
}

/// Whether a statement of the block itself fails the test.
fn fails_itself(block: Node<'_>, source: &str, names: &crate::analyzer::decl::GoTestNames) -> bool {
    let mut w = block.walk();
    let list = block
        .named_children(&mut w)
        .find(|c| c.kind() == "statement_list");
    let within = list.unwrap_or(block);
    let mut w = within.walk();
    within.named_children(&mut w).any(|s| {
        s.kind() == "expression_statement" && block_contains_go_t_failure(s, source, names)
    })
}

pub(super) fn is_go_assert_call(
    call: Node<'_>,
    source: &str,
    names: &crate::analyzer::decl::GoTestNames,
) -> bool {
    let Some(func) = call.child_by_field_name("function") else {
        return false;
    };
    names.is_assert_call(node_text(func, source).trim())
}

/// Records a call to a same-file helper that asserts (`expectSuccess(out,
/// err, t)`) as an assertion of unknown origin. Returns false otherwise.
pub(super) fn record_go_helper_assertion<'a>(
    call: Node<'a>,
    stmt: Node<'a>,
    source: &'a str,
    state: &mut GoTestState<'a>,
) -> bool {
    let Some(func) = helpers::go_callee(call, source) else {
        return false;
    };
    let callee = node_text(func, source).trim();
    // `suite.Run(t, new(MySuite))` hands the test to the suite's methods.
    let first_arg = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0))
        .map(|a| node_text(a, source));
    let own = state.names.is_t_run(callee) && state.helpers.verdict(call).is_none();
    if (own || !state.helpers.asserts_at(callee, call))
        && !state.names.is_suite_run(callee, first_arg)
        && !state.names.is_mock_check(callee, call, source)
        && !crate::analyzer::go::is_library_check(callee, source)
    {
        return false;
    }
    let mut ids = Vec::new();
    collect_go_identifiers(call, source, &mut ids);
    state.asserted_identifiers.extend(ids);
    state.assertions.push(AssertionRecord {
        node: stmt,
        origin: ValueOrigin::Unknown,
        text: node_text(call, source).trim(),
    });
    true
}

pub(super) fn record_go_call_assertion<'a>(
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
        .is_some_and(|n| state.names.is_t(node_text(*n, source).trim()))
    {
        &named[1..]
    } else {
        &named[..]
    };
    let outright = call
        .child_by_field_name("function")
        .is_some_and(|f| state.names.is_outright_failure(node_text(f, source).trim()));
    let asks_length = call
        .child_by_field_name("function")
        .and_then(|f| f.child_by_field_name("field"))
        .map(|f| node_text(f, source).trim_end_matches('f'))
        .is_some_and(|f| matches!(f, "Len" | "Empty" | "NotEmpty"));
    let mut combined = ValueOrigin::LocalPure;
    let decided = [state.decided_by, state.decided_in_loop];
    let decided = decided.into_iter().flatten().reduce(ValueOrigin::join);
    if let Some(origin) = decided.filter(|_| outright) {
        combined = origin;
    } else if value_args.is_empty() {
        combined = ValueOrigin::Unknown;
    } else {
        for (i, arg) in value_args.iter().enumerate() {
            let o = match arg.kind() {
                "identifier" if asks_length => state.local(*arg, Read::Length, source),
                _ => eval_go_expr(*arg, source, state),
            };
            combined = if i == 0 { o } else { combined.join(o) };
        }
    }
    state.assertions.push(AssertionRecord {
        node: stmt,
        origin: combined,
        text: node_text(call, source).trim(),
    });
}

pub(super) fn is_constant_go_text(text: &str) -> bool {
    super::assertion::is_constant(super::assertion::Family::Go, text)
}

/// The origin of a Go expression. Iterative over operators, brackets,
/// composite literals, selectors, index expressions and builtin and
/// standard-library calls (see [`eval_joined`]).
pub(super) fn eval_go_expr(node: Node<'_>, source: &str, state: &GoTestState<'_>) -> ValueOrigin {
    eval_joined(&state.budget, node, ValueOrigin::join, |n, work| {
        eval_go_step(n, source, state, work)
    })
}

/// One node of [`eval_go_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing the operands whose join it is.
fn eval_go_step<'t>(
    node: Node<'t>,
    source: &str,
    state: &GoTestState<'_>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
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
            let mut w = node.walk();
            work.extend(node.named_children(&mut w).filter(|ch| {
                !matches!(
                    ch.kind(),
                    "type_identifier" | "slice_type" | "map_type" | "struct_type"
                )
            }));
            ValueOrigin::LocalPure
        }
        "identifier" => state.local(node, Read::Whole, source),
        "selector_expression" | "index_expression" => match node.child_by_field_name("operand") {
            Some(op) if op.kind() == "identifier" => {
                let field = node.child_by_field_name("field");
                let read = field.map_or(Read::Item, |f| Read::Field(node_text(f, source)));
                state.local(op, read, source)
            }
            Some(op) => {
                work.push(op);
                ValueOrigin::LocalPure
            }
            None => ValueOrigin::Unknown,
        },
        "call_expression" => {
            let Some(func) = node.child_by_field_name("function") else {
                return ValueOrigin::Unknown;
            };
            // The join of the arguments; none is a constant.
            let join_args = |work: &mut Vec<Node<'t>>| {
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut w = args.walk();
                    work.extend(args.named_children(&mut w));
                }
                ValueOrigin::LocalPure
            };
            let fn_txt = node_text(func, source).trim();
            if matches!(fn_txt, "len" | "cap")
                && let Some(of) = node.child_by_field_name("arguments")
                && let Some(of) = of.named_child(0).filter(|o| o.kind() == "identifier")
            {
                return state.local(of, Read::Length, source);
            }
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
                return join_args(work);
            }
            if let Some(("t" | "assert" | "require", _)) = fn_txt.split_once('.') {
                return ValueOrigin::Unknown;
            }
            if state.go_file.is_pure(fn_txt) {
                join_args(work);
                // `fmt.Sprint(Money{1, 2})` runs its `String()`.
                let asks = fn_txt.starts_with("fmt.") || fn_txt.starts_with("errors.");
                let is_of_project = |a: Node<'_>| state.changed.is_of_project(a, source);
                let args = node.child_by_field_name("arguments").filter(|_| asks);
                let mut w = node.walk();
                return match args.is_some_and(|a| a.named_children(&mut w).any(is_of_project)) {
                    true => ValueOrigin::Unknown,
                    false => ValueOrigin::LocalPure,
                };
            }
            ValueOrigin::ProductionDerived
        }
        _ => ValueOrigin::Unknown,
    }
}

pub(super) fn go_ignored_prod_symbol(
    call: Node<'_>,
    source: &str,
    helpers: &helpers::FileHelpers,
) -> Option<String> {
    let func = call.child_by_field_name("function")?;
    let fn_txt = node_text(func, source).trim();
    // gomock: `m.EXPECT().Save(x).Times(1)` sets an expectation; its result
    // is only there to be chained on.
    // testify's `m.On("Save", x).Return(nil)` likewise.
    let names_a_method = || {
        call.child_by_field_name("arguments")
            .and_then(|a| a.named_child(0))
            .is_some_and(|a| a.kind() == "interpreted_string_literal")
    };
    if helpers.nothing_at(fn_txt, call)
        || fn_txt.contains(".EXPECT().")
        || fn_txt.contains(".On(\"")
        || (fn_txt.ends_with(".On") && names_a_method())
        || fn_txt
            .rsplit_once('.')
            .is_some_and(|(_, m)| crate::analyzer::decl::GO_MOCK_CHECKS.contains(&m))
    {
        return None;
    }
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

/// The identifiers of an assignment's left side, in document order.
pub(super) fn collect_go_lhs_names(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    // Named children only, as written.
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.kind() == "identifier" {
            out.push(node_text(n, source).trim().to_string());
            continue;
        }
        let mut w = n.walk();
        let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
        stack.extend(kids.into_iter().rev());
    }
}

/// The distinct identifiers under `node`, in document order.
pub(super) fn collect_go_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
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
