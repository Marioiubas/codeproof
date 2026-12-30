//! Python and Ruby: tests whose name means something else once the file is
//! read, so that a runner, which looks a test up by its name, never runs them.
//!
//! The rule: in the scope that a test (or its class) is defined in, a plain
//! statement at the same level (a second `def` or class, an assignment, an
//! import, `del`, `alias_method`) that gives its name another meaning replaces
//! it. The definitions in the arms of one `if` or `try` do not replace each
//! other. What a call makes of the old value (`test_x = slow(test_x)`) is that
//! test, as it is under a decorator, unless this file has the function and it
//! does not plainly call what it is given.
//!
//! What may give the name another meaning is a doubt: a binding under a
//! condition or in a loop, the old value kept somewhere. A file that writes
//! names by any other way than a plain statement (a star import, `exec`,
//! `globals()`, `setattr`, `class_eval`) has all its tests in doubt. Then there
//! is no finding, and the test earns its requirement no more than `traced`.
//!
//! In Ruby a call of `send` to `self` is the call of the method it names, and
//! a name that a block is given is each in the list that the block goes
//! through. In Python a class that loses its name is still run as a part of
//! one that was made from it and has a name.

use super::inert::{Span, logs, named, short, span, words};
use super::node_text;
use crate::dataflow::assertion::{Family, truth};
use crate::walk::preorder_with;
use std::cell::RefCell;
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

/// What changes a dictionary.
const CHANGES: &str = "update setdefault pop popitem clear __setitem__ __delitem__ __ior__";

/// How deep blocks are told apart, and how many alternatives of a name.
const MOST: usize = 64;

/// How many words of a list are gone through.
const LONGEST: usize = 1024;

/// Whether `later` runs where `first` did, `None` when it cannot be told.
fn runs(first: &Block, later: &Block) -> Option<bool> {
    let (before, behind) = (&first.path, &later.path);
    let pairs = before.iter().zip(behind);
    let same = pairs.take_while(|(a, b)| a == b).count();
    let other = before.get(same).zip(behind.get(same));
    match other.is_some_and(|(a, b)| a.0 == b.0) {
        true => Some(false),
        false => (same == behind.len()).then_some(true),
    }
}

/// A statement that gives a name a meaning.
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
    /// Of a definition: under it is not what is written there. Of another
    /// statement: it may do nothing.
    doubt: bool,
    /// A test may be defined here; and no decorator may keep it elsewhere.
    def: Option<bool>,
    /// The scope that a class opens.
    class: Option<usize>,
}

/// Ruby: what a block goes through.
#[derive(Default)]
struct List<'s> {
    /// The names of what it is given.
    given: Vec<&'s str>,
    /// The words written in the list; `None` where it is not written out, or
    /// longer than anybody writes.
    words: Option<std::rc::Rc<HashSet<&'s str>>>,
    /// The methods there are.
    methods: bool,
}

#[derive(Clone, Copy, Default)]
struct At {
    /// `None` in a function: what it binds is its own.
    scope: Option<usize>,
    block: usize,
    /// Of the definition that is read next: where its decorators start,
    /// whether all are of libraries that keep no function, and whether one is
    /// of this file and may leave the function out.
    decorated: Option<(usize, bool, bool)>,
    /// Ruby: the list that the block around goes through.
    list: Option<usize>,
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
    /// Python: the functions of the file.
    functions: HashMap<&'s str, Node<'s>>,
    /// Whether they leave out what they are given, as they are or called.
    dropping: RefCell<HashMap<(usize, bool), bool>>,
    /// Python: variables that hold the module or its names. Ruby: those that
    /// hold a new object or class.
    modules: HashSet<&'s str>,
    /// Classes that hold a test.
    tested: HashSet<usize>,
    /// Where names are read, and where they are bound.
    uses: HashMap<&'s str, Vec<usize>>,
    targets: HashSet<usize>,
    /// A line that may write any name, and not by a plain statement: it puts all
    /// tests in doubt.
    indirect: Option<usize>,
    /// What the names begin with that `setattr` writes, and in which line.
    begins: HashMap<&'s str, usize>,
    /// Ruby: the lists that blocks go through, by the block; and the words of
    /// a list or a symbol that has a name.
    lists: Vec<List<'s>>,
    over: HashMap<usize, usize>,
    constants: HashMap<&'s str, std::rc::Rc<HashSet<&'s str>>>,
}

