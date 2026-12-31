use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::GoFile;
use crate::dataflow::go_tables::{Runs, Shared};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::{Visit, preorder};
use tree_sitter::Node;

/// The syntax rules over `root`, with `h`, the helpers the file sees.
pub(crate) fn analyze<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    let _names = super::decl::GoAliases::of(source);
    let names = super::decl::GoFileNames::new(root, source);
    let shared = Shared::new(root, source);
    let own = (root, std::cell::OnceCell::new());
    preorder(root, |node, _| {
        walk(
            node,
            &names,
            &shared,
            &own,
            source,
            file,
            is_test_file,
            h,
            out,
        )
    });
    let nothing_skips = &Parking {
        functions: &Default::default(),
        suite: None,
    };
    // What those have to say is known; only their places are asked for.
    let findings = out.findings.len();
    let body_of = |f: Node<'t>| f.child_by_field_name("body");
    for (f, body) in super::reading::others(root, source, body_of) {
        let suite = super::decl::go_suite_receiver(f, source, &h.go_suites);
        let names = names.of(f, source, suite, h);
        count_go_assertions(
            body,
            source,
            file,
            "",
            h,
            &names,
            &[],
            nothing_skips,
            &shared,
            out,
        );
    }
    out.findings.truncate(findings);
}

/// Reads one node; says whether to read its children.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    go_names: &super::decl::GoFileNames,
    shared: &Shared<'t, '_>,
    own: &(Node<'t>, std::cell::OnceCell<GoFile>),
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Visit {
    match node.kind() {
        "function_declaration" | "method_declaration" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let in_test_file = is_test_file || file.ends_with("_test.go");
            // A testify suite method (`func (s *MySuite) TestX()`) is a test
            // that `suite.Run` runs; `s` asserts.
            let suite_receiver = in_test_file
                .then(|| super::decl::go_suite_test_receiver(node, source, &h.go_suites))
                .flatten();
            let is_go_test = in_test_file
                && (suite_receiver.is_some() || super::decl::is_go_test(node, &fn_name, source))
                || file.ends_with("_test.go")
                    && node.kind() == "function_declaration"
                    && is_go_test_name(&fn_name, "Fuzz")
                    && fuzz_checks(node, source, h, &|| go_names.of(node, source, None, h));

            // `func ExampleRefund() { … // Output: 2 }`: `go test` runs it and
            // compares what it prints.
            if file.ends_with("_test.go")
                && node.kind() == "function_declaration"
                && is_go_test_name(&fn_name, "Example")
                && let Some(body) = node.child_by_field_name("body")
                && says_output(body, source)
                && let Some(sure) = crate::dataflow::prints_what_code_gives(
                    body,
                    source,
                    h,
                    own.1.get_or_init(|| GoFile::new(own.0, source)),
                    go_names.of(node, source, None, h),
                )
            {
                if !sure {
                    out.unsure_output.push(node.start_position().row + 1);
                }
                out.tests.push(TestCase {
                    only_stand_ins: false,
                    scope: Vec::new(),
                    titles: Vec::new(),
                    reported_as: Vec::new(),
                    requirement_ids: extract_requirement_ids(&fn_name),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions: 1,
                    skipped: false,
                    kind: crate::model::TestKind::Normal,
                });
                return Visit::Skip;
            }

            let useless = (in_test_file && fn_name == "TestMain")
                .then(|| super::go_main::useless(node, source))
                .flatten();
            if let Some(why) = useless {
                out.findings.push(make_finding(
                    FindingKind::AssertionlessTest,
                    Severity::High,
                    file,
                    node,
                    &fn_name,
                    why.to_string(),
                    source,
                ));
            }

            if is_go_test {
                let mut skipped = false;
                let mut assertions = 0;
                let suite_type = suite_receiver
                    .as_ref()
                    .and_then(|_| node.child_by_field_name("receiver")?.named_child(0))
                    .and_then(|r| r.child_by_field_name("type"))
                    .map(|t| node_text(t, source).trim().trim_start_matches('*').trim())
                    .map(|t| t.split('[').next().unwrap_or(t).trim());
                let run = suite_type
                    .map(|t| go_names.suite_test_run(t, &fn_name, h))
                    .unwrap_or_default();

                if let Some(body) = node.child_by_field_name("body") {
                    let mut receivers = go_test_handles(node, source);
                    if let Some(r) = &suite_receiver {
                        // `s.T().Skip()`.
                        receivers.push(format!("{r}.T()"));
                    }
                    // Only here, not on every system.
                    let mut here = false;
                    let parking = &Parking {
                        functions: go_names.parking(h),
                        suite: go_names.parked(h).zip(suite_type),
                    };
                    let mut why = has_go_skip_call(body, source, &receivers, parking).map(|by| {
                        match by {
                            Skip::Itself => format!("Go test `{fn_name}` invokes t.Skip"),
                            Skip::Helper(name) => {
                                here = go_names.skips_here(h, &name);
                                let helper = name.trim_start_matches('.');
                                format!(
                                    "Go test `{fn_name}` never runs: `{helper}`, which it calls, always skips"
                                )
                            }
                        }
                    });
                    // `func (s *PaySuite) SetupTest() { s.T().Skip() }`.
                    if why.is_none()
                        && let Some(hook) = &run.parks
                    {
                        here = go_names.skips_here(
                            h,
                            &format!(".{}", hook.name.rsplit('.').next().unwrap_or_default()),
                        );
                        let at = hook
                            .line
                            .map(|l| format!(" (line {l})"))
                            .unwrap_or_default();
                        why = Some(format!(
                            "Go test `{fn_name}` never runs: its set-up, `{}`{at}, always skips",
                            hook.name
                        ));
                    }
                    skipped = why.is_some();
                    if let Some(why) = why.filter(|_| !here) {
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
                    // A suite no `suite.Run` of the package names never runs.
                    // One file alone does not say.
                    let never_run = suite_type.filter(|_| {
                        !skipped && h.in_package && file.ends_with("_test.go") && !run.runs
                    });
                    if let Some(suite) = never_run {
                        skipped = true;
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            node,
                            &fn_name,
                            format!(
                                "Go test `{fn_name}` never runs: no `suite.Run` of the package is given `{suite}`"
                            ),
                            source,
                        ));
                    }
                    let idle = if skipped {
                        Vec::new()
                    } else {
                        skipped_subtests(body, source, &receivers, parking)
                    };
                    if !idle.is_empty() {
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            node,
                            &fn_name,
                            format!(
                                "Go test `{fn_name}` has {} subtest(s) that always invoke t.Skip",
                                idle.len()
                            ),
                            source,
                        ));
                    }
                    let names = go_names.of(node, source, suite_receiver.clone(), h);
                    assertions = count_go_assertions(
                        body, source, file, &fn_name, h, &names, &idle, parking, shared, out,
                    );
                    // Neither credited nor reported: it is not read, as before
                    // embedded suites were.
                    if assertions == 0 && !skipped && names.undecided {
                        return Visit::Skip;
                    }
                    // Nothing is checked beside what is skipped.
                    skipped |= !idle.is_empty() && assertions == 0;
                }

                if !skipped && assertions == 0 {
                    let says = |what: &str| node_text(node, source).contains(what);
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!(
                            "Go test `{fn_name}` has no non-tautological assertions{}",
                            if says(".Go(") && !says(".Wait()") {
                                "; what fails in a goroutine is seen only where the test waits for it, as with `wg.Wait()`"
                            } else {
                                ""
                            }
                        ),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    only_stand_ins: false,
                    scope: Vec::new(),
                    titles: Vec::new(),
                    reported_as: run.names,
                    requirement_ids: extract_requirement_ids(&fn_name),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped,
                    kind: crate::model::TestKind::Normal,
                });
                return Visit::Skip;
            }

            if !is_test_file {
                if super::common::is_mock_name(&fn_name) {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Production Go function `{fn_name}` appears to be a mock or stub"),
                        source,
                    ));
                }

                if let Some(body) = node.child_by_field_name("body") {
                    if is_empty_go_block(body)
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
                            format!("Go function `{fn_name}` has an empty body"),
                            source,
                        ));
                    } else {
                        // `func errNotImplemented() error` makes the error
                        // that others return.
                        let names_it = fn_name.to_lowercase().contains("implemented");
                        if !names_it
                            && super::only_says_unwritten(
                                body,
                                source,
                                &["errors.New(", "fmt.Errorf("],
                            )
                        {
                            out.findings.push(make_finding(
                                FindingKind::PlaceholderImpl,
                                Severity::Critical,
                                file,
                                node,
                                &fn_name,
                                format!("Go function `{fn_name}` only returns \"not implemented\""),
                                source,
                            ));
                        }
                        preorder(body, |n, _| {
                            prod_issues_at(n, source, file, &fn_name, out);
                            Visit::Descend
                        });
                    }
                }
                return Visit::Skip;
            }
        }
        _ => {}
    }
    Visit::Descend
}

