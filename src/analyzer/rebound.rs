//! Python and Ruby: tests whose name means something else once the file is
//! read, so that a runner, which looks a test up by its name, never runs them.
//!
//! The rule: in the scope that a test (or its class) is defined in, a later
//! binding of its name replaces it, whatever form binds it: a second `def` or
//! class, an assignment, a loop, an import, `with … as`, `del`, `alias_method`.
//! Alternatives (`if`/`else`, `try`/`except`) do not replace each other. What
//! is made of the old value by a call (`test_x = slow(test_x)`) is that test,
//! as it is under a decorator.
//!
//! Where it cannot be told (the binding is under a condition, the old value is
//! kept somewhere first, `globals()["test_x"]`, a star import), there is no
//! finding, and the requirement says so.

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

/// Whether the code of a block runs when the file is read.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Runs {
    Always,
    Perhaps,
    Never,
}

/// A block, or an arm of an `if` or a `try`.
struct Block {
    parent: usize,
    depth: usize,
    /// The statement that it is an arm of, and which.
    arm: Option<(usize, usize)>,
    runs: Runs,
}

/// How deep blocks are told apart, and how many alternatives of a name.
const MOST: usize = 64;

/// How two blocks stand to each other: whether the code of `later` runs too
/// where that of `first` did.
fn after(blocks: &[Block], first: usize, later: usize) -> Runs {
    if blocks[first].depth > MOST || blocks[later].depth > MOST {
        return Runs::Perhaps;
    }
    let up = |from: usize| {
        std::iter::successors(Some(from), |b| (*b > 0).then(|| blocks[*b].parent)).take(MOST + 1)
    };
    let around: Vec<usize> = up(first).collect();
    let mut runs = Runs::Always;
    for b in up(later).take_while(|b| !around.contains(b)) {
        let other = |a: &usize| match (blocks[*a].arm, blocks[b].arm) {
            (Some((of, i)), Some((same, j))) => of == same && i != j,
            _ => false,
        };
        if around.iter().any(other) {
            return Runs::Never;
        }
        runs = runs.max(blocks[b].runs);
    }
    runs
}

/// Something that gives a name a meaning.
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

struct Def {
    line: usize,
    end: usize,
    block: usize,
    plain: bool,
    class: Option<usize>,
    doubted: bool,
}

#[derive(Clone, Copy)]
struct At {
    /// `None` in a function: what it binds is its own.
    scope: Option<usize>,
    block: usize,
    /// Of the definition that is read next: where its decorators start, and
    /// whether they are of a library that keeps no function.
    decorated: Option<(usize, bool)>,
    /// In a call that sets names by their text.
    by_text: bool,
}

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
    /// Where those are named, but not to give them a meaning.
    uses: HashMap<&'s str, Vec<usize>>,
    targets: HashSet<usize>,
    /// Names that something may bind by their text, or in a function; from
    /// where on in the file, and its line.
    by_text: Vec<(&'s str, usize, usize)>,
    star: Option<(usize, usize)>,
}

fn line(n: Node<'_>) -> usize {
    n.start_position().row + 1
}

impl<'s> Reading<'s> {
    fn open(&mut self, parent: usize, arm: Option<(usize, usize)>, runs: Runs) -> usize {
        let depth = self.blocks[parent].depth + 1;
        self.blocks.push(Block {
            parent,
            depth,
            arm,
            runs,
        });
        self.blocks.len() - 1
    }

    /// Notes which children of a statement run only under a condition.
    fn branch(&mut self, n: Node<'s>, block: usize) {
        let family = if self.ruby {
            Family::Ruby
        } else {
            Family::Python
        };
        let holds = n.child_by_field_name("condition").and_then(|c| {
            let text = short(c, self.source)?;
            // Not so for a runner, which imports the file.
            if words(text).any(|w| matches!(w, "__name__" | "TYPE_CHECKING")) {
                return (!text.contains("not ") && !text.contains("!=")).then_some(false);
            }
            truth(family, text).map(|t| t != n.kind().starts_with("unless"))
        });
        let of = n.id();
        let mut after_false = holds == Some(false);
        for (i, c) in named(n).into_iter().enumerate() {
            let (arm, runs) = match (n.kind(), c.kind()) {
                (_, "comment") => continue,
                // The code of a `try`, and what runs when it is through.
                ("try_statement", "block" | "else_clause") => (Some(0), Runs::Always),
                ("try_statement", "finally_clause") => (None, Runs::Always),
                (_, "except_clause" | "except_group_clause" | "rescue") => {
                    (Some(i + 1), Runs::Perhaps)
                }
                (_, "case_clause" | "when" | "in_clause") => (Some(i + 1), Runs::Perhaps),
                (_, "else" | "else_clause" | "elif_clause" | "elsif") => {
                    let runs = match holds {
                        Some(true) => Runs::Never,
                        _ if after_false && c.kind().starts_with("else") => Runs::Always,
                        _ => Runs::Perhaps,
                    };
                    after_false &= !c.kind().starts_with("el") || c.kind().starts_with("else");
                    (Some(i + 1), runs)
                }
                (_, "block" | "then" | "do") => match holds {
                    Some(true) => (Some(0), Runs::Always),
                    Some(false) => (Some(0), Runs::Never),
                    None => (Some(0), Runs::Perhaps),
                },
                (kind, _) if kind.ends_with("_modifier") => (None, Runs::Perhaps),
                _ => continue,
            };
            let own = self.open(block, arm.map(|i| (of, i)), runs);
            self.arms.insert(c.id(), own);
        }
    }

