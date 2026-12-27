//! Which locals of a test something else than the test can have changed.
//!
//! The rule for CP009, for Go, JavaScript and TypeScript: a local with parts
//! (a pointer, a struct, a list) is no constant of the test any more once its
//! bare name is an argument, an element of a literal, a right-hand side, what
//! a closure returns, or what a method is called on. That it is handed over
//! after the assertion does not count, unless both are in one loop or
//! closure. A number or a string that is handed on stays what it was, and:
//!
//! - assertions, printing and a short list of functions only look;
//! - in Go a struct is copied: `o.Total` of `o := Order{Total: 100}` stays,
//!   if what the test put there has no parts, and so does the length of a
//!   slice;
//! - a stand-in of the test file whose method calls nothing, called by the
//!   test itself, is the test's own.
//!
//! What a loop or a branch writes depends on what decides how often it runs:
//! see `join_writes` and `is_own` in the languages' modules.

use super::ts::{MUTATORS, contains_any_call, is_pure_builtin_call, is_pure_namespace_builtin};
use super::*;

/// Go's own packages whose functions give back what they are given.
const PURE: &[&str] = &[
    "fmt", "strings", "strconv", "math", "bytes", "errors", "sort", "slices", "maps",
];

/// Functions of others that only look at what they are given.
const LOOKS: &[&str] = &[
    "reflect.DeepEqual",
    "cmp.Diff",
    "cmp.Equal",
    "json.Marshal",
    "json.MarshalIndent",
];

/// Go's builtins, conversions to its own types included.
pub(super) const BUILTINS: &[&str] = &[
    "len", "cap", "make", "new", "append", "copy", "delete", "min", "max", "clear", "int", "int64",
    "int32", "uint", "uint64", "float64", "string", "bool", "byte", "rune", "close", "panic",
    "print", "println",
];

/// Go's types without parts, and what gives a value of one.
const SCALARS: &[&str] = &[
    "len", "cap", "min", "max", "int", "int8", "int16", "int32", "int64", "uint", "uint8",
    "uint16", "uint32", "uint64", "uintptr", "float32", "float64", "string", "bool", "byte",
    "rune",
];

/// Nodes that a statement may have to be looked through once more.
const MOST_NODES: usize = 200;

/// What a Go file says of the names its tests use.
pub(crate) struct GoFile {
    /// Packages of the project that are named like one of Go's own
    /// (`errors` in `errors_test`, or imported from the project).
    named_alike: BTreeSet<String>,
    /// (type, method) declared in the file whose body calls nothing.
    plain: BTreeSet<(String, String)>,
    /// The structs of the file, with the names of their fields.
    structs: BTreeMap<String, BTreeSet<String>>,
}

impl GoFile {
    pub(crate) fn new(root: Node<'_>, source: &str) -> Self {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut out = GoFile {
            named_alike: BTreeSet::new(),
            plain: BTreeSet::new(),
            structs: BTreeMap::new(),
        };
        crate::walk::preorder(root, |n, depth| {
            let name = n.child_by_field_name("name");
            match n.kind() {
                "package_identifier" if depth == 2 => {
                    let name = text(n);
                    let name = name.strip_suffix("_test").unwrap_or(name);
                    out.named_alike.insert(name.to_string());
                }
                "import_spec" => {
                    let path = n.child_by_field_name("path").map_or("", text);
                    let path = path.trim_matches(['"', '`']);
                    let last = path.rsplit('/').next().unwrap_or(path);
                    let name = name.map_or(last, text);
                    if name != path {
                        out.named_alike.insert(name.to_string());
                    }
                }
                "type_spec" => {
                    let of = n.child_by_field_name("type");
                    if let Some((of, name)) = of.filter(|t| t.kind() == "struct_type").zip(name) {
                        let mut fields = BTreeSet::new();
                        crate::walk::preorder(of, |n, _| {
                            if n.kind() == "field_identifier" {
                                fields.insert(text(n).to_string());
                            }
                            Visit::Descend
                        });
                        out.structs.insert(text(name).to_string(), fields);
                    }
                }
                "method_declaration" => {
                    let of = n
                        .child_by_field_name("receiver")
                        .and_then(|r| find_first_kind(r, "type_identifier"));
                    let body = n.child_by_field_name("body");
                    if let (Some(of), Some(name)) = (of, name)
                        && body.is_some_and(|b| calls_nothing(b, source))
                    {
                        let plain = (text(of).to_string(), text(name).to_string());
                        out.plain.insert(plain);
                    }
                    return Visit::Skip;
                }
                "function_declaration" => return Visit::Skip,
                _ => {}
            }
            Visit::Descend
        });
        out
    }

    /// Whether `callee` is a function of one of Go's own packages that gives
    /// back what it is given.
    pub(super) fn is_pure(&self, callee: &str) -> bool {
        callee
            .split_once('.')
            .is_some_and(|(pkg, _)| PURE.contains(&pkg) && !self.named_alike.contains(pkg))
    }

    /// Whether a statement calls nothing of the project and names nothing
    /// but what is declared in it, or is the test's own as `own` says: it is
    /// decided by the test alone. A long one is not read.
    pub(super) fn decides_itself(
        &self,
        stmt: Node<'_>,
        source: &str,
        own: impl Fn(&str) -> bool,
    ) -> bool {
        let (mut is, mut left) = (true, MOST_NODES);
        let mut declared = BTreeSet::new();
        crate::walk::preorder(stmt, |n, _| {
            left = left.saturating_sub(1);
            let text = node_text(n, source).trim();
            match n.kind() {
                "short_var_declaration" | "range_clause" => {
                    let names = n.child_by_field_name("left").map(items);
                    let names = names.unwrap_or_default().into_iter();
                    declared.extend(names.map(|n| node_text(n, source).trim()));
                }
                "call_expression" => {
                    let callee = n.child_by_field_name("function");
                    let callee = callee.map_or("", |f| node_text(f, source).trim());
                    is = BUILTINS.contains(&callee) || self.is_pure(callee);
                }
                "identifier" => {
                    is = declared.contains(text)
                        || BUILTINS.contains(&text)
                        || PURE.contains(&text)
                        || text == "_"
                        || own(text);
                }
                "func_literal" | "goto_statement" | "go_statement" | "select_statement" => {
                    is = false;
                }
                _ => {}
            }
            is &= left > 0;
            if is { Visit::Descend } else { Visit::Stop }
        });
        is
    }
}

