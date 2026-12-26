//! What making an object of a class of the project does, and where what one
//! holds comes from (CP013), for Python, JavaScript and TypeScript.
//!
//! A test that is given its own `Order(1, 100)` back and reads `total` sees
//! what it wrote there, if the constructor only keeps it. If `total` is a
//! property, or worked out as the object is made, it sees the code. The name
//! says nothing of that, so the class is read: a member is the test's own only
//! if the constructor sets it once, to a parameter that the test gave, and no
//! class of that name has a method, a property or a computed value by it.
//!
//! A class of which something is not known (a base from a library, a
//! decorator, a metaclass, `__getattr__`) has no shape, and what an object of
//! it does is not known either.

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// How many classes one extends, directly or not, before it is given up.
const BASES: usize = 32;

/// See the module.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Shape {
    /// Something of it is not known.
    pub unknown: bool,
    /// Making one calls nothing that could reach a stand-in of the test.
    pub quiet: bool,
    /// Its members that are a parameter of the constructor, and which.
    pub fields: BTreeMap<String, String>,
    /// All else it has: methods, properties, what is worked out.
    pub other: BTreeSet<String>,
    /// The parameters, in order, and those that may be left out.
    pub params: Vec<String>,
    pub optional: BTreeSet<String>,
    pub bases: Vec<String>,
    /// It has a constructor of its own, which may call that of its base.
    pub makes: bool,
    /// The files that define it, without their endings.
    pub homes: BTreeSet<String>,
}

/// By `py:Order` and `js:Order`.
pub type Shapes = BTreeMap<String, Shape>;

impl Shape {
    /// Two classes of one name: which is meant is not known.
    fn join(&mut self, other: &Shape) {
        let same =
            self.params == other.params && self.bases == other.bases && self.makes == other.makes;
        self.unknown |= other.unknown || !same;
        self.quiet &= other.quiet;
        self.fields
            .extend(other.fields.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.other.extend(other.other.iter().cloned());
        self.optional.extend(other.optional.iter().cloned());
        self.homes.extend(other.homes.iter().cloned());
    }

    /// With what it has of `base`, which is whole.
    fn extends(&mut self, base: &Shape) {
        self.unknown |= base.unknown;
        self.quiet &= base.quiet;
        self.other.extend(base.other.iter().cloned());
        self.optional.extend(base.optional.iter().cloned());
        let fields = base.fields.iter();
        if self.makes {
            // What it hands to the constructor of its base is not followed.
            self.other.extend(fields.map(|(f, _)| f.clone()));
        } else {
            for (f, p) in fields {
                self.fields.entry(f.clone()).or_insert_with(|| p.clone());
            }
            let own = std::mem::take(&mut self.params);
            self.params = base.params.clone();
            let new = own.into_iter().filter(|p| !base.params.contains(p));
            self.params.extend(new);
        }
    }

    /// The values that the class itself has for its members: they are the
    /// code's, unless the constructor sets them. One that is made (a
    /// descriptor) may do anything.
    fn lacks(&mut self, given: Vec<(&str, bool)>) {
        for (name, made) in given {
            if made || !self.fields.contains_key(name) {
                self.other.insert(name.to_string());
            }
        }
    }

    /// Whether `member` is what the test gave to `call`, which made it.
    pub(super) fn is_given(&self, member: &str, call: Node<'_>, source: &str) -> bool {
        if self.other.contains(member) {
            return false;
        }
        // None of the class: of a value that it holds, a `date`.
        let Some(param) = self.fields.get(member) else {
            return true;
        };
        if !self.optional.contains(param) {
            return true;
        }
        let Some(args) = call.child_by_field_name("arguments") else {
            return false;
        };
        let mut w = args.walk();
        let mut at = 0;
        for a in args.named_children(&mut w) {
            match a.kind() {
                "comment" => {}
                "keyword_argument" => {
                    let name = a.child_by_field_name("name");
                    if name.is_some_and(|n| node_text(n, source) == param) {
                        return true;
                    }
                }
                "list_splat" | "dictionary_splat" | "spread_element" => return false,
                _ => {
                    if self.params.get(at).is_some_and(|p| p == param) {
                        return true;
                    }
                    at += 1;
                }
            }
        }
        false
    }

    /// Whether comparing or asking an object of it runs the code: `__eq__`,
    /// `__len__`, `valueOf`.
    pub(super) fn answers_itself(&self) -> bool {
        let own = |m: &String| {
            matches!(m.as_str(), "valueOf" | "toString" | "toJSON")
                || m.starts_with("__") && !matches!(m.as_str(), "__hash__" | "__repr__" | "__str__")
        };
        self.other.iter().any(own)
    }

    /// Whether a module of this path (`shop`, `service`) may be one that
    /// defines it, or hands it on.
    pub(super) fn is_of<'a>(&self, mut module: impl Iterator<Item = &'a str>) -> bool {
        module.any(|part| {
            let part = part.trim_matches('.');
            part.is_empty() || (self.homes.iter()).any(|h| h.split('/').any(|dir| dir == part))
        })
    }
}

