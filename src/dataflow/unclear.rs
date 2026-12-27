//! Tests that assert only what their own stand-ins give back, where it cannot
//! be told whether the code worked on that (CP013), for Python, JavaScript and
//! TypeScript.
//!
//! [`super::stand_in`] and [`super::plain`] report a test only when it is
//! certain that nothing of the code is in what it asserts. Much is between
//! that and a test that is known to reach the code: a stand-in that gives an
//! object of a class with a constructor of its own, a loop over what came
//! back. Such a test keeps its credit, and the report says of it that this
//! cannot be told. It is one that calls its stand-ins, and visibly nothing of
//! the project but constructors, and has a stand-in, or what one gave, in
//! each of its assertions. A method that no file of the project defines is no
//! call of the project. Where each assertion is known to be of a stand-in
//! already, only such a call keeps the report silent: whatever else is not
//! read here gets the note. Of all others nothing is said.
//!
//! What a fixture or a set-up made is what its definition says, as if the
//! test had made it itself: that definition is read by the same rules
//! ([`only_makes`]), and where it calls nothing of the code, what it made may
//! be compared and handed on. A call of one of its methods is one of the
//! code, and what has no definition in the project is the code, too.

use super::node_text;
use crate::model::FileAnalysis;
use crate::walk::{Visit, preorder};
use std::cell::Cell;
use std::collections::BTreeSet;
use tree_sitter::Node;

/// How many members of members are followed.
const LINKS: usize = 32;
/// How much of a test is looked through for stand-ins: `a = b = c = …` holds
/// one assignment in the other.
const STEPS: usize = 100_000;

/// What is known of the names of a test.
pub(super) trait Names<'t> {
    /// Whether a call of `callee` runs a stand-in, there and then.
    fn is_replaced(&self, callee: Node<'t>) -> bool;
    /// Whether `n` is a stand-in, or what the test set on one.
    fn is_own(&self, n: Node<'t>) -> bool;
    /// Whether `name` is of the project, or from who knows where.
    fn is_code(&self, name: &str) -> bool;
    /// Whether `n` is what a fixture or a set-up made, without the code.
    fn is_made(&self, n: Node<'t>) -> bool;
    /// Whether `callee` is of the language, its library or the tools of tests.
    fn is_tool(&self, callee: Node<'t>) -> bool;
    /// The methods of text, which no class of the code is likely to have.
    fn of_text(&self) -> &'static [&'static str];
}

/// Methods of text, lists and dictionaries, and of a patch that is held.
const OF_DATA: &[&str] = &[
    "add", "append", "extend", "get", "index", "items", "keys", "pop", "push", "start", "stop",
    "update", "values",
];

fn is_class(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

struct Reader<'t, 's, 'a> {
    source: &'s str,
    names: &'a dyn Names<'t>,
    /// Whether a file of the project defines a method of that name.
    defines: &'a dyn Fn(&str) -> bool,
    /// The variables that hold what a stand-in gave.
    given: BTreeSet<&'s str>,
    /// Those that hold what is written out, or made by the language.
    data: BTreeSet<&'s str>,
    /// The others: an object that the test made.
    made: BTreeSet<&'s str>,
    /// The functions of the test itself.
    functions: BTreeSet<&'s str>,
    /// What is not read where it stands.
    skip: BTreeSet<usize>,
    /// What is called, and was judged with the call.
    called: BTreeSet<usize>,
    /// The assertions, and where the last of them ends that was reached.
    asserted: BTreeSet<usize>,
    asserts_to: usize,
    /// The test calls a stand-in.
    calls: bool,
    /// The test calls the code.
    calls_code: bool,
    /// Nothing else can have run: no constructor, and no getter.
    alone: bool,
    left: Cell<usize>,
}

/// Whether nothing is known of the code from what a test asserts: `None` for
/// one that calls it, or asserts something else. `Some(true)` where nothing
/// at all but the stand-ins can have run.
pub(super) fn says_nothing<'t, 's>(
    body: Node<'t>,
    source: &'s str,
    // Parameters that hold the rows of a table.
    data: BTreeSet<&'s str>,
    asserted: impl Iterator<Item = Node<'t>> + Clone,
    names: &dyn Names<'t>,
    defines: &dyn Fn(&str) -> bool,
    // Each assertion is known to be of a stand-in.
    dead: bool,
) -> Option<bool> {
    let mut r = Reader::new(source, names, defines);
    r.data = data;
    r.asserted = asserted.clone().map(|a| a.id()).collect();
    let mut only = !r.asserted.is_empty();
    preorder(body, |n, _| {
        let next = r.read(n);
        only &= next.is_some();
        let go_on = dead && !r.calls_code;
        next.unwrap_or(if go_on { Visit::Descend } else { Visit::Stop })
    });
    only &= r.calls && asserted.clone().all(|a| r.has_own(a)) && r.left.get() > 0;
    match only {
        true => Some(r.alone),
        false => (dead && !r.calls_code).then_some(false),
    }
}

/// Whether a fixture or a set-up only makes things, up to where it hands over
/// to the test: it calls nothing of the code but constructors, and reads
/// nothing of it.
pub(super) fn only_makes<'t>(
    body: Node<'t>,
    source: &str,
    names: &dyn Names<'t>,
    defines: &dyn Fn(&str) -> bool,
) -> bool {
    let mut r = Reader::new(source, names, defines);
    let (mut only, mut hands_over) = (true, usize::MAX);
    preorder(body, |n, _| {
        if n.start_byte() >= hands_over {
            return Visit::Stop;
        }
        if n.kind() == "yield" {
            hands_over = n.end_byte();
        }
        let next = r.read(n);
        only &= next.is_some();
        next.unwrap_or(Visit::Stop)
    });
    only && r.left.get() > 0
}

/// Marks the tests that begin at one of `lines`.
pub(super) fn note(lines: &BTreeSet<usize>, out: &mut FileAnalysis) {
    for t in &mut out.tests {
        t.only_stand_ins |= lines.contains(&t.line);
    }
}

fn member_of<'t>(n: Node<'t>) -> Option<Node<'t>> {
    n.child_by_field_name("attribute")
        .filter(|_| n.kind() == "attribute")
        .or_else(|| n.child_by_field_name("property"))
}

