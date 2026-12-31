//! JavaScript: what a function does with what a promise was rejected with.
//!
//! The rule for an assertion in a promise chain: it counts only if its
//! failure can still reach the runner. Whatever is given to `.catch(…)`, or
//! second to `.then(…)`, takes the failure, so it has to be read, by whatever
//! name it is given. It passes the failure on if it throws, fails, stores it
//! or hands it to something of the test (`done`, `errs.push`); it drops it if
//! it is a logger, does nothing, or only turns it into a value that nobody
//! reads. Of a function that the file imports neither can be said: the
//! assertion keeps its credit, and the report says so.

use super::inert::{callee, named, only_writes, short};
use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tree_sitter::Node;

/// What a handler does with the failure, the better for the test the later.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Does {
    Drops,
    /// Gives back something made of it: dropped where nobody reads that.
    Gives,
    /// Something that is not defined in the file.
    Unread,
    HandsOn,
}

/// The functions of a file that may be handlers.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Handlers {
    /// What those do that have a name of their own (`noop`, `helper.ignore`).
    named: BTreeMap<String, Does>,
    imported: BTreeSet<String>,
}

/// A handler is short. What is longer is not read, so that functions within
/// functions are not read again and again.
const LONG: usize = 2000;
/// How many functions are followed from one to the other.
const DEEP: usize = 4;

/// Reads a file's named functions, where it has a promise with a handler.
pub(crate) fn read<'t>(root: Node<'t>, source: &str) -> Handlers {
    if !["catch", ".then("].iter().any(|w| source.contains(w)) {
        return Handlers::default();
    }
    let mut functions: HashMap<String, Option<Node<'t>>> = HashMap::new();
    let mut imported = BTreeSet::new();
    // How often each is named, and whether it is asked.
    let mut mocks: BTreeMap<String, (usize, bool)> = BTreeMap::new();
    preorder(root, |n, _| {
        let text = |n: Node<'_>| node_text(n, source).to_string();
        let mut declare = |name: String, f: Option<Node<'t>>| {
            // A name declared twice says nothing.
            let seen = functions.contains_key(&name);
            functions.insert(name, f.filter(|_| !seen));
        };
        match n.kind() {
            "import_specifier" | "import_clause" | "namespace_import" => {
                let own = n.child_by_field_name("alias");
                let own = own.or_else(|| n.child_by_field_name("name"));
                let own = own.or_else(|| {
                    let mut parts = named(n).into_iter();
                    parts.rfind(|c| c.kind() == "identifier")
                });
                imported.extend(own.map(text));
            }
            "function_declaration" => {
                if let Some(name) = n.child_by_field_name("name") {
                    declare(text(name), Some(n));
                }
            }
            "variable_declarator" => {
                let name = n.child_by_field_name("name");
                let value = n.child_by_field_name("value").map(bare);
                let (Some(name), Some(value)) = (name, value) else {
                    return Visit::Descend;
                };
                let head = short(value, source).unwrap_or("");
                if head.starts_with("require(") || head.starts_with("await import(") {
                    preorder(name, |p, _| {
                        if p.child_count() == 0 && p.kind().contains("identifier") {
                            imported.insert(text(p));
                        }
                        Visit::Descend
                    });
                } else if name.kind() == "identifier" {
                    let name = text(name);
                    if is_mock(value, head) {
                        mocks.insert(name.clone(), (0, false));
                    }
                    for m in named(value)
                        .into_iter()
                        .filter(|_| value.kind() == "object")
                    {
                        let key = m.child_by_field_name("key");
                        let key = key.or_else(|| m.child_by_field_name("name"));
                        let f = match m.kind() {
                            "pair" => m.child_by_field_name("value").filter(|v| written(*v)),
                            _ => Some(m).filter(|m| m.kind() == "method_definition"),
                        };
                        if let (Some(key), Some(_)) = (key, f) {
                            declare(format!("{name}.{}", text(key)), f);
                        }
                    }
                    declare(name, Some(value).filter(|v| written(*v)));
                }
            }
            _ => {}
        }
        Visit::Descend
    });
    let functions = functions.into_iter().filter_map(|(k, f)| Some((k, f?)));
    let functions: HashMap<String, Node<'_>> = functions.collect();
    let mut all = Handlers {
        named: BTreeMap::new(),
        imported,
    };
    if !mocks.is_empty() {
        preorder(root, |n, _| {
            if n.child_count() == 0
                && let Some((count, asked)) = mocks.get_mut(node_text(n, source))
            {
                *count += 1;
                // `expect(onError`, `wasCalled(onError`, `onError.`
                let before = &source[..n.start_byte()];
                *asked |= source[n.end_byte()..].starts_with('.')
                    || ["expect(", "alled("].iter().any(|a| before.ends_with(a));
            }
            Visit::Descend
        });
    }
    // `const onError = jest.fn();`: whoever asks it names it again.
    for (name, (count, asked)) in mocks {
        let does = match count {
            0..=2 => Does::Drops,
            _ if asked => Does::HandsOn,
            _ => Does::Unread,
        };
        all.named.insert(name, does);
    }
    // Those that call no other of the file come first, and so on.
    for _ in 0..DEEP {
        let unread = functions
            .iter()
            .filter(|(n, _)| !all.named.contains_key(*n));
        let read = unread.filter_map(|(name, f)| {
            let asks_no_other = |called: &str| {
                called == name || all.named.contains_key(called) || !functions.contains_key(called)
            };
            Some((
                name.clone(),
                all.body(*f, source, &asks_no_other, &|_| false)?,
            ))
        });
        let read: Vec<_> = read.collect();
        if read.is_empty() {
            break;
        }
        all.named.extend(read);
    }
    all
}

