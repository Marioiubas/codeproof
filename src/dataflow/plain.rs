//! Tests that are known from the first statement to the last (CP013), for
//! Python, JavaScript and TypeScript.
//!
//! [`super::stand_in`] asks where what an assertion looks at comes from, and
//! gives up where the test calls anything of the code. But a test that makes
//! an `Order(1, 100)`, has a patched `get_order` give it back and asserts its
//! `total` calls the code only to have it hold a number, and what a mock
//! recorded is the test's own when nothing but the test called it.
//!
//! This says so of a test in which there is nothing else. It goes through the
//! statements by a list of what may be in one: something written out, an
//! object of a class that only holds what it is given ([`super::shapes`]), a
//! stand-in with a value of that kind, a call of it, a question about it.
//! Whatever is not on the list (another call, a member that the test did not
//! give, an import, a loop, an operator on an object, a fixture) ends it, and
//! nothing is said of the test.

use super::node_text;
use super::shapes::{Shape, Shapes, children, is_literal};
use super::stand_in::SEP;
use std::collections::BTreeMap;
use std::rc::Rc;
use tree_sitter::Node;

/// How deep an expression or a block is followed.
const DEEP: usize = 16;
/// How many expressions of a test are read.
const STEPS: usize = 100_000;

/// What is known of the file around the test.
pub(super) trait Around<'t> {
    /// Whether a call of `callee` runs a stand-in, there and then.
    fn is_replaced(&self, callee: Node<'t>) -> bool;
    /// Where a name comes from that the file imports.
    fn path(&self, n: Node<'t>) -> Option<String>;
    /// Whether `name` is imported, and nothing else.
    fn is_import(&self, name: &str) -> bool;
    /// What a variable of the file holds.
    fn global(&self, name: &str) -> Option<Node<'t>>;
}

/// A value of the test's own.
#[derive(Clone)]
enum Own<'t, 's> {
    /// Written out, or made by the language of what is.
    Data,
    List(Rc<Vec<Own<'t, 's>>>),
    Object(Rc<Object<'t, 's>>),
    Function(Rc<(Vec<&'s str>, Node<'t>)>),
    /// By its number.
    StandIn(usize),
    /// How often and with what a stand-in was called.
    Record,
    /// What a stand-in gives that was told nothing.
    Nothing,
}

struct Object<'t, 's> {
    shape: &'s Shape,
    /// Where it was made.
    at: usize,
    /// The members that the test gave.
    given: BTreeMap<&'s str, Own<'t, 's>>,
}

#[derive(Default)]
struct StandIn<'t, 's> {
    gives: Option<Own<'t, 's>>,
    /// The test called it.
    called: bool,
}

/// What of a stand-in something is about, one or both: what it gave, how it
/// was called.
type About = u8;
const NONE: About = 0;
const VALUE: About = 1;
const CALLS: About = 2;

type Value<'t, 's> = (Own<'t, 's>, About);
type Args<'t, 's> = Vec<(Option<&'s str>, Node<'t>)>;

enum Expr<'t, 's> {
    Literal,
    List(Vec<Node<'t>>),
    /// Something of its parts: a dictionary, a sum.
    Of(Vec<Node<'t>>),
    Name(&'s str),
    Member(Node<'t>, &'s str),
    Item(Node<'t>, Node<'t>),
    Call(Node<'t>, Args<'t, 's>),
    New(Node<'t>, Args<'t, 's>),
    Function(Vec<&'s str>, Node<'t>),
    Other,
}

/// See the module: the first assertion of a test that says nothing of the
/// code, and whether all of them only ask how a stand-in was called.
pub(super) fn judge<'t, 's>(
    python: bool,
    body: Node<'t>,
    // The mocks that decorators give it, by the names of its parameters.
    decorators: &[Node<'t>],
    params: Vec<&'s str>,
    source: &'s str,
    shapes: &'s Shapes,
    around: &dyn Around<'t>,
) -> Option<(Node<'t>, bool)> {
    let mut test = Test {
        python,
        source,
        shapes,
        around,
        env: BTreeMap::new(),
        stand_ins: Vec::new(),
        by_name: BTreeMap::new(),
        first: None,
        about: NONE,
        left: STEPS,
    };
    let mut params = params.into_iter();
    for d in decorators {
        let name = node_text(*d, source).trim();
        if name.starts_with("pytest.mark.") && !name.contains('(') {
            continue;
        }
        let (i, takes) = test.patches(*d)?;
        if takes {
            test.env.insert(params.next()?, (Own::StandIn(i), NONE));
        }
    }
    if python && params.any(|p| !matches!(p, "mocker" | "monkeypatch")) {
        return None;
    }
    test.block(body, 0)?;
    Some((test.first?, test.about == CALLS))
}

/// What such a test does.
pub(super) fn what(only_asks: bool) -> &'static str {
    match only_asks {
        true => "calls a stand-in of its own and asserts only how that was called",
        false => {
            "replaces what it calls with a stand-in of its own and asserts only what that gives back"
        }
    }
}

struct Test<'t, 's, 'a> {
    python: bool,
    source: &'s str,
    shapes: &'s Shapes,
    around: &'a dyn Around<'t>,
    /// What the variables hold, and what of a stand-in that is about.
    env: BTreeMap<&'s str, Value<'t, 's>>,
    stand_ins: Vec<StandIn<'t, 's>>,
    /// The members that are replaced; `None` for two of one name.
    by_name: BTreeMap<&'s str, Option<usize>>,
    first: Option<Node<'t>>,
    about: About,
    /// How much of it may still be read.
    left: usize,
}

fn unquoted(text: &str) -> &str {
    text.trim_matches(['"', '\'', '`'])
}

impl Own<'_, '_> {
    fn is_data(&self) -> bool {
        match self {
            Own::Data | Own::Record => true,
            Own::List(all) => all.iter().all(Own::is_data),
            _ => false,
        }
    }

    /// Whether every member of it is one the test gave.
    fn is_whole(&self) -> bool {
        match self {
            Own::List(all) => all.iter().all(Own::is_whole),
            Own::Object(o) => {
                let mut fields = o.shape.fields.keys();
                o.shape.by_fields
                    && fields.all(|f| o.given.get(f.as_str()).is_some_and(Own::is_whole))
            }
            _ => self.is_data(),
        }
    }
}

impl<'t, 's> Test<'t, 's, '_> {
    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn read(&self, n: Node<'t>) -> Expr<'t, 's> {
        self.reads(n).unwrap_or(Expr::Other)
    }

    fn reads(&self, n: Node<'t>) -> Option<Expr<'t, 's>> {
        let n = super::js_stand_ins::bare(n);
        let field = |f| n.child_by_field_name(f);
        let args = || {
            let all = field("arguments").map(children).unwrap_or_default();
            all.into_iter()
                .map(|a| match a.kind() {
                    "keyword_argument" => Some((
                        Some(self.text(a.child_by_field_name("name")?)),
                        a.child_by_field_name("value")?,
                    )),
                    _ => Some((None, a)),
                })
                .collect::<Option<Vec<_>>>()
        };
        Some(match n.kind() {
            "await" => return self.reads(n.named_child(0)?),
            "identifier" => Expr::Name(self.text(n)),
            "list" | "tuple" | "array" => Expr::List(children(n)),
            _ if is_literal(n) => Expr::Literal,
            "dictionary" | "object" => {
                let mut of = Vec::new();
                for pair in children(n) {
                    let key = pair.child_by_field_name("key")?;
                    of.extend((!is_literal(key)).then_some(key));
                    of.push(pair.child_by_field_name("value")?);
                }
                Expr::Of(of)
            }
            "unary_operator"
            | "binary_operator"
            | "unary_expression"
            | "binary_expression"
            | "comparison_operator" => Expr::Of(children(n)),
            "attribute" => Expr::Member(field("object")?, self.text(field("attribute")?)),
            "member_expression" => Expr::Member(field("object")?, self.text(field("property")?)),
            "subscript" => Expr::Item(field("value")?, field("subscript")?),
            "subscript_expression" => Expr::Item(field("object")?, field("index")?),
            "call" => Expr::Call(field("function")?, args()?),
            "call_expression" => Expr::Call(super::helpers::js_callee(n)?, args()?),
            "new_expression" => Expr::New(field("constructor")?, args()?),
            "lambda" | "arrow_function" | "function_definition" | "function_expression" => {
                let mut params = field("parameters").map(children).unwrap_or_default();
                params.extend(field("parameter"));
                let params = params.into_iter().map(|p| {
                    let name = p.child_by_field_name("pattern").unwrap_or(p);
                    (name.kind() == "identifier").then(|| self.text(name))
                });
                let mut body = field("body")?;
                if matches!(body.kind(), "block" | "statement_block") {
                    let [only] = children(body)[..] else {
                        return None;
                    };
                    body = only
                        .named_child(0)
                        .filter(|_| only.kind() == "return_statement")?;
                }
                Expr::Function(params.collect::<Option<_>>()?, body)
            }
            _ => return None,
        })
    }

    /// The statements of the test, or of a `with` in it.
    fn block(&mut self, body: Node<'t>, depth: usize) -> Option<()> {
        if !matches!(body.kind(), "block" | "statement_block") {
            return self.statement(body);
        }
        for n in children(body) {
            match n.kind() {
                "pass_statement" => {}
                "expression_statement" => self.statement(n.named_child(0)?)?,
                "assert_statement" => {
                    let about = self.holds(n.named_child(0)?, 0)?;
                    self.asserts(n, about);
                }
                "lexical_declaration" | "variable_declaration" => {
                    for d in children(n) {
                        let name = d.child_by_field_name("name")?;
                        self.sets(name, d.child_by_field_name("value")?)?;
                    }
                }
                "function_definition" => self.sets(n.child_by_field_name("name")?, n)?,
                "with_statement" if depth < DEEP => {
                    for item in children(*children(n).first()?) {
                        let of = item.child_by_field_name("value")?;
                        let alias = of.child_by_field_name("alias");
                        let call = alias.map_or(Some(of), |_| of.named_child(0))?;
                        let (i, takes) = self.patches(call)?;
                        if let Some(name) = alias {
                            let name = name.named_child(0).filter(|n| n.kind() == "identifier")?;
                            let own = takes.then_some(Own::StandIn(i))?;
                            self.env.insert(self.text(name), (own, NONE));
                        }
                    }
                    self.block(n.child_by_field_name("body")?, depth + 1)?;
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn statement(&mut self, n: Node<'t>) -> Option<()> {
        let n = super::js_stand_ins::bare(n);
        if matches!(n.kind(), "assignment" | "assignment_expression") {
            let left = n.child_by_field_name("left")?;
            return self.sets(left, n.child_by_field_name("right")?);
        }
        if n.kind() == "string" {
            return Some(());
        }
        if let Some(about) = self.asks(n)? {
            self.asserts(n, about);
            return Some(());
        }
        self.eval(n, 0).map(|_| ())
    }

    fn asserts(&mut self, n: Node<'t>, about: About) {
        if about != NONE {
            self.first.get_or_insert(n);
        }
        self.about |= about;
    }

    fn sets(&mut self, left: Node<'t>, right: Node<'t>) -> Option<()> {
        let value = match self.read(right) {
            Expr::Function(params, body) => (Own::Function(Rc::new((params, body))), NONE),
            _ => self.eval(right, 0)?,
        };
        match self.read(left) {
            Expr::Name(name) => drop(self.env.insert(name, value)),
            Expr::Member(of, name) => match (self.eval(of, 0)?.0, value.0) {
                (Own::StandIn(i), value) if self.python && name == "return_value" => {
                    self.stand_ins[i].gives = Some(value);
                }
                (Own::Object(o), Own::StandIn(i)) if o.shape.methods.contains(name) => {
                    self.replaces(name, i)?;
                }
                _ => return None,
            },
            _ => return None,
        }
        Some(())
    }

    /// From here on, the member `name` is the stand-in `i`.
    fn replaces(&mut self, name: &'s str, i: usize) -> Option<()> {
        self.by_name
            .entry(name)
            .and_modify(|n| *n = None)
            .or_insert(Some(i));
        (!name.starts_with("__")).then_some(())
    }

    fn stand_in(&mut self, gives: Option<Own<'t, 's>>) -> usize {
        self.stand_ins.push(StandIn {
            gives,
            called: false,
        });
        self.stand_ins.len() - 1
    }

    /// A function that is put in the place of another.
    fn function(&self, n: Node<'t>) -> Option<Own<'t, 's>> {
        match self.read(n) {
            Expr::Function(params, body) => Some(Own::Function(Rc::new((params, body)))),
            Expr::Name(name) => {
                let known = self.env.get(name).map(|(own, _)| own.clone());
                known.filter(|own| matches!(own, Own::Function(_)))
            }
            _ => None,
        }
    }

    /// `patch("shop.service.get_order", return_value=7)` and its like, of
    /// `unittest.mock` and pytest: the stand-in, and whether the test is given
    /// it.
    fn patches(&mut self, n: Node<'t>) -> Option<(usize, bool)> {
        let Expr::Call(f, args) = self.read(n) else {
            return None;
        };
        let name = self.text(f);
        let mut by_place = args.iter().filter(|(name, _)| name.is_none());
        let first = by_place.next()?.1;
        let mut name = match name.trim_start_matches("mock.") {
            "patch" | "mocker.patch" => self.text(first).rsplit('.').next()?,
            "monkeypatch.setattr" if first.kind() == "string" => {
                self.text(first).rsplit('.').next()?
            }
            "patch.object" | "mocker.patch.object" | "monkeypatch.setattr" => {
                self.receiver(first)?;
                let name = by_place.next()?.1;
                (name.kind() == "string").then(|| self.text(name))?
            }
            _ => return None,
        };
        name = unquoted(name);
        let new = by_place.next().map(|(_, v)| self.function(*v));
        let mut gives = match new {
            Some(f) => Some(f?),
            None if self.text(f).ends_with("setattr") => return None,
            None => None,
        };
        let takes = gives.is_none();
        for (option, value) in args
            .iter()
            .filter_map(|(name, v)| Some((name.as_ref()?, v)))
        {
            match *option {
                "return_value" if takes => gives = Some(self.eval(*value, 0)?.0),
                _ => return None,
            }
        }
        let i = self.stand_in(gives);
        self.replaces(name, i)?;
        Some((i, takes))
    }

    /// Whether `n` is a module or class that is imported, or an object of the
    /// test: reading a member of it runs nothing.
    fn receiver(&mut self, n: Node<'t>) -> Option<()> {
        let mut of = n;
        for _ in 0..DEEP {
            match self.read(of) {
                Expr::Member(o, _) => of = o,
                Expr::Name(name) if !self.env.contains_key(name) => {
                    return self.around.is_import(name).then_some(());
                }
                _ => break,
            }
        }
        matches!(self.eval(n, 1)?.0, Own::Object(_)).then_some(())
    }

    /// The stand-in that `n` names.
    fn named(&mut self, n: Node<'t>) -> Option<usize> {
        let i = match self.read(n) {
            Expr::Name(name) => match self.env.get(name) {
                Some((Own::StandIn(i), _)) => *i,
                Some(_) => return None,
                None => (*self.by_name.get(name)?)?,
            },
            Expr::Member(of, name) => {
                let i = (*self.by_name.get(name)?)?;
                self.receiver(of)?;
                i
            }
            _ => return None,
        };
        self.around.is_replaced(n).then_some(i)
    }

    /// What `n` is, and what of a stand-in it is about.
    fn eval(&mut self, n: Node<'t>, depth: usize) -> Option<Value<'t, 's>> {
        self.left = self.left.checked_sub(1).filter(|_| depth <= DEEP)?;
        Some(match self.read(n) {
            Expr::Literal => (Own::Data, NONE),
            Expr::List(all) => {
                let mut about = NONE;
                let mut own = Vec::new();
                for n in all {
                    let (value, of) = self.eval(n, depth + 1)?;
                    about |= of;
                    own.push(value);
                }
                (Own::List(Rc::new(own)), about)
            }
            Expr::Of(all) => {
                let mut about = NONE;
                for n in all {
                    let (value, of) = self.eval(n, depth + 1)?;
                    about |= of;
                    value.is_data().then_some(())?;
                }
                (Own::Data, about)
            }
            Expr::Name(name) => {
                if let Some(held) = self.env.get(name) {
                    return Some(held.clone());
                }
                if let Some(i) = self.named(n) {
                    return Some((Own::StandIn(i), NONE));
                }
                self.around.global(name).filter(|v| is_literal(*v))?;
                (Own::Data, NONE)
            }
            Expr::Member(of, name) => {
                if let Some(i) = self.named(n) {
                    return Some((Own::StandIn(i), NONE));
                }
                let (own, about) = self.eval(of, depth + 1)?;
                match own {
                    Own::Data => (Own::Data, about),
                    Own::List(_) if name == "length" => (Own::Data, about),
                    Own::Object(o) => (o.given.get(name)?.clone(), about),
                    Own::Record => (Own::Record, about),
                    Own::StandIn(i) if is_record(name) && self.stand_ins[i].called => {
                        (Own::Record, about | CALLS)
                    }
                    _ => return None,
                }
            }
            Expr::Item(of, at) => {
                let (own, about) = self.eval(of, depth + 1)?;
                self.eval(at, depth + 1)?.0.is_data().then_some(())?;
                match own {
                    Own::List(all) => (
                        all.get(self.text(at).parse::<usize>().ok()?)?.clone(),
                        about,
                    ),
                    own if own.is_data() => (own, about),
                    _ => return None,
                }
            }
            Expr::New(of, args) => (self.makes(of, args, n, depth)?, NONE),
            Expr::Call(f, args) => self.calls(n, f, args, depth)?,
            Expr::Function(..) | Expr::Other => return None,
        })
    }

    /// An object of a class that only holds what it is given.
    fn makes(
        &mut self,
        class: Node<'t>,
        args: Args<'t, 's>,
        n: Node<'t>,
        depth: usize,
    ) -> Option<Own<'t, 's>> {
        if !self.python && self.text(class) == "Date" && !self.around.is_import("Date") {
            return self.is_of_data(args, depth).then_some(Own::Data);
        }
        let path = self.around.path(class)?;
        let (module, name) = path.rsplit_once(SEP)?;
        let (language, name) = match (self.python, name) {
            (true, name) => ("py", name),
            (false, "default") => ("js", self.text(class)),
            (false, name) => ("js", name),
        };
        let shape = self.shapes.get(&format!("{language}:{name}"))?.as_ref()?;
        let mut parts = shape.fields.keys().map(String::as_str).chain([name]);
        if !shape.is_of(module) || parts.any(|p| self.by_name.contains_key(p)) {
            return None;
        }
        let mut by_param = BTreeMap::new();
        for (i, (name, value)) in args.into_iter().enumerate() {
            let param = match name {
                None => shape.params.get(i)?,
                Some(name) => shape.params.iter().find(|p| *p == name)?,
            };
            by_param.insert(param, self.eval(value, depth + 1)?.0);
        }
        let fields = shape.fields.iter();
        let given = fields.filter_map(|(f, p)| Some((f.as_str(), by_param.get(p.as_ref()?)?)));
        Some(Own::Object(Rc::new(Object {
            shape,
            at: n.start_byte(),
            given: given.map(|(f, own)| (f, own.clone())).collect(),
        })))
    }

    fn is_of_data(&mut self, args: Args<'t, 's>, depth: usize) -> bool {
        let mut args = args.into_iter();
        args.all(|(_, v)| self.eval(v, depth + 1).is_some_and(|v| v.0.is_data()))
    }

    fn calls(
        &mut self,
        n: Node<'t>,
        f: Node<'t>,
        args: Args<'t, 's>,
        depth: usize,
    ) -> Option<Value<'t, 's>> {
        if let Some(i) = self.named(f) {
            let mut given = Vec::new();
            for (name, value) in args {
                given.push((name, self.eval(value, depth + 1)?.0));
            }
            self.stand_ins[i].called = true;
            let own = match self.stand_ins[i].gives.clone() {
                None => Own::Nothing,
                Some(Own::Function(f)) => self.runs(&f, given, depth)?,
                Some(own) => own,
            };
            return Some((own, VALUE));
        }
        let name = self.text(f);
        let last = name.rsplit('.').next()?;
        // What is replaced elsewhere, or not yet, is the code.
        if self.by_name.contains_key(last) {
            return None;
        }
        if self.python {
            if name.starts_with("mocker.patch") || name == "monkeypatch.setattr" {
                let (i, takes) = self.patches(n)?;
                return Some((if takes { Own::StandIn(i) } else { Own::Nothing }, NONE));
            }
            let path = self.around.path(f);
            let path = path.as_deref().unwrap_or("");
            if matches!(last, "AsyncMock" | "MagicMock" | "Mock") && path.contains("mock") {
                let gives = match args[..] {
                    [] => None,
                    [(Some("return_value"), v)] => Some(self.eval(v, depth + 1)?.0),
                    _ => return None,
                };
                return Some((Own::StandIn(self.stand_in(gives)), NONE));
            }
            if is_library(path) || (path.is_empty() && BUILTINS.contains(&name)) {
                let mut about = NONE;
                for (_, v) in args {
                    let (own, of) = self.eval(v, depth + 1)?;
                    about |= of;
                    (own.is_data() || name == "len" && matches!(own, Own::List(_))).then_some(())?;
                }
                return Some((Own::Data, about));
            }
            return Some((self.makes(f, args, n, depth)?, NONE));
        }
        let tool = name.trim_start_matches("t.");
        match (tool, &args[..]) {
            ("mock.method", [(_, on), (_, name), (_, f)]) => {
                self.receiver(*on)?;
                let f = self.function(*f)?;
                let i = self.stand_in(Some(f));
                self.replaces(unquoted(self.text(*name)), i)?;
                Some((Own::StandIn(i), NONE))
            }
            ("vi.spyOn" | "jest.spyOn", [(_, on), (_, name)]) => {
                self.receiver(*on)?;
                let i = self.stand_in(None);
                self.replaces(unquoted(self.text(*name)), i)?;
                Some((Own::StandIn(i), NONE))
            }
            ("mock.fn" | "vi.fn" | "jest.fn", []) => {
                Some((Own::StandIn(self.stand_in(None)), NONE))
            }
            ("mock.fn" | "vi.fn" | "jest.fn", [(_, f)]) => {
                let f = self.function(*f)?;
                Some((Own::StandIn(self.stand_in(Some(f))), NONE))
            }
            _ => {
                let Expr::Member(of, name) = self.read(f) else {
                    return None;
                };
                match (self.eval(of, depth + 1)?, name, &args[..]) {
                    ((Own::Record, about), "callCount", []) => Some((Own::Record, about)),
                    ((Own::StandIn(i), _), "mockReturnValue" | "mockResolvedValue", [(_, v)]) => {
                        let own = self.eval(*v, depth + 1)?.0;
                        self.stand_ins[i].gives = Some(own);
                        Some((Own::StandIn(i), NONE))
                    }
                    ((Own::StandIn(i), _), "mockImplementation", [(_, f)]) => {
                        self.stand_ins[i].gives = Some(self.function(*f)?);
                        Some((Own::StandIn(i), NONE))
                    }
                    _ => None,
                }
            }
        }
    }

    /// What a function of the test gives back for these arguments.
    fn runs(
        &mut self,
        f: &(Vec<&'s str>, Node<'t>),
        args: Vec<(Option<&'s str>, Own<'t, 's>)>,
        depth: usize,
    ) -> Option<Own<'t, 's>> {
        let mut outer = Vec::new();
        for (i, (name, own)) in args.into_iter().enumerate() {
            // More than it takes: JavaScript leaves them out.
            if let Some(p) = name.or_else(|| f.0.get(i).copied()) {
                outer.push((p, self.env.insert(p, (own, NONE))));
            }
        }
        let own = self.eval(f.1, depth + 1);
        for (p, held) in outer.into_iter().rev() {
            match held {
                Some(held) => self.env.insert(p, held),
                None => self.env.remove(p),
            };
        }
        own.map(|(own, _)| own)
    }

    /// What of a stand-in a condition is about.
    fn holds(&mut self, n: Node<'t>, depth: usize) -> Option<About> {
        if depth > DEEP {
            return None;
        }
        match n.kind() {
            "parenthesized_expression" | "not_operator" => {
                return self.holds(*children(n).first()?, depth + 1);
            }
            "boolean_operator" => {
                let left = self.holds(n.child_by_field_name("left")?, depth + 1)?;
                return Some(left | self.holds(n.child_by_field_name("right")?, depth + 1)?);
            }
            "comparison_operator" => {
                let [a, b] = children(n)[..] else {
                    return None;
                };
                match self.source.get(a.end_byte()..b.start_byte())?.trim() {
                    "==" | "!=" => return self.same(a, b, false),
                    "is" | "is not" => return self.same(a, b, true),
                    _ => {}
                }
            }
            _ => {}
        }
        // What it is, and not what of.
        if let Expr::Call(f, args) = self.read(n)
            && self.text(f) == "isinstance"
        {
            return Some(self.eval(args.first()?.1, 0)?.1);
        }
        let (own, about) = self.eval(n, 0)?;
        own.is_data().then_some(about)
    }

    /// The same for `a` and `b`, compared by what they hold or as they are.
    fn same(&mut self, a: Node<'t>, b: Node<'t>, themselves: bool) -> Option<About> {
        let (a, of_a) = self.eval(a, 0)?;
        let (b, of_b) = self.eval(b, 0)?;
        let whole = a.is_whole() && b.is_whole();
        let own = match (&a, &b) {
            (Own::Object(a), Own::Object(b)) if a.at == b.at => {
                themselves || whole || !a.shape.by_fields
            }
            (Own::Object(_), Own::Object(_)) => whole && !themselves,
            // `is not None`
            (Own::Object(_), Own::Data) | (Own::Data, Own::Object(_)) => themselves,
            _ => whole,
        };
        own.then_some(of_a | of_b)
    }

    /// For an assertion that is a call, what of a stand-in it is about.
    fn asks(&mut self, n: Node<'t>) -> Option<Option<About>> {
        let Expr::Call(f, args) = self.read(n) else {
            return Some(None);
        };
        let at = |i: usize| args.get(i).map(|(_, v)| *v);
        let compares = |themselves| Some((at(0)?, at(1)?, themselves));
        let (of, name) = match self.read(f) {
            Expr::Member(of, name) => (of, name),
            Expr::Name("assert") if !self.python => (f, "ok"),
            _ => return Some(None),
        };
        let what = self.text(of);
        let (a, b, themselves) = if self.python && what == "self" {
            match name {
                "assertEqual" | "assertEquals" | "assertNotEqual" => compares(false)?,
                "assertIs" | "assertIsNot" => compares(true)?,
                "assertTrue" | "assertFalse" => return self.holds(at(0)?, 0).map(Some),
                "assertIsInstance" => return Some(Some(self.eval(at(0)?, 0)?.1)),
                _ => return None,
            }
        } else if self.python {
            if !name.starts_with("assert_") {
                return Some(None);
            }
            return self.asks_for_calls(of, name, args).map(Some);
        } else if what == "assert" {
            if self.around.path(of).is_none_or(|p| p.starts_with('.')) {
                return None;
            }
            match name {
                "equal" | "strictEqual" | "notEqual" | "notStrictEqual" => compares(true)?,
                "deepEqual" | "deepStrictEqual" => compares(false)?,
                "ok" => return self.holds(at(0)?, 0).map(Some),
                _ => return None,
            }
        } else if let Expr::Call(expect, of) = self.read(of)
            && self.text(expect) == "expect"
        {
            let of = of.first()?.1;
            match name {
                "toBe" => (of, at(0)?, true),
                "toEqual" | "toStrictEqual" => (of, at(0)?, false),
                _ => return self.asks_for_calls(of, name, args).map(Some),
            }
        } else {
            return Some(None);
        };
        self.same(a, b, themselves).map(Some)
    }

    /// `m.assert_called_once_with(1)`, `expect(m).toHaveBeenCalledWith(1)`:
    /// of the test alone, when it called the stand-in itself.
    fn asks_for_calls(&mut self, of: Node<'t>, name: &str, args: Args<'t, 's>) -> Option<About> {
        let Own::StandIn(i) = self.eval(of, 0)?.0 else {
            return None;
        };
        for (_, v) in args {
            self.eval(v, 0)?.0.is_whole().then_some(())?;
        }
        (self.stand_ins[i].called && ASKS.contains(&name)).then_some(CALLS)
    }
}

const ASKS: &[&str] = &[
    "assert_any_call",
    "assert_awaited",
    "assert_awaited_once",
    "assert_awaited_once_with",
    "assert_awaited_with",
    "assert_called",
    "assert_called_once",
    "assert_called_once_with",
    "assert_called_with",
    "toBeCalled",
    "toBeCalledTimes",
    "toBeCalledWith",
    "toHaveBeenCalled",
    "toHaveBeenCalledOnce",
    "toHaveBeenCalledTimes",
    "toHaveBeenCalledWith",
    "toHaveBeenLastCalledWith",
];

/// Whether a member of a mock says how that was called.
fn is_record(name: &str) -> bool {
    matches!(
        name,
        "await_count"
            | "call_args"
            | "call_args_list"
            | "call_count"
            | "called"
            | "mock"
            | "mock_calls"
    )
}

/// What of Python's library runs nothing and has no memory.
fn is_library(path: &str) -> bool {
    let (module, name) = path.split_once(SEP).unwrap_or((path, ""));
    match module {
        "datetime" | "decimal" | "fractions" | "math" | "uuid" => true,
        "time" => matches!(name, "monotonic" | "perf_counter" | "time"),
        "types" => name == "SimpleNamespace",
        _ => false,
    }
}

const BUILTINS: &[&str] = &[
    "abs", "bool", "dict", "float", "int", "len", "list", "max", "min", "repr", "round", "set",
    "sorted", "str", "sum", "tuple",
];
