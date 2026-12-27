//! The classes of the project whose objects only hold what they are given
//! (CP013), for Python, JavaScript and TypeScript.
//!
//! A test that is given its own `Order(1, 100)` back and reads `total` sees
//! what it wrote there itself, if the constructor does no more than to keep
//! it. That is said of a class by a list of what may be in it, and never the
//! other way round: each statement of the constructor sets a member to one of
//! its parameters or to a literal (for a `@dataclass`: each field is annotated,
//! and has no default or a literal one), and nothing takes part in how a
//! member is set, read or compared: no base, no decorator, no metaclass, no
//! `__eq__`, no property of that name, no value put on the class later. All
//! other classes are not in the index, and what is not in it is not judged.

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// See the module.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Shape {
    /// The file that defines it, without its ending.
    pub home: String,
    /// The members the constructor sets, and to which parameter: none for a
    /// literal.
    pub fields: BTreeMap<String, Option<String>>,
    /// The parameters, in order.
    pub params: Vec<String>,
    /// What else it has: methods, properties, what is the same for all.
    pub others: BTreeSet<String>,
    /// Two of them are equal when all fields are.
    pub by_fields: bool,
}

/// By `py:Order` and `js:Order`; `None` for one that is not of this kind. A
/// function `pay` is there as `py:.pay`, the methods of any class `Order` as
/// the `others` of `py:#Order`, a member `paid` that something sets on an
/// object or a class as `py:!paid`, one of a name that is not written out as
/// `py:!`, and a fixture `order` of a `conftest.py` that only makes an object
/// as `py:@order`; `by_fields` says of it that the object is a mock.
pub type Shapes = BTreeMap<String, Option<Shape>>;

/// Those of the whole project. Of two classes of one name it is not known
/// which is meant.
pub fn settle(files: Vec<(String, Shapes)>) -> Shapes {
    let mut all = Shapes::new();
    for (path, shapes) in files {
        let home = path.rsplit_once('.').map_or(&*path, |(stem, _)| stem);
        for (name, mut shape) in shapes {
            if name.contains(":.") || name.contains(":!") {
                all.insert(name, shape);
                continue;
            }
            if name.contains(":@") {
                if home == "conftest" || home.ends_with("/conftest") {
                    let entry = all.entry(name).or_insert_with(|| shape.clone());
                    *entry = entry.take().filter(|s| Some(s) == shape.as_ref());
                }
                continue;
            }
            if let Some(shape) = &mut shape {
                shape.home = home.to_string();
            }
            all.entry(name).and_modify(|s| *s = None).or_insert(shape);
        }
    }
    all.retain(|_, shape| shape.is_some());
    all
}

/// Whether the fixture `name` of a `conftest.py` only makes an object, and
/// then whether that is a mock.
pub(super) fn made_by_fixture(shapes: Option<&Shapes>, name: &str) -> Option<bool> {
    let shape = shapes?.get(&format!("py:@{name}"))?.as_ref()?;
    Some(shape.by_fields)
}

/// What a file says of classes: those it defines, and those it uses in a way
/// that may change them, which are none of this kind.
struct Reader<'t, 's> {
    source: &'s str,
    language: &'static str,
    out: Shapes,
    /// Names that are only called, extended or asked for a member.
    plain: BTreeSet<usize>,
    /// `Order.prototype`, as something a spy is put on.
    spied: BTreeSet<usize>,
    /// `dataclass` and `dataclasses.dataclass`, as the file has it from
    /// Python's own library, and what it has from elsewhere.
    dataclass: BTreeSet<String>,
    imported: BTreeSet<&'s str>,
    /// `Row` of `import Order as Row`, and what that is.
    aliases: BTreeMap<&'s str, &'s str>,
    /// The members that something sets: `self.paid = …`, `setattr(order,
    /// "paid", …)`, `patch("shop.Order.paid")`. Empty for one that is not
    /// written out.
    assigned: BTreeSet<&'s str>,
    /// What a loop goes over.
    looped: BTreeSet<usize>,
    /// The decorators of a class, by its node.
    above: BTreeMap<usize, Vec<Node<'t>>>,
}

