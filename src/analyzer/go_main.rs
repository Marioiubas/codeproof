//! What Go's `TestMain` does with the tests: the process passes when it ends
//! with 0, whether or not a test ran or failed. Read from the statements that
//! run (a `m.Run()` below a `return`, or in a comment, is none).

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::HashSet;
use tree_sitter::Node;

const NEVER_RUNS: &str = "`TestMain` never calls `m.Run`: no test of the package runs";
const DROPS: &str = "`TestMain` exits 0 whatever `m.Run` returns: no test of the package can fail";

/// Why no test of the package can fail with this `TestMain`.
pub(super) fn useless(main: Node<'_>, source: &str) -> Option<&'static str> {
    let params = main.child_by_field_name("parameters")?;
    if !node_text(params, source).contains("testing.M") {
        return None;
    }
    let live = Live::of(main, source)?;
    let m = parameter(main, 0, source)?;
    if !live.uses(m) {
        return Some(NEVER_RUNS);
    }
    // Handed on (`os.Exit(run(m))`), it is run there, if it is.
    let (mut handed, mut unread) = (Vec::new(), false);
    for c in &live.calls {
        let Some(at) = argument(*c, m, source) else {
            continue;
        };
        let f = c
            .child_by_field_name("function")
            .and_then(|f| declared(main, node_text(f, source), source));
        let reads = |f| {
            parameter(f, at, source).is_some_and(|p| Live::of(f, source).is_none_or(|l| l.uses(p)))
        };
        if f.is_none_or(reads) {
            handed.push((*c, f));
        } else {
            unread = true;
        }
    }
    let runs: Vec<Node<'_>> = live
        .calls
        .iter()
        .copied()
        .filter(|c| is_run(*c, m, source))
        .collect();
    // What names `m` in no call that is read here may still run it.
    if runs.is_empty() && handed.is_empty() {
        return unread.then_some(NEVER_RUNS);
    }
    let exits_0 = live.last_exit.is_some_and(|e| {
        e.child_by_field_name("arguments")
            .is_some_and(|a| node_text(a, source).replace(char::is_whitespace, "") == "(0)")
    });
    // A helper that ends the process itself has the last word.
    let ends_it = handed.iter().any(|(_, f)| {
        f.is_none_or(|f| {
            Live::of(f, source).is_some_and(|l| {
                l.calls
                    .iter()
                    .filter_map(|c| c.child_by_field_name("function"))
                    .any(|c| ends_process(node_text(c, source)))
            })
        })
    });
    let dropped = |c: &Node<'_>| live.drops_result(*c);
    (exits_0
        && !ends_it
        && runs
            .iter()
            .chain(handed.iter().map(|(c, _)| c))
            .all(dropped))
    .then_some(DROPS)
}

/// `m.Run()`.
fn is_run(call: Node<'_>, m: &str, source: &str) -> bool {
    call.child_by_field_name("function")
        .is_some_and(|f| node_text(f, source).strip_suffix(".Run") == Some(m))
        && call
            .child_by_field_name("arguments")
            .is_some_and(|a| a.named_child_count() == 0)
}

/// Which argument of `call` is `name` itself.
fn argument(call: Node<'_>, name: &str, source: &str) -> Option<usize> {
    let args = call.child_by_field_name("arguments")?;
    let mut w = args.walk();
    args.named_children(&mut w)
        .filter(|a| a.kind() != "comment")
        .position(|a| node_text(a, source) == name)
}

fn ends_process(callee: &str) -> bool {
    matches!(
        callee,
        "os.Exit" | "panic" | "runtime.Goexit" | "syscall.Exit"
    ) || callee
        .rsplit('.')
        .next()
        .is_some_and(|f| f.starts_with("Fatal"))
}

/// The name of the parameter at `at`, unless it is `_`.
fn parameter<'s>(func: Node<'_>, at: usize, source: &'s str) -> Option<&'s str> {
    let params = func.child_by_field_name("parameters")?;
    let mut w = params.walk();
    let mut names = Vec::new();
    for p in params.named_children(&mut w) {
        let mut pw = p.walk();
        for n in p.children_by_field_name("name", &mut pw) {
            names.push(node_text(n, source));
        }
    }
    names.get(at).copied().filter(|n| *n != "_")
}

/// The function `name` of the file `main` is in.
fn declared<'t>(main: Node<'t>, name: &str, source: &str) -> Option<Node<'t>> {
    let file = main.parent()?;
    let mut w = file.walk();
    file.named_children(&mut w).find(|n| {
        n.kind() == "function_declaration"
            && n.child_by_field_name("name")
                .is_some_and(|n| node_text(n, source) == name)
    })
}

