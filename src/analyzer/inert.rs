//! Where in a test body a failing assertion cannot fail the test.
//!
//! An assertion is evidence only when the test fails if it does not hold.
//! Written in code that never runs, or where its failure is caught and
//! dropped, it checks nothing, so the analyzers of every language withhold
//! the credit for it ([`Inert::covers`]) and a test holding no other
//! assertion is CP003. Five shapes are recognised, each read from the
//! syntax alone:
//!
//! - after an unconditional `return` (Ruby `next`), or an unconditional
//!   call that ends the test as skipped or passed, in the same block;
//! - under a condition that never holds as written (`false`, `1 != 1`,
//!   `a != a`, a constant of the file that is `false`, a name of Python's
//!   that nothing makes anything but `False`, `0` or `None`), or in a loop
//!   over an empty literal;
//! - in a `try` whose handler catches assertion failures and drops them:
//!   it does not rethrow, fail, assert or skip, only logs the error
//!   ([`only_writes`], by what a logger is called and does, not by a list of
//!   them), and no failure of the test follows from what it keeps of it
//!   ([`kept`] has the rule); nor is there a loop around it that goes on until the assertion
//!   holds (`contextlib.suppress`, a
//!   dropped `catch_unwind` or `runCatching`, and `.catch(() => {})`
//!   likewise; what a promise's handler does, by whatever name it is given,
//!   [`super::rejected`] reads), unless the runner notes the failure before
//!   anything is thrown: an assertion of the handle that tape, tap, AVA and
//!   QUnit give the test, or a subtest around it, and `expect.soft`;
//! - in a function or closure declared in the test and never named again;
//! - only in code that runs when something threw or returned an error (a
//!   `catch`, `except` or `rescue`, `.catch(e => …)`, Rust's `if let Err(e)`,
//!   Go's `if err != nil`): when nothing throws the test passes without it.
//!   It counts when not throwing fails the test too: `fail()` or a `throw`
//!   after the call, `expect.assertions(n)`, a `done` called nowhere else.
//!   A handler that itself fails (`fail("threw")`) checks that nothing
//!   throws and keeps its credit.
//!
//! Anything undecided keeps its credit: a closure passed somewhere, a condition
//! that can hold, a statement the build may leave out. A failure of which it
//! cannot be told what becomes of it earns no more than `traced`.

use super::decl::{encloses, outermost};
use super::node_text;
use super::per_file::{Last, of_file, placed_words};
use super::rejected::{self, Does};
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::walk::{Visit, preorder, preorder_with};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use tree_sitter::Node;

mod kept;
use kept::Reaches;

pub(super) type Span = (usize, usize);

/// The spans of one test body in which an assertion earns no credit.
pub(crate) struct Inert<'s> {
    source: &'s str,
    /// Where nothing earns credit.
    dead: Vec<Span>,
    /// Handlers whose assertions run only after a failure, outermost only,
    /// in document order.
    handlers: Vec<OnFailure<'s>>,
    /// The words of the test's own parameter list.
    params: HashSet<&'s str>,
    voice: Voice,
    /// JavaScript: the promises whose failures a handler drops, and it.
    dropped: Vec<(Span, Span)>,
    /// The end of each such handler's call, by where its chain starts.
    chains: HashMap<usize, usize>,
    /// The promises whose failures go to a function that is not known.
    unread: Vec<Span>,
    /// Code whose failure is only stored, in what a hook after the test names.
    kept: Vec<Span>,
    /// Code whose failure is caught and goes no further.
    caught: Vec<Span>,
    /// Whether an assertion is in the code that is `kept`.
    pub(super) stores: bool,
}

/// The names through which this test can fail.
#[derive(Default)]
struct Voice {
    family: Option<Family>,
    /// Go: `t`, a subtest's `st`, quicktest's `c`, a suite's `s`.
    handles: Vec<String>,
    /// Mocha's `done`, under whatever name, which given an argument fails.
    done: Option<String>,
    /// Where the test's own function starts.
    start: usize,
}

/// How a statement fails the test where it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
    /// Through the test framework: wherever it is, it means this test.
    Test,
    /// By throwing, which only the code around it sees.
    Throws,
}

/// Code that runs only when something threw or returned an error.
struct OnFailure<'s> {
    span: Span,
    /// The code that may throw, when it is not simply what comes before.
    code: Option<Span>,
    /// The name of the error, when it has one.
    error: Option<&'s str>,
    /// How many conditionals and loops enclose it.
    depth: u16,
    /// The function it is in, by its start.
    func: usize,
    looped: bool,
    /// What the handler receives, when it is content with any error at all,
    /// a failure of the test itself included; see [`Reader::settles_for_any`].
    takes: Option<Takes<'s>>,
}

/// The errors a handler receives, by the types it names (`None`: all), and
/// those of the handlers before it, which receive theirs first.
#[derive(Clone)]
struct Takes<'s> {
    types: Option<&'s str>,
    before: Vec<Option<&'s str>>,
}

/// A statement that always fails the test.
struct Failing<'s> {
    at: usize,
    /// How many conditionals and loops enclose it.
    depth: u16,
    /// For a `throw`, the function it is in.
    func: Option<usize>,
    /// The innermost conditional, loop or handler around it.
    within: Span,
    /// The innermost function or closure around it, by its start.
    own: usize,
    text: &'s str,
}

pub(super) fn span(n: Node<'_>) -> Span {
    (n.start_byte(), n.end_byte())
}

/// The end of a callee's text: enough to read its last names, whatever the
/// length of the chain before them.
pub(super) fn tail<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    let end = n.end_byte().min(source.len());
    let mut start = n.start_byte().max(end.saturating_sub(64)).min(end);
    while !source.is_char_boundary(start) {
        start += 1;
    }
    source.get(start..end).unwrap_or("").trim()
}

/// What is longer than this is not compared with anything.
const SHORT: usize = 200;

/// The text of a short node, `None` for a long one: what is too long to be
/// read is not the same as what is not there. A caller that looks for a
/// certain text may take the one for the other ([`is`]); one that asks
/// whether there is anything has to say what a long one means.
pub(crate) fn short<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    (n.end_byte() - n.start_byte() <= SHORT).then(|| node_text(n, source).trim())
}

/// [`short`] for a name that is looked up or compared: `""`, which none has,
/// for a long one.
pub(super) fn brief<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    short(n, source).unwrap_or("")
}

/// The beginning of a node's text, whatever its length.
pub(super) fn head<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    let mut end = n.end_byte().min(n.start_byte() + SHORT).min(source.len());
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    source.get(n.start_byte()..end).unwrap_or("").trim()
}

/// Whether a node is written exactly so.
pub(super) fn is(n: Node<'_>, source: &str, written: &str) -> bool {
    short(n, source) == Some(written)
}

/// The text of a node without what its long strings say, `None` when it is
/// long even so. How much a reason explains (`assumeTrue(false, "…")`,
/// `t.Skip("…")`) changes nothing of what a call does.
pub(super) fn said<'s>(n: Node<'_>, source: &'s str) -> Option<Cow<'s, str>> {
    if let Some(all) = short(n, source) {
        return Some(Cow::Borrowed(all));
    }
    let mut out = String::new();
    let mut from = n.start_byte();
    let mut long = false;
    // Ends after `SHORT` bytes outside of strings, whatever is under `n`, and
    // after as many nodes: those of a long chain all begin where it does.
    let mut nodes = 0;
    crate::walk::preorder(n, |c, _| {
        let (start, end) = span(c);
        nodes += 1;
        if nodes > SHORT || out.len() + start.saturating_sub(from) > SHORT {
            long = true;
            return Visit::Stop;
        }
        if c.kind().contains("string") && end - start > 40 && c.is_named() {
            out.push_str(source.get(from..start).unwrap_or(""));
            out.push_str("\"…\"");
            from = end;
            return Visit::Skip;
        }
        Visit::Descend
    });
    let rest = source.get(from..n.end_byte()).unwrap_or("");
    if long || out.len() + rest.len() > SHORT {
        return None;
    }
    out.push_str(rest.trim_end());
    Some(Cow::Owned(out))
}

pub(crate) fn named<'t>(n: Node<'t>) -> Vec<Node<'t>> {
    let mut w = n.walk();
    n.named_children(&mut w)
        .filter(|c| !c.kind().contains("comment"))
        .collect()
}

/// The node a call names, for every grammar's spelling of a call.
pub(super) fn callee<'t>(n: Node<'t>) -> Option<Node<'t>> {
    match n.kind() {
        "call_expression"
        | "invocation_expression"
        | "call"
        | "method_invocation"
        | "macro_invocation" => n
            .child_by_field_name("function")
            .or_else(|| n.child_by_field_name("macro"))
            .or_else(|| n.child_by_field_name("method"))
            .or_else(|| n.child_by_field_name("name"))
            .or_else(|| n.named_child(0)),
        _ => None,
    }
}

/// What a condition always says, whatever the code under test does: `false`,
/// `1 != 1`, `a != a`, `strict && got != want` with `const strict = false`.
/// `None` for one that can say either.
fn literal_condition(
    n: Node<'_>,
    source: &str,
    family: Family,
    constants: &BTreeMap<String, bool>,
) -> Option<bool> {
    let text = short(n, source).filter(|t| !t.is_empty())?;
    let mut said = String::new();
    // `X is None` and `f(X)` ask for more than whether it holds.
    let python = family == Family::Python;
    let more = python
        && (text.contains(['=', '<', '>', '(', '[', ','])
            || words(text).any(|w| matches!(w, "is" | "in")));
    if !more && !constants.is_empty() && words(text).any(|w| constants.contains_key(w)) {
        // The names are put in as what they hold; a member of the same name
        // (`cfg.strict`) is something else, and so is one in a string.
        if text.contains(['"', '\'', '`']) {
            return None;
        }
        let mut rest = text;
        while let Some(w) = words(rest).next() {
            let at = rest.find(w).unwrap_or(0);
            let member = rest[..at].ends_with(['.', ':']);
            said.push_str(&rest[..at]);
            match constants.get(w).filter(|_| !member) {
                Some(true) => said.push_str(if python { "True" } else { "true" }),
                Some(false) => said.push_str(if python { "False" } else { "false" }),
                None => said.push_str(w),
            }
            rest = &rest[at + w.len()..];
        }
        said.push_str(rest);
    }
    let text = if said.is_empty() { text } else { &said };
    let holds = crate::dataflow::assertion::truth(family, text)
        .or_else(|| crate::dataflow::assertion::numbers_in_order(text.trim_matches(['(', ')'])))?;
    match compared_with_itself(text) {
        Some(name) if !is_no_float(name, n, source) => None,
        _ => Some(holds),
    }
}