pub fn python(root: Node<'_>, source: &str) -> Shapes {
    let mut r = Reader::new("py", source);
    preorder(root, |n, _| r.python(n));
    let set = r.assigned.iter().map(|m| format!("py:!{m}"));
    r.out.extend(set.map(|m| (m, Some(Shape::default()))));
    // Fixtures for the tests of other files.
    if source.contains("fixture") && !source.contains("def test_") {
        for (name, made) in super::py_stand_ins::fixtures(root, source) {
            let of = made.map(|by_fields| Shape {
                by_fields,
                ..Shape::default()
            });
            r.out.insert(format!("py:@{name}"), of);
        }
    }
    r.out
}

pub fn js(root: Node<'_>, source: &str) -> Shapes {
    let mut r = Reader::new("js", source);
    preorder(root, |n, _| r.js(n));
    r.out
}

const LITERAL: &[&str] = &[
    "array",
    "comment",
    "concatenated_string",
    "dictionary",
    "escape_sequence",
    "false",
    "float",
    "integer",
    "list",
    "none",
    "null",
    "number",
    "object",
    "pair",
    "parenthesized_expression",
    "property_identifier",
    "string",
    "string_content",
    "string_end",
    "string_fragment",
    "string_start",
    "template_string",
    "true",
    "tuple",
    "unary_expression",
    "unary_operator",
    "undefined",
];

/// Whether a value is written out, whole.
pub(super) fn is_literal(n: Node<'_>) -> bool {
    let mut only = true;
    preorder(n, |c, _| {
        only &= !c.is_named() || LITERAL.contains(&c.kind());
        if only { Visit::Descend } else { Visit::Stop }
    });
    only
}

