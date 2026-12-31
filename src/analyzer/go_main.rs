//! What Go's `TestMain` does with the tests: the process passes when it ends
//! with 0, whether or not a test ran or failed. Read from the statements that
//! run (a `m.Run()` below a `return`, or in a comment, is none).
//!
//! The rule: no test can fail where the body ends with `os.Exit(0)` and
//! nothing has the result of `m.Run()`, or only a condition whose branches do
//! no more than to print. `os.Exit` of the result, or of a number but 0, is
//! fine, and so is 0 behind `if code != 0 { os.Exit(code) }`. Every other
//! `os.Exit` after the tests leaves it open, and is only remarked.

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

const NEVER_RUNS: &str = "`TestMain` never calls `m.Run`: no test of the package runs";
const DROPS: &str = "`TestMain` exits 0 whatever `m.Run` returns: no test of the package can fail";

/// What a `TestMain` makes of a failure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Main {
    Fine,
    /// It may let one pass.
    Unsure,
    /// Why no test of the package can fail.
    Useless(&'static str),
}

/// The functions of a file by their names.
pub(super) type Functions<'t> = HashMap<String, Node<'t>>;

pub(super) fn functions<'t>(file: Node<'t>, source: &str) -> Functions<'t> {
    let mut w = file.walk();
    let mut out = Functions::new();
    for f in file.named_children(&mut w) {
        if f.kind() == "function_declaration"
            && let Some(name) = f.child_by_field_name("name")
        {
            out.entry(node_text(name, source).to_string()).or_insert(f);
        }
    }
    out
}

pub(super) fn judge(main: Node<'_>, source: &str, all: &Functions<'_>) -> Main {
    let params = main.child_by_field_name("parameters");
    let is_main = params.is_some_and(|p| node_text(p, source).contains("testing.M"));
    let made = is_main.then(|| of_main(main, source, all)).flatten();
    made.unwrap_or(Main::Fine)
}

fn of_main(main: Node<'_>, source: &str, all: &Functions<'_>) -> Option<Main> {
    let m = parameter(main, 0, source)?;
    let live = Live::of(main, source, m)?;
    if !live.uses(m) {
        return Some(Main::Useless(NEVER_RUNS));
    }
    // Handed on (`os.Exit(run(m))`), it is run there, if it is.
    let (mut handed, mut unread) = (Vec::new(), false);
    for c in &live.calls {
        let Some(at) = argument(*c, m, source) else {
            continue;
        };
        let f = c
            .child_by_field_name("function")
            .and_then(|f| all.get(node_text(f, source)).copied());
        let reads = |f| {
            parameter(f, at, source)
                .is_some_and(|p| Live::of(f, source, p).is_none_or(|l| l.uses(p)))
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
        return unread.then_some(Main::Useless(NEVER_RUNS));
    }
    let exits_0 = live.last_exit.is_some_and(|e| gives(e, source) == "0");
    // A helper that ends the process itself has the last word.
    let ends_it = handed.iter().any(|(_, f)| {
        f.is_none_or(|f| {
            Live::of(f, source, "").is_some_and(|l| {
                l.calls
                    .iter()
                    .filter_map(|c| c.child_by_field_name("function"))
                    .any(|c| ends_process(node_text(c, source)))
            })
        })
    });
    let all_runs = || runs.iter().chain(handed.iter().map(|(c, _)| c));
    let dropped = |c: &Node<'_>| live.drops_result(*c);
    if exits_0 && !ends_it && (all_runs().all(dropped) || live.only_tells) {
        return Some(Main::Useless(DROPS));
    }
    let from = all_runs().map(|c| c.end_byte()).min()?;
    let is_fine = |e: &Node<'_>, deferred: bool| {
        let args = e.child_by_field_name("arguments");
        let given = args.and_then(|a| a.named_child(0));
        let code = gives(*e, source);
        is_number(code)
            || code == "0" && live.is_guarded && !deferred
            || live.results.contains(code) && !live.is_remade
            || given.is_some_and(|g| all_runs().any(|r| r.id() == g.id()))
    };
    // `os.Exit(m.Run())` ends behind it.
    let open = |(e, deferred): &(Node<'_>, bool)| {
        (*deferred || e.end_byte() > from) && !is_fine(e, *deferred)
    };
    Some(match live.exits.iter().any(open) {
        true => Main::Unsure,
        false => Main::Fine,
    })
}