/// What of a function's body runs.
struct Live<'t, 's> {
    calls: Vec<Node<'t>>,
    /// The names read by something other than `_ = name` or a print.
    names: HashSet<&'s str>,
    /// Calls that stand as statements, or are assigned to `_`.
    bare: HashSet<usize>,
    /// Calls whose result a variable is given: the call, and its name.
    bound: Vec<(usize, &'s str)>,
    /// The variables that `m.Run()` gives its result.
    results: HashSet<&'s str>,
    /// The `os.Exit` the body ends with, deferred or not.
    last_exit: Option<Node<'t>>,
}

impl<'t, 's> Live<'t, 's> {
    fn of(func: Node<'t>, source: &'s str) -> Option<Self> {
        let body = func.child_by_field_name("body")?;
        let mut live = Self {
            calls: Vec::new(),
            names: HashSet::new(),
            bare: HashSet::new(),
            bound: Vec::new(),
            results: HashSet::new(),
            last_exit: None,
        };
        // A closure only runs where something uses its name.
        let mut closures: Vec<(&'s str, Node<'t>)> = Vec::new();
        let mut open = vec![body];
        while let Some(n) = open.pop() {
            live.read(n, source, &mut open, &mut closures);
            if open.is_empty()
                && let Some(i) = closures.iter().position(|(name, _)| live.uses(name))
            {
                open.push(closures.swap_remove(i).1);
            }
        }
        for s in statements(body) {
            let call = match s.kind() {
                "expression_statement" | "defer_statement" => s.named_child(0),
                "return_statement" => break,
                _ => None,
            };
            let exit = call.filter(|c| {
                c.kind() == "call_expression"
                    && c.child_by_field_name("function")
                        .is_some_and(|f| node_text(f, source) == "os.Exit")
            });
            if exit.is_some() {
                live.last_exit = exit;
                if s.kind() == "expression_statement" {
                    break;
                }
            }
        }
        Some(live)
    }

    /// Reads what runs under `root`. What a binding or a print is given is
    /// put in `open`, to be read by itself.
    fn read(
        &mut self,
        root: Node<'t>,
        source: &'s str,
        open: &mut Vec<Node<'t>>,
        closures: &mut Vec<(&'s str, Node<'t>)>,
    ) {
        // What a block holds below the statement that leaves it; the
        // innermost last.
        let mut dead_from: Vec<(usize, usize)> = Vec::new();
        preorder(root, |n, _| {
            while dead_from
                .last()
                .is_some_and(|(_, end)| *end <= n.start_byte())
            {
                dead_from.pop();
            }
            if dead_from
                .last()
                .is_some_and(|(from, _)| n.start_byte() >= *from)
            {
                return Visit::Skip;
            }
            match n.kind() {
                "comment" => return Visit::Skip,
                "block" | "statement_list" | "expression_case" | "default_case" => {
                    let all = statements(n);
                    // A label is jumped to from anywhere.
                    if !all.iter().any(|s| s.kind() == "labeled_statement")
                        && let Some(s) = all.iter().find(|s| leaves_block(**s, source))
                    {
                        dead_from.push((s.end_byte(), n.end_byte()));
                    }
                }
                "if_statement" => {
                    // It is 1 if a test failed: `if code > 1` is not for that.
                    let plain = n.child_by_field_name("initializer").is_none();
                    let never = n.child_by_field_name("condition").is_some_and(|c| {
                        let c = node_text(c, source);
                        c == "false" || plain && self.is_past_a_failure(c)
                    });
                    if never && n.child_by_field_name("alternative").is_none() {
                        return Visit::Skip;
                    }
                }
                "expression_statement" => {
                    self.bare.extend(n.named_child(0).map(|c| c.id()));
                }
                "short_var_declaration" | "assignment_statement" | "var_spec" => {
                    return self.read_binding(n, source, open, closures);
                }
                "call_expression" => {
                    self.calls.push(n);
                    let prints = n
                        .child_by_field_name("function")
                        .is_some_and(|f| is_print(node_text(f, source)));
                    if prints && let Some(args) = n.child_by_field_name("arguments") {
                        // `println(m.Run())` runs them, and drops what they
                        // return.
                        let mut w = args.walk();
                        for a in args.named_children(&mut w) {
                            if a.kind() == "call_expression" {
                                self.bare.insert(a.id());
                            }
                            if a.kind() != "identifier" {
                                open.push(a);
                            }
                        }
                        return Visit::Skip;
                    }
                }
                "identifier" => {
                    self.names.insert(node_text(n, source));
                }
                _ => {}
            }
            Visit::Descend
        });
    }