pub(super) fn children(n: Node<'_>) -> Vec<Node<'_>> {
    let mut w = n.walk();
    n.named_children(&mut w)
        .filter(|c| c.kind() != "comment")
        .collect()
}

/// What reads a class that it is given, and leaves it as it is.
const PY_READERS: &[&str] = &[
    "Depends",
    "cast",
    "create_autospec",
    "isinstance",
    "issubclass",
    "query",
];
/// How many members of members are followed.
const DEEP: usize = 16;

/// The first name of `Order.prototype.pay`.
fn first(mut n: Node<'_>) -> Node<'_> {
    while let Some(of) = n
        .child_by_field_name("object")
        .or_else(|| n.child_by_field_name("value"))
    {
        n = of;
    }
    n
}

impl<'t, 's> Reader<'t, 's> {
    fn new(language: &'static str, source: &'s str) -> Self {
        Self {
            source,
            language,
            out: Shapes::new(),
            plain: BTreeSet::new(),
            spied: BTreeSet::new(),
            dataclass: BTreeSet::new(),
            imported: BTreeSet::new(),
            aliases: BTreeMap::new(),
            assigned: BTreeSet::new(),
            looped: BTreeSet::new(),
            above: BTreeMap::new(),
        }
    }

    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn note(&mut self, name: &str, shape: Option<Shape>) {
        let name = format!("{}:{name}", self.language);
        self.out
            .entry(name)
            .and_modify(|s| *s = None)
            .or_insert(shape);
    }

    /// `name` is that of a function.
    fn function(&mut self, name: Option<Node<'t>>) {
        let name = name.map(|n| self.text(n)).unwrap_or_default();
        let name = name.rsplit('.').next().unwrap_or(name);
        let name = format!("{}:.{name}", self.language);
        self.out.insert(name, Some(Shape::default()));
    }

    /// `Order` or `models.Order`, used where it may be changed.
    fn touch(&mut self, n: Node<'t>) {
        let member = n.child_by_field_name("attribute");
        let member = member.or_else(|| n.child_by_field_name("property"));
        let name = self.text(member.unwrap_or(n));
        let name = self.aliases.get(name).copied().unwrap_or(name);
        if (n.kind() == "identifier" || member.is_some()) && name.starts_with(char::is_uppercase) {
            self.note(name, None);
        }
    }

    /// A member of `n` is set: it may be one of any class that is named there.
    fn touch_all(&mut self, n: Node<'t>) {
        let mut of = Some(n);
        for _ in 0..DEEP {
            let Some(n) = of else { break };
            self.touch(n);
            of = n
                .child_by_field_name("object")
                .or_else(|| n.child_by_field_name("value"));
        }
    }

    /// An `import` of a name, and what the file calls it.
    fn alias(&mut self, import: Node<'t>) -> (&'s str, &'s str) {
        let name = import.child_by_field_name("name").unwrap_or(import);
        let alias = import.child_by_field_name("alias").unwrap_or(name);
        let (name, alias) = (self.text(name), self.text(alias));
        self.aliases.insert(alias, name);
        (name, alias)
    }

    fn python(&mut self, n: Node<'t>) -> Visit {
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "type" => return Visit::Skip,
            "import_statement" | "import_from_statement" => {
                let module = field("module_name").map(|m| self.text(m));
                let mut w = n.walk();
                for name in n.children_by_field_name("name", &mut w) {
                    match (module, self.alias(name)) {
                        (Some("dataclasses"), ("dataclass", local)) => {
                            self.dataclass.insert(local.to_string());
                        }
                        (None, ("dataclasses", local)) => {
                            self.dataclass.insert(format!("{local}.dataclass"));
                        }
                        (_, (_, local)) => drop(self.imported.insert(local)),
                    }
                }
                return Visit::Skip;
            }
            "decorated_definition" => {
                if let Some(d) = field("definition") {
                    let above = children(n).into_iter().filter(|c| c.kind() == "decorator");
                    self.above.insert(d.id(), above.collect());
                }
            }
            "function_definition" => self.function(field("name")),
            "class_definition" => {
                if let Some(name) = field("name") {
                    let methods = self.python_methods(n);
                    self.note(&format!("#{}", self.text(name)), methods);
                    let shape = self.python_class(n);
                    self.note(self.text(name), shape);
                    self.plain.insert(name.id());
                }
                let bases = field("superclasses").map(children).unwrap_or_default();
                self.plain.extend(bases.iter().map(|b| b.id()));
            }
            "call" => {
                if let Some(f) = field("function") {
                    self.plain.insert(f.id());
                    let name = self.text(f);
                    let last = name.rsplit('.').next().unwrap_or(name);
                    if PY_READERS.contains(&last)
                        || name.ends_with("patch.object")
                        || name.ends_with("monkeypatch.setattr")
                    {
                        let args = field("arguments").map(children).unwrap_or_default();
                        self.plain.extend(args.iter().map(|a| a.id()));
                    }
                    if last.ends_with("setattr") || name.contains("patch") || last == "vars" {
                        self.sets(n, last);
                    }
                }
            }
            "attribute" if field("attribute").is_some_and(|a| self.text(a) == "__dict__") => {
                self.assigned.insert("");
            }
            "attribute" => {
                let parts = [field("object"), field("attribute")];
                self.plain.extend(parts.iter().flatten().map(|p| p.id()));
                if !self.plain.contains(&n.id()) {
                    self.touch(n);
                }
            }
            "keyword_argument" => {
                self.plain.extend(field("name").map(|n| n.id()));
                if field("name").is_some_and(|n| matches!(self.text(n), "spec" | "spec_set")) {
                    self.plain.extend(field("value").map(|n| n.id()));
                }
            }
            // What is in a list or a dictionary is found there, not changed.
            "pair" => self.plain.extend(field("value").map(|n| n.id())),
            "list" | "tuple" | "set" | "comparison_operator" if !self.looped.contains(&n.id()) => {
                self.plain.extend(children(n).iter().map(|c| c.id()));
            }
            "for_statement" | "for_in_clause" => {
                self.looped.extend(field("right").map(|n| n.id()));
            }
            "assignment" | "augmented_assignment" => {
                if let Some(left) = field("left").filter(|l| l.kind() != "identifier") {
                    for left in [vec![left], children(left)].concat() {
                        let member = left.child_by_field_name("attribute");
                        self.assigned.extend(member.map(|m| self.text(m)));
                    }
                    self.touch_all(left);
                }
            }
            "delete_statement" => children(n).into_iter().for_each(|c| self.touch_all(c)),
            "identifier" if !self.plain.contains(&n.id()) => self.touch(n),
            _ => {}
        }
        Visit::Descend
    }

    /// Notes what a call of `setattr`, `patch` or the like sets.
    fn sets(&mut self, call: Node<'t>, name: &str) {
        let args = call.child_by_field_name("arguments").map(children);
        let args = args.unwrap_or_default();
        let mut written = false;
        for a in &args {
            let named = a.child_by_field_name("name").map(|n| self.text(n));
            let said = (a.kind() == "string").then(|| self.text(*a));
            let said = said.map(|t| t.trim_matches(['"', '\'']));
            written |= said.is_some();
            self.assigned.extend(named);
            self.assigned
                .extend(said.and_then(|t| t.rsplit('.').next()));
        }
        if !written && (name == "vars" || name.ends_with("setattr")) {
            self.assigned.insert("");
        }
    }

    /// The methods of a class that extends nothing and has no decorator. What
    /// its body sets, or a decorator makes, is noted as set.
    fn python_methods(&mut self, class: Node<'t>) -> Option<Shape> {
        let bases = class.child_by_field_name("superclasses").map(children);
        let whole = !self.above.contains_key(&class.id()) && bases.is_none_or(|b| b.is_empty());
        let mut shape = Shape::default();
        for n in children(class.child_by_field_name("body")?) {
            let set = n.named_child(0).and_then(|a| a.child_by_field_name("left"));
            let other = n.child_by_field_name("definition");
            let other = other.and_then(|d| d.child_by_field_name("name")).or(set);
            self.assigned.extend(other.map(|o| self.text(o)));
            if n.kind() == "function_definition" {
                let name = n.child_by_field_name("name")?;
                shape.others.insert(self.text(name).to_string());
            }
        }
        let own = ["__new__", "__getattribute__"];
        (whole && !own.iter().any(|m| shape.others.contains(*m))).then_some(shape)
    }

    fn python_class(&self, class: Node<'t>) -> Option<Shape> {
        // Only of such names it is noted where they are changed.
        let name = class.child_by_field_name("name").map(|n| self.text(n));
        if !name.is_some_and(|n| n.starts_with(char::is_uppercase)) {
            return None;
        }
        let bases = class.child_by_field_name("superclasses");
        if !bases.map(children).unwrap_or_default().is_empty() {
            return None;
        }
        let by_fields = match self.above.get(&class.id()).map(Vec::as_slice) {
            None => false,
            Some([d]) if self.is_dataclass(*d) => true,
            Some(_) => return None,
        };
        let mut shape = Shape {
            by_fields,
            ..Shape::default()
        };
        for n in children(class.child_by_field_name("body")?) {
            match n.kind() {
                "pass_statement" => {}
                "function_definition" => {
                    let name = self.text(n.child_by_field_name("name")?);
                    match name {
                        "__init__" if !shape.by_fields => self.python_constructor(n, &mut shape)?,
                        _ if name.starts_with("__") => return None,
                        _ => drop(shape.others.insert(name.to_string())),
                    }
                }
                "decorated_definition" => {
                    let of = n.child_by_field_name("definition")?;
                    let name = self.text(of.child_by_field_name("name")?);
                    if name.starts_with("__") {
                        return None;
                    }
                    shape.others.insert(name.to_string());
                }
                "expression_statement" => {
                    let of = n.named_child(0)?;
                    if of.kind() == "string" {
                        continue;
                    }
                    let name = of
                        .child_by_field_name("left")
                        .filter(|l| of.kind() == "assignment" && l.kind() == "identifier")?;
                    if !of.child_by_field_name("right").is_none_or(is_literal)
                        || self.text(name).starts_with("__")
                    {
                        return None;
                    }
                    if !shape.by_fields {
                        shape.others.insert(self.text(name).to_string());
                    } else if let Some(said) = of.child_by_field_name("type") {
                        let said = self.text(said);
                        if ["ClassVar", "InitVar", "KW_ONLY"]
                            .iter()
                            .any(|t| said.contains(t))
                        {
                            return None;
                        }
                        let name = self.text(name).to_string();
                        shape.params.push(name.clone());
                        shape.fields.insert(name.clone(), Some(name));
                    }
                }
                _ => return None,
            }
        }
        shape.checked()
    }

    /// `@dataclass`, `@dataclass(frozen=True)`
    fn is_dataclass(&self, decorator: Node<'t>) -> bool {
        let Some(d) = decorator.named_child(0) else {
            return false;
        };
        let options = d.child_by_field_name("arguments").map(children);
        let known = options.unwrap_or_default().into_iter().all(|o| {
            let name = o.child_by_field_name("name").map_or("", |n| self.text(n));
            matches!(name, "frozen" | "slots" | "kw_only" | "order")
        });
        let name = self.text(d.child_by_field_name("function").unwrap_or(d));
        let root = name.split('.').next().unwrap_or(name);
        known && self.dataclass.contains(name) && !self.imported.contains(root)
    }

    fn python_constructor(&self, f: Node<'t>, shape: &mut Shape) -> Option<()> {
        let mut params = Vec::new();
        for p in children(f.child_by_field_name("parameters")?) {
            let name = match p.kind() {
                "identifier" => p,
                "typed_parameter" => p.named_child(0)?,
                "default_parameter" | "typed_default_parameter" => p.child_by_field_name("name")?,
                "keyword_separator" | "positional_separator" => continue,
                _ => return None,
            };
            if name.kind() != "identifier" {
                return None;
            }
            params.push(self.text(name).to_string());
        }
        let own = (!params.is_empty()).then(|| params.remove(0))?;
        shape.params = params;
        for n in children(f.child_by_field_name("body")?) {
            let of = match n.kind() {
                "pass_statement" => continue,
                "expression_statement" => n.named_child(0)?,
                _ => return None,
            };
            match of.kind() {
                "string" => {}
                "assignment" => self.keeps(of, &own, "attribute", shape)?,
                _ => return None,
            }
        }
        Some(())
    }

    /// `self.total = total`, `this.paid = false`: nothing else.
    fn keeps(&self, n: Node<'t>, own: &str, member: &str, shape: &mut Shape) -> Option<()> {
        let left = n.child_by_field_name("left")?;
        let of = left.child_by_field_name("object")?;
        let name = left.child_by_field_name(member)?;
        let right = n.child_by_field_name("right")?;
        let value = self.text(right);
        let given = match right.kind() {
            "identifier" if shape.params.iter().any(|p| p == value) => Some(value.to_string()),
            _ if is_literal(right) => None,
            _ => return None,
        };
        (self.text(of) == own).then(|| {
            shape.fields.insert(self.text(name).to_string(), given);
        })
    }

    fn js(&mut self, n: Node<'t>) -> Visit {
        let field = |f| n.child_by_field_name(f);
        let plain = |n: Option<Node<'t>>, all: &mut BTreeSet<usize>| all.extend(n.map(|n| n.id()));
        // `pay: () => 1`, `exports.Order = class { … }`
        let value = field("value").or_else(|| field("right"));
        let name = ["name", "key", "property", "left"]
            .into_iter()
            .find_map(field);
        match value.map(|v| v.kind()) {
            Some("arrow_function" | "function_expression") => self.function(name),
            Some("class") => self.js_class_of(value, name),
            // `const Order = require("./order")`
            Some("call_expression")
                if value.is_some_and(|v| self.text(v).starts_with("require(")) =>
            {
                plain(name, &mut self.plain);
            }
            _ => {}
        }
        match n.kind() {
            "method_definition" | "function_declaration" => self.function(field("name")),
            "export_clause" | "class_heritage" | "type_annotation" => return Visit::Skip,
            "import_specifier" => {
                self.alias(n);
                return Visit::Skip;
            }
            "import_clause" | "namespace_import" => {
                self.plain.extend(children(n).iter().map(|c| c.id()));
            }
            "pair" => plain(field("value"), &mut self.plain),
            "array" if !self.looped.contains(&n.id()) => {
                self.plain.extend(children(n).iter().map(|c| c.id()));
            }
            "for_in_statement" => plain(field("right"), &mut self.looped),
            "export_statement" => {
                self.plain.extend(children(n).iter().map(|c| c.id()));
                let above = children(n).into_iter().filter(|c| c.kind() == "decorator");
                if let Some(d) = field("declaration") {
                    self.above.insert(d.id(), above.collect());
                }
            }
            "class_declaration" => {
                if let Some(name) = field("name") {
                    let shape = self.js_class(n);
                    self.note(self.text(name), shape);
                    self.plain.insert(name.id());
                }
            }
            "new_expression" => plain(field("constructor"), &mut self.plain),
            "binary_expression" => {
                if field("operator").is_some_and(|o| o.kind() == "instanceof") {
                    plain(field("right"), &mut self.plain);
                }
            }
            "call_expression" => {
                let name = field("function").map_or("", |f| self.text(f));
                if name.ends_with("spyOn") || name.ends_with("mock.method") {
                    let on = field("arguments").and_then(|a| a.named_child(0));
                    plain(on, &mut self.spied);
                }
            }
            "assignment_expression" => {
                if let Some(left) = field("left").filter(|l| l.kind() != "identifier") {
                    if self.text(first(left)).ends_with("exports")
                        || self.text(left).starts_with("module.exports")
                    {
                        plain(field("right"), &mut self.plain);
                    }
                    // What it is called there is no change of it.
                    let last = self.text(left).rsplit('.').next();
                    let is_class = |r: Node<'t>| r.kind() == "class" || last == Some(self.text(r));
                    match field("right").is_some_and(is_class) {
                        true => plain(Some(left), &mut self.plain),
                        false => self.touch_all(left),
                    }
                }
            }
            "member_expression" => {
                let of = field("object");
                plain(of, &mut self.plain);
                if !self.plain.contains(&n.id()) {
                    self.touch(n);
                }
                if let Some(of) = of
                    && field("property").is_some_and(|p| self.text(p) == "prototype")
                    && !self.spied.contains(&n.id())
                {
                    self.touch(of);
                }
            }
            "identifier" if !self.plain.contains(&n.id()) => self.touch(n),
            _ => {}
        }
        Visit::Descend
    }

    /// `exports.Order = class { … }`, `module.exports = class Order { … }`
    fn js_class_of(&mut self, class: Option<Node<'t>>, name: Option<Node<'t>>) {
        let (Some(class), Some(name)) = (class, name) else {
            return;
        };
        let own = class.child_by_field_name("name");
        self.plain.extend(own.iter().chain([&name]).map(|n| n.id()));
        let name = match self.text(name) {
            "module.exports" => own.map(|n| self.text(n)),
            name => name.rsplit('.').next(),
        };
        if let Some(name) = name {
            let shape = self.js_class(class);
            self.note(name, shape);
        }
    }

    fn js_class(&self, class: Node<'t>) -> Option<Shape> {
        let mut shape = Shape {
            by_fields: true,
            ..Shape::default()
        };
        let above = self.above.get(&class.id());
        let mut w = class.walk();
        let known = class.named_children(&mut w).all(|c| match c.kind() {
            "class_heritage" => children(c).iter().all(|c| c.kind() == "implements_clause"),
            kind => kind != "decorator",
        });
        if !known || above.is_some_and(|a| !a.is_empty()) {
            return None;
        }
        let mut constructor = None;
        for n in children(class.child_by_field_name("body")?) {
            let name = n
                .child_by_field_name("name")
                .or_else(|| n.child_by_field_name("property"));
            let name = name.filter(|n| n.kind().ends_with("property_identifier"));
            match n.kind() {
                "method_signature" | "abstract_method_signature" | "index_signature" => {}
                "method_definition" => match self.text(name?) {
                    "constructor" => constructor = Some(n),
                    // A test tool or the language asks for these.
                    "asymmetricMatch" | "equals" | "then" | "toJSON" | "toString" | "valueOf" => {
                        return None;
                    }
                    name => drop(shape.others.insert(name.to_string())),
                },
                "field_definition" | "public_field_definition" => {
                    let name = self.text(name?).to_string();
                    if n.child_by_field_name("decorator").is_some() {
                        return None;
                    }
                    match n.child_by_field_name("value") {
                        None => {}
                        Some(v) if is_literal(v) => drop(shape.fields.insert(name, None)),
                        Some(_) => return None,
                    }
                }
                _ => return None,
            }
        }
        if let Some(c) = constructor {
            self.js_constructor(c, &mut shape)?;
        }
        shape.checked()
    }

    fn js_constructor(&self, f: Node<'t>, shape: &mut Shape) -> Option<()> {
        for p in children(f.child_by_field_name("parameters")?) {
            let pattern = p
                .child_by_field_name("pattern")
                .or_else(|| p.child_by_field_name("left"));
            let name = pattern.unwrap_or(p);
            let mut w = p.walk();
            if name.kind() != "identifier" || p.children(&mut w).any(|c| c.kind() == "decorator") {
                return None;
            }
            let name = self.text(name).to_string();
            // `constructor(readonly total: number)`
            let mut w = p.walk();
            if p.children(&mut w)
                .any(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"))
            {
                shape.fields.insert(name.clone(), Some(name.clone()));
            }
            shape.params.push(name);
        }
        for n in children(f.child_by_field_name("body")?) {
            let of = n.named_child(0)?;
            if n.kind() != "expression_statement" || of.kind() != "assignment_expression" {
                return None;
            }
            self.keeps(of, "this", "property", shape)?;
        }
        Some(())
    }
}

/// The shape of the class that is imported from `path`; `name` is what the
/// file calls it.
pub(super) fn find<'s>(shapes: &'s Shapes, of: &str, path: &str, name: &str) -> Option<&'s Shape> {
    // `const Order = require("./order")`
    let whole = (path, "default");
    let (module, last) = path.rsplit_once(super::stand_in::SEP).unwrap_or(whole);
    let name = if last == "default" { name } else { last };
    let shape = shapes.get(&format!("{of}:{name}"))?.as_ref()?;
    shape.is_of(module).then_some(shape)
}