/// What the values are made of that stand-ins give: which objects of the code
/// are in them, and since when they are there for the code to change.
#[derive(Debug, Clone)]
pub(super) struct Made<'t> {
    /// `Order(1, 100)`
    pub(super) calls: Vec<Node<'t>>,
    pub(super) since: usize,
    /// A member of a class of the code is in them, as it is: `Status.PAID`.
    /// What that holds, the code put there.
    pub(super) of_class: bool,
    /// Too many to follow.
    pub(super) lost: bool,
}

/// What is known to be the test's own, by node, and what each is made of.
pub(super) type Owns<'t> =
    std::cell::RefCell<BTreeMap<usize, (Option<bool>, std::rc::Rc<Made<'t>>)>>;

/// How many objects of the code are followed in one value.
const OBJECTS: usize = 64;

impl Default for Made<'_> {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            since: usize::MAX,
            of_class: false,
            lost: false,
        }
    }
}

impl<'t> Made<'t> {
    pub(super) fn add(&mut self, call: Node<'t>) {
        if self.calls.iter().all(|c| c.id() != call.id()) {
            match self.calls.len() < OBJECTS {
                true => self.calls.push(call),
                false => self.lost = true,
            }
        }
    }

    pub(super) fn join(&mut self, other: &Self) {
        other.calls.iter().for_each(|c| self.add(*c));
        self.since = self.since.min(other.since);
        self.of_class |= other.of_class;
        self.lost |= other.lost;
    }

    /// Whether an object of the code may be among them.
    pub(super) fn has_objects(&self) -> bool {
        self.lost || self.of_class || !self.calls.is_empty()
    }

    /// Made before the test began.
    pub(super) fn before(mut self) -> Self {
        if self.since != usize::MAX {
            self.since = 0;
        }
        self
    }

    /// Whether all of them are of a known class that `is` that.
    pub(super) fn are<'a>(
        &self,
        shape: impl Fn(Node<'t>) -> Option<&'a Shape>,
        is: impl Fn(&Shape) -> bool,
    ) -> bool {
        !self.lost && self.calls.iter().all(|c| shape(*c).is_some_and(&is))
    }

    /// Whether the member `name` of any of them is what the test gave it.
    pub(super) fn gives<'a>(
        &self,
        name: &str,
        shape: impl Fn(Node<'t>) -> Option<&'a Shape>,
        source: &str,
    ) -> bool {
        let given = |c: &Node<'t>| shape(*c).is_some_and(|s| s.is_given(name, *c, source));
        let field = |c: &Node<'t>| shape(*c).is_some_and(|s| s.fields.contains_key(name));
        !self.lost
            && self.calls.iter().all(given)
            && (!self.of_class || self.calls.iter().any(field))
    }
}

/// All classes of the project, each with what it has of those it extends.
pub fn settle(files: Vec<(String, Shapes)>) -> Shapes {
    let mut all = Shapes::new();
    for (path, shapes) in files {
        let home = path.rsplit_once('.').map_or(&*path, |(stem, _)| stem);
        for (name, mut shape) in shapes {
            shape.homes.insert(home.to_string());
            note(&mut all, name, shape);
        }
    }
    let whole = |name: &String| {
        let mut chain = vec![name];
        // Those above it, the nearest first.
        let mut next = 0;
        while let Some(shape) = chain.get(next).and_then(|n| all.get(*n)) {
            next += 1;
            for base in &shape.bases {
                if chain.contains(&base) || chain.len() > BASES || !all.contains_key(base) {
                    return None;
                }
                chain.push(base);
            }
        }
        let mut whole = all.get(name)?.clone();
        // With more than one base, whose constructor runs is not known.
        whole.unknown |= whole.bases.len() > 1 && !whole.makes;
        for base in &chain[1..] {
            whole.extends(all.get(*base)?);
            whole.makes |= all.get(*base)?.makes;
        }
        (!whole.unknown).then_some(whole)
    };
    all.keys()
        .filter_map(|name| Some((name.clone(), whole(name)?)))
        .collect()
}

