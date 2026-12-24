//! Which `throw new AssertionError(…)` is a check: one that a condition on
//! what the helper was given decides (`if (got != 100) throw …`). A helper
//! that reads a fixture throws the same error in its `catch`, and a `switch`
//! throws it in its `default:`; neither checks anything about the code under
//! test. Java, Kotlin, C# and JavaScript, where a plain `Error` is thrown for
//! the same (see [`Guards::compares`]).

use super::node_text;
use crate::walk::{Links, Visit, fact, preorder};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

pub(crate) struct Guards<'t, 's> {
    links: Links<'t>,
    source: &'s str,
    csharp: bool,
    /// By function, block or condition: read once for all of its throws.
    functions: RefCell<HashMap<usize, Option<HashSet<&'s str>>>>,
    left: RefCell<HashMap<usize, (usize, Option<bool>)>>,
    /// The conditions that compare two values.
    compared: RefCell<HashMap<(usize, bool), bool>>,
    judged: RefCell<HashMap<usize, bool>>,
    climbed: RefCell<HashMap<usize, bool>>,
}

fn is_function(kind: &str) -> bool {
    matches!(
        kind,
        "method_declaration"
            | "constructor_declaration"
            | "function_declaration"
            | "local_function_statement"
            | "secondary_constructor"
            | "accessor_declaration"
            | "getter"
            | "setter"
            | "compact_constructor_declaration"
            | "static_initializer"
            | "arrow_function"
            | "function_expression"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
            | "class_body"
            | "enum_body"
    )
}

fn is_lambda(kind: &str) -> bool {
    matches!(
        kind,
        "lambda_expression"
            | "lambda_literal"
            | "anonymous_function"
            | "anonymous_method_expression"
    )
}

/// How far up a throw's condition is looked for, and how far down a block.
const DEPTH: usize = 64;

/// What a call of the environment starts with: whether a fixture is there
/// says nothing about the code under test.
const ENVIRONMENT: &[&str] = &[
    "System.",
    "Thread.",
    "Runtime.",
    "Environment.",
    "getResource",
    "GetManifestResource",
    "Class.forName",
    "Locale.",
    "process.",
    "fs.",
    "path.",
];

/// Classes of the platforms: what they say is not about the code under test.
const LIBRARY: &[&str] = &[
    "Arrays",
    "Assembly",
    "Boolean",
    "Class",
    "Collections",
    "Console",
    "Convert",
    "Directory",
    "Duration",
    "Enumerable",
    "File",
    "Files",
    "Instant",
    "Integer",
    "LocalDate",
    "Long",
    "Math",
    "Objects",
    "Path",
    "Paths",
    "Pattern",
    "Regex",
    "String",
    "TimeUnit",
    "AssertionFailedError",
    "XunitException",
    "AssertFailedException",
    "AssertionException",
    "ComparisonFailure",
    "MultipleFailuresError",
];

impl<'t, 's> Guards<'t, 's> {
    pub fn new(root: Node<'t>, source: &'s str) -> Self {
        Self {
            links: Links::new(root),
            source,
            // Java's root is a `program`, Kotlin's a `source_file`.
            csharp: root.kind() == "compilation_unit",
            functions: RefCell::default(),
            left: RefCell::default(),
            judged: RefCell::default(),
            compared: RefCell::default(),
            climbed: RefCell::default(),
        }
    }