/// Nothing but builtins and locks: `f.sent = append(f.sent, to)`.
fn calls_nothing(body: Node<'_>, source: &str) -> bool {
    let mut nothing = true;
    crate::walk::preorder(body, |n, _| {
        if n.kind() == "call_expression" {
            let callee = n.child_by_field_name("function");
            let callee = callee.map_or("", |f| node_text(f, source).trim());
            let last = callee.rsplit('.').next().unwrap_or(callee);
            nothing = BUILTINS.contains(&callee)
                || (callee.contains('.')
                    && matches!(last, "Lock" | "Unlock" | "RLock" | "RUnlock"));
        }
        if nothing { Visit::Descend } else { Visit::Stop }
    });
    nothing
}

/// What a local of a Go test is, as it was made.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Is {
    /// A number, a string, a boolean.
    Scalar,
    Slice,
    /// `T{…}`, which is copied when it is passed.
    Value,
    /// A pointer, a map, or not known.
    #[default]
    Other,
}

#[derive(Clone, Default)]
struct Made<'a> {
    is: Is,
    of: Option<Node<'a>>,
    /// Nothing in it has parts.
    flat: bool,
    /// It is a struct for certain, whose fields are named.
    keyed: bool,
    /// Its fields that are known, and whether they have parts.
    fields: BTreeMap<&'a str, bool>,
}

/// From where on a local may have been changed: the first place where it is
/// handed over, or the start of the outermost loop or closure around that.
#[derive(Clone)]
struct Handed<'a> {
    /// Copied or pointed to.
    given: usize,
    /// As a whole, whatever it is: a method was called on it.
    changed: usize,
    /// `f(o.Total)`, or a method of it: all but what is read of that name.
    field: Option<(&'a str, usize)>,
}

/// How a local is read.
#[derive(Clone, Copy)]
pub(super) enum Read<'s> {
    Whole,
    Length,
    Field(&'s str),
    Item,
}

/// What may have changed the locals of one Go test.
#[derive(Default)]
pub(super) struct GoChanged<'a> {
    /// Locals whose address is taken (`flags.IntVar(&v, ...)`) or that a
    /// closure writes.
    pub(super) escaped: BTreeSet<&'a str>,
    /// All names that the test declares.
    pub(super) declared: BTreeSet<&'a str>,
    /// (position, local) of each write outside closures, in order.
    writes: Vec<(usize, &'a str)>,
    /// Where a loop is left before its end.
    leaves: Vec<usize>,
    made: BTreeMap<&'a str, Made<'a>>,
    handed: BTreeMap<&'a str, Handed<'a>>,
}

impl<'a> GoChanged<'a> {
    pub(super) fn new(
        body: Node<'a>,
        source: &'a str,
        file: &'a GoFile,
        names: &crate::analyzer::decl::GoTestNames,
    ) -> Self {
        let mut walk = GoWalk {
            source,
            file,
            names,
            out: GoChanged::default(),
            at: At::default(),
        };
        // Iterative, never bounded: a write missed here would leave a local
        // looking constant (a CP009 false positive).
        crate::walk::preorder_with(body, At::default(), |n, at| {
            walk.at = *at;
            walk.node(n);
            Some(walk.at)
        });
        walk.out.writes.sort_unstable();
        walk.out.leaves.sort_unstable();
        walk.out
    }