/// What `text` compares with itself. `if got != got { t.Fatal("NaN") }`: of a
/// float it can be true, and what `<-c != <-c` reads need not be the same
/// twice. What a literal is, is known.
fn compared_with_itself(text: &str) -> Option<&str> {
    text.match_indices("!=").find_map(|(at, op)| {
        let ends = |c: char| matches!(c, '&' | '|' | ';' | '{' | '}');
        let trim = |t: &'_ str| -> usize { t.len() - t.trim_start_matches(['(', ' ', '!']).len() };
        let left = text[..at].rsplit(ends).next().unwrap_or("");
        let left = left[trim(left)..].trim_end();
        let right = text[at + op.len()..].trim_start_matches('=').trim_start();
        let right = right.split(ends).next().unwrap_or("");
        let right = right.trim_end_matches([')', ' ']);
        let same = left == right || left.trim_end_matches(')') == right;
        let first = right.chars().next()?;
        let literal = first.is_ascii_digit()
            || matches!(first, '"' | '\'' | '`' | '-')
            || matches!(right, "true" | "false" | "nil" | "null" | "undefined");
        (same && !literal).then_some(right)
    })
}

/// Whether the variable `name` is shown to hold something other than a
/// float, by its declaration in the function around `n`. Asked of the few
/// conditions that compare one with itself.
fn is_no_float(name: &str, n: Node<'_>, source: &str) -> bool {
    const LONGEST: usize = 20_000;
    const OTHERS: &[&str] = &[
        "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64",
        "byte", "rune", "string", "bool", "error", "long", "short", "char", "boolean", "String",
        "Int", "Long", "Boolean", "Short", "Byte", "Char", "i8", "i16", "i32", "i64", "i128",
        "isize", "u8", "u16", "u32", "u64", "u128", "usize", "str",
    ];
    if matches!(name, "err" | "error") {
        return true;
    }
    let mut func = n;
    while !is_function(func.kind()) {
        match func.parent() {
            Some(p) => func = p,
            None => return false,
        }
    }
    if func.end_byte() - func.start_byte() > LONGEST {
        return false;
    }
    let (mut others, mut all) = (0, 0);
    preorder(func, |d, _| {
        let is_it = |d: Node<'_>| node_text(d, source).trim() == name;
        let binds = ["name", "left", "pattern"]
            .iter()
            .filter_map(|f| d.child_by_field_name(f))
            .any(is_it);
        let other = d.kind().starts_with("binary")
            || d.kind().starts_with("comparison")
            || is_function(d.kind());
        if binds && !other {
            all += 1;
            // Java and C# have the type on the declaration around it.
            let of = d
                .child_by_field_name("type")
                .or_else(|| d.parent().and_then(|p| p.child_by_field_name("type")))
                .and_then(|t| Some(short(t, source)?.trim_start_matches([':', ' '])));
            others += usize::from(of.is_some_and(|t| OTHERS.contains(&t)));
        }
        Visit::Descend
    });
    all > 0 && all == others
}

/// How many `//` lines before a value are looked past, before they are taken
/// to follow a `=`.
const MOST_NOTES: usize = 8;

/// The file's constants that hold `true` or `false`, by name: those whose
/// name nothing else in the file is given, or written where another is meant.
pub(crate) fn constants(root: Node<'_>, source: &str) -> BTreeMap<String, bool> {
    if root.kind() == "module" {
        return python_constants(root, source);
    }
    // Most files have none: `= true`, perhaps
    // behind comments, of which one that ends its line may end in any word.
    let given = |value: &str| {
        source.match_indices(value).any(|(at, _)| {
            let mut head = &source[..at];
            for _ in 0..MOST_NOTES {
                let code = head.trim_end();
                if code.ends_with(['=', '/']) {
                    return true;
                }
                let line = match head[code.len()..].contains('\n') {
                    true => code.rsplit('\n').next().unwrap_or(code),
                    false => return false,
                };
                let Some(note) = line.find("//") else {
                    return false;
                };
                head = &code[..code.len() - line.len() + note];
            }
            true
        })
    };
    let words_for_one = ["const", "final", "let ", "boolean ", "val "];
    if !words_for_one.iter().any(|w| source.contains(w)) || !(given("true") || given("false")) {
        return BTreeMap::new();
    }
    let mut found: BTreeMap<&str, Option<bool>> = BTreeMap::new();
    // The blocks each is declared in: outside them the name is another's.
    let mut scopes: BTreeMap<&str, Vec<Span>> = BTreeMap::new();
    crate::walk::preorder_with(root, (span(root), false), |n, &(block, local)| {
        if let Some((name, value)) = super::idle::binding(n, source) {
            scopes.entry(name).or_default().push(block);
            let holds = match short(value, source) {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            };
            let declared = || {
                // The line may be the whole file: its end says enough.
                let mut from = n.start_byte().saturating_sub(100);
                while !source.is_char_boundary(from) {
                    from += 1;
                }
                let line = source.get(from..n.start_byte()).unwrap_or("");
                let line = line.rsplit(['\n', ';', '{']).next().unwrap_or("");
                let head = source.get(n.start_byte()..value.start_byte()).unwrap_or("");
                words(line)
                    .chain(words(head))
                    .any(|w| matches!(w, "const" | "final" | "val"))
            };
            let constant = matches!(n.kind(), "const_spec" | "const_item");
            let holds = holds.filter(|_| constant || local || declared());
            let same = |h: &mut Option<bool>| *h = h.filter(|h| Some(*h) == holds);
            found.entry(name).and_modify(same).or_insert(holds);
        }
        let opens = is_block(n.kind()) || n.kind().ends_with("_body");
        // JavaScript's `let` and a local of Java's, which nothing gives
        // another value: that is asked below.
        let local = matches!(
            n.kind(),
            "lexical_declaration" | "local_variable_declaration"
        );
        Some((if opens { span(n) } else { block }, local))
    });
    found.retain(|_, holds| holds.is_some());
    if found.is_empty() {
        return BTreeMap::new();
    }
    // A parameter, or one of several names bound at once, may share it.
    let mut binds = (0, 0);
    preorder(root, |n, _| {
        let kind = n.kind();
        let part = |of: &str| n.child_by_field_name(of);
        if n.child_count() == 0 {
            let at = n.start_byte();
            let text = node_text(n, source);
            if let Some(h) = found.get_mut(text)
                && ((at >= binds.0 && at < binds.1)
                    || scopes.get(text).is_some_and(|all| {
                        let i = all.partition_point(|s| s.0 <= at);
                        !all[..i].iter().rev().take(8).any(|s| at < s.1)
                    }))
            {
                *h = None;
            }
        } else if let Some(l) = match kind {
            // `for (const strict of [true, false])`, `strict => …`.
            "for_in_statement" | "foreach_statement" => part("left"),
            "enhanced_for_statement" => part("name"),
            "arrow_function" | "catch_clause" => part("parameter"),
            "lambda_expression" => part("parameters"),
            "for_statement" => n
                .named_child(0)
                .filter(|c| c.kind() == "variable_declaration"),
            _ if kind.starts_with("import") => Some(n),
            _ => None,
        } {
            binds = (l.start_byte(), l.end_byte().max(binds.1));
        } else if kind.contains("parameter") || kind.contains("pattern") {
            binds = (n.start_byte(), n.end_byte().max(binds.1));
        } else if ([
            "assignment",
            "augmented",
            "update",
            "short_var",
            "range_clause",
        ]
        .iter()
        .any(|k| kind.starts_with(k)))
            && let Some(l) = part("left").or(part("argument"))
        {
            binds = (l.start_byte(), l.end_byte().max(binds.1));
        }
        Visit::Descend
    });
    found
        .into_iter()
        .filter_map(|(name, holds)| Some((name.to_string(), holds?)))
        .collect()
}

/// The same in Python: a name that is given `False`, `None`, `0`, `True` or
/// `1` by a statement of the module or of a function itself, under no
/// condition, and that nothing gives anything else: no other statement, no
/// `global`, no parameter, and no text that has the name (`monkeypatch`). None
/// in a file that takes all names of another, or has `exec`.
fn python_constants(root: Node<'_>, source: &str) -> BTreeMap<String, bool> {
    let mut found: BTreeMap<&str, Option<bool>> = BTreeMap::new();
    let mut others: HashSet<&str> = HashSet::new();
    // Up to where names are given something.
    let mut binds = (0, 0);
    let mut open = false;
    preorder_with(root, false, |n, &may| {
        let field = |of: &str| n.child_by_field_name(of);
        let kind = n.kind();
        if n.child_count() == 0 {
            let bound = n.start_byte() >= binds.0 && n.start_byte() < binds.1;
            if bound && kind == "identifier" {
                others.insert(node_text(n, source));
            }
            return None;
        }
        let gives = match kind {
            "assignment" if field("right").is_none() => None,
            "assignment" => {
                let name = field("left").filter(|l| l.kind() == "identifier");
                let holds = match field("right").and_then(|v| short(v, source)) {
                    Some("False" | "None" | "0") => Some(false),
                    Some("True" | "1") => Some(true),
                    _ => None,
                };
                match name.filter(|_| holds.is_some() && !may) {
                    Some(name) => {
                        let same = |h: &mut Option<bool>| *h = h.filter(|h| Some(*h) == holds);
                        let name = node_text(name, source);
                        found.entry(name).and_modify(same).or_insert(holds);
                        None
                    }
                    None => field("left"),
                }
            }
            "augmented_assignment" | "for_statement" | "for_in_clause" => field("left"),
            "named_expression" | "function_definition" | "class_definition" => field("name"),
            "as_pattern" => field("alias"),
            "keyword_argument" => field("name").filter(|k| {
                // `patch.multiple(prices, STRICT=True)`
                node_text(*k, source).chars().all(|c| !c.is_lowercase())
            }),
            "parameters"
            | "lambda_parameters"
            | "global_statement"
            | "nonlocal_statement"
            | "delete_statement"
            | "import_statement"
            | "import_from_statement"
            | "case_pattern" => Some(n),
            "wildcard_import" => {
                open = true;
                None
            }
            "call" => {
                open |= field("function").is_some_and(|f| is(f, source, "exec"));
                None
            }
            "string" => {
                let text = short(n, source).unwrap_or("");
                others.extend(words(text).filter(|_| !text.contains(char::is_whitespace)));
                None
            }
            _ => None,
        };
        if let Some(g) = gives {
            binds = (g.start_byte(), g.end_byte().max(binds.1));
        }
        // A class has names of its own.
        let decides = words(
            "class_definition if_statement for_statement while_statement try_statement with_statement match_statement",
        );
        Some(kind != "function_definition" && (may || decides.into_iter().any(|k| k == kind)))
    });
    let all = found.into_iter().filter(|_| !open);
    let all = all.filter(|(name, _)| !others.contains(name));
    all.filter_map(|(name, holds)| Some((name.to_string(), holds?)))
        .collect()
}

/// Whether a counting loop never starts: `for i := 0; i < 0; i++`.
fn never_starts(n: Node<'_>, source: &str) -> bool {
    let part =
        |of: Node<'_>, name: &str| of.child_by_field_name(name).and_then(|p| short(p, source));
    let head = named(n)
        .into_iter()
        .find(|c| c.kind() == "for_clause")
        .unwrap_or(n);
    let Some(start) = part(head, "initializer").or_else(|| part(head, "init")) else {
        return false;
    };
    let Some(condition) = part(head, "condition") else {
        return false;
    };
    let number = |t: &str| t.trim().trim_end_matches(';').trim().parse::<i64>().ok();
    let Some((name, from)) = start.split_once('=') else {
        return false;
    };
    let (Some(name), Some(from)) = (words(name).last(), number(from)) else {
        return false;
    };
    let condition = condition.trim_end_matches(';');
    ["<=", ">=", "<", ">"]
        .iter()
        .find_map(|op| condition.split_once(op).map(|(l, r)| (l.trim(), *op, r)))
        .is_some_and(|(l, op, to)| {
            l == name
                && number(to).is_some_and(|to| match op {
                    "<=" => from > to,
                    ">=" => from < to,
                    "<" => from >= to,
                    _ => from <= to,
                })
        })
}

const IFS: &[&str] = &[
    "if_statement",
    "if_expression",
    "if",
    "if_modifier",
    "elif_clause",
    "elsif",
];

/// The parts of a conditional: what runs when it holds, and what runs when
/// it does not.
fn branches<'t>(n: Node<'t>) -> (Option<Node<'t>>, Vec<Node<'t>>) {
    let mut w = n.walk();
    let alternatives: Vec<Node<'t>> = n.children_by_field_name("alternative", &mut w).collect();
    let consequence = n.child_by_field_name("consequence").or_else(|| {
        // Ruby's modifier form.
        (n.kind() == "if_modifier")
            .then(|| n.child_by_field_name("body"))
            .flatten()
    });
    if consequence.is_some() {
        return (consequence, alternatives);
    }
    // Kotlin names only the condition: what follows is the consequence,
    // then, after `else`, the alternative.
    let Some(cond) = n.child_by_field_name("condition") else {
        return (None, alternatives);
    };
    let (mut then, mut other, mut past_else) = (None, Vec::new(), false);
    let mut w = n.walk();
    for c in n.children(&mut w) {
        if c.start_byte() < cond.end_byte() || c.kind().contains("comment") {
            continue;
        }
        if c.kind() == "else" {
            past_else = true;
        } else if c.is_named() && past_else {
            other.push(c);
        } else if c.is_named() && then.is_none() {
            then = Some(c);
        }
    }
    (then, other)
}

pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty())
}

/// A call's arguments, without spaces and in lower case; `…` for a long one.
fn arguments(call: Node<'_>, source: &str) -> Vec<String> {
    let list = call.child_by_field_name("arguments").or_else(|| {
        named(call).into_iter().find(|c| {
            matches!(
                c.kind(),
                "argument_list" | "arguments" | "value_arguments" | "call_suffix"
            )
        })
    });
    list.map(named)
        .unwrap_or_default()
        .into_iter()
        .map(|a| {
            short(a, source)
                .unwrap_or("…")
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .collect()
}

impl Voice {
    fn of(body: Node<'_>, source: &str, family: Family) -> Self {
        let mut voice = Self {
            family: Some(family),
            start: body.start_byte(),
            ..Self::default()
        };
        if family == Family::Go
            && let Some(func) = body.parent()
        {
            voice.handles = super::go::failing_handles(func, source);
        }
        if family == Family::JavaScript {
            voice.done = body
                .child_by_field_name("parameter")
                .or_else(|| {
                    let first = body.child_by_field_name("parameters")?.named_child(0)?;
                    first.child_by_field_name("pattern").or(Some(first))
                })
                .filter(|p| p.child_count() == 0)
                .map(|p| node_text(p, source).to_string());
        }
        voice
    }

    /// Whether a callee named `text` is the framework's own way to fail:
    /// `fail`, `Assert.fail`, `t.Fatal`; not `client.fail_job`.
    fn names_failure(&self, text: &str) -> bool {
        let text = text.trim();
        let (receiver, last) = text.rsplit_once(['.', ':']).unwrap_or(("", text));
        let receiver = receiver.trim_end_matches([':', '?', '!', '.']).trim();
        let last = last.trim_end_matches('!').to_ascii_lowercase();
        if self.family == Some(Family::Go)
            && matches!(
                last.as_str(),
                "error" | "errorf" | "fatal" | "fatalf" | "fail" | "failnow"
            )
        {
            return receiver.ends_with(".T()")
                || receiver.ends_with("Require()")
                || receiver.ends_with("Assert()")
                // `h.t.Errorf`, with the handle kept in a field.
                || receiver.ends_with(".t")
                || matches!(receiver, "assert" | "require" | "T()")
                || self.handles.iter().any(|h| h == receiver);
        }
        let own = receiver.is_empty() || {
            let r = receiver
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(receiver)
                .trim_end_matches("()")
                .to_ascii_lowercase();
            r.contains("assert")
                || self
                    .done
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case(receiver))
                || matches!(
                    r.as_str(),
                    "self"
                        | "this"
                        | "t"
                        | "test"
                        | "tc"
                        | "testcase"
                        | "expect"
                        | "should"
                        | "chai"
                        | "jest"
                        | "pytest"
                        | "require"
                        | "done"
                        | "check"
                        | "expectations"
                        | "mt"
                )
        };
        own && (matches!(
            last.as_str(),
            "fail"
                | "failnow"
                | "failwith"
                | "failtest"
                | "fail_test"
                | "fail_now"
                | "fail_with"
                | "flunk"
                | "iferror"
                | "shouldhavethrown"
        ) || last.starts_with("failbecause")
            || (last == "unreachable" && !receiver.is_empty()))
    }

    /// A statement or call that always fails the test where it runs:
    /// `fail()`, `throw …`, `assert False`, `expect(true).toBe(false)`; or,
    /// given the name of an error that was caught, a claim that there is
    /// none.
    ///
    /// `bare` when `n` is an expression that stands as a statement.
    fn fails(&self, n: Node<'_>, bare: bool, error: Option<&str>, source: &str) -> Option<Fails> {
        match n.kind() {
            "throw_statement" | "throw_expression" | "raise_statement" => {
                return Some(Fails::Throws);
            }
            "jump_expression" => {
                return node_text(n, source)
                    .trim_start()
                    .starts_with("throw")
                    .then_some(Fails::Throws);
            }
            // A Rust test that returns an error fails.
            "return_expression" => {
                return (self.family == Some(Family::Rust)
                    && node_text(n, source)
                        .strip_prefix("return")
                        .is_some_and(|r| r.trim_start().starts_with("Err(")))
                .then_some(Fails::Throws);
            }
            "identifier" => {
                return match node_text(n, source) {
                    "raise" => Some(Fails::Throws),
                    "flunk" => Some(Fails::Test),
                    _ => None,
                };
            }
            _ => {}
        }
        let mut args = Vec::new();
        let mut last = String::new();
        if let Some(f) = callee(n) {
            let text = tail(f, source);
            if self.names_failure(text) {
                return Some(Fails::Test);
            }
            args = arguments(n, source);
            if self.done.as_deref() == Some(text)
                && args.first().is_some_and(|a| !rejected::is_falsy(a))
            {
                return Some(Fails::Test);
            }
            last = text
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(text)
                .trim_end_matches('!')
                .to_ascii_lowercase();
            let plain = !text.contains(['.', ':']) || text.starts_with("std::");
            if (plain
                && matches!(
                    last.as_str(),
                    "panic" | "unreachable" | "todo" | "unimplemented" | "raise" | "error"
                )
                && match last.as_str() {
                    "error" => self.family == Some(Family::Kotlin),
                    "raise" => self.family == Some(Family::Ruby),
                    "panic" => matches!(self.family, Some(Family::Rust | Family::Go)),
                    "todo" => matches!(self.family, Some(Family::Rust | Family::Kotlin)),
                    _ => self.family == Some(Family::Rust),
                })
                || text == "Promise.reject"
            {
                return Some(Fails::Throws);
            }
        } else if !(matches!(n.kind(), "assert_statement" | "assert_macro")
            // chai's `expect(true).to.be.false`.
            || (n.kind() == "member_expression" && bare))
        {
            return None;
        }
        self.claims_the_impossible(n, &last, &args, error, source)
            .then_some(Fails::Test)
    }

    fn claims_the_impossible(
        &self,
        n: Node<'_>,
        last: &str,
        args: &[String],
        error: Option<&str>,
        source: &str,
    ) -> bool {
        let text = said(n, source);
        let text = text.as_deref().unwrap_or("");
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        // `assertTrue("message", false)`, `Assert.That(false, "message")`.
        let given = |literal: &str| args.iter().take(3).any(|a| a == literal);
        match last {
            "asserttrue" | "istrue" | "true" | "assert_true" | "that" | "ok" | "assert"
            | "assert_truthy"
                if given("false") =>
            {
                return true;
            }
            "assertfalse" | "isfalse" | "false" | "assert_false" | "refute" | "notok"
            | "isnotok"
                if given("true") =>
            {
                return true;
            }
            _ => {}
        }
        const FALSE: &[&str] = &[
            "assertfalse",
            "assert0",
            "assertnone",
            "assert(false",
            "assert!(false",
            "assert_truefalse",
            "expect(false).tobe(true",
            "expect(false).tobetrue",
            "expect(false).tobetruthy",
            "expect(false).tobe_truthy",
            "expect(true).tobe_fals",
            "expect(false).toequal(true",
            "expect(false).to.be.true",
            "expect(false).to.equal(true",
            "expect(false).toeq(true",
            "expect(false).toeqtrue",
            "expect(true).tobe(false",
            "expect(true).tobefals",
            "expect(true).toequal(false",
            "expect(true).to.be.false",
            "expect(true).to.equal(false",
            "expect(true).toeq(false",
            "expect(true).toeqfalse",
            "false.should().betrue(",
            "true.should().befalse(",
        ];
        // `assertFalse(x)` is a check of `x`; `assert False` is not a call.
        if FALSE.iter().any(|f| compact.starts_with(f))
            && !(callee(n).is_some() && compact.starts_with("assertfalse("))
        {
            return true;
        }
        let Some(error) = error else { return false };
        // Python's `assert not e`.
        if text
            .strip_prefix("assert")
            .and_then(|r| r.trim_start().strip_prefix("not "))
            .is_some_and(|r| words(r).next() == Some(error))
        {
            return true;
        }
        words(text).any(|w| w == error)
            && [
                "tobenull(",
                "tobe(null)",
                "tobe(undefined)",
                "tobeundefined(",
                "tobefalsy(",
                "toequal(null)",
                "toequal(undefined)",
                "tostrictequal(null)",
                "tostrictequal(undefined)",
                "nottobedefined(",
                "not.tobedefined(",
                "not.toexist",
                "notto.exist",
                "to.not.exist",
                "should.not.exist(",
                "to.be.null",
                "to.be.undefined",
                "to.equal(null)",
                "to.equal(undefined)",
                "be_nil",
                "tobenil",
                "toeq(nil)",
                "toeqnil",
                "isnone",
                "is.null",
                "assertnull(",
                "assertequals(null,",
                "assertisnone(",
                "assert.null(",
                "assert.nil(",
                "require.nil(",
                "assert.isnull(",
                "assert_nil",
                "shouldbenull",
                "isnull(",
                ".benull(",
                "noerror",
                "noerr(",
            ]
            .iter()
            .any(|w| compact.contains(w))
            // `check(t, err)`: helpers of these names fail for any error.
            || (matches!(
                last,
                "check" | "checkerr" | "checkerror" | "must" | "ok" | "fatalif" | "fataliferr"
            ) && args.last().is_some_and(|a| a == &error.to_ascii_lowercase()))
    }
}

/// Go's `err != ErrClosed` and `!errors.Is(err, ErrClosed)`: any error but
/// one fails, so the check is that there is no other.
fn tolerates_one_error(cond: Node<'_>, error: &str, source: &str) -> bool {
    let text: String = short(cond, source)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    text.strip_prefix(error)
        .and_then(|r| r.strip_prefix("!="))
        .is_some_and(|r| {
            !r.starts_with(['"', '`'])
                && r.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        })
        || text.starts_with(&format!("!errors.Is({error},"))
}

/// `if err != nil`: the name it finds an error in.
fn go_error_check<'s>(cond: Node<'_>, source: &'s str) -> Option<&'s str> {
    let (l, r) = short(cond, source)?.split_once("!=")?;
    let l = l.trim();
    // `err`, `errs`, `err2`, `readErr`, not `overrides` or `stderr`.
    let last = l.rsplit(['.', '_']).next().unwrap_or(l);
    let error = matches!(last, "e" | "err" | "errs" | "error" | "Err")
        || (last.len() == 4 && last.ends_with("err"))
        || ["Err", "Error", "Errs"].iter().any(|w| last.ends_with(w))
        || last
            .strip_prefix("err")
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit()))
        || l.starts_with("err_");
    (r.trim() == "nil" && error && words(l).count() == 1).then_some(l)
}