/// Whether `go test` takes a function for one of its kind: `FuzzRefund`, but
/// not `Fuzzy`.
pub(crate) fn is_go_test_name(name: &str, kind: &str) -> bool {
    name.strip_prefix(kind)
        .is_some_and(|rest| !rest.starts_with(char::is_lowercase))
}

/// The fuzz targets of a file by their lines, and whether `go test` surely
/// runs what each checks: `f.Add` is one of its own statements, or one of a
/// loop over a list that is written out and not empty, or its directory in
/// `testdata/fuzz` has a file. And nothing before `f.Fuzz` may leave it or
/// skip it, a function that is given `f` included unless the file has it and
/// it skips nothing. What any other loop adds, only the results show.
pub(super) fn fuzz_targets(file: &super::ScannedFile) -> std::collections::BTreeMap<usize, bool> {
    let source = file.source.as_str();
    let mut out = std::collections::BTreeMap::new();
    let Ok(tree) = super::parse_guarded(crate::language::Language::Go, source) else {
        return out;
    };
    let lists = GoLists::of(tree.root_node(), source);
    // The functions that skip nothing.
    let mut harmless = std::collections::BTreeSet::new();
    preorder(tree.root_node(), |n, depth| {
        let name = n.child_by_field_name("name");
        if n.kind() == "function_declaration"
            && let Some((name, body)) = name.zip(n.child_by_field_name("body"))
            && !super::subtests::can_skip(node_text(body, source))
        {
            harmless.insert(node_text(name, source).trim());
        }
        match depth {
            0 => Visit::Descend,
            _ => Visit::Skip,
        }
    });
    preorder(tree.root_node(), |n, depth| {
        let name = n.child_by_field_name("name");
        if n.kind() == "function_declaration"
            && name.is_some_and(|name| is_go_test_name(node_text(name, source), "Fuzz"))
            && let Some(body) = n.child_by_field_name("body")
        {
            let given = go_param_names(n, source);
            let is = |s: Node<'_>, method: &str| {
                let call = node_text(s, source).trim();
                let of = |g: &String| call.strip_prefix(g.as_str());
                let rest = given.iter().find_map(of);
                rest.is_some_and(|r| r.starts_with(method))
            };
            let is_given = |args: Node<'_>| {
                let mut w = args.walk();
                let mut all = args.named_children(&mut w);
                all.any(|a| given.iter().any(|g| g == node_text(a, source).trim()))
            };
            let name = name.map_or("", |name| node_text(name, source).trim());
            let (mut seeded, mut runs) = (has_corpus(&file.abs_path, name), false);
            let mut local = std::collections::BTreeMap::new();
            let mut left = super::subtests::can_skip(node_text(body, source));
            for s in go_statements(body) {
                seeded |= !runs
                    && (is(s, ".Add(")
                        || lists
                            .looped(s, &local, source)
                            .is_some_and(|all| all.into_iter().any(|s| is(s, ".Add("))));
                declared(s, source, &mut local);
                runs |= is(s, ".Fuzz(");
                preorder(s, |n, _| {
                    left |= !runs
                        && match n.kind() {
                            "return_statement" | "goto_statement" => true,
                            "call_expression" => {
                                let part = |name| n.child_by_field_name(name);
                                let is_harmless = part("function").is_some_and(|f| {
                                    harmless.contains(node_text(f, source).trim())
                                });
                                !is_harmless && part("arguments").is_some_and(is_given)
                            }
                            _ => false,
                        };
                    Visit::Descend
                });
            }
            out.insert(n.start_position().row + 1, seeded && runs && !left);
        }
        match depth {
            0 => Visit::Descend,
            _ => Visit::Skip,
        }
    });
    out
}