/// What is known of a constructor as it is read.
struct Maker<'s> {
    source: &'s str,
    /// Its parameters that are never given another value.
    params: BTreeSet<String>,
    /// The names that the file has from the standard library.
    library: BTreeSet<&'s str>,
    /// The object: `self`, `this`.
    own: &'s str,
}

impl Maker<'_> {
    /// Whether nothing in `n` calls what is not known, nor reads a member of
    /// what it is given, which may be a property.
    fn is_quiet(&self, n: Node<'_>) -> bool {
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let mut quiet = true;
        preorder(n, |c, _| {
            let of = c.child_by_field_name("object").map(text);
            quiet &= match c.kind() {
                "raise_statement"
                | "throw_statement"
                | "lambda"
                | "arrow_function"
                | "function_expression"
                | "type"
                | "type_annotation" => return Visit::Skip,
                "await" | "await_expression" | "yield" | "yield_expression" => false,
                "call" | "call_expression" | "new_expression" => {
                    let f = c
                        .child_by_field_name("function")
                        .or_else(|| c.child_by_field_name("constructor"));
                    f.is_some_and(|f| {
                        let name = text(f);
                        let root = name.split('.').next().unwrap_or(name);
                        name == "super"
                            || name == "super().__init__"
                            || CONVERTS.contains(&name)
                            || !self.params.contains(root)
                                && self.library.contains(root)
                                // What a library makes, may run what it has.
                                && !name.contains('(')
                    })
                }
                "attribute" | "member_expression" => of.is_none_or(|o| !self.params.contains(o)),
                _ => true,
            };
            if quiet { Visit::Descend } else { Visit::Stop }
        });
        quiet
    }

    /// Reads the body of a constructor.
    fn read(&mut self, body: Node<'_>, shape: &mut Shape) {
        let source = self.source;
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut set: BTreeMap<&str, usize> = BTreeMap::new();
        // `total = round(total)`: no longer what was given.
        preorder(body, |n, _| {
            let to = match n.kind() {
                "assignment"
                | "assignment_expression"
                | "augmented_assignment"
                | "augmented_assignment_expression"
                | "for_statement"
                | "for_in_statement"
                | "for_in_clause" => n.child_by_field_name("left"),
                "named_expression" => n.child_by_field_name("name"),
                "update_expression" => n.child_by_field_name("argument"),
                _ => None,
            };
            if let Some(l) = to {
                preorder(l, |l, _| {
                    let of = l.child_by_field_name("object").map(text);
                    let name = l
                        .child_by_field_name("attribute")
                        .or_else(|| l.child_by_field_name("property"));
                    match (l.kind(), name) {
                        ("identifier", _) => drop(self.params.remove(text(l))),
                        (_, Some(name)) if of == Some(self.own) => {
                            *set.entry(text(name)).or_default() += 1;
                        }
                        _ => {}
                    }
                    if name.is_some() {
                        Visit::Skip
                    } else {
                        Visit::Descend
                    }
                });
            }
            // Fields that are not written out.
            let written = matches!(n.kind(), "call" | "call_expression" | "attribute");
            shape.unknown |= written && {
                let t = text(n);
                let all = ["setattr(self", "Object.assign(this", "Object.defineProp"];
                all.iter().any(|a| t.starts_with(a)) || t.ends_with("self.__dict__")
            };
            Visit::Descend
        });
        shape.quiet &= self.is_quiet(body);
        let mut kept: BTreeMap<&str, &str> = BTreeMap::new();
        let mut w = body.walk();
        for s in body.named_children(&mut w) {
            let Some(a) = s
                .named_child(0)
                .filter(|_| s.kind() == "expression_statement")
            else {
                continue;
            };
            if let (Some(l), Some(r)) = (
                a.child_by_field_name("left"),
                a.child_by_field_name("right"),
            ) && matches!(a.kind(), "assignment" | "assignment_expression")
                && r.kind() == "identifier"
                && self.params.contains(text(r))
                && let Some(name) = l
                    .child_by_field_name("attribute")
                    .or_else(|| l.child_by_field_name("property"))
            {
                kept.insert(text(name), text(r));
            }
        }
        for (name, times) in set {
            match kept.get(name).filter(|_| times == 1) {
                Some(param) => {
                    shape.fields.insert(name.to_string(), param.to_string());
                }
                None => drop(shape.other.insert(name.to_string())),
            }
        }
    }
}