/// A node whose children are statements run in order.
pub(super) fn is_block(kind: &str) -> bool {
    matches!(
        kind,
        "block" | "statement_block" | "statement_list" | "body_statement" | "block_body" | "then"
    )
}

/// Declarations a language hoists or does not run in order: written after
/// a `return`, they are still in force.
fn is_declaration(kind: &str) -> bool {
    kind.ends_with("function_declaration")
        || matches!(
            kind,
            "class_declaration" | "function_item" | "local_function_statement"
        )
        || kind.contains("label")
}

/// Whether what is called so only writes out what it is given. The rule: its own
/// name says so (`print`, `writeLine`), or it is a level (`error`, `LogCritical`)
/// of something whose name says that it logs, however that is called:
/// `LOG.error`, `this.logger.fatal`, `Timber.e`, `getLogger(X.class).severe`.
pub(super) fn only_writes(callee: &str) -> bool {
    let callee = callee.trim().trim_end_matches('!');
    let (receiver, method) = callee.rsplit_once(['.', ':']).unwrap_or(("", callee));
    let method = method.trim().to_ascii_lowercase();
    let method = method.replace('_', "");
    if words("log print println printf eprint eprintln printexc printexception printstacktrace puts pp write writeline debug info warn warning trace traceerror tracewarning traceinformation exception echo secho captureexception capturemessage")
        .any(|w| w == method)
    {
        return true;
    }
    let level = method.strip_prefix("log").unwrap_or(&method);
    let level = words("error err e w i d v wtf warning warn information debug trace exception fatal critical crit severe alert emerg emergency notice fine finer finest verbose silly success fail")
        .any(|w| w == level);
    // `_logger?.LogError(…)`: there the receiver is not part of the name.
    if level && callee.contains('.') && method.starts_with("log") {
        return true;
    }
    // The last name of the receiver, without what it is given, and the first.
    let receiver = receiver.split('(').next().unwrap_or("");
    let ends = |c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'));
    let last = receiver.rsplit(ends).find(|w| !w.is_empty()).unwrap_or("");
    let first = receiver.split(ends).next().unwrap_or("");
    if first == "console" || last.eq_ignore_ascii_case("console") {
        return true;
    }
    level && [first, last].iter().any(|r| says_that_it_logs(r))
}

/// A call that only writes its arguments out (`console.log(e)`,
/// `e.printStackTrace()`): an error given to it is still dropped.
pub(super) fn logs(n: Node<'_>, source: &str) -> bool {
    let Some(callee) = kept::called(n, source) else {
        return false;
    };
    // `error!`, `tracing::event!`, `defmt::error!`
    let last = callee.rsplit(':').next().unwrap_or(callee);
    n.kind() == "macro_invocation" && words("error event dbg writeln").any(|w| w == last)
        || only_writes(callee)
}

/// `log`, `LOGGER`, `_logger`, `appLog`, `Timber`; not `dialog` or `catalog`.
fn says_that_it_logs(name: &str) -> bool {
    let name = name.trim_matches(['_', '$']);
    let lower = name.to_ascii_lowercase();
    lower == "log"
        || ["logger", "logging"].iter().any(|w| lower.ends_with(w))
        || ["Log", "_log", "_LOG"].iter().any(|w| name.ends_with(w))
        || words("timber kermit napier trace winston pino signale consola sentry loguru bunyan log4js slog syslog extenttest")
            .any(|w| w == lower)
}

/// What reading one test body needs to know.
struct Reader<'s, 'h> {
    source: &'s str,
    family: Family,
    helpers: &'h FileHelpers,
    /// The test's own context parameter (`it("…", (ctx) => …)`).
    context: Option<String>,
    /// NUnit records a failed assertion even when its exception is caught.
    records_failures: bool,
    /// The body is a helper's: a skip in it skips every test that calls it.
    /// In a test, the skip itself is what the analyzers report.
    in_helper: bool,
    /// tape, tap, AVA and QUnit note a failed `t.equal(…)`, and go on.
    keeps: bool,
}

impl<'s> Reader<'s, '_> {
    /// What a condition in the body always says.
    fn holds(&self, condition: Node<'_>) -> Option<bool> {
        literal_condition(condition, self.source, self.family, &self.helpers.constants)
    }

    /// A statement after which nothing in its block runs, and which does
    /// not itself fail the test.
    fn ends_block(&self, stmt: Node<'_>) -> bool {
        let mut n = stmt;
        // `if (true) { { return; } }`: down through what always runs.
        for _ in 0..16 {
            match n.kind() {
                "return_statement" | "return_expression" => return true,
                "return" | "next" if n.is_named() => return true,
                "expression_statement" => match n.named_child(0) {
                    Some(c) => n = c,
                    None => return false,
                },
                k if IFS.contains(&k) => {
                    let holds = n
                        .child_by_field_name("condition")
                        .and_then(|c| self.holds(c));
                    match (holds, branches(n).0) {
                        (Some(true), Some(then)) => n = then,
                        _ => return false,
                    }
                }
                k if is_block(k) => match named(n).first() {
                    Some(c) => n = *c,
                    None => return false,
                },
                _ => return self.ends_test(n) || (self.in_helper && self.skips(n)),
            }
        }
        false
    }

    /// An unconditional skip: `t.Skip("…")`, `pytest.skip("…")`, Ruby's
    /// `skip`, `raise SkipTest`.
    fn skips(&self, n: Node<'_>) -> bool {
        let Some(text) = said(n, self.source) else {
            return false;
        };
        // `s.T().Skip("…")`
        let text = &*text;
        let text = match text.split_once(".T().") {
            Some((suite, _)) if self.family == Family::Go && !suite.contains('(') => {
                text[suite.len() + 1..].trim_start_matches("T()")
            }
            _ => text,
        };
        let name = text.split(['(', ' ', '\n']).next().unwrap_or(text);
        let rest = text[name.len()..].trim_start();
        // `skip = True` is a variable.
        let called = rest.starts_with('(');
        match self.family {
            Family::Go => {
                called
                    && name
                        .rsplit_once('.')
                        .is_some_and(|(_, m)| matches!(m, "Skip" | "Skipf" | "SkipNow"))
            }
            Family::Python => {
                (called && matches!(name, "pytest.skip" | "self.skipTest" | "skip"))
                    || (name == "raise" && text.contains("SkipTest"))
            }
            Family::Ruby => name == "skip" && !rest.starts_with('='),
            _ => false,
        }
    }

    /// A call that ends the test there, reported as skipped or as passed:
    /// `ctx.skip()`, `Assert.Ignore("…")`, `assumeTrue(false)`.
    fn ends_test(&self, call: Node<'_>) -> bool {
        let text = said(call, self.source);
        let Some((name, args)) = text.as_deref().and_then(|t| t.split_once('(')) else {
            return false;
        };
        let (name, args) = (name.trim(), args.trim_start());
        match self.family {
            Family::JavaScript => {
                let unconditional = args.starts_with([')', '"', '\'', '`'])
                    || args
                        .strip_prefix("true")
                        .is_some_and(|r| r.trim_start().starts_with([')', ',']));
                unconditional
                    && name
                        .strip_suffix(".skip")
                        // Playwright.
                        .or_else(|| name.strip_suffix(".fixme"))
                        .is_some_and(|recv| {
                            matches!(recv, "this" | "test" | "it")
                                || self.context.as_deref() == Some(recv)
                        })
            }
            Family::CSharp => matches!(
                name,
                "Assert.Ignore" | "Assert.Inconclusive" | "Assert.Pass" | "Assert.Skip"
            ),
            Family::Java | Family::Kotlin => {
                let last = name.rsplit('.').next().unwrap_or(name);
                let literal = |l: &str| {
                    args.strip_prefix(l)
                        .is_some_and(|r| r.trim_start().starts_with([')', ',']))
                };
                (last == "assumeTrue" && literal("false"))
                    || (last == "assumeFalse" && literal("true"))
                    || name == "Assumptions.abort"
            }
            _ => false,
        }
    }

    /// True for a node that, run in a handler, makes the failure count: a
    /// rethrow, a failure or an assertion, a skip the runner reports, or the
    /// error handed to a callback.
    fn reports_failure(&self, n: Node<'_>) -> bool {
        match n.kind() {
            "throw_statement" | "throw_expression" | "raise_statement" | "assert_statement"
            // Ruby: the test cannot end before the assertion holds.
            | "retry" => {
                return true;
            }
            // Ruby's bare `raise`, `skip` and `flunk`.
            "identifier" if self.family == Family::Ruby => {
                return matches!(node_text(n, self.source), "raise" | "skip" | "flunk");
            }
            _ => {}
        }
        // Nor does `failures.append(e)`.
        let says_so = !logs(n, self.source) && stored(n, self.source).is_none();
        let Some(f) = callee(n).filter(|_| says_so) else {
            return false;
        };
        let text = tail(f, self.source);
        let last = text
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(text)
            .trim_end_matches('!')
            .to_ascii_lowercase();
        let lower = text.to_ascii_lowercase();
        ["assert", "fail", "expect", "reject"]
            .iter()
            .any(|w| lower.contains(w))
            || [
                "raise",
                "throw",
                "rethrow",
                "done",
                "next",
                "cb",
                "callback",
                "skip",
                "skiptest",
                "abort",
                "exit",
                "_exit",
                "panic",
                "unreachable",
                "should",
                "verify",
                "flunk",
                "resume_unwind",
                "iferror",
            ]
            .contains(&last.as_str())
            || lower == "t.error"
            || self.helpers.asserts_at(text, n)
    }

    /// The name a handler gives the error it caught.
    fn caught<'t>(&self, handler: Node<'t>) -> Option<Node<'t>> {
        let named_kind = |n: Node<'t>, kind: &str| named(n).into_iter().find(|c| c.kind() == kind);
        let name = match self.family {
            Family::JavaScript => handler.child_by_field_name("parameter").or_else(|| {
                let params = handler.child_by_field_name("parameters")?;
                let first = params.named_child(0)?;
                first.child_by_field_name("pattern").or(Some(first))
            }),
            Family::Python => named_kind(handler, "as_pattern")
                .or_else(|| handler.child_by_field_name("value"))
                .filter(|p| p.kind() == "as_pattern")
                .and_then(|p| p.child_by_field_name("alias"))
                .and_then(|a| a.named_child(0).or(Some(a))),
            Family::Java => named_kind(handler, "catch_formal_parameter")
                .and_then(|p| p.child_by_field_name("name")),
            Family::Kotlin => named(handler)
                .into_iter()
                .find(|c| c.kind().ends_with("identifier")),
            Family::CSharp => {
                named_kind(handler, "catch_declaration").and_then(|d| d.child_by_field_name("name"))
            }
            Family::Ruby => handler
                .child_by_field_name("variable")
                .and_then(|v| v.named_child(0)),
            _ => None,
        };
        name.filter(|n| n.child_count() == 0)
    }

    /// Whether a handler for these exception types receives a failed
    /// assertion. `None` is a handler for anything.
    fn catches_assertions(&self, types: Option<&str>) -> bool {
        let Some(types) = types else {
            // A bare Ruby `rescue` is `StandardError`, which RSpec's and
            // Minitest's failures are not.
            return self.family != Family::Ruby;
        };
        types
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|t| match self.family {
                Family::Python => {
                    matches!(t, "AssertionError" | "Exception" | "BaseException")
                }
                // An `AssertionError` is an `Error`, not an `Exception`.
                Family::Java | Family::Kotlin => {
                    matches!(
                        t,
                        "Throwable"
                            | "Error"
                            | "AssertionError"
                            | "AssertionFailedError"
                            | "ComparisonFailure"
                            | "MultipleFailuresError"
                    )
                }
                Family::CSharp => {
                    matches!(t, "Exception" | "XunitException" | "AssertFailedException")
                }
                Family::Ruby => {
                    matches!(
                        t,
                        "Exception"
                            | "ExpectationNotMetError"
                            | "Assertion"
                            | "AssertionFailedError"
                    )
                }
                _ => true,
            })
    }

    /// Whether the handler `takes` receives `failure`, and not one before it.
    fn receives(&self, takes: &Takes<'_>, failure: &Failing<'_>) -> bool {
        let by = |types: Option<&str>| self.type_receives(types, failure);
        by(takes.types) && !takes.before.iter().any(|t| by(*t))
    }

    fn type_receives(&self, types: Option<&str>, failure: &Failing<'_>) -> bool {
        let any = |of: &[&str]| types.is_none_or(|t| words(t).any(|w| of.contains(&w)));
        let text = failure.text.trim_start();
        if failure.func.is_none() {
            // pytest's own failure is no `Exception`.
            if self.family == Family::Python
                && (text.starts_with("pytest.fail") || text.starts_with("fail("))
            {
                return any(&["BaseException", "Failed"]);
            }
            return self.catches_assertions(types);
        }
        // `throw new X(…)`, `raise X(…)`.
        let thrown = words(text)
            .find(|w| !matches!(*w, "throw" | "raise" | "new"))
            .filter(|w| w.starts_with(char::is_uppercase));
        if thrown.is_some_and(|x| any(&[x])) {
            return true;
        }
        match self.family {
            Family::JavaScript => true,
            Family::Python => any(&["Exception", "BaseException"]),
            Family::Java | Family::Kotlin => {
                any(&["Throwable"])
                    || (!thrown.is_some_and(|x| x.ends_with("Error"))
                        && any(&["Exception", "RuntimeException"]))
            }
            Family::CSharp => any(&["Exception"]),
            Family::Ruby => any(&["StandardError", "RuntimeError", "Exception"]),
            _ => false,
        }
    }

    /// The statements of a handler.
    fn handled<'t>(&self, handler: Node<'t>) -> Vec<Node<'t>> {
        let body = handler.child_by_field_name("body").or_else(|| {
            named(handler)
                .into_iter()
                .find(|c| is_block(c.kind()) || c.kind() == "statements")
        });
        let mut all = match body {
            Some(b) => vec![b],
            // Kotlin: after the error's name and type.
            None => named(handler)
                .into_iter()
                .filter(|c| !c.kind().ends_with("identifier") && !c.kind().ends_with("_type"))
                .collect(),
        };
        while let [one] = all[..]
            && (is_block(one.kind()) || one.kind() == "statements")
        {
            all = named(one);
        }
        all
    }

    /// Whether all a handler does with the error it caught is to log it or to
    /// check what every error is (`assert.ok(e instanceof Error)`,
    /// `assert e`): the test's own failure, caught there, is then enough.
    fn settles_for_any(&self, handler: Node<'_>) -> bool {
        if handler.end_byte() - handler.start_byte() > 2000 {
            return false;
        }
        let mut error = self.caught(handler).map(|e| node_text(e, self.source));
        let voice = Voice {
            family: Some(self.family),
            ..Voice::default()
        };
        let mut statements = self.handled(handler);
        // `const err = e as Error;` is another name for it, and leaving or
        // being done is no check.
        if let (Some(e), Some(first)) = (error, statements.first())
            && let Some((name, value)) = short(*first, self.source).and_then(|f| f.split_once('='))
            && ["const ", "let ", "var "]
                .iter()
                .any(|w| name.starts_with(w))
            && words(value)
                .all(|w| w == e || matches!(w, "as" | "Error" | "any" | "unknown" | "Exception"))
        {
            error = words(name).nth(1);
            statements.remove(0);
        }
        statements.retain(|s| {
            let said = short(*s, self.source).map(|s| s.trim_end_matches(';').trim());
            !matches!(
                said,
                Some("return" | "done()" | "cb()" | "next()" | "resolve()" | "pass")
            )
        });
        // A long one says something of the error.
        let any_error = |s: Node<'_>| {
            said(s, self.source).is_some_and(|text| holds_for_any_error(&text, error))
        };
        !statements.is_empty()
            && statements.iter().all(|s| {
                let inner = (s.kind() == "expression_statement")
                    .then(|| s.named_child(0))
                    .flatten()
                    .unwrap_or(*s);
                logs(inner, self.source)
                    || (voice.fails(inner, true, error, self.source).is_none() && any_error(*s))
            })
            && statements.iter().any(|s| any_error(*s))
    }

    /// The types a handler names, when it names any.
    fn handler_types(&self, handler: Node<'_>) -> Option<&'s str> {
        let node = match self.family {
            Family::Python => handler
                .child_by_field_name("value")
                .or_else(|| named(handler).into_iter().find(|c| c.kind() != "block")),
            Family::Java => named(handler)
                .into_iter()
                .find(|c| c.kind() == "catch_formal_parameter")
                .and_then(|p| named(p).into_iter().find(|c| c.kind() == "catch_type")),
            Family::Kotlin => named(handler)
                .into_iter()
                .find(|c| c.kind().ends_with("_type")),
            Family::CSharp => named(handler)
                .into_iter()
                .find(|c| c.kind() == "catch_declaration")
                .and_then(|d| d.child_by_field_name("type")),
            Family::Ruby => handler.child_by_field_name("exceptions"),
            _ => None,
        };
        // Python: `ERRORS = (AssertionError, KeyError)`, by that name.
        let python = node.filter(|_| self.family == Family::Python);
        if let Some(types) = python.and_then(|n| types_by_name(n, self.source)) {
            return Some(types);
        }
        node.map(|n| node_text(n, self.source).trim())
    }
}

