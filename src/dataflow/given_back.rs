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
    /// that are `async`. In Go not one that the function uses itself:
    /// `t.Cleanup(f); return f`.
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
    // Each with the name that it was given back by.
    let (mut closures, mut calls) = (Vec::new(), Vec::new());
    let mut values: Vec<(Node<'_>, Option<&str>)> = values.into_iter().map(|v| (v, None)).collect();
    let (mut back, mut seen) = (Vec::new(), HashSet::new());
    while let Some((n, by)) = values.pop() {
        let mut w = n.walk();
        let mut go = |n: Option<Node<'t>>| values.extend(n.map(|n| (n, by)));
        match n.kind() {
            _ if is_closure(n) => closures.push(((n.start_byte(), n.end_byte()), by)),
            "identifier" => {
                let name = text(n);
                let first = seen.insert(name);
                back.push(name);
                let of = named.get(name).filter(|_| first).into_iter().flatten();
                values.extend(of.map(|v| (*v, Some(name))));
            }
            "block" => {
                let last = n.named_children(&mut w).filter(|c| !c.is_extra()).last();
                go(last.filter(|l| !text(*l).ends_with(';')));
            }
            // `Box::new(move || …)`, `Some(…)`; and `async { … }.boxed()`.
            "call_expression" => {
                let Some(f) = n.child_by_field_name("function") else {
                    continue;
                };
                match wraps(text(f)) {
                    true => go(n.child_by_field_name("arguments")),
                    false => {
                        let f = as_written(text(f));
                        calls.extend(f.split("::<").next().map(|f| (f.to_string(), by)));
                    }
                }
                let on = f.child_by_field_name("value");
                go(on.filter(|_| f.kind() == "field_expression"));
            }
            "function_item" | "await_expression" => {}
            _ => values.extend(n.named_children(&mut w).map(|n| (n, by))),
        }
    }
    named.retain(|_, of| of.iter().any(|v| is_closure(*v)));
    let by_name = closures.iter().any(|c| c.1.is_some()) || calls.iter().any(|c| c.1.is_some());
    let used = match by_name && !rust {
        true => used(body, source, &back, &named),
        false => HashSet::new(),
    };
    let only_back = |by: &Option<&str>| by.is_none_or(|by| !used.contains(by));
    Given {
        closures: (closures
            .into_iter()
            .filter(|c| only_back(&c.1))
            .map(|c| c.0))
        .collect(),
        calls: (calls.into_iter().filter(|c| only_back(&c.1)).map(|c| c.0)).collect(),
    }
}

/// The names that a function of Go reads for something else than to give back
/// what they hold: `t.Cleanup(f); return f`. That a closure names itself is
/// none.
fn used<'s>(
    body: Node<'_>,
    source: &'s str,
    back: &[&'s str],
    closures: &HashMap<&'s str, Vec<Node<'_>>>,
) -> HashSet<&'s str> {
    let mut names = Names::default();
    preorder(body, |n, _| {
        names.node(n, source, &HashSet::new(), &mut HashSet::new());
        Visit::Descend
    });
    let mut none = |name| *names.uses.entry(name).or_default() -= 1;
    back.iter().for_each(|name| none(*name));
    for (name, of) in closures {
        for value in of.iter().filter(|v| v.kind() != "call_expression") {
            preorder(*value, |c, _| {
                if is_name(c) && node_text(c, source) == *name {
                    none(*name);
                }
                Visit::Descend
            });
        }
    }
    names.read()
}

/// Whether a function of the library keeps what it is given: `Box::new`. One
/// of any other type may run it, at once or when the value is dropped.
fn wraps(callee: &str) -> bool {
    match last_name(callee) {
        "new" | "from" | "pin" => of_std(callee),
        name => matches!(name, "Some" | "Ok" | "Err"),
    }
}

/// Whether a path leads to a function of a type that only holds values:
/// `std::rc::Rc::new`, `Vec::<u8>::new`.
fn of_std(callee: &str) -> bool {
    let path = callee.split("::<").next().unwrap_or(callee);
    path.rsplit("::").take(2).any(|name| {
        matches!(
            name,
            "Arc"
                | "BTreeMap"
                | "BTreeSet"
                | "BinaryHeap"
                | "Box"
                | "Cell"
                | "HashMap"
                | "HashSet"
                | "LazyCell"
                | "LazyLock"
                | "LinkedList"
                | "ManuallyDrop"
                | "Mutex"
                | "OnceCell"
                | "OnceLock"
                | "Option"
                | "Pin"
                | "Rc"
                | "RefCell"
                | "RwLock"
                | "Vec"
                | "VecDeque"
        )
    })
}

/// What a value is made of: of `[]check{pays(6), other}` the call and the name,
/// of `Some(mk(2))` that in it as well.
fn parts<'t>(value: Node<'t>, source: &str, plain: &HashSet<&str>, out: &mut Vec<Node<'t>>) {
    let mut left = vec![value];
    while let Some(n) = left.pop() {
        crate::walk::count(1);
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
            "struct_expression" if !is_plain(n, source, plain) => {}
            "expression_statement"
            | "arguments"
            | "argument_list"
            | "array_expression"
            | "tuple_expression"
            | "reference_expression"
            | "parenthesized_expression"
            | "else_clause"
            | "type_cast_expression"
            | "unsafe_block"
            | "match_block"
            | "expression_list"
            | "struct_expression"
            | "field_initializer_list"
            | "field_initializer"
            | "shorthand_field_initializer"
            | "composite_literal"
            | "literal_value"
            | "literal_element"
            | "keyed_element"
            | "unary_expression" => left.extend(children(n)),
            _ => {}
        }
    }
}