/// Whether `go test` finds an input for the fuzz target `name` beside its
/// file: it reads each file in `testdata/fuzz/<name>`, whoever wrote it.
fn has_corpus(file: &std::path::Path, name: &str) -> bool {
    let dir = file.with_file_name("testdata").join("fuzz").join(name);
    let mut entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.any(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
}

/// The variables of a Go file that hold a list that is written out: by their
/// names, whether it has anything in it.
struct GoLists<'s> {
    global: std::collections::BTreeMap<&'s str, bool>,
    /// Given another value somewhere.
    changed: std::collections::BTreeSet<&'s str>,
}

impl<'s> GoLists<'s> {
    fn of(root: Node<'_>, source: &'s str) -> Self {
        let mut out = Self {
            global: std::collections::BTreeMap::new(),
            changed: std::collections::BTreeSet::new(),
        };
        if !source.contains("range ") {
            return out;
        }
        preorder(root, |n, depth| {
            if depth == 1 {
                declared(n, source, &mut out.global);
            }
            if n.kind() == "assignment_statement"
                && let Some(left) = n.child_by_field_name("left")
            {
                let mut w = left.walk();
                let names = left.named_children(&mut w);
                out.changed
                    .extend(names.map(|n| node_text(n, source).trim()));
            }
            Visit::Descend
        });
        out
    }

    /// The statements that `for … range` runs at least once, whatever they
    /// do: up to the first that may go on to the next or end the loop.
    fn looped<'t>(
        &self,
        statement: Node<'t>,
        local: &std::collections::BTreeMap<&'s str, bool>,
        source: &'s str,
    ) -> Option<Vec<Node<'t>>> {
        let range = statement
            .named_child(0)
            .filter(|n| statement.kind() == "for_statement" && n.kind() == "range_clause")?;
        let over = range.child_by_field_name("right")?;
        let has_any = match over.kind() {
            "identifier" => {
                let name = node_text(over, source).trim();
                let of = local.get(name).or_else(|| self.global.get(name));
                !self.changed.contains(name) && of.copied().unwrap_or(false)
            }
            _ => is_filled(over),
        };
        let body = statement.child_by_field_name("body").filter(|_| has_any)?;
        let leaves = |s: &Node<'_>| {
            let mut found = false;
            preorder(*s, |n, _| {
                found |= matches!(n.kind(), "break_statement" | "continue_statement");
                Visit::Descend
            });
            found
        };
        let all = go_statements(body).into_iter();
        Some(all.take_while(|s| !leaves(s)).collect())
    }
}

/// `[]int{1, 2}`: a list, a table or a map that is written out with something
/// in it.
fn is_filled(n: Node<'_>) -> bool {
    let body = n
        .child_by_field_name("body")
        .filter(|_| n.kind() == "composite_literal");
    body.is_some_and(|body| {
        let mut w = body.walk();
        body.named_children(&mut w).any(|n| n.kind() != "comment")
    })
}

/// Notes the variables that `n` declares: `seeds := …`, `var seeds = …`.
fn declared<'s>(
    n: Node<'_>,
    source: &'s str,
    lists: &mut std::collections::BTreeMap<&'s str, bool>,
) {
    let mut add = |left: Vec<Node<'_>>, right: Option<Node<'_>>| {
        let alone = left.len() == 1;
        let one = right.filter(|r| alone && r.named_child_count() == 1);
        let filled = one.and_then(|r| r.named_child(0)).is_some_and(is_filled);
        lists.extend(left.iter().map(|n| (node_text(*n, source).trim(), filled)));
    };
    match n.kind() {
        "short_var_declaration" => {
            let mut w = n.walk();
            let left = n.child_by_field_name("left");
            let left = left.map(|l| l.named_children(&mut w).collect());
            add(left.unwrap_or_default(), n.child_by_field_name("right"));
        }
        "var_declaration" => preorder(n, |n, _| {
            if n.kind() != "var_spec" {
                return Visit::Descend;
            }
            let mut w = n.walk();
            let left = n.children_by_field_name("name", &mut w).collect();
            add(left, n.child_by_field_name("value"));
            Visit::Skip
        }),
        _ => {}
    }
}

