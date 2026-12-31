//! What Go's `TestMain` does with the tests: the process passes when it ends
//! with 0, whether or not a test ran or failed. Read from the statements that
//! run (a `m.Run()` below a `return`, or in a comment, is none).
//!
//! The rule: no test can fail where `m.Run()` is called here, or by a function
//! of the file, the body ends with `os.Exit(0)`, and nothing has the
//! result, or only a condition whose branches do no more than to print.
//! `os.Exit` of the result, or of a number but 0, is fine, and so is 0 behind
//! `if code != 0 { os.Exit(code) }`: only a comparison with 0 tells a failure.
//! Every other is only remarked, and so is a function that gets `m`, or reads
//! what the result was put in, where it can exit or is not in the file.

use super::node_text;
use super::subtest_names::{GO_BUILT_IN, is_std};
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
    let (mut handed, mut unread, mut shares) = (Vec::new(), false, false);
    let gets_m = |c: &Node<'_>| argument(*c, m, source).is_some();
    for c in live.calls.iter().filter(|c| gets_m(c)) {
        shares |= gives(*c, source) != m;
        let reads = |f: &Node<'_>| {
            let p = parameter(*f, argument(*c, m, source)?, source)?;
            Some(Live::of(*f, source, p)?.uses(p))
        };
        if all
            .get(callee(*c, source))
            .is_none_or(|f| reads(f) == Some(true))
        {
            handed.push(*c);
        } else {
            unread = true;
        }
    }
    let calls = live.calls.iter().copied();
    let runs: Vec<Node<'_>> = calls.filter(|c| is_run(*c, m, source)).collect();
    // What names `m` in no call that is read here may still run it.
    if runs.is_empty() && handed.is_empty() {
        return unread.then_some(Main::Useless(NEVER_RUNS));
    }
    let all_runs = || runs.iter().chain(&handed);
    let from = all_runs().map(|c| c.end_byte()).min()?;
    let end = live.last_exit;
    let exits_0 = |e: Node<'_>| (callee(e, source), gives(e, source)) == ("os.Exit", "0");
    // The process may end by itself: where the tests run, or behind that for
    // what the result was put in.
    let imports = source.split("\nfunc ").next().unwrap_or_default();
    let imports = imports.split('"').skip(1).step_by(2);
    let packages = imports.filter(|p| is_std(p) || *p == "testing");
    let packages = packages.filter_map(|p| p.rsplit('/').next()).collect();
    let by_runner = Reached::of(handed.clone(), &all, &packages, source);
    let deferred = live.exits.iter().any(|e| e.1);
    let is_after =
        |c: &Node<'_>| (deferred || c.start_byte() >= from) && !gets_m(c) && !exits_0(*c);
    let after = live.calls.iter().copied().filter(is_after).collect();
    let after = Reached::of(after, &all, &packages, source);
    let mut written = by_runner.written.union(&live.shared);
    let is_read = |n: &&str| after.names.contains(n) || live.uses(n);
    let may_end = by_runner.exits
        || by_runner.unknown
        || shares && (after.exits || after.unknown)
        || after.unknown && written.clone().next().is_some()
        || after.exits && written.any(is_read);
    let dropped = |c: &Node<'_>| live.drops_result(*c);
    if end.is_some_and(exits_0) && !may_end && (all_runs().all(dropped) || live.only_tells) {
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

/// What the functions of the file do that some calls lead to.
#[derive(Default)]
struct Reached<'s> {
    /// Whether one ends the process, or is not in the file.
    exits: bool,
    unknown: bool,
    /// The names in them, and those that get another value.
    names: HashSet<&'s str>,
    written: HashSet<&'s str>,
}

