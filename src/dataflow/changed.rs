//! Which locals of a test something else than the test can have changed.
//!
//! The rule for CP009, for Go, JavaScript and TypeScript: a local with parts
//! (a pointer, a struct, a list) is no constant of the test any more once it
//! is an argument, an element of a literal, a right-hand side, what a closure
//! returns, or what a method is called on. What the call does is not looked
//! at. That it is handed over after the assertion does not count, unless both
//! are in one loop or closure. A number or a string that is handed on stays
//! what it was, and:
//!
//! - assertions, printing and a short list of functions only look;
//! - in Go the length of a slice stays.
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
    pub(super) imports: BTreeSet<String>,
    /// What each function of the file calls, for its examples.
    pub(super) calls: BTreeMap<String, BTreeSet<String>>,
}

impl GoFile {
    pub(crate) fn new(root: Node<'_>, source: &str) -> Self {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut out = GoFile {
            named_alike: BTreeSet::new(),
            imports: BTreeSet::new(),
            calls: BTreeMap::new(),
        };
        let has_examples = source.contains("func Example");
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
                    out.imports.insert(name.to_string());
                }
                "function_declaration" | "method_declaration" => {
                    if let Some(name) = name.filter(|_| has_examples) {
                        let of = out.calls.entry(text(name).to_string()).or_default();
                        crate::walk::preorder(n, |c, _| {
                            let f = c.child_by_field_name("function");
                            of.extend(f.map(|f| text(f).to_string()));
                            Visit::Descend
                        });
                    }
                    return Visit::Skip;
                }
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

    /// See [`decides_itself`].
    pub(super) fn decides_itself(
        &self,
        stmt: Node<'_>,
        source: &str,
        own: impl Fn(&str) -> bool,
    ) -> bool {
        let is_go = |name: &str| BUILTINS.contains(&name) || self.is_pure(name);
        let own = |name: &str| is_go(name) || PURE.contains(&name) || name == "_" || own(name);
        decides(stmt, source, own, is_go)
    }
}

/// Whether a statement calls nothing and names nothing but what is declared
/// in it, or is the test's own as `own` says: it is decided by the test
/// alone. A long one is not read.
pub(super) fn decides_itself(stmt: Node<'_>, source: &str, own: impl Fn(&str) -> bool) -> bool {
    decides(stmt, source, own, |_| false)
}

/// `calls` are functions that may be called.
fn decides(
    stmt: Node<'_>,
    source: &str,
    own: impl Fn(&str) -> bool,
    calls: impl Fn(&str) -> bool,
) -> bool {
    let (mut is, mut left) = (true, MOST_NODES);
    let mut declared = BTreeSet::new();
    let text = |n: Node<'_>| source.get(n.byte_range()).unwrap_or_default().trim();
    crate::walk::preorder(stmt, |n, _| {
        left = left.saturating_sub(1);
        match n.kind() {
            "variable_declarator"
            | "for_in_statement"
            | "let_declaration"
            | "for_expression"
            | "short_var_declaration"
            | "range_clause" => {
                let mut names = ["name", "left", "pattern"].into_iter();
                let names = names.find_map(|f| n.child_by_field_name(f)).map(items);
                declared.extend(names.unwrap_or_default().into_iter().map(text));
            }
            "identifier" => is = declared.contains(text(n)) || own(text(n)),
            "call_expression" => {
                let f = n.child_by_field_name("function");
                is = f.map(text).is_some_and(&calls);
            }
            "new_expression" | "await_expression" | "yield_expression" | "macro_invocation"
            | "closure_expression" | "async_block" | "func_literal" | "goto_statement"
            | "go_statement" | "select_statement" => is = false,
            _ => is = !is_js_function(n),
        }
        is &= left > 0;
        if is { Visit::Descend } else { Visit::Stop }
    });
    is
}

/// Where a test writes its locals and leaves its loops, in order.
#[derive(Default)]
pub(super) struct Flow<'a> {
    /// (position, local) of each write outside closures.
    writes: Vec<(usize, &'a str)>,
    /// Where a loop, or a round of it, is left before its end.
    leaves: Vec<usize>,
}

