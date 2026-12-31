//! What Go's `TestMain` does with the tests: the process passes when it ends
//! with 0, whether or not a test ran or failed. Read from the statements that
//! run (a `m.Run()` below a `return`, or in a comment, is none).
//!
//! The rule: no test can fail where `m.Run()` is called here, or by a function
//! of the file, the body ends with `os.Exit(0)`, and nothing has the
//! result, or only a condition whose branches do no more than to print.
//! `os.Exit` of the result, or of a number but 0, is fine, and so is 0 behind
//! `if code != 0 { os.Exit(code) }`: only a comparison with 0 tells a failure.
//! Every other is only remarked. A function that is called behind the tests is
//! not read: where it ends the process itself, that has to stand here.

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use tree_sitter::Node;

const NEVER_RUNS: &str = "`TestMain` never calls `m.Run`: no test of the package runs";
const DROPS: &str = "`TestMain` exits 0 whatever `m.Run` returns: no test of the package can fail";

/// What a `TestMain` makes of a failure, unless all is well.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Main {
    /// It may let one pass.
    Unsure,
    /// Why no test of the package can fail.
    Useless(&'static str),
}

pub(super) fn judge(main: Node<'_>, source: &str) -> Option<Main> {
    let params = main.child_by_field_name("parameters")?;
    if !node_text(params, source).contains("testing.M") {
        return None;
    }
    let file = main.parent()?;
    let mut w = file.walk();
    let functions = file.named_children(&mut w);
    let functions = functions.filter(|f| f.kind() == "function_declaration");
    let all: HashMap<&str, Node<'_>> = functions
        .filter_map(|f| Some((node_text(f.child_by_field_name("name")?, source), f)))
        .collect();
    let m = parameter(main, 0, source)?;
    let live = Live::of(main, source, m)?;
    if !live.uses(m) {
        return Some(Main::Useless(NEVER_RUNS));
    }
    // Handed on (`os.Exit(run(m))`), it is run there, if it is.
    let (mut handed, mut unread, mut ends_it) = (Vec::new(), false, false);
    for c in &live.calls {
        let Some(at) = argument(*c, m, source) else {
            continue;
        };
        let f = all.get(callee(*c, source));
        let read = f.and_then(|f| Live::of(*f, source, parameter(*f, at, source)?));
        if f.is_some() && read.as_ref().is_none_or(|l| !l.uses(l.m)) {
            unread = true;
            continue;
        }
        handed.push(*c);
        // A helper that ends the process itself has the last word.
        ends_it |= read.is_none_or(|l| l.calls.iter().any(|c| ends_process(callee(*c, source))));
    }
    let calls = live.calls.iter().copied();
    let runs: Vec<Node<'_>> = calls.filter(|c| is_run(*c, m, source)).collect();
    // What names `m` in no call that is read here may still run it.
    if runs.is_empty() && handed.is_empty() {
        return unread.then_some(Main::Useless(NEVER_RUNS));
    }
    let all_runs = || runs.iter().chain(&handed);
    let from = all_runs().map(|c| c.end_byte()).min()?;
    let exits_0 = |e| gives(e, source) == "0";
    let dropped = |c: &Node<'_>| live.drops_result(*c);
    if live.last_exit.is_some_and(exits_0) && !ends_it && all_runs().all(dropped) {
        return Some(Main::Useless(DROPS));
    }
    let is_fine = |e: &Node<'_>, deferred: bool| {
        let args = e.child_by_field_name("arguments");
        let given = args.and_then(|a| a.named_child(0));
        let code = gives(*e, source);
        is_number(code)
            || !live.is_remade
                && (live.results.contains(code)
                    || code == "0" && live.is_guarded && !deferred
                    || code == "0" && live.passes.iter().any(|p| p.contains(&e.start_byte())))
            || given.is_some_and(|g| all_runs().any(|r| r.id() == g.id()))
    };
    // `os.Exit(m.Run())` ends behind it.
    let open = |(e, deferred): &(Node<'_>, bool)| {
        (*deferred || e.end_byte() > from) && !is_fine(e, *deferred)
    };
    live.exits.iter().any(open).then_some(Main::Unsure)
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

/// The name of what is called.
fn callee<'s>(call: Node<'_>, source: &'s str) -> &'s str {
    let name = call.child_by_field_name("function");
    name.map_or("", |f| node_text(f, source))
}