/// Python: what the file gives the name `n`, or the name in `n as e`, where
/// that is a list of types, or one, and nothing else has the name: no
/// function gives it another meaning.
fn types_by_name<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let n = match n.kind() {
        "as_pattern" => n.named_child(0)?,
        _ => n,
    };
    let name = node_text(n, source);
    // `except AssertionError` says it itself.
    if n.kind() != "identifier" || name.ends_with("Error") || name.ends_with("Exception") {
        return None;
    }
    thread_local!(static LAST: Last<HashMap<String, (usize, usize)>> = const { RefCell::new(None) });
    let known = LAST.with(|last| of_file(last, source, read_types));
    known.get(name).map(|&(from, to)| &source[from..to])
}

/// The names that a file gives a list of types, or one, at its top, and where
/// that is.
fn read_types(source: &str) -> HashMap<String, (usize, usize)> {
    let blank = [' ', '\t'];
    let value = |at: usize| {
        let after = source[at..].trim_start_matches(blank);
        // `ERRORS: tuple = …`
        let after = match after.strip_prefix(':') {
            Some(typed) => {
                let line = typed.split('\n').next().unwrap_or("");
                &typed[line.find('=')?..]
            }
            None => after,
        };
        let after = after.strip_prefix('=')?;
        (!after.starts_with('=')).then(|| source.len() - after.len())
    };
    let mut given: HashMap<&str, Option<usize>> = HashMap::new();
    for (at, name) in placed_words(source) {
        if (at == 0 || source[..at].ends_with('\n'))
            && let Some(from) = value(at + name.len())
        {
            let first = !given.contains_key(name);
            given.insert(name, first.then_some(from));
        }
    }
    if given.is_empty() {
        return HashMap::new();
    }
    // What follows one of these on its line is a parameter, or what a loop or
    // an import gives.
    let (mut before, mut gives) = (0, false);
    for (at, name) in placed_words(source) {
        gives &= !source[before..at].contains('\n');
        before = at;
        if matches!(name, "def" | "lambda" | "for" | "from" | "import") {
            gives = true;
            continue;
        }
        let Some(from) = given.get_mut(name).filter(|from| from.is_some()) else {
            continue;
        };
        let sets = value(at + name.len()).is_some();
        let at_top = at == 0 || source[..at].ends_with('\n');
        if (gives || sets && !at_top) && !source[..at].ends_with('.') {
            *from = None;
        }
    }
    let plain = |c: char| {
        c.is_alphanumeric() || c.is_whitespace() || matches!(c, '_' | '.' | ',' | '(' | ')')
    };
    let types = |from: usize| {
        let (mut at, mut open) = (from, 0usize);
        for line in source[from..].split_inclusive('\n').take(200) {
            let (code, comment) = line.split_once('#').unwrap_or((line, ""));
            // A comment is no list, and must not read like one.
            if !code.chars().all(plain) || open > 0 && comment.contains('E') {
                return None;
            }
            open += code.matches('(').count();
            open = open.saturating_sub(code.matches(')').count());
            if open == 0 {
                let (to, text) = (at + code.len(), source[from..at + code.len()].trim());
                let to = to - (code.len() - code.trim_end().len());
                let from = to.checked_sub(text.len())?;
                return (!text.is_empty()).then_some((from, to));
            }
            at += line.len();
        }
        None
    };
    let all: HashMap<String, (usize, usize)> = given
        .into_iter()
        .filter_map(|(name, from)| Some((name.to_string(), types(from?)?)))
        .collect();
    // `ALIAS = ERRORS`
    let of = |at: (usize, usize)| *all.get(&source[at.0..at.1]).unwrap_or(&at);
    all.iter().map(|(n, at)| (n.clone(), of(*at))).collect()
}

/// Whether an assertion says only that there is an error, or that it is of
/// the most general type: it has no word but these.
fn holds_for_any_error(text: &str, error: Option<&str>) -> bool {
    const SAID: &[&str] = &[
        // The assertion.
        "assert",
        "expect",
        "should",
        "self",
        "that",
        "ok",
        "to",
        "be",
        "an",
        "a",
        "is",
        "of",
        "not",
        "asserttrue",
        "istrue",
        "true",
        "tobe",
        "tobetruthy",
        "be_truthy",
        "assertnotnull",
        "assertisnotnone",
        "refute_nil",
        "assert_not_nil",
        "isnotnull",
        "notnull",
        "notbenull",
        "tobedefined",
        "tobeundefined",
        "tobenull",
        "toexist",
        "exist",
        "exists",
        "isok",
        "isdefined",
        "assertthat",
        "beok",
        "not_to",
        "to_not",
        "be_nil",
        "instanceof",
        "isinstance",
        "isinstanceof",
        "tobeinstanceof",
        "assertisinstance",
        "assertinstanceof",
        "isinstanceoftype",
        "isassignablefrom",
        "assert_kind_of",
        "assert_instance_of",
        "be_a",
        "be_an",
        "be_kind_of",
        "is_a",
        "kind_of",
        "instanceoftype",
        "typeof",
        "equal",
        "strictequal",
        "toequal",
        "getmessage",
        "string",
        "tostring",
        "tobegreaterthan",
        "greaterthan",
        "tohaveproperty",
        "property",
        "have",
        "0",
        "class",
        "java",
        "null",
        "nil",
        "none",
        "undefined",
    ];
    // The most general types; `error` itself is a variable like any other.
    const TYPES: &[&str] = &[
        "Error",
        "Exception",
        "Throwable",
        "BaseException",
        "StandardError",
        "AssertionError",
        "AssertionFailedError",
    ];
    // The error, read without a look at what it says.
    const PARTS: &[&str] = &["message", "name", "length", "stack", "type"];
    const READERS: &[&str] = &["str", "repr", "len", "type"];
    // `assert.ok(e, "should have thrown")`: a message, unless it is what the
    // error is compared with. `typeof e === "object"` compares nothing.
    let lower = text.to_ascii_lowercase();
    let quoted = text.split(['"', '\'', '`']).skip(1).step_by(2).any(|q| {
        !matches!(
            q,
            "" | "message" | "name" | "stack" | "string" | "object" | "error" | "Error"
        )
    });
    if quoted
        && [
            "equal", "contain", "match", "include", "==", " in ", "tobe(", "eq", ".be(", "with",
        ]
        .iter()
        .any(|w| lower.contains(w))
        && !lower.contains("instanceof error")
    {
        return false;
    }
    let (mut said, mut quote) = (String::new(), None);
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'' | '`') => quote = Some(c),
            None => said.push(c),
        }
    }
    let lower = said.to_ascii_lowercase();
    // `assert.equal(e, null)` says there is none.
    let none = words(&lower).any(|w| matches!(w, "null" | "nil" | "none" | "undefined"));
    if none && !lower.contains("not") && !lower.contains("!=") {
        return false;
    }
    // `assert(!e)` says so too, and `not isinstance(e, AssertionError)` that
    // it is not the test's own.
    let not = |what: &str| {
        ["!", "not "].iter().any(|n| {
            said.match_indices(&format!("{n}{what}")).any(|(i, m)| {
                let rest = said[i + m.len()..].trim_start();
                rest.is_empty() || rest.starts_with([')', ';', ','])
            })
        })
    };
    if error.is_some_and(not)
        || (said.contains("Assertion") && (lower.contains("not") || said.contains('!')))
    {
        return false;
    }
    let mut any = false;
    let mut from = 0;
    words(&said).all(|w| {
        any = true;
        let at = said[from..].find(w).map_or(from, |i| from + i);
        from = at + w.len();
        Some(w) == error
            || TYPES.contains(&w)
            || SAID.contains(&w.to_ascii_lowercase().as_str())
            || (PARTS.contains(&w) && said[..at].ends_with('.'))
            || (READERS.contains(&w) && said[from..].starts_with('('))
    }) && any
}

/// What a walk of the body found, judged once the whole of it is read.
#[derive(Default)]
struct Found<'t> {
    source: &'t str,
    inert: Vec<Span>,
    /// Starts of the nodes that report a failure, in document order.
    reports: Vec<usize>,
    guarded: Vec<Guarded<'t>>,
    /// Rust: variables that have the result of what may have panicked; where
    /// one is left, by the start of its code, which of `guarded` that is; and
    /// where a text has one in it, not only to log it: `format!("{r:?}")`.
    holding: HashSet<&'t str>,
    left_at: HashMap<usize, usize>,
    inside: HashMap<&'t str, Vec<usize>>,
    /// Uses of a name other than to log it, by the name.
    uses: HashMap<&'t str, Vec<usize>>,
    /// Where a handler names the error it caught, which is no use of it.
    caught: HashSet<usize>,
    /// What a variable is given, and until where it is known by that name.
    made: Vec<Made<'t>>,
    /// Where those are named, to be given it.
    targets: HashSet<usize>,
    /// What gives a variable, a field or a counter another value.
    stores: Vec<Store<'t>>,
    /// Starts of `return`s in a function of the body's own that give their
    /// caller a value.
    results: Vec<usize>,
    /// Starts of all `return`s.
    returns: Vec<usize>,
    parts: kept::Parts<'t>,
    /// Functions and closures declared here: name, and their whole span.
    declared: Vec<(&'t str, Span)>,
    /// Leaves by text, so a name's uses are found.
    leaves: HashMap<&'t str, Vec<usize>>,
    /// Leaves that only discard a value (`_ = check`).
    discards: Vec<usize>,
    /// Statements that always fail the test.
    fails: Vec<Failing<'t>>,
    /// Those of them, by where they start, that a handler content with any
    /// error receives.
    swallowed: HashSet<usize>,
    /// Conditionals: the condition, and the end of what depends on it.
    ifs: Vec<(Span, usize)>,
    /// Handlers, judged with `fails`.
    on_failure: Vec<OnFailure<'t>>,
    /// Go: the branch of an `if` about an error, inside the check that there
    /// is one, and that check.
    go_errors: Vec<(Span, OnFailure<'t>)>,
    /// Go: the functions that recover from a panic and say nothing of it.
    recovers: Vec<usize>,
    /// Go: the calls of `panic`, by the function they are in.
    panics: Vec<(usize, Span)>,
    /// JavaScript: the functions that have a parameter of that name.
    parameters: HashMap<&'t str, Vec<Span>>,
    /// The variables, with the promise that one holds, or the `async`
    /// function.
    held: HashMap<&'t str, Option<Span>>,
    /// What settles a promise that the test returns or awaits, and the
    /// function that is given it: `resolve`.
    settles: HashMap<&'t str, Vec<Span>>,
    /// Where an assertion starts that the runner keeps, whoever takes what it
    /// throws.
    kept: Vec<usize>,
    /// JavaScript: the functions around what is read, the innermost last, by
    /// each name that one is given; and whether that is a handle whose
    /// assertions the runner keeps.
    around: Vec<(Span, &'t str, bool)>,
    /// Where the function starts that `t.test("…", (st) => …)` is given.
    subtest: Option<usize>,
}

/// What a condition reads that only asks where the test runs.
/// The first of them start it.
const WHERE: &str = "os sys platform System process environ get getenv name version_info env";

impl OnFailure<'_> {
    /// True when the test also fails if nothing is thrown, so that the
    /// handler has to run.
    fn required(&self, f: &Found<'_>, voice: &Voice, r: &Reader<'_, '_>) -> bool {
        let source = r.source;
        let inside = |p: usize| p >= self.span.0 && p < self.span.1;
        let fails = || {
            f.fails
                .iter()
                .take(4096)
                .filter(|x| x.func.is_none_or(|x| x == self.func))
        };
        // The handler takes the test's own failure for the one it expects.
        let taken = |x: &Failing<'_>| self.takes.as_ref().is_some_and(|t| r.receives(t, x));
        // `fail()` after the call, in the `try` or once it is over.
        // Under a condition or in a loop of its own it may not be reached.
        let reached = |x: &Failing<'_>| x.within.0 <= self.span.0 && self.span.1 <= x.within.1;
        if fails().any(|x| {
            reached(x)
                && ((x.at >= self.span.1 && !f.swallowed.contains(&x.at))
                    || match self.code {
                        Some((start, end)) => x.at >= start && x.at < end && !taken(x),
                        None => false,
                    })
        }) {
            return true;
        }
        // The test's own failure runs the handler where nothing else does, so
        // that `done()` or `thrown = true` stands there says nothing.
        if self
            .code
            .is_some_and(|(start, end)| fails().any(|x| x.at >= start && x.at < end && taken(x)))
        {
            return false;
        }
        // A handler that ends in `fail()`: nothing may throw. (To rethrow is
        // to do what no handler would.)
        if fails()
            .any(|x| x.func.is_none() && inside(x.at) && x.depth <= self.depth.saturating_add(1))
        {
            return true;
        }
        // `if (!thrown) throw …;`, with `thrown` set here.
        let flagged = |cond: Span| {
            source.get(cond.0..cond.1).is_some_and(|c| {
                words(c).any(|w| {
                    Some(w) != self.error
                        && f.leaves
                            .get(w)
                            .is_some_and(|at| at.iter().any(|&p| inside(p)))
                })
            })
        };
        if f.ifs
            .iter()
            .take(1024)
            .filter(|(cond, _)| cond.0 >= self.span.1)
            .any(|&(cond, end)| fails().any(|x| x.at >= cond.1 && x.at < end) && flagged(cond))
        {
            return true;
        }
        // tape's test ends only by `t.end()`.
        if voice.family == Some(Family::JavaScript)
            && source.contains("tape")
            && f.leaves
                .get("end")
                .is_some_and(|at| at.iter().all(|&p| inside(p)))
        {
            return true;
        }
        // `done()` or `resolve()` only here: otherwise the test times out.
        let names = ["done", "resolve", "cb", "next"];
        let own = voice.done.as_deref().filter(|d| !names.contains(d));
        names.into_iter().chain(own).any(|name| {
            f.leaves.get(name).is_some_and(|at| {
                let inside = |p: &&usize| **p >= self.span.0 && **p < self.span.1;
                let within = at.iter().filter(inside).count();
                // `const next = queue.shift()`: a name like any other.
                let own = at.iter().any(|&p| {
                    source.get(..p).is_some_and(|before| {
                        let word = before.trim_end().rsplit(|c: char| !c.is_alphanumeric());
                        word.into_iter()
                            .next()
                            .is_some_and(|w| matches!(w, "const" | "let" | "var" | "function"))
                    })
                });
                if own {
                    return false;
                }
                // Its declaration is the one other place.
                within > 0 && at.len() - within == 1
            })
        })
    }
}

/// A variable, and what it is given.
struct Made<'t> {
    name: &'t str,
    value: Span,
    /// Declared in the block it is in, and known only there.
    local: bool,
    /// A field of something else: `self.err`.
    field: bool,
}

/// Where something is stored: in `failed`, for `self.failed`.
struct Store<'t> {
    at: usize,
    name: &'t str,
    /// What it is a field of: `self`.
    of: Option<&'t str>,
}

/// Code whose failure a handler receives, and drops if nothing it does says
/// otherwise.
struct Guarded<'t> {
    code: Span,
    handler: Span,
    /// The handler's name for the error.
    error: Option<&'t str>,
    /// Rust: the same of each branch; the variable that gets the result; and
    /// whether that has come to its end.
    errors: Vec<&'t str>,
    to: Option<&'t str>,
    ended: bool,
    /// All the handler asks of the error holds for a failed assertion too.
    any: bool,
    /// The exceptions the handler takes, unless it takes all.
    types: Option<&'t str>,
    /// JavaScript: what the handler of a promise does.
    does: Option<Does>,
    /// The whole handler, where `handler` is empty for one that is a name.
    by: Span,
    /// The one variable that it keeps the error in, and does no more.
    keeps: Option<&'t str>,
    /// Where what the variable in `code` holds is written: see
    /// [`Found::resolve_held`].
    held: Option<Span>,
    /// See [`ending`].
    ends: Option<(&'t str, Vec<Span>)>,
}