impl<'a> Flow<'a> {
    /// The locals written within `range`.
    pub(super) fn written(&self, range: std::ops::Range<usize>) -> &[(usize, &'a str)] {
        let from = self.writes.partition_point(|(p, _)| *p < range.start);
        let to = self.writes.partition_point(|(p, _)| *p < range.end);
        crate::walk::count(to - from);
        &self.writes[from..to]
    }

    pub(super) fn is_left_early(&self, range: std::ops::Range<usize>) -> bool {
        let from = self.leaves.partition_point(|p| *p < range.start);
        self.leaves.get(from).is_some_and(|p| *p < range.end)
    }
}

/// What a local of a Go test is, as it was made.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Is {
    /// A number, a string, a boolean.
    Scalar,
    Slice,
    /// A pointer, a struct, a map, or not known.
    #[default]
    Other,
}

#[derive(Clone, Copy, Default)]
struct Made {
    is: Is,
    /// Its items are numbers or strings.
    flat: bool,
}

/// From where on a local may have been changed: the first place where it is
/// handed over, or the start of the outermost loop or closure around that.
#[derive(Clone, Copy)]
struct Handed {
    given: usize,
    /// The variable itself: a method was called on it, or it was written.
    changed: usize,
}

/// What may have changed the locals of one Go test.
#[derive(Default)]
pub(super) struct GoChanged<'a> {
    /// Locals whose address is taken (`flags.IntVar(&v, ...)`) or that a
    /// closure writes.
    pub(super) escaped: BTreeSet<&'a str>,
    /// All names that the test declares.
    pub(super) declared: BTreeSet<&'a str>,
    pub(super) flow: Flow<'a>,
    made: BTreeMap<&'a str, Made>,
    handed: BTreeMap<&'a str, Handed>,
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
        walk.out.flow.writes.sort_unstable();
        walk.out
    }

    /// Whether `name`, or only its length, may have been changed before `at`
    /// by something else than the test.
    pub(super) fn is_changed(&self, name: &str, at: usize, is_length: bool) -> bool {
        self.escaped.contains(name)
            || self.handed.get(name).is_some_and(|h| {
                let stays = is_length && self.is(name, |m| m.is == Is::Slice);
                h.changed < at || h.given < at && !stays
            })
    }

    fn is(&self, name: &str, what: impl Fn(&Made) -> bool) -> bool {
        self.made.get(name).is_some_and(what)
    }

    /// Whether `n` is more than numbers and strings: its `String()`,
    /// `Error()` or `Is()` can run when it is printed or compared.
    pub(super) fn has_parts(&self, n: Node<'_>, source: &str) -> bool {
        match n.kind() {
            "identifier" => {
                let name = node_text(n, source).trim();
                self.is(name, |m| m.is != Is::Scalar && !m.flat)
            }
            "composite_literal" => !n
                .child_by_field_name("type")
                .and_then(|t| t.child_by_field_name("element"))
                .is_some_and(|e| SCALARS.contains(&node_text(e, source).trim())),
            "unary_expression" => n
                .child_by_field_name("operand")
                .is_some_and(|o| o.kind() == "composite_literal"),
            _ => false,
        }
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

    fn handed(&mut self, name: &'a str, by: impl FnOnce(&mut Handed) -> &mut usize, at: usize) {
        if self.out.is(name, |m| m.is == Is::Scalar) {
            return;
        }
        let nowhere = Handed {
            given: usize::MAX,
            changed: usize::MAX,
        };
        let first = by(self.out.handed.entry(name).or_insert(nowhere));
        *first = self.at.from.unwrap_or(at).min(*first);
    }

    fn change(&mut self, name: Option<&'a str>, at: usize) {
        if let Some(name) = name {
            self.handed(name, |h| &mut h.changed, at);
        }
    }

    /// `n` is given to something: an argument, an element, a value.
    fn hand(&mut self, n: Node<'a>) {
        if self.at.looks {
            return;
        }
        let (at, n) = (n.start_byte(), bare(n));
        let is_part = matches!(
            n.kind(),
            "selector_expression" | "index_expression" | "type_assertion_expression"
        );
        // `f(items[0])` has a copy of a number.
        if (is_part || n.kind() == "identifier")
            && !self.is_scalar(n)
            && let Some(name) = self.root(n)
        {
            self.handed(name, |h| &mut h.given, at);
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
                let is_flat = |o: &Node<'_>| self.out.is(self.text(*o), |m| m.flat);
                if let Some(of) = field("right").filter(|o| !is_flat(o)) {
                    self.hand(of);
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
                named(n).into_iter().for_each(|e| self.hand(element(e)));
            }
            "return_statement" if self.at.in_closure => {
                let given = n.named_child(0).map(items).unwrap_or_default();
                given.into_iter().for_each(|v| self.hand(v));
            }
            "break_statement" | "return_statement" | "goto_statement" => {
                self.out.flow.leaves.push(n.start_byte());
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
            self.out.flow.writes.push((place.start_byte(), name));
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
                (None, Some(of)) => {
                    let made = self.zero(of);
                    self.out.made.insert(self.text(name), made);
                }
                _ => {}
            }
        }
    }

    /// What a type is without a value.
    fn zero(&self, of: Node<'_>) -> Made {
        let item = of.child_by_field_name("element");
        Made {
            is: match of.kind() {
                "type_identifier" if SCALARS.contains(&self.text(of)) => Is::Scalar,
                "slice_type" => Is::Slice,
                _ => Is::Other,
            },
            flat: item.is_some_and(|i| SCALARS.contains(&self.text(i))),
        }
    }

    fn give(&mut self, place: Node<'a>, value: Option<Node<'a>>) {
        let (Some(name), Some(value)) = (self.root(place), value) else {
            return;
        };
        let value = bare(value);
        let made = self.value(value);
        let is_scalar = made.is == Is::Scalar;
        // `f := m.Send` too.
        if !is_scalar {
            self.hand(value);
        }
        if place.kind() == "identifier" {
            // A name that is given different things is none of them.
            let before = self.out.made.entry(name).or_insert(made);
            before.flat &= made.flat;
            if before.is != made.is {
                before.is = Is::Other;
            }
            // Two names for one thing: who changes one changes the other.
            if value.kind() == "identifier" && !is_scalar {
                self.hand(place);
            }
        } else if let Some(m) = self.out.made.get_mut(name) {
            m.flat &= is_scalar;
        }
    }

    fn value(&self, value: Node<'_>) -> Made {
        let of_name = |n: Node<'_>| {
            let made = self.out.made.get(self.text(n));
            made.copied().unwrap_or_default()
        };
        let field = |name: &str| value.child_by_field_name(name);
        let made = |of: Option<Node<'_>>| of.map_or_else(Made::default, |t| self.zero(t));
        match value.kind() {
            _ if self.is_scalar(value) => Made {
                is: Is::Scalar,
                flat: true,
            },
            "identifier" => of_name(value),
            "composite_literal" => {
                let made = made(field("type"));
                let mut all = field("body").map(named).unwrap_or_default().into_iter();
                Made {
                    flat: made.flat && all.all(|e| self.is_scalar(element(e))),
                    ..made
                }
            }
            "type_conversion_expression" => made(field("type")),
            "call_expression" => {
                let first = field("arguments").and_then(|a| a.named_child(0));
                match field("function").map_or("", |f| self.text(f)) {
                    "make" => made(first),
                    "append" => Made {
                        is: Is::Slice,
                        flat: false,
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
            "identifier" => self.out.is(self.text(value), |m| m.is == Is::Scalar),
            "index_expression" => {
                field("operand").is_some_and(|o| self.out.is(self.text(o), |m| m.flat))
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
            "append" => {
                // `append([]int{}, items...)` has copies of numbers.
                let is_flat = |n: Node<'_>| self.out.is(self.text(bare(n)), |m| m.flat);
                let is_copy = |a: &&Node<'_>| a.kind() == "variadic_argument" && is_flat(**a);
                let all: Vec<_> = given.iter().skip(1).filter(|a| !is_copy(a)).collect();
                all.into_iter().for_each(|a| self.hand(*a));
            }
            "delete" | "clear" | "close" => first.into_iter().for_each(|a| self.write(a)),
            _ if BUILTINS.contains(&callee) => self.at.looks = looks,
            _ if self.file.is_pure(callee) => {
                self.at.looks = true;
                // `slices.SortFunc(got, pay.Compare)` calls what it is given.
                let name = callee.rsplit('.').next().unwrap_or_default();
                let sorts = name.ends_with("Func") || name.starts_with("Slice");
                let is_own = |f: &Node<'_>| {
                    f.kind() == "func_literal" && find_first_kind(*f, "call_expression").is_none()
                };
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
                match func.child_by_field_name("operand") {
                    // `m.Send("a")`
                    Some(of) => self.change(self.root(of), call.start_byte()),
                    None => self.hand(func),
                }
            }
        }
    }
}

/// `m` of `(m)`, `m...` and `m[1:]`.
fn bare(mut n: Node<'_>) -> Node<'_> {
    while let "parenthesized_expression"
    | "variadic_argument"
    | "literal_element"
    | "slice_expression" = n.kind()
        && let Some(within) = n.named_child(0)
    {
        n = within;
    }
    n
}

/// The value of an element of a literal.
fn element(e: Node<'_>) -> Node<'_> {
    let value = match e.kind() {
        "keyed_element" => e.child_by_field_name("value").or_else(|| e.named_child(1)),
        _ => None,
    };
    bare(value.unwrap_or(e))
}

fn named(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    n.named_children(&mut w)
        .filter(|c| c.kind() != "comment")
        .collect()
}

/// The items of an expression list, or the one there is.
fn items(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    match n.kind() {
        "expression_list" => n.named_children(&mut w).collect(),
        _ => vec![n],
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
/// give a function; and `find…`.
const JS_READS: &[&str] = &[
    "at", "concat", "entries", "every", "filter", "flat", "flatMap", "forEach", "get", "has",
    "includes", "indexOf", "join", "keys", "map", "reduce", "slice", "some", "toString", "values",
];

/// What may have changed the locals of one JavaScript or TypeScript test,
/// beside what its callbacks write.
#[derive(Default)]
pub(super) struct JsChanged<'a> {
    /// Lists and objects that are handed over, and from where on.
    handed: BTreeMap<&'a str, usize>,
    pub(super) flow: Flow<'a>,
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
        walk.out.flow.writes.sort_unstable();
        walk.out
    }

    /// Whether something else than the test may have changed `name` at `at`.
    pub(super) fn is_changed(&self, name: &str, at: usize) -> bool {
        self.handed.get(name).is_some_and(|from| *from < at)
    }
}

/// `String(5)`
fn makes_scalar(callee: &str) -> bool {
    matches!(
        callee,
        "BigInt" | "Boolean" | "Number" | "String" | "parseFloat" | "parseInt"
    )
}

fn is_js_function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "function_declaration" | "method_definition"
    )
}

/// `n` without brackets, types and `...`.
fn js_bare(mut n: Node<'_>) -> Node<'_> {
    while let "parenthesized_expression"
    | "as_expression"
    | "satisfies_expression"
    | "non_null_expression"
    | "await_expression"
    | "spread_element" = n.kind()
        && let Some(within) = n.named_child(0)
    {
        n = within;
    }
    n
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
        let (n, name) = (js_bare(n), self.root(n));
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
            self.out.flow.writes.push((place.start_byte(), name));
        }
    }

    /// Whether a value is a number, a string or a boolean: also what one of
    /// these gives by a method of its own, as `" a ".trim()`.
    fn is_scalar(&self, value: Node<'_>) -> bool {
        let mut open = vec![value];
        while let Some(n) = open.pop().map(js_bare) {
            let part = |name: &str| n.child_by_field_name(name);
            let is_flat = |n: Node<'_>| self.root(n).is_some_and(|n| self.flat.contains(n));
            let is = match n.kind() {
                "number" | "string" | "template_string" | "true" | "false" | "null"
                | "undefined" | "unary_expression" | "binary_expression" => true,
                "identifier" => self.scalars.contains(self.text(n)),
                "ternary_expression" => {
                    open.extend(part("consequence").into_iter().chain(part("alternative")));
                    true
                }
                "member_expression" | "subscript_expression" => {
                    part("property").is_some_and(|p| self.text(p) == "length") || is_flat(n)
                }
                "call_expression" => {
                    let of = part("function");
                    let on = of.and_then(|f| f.child_by_field_name("object"));
                    let method = of.and_then(|f| f.child_by_field_name("property"));
                    match (on, method.map(|m| self.text(m))) {
                        (Some(on), Some("join")) => is_flat(on),
                        (Some(on), _) if self.text(on) == "Math" => true,
                        // The others of a string give no list.
                        (Some(on), Some(m)) if !["split", "match", "matchAll"].contains(&m) => {
                            open.push(on);
                            true
                        }
                        (Some(_), _) => false,
                        _ => of.is_some_and(|f| makes_scalar(self.text(f))),
                    }
                }
                _ => false,
            };
            if !is {
                return false;
            }
        }
        true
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
                if let Some(of) = field("right").filter(|o| !self.flat.contains(self.text(*o))) {
                    self.hand(of);
                }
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
                self.out.flow.leaves.push(n.start_byte());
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
        // `["paid"].forEach(seen.push.bind(seen))`: see `mark_callback_captures`.
        let is_bound = |a: &Node<'_>| a.kind() == "call_expression" && self.bound(*a).is_some();
        let all = args.named_children(&mut w);
        let given: Vec<Node<'_>> = all.filter(|a| !is_bound(a)).collect();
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
        let reads = JS_READS.contains(&method) || method.starts_with("find");
        if !reads || !self.flat.contains(name) && given.iter().any(calls) {
            self.change(Some(name), call.start_byte());
        }
    }
}
