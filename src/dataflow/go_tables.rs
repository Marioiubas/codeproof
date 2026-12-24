//! Go functions named in a table: whether the test runs them.
//!
//! `{"refund", testRefund}` runs nothing by itself. It earns what
//! `testRefund` asserts only when an element of the table is called or handed
//! on: `t.Run(c.name, c.fn)`, `c.fn(t)`, `runAll(t, cases)`.

use super::*;
use crate::walk::{Links, Visit, preorder};
use std::cell::{OnceCell, RefCell};

pub(crate) struct GoTables<'t, 's> {
    body: Node<'t>,
    source: &'s str,
    /// Read at the first table that holds a function.
    read: OnceCell<Uses<'t, 's>>,
    /// What was found for a table and one of its fields.
    known: RefCell<BTreeMap<(usize, String), Runs>>,
}

/// Whether what a table holds is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Runs {
    No,
    /// Something is given it that is not followed.
    Maybe,
    Yes,
}

impl From<bool> for Runs {
    /// Of what is not certain either way.
    fn from(may: bool) -> Self {
        if may { Runs::Maybe } else { Runs::No }
    }
}

/// Whether a function that is named runs, or the call that it is given to and
/// its place there.
pub(crate) type Given<'s> = Result<Runs, (&'s str, u8)>;

struct Uses<'t, 's> {
    links: Links<'t>,
    /// Where the body names each variable.
    of: BTreeMap<&'s str, Vec<Node<'t>>>,
}

/// The place of a function in a row: `fn` in `{name: "a", fn: testA}`.
struct Field<'s> {
    /// `None` when a row is the function itself, or its type is not known.
    name: Option<&'s str>,
    /// The fields the rows are known to have.
    all: BTreeSet<&'s str>,
    /// A row has several values, and which is the function is not known.
    unnamed: bool,
}

impl<'t, 's> GoTables<'t, 's> {
    pub(crate) fn new(body: Node<'t>, source: &'s str) -> Self {
        Self {
            body,
            source,
            read: OnceCell::new(),
            known: RefCell::default(),
        }
    }