impl Guarded<'_> {
    /// True when the handler, or what comes after it, may let the failure
    /// count, whatever becomes of the error itself: undecided is yes.
    fn may_report(&self, f: &Found<'_>) -> bool {
        if self.to.is_some_and(|to| self.is_judged(f, to)) {
            return true;
        }
        // `errors.push(e)`, and nobody reads them.
        if self.keeps.is_some_and(|name| f.names_twice(name)) {
            return false;
        }
        match self.does {
            Some(Does::Drops) => return false,
            // By name: there is no more to read.
            Some(_) if self.handler.0 == self.handler.1 => return true,
            _ => {}
        }
        let (start, end) = self.handler;
        // The first of `at` (in document order) inside the handler.
        let inside = |at: &[usize]| {
            let i = at.partition_point(|&p| p < start);
            at.get(i).is_some_and(|&p| p < end)
        };
        let after = |at: &[usize]| at.last().is_some_and(|&p| p >= end);
        if (inside(&f.reports) && !self.any) || inside(&f.results) {
            return true;
        }
        if !self.any && self.passes_on(f) {
            return true;
        }
        // Reaching the end is what fails this test, so an assertion that
        // fails, and returns early, is what it expects.
        if inside(&f.returns) && after(&f.reports) {
            return true;
        }
        // `failed = true`, read once the `try` is over.
        let mut own = self.stores(f).filter(|s| s.of.is_none());
        own.any(|s| self.reads_later(f, s))
    }

    /// Whether the test reads what the handler stored once the `try` is over.
    fn reads_later(&self, f: &Found<'_>, s: &Store<'_>) -> bool {
        f.reads(s.name, self.handler.1, usize::MAX).next().is_some()
    }

    /// What the handler stores something in.
    fn stores<'f, 't>(&self, f: &'f Found<'t>) -> impl Iterator<Item = &'f Store<'t>> {
        let (start, end) = self.handler;
        let i = f.stores.partition_point(|s| s.at < start);
        let set = f.stores[i..].iter();
        set.take_while(move |s| s.at < end).take(64)
    }

    /// Rust: whether something judges the result that the variable `name` got
    /// here. That of a thread which nobody waits for is another matter.
    fn is_judged(&self, f: &Found<'_>, name: &str) -> bool {
        let mut ended = self.ended;
        let mut left = |at: usize| {
            f.left_at.get(&at).is_some_and(|g| {
                let g = &f.guarded[*g];
                ended |= g.ended;
                g.to.is_none() && !g.may_report(f)
            })
        };
        let judged = !f.reads(name, self.by.1, usize::MAX).all(&mut left);
        let last = f.inside.get(name).and_then(|at| at.last());
        judged || !ended || last.is_some_and(|at| *at > self.by.1)
    }

    /// Whether the handler gives the error, or what is made of it, to anything
    /// but a log.
    fn passes_on(&self, f: &Found<'_>) -> bool {
        let errors = self.error.iter().chain(&self.errors);
        let mut names: Vec<_> = errors.map(|e| (*e, self.handler)).collect();
        let mut seen: Vec<usize> = Vec::new();
        while let Some((name, (from, to))) = names.pop() {
            for p in f.reads(name, from, to) {
                let i = f.ifs.partition_point(|(c, _)| c.0 <= p);
                // `if (e.code === "ECONNREFUSED")`: it goes nowhere.
                if f.ifs[..i].iter().rev().take(4).any(|(c, _)| p < c.1) {
                    continue;
                }
                // `String text = "failed: " + e;`: another name for it.
                let i = f.made.partition_point(|m| m.value.0 <= p);
                let near = f.made[..i].iter().rev().take(8);
                let mut made = near.filter(|m| p < m.value.1).peekable();
                if made.peek().is_none() || seen.len() >= 32 {
                    return true;
                }
                // `self.error, self.place = e, "refund"`
                for m in made.filter(|m| !m.field) {
                    let of = place(m.name, f.source);
                    if !seen.contains(&of) {
                        seen.push(of);
                        let to = if m.local { self.handler.1 } else { usize::MAX };
                        names.push((m.name, (m.value.1, to)));
                    }
                }
            }
        }
        false
    }

    /// What of the code is dropped. Not the steps of a chain that ends in
    /// `done()`, which the test was given, or in the `resolve()` of a promise
    /// that it returns or awaits, where that is written nowhere else: a test
    /// that never says so fails.
    fn lost(&self, f: &Found<'_>, voice: &Voice) -> Vec<Span> {
        let within = |of: &Span| of.0 <= self.code.0 && self.code.1 <= of.1;
        let ends = self.ends.as_ref().filter(|(name, _)| {
            let of = |all: &HashMap<&str, Vec<Span>>, own: bool| {
                all.get(name).is_some_and(|all| {
                    let mut all = all.iter().take(64);
                    all.any(|s| within(s) && (own || s.0 == voice.start))
                })
            };
            let own = Some(*name) == voice.done.as_deref();
            f.leaves.get(name).is_some_and(|at| at.len() == 2)
                && (of(&f.settles, true) || of(&f.parameters, own))
        });
        let all = || self.held.into_iter().chain([self.code]).collect();
        ends.map_or_else(all, |(_, rest)| rest.clone())
    }
}

/// `load(2).then((v) => { expect(v).toBe(4); done(); })`: the name of what
/// the last step of a chain calls at its end, and what of the chain may fail
/// without anything of that: its start, and what is no statement of its own.
fn ending<'t>(chain: Node<'t>, source: &'t str) -> Option<(&'t str, Vec<Span>)> {
    let (mut n, mut last, mut rest) = (chain, None, Vec::new());
    while let Some(f) = callee(n)
        && let Some(object) = f.child_by_field_name("object")
        && (f.child_by_field_name("property")).is_some_and(|p| is(p, source, "then"))
        && let Some([step]) = n.child_by_field_name("arguments").map(named).as_deref()
        && rejected::written(*step)
    {
        let body = step.child_by_field_name("body")?;
        let all = match body.kind() {
            "statement_block" => named(body),
            _ => vec![body],
        };
        // Only a check that is a statement of its own is sure to be made.
        for s in &all {
            let mut e = *s;
            while matches!(
                e.kind(),
                "expression_statement" | "return_statement" | "await_expression"
            ) && let Some(inner) = e.named_child(0)
            {
                e = inner;
            }
            let own = usize::from(e.kind() == "call_expression");
            rest.push((e.start_byte() + own, e.end_byte()));
        }
        if last.is_none() {
            let end = short(*all.last()?, source)?.trim_end_matches(';');
            let end = end.strip_prefix("return ").unwrap_or(end);
            let end = end.strip_suffix("()").or(end.strip_suffix("(null)"));
            last = Some(end.filter(|name| {
                name.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            })?);
        }
        // `if (!v) return;` leaves out what comes after it.
        let (mut leaves, whole) = (false, all.last().map(|l| l.id()));
        preorder(*step, |c, _| {
            leaves |= c.kind() == "return_statement" && Some(c.id()) != whole;
            match c.id() != step.id() && is_closure(c, source) {
                true => Visit::Skip,
                false => Visit::Descend,
            }
        });
        if leaves {
            return None;
        }
        n = object;
    }
    rest.push(span(n));
    last.map(|name| (name, rest))
}

