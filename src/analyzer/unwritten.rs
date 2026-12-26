//! Python: a function that is only a docstring.
//!
//! Such a function is as often whole (a hook, a null object, an event nobody
//! needs) as it is not written, and the finding on it is critical. So it is a
//! placeholder only where something says that it should do more:
//!
//! - its return annotation, or a `Returns`/`Yields` section of its docstring,
//!   promises a value that is not `None`;
//! - its docstring says in prose that it returns or yields something
//!   ([`says_it_returns`]), and it is no hook;
//! - the project uses what it returns where `None` would fail ([`used`]);
//! - its docstring says that it is not written ([`says_unfinished`]).
//!
//! Where the docstring leaves the work to a subclass or a driver
//! ([`leaves_it_to_others`]), none of that counts, and in a class that is there
//! to be extended ([`is_a_base`]) the prose does not. What else it says in prose
//! (`"""Charge the card."""`) is no sign.

mod says;

use super::node_text;
use crate::walk::{Links, Visit, preorder};
use says::{
    has_returns_section, is_hook_name, is_of_a_base, leaves_it_to_others, says_it_returns,
    says_unfinished, says_work_is_left,
};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Between a module and the function in [`used`]'s entries. An entry with no
/// module is the file's own.
pub(crate) const OF: char = '\u{1f}';
/// Before the function, where the call is awaited.
const AWAITED: &str = "await ";

/// Whether `body` is a docstring and nothing else.
pub(super) fn only_documented(body: Node<'_>) -> bool {
    let mut w = body.walk();
    let mut said = false;
    body.named_children(&mut w).all(|s| {
        let text = s.kind() == "expression_statement"
            && s.named_child(0).is_some_and(|c| c.kind() == "string");
        said |= text;
        text || s.kind() == "comment"
    }) && said
}

/// Whether anything says that `function`, only a docstring, should do more.
/// `used` is what [`used`] found in the project.
pub(super) fn should_do_more<'t>(
    function: Node<'t>,
    body: Node<'t>,
    fam: &Links<'t>,
    used: &BTreeSet<String>,
    source: &str,
) -> bool {
    let doc = body.named_child(0).map_or("", |d| node_text(d, source));
    let class = || {
        fam.nearest(crate::walk::fact::PY_CLASS, function, |a| {
            a.kind() == "class_definition"
        })
    };
    // `Stub.` is all there is to say in a null object.
    let is_null = || {
        class()
            .and_then(|c| c.child_by_field_name("name"))
            .is_some_and(|n| does_nothing(node_text(n, source)))
    };
    if says_unfinished(doc) && (says_work_is_left(doc) || !is_null()) {
        return true;
    }
    if leaves_it_to_others(doc) || is_specification(function, fam, source) {
        return false;
    }
    let promised = function
        .child_by_field_name("return_type")
        .map(|t| is_a_value(node_text(t, source)));
    let prose = || {
        let name = function.child_by_field_name("name");
        !name.is_some_and(|n| is_hook_name(node_text(n, source)))
            && says_it_returns(doc)
            && !class().is_some_and(|c| is_a_base(c, source))
    };
    promised.unwrap_or(false)
        || has_returns_section(doc)
        || (promised.is_none() && prose())
        || place(function, fam, source).is_some_and(|name| {
            let awaited = function.child(0).is_some_and(|c| c.kind() == "async");
            let name = if awaited {
                format!("{OF}{AWAITED}{name}")
            } else {
                format!("{OF}{name}")
            };
            used.contains(&name)
        })
}

/// Whether a class is one that does nothing, by its name: `NullHandler`, not
/// `Nullable`.
fn does_nothing(name: &str) -> bool {
    let name = name.trim_start_matches('_');
    ["Dummy", "NoOp", "Noop", "Null"].iter().any(|p| {
        name.strip_prefix(p)
            .is_some_and(|rest| !rest.starts_with(char::is_lowercase))
    })
}

