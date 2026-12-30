//! Python and Ruby: tests whose name means something else once the file is
//! read, so that a runner, which looks a test up by its name, never runs them.
//!
//! The rule: in the scope that a test (or its class) is defined in, a plain
//! statement at the same level (a second `def` or class, an assignment, an
//! import, `del`, `alias_method`) that gives its name another meaning replaces
//! it. The arms of one `if` or `try` do not replace each other. What a call
//! makes of the old value (`test_x = slow(test_x)`) is that test, as it is
//! under a decorator, unless this file has the function and it does not name
//! what it is given.
//!
//! All else that has the name as a target or as a text is a doubt: a binding
//! under a condition or in a loop, the old value kept somewhere,
//! `globals()["test_x"]`, a star import. Then there is no finding, and the
//! test alone earns its requirement no more than `traced`.

use super::inert::{Span, named, short, span, words};
use super::node_text;
use crate::dataflow::assertion::{Family, truth};
use crate::walk::preorder_with;
use std::collections::{BTreeMap, HashMap, HashSet};
use tree_sitter::Node;

/// The lines of the tests that something replaces, and of what does.
#[derive(Default)]
pub(super) struct Rebound {
    pub surely: BTreeMap<usize, usize>,
    pub perhaps: BTreeMap<usize, usize>,
}

/// Code that a condition, a loop or an error decides about.
#[derive(Default)]
struct Block {
    /// The arms around it, from without: of which statement, and which.
    path: Vec<(usize, usize)>,
    never: bool,
}

/// How deep blocks are told apart, and how many alternatives of a name.
const MOST: usize = 64;

/// Whether `later` runs where `first` did, `None` when it cannot be told.
fn runs(first: &Block, later: &Block) -> Option<bool> {
    let (before, behind) = (&first.path, &later.path);
    let same = before
        .iter()
        .zip(behind)
        .take_while(|(a, b)| a == b)
        .count();
    let other = before.get(same).zip(behind.get(same));
    match other.is_some_and(|(a, b)| a.0 == b.0) || later.never {
        true => Some(false),
        false => (same == behind.len()).then_some(true),
    }
}

/// A plain statement that gives a name a meaning.
#[derive(Default)]
struct Bind<'s> {
    scope: usize,
    name: &'s str,
    block: usize,
    at: Span,
    line: usize,
    /// Where the old meaning may be named to make the new one.
    value: Span,
    /// The new one is the old one, given to a call or extended.
    made_of_it: bool,
    /// A test may be defined here; and no decorator may keep it elsewhere.
    def: Option<bool>,
    /// The scope that a class opens.
    class: Option<usize>,
}

#[derive(Clone, Copy, Default)]
struct At {
    /// `None` in a function: what it binds is its own.
    scope: Option<usize>,
    block: usize,
    /// Of the definition that is read next: where its decorators start, and
    /// whether they are of a library that keeps no function.
    decorated: Option<(usize, bool)>,
    /// In what sets names by their text, or only reads them.
    by_text: Option<bool>,
}

