//! What Go's `TestMain` does with the tests: the process passes when it ends
//! with 0, whether or not a test ran or failed. Read from the statements that
//! run (a `m.Run()` below a `return`, or in a comment, is none).
//!
//! The rule: when a test failed, `m.Run()` gives 1. Of the branches those are
//! read that this takes, and the first end that is certain to come decides:
//! with 0, no test of the package can fail. What may come before it leaves
//! that open: an end under a condition which is not known, and a function
//! which is not read and is given the result, or only runs because of it.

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
    let is_main = main
        .child_by_field_name("parameters")
        .is_some_and(|p| node_text(p, source).contains("testing.M"));
    let m = parameter(main, 0, source).filter(|_| is_main);
    let live = m.and_then(|_| Live::of(main, source, m, None));
    let (Some(m), Some(live)) = (m, live) else {
        return Main::Fine;
    };
    let mut fates = Fates {
        source,
        all,
        known: HashMap::new(),
        depth: 0,
    };
    let (mut from, mut unread) = (None, false);
    for step in live.steps_of(None) {
        let handed = argument(step.node, source, |a| a == m);
        let runs = match (fates.callee(&live, step), handed) {
            // Handed on (`os.Exit(run(m))`), it is run there, if it is.
            (Some(Callee::Function(f)), Some(at)) => {
                let reads = fates.of_function(f, Some(at), None).reads_m;
                unread |= !reads;
                reads
            }
            (Some(Callee::Closure(name)), _) => fates.of_closure(&live, name).reads_m,
            _ => handed.is_some() || is_run(step.node, m, source),
        };
        if runs {
            from = from.or(Some(step.node.start_byte()));
        }
    }
    let Some(from) = from else {
        // What names `m` in no call that is read here may still run it.
        return match unread || !live.uses(m) {
            true => Main::Useless(NEVER_RUNS),
            false => Main::Fine,
        };
    };
    let fate = fates.of(&live, None, Some(from));
    match fate.sure {
        Some(End::Passes) if !fate.may_fail => Main::Useless(DROPS),
        Some(End::Passes) => Main::Unsure,
        // `m` keeps the result.
        _ if fate.may_pass => Main::Unsure,
        _ => Main::Fine,
    }
}

/// How a process ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Passes,
    Fails,
}

/// What some statements make of a failure.
#[derive(Debug, Clone, Copy, Default)]
struct Fate {
    sure: Option<End>,
    may_pass: bool,
    may_fail: bool,
    reads_m: bool,
}

enum Callee<'t, 's> {
    Function(Node<'t>),
    Closure(&'s str),
}

/// A function, and which of its parameters are `m` and its result; and the
/// name of a closure in it.
type Asked<'s> = (usize, Option<usize>, Option<usize>, &'s str);

/// What the functions of a file make of it, each read once.
struct Fates<'a, 't, 's> {
    source: &'s str,
    all: &'a Functions<'t>,
    known: HashMap<Asked<'s>, Fate>,
    depth: usize,
}

/// How far calls in calls are followed.
const DEEPEST: usize = 32;