    /// The functions that `n`, a call's arguments or an element of a table,
    /// names without calling them, and that may run: `testA` in
    /// `t.Run("a", testA)`. `live` says whether code can run at all.
    ///
    /// Each with whether it is seen to run, or with the call it is an argument
    /// of and its place there.
    pub(crate) fn values(
        &self,
        n: Node<'t>,
        live: &dyn Fn(Node<'t>) -> bool,
    ) -> Vec<(Node<'t>, Given<'s>)> {
        if !matches!(n.kind(), "argument_list" | "literal_element") {
            return Vec::new();
        }
        let mut w = n.walk();
        let given = n.named_children(&mut w).filter(|c| c.kind() != "comment");
        let found = given.enumerate().take(super::defs::ANY as usize);
        let found: Vec<(usize, Node<'t>)> = found
            .filter(|(_, v)| super::defs::is_go_value(*v))
            .collect();
        if found.is_empty() {
            return Vec::new();
        }
        if n.kind() == "literal_element" {
            let runs = self.runs(n, live);
            let found = found.into_iter().filter(|_| runs != Runs::No);
            return found.map(|(_, v)| (v, Ok(runs))).collect();
        }
        let call = self.uses(live).links.parent(n);
        if call.is_some_and(|c| self.only_prints(c)) {
            return Vec::new();
        }
        let to = call.map_or("", |c| self.callee(c));
        let found = found.into_iter();
        found.map(|(i, v)| (v, Err((to, i as u8)))).collect()
    }

    /// Whether `n` is a function literal in a table that nothing runs.
    pub(crate) fn never_runs(&self, n: Node<'t>, live: &dyn Fn(Node<'t>) -> bool) -> bool {
        n.kind() == "func_literal"
            && self
                .uses(live)
                .links
                .parent(n)
                .is_some_and(|e| e.kind() == "literal_element" && self.runs(e, live) == Runs::No)
    }

    fn uses(&self, live: &dyn Fn(Node<'t>) -> bool) -> &Uses<'t, 's> {
        self.read.get_or_init(|| {
            let mut of: BTreeMap<&'s str, Vec<Node<'t>>> = BTreeMap::new();
            preorder(self.body, |n, _| {
                if n.kind() == "identifier" && live(n) {
                    of.entry(node_text(n, self.source)).or_default().push(n);
                }
                Visit::Descend
            });
            Uses {
                links: Links::new(self.body),
                of,
            }
        })
    }

    /// Whether the test may run what `element` of a table holds.
    fn runs(&self, element: Node<'t>, live: &dyn Fn(Node<'t>) -> bool) -> Runs {
        let uses = self.uses(live);
        let up = |n: Node<'t>| uses.links.parent(n);
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        // The row, then the table it is in.
        let mut row = up(element);
        let mut key = None;
        if let Some(keyed) = row.filter(|r| r.kind() == "keyed_element") {
            if keyed.child_by_field_name("key").map(|k| k.id()) == Some(element.id()) {
                return Runs::No;
            }
            key = keyed
                .child_by_field_name("key")
                .and_then(|k| k.named_child(0))
                .filter(|k| k.kind() == "identifier");
            row = up(keyed);
        }
        let Some(row) = row else {
            return Runs::Maybe;
        };
        let (mut top, mut depth) = (row, 0);
        while let Some(p) = up(top) {
            match p.kind() {
                "literal_value" => depth += 1,
                "literal_element" | "keyed_element" | "composite_literal" => {}
                "unary_expression" | "parenthesized_expression" => {}
                _ => break,
            }
            top = p;
        }
        let Some(table) = first_literal(top) else {
            return Runs::Maybe;
        };
        let ty = table.child_by_field_name("type");
        if !ty.is_some_and(|t| {
            matches!(
                t.kind(),
                "slice_type" | "map_type" | "array_type" | "implicit_length_array_type"
            )
        }) {
            // A mock's or an option's function: whoever has it may call it.
            return Runs::Maybe;
        }
        // A table's own rows have no fields.
        let is_row = depth > 0;
        let order = ty.map_or(Vec::new(), |t| fields(t, self.source));
        let mut all: BTreeSet<&'s str> = order.iter().copied().collect();
        let mut w = row.walk();
        let elements: Vec<Node<'t>> = row.named_children(&mut w).collect();
        if is_row {
            all.extend(
                elements
                    .iter()
                    .filter_map(|e| e.child_by_field_name("key"))
                    .map(text),
            );
        }
        let at = || elements.iter().position(|e| e.id() == element.id());
        let name = is_row
            .then(|| match key {
                Some(k) => Some(text(k)),
                None => at().and_then(|i| order.get(i).copied()),
            })
            .flatten();
        let field = Field {
            name,
            all,
            unnamed: is_row && name.is_none(),
        };
        let known = (
            table.id(),
            name.map_or_else(|| format!("{is_row}"), str::to_string),
        );
        if let Some(&runs) = self.known.borrow().get(&known) {
            return runs;
        }
        let runs = self.is_run(top, None, &field, uses, &mut BTreeSet::new());
        self.known.borrow_mut().insert(known, runs);
        runs
    }

    /// Whether `n`, a table or what was taken from it, is called or handed
    /// on. What this does not follow may do so.
    fn is_run(
        &self,
        n: Node<'t>,
        chosen: Option<&'s str>,
        field: &Field<'s>,
        uses: &Uses<'t, 's>,
        seen: &mut BTreeSet<&'s str>,
    ) -> Runs {
        let is = |a: Option<Node<'_>>, b: Node<'_>| a.is_some_and(|a| a.id() == b.id());
        let (mut e, mut chosen) = (n, chosen);
        while let Some(p) = uses.links.parent(e) {
            match p.kind() {
                "index_expression" | "slice_expression"
                    if is(p.child_by_field_name("operand"), e) => {}
                "selector_expression" if is(p.child_by_field_name("operand"), e) => {
                    chosen = chosen.or(p
                        .child_by_field_name("field")
                        .map(|f| node_text(f, self.source)));
                }
                "parenthesized_expression" | "unary_expression" => {}
                "call_expression" => {
                    // `c.fn(t)`; `c.setup(t)` runs another field.
                    return match (chosen, field.name) {
                        (Some(c), Some(f)) if c != f => (!field.all.contains(c)).into(),
                        (Some(_), None) => Runs::Maybe,
                        // `cases[0](t)`, and not `run(cases)`.
                        _ if is(p.child_by_field_name("function"), e) => Runs::Yes,
                        _ => Runs::Maybe,
                    };
                }
                "argument_list" => {
                    let Some(call) = uses.links.parent(p) else {
                        return Runs::Maybe;
                    };
                    if self.only_prints(call) {
                        return Runs::No;
                    }
                    let runs = match self.is_t_run(call) && !is(p.named_child(0), e) {
                        true => Runs::Yes,
                        false => Runs::Maybe,
                    };
                    return match (chosen, field.name) {
                        (None, _) => runs,
                        (Some(c), Some(f)) if c == f => runs,
                        (Some(_), Some(_)) => Runs::No,
                        // `t.Run(c.name, …)`: the name of the case.
                        (Some(_), None) => {
                            (!(field.unnamed && is(p.named_child(0), e) && self.is_t_run(call)))
                                .into()
                        }
                    };
                }
                "range_clause" => {
                    if !is(p.child_by_field_name("right"), e) {
                        return Runs::No;
                    }
                    // `for i := range cases` leaves it to `cases[i]`.
                    let row = p.child_by_field_name("left").and_then(|l| l.named_child(1));
                    let run = |v| self.name_runs(v, chosen, field, uses, seen);
                    return row.map_or(Runs::No, run);
                }
                "expression_list" => {
                    let Some(at) = uses.links.parent(p) else {
                        return Runs::Maybe;
                    };
                    let names = match at.kind() {
                        "short_var_declaration" | "assignment_statement" => {
                            at.child_by_field_name("left")
                        }
                        "var_spec" => Some(at),
                        "range_clause" => return Runs::No,
                        _ => return Runs::Maybe,
                    };
                    if is(names, p) {
                        return Runs::No;
                    }
                    let i = (0..p.named_child_count()).find(|i| is(p.named_child(*i as _), e));
                    let name = names.zip(i).and_then(|(l, i)| l.named_child(i as _));
                    let name = name.filter(|v| v.kind() == "identifier");
                    let run = |v| self.name_runs(v, chosen, field, uses, seen);
                    return name.map_or(Runs::Maybe, run);
                }
                // `c.fn == nil`, and the variable's own declaration.
                "binary_expression" | "var_spec" | "parameter_declaration" => return Runs::No,
                _ => break,
            }
            e = p;
        }
        // `if c.wantErr {`: another field.
        let may = match (chosen, field.name) {
            (Some(c), Some(f)) => c == f || !field.all.contains(c),
            _ => true,
        };
        may.into()
    }

    /// Whether some use of the variable `v` runs what it holds.
    fn name_runs(
        &self,
        v: Node<'t>,
        chosen: Option<&'s str>,
        field: &Field<'s>,
        uses: &Uses<'t, 's>,
        seen: &mut BTreeSet<&'s str>,
    ) -> Runs {
        // `check := c.name`.
        if let (Some(c), Some(f)) = (chosen, field.name)
            && c != f
        {
            return Runs::No;
        }
        let name = node_text(v, self.source);
        if name == "_" || !seen.insert(name) {
            return Runs::No;
        }
        let mut most = Runs::No;
        for u in uses.of.get(name).into_iter().flatten() {
            if most == Runs::Yes {
                break;
            }
            if u.id() != v.id() {
                most = most.max(self.is_run(*u, chosen, field, uses, seen));
            }
        }
        most
    }

    fn callee(&self, call: Node<'_>) -> &'s str {
        call.child_by_field_name("function")
            .map_or("", |f| node_text(f, self.source).trim())
    }

    fn is_t_run(&self, call: Node<'_>) -> bool {
        self.callee(call).ends_with(".Run")
    }

    /// `println(testA)`, `t.Log(cases)`, `len(cases)`: nothing runs.
    fn only_prints(&self, call: Node<'_>) -> bool {
        let callee = self.callee(call);
        let (of, name) = callee.rsplit_once('.').unwrap_or(("", callee));
        match of {
            "" => matches!(name, "println" | "print" | "len" | "cap" | "clear"),
            "fmt" | "log" => name.contains("rint"),
            _ => matches!(name, "Log" | "Logf"),
        }
    }
}

/// The table under `&`, brackets or a declaration's list.
fn first_literal(mut n: Node<'_>) -> Option<Node<'_>> {
    while n.kind() != "composite_literal" {
        n = match n.kind() {
            "unary_expression" | "parenthesized_expression" => n.named_child(0)?,
            _ => return None,
        };
    }
    Some(n)
}

/// The fields of a table's rows, in order, when its type spells them out.
fn fields<'s>(table: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let row = ["element", "value"]
        .iter()
        .find_map(|f| table.child_by_field_name(f));
    let row = match row {
        Some(p) if p.kind() == "pointer_type" => p.named_child(0),
        r => r,
    };
    let Some(list) = row
        .filter(|r| r.kind() == "struct_type")
        .and_then(|r| r.named_child(0))
    else {
        return Vec::new();
    };
    let mut w = list.walk();
    let mut out = Vec::new();
    for f in list.named_children(&mut w) {
        let mut w = f.walk();
        out.extend(
            f.children_by_field_name("name", &mut w)
                .map(|n| node_text(n, source)),
        );
    }
    out
}
