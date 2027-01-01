use super::decl::RustIgnored;
use super::{extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::Links;
use std::collections::HashSet;
use tree_sitter::Node;

/// The syntax rules over `root`, with `h`, the helpers the file sees.
pub(crate) fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    // One heap stack drives both walkers, in the pre-order a recursive
    // descent would take: `Item` frames read items, `Body` frames read a
    // function body for production issues.
    let mut stack = vec![Frame::Item {
        node: root,
        in_test_context: is_test_file,
        in_trait_item: false,
    }];
    let mut kids = Vec::new();
    let fam = &Links::new(root);
    while let Some(frame) = stack.pop() {
        let at = stack.len();
        match frame {
            Frame::Item {
                node,
                in_test_context,
                in_trait_item,
            } => walk(
                node,
                fam,
                source,
                file,
                in_test_context,
                in_trait_item,
                h,
                out,
                &mut stack,
            ),
            Frame::Body {
                node,
                in_test_context,
                fn_name,
            } => walk_body_for_prod_issues(
                node,
                source,
                file,
                in_test_context,
                &fn_name,
                out,
                &mut stack,
            ),
        }
        // Children were pushed in document order: reverse them so the
        // first is visited first.
        kids.clear();
        kids.extend(stack.drain(at..));
        stack.extend(kids.drain(..).rev());
    }
}

/// A pending visit of the Rust walker.
enum Frame<'t> {
    Item {
        node: Node<'t>,
        in_test_context: bool,
        in_trait_item: bool,
    },
    Body {
        node: Node<'t>,
        in_test_context: bool,
        fn_name: std::rc::Rc<str>,
    },
}

/// Reads one item-level node; schedules its children on `stack`, in
/// document order.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    file: &str,
    in_test_context: bool,
    in_trait_item: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    stack: &mut Vec<Frame<'t>>,
) {
    let item = |node: Node<'t>, in_test_context: bool, in_trait_item: bool| Frame::Item {
        node,
        in_test_context,
        in_trait_item,
    };
    match node.kind() {
        "mod_item" => {
            let is_cfg_test = has_cfg_test_attribute(node, fam, source);
            let next_test_ctx = in_test_context || is_cfg_test;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                stack.push(item(child, next_test_ctx, false));
            }
            return;
        }
        "trait_item" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                stack.push(item(child, in_test_context, true));
            }
            return;
        }
        "macro_invocation" => {
            let tests = super::decl::rust_macro_tests(node, source);
            if !tests.is_empty() {
                for t in tests {
                    // A quickcheck property's `bool` result is its oracle.
                    let (checks, always) = super::decl::rust_token_assertions(t.body, source);
                    let assertions = checks + usize::from(t.returns);
                    always_holds(&always, source, file, &t.name, out);
                    if t.ignored {
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            t.start,
                            &t.name,
                            format!("Property test `{}` is skipped via #[ignore]", t.name),
                            source,
                        ));
                    } else if assertions == 0 {
                        out.findings.push(make_finding(
                            FindingKind::AssertionlessTest,
                            Severity::High,
                            file,
                            t.start,
                            &t.name,
                            format!(
                                "Property test `{}` executes without any non-tautological assertions",
                                t.name
                            ),
                            source,
                        ));
                    }
                    out.tests.push(TestCase {
                        only_stand_ins: false,
                        reported_as: Vec::new(),
                        scope: Vec::new(),
                        titles: Vec::new(),
                        requirement_ids: extract_requirement_ids(&t.name),
                        name: t.name,
                        file: file.to_string(),
                        line: t.start.start_position().row + 1,
                        end_line: t.body.end_position().row + 1,
                        assertions,
                        skipped: t.ignored,
                        kind: crate::model::TestKind::Parameterised,
                    });
                }
                return;
            }
        }
        "function_item" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let attrs = collect_preceding_attributes(node, fam, source);
            // `#[tokio::test]` below `#[test_case(…)]`: it has a table.
            let test_kind = attrs
                .iter()
                .filter_map(|a| super::decl::rust_test_attribute(a))
                .max_by_key(|k| *k == crate::model::TestKind::Parameterised);
            let is_test_fn = test_kind.is_some();
            let ignored = super::decl::rust_ignored(&attrs);
            let is_ignored = ignored == RustIgnored::All;
            let should_panic = attrs.iter().any(|a| a.contains("should_panic"));

            if is_test_fn {
                let left_out = match ignored {
                    RustIgnored::Nothing => None,
                    RustIgnored::Cases(n) => Some(format!(
                        "Test `{fn_name}` has {n} case(s) marked #[ignore] and skipped during normal runs"
                    )),
                    RustIgnored::All => Some(format!(
                        "Test `{fn_name}` is marked #[ignore] and skipped during normal runs"
                    )),
                };
                if let Some(why) = left_out {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        why,
                        source,
                    ));
                }

                // A `#[quickcheck]` property returning `bool`/`TestResult`
                // is checked through its result.
                // So is a `#[test_case(input => expected)]` result.
                let returns = node.child_by_field_name("return_type").is_some();
                let property_result = attrs.iter().any(|a| attribute_checks(a, returns));
                let mut assertions = usize::from(should_panic) + usize::from(property_result);
                if let Some(body) = node.child_by_field_name("body") {
                    let (all, in_test, guessed) =
                        count_test_assertions_and_tautologies(body, source, file, &fn_name, h, out);
                    if all > 0 && assertions + in_test == 0 {
                        out.unwaited.push(node.start_position().row + 1);
                    }
                    if guessed && assertions == 0 {
                        out.unread_checks.push(node.start_position().row + 1);
                    }
                    assertions += all;
                    let line = node.start_position().row + 1;
                    match checks_only_in_debug(body, assertions, source) {
                        Some(true) => out.only_debug.push(line),
                        Some(false) => out.unread_checks.push(line),
                        None => {}
                    }
                }

                if !is_ignored && assertions == 0 {
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!(
                            "Test `{fn_name}` executes without any non-tautological assertions"
                        ),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    only_stand_ins: false,
                    reported_as: Vec::new(),
                    scope: Vec::new(),
                    titles: Vec::new(),
                    requirement_ids: extract_requirement_ids(&fn_name),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_ignored,
                    kind: test_kind.unwrap_or_default(),
                });
                return;
            }

            if !in_test_context {
                // Check mocked production function names
                let lower_name = fn_name.to_ascii_lowercase();
                if lower_name.starts_with("mock_")
                    || lower_name.starts_with("fake_")
                    || lower_name.starts_with("stub_")
                {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Production function `{fn_name}` appears to be a mock or stub"),
                        source,
                    ));
                }

                // Check empty function block outside trait default methods
                if !in_trait_item
                    && !in_trait_impl(node, fam)
                    && fn_name != "drop"
                    && let Some(body) = node.child_by_field_name("body")
                    && is_empty_block(body, source)
                    && !node_text(body, source)
                        .to_ascii_lowercase()
                        .contains("intentionally empty")
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        &fn_name,
                        format!("Function `{fn_name}` has an empty body"),
                        source,
                    ));
                }
            }

            // Visit the function body for macro placeholders / swallowed errors
            if let Some(body) = node.child_by_field_name("body") {
                if !in_test_context
                    && super::only_says_unwritten(
                        body,
                        source,
                        &["Err(", "bail!(", "anyhow!(", "eyre!("],
                    )
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        &fn_name,
                        format!("Function `{fn_name}` only returns \"not implemented\""),
                        source,
                    ));
                }
                stack.push(Frame::Body {
                    node: body,
                    in_test_context,
                    fn_name: fn_name.into(),
                });
            }
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        stack.push(item(child, in_test_context, in_trait_item));
    }
}