/// The statements of a block.
fn go_statements(body: Node<'_>) -> Vec<Node<'_>> {
    let mut w = body.walk();
    let all: Vec<Node<'_>> = body.named_children(&mut w).collect();
    match all[..] {
        [list] if list.kind() == "statement_list" => {
            let mut w = list.walk();
            list.named_children(&mut w).collect()
        }
        _ => all,
    }
}

/// Whether a fuzz target checks something: `f.Fuzz` is given a function that
/// can fail. Whether that runs with any input is asked of the results.
fn fuzz_checks(
    func: Node<'_>,
    source: &str,
    h: &FileHelpers,
    names: &dyn Fn() -> super::decl::GoTestNames,
) -> bool {
    let is_fuzz = |p: Node<'_>| node_text(p, source).contains("testing.F");
    let (Some(params), Some(body)) = (
        func.child_by_field_name("parameters"),
        func.child_by_field_name("body"),
    ) else {
        return false;
    };
    if !is_fuzz(params) {
        return false;
    }
    let given = go_param_names(func, source);
    let mut target = None;
    preorder(body, |n, _| {
        if n.kind() == "call_expression"
            && let Some(f) = n.child_by_field_name("function")
            && let Some((of, method)) = node_text(f, source).trim().rsplit_once('.')
            && method == "Fuzz"
            && given.iter().any(|g| g == of)
        {
            target = n
                .child_by_field_name("arguments")
                .and_then(|a| a.named_child(0))
                .filter(|a| a.kind() == "func_literal");
        }
        Visit::Descend
    });
    let Some(target) = target else {
        return false;
    };
    let names = names();
    let mut checks = false;
    preorder(target, |n, _| {
        if n.kind() == "call_expression"
            && let Some(f) = n.child_by_field_name("function")
            && let callee = node_text(f, source).trim()
        {
            checks = names.is_failure_call(callee)
                || names.is_assert_call(callee)
                || h.asserts_at(callee, n);
        }
        if checks { Visit::Stop } else { Visit::Descend }
    });
    checks
}

/// Whether the last comment in an example's body says what it prints. `go
/// test` only compiles an example without, and one that prints nothing says
/// nothing.
fn says_output(body: Node<'_>, source: &str) -> bool {
    let mut group: Vec<Node<'_>> = Vec::new();
    preorder(body, |n, _| {
        if n.kind() == "comment" {
            let follows = group
                .last()
                .is_some_and(|l| l.end_position().row + 1 >= n.start_position().row);
            // Code between two lines of comments parts them.
            let alone = group.last().is_some_and(|l| {
                source
                    .get(l.end_byte()..n.start_byte())
                    .is_some_and(|t| t.trim().is_empty())
            });
            if !(follows && alone) {
                group.clear();
            }
            group.push(n);
        }
        Visit::Descend
    });
    let text = group.iter().map(|n| {
        let t = node_text(*n, source).trim();
        let t = t.strip_prefix("//").unwrap_or(t);
        let t = t.strip_prefix("/*").unwrap_or(t);
        t.strip_suffix("*/").unwrap_or(t).to_string() + "\n"
    });
    let text = text.collect::<String>().to_lowercase();
    let text = text.trim_start();
    let text = text
        .strip_prefix("unordered ")
        .unwrap_or(text)
        .strip_prefix("output:");
    text.is_some_and(|expected| !expected.trim().is_empty())
}

/// Reports a placeholder panic or a swallowed error at one node of a
/// production function body.
fn prod_issues_at(node: Node<'_>, source: &str, file: &str, fn_name: &str, out: &mut FileAnalysis) {
    match node.kind() {
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function")
                && node_text(func, source).trim() == "panic"
                && contains_placeholder_phrase(node_text(node, source))
            {
                out.findings.push(make_finding(
                    FindingKind::PlaceholderImpl,
                    Severity::Critical,
                    file,
                    node,
                    fn_name,
                    format!("Placeholder panic() found in `{fn_name}`"),
                    source,
                ));
            }
        }
        "if_statement" => {
            if let Some(cond) = node.child_by_field_name("condition")
                && node_text(cond, source)
                    .replace(' ', "")
                    .contains("err!=nil")
                && let Some(consequence) = node.child_by_field_name("consequence")
                && is_empty_go_block(consequence)
                && !super::has_explanatory_comment(consequence, source)
            {
                out.findings.push(make_finding(
                    FindingKind::SwallowedError,
                    Severity::Medium,
                    file,
                    node,
                    fn_name,
                    format!("Empty `if err != nil {{}}` block in `{fn_name}` swallows error"),
                    source,
                ));
            }
        }
        _ => {}
    }
}

/// The names of a function's parameters (`t` in `func TestX(t *testing.T)`).
fn go_param_names(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(params) = func.child_by_field_name("parameters") {
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            let mut pc = p.walk();
            for n in p.children_by_field_name("name", &mut pc) {
                names.push(node_text(n, source).to_string());
            }
        }
    }
    names
}

/// The test's handles: its parameters, the parameters of nested function
/// literals typed `*testing.T`, `*testing.B`, `*testing.F` or `testing.TB`
/// (`t.Run("case", func(st *testing.T) { .. })`), and locals bound from a
/// handle (`tb := testing.TB(t)`, `tt := t`).
fn go_test_handles(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = go_param_names(func, source);
    if let Some(body) = func.child_by_field_name("body") {
        collect_go_handles(body, source, &mut names);
    }
    names
}

/// The names in a Go function of a test that is certain to be run by `go test`:
/// what it is given as one, its suite's `s.T()`, and other names for those.
pub(super) fn go_real_handles(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = super::decl::go_testing_names(func, source);
    if let Some(r) = func
        .child_by_field_name("receiver")
        .and_then(|r| r.named_child(0)?.child_by_field_name("name"))
    {
        names.push(format!("{}.T()", node_text(r, source).trim()));
    }
    collect_go_handles(func, source, &mut names);
    names
}

