//! What a test leaves behind when it is through (`self.failed = True`,
//! `bad++`), and whether anything else in the file asks for it: a teardown,
//! or a test that runs later. By name alone.

use super::inert::{last_part, logs, named, stored, words};
use super::node_text;
use crate::walk::preorder_with;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

thread_local! {
    /// The lines where bodies start that only a base class can fail, one that was
    /// not read.
    static BY_BASE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Those noted since the last call.
pub(super) fn by_base() -> Vec<usize> {
    BY_BASE.take()
}

/// The names that a file asks for, each with the first and the last place,
/// and its classes.
#[derive(Debug, Clone, Default)]
pub struct Names {
    asked: HashMap<String, (usize, usize)>,
    classes: HashSet<String>,
}

/// Base classes that ask for nothing a test stores.
const PLAIN: &str = "TestCase IsolatedAsyncioTestCase AsyncTestCase TransactionTestCase SimpleTestCase Test Spec object Object ABC";

impl Names {
    fn read(root: Node<'_>, source: &str) -> Names {
        let mut out = Names::default();
        let mut set = HashSet::new();
        preorder_with(root, false, |n, &quiet| {
            let kind = n.kind();
            if kind.contains("comment") {
                return None;
            }
            if n.child_count() == 0 {
                let name = node_text(n, source).trim_matches(['"', '\'', '`', '@', ':']);
                if n.is_named() && !quiet && !set.contains(&n.start_byte()) && name.len() < 200 {
                    let at = n.start_byte();
                    let known = out.asked.get_mut(name).map(|(_, last)| *last = at);
                    if known.is_none() {
                        out.asked.insert(name.to_string(), (at, at));
                    }
                }
                return None;
            }
            // `let bad = 0`, `private boolean failed;`
            let declares = ["declarator", "variable_declaration", "field_definition"];
            let name = n.child_by_field_name("name").or_else(|| n.named_child(0));
            let name = name.map(|name| node_text(name, source));
            if declares.iter().any(|k| kind.ends_with(k)) {
                set.extend(name.map(|name| place(name, source)));
            } else if matches!(kind, "class_definition" | "class_declaration" | "class") {
                out.classes.extend(name.map(str::to_string));
            }
            set.extend(stored(n, source).map(|to| place(last_part(to), source)));
            Some(
                quiet
                    || logs(n, source)
                    || matches!(kind, "global_statement" | "nonlocal_statement"),
            )
        });
        out
    }
}

/// Where in the file a part of its text is.
pub(super) fn place(part: &str, source: &str) -> usize {
    part.as_ptr() as usize - source.as_ptr() as usize
}

/// Whether something outside of `body` asks for `name`. For a field, a base
/// class that was not read may: then the body is noted.
pub(super) fn asked(
    names: &std::sync::OnceLock<Names>,
    body: Node<'_>,
    source: &str,
    name: &str,
    field: bool,
) -> bool {
    let mut around: Vec<Node<'_>> = std::iter::successors(Some(body), |n| n.parent())
        .take(64)
        .collect();
    let names = names.get_or_init(|| {
        let root = around.last().filter(|n| n.parent().is_none());
        root.map(|root| Names::read(*root, source))
            .unwrap_or_default()
    });
    if let Some((first, last)) = names.asked.get(name.trim_start_matches('@'))
        && (*first < body.start_byte() || *last >= body.end_byte())
    {
        return true;
    }
    around.retain(|n| matches!(n.kind(), "class_definition" | "class_declaration" | "class"));
    let Some(class) = around.first().filter(|_| field) else {
        return false;
    };
    let bases = named(*class).into_iter().skip(1).filter(|c| {
        [
            "argument_list",
            "superclass",
            "class_heritage",
            "base_list",
            "delegation_specifiers",
        ]
        .contains(&c.kind())
    });
    let mut bases = bases.flat_map(|b| node_text(b, source).split(','));
    let unread = bases.any(|base| {
        let base = base.split(['<', '=']).next().unwrap_or("");
        let last = words(base).last().unwrap_or("");
        !names.classes.contains(last) && !words(PLAIN).any(|w| w == last)
    });
    if unread {
        BY_BASE.with_borrow_mut(|all| all.push(body.start_position().row + 1));
    }
    unread
}
