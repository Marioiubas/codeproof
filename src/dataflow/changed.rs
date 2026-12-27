//! Which locals of a test something else than the test can have changed.
//!
//! The rule for CP009, for every language: a value is a local constant only
//! if nothing but the test can have changed it.
//!
//! - A value with parts (a pointer, a struct, a list) that is handed to a
//!   call may have been changed there: as an argument, as the receiver, or
//!   through what holds it (`s := &Service{m: m}`, `mailer = m`, `got :=
//!   m.sent`). A number or a string that is handed on stays what it was.
//! - What a loop or a branch writes depends on what decides how often it
//!   runs: see `join_writes` in the languages' modules.
//! - A stand-in of the test file whose method calls nothing, called by the
//!   test itself, is the test's own.

use super::ts::{MUTATORS, contains_any_call, is_pure_builtin_call, is_pure_namespace_builtin};
use super::*;

/// Go's own packages whose functions give back what they are given.
const PURE: &[&str] = &[
    "fmt", "strings", "strconv", "math", "bytes", "errors", "sort", "slices", "maps",
];

/// Go's builtins, conversions to its own types included.
const BUILTINS: &[&str] = &[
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

/// What a Go file says of the names its tests use.
pub(crate) struct GoFile {
    /// Packages of the project that are named like one of Go's own
    /// (`errors` in `errors_test`, or imported from the project).
    named_alike: BTreeSet<String>,
    /// (type, method) declared in the file whose body calls nothing.
    plain: BTreeSet<(String, String)>,
}

impl GoFile {
    pub(crate) fn new(root: Node<'_>, source: &str) -> Self {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut named_alike = BTreeSet::new();
        let mut plain = BTreeSet::new();
        crate::walk::preorder(root, |n, depth| {
            match n.kind() {
                "package_identifier" if depth == 2 => {
                    let name = text(n);
                    named_alike.insert(name.strip_suffix("_test").unwrap_or(name).to_string());
                }
                "import_spec" => {
                    let path = n.child_by_field_name("path").map_or("", text);
                    let path = path.trim_matches(['"', '`']);
                    let last = path.rsplit('/').next().unwrap_or(path);
                    let name = n.child_by_field_name("name").map_or(last, text);
                    if name != path {
                        named_alike.insert(name.to_string());
                    }
                }
                "method_declaration" => {
                    let of = n
                        .child_by_field_name("receiver")
                        .and_then(|r| find_first_kind(r, "type_identifier"));
                    let name = n.child_by_field_name("name");
                    if let (Some(of), Some(name)) = (of, name)
                        && n.child_by_field_name("body")
                            .is_some_and(|b| calls_nothing(b, source))
                    {
                        plain.insert((text(of).to_string(), text(name).to_string()));
                    }
                    return Visit::Skip;
                }
                "function_declaration" => return Visit::Skip,
                _ => {}
            }
            Visit::Descend
        });
        GoFile { named_alike, plain }
    }

    /// Whether `callee` is a function of one of Go's own packages that gives
    /// back what it is given.
    pub(super) fn is_pure(&self, callee: &str) -> bool {
        callee
            .split_once('.')
            .is_some_and(|(pkg, _)| PURE.contains(&pkg) && !self.named_alike.contains(pkg))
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

/// What may have changed the locals of one Go test.
#[derive(Default)]
pub(super) struct GoChanged {
    /// Locals whose address is taken (`flags.IntVar(&v, ...)`), that a
    /// closure writes, or that are handed on.
    pub(super) escaped: BTreeSet<String>,
    /// (position, local) of each write outside closures, in order.
    writes: Vec<(usize, String)>,
    /// Where a loop is left before its end.
    leaves: Vec<usize>,
}

impl GoChanged {
    pub(super) fn new(
        body: Node<'_>,
        source: &str,
        file: &GoFile,
        names: &crate::analyzer::decl::GoTestNames,
    ) -> Self {
        let mut walk = GoWalk {
            source,
            file,
            names,
            out: GoChanged::default(),
            handed: BTreeSet::new(),
            with_parts: BTreeSet::new(),
            declared: BTreeSet::new(),
            types: BTreeMap::new(),
            held: Vec::new(),
            own_calls: Vec::new(),
        };
        // Iterative, never bounded: a write missed here would leave a local
        // looking constant (a CP009 false positive).
        crate::walk::preorder_with(body, false, |n, &in_closure| {
            walk.node(n, in_closure);
            Some(in_closure || n.kind() == "func_literal")
        });
        walk.finish()
    }

    /// The locals written within `range`.
    pub(super) fn written(&self, range: std::ops::Range<usize>) -> &[(usize, String)] {
        written(&self.writes, range)
    }

    /// Whether something within `range` leaves a loop before its end.
    pub(super) fn is_left_early(&self, range: std::ops::Range<usize>) -> bool {
        holds_one(&self.leaves, range)
    }
}

struct GoWalk<'a> {
    source: &'a str,
    file: &'a GoFile,
    names: &'a crate::analyzer::decl::GoTestNames,
    out: GoChanged,
    handed: BTreeSet<&'a str>,
    /// Locals that hold more than a number or a string.
    with_parts: BTreeSet<&'a str>,
    declared: BTreeSet<&'a str>,
    /// The type a local was made with (`&fakeMailer{}`).
    types: BTreeMap<&'a str, &'a str>,
    /// What holds what: `s` and `m` of `s := &Service{m: m}`.
    held: Vec<(&'a str, &'a str)>,
    /// (position, local, method, names among the arguments; none if they
    /// hold a call) of calls by the test itself.
    own_calls: Vec<(usize, &'a str, &'a str, Option<Vec<&'a str>>)>,
}

impl<'a> GoWalk<'a> {
    fn text(&self, n: Node<'_>) -> &'a str {
        self.source.get(n.byte_range()).unwrap_or_default().trim()
    }

    /// The local a place belongs to: `m` of `m.sent[0]` and of `*m`.
    fn root(&self, n: Node<'_>) -> Option<&'a str> {
        go_root(n).map(|r| self.text(r))
    }

    /// The locals that `n` holds or points into, outside calls and closures.
    fn holds(&self, n: Node<'_>) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            crate::walk::count(1);
            match n.kind() {
                "call_expression" | "func_literal" | "binary_expression" => {}
                "keyed_element" => stack.extend(n.child_by_field_name("value")),
                "identifier" => out.push(self.text(n)),
                "selector_expression" | "index_expression" | "slice_expression" => {
                    out.extend(self.root(n));
                }
                _ => {
                    let mut w = n.walk();
                    stack.extend(n.named_children(&mut w));
                }
            }
        }
        out
    }

    fn hand(&mut self, n: Node<'_>) {
        let held = self.holds(n);
        self.handed.extend(held);
    }

    /// The names in `args`; none if they hold a call or a closure.
    fn given(&self, args: Node<'_>) -> Option<Vec<&'a str>> {
        let mut names = Some(Vec::new());
        crate::walk::preorder(args, |n, _| {
            match n.kind() {
                "call_expression" | "func_literal" => {
                    names = None;
                    return Visit::Stop;
                }
                "identifier" => names.iter_mut().for_each(|v| v.push(self.text(n))),
                _ => {}
            }
            Visit::Descend
        });
        names
    }

    fn node(&mut self, n: Node<'a>, in_closure: bool) {
        match n.kind() {
            "unary_expression"
                if n.child_by_field_name("operator")
                    .is_some_and(|o| self.text(o) == "&") =>
            {
                let of = n.child_by_field_name("operand").and_then(|o| self.root(o));
                self.out.escaped.extend(of.map(str::to_string));
            }
            "assignment_statement" | "inc_statement" | "dec_statement" => {
                let left = n.child_by_field_name("left").or_else(|| n.named_child(0));
                for place in left.map(items).unwrap_or_default() {
                    self.write(place, in_closure);
                }
                self.assign(n);
            }
            // `done <- v`: who reads the channel gets it.
            "send_statement" => {
                if let Some(c) = n.child_by_field_name("channel") {
                    self.write(c, in_closure);
                    self.hold(c, n.child_by_field_name("value"));
                }
            }
            "short_var_declaration" | "range_clause" => {
                for name in n.child_by_field_name("left").map(items).unwrap_or_default() {
                    self.declared.insert(self.text(name));
                }
                self.assign(n);
            }
            "var_spec" => self.declare(n),
            "return_statement" if in_closure => self.hand(n),
            "break_statement" | "return_statement" | "goto_statement" => {
                self.out.leaves.push(n.start_byte());
            }
            "call_expression" => self.call(n, in_closure),
            _ => {}
        }
    }

    fn write(&mut self, place: Node<'_>, in_closure: bool) {
        let Some(name) = self.root(place) else { return };
        if in_closure {
            self.out.escaped.insert(name.to_string());
        } else {
            let at = place.start_byte();
            self.out.writes.push((at, name.to_string()));
        }
    }

    /// `place` holds what `value` does from now on.
    fn hold(&mut self, place: Node<'_>, value: Option<Node<'_>>) {
        if let Some((name, value)) = self.root(place).zip(value) {
            let held = self.holds(value);
            self.held.extend(held.into_iter().map(|h| (name, h)));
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
            // `a, b := f()`, and the names of a range, have one value.
            let value = right.get(i).or(right.first()).copied();
            self.give(*place, value);
        }
    }

    fn declare(&mut self, spec: Node<'a>) {
        let values = spec.child_by_field_name("value").map(items);
        let of = spec.child_by_field_name("type");
        let mut w = spec.walk();
        let names: Vec<Node<'_>> = spec.children_by_field_name("name", &mut w).collect();
        for (i, name) in names.into_iter().enumerate() {
            let local = self.text(name);
            self.declared.insert(local);
            match (&values, of) {
                (Some(v), _) => self.give(name, v.get(i).or(v.first()).copied()),
                (None, Some(of)) if !SCALARS.contains(&self.text(of)) => {
                    self.with_parts.insert(local);
                    self.types.insert(local, self.text(of));
                }
                _ => {}
            }
        }
    }

    fn give(&mut self, place: Node<'a>, value: Option<Node<'a>>) {
        let (Some(name), Some(value)) = (self.root(place), value) else {
            return;
        };
        if !self.is_scalar(value) {
            self.with_parts.insert(name);
        }
        if let Some(of) = made_type(value) {
            self.types.insert(name, self.text(of));
        }
        self.hold(place, Some(value));
    }

    fn is_scalar(&self, value: Node<'_>) -> bool {
        match value.kind() {
            "unary_expression" => value
                .child_by_field_name("operator")
                .is_some_and(|o| matches!(self.text(o), "-" | "+" | "!" | "^")),
            "identifier" => !self.with_parts.contains(self.text(value)),
            "call_expression" => value
                .child_by_field_name("function")
                .is_some_and(|f| SCALARS.contains(&self.text(f))),
            kind => {
                kind.ends_with("_literal") && !matches!(kind, "composite_literal" | "func_literal")
                    || matches!(kind, "true" | "false" | "nil" | "binary_expression")
            }
        }
    }

    fn call(&mut self, call: Node<'a>, in_closure: bool) {
        let (Some(func), Some(args)) = (
            call.child_by_field_name("function"),
            call.child_by_field_name("arguments"),
        ) else {
            return;
        };
        let callee = self.text(func);
        let first = args.named_child(0);
        match callee {
            // What is copied into it is not followed.
            "copy" => {
                first.into_iter().for_each(|a| self.hand(a));
                return;
            }
            // Another goroutine says when: `close(done)`.
            "delete" | "clear" | "close" => {
                first.into_iter().for_each(|a| self.write(a, in_closure));
                return;
            }
            _ if BUILTINS.contains(&callee) => return,
            _ if self.file.is_pure(callee) => {
                // `slices.SortFunc(got, pay.Compare)` calls what it is given.
                let name = callee.rsplit('.').next().unwrap_or_default();
                if name.ends_with("Func")
                    || matches!(name, "Sort" | "Stable" | "Slice" | "SliceStable")
                {
                    self.hand(args);
                }
                return;
            }
            _ if self.names.is_assert_call(callee)
                || callee.starts_with("log.")
                || callee
                    .split_once('.')
                    .is_some_and(|(t, _)| self.names.is_t(t)) =>
            {
                return;
            }
            _ => {}
        }
        self.hand(args);
        if func.kind() == "selector_expression"
            && let Some(of) = func.child_by_field_name("operand")
        {
            let method = func.child_by_field_name("field").map(|f| self.text(f));
            match (of.kind() == "identifier", method) {
                (true, Some(method)) if !in_closure => {
                    let given = self.given(args);
                    let at = (call.start_byte(), self.text(of), method, given);
                    self.own_calls.push(at);
                }
                _ => self.handed.extend(self.root(of)),
            }
        } else {
            self.hand(func);
        }
    }

    fn finish(mut self) -> GoChanged {
        for (at, name, method, given) in std::mem::take(&mut self.own_calls) {
            let of = self.types.get(name).copied().unwrap_or_default();
            let own = (of.to_string(), method.to_string());
            let plain = given.is_some_and(|g| g.iter().all(|a| !self.with_parts.contains(a)));
            if plain && self.file.plain.contains(&own) {
                self.out.writes.push((at, name.to_string()));
            } else {
                self.handed.insert(name);
            }
        }
        self.out.writes.sort_unstable();
        self.out.leaves.sort_unstable();
        // What is put into something of the package is there for its code:
        // `mailer = m`, `pay.Default = m`.
        for (place, held) in &self.held {
            if !self.declared.contains(place) {
                self.handed.insert(held);
            }
        }
        let held = std::mem::take(&mut self.held);
        let handed = reach(held, &self.handed, |n| self.with_parts.contains(n));
        self.out
            .escaped
            .extend(handed.into_iter().map(str::to_string));
        self.out
    }
}

/// `from` and all that is linked with it, among the names with parts.
fn reach<'a>(
    links: Vec<(&'a str, &'a str)>,
    from: &BTreeSet<&'a str>,
    with_parts: impl Fn(&str) -> bool,
) -> BTreeSet<&'a str> {
    let mut next: BTreeMap<&str, Vec<&'a str>> = BTreeMap::new();
    for (a, b) in links {
        next.entry(a).or_default().push(b);
        next.entry(b).or_default().push(a);
    }
    let mut out = BTreeSet::new();
    let mut todo: Vec<&'a str> = from.iter().copied().collect();
    while let Some(name) = todo.pop() {
        if with_parts(name) && out.insert(name) {
            let linked = next.remove(name).unwrap_or_default();
            crate::walk::count(linked.len());
            todo.extend(linked);
        }
    }
    out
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
        "call_expression" => value.child_by_field_name("arguments")?.named_child(0),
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
/// neither it nor, unless they are given a function, what is in it.
const JS_READS: &[&str] = &[
    "at",
    "concat",
    "entries",
    "every",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "flat",
    "flatMap",
    "forEach",
    "get",
    "has",
    "includes",
    "indexOf",
    "join",
    "keys",
    "lastIndexOf",
    "map",
    "reduce",
    "reduceRight",
    "slice",
    "some",
    "toString",
    "values",
];

/// What may have changed the locals of one JavaScript or TypeScript test,
/// beside what its callbacks write.
#[derive(Default)]
pub(super) struct JsChanged {
    /// Lists and objects that are handed on.
    pub(super) handed: BTreeSet<String>,
    writes: Vec<(usize, String)>,
    leaves: Vec<usize>,
}

impl JsChanged {
    /// `checks` says whether a call is an assertion.
    pub(super) fn new(body: Node<'_>, source: &str, checks: &dyn Fn(Node<'_>) -> bool) -> Self {
        let mut walk = JsWalk {
            source,
            checks,
            out: JsChanged::default(),
            handed: BTreeSet::new(),
            with_parts: BTreeSet::new(),
            declared: BTreeSet::new(),
            held: Vec::new(),
        };
        // Iterative, never bounded, as for Go.
        crate::walk::preorder_with(body, false, |n, &in_callback| {
            walk.node(n, in_callback);
            Some(in_callback || is_js_function(n))
        });
        for (place, held) in &walk.held {
            if !walk.declared.contains(place) {
                walk.handed.insert(held);
            }
        }
        let with_parts = &walk.with_parts;
        let handed = reach(walk.held, &walk.handed, |n| with_parts.contains(n));
        walk.out.handed = handed.into_iter().map(str::to_string).collect();
        walk.out.writes.sort_unstable();
        walk.out.leaves.sort_unstable();
        walk.out
    }

    /// The locals written within `range`, outside callbacks.
    pub(super) fn written(&self, range: std::ops::Range<usize>) -> &[(usize, String)] {
        written(&self.writes, range)
    }

    /// Whether something within `range` ends a loop, or a round of it.
    pub(super) fn is_left_early(&self, range: std::ops::Range<usize>) -> bool {
        holds_one(&self.leaves, range)
    }
}

fn is_js_function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "function_declaration" | "method_definition"
    )
}

struct JsWalk<'a, 'c> {
    source: &'a str,
    checks: &'c dyn Fn(Node<'_>) -> bool,
    out: JsChanged,
    handed: BTreeSet<&'a str>,
    with_parts: BTreeSet<&'a str>,
    declared: BTreeSet<&'a str>,
    held: Vec<(&'a str, &'a str)>,
}