    /// The locals written within `range`.
    pub(super) fn written(&self, range: std::ops::Range<usize>) -> &[(usize, &'a str)] {
        written(&self.writes, range)
    }

    /// Whether something within `range` leaves a loop before its end.
    pub(super) fn is_left_early(&self, range: std::ops::Range<usize>) -> bool {
        holds_one(&self.leaves, range)
    }

    /// Whether what is read of `name` at `at` may have been changed by
    /// something else than the test.
    pub(super) fn is_changed(&self, name: &str, at: usize, read: Read<'_>) -> bool {
        if self.escaped.contains(name) {
            return true;
        }
        let Some(handed) = self.handed.get(name) else {
            return false;
        };
        let of_field = |f: &str| matches!(read, Read::Field(r) if r == f);
        if handed.changed < at || handed.field.is_some_and(|(f, p)| p < at && !of_field(f)) {
            return true;
        }
        handed.given < at
            && !self.made.get(name).is_some_and(|m| match read {
                Read::Length => m.is == Is::Slice,
                Read::Field(f) => {
                    m.is == Is::Value && (m.flat || m.keyed && m.fields.get(f) != Some(&true))
                }
                Read::Whole => m.is == Is::Value && m.keyed && m.flat,
                Read::Item => false,
            })
    }

    /// Whether `n` is of a type of the project, whose `String()`, `Error()`
    /// or `Is()` runs when it is printed or compared.
    pub(super) fn is_of_project(&self, n: Node<'_>, source: &str) -> bool {
        let of = match n.kind() {
            "identifier" => self
                .made
                .get(node_text(n, source).trim())
                .and_then(|m| m.of),
            _ => made_type(n),
        };
        let mut is = false;
        if let Some(of) = of {
            crate::walk::preorder(of, |n, _| {
                let text = node_text(n, source);
                is |= n.kind() == "type_identifier"
                    && !SCALARS.contains(&text)
                    && !matches!(text, "error" | "any");
                if is { Visit::Stop } else { Visit::Descend }
            });
        }
        is
    }
}

/// Where the walk is.
#[derive(Clone, Copy, Default)]
struct At {
    in_closure: bool,
    /// The outermost loop or closure around it.
    from: Option<usize>,
    /// Among what an assertion, or something else that only looks, is given.
    looks: bool,
}

struct GoWalk<'a, 'n> {
    source: &'a str,
    file: &'a GoFile,
    names: &'n crate::analyzer::decl::GoTestNames,
    out: GoChanged<'a>,
    at: At,
}

impl<'a> GoWalk<'a, '_> {
    fn text(&self, n: Node<'_>) -> &'a str {
        self.source.get(n.byte_range()).unwrap_or_default().trim()
    }

    /// The local a place belongs to: `m` of `m.sent[0]` and of `*m`.
    fn root(&self, n: Node<'_>) -> Option<&'a str> {
        go_root(n).map(|r| self.text(r))
    }

    fn made(&self, name: &str) -> Option<&Made<'a>> {
        self.out.made.get(name)
    }

    fn handed(&mut self, name: &'a str, by: impl FnOnce(&mut Handed<'a>, usize), at: usize) {
        if self.made(name).is_some_and(|m| m.is == Is::Scalar) {
            return;
        }
        let nowhere = Handed {
            given: usize::MAX,
            changed: usize::MAX,
            field: None,
        };
        let handed = self.out.handed.entry(name).or_insert(nowhere);
        by(handed, self.at.from.unwrap_or(at));
    }

    fn change(&mut self, name: Option<&'a str>, at: usize) {
        if let Some(name) = name {
            self.handed(name, |h, at| h.changed = h.changed.min(at), at);
        }
    }

    /// `n` is given to something: an argument, an element, a value.
    fn hand(&mut self, n: Node<'a>) {
        if self.at.looks {
            return;
        }
        let at = n.start_byte();
        let n = bare(n);
        match n.kind() {
            "identifier" => {
                let name = self.text(n);
                self.handed(name, |h, at| h.given = h.given.min(at), at);
            }
            "selector_expression"
            | "index_expression"
            | "slice_expression"
            | "type_assertion_expression" => {
                let of = n.child_by_field_name("operand");
                let Some(name) = of.filter(|o| o.kind() == "identifier") else {
                    self.change(self.root(n), at);
                    return;
                };
                let name = self.text(name);
                let field = n.child_by_field_name("field").map(|f| self.text(f));
                let made = self.made(name);
                match field {
                    // A copy of a number.
                    _ if made.is_some_and(|m| m.of_scalar(field)) => {}
                    Some(f) if !made.is_some_and(|m| m.fields.contains_key(f)) => {
                        self.handed(
                            name,
                            |h, at| match h.field {
                                Some((before, p)) if before != f => {
                                    h.changed = h.changed.min(at).min(p);
                                }
                                Some(_) => {}
                                None => h.field = Some((f, at)),
                            },
                            at,
                        );
                    }
                    _ => self.handed(name, |h, at| h.given = h.given.min(at), at),
                }
            }
            _ => {}
        }
    }

    fn node(&mut self, n: Node<'a>) {
        let field = |name: &str| n.child_by_field_name(name);
        match n.kind() {
            "for_statement" | "func_literal" => {
                self.at.from.get_or_insert(n.start_byte());
                self.at.in_closure |= n.kind() == "func_literal";
                self.at.looks &= n.kind() != "func_literal";
            }
            "unary_expression" if field("operator").is_some_and(|o| self.text(o) == "&") => {
                let of = field("operand").and_then(|o| self.root(o));
                self.out.escaped.extend(of);
            }
            "assignment_statement" | "inc_statement" | "dec_statement" => {
                let left = field("left").or_else(|| n.named_child(0));
                for place in left.map(items).unwrap_or_default() {
                    self.write(place);
                }
                self.assign(n);
            }
            // `done <- v`: who reads the channel gets it.
            "send_statement" => {
                field("channel").into_iter().for_each(|c| self.write(c));
                field("value").into_iter().for_each(|v| self.hand(v));
            }
            "short_var_declaration" => {
                self.declared(field("left"));
                self.assign(n);
            }
            "range_clause" => {
                self.declared(field("left"));
                // `for _, m := range all { pay.Save(m) }`
                if let Some(of) = field("right") {
                    let name = self.text(of);
                    if !self.made(name).is_some_and(|m| m.flat) {
                        self.hand(of);
                    }
                }
            }
            "parameter_declaration" => {
                let mut w = n.walk();
                let names = n.children_by_field_name("name", &mut w);
                let names: Vec<&str> = names.map(|n| self.text(n)).collect();
                self.out.declared.extend(names);
            }
            "var_spec" | "const_spec" => self.declare(n),
            "literal_value" => {
                let mut w = n.walk();
                let all: Vec<Node<'_>> = n.named_children(&mut w).collect();
                all.into_iter().for_each(|e| self.hand(element(e).1));
            }
            "return_statement" if self.at.in_closure => {
                let given = n.named_child(0).map(items).unwrap_or_default();
                given.into_iter().for_each(|v| self.hand(v));
            }
            "break_statement" | "return_statement" | "goto_statement" => {
                self.out.leaves.push(n.start_byte());
            }
            "call_expression" => self.call(n),
            _ => {}
        }
    }

