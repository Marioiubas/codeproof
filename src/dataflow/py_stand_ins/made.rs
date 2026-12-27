//! What the fixtures and set-ups of a test made, for the note that nothing is
//! known of the code from what it asserts (see [`super::super::unclear`]).
//!
//! The rule: what a fixture gives, and what a set-up puts on `self`, is what
//! its definition says. Where that calls nothing of the code but
//! constructors, it is an object that the test made; where it does, or where
//! the project has no definition of it, it is of the code, and nothing is
//! said. What a fixture that runs the code asked for may have been changed by
//! it, and is of the code too. The fixtures of a `conftest.py` are read with
//! that file ([`fixtures`]), and count where nothing else that the test asks
//! for may have changed what they gave.

use super::super::node_text;
use super::super::shapes::children;
use super::super::stand_in::{Index, Place, Says};
use super::super::unclear::{self, Names};
use super::{FIXTURES, FileStandIns, GIVEN, TestStandIns, is_set_up, own, parameters};
use crate::walk::{Visit, preorder};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tree_sitter::Node;

/// How many classes above a class are looked at.
const ABOVE: usize = 16;

/// What pytest and its plugins give a test to work with.
const TOOLS: &[&str] = &["caplog", "capsys", "mocker", "monkeypatch", "tmp_path"];

/// What is known of the fixtures and set-ups of a file, each read once.
#[derive(Debug, Default)]
pub(super) struct Makes<'s> {
    /// By where they begin: whether they only make things.
    functions: RefCell<BTreeMap<usize, bool>>,
    reading: Cell<usize>,
    /// By where the class begins, and at 0 that of all tests.
    set_ups: RefCell<BTreeMap<usize, Rc<SetUp<'s>>>>,
}

/// What is run before each test of a class.
#[derive(Debug, Default)]
struct SetUp<'s> {
    /// What it puts on `self`.
    sets: BTreeSet<&'s str>,
    /// Whether it runs the code, and the fixtures that it asks for then.
    runs: bool,
    changed: BTreeSet<&'s str>,
}

impl<'t, 's> FileStandIns<'t, 's> {
    /// Whether `n`, a function or a statement, only makes things.
    fn only_makes(
        &self,
        n: Node<'t>,
        class: Option<usize>,
        defines: &dyn Fn(&str) -> bool,
    ) -> bool {
        let key = n.start_byte();
        if let Some(known) = self.makes.functions.borrow().get(&key) {
            return *known;
        }
        // One that asks for itself, or for too many others, is not known.
        self.makes.functions.borrow_mut().insert(key, false);
        if self.makes.reading.get() >= FIXTURES {
            return false;
        }
        self.makes.reading.set(self.makes.reading.get() + 1);
        let body = n.child_by_field_name("body").unwrap_or(n);
        let test = self.test(n, body, &[], class);
        let names = Known::new(&test, defines, &|_| None);
        let only = unclear::only_makes(body, self.source, &names, defines);
        self.makes.reading.set(self.makes.reading.get() - 1);
        self.makes.functions.borrow_mut().insert(key, only);
        only
    }

