//! Python: whether a test asserts what something else left in its own list,
//! dictionary or set.
//!
//! `cache = {}; run(query, cache); assert cache == {"a": 1}` asserts what `run`
//! did, though everything in it is the test's own. `payload = {"a": 1};
//! save(payload); assert payload["a"] == 1` holds whatever `save` does. So the
//! container has to start empty, or what is asserted must not hold for it as
//! it is written; and something other than the test has to be given it before.

use super::stand_in::Says;
use super::*;
use crate::walk::{Visit, preorder_with};

/// A value of what is written out. What is not known is no value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    None,
    /// A number, or a truth value, which is one.
    Int(i64),
    Str(String),
    List(Vec<Known>),
    Tuple(Vec<Known>),
    Set(BTreeSet<Value>),
    Dict(BTreeMap<Value, Known>),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Known {
    /// Not known.
    Open,
    /// It raises: `{}["a"]`.
    Raises,
    Is(Value),
}

/// What is written longer than this is not compared with anything.
const LONGEST: usize = 4096;
/// How many names are followed for one assertion.
const MOST: usize = 256;
/// How deep an expression is followed.
const DEEP: usize = 24;

/// What the test does with a name, in the order it is written.
#[derive(Debug)]
enum Event<'t> {
    Set(Node<'t>),
    /// Something the test does to it itself, or that is not followed.
    Change,
    /// It is given to a call. `true` where that is certain to run.
    Given(bool),
}

/// What a name holds from some place on: where it got that, the value as it is
/// written, and whether it is given to something from there on, and to
/// something that is certain to run.
type Holds<'t> = (usize, Node<'t>, Option<bool>);

pub(super) struct Filled<'t, 's> {
    source: &'s str,
    of: BTreeMap<&'s str, Vec<(usize, Event<'t>)>>,
    /// For each of these events, what the name holds after it, where that is
    /// known.
    after: BTreeMap<&'s str, Vec<(usize, Option<Holds<'t>>)>>,
    /// Names for a method of another: `add = seen.append`.
    fillers: BTreeMap<&'s str, &'s str>,
    /// From, to: what may not run, or is expected to raise.
    unsure: Vec<(usize, usize)>,
    /// The values that were read, by where they are written.
    known: std::cell::RefCell<BTreeMap<usize, Known>>,
}

/// Whether a call leaves what it is given as it is, or is the test's own work.
fn only_looks(callee: &str, function: Node<'_>) -> bool {
    const NAMES: &[&str] = &[
        "all",
        "any",
        "bool",
        "copy",
        "count",
        "deepcopy",
        "dict",
        "dump",
        "dumps",
        "enumerate",
        "filter",
        "format",
        "frozenset",
        "hash",
        "id",
        "index",
        "isinstance",
        "iter",
        "join",
        "len",
        "list",
        "map",
        "max",
        "min",
        "next",
        "pformat",
        "pprint",
        "print",
        "range",
        "repr",
        "reversed",
        "set",
        "sorted",
        "str",
        "sum",
        "tuple",
        "type",
        "vars",
        "zip",
    ];
    // Of the standard library.
    const OF: &[&str] = &[
        "bisect",
        "copy",
        "functools",
        "heapq",
        "itertools",
        "json",
        "math",
        "operator",
        "pickle",
        "pprint",
        "random",
        "statistics",
        "sys",
        "warnings",
        "yaml",
    ];
    let root = callee.split_once('.').map_or("", |(root, _)| root);
    let name = callee.rsplit('.').next().unwrap_or(callee);
    let logs = |of: &str| {
        let of = of.trim_start_matches('_').to_ascii_lowercase();
        matches!(of.as_str(), "log" | "logger" | "logging")
    };
    NAMES.contains(&name)
        // `other.extend(items)` leaves `items` as they are.
        || super::python::PY_MUTATING_METHODS.contains(&name)
        || name.to_ascii_lowercase().contains("assert")
        || callee.contains("Mock")
        || callee.contains("mock")
        || root == "patch"
        || OF.contains(&root)
        || callee.split('.').any(logs)
        // `"{}".format(x)`
        || function
            .child_by_field_name("object")
            .is_some_and(|o| matches!(o.kind(), "string" | "concatenated_string"))
}