/// What makes one value of another, and calls nothing.
const CONVERTS: &[&str] = &[
    "bool",
    "bytes",
    "dict",
    "float",
    "frozenset",
    "int",
    "len",
    "list",
    "set",
    "str",
    "tuple",
    // JavaScript
    "Array",
    "Boolean",
    "Date",
    "Error",
    "Map",
    "Number",
    "Object.freeze",
    "Set",
    "String",
    "WeakMap",
    "WeakSet",
];

/// Whether a module of Python's library runs nothing but what it is given.
pub(super) fn computes(module: &str) -> bool {
    matches!(
        module.split('.').next().unwrap_or(module),
        "base64"
            | "calendar"
            | "collections"
            | "contextlib"
            | "copy"
            | "csv"
            | "dataclasses"
            | "datetime"
            | "decimal"
            | "enum"
            | "fractions"
            | "functools"
            | "hashlib"
            | "heapq"
            | "html"
            | "io"
            | "itertools"
            | "json"
            | "logging"
            | "math"
            | "operator"
            | "os"
            | "pathlib"
            | "pprint"
            | "queue"
            | "random"
            | "re"
            | "secrets"
            | "statistics"
            | "string"
            | "struct"
            | "tempfile"
            | "textwrap"
            | "threading"
            | "time"
            | "types"
            | "typing"
            | "uuid"
            | "weakref"
            | "zoneinfo"
    )
}

/// Notes a class; one that is there twice counts as two of one name.
fn note(shapes: &mut Shapes, name: String, shape: Shape) {
    match shapes.get_mut(&name) {
        Some(had) => had.join(&shape),
        None => drop(shapes.insert(name, shape)),
    }
}