    /// Notes that `target`, a name or several, gets another meaning in the
    /// statement `by`, made of what `value` says.
    fn bind(&mut self, target: Node<'s>, by: Node<'s>, value: Option<Node<'s>>, at: &At) {
        let Some(scope) = at.scope else { return };
        let mut open = vec![target];
        while let Some(t) = open.pop() {
            let text = node_text(t, self.source);
            let (scope, name) = match t.kind() {
                "identifier" | "constant" => (Some(scope), text),
                "simple_symbol" => (Some(scope), text.trim_start_matches(':')),
                "string" => (Some(scope), text.trim_matches(['"', '\''])),
                // `TestX.test_y = …`, `del TestX.test_y`
                "attribute" => {
                    let part = |f| t.child_by_field_name(f).map(|p| node_text(p, self.source));
                    let class = part("object").and_then(|c| self.classes.get(&(scope, c)));
                    (class.copied(), part("attribute").unwrap_or(""))
                }
                "subscript" => continue,
                _ => {
                    open.extend(named(t));
                    continue;
                }
            };
            let Some(scope) = scope.filter(|_| self.known.contains(name)) else {
                continue;
            };
            self.targets.insert(t.start_byte());
            let given = value
                .filter(|v| v.kind() == "call")
                .and_then(|v| v.child_by_field_name("arguments"));
            let made_of_it = given.is_some_and(|g| {
                let all = named(g);
                let mut all = all.iter().take(MOST);
                all.any(|a| short(*a, self.source) == Some(text))
            });
            self.binds.push(Bind {
                scope,
                name,
                block: at.block,
                at: span(by),
                line: line(by),
                value: value.map_or((0, 0), span),
                made_of_it,
                def: None,
                class: None,
            });
        }
    }