/// Whether an assertion says something of a name that no call can change:
/// that it is not `None`.
fn is_of_the_name(asserted: Node<'_>, source: &str) -> bool {
    let bare = |n: Option<Node<'_>>| n.is_some_and(|n| n.kind() == "identifier");
    match asserted.kind() {
        "comparison_operator" => {
            let mut w = asserted.walk();
            let by_identity = asserted
                .children(&mut w)
                .any(|c| c.kind().starts_with("is"));
            by_identity && bare(asserted.named_child(0))
        }
        "call" => {
            let callee = asserted.child_by_field_name("function");
            let args = asserted.child_by_field_name("arguments");
            callee.is_some_and(|f| {
                matches!(
                    node_text(f, source).trim(),
                    "self.assertIsNotNone" | "self.assertIsNone"
                )
            }) && bare(args.and_then(|a| a.named_child(0)))
        }
        _ => false,
    }
}

fn is_container(n: Node<'_>) -> bool {
    matches!(n.kind(), "dictionary" | "list" | "set")
}

/// Whether nothing is in a container that is written out.
fn is_empty(n: Node<'_>) -> bool {
    let mut w = n.walk();
    is_container(n) && n.named_children(&mut w).all(|c| c.kind() == "comment")
}

impl<'t, 's> Filled<'t, 's> {
    /// Reads the test's body. `stand_ins` is what it replaces.
    /// Only the code under test fills a container: what a function of the
    /// tests puts into one is the test's own, and so is what a fake does.
    pub(super) fn new(
        body: Node<'t>,
        source: &'s str,
        stand_ins: &super::py_stand_ins::TestStandIns<'_, 't, '_>,
        imports: &PyImportTable,
    ) -> Self {
        let made = super::python::made_by_code(body, source, imports);
        let mut out = Self {
            source,
            of: BTreeMap::new(),
            after: BTreeMap::new(),
            fillers: BTreeMap::new(),
            unsure: Vec::new(),
            known: Default::default(),
        };
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut own_mocks: BTreeSet<&str> = BTreeSet::new();
        let roots = super::python::Roots::default();
        preorder_with(body, false, |n, &unsure| {
            let at = n.start_byte();
            let mut below = unsure;
            match n.kind() {
                "assignment" => {
                    let (left, right) = (
                        n.child_by_field_name("left"),
                        n.child_by_field_name("right"),
                    );
                    match (left, right) {
                        (Some(l), Some(r)) if l.kind() == "identifier" => {
                            if r.kind() == "call" && text(r).contains("Mock(") {
                                own_mocks.insert(text(l));
                            }
                            match out.filler(r) {
                                Some(of) => out.fillers.insert(text(l), of),
                                None => out.fillers.remove(text(l)),
                            };
                            // From here on another name is this one's too.
                            if r.kind() == "identifier" {
                                out.note(text(r), at, Event::Change);
                            }
                            out.note(text(l), n.end_byte(), Event::Set(r));
                        }
                        (Some(l), r) => {
                            out.change(l, n.end_byte());
                            // `bus.on_event = seen.append`
                            let root = super::python::root_name(l, source);
                            if (imports.is_code(root) || made.contains(root))
                                && let Some(of) = r.and_then(|r| out.filler(r))
                            {
                                out.note(of, n.end_byte(), Event::Given(!unsure));
                            }
                        }
                        _ => {}
                    }
                }
                "augmented_assignment" | "for_statement" | "for_in_clause" => {
                    if let Some(l) = n.child_by_field_name("left") {
                        out.change(l, at);
                    }
                }
                "named_expression" => {
                    if let Some(l) = n.child_by_field_name("name") {
                        out.change(l, at);
                    }
                }
                "as_pattern_target" | "delete_statement" | "global_statement"
                | "nonlocal_statement" => out.change(n, at),
                "call" => {
                    if let Some(root) = super::python::py_mutating_call_root(n, source) {
                        let name = out.of.get_key_value(root.as_str()).map(|(k, _)| *k);
                        if let Some(name) = name {
                            out.note(name, at, Event::Change);
                        }
                    }
                    let function = n.child_by_field_name("function");
                    let callee = function.map_or("", text);
                    let root = function.map_or("", |f| roots.of(f, source));
                    if let Some(of) = out.fillers.get(callee).copied() {
                        out.note(of, at, Event::Change);
                    }
                    let looks = function.is_none_or(|f| only_looks(callee, f))
                        || own_mocks.contains(root)
                        || !(imports.is_code(root) || made.contains(root))
                        || function
                            .is_some_and(|f| stand_ins.answers(f).is_some_and(|s| s != Says::No));
                    if !looks {
                        out.give(n, !unsure);
                    }
                }
                "with_statement" => {
                    let head = text(n).lines().next().unwrap_or("");
                    if ["aises", "suppress"].iter().any(|w| head.contains(w)) {
                        below = true;
                    }
                }
                "if_statement"
                | "while_statement"
                | "match_statement"
                | "try_statement"
                | "function_definition"
                | "lambda"
                | "conditional_expression"
                | "boolean_operator"
                | "list_comprehension"
                | "set_comprehension"
                | "dictionary_comprehension"
                | "generator_expression" => below = true,
                _ => {}
            }
            // What a loop runs, it may run never.
            below |= n.kind() == "for_statement";
            if below && !unsure {
                out.unsure.push((n.start_byte(), n.end_byte()));
            }
            Some(below)
        });
        for (name, mut events) in std::mem::take(&mut out.of) {
            // An event is noted where it is over.
            events.sort_by_key(|(at, _)| *at);
            let mut holds: Option<Holds<'t>> = None;
            let after = events.into_iter().map(|(at, e)| {
                match e {
                    Event::Change => holds = None,
                    Event::Set(value) => holds = Some((at, value, None)),
                    Event::Given(runs) => {
                        if let Some((_, _, given)) = &mut holds {
                            *given = Some(runs || *given == Some(true));
                        }
                    }
                }
                (at, holds)
            });
            out.after.insert(name, after.collect());
        }
        out
    }