/// Whether a class is there to be extended, or to do nothing: by its name, or
/// by what its docstring says of it.
fn is_a_base(class: Node<'_>, source: &str) -> bool {
    let name = class.child_by_field_name("name");
    if name.is_some_and(|n| is_named_a_base(node_text(n, source))) {
        return true;
    }
    let first = class.child_by_field_name("body").and_then(|b| {
        let mut w = b.walk();
        b.named_children(&mut w).find(|s| s.kind() != "comment")
    });
    first
        .filter(|s| s.kind() == "expression_statement")
        .and_then(|s| s.named_child(0))
        .filter(|s| s.kind() == "string")
        .is_some_and(|s| is_of_a_base(node_text(s, source)))
}

/// `BaseView`, `IShape` (not `IOManager`), `DefaultHooks`.
fn is_named_a_base(name: &str) -> bool {
    let name = name.trim_start_matches('_');
    let mut letters = name.chars();
    let interface = letters.next() == Some('I')
        && letters.next().is_some_and(char::is_uppercase)
        && letters.next().is_some_and(char::is_lowercase)
        && !name.starts_with("IPv");
    let hooks = name.starts_with("Default") && name.ends_with("Hooks");
    if interface || hooks {
        return true;
    }
    ["Abstract", "Base", "Dummy", "NoOp", "Noop", "Null"]
        .iter()
        .any(|p| name.starts_with(p))
        || ["Base", "Interface", "Mixin", "Protocol"]
            .iter()
            .any(|p| name.ends_with(p))
}

/// Whether a return annotation excludes `None`.
fn is_a_value(annotation: &str) -> bool {
    !annotation
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| {
            matches!(
                w,
                "None" | "NoReturn" | "Never" | "Optional" | "Any" | "object"
            )
        })
}

/// A method that takes no `self`, in a class that extends another: one of an
/// interface (`zope.interface`), which only says what others do.
fn is_specification<'t>(function: Node<'t>, fam: &Links<'t>, source: &str) -> bool {
    let decorated = fam
        .parent(function)
        .is_some_and(|p| p.kind() == "decorated_definition");
    let first = function
        .child_by_field_name("parameters")
        .and_then(|p| p.named_child(0))
        .map_or("", |p| node_text(p, source));
    let bound = decorated || first.starts_with("self") || first.starts_with("cls");
    fam.ancestors(function).any(|a| match a.kind() {
        "class_definition" => {
            !bound && first != "_" && a.child_by_field_name("superclasses").is_some()
        }
        _ => false,
    }) || is_for_types(function, fam, source)
}

/// What is declared under `if TYPE_CHECKING:` never runs: it tells the type
/// checker of what is written elsewhere.
pub(super) fn is_for_types<'t>(function: Node<'t>, fam: &Links<'t>, source: &str) -> bool {
    fam.ancestors(function).any(|a| {
        a.kind() == "if_statement"
            && a.child_by_field_name("condition").is_some_and(|c| {
                // `t.TYPE_CHECKING`, of `import typing as t`.
                let of_module =
                    c.child_by_field_name("object").map(|o| o.kind()) == Some("identifier");
                let text = node_text(c, source).trim();
                match c.kind() {
                    "attribute" => of_module && text.ends_with(".TYPE_CHECKING"),
                    _ => text == "TYPE_CHECKING",
                }
            })
            && a.child_by_field_name("consequence")
                .is_some_and(|b| b.end_byte() >= function.end_byte())
    })
}

/// The name of a function of a module, or `Class.method` of a class of one.
fn place<'t>(function: Node<'t>, fam: &Links<'t>, source: &str) -> Option<String> {
    let name = |n: Node<'t>| Some(node_text(n.child_by_field_name("name")?, source));
    let mut around = fam
        .ancestors(function)
        .filter(|a| !matches!(a.kind(), "decorated_definition" | "block"));
    let above = around.next()?;
    match above.kind() {
        "module" => Some(name(function)?.to_string()),
        "class_definition" if around.next()?.kind() == "module" => {
            Some(format!("{}.{}", name(above)?, name(function)?))
        }
        _ => None,
    }
}