/// Reads one node of a function body; schedules its children on `stack`,
/// in document order (a nested item goes back to the item walker).
fn walk_body_for_prod_issues<'t>(
    node: Node<'t>,
    source: &str,
    file: &str,
    in_test_context: bool,
    shared: &std::rc::Rc<str>,
    out: &mut FileAnalysis,
    stack: &mut Vec<Frame<'t>>,
) {
    let fn_name: &str = shared;
    if !in_test_context {
        match node.kind() {
            "macro_invocation" => {
                if let Some(macro_node) = node.child_by_field_name("macro") {
                    let macro_name = node_text(macro_node, source);
                    if macro_name == "todo" || macro_name == "unimplemented" {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            fn_name,
                            format!("Placeholder macro `{macro_name}!` found in `{fn_name}`"),
                            source,
                        ));
                    } else if matches!(macro_name, "panic" | "unreachable")
                        && super::is_unwritten_failure(node, source)
                    {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            fn_name,
                            format!("Placeholder {macro_name}!() found in `{fn_name}`"),
                            source,
                        ));
                    }
                }
            }
            "match_arm" => {
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    let pat_text = node_text(pattern, source).trim();
                    if pat_text.starts_with("Err(")
                        && let Some(value) = node.child_by_field_name("value")
                    {
                        let val_text = node_text(value, source).trim();
                        let swallowed = val_text == "()"
                            || (value.kind() == "block" && is_empty_block(value, source));
                        if swallowed {
                            out.findings.push(make_finding(
                                FindingKind::SwallowedError,
                                Severity::Medium,
                                file,
                                node,
                                fn_name,
                                format!("Error arm `{pat_text}` silently discarded in `{fn_name}`"),
                                source,
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "mod_item" || child.kind() == "function_item" {
            stack.push(Frame::Item {
                node: child,
                in_test_context,
                in_trait_item: false,
            });
        } else {
            stack.push(Frame::Body {
                node: child,
                in_test_context,
                fn_name: shared.clone(),
            });
        }
    }
}

/// The assertions of a test, and how many of them stand elsewhere than in a
/// task that nothing visibly waits for. And whether all go by a name alone.
fn count_test_assertions_and_tautologies(
    body: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> (usize, usize, bool) {
    let (mut count, mut in_test) = (0, 0);
    let unwaited = super::unwaited::unwaited(body, source);
    let inert = super::inert::Inert::of(body, source, crate::dataflow::assertion::Family::Rust, h);
    let given_back = errors_given_back(body, source, h);
    let literals = literal_results(body, source);
    let smoke = arms_of_smoke(body, source, h);
    // Whether the node is in the body of a branch (a `match` arm, the block
    // of an `if` or its `else`, the `else` block of a `let ... else`): a
    // `panic!` there fails the test when its check does not hold, and is
    // its oracle. A condition, a `let` initialiser and a closure or nested
    // function are not branch bodies: a panic there checks nothing (it is
    // caught, runs on another thread, or never runs).
    #[derive(Clone, Copy)]
    struct Ctx {
        branched: bool,
        /// Inside a closure, nested function or async block: nothing below
        /// fails the test itself, however it branches.
        nested: bool,
        /// In an arm that is there for any error, which it hands on.
        hands_on: bool,
        /// In an arm of a `match` that only asks whether it went well.
        smoke: bool,
        /// The child of the parent that is such an arm.
        arm: Option<usize>,
        /// The children of the parent that are branch bodies.
        bodies: [Option<usize>; 2],
    }
    let top = Ctx {
        branched: false,
        nested: false,
        hands_on: false,
        smoke: false,
        arm: None,
        bodies: [None, None],
    };
    let mut guessed = 0;
    crate::walk::preorder_with(body, top, |node, ctx| {
        let nested = ctx.nested
            || matches!(
                node.kind(),
                "closure_expression" | "function_item" | "async_block"
            );
        let here = !nested
            && (node.kind() == "match_arm"
                || ctx.branched
                || ctx.bodies.contains(&Some(node.id())));
        let hands_on = ctx.hands_on || ctx.arm == Some(node.id());
        let of_smoke = ctx.smoke || smoke.contains(&node.id());
        let says = !hands_on && !of_smoke;
        let fails = is_failing_macro(node, source) || says && returns_err(node, source, h);
        let own = assertions_at(node, source, file, fn_name, h, out)
            + usize::from(here && fails)
            + usize::from(given_back.contains(&node.id()))
            + usize::from(demands_an_error(node, source, &literals));
        let own = inert.credit(node, own);
        count += own;
        if own > 0 && h.verdict(node).is_some_and(|v| v.guess) {
            guessed += own;
        }
        if !super::decl::encloses(&unwaited, node, false) {
            in_test += own;
        }
        let field = |f: &str| node.child_by_field_name(f).map(|c| c.id());
        let bodies = match node.kind() {
            "if_expression" => [field("consequence"), field("alternative")],
            "let_declaration" => [field("alternative"), None],
            // `else { .. }` or `else if ..`: its child is the branch body.
            "else_clause" => [node.named_child(0).map(|c| c.id()), None],
            _ => [None, None],
        };
        Some(Ctx {
            branched: here,
            nested,
            // What it asks further is a check.
            hands_on: hands_on && !matches!(node.kind(), "if_expression" | "match_expression"),
            smoke: of_smoke,
            arm: arm_of_errors(node, source, h).map(|n| n.id()),
            bodies,
        })
    });
    (count, in_test, count > 0 && guessed == count)
}

/// Fails a test that returns a `Result` where it stands: `return Err(…)`,
/// `Err(…)?` or `bail!(…)`.
fn returns_err(node: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    match node.kind() {
        "return_expression" | "try_expression" => {
            node.named_child(0).is_some_and(|c| is_err(c, source))
        }
        "macro_invocation" => node.child_by_field_name("macro").is_some_and(|m| {
            let name = node_text(m, source).trim();
            // One of the project's own can do something else.
            let returns = |n: &str| h.by_error.contains(n);
            name.rsplit("::").next().unwrap_or(name) == "bail"
                && (returns("bail!") || returns("::bail!") || !h.hollow_macro_at("bail", node))
        }),
        _ => false,
    }
}

/// `Err(…)`.
fn is_err(node: Node<'_>, source: &str) -> bool {
    node.kind() == "call_expression"
        && node
            .child_by_field_name("function")
            .is_some_and(|f| matches!(node_text(f, source).trim(), "Err" | "Result::Err"))
}

/// The variables of `body` that hold a literal `Err(3)` or `Ok(3)`: what
/// they are is no outcome of the code.
fn literal_results<'s>(body: Node<'_>, source: &'s str) -> HashSet<&'s str> {
    let mut out = HashSet::new();
    crate::walk::preorder(body, |n, _| {
        if n.kind() == "let_declaration"
            && let (Some(name), Some(value)) = (
                n.child_by_field_name("pattern"),
                n.child_by_field_name("value"),
            )
            && name.kind() == "identifier"
            && value.kind() == "call_expression"
            && let Some(f) = value.child_by_field_name("function")
            && {
                // `Err::<i64, i64>(3)`
                let text = node_text(f, source).trim();
                matches!(text.split("::<").next(), Some("Err" | "Ok"))
            }
        {
            out.extend(source.get(name.byte_range()));
        }
        crate::walk::Visit::Descend
    });
    out
}

/// Whether a pattern is there for every error: `Err(e)`, `Err(_)`.
fn is_any_error(pattern: Node<'_>, source: &str) -> bool {
    // An arm has its pattern in a node with the guard.
    let pattern = match pattern.kind() {
        "match_pattern" if pattern.child_by_field_name("condition").is_none() => {
            pattern.named_child(0).unwrap_or(pattern)
        }
        _ => pattern,
    };
    let text = node_text(pattern, source);
    let inner = ["Err(", "Result::Err("]
        .iter()
        .find_map(|p| text.trim().strip_prefix(p)?.strip_suffix(')'));
    inner.is_some_and(|name| {
        let name = name.trim();
        let name = ["ref ", "mut "]
            .iter()
            .fold(name, |n, p| n.strip_prefix(p).unwrap_or(n).trim());
        name.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_uppercase())
    })
}

/// The arms by which a `match` gives back an error, where it only asks
/// whether a call went well: `match refund(3) { Ok(_) => Ok(()), o => Err(…) }`
/// is a long way to write `refund(3)?`, however many errors it tells apart. It
/// checks something when an arm for `Ok` asks for more, when that arm is the
/// one that fails, or when another one passes. Those are left out that a
/// function of the tests checked and returned.
fn arms_of_smoke(body: Node<'_>, source: &str, h: &FileHelpers) -> HashSet<usize> {
    const LONGEST: usize = 5_000;
    let mut out = HashSet::new();
    crate::walk::preorder(body, |n, _| {
        let arms = n.child_by_field_name("body");
        let Some(arms) = arms.filter(|_| n.kind() == "match_expression") else {
            return crate::walk::Visit::Descend;
        };
        let checked = n.child_by_field_name("value");
        if n.byte_range().len() > LONGEST || checked.is_some_and(|v| checks_by_error(v, source, h))
        {
            return crate::walk::Visit::Descend;
        }
        let mut w = arms.walk();
        let (mut went_well, mut asks) = (false, false);
        let mut fail = Vec::new();
        for a in arms.named_children(&mut w) {
            let parts = a
                .child_by_field_name("pattern")
                .zip(a.child_by_field_name("value"));
            let Some((pattern, value)) = parts else {
                continue;
            };
            let text = node_text(value, source);
            let words = ["Err(", "Err::", "bail!", "panic!", "?"];
            let fails = words.iter().any(|w| text.contains(w)) && !text.contains("Ok(");
            if is_only_ok(node_text(pattern, source)) {
                went_well = true;
                asks |= fails;
            } else {
                asks |= !fails;
                fail.push(value.id());
            }
        }
        if went_well && !asks {
            out.extend(fail);
        }
        crate::walk::Visit::Descend
    });
    out
}

/// `Ok(_)`, `Ok(left)`, `(Ok(_), Ok(_))`: a pattern that asks for no more than
/// that it went well. `Ok(true)` asks for more.
fn is_only_ok(pattern: &str) -> bool {
    let mut words = pattern
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty() && !matches!(*w, "ref" | "mut" | "Result"));
    let binds = |w: &str| {
        let is_literal =
            matches!(w, "true" | "false") || w.starts_with(|c: char| c.is_ascii_digit());
        !is_literal && !w.starts_with(char::is_uppercase)
    };
    let plain = !pattern.contains(['"', '\'', '|', '{', '[']) && !pattern.contains("..");
    plain && pattern.contains("Ok(") && words.all(|w| w == "Ok" || binds(w) && w != "if")
}

/// Whether an `if` in `body` only asks for what a test needs before it can
/// start, and nothing of the code: a variable of the environment, a file.
fn is_setup(n: Node<'_>, body: Node<'_>, source: &str) -> bool {
    const OF_STD: &[&str] = &["std", "env", "fs", "Path", "PathBuf", "Command", "path"];
    let condition = n.child_by_field_name("condition");
    let Some(condition) = condition.filter(|_| n.kind() == "if_expression") else {
        return false;
    };
    let mut all = vec![condition];
    let mut of_std = false;
    let mut at = 0;
    // What the names in it were given, a few steps back.
    while let Some(&part) = all.get(at) {
        at += 1;
        if at > 8 {
            return false;
        }
        let mut other = false;
        let mut names = Vec::new();
        crate::walk::preorder(part, |c, _| {
            match c.kind() {
                "call_expression" => {
                    let f = c.child_by_field_name("function");
                    let f = f.map_or("", |f| node_text(f, source));
                    let root = f.split("::").next().unwrap_or(f);
                    match f.contains("::") && OF_STD.contains(&root) {
                        true => of_std = true,
                        // `dir.exists()`
                        false => other |= !f.contains('.'),
                    }
                }
                "macro_invocation" => {
                    let text = node_text(c, source);
                    let known = text.starts_with("cfg!") || text.starts_with("env!");
                    of_std |= known;
                    other |= !known;
                    return crate::walk::Visit::Skip;
                }
                "scoped_identifier" => return crate::walk::Visit::Skip,
                "identifier" => names.push(node_text(c, source)),
                _ => {}
            }
            crate::walk::Visit::Descend
        });
        if other {
            return false;
        }
        for name in names {
            let mut w = body.walk();
            let given = body.named_children(&mut w).find_map(|s| {
                let is = |p: Node<'_>| {
                    let text = node_text(p, source).trim_start_matches("mut ");
                    text == name || is_only_ok(text) && text.contains(name)
                };
                s.child_by_field_name("pattern")
                    .filter(|p| s.kind() == "let_declaration" && is(*p))
                    .and_then(|_| s.child_by_field_name("value"))
            });
            match given {
                Some(value) => all.push(value),
                None => return false,
            }
        }
    }
    of_std
}

/// The part of `n` that runs for any error of what it looks at: the block of
/// `if let Err(e) = refund(3) { … }`, and an arm `Err(e) => …`. That it gives
/// an error back is a long way to write `?`, whatever it makes of it, unless
/// it was a function of the tests that checked and returned it.
fn arm_of_errors<'t>(n: Node<'t>, source: &str, h: &FileHelpers) -> Option<Node<'t>> {
    let field = |f: &str| n.child_by_field_name(f);
    match n.kind() {
        "match_expression" if field("value").is_some_and(|v| checks_by_error(v, source, h)) => None,
        "match_block" | "match_expression" => None,
        "match_arm" => {
            let any = field("pattern").is_some_and(|p| is_any_error(p, source));
            any.then(|| field("value")).flatten()
        }
        "if_expression" => {
            let of = field("condition").filter(|c| c.kind() == "let_condition")?;
            let any = of
                .child_by_field_name("pattern")
                .is_some_and(|p| is_any_error(p, source));
            let checked = of
                .child_by_field_name("value")
                .is_some_and(|v| checks_by_error(v, source, h));
            (any && !checked).then(|| field("consequence")).flatten()
        }
        _ => None,
    }
}

