//! Go and Rust: functions that give back a function.
//!
//! What such a function checks in the closure it gives back
//! (`func pays(want int) func(*testing.T)`) is checked where that is called.
//! A call whose value goes on, into `t.Run`, a variable that is used or the
//! caller's own result, counts as one that checks. One whose value is dropped,
//! alone or in a list that nobody uses, runs only what the function does before
//! it gives the closure back; so does one of a function that gives back what
//! another such function gave it.

use super::helpers::as_written;
use crate::analyzer::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

type Span = (usize, usize);

/// The only one of a list: Go has lists of names and of values.
fn only(n: Node<'_>) -> Option<Node<'_>> {
    match n.kind() {
        "expression_list" => n.named_child(0).filter(|_| n.named_child_count() == 1),
        _ => Some(n),
    }
}

/// What a function gives back.
pub(crate) struct Given {
    /// What runs only when that is called: closures, and in Rust the blocks
    /// that are `async`.
    pub closures: Vec<Span>,
    /// The functions, as written, that give what it gives back.
    pub calls: BTreeSet<String>,
}

/// What the function with this body gives back. In Rust that is also the last
/// expression of the body.
pub(crate) fn given<'t>(body: Node<'t>, source: &str, rust: bool) -> Given {
    let is_closure = |n: Node<'_>| {
        matches!(
            n.kind(),
            "func_literal" | "closure_expression" | "async_block"
        )
    };
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut values: Vec<Node<'_>> = Vec::new();
    // `check := func(…) { … }`, given back by its name.
    let mut named: HashMap<&str, Vec<Node<'t>>> = HashMap::new();
    preorder(body, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        let mut keep = |name: Option<Node<'t>>, value: Option<Node<'t>>| {
            if let (Some(name), Some(value)) = (name.and_then(only), value.and_then(only))
                && (is_closure(value) || value.kind() == "call_expression")
            {
                named.entry(text(name)).or_default().push(value);
            }
        };
        match n.kind() {
            "return_statement" | "return_expression" => values.extend(n.named_child(0)),
            "short_var_declaration" | "assignment_statement" => keep(part("left"), part("right")),
            "let_declaration" => keep(part("pattern"), part("value")),
            "var_spec" => keep(part("name"), part("value")),
            _ => {}
        }
        // What a closure returns is not what the function does.
        match is_closure(n) || n.kind() == "function_item" {
            true => Visit::Skip,
            false => Visit::Descend,
        }
    });
    if rust {
        values.push(body);
    }
    let (mut closures, mut calls) = (Vec::new(), BTreeSet::new());
    while let Some(n) = values.pop() {
        let mut w = n.walk();
        match n.kind() {
            _ if is_closure(n) => closures.push((n.start_byte(), n.end_byte())),
            "identifier" => values.extend(named.remove(text(n)).into_iter().flatten()),
            "block" => {
                let last = n.named_children(&mut w).filter(|c| !c.is_extra()).last();
                values.extend(last.filter(|l| !text(*l).ends_with(';')));
            }
            // `Box::new(move || …)`, `Some(…)`; and `async { … }.boxed()`.
            "call_expression" => {
                let Some(f) = n.child_by_field_name("function") else {
                    continue;
                };
                match wraps(text(f)) {
                    true => values.extend(n.child_by_field_name("arguments")),
                    false => {
                        let f = as_written(text(f));
                        calls.extend(f.split("::<").next().map(str::to_string));
                    }
                }
                let on = f.child_by_field_name("value");
                values.extend(on.filter(|_| f.kind() == "field_expression"));
            }
            "function_item" | "await_expression" => {}
            _ => values.extend(n.named_children(&mut w)),
        }
    }
    Given { closures, calls }
}

/// Whether a function of the library keeps what it is given: `Box::new`.
fn wraps(callee: &str) -> bool {
    let name = callee.rsplit("::").next().unwrap_or("");
    matches!(name, "new" | "from" | "pin" | "Some" | "Ok" | "Err")
}

/// What a value is made of: of `[]check{pays(6), other}` the call and the name,
/// of `Some(mk(2))` that in it as well.
fn parts<'t>(value: Node<'t>, source: &str, out: &mut Vec<Node<'t>>) {
    let mut left = vec![value];
    while let Some(n) = left.pop() {
        let part = |field: &str| n.child_by_field_name(field);
        match n.kind() {
            "identifier" => out.push(n),
            "call_expression" => {
                out.push(n);
                let f = part("function").map_or("", |f| node_text(f, source).trim());
                if wraps(f) || f == "append" {
                    left.extend(part("arguments"));
                }
            }
            "block" => left.extend(children(n).pop()),
            "if_expression" => {
                left.extend(part("consequence").into_iter().chain(part("alternative")))
            }
            "match_expression" => left.extend(part("body")),
            "match_arm" => left.extend(part("value")),
            "selector_expression" | "field_expression" | "index_expression" => {
                left.extend(n.named_child(0));
            }
            "expression_statement" if !stands(n) => {}
            "expression_statement"
            | "arguments"
            | "argument_list"
            | "array_expression"
            | "tuple_expression"
            | "reference_expression"
            | "parenthesized_expression"
            | "struct_expression"
            | "field_initializer_list"
            | "field_initializer"
            | "shorthand_field_initializer"
            | "else_clause"
            | "type_cast_expression"
            | "unsafe_block"
            | "match_block"
            | "expression_list"
            | "composite_literal"
            | "literal_value"
            | "literal_element"
            | "keyed_element"
            | "unary_expression" => left.extend(children(n)),
            _ => {}
        }
    }
}

