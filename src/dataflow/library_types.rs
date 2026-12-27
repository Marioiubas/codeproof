//! The variables of a file that hold a value of the language's own library:
//! `all` after `List<Integer> all = new ArrayList<>()`. A test's class may
//! have an `add` that checks something; `all.add(price)` is not a call of it.

use super::assertion::Family;
use super::node_text;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Types known by their name alone, unless the file imports or declares
/// another of the name.
const TYPES: &[&str] = &[
    "ArrayDeque",
    "ArrayList",
    "Array",
    "AtomicBoolean",
    "AtomicInteger",
    "AtomicLong",
    "AtomicReference",
    "BigDecimal",
    "BigInteger",
    "BitSet",
    "BlockingQueue",
    "ByteArrayOutputStream",
    "Collection",
    "CompletableFuture",
    "ConcurrentBag",
    "ConcurrentDictionary",
    "ConcurrentHashMap",
    "ConcurrentLinkedQueue",
    "ConcurrentMap",
    "ConcurrentQueue",
    "CopyOnWriteArrayList",
    "CountDownLatch",
    "CyclicBarrier",
    "Deque",
    "Dictionary",
    "EnumMap",
    "ExecutorService",
    "HashMap",
    "HashSet",
    "ICollection",
    "IDictionary",
    "IEnumerable",
    "IList",
    "ISet",
    "Iterable",
    "Iterator",
    "LinkedBlockingQueue",
    "LinkedHashMap",
    "LinkedHashSet",
    "LinkedList",
    "List",
    "Map",
    "MemoryStream",
    "MutableCollection",
    "MutableList",
    "MutableMap",
    "MutableSet",
    "Optional",
    "PriorityQueue",
    "Properties",
    "Queue",
    "ReentrantLock",
    "Semaphore",
    "Set",
    "SortedMap",
    "SortedSet",
    "Stack",
    "Stream",
    "String",
    "StringBuffer",
    "StringBuilder",
    "StringWriter",
    "TreeMap",
    "TreeSet",
    "Vector",
    "WeakMap",
    "WeakSet",
];

/// Functions that make one.
const MAKERS: &[&str] = &[
    "arrayListOf",
    "arrayOf",
    "buildList",
    "buildMap",
    "emptyList",
    "emptyMap",
    "hashMapOf",
    "hashSetOf",
    "linkedMapOf",
    "listOf",
    "mapOf",
    "mutableListOf",
    "mutableMapOf",
    "mutableSetOf",
    "setOf",
    "sortedMapOf",
    "sortedSetOf",
];

struct Types<'s> {
    /// The classes a file declares, and the simple names it imports, with
    /// whether from the platform.
    own: BTreeMap<&'s str, bool>,
}

impl Types<'_> {
    fn is_library(&self, written: &str) -> bool {
        let name = written
            .split(['<', '?', '[', '('])
            .next()
            .unwrap_or(written)
            .trim();
        // `java.util.List`, `Map.Entry`: by where it begins.
        let (first, rest) = name.split_once('.').unwrap_or((name, ""));
        if !rest.is_empty() && is_platform(name) {
            return true;
        }
        let name = first.trim();
        match self.own.get(name) {
            Some(platform) => *platform,
            None => TYPES.contains(&name),
        }
    }
}

fn is_platform(path: &str) -> bool {
    ["java.", "javax.", "kotlin.", "System."]
        .iter()
        .any(|p| format!("{path}.").starts_with(p))
}