/// The names a test fails through: its handles, what another library makes
/// of one (`c := qt.New(t)`), and a suite's receiver.
pub(crate) fn failing_handles(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = go_test_handles(func, source);
    if let Some(r) = func
        .child_by_field_name("receiver")
        .and_then(|r| r.named_child(0))
        .and_then(|d| d.child_by_field_name("name"))
    {
        names.push(node_text(r, source).trim().to_string());
    }
    if let Some(body) = func.child_by_field_name("body") {
        preorder(body, |n, _| {
            if n.kind() == "short_var_declaration"
                && let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                )
            {
                let made: String = node_text(r, source)
                    .chars()
                    .take(80)
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let from_handle = made
                    .split_once(".New(")
                    .and_then(|(_, a)| a.strip_suffix(')'))
                    .is_some_and(|a| names.iter().any(|n| n == a));
                if from_handle {
                    names.push(node_text(l, source).trim().to_string());
                }
            }
            Visit::Descend
        });
    }
    names
}

fn collect_go_handles(body: Node<'_>, source: &str, names: &mut Vec<String>) {
    // Named nodes only, as `named_children` would descend.
    preorder(body, |node, depth| {
        if depth > 0 && !node.is_named() {
            return Visit::Skip;
        }
        go_handles_at(node, source, names);
        Visit::Descend
    });
}

fn go_handles_at(node: Node<'_>, source: &str, names: &mut Vec<String>) {
    match node.kind() {
        "func_literal" => {
            if let Some(params) = node.child_by_field_name("parameters") {
                let mut c = params.walk();
                for p in params.named_children(&mut c) {
                    let ty = p
                        .child_by_field_name("type")
                        .map(|t| node_text(t, source).replace(' ', ""))
                        .unwrap_or_default();
                    if ty == "*testing.B" || super::decl::is_go_handle_type(&ty, source) {
                        let mut pc = p.walk();
                        for n in p.children_by_field_name("name", &mut pc) {
                            names.push(node_text(n, source).to_string());
                        }
                    }
                }
            }
        }
        "short_var_declaration" | "assignment_statement" => {
            let right = node
                .child_by_field_name("right")
                .map(|r| node_text(r, source).replace(' ', ""))
                .unwrap_or_default();
            let inner = right
                .strip_prefix("testing.TB(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(&right);
            if names.iter().any(|n| n == inner)
                && let Some(left) = node.child_by_field_name("left")
            {
                let text = node_text(left, source).trim().to_string();
                if !text.contains(',') {
                    names.push(text);
                }
            }
        }
        _ => {}
    }
}

/// Whether `receiver` is the test's own handle: one of its parameters, or a
/// suite's `s.T()`. `lexer.Skip()` on a production value is not a skip.
fn is_go_test_handle(receiver: &str, params: &[String]) -> bool {
    params.iter().any(|p| p == receiver) || receiver.ends_with(".T()") || receiver == "T()"
}

/// The function literals of a test body that are subtests: given to `t.Run`,
/// or kept in a variable or a row of a table and given a `*testing.T`. A skip
/// in one is the skip of what runs it, and its siblings still run. One that is
/// called where it stands (`func(t *testing.T) {…}(t)`) is the body's own.
#[derive(Default)]
struct Literals {
    called: std::collections::HashSet<usize>,
    run: std::collections::HashSet<usize>,
}

impl Literals {
    /// The body of `node`, if it is such a value. Asked in document order.
    fn body<'t>(&mut self, node: Node<'t>, source: &str) -> Option<Node<'t>> {
        match node.kind() {
            "call_expression" => {
                let mut f = node.child_by_field_name("function")?;
                while f.kind() == "parenthesized_expression" {
                    f = f.named_child(0)?;
                }
                if f.kind() == "func_literal" {
                    self.called.insert(f.id());
                }
                let method = f.child_by_field_name("field");
                if method.is_some_and(|m| node_text(m, source) == "Run") {
                    let args = node.child_by_field_name("arguments")?;
                    let mut w = args.walk();
                    let given = args.named_children(&mut w);
                    self.run
                        .extend(given.filter(|a| a.kind() == "func_literal").map(|a| a.id()));
                }
                None
            }
            "func_literal" if !self.called.contains(&node.id()) => {
                let parameters = node.child_by_field_name("parameters")?;
                let mut w = parameters.walk();
                let takes_a_test = parameters
                    .named_children(&mut w)
                    .any(|p| super::subtest_checks::is_handle(p, source));
                (takes_a_test || self.run.contains(&node.id()))
                    .then(|| node.child_by_field_name("body"))
                    .flatten()
            }
            _ => None,
        }
    }
}

/// The helpers that skip whatever they are given, and a suite with its own.
struct Parking<'h> {
    functions: &'h std::collections::BTreeSet<String>,
    suite: Option<(&'h super::parked::Parked, &'h str)>,
}

impl Parking<'_> {
    /// Whether this always skips: a function, or `.need` of the suite.
    fn has(&self, name: &str) -> bool {
        match name.strip_prefix('.') {
            Some(method) => {
                (self.suite).is_some_and(|(all, suite)| all.method_parks(suite, method))
            }
            None => self.functions.contains(name),
        }
    }
}