/// `m.Run()`.
fn is_run(call: Node<'_>, m: &str, source: &str) -> bool {
    callee(call, source).strip_suffix(".Run") == Some(m) && gives(call, source).is_empty()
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
#[derive(Default)]
struct Live<'t, 's> {
    m: &'s str,
    calls: Vec<Node<'t>>,
    /// The names read by something other than `_ = name`, a print, or what
    /// only decides about one.
    names: HashSet<&'s str>,
    /// Calls that stand as statements, or are assigned to `_`.
    bare: HashSet<usize>,
    /// Calls whose result a variable is given: the call, and its name.
    bound: HashMap<usize, &'s str>,
    /// The variables that get the result of `m.Run()`, or of what gets `m`,
    /// and whether one gets something else after that.
    results: HashSet<&'s str>,
    is_remade: bool,
    /// Those that any `x.Run()` gives one, which may be `m`'s.
    ran: HashSet<&'s str>,
    /// The new variables among them that `m.Run()` itself is given to.
    given: HashSet<&'s str>,
    /// Each `os.Exit`, and whether it is deferred.
    exits: Vec<(Node<'t>, bool)>,
    /// Whether every failure ends or leaves at a branch, and where the
    /// branches are that only a pass takes.
    is_guarded: bool,
    passes: Vec<Range<usize>>,
    /// The `os.Exit` the body ends with, deferred or not.
    last_exit: Option<Node<'t>>,
}

impl<'t, 's> Live<'t, 's> {
    fn of(func: Node<'t>, source: &'s str, m: &'s str) -> Option<Self> {
        let body = func.child_by_field_name("body")?;
        let mut live = Self {
            m,
            ..Self::default()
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
            let of = s.named_child(0).filter(|c| c.kind() == "call_expression");
            let exit = of.filter(|c| callee(*c, source) == "os.Exit");
            match s.kind() {
                "return_statement" => break,
                "defer_statement" => live.last_exit = exit.or(live.last_exit),
                "expression_statement" if exit.is_some() => {
                    live.last_exit = exit;
                    break;
                }
                _ => {}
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
        // Where the last branch on the result ends, and so for a loop or a
        // function, for a `defer`, and for a branch that only prints.
        let (mut told, mut apart, mut deferred, mut quiet) = (0, 0, 0, 0);
        preorder(root, |n, _| {
            let at = n.start_byte();
            while dead_from.last().is_some_and(|d| d.1 <= at) {
                dead_from.pop();
            }
            if dead_from.last().is_some_and(|d| at >= d.0) {
                return Visit::Skip;
            }
            match n.kind() {
                "func_literal" | "for_statement" => apart = apart.max(n.end_byte()),
                "defer_statement" => deferred = n.end_byte(),
                "if_statement" | "expression_switch_statement"
                    if at >= told && self.is_on_result(n, source) =>
                {
                    told = n.end_byte();
                    self.is_guarded |= self.stops_failures(n, source, at >= apart);
                    quiet = if self.only_tells(n, source) { told } else { 0 };
                }
                _ => {}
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
                "inc_statement" | "dec_statement" => {
                    let of = n.named_child(0).map(|c| node_text(c, source));
                    self.is_remade |= of.is_some_and(|name| self.results.contains(name));
                }
                "call_expression" => {
                    self.calls.push(n);
                    if is_exit(n, source) {
                        self.exits.push((n, at < deferred));
                    }
                    if at < quiet && is_run(n, self.m, source) {
                        self.bare.insert(n.id());
                    }
                    if is_print(callee(n, source))
                        && let Some(args) = n.child_by_field_name("arguments")
                    {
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
                    if at >= quiet || !self.given.contains(name) {
                        self.names.insert(name);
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
        let name = name.trim();
        (self.results.contains(name) || self.ran.contains(name))
            && digits.trim().parse::<u32>().is_ok_and(|n| n >= least)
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
        let names = || name.split(',').map(str::trim);
        let value = match right.kind() {
            "expression_list" if right.named_child_count() == 1 => right.named_child(0),
            _ => Some(right),
        };
        let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if let Some(value) = value {
            let fails = is_number(node_text(value, source));
            if self.is_result(value, source) {
                self.results.extend(names().filter(|n| *n != "_"));
                // A variable of others may be read elsewhere.
                if n.kind() != "assignment_statement" && is_run(value, self.m, source) {
                    self.given.extend(names());
                }
            } else if !fails {
                self.is_remade |= names().any(|n| self.results.contains(n));
            }
        }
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
                        self.bound.insert(value.id(), name);
                        if node_text(value, source).ends_with(".Run()") {
                            self.ran.insert(name);
                        }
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

    /// Whether the result decides at an `if` or a `switch`.
    fn is_on_result(&self, n: Node<'t>, source: &'s str) -> bool {
        let mut on_result = false;
        preorder(n, |n, _| {
            let name = n.kind() == "identifier" && self.results.contains(node_text(n, source));
            on_result |= name || self.is_result(n, source);
            match n.kind() {
                "block" | "statement_list" | "default_case" => Visit::Skip,
                _ if on_result => Visit::Skip,
                _ => Visit::Descend,
            }
        });
        on_result
    }

    /// Whether every failure ends or leaves at an `if` or a `switch`. A `return`
    /// in it `returns` from the whole.
    fn stops_failures(&mut self, branch: Node<'t>, source: &'s str, returns: bool) -> bool {
        let text = |n: Node<'_>, field| -> String {
            let n = n.child_by_field_name(field);
            let text = n.map_or("", |n| node_text(n, source));
            text.split_whitespace().collect()
        };
        let ends = |part: Node<'_>| {
            let mut leaves = statements(part).into_iter();
            leaves.any(|s| match s.kind() {
                "return_statement" => returns,
                "expression_statement" if leaves_block(s, source) => {
                    s.named_child(0).is_some_and(|c| gives(c, source) != "0")
                }
                _ => false,
            })
        };
        let (run, by) = (format!("{}.Run()", self.m), format!("({})", self.m));
        let runs = |x: &str| x == run || x.ends_with(&by);
        let given = text(branch, "initializer");
        let given = given.split_once('=').filter(|g| runs(g.1));
        let given = given.map(|g| g.0.trim_end_matches(':'));
        let is_result = |x: &str| self.results.contains(x) || given == Some(x) || runs(x);
        let value = text(branch, "value");
        // Whether this holds for a failure or for a pass, if for just one.
        let asks = |asked: &str| {
            let name = asked.trim_matches(|c| "!=<>0".contains(c));
            let fails = match &*asked.replace(name, "") {
                "0" if is_result(&value) => return Some(false),
                "!=0" | "0!=" | ">0" | "0<" => true,
                "==0" | "0==" | "<=0" | "0>=" => false,
                _ => return None,
            };
            is_result(name).then_some(fails)
        };
        let mut w = branch.walk();
        let parts = branch.named_children(&mut w);
        let mut parts: Vec<_> = parts
            .filter(|p| p.kind() == "block" || p.kind().ends_with("_case"))
            .collect();
        parts.sort_by_key(|p| p.kind() == "default_case");
        for (i, part) in parts.into_iter().enumerate() {
            let asked = match part.kind() {
                "block" if i == 0 => text(branch, "condition"),
                "expression_case" => text(part, "value"),
                _ => return ends(part),
            };
            match asks(&asked) {
                Some(true) => return ends(part),
                Some(false) => self.passes.push(part.byte_range()),
                None if !ends(part) => return false,
                None => {}
            }
        }
        false
    }

    /// Whether an `if` or a `switch` on the result does no more than to print.
    fn only_tells(&self, branch: Node<'t>, source: &'s str) -> bool {
        let mut tells = true;
        preorder(branch, |n, _| {
            tells &= match n.kind() {
                "call_expression" if is_print(callee(n, source)) => return Visit::Skip,
                "call_expression" => {
                    is_run(n, self.m, source) || is_exit(n, source) && gives(n, source) == "0"
                }
                "if_statement" | "expression_switch_statement" | "expression_statement" => true,
                kind => !kind.ends_with("_statement") && kind != "func_literal",
            };
            Visit::Descend
        });
        tells
    }

    fn uses(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    fn drops_result(&self, call: Node<'_>) -> bool {
        self.bare.contains(&call.id())
            || self
                .bound
                .get(&call.id())
                .is_some_and(|name| !self.uses(name))
    }
}

/// `os.Exit(…)`, by whatever name of the package.
fn is_exit(call: Node<'_>, source: &str) -> bool {
    callee(call, source).ends_with(".Exit")
}

/// The statements of a block, in the grammars that wrap them in a list too.
fn statements(block: Node<'_>) -> Vec<Node<'_>> {
    let mut w = block.walk();
    let own: Vec<Node<'_>> = block
        .named_children(&mut w)
        .filter(|c| c.kind() != "comment")
        .collect();
    // Behind what a case asks for.
    match own.last() {
        Some(list) if list.kind() == "statement_list" => statements(*list),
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
            .map(|c| callee(c, source))
            .is_some_and(|c| ends_process(c) || c.contains(".Panic")),
        _ => false,
    }
}

fn is_print(callee: &str) -> bool {
    matches!(callee, "print" | "println")
        || callee.starts_with("fmt.Print")
        || callee.starts_with("log.Print")
        || callee.starts_with("fmt.Fprint")
}