/// The variables, fields and parameters that hold nothing but such values,
/// as they are written (`all`, `this.all`).
pub fn values(root: Node<'_>, source: &str, family: Family) -> BTreeSet<String> {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut types = Types {
        own: BTreeMap::new(),
    };
    crate::walk::preorder(root, |n, _| {
        match n.kind() {
            "class_declaration"
            | "interface_declaration"
            | "class_definition"
            | "object_declaration"
            | "record_declaration" => {
                if let Some(name) = n.child_by_field_name("name") {
                    types.own.insert(text(name), false);
                }
            }
            "import_declaration" | "import" | "import_header" => {
                let t = text(n).trim_end_matches(';').trim();
                let path = t.strip_prefix("import").unwrap_or(t).trim();
                if let Some((_, name)) = path.rsplit_once('.')
                    && name != "*"
                {
                    types.own.insert(name.trim(), is_platform(path));
                }
                return crate::walk::Visit::Skip;
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    let made = |v: Node<'_>| {
        match v.kind() {
            // Python, JavaScript.
            "list"
            | "dictionary"
            | "set"
            | "list_comprehension"
            | "dictionary_comprehension"
            | "set_comprehension"
            | "array"
            | "string"
            | "string_literal"
            | "tuple" => {
                return true;
            }
            _ => {}
        }
        let t = text(v);
        let is_new = t.strip_prefix("new ");
        let t = is_new.unwrap_or(t).trim_start();
        let end = t
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')))
            .unwrap_or(t.len());
        let (callee, rest) = t.split_at(end);
        // The value itself, not what a method of it gives.
        let whole = matches!(
            v.kind(),
            "object_creation_expression"
                | "new_expression"
                | "call_expression"
                | "call"
                | "method_invocation"
        ) && !after_arguments(rest).starts_with(['.', '?']);
        if !whole {
            return false;
        }
        match family {
            Family::Python => matches!(callee, "list" | "dict" | "set" | "deque" | "bytearray"),
            Family::JavaScript => is_new.is_some() && types.is_library(callee),
            Family::Kotlin => MAKERS.contains(&callee) || types.is_library(callee),
            // `List.of(…)`
            _ if is_new.is_none() => callee
                .rsplit_once('.')
                .is_some_and(|(t, m)| matches!(m, "of" | "copyOf") && types.is_library(t)),
            _ => types.is_library(callee),
        }
    };
    let mut held: BTreeSet<String> = BTreeSet::new();
    let mut other: BTreeSet<String> = BTreeSet::new();
    let mut give = |name: Option<Node<'_>>, library: bool| {
        if let Some(name) = name {
            let into = if library { &mut held } else { &mut other };
            into.insert(text(name).to_string());
        }
    };
    crate::walk::preorder(root, |n, _| {
        let of_type = |t: Node<'_>| types.is_library(text(t));
        match n.kind() {
            // Java and C#.
            "local_variable_declaration" | "field_declaration" | "variable_declaration"
                if n.child_by_field_name("type").is_some() =>
            {
                let ty = n.child_by_field_name("type");
                let inferred = ty.is_some_and(|t| text(t) == "var");
                let mut w = n.walk();
                for d in n.named_children(&mut w) {
                    if d.kind() == "variable_declarator" {
                        let name = d.child_by_field_name("name").or_else(|| d.named_child(0));
                        let value = d
                            .child_by_field_name("value")
                            .or_else(|| d.named_child(d.named_child_count().saturating_sub(1)));
                        let library = if inferred {
                            value.is_some_and(made)
                        } else {
                            ty.is_some_and(of_type)
                        };
                        give(name, library);
                    }
                }
            }
            "formal_parameter" | "parameter" | "class_parameter" | "enhanced_for_statement" => {
                let mut w = n.walk();
                let ty = n.child_by_field_name("type").or_else(|| {
                    n.named_children(&mut w)
                        .find(|c| matches!(c.kind(), "user_type" | "nullable_type"))
                });
                let mut w = n.walk();
                let name = n
                    .child_by_field_name("name")
                    .or_else(|| n.named_children(&mut w).find(|c| c.kind() == "identifier"));
                give(name, ty.is_some_and(of_type));
            }
            // Kotlin.
            "property_declaration" if family == Family::Kotlin => {
                let mut w = n.walk();
                let Some(declared) = n
                    .named_children(&mut w)
                    .find(|c| c.kind() == "variable_declaration")
                else {
                    return crate::walk::Visit::Descend;
                };
                let mut w = declared.walk();
                let ty = declared
                    .named_children(&mut w)
                    .find(|c| matches!(c.kind(), "user_type" | "nullable_type"));
                let value = n
                    .named_child(n.named_child_count().saturating_sub(1))
                    .filter(|v| v.id() != declared.id());
                give(
                    declared.named_child(0),
                    match ty {
                        Some(t) => of_type(t),
                        None => value.is_some_and(made),
                    },
                );
            }
            // JavaScript.
            "variable_declarator" if family == Family::JavaScript => {
                if let Some(v) = n.child_by_field_name("value") {
                    give(n.child_by_field_name("name"), made(v));
                }
            }
            // Given by whoever calls, or by what is gone through.
            "parameters" | "formal_parameters" | "lambda_parameters" | "as_pattern_target"
                if matches!(family, Family::Python | Family::JavaScript) =>
            {
                for c in crate::walk::descendants(n) {
                    if c.kind() == "identifier" {
                        give(Some(c), false);
                    }
                }
                return crate::walk::Visit::Skip;
            }
            "for_statement" | "for_in_statement" | "for_in_clause"
                if matches!(family, Family::Python | Family::JavaScript) =>
            {
                give(n.child_by_field_name("left"), false);
            }
            "assignment" | "assignment_expression" => {
                let left = n.child_by_field_name("left");
                let typed = left.is_some_and(|l| {
                    matches!(l.kind(), "identifier" | "attribute" | "member_expression")
                });
                // Java's and C#'s have a type, whatever they are given.
                if typed
                    && matches!(family, Family::Python | Family::JavaScript)
                    && let Some(v) = n.child_by_field_name("right")
                {
                    give(left, made(v));
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    &held - &other
}

/// What follows the arguments a text starts with.
fn after_arguments(text: &str) -> &str {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '{' | '[' | '<' => depth += 1,
            ')' | '}' | ']' | '>' => {
                depth = depth.saturating_sub(1);
            }
            _ if depth == 0 && !c.is_whitespace() => return &text[i..],
            _ => {}
        }
    }
    ""
}