    /// The set-up of the class at `class`, or at 0 that of all tests.
    fn set_up(&self, class: usize, defines: &dyn Fn(&str) -> bool) -> Rc<SetUp<'s>> {
        // Those above it first.
        let mut line = vec![class];
        while let Some(base) = line.last().and_then(|c| self.bases.get(c))
            && line.len() < ABOVE
            && !self.makes.set_ups.borrow().contains_key(base)
            && !line.contains(base)
        {
            line.push(*base);
        }
        let all = line.into_iter().rev();
        let last = all.map(|c| self.read_set_up(c, defines)).last();
        last.unwrap_or_default()
    }

    fn read_set_up(&self, class: usize, defines: &dyn Fn(&str) -> bool) -> Rc<SetUp<'s>> {
        let known = |c: &usize| self.makes.set_ups.borrow().get(c).cloned();
        if let Some(known) = known(&class) {
            return known;
        }
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let above = self.bases.get(&class).and_then(known);
        let mut out = SetUp {
            sets: above.iter().flat_map(|a| a.sets.clone()).collect(),
            runs: above.iter().any(|a| a.runs),
            changed: above.iter().flat_map(|a| a.changed.clone()).collect(),
        };
        let mut all: Vec<Node<'t>> = Vec::new();
        let body = self.bodies.get(&class);
        for s in body.map(|b| children(*b)).unwrap_or_default() {
            if let Some(name) = left_of(s).filter(|l| l.kind() == "identifier") {
                out.sets.insert(text(name));
                all.push(s);
            }
        }
        for hook in self.set_ups.get(&class).into_iter().flatten() {
            preorder(*hook, |n, _| {
                let statement = Some(n).filter(|n| n.kind() == "expression_statement");
                let left = statement.and_then(left_of);
                out.sets.extend(left.and_then(|l| of_self(l, self.source)));
                Visit::Descend
            });
            all.push(*hook);
        }
        // While it is read, what it sets is what it says.
        let sets = out.sets.clone();
        let keep = |s: SetUp<'s>| {
            let s = Rc::new(s);
            self.makes.set_ups.borrow_mut().insert(class, s.clone());
            s
        };
        keep(SetUp {
            sets,
            ..SetUp::default()
        });
        for n in all {
            if !self.only_makes(n, Some(class).filter(|c| *c > 0), defines) {
                out.runs = true;
                let asks_for = parameters(n, self.source);
                out.changed.extend(self.asked_for(asks_for));
            }
        }
        if out.runs {
            out.sets.clear();
        }
        keep(out)
    }

    /// Whether all that a class extends is read, or of the library.
    fn is_above_known(&self, class: usize) -> bool {
        let of = self.bodies.get(&class).and_then(|b| b.parent());
        let of = of.and_then(|c| c.child_by_field_name("superclasses"));
        self.bases.contains_key(&class)
            || of.map(children).unwrap_or_default().iter().all(|b| {
                let root = self.roots.of(*b, self.source);
                let own = self.code.contains(root) || self.of_tests.contains(root);
                !own && !self.star && self.imports.contains_key(root)
            })
    }

    /// These fixtures of the file, and those that they ask for.
    fn asked_for(&self, names: Vec<&'s str>) -> BTreeSet<&'s str> {
        let mut all = BTreeSet::new();
        let mut next = names;
        while let Some(name) = next.pop() {
            if let Some((function, ..)) = self.fixtures.get(name)
                && all.len() < FIXTURES
                && all.insert(name)
            {
                next.extend(parameters(*function, self.source));
            }
        }
        all
    }
}

/// The fixtures of a file for the tests of others: for one that only makes an
/// object, whether that is a mock.
pub(in crate::dataflow) fn fixtures<'s>(
    root: Node<'_>,
    source: &'s str,
) -> Vec<(&'s str, Option<bool>)> {
    let file = FileStandIns::new(root, source, "conftest.py");
    let all = file.fixtures.iter().map(|(name, (function, class, _))| {
        // What the project defines is not known yet: it may be anything.
        let only = class.is_none() && file.only_makes(*function, None, &|_| true);
        let mock = || {
            let given = file.fixture(name).map(|f| &f.index);
            given.is_some_and(|i| i.answers(&Place::of(GIVEN), 0) == Some(Says::Yes))
        };
        (*name, only.then(mock))
    });
    all.collect()
}

/// What a statement gives a value.
fn left_of(statement: Node<'_>) -> Option<Node<'_>> {
    let assignment = statement.named_child(0)?;
    let left = assignment.child_by_field_name("left");
    left.filter(|_| assignment.kind() == "assignment")
}

/// The `order` of `self.order`.
fn of_self<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let of = n.child_by_field_name("object")?;
    matches!(node_text(of, source), "self" | "cls").then_some(())?;
    Some(node_text(n.child_by_field_name("attribute")?, source).trim())
}

/// What is known of the names of a test, with what was made for it.
pub(in crate::dataflow) struct Known<'a, 'f, 't, 's> {
    test: &'a TestStandIns<'f, 't, 's>,
    /// The parameters that a fixture gives which only makes things.
    made: BTreeSet<&'s str>,
    /// Those of them that are mocks, of a `conftest.py`.
    mocks: BTreeSet<&'s str>,
    /// What is on `self`.
    of_self: Rc<SetUp<'s>>,
    /// Whether the code ran before the test begins.
    ran: bool,
}

