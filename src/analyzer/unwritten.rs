//! Python: a function that is only a docstring.
//!
//! Such a function is as often whole (a hook, a null object, an event nobody
//! needs) as it is not written, and the finding on it is critical. So it is a
//! placeholder only where something says that it should do more:
//!
//! - its return annotation, or a `Returns`/`Yields` section of its docstring,
//!   promises a value that is not `None`;
//! - the project uses what it returns ([`used`]);
//! - its docstring says that it is not written ([`says_unfinished`]).
//!
//! What a docstring says in prose (`"""Charge the card."""`) is no such sign.

use super::node_text;
use crate::walk::{Links, Visit, preorder};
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
    if says_unfinished(doc) {
        return true;
    }
    if is_specification(function, fam, source) {
        return false;
    }
    let promised = function
        .child_by_field_name("return_type")
        .is_some_and(|t| is_a_value(node_text(t, source)));
    promised
        || has_returns_section(doc)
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

/// Whether a docstring has a section on what the function returns: `Returns:`,
/// `Returns` underlined, `:return:`, `:rtype:`, `@return`.
fn has_returns_section(doc: &str) -> bool {
    let mut lines = doc
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim_matches(['"', '\''])
        .lines()
        .map(str::trim)
        .peekable();
    while let Some(line) = lines.next() {
        let word = line.trim_start_matches([':', '@']);
        let head = word.split([':', ' ']).next().unwrap_or("");
        let (field, rest) = (word.len() < line.len(), word[head.len()..].trim());
        let underlined = lines
            .peek()
            .is_some_and(|l| l.len() > 2 && l.chars().all(|c| c == '-' || c == '='));
        let section = match head {
            "return" | "returns" | "rtype" | "yield" | "yields" => field,
            "Return" | "Returns" | "Yield" | "Yields" => {
                rest.starts_with(':') || rest.is_empty() && underlined
            }
            _ => false,
        };
        if !section {
            continue;
        }
        if underlined {
            lines.next();
        }
        let what = rest.trim_start_matches(':').trim();
        let what = if what.is_empty() {
            lines.by_ref().find(|l| !l.is_empty()).unwrap_or("")
        } else {
            what
        };
        let nothing = what
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "None" | "none" | "Nothing" | "nothing"));
        if !what.is_empty() && !nothing {
            return true;
        }
    }
    false
}

/// Whether a docstring says that the function is not written yet. A word that
/// may as well be what the function is about (`Delete the todo.`) says it only
/// where it stands as a mark.
fn says_unfinished(doc: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if doc
        .split(|c: char| !is_word(c))
        .any(|w| matches!(w, "TODO" | "FIXME" | "XXX" | "TBD"))
    {
        return true;
    }
    let lower = doc.to_lowercase();
    // Left to a subclass, or to a backend.
    if ["subclass", "overrid", "overload", " by "]
        .iter()
        .any(|w| lower.contains(w))
    {
        return false;
    }
    let first = lower
        .trim_start_matches(|c: char| !is_word(c))
        .split(|c: char| !is_word(c))
        .next()
        .unwrap_or("");
    matches!(first, "stub" | "placeholder" | "unimplemented")
        || [
            "not implemented",
            "not yet implemented",
            "to be implemented",
            "not written yet",
            "not yet written",
        ]
        .iter()
        .any(|p| lower.contains(p))
        || super::says_implement_me(&lower)
}

/// A method that takes no `self`, in a class that extends another: one of an
/// interface (`zope.interface`), which only says what others do. What is
/// declared under `if TYPE_CHECKING:` never runs.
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
        "if_statement" => a
            .child_by_field_name("condition")
            .is_some_and(|c| node_text(c, source).ends_with("TYPE_CHECKING")),
        _ => false,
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
    /// Not at all, passed on, or asked only whether there is one.
    No,
    /// Kept in a variable or given to another function.
    Kept,
    /// In a way that `None` does not allow.
    Needed,
}