    fn declared(&mut self, left: Option<Node<'_>>) {
        for name in left.map(items).unwrap_or_default() {
            self.out.declared.insert(self.text(name));
        }
    }

    fn write(&mut self, place: Node<'_>) {
        let Some(name) = self.root(place) else { return };
        if self.at.in_closure {
            self.out.escaped.insert(name);
        } else {
            self.out.writes.push((place.start_byte(), name));
        }
    }

    /// The names on the left of an assignment, and what they are given.
    fn assign(&mut self, n: Node<'a>) {
        let (Some(left), Some(right)) = (
            n.child_by_field_name("left"),
            n.child_by_field_name("right"),
        ) else {
            return;
        };
        let (left, right) = (items(left), items(right));
        for (i, place) in left.iter().enumerate() {
            // `a, b := f()` have one value.
            self.give(*place, right.get(i).or(right.first()).copied());
        }
    }

    fn declare(&mut self, spec: Node<'a>) {
        let values = spec.child_by_field_name("value").map(items);
        let of = spec.child_by_field_name("type");
        let mut w = spec.walk();
        let names: Vec<Node<'_>> = spec.children_by_field_name("name", &mut w).collect();
        for (i, name) in names.into_iter().enumerate() {
            self.out.declared.insert(self.text(name));
            match (&values, of) {
                (Some(v), _) => self.give(name, v.get(i).or(v.first()).copied()),
                (None, Some(of)) => self.is_made(self.text(name), self.zero(of)),
                _ => {}
            }
        }
    }