impl<'t, 's> Fates<'_, 't, 's> {
    fn callee(&self, live: &Live<'t, 's>, step: &Step<'t, 's>) -> Option<Callee<'t, 's>> {
        let name = node_text(step.node.child_by_field_name("function")?, self.source);
        match live.closures.contains(name) {
            true => Some(Callee::Closure(name)),
            false => self.all.get(name).copied().map(Callee::Function),
        }
    }

    fn of_function(&mut self, f: Node<'t>, m: Option<usize>, result: Option<usize>) -> Fate {
        let key = (f.id(), m, result, "");
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        // One that calls itself adds nothing.
        self.known.insert(key, Fate::default());
        self.depth += 1;
        let name = |at: Option<usize>| at.and_then(|at| parameter(f, at, self.source));
        let live = Live::of(f, self.source, name(m), name(result));
        let fate = match live.filter(|_| self.depth < DEEPEST) {
            Some(live) => Fate {
                reads_m: name(m).is_some_and(|m| live.uses(m)),
                ..self.of(&live, None, None)
            },
            // Its body is elsewhere, or too deep.
            None => Fate {
                may_fail: true,
                reads_m: true,
                ..Fate::default()
            },
        };
        self.depth -= 1;
        self.known.insert(key, fate);
        fate
    }

    fn of_closure(&mut self, live: &Live<'t, 's>, name: &'s str) -> Fate {
        let key = (live.id, None, None, name);
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        self.known.insert(key, Fate::default());
        let runs = |s: &Step<'t, 's>| {
            let given = |m| argument(s.node, self.source, |a| a == m).is_some();
            let m = live.m;
            m.is_some_and(|m| is_run(s.node, m, self.source) || given(m))
        };
        let reads_m = live.steps_of(Some(name)).iter().any(runs);
        let fate = Fate {
            reads_m,
            ..self.of(live, Some(name), None)
        };
        self.known.insert(key, fate);
        fate
    }

    /// `from`: where a `TestMain` runs the tests.
    fn of(&mut self, live: &Live<'t, 's>, closure: Option<&'s str>, from: Option<usize>) -> Fate {
        let mut out = Fate::default();
        // The variables that hold 0, and whether that is certain.
        let mut zeros: HashMap<&'s str, bool> = HashMap::new();
        let steps = live.steps_of(closure);
        let (last, first): (Vec<_>, Vec<_>) = steps.iter().partition(|s| s.place.deferred);
        let mut left = false;
        for step in first.into_iter().chain(last) {
            let Place {
                maybe, deferred, ..
            } = step.place;
            let sure = maybe.is_none_or(|(a, b)| from.is_some_and(|f| (a..b).contains(&f)));
            if let Some((name, zero)) = step.sets {
                let sure = sure && !live.set_by_closures.contains(name);
                if zero {
                    zeros.insert(name, sure);
                } else if sure {
                    zeros.remove(name);
                } else if let Some(z) = zeros.get_mut(name) {
                    *z = false;
                }
                continue;
            }
            if !deferred && (left || from.is_some_and(|f| step.node.end_byte() <= f)) {
                continue;
            }
            // What is deferred runs, and then `m` has the last word.
            if step.node.kind() == "return_statement" {
                left |= sure;
                out.may_fail |= !sure && from.is_some();
                continue;
            }
            let made = self.of_step(live, step, &zeros);
            out.may_pass |= made.may_pass || !sure && made.sure == Some(End::Passes);
            out.may_fail |= made.may_fail || !sure && made.sure == Some(End::Fails);
            if sure && made.sure.is_some() {
                out.sure = made.sure;
                break;
            }
        }
        out
    }

    fn of_step(
        &mut self,
        live: &Live<'t, 's>,
        step: &Step<'t, 's>,
        zeros: &HashMap<&'s str, bool>,
    ) -> Fate {
        let ends = |end| Fate {
            sure: Some(end),
            ..Fate::default()
        };
        let Some(f) = step.node.child_by_field_name("function") else {
            return Fate::default();
        };
        let name = node_text(f, self.source);
        if matches!(name, "os.Exit" | "syscall.Exit") {
            let code = step.node.child_by_field_name("arguments");
            let code = code.map_or("", |a| node_text(a, self.source));
            let code = code.trim_matches(|c: char| c.is_whitespace() || "()".contains(c));
            let product = code.split('*').any(|f| f.trim() == "0");
            return match zeros.get(code) {
                _ if product => ends(End::Passes),
                Some(true) => ends(End::Passes),
                Some(false) => Fate {
                    may_pass: true,
                    ..Fate::default()
                },
                None => ends(End::Fails),
            };
        }
        if ends_process(name) {
            return ends(End::Fails);
        }
        let result = argument_node(step.node, |a| live.is_result(a, self.source));
        let m = argument(step.node, self.source, |a| Some(a) == live.m);
        match self.callee(live, step) {
            Some(Callee::Function(f)) => self.of_function(f, m, result),
            Some(Callee::Closure(name)) => self.of_closure(live, name),
            None => Fate {
                may_fail: m.is_some()
                    || !is_harmless(name) && (result.is_some() || step.place.because),
                ..Fate::default()
            },
        }
    }
}