fn children(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    n.named_children(&mut w).filter(|c| !c.is_extra()).collect()
}

/// Whether a statement may be the value of the block it ends:
/// `if a { mk(2) } else { mk(3) }`, without a `;`.
fn stands(statement: Node<'_>) -> bool {
    let what = statement.named_child(0).map_or("", |c| c.kind());
    matches!(what, "if_expression" | "match_expression") && statement.child_count() == 1
}

/// The calls in a file of Go or Rust whose value is dropped. A value is handed
/// on where it is called, an argument, a result, or in a variable that is used
/// so. It is dropped as a statement of its own, in `_`, in a local that nobody
/// reads, in `drop` and the like, and where it is only compared with `nil`.
pub(crate) fn dropped(root: Node<'_>, source: &str) -> HashSet<Span> {
    let mut out = HashSet::new();
    let mut names = Names::default();
    let mut end = 0;
    preorder(root, |n, _| {
        // Another function: the names in it are its own.
        let function = matches!(
            n.kind(),
            "function_item" | "function_declaration" | "method_declaration"
        );
        if function && n.start_byte() >= end {
            end = n.end_byte();
            std::mem::take(&mut names).settle(&mut out);
        }
        // `checks[i](t)` is read as a conversion to a type `checks[i]`.
        if is_name(n) || n.kind() == "type_identifier" {
            *names.uses.entry(node_text(n, source)).or_default() += 1;
        }
        // A variable of the package may be used in any file.
        if n.kind() != "var_spec" || n.start_byte() < end {
            for set in names.sets(n, source) {
                names.set(&set, source, &mut out);
            }
        }
        Visit::Descend
    });
    names.settle(&mut out);
    out
}

/// What a statement gives to the names on the left, or drops where there are
/// none.
struct Set<'t> {
    left: Vec<Node<'t>>,
    values: Vec<Node<'t>>,
    declares: bool,
}

/// The variables of a function.
#[derive(Default)]
struct Names<'s> {
    locals: HashSet<&'s str>,
    /// Those of them that hold a list or struct that nobody else had then.
    made: HashSet<&'s str>,
    /// How often each name is read.
    uses: HashMap<&'s str, isize>,
    /// The calls and the names whose values went into each.
    kept: HashMap<&'s str, (Vec<Span>, Vec<&'s str>)>,
}