    fn text(&self, n: Node<'t>) -> &'s str {
        node_text(n, self.source).trim()
    }

    /// Whether a `throw` checks what its function was given.
    pub fn checks(&self, throw: Node<'t>) -> bool {
        // What went wrong in a `catch` is that a fixture could not be read.
        let is_catch = |n: Node<'t>| matches!(n.kind(), "catch_clause" | "catch_block");
        let Some(function) = self
            .links
            .nearest(fact::THROW_SCOPE, throw, |p| {
                is_function(p.kind()) || is_catch(p)
            })
            .filter(|p| !is_catch(*p))
        else {
            return false;
        };
        // What it is given and works out from that; nothing for one whose
        // throw is no check in any case.
        self.functions
            .borrow_mut()
            .entry(function.id())
            .or_insert_with(|| self.given(function));
        let functions = self.functions.borrow();
        let Some(Some(given)) = functions.get(&function.id()) else {
            return false;
        };
        // What is found at one is found from all below it.
        let mut climbed = vec![throw.id()];
        let mut child = throw;
        let mut answer = false;
        for p in self.links.ancestors(throw) {
            if p.id() == function.id() {
                break;
            }
            if let Some(known) = self.climbed.borrow().get(&child.id()) {
                answer = *known;
                break;
            }
            if let Some(said) = self.at(p, child, given) {
                answer = said;
                break;
            }
            child = p;
            climbed.push(p.id());
        }
        self.climbed
            .borrow_mut()
            .extend(climbed.into_iter().map(|n| (n, answer)));
        answer
    }

    /// JavaScript: whether what decides about a `throw` compares two values.
    /// A plain `Error` is also how a function refuses an argument it cannot
    /// work with: `if (!db) throw new Error("no database")`, and `if (mode
    /// !== "fast")`, but in one that is called a check.
    pub fn compares(&self, throw: Node<'t>) -> bool {
        let mut child = throw;
        let mut decides: Option<Node<'t>> = None;
        for p in self.links.ancestors(throw).take(DEPTH) {
            if is_function(p.kind()) {
                let Some(c) = decides else { return false };
                if self.is_lost(p) {
                    return false;
                }
                let key = (c.id(), self.is_named_check(p));
                if let Some(known) = self.compared.borrow().get(&key) {
                    return *known;
                }
                let answer = self.is_comparison(c, key.1);
                self.compared.borrow_mut().insert(key, answer);
                return answer;
            }
            if decides.is_none() {
                decides = matches!(p.kind(), "if_statement" | "ternary_expression")
                    .then(|| p.child_by_field_name("condition"))
                    .flatten()
                    .filter(|c| c.id() != child.id());
            }
            // `if (a === b) return; throw …`
            if decides.is_none() && p.kind() == "statement_block" {
                let mut w = p.walk();
                decides = p
                    .named_children(&mut w)
                    .take(DEPTH)
                    .take_while(|c| c.id() != child.id())
                    .filter(|c| c.kind() == "if_statement")
                    .filter_map(|c| c.child_by_field_name("condition"))
                    .last();
            }
            child = p;
        }
        false
    }

    /// Whether what a function throws may reach nobody: it is run by a timer,
    /// or by a promise that is not awaited there. One that is returned is
    /// for the caller to await, which is not looked at.
    fn is_lost(&self, function: Node<'t>) -> bool {
        let given = self
            .links
            .parent(function)
            .filter(|a| a.kind() == "arguments");
        let Some(call) = given.and_then(|a| self.links.parent(a)) else {
            return false;
        };
        let callee = call
            .child_by_field_name("function")
            .or_else(|| call.child_by_field_name("constructor"))
            .map_or("", |f| self.text(f));
        match callee.rsplit('.').next().unwrap_or(callee) {
            "setTimeout"
            | "setImmediate"
            | "setInterval"
            | "queueMicrotask"
            | "nextTick"
            | "requestAnimationFrame" => true,
            "then" | "catch" | "finally" | "Promise" => {
                // To the end of the chain.
                let mut above = self.links.ancestors(call).take(DEPTH);
                above
                    .find(|p| !matches!(p.kind(), "member_expression" | "call_expression"))
                    .is_none_or(|p| p.kind() != "await_expression")
            }
            _ => false,
        }
    }

    /// `assertPaid(status)`, `const isPaid = (status) => …`
    fn is_named_check(&self, function: Node<'t>) -> bool {
        let name = function.child_by_field_name("name").or_else(|| {
            let p = self.links.parent(function)?;
            p.child_by_field_name("name")
                .or_else(|| p.child_by_field_name("key"))
                .or_else(|| p.child_by_field_name("left"))
        });
        let name = name.map_or("", |n| self.text(n));
        let name = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
        [
            "assert", "check", "ensure", "equal", "expect", "is", "must", "same", "should",
            "verify",
        ]
        .iter()
        .any(|w| name.starts_with(w))
    }

    fn is_comparison(&self, condition: Node<'t>, is_check: bool) -> bool {
        let literal = |n: Node<'_>| {
            matches!(
                n.kind(),
                "number" | "string" | "true" | "false" | "null" | "undefined" | "unary_expression"
            ) || self.text(n) == "undefined"
        };
        // `typeof a`, `null`: whether there is something, and of what kind.
        let idle = |n: Node<'_>| {
            let t = self.text(n);
            matches!(t, "null" | "undefined")
                || t.starts_with("typeof")
                || t.starts_with("arguments")
        };
        let mut found = false;
        preorder(condition, |n, _| {
            found |= match n.kind() {
                "binary_expression" => {
                    let part = |name: &str| n.child_by_field_name(name);
                    let operator = part("operator").map_or("", |o| self.text(o));
                    let equality = matches!(operator, "===" | "!==" | "==" | "!=");
                    let order = matches!(operator, "<" | ">" | "<=" | ">=");
                    match (part("left"), part("right")) {
                        // `a !== a`
                        (Some(l), Some(r)) if self.text(l) == self.text(r) => false,
                        (Some(l), Some(r)) if (equality || order) && !idle(l) && !idle(r) => {
                            let property =
                                |o: Node<'_>| is_check || (equality && o.kind() != "identifier");
                            match (literal(l), literal(r)) {
                                (true, true) => false,
                                (true, false) => property(r),
                                (false, true) => property(l),
                                (false, false) => true,
                            }
                        }
                        _ => false,
                    }
                }
                // `isDeepStrictEqual(a, b)`, `a.equals(b)`
                "call_expression" => {
                    let given = n
                        .child_by_field_name("arguments")
                        .map_or(0, |a| a.named_child_count());
                    let method = n
                        .child_by_field_name("function")
                        .is_some_and(|f| f.kind() == "member_expression");
                    given + usize::from(method) >= 2
                }
                _ => false,
            };
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// What `p` says about a throw in its part `child`, if anything.
    fn at(&self, p: Node<'t>, child: Node<'t>, given: &HashSet<&'s str>) -> Option<bool> {
        let judge = |n: Option<Node<'t>>| n.is_some_and(|n| self.judge(n, given)).then_some(true);
        match p.kind() {
            "if_statement" | "if_expression" => {
                let condition = p.child_by_field_name("condition")?;
                if condition.id() == child.id() {
                    return None;
                }
                // The last `else` of a chain is what is left when every case
                // that is known has been asked about.
                let last_else = child.kind() != p.kind()
                    && self.is_else(p, child)
                    && self.links.parent(p).is_some_and(|g| {
                        g.kind() == p.kind() && self.is_else(g, p)
                            || g.kind() == "control_structure_body"
                                && self
                                    .links
                                    .parent(g)
                                    .is_some_and(|gg| gg.kind() == p.kind() && self.is_else(gg, g))
                    });
                if last_else {
                    return Some(false);
                }
                judge(Some(condition))
            }
            "ternary_expression" | "conditional_expression" => judge(
                p.child_by_field_name("condition")
                    .or_else(|| p.named_child(0)),
            ),
            // `got ?: throw …`, `got ?? throw …`
            "binary_expression" => judge(p.named_child(0).filter(|l| l.id() != child.id())),
            "while_statement"
            | "do_statement"
            | "for_statement"
            | "enhanced_for_statement"
            | "foreach_statement"
            | "do_while_statement" => judge(p.child_by_field_name("condition").or_else(|| {
                p.child_by_field_name("value")
                    .or_else(|| p.child_by_field_name("right"))
                    .or_else(|| {
                        let mut w = p.walk();
                        p.named_children(&mut w)
                            .take_while(|c| c.id() != child.id())
                            .last()
                    })
            })),
            "switch_block_statement_group"
            | "switch_rule"
            | "switch_section"
            | "switch_expression_arm"
            | "switch_default"
            | "when_entry" => {
                let mut w = p.walk();
                let unknown = p
                    .children(&mut w)
                    .take_while(|c| c.id() != child.id())
                    .any(|c| {
                        p.kind() == "switch_default"
                            || matches!(
                                c.kind(),
                                "default" | "else" | "default_switch_label" | "discard"
                            )
                            || (c.kind() == "switch_label" && self.text(c).starts_with("default"))
                    });
                // `when { got != 100 -> throw … }`
                let own = p.kind() == "when_entry" && judge(p.named_child(0)).is_some();
                if unknown {
                    Some(false)
                } else {
                    own.then_some(true)
                }
            }
            "switch_statement" | "switch_expression" | "when_expression" => {
                judge(p.child_by_field_name("condition").or_else(|| {
                    p.child_by_field_name("value")
                        .or_else(|| p.named_child(0))
                        .filter(|c| c.id() != child.id())
                }))
            }
            "try_statement" | "try_expression" => {
                let body = p.child_by_field_name("body").or_else(|| p.named_child(0))?;
                if body.id() != child.id() {
                    return None;
                }
                self.expects_failure(p, body, given).then_some(true)
            }
            "block" | "statement_block" | "statements" | "function_body" | "constructor_body"
            | "lambda_literal" => self.follows_return(p, child, given).then_some(true),
            _ => None,
        }
    }

    /// Whether `child` is the `else` part of `p`.
    fn is_else(&self, p: Node<'t>, child: Node<'t>) -> bool {
        if let Some(e) = p.child_by_field_name("alternative") {
            return e.id() == child.id();
        }
        let mut w = p.walk();
        p.children(&mut w)
            .take_while(|c| c.id() != child.id())
            .any(|c| c.kind() == "else")
    }

    /// `if (got == 100) return; throw …`, or a loop that returns when it has
    /// found what it was asked for.
    fn follows_return(&self, block: Node<'t>, child: Node<'t>, given: &HashSet<&'s str>) -> bool {
        let known = self.left.borrow().get(&block.id()).copied();
        let mut statements: Vec<Node<'t>> = Vec::new();
        let last = known.map(|(last, _)| last).or_else(|| {
            let mut w = block.walk();
            statements.extend(
                block
                    .named_children(&mut w)
                    .filter(|c| !c.kind().contains("comment")),
            );
            statements.last().map(Node::id)
        });
        let Some(last) = last else { return false };
        if known.is_none() {
            self.left.borrow_mut().insert(block.id(), (last, None));
        }
        // One in the middle is under a condition of its own.
        if last != child.id() {
            return false;
        }
        if let Some((_, Some(answer))) = known {
            return answer;
        }
        if statements.is_empty() {
            let mut w = block.walk();
            statements.extend(block.named_children(&mut w));
        }
        let before = &statements[..statements.len() - 1];
        let answer = before.iter().any(|s| {
            let mut returns = false;
            preorder(*s, |n, _| {
                let kind = n.kind();
                if is_lambda(kind) || is_function(kind) {
                    return Visit::Skip;
                }
                let leaves = kind == "return_statement"
                    || kind == "return_expression"
                    || kind == "jump_expression" && self.text(n).starts_with("return");
                if leaves {
                    let mut at = n;
                    for p in self.links.ancestors(n) {
                        if p.id() == block.id() {
                            break;
                        }
                        // One case of many.
                        if p.kind().starts_with("switch") || p.kind().starts_with("when") {
                            break;
                        }
                        if matches!(p.kind(), "if_statement" | "if_expression")
                            && p.child_by_field_name("condition")
                                .is_some_and(|c| c.id() != at.id() && self.judge(c, given))
                        {
                            returns = true;
                            break;
                        }
                        at = p;
                    }
                }
                if returns { Visit::Stop } else { Visit::Descend }
            });
            returns
        });
        self.left
            .borrow_mut()
            .insert(block.id(), (last, Some(answer)));
        answer
    }

    /// `try { action.run(); throw new AssertionError("no error"); } catch
    /// (PayException e) { }`: what it was given must fail.
    fn expects_failure(
        &self,
        statement: Node<'t>,
        body: Node<'t>,
        given: &HashSet<&'s str>,
    ) -> bool {
        let mut w = statement.walk();
        // Its own error would be taken for the expected one.
        let takes_all = statement.named_children(&mut w).any(|c| {
            matches!(c.kind(), "catch_clause" | "catch_block") && {
                let head = self.text(c);
                let head = head.split('{').next().unwrap_or(head);
                // C#'s `catch { }`, and its `Exception`, which every other is.
                !head.contains('(')
                    || (self.csharp && head.contains("(Exception"))
                    || ["Throwable", "Error ", "AssertionError"]
                        .iter()
                        .any(|t| head.contains(t))
            }
        });
        !takes_all && self.judge(body, given)
    }

    /// Whether `n` mentions something the function was given.
    fn judge(&self, n: Node<'t>, given: &HashSet<&'s str>) -> bool {
        if let Some(known) = self.judged.borrow().get(&n.id()) {
            return *known;
        }
        let answer = !self.asks_environment(n) && self.mentions(n, given);
        self.judged.borrow_mut().insert(n.id(), answer);
        answer
    }

    fn asks_environment(&self, n: Node<'t>) -> bool {
        let head: String = self.text(n).chars().take(400).collect();
        ENVIRONMENT.iter().any(|e| head.contains(e))
    }

    /// Whether a name is one that the code under test may be behind, if it
    /// is no local: a field, `price()`, `Pay` of `Pay.price()` and of `new
    /// Pay()`; not the `equals` of `a.equals(b)`, or `Files`.
    fn is_subject(&self, n: Node<'t>) -> bool {
        let Some(p) = self.links.parent(n) else {
            return false;
        };
        let first = p.named_child(0).is_some_and(|c| c.id() == n.id());
        let name = self.text(n);
        let class = name.starts_with(char::is_uppercase);
        let member = match p.kind() {
            "method_invocation" => p.child_by_field_name("object").is_some() && !first,
            "field_access" | "navigation_expression" | "member_access_expression" => !first,
            "variable_declarator" | "variable_declaration" | "parameter" | "formal_parameter" => {
                return false;
            }
            _ => false,
        };
        if member {
            return false;
        }
        if class {
            let used = matches!(
                p.kind(),
                "method_invocation"
                    | "field_access"
                    | "navigation_expression"
                    | "member_access_expression"
                    | "object_creation_expression"
                    | "call_expression"
            );
            return used && !LIBRARY.contains(&name) && !name.ends_with("Error");
        }
        true
    }

    fn mentions(&self, n: Node<'t>, given: &HashSet<&'s str>) -> bool {
        let mut found = false;
        preorder(n, |c, _| {
            let named = matches!(
                c.kind(),
                "identifier" | "type_identifier" | "this" | "this_expression"
            );
            found |= named && given.contains(self.text(c));
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    /// The names that hold what `function` was given, or `None` when it
    /// returns what it worked out, or stands in for another's method.
    fn given(&self, function: Node<'t>) -> Option<HashSet<&'s str>> {
        let body = function.child_by_field_name("body").or_else(|| {
            let mut w = function.walk();
            function
                .named_children(&mut w)
                .find(|c| matches!(c.kind(), "function_body" | "block"))
        })?;
        let head = self.source.get(function.start_byte()..body.start_byte())?;
        let word = |w: &str| {
            head.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|x| x == w)
        };
        // `@Override public boolean add(E e)`: a list that is never added to.
        if word("Override") || word("override") {
            return None;
        }
        // Kotlin's `fun load(): Prices = …`: its value is what it is for.
        if function.kind() == "function_declaration"
            && !super::kotlin::returns_nothing(function, self.source)
            && self.text(body).starts_with('=')
        {
            return None;
        }
        let mut given: HashSet<&'s str> = HashSet::from(["this"]);
        // Locals, and what each is given, in order.
        let mut locals: Vec<(&'s str, Node<'t>)> = Vec::new();
        let mut returned: Vec<Node<'t>> = Vec::new();
        let mut names: HashSet<&'s str> = HashSet::new();
        let mut used: Vec<&'s str> = Vec::new();
        let name_of = |n: Node<'t>| {
            n.child_by_field_name("name").or_else(|| {
                let mut w = n.walk();
                n.named_children(&mut w).find(|c| c.kind() == "identifier")
            })
        };
        let own = function.child_by_field_name("name").map(|n| n.id());
        preorder(function, |n, _| {
            let kind = n.kind();
            if n.id() != function.id() && is_function(kind) {
                return Visit::Skip;
            }
            match kind {
                // JavaScript's `(a, { b }, c = 1)`, `a => …`
                "formal_parameters" | "arrow_function" => {
                    let from = match n.child_by_field_name("parameter") {
                        Some(one) => one,
                        None if kind == "formal_parameters" => n,
                        None => return Visit::Descend,
                    };
                    preorder(from, |c, _| {
                        if matches!(
                            c.kind(),
                            "identifier" | "shorthand_property_identifier_pattern"
                        ) {
                            given.insert(self.text(c));
                        }
                        // Java's have parameters of their own kind.
                        if c.kind() == "formal_parameter" || c.kind() == "type_annotation" {
                            Visit::Skip
                        } else {
                            Visit::Descend
                        }
                    });
                }
                "formal_parameter"
                | "spread_parameter"
                | "parameter"
                | "inferred_parameters"
                | "class_parameter"
                | "implicit_parameter" => {
                    // `(a, b) -> …`, `Order order`, `order: Order`.
                    let mut w = n.walk();
                    match name_of(n) {
                        Some(name) => {
                            given.insert(self.text(name));
                        }
                        None => given.extend(
                            n.named_children(&mut w)
                                .filter_map(name_of)
                                .map(|c| self.text(c)),
                        ),
                    }
                }
                "lambda_expression" => {
                    if let Some(p) = n
                        .child_by_field_name("parameters")
                        .filter(|p| p.kind() == "identifier")
                    {
                        given.insert(self.text(p));
                    }
                }
                "lambda_parameters" => {
                    let mut w = n.walk();
                    given.extend(
                        n.named_children(&mut w)
                            .map(|c| self.text(name_of(c).unwrap_or(c))),
                    );
                }
                "lambda_literal" => {
                    given.insert("it");
                }
                "variable_declarator" | "property_declaration" => {
                    let declared = {
                        let mut w = n.walk();
                        n.named_children(&mut w)
                            .find(|c| c.kind() == "variable_declaration")
                    };
                    if let Some(name) = declared.and_then(name_of).or_else(|| name_of(n)) {
                        let count = n.named_child_count();
                        let value = n
                            .child_by_field_name("value")
                            .or_else(|| n.named_child(count.saturating_sub(1)))
                            .filter(|v| v.id() != name.id());
                        names.insert(self.text(name));
                        if let Some(v) = value {
                            locals.push((self.text(name), v));
                        }
                    }
                }
                "assignment_expression" | "assignment" => {
                    if let (Some(l), Some(r)) = (
                        n.child_by_field_name("left").or_else(|| n.named_child(0)),
                        n.child_by_field_name("right").or_else(|| n.named_child(1)),
                    ) {
                        locals.push((self.text(l), r));
                    }
                }
                "enhanced_for_statement" | "foreach_statement" | "for_statement" => {
                    let mut w = n.walk();
                    let name = n
                        .child_by_field_name("name")
                        .or_else(|| n.child_by_field_name("left"))
                        .or_else(|| {
                            n.named_children(&mut w)
                                .find(|c| c.kind() == "variable_declaration")
                                .and_then(name_of)
                        });
                    let of = n
                        .child_by_field_name("value")
                        .or_else(|| n.child_by_field_name("right"))
                        .or_else(|| n.named_child(1));
                    if let (Some(name), Some(of)) = (name, of) {
                        names.insert(self.text(name));
                        locals.push((self.text(name), of));
                    }
                }
                "return_statement" | "return_expression" => returned.extend(n.named_child(0)),
                "jump_expression" if self.text(n).starts_with("return") => {
                    returned.extend(n.named_child(0));
                }
                "identifier" | "type_identifier" if Some(n.id()) != own && self.is_subject(n) => {
                    used.push(self.text(n));
                }
                _ => {}
            }
            // A `return` in a lambda is the lambda's.
            Visit::Descend
        });
        let leaves_the_function = |r: &Node<'t>| {
            self.links
                .nearest(fact::RETURN_SCOPE, *r, |p| {
                    is_function(p.kind()) || is_lambda(p.kind())
                })
                .is_some_and(|p| p.id() == function.id())
        };
        // One that gives back what it worked out is for that: `load()`.
        // `this`, what it was given, and always `true` are not worked out.
        let mut said: HashSet<&'s str> = HashSet::new();
        let gives_back = returned.iter().filter(|r| leaves_the_function(r)).any(|r| {
            let t = self.text(*r);
            if matches!(t, "true" | "false" | "null") {
                said.insert(t);
            }
            // A yes in one place and a no in another is an answer.
            said.len() > 1
                || !(given.contains(t)
                    || matches!(t, "true" | "false" | "null" | "Unit" | "Task.CompletedTask"))
        });
        if gives_back {
            return None;
        }
        // What is neither local nor the environment's: a field, or a call of
        // the code under test.
        given.extend(used.into_iter().filter(|c| !names.contains(c)));
        for (name, _) in &locals {
            if names.contains(name) {
                given.remove(name);
            }
        }
        // To a fixed point: `int got = order.total(); int off = got - 100;`
        // is in order, but for a loop.
        for _ in 0..2 {
            for (name, value) in &locals {
                if names.contains(name)
                    && !given.contains(name)
                    && !self.asks_environment(*value)
                    && self.mentions(*value, &given)
                {
                    given.insert(name);
                }
            }
        }
        Some(given)
    }
}

/// Whether a function only stands in for a method that must not be called:
/// `@Override public boolean add(E e) { fail("not used"); return false; }`.
pub(crate) fn is_stub(body: Node<'_>, source: &str) -> bool {
    let mut n = body;
    loop {
        if matches!(
            n.kind(),
            "method_invocation" | "invocation_expression" | "call_expression"
        ) {
            let t = node_text(n, source);
            let callee = t.split(['(', '{']).next().unwrap_or("").trim();
            let failing = matches!(callee.rsplit('.').next().unwrap_or(callee), "fail" | "Fail");
            // What stands before the body: `@Override public boolean add(E e)`.
            let from = source[..body.start_byte()]
                .rfind([';', '}', '{'])
                .map_or(0, |i| i + 1);
            let head = &source[from..body.start_byte()];
            return failing
                && head
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|w| matches!(w, "Override" | "override"));
        }
        if !matches!(
            n.kind(),
            "block"
                | "statements"
                | "function_body"
                | "expression_statement"
                | "arrow_expression_clause"
        ) {
            return false;
        }
        let mut w = n.walk();
        let Some(first) = n
            .named_children(&mut w)
            .find(|c| !c.kind().contains("comment"))
        else {
            return false;
        };
        n = first;
    }
}