/// How the value of a call is taken.
#[derive(Clone, Copy, PartialEq)]
enum Taken {
    /// In a way that `None` is as good for: not at all, passed on, asked
    /// whether there is one.
    No,
    /// Kept in a variable: what is done with that counts.
    Kept,
    /// In a way that `None` does not allow.
    Needed,
}

fn taken<'t>(call: Node<'t>, fam: &Links<'t>) -> (Taken, bool) {
    let mut n = call;
    let mut awaited = false;
    let above = loop {
        match fam.parent(n) {
            Some(p) if matches!(p.kind(), "await" | "parenthesized_expression") => {
                awaited |= p.kind() == "await";
                n = p;
            }
            Some(p) => break p,
            None => return (Taken::No, awaited),
        }
    };
    let is = |field: &str| {
        above
            .child_by_field_name(field)
            .is_some_and(|c| c.id() == n.id())
    };
    let how = match above.kind() {
        "attribute" | "binary_operator" | "unary_operator" | "list_splat" | "dictionary_splat"
        | "assert_statement" | "raise_statement" | "with_item" | "as_pattern" => Taken::Needed,
        "augmented_assignment" if is("right") => Taken::Needed,
        "call" if is("function") => Taken::Needed,
        "subscript" if is("value") => Taken::Needed,
        "for_statement" | "for_in_clause" if is("right") => Taken::Needed,
        "comparison_operator" => {
            let mut w = above.walk();
            let all: Vec<Node<'t>> = above.children(&mut w).collect();
            let has = |kinds: &[&str]| all.iter().any(|c| kinds.contains(&c.kind()));
            let last = all.last().is_some_and(|c| c.id() == n.id());
            let asserted = || {
                fam.parent(above)
                    .is_some_and(|p| p.kind() == "assert_statement")
            };
            match () {
                () if has(&["none", "is", "is not"]) => Taken::No,
                () if has(&["<", "<=", ">", ">="]) => Taken::Needed,
                () if has(&["in", "not in"]) && last => Taken::Needed,
                // `hook(e) == "stop"` is `False` for `None`.
                () if has(&["=="]) && asserted() => Taken::Needed,
                () => Taken::No,
            }
        }
        "assignment" if is("right") => match above.child_by_field_name("left") {
            Some(l) if matches!(l.kind(), "pattern_list" | "tuple_pattern" | "list_pattern") => {
                Taken::Needed
            }
            Some(l) if l.kind() == "identifier" => Taken::Kept,
            _ => Taken::No,
        },
        _ => Taken::No,
    };
    (how, awaited)
}