    fn note(&mut self, name: &'s str, at: usize, event: Event<'t>) {
        self.of.entry(name).or_default().push((at, event));
    }

    /// Notes that everything named in `target` is no longer what it was.
    fn change(&mut self, target: Node<'t>, at: usize) {
        let mut names = Vec::new();
        crate::walk::preorder(target, |n, _| {
            if n.kind() == "identifier" {
                names.push(node_text(n, self.source).trim());
            }
            Visit::Descend
        });
        for name in names {
            self.note(name, at, Event::Change);
        }
    }

    /// The name whose own method `n` is: `seen` of `seen.append`, which
    /// whoever gets it can fill the list with.
    fn filler(&self, n: Node<'t>) -> Option<&'s str> {
        let method = n
            .child_by_field_name("attribute")
            .filter(|_| n.kind() == "attribute")?;
        let method = node_text(method, self.source).trim();
        let fills = method == "__setitem__" || super::python::PY_MUTATING_METHODS.contains(&method);
        let of = n
            .child_by_field_name("object")
            .filter(|o| fills && o.kind() == "identifier")?;
        Some(node_text(of, self.source).trim())
    }

    /// Notes what a call is given, by itself or in a list.
    fn give(&mut self, call: Node<'t>, runs: bool) {
        let mut open: Vec<Node<'t>> = call.child_by_field_name("arguments").into_iter().collect();
        while let Some(a) = open.pop() {
            match a.kind() {
                "identifier" => {
                    let name = node_text(a, self.source).trim();
                    self.note(name, call.end_byte(), Event::Given(runs));
                    if let Some(of) = self.fillers.get(name).copied() {
                        self.note(of, call.end_byte(), Event::Given(runs));
                    }
                }
                "attribute" => {
                    if let Some(of) = self.filler(a) {
                        self.note(of, call.end_byte(), Event::Given(runs));
                    }
                }
                // `partial(seen.__setitem__, "last")`
                "call" => open.extend(
                    a.child_by_field_name("arguments")
                        .filter(|_| node_text(a, self.source).contains("partial(")),
                ),
                "keyword_argument" | "pair" => open.extend(a.child_by_field_name("value")),
                "argument_list" | "dictionary" | "list" | "tuple" | "set" => {
                    let mut w = a.walk();
                    open.extend(a.named_children(&mut w));
                }
                _ => {}
            }
        }
    }

    /// Whether `assertion`, a statement that names only the test's own
    /// values, can fail by what something else did to one of them.
    pub(super) fn checks(&self, assertion: Node<'t>) -> bool {
        let at = assertion.start_byte();
        let i = self.unsure.partition_point(|(from, _)| *from <= at);
        // The outermost ones, which do not overlap.
        if i > 0 && self.unsure[i - 1].1 > at {
            return false;
        }
        let asserted = assertion.named_child(0);
        if asserted.is_some_and(|a| is_of_the_name(a, self.source)) {
            return false;
        }
        let mut reads = Vec::new();
        self.reads(assertion, at, &mut reads, &mut BTreeSet::new(), 0);
        if reads.is_empty() {
            return false;
        }
        reads.contains(&true) || self.holds(assertion) == Some(false)
    }

    /// What a name holds at `at`.
    fn last(&self, name: &str, at: usize) -> Option<Holds<'t>> {
        let after = self.after.get(name)?;
        let i = after.partition_point(|(when, _)| *when <= at);
        after.get(i.checked_sub(1)?)?.1
    }