/// Whether the function that `n` calls is one of the tests that checks
/// something by the error it returns: `left(6)`, `common::left(6)`.
fn checks_by_error(n: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    let n = match n.kind() {
        "await_expression" | "parenthesized_expression" => n.named_child(0).unwrap_or(n),
        _ => n,
    };
    if h.by_error.is_empty() || n.kind() != "call_expression" {
        return false;
    }
    let Some(f) = n.child_by_field_name("function") else {
        return false;
    };
    if !matches!(f.kind(), "identifier" | "scoped_identifier") {
        return false;
    }
    let text = node_text(f, source).trim();
    let text = ["self::", "crate::", "super::"]
        .iter()
        .fold(text, |t, p| t.strip_prefix(p).unwrap_or(t));
    match text.rsplit_once("::") {
        None => {
            let imported = || ["*", text].iter().any(|n| h.rust_modules.contains(*n));
            h.by_error.contains(text) || imported() && h.by_error.contains(&format!("::{text}"))
        }
        Some((of, name)) => {
            let of = of.split("::").next().unwrap_or(of);
            h.rust_modules.contains(of)
                && (h.by_error.contains(name) || h.by_error.contains(&format!("::{name}")))
        }
    }
}

/// `#[cfg(test)]`, or `#[cfg(all(test, unix))]`: what only the tests have.
/// Not `any(test, feature = "fakes")`, which others can have as well.
fn only_in_tests(attribute: &str) -> bool {
    let text: String = attribute.split_whitespace().collect();
    let Some(of) = text
        .strip_prefix("#[cfg(")
        .and_then(|t| t.strip_suffix(")]"))
    else {
        return false;
    };
    let all = of.strip_prefix("all(").and_then(|t| t.strip_suffix(')'));
    of == "test" || all.is_some_and(|all| all.split(',').next() == Some("test"))
}