/// The structs of a file of Rust that nothing in it says how to drop.
fn plain<'s>(root: Node<'_>, source: &'s str) -> HashSet<&'s str> {
    let (mut structs, mut drops) = (HashSet::new(), HashSet::new());
    preorder(root, |n, _| {
        let part = |field: &str| {
            let of = n.child_by_field_name(field);
            let of = of.map_or("", |of| node_text(of, source));
            last_name(of.split('<').next().unwrap_or(of).trim())
        };
        match n.kind() {
            "struct_item" => structs.insert(part("name")),
            "impl_item" if part("trait") == "Drop" => drops.insert(part("type")),
            _ => false,
        };
        Visit::Descend
    });
    structs.retain(|name| !drops.contains(name));
    structs
}

/// Whether this is `Q { … }` of one of those.
fn is_plain(n: Node<'_>, source: &str, plain: &HashSet<&str>) -> bool {
    let name = n.child_by_field_name("name");
    name.is_some_and(|name| plain.contains(node_text(name, source).trim()))
}

fn children(n: Node<'_>) -> Vec<Node<'_>> {
    crate::walk::count(n.named_child_count());
    let mut w = n.walk();
    n.named_children(&mut w).filter(|c| !c.is_extra()).collect()
}

/// Whether a statement may be the value of the block it ends:
/// `if a { mk(2) } else { mk(3) }`, without a `;`.
fn stands(statement: Node<'_>) -> bool {
    let what = statement.named_child(0).map_or("", |c| c.kind());
    let is = matches!(
        what,
        "if_expression" | "match_expression" | "block" | "unsafe_block"
    );
    is && statement.child_count() == 1
}

/// The calls in a file of Go or Rust whose value is dropped. A value is handed
/// on where it is called, an argument, a result, or in a variable that is used
/// so. It is dropped as a statement of its own, in `_`, in a local that nobody
/// reads, in `drop` and the like, and where it is only compared with `nil`.
pub(crate) fn dropped(root: Node<'_>, source: &str) -> HashSet<Span> {
    let mut out = HashSet::new();
    let plain = plain(root, source);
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
        // A variable of the package may be used in any file.
        if n.kind() != "var_spec" || n.start_byte() < end {
            names.node(n, source, &plain, &mut out);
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
    fn node(
        &mut self,
        n: Node<'_>,
        source: &'s str,
        plain: &HashSet<&str>,
        out: &mut HashSet<Span>,
    ) {
        // `checks[i](t)` is read as a conversion to a type `checks[i]`.
        if is_name(n) || n.kind() == "type_identifier" {
            *self.uses.entry(node_text(n, source)).or_default() += 1;
        }
        for set in self.sets(n, source) {
            self.set(&set, source, plain, out);
        }
    }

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

    fn set(
        &mut self,
        set: &Set<'_>,
        source: &'s str,
        plain: &HashSet<&str>,
        out: &mut HashSet<Span>,
    ) {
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
            let made = |v: &Node<'_>| makes(*v, source, plain) || text(*v).starts_with("append(");
            if set.declares {
                self.locals.extend(&names);
            }
            if set.declares && set.values.iter().all(|v| makes(*v, source, plain)) {
                self.made.insert(last);
            } else if !set.values.iter().all(made) {
                self.made.remove(last);
            }
        }
        let mut of = Vec::new();
        set.values
            .iter()
            .for_each(|v| parts(*v, source, plain, &mut of));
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

    /// The names that are read, or whose value goes into one that is. What
    /// was kept in others stays.
    fn read(&mut self) -> HashSet<&'s str> {
        let used = self.uses.iter().filter(|(_, u)| **u > 0).map(|u| *u.0);
        let others = self.kept.keys().filter(|n| !self.locals.contains(**n));
        let mut left: Vec<&str> = used.chain(others.copied()).collect();
        let mut read = HashSet::new();
        while let Some(name) = left.pop() {
            read.insert(name);
            left.extend(self.kept.remove(name).unwrap_or_default().1);
        }
        read
    }

    fn settle(mut self, out: &mut HashSet<Span>) {
        self.read();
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
fn makes(value: Node<'_>, source: &str, plain: &HashSet<&str>) -> bool {
    let f = value.child_by_field_name("function");
    match value.kind() {
        "composite_literal" => true,
        "struct_expression" => is_plain(value, source, plain),
        "unary_expression" => node_text(value, source).trim().ends_with('}'),
        "macro_invocation" => node_text(value, source).starts_with("vec!"),
        _ => f.is_some_and(|f| {
            let callee = node_text(f, source).trim();
            matches!(callee, "make" | "new")
                || matches!(last_name(callee), "new" | "default" | "with_capacity")
                    && of_std(callee)
        }),
    }
}