impl<'a> JsWalk<'a, '_> {
    fn text(&self, n: Node<'_>) -> &'a str {
        self.source.get(n.byte_range()).unwrap_or_default().trim()
    }

    fn root(&self, n: Node<'_>) -> Option<&'a str> {
        let mut cur = n;
        while matches!(
            cur.kind(),
            "member_expression"
                | "subscript_expression"
                | "non_null_expression"
                | "as_expression"
                | "parenthesized_expression"
        ) {
            cur = cur
                .child_by_field_name("object")
                .or_else(|| cur.named_child(0))?;
        }
        matches!(cur.kind(), "identifier" | "shorthand_property_identifier").then(|| self.text(cur))
    }

    /// The locals that `n` holds or points into, outside calls and functions.
    fn holds(&self, n: Node<'_>) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            crate::walk::count(1);
            match n.kind() {
                // `seen.push.bind(seen)` is a function with `seen` in it.
                "call_expression" if self.bound(n).is_some() => {
                    let mut w = n.walk();
                    stack.extend(n.named_children(&mut w));
                }
                "call_expression" | "new_expression" | "binary_expression" | "template_string" => {}
                "pair" => stack.extend(n.child_by_field_name("value")),
                "identifier"
                | "shorthand_property_identifier"
                | "member_expression"
                | "subscript_expression" => out.extend(self.root(n)),
                _ if is_js_function(n) => {}
                _ => {
                    let mut w = n.walk();
                    stack.extend(n.named_children(&mut w));
                }
            }
        }
        out
    }

    /// What `n` gives an object to, as `f` in `f.bind(on)`.
    fn bound<'t>(&self, n: Node<'t>) -> Option<Node<'t>> {
        let of = n.child_by_field_name("function")?;
        let is = self.text(of.child_by_field_name("property")?) == "bind";
        is.then(|| of.child_by_field_name("object")).flatten()
    }

    fn hand(&mut self, n: Node<'_>) {
        let held = self.holds(n);
        self.handed.extend(held);
    }

    fn write(&mut self, place: Option<Node<'_>>, in_callback: bool) {
        if let Some((place, name)) = place.and_then(|p| Some((p, self.root(p)?)))
            && !in_callback
        {
            let at = place.start_byte();
            self.out.writes.push((at, name.to_string()));
        }
    }

    fn give(&mut self, place: Node<'_>, value: Option<Node<'_>>) {
        let (Some(name), Some(value)) = (self.root(place), value) else {
            return;
        };
        let is_scalar = match value.kind() {
            "number" | "string" | "template_string" | "true" | "false" | "null" | "undefined"
            | "unary_expression" | "binary_expression" => true,
            "identifier" => !self.with_parts.contains(self.text(value)),
            _ => false,
        };
        if !is_scalar {
            self.with_parts.insert(name);
        }
        let held = self.holds(value);
        self.held.extend(held.into_iter().map(|h| (name, h)));
    }

    fn node(&mut self, n: Node<'_>, in_callback: bool) {
        let field = |name: &str| n.child_by_field_name(name);
        match n.kind() {
            "variable_declarator" => {
                let Some(name) = field("name") else { return };
                if name.kind() == "identifier" {
                    self.declared.insert(self.text(name));
                    self.give(name, field("value"));
                }
            }
            "assignment_expression" => {
                self.write(field("left"), in_callback);
                if let Some(left) = field("left") {
                    self.give(left, field("right"));
                }
            }
            "augmented_assignment_expression" => self.write(field("left"), in_callback),
            "update_expression" => self.write(field("argument"), in_callback),
            "for_in_statement" => {
                if let Some(left) = field("left").filter(|l| l.kind() == "identifier") {
                    self.declared.insert(self.text(left));
                    self.with_parts.insert(self.text(left));
                    self.give(left, field("right"));
                }
            }
            "return_statement" if in_callback => self.hand(n),
            "return_statement" | "break_statement" | "continue_statement" => {
                self.out.leaves.push(n.start_byte());
            }
            // `() => rates`
            "arrow_function" => {
                if let Some(body) = field("body").filter(|b| b.kind() != "statement_block") {
                    self.hand(body);
                }
            }
            "call_expression" | "new_expression" => self.call(n, in_callback),
            _ => {}
        }
    }

    fn call(&mut self, call: Node<'_>, in_callback: bool) {
        let func = call
            .child_by_field_name("function")
            .or_else(|| call.child_by_field_name("constructor"));
        let (Some(func), Some(args)) = (func, call.child_by_field_name("arguments")) else {
            return;
        };
        let callee = self.text(func);
        if (self.checks)(call) || callee == "expect" || is_pure_builtin_call(callee) {
            return;
        }
        let of = func.child_by_field_name("object");
        let method = func.child_by_field_name("property");
        let method = method.map_or("", |m| self.text(m));
        if of.is_some_and(|o| is_pure_namespace_builtin(self.text(o)) || self.text(o) == "console")
        {
            // `Object.assign(opts, more)`, `Object.defineProperty(opts, …)`
            if matches!(method, "assign" | "defineProperty" | "setPrototypeOf") {
                self.hand(args);
            }
            return;
        }
        let Some(of) = of else {
            self.hand(args);
            return;
        };
        if method == "bind" {
            return;
        }
        // `["paid"].forEach(seen.push.bind(seen))`: the test itself adds it.
        if of.kind() == "array" {
            let mut w = args.walk();
            let adds = |a: Node<'_>| {
                let to = self.bound(a)?.child_by_field_name("property")?;
                Some(MUTATORS.contains(&self.text(to)))
            };
            if args.named_children(&mut w).all(|a| adds(a) == Some(true)) {
                return;
            }
        }
        if MUTATORS.contains(&method) {
            // `sent.push(m)`: who has one has the other.
            self.write(Some(of), in_callback);
            if let Some(name) = self.root(of) {
                let held = self.holds(args);
                self.held.extend(held.into_iter().map(|h| (name, h)));
            }
            return;
        }
        self.hand(args);
        // `users.forEach(activate)`
        let mut w = args.walk();
        let gives_function = args.named_children(&mut w).any(|a| {
            matches!(a.kind(), "identifier" | "member_expression")
                || is_js_function(a) && contains_any_call(a)
        });
        if !JS_READS.contains(&method) || gives_function {
            self.handed.extend(self.root(of));
        }
    }
}

fn written(all: &[(usize, String)], range: std::ops::Range<usize>) -> &[(usize, String)] {
    let from = all.partition_point(|(p, _)| *p < range.start);
    let to = all.partition_point(|(p, _)| *p < range.end);
    crate::walk::count(to - from);
    &all[from..to]
}

fn holds_one(all: &[usize], range: std::ops::Range<usize>) -> bool {
    let from = all.partition_point(|p| *p < range.start);
    all.get(from).is_some_and(|p| *p < range.end)
}