/// The bodies of the subtests that always skip, given to `t.Run` or in a
/// table. Their siblings still run.
fn skipped_subtests(
    body: Node<'_>,
    source: &str,
    receivers: &[String],
    parking: &Parking<'_>,
) -> Vec<(usize, usize)> {
    let mut skipped = Vec::new();
    let mut literals = Literals::default();
    // A closure that has a name, and the names that are used whatever
    // happens: `later := func(t *testing.T) { t.Skip() }` skips nothing while
    // `if runtime.GOOS != "linux" { later(t) }` is all that calls it.
    let mut named: std::collections::HashMap<usize, &str> = Default::default();
    let always = std::cell::OnceCell::new();
    let is_run = |name: &str| {
        let always = always.get_or_init(|| {
            let mut used: std::collections::HashMap<&str, usize> = Default::default();
            preorder(body, |n, _| {
                if is_go_branch(n) {
                    return Visit::Skip;
                }
                if n.kind() == "identifier" {
                    *used.entry(node_text(n, source)).or_default() += 1;
                }
                Visit::Descend
            });
            used
        });
        // Once where it is declared.
        always.get(name).is_some_and(|uses| *uses > 1)
    };
    preorder(body, |node, _| {
        if let Some(name) = (node.child_by_field_name("left"))
            .filter(|_| node.kind() == "short_var_declaration")
            .and_then(|l| l.named_child(0))
            && let Some(value) = (node.child_by_field_name("right")).and_then(|r| r.named_child(0))
            && value.kind() == "func_literal"
        {
            named.insert(value.id(), node_text(name, source));
        }
        if named.get(&node.id()).is_some_and(|name| !is_run(name)) {
            return Visit::Skip;
        }
        if let Some(sub) = literals.body(node, source)
            && has_go_skip_call(sub, source, receivers, parking).is_some()
        {
            skipped.push((sub.start_byte(), sub.end_byte()));
            return Visit::Skip;
        }
        // As for the test itself: not behind a condition.
        if is_go_branch(node) {
            return Visit::Skip;
        }
        Visit::Descend
    });
    skipped
}

/// A node whose children run only sometimes. `if true { t.Skip() }` is no
/// condition.
fn is_go_branch(node: Node<'_>) -> bool {
    match node.kind() {
        "if_statement" => node
            .child_by_field_name("condition")
            .is_none_or(|c| c.kind() != "true"),
        // `switch { default: t.Skip() }` is none either.
        "expression_switch_statement" | "type_switch_statement" | "select_statement" => {
            let mut w = node.walk();
            node.named_children(&mut w)
                .any(|c| c.kind().ends_with("_case") && c.kind() != "default_case")
        }
        _ => false,
    }
}

/// How a Go test skips: by itself, or through a helper it hands its `t`.
enum Skip {
    Itself,
    Helper(String),
}

/// How the test body always skips, if it does, a subtest's own skip aside. A
/// skip inside an `if`, `switch` or `select` (`if runtime.GOOS == "windows" {
/// t.Skip(...) }`) guards an environment; the test runs everywhere else.
/// `parking` are the helpers that skip whatever they are given.
fn has_go_skip_call(
    body: Node<'_>,
    source: &str,
    receivers: &[String],
    parking: &Parking<'_>,
) -> Option<Skip> {
    let mut found = None;
    let mut literals = Literals::default();
    preorder(body, |node, _| {
        if is_go_branch(node) || literals.body(node, source).is_some() {
            return Visit::Skip;
        }
        if node.kind() == "call_expression"
            && let Some(func) = node.child_by_field_name("function")
        {
            let fn_txt = node_text(func, source).trim();
            if let Some((receiver, method)) = fn_txt.rsplit_once('.')
                && crate::packs::is_skip("go", method)
                && is_go_test_handle(receiver.trim(), receivers)
            {
                found = Some(Skip::Itself);
                return Visit::Stop;
            }
        }
        Visit::Descend
    });
    if found.is_none() && (parking.suite.is_some() || !parking.functions.is_empty()) {
        found = super::parked::go_way(body, source, receivers)
            .into_iter()
            .find(|name| parking.has(name))
            .map(|name| Skip::Helper(name.to_string()));
    }
    found
}

/// The assertions of a test body, those of the `skipped` subtests aside.
#[allow(clippy::too_many_arguments)]
fn count_go_assertions<'t>(
    body: Node<'t>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    names: &super::decl::GoTestNames,
    skipped: &[(usize, usize)],
    parking: &Parking<'_>,
    shared: &Shared<'t, '_>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let inert = super::inert::Inert::of(body, source, crate::dataflow::assertion::Family::Go, h);
    let unverified = unverified_mocks(body, source);
    let own = own_names(body, source);
    let tables = crate::dataflow::go_tables::GoTables::new(body, source);
    let live = |n: Node<'_>| !inert.covers(n);
    preorder(body, |node, _| {
        // In document order.
        if skipped
            .binary_search(&(node.start_byte(), node.end_byte()))
            .is_ok()
        {
            return Visit::Skip;
        }
        if node.kind() == "func_literal" && tables.never_runs(node, &live) {
            return Visit::Skip;
        }
        let here = go_assertions_at(
            node,
            source,
            file,
            fn_name,
            h,
            names,
            &unverified,
            &own,
            out,
        ) + tables
            .values(node, &live)
            .into_iter()
            .filter(|(f, runs)| {
                let name = node_text(*f, source);
                // `s.Run("a", s.need)`
                let of_suite = names
                    .suites
                    .iter()
                    .find_map(|s| name.strip_prefix(s.as_str()));
                !of_suite.is_some_and(|m| m.starts_with('.') && parking.has(m))
                    && !own.contains(name)
                    && h.asserts_as_value(name, *f, *runs == Ok(Runs::Yes))
            })
            .count();
        count += inert.credit(node, here);
        Visit::Descend
    });
    // `for _, c := range cases { t.Run(c.name, c.run) }`, of a table that
    // stands beside the test.
    count
        + tables.of_file(shared, &own, &live, &|f, runs| match f.kind() {
            "func_literal" => literal_asserts(f, source, h, parking),
            _ => h.asserts_as_value(node_text(f, source), f, runs),
        })
}