    /// The containers of the test that `n` reads and that something was given
    /// before: for each whether it was empty, and that certain to run.
    fn reads(
        &self,
        n: Node<'t>,
        at: usize,
        out: &mut Vec<bool>,
        seen: &mut BTreeSet<usize>,
        depth: usize,
    ) {
        let mut names = Vec::new();
        crate::walk::preorder(n, |n, _| {
            if n.kind() == "identifier" {
                names.push(node_text(n, self.source).trim());
            }
            Visit::Descend
        });
        for name in names {
            if seen.len() > MOST || out.len() > MOST {
                return;
            }
            let Some((when, value, given)) = self.last(name, at) else {
                continue;
            };
            if let Some(runs) = given.filter(|_| is_container(value)) {
                out.push(runs && is_empty(value));
            } else if depth < DEEP && !is_container(value) && seen.insert(when) {
                // `first = found[0]`
                self.reads(value, value.start_byte(), out, seen, depth + 1);
            }
        }
    }

    /// Whether what a statement asserts holds for what the test wrote itself.
    fn holds(&self, statement: Node<'t>) -> Option<bool> {
        let at = statement.start_byte();
        let first = statement.named_child(0)?;
        if statement.kind() == "assert_statement" {
            return truth(&self.value(first, at, 0));
        }
        let args = first.child_by_field_name("arguments")?;
        let method = node_text(first.child_by_field_name("function")?, self.source);
        let mut w = args.walk();
        let args: Vec<Known> = args
            .named_children(&mut w)
            .filter(|a| a.kind() != "comment")
            .take(2)
            .map(|a| self.value(a, at, 0))
            .collect();
        let both = |op: &str| args.get(1).and_then(|b| truth(&compared(&args[0], op, b)));
        match method.trim().strip_prefix("self.assert")? {
            "Equal" | "Equals" | "DictEqual" | "ListEqual" | "SetEqual" | "TupleEqual" => {
                both("==")
            }
            "NotEqual" => both("!="),
            "In" => both("in"),
            "NotIn" => both("not in"),
            "Greater" => both(">"),
            "GreaterEqual" => both(">="),
            "Less" => both("<"),
            "LessEqual" => both("<="),
            "True" => truth(args.first()?),
            "False" => truth(args.first()?).map(|t| !t),
            "IsNone" => truth(&compared(args.first()?, "==", &Known::Is(Value::None))),
            "IsNotNone" => truth(&compared(args.first()?, "!=", &Known::Is(Value::None))),
            _ => None,
        }
    }