/// Without parentheses and what TypeScript adds: `(noop as any)`.
pub(super) fn bare(mut n: Node<'_>) -> Node<'_> {
    while matches!(
        n.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) {
        let Some(inner) = n.named_child(0) else { break };
        n = inner;
    }
    n
}

/// Whether `n` is a function that is written there.
pub(super) fn written(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "generator_function"
    )
}

/// What the function `name` does, where that is known by its name.
fn known(name: &str) -> Option<Does> {
    let lower = name.to_ascii_lowercase();
    let (receiver, last) = lower.rsplit_once('.').unwrap_or(("", &lower));
    let root = lower.split('.').next().unwrap_or("");
    let is = |all: &[&str]| all.contains(&last);
    if only_writes(name) {
        return Some(Does::Drops);
    }
    if matches!(root, "assert" | "expect" | "chai" | "should")
        || [
            "fail", "reject", "assert", "expect", "throw", "rethrow", "raise",
        ]
        .iter()
        .any(|w| last.starts_with(w))
        || is(&[
            "done",
            "next",
            "cb",
            "callback",
            "exit",
            "abort",
            "iferror",
            "unreachable",
            "skip",
            "push",
            "unshift",
            "add",
            "set",
            "emit",
            "end",
            "destroy",
        ])
        || (last == "error" && receiver == "t")
    {
        return Some(Does::HandsOn);
    }
    if is(&[
        "diagnostic",
        "comment",
        "dir",
        "table",
        "noop",
        "isnan",
        "isarray",
    ]) {
        return Some(Does::Drops);
    }
    let gives = match receiver {
        "" => is(&["string", "boolean", "number", "object", "identity"]),
        "_" | "lodash" | "json" | "util" => is(&["identity", "stringify", "inspect", "format"]),
        "promise" => last == "resolve",
        _ => false,
    };
    gives.then_some(Does::Gives)
}

/// `jest.fn()`, `sinon.stub()`, as `text` of `n` has it.
fn is_mock(n: Node<'_>, text: &str) -> bool {
    n.kind() == "call_expression"
        && ["fn()", "stub()", "spy()", "fake()"]
            .iter()
            .any(|f| text.ends_with(f))
}

/// What `done(…)` takes for no error.
pub(super) fn is_falsy(text: &str) -> bool {
    matches!(text, "null" | "undefined" | "false" | "0" | "''" | "\"\"")
}

/// What the names around a promise are.
pub(super) struct Names<'f> {
    pub is_parameter: &'f dyn Fn(&str) -> bool,
    /// `resolve` of a promise whose value nobody reads.
    pub settles: &'f dyn Fn(&str) -> bool,
}

/// Whether `n` is no function, so that a promise goes on without it.
fn is_nothing(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "undefined" | "null" | "number" | "string" | "true" | "false" | "object" | "array"
    )
}