/// Which of `calls`, whose result is kept in a variable, need it to be more
/// than `None`: `row = load(1)` with `row["id"]` after it. The variable is set
/// once in its function, and nothing asks whether there is one.
fn needed_later<'t>(
    root: Node<'t>,
    calls: impl Iterator<Item = Node<'t>>,
    fam: &Links<'t>,
    source: &str,
) -> BTreeSet<usize> {
    // By function and name: the call, whether it is needed, and whether that
    // is certain.
    let mut kept: BTreeMap<(usize, &str), (usize, bool, bool)> = BTreeMap::new();
    let mut set: BTreeMap<usize, usize> = BTreeMap::new();
    for call in calls {
        let mut above = fam.ancestors(call);
        let Some(left) = above
            .find(|a| a.kind() == "assignment")
            .and_then(|a| a.child_by_field_name("left"))
        else {
            continue;
        };
        let within = above.find(|a| matches!(a.kind(), "function_definition" | "module"));
        let key = (within.map_or(0, |f| f.id()), node_text(left, source));
        set.insert(left.id(), call.id());
        kept.entry(key)
            .and_modify(|k| k.2 = false)
            .or_insert((call.id(), false, true));
    }
    if kept.is_empty() {
        return BTreeSet::new();
    }
    crate::walk::preorder_with(root, root.id(), |n, within| {
        if n.kind() == "identifier"
            && let Some(k) = kept.get_mut(&(*within, node_text(n, source)))
            && !set.contains_key(&n.id())
            // `told` of `desk.told`
            && fam.parent(n).is_none_or(|p| {
                let of = p.child_by_field_name(match p.kind() {
                    "attribute" => "attribute",
                    "keyword_argument" => "name",
                    _ => return true,
                });
                of.is_none_or(|f| f.id() != n.id())
            })
        {
            match taken(n, fam).0 {
                Taken::Needed => k.1 = true,
                _ => k.2 &= !asks_or_sets(n, fam),
            }
        }
        Some(match n.kind() {
            "function_definition" => n.id(),
            _ => *within,
        })
    });
    let certain = kept
        .into_values()
        .filter(|(_, needed, sure)| *needed && *sure);
    certain.map(|(call, ..)| call).collect()
}

/// Whether a name is set again there, or asked whether it is anything.
fn asks_or_sets<'t>(n: Node<'t>, fam: &Links<'t>) -> bool {
    fam.parent(n).is_some_and(|p| match p.kind() {
        "argument_list"
        | "list"
        | "tuple"
        | "set"
        | "pair"
        | "interpolation"
        | "return_statement"
        | "expression_statement"
        | "attribute"
        | "keyword_argument" => false,
        // The value of another variable.
        "assignment" => p
            .child_by_field_name("left")
            .is_some_and(|l| l.id() == n.id()),
        _ => true,
    })
}