impl<'t, 's, 'a> Reader<'t, 's, 'a> {
    fn new(source: &'s str, names: &'a dyn Names<'t>, defines: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            source,
            names,
            defines,
            given: BTreeSet::new(),
            data: BTreeSet::new(),
            made: BTreeSet::new(),
            functions: BTreeSet::new(),
            skip: BTreeSet::new(),
            called: BTreeSet::new(),
            asserted: BTreeSet::new(),
            asserts_to: 0,
            calls: false,
            calls_code: false,
            alone: true,
            left: Cell::new(STEPS),
        }
    }

    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn is_code(&self, name: &str) -> bool {
        self.names.is_code(name) && !self.data.contains(name)
    }

    /// Whether a stand-in, or what one gave, is in `n`.
    fn has_own(&self, n: Node<'t>) -> bool {
        let mut found = false;
        preorder(n, |c, _| {
            self.left.set(self.left.get().saturating_sub(1));
            if self.left.get() == 0 {
                return Visit::Stop;
            }
            found |= match c.kind() {
                "identifier" => self.given.contains(self.text(c)) || self.names.is_own(c),
                "attribute" | "member_expression" => self.names.is_own(c),
                _ => false,
            };
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// What `n` begins with, or the last of its members that is a stand-in or
    /// made by a set-up.
    fn base(&self, n: Node<'t>) -> Node<'t> {
        let mut n = n;
        for _ in 0..LINKS {
            if self.names.is_own(n) || self.names.is_made(n) {
                break;
            }
            let of = n.child_by_field_name("object");
            let of = of.or_else(|| n.child_by_field_name("function"));
            match of.or_else(|| n.child_by_field_name("value")) {
                Some(of) => n = of,
                None => break,
            }
        }
        n
    }

    fn is_written_out(&self, n: Node<'t>) -> bool {
        let call = n.child_by_field_name("function");
        super::shapes::is_literal(n)
            || matches!(n.kind(), "string" | "template_string")
            || (n.kind() == "identifier" && self.data.contains(self.text(n)))
            || call.is_some_and(|f| self.is_tool(f))
    }

    /// The name of the member `n`, and what the chain it ends begins with.
    fn ends(&self, n: Node<'t>) -> Option<(&'s str, Node<'t>)> {
        let of = n.child_by_field_name("object")?;
        Some((self.text(member_of(n)?), self.base(of)))
    }

    /// `m.assert_called_once()`, `send.mockReturnValue(1)`,
    /// `api.all.and.returnValue(1)`
    fn is_of_a_mock(&self, callee: Node<'t>) -> bool {
        let on = callee.child_by_field_name("object");
        let told = on
            .and_then(member_of)
            .is_some_and(|m| self.text(m) == "and");
        self.ends(callee).is_some_and(|(name, of)| {
            let asks = told || name.starts_with("assert_") || name.starts_with("mock");
            (asks || matches!(name, "callCount" | "reset_mock")) && self.names.is_own(of)
        })
    }

    /// Whether `callee` is of the language or the tools of tests.
    fn is_tool(&self, callee: Node<'t>) -> bool {
        self.names.is_tool(callee)
            || self.ends(callee).is_some_and(|(name, of)| {
                let is_data = super::shapes::is_literal(of)
                    || matches!(of.kind(), "string" | "template_string")
                    || self.data.contains(self.text(of))
                    || self.names.is_tool(of);
                match self.names.of_text().contains(&name) {
                    true => is_data || self.given.contains(self.text(of)) || self.names.is_own(of),
                    false => is_data && OF_DATA.contains(&name),
                }
            })
    }

    /// `None` where the code is called, or read.
    fn read(&mut self, n: Node<'t>) -> Option<Visit> {
        if self.skip.contains(&n.id()) {
            return Some(Visit::Skip);
        }
        if self.asserted.contains(&n.id()) {
            self.asserts_to = n.end_byte();
        }
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "type"
            | "type_annotation"
            | "type_arguments"
            | "import_statement"
            | "import_from_statement" => return Some(Visit::Skip),
            "call" | "call_expression" | "new_expression" => self.call(n)?,
            "function_definition" | "function_declaration" | "class_definition" => {
                let name = field("name")?;
                self.functions.insert(self.text(name));
                // `def got(): return service.get(1)`
                if field("body").is_some_and(|b| self.has_own(b)) {
                    self.given.insert(self.text(name));
                }
                self.skip.insert(name.id());
            }
            "class_declaration" => self.alone = false,
            "keyword_argument" => self.skip.extend(field("name").map(|n| n.id())),
            "assignment"
            | "assignment_expression"
            | "variable_declarator"
            | "named_expression"
            | "for_statement"
            | "for_in_statement"
            | "for_in_clause" => {
                let to = field("left").or_else(|| field("name"))?;
                let from = field("right").or_else(|| field("value"));
                self.sets(to, from);
            }
            "as_pattern" => self.sets(field("alias")?, n.named_child(0)),
            "attribute" | "member_expression" => return self.member(n),
            "identifier" => {
                let name = self.text(n);
                if self.is_code(name) && !self.names.is_own(n) {
                    is_class(name).then_some(())?;
                    self.alone = false;
                }
                self.alone &= !self.names.is_made(n);
            }
            _ => {}
        }
        Some(Visit::Descend)
    }

    /// `to = from`: a member that is set is not read.
    fn sets(&mut self, to: Node<'t>, from: Option<Node<'t>>) {
        if member_of(to).is_some() {
            self.skip.insert(to.id());
            // `api.send = vi.fn()` runs nothing, `api.limit = 3` a setter.
            let made = from.and_then(|f| f.child_by_field_name("function"));
            self.alone &= made.is_some_and(|f| self.is_tool(f));
            // `seen.order = api.get(1)`
            let of = self.text(self.base(to));
            if !self.is_code(of) && from.is_some_and(|f| self.has_own(f)) {
                self.given.insert(of);
            }
            // `self.patcher = patch(…)`
            if self.names.is_made(to) && from.is_some_and(|f| self.is_written_out(f)) {
                self.data.insert(self.text(to));
            }
            return;
        }
        let Some(from) = from else { return };
        let is_function = matches!(from.kind(), "lambda" | "arrow_function");
        let (own, data) = (self.has_own(from), self.is_written_out(from));
        preorder(to, |c, _| {
            if member_of(c).is_some() {
                return Visit::Skip;
            }
            if c.kind().ends_with("identifier") || c.kind().ends_with("identifier_pattern") {
                let name = self.text(c);
                // What it held is gone.
                self.given.remove(name);
                self.data.remove(name);
                self.made.remove(name);
                if is_function && own {
                    self.given.insert(name);
                }
                let of = match () {
                    _ if is_function => &mut self.functions,
                    _ if own => &mut self.given,
                    _ if data => &mut self.data,
                    _ => &mut self.made,
                };
                of.insert(name);
            }
            Visit::Descend
        });
    }

    fn call(&mut self, n: Node<'t>) -> Option<()> {
        let callee =
            super::helpers::js_callee(n).or_else(|| n.child_by_field_name("constructor"))?;
        // `getattr(order, "pay")()`
        let is_named = !matches!(callee.kind(), "call" | "call_expression");
        is_named.then_some(())?;
        let has_callbacks = self.callbacks(n, callee);
        let member = member_of(callee);
        let name = self.text(member.unwrap_or(callee));
        self.alone &= n.kind() != "new_expression";
        if member.is_none() && self.functions.contains(name) {
            self.alone = false;
        } else if self.is_of_a_mock(callee) {
        } else if self.names.is_replaced(callee) {
            self.calls = true;
        } else if !self.is_tool(callee) {
            self.alone = false;
            self.calls_code |= !is_class(name) && !self.is_foreign(callee, has_callbacks);
            (!self.calls_code).then_some(())?;
        }
        match member {
            Some(_) => self.called.insert(callee.id()),
            None => self.skip.insert(callee.id()),
        };
        // `patch.object(service, "get")`, `vi.spyOn(api, "get")`
        if matches!(
            name,
            "object" | "setattr" | "spyOn" | "method" | "mocked" | "multiple"
        ) {
            let on = n.child_by_field_name("arguments")?.named_child(0)?;
            self.alone &= on.kind() == "identifier" || self.names.is_own(on);
            self.skip.insert(on.id());
        }
        Some(())
    }

    /// `rows.map(…)`: a method that the project has none of, and not of a
    /// module of it. One of a list too if it is given a function there.
    fn is_foreign(&self, callee: Node<'t>, has_callbacks: bool) -> bool {
        self.ends(callee).is_some_and(|(name, of)| {
            let known = of.kind() != "identifier" || self.names.is_own(of);
            !self.names.is_made(of)
                && (known || !self.is_code(self.text(of)))
                && (has_callbacks || !(self.defines)(name))
        })
    }

    /// The `o` of `rows.map((o) => o.net)` is of what a stand-in gave; whether
    /// there is one.
    fn callbacks(&mut self, call: Node<'t>, callee: Node<'t>) -> bool {
        let args = call.child_by_field_name("arguments");
        let args = args.map(super::shapes::children).unwrap_or_default();
        let (functions, others): (Vec<_>, Vec<_>) = args.into_iter().partition(|a| {
            matches!(
                a.kind(),
                "arrow_function" | "function_expression" | "lambda"
            )
        });
        if functions.is_empty() {
            return false;
        }
        let own = others
            .into_iter()
            .chain([callee])
            .find(|n| self.has_own(*n));
        for f in functions.into_iter().filter(|_| own.is_some()) {
            let of = f.child_by_field_name("parameters");
            if let Some(of) = of.or_else(|| f.child_by_field_name("parameter")) {
                self.sets(of, own);
            }
        }
        own.is_some()
    }

    /// `result.items`, `service.repo.find`: from its last name to its first.
    fn member(&mut self, n: Node<'t>) -> Option<Visit> {
        let mut of = n;
        let mut of_class = self.called.contains(&n.id());
        for _ in 0..LINKS {
            if self.names.is_own(of) {
                return Some(Visit::Skip);
            }
            if self.names.is_made(of) {
                break;
            }
            let Some(member) = member_of(of) else { break };
            self.skip.insert(member.id());
            of_class |= is_class(self.text(member));
            of = of.child_by_field_name("object")?;
        }
        let made = self.names.is_made(of);
        if member_of(of).is_some() && !made {
            // A longer one than is read.
            return None;
        }
        if of.kind() != "identifier" && !made {
            self.alone &= self.names.is_tool(n) || self.is_of_a_mock(n);
            return Some(Visit::Descend);
        }
        let name = self.text(of);
        // `Status.PAID`, `models.Order`
        let known = of_class || is_class(name) || !self.is_code(name);
        // `Thread(target=order.pay)`, and a property that is read by itself.
        let made = made && of.id() != n.id();
        let runs = (made || self.made.contains(name))
            && !self.called.contains(&n.id())
            && n.end_byte() > self.asserts_to;
        let known = known && !runs;
        known.then_some(())?;
        self.alone &= self.given.contains(name) || self.names.is_tool(n);
        Some(Visit::Skip)
    }
}