    /// What an expression is at `at`, if nothing but the test had a hand in
    /// what it names.
    fn value(&self, n: Node<'t>, at: usize, depth: usize) -> Known {
        if depth > DEEP {
            return Known::Open;
        }
        let of = |n: Node<'t>| self.value(n, at, depth + 1);
        let text = node_text(n, self.source).trim();
        let mut w = n.walk();
        let inner = || {
            let mut w = n.walk();
            let all = n.named_children(&mut w).filter(|c| c.kind() != "comment");
            all.collect::<Vec<_>>()
        };
        if text.len() > LONGEST {
            return Known::Open;
        }
        match n.kind() {
            "none" => Known::Is(Value::None),
            "true" => Known::Is(Value::Int(1)),
            "false" => Known::Is(Value::Int(0)),
            "integer" => text
                .parse()
                .map_or(Known::Open, |i| Known::Is(Value::Int(i))),
            "string" => plain(text).map_or(Known::Open, |s| Known::Is(Value::Str(s.to_string()))),
            "parenthesized_expression" => inner().first().map_or(Known::Open, |c| of(*c)),
            "identifier" => match self.last(text, at) {
                Some((when, value, _)) => {
                    if let Some(known) = self.known.borrow().get(&when) {
                        return known.clone();
                    }
                    let known = self.value(value, value.start_byte(), depth + 1);
                    self.known.borrow_mut().insert(when, known.clone());
                    known
                }
                None => Known::Open,
            },
            "list" | "tuple" | "set" => {
                let all = inner();
                if all.iter().any(|c| c.kind().contains("splat")) {
                    return Known::Open;
                }
                let all = all.into_iter().map(of);
                match n.kind() {
                    "list" => Known::Is(Value::List(all.collect())),
                    "tuple" => Known::Is(Value::Tuple(all.collect())),
                    _ => all
                        .map(is)
                        .collect::<Option<BTreeSet<Value>>>()
                        .map_or(Known::Open, |s| Known::Is(Value::Set(s))),
                }
            }
            "dictionary" => {
                let mut out = BTreeMap::new();
                for pair in inner() {
                    let key = pair.child_by_field_name("key").map(of).and_then(is);
                    let (Some(key), Some(v)) = (key, pair.child_by_field_name("value")) else {
                        return Known::Open;
                    };
                    out.insert(key, of(v));
                }
                Known::Is(Value::Dict(out))
            }
            "subscript" => {
                let on = n.child_by_field_name("value").map_or(Known::Open, of);
                let mut keys = n.children_by_field_name("subscript", &mut w);
                match (keys.next(), keys.next()) {
                    (Some(k), None) => item(&on, &of(k)),
                    _ => Known::Open,
                }
            }
            "not_operator" => {
                let of = n.child_by_field_name("argument").map_or(Known::Open, of);
                known(truth(&of).map(|t| !t))
            }
            "boolean_operator" => {
                let side = |f| n.child_by_field_name(f).map_or(Known::Open, of);
                let and = n
                    .child_by_field_name("operator")
                    .is_some_and(|o| o.kind() == "and");
                let left = side("left");
                match truth(&left) {
                    None => Known::Open,
                    Some(t) if t == and => side("right"),
                    Some(_) => left,
                }
            }
            "comparison_operator" => {
                let sides = inner();
                let ops: Vec<&str> = (n.children_by_field_name("operators", &mut w))
                    .map(|o| o.kind())
                    .collect();
                match (&sides[..], &ops[..]) {
                    ([a, b], [op]) => compared(&of(*a), op, &of(*b)),
                    _ => Known::Open,
                }
            }
            "call" => self.called(n, at, depth),
            _ => Known::Open,
        }
    }

    /// `len(x)`, `x.get("a")`, `x.keys()`.
    fn called(&self, call: Node<'t>, at: usize, depth: usize) -> Known {
        let (Some(f), Some(args)) = (
            call.child_by_field_name("function"),
            call.child_by_field_name("arguments"),
        ) else {
            return Known::Open;
        };
        let mut w = args.walk();
        let args: Vec<Known> = (args.named_children(&mut w).take(3))
            .map(|a| self.value(a, at, depth + 1))
            .collect();
        if f.kind() == "identifier" {
            return match (node_text(f, self.source), &args[..]) {
                ("len", [Known::Is(v)]) => {
                    size(v).map_or(Known::Raises, |n| Known::Is(Value::Int(n as i64)))
                }
                ("bool", [v]) => known(truth(v)),
                _ => Known::Open,
            };
        }
        let (Some(on), Some(name)) = (
            f.child_by_field_name("object"),
            f.child_by_field_name("attribute"),
        ) else {
            return Known::Open;
        };
        let Known::Is(Value::Dict(on)) = self.value(on, at, depth + 1) else {
            return Known::Open;
        };
        match (node_text(name, self.source), &args[..]) {
            ("keys", []) => Known::Is(Value::Set(on.into_keys().collect())),
            ("get", [Known::Is(key)]) => on.get(key).cloned().unwrap_or(Known::Is(Value::None)),
            ("get", [Known::Is(key), or]) => on.get(key).unwrap_or(or).clone(),
            _ => Known::Open,
        }
    }
}

/// What is in a string without anything to work out.
fn plain(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(['\\', '"', '\''])).then_some(inner)
}

fn is(k: Known) -> Option<Value> {
    match k {
        Known::Is(v) if closed(&v) => Some(v),
        _ => None,
    }
}