/// The functions whose result the file uses, as `module` + [`OF`] + name; with
/// no module, functions of its own. Only what a name certainly means counts:
/// one bound once in the file, by a `def`, a `class` or an import at the top.
/// A method counts where it is called on `self` or on a new object. Only where
/// `None` would fail is a result used: a hook may return something, and mostly
/// does not.
pub(crate) fn used<'t>(root: Node<'t>, fam: &Links<'t>, source: &str) -> BTreeSet<String> {
    // What a name is bound to, or nothing where that is not certain.
    let mut names: BTreeMap<&str, Option<String>> = BTreeMap::new();
    let mut calls: Vec<Node<'t>> = Vec::new();
    let top = |n: Node<'t>| {
        fam.ancestors(n)
            .find(|a| {
                !matches!(
                    a.kind(),
                    "decorated_definition" | "block" | "try_statement" | "if_statement"
                )
            })
            .is_some_and(|a| a.kind() == "module")
    };
    fn bind<'s>(names: &mut BTreeMap<&'s str, Option<String>>, name: &'s str, to: Option<String>) {
        names.entry(name).and_modify(|b| *b = None).or_insert(to);
    }
    preorder(root, |n, _| {
        match n.kind() {
            "function_definition" | "class_definition" => {
                if let Some(name) = n.child_by_field_name("name")
                    // A method is no name of the file's.
                    && place(n, fam, source).is_none_or(|p| !p.contains('.'))
                {
                    let name = node_text(name, source);
                    let own = top(n).then(|| format!("{OF}{name}"));
                    bind(&mut names, name, own);
                }
            }
            "import_from_statement" => {
                let module = n.child_by_field_name("module_name");
                let module = module.map_or("", |m| node_text(m, source));
                let whole = top(n);
                let mut w = n.walk();
                for item in n.children_by_field_name("name", &mut w) {
                    let (name, local) = imported(item, source);
                    bind(
                        &mut names,
                        local,
                        whole.then(|| format!("{module}{OF}{name}")),
                    );
                }
                return Visit::Skip;
            }
            "import_statement" => {
                let whole = top(n);
                let mut w = n.walk();
                for item in n.children_by_field_name("name", &mut w) {
                    let (name, local) = imported(item, source);
                    // `import a.b` binds `a`; it is called as `a.b.f`.
                    let to = whole.then(|| format!("{name}{OF}"));
                    if names.get(local).is_none_or(|b| *b != to) {
                        bind(&mut names, local, to);
                    }
                }
                return Visit::Skip;
            }
            "parameters" | "lambda_parameters" => {
                let mut w = n.walk();
                for p in n.named_children(&mut w) {
                    let name = p
                        .child_by_field_name("name")
                        .or_else(|| {
                            (p.kind() != "identifier")
                                .then(|| p.named_child(0))
                                .flatten()
                        })
                        .unwrap_or(p);
                    if name.kind() == "identifier" {
                        bind(&mut names, node_text(name, source), None);
                    }
                }
            }
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
                if let Some(left) = n.child_by_field_name("left") {
                    let mut w = left.walk();
                    let one = (left.kind() == "identifier").then_some(left);
                    for t in one.into_iter().chain(left.named_children(&mut w)) {
                        if t.kind() == "identifier" && left.kind() != "attribute" {
                            bind(&mut names, node_text(t, source), None);
                        }
                    }
                }
            }
            "named_expression" => {
                if let Some(t) = n.child_by_field_name("name") {
                    bind(&mut names, node_text(t, source), None);
                }
            }
            "as_pattern_target" => {
                if let Some(t) = n.named_child(0).filter(|t| t.kind() == "identifier") {
                    bind(&mut names, node_text(t, source), None);
                }
            }
            "call" => calls.push(n),
            _ => {}
        }
        Visit::Descend
    });
    let mut out = BTreeSet::new();
    let taken: Vec<_> = calls
        .into_iter()
        .map(|call| (call, taken(call, fam)))
        .filter(|(_, (how, _))| *how != Taken::No)
        .collect();
    let kept = taken.iter().filter(|(_, (how, _))| *how == Taken::Kept);
    let needed = needed_later(root, kept.map(|(call, _)| *call), fam, source);
    for (call, (how, awaited)) in taken {
        if how == Taken::Kept && !needed.contains(&call.id()) {
            continue;
        }
        let Some(f) = call.child_by_field_name("function") else {
            continue;
        };
        let known = |n: Node<'t>| {
            (n.kind() == "identifier")
                .then(|| names.get(node_text(n, source)).cloned().flatten())
                .flatten()
        };
        let to = match f.kind() {
            "identifier" => known(f).filter(|t| !t.ends_with(OF)),
            "attribute" => {
                let (Some(object), Some(method)) = (
                    f.child_by_field_name("object"),
                    f.child_by_field_name("attribute"),
                ) else {
                    continue;
                };
                let method = node_text(method, source);
                let text = node_text(object, source);
                match object.kind() {
                    "identifier" if text == "self" => {
                        let class = |a: Node<'t>| a.kind() == "class_definition";
                        fam.nearest(crate::walk::fact::PY_CLASS, call, class)
                            .and_then(|c| c.child_by_field_name("name"))
                            .map(|c| format!("{OF}{}.{method}", node_text(c, source)))
                    }
                    // `pay.refund()`, `shop.pay.refund()`
                    "identifier" | "attribute" => names
                        .get(text)
                        .cloned()
                        .flatten()
                        // `Card.charge()`, or `pay.refund()` after
                        // `from shop import pay`
                        .map(|t| match t.ends_with(OF) {
                            true => format!("{t}{method}"),
                            false => format!("{t}.{method}"),
                        }),
                    // `Card().charge()`
                    "call" => object
                        .child_by_field_name("function")
                        .and_then(known)
                        .filter(|t| !t.ends_with(OF))
                        .map(|t| format!("{t}.{method}")),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(to) = to else { continue };
        out.insert(match awaited {
            true => to.replacen(OF, &format!("{OF}{AWAITED}"), 1),
            false => to,
        });
    }
    out
}

/// The name an import takes, and the name it gives it.
fn imported<'s>(item: Node<'_>, source: &'s str) -> (&'s str, &'s str) {
    match (
        item.child_by_field_name("name"),
        item.child_by_field_name("alias"),
    ) {
        (Some(n), Some(a)) => (node_text(n, source), node_text(a, source)),
        _ => (node_text(item, source), node_text(item, source)),
    }
}