impl<'a, 'f, 't, 's> Known<'a, 'f, 't, 's> {
    pub(in crate::dataflow) fn new(
        test: &'a TestStandIns<'f, 't, 's>,
        defines: &dyn Fn(&str) -> bool,
        elsewhere: &dyn Fn(&str) -> Option<bool>,
    ) -> Self {
        let file = test.file;
        let of_self = test.scope.class.map(|c| file.set_up(c, defines));
        let (of_self, of_all) = (of_self.unwrap_or_default(), file.set_up(0, defines));
        let mut ran = of_self.runs || of_all.runs;
        let (mut made, mut changed) = (BTreeSet::new(), BTreeSet::new());
        for name in &test.scope.fixtures {
            let Some((function, class, _)) = file.fixtures.get(name) else {
                continue;
            };
            // `return self.order`
            let known = class.is_none() || !of_self.runs;
            if known && file.only_makes(*function, *class, defines) {
                made.insert(*name);
            } else {
                ran = true;
                changed.extend(file.asked_for(vec![name]));
            }
        }
        made.retain(|n| {
            let changed = [&changed, &of_self.changed, &of_all.changed];
            test.scope.params.contains(n) && !changed.iter().any(|c| c.contains(n))
        });
        let of_file = |n: &str| file.fixtures.contains_key(n) || file.imports.contains_key(n);
        let known = |n: &&str| {
            made.contains(n)
                || test.given.contains(n)
                || matches!(*n, "self" | "cls")
                || TOOLS.contains(n)
                || !of_file(n) && elsewhere(n).is_some()
        };
        let mut mocks = BTreeSet::new();
        if test.scope.params.iter().all(known) {
            let others = test.scope.params.iter().filter(|n| !of_file(n));
            let others: Vec<_> = others.filter_map(|n| Some((*n, elsewhere(n)?))).collect();
            mocks.extend(others.iter().filter(|o| o.1).map(|o| o.0));
            made.extend(others.iter().filter(|o| !o.1).map(|o| o.0));
        }
        Self {
            test,
            made,
            mocks,
            of_self,
            ran,
        }
    }

    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.test.file.source).trim()
    }
}

impl<'t> Names<'t> for Known<'_, '_, 't, '_> {
    fn is_replaced(&self, callee: Node<'t>) -> bool {
        let says = self.test.asks(callee, Index::answers, &|| self.ran);
        matches!(says, Some(Says::Yes | Says::Since(_)))
            || !self.mocks.is_empty() && {
                let mut of = callee;
                for _ in 0..ABOVE {
                    let object = Some(of).filter(|n| n.kind() == "attribute");
                    of = object
                        .and_then(|n| n.child_by_field_name("object"))
                        .unwrap_or(of);
                }
                of.kind() == "identifier" && self.mocks.contains(self.text(of))
            }
    }

    fn is_own(&self, n: Node<'t>) -> bool {
        self.is_replaced(n) || {
            let says = self.test.asks(n, Index::holds, &|| self.ran);
            matches!(says, Some(Says::Yes | Says::Since(_)))
        }
    }

    fn is_code(&self, name: &str) -> bool {
        match self.test.scope.params.contains(name) {
            true => !TOOLS.contains(&name) && !self.made.contains(name),
            false => {
                let file = self.test.file;
                file.code.contains(name) || file.of_tests.contains(name)
            }
        }
    }

    fn is_made(&self, n: Node<'t>) -> bool {
        match n.kind() {
            "identifier" => self.made.contains(self.text(n)),
            _ => of_self(n, self.test.file.source).is_some_and(|m| self.of_self.sets.contains(m)),
        }
    }

    fn is_tool(&self, callee: Node<'t>) -> bool {
        let (file, scope) = (self.test.file, &self.test.scope);
        let root = file.roots.of(callee, file.source);
        // `super().setUp()`
        if root == "super" {
            let name = callee.child_by_field_name("attribute");
            return name.is_none_or(|n| is_set_up(self.text(n)))
                && scope.class.is_some_and(|c| file.is_above_known(c));
        }
        if scope.params.contains(root) {
            let name = callee.child_by_field_name("attribute");
            let name = name.map_or("", |n| self.text(n));
            let of_case = name.starts_with("assert") || matches!(name, "addCleanup" | "subTest");
            return TOOLS.contains(&root) || (root == "self" && of_case);
        }
        match file.imports.contains_key(root) {
            true => !self.is_code(root),
            false => {
                let reads = own::BUILTINS.contains(&root) || matches!(root, "getattr" | "hasattr");
                reads && self.test.is_builtin(root)
            }
        }
    }

    fn of_text(&self) -> &'static [&'static str] {
        own::OF_TEXT
    }
}