fn taken<'t>(call: Node<'t>, fam: &Links<'t>, source: &str) -> (Taken, bool) {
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
        "attribute" | "binary_operator" | "unary_operator" | "list_splat" | "assert_statement"
        | "raise_statement" => Taken::Needed,
        "call" if is("function") => Taken::Needed,
        "subscript" if is("value") => Taken::Needed,
        "for_statement" | "for_in_clause" if is("right") => Taken::Needed,
        "comparison_operator" => {
            let mut w = above.walk();
            let none = above
                .children(&mut w)
                .any(|c| matches!(c.kind(), "none" | "is" | "is not"));
            if none { Taken::No } else { Taken::Needed }
        }
        "assignment" if is("right") => match above.child_by_field_name("left") {
            Some(l) if matches!(l.kind(), "pattern_list" | "tuple_pattern" | "list_pattern") => {
                Taken::Needed
            }
            Some(l) if node_text(l, source).starts_with('_') => Taken::No,
            _ => Taken::Kept,
        },
        "argument_list" | "keyword_argument" | "list" | "tuple" | "set" | "pair"
        | "interpolation" => Taken::Kept,
        _ => Taken::No,
    };
    (how, awaited)
}

/// The functions whose result the file uses, as `module` + [`OF`] + name; with
/// no module, functions of its own. Only what a name certainly means counts:
/// one bound once in the file, by a `def`, a `class` or an import at the top.
/// A method counts where it is called on `self`, there only where `None` would
/// fail (a hook may return something, and mostly does not), or on a new object.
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
    for call in calls {
        let (how, awaited) = taken(call, fam, source);
        if how == Taken::No {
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
                    "identifier" if text == "self" => (how == Taken::Needed)
                        .then(|| {
                            let class = |a: Node<'t>| a.kind() == "class_definition";
                            fam.nearest(crate::walk::fact::PY_CLASS, call, class)?
                                .child_by_field_name("name")
                        })
                        .flatten()
                        .map(|c| format!("{OF}{}.{method}", node_text(c, source))),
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

#[cfg(test)]
mod tests {
    use super::*;

    // @req(CP-76)
    #[test]
    fn a_section_on_what_is_returned_is_told_from_prose() {
        for (doc, has) in [
            (
                "\"\"\"Pay.\n\n    Returns:\n        The receipt.\n    \"\"\"",
                true,
            ),
            (
                "\"\"\"Pay.\n\n    Returns\n    -------\n    Receipt\n    \"\"\"",
                true,
            ),
            ("\"\"\"Pay.\n\n    :returns: the receipt\n    \"\"\"", true),
            ("\"\"\"Pay.\n\n    :rtype: Receipt\"\"\"", true),
            ("\"\"\"Pay.\n\n    Yields: receipts\"\"\"", true),
            ("\"\"\"Pay.\n\n    Returns: None\"\"\"", false),
            (
                "\"\"\"Pay.\n\n    Returns\n    -------\n    None\"\"\"",
                false,
            ),
            ("\"\"\"Pay.\n\n    :rtype: None\"\"\"", false),
            ("\"\"\"Pay and return the receipt.\"\"\"", false),
            ("\"\"\"Returns nothing.\"\"\"", false),
            ("\"\"\"Return the thing.\"\"\"", false),
        ] {
            assert_eq!(has_returns_section(doc), has, "{doc}");
        }
    }

    // @req(CP-76)
    #[test]
    fn a_mark_is_told_from_what_a_function_is_about() {
        for (doc, says) in [
            ("\"\"\"TODO\"\"\"", true),
            ("\"\"\"Refund. FIXME: write it.\"\"\"", true),
            ("\"\"\"Not implemented yet.\"\"\"", true),
            ("\"\"\"Stub.\"\"\"", true),
            ("\"\"\"Delete the todo.\"\"\"", false),
            ("\"\"\"Implemented by subclasses.\"\"\"", false),
            ("\"\"\"Not implemented by this backend.\"\"\"", false),
            ("\"\"\"Return the price. Must be implemented.\"\"\"", false),
            ("\"\"\"Format the placeholder of a field.\"\"\"", false),
        ] {
            assert_eq!(says_unfinished(doc), says, "{doc}");
        }
    }
}