/// The classes of a Python file.
pub fn python(root: Node<'_>, source: &str) -> Shapes {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut library: BTreeSet<&str> = BTreeSet::new();
    let mut aliases: BTreeMap<&str, &str> = BTreeMap::new();
    let mut classes = Vec::new();
    preorder(root, |n, _| {
        match n.kind() {
            "import_statement" | "import_from_statement" => {
                let module = n.child_by_field_name("module_name").map(text);
                let mut w = n.walk();
                for i in n.children_by_field_name("name", &mut w) {
                    let what = i.child_by_field_name("name").map_or_else(|| text(i), text);
                    let local = i.child_by_field_name("alias").map_or(what, text);
                    if computes(module.unwrap_or(what)) {
                        library.insert(local.split('.').next().unwrap_or(local));
                    }
                    aliases.insert(local, what);
                }
            }
            "class_definition" => classes.push((n, Vec::new())),
            "decorated_definition" => {
                if let Some(c) = n
                    .child_by_field_name("definition")
                    .filter(|d| d.kind() == "class_definition")
                {
                    let mut w = n.walk();
                    let above = n.named_children(&mut w).filter(|d| d.kind() == "decorator");
                    let above: Vec<&str> = above.map(|d| text(d).trim_matches('@')).collect();
                    classes.push((c, above));
                }
            }
            _ => {}
        }
        Visit::Descend
    });
    let mut out = Shapes::new();
    let mut seen = BTreeSet::new();
    // The decorated ones were met first.
    for (class, above) in classes {
        if !seen.insert(class.id()) {
            continue;
        }
        let (Some(name), Some(body)) = (
            class.child_by_field_name("name"),
            class.child_by_field_name("body"),
        ) else {
            continue;
        };
        let mut shape = Shape {
            quiet: true,
            ..Shape::default()
        };
        // Its annotated names are what its constructor takes.
        let mut data = false;
        // What the class gives each object that does not set it.
        let mut given = Vec::new();
        for d in above {
            let (how, options) = d.split_once('(').unwrap_or((d, ""));
            let known = matches!(
                how.trim(),
                "dataclass"
                    | "dataclasses.dataclass"
                    | "define"
                    | "frozen"
                    | "attr.s"
                    | "attr.define"
                    | "attr.frozen"
                    | "attrs.define"
                    | "attrs.frozen"
            );
            data |= known;
            shape.unknown |= !known || options.replace(' ', "").contains("init=False");
        }
        if let Some(bases) = class.child_by_field_name("superclasses") {
            let mut w = bases.walk();
            for b in bases.named_children(&mut w) {
                let of = b
                    .child_by_field_name("value")
                    .filter(|_| b.kind() == "subscript");
                let written = text(of.unwrap_or(b));
                let last = written.rsplit('.').next().unwrap_or(written);
                match last {
                    "ABC" | "Generic" | "Protocol" | "object" => {}
                    "BaseModel" | "NamedTuple" => data = true,
                    _ if of.is_some() || !matches!(b.kind(), "identifier" | "attribute") => {
                        shape.unknown = true;
                    }
                    _ => {
                        let last = aliases.get(last).copied().unwrap_or(last);
                        shape.bases.push(format!("py:{last}"));
                    }
                }
            }
        }
        let mut w = body.walk();
        for item in body.named_children(&mut w) {
            let (def, decorated) = match item.kind() {
                "decorated_definition" => (item.child_by_field_name("definition"), true),
                _ => (Some(item), false),
            };
            let Some(def) = def else { continue };
            let named = def.child_by_field_name("name").map(text);
            match (def.kind(), named) {
                ("function_definition", Some("__init__" | "__post_init__")) if !decorated => {
                    let ctor = named == Some("__init__");
                    let maker = parameters(def, source);
                    if ctor {
                        shape.makes = true;
                        shape.params = maker.iter().map(|(n, _)| n.to_string()).collect();
                        let optional = maker.iter().filter(|(_, o)| *o);
                        shape.optional = optional.map(|(n, _)| n.to_string()).collect();
                        shape.fields.clear();
                    }
                    let mut maker = Maker {
                        source,
                        params: maker.into_iter().map(|(n, _)| n.to_string()).collect(),
                        library: library.clone(),
                        own: "self",
                    };
                    if let Some(body) = def.child_by_field_name("body") {
                        maker.read(body, &mut shape);
                    }
                }
                (_, Some("__new__" | "__getattr__" | "__getattribute__" | "__setattr__")) => {
                    shape.unknown = true;
                }
                // Pydantic's, which may give a field another value.
                ("function_definition", Some(name)) => {
                    shape.unknown |=
                        decorated && text(item).contains("validator") || name == "model_post_init";
                    shape.other.insert(name.to_string());
                }
                ("class_definition", Some(name)) => drop(shape.other.insert(name.to_string())),
                ("expression_statement", _) => {
                    let Some(a) = def.named_child(0).filter(|a| a.kind() == "assignment") else {
                        continue;
                    };
                    let Some(l) = a.child_by_field_name("left") else {
                        continue;
                    };
                    let (name, value) = (text(l), a.child_by_field_name("right"));
                    let typed = a.child_by_field_name("type").map(text);
                    if data && !shape.makes && typed.is_some_and(|t| !t.contains("ClassVar")) {
                        shape.params.push(name.to_string());
                        shape.fields.insert(name.to_string(), name.to_string());
                        if let Some(v) = value {
                            shape.optional.insert(name.to_string());
                            let made = text(v).replace(' ', "");
                            shape.unknown |= made.contains("init=False");
                            let factory = made.split("factory=").nth(1);
                            let factory = factory.and_then(|f| f.split([',', ')']).next());
                            shape.quiet &= factory.is_none_or(|f| CONVERTS.contains(&f));
                        }
                    } else if let Some(v) = value.filter(|_| !name.starts_with("__")) {
                        given.push((name, v.kind() == "call"));
                    }
                }
                ("pass_statement" | "comment", _) => {}
                _ => shape.unknown = true,
            }
        }
        shape.lacks(given);
        note(&mut out, format!("py:{}", text(name)), shape);
    }
    out
}