    /// What a type is without a value.
    fn zero(&self, of: Node<'a>) -> Made<'a> {
        let is = match of.kind() {
            "type_identifier" if SCALARS.contains(&self.text(of)) => Is::Scalar,
            "slice_type" => Is::Slice,
            "type_identifier" | "qualified_type" | "generic_type" | "struct_type" => Is::Value,
            _ => Is::Other,
        };
        let item = of.child_by_field_name("element");
        Made {
            is,
            of: Some(of),
            flat: is == Is::Value || item.is_some_and(|i| SCALARS.contains(&self.text(i))),
            ..Made::default()
        }
    }

    fn give(&mut self, place: Node<'a>, value: Option<Node<'a>>) {
        let (Some(name), Some(value)) = (self.root(place), value) else {
            return;
        };
        let value = bare(value);
        let made = self.value(value);
        let is_shared = value.kind() == "identifier" && made.is != Is::Value;
        // `f := m.Send` too.
        if made.is != Is::Scalar {
            self.hand(value);
        }
        if place.kind() == "identifier" {
            self.is_made(name, made);
            // Two names for one thing: who changes one changes the other.
            if is_shared {
                self.hand(place);
            }
        } else if made.is != Is::Scalar
            && let Some(m) = self.out.made.get_mut(name)
        {
            // `o.Items = items`
            m.flat = false;
            m.keyed = false;
        }
    }

    /// A name that is given different things is none of them.
    fn is_made(&mut self, name: &'a str, made: Made<'a>) {
        use std::collections::btree_map::Entry;
        match self.out.made.entry(name) {
            Entry::Vacant(e) => {
                e.insert(made);
            }
            Entry::Occupied(mut e) => {
                let before = e.get_mut();
                before.flat &= made.flat;
                before.keyed &= made.keyed;
                for (name, parts) in made.fields {
                    *before.fields.entry(name).or_default() |= parts;
                }
                before.of = before.of.or(made.of);
                if before.is != made.is {
                    before.is = Is::Other;
                }
            }
        }
    }

    fn value(&self, value: Node<'a>) -> Made<'a> {
        let made = |t: Option<Node<'a>>| t.map_or_else(Made::default, |t| self.zero(t));
        let of_name = |n: Node<'_>| self.made(self.text(n)).cloned().unwrap_or_default();
        if self.is_scalar(value) {
            return Made {
                is: Is::Scalar,
                flat: true,
                ..Made::default()
            };
        }
        match value.kind() {
            "identifier" => of_name(value),
            "composite_literal" => self.literal(value),
            "unary_expression" => match value.child_by_field_name("operand") {
                Some(of) if of.kind() == "composite_literal" => Made {
                    is: Is::Other,
                    ..self.literal(of)
                },
                _ => Made::default(),
            },
            "type_conversion_expression" => made(value.child_by_field_name("type")),
            "call_expression" => {
                let callee = value.child_by_field_name("function");
                let first = value.child_by_field_name("arguments");
                let first = first.and_then(|a| a.named_child(0));
                match callee.map_or("", |f| self.text(f)) {
                    "make" => made(first),
                    "new" => Made {
                        of: first,
                        ..Made::default()
                    },
                    "append" => Made {
                        is: Is::Slice,
                        flat: false,
                        ..first.map_or_else(Made::default, of_name)
                    },
                    _ => Made::default(),
                }
            }
            _ => Made::default(),
        }
    }

    /// Whether a value is a number, a string or a boolean.
    fn is_scalar(&self, value: Node<'_>) -> bool {
        let field = |name: &str| value.child_by_field_name(name);
        match value.kind() {
            "identifier" => self
                .made(self.text(value))
                .is_some_and(|m| m.is == Is::Scalar),
            "selector_expression" | "index_expression" => {
                let of = field("operand").and_then(|o| self.made(self.text(o)));
                let name = field("field").map(|f| self.text(f));
                of.is_some_and(|m| m.of_scalar(name))
            }
            "unary_expression" => {
                let sign = field("operator").map_or("", |o| self.text(o));
                matches!(sign, "-" | "+" | "!" | "^")
            }
            "call_expression" => {
                let callee = field("function").map_or("", |f| self.text(f));
                let (package, name) = callee.split_once('.').unwrap_or(("", callee));
                let is_list = |p: &&str| name.starts_with(*p);
                SCALARS.contains(&callee)
                    || self.file.is_pure(callee)
                        && matches!(package, "fmt" | "strings" | "strconv" | "math")
                        && !["Split", "Fields", "New"].iter().any(is_list)
            }
            "composite_literal" | "func_literal" => false,
            kind => {
                kind.ends_with("_literal")
                    || matches!(kind, "true" | "false" | "nil" | "binary_expression")
            }
        }
    }

    fn literal(&self, literal: Node<'a>) -> Made<'a> {
        let Some(of) = literal.child_by_field_name("type") else {
            return Made::default();
        };
        let is = match of.kind() {
            "slice_type" => Is::Slice,
            "type_identifier" | "qualified_type" | "generic_type" | "struct_type" => Is::Value,
            _ => Is::Other,
        };
        let mut made = Made {
            is,
            of: Some(of),
            flat: true,
            keyed: is == Is::Value,
            fields: BTreeMap::new(),
        };
        let points = of
            .child_by_field_name("element")
            .is_some_and(|e| e.kind() == "pointer_type");
        let Some(body) = literal.child_by_field_name("body") else {
            return made;
        };
        let mut w = body.walk();
        for e in body
            .named_children(&mut w)
            .filter(|e| e.kind() != "comment")
        {
            let (key, value) = element(e);
            let is_flat = match value.kind() {
                // `[]Point{{1, 2}}`
                "literal_value" => {
                    let mut w = value.walk();
                    !points
                        && value
                            .named_children(&mut w)
                            .all(|e| self.is_scalar(element(e).1))
                }
                _ => self.is_scalar(value),
            };
            made.flat &= is_flat;
            match key.filter(|k| k.kind() == "identifier") {
                Some(key) => drop(made.fields.insert(self.text(key), !is_flat)),
                None => made.keyed = false,
            }
        }
        // What is not named is empty.
        if let Some(fields) = self.file.structs.get(self.text(of)) {
            made.keyed |= made.flat;
            for name in fields.iter().filter(|_| made.keyed) {
                made.fields.entry(name).or_default();
            }
        }
        made
    }

    fn call(&mut self, call: Node<'a>) {
        let looks = std::mem::take(&mut self.at.looks);
        let (Some(func), Some(args)) = (
            call.child_by_field_name("function"),
            call.child_by_field_name("arguments"),
        ) else {
            return;
        };
        let callee = self.text(func);
        let mut w = args.walk();
        let given: Vec<Node<'_>> = args.named_children(&mut w).collect();
        let first = given.first().copied();
        let is_t = |t: &str| self.names.is_t(t);
        match callee {
            // What is copied into it is not followed.
            "copy" => self.change(first.and_then(|a| self.root(a)), call.start_byte()),
            // Another goroutine says when: `close(done)`.
            "append" => given.iter().skip(1).for_each(|a| self.hand(*a)),
            "delete" | "clear" | "close" => first.into_iter().for_each(|a| self.write(a)),
            _ if BUILTINS.contains(&callee) => self.at.looks = looks,
            _ if self.file.is_pure(callee) => {
                self.at.looks = true;
                // `slices.SortFunc(got, pay.Compare)` calls what it is given.
                let name = callee.rsplit('.').next().unwrap_or_default();
                let sorts = name.ends_with("Func") || name.starts_with("Slice");
                let is_own = |f: &Node<'_>| f.kind() == "func_literal" && !contains_go_call(*f);
                if matches!(name, "Sort" | "Stable") || sorts && !given.iter().skip(1).all(is_own) {
                    self.change(first.and_then(|a| self.root(a)), call.start_byte());
                }
            }
            _ if self.names.is_assert_call(callee)
                || LOOKS.contains(&callee)
                || callee.starts_with("log.")
                || callee.split_once('.').is_some_and(|(t, _)| is_t(t)) =>
            {
                self.at.looks = true;
            }
            _ => {
                given.iter().for_each(|a| self.hand(*a));
                if func.kind() == "selector_expression" {
                    self.asked(call, func, &given);
                } else {
                    self.hand(func);
                }
            }
        }
    }

    /// A method is called on something.
    fn asked(&mut self, call: Node<'_>, func: Node<'a>, given: &[Node<'_>]) {
        let Some(of) = func.child_by_field_name("operand") else {
            return;
        };
        let name = self.root(of);
        let method = func.child_by_field_name("field").map(|f| self.text(f));
        let made = name.and_then(|n| self.made(n)).and_then(|m| m.of);
        let own = made.zip(method).is_some_and(|(t, m)| {
            let own = (self.text(t).to_string(), m.to_string());
            of.kind() == "identifier" && self.file.plain.contains(&own)
        });
        let is_literal = |a: &Node<'_>| {
            a.kind().ends_with("_literal")
                && !matches!(a.kind(), "composite_literal" | "func_literal")
                || matches!(a.kind(), "true" | "false" | "nil")
        };
        if own && given.iter().all(is_literal) {
            self.write(of);
        } else {
            self.change(name, call.start_byte());
        }
    }
}

impl Made<'_> {
    /// Whether what is read of it by that name, or at an index, is known to
    /// have no parts.
    fn of_scalar(&self, field: Option<&str>) -> bool {
        match field {
            Some(f) => self.fields.get(f) == Some(&false),
            None => self.flat,
        }
    }
}

/// `m` of `(m)`, `m...` and `m[1:]`.
fn bare(n: Node<'_>) -> Node<'_> {
    let mut cur = n;
    while matches!(
        cur.kind(),
        "parenthesized_expression" | "variadic_argument" | "literal_element" | "slice_expression"
    ) {
        let Some(within) = cur.named_child(0) else {
            break;
        };
        cur = within;
    }
    cur
}

/// The key and the value of an element of a literal.
fn element(e: Node<'_>) -> (Option<Node<'_>>, Node<'_>) {
    match e.kind() {
        "keyed_element" => {
            let key = e.child_by_field_name("key").or_else(|| e.named_child(0));
            let value = e.child_by_field_name("value").or_else(|| e.named_child(1));
            (key.map(within), within(value.unwrap_or(e)))
        }
        _ => (None, within(e)),
    }
}

fn within(n: Node<'_>) -> Node<'_> {
    match n.kind() {
        "literal_element" => n.named_child(0).unwrap_or(n),
        _ => n,
    }
}

fn contains_go_call(n: Node<'_>) -> bool {
    find_first_kind(n, "call_expression").is_some()
}

/// The items of an expression list, or the one there is.
fn items(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    match n.kind() {
        "expression_list" => n.named_children(&mut w).collect(),
        _ => vec![n],
    }
}

/// The type a value is made of: `&fakeMailer{}`, `new(fakeMailer)`.
fn made_type(value: Node<'_>) -> Option<Node<'_>> {
    let value = match value.kind() {
        "unary_expression" => value.child_by_field_name("operand")?,
        _ => value,
    };
    match value.kind() {
        "composite_literal" => value.child_by_field_name("type"),
        _ => None,
    }
}

/// The name a place starts with: `m` of `m.sent[0]`, `*m` and `(m)`.
pub(super) fn go_root(n: Node<'_>) -> Option<Node<'_>> {
    let mut cur = n;
    while matches!(
        cur.kind(),
        "selector_expression"
            | "index_expression"
            | "slice_expression"
            | "type_assertion_expression"
            | "parenthesized_expression"
            | "unary_expression"
    ) {
        cur = cur
            .child_by_field_name("operand")
            .or_else(|| cur.named_child(0))?;
    }
    (cur.kind() == "identifier").then_some(cur)
}

/// JavaScript's methods that read a list, a map or a string and change
/// neither it nor, if there are only numbers and strings in it, what they
/// give a function.
const JS_READS: &[&str] = &[
    "at",
    "concat",
    "entries",
    "every",
    "filter",
    "find",
    "findIndex",
    "flat",
    "flatMap",
    "forEach",
    "get",
    "has",
    "includes",
    "indexOf",
    "join",
    "keys",
    "map",
    "reduce",
    "slice",
    "some",
    "toString",
    "values",
];

/// What may have changed the locals of one JavaScript or TypeScript test,
/// beside what its callbacks write.
#[derive(Default)]
pub(super) struct JsChanged<'a> {
    /// Lists and objects that are handed over, and from where on.
    handed: BTreeMap<&'a str, usize>,
    writes: Vec<(usize, &'a str)>,
    leaves: Vec<usize>,
}

impl<'a> JsChanged<'a> {
    /// `checks` says whether a call is an assertion.
    pub(super) fn new(body: Node<'a>, source: &'a str, checks: &dyn Fn(Node<'_>) -> bool) -> Self {
        let mut walk = JsWalk {
            source,
            checks,
            out: JsChanged::default(),
            scalars: BTreeSet::new(),
            flat: BTreeSet::new(),
            at: At::default(),
        };
        // Iterative, never bounded, as for Go.
        crate::walk::preorder_with(body, At::default(), |n, at| {
            walk.at = *at;
            walk.node(n);
            Some(walk.at)
        });
        walk.out.writes.sort_unstable();
        walk.out.leaves.sort_unstable();
        walk.out
    }

    /// Whether something within `range` ends a loop, or a round of it.
    pub(super) fn is_left_early(&self, range: std::ops::Range<usize>) -> bool {
        holds_one(&self.leaves, range)
    }

    /// The locals written within `range`, outside callbacks.
    pub(super) fn written(&self, range: std::ops::Range<usize>) -> &[(usize, &'a str)] {
        written(&self.writes, range)
    }

    /// Whether something else than the test may have changed `name` at `at`.
    pub(super) fn is_changed(&self, name: &str, at: usize) -> bool {
        self.handed.get(name).is_some_and(|from| *from < at)
    }
}

/// The same as [`GoFile::decides_itself`] for JavaScript and Rust, without
/// any call.
pub(super) fn decides_itself(stmt: Node<'_>, source: &str, own: impl Fn(&str) -> bool) -> bool {
    let (mut is, mut left) = (true, MOST_NODES);
    let mut declared = BTreeSet::new();
    crate::walk::preorder(stmt, |n, _| {
        left = left.saturating_sub(1);
        match n.kind() {
            "variable_declarator" | "for_in_statement" | "let_declaration" | "for_expression" => {
                let name = n.child_by_field_name("name");
                let name = name.or_else(|| n.child_by_field_name("left"));
                let name = name.or_else(|| n.child_by_field_name("pattern"));
                declared.extend(name.map(|n| node_text(n, source).trim()));
            }
            "identifier" => {
                let name = node_text(n, source).trim();
                is = declared.contains(name) || own(name);
            }
            "call_expression" | "new_expression" | "await_expression" | "yield_expression"
            | "macro_invocation" | "closure_expression" | "async_block" => {
                is = false;
            }
            _ => is &= !is_js_function(n),
        }
        is &= left > 0;
        if is { Visit::Descend } else { Visit::Stop }
    });
    is
}

fn is_js_function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "function_declaration" | "method_definition"
    )
}

/// `n` without brackets, types and `...`.
fn js_bare(n: Node<'_>) -> Node<'_> {
    let mut cur = n;
    while matches!(
        cur.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "await_expression"
            | "spread_element"
    ) {
        let Some(within) = cur.named_child(0) else {
            break;
        };
        cur = within;
    }
    cur
}

struct JsWalk<'a, 'c> {
    source: &'a str,
    checks: &'c dyn Fn(Node<'_>) -> bool,
    out: JsChanged<'a>,
    /// Locals that only ever are a number, a string or a boolean.
    scalars: BTreeSet<&'a str>,
    /// Lists and objects with nothing else in them.
    flat: BTreeSet<&'a str>,
    at: At,
}

impl<'a> JsWalk<'a, '_> {
    fn text(&self, n: Node<'_>) -> &'a str {
        self.source.get(n.byte_range()).unwrap_or_default().trim()
    }

    fn root(&self, n: Node<'_>) -> Option<&'a str> {
        let mut cur = js_bare(n);
        while matches!(cur.kind(), "member_expression" | "subscript_expression") {
            cur = js_bare(cur.child_by_field_name("object")?);
        }
        matches!(cur.kind(), "identifier" | "shorthand_property_identifier").then(|| self.text(cur))
    }

    fn change(&mut self, name: Option<&'a str>, at: usize) {
        let at = self.at.from.unwrap_or(at);
        if let Some(name) = name.filter(|n| !self.scalars.contains(n)) {
            let from = self.out.handed.entry(name).or_insert(at);
            *from = at.min(*from);
        }
    }

    /// `n` is given to something: an argument, an element, a value.
    fn hand(&mut self, n: Node<'_>) {
        let (at, is_copy) = (n.start_byte(), n.kind() == "spread_element");
        let n = js_bare(n);
        let name = self.root(n);
        let is_part = matches!(n.kind(), "member_expression" | "subscript_expression");
        let is_flat = name.is_some_and(|n| self.flat.contains(n));
        if !self.at.looks && !((is_copy || is_part) && is_flat) {
            self.change(name, at);
        }
        // `{ send: sent.push.bind(sent) }`
        if n.kind() == "call_expression"
            && let Some(to) = self.bound(n)
        {
            self.change(self.root(to), at);
        }
    }

    /// What `f.bind(on)` gives `f`.
    fn bound<'t>(&self, n: Node<'t>) -> Option<Node<'t>> {
        let of = n.child_by_field_name("function")?;
        let is = self.text(of.child_by_field_name("property")?) == "bind";
        let args = n.child_by_field_name("arguments").filter(|_| is)?;
        args.named_child(0)
    }

    fn write(&mut self, place: Option<Node<'_>>) {
        if let Some((place, name)) = place.and_then(|p| Some((p, self.root(p)?)))
            && !self.at.in_closure
        {
            self.out.writes.push((place.start_byte(), name));
        }
    }

    fn is_scalar(&self, value: Node<'_>) -> bool {
        match js_bare(value).kind() {
            "number" | "string" | "template_string" | "true" | "false" | "null" | "undefined"
            | "unary_expression" | "binary_expression" => true,
            "identifier" => self.scalars.contains(self.text(js_bare(value))),
            "member_expression" | "subscript_expression" => {
                self.root(value).is_some_and(|n| self.flat.contains(n))
            }
            _ => false,
        }
    }

    fn give(&mut self, place: Node<'_>, value: Node<'_>) {
        let Some(name) = self.root(place) else { return };
        let is_first = place.kind() == "identifier" && !self.out.handed.contains_key(name);
        let value = js_bare(value);
        let mut w = value.walk();
        let is_flat = match value.kind() {
            "array" | "object" => value.named_children(&mut w).all(|e| match e.kind() {
                "pair" => e
                    .child_by_field_name("value")
                    .is_some_and(|v| self.is_scalar(v)),
                _ => self.is_scalar(e) && e.kind() != "spread_element",
            }),
            _ => false,
        };
        if self.is_scalar(value) {
            if is_first && !self.flat.contains(name) {
                self.scalars.insert(name);
            }
            return;
        }
        self.scalars.remove(name);
        match is_flat && is_first {
            true => self.flat.insert(name),
            false => self.flat.remove(name),
        };
        self.hand(value);
        // Two names for one thing.
        if value.kind() == "identifier" {
            self.hand(place);
        }
    }

    fn node(&mut self, n: Node<'_>) {
        let field = |name: &str| n.child_by_field_name(name);
        let is_loop = matches!(
            n.kind(),
            "for_statement" | "for_in_statement" | "while_statement" | "do_statement"
        );
        if is_loop || is_js_function(n) {
            self.at.from.get_or_insert(n.start_byte());
            self.at.in_closure |= !is_loop;
            self.at.looks &= is_loop;
        }
        match n.kind() {
            "variable_declarator" => {
                if let Some((name, value)) = field("name").zip(field("value")) {
                    self.give(name, value);
                }
            }
            "assignment_expression" => {
                self.write(field("left"));
                if let Some((left, right)) = field("left").zip(field("right")) {
                    self.give(left, right);
                }
            }
            "augmented_assignment_expression" => self.write(field("left")),
            "update_expression" => self.write(field("argument")),
            "for_in_statement" => {
                let of = field("right");
                let is_flat = of.is_some_and(|o| self.flat.contains(self.text(o)));
                of.filter(|_| !is_flat)
                    .into_iter()
                    .for_each(|o| self.hand(o));
            }
            "array" | "object" => {
                let mut w = n.walk();
                for e in n.named_children(&mut w) {
                    self.hand(e.child_by_field_name("value").unwrap_or(e));
                }
            }
            "return_statement" if self.at.in_closure => {
                n.named_child(0).into_iter().for_each(|v| self.hand(v));
            }
            "return_statement" | "break_statement" | "continue_statement" => {
                self.out.leaves.push(n.start_byte());
            }
            // `() => rates`
            "arrow_function" => field("body").into_iter().for_each(|b| self.hand(b)),
            "call_expression" | "new_expression" => self.call(n),
            _ => {}
        }
    }

    fn call(&mut self, call: Node<'_>) {
        self.at.looks = false;
        let func = call
            .child_by_field_name("function")
            .or_else(|| call.child_by_field_name("constructor"));
        let (Some(func), Some(args)) = (func, call.child_by_field_name("arguments")) else {
            return;
        };
        let callee = self.text(func);
        let of = func.child_by_field_name("object");
        let method = func.child_by_field_name("property");
        let method = method.map_or("", |m| self.text(m));
        let is_of_js = of
            .is_some_and(|o| is_pure_namespace_builtin(self.text(o)) || self.text(o) == "console");
        let is_changing = matches!(method, "assign" | "defineProperty" | "setPrototypeOf");
        if (self.checks)(call)
            || matches!(callee, "expect" | "structuredClone")
            || is_pure_builtin_call(callee)
            || is_of_js && !is_changing
        {
            self.at.looks = true;
            return;
        }
        if method == "bind" {
            return;
        }
        let mut w = args.walk();
        let given: Vec<Node<'_>> = args.named_children(&mut w).collect();
        // `["paid"].forEach(seen.push.bind(seen))`: see `mark_callback_captures`.
        let is_bound = |a: &&Node<'_>| a.kind() == "call_expression" && self.bound(**a).is_some();
        let given: Vec<Node<'_>> = given.iter().filter(|a| !is_bound(a)).copied().collect();
        given.iter().for_each(|a| self.hand(*a));
        let Some(name) = of.filter(|_| !is_of_js).and_then(|o| self.root(o)) else {
            return;
        };
        if MUTATORS.contains(&method) {
            self.write(of);
            return;
        }
        // `users.forEach(activate)`
        let calls = |a: &Node<'_>| {
            matches!(a.kind(), "identifier" | "member_expression")
                || is_js_function(*a) && contains_any_call(*a)
        };
        let reads = JS_READS.contains(&method);
        if !reads || !self.flat.contains(name) && given.iter().any(calls) {
            self.change(Some(name), call.start_byte());
        }
    }
}

fn written<'s, 'a>(
    all: &'s [(usize, &'a str)],
    range: std::ops::Range<usize>,
) -> &'s [(usize, &'a str)] {
    let from = all.partition_point(|(p, _)| *p < range.start);
    let to = all.partition_point(|(p, _)| *p < range.end);
    crate::walk::count(to - from);
    &all[from..to]
}

fn holds_one(all: &[usize], range: std::ops::Range<usize>) -> bool {
    let from = all.partition_point(|p| *p < range.start);
    all.get(from).is_some_and(|p| *p < range.end)
}