    /// `code > 1`, `1 < code`, `code >= 2` or `code == 2` of the result of
    /// `m.Run()`.
    fn is_past_a_failure(&self, condition: &str) -> bool {
        let condition = condition.trim_matches(['(', ')']);
        let turned = condition
            .split_once('<')
            .map(|(n, name)| format!("{name}>{n}"));
        let condition = turned.as_deref().unwrap_or(condition);
        let at = condition.find(['>', '=']).unwrap_or(0);
        let (name, rest) = condition.split_at(at);
        let digits = rest.trim_start_matches(['>', '=']);
        let least = match &rest[..rest.len() - digits.len()] {
            ">" => 1,
            ">=" | "==" => 2,
            _ => return false,
        };
        self.results.contains(name.trim()) && digits.trim().parse::<u32>().is_ok_and(|n| n >= least)
    }

    /// `code := m.Run()`, `_ = code`, `run := func() { … }`.
    fn read_binding(
        &mut self,
        n: Node<'t>,
        source: &'s str,
        open: &mut Vec<Node<'t>>,
        closures: &mut Vec<(&'s str, Node<'t>)>,
    ) -> Visit {
        let left = n
            .child_by_field_name("left")
            .or(n.child_by_field_name("name"));
        let right = n
            .child_by_field_name("right")
            .or(n.child_by_field_name("value"));
        let (Some(left), Some(right)) = (left, right) else {
            return Visit::Descend;
        };
        let name = node_text(left, source).trim();
        let value = match right.kind() {
            "expression_list" if right.named_child_count() == 1 => right.named_child(0),
            _ => Some(right),
        };
        let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_');
        let Some(value) = value.filter(|_| plain) else {
            return Visit::Descend;
        };
        match value.kind() {
            "func_literal" if name != "_" => closures.push((name, value)),
            "identifier" if name == "_" => {}
            _ => {
                if value.kind() == "call_expression" {
                    if name == "_" {
                        self.bare.insert(value.id());
                    } else {
                        self.bound.push((value.id(), name));
                        if node_text(value, source).ends_with(".Run()") {
                            self.results.insert(name);
                        }
                    }
                }
                open.push(value);
            }
        }
        Visit::Skip
    }

    fn uses(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    fn drops_result(&self, call: Node<'_>) -> bool {
        self.bare.contains(&call.id())
            || self
                .bound
                .iter()
                .any(|(c, name)| *c == call.id() && !self.uses(name))
    }
}

/// The statements of a block, in the grammars that wrap them in a list too.
fn statements(block: Node<'_>) -> Vec<Node<'_>> {
    let mut w = block.walk();
    let own: Vec<Node<'_>> = block
        .named_children(&mut w)
        .filter(|c| c.kind() != "comment")
        .collect();
    match own.as_slice() {
        [list] if list.kind() == "statement_list" => statements(*list),
        _ => own,
    }
}

/// Whether nothing below this statement of a block runs.
fn leaves_block(s: Node<'_>, source: &str) -> bool {
    match s.kind() {
        "return_statement" | "break_statement" | "continue_statement" | "goto_statement" => true,
        "expression_statement" => s
            .named_child(0)
            .filter(|c| c.kind() == "call_expression")
            .and_then(|c| c.child_by_field_name("function"))
            .is_some_and(|f| ends_process(node_text(f, source))),
        _ => false,
    }
}

fn is_print(callee: &str) -> bool {
    matches!(callee, "print" | "println")
        || callee.starts_with("fmt.Print")
        || callee.starts_with("log.Print")
        || callee.starts_with("fmt.Fprint")
}