/// The module a Python file is, with dots.
fn module(path: &str) -> String {
    let path = path.strip_suffix(".py").unwrap_or(path);
    let path = path.strip_suffix("__init__").unwrap_or(path);
    path.trim_end_matches('/').replace('/', ".")
}

/// What other files use, by the path of the file that defines it: the entries
/// of [`used`], as that file's own. `files` are the paths of all Python files.
///
/// An absolute import means the one file whose path ends so and that is not
/// itself in a package there (`queue` is not `shop/queue.py`).
pub(crate) fn across(
    files: &[&str],
    uses: &[(&str, BTreeSet<String>)],
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if uses.is_empty() {
        return out;
    }
    let packages: BTreeSet<String> = files
        .iter()
        .filter(|f| f.ends_with("__init__.py"))
        .map(|f| module(f))
        .collect();
    let mut by_last: BTreeMap<String, Vec<(String, &str)>> = BTreeMap::new();
    let mut by_module: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for f in files {
        let m = module(f);
        let last = m.rsplit('.').next().unwrap_or(&m).to_string();
        by_module.entry(m.clone()).or_default().push(f);
        by_last.entry(last).or_default().push((m, f));
    }
    let mut known: BTreeMap<String, Option<&str>> = BTreeMap::new();
    for (path, names) in uses {
        let mut read: Vec<(String, String)> = Vec::new();
        for entry in names {
            let Some((from, name)) = entry.split_once(OF).filter(|(m, _)| !m.is_empty()) else {
                continue;
            };
            // `pay.refund` of `shop` may be `refund` of `shop.pay`.
            let (awaited, plain) = match name.strip_prefix(AWAITED) {
                Some(plain) => (AWAITED, plain),
                None => ("", name),
            };
            if let Some((of, name)) = plain.split_once('.') {
                let dot = if from.ends_with('.') { "" } else { "." };
                read.push((format!("{from}{dot}{of}"), format!("{awaited}{name}")));
            }
            read.push((from.to_string(), name.to_string()));
        }
        for (from, name) in &read {
            let up = from.len() - from.trim_start_matches('.').len();
            let target = if up > 0 {
                let mut here = module(path);
                let levels = up - usize::from(path.ends_with("__init__.py"));
                for _ in 0..levels {
                    here.truncate(here.rfind('.').unwrap_or(0));
                }
                let of = match (here.is_empty(), from[up..].is_empty()) {
                    (_, true) => here,
                    (true, _) => from[up..].to_string(),
                    _ => format!("{here}.{}", &from[up..]),
                };
                by_module.get(&of).filter(|f| f.len() == 1).map(|f| f[0])
            } else {
                *known.entry(from.to_string()).or_insert_with(|| {
                    let last = from.rsplit('.').next().unwrap_or(from);
                    let mut found = by_last.get(last)?.iter().filter(|(m, _)| {
                        m == from
                            || m.strip_suffix(from)
                                .and_then(|p| p.strip_suffix('.'))
                                .is_some_and(|p| !packages.contains(p))
                    });
                    match (found.next(), found.next()) {
                        (Some((_, f)), None) => Some(*f),
                        _ => None,
                    }
                })
            };
            if let Some(f) = target {
                out.entry(f.to_string())
                    .or_default()
                    .insert(format!("{OF}{name}"));
            }
        }
    }
    out
}