/// `m.Run()`.
fn is_run(call: Node<'_>, m: &str, source: &str) -> bool {
    call.child_by_field_name("function")
        .is_some_and(|f| node_text(f, source).strip_suffix(".Run") == Some(m))
        && call
            .child_by_field_name("arguments")
            .is_some_and(|a| a.named_child_count() == 0)
}

/// Which argument of `call` it is that `is` so.
fn argument_node(call: Node<'_>, is: impl Fn(Node<'_>) -> bool) -> Option<usize> {
    let args = call.child_by_field_name("arguments")?;
    let mut w = args.walk();
    args.named_children(&mut w)
        .filter(|a| a.kind() != "comment")
        .position(is)
}

fn argument(call: Node<'_>, source: &str, is: impl Fn(&str) -> bool) -> Option<usize> {
    argument_node(call, |a| {
        a.kind() == "identifier" && is(node_text(a, source))
    })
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

/// Whether what is not read ends no process: a print, a package of Go.
fn is_harmless(callee: &str) -> bool {
    let package = callee.split_once('.').map_or("", |(p, _)| p);
    matches!(callee, "print" | "println" | "recover")
        || matches!(
            package,
            "fmt" | "log" | "os" | "strconv" | "strings" | "time" | "errors"
        )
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

/// Where a statement stands, when a test failed.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    /// The innermost part around it that may not run.
    maybe: Option<(usize, usize)>,
    /// It runs because of the failure.
    because: bool,
    deferred: bool,
}

/// What becomes of a part of the source.
#[derive(Clone, Copy)]
enum Part {
    Dead,
    Maybe,
    Because,
    Deferred,
}

/// A call, a `return`, or what a variable is given.
struct Step<'t, 's> {
    node: Node<'t>,
    sets: Option<(&'s str, bool)>,
    place: Place,
}

/// What of a function's body runs when a test failed.
struct Live<'t, 's> {
    id: usize,
    m: Option<&'s str>,
    /// By the variable that holds the function they are in, in the order in
    /// which they end.
    steps: HashMap<Option<&'s str>, Vec<Step<'t, 's>>>,
    /// The names that something reads, but for `_ = name`.
    names: HashSet<&'s str>,
    /// The variables that hold the result of `m.Run()`, and functions.
    results: HashSet<&'s str>,
    closures: HashSet<&'s str>,
    set_by_closures: HashSet<&'s str>,
}

impl<'t, 's> Live<'t, 's> {
    fn of(
        func: Node<'t>,
        source: &'s str,
        m: Option<&'s str>,
        result: Option<&'s str>,
    ) -> Option<Self> {
        let body = func.child_by_field_name("body")?;
        let mut live = Self {
            id: func.id(),
            m,
            steps: HashMap::new(),
            names: HashSet::new(),
            results: result.into_iter().collect(),
            closures: HashSet::new(),
            set_by_closures: HashSet::new(),
        };
        // A closure only runs where something uses its name.
        let mut closures: Vec<(&'s str, Node<'t>)> = Vec::new();
        live.read(body, source, None, &mut closures);
        while let Some(i) = closures.iter().position(|(name, _)| live.uses(name)) {
            let (name, of) = closures.swap_remove(i);
            live.closures.insert(name);
            live.read(of, source, Some(name), &mut closures);
        }
        for (closure, steps) in &mut live.steps {
            steps.sort_by_key(|s| s.node.end_byte());
            let set = steps.iter().filter_map(|s| s.sets);
            let set = set.filter(|_| closure.is_some());
            live.set_by_closures.extend(set.map(|(name, _)| name));
        }
        Some(live)
    }

    /// Reads what runs under `root`.
    fn read(
        &mut self,
        root: Node<'t>,
        source: &'s str,
        closure: Option<&'s str>,
        closures: &mut Vec<(&'s str, Node<'t>)>,
    ) {
        let mut parts: HashMap<usize, Part> = HashMap::new();
        // What is around, the innermost last, and where each ends.
        let mut around: Vec<(usize, Place)> = Vec::new();
        preorder(root, |n, _| {
            while around.last().is_some_and(|(end, _)| *end <= n.start_byte()) {
                around.pop();
            }
            let mut place = around.last().map_or_else(Place::default, |(_, p)| *p);
            if let Some(part) = parts.get(&n.id()) {
                match part {
                    Part::Dead => return Visit::Skip,
                    Part::Maybe => place.maybe = Some((n.start_byte(), n.end_byte())),
                    Part::Because => place.because = true,
                    Part::Deferred => place.deferred = true,
                }
                around.push((n.end_byte(), place));
            }
            let mut step = |node, sets| {
                let steps = self.steps.entry(closure).or_default();
                steps.push(Step { node, sets, place });
            };
            match n.kind() {
                "comment" => return Visit::Skip,
                "block" | "statement_list" | "expression_case" | "default_case" => {
                    let all = statements(n);
                    // A label is jumped to from anywhere.
                    if !all.iter().any(|s| s.kind() == "labeled_statement")
                        && let Some(i) = all.iter().position(|s| leaves_block(*s, source))
                    {
                        parts.extend(all[i + 1..].iter().map(|s| (s.id(), Part::Dead)));
                    }
                }
                "if_statement" => {
                    let is = self.branch(n, source);
                    let ways = [("consequence", true), ("alternative", false)];
                    for (way, taken) in ways {
                        let part = match is {
                            None => Part::Maybe,
                            Some(is) if is == taken => Part::Because,
                            Some(_) => Part::Dead,
                        };
                        parts.extend(n.child_by_field_name(way).map(|w| (w.id(), part)));
                    }
                }
                "expression_switch_statement" => {
                    self.begin(n, source);
                    self.switch(n, source, &mut parts);
                }
                "for_statement" => {
                    parts.extend(n.child_by_field_name("body").map(|b| (b.id(), Part::Maybe)));
                }
                "type_case" | "communication_case" => {
                    place.maybe = Some((n.start_byte(), n.end_byte()));
                    around.push((n.end_byte(), place));
                }
                "defer_statement" => {
                    parts.extend(n.named_child(0).map(|c| (c.id(), Part::Deferred)));
                }
                "return_statement" | "call_expression" => step(n, None),
                "short_var_declaration" | "assignment_statement" | "var_spec" => {
                    let (names, value) = binding(n);
                    let text = |n: Node<'t>| node_text(n, source);
                    for (i, name) in names.iter().enumerate() {
                        if name.kind() == "identifier" && text(*name) != "_" {
                            // `var code int` is 0.
                            let zero = value.map_or(n.kind() == "var_spec", |v| text(v) == "0");
                            let zero = zero && i == 0;
                            step(n, Some((text(*name), zero)));
                            parts.insert(name.id(), Part::Dead);
                        }
                    }
                    match (names.first().map(|n| text(*n)), value) {
                        (Some("_"), Some(v)) if v.kind() == "identifier" => {
                            parts.insert(v.id(), Part::Dead);
                        }
                        (Some(name), Some(v)) if v.kind() == "func_literal" => {
                            parts.insert(v.id(), Part::Dead);
                            closures.push((name, v));
                        }
                        (Some(name), Some(v)) => self.give(name, v, source),
                        _ => {}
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

    /// Whether `n` is what `m.Run()` gave, or a function that got `m`.
    fn is_result(&self, n: Node<'_>, source: &str) -> bool {
        match n.kind() {
            "identifier" => self.results.contains(node_text(n, source)),
            "call_expression" => self
                .m
                .is_some_and(|m| is_run(n, m, source) || argument(n, source, |a| a == m).is_some()),
            _ => false,
        }
    }

    /// Whether a failure takes the first branch of an `if`, where that is
    /// known.
    fn branch(&mut self, n: Node<'t>, source: &'s str) -> Option<bool> {
        self.begin(n, source);
        self.holds(n.child_by_field_name("condition")?, source)
    }

    /// `if code := m.Run(); code != 0`.
    fn begin(&mut self, n: Node<'t>, source: &'s str) {
        let before = n.child_by_field_name("initializer").map(binding);
        if let Some((names, Some(value))) = before {
            let name = names.first().map_or("", |n| node_text(*n, source));
            self.give(name, value, source);
        }
    }

    /// Notes what `name` holds from here on.
    fn give(&mut self, name: &'s str, value: Node<'t>, source: &'s str) {
        if self.is_result(value, source) {
            self.results.insert(name);
        } else if value.kind() == "call_expression" {
            self.results.remove(name);
        }
    }

    /// Whether a condition holds when `m.Run()` gave 1. It is 1 if a test
    /// failed: `if code > 1` is not for that.
    fn holds(&self, mut n: Node<'_>, source: &str) -> Option<bool> {
        while n.kind() == "parenthesized_expression" {
            n = n.named_child(0)?;
        }
        if matches!(n.kind(), "true" | "false") {
            return Some(n.kind() == "true");
        }
        let side = |name| n.child_by_field_name(name);
        let (left, right) = (side("left")?, side("right")?);
        let value = |n: Node<'_>| match self.is_result(n, source) {
            true => Some(1),
            false => node_text(n, source).parse::<i64>().ok(),
        };
        if !self.is_result(left, source) && !self.is_result(right, source) {
            return None;
        }
        let (a, b) = (value(left)?, value(right)?);
        match node_text(side("operator")?, source) {
            "==" => Some(a == b),
            "!=" => Some(a != b),
            "<" => Some(a < b),
            "<=" => Some(a <= b),
            ">" => Some(a > b),
            ">=" => Some(a >= b),
            _ => None,
        }
    }

    /// The cases of a `switch` that a failure takes.
    fn switch(&self, n: Node<'t>, source: &str, parts: &mut HashMap<usize, Part>) {
        let of = n.child_by_field_name("value");
        let mut w = n.walk();
        let cases: Vec<Node<'t>> = n.named_children(&mut w).collect();
        let mut open = Part::Because;
        let mut default = None;
        for case in cases {
            if case.kind() == "default_case" {
                default = Some(case);
            }
            let Some(labels) = case.child_by_field_name("value") else {
                continue;
            };
            if case.kind() != "expression_case" {
                continue;
            }
            let mut w = labels.walk();
            let is = |l: Node<'_>| match of {
                Some(of) if self.is_result(of, source) => {
                    node_text(l, source).parse::<i64>().ok().map(|n| n == 1)
                }
                Some(_) => None,
                None => self.holds(l, source),
            };
            let all: Vec<Option<bool>> = labels.named_children(&mut w).map(is).collect();
            let part = if all.contains(&Some(true)) {
                std::mem::replace(&mut open, Part::Dead)
            } else if all.contains(&None) && !matches!(open, Part::Dead) {
                open = Part::Maybe;
                Part::Maybe
            } else {
                Part::Dead
            };
            parts.insert(case.id(), part);
        }
        parts.extend(default.map(|d| (d.id(), open)));
    }

    fn steps_of(&self, closure: Option<&'s str>) -> &[Step<'t, 's>] {
        self.steps.get(&closure).map_or(&[], Vec::as_slice)
    }

    fn uses(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

/// The names that a declaration or an assignment gives a value, and the value
/// when there is one.
fn binding(n: Node<'_>) -> (Vec<Node<'_>>, Option<Node<'_>>) {
    let field = |name| n.child_by_field_name(name);
    let mut w = n.walk();
    let names = match field("left") {
        Some(left) if left.kind() == "expression_list" => left.named_children(&mut w).collect(),
        Some(left) => vec![left],
        None => n.children_by_field_name("name", &mut w).collect(),
    };
    let plain = field("operator").is_none_or(|o| matches!(o.kind(), "=" | ":="));
    let value = field("right").or(field("value"));
    let value = value.and_then(|v| match v.kind() {
        "expression_list" => v.named_child(0).filter(|_| v.named_child_count() == 1),
        _ => Some(v),
    });
    (names, value.filter(|_| plain))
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