impl Handlers {
    /// What is done with a failure by `handler`, as it is given to a promise:
    /// `None` when that is no function. `unread` when nobody reads what the
    /// chain gives.
    pub(super) fn takes(
        &self,
        handler: Node<'_>,
        source: &str,
        unread: bool,
        names: &Names<'_>,
    ) -> Option<Does> {
        let mut h = bare(handler);
        // `console.error.bind(console)`
        while h.kind() == "call_expression"
            && let Some(f) = callee(h).filter(|f| f.kind() == "member_expression")
            && let Some(of) = f.child_by_field_name("object")
            && f.child_by_field_name("property")
                .is_some_and(|p| node_text(p, source) == "bind")
        {
            h = bare(of);
        }
        if is_nothing(h) {
            return None;
        }
        let name = short(h, source).unwrap_or("");
        let does = match h.kind() {
            _ if written(h) => self
                .body(h, source, &|_| true, names.settles)
                .unwrap_or(Does::HandsOn),
            "identifier" | "member_expression" => {
                let head = name.split(['.', '?']).next().unwrap_or(name);
                match (names.is_parameter)(head) {
                    true if (names.settles)(name) => Does::Drops,
                    // `t.diagnostic`
                    true if head != name && known(name) == Some(Does::Drops) => Does::Drops,
                    true => Does::HandsOn,
                    false => self.called(name).unwrap_or(Does::Unread),
                }
            }
            // `jest.fn()`: nobody can ask it, for it has no name.
            _ if is_mock(h, name) => Does::Drops,
            _ => Does::Unread,
        };
        Some(match does {
            Does::Gives if unread => Does::Drops,
            Does::Gives => Does::HandsOn,
            does => does,
        })
    }

    /// What the function that `callee` names does with what it is given,
    /// `None` where nothing is known of it.
    fn called(&self, callee: &str) -> Option<Does> {
        let callee = callee.trim();
        let head = callee.split(['.', '?']).next().unwrap_or(callee);
        let own = self.named.get(callee).copied();
        own.or_else(|| known(callee))
            .or_else(|| self.imported.contains(head).then_some(Does::Unread))
    }

    /// What a function that is written out does with its first parameter.
    /// `None` when it calls one of which `readable` says that it is not known
    /// yet.
    fn body(
        &self,
        f: Node<'_>,
        source: &str,
        readable: &dyn Fn(&str) -> bool,
        settles: &dyn Fn(&str) -> bool,
    ) -> Option<Does> {
        let Some(body) = f.child_by_field_name("body") else {
            return Some(Does::HandsOn);
        };
        if f.end_byte() - f.start_byte() > LONG {
            return Some(Does::HandsOn);
        }
        let error = super::chains::parameters(f).first().copied();
        let error = error
            .map(|p| super::chains::bound(p, source))
            .unwrap_or_default();
        let is_error = |n: Node<'_>| {
            n.child_count() == 0
                && n.kind().ends_with("identifier")
                && n.kind() != "property_identifier"
                && error.contains(&node_text(n, source))
        };
        let mentions = |n: Node<'_>| {
            let mut found = false;
            preorder(n, |c, _| {
                found |= is_error(c);
                if found { Visit::Stop } else { Visit::Descend }
            });
            found
        };
        // `done()`, without an error, says that all is well.
        let is_completion = |name: &str, call: Node<'_>| {
            let args = call.child_by_field_name("arguments").map(named);
            matches!(name, "done" | "next" | "cb" | "callback")
                && args
                    .unwrap_or_default()
                    .first()
                    .is_none_or(|a| is_falsy(node_text(*a, source).trim()))
        };
        // Up to where what is written is only logged.
        let mut logged = 0;
        let (mut does, mut known) = (Does::Drops, true);
        preorder(body, |n, _| {
            let here = match n.kind() {
                "throw_statement"
                | "assignment_expression"
                | "augmented_assignment_expression"
                | "update_expression"
                | "yield_expression" => Does::HandsOn,
                // `throw`n or handed on; `new Date()` before it is no more than
                // that, nor is what a logger is given.
                "new_expression" if n.start_byte() >= logged && mentions(n) => Does::HandsOn,
                // `const text = String(e);`: another name for it.
                "variable_declarator" if mentions(n) => Does::HandsOn,
                "call_expression" => {
                    let name = callee(n).and_then(|c| short(c, source)).unwrap_or("");
                    known &= readable(name);
                    match self.called(name) {
                        _ if settles(name) => {
                            logged = logged.max(n.end_byte());
                            Does::Drops
                        }
                        Some(Does::HandsOn) if is_completion(name, n) => Does::Drops,
                        Some(Does::HandsOn) => Does::HandsOn,
                        Some(Does::Drops) => {
                            logged = logged.max(n.end_byte());
                            Does::Drops
                        }
                        Some(does) if mentions(n) => does,
                        // Of the test, or a method of the error itself.
                        None if name.split('.').next().is_some_and(|e| error.contains(&e)) => {
                            Does::Gives
                        }
                        None if mentions(n) => Does::HandsOn,
                        _ => Does::Drops,
                    }
                }
                _ if is_error(n) && n.start_byte() >= logged => Does::Gives,
                _ => Does::Drops,
            };
            does = does.max(here);
            Visit::Descend
        });
        known.then_some(does)
    }
}