/// Whether the class that is imported from `path` has `name` as a method, and
/// nothing in the project sets a member of that name.
pub(super) fn has_method(shapes: &Shapes, path: &str, name: &str) -> bool {
    let set = [name, ""].map(|m| shapes.contains_key(&format!("py:!{m}")));
    let Some((module, class)) = path.rsplit_once(super::stand_in::SEP) else {
        return false;
    };
    let of = shapes.get(&format!("py:#{class}")).and_then(Option::as_ref);
    !set.contains(&true) && of.is_some_and(|s| s.is_of(module) && s.others.contains(name))
}

/// Whether a file of the project has a function `name`; so it is where the
/// project is not known.
pub(super) fn defines(shapes: Option<&Shapes>, of: &str, name: &str) -> bool {
    shapes.is_none_or(|s| s.contains_key(&format!("{of}:.{name}")))
}

/// Whether a test that gives its stand-ins the objects made at `made` reads
/// nothing of them but what it put there. `path` is that of a class.
pub(super) fn only_given<'t>(
    shapes: Option<&Shapes>,
    of: &str,
    mut made: BTreeSet<usize>,
    // What there is of the test: the decorators too.
    parts: &[Node<'t>],
    source: &str,
    path: impl Fn(Node<'t>) -> Option<String>,
    // What the file has by a name.
    before: impl Fn(&str) -> Option<Node<'t>>,
) -> bool {
    // Also `toHaveProperty("total", 5)` and `{ total: 5 }`.
    let mut names = BTreeSet::new();
    // Of the calls that begin at one place, the innermost.
    let mut calls = BTreeMap::new();
    for part in parts {
        preorder(*part, |n, _| {
            let name = match n.kind() {
                "call" | "new_expression" if made.contains(&n.start_byte()) => {
                    calls.insert(n.start_byte(), n);
                    None
                }
                "identifier" => {
                    if let Some(call) = before(node_text(n, source).trim()) {
                        made.insert(call.start_byte());
                        calls.insert(call.start_byte(), call);
                    }
                    None
                }
                "attribute" => n.child_by_field_name("attribute"),
                "property_identifier"
                | "shorthand_property_identifier"
                | "shorthand_property_identifier_pattern"
                | "string_content"
                | "string_fragment" => Some(n),
                _ => None,
            };
            names.extend(name.map(|n| node_text(n, source).trim()));
            Visit::Descend
        });
    }
    made.retain(|at| {
        let known = calls.get(at).and_then(|call| {
            let class = call
                .child_by_field_name("function")
                .or_else(|| call.child_by_field_name("constructor"))?;
            let shape = find(shapes?, of, &path(class)?, node_text(class, source).trim())?;
            Some(shape.keeps(call.child_by_field_name("arguments")?, &names, source))
        });
        known != Some(true)
    });
    made.is_empty()
}

impl Shape {
    /// Itself, if none of what it sets is also something else.
    fn checked(self) -> Option<Shape> {
        (self
            .others
            .is_disjoint(&self.fields.keys().cloned().collect()))
        .then_some(self)
    }

    /// Whether an object made with `args` has each of `names` from there, or
    /// none of that name.
    fn keeps(&self, args: Node<'_>, names: &BTreeSet<&str>, source: &str) -> bool {
        let mut given = BTreeSet::new();
        for (i, a) in children(args).into_iter().enumerate() {
            let param = match a.kind() {
                "list_splat" | "dictionary_splat" | "spread_element" => None,
                "keyword_argument" => a
                    .child_by_field_name("name")
                    .map(|n| node_text(n, source).trim()),
                _ => self.params.get(i).map(String::as_str),
            };
            let Some(param) = param else { return false };
            given.insert(param);
        }
        let kept = |p: &Option<String>| p.as_deref().is_some_and(|p| given.contains(p));
        names
            .iter()
            .all(|n| !self.others.contains(*n) && self.fields.get(*n).is_none_or(kept))
    }

    /// Whether the module of an import (`shop.service`, `../src/service.js`)
    /// is where this is, or a package around it.
    pub(super) fn is_of(&self, module: &str) -> bool {
        let parts = module.split(super::stand_in::SEP).filter_map(|p| {
            let part = p.rsplit('/').next()?.trim_matches('.');
            (!part.is_empty()).then_some(part)
        });
        let mut parts = parts.peekable();
        parts.peek().is_some() && parts.all(|p| self.home.split('/').any(|dir| dir == p))
    }
}
