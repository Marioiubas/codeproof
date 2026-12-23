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
    known: RefCell<BTreeMap<(usize, String), bool>>,
}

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
    pub(crate) fn values(&self, n: Node<'t>, live: &dyn Fn(Node<'t>) -> bool) -> Vec<Node<'t>> {
        if !matches!(n.kind(), "argument_list" | "literal_element") {
            return Vec::new();
        }
        let named = |v: &Node<'_>| {
            v.kind() == "identifier"
                // A method value: `s.testA`.
                || (v.kind() == "selector_expression"
                    && v.child_by_field_name("operand")
                        .is_some_and(|o| o.kind() == "identifier"))
        };
        let mut w = n.walk();
        let found: Vec<Node<'t>> = n.named_children(&mut w).filter(named).collect();
        let runs = !found.is_empty()
            && match n.kind() {
                "literal_element" => self.runs(n, live),
                _ => {
                    let call = self.uses(live).links.parent(n);
                    !call.is_some_and(|c| self.only_prints(c))
                }
            };
        if runs { found } else { Vec::new() }
    }

    /// Whether `n` is a function literal in a table that nothing runs.
    pub(crate) fn never_runs(&self, n: Node<'t>, live: &dyn Fn(Node<'t>) -> bool) -> bool {
        n.kind() == "func_literal"
            && self
                .uses(live)
                .links
                .parent(n)
                .is_some_and(|e| e.kind() == "literal_element" && !self.runs(e, live))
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
    fn runs(&self, element: Node<'t>, live: &dyn Fn(Node<'t>) -> bool) -> bool {
        let uses = self.uses(live);
        let up = |n: Node<'t>| uses.links.parent(n);
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        // The row, then the table it is in.
        let mut row = up(element);
        let mut key = None;
        if let Some(keyed) = row.filter(|r| r.kind() == "keyed_element") {
            if keyed.child_by_field_name("key").map(|k| k.id()) == Some(element.id()) {
                return false;
            }
            key = keyed
                .child_by_field_name("key")
                .and_then(|k| k.named_child(0))
                .filter(|k| k.kind() == "identifier");
            row = up(keyed);
        }
        let Some(row) = row else { return true };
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
            return true;
        };
        let ty = table.child_by_field_name("type");
        if !ty.is_some_and(|t| {
            matches!(
                t.kind(),
                "slice_type" | "map_type" | "array_type" | "implicit_length_array_type"
            )
        }) {
            // A mock's or an option's function: whoever has it may call it.
            return true;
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
    ) -> bool {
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
                        (None, _) => true,
                        (Some(c), Some(f)) => c == f || !field.all.contains(c),
                        (Some(_), None) => true,
                    };
                }
                "argument_list" => {
                    let Some(call) = uses.links.parent(p) else {
                        return true;
                    };
                    if self.only_prints(call) {
                        return false;
                    }
                    return match (chosen, field.name) {
                        (None, _) => true,
                        (Some(c), Some(f)) => c == f,
                        // `t.Run(c.name, …)`: the name of the case.
                        (Some(_), None) => {
                            !(field.unnamed && is(p.named_child(0), e) && self.is_t_run(call))
                        }
                    };
                }
                "range_clause" => {
                    if !is(p.child_by_field_name("right"), e) {
                        return false;
                    }
                    // `for i := range cases` leaves it to `cases[i]`.
                    let row = p.child_by_field_name("left").and_then(|l| l.named_child(1));
                    return row.is_some_and(|v| self.name_runs(v, chosen, field, uses, seen));
                }
                "expression_list" => {
                    let Some(at) = uses.links.parent(p) else {
                        return true;
                    };
                    let names = match at.kind() {
                        "short_var_declaration" | "assignment_statement" => {
                            at.child_by_field_name("left")
                        }
                        "var_spec" => Some(at),
                        "range_clause" => return false,
                        _ => return true,
                    };
                    if is(names, p) {
                        return false;
                    }
                    let i = (0..p.named_child_count()).find(|i| is(p.named_child(*i as _), e));
                    let name = names.zip(i).and_then(|(l, i)| l.named_child(i as _));
                    return name.is_none_or(|v| {
                        v.kind() != "identifier" || self.name_runs(v, chosen, field, uses, seen)
                    });
                }
                // `c.fn == nil`, and the variable's own declaration.
                "binary_expression" | "var_spec" | "parameter_declaration" => return false,
                _ => break,
            }
            e = p;
        }
        // `if c.wantErr {`: another field.
        match (chosen, field.name) {
            (Some(c), Some(f)) => c == f || !field.all.contains(c),
            _ => true,
        }
    }

    /// Whether some use of the variable `v` runs what it holds.
    fn name_runs(
        &self,
        v: Node<'t>,
        chosen: Option<&'s str>,
        field: &Field<'s>,
        uses: &Uses<'t, 's>,
        seen: &mut BTreeSet<&'s str>,
    ) -> bool {
        // `check := c.name`.
        if let (Some(c), Some(f)) = (chosen, field.name)
            && c != f
        {
            return false;
        }
        let name = node_text(v, self.source);
        if name == "_" || !seen.insert(name) {
            return false;
        }
        uses.of
            .get(name)
            .into_iter()
            .flatten()
            .filter(|u| u.id() != v.id())
            .any(|u| self.is_run(*u, chosen, field, uses, seen))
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