/// Whether a function literal of the file asserts, and does not skip.
fn literal_asserts(f: Node<'_>, source: &str, h: &FileHelpers, parking: &Parking<'_>) -> bool {
    use crate::dataflow::{assertion::Family, helpers};
    let Some(body) = f.child_by_field_name("body") else {
        return false;
    };
    let handles = super::decl::go_testing_names(f, source);
    let fails = |c: Node<'_>| {
        c.kind() == "call_expression"
            && helpers::go_callee(c, source).is_some_and(|f| {
                let callee = node_text(f, source).trim();
                helpers::go_call_fails(callee, source, &h.go_checks, &handles)
                    || h.asserts_at(callee, c)
            })
    };
    has_go_skip_call(body, source, &handles, parking).is_none()
        && helpers::asserts_beyond_tautology(body, source, Family::Go, &fails, &|_| true)
}

/// The names a test body declares itself: a closure `check := func…` there
/// is what `check(t)` calls, not the package's function of that name.
fn own_names<'s>(body: Node<'_>, source: &'s str) -> std::collections::BTreeSet<&'s str> {
    let mut own = std::collections::BTreeSet::new();
    preorder(body, |n, _| {
        let bound = match n.kind() {
            "short_var_declaration" | "range_clause" => n.child_by_field_name("left"),
            "var_spec" | "parameter_declaration" => Some(n),
            _ => None,
        };
        if let Some(b) = bound {
            let mut w = b.walk();
            own.extend(
                b.named_children(&mut w)
                    .filter(|c| c.kind() == "identifier")
                    .map(|c| node_text(c, source)),
            );
        }
        Visit::Descend
    });
    own
}

/// Whether `.AnyTimes()`, `.Maybe()` or `.MinTimes(0)` is chained on `expectation`.
pub(super) fn allows_no_call(expectation: Node<'_>, source: &str) -> bool {
    let called = |call: Node<'_>| {
        call.child_by_field_name("function")
            .and_then(|f| f.child_by_field_name("field"))
            .map(|f| node_text(f, source))
    };
    let mut cur = expectation.parent();
    while let Some(n) = cur {
        match n.kind() {
            "selector_expression" => {
                if n.child_by_field_name("field")
                    .is_some_and(|f| matches!(node_text(f, source), "AnyTimes" | "Maybe"))
                {
                    return true;
                }
            }
            "call_expression" => {
                if node_text(n, source).ends_with("(0)") && called(n) == Some("MinTimes") {
                    return true;
                }
            }
            _ => return false,
        }
        cur = n.parent();
    }
    false
}

/// The mocks a test makes itself as plain values (`m := &MockStore{}`) and
/// never asks about: without a constructor that takes the test handle or a
/// controller, only `AssertExpectations` would check them.
fn unverified_mocks<'s>(body: Node<'_>, source: &'s str) -> std::collections::BTreeSet<&'s str> {
    let mut made = std::collections::BTreeSet::new();
    if node_text(body, source).contains("AssertExpectations") {
        return made;
    }
    preorder(body, |n, _| {
        if n.kind() == "short_var_declaration"
            && let (Some(l), Some(r)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            )
            && l.named_child_count() == 1
            && let Some(value) = r.named_child(0)
        {
            let text = node_text(value, source);
            if value.kind() == "composite_literal"
                || (value.kind() == "unary_expression" && text.starts_with('&'))
                || text.starts_with("new(")
            {
                made.insert(node_text(l, source).trim());
            }
        }
        Visit::Descend
    });
    made
}

/// The assertions `node` itself makes, reporting a tautological one.
#[allow(clippy::too_many_arguments)]
fn go_assertions_at(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    names: &super::decl::GoTestNames,
    unverified: &std::collections::BTreeSet<&str>,
    own: &std::collections::BTreeSet<&str>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "call_expression"
        && let Some(func) = crate::dataflow::helpers::go_callee(node, source)
    {
        let fn_txt = node_text(func, source).trim();
        let is_testing_failure = names.is_failure_call(fn_txt);
        let is_assert_lib = names.is_assert_call(fn_txt)
            // `assert := fake{}` is what the project says it is.
            && h.verdict(node).is_none_or(|v| v.asserts);
        let first_arg = node
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(0))
            .map(|a| node_text(a, source));
        // `assert.Equal(&testing.T{}, …)` fails a test that nobody runs.
        if first_arg.is_some_and(|a| names.is_fake(a)) {
            return 0;
        }

        // gomock: the controller fails the test when the expectation is not
        // met (`m.EXPECT().Save(x).Times(1)`).
        // `AnyTimes()` allows none, so it expects nothing.
        let expects = func.kind() == "selector_expression"
            && func
                .child_by_field_name("operand")
                .and_then(|o| o.child_by_field_name("function"))
                .and_then(|f| f.child_by_field_name("field"))
                .is_some_and(|f| node_text(f, source) == "EXPECT")
            && !fn_txt
                .split_once('.')
                .is_some_and(|(mock, _)| unverified.contains(mock.trim()))
            && !allows_no_call(node, source);
        // `m := mocks.NewStore(t)`, `m.On("Save", x)`: mockery's constructor
        // has the mock checked when the test ends.
        let on_checked_mock = fn_txt
            .strip_suffix(".On")
            .is_some_and(|m| names.is_checked_mock(m.trim()))
            && !allows_no_call(node, source);
        if is_testing_failure
            || expects
            || on_checked_mock
            || names.is_mock_check(fn_txt, node, source)
            || (!own.contains(fn_txt)
                && (!names.is_t_run(fn_txt) || h.verdict(node).is_some())
                && h.asserts_at(fn_txt, node))
            || (is_library_check(fn_txt, source)
                && !crate::dataflow::assertion::is_tautological(
                    crate::dataflow::assertion::Family::Go,
                    &as_testify(node_text(node, source)),
                ))
            || (names.is_suite_run(fn_txt, first_arg) && !names.runs_no_test(node, source))
        {
            count += 1;
        } else if is_assert_lib {
            let full = node_text(node, source);
            if crate::dataflow::assertion::is_tautological(
                crate::dataflow::assertion::Family::Go,
                &names.canonical_assert_text(full),
            ) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    fn_name,
                    format!("Tautological assertion `{full}` in `{fn_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
        }
    }

    count
}