/// Kotlin: whether what the last line of the function given to `call` comes
/// to is dropped.
fn drops_the_value(call: Node<'_>, statement: bool, source: &str) -> bool {
    // What it is given may be the whole test.
    let head = callee(call).map_or("", |f| tail(f, source));
    let name = head.split(['(', '{', '<', ' ']).next().unwrap_or(head);
    match name.rsplit('.').next().unwrap_or(name) {
        "runTest" | "runBlocking" | "runBlockingTest" | "runComposeUiTest" | "testApplication"
        | "launch" | "repeat" | "dynamicTest" => true,
        "run" | "let" | "with" | "coroutineScope" | "supervisorScope" | "withContext" => statement,
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct At {
    /// Directly in a class or object body: its functions are methods, which
    /// something may call by reflection or through a supertype.
    in_class: bool,
    /// Under a decorator, which may register the function.
    decorated: bool,
    /// A statement of a block: its value is dropped.
    statement: bool,
    /// In a call that only logs.
    logged: bool,
    /// Up to where what is declared here is known.
    block: usize,
    /// In a function or closure declared in the body.
    nested: bool,
    /// The innermost conditional, loop or handler around it.
    within: Span,
    /// The innermost function or closure around it, by its start.
    own: usize,
    /// How many conditionals, loops and handlers enclose it.
    depth: u16,
    /// The function whose caller sees what is thrown here, by its start.
    func: usize,
    looped: bool,
    /// In a loop that only an exception or a `break` ends.
    endless: bool,
    /// The whole of an expression statement.
    bare: bool,
    /// Kotlin: given to a call that drops the function's value, such as
    /// `runTest`.
    unit: bool,
    /// Kotlin: directly in such a function, or before the last line of
    /// another, whose value is what that line is: from there on.
    line: Option<usize>,
    /// Where a function is part of the code around it.
    inline: Inline,
    /// JavaScript: nobody reads what this expression comes to.
    unread: bool,
}

/// Whether a function here runs as part of the code around it: what it throws
/// goes where a `throw` beside it would. A promise's callbacks, a function
/// called where it is written, the body of Kotlin's `runTest { … }`.
///
/// Handed down from the call, not looked up from the function: `parent()`
/// starts from the root, so that would take the square of the nesting.
#[derive(Clone, Copy)]
enum Inline {
    No,
    Yes,
    /// Only inside this part of the call: what it calls.
    Callee(Span),
}

impl Inline {
    /// For the children of `n`, which has `self`.
    fn within(self, n: Node<'_>, source: &str, family: Family) -> Self {
        if matches!(
            n.kind(),
            "arguments"
                | "parenthesized_expression"
                | "annotated_lambda"
                | "value_arguments"
                | "value_argument"
                | "call_suffix"
        ) {
            return self;
        }
        if n.kind() == "new_expression" {
            let promise = n
                .child_by_field_name("constructor")
                .is_some_and(|c| node_text(c, source) == "Promise");
            return if promise { Self::Yes } else { Self::No };
        }
        let Some(f) = callee(n) else { return Self::No };
        let text = tail(f, source);
        let last = text.rsplit(['.', ':']).next().unwrap_or(text);
        let runs = match family {
            Family::JavaScript => matches!(last, "then" | "catch" | "finally" | "act"),
            Family::Kotlin => matches!(
                last,
                "runTest"
                    | "runBlocking"
                    | "runBlockingTest"
                    | "run"
                    | "onFailure"
                    | "use"
                    | "apply"
            ),
            _ => false,
        };
        if runs {
            Self::Yes
        } else {
            Self::Callee(span(f))
        }
    }

    fn holds(self, n: Node<'_>) -> bool {
        match self {
            Self::No => false,
            Self::Yes => true,
            Self::Callee(f) => f.0 <= n.start_byte() && n.end_byte() <= f.1,
        }
    }
}

const LOOPS: &[&str] = &[
    "for_statement",
    "for_in_statement",
    "for_expression",
    "enhanced_for_statement",
    "foreach_statement",
    "for_each_statement",
    "for",
    "while_statement",
    "while_expression",
    "while",
    "until",
    "do_statement",
    "loop_expression",
];

const HANDLERS: &[&str] = &[
    "except_clause",
    "except_group_clause",
    "catch_clause",
    "catch_block",
    "rescue",
];

/// True when a test that makes no assertion fails, or generates its own
/// inputs so that some of them throw: a handler's assertions then count.
fn runs_handlers(body: Node<'_>, source: &str, family: Family, helpers: &FileHelpers) -> bool {
    let text = node_text(body, source);
    if family == Family::JavaScript {
        let first = body
            .child_by_field_name("parameters")
            .and_then(|p| p.named_child(0))
            .or_else(|| body.child_by_field_name("parameter"));
        let context = first
            .and_then(|p| words(short(p, source)?).next())
            .unwrap_or("");
        let says = |call: &str| {
            text.match_indices(call).any(|(i, _)| {
                let line = text[..i].rsplit('\n').next().unwrap_or("").trim_start();
                let rest = text[i + call.len()..].trim_start();
                !(line.contains("//") || line.starts_with(['*', '/']) || rest.starts_with("0)"))
            })
        };
        return helpers.counts_assertions
            || (!context.is_empty() && text.contains(&format!("{context}.plan(")))
            || [
            "expect.assertions(",
            "assert.expect(",
            "fc.property(",
            "fc.asyncProperty(",
        ]
        .iter()
        .any(|c| says(c))
            // QUnit fails a test that asserts nothing.
            || first.is_some_and(|p| {
                words(short(p, source).unwrap_or("")).next() == Some("assert")
            });
    }
    let Some(function) = body.parent() else {
        return false;
    };
    let whole = function
        .parent()
        .filter(|p| p.kind() == "decorated_definition")
        .unwrap_or(function);
    let head = source
        .get(whole.start_byte()..body.start_byte())
        .unwrap_or("");
    if family == Family::Rust {
        // `#[quickcheck]`, `#[rstest]`: the inputs are parameters.
        return function
            .child_by_field_name("parameters")
            .is_some_and(|p| p.named_child_count() > 0);
    }
    ["@given", "@hypothesis.given", "@Property", "[Property"]
        .iter()
        .any(|a| head.contains(a))
        || (family == Family::Go && text.contains(".Fuzz("))
}

impl<'s> Inert<'s> {
    /// Reads a test body (or, for JavaScript, the test's callback).
    pub(crate) fn of(
        body: Node<'s>,
        source: &'s str,
        family: Family,
        helpers: &FileHelpers,
    ) -> Self {
        let is = Self::read(body, source, family, helpers, false);
        super::reading::note_body(body, &is.dead);
        is
    }

    pub(super) fn read(
        body: Node<'s>,
        source: &'s str,
        family: Family,
        helpers: &FileHelpers,
        in_helper: bool,
    ) -> Self {
        // `t.skip()` ends only the subtest, or nothing, under node:test,
        // tape, tap and AVA.
        let context = (family == Family::JavaScript && !helpers.skip_returns)
            .then(|| {
                body.child_by_field_name("parameter").or_else(|| {
                    let params = body.child_by_field_name("parameters")?;
                    let first = params.named_child(0)?;
                    // TypeScript wraps the name with its annotation.
                    first.child_by_field_name("pattern").or(Some(first))
                })
            })
            .flatten()
            .and_then(|p| Some(short(p, source)?.to_string()));
        let r = Reader {
            source,
            family,
            helpers,
            context,
            records_failures: helpers.records_failures,
            in_helper,
            keeps: helpers.keeps_failures,
        };
        let voice = Voice::of(body, source, family);
        let mut f = Found {
            source,
            ..Found::default()
        };
        settled(body, source, &mut f);
        let mut idle = super::idle::Idle::default();
        // What is around a body is far to find where it is deep.
        if family == Family::Python
            && !helpers.coroutines.is_empty()
            && let Some(own) = body
                .parent()
                .and_then(|f| f.child_by_field_name("parameters"))
        {
            idle.renames(own, source);
        }
        let top = At {
            in_class: false,
            // `it("adds", checkAdd)`: the body itself is what runs, though
            // nothing in it names it.
            decorated: true,
            statement: true,
            logged: false,
            block: usize::MAX,
            nested: false,
            within: span(body),
            own: body.start_byte(),
            depth: 0,
            func: body.start_byte(),
            looped: false,
            endless: false,
            bare: false,
            // Nobody looks at what a test gives, so its last line is a statement.
            unit: family == Family::Kotlin && !in_helper,
            line: None,
            inline: Inline::No,
            unread: false,
        };
        preorder_with(body, top, |n, at: &At| {
            if n.child_count() == 0 {
                if n.is_named() {
                    let name = node_text(n, source);
                    f.leaves.entry(name).or_default().push(n.start_byte());
                    if !at.logged && !f.caught.contains(&n.start_byte()) {
                        f.uses.entry(name).or_default().push(n.start_byte());
                        if family == Family::Rust && n.kind() == "string_content" {
                            for name in name.split('{').skip(1) {
                                let end = name.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                                let name = &name[..end.unwrap_or(name.len())];
                                f.inside.entry(name).or_default().push(n.start_byte());
                            }
                        }
                    }
                }
                if r.reports_failure(n) {
                    f.reports.push(n.start_byte());
                }
                if family == Family::Ruby
                    && let Some(how) = voice.fails(n, at.bare, None, source)
                {
                    let func = (how == Fails::Throws).then_some(at.func);
                    f.fails.push(Failing {
                        at: n.start_byte(),
                        depth: at.depth,
                        func,
                        within: at.within,
                        own: at.own,
                        text: node_text(n, source),
                    });
                }
                return Some(*at);
            }
            if r.reports_failure(n) {
                f.reports.push(n.start_byte());
            }
            let alone = at.statement || at.line.is_some_and(|last| n.start_byte() < last);
            if super::hollow::is_hollow(n, alone, source, family, helpers) {
                f.inert.push(span(n));
            }
            if let Some(how) = voice.fails(n, at.bare, None, source) {
                let func = (how == Fails::Throws).then_some(at.func);
                f.fails.push(Failing {
                    at: n.start_byte(),
                    depth: at.depth,
                    func,
                    within: at.within,
                    own: at.own,
                    text: short(n, source).unwrap_or(""),
                });
            }
            // `.then(should.fail, (e) => …)`.
            if family == Family::JavaScript
                && callee(n).is_some_and(|c| tail(c, source).ends_with(".then"))
                && let Some(first) = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                && matches!(first.kind(), "identifier" | "member_expression")
                && short(first, source).is_some_and(|f| voice.names_failure(f))
            {
                f.fails.push(Failing {
                    at: first.start_byte(),
                    depth: at.depth,
                    func: None,
                    within: at.within,
                    own: at.own,
                    text: "",
                });
            }
            if n.is_named()
                && IFS.contains(&n.kind())
                && let Some(c) = n.child_by_field_name("condition")
            {
                f.ifs.push((span(c), n.end_byte()));
            }
            let dropped = at.statement && (family != Family::Rust || at.bare);
            idle.read(n, dropped, source, family, helpers);
            if family == Family::JavaScript {
                promise_names(n, &r, &voice, &mut f);
            }
            f.parts.read(n, at, &r, &voice);
            read(n, *at, &r, &mut f);
            on_failure(n, *at, &r, &mut f);
            let kind = n.kind();
            let looped = LOOPS.contains(&kind) && n.is_named();
            let own_function = n.id() != body.id() && (is_closure(n, source) || is_function(kind));
            let conditional = looped
                || (n.is_named() && IFS.contains(&kind))
                || HANDLERS.contains(&kind)
                || kind.contains("switch")
                || kind.contains("match")
                || kind.starts_with("when");
            Some(At {
                in_class: matches!(
                    kind,
                    "class_body"
                        | "class_definition"
                        | "class_declaration"
                        | "declaration_list"
                        | "object_literal"
                        | "class"
                ) || (at.in_class && kind == "block"),
                decorated: kind == "decorated_definition" && !only_gives_inputs(n, source, helpers),
                statement: is_block(kind) || (at.statement && kind == "expression_statement"),
                // `dbg!(r).unwrap()`
                logged: at.logged
                    || logs(n, source) && (at.bare || !node_text(n, source).starts_with("dbg!"))
                    || super::stored::gives_hook(n, source),
                block: match kind {
                    // `var x` is known in the whole function.
                    "variable_declaration" if family == Family::JavaScript => usize::MAX,
                    _ if is_block(kind) => n.end_byte(),
                    _ => at.block,
                },
                nested: at.nested || own_function,
                within: match conditional {
                    true => span(n),
                    false => at.within,
                },
                own: match own_function {
                    true => n.start_byte(),
                    false => at.own,
                },
                func: if own_function && !at.inline.holds(n) {
                    n.start_byte()
                } else {
                    at.func
                },
                depth: at.depth.saturating_add(u16::from(conditional)),
                looped: at.looped || looped,
                endless: at.endless
                    || kind == "loop_expression"
                    || (looped
                        && n.child_by_field_name("condition")
                            .is_some_and(|c| r.holds(c) == Some(true))),
                bare: kind == "expression_statement",
                unit: family == Family::Kotlin
                    && match kind {
                        "call_expression" | "binary_expression" => {
                            drops_the_value(n, alone, source)
                        }
                        "annotated_lambda" | "value_arguments" | "value_argument" => at.unit,
                        _ => false,
                    },
                line: (kind == "lambda_literal").then(|| {
                    let count = n.named_child_count();
                    let last = n.named_child(count.saturating_sub(1));
                    match last {
                        Some(l) if !at.unit => l.start_byte(),
                        _ => n.end_byte(),
                    }
                }),
                inline: at.inline.within(n, source, family),
                unread: family == Family::JavaScript
                    && match kind {
                        "expression_statement" => at.statement,
                        // A runner looks at no more than whether it failed.
                        "return_statement" => !in_helper && at.func == body.start_byte(),
                        "arrow_function" => n.id() == body.id() && !in_helper,
                        "await_expression" | "parenthesized_expression" => at.unread,
                        "member_expression" => at.unread,
                        "call_expression" => at.unread && leaves_the_value(n, source),
                        _ => false,
                    },
            })
        });
        f.resolve_held(source);
        // Of `text.append(a).append(b)`, the last call is met first.
        f.made.sort_by_key(|m| m.value.0);
        f.fails.sort_by_key(|x| x.at);
        // Whether something names later what the handler stores: a hook, or the
        // test itself in a field.
        let asked = |f: &Found<'_>, g: &Guarded<'_>| {
            g.stores(f).any(|s| {
                // Nor is it judged what the test does with a field.
                s.of.is_some() && g.reads_later(f, s)
                    || super::stored::asked(&helpers.names, body, source, family, (s.of, s.name))
            })
        };
        // The first of two readings, which alone may refuse: what it does not
        // leave to the test, `kept` cannot give back.
        let first: Vec<_> = (f.guarded.iter())
            .map(|g| (!g.may_report(&f)).then(|| asked(&f, g)))
            .collect();
        // `errors["a"] = e` is read where `errors` is, if that is the test's.
        let whole = f.stores.iter().filter(|s| s.of.is_none()).map(|s| s.name);
        let own: HashSet<&str> = whole.chain(f.parts.declared()).collect();
        for s in &mut f.stores {
            s.of = s.of.filter(|of| *of != s.name || !own.contains(of));
        }
        let never = outermost(f.inert.clone());
        let mut handled: Vec<(Span, Span)> = Vec::new();
        let mut chains = HashMap::new();
        let mut unread = Vec::new();
        let mut kept = Vec::new();
        let mut asserts = false;
        // What comes later first: whether its own failure is lost says whether
        // anything comes of what is kept before it.
        let mut judged: Vec<(&Guarded<'_>, bool, bool)> = Vec::new();
        let mut gone: Vec<Span> = Vec::new();
        let is_lost = |gone: &[Span], p: usize| {
            let i = never.partition_point(|s| s.0 <= p);
            let after = gone.partition_point(|s| s.0 > p);
            i.checked_sub(1).is_some_and(|i| p < never[i].1)
                || gone.get(after).is_some_and(|s| p < s.1)
        };
        let at = (family, body.start_byte(), in_helper);
        for (g, first) in f.guarded.iter().zip(first).rev() {
            let lost = |p: usize| is_lost(&gone, p);
            let reaches = match first {
                Some(_) => Reaches::Nothing,
                None => kept::Follow::new(source, &f, at, &lost).reaches(g),
            };
            let imported = g.does == Some(Does::Unread) && reaches > Reaches::Nothing;
            if imported {
                unread.push(g.code);
            }
            if imported || reaches == Reaches::Test {
                continue;
            }
            let asked = first.unwrap_or_else(|| reaches > Reaches::Nothing || asked(&f, g));
            if !asked {
                while gone.last().is_some_and(|s| s.0 < g.code.1) {
                    gone.pop();
                }
                gone.push(g.code);
            }
            judged.push((g, asked, first.is_some()));
        }
        judged.reverse();
        let dropped: Vec<Span> = judged
            .into_iter()
            .flat_map(|(g, asked, before)| {
                let lost = g.lost(&f, &voice).into_iter();
                lost.map(move |code| (g, asked, before, code))
            })
            .flat_map(|(g, asked, before, code)| {
                if g.does.is_some() && !asked {
                    handled.push((code, g.by));
                    // One that starts there and ends later has it within.
                    let end = chains.entry(code.0).or_insert(usize::MAX);
                    *end = (*end).min(g.by.0);
                }
                // `pytest.fail()` passes through `except AssertionError`.
                let through = f.fails[f.fails.partition_point(|x| x.at < code.0)..]
                    .iter()
                    .take_while(|x| x.at < code.1)
                    .filter(|x| {
                        family == Family::Python
                            && x.func.is_none()
                            && !x.text.starts_with("self.")
                            && !r.type_receives(g.types, x)
                    })
                    .map(|x| x.at);
                let noted = f.kept[f.kept.partition_point(|at| *at < code.0)..].iter();
                let noted = noted.take_while(|at| **at < code.1).copied();
                let mut parts = vec![code];
                for at in through.chain(noted).take(64) {
                    let last = parts.len() - 1;
                    let end = std::mem::replace(&mut parts[last].1, at);
                    parts.push((at + 1, end));
                }
                if asked {
                    let first = f.reports.partition_point(|at| *at < code.0);
                    asserts |= before && f.reports.get(first).is_some_and(|at| *at < code.1);
                    // Which tests call a helper is not known.
                    if !(in_helper && before) {
                        kept.append(&mut parts);
                    }
                }
                parts
            })
            .collect();
        if in_helper && !kept.is_empty() {
            let within = |all: &[Span], p: usize| all.iter().any(|s| s.0 <= p && p < s.1);
            let own = f.reports.iter().take(256);
            let mut own = own.filter(|p| !within(&dropped, **p)).peekable();
            if own.peek().is_some() && own.all(|p| within(&kept, *p)) {
                super::stored::note_storing(body, source);
            }
        }
        let mut handlers: Vec<OnFailure<'s>> = Vec::new();
        if !f.on_failure.is_empty() && !runs_handlers(body, source, family, helpers) {
            f.swallowed = f
                .on_failure
                .iter()
                .take(1024)
                .filter_map(|h| Some((h.code?, h.takes.as_ref()?)))
                .flat_map(|((start, end), takes)| {
                    let r = &r;
                    f.fails
                        .iter()
                        .take(4096)
                        .filter(move |x| x.at >= start && x.at < end && r.receives(takes, x))
                })
                .map(|x| x.at)
                .collect();
            for (inner, check) in std::mem::take(&mut f.go_errors) {
                if !check.required(&f, &voice, &r) {
                    f.inert.push(inner);
                }
            }
            let mut found = std::mem::take(&mut f.on_failure);
            found.retain(|h| !h.required(&f, &voice, &r));
            // Nor does a `fail()` speak for the test that has only this and
            // asks nothing but where it runs: `if os.environ.get("CI")`.
            let asks_where = |&&(cond, _): &&(Span, usize)| {
                let mut read = words(source.get(cond.0..cond.1).unwrap_or("")).filter(|w| {
                    let at = f.leaves.get(w);
                    let quoted = |p: usize| source[..p].ends_with(['"', '\'', '`']);
                    at.is_some_and(|at| {
                        let mut at = at.iter().filter(|p| (cond.0..cond.1).contains(*p));
                        at.any(|p| !quoted(*p))
                    })
                });
                let first = |w: &str| words(WHERE).take(5).any(|k| k == w);
                read.next().is_some_and(first) && read.all(|w| words(WHERE).any(|k| k == w))
            };
            let first = found.iter().map(|h| h.span.1).min().unwrap_or(usize::MAX);
            let ifs = f.ifs.iter().take(1024).filter(|(cond, _)| cond.0 >= first);
            for (cond, end) in ifs.filter(asks_where) {
                let own = |x: &&Failing<'_>| x.within.1 == *end && x.at >= cond.1;
                let fails = f.fails.iter().take(4096).filter(own);
                f.inert.extend(fails.map(|x| (x.at, *end)));
            }
            found.sort_by_key(|h| (h.span.0, std::cmp::Reverse(h.span.1)));
            for h in found {
                if handlers.last().is_none_or(|l| h.span.0 >= l.span.1) {
                    handlers.push(OnFailure {
                        error: h.error,
                        ..h
                    });
                }
            }
        }
        let params = if handlers.is_empty() {
            HashSet::new()
        } else {
            body.child_by_field_name("parameters")
                .or_else(|| body.parent()?.child_by_field_name("parameters"))
                .and_then(|p| source.get(p.byte_range()))
                .map(|p| words(p).collect())
                .unwrap_or_default()
        };
        idle.settle(body, source, family, helpers);
        let Found {
            mut inert,
            declared,
            leaves,
            discards,
            recovers,
            panics,
            ..
        } = f;
        let recovers: HashSet<usize> = recovers.into_iter().collect();
        inert.extend(&dropped);
        inert.extend(
            panics
                .iter()
                .filter(|(func, _)| recovers.contains(func))
                .map(|(_, s)| *s),
        );
        let threaded = |p: usize, whole: Span| {
            idle.never_runs(p)
                || idle.only_threaded(p)
                // One that keeps what went wrong hands it on.
                && !source.get(whole.0..whole.1).is_some_and(|t| t.contains("except"))
        };
        // `for name, case in locals().items()`: Python finds them by name.
        let reflected = family == Family::Python && leaves.contains_key("locals");
        for (name, whole) in declared.into_iter().filter(|_| !reflected) {
            // Its own declaration, and a call to itself, are not uses.
            let used = leaves.get(name).is_some_and(|at| {
                at.iter().any(|&p| {
                    (p < whole.0 || p >= whole.1)
                        && discards.binary_search(&p).is_err()
                        && !threaded(p, whole)
                })
            });
            if !used {
                inert.push(whole);
            }
        }
        // One around the whole body says nothing about the body itself.
        let first = helpers.lost.partition_point(|s| s.0 < body.start_byte());
        inert.extend(
            helpers.lost[first..]
                .iter()
                .take_while(|s| s.0 < body.end_byte())
                .filter(|s| s.1 <= body.end_byte()),
        );
        inert.extend(idle.finish(body, source, &leaves, helpers));
        Inert {
            source,
            dead: outermost(inert),
            handlers,
            params,
            voice,
            dropped: handled,
            chains,
            unread: outermost(unread),
            kept: outermost(kept),
            caught: outermost(dropped),
            stores: asserts,
        }
    }

    /// Whether `n` is an assertion that gives a promise, with the handler that
    /// drops its failure at the end: `expect(p).resolves.toBe(4).catch(noop)`.
    pub(super) fn ends_dropped(&self, n: Node<'_>, source: &str) -> bool {
        let Some(end) = self.chains.get(&n.start_byte()) else {
            return false;
        };
        n.kind() == "call_expression"
            && n.end_byte() > *end
            && (n.child_by_field_name("function"))
                .and_then(|f| f.child_by_field_name("property"))
                .is_some_and(|p| matches!(node_text(p, source), "then" | "catch" | "finally"))
    }

    /// The handler that drops a failure at `n`, as it is written.
    pub(super) fn dropped_by(&self, n: Node<'_>) -> Option<Span> {
        let within = |(code, _): &&(Span, Span)| code.0 <= n.start_byte() && n.end_byte() <= code.1;
        self.dropped.iter().take(1024).find(within).map(|(_, h)| *h)
    }

    /// Whether a failure at `n` goes to a function that is not known.
    pub(super) fn is_unread(&self, n: Node<'_>) -> bool {
        Self::is_of(&self.unread, n)
    }

    fn is_of(all: &[Span], n: Node<'_>) -> bool {
        // `expect(p).resolves.toBe(4).catch(report)` is counted at its end.
        let from = all.partition_point(|s| s.0 < n.start_byte());
        encloses(all, n, false)
            || (all.get(from)).is_some_and(|s| s.0 == n.start_byte() && s.1 <= n.end_byte())
    }

    /// True when a failure at `n` cannot fail the test.
    pub(crate) fn covers(&self, n: Node<'_>) -> bool {
        encloses(&self.dead, n, false)
    }

    /// True for an assertion that runs only when something threw, in a test
    /// that passes when nothing does.
    fn needs_failure(&self, n: Node<'_>) -> bool {
        let i = self
            .handlers
            .partition_point(|h| h.span.0 <= n.start_byte());
        let Some(h) = i
            .checked_sub(1)
            .map(|i| &self.handlers[i])
            .filter(|h| n.end_byte() <= h.span.1)
        else {
            return false;
        };
        if self.voice.fails(n, true, h.error, self.source).is_some() {
            return false;
        }
        // `except ValueError: assert not valid`, with `valid` the case's:
        // it says which cases may throw.
        let text = node_text(n, self.source);
        let about_error = h.error.is_some_and(|e| words(text).any(|w| w == e));
        about_error || !(h.looped || words(text).any(|w| self.params.contains(w)))
    }

    /// `count` assertions at `n`, less those that cannot fail the test.
    pub(crate) fn credit(&self, n: Node<'_>, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let counts = !(self.covers(n) || self.needs_failure(n));
        super::reading::note_assertion(n, counts);
        let stored = Self::is_of(&self.kept, n) || super::stored::calls_storing(n, self.source);
        if counts || encloses(&self.caught, n, false) {
            let span = (n.start_byte() as u32, n.end_byte() as u32);
            let of = (n.start_position().row + 1, counts.then_some(stored), span);
            super::stored::COUNTED.with_borrow_mut(|all| all.push(of));
        }
        if counts { count } else { 0 }
    }
}

/// Where code in the bodies of a file's helpers runs and can fail the test
/// that calls them, by the reading [`Inert`] gives a test's own body.
///
/// A function nested in another is read as part of the outer one, so a file
/// is read once however deep it nests; and none before it is asked about.
pub(crate) struct Reach<'s> {
    source: &'s str,
    family: Family,
    helpers: &'s FileHelpers,
    /// The outermost bodies, in document order.
    bodies: Vec<(Node<'s>, std::cell::OnceCell<Inert<'s>>)>,
}

impl<'s> Reach<'s> {
    pub(crate) fn new(
        mut bodies: Vec<Node<'s>>,
        source: &'s str,
        family: Family,
        helpers: &'s FileHelpers,
    ) -> Self {
        bodies.sort_by_key(|b| (b.start_byte(), std::cmp::Reverse(b.end_byte())));
        let mut end = 0;
        bodies.retain(|b| {
            let outer = b.end_byte() > end;
            end = end.max(b.end_byte());
            outer
        });
        Self {
            source,
            family,
            helpers,
            bodies: bodies
                .into_iter()
                .map(|b| (b, Default::default()))
                .collect(),
        }
    }

    fn around(&self, n: Node<'_>) -> Option<&Inert<'s>> {
        let i = self
            .bodies
            .partition_point(|(b, _)| b.start_byte() <= n.start_byte());
        let (body, read) = self.bodies.get(i.checked_sub(1)?)?;
        (n.end_byte() <= body.end_byte()).then(|| {
            read.get_or_init(|| {
                // JavaScript's reading starts at the function.
                let from = match self.family {
                    Family::JavaScript => body.parent().unwrap_or(*body),
                    _ => *body,
                };
                Inert::read(from, self.source, self.family, self.helpers, true)
            })
        })
    }

    /// Whether the code at `n` runs when the helper is called, and a failure
    /// there reaches the test. An assertion about an error the helper caught
    /// counts, though in a test it would not if nothing were thrown: a helper
    /// made for that is called where something is.
    pub(crate) fn counts(&self, n: Node<'_>) -> bool {
        self.around(n).is_none_or(|i| !i.covers(n))
    }
}

/// Records what one node says about the code it holds.
fn read<'t>(n: Node<'t>, at: At, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let source = r.source;
    let kind = n.kind();
    // A lambda of Kotlin has its statements itself: `return@runTest`.
    if is_block(kind) || (r.family == Family::Kotlin && kind == "lambda_literal") {
        let (mut ended, mut attributed) = (false, false);
        for c in named(n) {
            if ended && !is_declaration(c.kind()) {
                f.inert.push(span(c));
            } else if c.kind().contains("label") {
                // A `goto` may enter here.
                ended = false;
            }
            // `#[cfg(miri)] return;`: the build decides whether it is there.
            ended = ended || (!attributed && r.ends_block(c));
            attributed = c.kind() == "attribute_item";
        }
    }
    if IFS.contains(&kind) && n.is_named() {
        match n.child_by_field_name("condition").and_then(|c| r.holds(c)) {
            Some(false) => f.inert.extend(branches(n).0.map(span)),
            Some(true) => f.inert.extend(branches(n).1.into_iter().map(span)),
            None => {}
        }
    }
    // C#: what `#if false` holds is not compiled.
    if kind == "preproc_if"
        && let Some(c) = n.child_by_field_name("condition")
        && literal_condition(c, source, r.family, &BTreeMap::new()) == Some(false)
    {
        let other = n.child_by_field_name("alternative").map(|a| a.id());
        let dead = named(n);
        let dead = dead
            .into_iter()
            .filter(|k| k.id() != c.id() && Some(k.id()) != other);
        f.inert.extend(dead.map(span));
    }
    // `Err(e) if e.is::<String>()`
    if kind == "match_pattern"
        && let Some(asked) = n.child_by_field_name("condition")
    {
        f.ifs.push((span(asked), n.end_byte()));
    }
    if r.family == Family::Rust
        && let Some(left) = super::caught::handled(n, source, &|name| f.holding.contains(name))
    {
        guard(span(left.code), n, r, f);
        f.caught.extend(left.errors.iter().map(|e| e.start_byte()));
        f.left_at
            .insert(left.code.start_byte(), f.guarded.len() - 1);
        let to = left.to.map(|to| node_text(to, source));
        f.holding.extend(to);
        if let Some(g) = f.guarded.last_mut() {
            g.errors = left.errors.iter().map(|e| node_text(*e, source)).collect();
            (g.handler.0, g.error, g.any) = (left.code.end_byte(), None, false);
            (g.to, g.ended) = (to, left.ended);
        }
    }
    match kind {
        "return_statement" | "return" | "jump_expression" | "return_expression" => {
            f.returns.push(n.start_byte());
            if (at.nested || r.family == Family::Rust) && n.named_child_count() > 0 {
                f.results.push(n.start_byte());
            }
        }
        "for_statement" | "for_in_statement" | "enhanced_for_statement" | "foreach_statement" => {
            // Go's `for false { … }` names its condition by nothing.
            let bare = (r.family == Family::Go)
                .then(|| named(n).first().copied())
                .flatten()
                .filter(|c| !matches!(c.kind(), "for_clause" | "range_clause" | "block"));
            let never = bare.is_some_and(|c| r.holds(c) == Some(false))
                || kind == "for_statement" && never_starts(n, source);
            if never && let Some(b) = n.child_by_field_name("body") {
                f.inert.push(span(b));
            }
        }
        "while_statement" | "while_expression" | "do_statement" | "while" | "until"
            if n.is_named() =>
        {
            if let (Some(c), Some(b)) = (
                n.child_by_field_name("condition"),
                n.child_by_field_name("body"),
            ) && r.holds(c) == Some(false)
            {
                f.inert.push(span(b));
            }
        }
        // Go's `switch { case false: … }`.
        "expression_switch_statement" if n.child_by_field_name("value").is_none() => {
            for case in named(n) {
                let Some(asked) = case.child_by_field_name("value") else {
                    continue;
                };
                let conditions = match asked.kind() {
                    "expression_list" => named(asked),
                    _ => vec![asked],
                };
                if conditions.iter().all(|c| r.holds(*c) == Some(false)) {
                    let runs = named(case).into_iter().filter(|k| k.id() != asked.id());
                    f.inert.extend(runs.map(span));
                }
            }
        }
        // Go's `defer func() { recover() }()`: a panic goes no further.
        "defer_statement" => {
            let text = node_text(n, source);
            let hands_on = [
                "panic(", "Error", "Fatal", "Fail", "assert.", "require.", "os.Exit",
            ]
            .iter()
            .any(|w| text.contains(w));
            if text.contains("recover()") && !hands_on {
                f.recovers.push(at.func);
            }
        }
        "try_statement"
        | "try_with_resources_statement"
        | "try_expression"
        | "begin"
        | "body_statement"
            if !r.records_failures =>
        {
            guarded_try(n, r, f);
        }
        "with_statement" if r.family == Family::Python => {
            let suppresses = named(n)
                .into_iter()
                .filter(|c| c.kind() == "with_clause")
                .flat_map(named)
                .any(|item| {
                    let t = node_text(item, source).trim();
                    let t = t.strip_prefix("contextlib.").unwrap_or(t);
                    t.strip_prefix("suppress(")
                        .is_some_and(|types| r.catches_assertions(Some(types)))
                });
            if suppresses && let Some(b) = n.child_by_field_name("body") {
                f.inert.push(span(b));
            }
        }
        // `let _ = catch_unwind(|| …);`: what it caught is dropped.
        "let_declaration" if r.family == Family::Rust => {
            if let (Some(p), Some(v)) = (
                n.child_by_field_name("pattern"),
                n.child_by_field_name("value"),
            ) {
                let dropped = is(p, source, "_")
                    || (n.child_by_field_name("pattern").is_none() && at.statement);
                if dropped && is_catch_unwind(v, source) {
                    f.inert.push(span(v));
                }
                if is(p, source, "_") && v.kind() == "identifier" {
                    f.discards.push(v.start_byte());
                }
            } else if let Some(v) = n.child_by_field_name("value")
                && is_catch_unwind(v, source)
            {
                // The grammar leaves `_` unnamed.
                f.inert.push(span(v));
            } else if let Some(v) = n.child_by_field_name("value")
                && v.kind() == "identifier"
            {
                f.discards.push(v.start_byte());
            }
        }
        "call_expression" => {
            if r.family == Family::Go && callee(n).is_some_and(|c| is(c, source, "panic")) {
                f.panics.push((at.func, span(n)));
            }
            // Without a `;` it is the block's value, which someone may use.
            if at.statement && r.family == Family::Rust && is_catch_unwind(n, source) && at.bare {
                f.inert.push(span(n));
            }
            // Before the last line of a lambda it is a statement too.
            let dropped = at.statement || at.line.is_some_and(|last| n.start_byte() < last);
            if dropped
                && r.family == Family::Kotlin
                && callee(n).is_some_and(|c| is(c, source, "runCatching"))
            {
                f.inert.push(span(n));
            }
            if r.family == Family::JavaScript
                && let Some(m) = n
                    .child_by_field_name("function")
                    .filter(|m| matches!(m.kind(), "member_expression" | "subscript_expression"))
                && let (Some(object), Some(property)) = (
                    m.child_by_field_name("object"),
                    m.child_by_field_name("property")
                        .or_else(|| m.child_by_field_name("index")),
                )
                && let Some(args) = n.child_by_field_name("arguments")
            {
                match node_text(property, source).trim_matches(['"', '\'']) {
                    // `promise.then(…).catch(() => {})`, `.then(null, noop)`.
                    name @ ("catch" | "then") => {
                        let all = named(args);
                        let handler = match name {
                            // Bluebird's `.catch(TypeError, noop)`.
                            "catch" => all
                                .first()
                                .filter(|h| all.len() == 1 || rejected::written(**h)),
                            _ => all.get(1),
                        };
                        if let Some(handler) = handler {
                            rejection(object, *handler, at.unread, r, f);
                        }
                    }
                    "map" if is(object, source, "[]") => {
                        f.inert.push(span(args));
                    }
                    _ => {}
                }
            }
        }
        // `_ = check`, `_ = func() { … }`.
        "assignment_statement" | "assignment" | "assignment_expression" => {
            if let (Some(l), Some(v)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ) && is(l, source, "_")
            {
                let v = unwrap_list(v);
                if v.kind() == "identifier" {
                    f.discards.push(v.start_byte());
                } else if is_closure(v, source) {
                    f.inert.push(span(v));
                }
            }
        }
        _ => {}
    }
    let given = stored(n, source);
    let made = super::idle::binding(n, source).filter(|_| given.is_none());
    if let Some((name, value)) = made {
        f.targets.insert(place(name, source));
        f.made.push(Made {
            name,
            value: span(value),
            local: true,
            field: false,
        });
        f.parts.bound(name, value, source);
    }
    if let Some((to, value)) = given {
        let several = ["list", "tuple", "pattern"];
        let all = match several.iter().any(|k| to.kind().contains(k)) {
            true => named(to),
            false => vec![to],
        };
        for to in all {
            let whole = node_text(to, source);
            // `bad[0] = e`, but `type(self).bad = e`
            let part = whole.ends_with([']', ')']);
            let name = whole.split(['[', '(']).next().filter(|_| part);
            let name = name.unwrap_or(whole);
            // The first of `text.append(a).append(b)`.
            let before = name.rsplit_once('.').filter(|(_, last)| {
                callee(to).is_some() && words(ADDS).any(|w| w.eq_ignore_ascii_case(last))
            });
            let on = before.map_or(name, |(on, _)| on);
            let field = on.contains('.');
            // `state["failed"] = True` as `state.failed`
            let is_part = field || whole[name.len()..].starts_with('[');
            let name = last_part(on);
            let of = words(on).next().filter(|_| is_part);
            f.targets.insert(place(name, source));
            f.stores.push(Store {
                at: n.start_byte(),
                name,
                of,
            });
            f.made.extend(value.map(|value| Made {
                name,
                value: span(value),
                local: false,
                field,
            }));
            if let Some(value) = value.filter(|_| !is_part) {
                f.parts.bound(name, value, source);
            }
        }
    }
    if let Some(name) = declares_function(n, at, r) {
        f.declared.push((name, span(n)));
    }
}

/// Notes code that runs only when something threw or returned an error.
fn on_failure<'t>(n: Node<'t>, at: At, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let source = r.source;
    // `while True: try: … except StopIteration: assert …`: it ends so.
    if at.endless {
        return;
    }
    let mut note = |handler: Node<'t>,
                    code: Option<Span>,
                    error: Option<&'t str>,
                    takes: Option<Takes<'t>>| {
        f.on_failure.push(OnFailure {
            takes,
            span: span(handler),
            code,
            error,
            depth: at.depth,
            func: at.func,
            looped: at.looped,
        });
    };
    let error = |handler: Node<'t>| r.caught(handler).map(|e| node_text(e, source));
    match n.kind() {
        "try_statement"
        | "try_with_resources_statement"
        | "try_expression"
        | "begin"
        | "body_statement" => {
            let parts = named(n);
            let Some(first) = parts.iter().find(|c| HANDLERS.contains(&c.kind())) else {
                return;
            };
            let code = (n.start_byte(), first.start_byte());
            let mut before = Vec::new();
            for h in parts.iter().filter(|c| HANDLERS.contains(&c.kind())) {
                let types = r.handler_types(*h);
                let takes = r.settles_for_any(*h).then(|| Takes {
                    types,
                    before: before.clone(),
                });
                note(*h, Some(code), error(*h), takes);
                if before.len() < 16 {
                    before.push(types);
                }
            }
        }
        "call_expression" if r.family == Family::JavaScript => {
            let Some(m) = n
                .child_by_field_name("function")
                .filter(|m| m.kind() == "member_expression")
            else {
                return;
            };
            let Some(args) = n.child_by_field_name("arguments").map(named) else {
                return;
            };
            let name = m
                .child_by_field_name("property")
                .map_or("", |p| node_text(p, source));
            let handler = match name {
                "catch" => args.first(),
                "then" => args.get(1),
                _ => None,
            };
            if let Some(h) = handler.filter(|h| is_closure(**h, source)) {
                // The second function of a `then` does not receive what the
                // first throws.
                let takes = (name == "catch" && r.settles_for_any(*h)).then(|| Takes {
                    types: None,
                    before: Vec::new(),
                });
                note(*h, Some((n.start_byte(), h.start_byte())), error(*h), takes);
            }
        }
        // `runCatching { … }.onFailure { assertEquals(…, it.message) }`.
        "call_expression" if r.family == Family::Kotlin => {
            let Some(f) = callee(n) else { return };
            if tail(f, source).ends_with(".onFailure")
                && let Some(h) = named(n).last().filter(|h| h.id() != f.id())
            {
                note(*h, Some(span(f)), Some("it"), None);
            }
        }
        // `if let Err(e) = parse(x) { assert_eq!(…) }`, and nothing else.
        "if_expression" if r.family == Family::Rust && !at.looped && !at.nested => {
            let Some(c) = n
                .child_by_field_name("condition")
                .filter(|c| c.kind() == "let_condition")
            else {
                return;
            };
            let (Some(pattern), Some(value)) = (
                c.child_by_field_name("pattern"),
                c.child_by_field_name("value"),
            ) else {
                return;
            };
            let pattern = node_text(pattern, source).trim();
            if n.child_by_field_name("alternative").is_none()
                && (pattern.starts_with("Err(") || pattern.starts_with("Ok("))
                // Whether a variable is set decides where the test applies.
                && !node_text(value, source).contains("env::")
                && let Some(then) = n.child_by_field_name("consequence")
            {
                let error = pattern
                    .split_once('(')
                    .and_then(|(_, p)| words(p).find(|w| !matches!(*w, "ref" | "mut")));
                note(then, None, error, None);
            }
        }
        // `if err != nil { if err.Error() != "bad" { t.Fatal(err) } }`.
        "if_statement" if r.family == Family::Go && !at.looped => {
            let Some(name) = n
                .child_by_field_name("condition")
                .and_then(|c| go_error_check(c, source))
            else {
                return;
            };
            let Some(then) = n
                .child_by_field_name("consequence")
                .filter(|_| n.child_by_field_name("alternative").is_none())
            else {
                return;
            };
            // `e := list.Front()`: an error has no fields to read. In a long
            // block the name is taken at its word.
            let text = short(then, source).unwrap_or("");
            if name == "e"
                && text.match_indices("e.").any(|(i, m)| {
                    !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                        && !text[i + m.len()..].starts_with("Error()")
                })
            {
                return;
            }
            note(then, None, Some(name), None);
            let handler = OnFailure {
                span: span(then),
                code: None,
                error: Some(name),
                depth: at.depth,
                func: at.func,
                looped: false,
                takes: None,
            };
            // `t.Fatal` always fails, but here only for some errors.
            let statements = named(then).into_iter().flat_map(|c| {
                if is_block(c.kind()) {
                    named(c)
                } else {
                    vec![c]
                }
            });
            for inner in statements.filter(|s| s.kind() == "if_statement") {
                let about_error = inner.child_by_field_name("condition").is_some_and(|c| {
                    words(node_text(c, source)).any(|w| w == name)
                        && !tolerates_one_error(c, name, source)
                });
                if about_error && let Some(b) = inner.child_by_field_name("consequence") {
                    f.go_errors.push((
                        span(b),
                        OnFailure {
                            span: handler.span,
                            takes: None,
                            ..handler
                        },
                    ));
                }
            }
        }
        _ => {}
    }
}