impl<'s> Reached<'s> {
    fn of<'t>(
        mut open: Vec<Node<'t>>,
        all: &HashMap<&'s str, Node<'t>>,
        packages: &HashSet<&'s str>,
        source: &'s str,
    ) -> Self {
        let mut out = Self::default();
        let mut seen = HashSet::new();
        let mut runners = HashSet::new();
        while let Some(call) = open.pop() {
            let name = callee(call, source);
            if ends_process(name) || is_exit(call, source) {
                out.exits = true;
            } else if let Some(f) = all.get(name) {
                if !seen.insert(name) {
                    continue;
                }
                let mut written_to = 0;
                preorder(*f, |n, _| {
                    match n.kind() {
                        "call_expression" => open.push(n),
                        "parameter_declaration" if node_text(n, source).ends_with("testing.M") => {
                            let name = n.child_by_field_name("name");
                            runners.extend(name.map(|n| node_text(n, source)));
                        }
                        "assignment_statement"
                        | "inc_statement"
                        | "dec_statement"
                        | "send_statement" => {
                            let to = n.child_by_field_name("left").unwrap_or(n);
                            written_to = to.end_byte();
                        }
                        "identifier" => {
                            out.names.insert(node_text(n, source));
                            if n.start_byte() < written_to {
                                out.written.insert(node_text(n, source));
                            }
                        }
                        _ => {}
                    }
                    Visit::Descend
                });
            } else {
                // A closure that is called where it is written is read there.
                let of = name.split('.').next().unwrap_or(name);
                out.unknown |= !(name.starts_with("func(")
                    || GO_BUILT_IN.contains(&name)
                    || of != name && (packages.contains(of) || runners.contains(of)));
            }
        }
        out
    }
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
        .is_some_and(|f| f.starts_with("Fatal") || f.starts_with("Panic"))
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
    bound: HashMap<usize, &'s str>,
    /// The variables that get the result of `m.Run()`, or of what gets `m`,
    /// and whether one gets something else after that.
    results: HashSet<&'s str>,
    is_remade: bool,
    /// The variables that the function has for itself.
    own: HashSet<&'s str>,
    /// Each `os.Exit`, and whether it is deferred.
    exits: Vec<(Node<'t>, bool)>,
    /// Whether the result only decides what is printed.
    only_tells: bool,
    /// The variables of others that get it.
    shared: HashSet<&'s str>,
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
            calls: Vec::new(),
            names: HashSet::new(),
            bare: HashSet::new(),
            bound: HashMap::new(),
            results: HashSet::new(),
            is_remade: false,
            own: HashSet::new(),
            exits: Vec::new(),
            only_tells: true,
            shared: HashSet::new(),
            is_guarded: false,
            passes: Vec::new(),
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
        let exit = |s: &Node<'t>| {
            let of = s.named_child(0).filter(|c| c.kind() == "call_expression");
            let runs = matches!(s.kind(), "expression_statement" | "defer_statement");
            of.filter(|c| runs && is_exit(*c, source))
        };
        let all = statements(body);
        let end = all.iter().position(|s| leaves_block(*s, source));
        let all = &all[..end.map_or(all.len(), |e| e + 1)];
        live.last_exit = all.iter().rev().find_map(exit);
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
        // function, and for a `defer`.
        let (mut told, mut apart, mut deferred) = (0, 0, 0);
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
                "unary_expression" if node_text(n, source).starts_with('&') => {
                    self.only_tells = false;
                }
                "if_statement" | "expression_switch_statement"
                    if at >= told && self.is_on_result(n, source) =>
                {
                    told = n.end_byte();
                    self.read_branch(n, source, at >= apart);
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
                    let known = self.bare.contains(&n.id()) || self.bound.contains_key(&n.id());
                    let plain = known || at < told && at >= apart;
                    self.only_tells &= plain || !self.is_result(n, source);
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
                    self.names.insert(name);
                    self.only_tells &= at < told || !self.results.contains(name);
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
        let names = || name.split(',').map(str::trim);
        if n.kind() != "assignment_statement" {
            self.own.extend(names());
        }
        let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if let Some(value) = value {
            let fails = is_number(node_text(value, source));
            if self.is_result(value, source) {
                self.results.extend(names().filter(|n| *n != "_"));
                let of_others = |n: &&str| *n != "_" && !self.own.contains(n);
                self.shared.extend(names().filter(of_others));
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
            if asked == "0" && is_result(&value) {
                return Some(false);
            }
            let mut forms = [
                ("!=0", "0!=", true),
                (">0", "0<", true),
                ("==0", "0==", false),
                ("<=0", "0>=", false),
            ]
            .into_iter();
            forms.find_map(|(after, before, fails)| {
                let x = asked.strip_suffix(after).or(asked.strip_prefix(before))?;
                is_result(x).then_some(fails)
            })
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

    /// Reads what an `if` or a `switch` on the result does but to print.
    fn read_branch(&mut self, branch: Node<'t>, source: &'s str, returns: bool) {
        let mut w = branch.walk();
        let mut parts = branch.named_children(&mut w);
        let body = parts.find(|c| c.kind() == "block" || c.kind().ends_with("_case"));
        let from = body.map_or(branch.end_byte(), |b| b.start_byte());
        self.is_guarded |= self.stops_failures(branch, source, returns);
        preorder(branch, |n, _| {
            if n.id() != branch.id() && n.start_byte() < from {
                return Visit::Skip;
            }
            let does = match n.kind() {
                "call_expression" => {
                    let callee = callee(n, source);
                    if is_print(callee) {
                        return Visit::Skip;
                    }
                    !(is_exit(n, source) && gives(n, source) == "0" || self.is_result(n, source))
                }
                "return_statement" | "func_literal" => true,
                "expression_statement" | "if_statement" | "expression_switch_statement" => false,
                kind => kind.ends_with("_statement") || kind.ends_with("_declaration"),
            };
            self.only_tells &= !does;
            match n.kind() {
                "func_literal" => Visit::Skip,
                _ => Visit::Descend,
            }
        });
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
            .is_some_and(|c| ends_process(callee(c, source))),
        _ => false,
    }
}

fn is_print(callee: &str) -> bool {
    matches!(callee, "print" | "println")
        || callee.starts_with("fmt.Print")
        || callee.starts_with("log.Print")
        || callee.starts_with("fmt.Fprint")
}