/// Whether a module is for tests by its `cfg`: also one that a feature
/// `test-utils` has, but neither `attestation` nor `latest`.
fn names_tests(attribute: &str) -> bool {
    let text: String = attribute.split_whitespace().collect();
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    text.contains("cfg(")
        && !text.contains("not(test)")
        && words.any(|w| matches!(w, "test" | "tests" | "testing"))
}

/// Notes the functions of a file that check something by the error they
/// return, and the modules it has them from. A function of the code under
/// test returns its errors too: one that stands beside a module of tests is
/// none of theirs, and one that gives back more than that it held is taken
/// for the setup of a test.
pub(crate) fn note_errors(h: &mut FileHelpers, root: Node<'_>, source: &str) {
    if !source.contains("Err(") && !source.contains("mod ") && !source.contains("bail") {
        return;
    }
    let fam = crate::walk::Links::new(root);
    // `#[cfg(test)] mod tests { … }`, or `#[cfg(test)] fn same(…)` beside it.
    let has_tests = |n: Node<'_>| {
        matches!(n.kind(), "mod_item" | "function_item")
            && n.child_by_field_name("body").is_some()
            && {
                let mut before = fam.prev_sibling(n);
                let mut found = false;
                for _ in 0..8 {
                    let Some(b) = before.filter(|b| b.kind().contains("attribute")) else {
                        break;
                    };
                    found |= match n.kind() {
                        "function_item" => only_in_tests(node_text(b, source)),
                        _ => names_tests(node_text(b, source)),
                    };
                    before = fam.prev_sibling(b);
                }
                found
            }
    };
    let mut functions: Vec<(Node<'_>, bool)> = Vec::new();
    let mut any_module = false;
    crate::walk::preorder_with(root, false, |n, in_tests| {
        let in_tests = *in_tests || has_tests(n);
        any_module |= in_tests && n.kind() == "mod_item";
        let name = |n: Node<'_>| {
            let name = n.child_by_field_name("name");
            name.map(|c| node_text(c, source).trim().to_string())
        };
        match n.kind() {
            "function_item" => functions.push((n, in_tests)),
            "mod_item" => h.rust_modules.extend(name(n)),
            "macro_definition" if node_text(n, source).contains("return") => {
                h.by_error.extend(name(n).map(|n| format!("{n}!")));
            }
            _ => {}
        }
        Some(in_tests)
    });
    // `use common::{left, paid};`, `use common::*;`
    crate::walk::preorder(root, |n, _| {
        if n.kind() == "use_declaration" {
            let text = node_text(n, source);
            let parts = || {
                text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '*')))
                    .filter(|w| !w.is_empty())
            };
            let first = parts().find(|w| !matches!(*w, "pub" | "use" | "self" | "crate" | "super"));
            if first.is_some_and(|f| h.rust_modules.contains(f)) {
                let own: Vec<String> = parts().map(str::to_string).collect();
                h.rust_modules.extend(own);
            }
            return crate::walk::Visit::Skip;
        }
        crate::walk::Visit::Descend
    });
    // One that hands on the error of another checks by it: `left(6)?`. They
    // are read from both ends, as each may stand before the one it calls.
    let mut open: Vec<(String, Node<'_>)> = Vec::new();
    for (f, in_tests) in functions {
        let returns = f
            .child_by_field_name("return_type")
            .map_or("", |t| node_text(t, source));
        let nothing = returns.contains("Result<()") || returns.trim() == "TestResult";
        let (Some(name), Some(body)) =
            (f.child_by_field_name("name"), f.child_by_field_name("body"))
        else {
            continue;
        };
        if nothing && (in_tests || !any_module) {
            open.push((node_text(name, source).trim().to_string(), body));
        }
    }
    for _ in 0..4 {
        let before = open.len();
        open.reverse();
        open.retain(|(name, body)| {
            let found = gives_errors(*body, source, h);
            if found {
                h.by_error.insert(name.clone());
            }
            !found
        });
        if open.len() == before {
            break;
        }
    }
}