/// The parameters of a function, but for `self`, and whether each may be left
/// out.
fn parameters<'s>(function: Node<'_>, source: &'s str) -> Vec<(&'s str, bool)> {
    let Some(all) = function.child_by_field_name("parameters") else {
        return Vec::new();
    };
    let mut w = all.walk();
    let all = all.named_children(&mut w).filter_map(|p| {
        let (name, optional) = match p.kind() {
            "identifier" => (p, false),
            "typed_parameter" => (p.named_child(0)?, false),
            "default_parameter" | "typed_default_parameter" => {
                (p.child_by_field_name("name")?, true)
            }
            // JavaScript, TypeScript
            "assignment_pattern" => (p.child_by_field_name("left")?, true),
            "required_parameter" | "optional_parameter" => (
                p.child_by_field_name("pattern")?,
                p.kind() == "optional_parameter" || p.child_by_field_name("value").is_some(),
            ),
            _ => return None,
        };
        (name.kind() == "identifier").then(|| (node_text(name, source).trim(), optional))
    });
    all.filter(|(n, _)| !matches!(*n, "self" | "this"))
        .collect()
}

/// The classes of a JavaScript or TypeScript file.
pub fn js(root: Node<'_>, source: &str) -> Shapes {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut out = Shapes::new();
    preorder(root, |class, _| {
        if !matches!(
            class.kind(),
            "class_declaration" | "abstract_class_declaration" | "class"
        ) {
            return Visit::Descend;
        }
        let (Some(name), Some(body)) = (
            class.child_by_field_name("name"),
            class.child_by_field_name("body"),
        ) else {
            return Visit::Descend;
        };
        let mut shape = Shape {
            quiet: true,
            ..Shape::default()
        };
        let mut w = class.walk();
        for c in class.named_children(&mut w) {
            match c.kind() {
                "decorator" => shape.unknown = true,
                "class_heritage" => {
                    let mut w = c.walk();
                    for h in c.named_children(&mut w) {
                        let base = match h.kind() {
                            "implements_clause" => continue,
                            "extends_clause" => h.child_by_field_name("value").unwrap_or(h),
                            _ => h,
                        };
                        match base.kind() {
                            "identifier" => shape.bases.push(format!("js:{}", text(base))),
                            _ => shape.unknown = true,
                        }
                    }
                }
                _ => {}
            }
        }
        let mut given = Vec::new();
        let mut maker = Maker {
            source,
            params: BTreeSet::new(),
            library: BTreeSet::from(["Date", "JSON", "Math", "Object", "crypto", "performance"]),
            own: "this",
        };
        let mut w = body.walk();
        for item in body.named_children(&mut w) {
            let named = item
                .child_by_field_name("name")
                .or_else(|| item.child_by_field_name("property"))
                .map(text);
            match (item.kind(), named) {
                ("method_definition", Some("constructor")) => {
                    shape.makes = true;
                    let params = parameters(item, source);
                    shape.params = params.iter().map(|(n, _)| n.to_string()).collect();
                    let optional = params.iter().filter(|(_, o)| *o);
                    shape.optional = optional.map(|(n, _)| n.to_string()).collect();
                    maker.params = params.iter().map(|(n, _)| n.to_string()).collect();
                    // `constructor(readonly total: number)`
                    if let Some(all) = item.child_by_field_name("parameters") {
                        let mut w = all.walk();
                        for p in all.named_children(&mut w) {
                            let mut w = p.walk();
                            let kept = p
                                .children(&mut w)
                                .any(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"));
                            if let Some(name) = p.child_by_field_name("pattern").filter(|_| kept) {
                                let name = text(name).to_string();
                                shape.fields.insert(name.clone(), name);
                            }
                        }
                    }
                    if let Some(body) = item.child_by_field_name("body") {
                        maker.read(body, &mut shape);
                    }
                }
                ("field_definition" | "public_field_definition", Some(name)) => {
                    if let Some(v) = item.child_by_field_name("value") {
                        shape.quiet &= maker.is_quiet(v);
                        given.push((name, false));
                    }
                }
                ("method_definition", Some(name)) if !name.starts_with('[') => {
                    shape.other.insert(name.to_string());
                }
                ("comment" | "method_signature" | "abstract_method_signature", _) => {}
                _ => shape.unknown = true,
            }
        }
        shape.lacks(given);
        note(&mut out, format!("js:{}", text(name)), shape);
        Visit::Descend
    });
    out
}