#[derive(Default)]
struct Reading<'s> {
    source: &'s str,
    ruby: bool,
    blocks: Vec<Block>,
    /// The blocks that nodes yet to be read open.
    arms: HashMap<usize, usize>,
    /// Classes by the scope they are in and their name.
    classes: HashMap<(usize, &'s str), usize>,
    scopes: usize,
    binds: Vec<Bind<'s>>,
    /// The names that a function or class was defined under so far.
    known: HashSet<&'s str>,
    /// The functions of the file itself that do not name what they are given.
    drops: HashSet<&'s str>,
    /// Where names are read, and where they are bound.
    uses: HashMap<&'s str, Vec<usize>>,
    targets: HashSet<usize>,
    /// Names that something else may bind; from where on in the file, and its
    /// line.
    doubts: Vec<(&'s str, usize, usize)>,
    star: Option<(usize, usize)>,
}

fn part<'s>(n: Node<'_>, field: &str, source: &'s str) -> &'s str {
    let part = n.child_by_field_name(field);
    part.map_or("", |p| node_text(p, source))
}

fn line(n: Node<'_>) -> usize {
    n.start_position().row + 1
}

impl<'s> Reading<'s> {
    fn open(&mut self, parent: usize, arm: Option<(usize, usize)>, never: bool) -> usize {
        let own = self.blocks.len();
        let around = &self.blocks[parent];
        let mut path = around.path.clone();
        path.truncate(MOST);
        path.push(arm.filter(|_| path.len() < MOST).unwrap_or((own, 0)));
        let never = never || around.never;
        self.blocks.push(Block { path, never });
        own
    }

    /// Notes which children of a statement run only under a condition.
    fn branch(&mut self, n: Node<'s>, block: usize) {
        let family = [Family::Python, Family::Ruby][usize::from(self.ruby)];
        let holds = n.child_by_field_name("condition").and_then(|c| {
            let text = short(c, self.source)?;
            let sides = text.split_once("==").map(|(a, b)| (a.trim(), b.trim()));
            let main = |s: &str| matches!(s, "\"__main__\"" | "'__main__'");
            // Not so for a runner, which imports the file.
            if text == "TYPE_CHECKING"
                || sides
                    .is_some_and(|(a, b)| a == "__name__" && main(b) || b == "__name__" && main(a))
            {
                return Some(false);
            }
            truth(family, text).map(|t| t != n.kind().starts_with("unless"))
        });
        let kind = n.kind();
        let others = "else else_clause elif_clause elsif except_clause except_group_clause rescue when in_clause";
        for (i, c) in named(n).into_iter().enumerate() {
            let first = matches!(c.kind(), "block" | "then" | "do") || kind.ends_with("_modifier");
            let arm = match c.kind() {
                _ if first && holds == Some(true) => continue,
                _ if first => Some(0),
                // It runs behind the code, and not instead of it.
                "else_clause" if kind == "try_statement" => Some(0),
                "finally_clause" | "ensure" => None,
                other if words(others).any(|k| k == other) => Some(i + 1),
                _ => continue,
            };
            let own = self.open(block, arm.map(|i| (n.id(), i)), holds == Some(!first));
            self.arms.insert(c.id(), own);
        }
    }

    /// Notes that something may give `name` another meaning: in a function,
    /// whenever that is called.
    fn doubt(&mut self, name: &'s str, by: Node<'s>, at: &At) {
        if !self.blocks[at.block].never {
            let from = at.scope.map_or(usize::MAX, |_| by.start_byte());
            self.doubts.push((name, from, line(by)));
        }
    }

    /// Whether `callee` may leave out what it is given.
    fn drops_it(&self, callee: Node<'s>) -> bool {
        match callee.kind() {
            "identifier" => self.drops.contains(node_text(callee, self.source)),
            kind => !matches!(kind, "attribute" | "call"),
        }
    }

    /// Notes that `target`, a name or several, gets another meaning in the
    /// statement `by`, made of what `value` says; plainly, or in a form that
    /// may not do so.
    fn bind(
        &mut self,
        target: Node<'s>,
        by: Node<'s>,
        value: Option<Node<'s>>,
        plain: bool,
        at: &At,
    ) {
        let source = self.source;
        let mut open = vec![target];
        while let Some(t) = open.pop() {
            let text = node_text(t, source);
            let (scope, name) = match t.kind() {
                "identifier" | "constant" => (at.scope, text),
                "simple_symbol" => (at.scope, text.trim_start_matches(':')),
                "string" => (at.scope, text.trim_matches(['"', '\''])),
                "attribute" => {
                    let of = part(t, "object", source);
                    let name = part(t, "attribute", source);
                    let class = at.scope.and_then(|s| self.classes.get(&(s, of)).copied());
                    // `TestX.test_y = …`; and `module.test_x = …`
                    if class.is_none() && of != "self" {
                        let code = name == "__code__";
                        self.doubt(if code { of } else { name }, by, at);
                    }
                    (class, name)
                }
                "subscript" => {
                    for key in named(t).into_iter().filter(|k| k.kind() == "string") {
                        self.doubt(node_text(key, source).trim_matches(['"', '\'']), by, at);
                    }
                    continue;
                }
                _ => {
                    open.extend(named(t));
                    continue;
                }
            };
            let Some(scope) = scope.filter(|_| self.known.contains(name)) else {
                continue;
            };
            self.targets.insert(t.start_byte());
            if !plain {
                self.doubt(name, by, at);
                continue;
            }
            let call = value.filter(|v| v.kind() == "call");
            let given = call.and_then(|v| v.child_by_field_name("arguments"));
            let named_there = given.is_some_and(|g| {
                let all = named(g);
                let mut all = all.iter().take(MOST);
                all.any(|a| short(*a, source) == Some(text))
            });
            let callee = call.and_then(|v| v.child_by_field_name("function"));
            let made_of_it = named_there && callee.is_some_and(|f| !self.drops_it(f))
                || value.is_some_and(|v| v != t && short(v, source) == Some(text));
            self.binds.push(Bind {
                scope,
                name,
                block: at.block,
                at: span(by),
                line: line(by),
                value: value.map_or((0, 0), span),
                made_of_it,
                ..Bind::default()
            });
        }
    }

    /// Notes a function or a class, and gives the scope of the latter.
    fn define(&mut self, n: Node<'s>, at: &At) -> Option<usize> {
        let source = self.source;
        let name = n.child_by_field_name("name")?;
        self.targets.insert(name.start_byte());
        let name = node_text(name, source);
        if at.by_text == Some(true) {
            self.doubt(name, n, at);
        }
        let scope = at.scope?;
        let is_class = n.child_by_field_name("body").is_some()
            && matches!(n.kind(), "class_definition" | "class" | "module");
        let (from, plain) = at.decorated.unwrap_or((n.start_byte(), true));
        let class = is_class.then(|| {
            // In Ruby the second adds to the first.
            let old = self.classes.get(&(scope, name)).filter(|_| self.ruby);
            old.copied().unwrap_or_else(|| {
                self.scopes += 1;
                self.classes.insert((scope, name), self.scopes);
                self.scopes
            })
        });
        self.known.insert(name);
        if is_class && self.ruby {
            return class;
        }
        // `class TestX(TestX)` still runs what it inherits.
        let bases = n.child_by_field_name("superclasses");
        self.binds.push(Bind {
            scope,
            name,
            block: at.block,
            at: span(n),
            line: line(n),
            value: (from, bases.map_or(n.start_byte(), |b| b.end_byte())),
            made_of_it: bases.is_some_and(|b| words(node_text(b, source)).any(|w| w == name)),
            def: Some(plain),
            class,
        });
        class
    }

    fn read_python(&mut self, n: Node<'s>, at: &mut At) {
        let source = self.source;
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "decorated_definition" => {
                let mut plain = true;
                for d in named(n).into_iter().filter(|d| d.kind() == "decorator") {
                    // Another library's decorator may keep the function.
                    let text = crate::dataflow::helpers::python_decorator(d, source);
                    let known = "pytest mock patch unittest given settings hypothesis";
                    let of = words(text).next().unwrap_or("");
                    plain &= words(known).any(|k| k == of);
                    let by = d.named_child(0).filter(|b| b.kind() == "identifier");
                    let name = field("definition").and_then(|f| f.child_by_field_name("name"));
                    if let (Some(by), Some(name)) = (by, name)
                        && self.drops_it(by)
                    {
                        let inside = At { scope: None, ..*at };
                        self.doubt(node_text(name, source), d, &inside);
                    }
                }
                at.decorated = Some((n.start_byte(), plain));
                return;
            }
            // Marks and checks name a test and leave it alone.
            "decorator" | "assert_statement" => at.by_text = Some(false),
            "class_definition" => at.scope = self.define(n, at),
            "function_definition" => {
                self.define(n, at);
                let given: HashSet<&str> = words(part(n, "parameters", source)).collect();
                if at.scope == Some(0) && !words(part(n, "body", source)).any(|w| given.contains(w))
                {
                    self.drops.insert(part(n, "name", source));
                }
                if let Some(body) = field("body") {
                    self.arms.insert(body.id(), usize::MAX);
                }
            }
            "assignment" => {
                if let (Some(left), value @ Some(_)) = (field("left"), field("right")) {
                    self.bind(left, n, value, true, at);
                    if short(left, source) == Some("__all__") {
                        at.by_text = Some(false);
                    }
                }
            }
            "delete_statement" => self.bind(n, n, None, true, at),
            "augmented_assignment" | "for_statement" | "type_alias_statement" => {
                if let Some(left) = field("left") {
                    self.bind(left, n, None, false, at);
                }
                if n.kind() == "for_statement" {
                    self.branch(n, at.block);
                }
            }
            "named_expression" | "as_pattern" => {
                if let Some(name) = field("name").or(field("alias")) {
                    self.bind(name, n, None, false, at);
                }
            }
            "case_clause" => {
                for c in named(n).into_iter().filter(|c| c.kind() == "case_pattern") {
                    self.bind(c, n, None, false, at);
                }
                at.block = self.open(at.block, Some((at.block, n.id())), false);
            }
            "import_statement" | "import_from_statement" => {
                let mut w = n.walk();
                let names: Vec<_> = n.children_by_field_name("name", &mut w).collect();
                for name in names {
                    let own = name.child_by_field_name("alias");
                    // `import a.b` binds `a`.
                    let own = own.or(name.named_child(0)).unwrap_or(name);
                    self.bind(own, n, None, true, at);
                }
                if named(n).iter().any(|c| c.kind() == "wildcard_import")
                    && at.scope.is_some()
                    && !self.blocks[at.block].never
                {
                    self.star = Some((n.start_byte(), line(n)));
                }
            }
            "global_statement" => {
                for name in named(n) {
                    self.doubt(node_text(name, source), n, at);
                }
            }
            "call" => {
                let f = field("function");
                let f = f.map(|f| f.child_by_field_name("attribute").unwrap_or(f));
                self.set_by_text(n, f.map_or("", |f| node_text(f, source)), at);
            }
            "keyword_argument" if at.by_text == Some(true) => {
                if let Some(name) = field("name") {
                    self.doubt(node_text(name, source), n, at);
                }
            }
            "if_statement" | "while_statement" | "try_statement" | "match_statement"
            | "with_statement" => self.branch(n, at.block),
            _ => {}
        }
        at.decorated = None;
    }

    /// Notes a call that can set a name by its text, wherever it stands.
    fn set_by_text(&mut self, call: Node<'s>, method: &str, at: &mut At) {
        let sets = if self.ruby {
            "define_method alias_method remove_method undef_method send public_send class_eval class_exec module_eval instance_eval prepend"
        } else {
            "setattr delattr exec update setdefault pop __setitem__ __delitem__ setitem"
        };
        if at.by_text.is_some() || !words(sets).any(|m| m == method) {
            return;
        }
        at.by_text = Some(true);
        if let Some(code) = call.child_by_field_name("arguments")
            && (method == "exec" || method.ends_with("_eval"))
        {
            for name in words(node_text(code, self.source)) {
                self.doubt(name, call, at);
            }
        }
    }

    fn read_ruby(&mut self, n: Node<'s>, at: &mut At) {
        let source = self.source;
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "class" | "module" if n.is_named() => at.scope = self.define(n, at),
            "method" => {
                self.define(n, at);
                at.scope = None;
            }
            "singleton_method" | "singleton_class" | "lambda" => at.scope = None,
            // `describe "…" do`: a class of its own.
            "do_block" | "block" => {
                self.scopes += 1;
                at.scope = at.scope.map(|_| self.scopes);
                at.block = 0;
            }
            "alias" => {
                if let Some(name) = field("name") {
                    self.bind(name, n, field("alias"), true, at);
                }
                at.by_text = Some(false);
            }
            "undef" => self.bind(n, n, None, true, at),
            "call" => {
                let method = part(n, "method", source);
                let given = field("arguments").map(named).unwrap_or_default();
                let all = match method {
                    "alias_method" | "define_method" => 1,
                    "remove_method" | "undef_method" | "attr_reader" | "attr_accessor" => {
                        given.len()
                    }
                    _ => 0,
                };
                if all > 0
                    && at.scope.is_some()
                    && field("receiver").is_none_or(|r| node_text(r, source) == "self")
                {
                    for name in given.iter().take(all) {
                        let value = given.get(1).filter(|_| all == 1).copied();
                        self.bind(*name, n, value, true, at);
                    }
                    if method == "alias_method" {
                        at.by_text = Some(false);
                    }
                } else {
                    self.set_by_text(n, method, at);
                }
            }
            "if" | "unless" | "elsif" | "while" | "until" | "case" | "begin" | "body_statement"
            | "if_modifier" | "unless_modifier"
                if n.is_named() =>
            {
                self.branch(n, at.block);
            }
            _ => {}
        }
    }

    /// A name or a text that nothing else has read.
    fn leaf(&mut self, n: Node<'s>, at: &At) {
        let symbol = n.kind() == "simple_symbol";
        let name = node_text(n, self.source).trim_start_matches(':');
        if self.targets.contains(&n.start_byte()) {
            return;
        }
        if at.scope.is_some()
            && (symbol || matches!(n.kind(), "identifier" | "constant"))
            && self.known.contains(name)
        {
            self.uses.entry(name).or_default().push(n.start_byte());
        }
        if (symbol || n.kind() == "string_content")
            && at.by_text.unwrap_or(at.scope.is_some())
            && name.len() < MOST * 4
        {
            self.doubt(name, n, at);
        }
    }

    /// Goes through what was read, in the order of the file.
    fn settle(self) -> Rebound {
        let mut out = Rebound::default();
        let mut alive: Alive<'_, 's> = BTreeMap::new();
        let named_in = |name: &str, from: usize, to: usize| {
            self.uses.get(name).is_some_and(|at| {
                let first = at.partition_point(|&p| p < from);
                at.get(first).is_some_and(|&p| p < to)
            })
        };
        for b in &self.binds {
            let mut hit = Vec::new();
            let defs = alive.entry((b.scope, b.name)).or_default();
            defs.retain(|d| {
                let runs = runs(&self.blocks[d.block], &self.blocks[b.block]);
                if runs == Some(false) || b.made_of_it || b.def.is_some() && d.def != Some(true) {
                    return true;
                }
                let sure = runs == Some(true)
                    && !named_in(b.name, b.value.0, b.value.1)
                    && !named_in(b.name, d.at.1, b.at.0);
                hit.push((*d, sure));
                !sure
            });
            if b.def.is_some() {
                // More alternatives than anybody writes: the first is let go.
                if defs.len() >= MOST {
                    hit.push((defs.remove(0), false));
                }
                defs.push(b);
            }
            for (d, sure) in hit {
                out.note(d, sure, b.line, &alive);
            }
        }
        let mut doubts: HashMap<&str, (usize, usize)> = HashMap::new();
        for (name, from, line) in &self.doubts {
            let last = doubts.entry(name).or_insert((*from, *line));
            *last = (*last).max((*from, *line));
        }
        for ((_, name), defs) in &alive {
            for d in defs {
                let all = doubts.get(name).copied().into_iter().chain(self.star);
                if let Some((_, by)) = all.filter(|(from, _)| *from >= d.at.1).max() {
                    out.note(d, false, by, &alive);
                }
            }
        }
        out
    }
}