    /// Notes a function or a class, and gives the scope of the latter.
    fn define(&mut self, n: Node<'s>, at: &At) -> Option<usize> {
        let source = self.source;
        let scope = at.scope?;
        let name = n.child_by_field_name("name")?;
        self.targets.insert(name.start_byte());
        let name = node_text(name, source);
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
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "decorated_definition" => {
                let all = named(n);
                let mut all = all.iter().filter(|d| d.kind() == "decorator");
                // Another library's decorator may keep the function.
                let plain = all.all(|d| {
                    let d = crate::dataflow::helpers::python_decorator(*d, self.source);
                    let root = words(d).next().unwrap_or("");
                    matches!(
                        root,
                        "pytest"
                            | "mock"
                            | "patch"
                            | "unittest"
                            | "given"
                            | "settings"
                            | "hypothesis"
                    )
                });
                at.decorated = Some((n.start_byte(), plain));
                return;
            }
            "class_definition" => {
                at.scope = self.define(n, at);
                at.block = self.open(at.block, None, Runs::Always);
            }
            "function_definition" => {
                self.define(n, at);
                if let Some(body) = field("body") {
                    self.arms.insert(body.id(), usize::MAX);
                }
            }
            "lambda" => at.scope = None,
            "assignment" | "augmented_assignment" => {
                if let (Some(left), value @ Some(_)) = (field("left"), field("right")) {
                    self.bind(left, n, value, at);
                }
            }
            "for_statement" | "type_alias_statement" => {
                if let Some(left) = field("left") {
                    self.bind(left, n, None, at);
                }
            }
            "named_expression" => {
                if let Some(name) = field("name") {
                    self.bind(name, n, field("value"), at);
                }
            }
            "as_pattern" => {
                if let Some(name) = field("alias") {
                    self.bind(name, n, None, at);
                }
            }
            "delete_statement" => self.bind(n, n, None, at),
            // `case test_x:`
            "case_pattern" => {
                let name = n.named_child(0).filter(|c| c.kind() == "dotted_name");
                if let Some(name) = name.filter(|d| d.named_child_count() == 1) {
                    self.bind(name, n, None, at);
                }
            }
            "import_statement" | "import_from_statement" => {
                let mut w = n.walk();
                let names: Vec<_> = n.children_by_field_name("name", &mut w).collect();
                for name in names {
                    let own = name.child_by_field_name("alias");
                    // `import a.b` binds `a`.
                    self.bind(own.or(name.named_child(0)).unwrap_or(name), n, None, at);
                }
                if named(n).iter().any(|c| c.kind() == "wildcard_import")
                    && at.scope.is_some()
                    && self.blocks[at.block].runs != Runs::Never
                {
                    self.star = Some((n.start_byte(), line(n)));
                }
            }
            "global_statement" => {
                for name in named(n) {
                    self.named_by_text(node_text(name, self.source), n, at);
                }
            }
            "call" | "subscript" => {
                let of = field("function").or(field("value"));
                let of = of.map_or("", |f| super::inert::head(f, self.source));
                let table = ["globals()", "locals()", "vars("];
                at.by_text |= matches!(of, "setattr" | "delattr" | "exec")
                    || table.iter().any(|t| of.starts_with(t));
            }
            "keyword_argument" if at.by_text => {
                if let Some(name) = field("name") {
                    self.named_by_text(node_text(name, self.source), n, at);
                }
            }
            "string" if at.by_text => self.named_by_text(node_text(n, self.source), n, at),
            _ => {}
        }
        if matches!(
            n.kind(),
            "if_statement"
                | "elif_clause"
                | "for_statement"
                | "while_statement"
                | "try_statement"
                | "match_statement"
        ) {
            self.branch(n, at.block);
        }
        at.decorated = None;
    }

    fn named_by_text(&mut self, text: &'s str, by: Node<'s>, at: &At) {
        // In a function, whenever that is called.
        let from = at.scope.map_or(usize::MAX, |_| by.start_byte());
        for name in words(text) {
            self.by_text.push((name, from, line(by)));
        }
    }

    fn read_ruby(&mut self, n: Node<'s>, at: &mut At) {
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
                    self.bind(name, n, field("alias"), at);
                }
            }
            "undef" => self.bind(n, n, None, at),
            "call" => {
                let method = field("method").map_or("", |m| node_text(m, self.source));
                let given = field("arguments").map(named).unwrap_or_default();
                let all = match method {
                    "alias_method" | "define_method" => 1,
                    "remove_method" | "undef_method" | "attr_reader" | "attr_accessor" => {
                        given.len()
                    }
                    _ => 0,
                };
                let own = field("receiver").is_none_or(|r| node_text(r, self.source) == "self");
                for name in given.iter().take(if own { all } else { 0 }) {
                    let value = given.get(1).filter(|_| all == 1).copied();
                    self.bind(*name, n, value, at);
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

    /// Goes through what was read, in the order of the file.
    fn settle(self) -> Rebound {
        let mut out = Rebound::default();
        let mut alive: HashMap<(usize, &str), Vec<Def>> = HashMap::new();
        // The names in each class, to replace what a class holds with it.
        let mut within: HashMap<usize, Vec<&str>> = HashMap::new();
        let named_in = |name: &str, from: usize, to: usize| {
            self.uses.get(name).is_some_and(|at| {
                let first = at.partition_point(|&p| p < from);
                at.get(first).is_some_and(|&p| p < to)
            })
        };
        for b in &self.binds {
            let mut gone = Vec::new();
            let defs = alive.entry((b.scope, b.name)).or_default();
            defs.retain_mut(|d| {
                let mut runs = after(&self.blocks, d.block, b.block);
                let kept = b.made_of_it || (b.def.is_some() && !d.plain);
                if runs == Runs::Never || kept {
                    return true;
                }
                if named_in(b.name, b.value.0, b.value.1) || named_in(b.name, d.end, b.at.0) {
                    runs = Runs::Perhaps;
                }
                if runs == Runs::Always || !d.doubted {
                    gone.push((d.class, d.line, runs));
                }
                d.doubted = true;
                runs != Runs::Always
            });
            if let Some(plain) = b.def {
                // More alternatives than anybody writes: the first is let go.
                if defs.len() >= MOST {
                    gone.push((defs[0].class, defs[0].line, Runs::Perhaps));
                    defs.remove(0);
                }
                defs.push(Def {
                    line: b.line,
                    end: b.at.1,
                    block: b.block,
                    plain,
                    class: b.class,
                    doubted: false,
                });
                within.entry(b.scope).or_default().push(b.name);
            }
            while let Some((class, line, runs)) = gone.pop() {
                match runs {
                    Runs::Always => out.surely.insert(line, b.line),
                    _ => out.perhaps.insert(line, b.line),
                };
                let Some(class) = class else { continue };
                let names = within.get(&class).map_or(&[][..], |n| n);
                for name in names {
                    for d in alive.get(&(class, *name)).into_iter().flatten() {
                        gone.push((d.class, d.line, runs));
                    }
                }
                if runs == Runs::Always {
                    within.remove(&class);
                }
            }
        }
        let mut by_text: HashMap<&str, (usize, usize)> = HashMap::new();
        for (name, from, line) in self.by_text {
            let last = by_text.entry(name).or_insert((from, line));
            *last = (*last).max((from, line));
        }
        for ((_, name), defs) in &alive {
            let named = by_text.get(name).copied();
            for d in defs {
                let all = named.into_iter().chain(self.star);
                if let Some((_, by)) = all.filter(|(from, _)| *from >= d.end).max() {
                    out.perhaps.entry(d.line).or_insert(by);
                }
            }
        }
        out
    }
}

/// Reads a file of Python or Ruby.
pub(super) fn rebound(root: Node<'_>, source: &str, ruby: bool) -> Rebound {
    let mut r = Reading {
        source,
        ruby,
        blocks: vec![Block {
            parent: 0,
            depth: 0,
            arm: None,
            runs: Runs::Always,
        }],
        arms: HashMap::new(),
        classes: HashMap::new(),
        scopes: 0,
        binds: Vec::new(),
        known: HashSet::new(),
        uses: HashMap::new(),
        targets: HashSet::new(),
        by_text: Vec::new(),
        star: None,
    };
    let top = At {
        scope: Some(0),
        block: 0,
        decorated: None,
        by_text: false,
    };
    preorder_with(root, top, |n, at| {
        let mut at = *at;
        match r.arms.remove(&n.id()) {
            Some(usize::MAX) => at.scope = None,
            Some(block) => at.block = block,
            None => {}
        }
        if n.child_count() == 0 {
            let name = node_text(n, source).trim_start_matches(':');
            if at.scope.is_some()
                && matches!(n.kind(), "identifier" | "constant" | "simple_symbol")
                && r.known.contains(name)
                && !r.targets.contains(&n.start_byte())
            {
                r.uses.entry(name).or_default().push(n.start_byte());
            }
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

/// The modules of Python's own that a test file replaces something of without
/// a word on the code under test.
const NOT_THE_CODES: &[&str] = &[
    "__future__",
    "asyncio",
    "builtins",
    "collections",
    "datetime",
    "functools",
    "io",
    "json",
    "logging",
    "os",
    "pathlib",
    "pytest",
    "random",
    "subprocess",
    "sys",
    "time",
    "typing",
    "unittest",
    "uuid",
];

/// The names that a Python file imports from elsewhere and then defines
/// itself, as a statement of its own and not made of the old one, and where:
/// what a test calls by such a name is not what was imported.
pub(super) fn stand_ins<'s>(root: Node<'_>, source: &'s str) -> Vec<(&'s str, usize)> {
    let mut imported: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for n in named(root) {
        if n.kind() == "import_from_statement" {
            let module = n.child_by_field_name("module_name");
            let first = module.and_then(|m| node_text(m, source).split('.').next());
            if first.is_none_or(|m| NOT_THE_CODES.contains(&m)) {
                continue;
            }
            for i in named(n).into_iter().filter(|i| Some(*i) != module) {
                let name = i.child_by_field_name("alias").unwrap_or(i);
                imported.insert(node_text(name, source));
            }
            continue;
        }
        let made = match n.kind() {
            "expression_statement" => n.named_child(0).filter(|a| a.kind() == "assignment"),
            "decorated_definition" => n.child_by_field_name("definition"),
            _ => Some(n),
        };
        // `old_refund = refund`: the new one may be made of that.
        if let Some(kept) = made.and_then(|m| m.child_by_field_name("right")) {
            imported.remove(short(kept, source).unwrap_or(""));
        }
        let name = made.and_then(|m| {
            let left = m
                .child_by_field_name("left")
                .filter(|_| n.kind() != "for_statement");
            m.child_by_field_name("name").or(left)
        });
        let Some(name) = name.filter(|m| m.kind() == "identifier") else {
            continue;
        };
        let text = node_text(name, source);
        if imported.remove(text) {
            let rest = [
                (n.start_byte(), name.start_byte()),
                (name.end_byte(), n.end_byte()),
            ];
            if !rest
                .iter()
                .any(|(a, b)| words(&source[*a..*b]).any(|w| w == text))
            {
                out.push((text, line(n)));
            }
        }
    }
    out
}