/// Notes the `resolve` of `return new Promise((resolve) => …)`, where that is a
/// statement of the test itself: not in a function, a `try` or a call there.
fn settled<'t>(body: Node<'t>, source: &'t str, f: &mut Found<'t>) {
    let own = match body.child_by_field_name("body").unwrap_or(body) {
        block if block.kind() == "statement_block" => named(block),
        value => vec![value],
    };
    for mut n in own {
        while matches!(
            n.kind(),
            "return_statement" | "expression_statement" | "await_expression"
        ) && let Some(inner) = n.named_child(0)
            // One that is not waited for says nothing.
            && (n.kind() != "expression_statement" || inner.kind() == "await_expression")
        {
            n = inner;
        }
        if n.kind() == "new_expression"
            && (n.child_by_field_name("constructor")).is_some_and(|c| is(c, source, "Promise"))
            && let Some(given) = n.child_by_field_name("arguments").map(named)
            && let Some(executor) = given.first()
            && let Some(p) = super::chains::parameters(*executor).first()
            && short(*p, source).is_some()
            && let Some(name) = super::chains::bound(*p, source).first()
        {
            f.settles.entry(name).or_default().push(span(*executor));
        }
    }
}

/// Notes what [`rejection`] asks for: parameters, the promises in variables,
/// and the assertions that need nobody to hear of their failure.
fn promise_names<'t>(n: Node<'t>, r: &Reader<'t, '_>, voice: &Voice, f: &mut Found<'t>) {
    let source = r.source;
    while f.around.last().is_some_and(|a| a.0.1 <= n.start_byte()) {
        f.around.pop();
    }
    let is_async = |n: Node<'_>| n.child(0).is_some_and(|c| c.kind() == "async");
    match n.kind() {
        "variable_declarator" => {
            let name = n.child_by_field_name("name");
            if let Some(name) = name.filter(|n| n.kind() == "identifier") {
                let value = n.child_by_field_name("value").filter(|v| {
                    v.kind() == "call_expression" || rejected::written(*v) && is_async(*v)
                });
                f.held.insert(node_text(name, source), value.map(span));
            }
        }
        "function_declaration" if is_async(n) => {
            if let Some(name) = n.child_by_field_name("name") {
                f.held.insert(node_text(name, source), Some(span(n)));
            }
        }
        "call_expression" => {
            let start = n.start_byte();
            let text = source.get(start..).unwrap_or("");
            // The innermost function that has the name says what it is.
            let mut around = f.around.iter().rev().take(64);
            let own = around.find_map(|(_, name, keeps)| {
                let of = text.strip_prefix(name)?.strip_prefix('.')?;
                Some((of, *keeps))
            });
            let own = own.and_then(|(of, keeps)| keeps.then_some(of));
            if (text.starts_with("expect.soft(") || own.is_some()) && f.kept.last() != Some(&start)
            {
                f.kept.push(start);
            }
            if own.is_some_and(|of| of.starts_with("test(")) {
                let given = n.child_by_field_name("arguments").map(named);
                let last = given.and_then(|all| all.last().map(|g| g.start_byte()));
                f.subtest = last.or(f.subtest);
            }
        }
        kind if is_function(kind) || is_closure(n, source) => {
            let start = n.start_byte();
            let handle = r.keeps && (start == voice.start || f.subtest == Some(start));
            // A long one is a default with functions of its own.
            let all = super::chains::parameters(n).into_iter().enumerate();
            for (i, p) in all.filter(|(_, p)| short(*p, source).is_some()) {
                let whole = p.child_by_field_name("pattern").unwrap_or(p);
                let handle = handle && i == 0 && whole.child_count() == 0;
                for name in super::chains::bound(p, source) {
                    f.around.push((span(n), name, handle));
                    f.parameters.entry(name).or_default().push(span(n));
                }
            }
        }
        _ => {}
    }
}

