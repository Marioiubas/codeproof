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
    pub methods: BTreeSet<String>,
    /// Two of them are equal when all fields are.
    pub by_fields: bool,
}

/// By `py:Order` and `js:Order`; `None` for one that is not of this kind.
pub type Shapes = BTreeMap<String, Option<Shape>>;

/// Those of the whole project. Of two classes of one name it is not known
/// which is meant.
pub fn settle(files: Vec<(String, Shapes)>) -> Shapes {
    let mut all = Shapes::new();
    for (path, shapes) in files {
        let home = path.rsplit_once('.').map_or(&*path, |(stem, _)| stem);
        for (name, mut shape) in shapes {
            if let Some(shape) = &mut shape {
                shape.home = home.to_string();
            }
            all.entry(name).and_modify(|s| *s = None).or_insert(shape);
        }
    }
    all.retain(|_, shape| shape.is_some());
    all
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
    /// `dataclass`, as the file has it from Python's own library.
    dataclass: BTreeSet<String>,
    /// The decorators of a class, by its node.
    above: BTreeMap<usize, Vec<Node<'t>>>,
}

pub fn python(root: Node<'_>, source: &str) -> Shapes {
    let mut r = Reader::new("py", source);
    preorder(root, |n, _| r.python(n));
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

    /// `n` is used where it may be changed.
    fn touch(&mut self, n: Node<'t>) {
        let name = self.text(n);
        if n.kind() == "identifier" && name.starts_with(char::is_uppercase) {
            self.note(name, None);
        }
    }

    fn python(&mut self, n: Node<'t>) -> Visit {
        let field = |f| n.child_by_field_name(f);
        match n.kind() {
            "type" | "import_statement" => return Visit::Skip,
            "import_from_statement" => {
                if field("module_name").is_some_and(|m| self.text(m) == "dataclasses") {
                    let mut w = n.walk();
                    for name in n.children_by_field_name("name", &mut w) {
                        let of = name.child_by_field_name("name").unwrap_or(name);
                        if self.text(of) == "dataclass" {
                            let local = name.child_by_field_name("alias").unwrap_or(name);
                            self.dataclass.insert(self.text(local).to_string());
                        }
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
            "class_definition" => {
                if let Some(name) = field("name") {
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
                    if matches!(name, "isinstance" | "issubclass")
                        || name.ends_with("patch.object")
                        || name.ends_with("monkeypatch.setattr")
                    {
                        let args = field("arguments").map(children).unwrap_or_default();
                        self.plain.extend(args.iter().map(|a| a.id()));
                    }
                }
            }
            "attribute" => {
                let parts = [field("object"), field("attribute")];
                self.plain.extend(parts.iter().flatten().map(|p| p.id()));
            }
            "assignment" | "augmented_assignment" => {
                if let Some(left) = field("left").filter(|l| l.kind() != "identifier") {
                    self.touch(first(left));
                }
            }
            "delete_statement" => children(n).into_iter().for_each(|c| self.touch(first(c))),
            "identifier" if !self.plain.contains(&n.id()) => self.touch(n),
            _ => {}
        }
        Visit::Descend
    }

    fn python_class(&self, class: Node<'t>) -> Option<Shape> {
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
        let mut properties = BTreeSet::new();
        for n in children(class.child_by_field_name("body")?) {
            match n.kind() {
                "pass_statement" => {}
                "function_definition" => {
                    let name = self.text(n.child_by_field_name("name")?);
                    match name {
                        "__init__" if !shape.by_fields => self.python_constructor(n, &mut shape)?,
                        "__repr__" | "__str__" => {}
                        _ if name.starts_with("__") => return None,
                        _ => drop(shape.methods.insert(name.to_string())),
                    }
                }
                "decorated_definition" => {
                    let of = n.child_by_field_name("definition")?;
                    let name = self.text(of.child_by_field_name("name")?);
                    if name.starts_with("__") {
                        return None;
                    }
                    properties.insert(name.to_string());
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
                    if let (true, Some(said)) = (shape.by_fields, of.child_by_field_name("type")) {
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
        shape.without(&properties)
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
        known && (name == "dataclasses.dataclass" || self.dataclass.contains(name))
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
        match n.kind() {
            "import_statement" | "export_clause" | "class_heritage" | "type_annotation" => {
                return Visit::Skip;
            }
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
                    self.touch(first(left));
                }
            }
            "member_expression" => {
                let of = field("object").filter(|o| o.kind() == "identifier");
                plain(of, &mut self.plain);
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
        let mut properties = BTreeSet::new();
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
                    name => {
                        let mut w = n.walk();
                        let of = match n
                            .children(&mut w)
                            .any(|c| matches!(c.kind(), "get" | "set"))
                        {
                            true => &mut properties,
                            false => &mut shape.methods,
                        };
                        of.insert(name.to_string());
                    }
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
        shape.without(&properties)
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

impl Shape {
    /// Itself, if none of what it sets is also something else.
    fn without(self, properties: &BTreeSet<String>) -> Option<Shape> {
        let clash = |f: &String| self.methods.contains(f) || properties.contains(f);
        (!self.fields.keys().any(clash)).then_some(self)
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