/// Whether all that is in a value is known.
fn closed(v: &Value) -> bool {
    let known = |k: &Known| matches!(k, Known::Is(v) if closed(v));
    match v {
        Value::List(all) | Value::Tuple(all) => all.iter().all(known),
        Value::Dict(all) => all.values().all(known),
        _ => true,
    }
}

fn known(truth: Option<bool>) -> Known {
    truth.map_or(Known::Open, |t| Known::Is(Value::Int(t.into())))
}

fn size(v: &Value) -> Option<usize> {
    Some(match v {
        Value::None | Value::Int(_) => return None,
        Value::Str(s) => s.chars().count(),
        Value::List(all) | Value::Tuple(all) => all.len(),
        Value::Set(all) => all.len(),
        Value::Dict(all) => all.len(),
    })
}

/// Whether an assertion of this passes: not where it raises.
fn truth(k: &Known) -> Option<bool> {
    match k {
        Known::Open => None,
        Known::Raises => Some(false),
        Known::Is(Value::None) => Some(false),
        Known::Is(Value::Int(i)) => Some(*i != 0),
        Known::Is(v) => size(v).map(|n| n > 0),
    }
}

fn item(on: &Known, key: &Known) -> Known {
    match (on, key) {
        (Known::Raises, _) => Known::Raises,
        (Known::Is(Value::Dict(all)), Known::Is(key)) if closed(key) => {
            all.get(key).cloned().unwrap_or(Known::Raises)
        }
        (Known::Is(Value::List(all) | Value::Tuple(all)), Known::Is(Value::Int(i))) => {
            let i = if *i < 0 { all.len() as i64 + i } else { *i };
            let at = usize::try_from(i).ok().and_then(|i| all.get(i));
            at.cloned().unwrap_or(Known::Raises)
        }
        _ => Known::Open,
    }
}

/// Whether two values are the same, where that is known.
fn same(a: &Known, b: &Known) -> Option<bool> {
    let (Known::Is(a), Known::Is(b)) = (a, b) else {
        return None;
    };
    // What differs says so, whatever else is not known.
    let all = |mut each: Vec<Option<bool>>| {
        each.sort();
        match each.first() {
            None => Some(true),
            _ if each.contains(&Some(false)) => Some(false),
            Some(least) => *least,
        }
    };
    match (a, b) {
        (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b)) => {
            if a.len() != b.len() {
                return Some(false);
            }
            all(a.iter().zip(b).map(|(a, b)| same(a, b)).collect())
        }
        (Value::Dict(a), Value::Dict(b)) => {
            if a.len() != b.len() || !a.keys().eq(b.keys()) {
                return Some(false);
            }
            all(a
                .values()
                .zip(b.values())
                .map(|(a, b)| same(a, b))
                .collect())
        }
        _ => Some(a == b),
    }
}

fn compared(a: &Known, op: &str, b: &Known) -> Known {
    if *a == Known::Raises || *b == Known::Raises {
        return Known::Raises;
    }
    let within = || match (a, b) {
        (_, Known::Is(Value::List(all) | Value::Tuple(all))) => {
            let each: Vec<Option<bool>> = all.iter().map(|v| same(a, v)).collect();
            if each.contains(&Some(true)) {
                return Some(true);
            }
            (!each.contains(&None)).then_some(false)
        }
        (Known::Is(a), Known::Is(Value::Dict(all))) if closed(a) => Some(all.contains_key(a)),
        (Known::Is(a), Known::Is(Value::Set(all))) if closed(a) => Some(all.contains(a)),
        (Known::Is(Value::Str(a)), Known::Is(Value::Str(b))) => Some(b.contains(a.as_str())),
        _ => None,
    };
    let order = || match (a, b) {
        (Known::Is(Value::Int(a)), Known::Is(Value::Int(b))) => Some(a.cmp(b)),
        _ => None,
    };
    let one = matches!(
        (a, b),
        (Known::Is(Value::None), _) | (_, Known::Is(Value::None))
    );
    known(match op {
        "==" => same(a, b),
        "is" if one => same(a, b),
        "!=" | "<>" => same(a, b).map(|s| !s),
        "is not" if one => same(a, b).map(|s| !s),
        "in" => within(),
        "not in" => within().map(|w| !w),
        "<" => order().map(|o| o.is_lt()),
        "<=" => order().map(|o| o.is_le()),
        ">" => order().map(|o| o.is_gt()),
        ">=" => order().map(|o| o.is_ge()),
        _ => None,
    })
}