/// Whether this is written as a number that is not 0.
fn is_number(code: &str) -> bool {
    code.parse::<i64>().is_ok_and(|n| n != 0)
}

/// What an `os.Exit` is given.
fn gives<'s>(exit: Node<'_>, source: &'s str) -> &'s str {
    let args = exit.child_by_field_name("arguments");
    let args = args.map_or("", |a| node_text(a, source));
    args.trim_matches(|c: char| c.is_whitespace() || "()".contains(c))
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

/// What of a function's body runs.
struct Live<'t, 's> {
    m: &'s str,
    calls: Vec<Node<'t>>,
    /// The names read by something other than `_ = name` or a print.
    names: HashSet<&'s str>,
    /// Calls that stand as statements, or are assigned to `_`.
    bare: HashSet<usize>,
    /// Calls whose result a variable is given: the call, and its name.
    bound: Vec<(usize, &'s str)>,
    given: HashSet<usize>,
    /// The variables that get the result of `m.Run()`, or of what gets `m`,
    /// and whether one gets something else after that.
    results: HashSet<&'s str>,
    is_remade: bool,
    /// Each `os.Exit`, and whether it is deferred.
    exits: Vec<(Node<'t>, bool)>,
    /// Whether the result only decides what is printed.
    only_tells: bool,
    /// Whether a branch on nothing but the result ends or leaves.
    is_guarded: bool,
    /// The `os.Exit` the body ends with, deferred or not.
    last_exit: Option<Node<'t>>,
}

impl<'t, 's> Live<'t, 's> {
    fn of(func: Node<'t>, source: &'s str, m: &'s str) -> Option<Self> {
        let body = func.child_by_field_name("body")?;
        let mut live = Self {
            m,
            calls: Vec::new(),
            names: HashSet::new(),
            bare: HashSet::new(),
            bound: Vec::new(),
            given: HashSet::new(),
            results: HashSet::new(),
            is_remade: false,
            exits: Vec::new(),
            only_tells: true,
            is_guarded: false,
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
        let mut branches: Vec<Branch> = Vec::new();
        let decides = |branches: &mut Vec<Branch>, head: bool| {
            if let Some(b) = branches.last_mut().filter(|_| head) {
                b.on_result = true;
            }
        };
        // Where a loop or a function in it ends, a function, and a `defer`.
        let (mut apart, mut inner, mut deferred) = (0, 0, 0);
        preorder(root, |n, _| {
            let at = n.start_byte();
            while branches.last().is_some_and(|b| b.end <= at) {
                branches.pop();
            }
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
            // In what decides on a branch, or in one that the result decides.
            let head = branches.last().is_some_and(|b| at < b.head);
            let because = branches.iter().rev().find(|b| b.on_result && at >= b.head);
            if because.is_some() && !self.is_quiet(n, source) {
                self.only_tells = false;
                self.is_guarded |= because.is_some_and(|b| b.is_plain)
                    && at >= inner
                    && (n.kind() == "return_statement"
                        || n.kind() == "call_expression"
                            && n.child_by_field_name("function")
                                .is_some_and(|f| ends_process(node_text(f, source))));
            }
            match n.kind() {
                "func_literal" => (apart, inner) = (apart.max(n.end_byte()), n.end_byte()),
                "for_statement" => apart = apart.max(n.end_byte()),
                "defer_statement" => deferred = n.end_byte(),
                "unary_expression" if node_text(n, source).starts_with('&') => {
                    self.only_tells = false;
                }
                "expression_case" => {
                    if let (Some(b), Some(v)) =
                        (branches.last_mut(), n.child_by_field_name("value"))
                    {
                        b.head = v.end_byte();
                    }
                }
                _ => {}
            }
            if matches!(n.kind(), "if_statement" | "expression_switch_statement") {
                let mut w = n.walk();
                let body = n.child_by_field_name("consequence").or_else(|| {
                    n.named_children(&mut w)
                        .find(|c| c.kind().ends_with("_case"))
                });
                let head = body.map_or(n.end_byte(), |b| b.start_byte());
                let text = &source[at..head];
                branches.push(Branch {
                    head,
                    end: n.end_byte(),
                    on_result: false,
                    is_plain: !["&&", "||", "== 0"].iter().any(|s| text.contains(s)),
                });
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
                    let (told, by) = (self.results.len(), at >= apart);
                    let next = self.read_binding(n, source, open, closures);
                    self.only_tells &= by || self.results.len() == told;
                    return next;
                }
                "inc_statement" | "dec_statement" => {
                    let of = n.named_child(0).map(|c| node_text(c, source));
                    self.is_remade |= of.is_some_and(|name| self.results.contains(name));
                }
                "call_expression" => {
                    self.calls.push(n);
                    if is_exit(n, source) {
                        self.exits.push((n, at < deferred));
                    }
                    let known = self.bare.contains(&n.id()) || self.given.contains(&n.id());
                    if !known && self.is_result(n, source) {
                        self.only_tells &= head && at >= apart;
                        decides(&mut branches, head);
                    }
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
                    let name = node_text(n, source);
                    self.names.insert(name);
                    if self.results.contains(name) {
                        self.only_tells &= head;
                        decides(&mut branches, head);
                    }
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
        if let Some(value) = value {
            let names = || name.split(',').map(str::trim);
            let fails = is_number(node_text(value, source));
            if self.is_result(value, source) {
                self.results.extend(names().filter(|n| *n != "_"));
            } else if !fails {
                self.is_remade |= names().any(|n| self.results.contains(n));
            }
        }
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
                        self.given.insert(value.id());
                    }
                }
                open.push(value);
            }
        }
        Visit::Skip
    }

    /// Whether `n` gives the result: `m.Run()`, or `run(m)`.
    fn is_result(&self, n: Node<'_>, source: &str) -> bool {
        n.kind() == "call_expression"
            && (is_run(n, self.m, source) || argument(n, self.m, source).is_some())
    }

    /// Whether nothing is done at `n` itself but to print.
    fn is_quiet(&self, n: Node<'_>, source: &str) -> bool {
        let kind = n.kind();
        if kind != "call_expression" {
            let does = ["_statement", "_declaration", "func_literal"];
            let quiet = [
                "expression_statement",
                "if_statement",
                "expression_switch_statement",
            ];
            return quiet.contains(&kind) || !does.iter().any(|d| kind.ends_with(d));
        }
        let callee = n
            .child_by_field_name("function")
            .map_or("", |f| node_text(f, source));
        let package = callee.split_once('.').map_or("", |(p, _)| p);
        if is_exit(n, source) {
            return gives(n, source) == "0";
        }
        is_print(callee)
            || !ends_process(callee) && matches!(package, "fmt" | "log" | "os" | "strings" | "time")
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

/// An `if` or a `switch`.
struct Branch {
    /// Where what decides on it ends, and all of it.
    head: usize,
    end: usize,
    /// Whether the result of the tests decides, and nothing beside it, on
    /// what a failure does.
    on_result: bool,
    is_plain: bool,
}

/// `os.Exit(…)`, by whatever name of the package.
fn is_exit(call: Node<'_>, source: &str) -> bool {
    let callee = call.child_by_field_name("function");
    callee.is_some_and(|f| node_text(f, source).ends_with(".Exit"))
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