/// Whether a function returns an error by what it finds.
pub(crate) fn gives_errors(body: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    if !errors_in(body, source, h, &HashSet::new()).is_empty() {
        return true;
    }
    #[derive(Clone, Copy)]
    struct Ctx {
        branched: bool,
        hands_on: bool,
        smoke: bool,
        arm: Option<usize>,
    }
    let smoke = arms_of_smoke(body, source, h);
    let top = Ctx {
        branched: false,
        hands_on: false,
        smoke: false,
        arm: None,
    };
    let mut found = false;
    crate::walk::preorder_with(body, top, |n, ctx| {
        if matches!(
            n.kind(),
            "closure_expression" | "function_item" | "async_block"
        ) || found
        {
            return None;
        }
        let hands_on = ctx.hands_on || ctx.arm == Some(n.id());
        let of_smoke = ctx.smoke || smoke.contains(&n.id());
        found |= ctx.branched && !hands_on && !of_smoke && returns_err(n, source, h);
        let branches = matches!(n.kind(), "if_expression" | "match_expression");
        Some(Ctx {
            branched: ctx.branched || branches && !is_setup(n, body, source),
            hands_on: hands_on && !branches,
            smoke: of_smoke,
            arm: arm_of_errors(n, source, h).map(|a| a.id()),
        })
    });
    found
}

/// The errors that `body` gives back as its value, in a branch of it: `Err(…)`
/// at the end of a `match` arm or of an `if`, where that is the last thing in
/// the body or what a `return` returns, `ok_or(…)` of what a condition leaves,
/// and what a function of the tests returns that checks by it. A test fails
/// by them as it does by `return Err(…)`. One that is kept, dropped or the
/// value of a closure is none of them, and so is the error of the code that
/// is only handed on ([`arm_of_errors`]).
fn errors_given_back(body: Node<'_>, source: &str, h: &FileHelpers) -> HashSet<usize> {
    // `let run = || -> Result<(), String> { … }; run()`
    let mut closures = HashSet::new();
    crate::walk::preorder(body, |n, _| {
        if n.kind() == "let_declaration"
            && let Some(value) = n.child_by_field_name("value")
            && value.kind() == "closure_expression"
            && let (Some(of), Some(name)) = (
                value.child_by_field_name("body"),
                n.child_by_field_name("pattern"),
            )
            && gives_errors(of, source, h)
        {
            closures.insert(node_text(name, source));
            return crate::walk::Visit::Skip;
        }
        crate::walk::Visit::Descend
    });
    errors_in(body, source, h, &closures)
}

/// A method that is called, and what it is called on.
fn method_of<'t, 's>(n: Node<'t>, source: &'s str) -> Option<(&'s str, Node<'t>)> {
    let f = n
        .child_by_field_name("function")
        .filter(|f| n.kind() == "call_expression" && f.kind() == "field_expression")?;
    let name = source.get(f.child_by_field_name("field")?.byte_range())?;
    Some((name, f.child_by_field_name("value")?))
}