/// Whether nobody reads what a promise gives when nobody reads that of `call`:
/// `p.finally(close)`, `p.then(() => {})`.
fn leaves_the_value(call: Node<'_>, source: &str) -> bool {
    let property = callee(call).and_then(|f| f.child_by_field_name("property"));
    let next = call.child_by_field_name("arguments").map(named);
    let next = next.unwrap_or_default().first().copied();
    match property.map_or("", |p| node_text(p, source)) {
        "finally" | "catch" => true,
        "then" => next.is_none_or(|f| {
            f.child_by_field_name("body").is_some() && super::chains::parameters(f).is_empty()
        }),
        _ => false,
    }
}

/// The calls that put what they are given in a list, a map or the like.
const ADDS: &str = "add append push unshift set put";

/// The variable, field, counter or list that a statement or a call gives
/// another value or one more, and what that is.
fn stored<'t>(n: Node<'t>, source: &str) -> Option<(Node<'t>, Option<Node<'t>>)> {
    let kind = n.kind();
    let first = n.child_by_field_name("left").or_else(|| n.named_child(0));
    let last = || n.named_child(n.named_child_count().checked_sub(1)?);
    // `errors << e`
    let appends = kind == "binary" && n.child(1).is_some_and(|o| o.kind() == "<<");
    // `type(self).failed = True` is read as the statement `type`.
    let odd = matches!(kind, "compound_assignment_expr" | "type_alias_statement");
    let to = if kind.contains("assignment") || odd || appends {
        first
    } else if ["update", "fix", "unary"].iter().any(|k| kind.contains(k)) {
        let whole = node_text(n, source);
        let steps = |o: &&str| whole.starts_with(*o) || whole.ends_with(*o);
        return first
            .filter(|_| ["++", "--"].iter().any(steps))
            .map(|to| (to, None));
    } else {
        // `failures.incrementAndGet()`: Java names the method alone.
        let c = callee(n)?;
        let name = words(tail(c, source)).last()?;
        let adds = words(ADDS).any(|w| w.eq_ignore_ascii_case(name));
        if !adds && !name.contains("ncrement") {
            return None;
        }
        let on = n.child_by_field_name("object");
        let on = on.or_else(|| n.child_by_field_name("receiver"));
        on.or_else(|| c.named_child(0))
    };
    let to = unwrap_list(to?);
    Some((to, last().filter(|v| v.id() != to.id())))
}

/// Where in the file a part of its text is.
fn place(part: &str, source: &str) -> usize {
    part.as_ptr() as usize - source.as_ptr() as usize
}

/// `this.failed`: the field.
fn last_part(to: &str) -> &str {
    let part = to.contains(['.', ',']).then(|| words(to).last()).flatten();
    part.unwrap_or(to.trim())
}

/// `(e) => errors.push(e)`, `(e) => { error = e; }`: the variable.
fn keeps<'t>(handler: Node<'t>, source: &'t str) -> Option<&'t str> {
    let mut n = handler.child_by_field_name("body")?;
    while matches!(n.kind(), "statement_block" | "expression_statement") {
        let [only] = named(n)[..] else { return None };
        n = only;
    }
    let to = match n.kind() {
        "assignment_expression" => n.child_by_field_name("left")?,
        "call_expression" => callee(n)?.child_by_field_name("object")?,
        _ => return None,
    };
    let name = (to.kind() == "identifier").then(|| node_text(to, source))?;
    let stores = n.kind() != "call_expression" || tail(callee(n)?, source).ends_with(".push");
    stores.then_some(name)
}

/// Notes that the failure of the promise at `chain` goes to `handler`.
fn rejection<'t>(
    chain: Node<'t>,
    handler: Node<'t>,
    unread: bool,
    r: &Reader<'t, '_>,
    f: &mut Found<'t>,
) {
    let code = span(chain);
    let around = |of: &HashMap<&str, Vec<Span>>, name: &str| {
        of.get(name).is_some_and(|of| {
            (of.iter().take(64)).any(|(from, to)| *from <= code.0 && code.1 <= *to)
        })
    };
    let names = rejected::Names {
        is_parameter: &|name| around(&f.parameters, name),
        settles: &|name| around(&f.settles, name),
    };
    let handlers = &r.helpers.handlers;
    let Some(does) = handlers.takes(handler, r.source, unread, &names) else {
        return;
    };
    let ends = ending(chain, r.source);
    let handler = rejected::bare(handler);
    if rejected::written(handler) {
        guard(code, handler, r, f);
        if let Some(g) = f.guarded.last_mut() {
            g.does = Some(does);
            g.keeps = keeps(handler, r.source);
            g.ends = ends;
        }
        return;
    }
    let asserts = does == Does::Unread
        && short(handler, r.source).is_some_and(|name| r.helpers.is_asserting_call(name));
    f.guarded.push(Guarded {
        code,
        handler: (handler.start_byte(), handler.start_byte()),
        error: None,
        errors: Vec::new(),
        to: None,
        ended: false,
        any: false,
        types: None,
        does: Some(if asserts { Does::HandsOn } else { does }),
        by: span(handler),
        keeps: None,
        held: None,
        ends,
    });
}

impl Found<'_> {
    /// Where a variable is read, and not only to log it, from `from` to `to`.
    /// Of very many places, the first.
    fn reads(&self, name: &str, from: usize, to: usize) -> impl Iterator<Item = usize> {
        let at = self.uses.get(name).map_or(&[][..], |at| at);
        let at = &at[at.partition_point(|p| *p < from)..];
        let at = at.iter().copied().take_while(move |p| *p < to);
        at.filter(|p| !self.targets.contains(p)).take(256)
    }

    /// Whether a variable of the test is named where it is declared, and once
    /// more.
    fn names_twice(&self, name: &str) -> bool {
        self.held.contains_key(name) && self.leaves.get(name).is_some_and(|at| at.len() == 2)
    }

    /// `const p = check(2); await p.catch(noop);`, `await run().catch(noop)`:
    /// what the variable holds is dropped as well, when nothing else uses it.
    fn resolve_held(&mut self, source: &str) {
        for g in self.guarded.iter_mut().filter(|g| g.does.is_some()) {
            let code = source.get(g.code.0..g.code.1).unwrap_or("");
            let name = code.split('(').next().unwrap_or(code);
            if let Some(Some(value)) = self.held.get(name)
                && self.leaves.get(name).is_some_and(|at| at.len() == 2)
            {
                g.held = Some(*value);
            }
        }
    }
}

/// Notes that a failure in `code` ends up in `handler`.
fn guard<'t>(code: Span, handler: Node<'t>, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let error = r.caught(handler);
    f.caught.extend(error.map(|e| e.start_byte()));
    // Kotlin's `try` is an expression: `false` at the end of the handler is
    // what the reader of its value sees.
    if r.family == Family::Kotlin
        && let Some(last) = named(handler).last().map(|l| {
            named(*l)
                .last()
                .copied()
                .filter(|_| l.child_count() > 0)
                .unwrap_or(*l)
        })
        && matches!(short(last, r.source), Some("true" | "false" | "null"))
    {
        f.results.push(last.start_byte());
    }
    f.guarded.push(Guarded {
        code,
        handler: span(handler),
        error: error.map(|e| node_text(e, r.source)),
        errors: Vec::new(),
        to: None,
        ended: false,
        any: r.settles_for_any(handler),
        types: r.handler_types(handler),
        does: None,
        by: span(handler),
        keeps: None,
        held: None,
        ends: None,
    });
}

/// The parts of a `try`: its code, and the first handler that receives a
/// failed assertion.
fn guarded_try<'t>(n: Node<'t>, r: &Reader<'t, '_>, f: &mut Found<'t>) {
    let parts = named(n);
    let handler = parts.iter().find(|c| {
        matches!(
            c.kind(),
            "except_clause" | "catch_clause" | "catch_block" | "rescue"
        ) && r.catches_assertions(r.handler_types(**c))
            // `catch (Exception e) when (…)` may let it through.
            && !named(**c).iter().any(|k| k.kind() == "catch_filter_clause")
    });
    let Some(handler) = handler else {
        return;
    };
    match n.child_by_field_name("body") {
        Some(body) => guard(span(body), *handler, r, f),
        // Ruby and Kotlin: whatever comes before the first handler.
        None => {
            for c in parts.iter().take_while(|c| {
                !matches!(
                    c.kind(),
                    "rescue" | "ensure" | "else" | "catch_block" | "finally_block"
                )
            }) {
                guard(span(*c), *handler, r, f);
            }
        }
    }
}

/// A named function's declaration, in any grammar.
pub(super) fn is_function(kind: &str) -> bool {
    matches!(
        kind,
        "function_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_item"
            | "local_function_statement"
            | "method_declaration"
            | "method_definition"
            | "method"
    )
}

fn is_catch_unwind(n: Node<'_>, source: &str) -> bool {
    n.kind() == "call_expression"
        && callee(n).is_some_and(|c| tail(c, source).ends_with("catch_unwind"))
}

/// Go wraps both sides of an assignment in lists.
fn unwrap_list(n: Node<'_>) -> Node<'_> {
    if n.kind() == "expression_list" && n.named_child_count() == 1 {
        return n.named_child(0).unwrap_or(n);
    }
    n
}

pub(super) fn is_closure(n: Node<'_>, source: &str) -> bool {
    match n.kind() {
        "arrow_function"
        | "function_expression"
        | "function"
        | "lambda"
        | "closure_expression"
        | "func_literal"
        | "lambda_expression"
        | "anonymous_method_expression"
        | "lambda_literal"
        | "anonymous_function" => n.is_named(),
        // Ruby's `lambda { … }` and `proc { … }`.
        "call" => {
            n.child_by_field_name("block").is_some()
                && n.child_by_field_name("receiver").is_none()
                && n.child_by_field_name("method")
                    .is_some_and(|m| matches!(node_text(m, source), "lambda" | "proc"))
        }
        _ => false,
    }
}

/// Whether each decorator of a function is one of Hypothesis', which make
/// another function of it and call none: `@given(…) def check(n): …` within a
/// test runs where the test calls `check()`.
fn only_gives_inputs(n: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let all = named(n);
    let mut all = all.iter().filter(|c| c.kind() == "decorator").peekable();
    all.peek().is_some()
        && all.all(|d| {
            let f = d.named_child(0).map(|e| callee(e).unwrap_or(e));
            f.is_some_and(|f| {
                let name = node_text(f, source);
                crate::dataflow::py_names::canonical(&helpers.py_names, name, f.start_byte())
                    .starts_with("hypothesis.")
            })
        })
}

/// The name of the function `n` declares, or of the variable it binds to a
/// closure, when only a later use of that name could run it.
fn declares_function<'t>(n: Node<'t>, at: At, r: &Reader<'t, '_>) -> Option<&'t str> {
    let source = r.source;
    let name = match n.kind() {
        "function_definition"
        | "function_declaration"
        | "generator_function_declaration"
        | "function_item"
        | "local_function_statement"
            if !at.in_class && !at.decorated =>
        {
            n.child_by_field_name("name")?
        }
        "variable_declarator"
        | "assignment"
        | "let_declaration"
        | "short_var_declaration"
        | "var_spec"
        | "property_declaration"
            if !at.in_class =>
        {
            let value = unwrap_list(*named(n).last()?);
            if !is_closure(value, source) {
                return None;
            }
            let bound = n
                .child_by_field_name("name")
                .or_else(|| n.child_by_field_name("left"))
                .or_else(|| n.child_by_field_name("pattern"))
                .or_else(|| {
                    named(n)
                        .into_iter()
                        .find(|c| c.kind() == "variable_declaration")
                        .and_then(|d| d.named_child(0))
                })?;
            unwrap_list(bound)
        }
        _ => return None,
    };
    (name.kind() == "identifier").then(|| node_text(name, source))
}