impl<'s> Names<'s> {
    fn sets<'t>(&mut self, n: Node<'t>, source: &str) -> Vec<Set<'t>> {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let list = |field: &str| {
            let mut w = n.walk();
            let of: Vec<_> = n.children_by_field_name(field, &mut w).collect();
            match of.first() {
                Some(l) if l.kind() == "expression_list" => children(*l),
                _ => of,
            }
        };
        let set = |left, values, declares| Set {
            left,
            values,
            declares,
        };
        let dropped = |values| vec![set(Vec::new(), values, false)];
        let (left, values) = match n.kind() {
            "expression_statement" if stands(n) => return Vec::new(),
            "expression_statement" | "defer_statement" | "go_statement" => {
                return dropped(children(n));
            }
            "binary_expression" => {
                let sides = [list("left"), list("right")].concat();
                match sides.iter().any(|s| s.kind() == "nil") {
                    true => return dropped(sides),
                    false => return Vec::new(),
                }
            }
            "let_declaration" | "let_condition" => (list("pattern"), list("value")),
            "var_spec" => (list("name"), list("value")),
            "short_var_declaration" | "assignment_statement" | "assignment_expression" => {
                (list("left"), list("right"))
            }
            // Of a list: a function that is ranged over is called.
            "range_clause" => {
                let known =
                    |r: &Node<'_>| r.kind() == "composite_literal" || self.made.contains(text(*r));
                let of = list("right");
                match of.iter().all(known) {
                    true => (list("left").pop().into_iter().collect(), of),
                    false => return Vec::new(),
                }
            }
            "call_expression" => {
                let args = n
                    .child_by_field_name("arguments")
                    .map_or(Vec::new(), children);
                let f = n.child_by_field_name("function");
                let callee = f.map_or("", text);
                let prints = ["fmt.Print", "fmt.Fprint", "fmt.Sprint"];
                return match (last_name(callee), callee.rsplit_once('.')) {
                    ("drop" | "forget" | "size_of_val" | "len" | "cap", _) => dropped(args),
                    _ if prints.iter().any(|p| callee.starts_with(p)) => dropped(args),
                    // `checks.push(…)`
                    (_, Some((on, "push" | "push_back" | "insert" | "extend")))
                        if self.made.contains(on) =>
                    {
                        vec![set(f.into_iter().collect(), args, false)]
                    }
                    _ => Vec::new(),
                };
            }
            _ => return Vec::new(),
        };
        let declares = !n.kind().starts_with("assignment");
        if left.len() != values.len() {
            return vec![set(left, values, declares)];
        }
        let pairs = left.into_iter().zip(values);
        pairs
            .map(|(l, r)| set(vec![l], vec![r], declares))
            .collect()
    }

    fn set(&mut self, set: &Set<'_>, source: &'s str, out: &mut HashSet<Span>) {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut names = Vec::new();
        for l in &set.left {
            if let "index_expression"
            | "selector_expression"
            | "field_expression"
            | "unary_expression"
            | "parenthesized_expression" = l.kind()
            {
                // `tests["a"] = …`, `m.onPay = …`, `checks.push(…)`: as a
                // variable where the list or struct was made here. Others may
                // see any other.
                let on = l.named_child(0).map_or("", text);
                if !self.made.contains(on) || l.kind() == "unary_expression" {
                    return;
                }
                names.push(on);
                continue;
            }
            preorder(*l, |c, _| {
                if is_name(c) {
                    names.push(text(c));
                }
                Visit::Descend
            });
            let last = names.last().copied().unwrap_or("");
            let made = |v: &Node<'_>| makes(*v, source) || text(*v).starts_with("append(");
            if set.declares {
                self.locals.extend(&names);
            }
            if set.declares && set.values.iter().all(|v| makes(*v, source)) {
                self.made.insert(last);
            } else if !set.values.iter().all(made) {
                self.made.remove(last);
            }
        }
        let mut of = Vec::new();
        set.values.iter().for_each(|v| parts(*v, source, &mut of));
        let (from, calls): (Vec<_>, Vec<_>) = of.into_iter().partition(|n| is_name(*n));
        let from: Vec<&str> = from.into_iter().map(text).collect();
        // Neither side is a use of its names.
        for name in names.iter().chain(&from) {
            *self.uses.entry(name).or_default() -= 1;
        }
        let calls = calls.iter().map(|c| (c.start_byte(), c.end_byte()));
        // `Some` of `let Some(check) = …`
        names.retain(|n| *n != "_" && !n.starts_with(char::is_uppercase));
        if set.left.len() > 1 {
            // Go's `err` and `ok` say nothing of what comes with them.
            names.retain(|n| !matches!(*n, "err" | "ok"));
        }
        let Some((into, others)) = names.split_first() else {
            return out.extend(calls);
        };
        // One value for several names: a use of any is one of it.
        for name in others {
            self.kept.entry(name).or_default().1.push(into);
        }
        let kept = self.kept.entry(into).or_default();
        kept.0.extend(calls);
        kept.1.extend(from);
    }

    fn settle(mut self, out: &mut HashSet<Span>) {
        let used = |n: &str| self.uses.get(n).is_some_and(|u| *u > 0) || !self.locals.contains(n);
        let mut read: Vec<&str> = self.kept.keys().copied().filter(|n| used(n)).collect();
        while let Some(name) = read.pop() {
            read.extend(self.kept.remove(name).unwrap_or_default().1);
        }
        out.extend(self.kept.into_values().flat_map(|k| k.0));
    }
}

fn is_name(n: Node<'_>) -> bool {
    matches!(n.kind(), "identifier" | "shorthand_field_identifier")
}

/// `new` of `Vec::<u8>::new`, `drop` of `mem::drop::<F>`
fn last_name(callee: &str) -> &str {
    let mut parts = callee.rsplit("::");
    parts.find(|p| !p.starts_with('<')).unwrap_or(callee)
}

/// Whether a value is a list or a struct that nobody else has.
fn makes(value: Node<'_>, source: &str) -> bool {
    let f = value.child_by_field_name("function");
    match value.kind() {
        "composite_literal" | "struct_expression" => true,
        "unary_expression" => node_text(value, source).trim().ends_with('}'),
        "macro_invocation" => node_text(value, source).starts_with("vec!"),
        _ => f.is_some_and(|f| {
            let name = last_name(node_text(f, source));
            matches!(name, "make" | "new" | "default" | "with_capacity")
        }),
    }
}