fn part<'s>(n: Node<'_>, field: &str, source: &'s str) -> &'s str {
    let part = n.child_by_field_name(field);
    part.map_or("", |p| node_text(p, source))
}

/// What a name begins with that is written as `"test_%d" % i`.
/// Not of `__test__`, by which a class has no tests.
fn begins<'s>(name: Node<'_>, source: &'s str) -> Option<&'s str> {
    let text = node_text(name, source).trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let text = text.strip_prefix(['"', '\''])?;
    let literal = matches!(name.kind(), "string" | "binary_operator");
    let mut parts = text.split(['"', '\'', '%', '{', '\\']);
    let begins = parts.next().filter(|_| literal);
    begins.filter(|begins| !begins.starts_with("__"))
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
            // Not so for a runner, which imports the file.
            let bare = text.replace(['"', '\'', ' '], "");
            let main = ["TYPE_CHECKING", "__name__==__main__", "__main__==__name__"];
            if main.contains(&bare.as_str()) {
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

    /// Notes a line that may write any name of the file.
    fn writes(&mut self, by: Node<'s>, at: &At) {
        if !self.blocks[at.block].never {
            self.indirect.get_or_insert(line(by));
        }
    }

    /// Whether `callee` is a function of this file that does not plainly call
    /// what it is given; `deep` such functions are followed.
    fn drops_it(&self, callee: Node<'s>, deep: usize) -> bool {
        // `@retry(3)`
        let made = callee.child_by_field_name("function");
        let callee = made.unwrap_or(callee);
        let own = match callee.kind() {
            "identifier" => self.functions.get(node_text(callee, self.source)).copied(),
            "attribute" | "call" => None,
            _ => Some(callee),
        };
        let Some(own) = own else { return false };
        let key = (own.id(), made.is_some());
        if let Some(known) = self.dropping.borrow().get(&key) {
            return *known;
        }
        let small = deep > 0 && own.end_byte() - own.start_byte() <= 4096;
        let drops = !small || !self.wraps(own, made.is_some(), deep - 1);
        self.dropping.borrow_mut().insert(key, drops);
        drops
    }

    /// Whether a function, or one in it, calls the first thing that it is
    /// given, gives it back, or gives back what a call makes of it. One that
    /// makes the decorator may leave that to another library.
    fn wraps(&self, function: Node<'s>, makes: bool, deep: usize) -> bool {
        let source = self.source;
        let (mut given, mut wraps) = (HashSet::new(), false);
        preorder_with(function, (false, false), |n, &(used, inner)| {
            let field = |f| n.child_by_field_name(f);
            let first = field("body").or(n.named_child(0));
            let is_given = |n: Node<'_>| given.contains(node_text(n, source));
            // `slow(f)`, unless that is of this file and drops it.
            let hands_on = |call: Node<'s>| {
                let part = |f| call.child_by_field_name(f);
                let with = part("arguments").map(named).unwrap_or_default();
                with.into_iter().any(is_given)
                    && !logs(call, source)
                    && part("function").is_some_and(|to| !self.drops_it(to, deep))
            };
            let inner = inner || field("body").is_some() && n.id() != function.id();
            let gives = matches!(n.kind(), "return_statement" | "lambda");
            if n.kind().ends_with("parameters") && (makes || !inner) {
                // `f: Callable = None`
                let name = first.map(|p| {
                    p.child_by_field_name("name")
                        .or(p.named_child(0))
                        .unwrap_or(p)
                });
                given.extend(name.map(|name| node_text(name, source)));
            } else if gives {
                let made = first.filter(|v| makes && !inner && v.kind() == "call");
                let of = made.and_then(|v| words(node_text(v, source)).next());
                wraps |= of
                    .is_some_and(|of| !self.known.contains(of) && !self.functions.contains_key(of));
                wraps |= first.is_some_and(is_given);
            } else if n.kind() == "assignment"
                && let (Some(to), Some(value)) = (field("left"), field("right"))
            {
                // `f = slow(f)`: another name for the test.
                let kept =
                    is_given(to) && words(node_text(value, source)).any(|w| given.contains(w));
                match kept || hands_on(value) {
                    true => given.insert(node_text(to, source)),
                    false => given.remove(node_text(to, source)),
                };
            } else if let Some(to) = field("function") {
                wraps |= is_given(to) || used && hands_on(n);
            }
            // What the function that is made does with it, as `run(f)`.
            let runs = inner && n.kind() == "expression_statement";
            let runs = runs && first.is_some_and(|v| v.kind() == "call");
            Some((used || gives || runs, inner))
        });
        wraps
    }

    /// Whether `code` is a text that names nothing of the file or the module.
    fn is_plain(&self, code: Node<'_>) -> bool {
        let text = node_text(code, self.source);
        code.kind() == "string"
            && text.starts_with(['"', '\''])
            && !text.contains("global")
            && !words(text).any(|w| w == "modules" || self.known.contains(w))
    }

    /// Whether `text` is the module, or the names in it. In a function,
    /// `locals()` are its own.
    fn is_module(&self, text: &str, at: &At) -> bool {
        let text = text.trim_end_matches(".__dict__");
        text == "globals()"
            || at.scope.is_some() && matches!(text, "vars()" | "locals()")
            || text.starts_with("sys.modules[") && text.ends_with(']')
            || self.modules.contains(text)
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
                "simple_symbol" | "delimited_symbol" | "string" if self.ruby => {
                    (at.scope, text.trim_matches([':', '"', '\'']))
                }
                "attribute" | "subscript" => {
                    let of = [part(t, "object", source), part(t, "value", source)].concat();
                    let name = part(t, "attribute", source);
                    let far = at.scope.is_none() && self.classes.contains_key(&(0, &*of));
                    let known = self.known.contains(name);
                    if name == "__code__"
                        || self.is_module(&of, at) && (known || name.is_empty())
                        || far && known
                    {
                        self.writes(by, at);
                    }
                    // `TestX.test_y = …`
                    let class = at.scope.and_then(|s| self.classes.get(&(s, &*of)));
                    (class.copied(), name)
                }
                _ => {
                    open.extend(named(t));
                    continue;
                }
            };
            // In an arm, the test may come in the next one.
            let known = self.known.contains(name) || plain && at.block > 0;
            let Some(scope) = scope.filter(|_| known) else {
                continue;
            };
            self.targets.insert(t.start_byte());
            let call = value.filter(|v| v.kind() == "call");
            let given = call.and_then(|v| v.child_by_field_name("arguments"));
            let given = given.map(named).unwrap_or_default();
            let mut given = given.iter().take(MOST);
            let named_there = given.any(|a| short(*a, source) == Some(text));
            let callee = call.and_then(|v| v.child_by_field_name("function"));
            let drops = named_there && callee.is_some_and(|f| self.drops_it(f, 8));
            self.binds.push(Bind {
                scope,
                name,
                block: at.block,
                at: span(by),
                line: line(by),
                value: value.map_or((0, 0), span),
                made_of_it: named_there && !drops
                    || value.is_some_and(|v| v != t && short(v, source) == Some(text)),
                doubt: !plain || drops,
                ..Bind::default()
            });
        }
    }

    /// Notes a function or a class, and gives the scope of the latter.
    fn define(&mut self, n: Node<'s>, at: &At) -> Option<usize> {
        let source = self.source;
        let name = n.child_by_field_name("name")?;
        self.targets.insert(name.start_byte());
        let (name, scope) = (node_text(name, source), at.scope?);
        // `class ::ShopTest`, `class Shop::RefundTest`: perhaps once more.
        if (name.rsplit_once("::")).is_some_and(|(_, last)| self.known.contains(last)) {
            self.writes(n, at);
        }
        let is_class = n.child_by_field_name("body").is_some()
            && matches!(n.kind(), "class_definition" | "class" | "module");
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
        if name.to_ascii_lowercase().starts_with("test") {
            self.tested.extend(class.into_iter().chain([scope]));
        }
        if is_class && self.ruby {
            return class;
        }
        // `class TestX(TestX)` still runs what it inherits.
        let bases = n.child_by_field_name("superclasses");
        let (from, plain, drops) = at.decorated.unwrap_or((n.start_byte(), true, false));
        self.binds.push(Bind {
            scope,
            name,
            block: at.block,
            at: span(n),
            line: line(n),
            value: (from, bases.map_or(n.start_byte(), |b| b.end_byte())),
            made_of_it: bases.is_some_and(|b| words(node_text(b, source)).any(|w| w == name)),
            doubt: drops,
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
                let (mut plain, mut drops) = (true, false);
                for d in named(n).into_iter().filter(|d| d.kind() == "decorator") {
                    // Another library's decorator may keep the function.
                    let text = crate::dataflow::helpers::python_decorator(d, source);
                    let known = "pytest mock patch unittest given settings hypothesis";
                    let of = words(text).next().unwrap_or("");
                    plain &= words(known).any(|k| k == of);
                    drops |= d.named_child(0).is_some_and(|by| self.drops_it(by, 8));
                }
                at.decorated = Some((n.start_byte(), plain, drops));
                return;
            }
            "class_definition" => at.scope = self.define(n, at),
            "function_definition" => {
                self.define(n, at);
                self.functions.insert(part(n, "name", source), n);
                if let Some(body) = field("body") {
                    self.arms.insert(body.id(), usize::MAX);
                }
            }
            "assignment" => {
                if let (Some(left), value @ Some(_)) = (field("left"), field("right")) {
                    self.bind(left, n, value, true, at);
                    let lambda = value.filter(|v| v.kind() == "lambda");
                    self.functions
                        .extend(lambda.map(|v| (node_text(left, source), v)));
                    if self.is_module(part(n, "right", source), at) {
                        self.modules.insert(node_text(left, source));
                    }
                }
            }
            "delete_statement" => self.bind(n, n, None, true, at),
            "augmented_assignment"
            | "for_statement"
            | "named_expression"
            | "as_pattern"
            | "case_pattern" => {
                let to = field("left").or(field("name")).or(field("alias"));
                self.bind(to.unwrap_or(n), n, None, false, at);
                self.branch(n, at.block);
                // `g |= {"test_x": …}`
                if n.kind() == "augmented_assignment" && self.is_module(part(n, "left", source), at)
                {
                    self.writes(n, at);
                }
            }
            "case_clause" => {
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
                    && !self.known.is_empty()
                {
                    self.writes(n, at);
                }
            }
            "global_statement" => {
                let mut names = named(n).into_iter().map(|name| node_text(name, source));
                if names.any(|name| self.known.contains(name)) {
                    self.writes(n, at);
                }
            }
            "call" => {
                let f = part(n, "function", source);
                let (on, method) = f.rsplit_once('.').unwrap_or(("", f));
                let with = field("arguments").map(named).unwrap_or_default();
                let given = |i: usize| with.get(i).map_or("", |g| node_text(*g, source));
                let class = self.classes.get(&(0, given(0)));
                let class = class.is_some_and(|c| self.tested.contains(c));
                let writes = match method {
                    // `exec(code, {})` has names of its own, and so has a function.
                    "exec" if on.is_empty() => {
                        let own =
                            at.scope.is_none() && with.first().is_some_and(|c| self.is_plain(*c));
                        !own && (given(1).is_empty() || self.is_module(given(1), at))
                    }
                    "setattr" | "delattr" => {
                        on.is_empty() && (class || self.is_module(given(0), at))
                    }
                    _ => self.is_module(on, at) && words(CHANGES).any(|m| m == method),
                };
                let name = with.get(1).filter(|_| method.ends_with("attr"));
                match name.and_then(|name| begins(*name, source)) {
                    Some(begins) if writes && !self.blocks[at.block].never => {
                        self.begins.entry(begins).or_insert(line(n));
                    }
                    None if writes => self.writes(n, at),
                    _ => {}
                }
            }
            "if_statement" | "while_statement" | "try_statement" | "match_statement"
            | "with_statement" => self.branch(n, at.block),
            _ => {}
        }
        at.decorated = None;
    }

    fn read_ruby(&mut self, n: Node<'s>, at: &mut At) {
        let source = self.source;
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "class" | "module" if n.is_named() => at.scope = self.define(n, at),
            "method" => {
                self.define(n, at);
                at.scope = None;
                self.modules.clear();
            }
            "singleton_method" | "singleton_class" | "lambda" => at.scope = None,
            "do_block" | "block" => match self.over.remove(&n.id()) {
                Some(list) => {
                    at.list = Some(list);
                    at.block = self.open(at.block, None, false);
                }
                // `describe "…" do`: a class of its own.
                None => {
                    self.scopes += 1;
                    at.scope = at.scope.map(|_| self.scopes);
                    at.block = 0;
                }
            },
            "alias" => {
                if let Some(name) = field("name") {
                    self.bind(name, n, field("alias"), true, at);
                }
            }
            "undef" => self.bind(n, n, None, true, at),
            "assignment" => {
                let new = field("right").is_some_and(|v| part(v, "method", source) == "new");
                match new {
                    true => self.modules.insert(part(n, "left", source)),
                    false => self.modules.remove(part(n, "left", source)),
                };
                if let Some((to, list)) = field("left").zip(field("right"))
                    && let Some(words) = self.listed(list)
                {
                    self.constants.insert(node_text(to, source), words);
                }
            }
            "call" => {
                let mut method = part(n, "method", source);
                let mut given = field("arguments").map(named).unwrap_or_default();
                self.goes_through(n);
                let to_self = field("receiver").is_none_or(|r| node_text(r, source) == "self");
                let sends = matches!(method, "send" | "public_send" | "__send__");
                if to_self
                    && sends
                    && let Some(name) = given.first().filter(|g| !g.kind().ends_with("identifier"))
                {
                    method = node_text(*name, source).trim_matches([':', '"', '\'']);
                    given.remove(0);
                }
                let all = match method {
                    "alias_method" | "define_method" => 1,
                    // One that is private is not run.
                    "remove_method" | "undef_method" | "attr_reader" | "attr_accessor"
                    | "private" | "protected" => given.len(),
                    _ => 0,
                };
                let on = field("receiver");
                let own = on.is_none_or(|r| node_text(r, source) == "self");
                if all > 0 && at.scope.is_some() && own {
                    for name in given.iter().take(all) {
                        let value = given.get(1).filter(|_| all == 1).copied();
                        self.bind(*name, n, value, true, at);
                        let removes = matches!(
                            method,
                            "remove_method" | "undef_method" | "private" | "protected"
                        );
                        self.bind_computed(*name, n, removes, at);
                    }
                    return;
                }
                let sent = given
                    .first()
                    .filter(|_| method.ends_with("send") || method == "__send__");
                let method = sent.map_or(method, |g| node_text(*g, source));
                let writes = match method.trim_start_matches(':') {
                    "define_method" | "alias_method" | "remove_method" | "undef_method" => {
                        on.is_some()
                    }
                    "eval" | "class_eval" | "class_exec" | "module_eval" | "module_exec"
                    | "instance_eval" => {
                        // `eval("@total")`
                        let code = given.first().filter(|g| g.kind() == "string");
                        let code = code.map_or("def", |g| node_text(*g, source));
                        ["def", "alias", "method", "eval"]
                            .iter()
                            .any(|w| code.contains(w))
                    }
                    _ => false,
                };
                // `String.class_eval`: no class of this file.
                let known = |r: Node<'_>| {
                    let of = node_text(r, source).trim_end_matches(".singleton_class");
                    match r.kind() {
                        "constant" => self.known.contains(of),
                        _ => !self.modules.contains(of),
                    }
                };
                if writes && on.is_none_or(known) {
                    self.writes(n, at);
                }
            }
            // `for n in [:test_x]`
            "for" => {
                let words = field("value").and_then(|of| self.listed(of.named_child(0)?));
                if let Some((name, words)) = field("pattern").zip(words) {
                    self.constants.insert(node_text(name, source), words);
                }
                self.branch(n, at.block);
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

    /// Ruby: the words in a list that is written out, or that a name is for.
    fn listed(&self, mut list: Node<'s>) -> Option<std::rc::Rc<HashSet<&'s str>>> {
        let source = self.source;
        // `%i[a b].freeze.each_with_index`
        while let Some(of) = list.child_by_field_name("receiver") {
            list = of;
        }
        if matches!(list.kind(), "constant" | "identifier") {
            return self.constants.get(node_text(list, source)).cloned();
        }
        let kinds = "array string_array symbol_array hash simple_symbol string";
        if !words(kinds).any(|k| k == list.kind()) {
            return None;
        }
        let mut all = HashSet::new();
        preorder_with(list, (), |n, ()| {
            if n.child_count() == 0 && n.is_named() {
                all.insert(node_text(n, source).trim_start_matches(':'));
            }
            (all.len() <= LONGEST).then_some(())
        });
        (all.len() <= LONGEST).then(|| all.into())
    }

    /// Ruby: notes what the block of a call goes through, if it is one of
    /// `each` and the like.
    fn goes_through(&mut self, call: Node<'s>) {
        let source = self.source;
        let field = |f| call.child_by_field_name(f);
        let (Some(block), Some(of)) = (field("block"), field("receiver")) else {
            return;
        };
        let method = part(call, "method", source);
        if !method.starts_with("each") && !matches!(method, "map" | "select" | "tap" | "then") {
            return;
        }
        let words = self.listed(of);
        // Its calls are few: a chain is not deeper than somebody writes it.
        let mut of = Some(of);
        let mut methods = false;
        for _ in 0..MOST {
            let Some(n) = of else { break };
            let name = match n.kind() {
                "call" => part(n, "method", source),
                _ => node_text(n, source),
            };
            methods |= name.ends_with("instance_methods") || name.ends_with("runnable_methods");
            of = n.child_by_field_name("receiver");
        }
        if words.is_none() && !methods {
            return;
        }
        let given = block.child_by_field_name("parameters");
        let mut names = Vec::new();
        if let Some(given) = given {
            preorder_with(given, (), |n, ()| {
                names.extend((n.kind() == "identifier").then(|| node_text(n, source)));
                Some(())
            });
        }
        names.extend(["it", "_1"]);
        self.over.insert(block.id(), self.lists.len());
        self.lists.push(List {
            given: names,
            words,
            methods,
        });
    }

    /// Ruby: `alias_method n, :other` in the block of a list, and
    /// `define_method("test_#{n}")`: each name that this makes is bound, if a
    /// test has it. Which method one removes that is not known is a doubt.
    fn bind_computed(&mut self, name: Node<'s>, by: Node<'s>, removes: bool, at: &At) {
        let source = self.source;
        let mut n = name;
        // `"test_#{n}".to_sym`
        while n.kind() == "call"
            && let Some(of) = n.child_by_field_name("receiver")
        {
            n = of;
        }
        let parts = match n.kind() {
            "identifier" => vec![n],
            "string" | "delimited_symbol" => named(n),
            _ => return,
        };
        let value = |p: &Node<'s>| match p.kind() {
            "interpolation" => p.named_child(0).filter(|v| v.kind() == "identifier"),
            "identifier" => Some(*p),
            _ => None,
        };
        if parts.iter().all(|p| p.kind().ends_with("content")) {
            return;
        }
        let list = at.list.map(|l| &self.lists[l]);
        // What a variable stands for: a name of the block, or one before it.
        let words_of = |p: &Node<'s>| {
            let name = node_text(value(p)?, source);
            match list.filter(|l| l.given.contains(&name)) {
                Some(l) => l.words.clone(),
                None => self.constants.get(name).cloned(),
            }
        };
        let mut vary = parts.iter().filter(|p| !p.kind().ends_with("content"));
        if let (Some(one), None) = (vary.next(), vary.next())
            && let Some(words) = words_of(one)
            && let Some(scope) = at.scope
        {
            let (from, to) = (n.start_byte(), n.end_byte());
            let quoted = |s: &'s str| s.trim_matches([':', '"', '\'']);
            let before = quoted(source.get(from..one.start_byte()).unwrap_or(""));
            let after = quoted(source.get(one.end_byte()..to).unwrap_or(""));
            let mut names: Vec<&'s str> = Vec::new();
            for w in words.iter() {
                names.extend(self.known.get(&*format!("{before}{w}{after}")));
            }
            names.sort_unstable();
            for name in names {
                self.binds.push(Bind {
                    scope,
                    name,
                    block: at.block,
                    at: span(by),
                    line: line(by),
                    doubt: true,
                    ..Bind::default()
                });
            }
        } else if removes || list.is_some_and(|l| l.methods) {
            self.writes(by, at);
        }
    }

    /// A name that nothing else has read.
    fn leaf(&mut self, n: Node<'s>, at: &At) {
        let name = node_text(n, self.source).trim_start_matches(':');
        if at.scope.is_some()
            && matches!(n.kind(), "identifier" | "constant" | "simple_symbol")
            && self.known.contains(name)
            && !self.targets.contains(&n.start_byte())
        {
            self.uses.entry(name).or_default().push(n.start_byte());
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
        // What is in doubt, whatever comes after it, and by which line.
        let mut later = Vec::new();
        // The classes that lose their name, and where each says what it
        // extends.
        let mut classes = Vec::new();
        let of_classes = self.binds.iter().filter(|b| b.class.is_some());
        let headers: BTreeMap<usize, &Bind<'_>> = of_classes.map(|b| (b.at.0, b)).collect();
        for b in &self.binds {
            let is_def = b.def.is_some();
            if self.blocks[b.block].never {
                if is_def {
                    out.surely.insert(b.line, b.line);
                }
                continue;
            }
            if is_def && b.doubt {
                later.push((b, b.line));
            }
            let mut hit = Vec::new();
            let all = alive.entry((b.scope, b.name)).or_default();
            all.retain(|d| {
                let runs = runs(&self.blocks[d.block], &self.blocks[b.block]);
                if d.def.is_none() {
                    // `try: test_x = None`, and `except: def test_x(): …`
                    if is_def && runs == Some(false) {
                        later.push((b, d.line));
                    }
                    return true;
                }
                if b.made_of_it || is_def && (runs == Some(false) || d.def == Some(false)) {
                    return true;
                }
                let sure = runs == Some(true)
                    && (is_def || !b.doubt)
                    && !named_in(b.name, b.value.0, b.value.1)
                    && !named_in(b.name, d.at.1, b.at.0);
                hit.push((*d, sure));
                !sure
            });
            // More alternatives than anybody writes: the first is let go.
            if all.len() >= MOST {
                hit.push((all.remove(0), false));
            }
            if is_def || b.block > 0 {
                all.push(b);
            }
            for (d, sure) in hit {
                match d.class.filter(|_| !self.ruby) {
                    Some(_) => classes.push((d, sure, b)),
                    None => out.note(d, sure, b.line, &alive),
                }
            }
        }
        // The last first: what is made from a class stands below it.
        classes.sort_by_key(|(d, ..)| std::cmp::Reverse(d.at.0));
        let mut kept = HashSet::new();
        for (d, sure, b) in classes {
            let uses = self.uses.get(d.name).map_or(&[][..], |all| {
                let at = |p| all.partition_point(|&u| u < p);
                &all[at(d.at.1)..at(b.at.0).max(at(d.at.1))]
            });
            let lives = uses.iter().any(|&u| {
                let of = headers.range(..=u).next_back().map(|(_, e)| *e);
                of.is_some_and(|e| {
                    let mut now = alive.get(&(e.scope, e.name)).into_iter().flatten();
                    let has_name = now.any(|a| std::ptr::eq(*a, e));
                    u < e.value.1 && e.block == d.block && (has_name || kept.contains(&e.at.0))
                })
            });
            match lives {
                true => drop(kept.insert(d.at.0)),
                false => out.note(d, sure, b.line, &alive),
            }
        }
        for (d, by) in later {
            out.note(d, false, by, &alive);
        }
        let mut known: Vec<&str> = self.known.iter().copied().collect();
        known.sort_unstable();
        let begins = self.begins.iter().filter(|(begins, _)| {
            let first = known.partition_point(|name| name < *begins);
            (known.get(first)).is_some_and(|name| name.starts_with(**begins))
        });
        let indirect = begins.map(|(_, by)| *by).chain(self.indirect).min();
        for d in alive.values().flatten() {
            if let Some(by) = indirect {
                out.note(d, false, by, &alive);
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
            if d.def.is_none() {
                continue;
            }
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