/// The definitions so far, by their scope and name.
type Alive<'b, 's> = BTreeMap<(usize, &'s str), Vec<&'b Bind<'s>>>;

impl Rebound {
    /// Notes what the line `by` does to a definition, and to all in it.
    fn note(&mut self, d: &Bind<'_>, sure: bool, by: usize, alive: &Alive<'_, '_>) {
        let mut open = vec![d];
        while let Some(d) = open.pop() {
            let lines = match sure {
                true => &mut self.surely,
                false => &mut self.perhaps,
            };
            if lines.contains_key(&d.line) {
                continue;
            }
            lines.insert(d.line, by);
            if let Some(class) = d.class {
                let held = alive.range((class, "")..(class + 1, ""));
                open.extend(held.flat_map(|(_, defs)| defs));
            }
        }
    }
}

/// Reads a file of Python or Ruby.
pub(super) fn rebound(root: Node<'_>, source: &str, ruby: bool) -> Rebound {
    let mut r = Reading {
        source,
        ruby,
        blocks: vec![Block::default()],
        ..Reading::default()
    };
    let top = At {
        scope: Some(0),
        ..At::default()
    };
    preorder_with(root, top, |n, at| {
        let mut at = *at;
        match r.arms.remove(&n.id()) {
            Some(usize::MAX) => at.scope = None,
            Some(block) => at.block = block,
            None => {}
        }
        if n.child_count() == 0 {
            r.leaf(n, &at);
            return None;
        }
        match ruby {
            true => r.read_ruby(n, &mut at),
            false => r.read_python(n, &mut at),
        }
        Some(at)
    });
    r.settle()
}