/// [`errors_given_back`], where the closures of the body that check something
/// by an error of theirs are known.
fn errors_in(
    body: Node<'_>,
    source: &str,
    h: &FileHelpers,
    closures: &HashSet<&str>,
) -> HashSet<usize> {
    let mut found = HashSet::new();
    let checks_by_error = |n: Node<'_>, source: &str, h: &FileHelpers| {
        let f = n.child_by_field_name("function");
        f.is_some_and(|f| closures.contains(node_text(f, source))) || checks_by_error(n, source, h)
    };
    let smoke = arms_of_smoke(body, source, h);
    let mut open = vec![(body, false)];
    // What a `return` returns, wherever it stands, and what `?` and
    // `.unwrap()` fail by.
    crate::walk::preorder(body, |n, _| {
        match n.kind() {
            "closure_expression" | "function_item" | "async_block" => {
                return crate::walk::Visit::Skip;
            }
            "return_expression" | "try_expression" => {
                open.extend(n.named_child(0).map(|v| (v, false)));
            }
            "call_expression" => {
                let on = method_of(n, source).filter(|(m, _)| matches!(*m, "unwrap" | "expect"));
                open.extend(
                    on.filter(|(_, on)| checks_by_error(*on, source, h))
                        .map(|(_, on)| (on, false)),
                );
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    let last = |n: Node<'_>| {
        let mut w = n.walk();
        n.named_children(&mut w)
            .filter(|c| !matches!(c.kind(), "line_comment" | "block_comment"))
            .last()
            .map(|c| c.id())
    };
    while let Some((n, branched)) = open.pop() {
        let mut w = n.walk();
        let arm = arm_of_errors(n, source, h).map(|a| a.id());
        // An error of the code, unless more is asked of it.
        let handed_on = |v: &Node<'_>| Some(v.id()) == arm && !asks_further(*v);
        match n.kind() {
            "block"
            | "unsafe_block"
            | "expression_statement"
            | "parenthesized_expression"
            | "else_clause" => {
                // `match … { … };` is dropped.
                if n.kind() == "expression_statement" && node_text(n, source).ends_with(';') {
                    continue;
                }
                // `let r = match … { … };`, and then `r`: what it was given.
                let end = last(n);
                let mut before = None;
                let mut end_at = None;
                for c in n.named_children(&mut w) {
                    if Some(c.id()) == end {
                        end_at = Some(c);
                    } else if !c.kind().ends_with("_comment") {
                        before = Some(c);
                    }
                }
                let kept = end_at
                    .filter(|e| e.kind() == "identifier")
                    .and_then(|e| Some((e, before.filter(|b| b.kind() == "let_declaration")?)))
                    .filter(|(e, b)| {
                        let name = b.child_by_field_name("pattern");
                        name.is_some_and(|p| node_text(p, source) == node_text(*e, source))
                    })
                    .and_then(|(_, b)| b.child_by_field_name("value"));
                open.extend(kept.or(end_at).map(|c| (c, branched)));
            }
            "if_expression" => {
                let ways = ["consequence", "alternative"];
                let ways = ways.iter().filter_map(|f| n.child_by_field_name(f));
                let decides = branched || !is_setup(n, body, source);
                open.extend(ways.filter(|v| !handed_on(v)).map(|c| (c, decides)));
            }
            // `break Err(…)` is its value.
            "loop_expression" => {
                crate::walk::preorder(n, |c, depth| {
                    if c.kind() == "break_expression" {
                        open.extend(c.named_child(0).map(|v| (v, true)));
                    }
                    match depth > 0 && matches!(c.kind(), "loop_expression" | "closure_expression")
                    {
                        true => crate::walk::Visit::Skip,
                        false => crate::walk::Visit::Descend,
                    }
                });
            }
            "match_expression" => {
                let checked =
                    (n.child_by_field_name("value")).is_some_and(|v| checks_by_error(v, source, h));
                if let Some(arms) = n.child_by_field_name("body") {
                    let values = arms.named_children(&mut w).filter_map(|a| {
                        let v = a.child_by_field_name("value")?;
                        let arm = arm_of_errors(a, source, h).filter(|_| !checked);
                        let asks = arm.is_none() || asks_further(v);
                        (asks && !smoke.contains(&v.id())).then_some(v)
                    });
                    open.extend(values.map(|v| (v, true)));
                }
            }
            "call_expression" => {
                if branched && is_err(n, source) || checks_by_error(n, source, h) {
                    found.insert(n.id());
                }
                let args = n.child_by_field_name("arguments");
                let closure = |i: usize| {
                    let c = args?.named_child(i)?;
                    c.child_by_field_name("body")
                        .filter(|_| c.kind() == "closure_expression")
                };
                match method_of(n, source) {
                    // `(left == 6).then_some(()).ok_or("wrong")`
                    Some(("ok_or" | "ok_or_else", on)) => {
                        let mut on = Some(on);
                        for _ in 0..32 {
                            let Some((name, next)) = on.and_then(|n| method_of(n, source)) else {
                                break;
                            };
                            if matches!(name, "filter" | "then" | "then_some" | "find" | "err") {
                                found.insert(n.id());
                                break;
                            }
                            on = Some(next);
                        }
                    }
                    // What it does with a value, and not with an error.
                    Some(("map_or" | "map_or_else", _)) => {
                        open.extend(closure(1).map(|b| (b, true)));
                    }
                    Some(("and_then" | "try_for_each", _)) => {
                        open.extend(closure(0).map(|b| (b, true)));
                    }
                    Some(("try_fold", _)) => open.extend(closure(1).map(|b| (b, true))),
                    // `left(6).map_err(|e| format!("case 1: {e}"))`
                    Some(("map_err" | "map" | "inspect_err" | "context" | "with_context", on)) => {
                        open.push((on, branched));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    found
}

/// Whether what is done with an error decides something by it.
fn asks_further(n: Node<'_>) -> bool {
    let mut n = n;
    for _ in 0..8 {
        match n.kind() {
            "if_expression" | "match_expression" => return true,
            "block" | "expression_statement" | "parenthesized_expression" => {
                let count = n.named_child_count();
                match count.checked_sub(1).and_then(|i| n.named_child(i as _)) {
                    Some(last) => n = last,
                    None => return false,
                }
            }
            _ => return false,
        }
    }
    false
}

/// `parse("x").unwrap_err()`, `.expect_err("…")`: fails the test unless the
/// code does. That a call succeeds (`.unwrap()`, `?`) is what every test of
/// it needs, and no check of what it does: a test with no more than that is a
/// smoke test. An error made of a literal says nothing about the code.
fn demands_an_error(node: Node<'_>, source: &str, literals: &HashSet<&str>) -> bool {
    let method = |n: Node<'_>| {
        let f = n
            .child_by_field_name("function")
            .filter(|f| n.kind() == "call_expression" && f.kind() == "field_expression")?;
        source.get(f.child_by_field_name("field")?.byte_range())
    };
    if !method(node).is_some_and(|name| matches!(name, "unwrap_err" | "expect_err")) {
        return false;
    }
    let mut on = node;
    for _ in 0..32 {
        let next = match on.kind() {
            "call_expression" => match on.child_by_field_name("function") {
                Some(f) if f.kind() == "generic_function" => f.child_by_field_name("function"),
                f => f,
            },
            "field_expression" => on.child_by_field_name("value"),
            "await_expression"
            | "try_expression"
            | "parenthesized_expression"
            | "reference_expression" => on.named_child(0),
            _ => break,
        };
        match next {
            Some(n) => on = n,
            None => break,
        }
    }
    let text = node_text(on, source);
    let own = matches!(text, "Err" | "Ok")
        || literals.contains(text)
        || ["std::", "core::", "Err::", "Ok::", "Result::"]
            .iter()
            .any(|p| text.starts_with(p));
    !on.kind().ends_with("_literal") && !own
}

/// Checks a library makes without an assertion's name: assert_cmd's
/// `cmd.assert().success()`, mockall's `m.expect_save().times(1)` (checked
/// when the mock drops), wiremock's `Mock::given(…).expect(1)` (the same),
/// trybuild's `t.compile_fail(…)`, and what only the libraries the file
/// names (`libs`) mean by it: mockito's bare `m.assert()`.
pub(crate) fn is_library_check(
    call: Node<'_>,
    source: &str,
    libs: &std::collections::BTreeSet<String>,
) -> bool {
    fn method<'t>(c: Node<'t>, source: &str) -> Option<(String, Node<'t>)> {
        let f = c
            .child_by_field_name("function")
            .filter(|f| f.kind() == "field_expression")?;
        let name = node_text(f.child_by_field_name("field")?, source);
        Some((name.to_string(), f.child_by_field_name("value")?))
    }
    let Some((name, receiver)) = method(call, source) else {
        // `quickcheck(prop as fn(i32) -> bool)`.
        return libs.contains("quickcheck")
            && call.child_by_field_name("function").is_some_and(|f| {
                matches!(
                    node_text(f, source),
                    "quickcheck" | "quickcheck::quickcheck"
                )
            });
    };
    let named = |libraries: &[&str]| libraries.iter().any(|l| libs.contains(*l));
    let on = method(receiver, source).map(|(n, _)| n).unwrap_or_default();
    let args = call
        .child_by_field_name("arguments")
        .map(|a| node_text(a, source).trim());
    match name.as_str() {
        "success" | "failure" | "code" | "interrupted" | "stdout" | "stderr" => on == "assert",
        // `times(0..)` holds whatever happens.
        "times" => on.starts_with("expect_") && args.is_some_and(bounds),
        // `Mock::given(…).respond_with(…).expect(1).mount(&server)`.
        "expect" if named(&["wiremock"]) => {
            args.is_some_and(bounds) && {
                let mut link = Some(receiver);
                let mut found = false;
                for _ in 0..8 {
                    let Some((n, on)) = link.and_then(|l| method(l, source)) else {
                        break;
                    };
                    found |= n == "respond_with";
                    link = Some(on);
                }
                found
            }
        }
        // trybuild and trycmd name the files to run.
        "compile_fail" | "pass" => args.is_some_and(|a| a.ends_with(".rs\")")),
        "case" if named(&["trycmd"]) => true,
        "quickcheck" => named(&["quickcheck"]),
        // assert_cmd's `cmd.assert()` alone checks nothing.
        "assert" => {
            args == Some("()") && named(&["mockito", "httpmock"]) && !named(&["assert_cmd"])
        }
        "assert_async" | "assert_hits" | "assert_hits_async" | "assert_calls"
        | "assert_calls_async" => named(&["mockito", "httpmock"]),
        "assert_eq" | "assert_debug_eq" => named(&["expect_test"]),
        _ => false,
    }
}

/// Whether a count (`(1)`, `(2..)`) can fail to hold: `(0..)` cannot.
fn bounds(args: &str) -> bool {
    let a: String = args.chars().filter(|c| !c.is_whitespace()).collect();
    !matches!(a.as_str(), "(0..)" | "(..)")
}

/// The libraries whose checks have names too common to go by alone.
pub(crate) const NAMED_LIBRARIES: &[&str] = &[
    "assert2",
    "assert_cmd",
    "expect_test",
    "httpmock",
    "mockito",
    "quickcheck",
    "trycmd",
    "wiremock",
];

/// Whether an attribute of a test checks what the test returns or that it
/// panics: `#[quickcheck]`, `#[test_case(5 => -5)]`,
/// `#[test_case(-1 => panics "negative")]`.
pub(crate) fn attribute_checks(attr: &str, returns: bool) -> bool {
    let case = attr
        .contains("test_case")
        .then(|| attr.rsplit_once("=>"))
        .flatten();
    (returns && (attr.contains("quickcheck") || case.is_some()))
        || case.is_some_and(|(_, expected)| expected.trim_start().starts_with("panics"))
}

/// A macro that keeps what it is given as tokens or text: an assertion in it
/// is not run there.
pub(crate) fn only_quotes(last: &str) -> bool {
    matches!(
        last,
        "quote" | "quote_spanned" | "parse_quote" | "stringify" | "concat" | "compile_error"
    )
}

/// Whether the value of `node` goes nowhere: `verify_that!(…);`,
/// `let _ = verify_that!(…);`.
fn is_dropped(node: Node<'_>, source: &str) -> bool {
    let line = source[..node.start_byte()]
        .rsplit([';', '{', '}'])
        .next()
        .unwrap_or("")
        .trim();
    source[node.end_byte()..].trim_start().starts_with(';')
        && (line.is_empty() || line.replace(' ', "") == "let_=")
}

/// `panic!(...)`, `unreachable!(...)`.
fn is_failing_macro(node: Node<'_>, source: &str) -> bool {
    node.kind() == "macro_invocation"
        && node.child_by_field_name("macro").is_some_and(|m| {
            let m = node_text(m, source).trim();
            matches!(m.rsplit("::").next().unwrap_or(m), "panic" | "unreachable")
        })
}

/// The assertions `node` itself makes (its descendants are counted
/// separately), reporting a tautological one.
fn assertions_at(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "macro_invocation"
        && let Some(macro_node) = node.child_by_field_name("macro")
    {
        let macro_name = node_text(macro_node, source);
        // `use checks::assert_eq;`: one of the project's may have that name.
        let own = h.verdict(node);
        let is_assert = own.as_ref().is_none_or(|v| v.guess)
            && matches!(
                macro_name,
                "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "debug_assert"
                    | "debug_assert_eq"
                    | "debug_assert_ne"
            );
        // A path-qualified or library assertion macro (`insta::assert_snapshot!`,
        // `assert_matches!`, `prop_assert_eq!`): its last segment says so.
        let last = macro_name.rsplit("::").next().unwrap_or(macro_name);
        let drops = own.map_or_else(|| h.macros_dropping.contains(last), |v| v.drops);
        // googletest's `verify_that!` returns the outcome: dropped, it
        // checks nothing.
        let library_assert = (crate::dataflow::helpers::rust_assertion_macro(last)
            && !h.hollow_macro_at(last, node))
            || (last.starts_with("verify_") && !is_dropped(node, source));
        // `ensure!(got == 3)` returns the error the test then fails with.
        let ensures = last == "ensure"
            && !node_text(node, source)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .contains("ensure!(true");
        // What a macro is given is tokens to the grammar: the branches of
        // `tokio::select!`, the body of `proptest!(|(c in 0..9)| {…})` and of
        // `insta::with_settings!({…}, {…})`.
        if !is_assert && !library_assert && !only_quotes(last) && !drops {
            let mut w = node.walk();
            for given in node
                .named_children(&mut w)
                .filter(|c| c.kind() == "token_tree")
            {
                let (checks, always) = super::decl::rust_token_assertions(given, source);
                count += checks;
                always_holds(&always, source, file, fn_name, out);
            }
        }
        let assert2 = matches!(last, "check" | "let_assert")
            && h.rust_libs.contains("assert2")
            && !h.hollow_macro_at(last, node);
        let library_assert = library_assert || assert2;
        if ensures {
            count += 1;
        }
        let property = last.starts_with("prop_assert");
        if !is_assert && !property && (h.macro_asserts_at(macro_name, node) || library_assert) {
            count += 1;
        }
        if is_assert || property {
            if is_tautological_rust_assert(node, source) {
                always_holds(&[node], source, file, fn_name, out);
            } else {
                count += 1;
            }
        }
    }

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
        && (h.asserts_at(node_text(func, source).trim(), node)
            || is_library_check(node, source, &h.rust_libs))
    {
        count += 1;
    }
    count
}

/// Reports the assertions `always` of a test, which hold whatever it does.
fn always_holds(always: &[Node<'_>], source: &str, file: &str, test: &str, out: &mut FileAnalysis) {
    for node in always {
        out.findings.push(make_finding(
            FindingKind::TautologicalAssertion,
            Severity::High,
            file,
            *node,
            test,
            format!("Tautological assertion in test `{test}` always passes"),
            source,
        ));
    }
}

fn is_tautological_rust_assert(node: Node<'_>, source: &str) -> bool {
    crate::dataflow::assertion::is_tautological(
        crate::dataflow::assertion::Family::Rust,
        node_text(node, source),
    )
}

fn is_empty_block(block: Node<'_>, source: &str) -> bool {
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        let kind = child.kind();
        if kind != "{" && kind != "}" && kind != "line_comment" && kind != "block_comment" {
            return false;
        }
    }
    let _ = source;
    true
}

fn collect_preceding_attributes<'t>(node: Node<'t>, fam: &Links<'t>, source: &str) -> Vec<String> {
    let mut attrs = Vec::new();
    let mut cur = fam.prev_sibling(node);
    while let Some(prev) = cur {
        match prev.kind() {
            "attribute_item" => attrs.push(node_text(prev, source).to_string()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        cur = fam.prev_sibling(prev);
    }
    attrs
}

fn has_cfg_test_attribute<'t>(node: Node<'t>, fam: &Links<'t>, source: &str) -> bool {
    collect_preceding_attributes(node, fam, source)
        .into_iter()
        .any(|attr| crate::language::rust_cfg_is_test(&attr))
}

/// True for a function in an `impl Trait for Type` block. The trait fixes
/// the method's signature, so an empty body is a choice the trait allows
/// (`fn flush(&self) {}` on a logger that never buffers), not a stub.
fn in_trait_impl<'t>(func: Node<'t>, fam: &Links<'t>) -> bool {
    fam.nearest(crate::walk::fact::RUST_IMPL_OR_FN, func, |n| {
        matches!(n.kind(), "impl_item" | "function_item" | "source_file")
    })
    .is_some_and(|n| n.kind() == "impl_item" && n.child_by_field_name("trait").is_some())
}

/// Whether `debug_assert!` and its like are all that a body with this many
/// assertions has; `Some(false)` where an `expect("…")` may be one, too.
fn checks_only_in_debug(body: Node<'_>, assertions: usize, source: &str) -> Option<bool> {
    if !node_text(body, source).contains("debug_assert") {
        return None;
    }
    let (mut debug, mut others, mut expects) = (0, false, false);
    crate::walk::preorder(body, |n, _| {
        if let Some(name) = n.child_by_field_name("macro") {
            let name = node_text(name, source).rsplit("::").next();
            let is_debug = name.is_some_and(|n| n.starts_with("debug_assert"));
            debug += usize::from(is_debug);
            others |= !is_debug && name.is_some_and(|n| n.contains("assert"));
        }
        expects |= n.kind() == "field_identifier"
            && matches!(node_text(n, source), "expect" | "expect_err" | "unwrap_err");
        crate::walk::Visit::Descend
    });
    (!others && (1..=debug).contains(&assertions)).then_some(!expects)
}