/// `td.CmpTrue(t, ok)` and `be.True(t, ok)` as testify has them.
fn as_testify(call: &str) -> String {
    let compact: String = call.chars().filter(|c| !c.is_whitespace()).collect();
    match compact.strip_prefix("td.Cmp") {
        Some(rest) if rest.starts_with('(') => format!("assert.Equal{rest}"),
        Some(rest) => format!("assert.{rest}"),
        None => match compact.strip_prefix("be.") {
            Some(rest) => format!("assert.{rest}"),
            None => compact,
        },
    }
}

/// Gomega's `Expect(x).To(…)` and `Eventually(f).Should(…)`, on the package
/// or on a `NewWithT(t)`, and GoConvey's `So(x, …)`. `Expect(x)` alone
/// checks nothing.
pub(crate) fn is_library_check(callee: &str, source: &str) -> bool {
    let compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
    // Imports come before the first function.
    let imports = |library: &str| {
        let end = source.find("\nfunc ").unwrap_or(source.len());
        source[..end].contains(library)
    };
    if compact == "So" || compact.ends_with(".So") {
        return imports("goconvey");
    }
    if let Some((on, method)) = compact.rsplit_once('.') {
        let library = match (on, method) {
            ("golden", m) if m.starts_with("Assert") => "gotest.tools",
            ("snaps", m) if m.starts_with("Match") => "go-snaps",
            ("approvals", m) if m.starts_with("Verify") => "go-approval-tests",
            ("qt", "Assert" | "Check") => "quicktest",
            ("goleak", "VerifyNone") => "go.uber.org/goleak",
            ("testscript", "Run" | "RunT") => "go-internal/testscript",
            ("analysistest", m) if m.starts_with("Run") => "go/analysis/analysistest",
            (on, m) if (on == "td" || on.starts_with("td.")) && m.starts_with("Cmp") => {
                "go-testdeep"
            }
            ("autogold", "Equal" | "ExpectFile") => "autogold",
            (on, "Equal") if on.starts_with("autogold.") => "autogold",
            ("be", m) if !m.starts_with("Debug") && m != "Relaxed" => "carlmjohnson/be",
            (_, "SnapshotT") => "cupaloy",
            (_, "Assert" | "AssertJson" | "AssertXml" | "AssertWithTemplate") => "goldie",
            // `e.GET("/x").Expect().Status(200)`, `resp.Status(200)`.
            (_, "Status" | "StatusRange" | "StatusList" | "NoContent") => "httpexpect",
            (on, m) if on.contains(".Expect()") && httpexpect_checks(m) => "httpexpect",
            _ => "",
        };
        if !library.is_empty() {
            return imports(library);
        }
    }
    let Some((on, "To" | "ToNot" | "NotTo" | "Should" | "ShouldNot")) = compact.rsplit_once('.')
    else {
        return false;
    };
    // The calls of the chain: `NewWithT(t).Expect(x)`.
    let (mut depth, mut from, mut quote) = (0usize, 0, None);
    for (i, c) in on.char_indices() {
        match (quote, c) {
            (Some(q), _) => {
                if c == q && !on[..i].ends_with('\\') {
                    quote = None;
                }
            }
            (None, '"' | '`' | '\'') => quote = Some(c),
            (None, '(') => {
                let name = on[from..i].rsplit('.').next().unwrap_or("");
                if depth == 0
                    && (matches!(
                        name,
                        "Expect"
                            | "Ω"
                            | "ExpectWithOffset"
                            | "Eventually"
                            | "EventuallyWithOffset"
                            | "Consistently"
                            | "ConsistentlyWithOffset"
                    ) || (name == "expect" && imports("gomega")))
                {
                    return true;
                }
                depth += 1;
            }
            (None, ')') => {
                depth = depth.saturating_sub(1);
                from = i + 1;
            }
            _ => {}
        }
    }
    false
}

/// The methods of httpexpect that check what they are called on; the others
/// (`Object()`, `Value("id")`, `Raw()`) lead to it.
fn httpexpect_checks(method: &str) -> bool {
    matches!(
        method,
        "JSON" | "Gt" | "Ge" | "Lt" | "Le" | "ConsistsOf" | "Every" | "Schema"
    ) || [
        "Is",
        "NotIs",
        "Equal",
        "NotEqual",
        "Contain",
        "NotContain",
        "Has",
        "NotHas",
        "InRange",
        "NotInRange",
        "InDelta",
        "NotInDelta",
        "InList",
        "NotInList",
        "Match",
        "NotMatch",
        "Empty",
        "NotEmpty",
        "True",
        "False",
        "Null",
        "NotNull",
    ]
    .iter()
    .any(|p| method.starts_with(p))
}

fn is_empty_go_block(block: Node<'_>) -> bool {
    if block.kind() != "block" {
        return false;
    }
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        let kind = child.kind();
        if kind != "{" && kind != "}" && kind != "comment" {
            return false;
        }
    }
    true
}
