//! Test declarations, shared by the analyzers and the data-flow pass.
//!
//! One place decides what declares a test, so a test the analyzer counts is
//! the same test the data-flow pass reads, and a new syntax is learnt once.
//! Each language maps its own spelling onto [`TestKind`]: plain, over a table
//! of cases, focused (its siblings stop running), skipped, or a placeholder.

use super::node_text;
use crate::model::TestKind;
use tree_sitter::Node;

/// What a JS/TS call such as `test.only.each(table)("name", fn)` declares.
#[derive(Debug, Clone)]
pub struct JsDeclaration<'a> {
    /// The name of the project's own test function it was declared with
    /// (`import { test } from './utils'`), which may do the asserting.
    pub wrapper: Option<String>,
    /// The call, as written, with whitespace removed (`test.only.each`).
    pub callee: String,
    /// A `describe` block rather than a single test.
    pub suite: bool,
    pub kind: TestKind,
    /// Declared over a table (`.each`): the body's parameters are row
    /// values, never a completion callback.
    pub table: bool,
    /// The display name: the first argument, unquoted.
    pub name: String,
    /// The function that runs: the first function-typed argument after
    /// the name, so a Vitest options object or a trailing Jest timeout is
    /// never taken for the body. `None` for `test.todo("…")`.
    pub body: Option<Node<'a>>,
}

impl JsDeclaration<'_> {
    /// Runs when the suite runs (not skipped, not a placeholder).
    pub fn active(&self) -> bool {
        !matches!(self.kind, TestKind::Skipped | TestKind::Todo)
    }
}

/// The dotted parts of `a.b.c`, or `None` for anything but identifiers and
/// plain property accesses.
pub(super) fn member_parts(node: Node<'_>, source: &str) -> Option<Vec<String>> {
    // Down the chain of objects to its root, collecting the properties
    // last-first; no recursion, however long the chain.
    let mut props = Vec::new();
    let mut cur = node;
    loop {
        match cur.kind() {
            "identifier" => {
                props.push(node_text(cur, source).trim().to_string());
                props.reverse();
                return Some(props);
            }
            "member_expression" => {
                let obj = cur.child_by_field_name("object")?;
                let prop = cur.child_by_field_name("property")?;
                props.push(node_text(prop, source).trim().to_string());
                cur = obj;
            }
            _ => return None,
        }
    }
}

/// What a call of `callee` is a call of: [`member_parts`], through
/// parentheses and `it["skip"]`. `(ci ? it : it.skip)` is `it`: whether it
/// runs is for the run to say, as with `it.skipIf(ci)`.
pub(super) fn callee_parts(callee: Node<'_>, source: &str) -> Option<Vec<String>> {
    fn inner(mut n: Node<'_>) -> Option<Node<'_>> {
        while n.kind() == "parenthesized_expression" {
            n = n.named_child(0)?;
        }
        Some(n)
    }
    let chain = |n: Node<'_>| {
        let mut props = Vec::new();
        let mut cur = inner(n)?;
        while cur.kind() == "subscript_expression" {
            let key = cur.child_by_field_name("index")?;
            if key.kind() != "string" {
                return None;
            }
            props.push(js_name_text(key, source));
            cur = cur.child_by_field_name("object")?;
        }
        let mut parts = member_parts(cur, source)?;
        parts.extend(props.into_iter().rev());
        Some(parts)
    };
    let callee = inner(callee)?;
    if callee.kind() != "ternary_expression" {
        return chain(callee);
    }
    let one = chain(callee.child_by_field_name("consequence")?)?;
    let other = chain(callee.child_by_field_name("alternative")?)?;
    let stops = |parts: &[String]| {
        let mut parts = parts.iter();
        parts.any(|p| p == "todo" || crate::packs::is_skip("javascript", &format!(".{p}")))
    };
    let same = one.first() == other.first();
    same.then(|| if stops(&one) { other } else { one })
}

/// Whether a test has the name of a step before or after the others:
/// `teardown`, `setup fixtures`.
fn prepares(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["set up", "tear down", "clean up"].iter().any(|step| {
        let rest = name.strip_prefix(step);
        let rest = rest.or_else(|| name.strip_prefix(&step.replace(' ', "")));
        rest.is_some_and(|r| r.is_empty() || r.starts_with(' '))
    })
}

/// Classifies a call expression as a JS/TS test or suite declaration.
///
/// `file` holds the root names the file binds itself (`function test()`),
/// whose calls are ordinary calls.
pub fn js_declaration<'a>(
    call: Node<'a>,
    source: &str,
    file: &JsFile,
) -> Option<JsDeclaration<'a>> {
    if call.kind() != "call_expression" {
        return None;
    }
    let callee = call.child_by_field_name("function")?;
    let makes =
        |n: Node<'_>| n.kind() == "identifier" && file.makers.contains(node_text(n, source).trim());
    if makes(callee) {
        return None;
    }
    // `test.each(table)(name, fn)` and `test.each`table`(name, fn)`: the
    // callee is itself a call whose callee ends in `.each`.
    // `test.skipIf(cond)(name, fn)` and `test.runIf(cond)(...)` run
    // conditionally, so they declare a test that may run.
    let mut never = false;
    let made = callee.child_by_field_name("function");
    let made = made.filter(|f| callee.kind() == "call_expression" && makes(*f));
    let (parts, each) = if let Some(maker) = made {
        // `itIf(cond)(name, fn)`: see [`JsFile::makers`].
        (member_parts(maker, source)?, false)
    } else if callee.kind() == "call_expression" {
        let inner = callee.child_by_field_name("function")?;
        let mut parts = member_parts(inner, source)?;
        if parts.len() < 2 {
            return None;
        }
        let each = match parts.last().map(String::as_str) {
            Some("each" | "for") => {
                // Without a row there is no test.
                never = callee
                    .child_by_field_name("arguments")
                    .filter(|a| a.kind() == "arguments")
                    .and_then(|a| {
                        a.named_children(&mut a.walk())
                            .find(|c| c.kind() != "comment")
                    })
                    .is_some_and(|t| super::idle::holds_nothing(t, source, &file.empty_tables));
                true
            }
            Some(m @ ("skipIf" | "runIf")) => {
                // A literal condition is no condition.
                never = callee
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                    .is_some_and(|c| c.kind() == if m == "skipIf" { "true" } else { "false" });
                false
            }
            _ => return None,
        };
        parts.pop();
        (parts, each)
    } else {
        (callee_parts(callee, source)?, false)
    };
    let (written, _) = parts.split_first()?;
    if file.shadows(written) {
        return None;
    }
    let plain = file.of_runner(&parts);
    let (first, modifiers) = plain.as_deref().unwrap_or(&parts).split_first()?;
    // `const it2 = test.extend({ … })`, `import { test as it2 }`,
    // `const later = it.skip`.
    let mut path = file.aliases.get(first).unwrap_or(first).split('.');
    let root = &path.next()?.to_string();
    let modifiers: Vec<String> = path
        .map(str::to_string)
        .chain(modifiers.iter().cloned())
        .collect();
    // The project's own `test` (Playwright's and Vitest's extended ones are
    // imported from a fixtures file) declares a test when called like one.
    let own_import = file.imported.contains(written);
    // Skipping and focusing roots (`xit`, `fdescribe`) come from the
    // framework packs (see [`crate::packs`]).
    let root_skips = crate::packs::is_skip("javascript", root);
    let root_focus = !root_skips && crate::packs::is_focus("javascript", root);
    let base = DECLARATION_ROOTS.contains(&root.as_str());
    if !(base || root_skips || root_focus)
        || file.bound_locally(call, written)
        || (own_import && !base)
    {
        return None;
    }
    // Prefixed roots (`fit`, `xit`) are also common function names
    // (`fit(data)`), so they declare a test only with a function body.
    let (mut suite, mut skip, mut focus, prefixed) = if base {
        (
            matches!(root.as_str(), "describe" | "context" | "suite"),
            false,
            false,
            false,
        )
    } else {
        let lower = root.to_ascii_lowercase();
        let suite = ["describe", "context", "suite"]
            .iter()
            .any(|s| lower.ends_with(s));
        (suite, root_skips, root_focus, true)
    };
    skip |= never;
    let mut todo = false;
    for (i, m) in modifiers.iter().enumerate() {
        let dotted = format!(".{m}");
        match m.as_str() {
            _ if crate::packs::is_skip("javascript", &dotted) => skip = true,
            _ if crate::packs::is_focus("javascript", &dotted) => focus = true,
            "todo" => todo = true,
            "ignore" if written == "Deno" => skip = true,
            // Playwright's `test.describe(...)` and its modes.
            "describe" if i == 0 && root == "test" => suite = true,
            "serial" | "parallel" if suite => {}
            "concurrent" | "failing" | "sequential" | "fails" | "fail" | "slow" => {}
            // `test.each(table)` alone is the inner call of a table test,
            // and anything else (`it.foo(...)`) is not a declaration.
            _ => return None,
        }
    }
    let args = call.child_by_field_name("arguments")?;
    let mut w = args.walk();
    let named: Vec<Node<'a>> = args.named_children(&mut w).collect();
    // `test("x", { skip: true }, () => { … })` (node:test, Vitest).
    skip |= base
        && named
            .iter()
            .skip(1)
            .filter(|n| n.kind() == "object")
            .any(|o| js_option_skips(*o, source));
    // A name for something of the project (`context.todo("milk")`).
    if suite && todo && file.owned.contains(written) {
        let function = |n: &Node<'_>| n.kind().contains("function");
        if !named.iter().any(function) {
            return None;
        }
    }
    focus |= base
        && file.vitest
        && (named.iter().skip(1).filter(|n| n.kind() == "object"))
            .any(|o| js_option(*o, source, &["only"], |v| v.kind() == "true"));
    let kind = if todo {
        TestKind::Todo
    } else if skip {
        TestKind::Skipped
    } else if focus {
        TestKind::Focused
    } else if each {
        TestKind::Parameterised
    } else {
        TestKind::Normal
    };

    // `Deno.test({ name: "…", fn })`, `Deno.test(function adds() { … })`.
    if written == "Deno"
        && let Some(of) = named.first()
    {
        let value = |key: &str| {
            let mut w = of.walk();
            let of = of.named_children(&mut w).find(|p| {
                p.child_by_field_name("key")
                    .or_else(|| p.child_by_field_name("name"))
                    .is_some_and(|k| node_text(k, source) == key)
            })?;
            Some(of.child_by_field_name("value").unwrap_or(of))
        };
        let (name, body) = match of.kind() {
            "object" => (value("name"), value("fn")),
            "function_expression" => (of.child_by_field_name("name"), Some(*of)),
            _ => (None, None),
        };
        if let (Some(name), Some(body)) = (name, body) {
            let ignored =
                of.kind() == "object" && value("ignore").is_some_and(|v| v.kind() == "true");
            return Some(JsDeclaration {
                wrapper: None,
                callee: parts.join("."),
                suite: false,
                kind: if ignored { TestKind::Skipped } else { kind },
                table: false,
                name: js_name_text(name, source),
                body: Some(body),
            });
        }
    }

    // A name is text, never a table or a number: `fit([1, 2, 3])` is a
    // call to some `fit`, not a test.
    if named.first().is_some_and(|n| {
        matches!(
            n.kind(),
            "array" | "object" | "number" | "arrow_function" | "function_expression" | "function"
        )
    }) {
        return None;
    }
    let name = named
        .first()
        .map(|n| js_name_text(*n, source))
        .unwrap_or_else(|| "<unnamed test>".to_string());
    let is_fn = |n: &Node<'_>| {
        matches!(
            n.kind(),
            "arrow_function" | "function_expression" | "function" | "generator_function"
        )
    };
    // Angular's `it("x", fakeAsync(() => { … }))` runs the function it wraps.
    let wrapped = |n: &Node<'a>| {
        let mut n = *n;
        while n.kind() == "call_expression"
            && n.child_by_field_name("function").is_some_and(|f| {
                matches!(
                    node_text(f, source).trim(),
                    "fakeAsync" | "waitForAsync" | "async" | "inject" | "co.wrap" | "sinonTest"
                )
            })
            && let Some(last) = n.child_by_field_name("arguments").and_then(|a| {
                let mut w = a.walk();
                a.named_children(&mut w).filter(|c| !c.is_extra()).last()
            })
        {
            n = last;
        }
        n
    };
    let function = named.iter().skip(1).map(wrapped).find(is_fn);
    // Playwright's `test.skip(isMobile, "reason")` skips the tests around it
    // when the condition holds. It declares none.
    if skip && !suite && function.is_none() && base && is_js_condition(&named, source) {
        return None;
    }
    // Prefixed roots, and suites (`context`, `suite` are common names
    // too), declare something only with a function to run. `describe.todo("x")`
    // says itself that it has none.
    if (prefixed || suite && !todo || own_import) && function.is_none() {
        return None;
    }
    // `it("x", checkAdd)` and `it("x", { timeout }, checkAdd)`: a function
    // passed by name, before any arguments it is given (AVA's
    // `test(title, macro, input, expected)`).
    let body = function.or_else(|| {
        named
            .iter()
            .skip(1)
            .find(|n| n.kind() == "identifier")
            .copied()
    });
    let callee_text: String = node_text(callee, source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let callee_text = if each {
        // Drop the table from `test.each([...])` for messages.
        callee_text
            .split_once("each")
            .map(|(head, _)| format!("{head}each"))
            .unwrap_or(callee_text)
    } else {
        callee_text
    };
    Some(JsDeclaration {
        wrapper: own_import.then(|| written.to_string()),
        callee: callee_text,
        suite,
        kind,
        table: each,
        name,
        body,
    })
}

/// Whether the arguments of `test.skip(…)` are a condition, and perhaps a
/// reason, rather than a title. `true` is no condition.
fn is_js_condition(args: &[Node<'_>], source: &str) -> bool {
    let Some(first) = args.first() else {
        return false;
    };
    let is_text = |n: &Node<'_>| matches!(n.kind(), "string" | "template_string");
    match first.kind() {
        "false" => true,
        "unary_expression" => node_text(*first, source).starts_with('!'),
        "binary_expression" => first
            .child_by_field_name("operator")
            .is_some_and(|o| node_text(o, source) != "+"),
        "identifier" | "member_expression" | "call_expression" | "parenthesized_expression" => {
            args.get(1).is_some_and(is_text)
        }
        _ => false,
    }
}

/// `skip: true`, or `skip: "why"`, among a test's options.
fn js_option_skips(options: Node<'_>, source: &str) -> bool {
    // `ignore` is Deno's word for it.
    js_option(options, source, &["skip", "ignore"], |v| {
        v.kind() == "true" || (v.kind() == "string" && node_text(v, source).len() > 2)
    })
}

/// Whether one of a test's options, called one of `names`, `is` so.
fn js_option(
    options: Node<'_>,
    source: &str,
    names: &[&str],
    is: impl Fn(Node<'_>) -> bool,
) -> bool {
    let mut w = options.walk();
    options.named_children(&mut w).any(|p| {
        p.kind() == "pair"
            && p.child_by_field_name("key")
                .map(|k| node_text(k, source).trim_matches(['"', '\'']))
                .is_some_and(|k| names.contains(&k))
            && p.child_by_field_name("value").is_some_and(&is)
    })
}

/// The display text of a test name: a string literal unescaped (`"adds
/// \\"small\\""` is `adds "small"`), anything else as written.
fn js_name_text(node: Node<'_>, source: &str) -> String {
    let raw = node_text(node, source).trim();
    let quoted = matches!(node.kind(), "string" | "template_string")
        && raw.len() >= 2
        && !raw.contains("${");
    if !quoted {
        return raw
            .trim_matches(|c| c == '"' || c == '\'' || c == '`')
            .to_string();
    }
    // Strip one quote at each end without byte-slicing: an unterminated
    // literal can end in a multi-byte character (found by fuzzing).
    let quotes = ['"', '\'', '`'];
    let inner = raw.strip_prefix(quotes).unwrap_or(raw);
    let inner = inner.strip_suffix(quotes).unwrap_or(inner);
    let mut out = String::with_capacity(inner.len());
    let mut rest = inner;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let (c, len) = js_escape(&rest[at + 1..]);
        out.extend(c);
        rest = &rest[at + 1 + len..];
    }
    out + rest
}

/// What a backslash in a JavaScript string stands for with the text after it,
/// and how long that text is. `None` for one that joins two lines.
pub(crate) fn js_escape(after: &str) -> (Option<char>, usize) {
    let Some(c) = after.chars().next() else {
        return (Some('\\'), 0);
    };
    let digits = |from: usize, len: usize, radix: u32| {
        let of = after.get(from..from + len)?;
        let all = of.chars().all(|c| c.is_digit(radix));
        all.then(|| u32::from_str_radix(of, radix).ok()).flatten()
    };
    let code = match c {
        'x' => digits(1, 2, 16).map(|n| (n, 3)),
        'u' if after[1..].starts_with('{') => after
            .find('}')
            .and_then(|end| Some((digits(2, end.checked_sub(2)?, 16)?, end + 1))),
        'u' => digits(1, 4, 16).map(|high| {
            // Two halves of one character.
            let low = (after.get(5..7) == Some("\\u")).then(|| digits(7, 4, 16));
            match low.flatten() {
                Some(low)
                    if (0xD800..0xDC00).contains(&high) && (0xDC00..0xE000).contains(&low) =>
                {
                    (0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00), 11)
                }
                _ => (high, 5),
            }
        }),
        '0'..='7' => (1..=3)
            .rev()
            .find_map(|len| Some((digits(0, len, 8).filter(|n| *n < 256)?, len))),
        _ => None,
    };
    if let Some((n, len)) = code {
        return (Some(char::from_u32(n).unwrap_or('\u{fffd}')), len);
    }
    let of = match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'v' => '\u{b}',
        '\r' if after.starts_with("\r\n") => return (None, 2),
        '\n' | '\r' | '\u{2028}' | '\u{2029}' => return (None, c.len_utf8()),
        other => other,
    };
    (Some(of), c.len_utf8())
}

/// The modules that are, or have, a function that declares a test: a name for
/// the whole module declares one too (`const tape = require("tape");
/// tape("…", fn)`, `import * as nt from "node:test"; nt.test("…", fn)`).
const RUNNERS: &str = "node:test tape blue-tape tape-catch tape-promise/tape tap @tapjs/tap libtap \
     ava uvu qunit mocha vitest @jest/globals bun:test";

/// The same that no file has to import.
const GLOBAL_RUNNERS: &[&str] = &["Deno", "QUnit"];

/// The names a plain JS/TS test or suite declaration starts with; the
/// skipping and focusing ones (`xit`, `fdescribe`) are in the packs.
const DECLARATION_ROOTS: &[&str] = &["test", "it", "specify", "describe", "context", "suite"];

/// True for a name that can start a test or suite declaration: the plain
/// roots and the packs' skipping and focusing ones.
fn is_declaration_root(name: &str) -> bool {
    DECLARATION_ROOTS.contains(&name)
        || crate::packs::is_skip("javascript", name)
        || crate::packs::is_focus("javascript", name)
}

/// What a JS/TS file binds that decides which of its calls declare tests,
/// read once per file: the declaration roots it binds at the top level
/// (see [`js_shadowed_roots`]), and the functions and blocks that bind one
/// locally, as a parameter or a declaration in the block
/// (`const test = (x) => re.test(x); return test(s);`).
pub struct JsFile {
    shadowed: std::collections::BTreeSet<String>,
    /// Roots imported from a module of the project itself.
    imported: std::collections::BTreeSet<String>,
    /// Other names for a root: `const it2 = test.extend(…)`, and
    /// `import { test as it2 }` from any module.
    /// `const later = it.skip` is one for `it.skip`.
    aliases: std::collections::BTreeMap<String, String>,
    /// Those of them that are functions which give one: `const itIf = (c) =>
    /// c ? it : it.skip`.
    makers: std::collections::BTreeSet<String>,
    /// Roots that the file binds, anywhere, to something that is not of a
    /// test framework.
    owned: std::collections::BTreeSet<String>,
    /// What it calls a whole module of [`RUNNERS`], and whether that is tape
    /// or tap.
    runners: std::collections::BTreeMap<String, bool>,
    /// It imports Vitest, to which `{ only: true }` is `.only`. To node's
    /// runner it is nothing without `--test-only`.
    vitest: bool,
    /// Tables with nothing in them (see [`super::idle::empty_tables`]).
    empty_tables: std::collections::BTreeSet<String>,
    /// Root name → the byte ranges of the scopes binding it locally,
    /// outermost only, in order.
    local: std::collections::HashMap<String, Vec<(usize, usize)>>,
}

impl JsFile {
    pub fn new(root: Node<'_>, source: &str) -> Self {
        let mut local: std::collections::HashMap<String, Vec<(usize, usize)>> =
            std::collections::HashMap::new();
        let mut aliases = js_root_aliases(root, source);
        let runners = js_runners(root, source, &mut aliases);
        let makers = js_named_roots(root, source, &runners, &mut aliases);
        let mut owned = std::collections::BTreeSet::new();
        let mut bind = |name: &str, scope: Node<'_>| {
            let name = name.trim();
            if is_declaration_root(name) || aliases.contains_key(name) || runners.contains_key(name)
            {
                local
                    .entry(name.to_string())
                    .or_default()
                    .push((scope.start_byte(), scope.end_byte()));
            }
        };
        crate::walk::preorder(root, |p, _| {
            own_roots(p, source, &mut owned);
            match p.kind() {
                "statement_block" => {
                    let mut w = p.walk();
                    for item in p.named_children(&mut w) {
                        match item.kind() {
                            "function_declaration"
                            | "generator_function_declaration"
                            | "class_declaration" => {
                                if let Some(n) = item.child_by_field_name("name") {
                                    bind(node_text(n, source), p);
                                }
                            }
                            "lexical_declaration" | "variable_declaration" => {
                                let mut w2 = item.walk();
                                for d in item.named_children(&mut w2) {
                                    if d.kind() == "variable_declarator"
                                        && let Some(n) = d.child_by_field_name("name")
                                    {
                                        bind(node_text(n, source), p);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "arrow_function"
                | "function_expression"
                | "function"
                | "function_declaration"
                | "generator_function"
                | "generator_function_declaration"
                | "method_definition" => {
                    let params = p
                        .child_by_field_name("parameters")
                        .or_else(|| p.child_by_field_name("parameter"));
                    if let Some(params) = params {
                        let mut stack = vec![params];
                        while let Some(n) = stack.pop() {
                            if n.kind() == "identifier" {
                                bind(node_text(n, source), p);
                            }
                            let mut w = n.walk();
                            stack.extend(n.named_children(&mut w));
                        }
                    }
                }
                _ => {}
            }
            crate::walk::Visit::Descend
        });
        for ranges in local.values_mut() {
            *ranges = outermost(std::mem::take(ranges));
        }
        let (shadowed, imported) = js_shadowed_roots(root, source);
        JsFile {
            shadowed,
            imported,
            aliases,
            makers,
            owned,
            runners,
            vitest: source.contains("from \"vitest\"") || source.contains("from 'vitest'"),
            empty_tables: super::idle::empty_tables(root, source),
            local,
        }
    }

    /// `tap.test.skip` as `test.skip`, and `tape.skip` as that too, where the
    /// first name is a whole module of [`RUNNERS`].
    fn of_runner(&self, parts: &[String]) -> Option<Vec<String>> {
        let (first, rest) = parts.split_first()?;
        if !self.runners.contains_key(first) {
            return None;
        }
        let own = rest.first().is_some_and(|p| is_declaration_root(p));
        let test = (!own).then(|| "test".to_string());
        Some(test.into_iter().chain(rest.iter().cloned()).collect())
    }

    /// Whether a test is declared by what only this file calls a module of
    /// [`RUNNERS`] (`nt.test`, `tape`), and then whether that is tape or tap.
    pub fn by_module(&self, test: &JsDeclaration) -> Option<bool> {
        let first = test.callee.split('.').next()?;
        self.runners
            .get(first)
            .copied()
            .filter(|_| !is_declaration_root(first))
    }

    /// Whether a test is a hook where it checks nothing: tape has none, and
    /// `tape("teardown", (t) => { … })` is what stands for one.
    pub fn may_be_hook(&self, test: &JsDeclaration) -> bool {
        self.by_module(test) == Some(true) && prepares(&test.name)
    }

    /// Whether `name` is `test` or the like, under its own name or another.
    pub(super) fn is_test_root(&self, name: &str) -> bool {
        let root = self.aliases.get(name).map_or(name, String::as_str);
        let root = root.split('.').next().unwrap_or(root);
        matches!(root, "test" | "it") && !self.shadows(name)
    }

    /// True when the file binds the root `name` at the top level.
    pub fn shadows(&self, name: &str) -> bool {
        self.shadowed.contains(name)
    }

    /// True when a function or block enclosing `call` binds `name` itself.
    fn bound_locally(&self, call: Node<'_>, name: &str) -> bool {
        self.local
            .get(name)
            .is_some_and(|ranges| encloses(ranges, call, false))
    }
}

/// The ranges not inside another, in order. Syntax-tree ranges either
/// nest or are apart, so what remains is sorted and disjoint.
pub(crate) fn outermost(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // Outer first among those starting together.
    ranges.sort_by_key(|&(s, e)| (s, std::cmp::Reverse(e)));
    let mut out: Vec<(usize, usize)> = Vec::new();
    for r in ranges {
        if out.last().is_none_or(|last| r.1 > last.1) {
            out.push(r);
        }
    }
    out
}

/// True when one of `ranges` (as [`outermost`] leaves them) holds `n`;
/// with `strict`, not counting a range that is exactly `n`'s own.
pub(crate) fn encloses(ranges: &[(usize, usize)], n: Node<'_>, strict: bool) -> bool {
    let (s, e) = (n.start_byte(), n.end_byte());
    let i = ranges.partition_point(|r| r.0 <= s);
    i > 0 && {
        let r = ranges[i - 1];
        r.1 >= e && !(strict && r == (s, e))
    }
}

/// The names a file's top level gives to a base declaration root:
/// `const it2 = test.extend({ … })` (and what extends that in turn), and
/// `import { test as it2 } from …`.
fn js_root_aliases(root: Node<'_>, source: &str) -> std::collections::BTreeMap<String, String> {
    let mut out: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let item = if item.kind() == "export_statement" {
            item.child_by_field_name("declaration").unwrap_or(item)
        } else {
            item
        };
        match item.kind() {
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    let Some(name) = d
                        .child_by_field_name("name")
                        .filter(|n| n.kind() == "identifier")
                    else {
                        continue;
                    };
                    let extended = d
                        .child_by_field_name("value")
                        .filter(|v| v.kind() == "call_expression")
                        .and_then(|v| v.child_by_field_name("function"))
                        .and_then(|f| member_parts(f, source))
                        .filter(|p| p.len() == 2 && p[1] == "extend")
                        .and_then(|p| {
                            out.get(&p[0]).cloned().or_else(|| {
                                DECLARATION_ROOTS
                                    .contains(&p[0].as_str())
                                    .then(|| p[0].clone())
                            })
                        });
                    if let Some(of) = extended {
                        out.insert(node_text(name, source).trim().to_string(), of);
                    }
                }
            }
            "import_statement" => {
                for of in crate::dataflow::js_names::from_modules(item, source) {
                    // Playwright's setup and teardown projects (`import
                    // { test as setup }`) prepare a run; they are not
                    // tests and need no assertion.
                    let lower = of.local.to_ascii_lowercase();
                    let prepares = lower.contains("setup") || lower.contains("teardown");
                    let name = of.path.unwrap_or_default();
                    if DECLARATION_ROOTS.contains(&&*name) && name != of.local && !prepares {
                        out.insert(of.local.to_string(), name);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Adds to `aliases` the names that the top level gives to a root as it is,
/// or to a part of one: `const later = it.skip`, `const mk = ci ? it :
/// it.skip`. Gives back those that are functions which return one.
fn js_named_roots(
    root: Node<'_>,
    source: &str,
    runners: &std::collections::BTreeMap<String, bool>,
    aliases: &mut std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeSet<String> {
    let mut makers = std::collections::BTreeSet::new();
    // What a function does that does nothing else.
    fn given_back(f: Node<'_>) -> Option<Node<'_>> {
        let body = f.child_by_field_name("body")?;
        if body.kind() != "statement_block" {
            return Some(body);
        }
        let mut w = body.walk();
        let mut of = body.named_children(&mut w).filter(|n| !n.is_extra());
        let only = of.next().filter(|n| n.kind() == "return_statement")?;
        of.next().is_none().then(|| only.named_child(0)).flatten()
    }
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let mut found: Vec<(Node<'_>, Node<'_>, bool)> = Vec::new();
        match item.kind() {
            "function_declaration" => {
                if let (Some(name), Some(gives)) =
                    (item.child_by_field_name("name"), given_back(item))
                {
                    found.push((name, gives, true));
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    let (Some(name), Some(value)) = (
                        d.child_by_field_name("name"),
                        d.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    if name.kind() != "identifier" {
                        continue;
                    }
                    if value.kind() == "arrow_function" || value.kind() == "function_expression" {
                        found.extend(given_back(value).map(|v| (name, v, true)));
                    } else {
                        found.push((name, value, false));
                    }
                }
            }
            _ => {}
        }
        for (name, value, maker) in found {
            let Some(mut parts) = callee_parts(value, source) else {
                continue;
            };
            if runners.contains_key(&parts[0]) {
                parts.remove(0);
            }
            let Some(first) = parts.first_mut() else {
                continue;
            };
            if let Some(of) = aliases.get(first) {
                *first = of.clone();
            }
            let name = node_text(name, source).trim().to_string();
            let known = first.split('.').next().is_some_and(is_declaration_root);
            if known && *first != name {
                aliases.insert(name.clone(), parts.join("."));
                if maker {
                    makers.insert(name);
                }
            }
        }
    }
    makers
}

/// The roots that `node` binds, but for what it takes from a test framework.
fn own_roots(node: Node<'_>, source: &str, owned: &mut std::collections::BTreeSet<String>) {
    use crate::dataflow::js_names::{from_modules, of_modules};
    let (bound, of) = match node.kind() {
        "variable_declarator" => (
            node.child_by_field_name("name"),
            of_modules(node, source).unwrap_or_default(),
        ),
        "formal_parameters" => (Some(node), Vec::new()),
        "arrow_function" => (node.child_by_field_name("parameter"), Vec::new()),
        "import_statement" => (Some(node), from_modules(node, source)),
        _ => return,
    };
    let framework = |name: &str| {
        of.iter().any(|o| {
            let known = RUNNERS.split_whitespace().any(|r| r == o.spec);
            o.local == name && (known || o.spec.starts_with("@playwright/"))
        })
    };
    let mut open: Vec<Node<'_>> = bound.into_iter().collect();
    while let Some(n) = open.pop() {
        match n.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                let name = node_text(n, source).trim();
                if is_declaration_root(name) && !framework(name) {
                    owned.insert(name.to_string());
                }
            }
            // The name, and not what it is by default.
            "assignment_pattern" | "object_assignment_pattern" => {
                open.extend(n.child_by_field_name("left"));
            }
            "required_parameter" | "optional_parameter" => {
                open.extend(n.child_by_field_name("pattern"));
            }
            _ => {
                let mut w = n.walk();
                open.extend(n.named_children(&mut w));
            }
        }
    }
}

/// What a file calls a whole module of [`RUNNERS`]. A function that it takes
/// out of one under another name (`const { test: check } = require("node:test")`)
/// goes to `aliases`.
fn js_runners(
    root: Node<'_>,
    source: &str,
    aliases: &mut std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, bool> {
    let global = GLOBAL_RUNNERS.iter().map(|r| (r.to_string(), false));
    let mut out: std::collections::BTreeMap<String, bool> = global.collect();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        for of in crate::dataflow::js_names::from_modules(item, source) {
            let runner = RUNNERS.split_whitespace().any(|r| r == of.spec);
            match of.path.as_deref().filter(|_| runner) {
                Some("" | "default") => {
                    out.insert(of.local.to_string(), of.spec.contains("tap"));
                }
                Some(name) if name != of.local && DECLARATION_ROOTS.contains(&name) => {
                    aliases.insert(of.local.to_string(), name.to_string());
                }
                _ => {}
            }
        }
    }
    out
}

/// Declaration roots (`test`, `fit`, ...) that a file binds itself, at the
/// top level: first its own functions, whose calls are ordinary calls;
/// second the names it imports from a relative module, whose calls declare
/// a test only when written like one (`import { fit } from './model'`
/// against `import { test } from './fixtures'`). A binding inside a function
/// body shadows nothing outside it.
fn js_shadowed_roots(
    root: Node<'_>,
    source: &str,
) -> (
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
) {
    let mut own = std::collections::BTreeSet::new();
    let mut imported = std::collections::BTreeSet::new();
    let known = |n: Node<'_>| {
        let name = node_text(n, source).trim();
        is_declaration_root(name).then(|| name.to_string())
    };
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let item = if item.kind() == "export_statement" {
            item.child_by_field_name("declaration").unwrap_or(item)
        } else {
            item
        };
        match item.kind() {
            "function_declaration" | "generator_function_declaration" => {
                if let Some(n) = item.child_by_field_name("name") {
                    own.extend(known(n));
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    if d.kind() == "variable_declarator"
                        && let Some(n) = d.child_by_field_name("name")
                        && d.child_by_field_name("value").is_some_and(|v| {
                            matches!(
                                v.kind(),
                                "arrow_function" | "function_expression" | "function"
                            )
                        })
                    {
                        own.extend(known(n));
                    }
                }
            }
            "import_statement" => {
                for of in crate::dataflow::js_names::from_modules(item, source) {
                    let named = !matches!(of.path.as_deref(), Some("" | "default"));
                    if named && of.spec.starts_with(['.', '/']) && is_declaration_root(of.local) {
                        imported.insert(of.local.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    (own, imported)
}

/// True when `call` sits inside a skipped or placeholder suite
/// (`describe.skip`, `xdescribe`), whose tests never run.
///
/// `suites` are the file's [`js_inactive_suites`].
pub fn js_in_inactive_suite(call: Node<'_>, suites: &[(usize, usize)]) -> bool {
    encloses(suites, call, true)
}

/// The byte ranges of a file's skipped and placeholder suites, outermost
/// only, for [`js_in_inactive_suite`]: read once per file rather than
/// once per test and enclosing call.
pub fn js_inactive_suites(root: Node<'_>, source: &str, file: &JsFile) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    crate::walk::preorder(root, |n, _| {
        if n.kind() == "call_expression"
            && let Some(decl) = js_declaration(n, source, file)
            && decl.suite
            && !decl.active()
        {
            found.push((n.start_byte(), n.end_byte()));
        }
        crate::walk::Visit::Descend
    });
    outermost(found)
}

/// The kind of test a Rust attribute declares, if any.
///
/// `#[test]` and any `path::test` (`tokio::test`, `test_log::test`), with
/// or without arguments; `#[wasm_bindgen_test]`; and the table and property
/// runners `#[rstest]`, `#[test_case(...)]` and `#[quickcheck]`.
pub fn rust_test_attribute(attr: &str) -> Option<TestKind> {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    let inner = compact.strip_prefix("#[")?.strip_suffix(']')?;
    let path = inner.split(['(', '=']).next().unwrap_or(inner);
    match path.rsplit("::").next().unwrap_or(path) {
        "test" | "wasm_bindgen_test" | "gtest" => Some(TestKind::Normal),
        "rstest" | "test_case" | "quickcheck" => Some(TestKind::Parameterised),
        _ => None,
    }
}

/// How much of a Rust test its attributes leave out.
#[derive(Debug, PartialEq, Eq)]
pub enum RustIgnored {
    Nothing,
    /// Of the cases of an rstest test, so many, but not all.
    Cases(usize),
    All,
}

/// Reads `attrs`, those above a test from the last to the first. rstest gives
/// an attribute to the `#[case]` after it; what follows the last `#[case]`
/// is for all of them.
pub fn rust_ignored(attrs: &[String]) -> RustIgnored {
    let is_case = |a: &String| {
        let a = a.trim_start_matches("#[").trim_start();
        let a = a.strip_prefix("rstest::").unwrap_or(a);
        a.strip_prefix("case")
            .is_some_and(|r| r.trim_start().starts_with(['(', ':', ']']))
    };
    let (mut cases, mut left_out) = (0, 0);
    let mut counted = false;
    for a in attrs {
        if is_case(a) {
            cases += 1;
            counted = false;
        } else if rust_ignore_attribute(a) {
            if cases == 0 {
                return RustIgnored::All;
            }
            left_out += usize::from(!counted);
            counted = true;
        }
    }
    match left_out {
        0 => RustIgnored::Nothing,
        n if n == cases => RustIgnored::All,
        n => RustIgnored::Cases(n),
    }
}

/// True for `#[ignore]`, `#[ignore = "…"]` and `#[cfg_attr(cond, ignore)]`,
/// but not for `cfg_attr(miri, ignore)`: that is left out under an
/// interpreter that no ordinary run uses.
pub fn rust_ignore_attribute(attr: &str) -> bool {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    // `ignore` or `ignore = "…"`, by the names of the packs.
    let skips = |a: &str| {
        let name = a.split('=').next().unwrap_or(a);
        !name.contains(['(', '[', ',']) && crate::packs::is_skip("rust", name)
    };
    if compact
        .strip_prefix("#[")
        .and_then(|a| a.strip_suffix(']'))
        .is_some_and(skips)
    {
        return true;
    }
    let Some(args) = compact
        .strip_prefix("#[cfg_attr(")
        .and_then(|s| s.strip_suffix(")]"))
    else {
        return false;
    };
    // The attributes follow the predicate, separated at the top level.
    let mut depth = 0i32;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&args[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[start..]);
    parts.first() != Some(&"miri") && parts.iter().skip(1).any(|p| skips(p))
}

/// True when a framework pack names the annotation `a` (`@Disabled`,
/// `@org.junit.Ignore("why")`) as a skip, by its simple or qualified name.
pub fn annotation_skips(family: &str, a: &str) -> bool {
    let name = a.trim().trim_start_matches('@');
    let name = name.split('(').next().unwrap_or(name).trim();
    crate::packs::is_skip(family, name)
        || crate::packs::is_skip(family, name.rsplit('.').next().unwrap_or(name))
}

/// The annotations (`@Disabled`, `@Ignore("why")`) written on a Java or
/// Kotlin declaration's `modifiers`.
pub fn jvm_annotations(decl: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = decl.walk();
    for m in decl.children(&mut w).filter(|c| c.kind() == "modifiers") {
        let mut w2 = m.walk();
        for a in m.children(&mut w2) {
            if matches!(a.kind(), "marker_annotation" | "annotation") {
                out.push(node_text(a, source).trim().to_string());
            }
        }
    }
    out.extend(kotlin_detached_annotations(decl, source));
    out
}

/// The annotations the Kotlin grammar reads as an expression of their own
/// before `decl`: with a one-line `{ … }` member further on (or before),
/// `@Disabled("why")` above `class T {` becomes a sibling of the class, not
/// one of its modifiers.
pub fn kotlin_detached_annotations(decl: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Finding a sibling searches from the root, so look at the text first.
    if !source
        .get(..decl.start_byte())
        .is_some_and(|before| before.trim_end().ends_with([')', '/']))
    {
        return out;
    }
    let mut before = decl.prev_named_sibling();
    while let Some(b) = before {
        if b.kind().contains("comment") {
            before = b.prev_named_sibling();
            continue;
        }
        let mut found = Vec::new();
        let mut inner = Some(b);
        // `@Tag("a")` over `@Disabled("b")` nests the second in the first.
        while let Some(e) = inner.filter(|e| e.kind() == "annotated_expression") {
            let mut w = e.walk();
            inner = None;
            for c in e.named_children(&mut w) {
                if c.kind() == "annotation" {
                    found.push(node_text(c, source).trim().to_string());
                } else if !c.kind().contains("comment") {
                    inner = Some(c);
                }
            }
        }
        // `@A("why")` leaves its arguments behind as `("why")`; anything
        // else is an expression that the annotations belong to.
        if found.is_empty() || inner.is_some_and(|e| e.kind() != "parenthesized_expression") {
            break;
        }
        out.extend(found);
        before = b.prev_named_sibling();
    }
    out
}

/// The skip annotation on a class enclosing `member` (`@Disabled` on a
/// JUnit 5 class, `@Ignore` on a JUnit 4 one), which skips every test the
/// class declares, as if each carried it. `family` is the pack family
/// (`java`, `kotlin`). Memoized in `links`, so nested classes are read
/// once each.
pub fn jvm_enclosing_class_skip<'t>(
    member: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
    family: &str,
) -> Option<String> {
    let skips = |n: Node<'_>| -> Option<String> {
        // `@Tag("a") @Disabled class T { … }` that the Kotlin grammar reads
        // as an annotated expression: the class is inside it.
        if n.kind() == "annotated_expression" {
            let mut w = n.walk();
            return n
                .named_children(&mut w)
                .filter(|c| c.kind() == "annotation")
                .map(|a| node_text(a, source).trim().to_string())
                .find(|a| annotation_skips(family, a));
        }
        if !matches!(
            n.kind(),
            "class_declaration" | "object_declaration" | "enum_declaration"
        ) {
            return None;
        }
        jvm_annotations(n, source)
            .into_iter()
            .find(|a| annotation_skips(family, a))
    };
    links
        .nearest(crate::walk::fact::JVM_SKIPPED_CLASS, member, |p| {
            skips(p).is_some()
        })
        .and_then(skips)
}

/// A JUnit 3 test: a public, non-static `void testX()` without parameters
/// in a class that `extends TestCase` (JUnit 3 finds tests by that name and
/// shape, not by an annotation).
pub fn java_junit3_test(method: Node<'_>, source: &str) -> bool {
    if method.kind() != "method_declaration" {
        return false;
    }
    let Some(name) = method.child_by_field_name("name") else {
        return false;
    };
    if !node_text(name, source).trim().starts_with("test") {
        return false;
    }
    if !method
        .child_by_field_name("type")
        .is_some_and(|t| t.kind() == "void_type")
    {
        return false;
    }
    if method
        .child_by_field_name("parameters")
        .is_none_or(|p| p.named_child_count() != 0)
    {
        return false;
    }
    let modifiers = {
        let mut w = method.walk();
        method
            .children(&mut w)
            .find(|c| c.kind() == "modifiers")
            .map(|m| node_text(m, source).to_string())
            .unwrap_or_default()
    };
    let words: Vec<&str> = modifiers
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if !words.contains(&"public") || words.contains(&"static") || words.contains(&"abstract") {
        return false;
    }
    // The class that declares it, directly (not an anonymous class in it).
    let Some(class) = method
        .parent()
        .filter(|b| b.kind() == "class_body")
        .and_then(|b| b.parent())
        .filter(|c| c.kind() == "class_declaration")
    else {
        return false;
    };
    class.child_by_field_name("superclass").is_some_and(|s| {
        let t = node_text(s, source);
        let t = t.trim().trim_start_matches("extends").trim();
        let t = t.split('<').next().unwrap_or(t).trim();
        t.rsplit('.').next().unwrap_or(t) == "TestCase"
    })
}

/// The kind of test a Java annotation declares, if any, by its simple name
/// (`@org.junit.jupiter.api.Test` is `Test`). TestNG's
/// `@Test(enabled = false)` declares a skipped test.
pub fn java_test_annotation(annotation: &str) -> Option<TestKind> {
    let a = annotation.trim().trim_start_matches('@');
    let (path, args) = match a.split_once('(') {
        Some((p, rest)) => (p.trim(), rest),
        None => (a, ""),
    };
    match path.rsplit('.').next().unwrap_or(path) {
        "Test" => {
            // Read the attributes outside string literals, so a description
            // that mentions `enabled=false` disables nothing.
            let mut compact = String::new();
            let mut in_str = false;
            let mut escaped = false;
            for c in args.chars() {
                if in_str {
                    match (escaped, c) {
                        (true, _) => escaped = false,
                        (false, '\\') => escaped = true,
                        (false, '"') => in_str = false,
                        _ => {}
                    }
                } else if c == '"' {
                    in_str = true;
                    compact.push_str("\"\"");
                } else if !c.is_whitespace() {
                    compact.push(c);
                }
            }
            let disabled = ["enabled=false", "enabled=Boolean.FALSE"]
                .iter()
                .any(|attr| {
                    compact.match_indices(attr).any(|(i, m)| {
                        (i == 0 || compact[..i].ends_with(','))
                            && compact[i + m.len()..].starts_with([',', ')'])
                    })
                });
            if disabled {
                Some(TestKind::Skipped)
            } else {
                Some(TestKind::Normal)
            }
        }
        "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate" | "Property" => {
            Some(TestKind::Parameterised)
        }
        _ => None,
    }
}

/// Whether a type, written without spaces, is that of a test's handle:
/// `*testing.T`, `testing.TB`, by whatever name the file imports the package.
/// Not `*testing.B`: what fails in a benchmark, also in one that a test runs
/// with `testing.Benchmark`, fails no test.
pub(crate) fn is_go_handle_type(ty: &str, source: &str) -> bool {
    let (pointer, ty) = match ty.strip_prefix('*') {
        Some(ty) => (true, ty),
        None => (false, ty),
    };
    // `import . "testing"`
    let (package, name) = ty.split_once('.').unwrap_or((".", ty));
    let is = match name {
        "T" | "F" => pointer,
        "TB" => !pointer,
        _ => false,
    };
    is && (package == "testing" || go_testing_alias(package, source))
}

/// Whether a Go file imports `testing` by this name.
fn go_testing_alias(name: &str, source: &str) -> bool {
    let known = GO_ALIASES.with_borrow(|k| {
        let k = k.as_ref()?;
        (k.0 == source_id(source)).then(|| k.1.iter().any(|a| a == name))
    });
    known.unwrap_or_else(|| go_testing_aliases(source).contains(&name))
}

/// The names by which a Go file imports `testing`. Nothing but imports and
/// comments stands before the first declaration, so no more is read.
fn go_testing_aliases(source: &str) -> Vec<&str> {
    let ends = |l: &str| {
        ["func ", "type ", "var ", "const "]
            .iter()
            .any(|w| l.starts_with(w))
    };
    source
        .lines()
        .take_while(|l| !ends(l))
        .inspect(|_| _ = crate::walk::count(1))
        .filter_map(|l| {
            let name = l.split_once("\"testing\"")?.0.trim();
            let name = name.strip_prefix("import").unwrap_or(name).trim_start();
            Some(name.strip_prefix('(').unwrap_or(name).trim())
        })
        .filter(|name| !name.is_empty())
        .collect()
}

fn source_id(source: &str) -> (usize, usize) {
    (source.as_ptr() as usize, source.len())
}

type KnownAliases = Option<((usize, usize), Vec<String>)>;

thread_local! {
    static GO_ALIASES: std::cell::RefCell<KnownAliases> = const { std::cell::RefCell::new(None) };
    /// The handles of its functions, by where these are, while the aliases of
    /// their file are known.
    static GO_HANDLES: std::cell::RefCell<KnownHandles> = std::cell::RefCell::default();
}

type KnownHandles = std::collections::HashMap<(usize, usize, u16), Vec<String>>;

/// While this lives, the names that a Go file has for `testing` are read once,
/// not for each parameter in it, and the handles of a function once and not
/// for each that asks. It borrows the text, so no other can take its place.
pub(crate) struct GoAliases<'s>(
    KnownAliases,
    KnownHandles,
    std::marker::PhantomData<&'s str>,
);

impl<'s> GoAliases<'s> {
    pub(crate) fn of(source: &'s str) -> Self {
        let names = go_testing_aliases(source);
        let own = (
            source_id(source),
            names.into_iter().map(str::to_string).collect(),
        );
        Self(
            GO_ALIASES.replace(Some(own)),
            GO_HANDLES.take(),
            std::marker::PhantomData,
        )
    }
}

impl Drop for GoAliases<'_> {
    fn drop(&mut self) {
        GO_ALIASES.set(self.0.take());
        GO_HANDLES.set(std::mem::take(&mut self.1));
    }
}

/// Whether `go test` takes a function for a test, by its name and by what it
/// is given: the handle and nothing else. `TestStore(t, NewMem())` of a suite
/// that several packages run is a helper of the tests that call it. A method
/// is run by a library, as a suite's are.
pub(crate) fn is_go_test(func: Node<'_>, name: &str, source: &str) -> bool {
    let only = func.child_by_field_name("parameters").and_then(|list| {
        let mut w = list.walk();
        let mut all = list
            .named_children(&mut w)
            .filter(|p| p.kind() != "comment");
        let one = all.next().filter(|_| all.next().is_none())?;
        let mut w = one.walk();
        let names = one.children_by_field_name("name", &mut w).count();
        one.child_by_field_name("type").filter(|_| names < 2)
    });
    // `Testthing`, which `go test` passes over, is one that was meant to run.
    name.starts_with("Test")
        && only.is_some_and(|ty| {
            let ty = node_text(ty, source);
            let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
            ty.ends_with('T') && is_go_handle_type(&ty, source)
        })
}

/// Names bound to a type of [`is_go_handle_type`] anywhere in a Go function,
/// its own parameter and those of subtest closures (`t.Run(..., func(st
/// *testing.T) {...})`).
pub fn go_testing_names(func: Node<'_>, source: &str) -> Vec<String> {
    let (known, aliased) = GO_ALIASES.with_borrow(|k| match k {
        Some((of, names)) if *of == source_id(source) => (true, !names.is_empty()),
        _ => (false, true),
    });
    // Without another name for it, a type of `testing` says so.
    if !aliased && !node_text(func, source).contains("testing") {
        return Vec::new();
    }
    if !known {
        return go_testing_names_in(func, source);
    }
    let at = (func.start_byte(), func.end_byte(), func.kind_id());
    if let Some(names) = GO_HANDLES.with_borrow(|k| k.get(&at).cloned()) {
        return names;
    }
    let names = go_testing_names_in(func, source);
    GO_HANDLES.with_borrow_mut(|k| k.insert(at, names.clone()));
    names
}

fn go_testing_names_in(func: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![func];
    while let Some(n) = stack.pop() {
        if n.kind() == "parameter_declaration"
            && let Some(ty) = n.child_by_field_name("type")
        {
            let ty: String = node_text(ty, source)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if is_go_handle_type(&ty, source) {
                let mut w = n.walk();
                for name in n.children_by_field_name("name", &mut w) {
                    let name = node_text(name, source).trim().to_string();
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    out
}

/// Those of [`go_testing_names`] that are the handle wherever they stand in a
/// helper, and after a `!` those that are a `*testing.B` and nothing else. A
/// name that the function gives something else as well may be that: `st =
/// new(testing.T)`, `for _, r := range rows`.
pub(crate) fn go_helper_handles<'t>(func: Node<'t>, source: &str) -> Vec<String> {
    let list = |n: Option<Node<'t>>| -> Vec<Node<'t>> {
        let Some(n) = n else { return Vec::new() };
        let mut w = n.walk();
        match n.kind() {
            "expression_list" => n.named_children(&mut w).collect(),
            _ => vec![n],
        }
    };
    let mut out = go_testing_names(func, source);
    let mut after_a_point = node_text(func, source).split('.').skip(1);
    if out.is_empty() && !after_a_point.any(|s| s.trim_start().starts_with('B')) {
        return out;
    }
    let is_handle = |n: Node<'_>, out: &[String]| {
        n.kind() == "identifier" && out.iter().any(|h| h == node_text(n, source))
    };
    let mut other: Vec<&str> = Vec::new();
    let mut benchmarks: Vec<&str> = Vec::new();
    crate::walk::preorder(func, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        let names = || {
            let mut w = n.walk();
            let names = n.children_by_field_name("name", &mut w);
            names.map(|c| node_text(c, source)).collect::<Vec<_>>()
        };
        let ty = || {
            let ty = part("type").map_or("", |t| node_text(t, source));
            ty.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        match n.kind() {
            "short_var_declaration"
            | "assignment_statement"
            | "range_clause"
            | "receive_statement" => {
                let given = match n.kind() {
                    "range_clause" | "receive_statement" => Vec::new(),
                    _ => list(part("right")),
                };
                for (i, to) in list(part("left")).into_iter().enumerate() {
                    // `t := t`
                    if !given.get(i).is_some_and(|g| is_handle(*g, &out)) {
                        other.push(node_text(to, source));
                    }
                }
            }
            "type_switch_statement" => {
                let names = list(part("alias")).into_iter();
                other.extend(names.map(|a| node_text(a, source)));
            }
            "var_spec" | "const_spec" | "variadic_parameter_declaration" => other.extend(names()),
            "parameter_declaration" => match ty() {
                ty if is_go_handle_type(&ty, source) => {}
                ty if ty.starts_with('*') && ty.ends_with(".B") => benchmarks.extend(names()),
                _ => other.extend(names()),
            },
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    benchmarks.retain(|b| !out.iter().any(|h| h == b));
    out.retain(|h| !other.contains(&h.as_str()));
    out.extend(benchmarks.iter().map(|b| format!("!{b}")));
    out
}

/// A property test declared inside `proptest! { ... }` or
/// `quickcheck! { ... }`, whose items the parser leaves as raw tokens.
#[derive(Debug, Clone)]
pub struct RustMacroTest<'a> {
    pub name: String,
    /// The `fn` token, for the test's position.
    pub start: Node<'a>,
    /// The `{ ... }` token tree of the body.
    pub body: Node<'a>,
    /// Declares a return type (a `quickcheck` property returning `bool`).
    pub returns: bool,
    /// Carries `#[ignore]` (or a `cfg_attr` that adds it).
    pub ignored: bool,
}

/// The tests a `proptest!`/`quickcheck!` invocation declares. In
/// `proptest!` an item is a test only under a test attribute; in
/// `quickcheck!` every `fn` is a property.
pub fn rust_macro_tests<'a>(invocation: Node<'a>, source: &str) -> Vec<RustMacroTest<'a>> {
    let Some(mac) = invocation.child_by_field_name("macro") else {
        return Vec::new();
    };
    let mac = node_text(mac, source).trim();
    let needs_attr = match mac.rsplit("::").next().unwrap_or(mac) {
        "proptest" => true,
        "quickcheck" => false,
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut w = invocation.walk();
    for tt in invocation
        .children(&mut w)
        .filter(|c| c.kind() == "token_tree")
    {
        let mut w2 = tt.walk();
        let toks: Vec<Node<'a>> = tt.children(&mut w2).collect();
        let mut attr_test = false;
        let mut attr_ignore = false;
        let mut i = 0;
        while i < toks.len() {
            let t = toks[i];
            let text = node_text(t, source);
            if text == "#" && i + 1 < toks.len() && toks[i + 1].kind() == "token_tree" {
                let attr = format!("#{}", node_text(toks[i + 1], source));
                attr_test |= rust_test_attribute(&attr).is_some();
                attr_ignore |= rust_ignore_attribute(&attr);
                i += 2;
                continue;
            }
            if text == "fn"
                && let Some(name) = toks.get(i + 1).filter(|n| n.kind() == "identifier")
            {
                let mut j = i + 2;
                let mut returns = false;
                let mut body = None;
                while j < toks.len() {
                    let tj = toks[j];
                    let tx = node_text(tj, source);
                    if tx == "->" {
                        returns = true;
                    }
                    if tj.kind() == "token_tree" && tx.starts_with('{') {
                        body = Some(tj);
                        break;
                    }
                    if tx == "fn" || tx == ";" {
                        break;
                    }
                    j += 1;
                }
                if let Some(body) = body
                    && (attr_test || !needs_attr)
                {
                    out.push(RustMacroTest {
                        name: node_text(*name, source).trim().to_string(),
                        start: t,
                        body,
                        returns,
                        ignored: attr_ignore,
                    });
                }
                attr_test = false;
                attr_ignore = false;
                i = j + 1;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// The assertion macros called in a raw token body, less those that always
/// hold, which come second. What follows a `return` in the same block, or
/// stands under `if false`, does not run: the grammar reads no statements
/// there, so they are told by their tokens.
pub fn rust_token_assertions<'a>(body: Node<'a>, source: &'a str) -> (usize, Vec<Node<'a>>) {
    let rust = crate::dataflow::assertion::Family::Rust;
    let (mut count, mut empty) = (0, Vec::new());
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        let mut w = n.walk();
        let kids: Vec<Node<'a>> = n.children(&mut w).collect();
        let text = |k: usize| kids.get(k).map_or("", |t| node_text(*t, source));
        let block = |k: usize| text(k).starts_with('{');
        let in_block = n.kind() == "token_tree" && node_text(n, source).starts_with('{');
        let mut starts = in_block;
        let mut returned = false;
        // The branch that never runs.
        let mut dead = None;
        for (k, kid) in kids.iter().enumerate() {
            let first = std::mem::replace(
                &mut starts,
                in_block && (k == 0 || block(k) || text(k) == ";"),
            );
            if first && text(k) == "return" {
                returned = true;
            }
            if returned && text(k) == ";" {
                break;
            }
            if matches!(text(k), "if" | "while")
                && let Some(then) = (k + 1..kids.len().min(k + 40)).find(|j| block(*j))
                && source
                    .get(kid.end_byte()..kids[then].start_byte())
                    .and_then(|c| crate::dataflow::assertion::truth(rust, c))
                    == Some(false)
            {
                dead = Some(then);
            }
            if dead == Some(k) {
                continue;
            }
            if kid.kind() == "identifier"
                && text(k + 1) == "!"
                && let Some(args) = kids.get(k + 2).filter(|a| a.kind() == "token_tree")
            {
                let name = node_text(*kid, source);
                let is_assert = ["assert", "prop_assert", "debug_assert"]
                    .iter()
                    .any(|a| name.starts_with(a));
                let call = source.get(kid.start_byte()..args.end_byte()).unwrap_or("");
                if is_assert && crate::dataflow::assertion::is_tautological(rust, call) {
                    empty.push(*kid);
                } else if is_assert {
                    count += 1;
                }
            }
            stack.push(*kid);
        }
    }
    empty.sort_by_key(|n| n.start_byte());
    (count, empty)
}

/// The names a Go test asserts through: its `*testing.T` parameters and
/// the objects `assert.New(t)`/`require.New(t)` return.
#[derive(Debug, Clone, Default)]
pub struct GoTestNames {
    pub t: Vec<String>,
    pub asserters: Vec<String>,
    /// Those of a test that nobody runs: `assert.New(&testing.T{})`.
    pretended: Vec<String>,
    /// The receiver of a testify suite method (`s` in `func (s *MySuite)
    /// TestX()`), whose `s.Equal(...)`, `s.Require().NoError(...)` and
    /// `s.Assert().True(...)` assert.
    pub suites: Vec<String>,
    /// Methods and functions the package's test files define: `s.Load()`
    /// on a suite calls one of these, not a testify assertion.
    pub defined: std::rc::Rc<std::collections::BTreeSet<String>>,
    /// The local name of testify's `suite` package in this file (`suite`,
    /// or its alias), if the file imports it.
    pub suite_pkg: Option<String>,
    /// See [`go_assert_aliases`].
    pub aliases: std::rc::Rc<Vec<(String, &'static str)>>,
    /// Struct fields and variables that hold a testify assertion:
    /// `tt.wantErr(t, err)`.
    pub checks: std::rc::Rc<std::collections::BTreeSet<String>>,
    /// Variables that hold a `testing.T` made by hand.
    fakes: Vec<String>,
    /// Variables that hold a mock checked when the test ends.
    mocks: Vec<String>,
    /// Testify suites with no test, and the variables that hold one.
    untested: crate::dataflow::shared::Held<std::collections::BTreeSet<String>>,
    untested_locals: Vec<String>,
    /// A hook of what the suite embeds checks a mock after each test, unless
    /// the suite has a hook of its own: a test without a check is not judged.
    pub(crate) undecided: bool,
    /// `tt.Fatal` of a struct that holds the test and has its own `Fatal`.
    own_failures: Vec<String>,
    /// Which of testify's mock checks the package's types have themselves.
    own_mock_checks: std::rc::Rc<std::collections::BTreeSet<&'static str>>,
    /// The mocks that the function expects something of.
    expecting: std::collections::BTreeSet<String>,
}

/// The methods of testify's `suite.Suite` that do not assert.
const SUITE_NON_ASSERTIONS: &[&str] = &[
    "T",
    "SetT",
    "SetS",
    "Run",
    "Require",
    "Assert",
    "Suite",
    "SetupSuite",
    "SetupTest",
    "SetupSubTest",
    "TearDownSuite",
    "TearDownTest",
    "TearDownSubTest",
    "BeforeTest",
    "AfterTest",
    "HandleStats",
];

/// What testify's assertions are called, but for an `f` at the end: every
/// suite has them (`s.Equal(3, n)`).
const TESTIFY: &[&str] = &[
    "Condition",
    "Contains",
    "DirExists",
    "ElementsMatch",
    "Empty",
    "Equal",
    "EqualError",
    "EqualExportedValues",
    "EqualValues",
    "Error",
    "ErrorAs",
    "ErrorContains",
    "ErrorIs",
    "Eventually",
    "EventuallyWithT",
    "Exactly",
    "Fail",
    "FailNow",
    "False",
    "FileExists",
    "Greater",
    "GreaterOrEqual",
    "HTTPBodyContains",
    "HTTPBodyNotContains",
    "HTTPError",
    "HTTPRedirect",
    "HTTPStatusCode",
    "HTTPSuccess",
    "Implements",
    "InDelta",
    "InDeltaMapValues",
    "InDeltaSlice",
    "InEpsilon",
    "InEpsilonSlice",
    "IsDecreasing",
    "IsIncreasing",
    "IsNonDecreasing",
    "IsNonIncreasing",
    "IsNotType",
    "IsType",
    "JSONEq",
    "Len",
    "Less",
    "LessOrEqual",
    "Negative",
    "Never",
    "Nil",
    "NoDirExists",
    "NoError",
    "NoFileExists",
    "NotContains",
    "NotElementsMatch",
    "NotEmpty",
    "NotEqual",
    "NotEqualValues",
    "NotErrorAs",
    "NotErrorIs",
    "NotImplements",
    "NotNil",
    "NotPanics",
    "NotRegexp",
    "NotSame",
    "NotSubset",
    "NotZero",
    "Panics",
    "PanicsWithError",
    "PanicsWithValue",
    "Positive",
    "Regexp",
    "Same",
    "Subset",
    "True",
    "WithinDuration",
    "WithinRange",
    "YAMLEq",
    "Zero",
];

/// Whether `callee`, in a method of a type, is an assertion if the type is a
/// suite, by which method of testify's (`.Equal` for `s.Equal`, `.Require` for
/// `s.Require().Equal`), or if this field of it holds an assertion object:
/// `req` for `s.req.Equal`. And which assertion it is.
pub fn go_suite_asserts<'c>(callee: &'c str, receiver: &str) -> Option<(String, &'c str)> {
    let rest = callee.strip_prefix(receiver)?.trim_start();
    let rest = rest.strip_prefix('.')?.trim();
    let mut given = ["Require", "Assert"].iter();
    let method = given.find_map(|p| Some((*p, rest.strip_prefix(p)?.strip_prefix("().")?)));
    let (by, method) = match (method, rest.split_once('.')) {
        (Some((of, method)), _) => (format!(".{of}"), method),
        (None, Some((field, method))) => (field.trim().to_string(), method),
        (None, None) => (format!(".{rest}"), rest),
    };
    let method = method.trim();
    let known = |m: &str| TESTIFY.contains(&m);
    let word = by.strip_prefix('.').unwrap_or(&by);
    let plain = word.chars().all(|c| c.is_alphanumeric() || c == '_');
    (plain && (known(method) || method.strip_suffix('f').is_some_and(known)))
        .then_some((by, method))
}

/// Where in `body` its receiver's name means something else: from where that
/// is declared to the end of what it is declared in.
pub fn go_hidden(body: Node<'_>, source: &str, receiver: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    crate::walk::preorder_with(body, body.end_byte(), |n, end| {
        let declared = match n.kind() {
            "block"
            | "func_literal"
            | "for_statement"
            | "if_statement"
            | "expression_case"
            | "type_case"
            | "default_case"
            | "communication_case"
            | "type_switch_statement"
            | "expression_switch_statement" => return Some(n.end_byte()),
            "short_var_declaration" | "range_clause" => n.child_by_field_name("left"),
            "var_spec" | "parameter_declaration" => Some(n),
            _ => return Some(*end),
        };
        let mut w = n.walk();
        let names: Vec<Node<'_>> = match declared {
            Some(d) if d.id() == n.id() => n.children_by_field_name("name", &mut w).collect(),
            Some(d) => d.named_children(&mut w).collect(),
            None => Vec::new(),
        };
        if names
            .iter()
            .any(|d| node_text(*d, source).trim() == receiver)
        {
            out.push((n.end_byte(), *end));
        }
        Some(*end)
    });
    out
}

/// What the variables of a suite's method hold of the suite: `s.Require()` for
/// `r := s.Require()`, `s.req` for `r := s.req`. None that is given anything
/// else.
pub fn go_suite_locals<'s>(
    body: Node<'_>,
    source: &'s str,
    receiver: &str,
) -> std::collections::BTreeMap<&'s str, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut other = std::collections::BTreeSet::new();
    crate::walk::preorder(body, |n, _| {
        let given = match n.kind() {
            "short_var_declaration" | "assignment_statement" => ("left", "right"),
            "var_spec" => ("name", "value"),
            _ => return crate::walk::Visit::Descend,
        };
        let Some(left) = n.child_by_field_name(given.0) else {
            return crate::walk::Visit::Descend;
        };
        let name = node_text(left, source).trim();
        let value = n.child_by_field_name(given.1);
        let value = value.map_or("", |v| node_text(v, source).trim());
        let held = value
            .strip_prefix(receiver)
            .and_then(|v| v.strip_prefix('.'));
        let plain = |c: char| c.is_alphanumeric() || c == '_';
        let held = held.is_some_and(|v| {
            matches!(v, "Require()" | "Assert()") || !v.is_empty() && v.chars().all(plain)
        });
        if !held || out.get(name).is_some_and(|v| v != value) {
            other.extend(name.split(',').map(str::trim));
        } else {
            out.insert(name, value.to_string());
        }
        crate::walk::Visit::Descend
    });
    out.retain(|name, _| !other.contains(name));
    out
}

/// The local name a Go file gives testify's `suite` package, if it
/// imports it (`suite`, or the alias).
pub fn go_testify_suite_alias(root: Node<'_>, source: &str) -> Option<String> {
    go_testify_alias(root, source, "suite")
}

/// The same for any package of testify's.
fn go_testify_alias(root: Node<'_>, source: &str, package: &str) -> Option<String> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == "import_spec"
            && let Some(path) = n.child_by_field_name("path")
            && node_text(path, source)
                .trim()
                .trim_matches(['"', '`'])
                .strip_prefix("github.com/stretchr/testify/")
                == Some(package)
        {
            return Some(
                n.child_by_field_name("name")
                    .map(|a| node_text(a, source).trim().to_string())
                    .filter(|a| !a.is_empty() && a != "_" && a != ".")
                    .unwrap_or_else(|| package.to_string()),
            );
        }
        // Imports come before any declaration.
        if matches!(
            n.kind(),
            "function_declaration" | "method_declaration" | "type_declaration"
        ) {
            continue;
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    None
}

/// The names that a Go file gives testify's and gotest.tools' `assert` and
/// `require` where it imports them under others: `is "gotest.tools/v3/assert"`.
fn go_assert_aliases(root: Node<'_>, source: &str) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let mut w = root.walk();
    let imports = root.named_children(&mut w);
    let mut stack: Vec<Node<'_>> = imports
        .filter(|n| n.kind() == "import_declaration")
        .collect();
    while let Some(n) = stack.pop() {
        if n.kind() != "import_spec" {
            let mut w = n.walk();
            stack.extend(n.named_children(&mut w));
            continue;
        }
        let part = |field| (n.child_by_field_name(field)).map_or("", |x| node_text(x, source));
        let (path, name) = (part("path").trim_matches(['"', '`']), part("name"));
        let library =
            path.starts_with("github.com/stretchr/testify/") || path.starts_with("gotest.tools/");
        let package = ["assert", "require"].into_iter();
        let mut package = package.filter(|p| path.rsplit('/').next() == Some(p));
        if let Some(package) = package.next()
            && library
            && !matches!(name, "" | "_" | ".")
            && name != package
        {
            out.push((format!("{name}."), package));
        }
    }
    out
}

/// What a Go file calls the type of testify's assertion objects:
/// `require.Assertions`.
pub fn go_asserter_types(root: Node<'_>, source: &str) -> Vec<String> {
    ["assert", "require"]
        .iter()
        .filter_map(|p| go_testify_alias(root, source, p))
        .map(|p| format!("{p}.Assertions"))
        .collect()
}

/// In [`crate::dataflow::helpers::FileHelpers::go_asserters`]: a field that
/// may assert on a test that nobody runs, by its name alone. After
/// [`close_go_asserters`] with the types that have it, too.
const ODD: &str = "odd.";
/// The same of one that is certain to: `assert.New(&testing.T{})`. What
/// `require` makes of such a test ends the real one, which then fails.
const FAKE: &str = "fake.";
/// There too: mocks that the set-up or the tear-down of a type checks. `*` for
/// one whose name is not a field.
const MOCK: &str = "mock ";

/// Records the fields of a Go file's structs that hold an assertion object of
/// testify's (`req *require.Assertions`), and the mocks that the hooks of a
/// suite check.
pub(crate) fn note_go_asserters(
    h: &mut crate::dataflow::helpers::FileHelpers,
    root: Node<'_>,
    source: &str,
    counts: &dyn Fn(Node<'_>) -> bool,
) {
    let types = go_asserter_types(root, source);
    let mocks = source.contains("AssertExpectations");
    if types.is_empty() && !mocks {
        return;
    }
    let compact = |n: Node<'_>| -> String {
        let text = node_text(n, source).chars().take(200);
        text.filter(|c| !c.is_whitespace()).collect()
    };
    // The type, or the receiver and its type of a hook, that a node is in.
    type In = Option<(String, String)>;
    crate::walk::preorder_with(root, None, |n, within: &In| {
        match n.kind() {
            "type_spec" => {
                let name = n.child_by_field_name("name").map(compact);
                return Some(name.map(|name| (String::new(), name)));
            }
            "function_declaration" => return Some(None),
            "method_declaration" => {
                let name = n.child_by_field_name("name").map(compact);
                let hook = name.is_some_and(|n| {
                    matches!(
                        n.as_str(),
                        "SetupTest" | "BeforeTest" | "AfterTest" | "TearDownTest" | "TearDownSuite"
                    )
                });
                let receiver = n
                    .child_by_field_name("receiver")
                    .and_then(|r| r.named_child(0))
                    .filter(|_| hook && mocks);
                return Some(receiver.and_then(|r| {
                    let ty = compact(r.child_by_field_name("type")?);
                    let ty = go_embedded_name(&ty, "").to_string();
                    Some((compact(r.child_by_field_name("name")?), ty))
                }));
            }
            // A struct in a struct has fields of its own.
            "field_declaration" => {
                let ty = n.child_by_field_name("type").map(compact);
                if let (Some((of, outer)), Some(ty)) = (within, ty)
                    && of.is_empty()
                    && types.iter().any(|t| t == ty.trim_start_matches('*'))
                {
                    let mut w = n.walk();
                    let names: Vec<String> = n
                        .children_by_field_name("name", &mut w)
                        .map(compact)
                        .collect();
                    if names.is_empty() {
                        h.go_asserters.insert(format!("{outer}.Assertions"));
                    }
                    for name in names {
                        h.go_asserters.insert(format!("{outer}.{name}"));
                    }
                }
                return Some(None);
            }
            "call_expression" => {
                if let Some((of, ty)) = within
                    && let Some(f) = n.child_by_field_name("function").map(compact)
                    && let Some(args) = n.child_by_field_name("arguments")
                    && args
                        .named_child(0)
                        .is_some_and(|a| compact(a).ends_with("T()"))
                    && counts(n)
                {
                    let field = |on: &str| {
                        let path = on.strip_prefix(of.as_str())?.strip_prefix('.')?;
                        let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
                        path.chars().all(plain).then(|| path.to_string())
                    };
                    let mut add = |on: &str| {
                        let field = field(on).unwrap_or_else(|| "*".into());
                        h.go_asserters.insert(format!("{MOCK}{ty}.{field}"));
                    };
                    if let Some(on) = f.strip_suffix(".AssertExpectations") {
                        add(on);
                    } else if f.ends_with(".AssertExpectationsForObjects") {
                        let mut w = args.walk();
                        args.named_children(&mut w)
                            .skip(1)
                            .for_each(|a| add(&compact(a)));
                    }
                }
            }
            _ => {}
        }
        Some(within.clone())
    });
}

/// Whether `value` is an assertion object of a test that runs, of which
/// `handles` are the names: `s.Require()`, `require.New(t)`.
fn is_go_asserter(value: &str, handles: &[String]) -> bool {
    let made = || {
        let (package, test) = value.strip_suffix(')')?.split_once(".New(")?;
        let plain = package.chars().all(|c| c.is_alphanumeric() || c == '_');
        Some(plain && handles.iter().any(|h| h == test))
    };
    value.ends_with(".Require()") || value.ends_with(".Assert()") || made() == Some(true)
}

/// Records the fields that a Go file gives something else than an assertion
/// object of a test that runs, whatever type they are of.
pub(crate) fn note_go_odd_fields(
    h: &mut crate::dataflow::helpers::FileHelpers,
    root: Node<'_>,
    source: &str,
) {
    let compact = |n: Node<'_>| -> String {
        let text = node_text(n, source).chars().take(200);
        text.filter(|c| !c.is_whitespace()).collect()
    };
    // The function that a node is in, and its handles once they are needed.
    let mut function = None;
    let mut handles: Option<Vec<String>> = None;
    crate::walk::preorder(root, |n, _| {
        let (left, right) = match n.kind() {
            "function_declaration" | "method_declaration" => {
                (function, handles) = (Some(n), None);
                return crate::walk::Visit::Descend;
            }
            "assignment_statement" => (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ),
            // `&Order{req: require.New(t)}`
            "keyed_element" => (n.named_child(0), n.named_child(1)),
            _ => return crate::walk::Visit::Descend,
        };
        let (Some(left), Some(right)) = (left, right) else {
            return crate::walk::Visit::Descend;
        };
        let names = compact(left);
        if n.kind() == "assignment_statement" && !names.contains('.') {
            return crate::walk::Visit::Descend;
        }
        let value = compact(right);
        let literal = value.starts_with(|c: char| c.is_ascii_digit() || "\"'`".contains(c));
        let handles = handles.get_or_insert_with(|| {
            function.map_or_else(Vec::new, |f| super::go::go_real_handles(f, source))
        });
        if !literal && !is_go_asserter(&value, handles) {
            let mut made = [".New(&testing.T{", ".New(new(testing.T)"].iter();
            let mark = match made.any(|m| value.contains(m)) && !value.starts_with("require.") {
                true => FAKE,
                false => ODD,
            };
            for name in names.split(',') {
                let field = name.rsplit('.').next().unwrap_or(name);
                h.go_asserters.insert(format!("{mark}{field}"));
            }
        }
        crate::walk::Visit::Descend
    });
}

/// The fields that [`note_go_odd_fields`] found in a file, as `odd.req`.
pub(crate) fn go_odd_fields(h: &crate::dataflow::helpers::FileHelpers) -> Vec<String> {
    let name = |f: &String| {
        f.strip_prefix(ODD)
            .or(f.strip_prefix(FAKE))
            .map(str::to_string)
    };
    let odd = h.go_asserters.iter().filter_map(name);
    odd.map(|f| format!("{ODD}{f}")).collect()
}

/// The struct types a Go file declares that embed testify's
/// `suite.Suite` (through the name the file imports the package under):
/// their `Test*` methods are tests that `suite.Run` runs.
pub fn go_suite_types(root: Node<'_>, source: &str) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let Some(alias) = go_testify_suite_alias(root, source) else {
        return out;
    };
    let embedded = format!("{alias}.Suite");
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == "type_spec"
            && let (Some(name), Some(ty)) =
                (n.child_by_field_name("name"), n.child_by_field_name("type"))
            && ty.kind() == "struct_type"
        {
            let mut fields = vec![ty];
            let mut embeds = false;
            while let Some(f) = fields.pop() {
                if f.kind() == "field_declaration" {
                    // An embedded field has a type and no name.
                    if f.child_by_field_name("name").is_none()
                        && f.child_by_field_name("type").is_some_and(|t| {
                            let t: String = node_text(t, source)
                                .chars()
                                .filter(|c| !c.is_whitespace())
                                .collect();
                            t.trim_start_matches('*') == embedded
                        })
                    {
                        embeds = true;
                    }
                    continue;
                }
                let mut w = f.walk();
                fields.extend(f.named_children(&mut w));
            }
            if embeds {
                out.insert(node_text(name, source).trim().to_string());
            }
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    out
}

/// The name of an embedded type, in its own package without that one's:
/// `BaseSuite` of `*BaseSuite`, of `BaseSuite[T]`, and of `p.BaseSuite` in
/// `package p_test`.
pub fn go_embedded_name<'t>(compact: &'t str, package: &str) -> &'t str {
    let t = compact.trim_start_matches('*');
    let t = t.split('[').next().unwrap_or(t);
    match (t.split_once('.'), package.strip_suffix("_test")) {
        (Some((of, name)), Some(p)) if of == p => name,
        _ => t,
    }
}

/// In [`crate::dataflow::helpers::FileHelpers::go_types`]: of `package
/// p_test`, whose types are others than those of `p`.
pub const EXTERNAL: &str = "_test.";

/// The names by which a file of `package p_test` imports `p`, but for `p`.
fn go_aliases_of(
    package: &str,
    root: Node<'_>,
    source: &str,
) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let Some(p) = package.strip_suffix("_test") else {
        return out;
    };
    let mut w = root.walk();
    let imports = root
        .named_children(&mut w)
        .filter(|n| n.kind() == "import_declaration");
    for import in imports {
        crate::walk::preorder(import, |n, _| {
            if n.kind() == "import_spec"
                && let Some(name) = n.child_by_field_name("name")
                && let Some(path) = n.child_by_field_name("path")
            {
                let path = node_text(path, source).trim_matches(['"', '`']);
                if path.rsplit('/').next() == Some(p) {
                    out.insert(node_text(name, source).to_string());
                }
            }
            crate::walk::Visit::Descend
        });
    }
    out
}

/// Records the types a Go test file gives testify's `suite.Run`, by which
/// type each is embedded, and those it builds, which a helper may run. `*`
/// for an argument of `suite.Run` whose type its text does not say.
pub(crate) fn note_go_suites_run(
    h: &mut crate::dataflow::helpers::FileHelpers,
    root: Node<'_>,
    source: &str,
) {
    let Some(alias) = go_testify_suite_alias(root, source) else {
        // A suite's type may be embedded or run where `suite` is not named.
        note_go_suites(h, root, source, None);
        return;
    };
    note_go_suites(h, root, source, Some(&format!("{alias}.Run")));
}

fn note_go_suites(
    h: &mut crate::dataflow::helpers::FileHelpers,
    root: Node<'_>,
    source: &str,
    run: Option<&str>,
) {
    let compact = |n: Node<'_>| -> String {
        node_text(n, source)
            .chars()
            .take(200)
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    let name_of = |n: Node<'_>| {
        n.child_by_field_name("name")
            .map(|x| node_text(x, source).trim().to_string())
    };
    // `suite.Run(t, &s)`: the variables whose address is taken.
    let addressed: std::collections::BTreeSet<&str> = source
        .match_indices('&')
        .map(|(i, _)| {
            let rest = source[i + 1..].trim_start();
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect();
    let taken = |name: &str| addressed.contains(name);
    let package = go_package(root, source);
    let external = package.ends_with("_test");
    let aliases = go_aliases_of(package, root, source);
    // The end of what is only built to be checked.
    let mut unused = None;
    // The type or the test a node is in, and whether it is a type.
    let start = None::<(String, bool)>;
    crate::walk::preorder_with(root, start, |n, within: &Option<(String, bool)>| {
        if unused.is_some_and(|end| n.start_byte() < end) {
            return Some(within.clone());
        }
        let mut built = None;
        match n.kind() {
            "type_spec" => {
                let name = name_of(n);
                let of = if external { EXTERNAL } else { "" };
                h.go_types.extend(name.iter().map(|n| format!("{of}{n}")));
                return Some(name.map(|name| (name, true)));
            }
            "function_declaration" => {
                let test = name_of(n).filter(|n| n.starts_with("Test"));
                return Some(test.map(|name| (name, false)));
            }
            "field_declaration" if n.child_by_field_name("name").is_none() => {
                if let Some(t) = n.child_by_field_name("type") {
                    let t = compact(t);
                    let t = go_embedded_name(&t, package);
                    let t = match t.split_once('.') {
                        Some((of, name)) if aliases.contains(of) => name,
                        Some((of, "T")) if go_testing_alias(of, source) => "testing.T",
                        Some((of, "TB")) if go_testing_alias(of, source) => "testing.TB",
                        _ => t,
                    };
                    // Whatever the file calls testify's package.
                    let t = match run
                        .is_some_and(|r| r.trim_end_matches(".Run") == t.trim_end_matches(".Suite"))
                    {
                        true => "suite.Suite",
                        false => t,
                    };
                    match within {
                        Some((outer, true)) => {
                            let all = h.go_embedded_in.entry(t.to_string()).or_default();
                            all.insert(outer.clone());
                        }
                        // Of a struct without a name: whether that is run is
                        // not read.
                        _ => {
                            h.go_suites_run.insert(t.to_string());
                        }
                    }
                    // `s := struct{ Order }{}` in a test, which may run it.
                    if let Some((test, false)) = within {
                        let all = h.go_suite_entries.entry(t.to_string()).or_default();
                        all.insert(test.clone());
                    }
                }
            }
            // `_ = &CartSuite{}` runs nothing, nor does
            // `var _ suite.TestingSuite = &CartSuite{}`.
            "assignment_statement"
                if n.child_by_field_name("left").map(compact).as_deref() == Some("_") =>
            {
                unused = Some(n.end_byte());
            }
            "var_spec" if name_of(n).as_deref() == Some("_") => {
                unused = Some(n.end_byte());
            }
            "composite_literal" => built = n.child_by_field_name("type").map(compact),
            // `var s CartSuite`, run as `&s`.
            "var_spec" if name_of(n).is_some_and(|name| taken(&name)) => {
                built = n
                    .child_by_field_name("type")
                    .map(|t| compact(t).trim_start_matches('*').to_string());
            }
            "call_expression" => {
                let f = n
                    .child_by_field_name("function")
                    .map(compact)
                    .unwrap_or_default();
                let arg = |i: usize| {
                    n.child_by_field_name("arguments")
                        .and_then(|a| a.named_child(i))
                        .map(compact)
                        .unwrap_or_default()
                };
                if f == "new" {
                    built = Some(arg(0));
                } else if run == Some(f.as_str()) {
                    let given = arg(1);
                    // The type itself is read where it is built.
                    let field = given.contains('.') && !given.contains('{');
                    if !given.starts_with("new(") && (!given.starts_with('&') || field) {
                        built = Some("*".to_string());
                    }
                }
            }
            _ => {}
        }
        // An external test package builds `a.S`.
        let built = built.map(|t| {
            let plain = t.split('[').next().unwrap_or(&t);
            plain.rsplit('.').next().unwrap_or(plain).to_string()
        });
        if let Some(t) = built.filter(|t| {
            t == "*" || (!t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_'))
        }) {
            if let Some((test, _)) = within {
                h.go_suite_entries
                    .entry(t.clone())
                    .or_default()
                    .insert(test.clone());
            }
            h.go_suites_run.insert(t);
        }
        Some(within.clone())
    });
}

/// For a testify suite test, `func (s *MySuite) TestX()` on one of
/// `suites`: the receiver's name.
pub fn go_suite_test_receiver(
    func: Node<'_>,
    source: &str,
    suites: &std::collections::BTreeSet<String>,
) -> Option<String> {
    if func.kind() != "method_declaration" || suites.is_empty() {
        return None;
    }
    let name = node_text(func.child_by_field_name("name")?, source).trim();
    if !name.starts_with("Test") {
        return None;
    }
    // `suite.Run` calls test methods with no arguments.
    let params = func.child_by_field_name("parameters")?;
    if params.named_child_count() != 0 {
        return None;
    }
    go_suite_receiver(func, source, suites)
}

/// The receiver's name of any method of one of `suites`.
pub fn go_suite_receiver(
    func: Node<'_>,
    source: &str,
    suites: &std::collections::BTreeSet<String>,
) -> Option<String> {
    let receiver = func.child_by_field_name("receiver")?;
    let decl = receiver.named_child(0)?;
    let ty: String = node_text(decl.child_by_field_name("type")?, source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !suites.contains(go_embedded_name(&ty, "")) {
        return None;
    }
    let recv = node_text(decl.child_by_field_name("name")?, source)
        .trim()
        .to_string();
    (!recv.is_empty() && recv != "_").then_some(recv)
}

/// `require.New(t).Equal(...)`: what follows the constructor call, or
/// `None` when the text is not a chained testify assertion.
fn chained_assert_method(compact: &str) -> Option<&str> {
    let rest = compact
        .strip_prefix("assert.New(")
        .or_else(|| compact.strip_prefix("require.New("))?;
    let mut depth = 1i32;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return rest[i + 1..].strip_prefix('.').filter(|m| !m.is_empty());
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a Go file is of `package p_test`, which imports `p` as any other
/// package does though its files stand beside those of `p`.
pub fn go_is_external(root: Node<'_>, source: &str) -> bool {
    go_package(root, source).ends_with("_test")
}

/// The name in a Go file's package clause.
fn go_package<'s>(root: Node<'_>, source: &'s str) -> &'s str {
    let mut w = root.walk();
    let clause = root
        .named_children(&mut w)
        .find(|c| c.kind() == "package_clause");
    let name = clause.and_then(|c| {
        let mut w = c.walk();
        c.named_children(&mut w)
            .find(|id| id.kind() == "package_identifier")
    });
    name.map_or("", |id| node_text(id, source))
}

/// How the tests of a testify suite are run.
#[derive(Clone, Default)]
pub struct SuiteRun {
    /// Some `suite.Run` of the package may run them.
    pub runs: bool,
    /// What skips each of them, as whatever suite they run.
    pub parks: Option<super::parked::Hook>,
    /// The tests they run below.
    pub names: Vec<String>,
}

/// What [`GoTestNames`] needs from the whole file and package, read once
/// per file rather than once per test function.
pub struct GoFileNames {
    external: bool,
    suite_pkg: Option<String>,
    aliases: std::rc::Rc<Vec<(String, &'static str)>>,
    suite_methods: std::cell::OnceCell<std::rc::Rc<std::collections::BTreeSet<String>>>,
    checks: std::cell::OnceCell<std::rc::Rc<std::collections::BTreeSet<String>>>,
    carriers: std::cell::OnceCell<std::collections::BTreeSet<String>>,
    parking: std::cell::OnceCell<std::collections::BTreeSet<String>>,
    own_failures: std::cell::OnceCell<OwnFailures>,
    own_mock_checks: std::cell::OnceCell<std::rc::Rc<std::collections::BTreeSet<&'static str>>>,
    runners: std::cell::RefCell<std::collections::BTreeMap<String, SuiteRun>>,
    /// The test methods that several types have.
    repeated: std::cell::OnceCell<std::collections::BTreeSet<String>>,
}

/// The struct types that embed a `*testing.T`, or a type that does: calling
/// `Fatal` on one fails the test.
pub fn go_carriers(
    h: &crate::dataflow::helpers::FileHelpers,
) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let mut next = vec!["testing.T".to_string(), "testing.TB".to_string()];
    while let Some(t) = next.pop() {
        for outer in h.go_embedded_in.get(&t).into_iter().flatten() {
            if out.insert(outer.clone()) {
                next.push(outer.clone());
            }
        }
    }
    out
}

/// Adds the mock that the call `n` expects something of: `m.On("Save", x)`.
/// `Maybe()` expects nothing.
fn note_expectation(n: Node<'_>, source: &str, out: &mut std::collections::BTreeSet<String>) {
    let Some(func) = n.child_by_field_name("function") else {
        return;
    };
    let named = func
        .child_by_field_name("field")
        .map(|f| node_text(f, source));
    if let Some("On" | "EXPECT") = named
        && let Some(on) = func.child_by_field_name("operand")
        && !super::go::allows_no_call(n, source)
    {
        // `m.On("Save", x).Return(nil).On(…)`, however long.
        let mock = super::inert::head(on, source);
        let mock = mock.split(".On(").next().unwrap_or(mock);
        out.insert(mock.trim().to_string());
    }
}

/// By carrier: which of the test's failing methods it, or a type it embeds,
/// has of its own.
type OwnFailures = std::collections::BTreeMap<String, std::collections::BTreeSet<&'static str>>;

fn go_own_failures(
    carriers: &std::collections::BTreeSet<String>,
    h: &crate::dataflow::helpers::FileHelpers,
) -> OwnFailures {
    let mut out = OwnFailures::new();
    let mut next: Vec<(&str, &'static str)> = h
        .go_methods
        .iter()
        .filter_map(|tm| {
            let (ty, m) = tm.split_once('.')?;
            let m = GO_FAILURES.iter().find(|f| **f == m)?;
            carriers.contains(ty).then_some((ty, *m))
        })
        .collect();
    while let Some((ty, m)) = next.pop() {
        if out.entry(ty.to_string()).or_default().insert(m) {
            let outer = h.go_embedded_in.get(ty).into_iter().flatten();
            next.extend(outer.map(|t| (t.as_str(), m)));
        }
    }
    out
}

/// In [`crate::dataflow::helpers::FileHelpers::go_makes`]: the mock that a
/// constructor returns checks its own expectations.
pub const CHECKED: &str = "checked ";

/// `Tester` of `*Tester` or `&pkg.Tester`.
fn go_type_name(compact: &str) -> &str {
    let t = compact.trim_start_matches(['*', '&']);
    let t = t.split(['{', '[', '(']).next().unwrap_or(t);
    t.rsplit('.').next().unwrap_or(t)
}

impl GoFileNames {
    pub fn new(root: Node<'_>, source: &str) -> Self {
        Self {
            external: go_is_external(root, source),
            suite_pkg: go_testify_suite_alias(root, source),
            aliases: go_assert_aliases(root, source).into(),
            suite_methods: std::cell::OnceCell::new(),
            checks: std::cell::OnceCell::new(),
            carriers: std::cell::OnceCell::new(),
            parking: std::cell::OnceCell::new(),
            own_mock_checks: std::cell::OnceCell::new(),
            own_failures: std::cell::OnceCell::new(),
            runners: Default::default(),
            repeated: std::cell::OnceCell::new(),
        }
    }

    /// How the package runs the test `method` of `suite`. A suite that embeds
    /// this one runs it too, but for a method it has itself: so this is asked
    /// once for a suite, and by itself for a name that several types have.
    pub fn suite_test_run(
        &self,
        suite: &str,
        method: &str,
        h: &crate::dataflow::helpers::FileHelpers,
    ) -> SuiteRun {
        let repeated = self.repeated.get_or_init(|| {
            let mut seen = std::collections::BTreeSet::new();
            let methods = h.go_methods.iter().filter_map(|tm| tm.split_once('.'));
            let tests = methods.map(|(_, m)| m).filter(|m| m.starts_with("Test"));
            tests
                .filter(|m| !seen.insert(*m))
                .map(str::to_string)
                .collect()
        });
        let read = || {
            let most = super::scope::MAX_AROUND + 1;
            let by = h.go_suite_runs(suite, method);
            SuiteRun {
                runs: by.as_ref().is_none_or(|by| !by.is_empty()),
                // Those that embed it have set-up of their own.
                parks: self.parked(h).and_then(|p| match by.as_deref() {
                    None | Some([]) => p.class_parks(suite),
                    Some(by) => p.runs_park(suite, by),
                }),
                names: h.go_suite_runners(suite, method, most),
            }
        };
        let mut run = if repeated.contains(method) {
            read()
        } else {
            let mut known = self.runners.borrow_mut();
            known.entry(suite.to_string()).or_insert_with(read).clone()
        };
        let names = run.names.iter().map(|t| format!("{t}/{method}")).collect();
        run.names = super::scope::within_bounds(names);
        run
    }

    /// The helpers that skip whatever test they are given.
    pub fn parking(
        &self,
        h: &crate::dataflow::helpers::FileHelpers,
    ) -> &std::collections::BTreeSet<String> {
        self.parking
            .get_or_init(|| self.parked(h).map(|p| p.parking()).unwrap_or_default())
    }

    /// The hooks and helpers of the package that the file is of.
    pub fn parked<'h>(
        &self,
        h: &'h crate::dataflow::helpers::FileHelpers,
    ) -> Option<&'h crate::analyzer::parked::Parked> {
        h.parked.of_package(self.external)
    }

    /// The names of the test function `func`: a testify suite method when
    /// `receiver` is its receiver, a plain test otherwise.
    pub fn of(
        &self,
        func: Node<'_>,
        source: &str,
        receiver: Option<String>,
        h: &crate::dataflow::helpers::FileHelpers,
    ) -> GoTestNames {
        let mut names = match receiver {
            Some(r) => {
                let defined = self
                    .suite_methods
                    .get_or_init(|| std::rc::Rc::new(h.go_suite_methods()))
                    .clone();
                GoTestNames::of_suite(func, source, self, r, defined)
            }
            None => GoTestNames::of(func, source, self),
        };
        names.checks = self
            .checks
            .get_or_init(|| std::rc::Rc::new(h.go_checks.clone()))
            .clone();
        names.own_mock_checks = self
            .own_mock_checks
            .get_or_init(|| {
                let own = h.go_methods.iter().filter_map(|tm| {
                    let m = tm.split_once('.')?.1;
                    GO_MOCK_CHECKS.iter().find(|c| **c == m).copied()
                });
                std::rc::Rc::new(own.collect())
            })
            .clone();
        let mut hidden = false;
        if let Some(receiver) = names.suites.first().cloned()
            && !h.go_asserters.is_empty()
            && let Some(ty) = suite_type(func, source)
        {
            // Its own type says it is a suite, or one that it embeds: tests of
            // those were not read before, which is no reason to doubt them.
            let direct = (h.go_embedded_in.get("suite.Suite")).is_some_and(|all| all.contains(ty));
            let of = |mark: &str| {
                let from = format!("{mark}{ty}.");
                let all = h.go_asserters.range(from.clone()..);
                let own = all.map_while(move |f| f.strip_prefix(&from).map(str::to_string));
                own.collect::<Vec<_>>()
            };
            let mut fields = of("");
            if !direct {
                fields.extend(of(ODD));
            } else if go_hidden(func, source, &receiver).len() > 1 {
                // Its own declaration is the first.
                fields.clear();
                hidden = true;
            }
            names
                .asserters
                .extend(fields.iter().map(|f| format!("{receiver}.{f}")));
            if !names.own_mock_checks.contains("AssertExpectations") {
                let mocks = of(MOCK);
                if direct {
                    names
                        .mocks
                        .extend(mocks.iter().map(|m| format!("{receiver}.{m}")));
                } else {
                    names.undecided = !mocks.is_empty();
                }
            }
        }
        if let Some(s) = names.suites.first().filter(|_| !hidden) {
            for (name, value) in go_suite_locals(func, source, s) {
                let method = value.rsplit('.').next().unwrap_or("");
                let whole = method
                    .strip_suffix("()")
                    .is_some_and(|m| !names.defined.contains(m));
                if whole || names.asserters.contains(&value) {
                    names.asserters.push(name.to_string());
                }
            }
        }
        names.untested = h.go_untested.clone();
        let carriers = self.carriers.get_or_init(|| go_carriers(h));
        let own_failures = self
            .own_failures
            .get_or_init(|| go_own_failures(carriers, h));
        names.note_locals(func, source, carriers, own_failures, h);
        names
    }
}

/// The type that a method is one of.
fn suite_type<'s>(method: Node<'_>, source: &'s str) -> Option<&'s str> {
    let of = method.child_by_field_name("receiver")?.named_child(0)?;
    let ty = node_text(of.child_by_field_name("type")?, source).trim();
    Some(go_embedded_name(ty, "").trim())
}

/// Go: what the types that embed one with such a field have of it too.
pub(crate) fn close_go_asserters(
    known: &std::collections::BTreeSet<String>,
    embedding: impl Fn(&str) -> Vec<String>,
) -> std::collections::BTreeSet<String> {
    let mut out = known.clone();
    let of_field = |a: &&String| !a.starts_with(ODD) && !a.starts_with(FAKE);
    if !known.iter().any(|a| of_field(&a)) {
        out.clear();
    }
    for all in known.iter().filter(of_field) {
        let (mark, own) = match all.strip_prefix(MOCK) {
            Some(own) => (MOCK, own),
            None => ("", all.as_str()),
        };
        let Some((ty, field)) = own.split_once('.') else {
            continue;
        };
        if mark.is_empty() && known.contains(&format!("{FAKE}{field}")) {
            out.remove(all);
            continue;
        }
        let odd = mark.is_empty() && known.contains(&format!("{ODD}{field}"));
        let mark = if odd { ODD } else { mark };
        if odd {
            out.remove(all);
            out.insert(format!("{ODD}{all}"));
        }
        out.extend((embedding(ty).iter()).map(|outer| format!("{mark}{outer}.{field}")));
    }
    out
}

/// Testify's checks of what a mock was called with. Each is given the test.
pub(crate) const GO_MOCK_CHECKS: &[&str] = &[
    "AssertExpectations",
    "AssertExpectationsForObjects",
    "AssertCalled",
    "AssertNotCalled",
    "AssertNumberOfCalls",
];

/// What `c := qt.New(t)` has beside its checks: it is a test itself.
const GO_TEST_METHODS: &[&str] = &[
    "Run",
    "RunAssertRequire",
    "Parallel",
    "Helper",
    "Log",
    "Logf",
    "Cleanup",
    "Defer",
    "Setenv",
    "Unsetenv",
    "TempDir",
    "Mkdir",
    "Name",
    "Context",
    "Deadline",
    "Skip",
    "Skipf",
    "SkipNow",
    "Skipped",
    "Failed",
];

const GO_FAILURES: &[&str] = &["Error", "Errorf", "Fatal", "Fatalf", "Fail", "FailNow"];

/// `assert.Equal(t, 3, n)` of `is.Equal(t, 3, n)`, by [`go_assert_aliases`].
fn in_package(compact: String, aliases: &[(String, &'static str)]) -> String {
    let of = aliases
        .iter()
        .find_map(|(alias, package)| Some((compact.strip_prefix(alias.as_str())?, package)));
    match of {
        Some((rest, package)) => format!("{package}.{rest}"),
        None => compact,
    }
}

impl GoTestNames {
    /// Reads the names from a test function (its parameters and body).
    pub fn of(func: Node<'_>, source: &str, file: &GoFileNames) -> Self {
        let (mut asserters, mut pretended) = (Vec::new(), Vec::new());
        let handles = std::cell::OnceCell::new();
        let written: String = match node_text(func, source) {
            t if t.contains("assert.New(") => t.chars().filter(|c| !c.is_whitespace()).collect(),
            _ => String::new(),
        };
        let mut stack = vec![func];
        while let Some(n) = stack.pop() {
            if matches!(
                n.kind(),
                "short_var_declaration" | "assignment_statement" | "var_spec"
            ) && let Some(left) = n
                .child_by_field_name("left")
                .or_else(|| n.child_by_field_name("name"))
                && let Some(right) = n
                    .child_by_field_name("right")
                    .or_else(|| n.child_by_field_name("value"))
            {
                let value: String = node_text(right, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let value = in_package(value, &file.aliases);
                // testify, matryer/is and quicktest.
                if [
                    "assert.New(",
                    "require.New(",
                    "is.New(",
                    "qt.New(",
                    "quicktest.New(",
                    // go-testdeep
                    "td.NewT(",
                    "td.Assert(",
                    "td.Require(",
                ]
                .iter()
                .any(|p| value.starts_with(p))
                {
                    let name = node_text(left, source).trim().to_string();
                    // `s.req = require.New(s.T())`
                    let real = || {
                        let handles =
                            handles.get_or_init(|| super::go::go_real_handles(func, source));
                        !name.contains('.') || is_go_asserter(&value, handles)
                    };
                    // `assert.New(&testing.T{})` notes a failure of a test that
                    // nobody runs. `require.New` of one ends the real test.
                    let of = value.split_once('(').map_or("", |(_, of)| of);
                    let of = of.trim_end_matches(')').trim_start_matches('&');
                    let made = |how: &str| {
                        let text = format!("{of}{how}");
                        let mut all = written.match_indices(text.as_str()).map(|(at, _)| at);
                        all.any(|at| {
                            !written[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                        })
                    };
                    let fake = value.starts_with("assert.New(")
                        && (of.starts_with("testing.T{")
                            || of.starts_with("new(testing.T")
                            || !of.is_empty()
                                && of.chars().all(|c| c.is_alphanumeric() || c == '_')
                                && (made(":=&testing.T{}")
                                    || made(":=new(testing.T)")
                                    || made(":=testing.T{}")));
                    if fake {
                        pretended.push(name);
                    } else if !name.contains(',') && !asserters.contains(&name) && real() {
                        asserters.push(name);
                    }
                }
            }
            let mut w = n.walk();
            stack.extend(n.children(&mut w));
        }
        // `assert := assert.New(&testing.T{})`, unless the package is used
        // under that name as well: `assert.Equal(t, …)`.
        let t = go_testing_names(func, source);
        pretended.retain(|name: &String| {
            let given = |t: &String| {
                let text = format!("{name}.");
                let mut all = written.match_indices(text.as_str());
                all.any(|(at, _)| {
                    let call = written[at..].split_once('(').map_or("", |(_, of)| of);
                    call.starts_with(&format!("{t},"))
                })
            };
            !asserters.contains(name) && !t.iter().any(given)
        });
        Self {
            t,
            asserters,
            pretended,
            own_failures: Vec::new(),
            own_mock_checks: Default::default(),
            expecting: Default::default(),
            suites: Vec::new(),
            defined: Default::default(),
            suite_pkg: file.suite_pkg.clone(),
            aliases: file.aliases.clone(),
            checks: Default::default(),
            fakes: Vec::new(),
            mocks: Vec::new(),
            undecided: false,
            untested: Default::default(),
            untested_locals: Vec::new(),
        }
    }

    /// Reads what the function's own variables are: another name for its
    /// `t`, a struct that embeds it, a test nobody runs, or a mock that
    /// checks itself.
    fn note_locals(
        &mut self,
        func: Node<'_>,
        source: &str,
        carriers: &std::collections::BTreeSet<String>,
        own_failures: &OwnFailures,
        h: &crate::dataflow::helpers::FileHelpers,
    ) {
        let compact = |n: Node<'_>| -> String {
            node_text(n, source)
                .chars()
                .take(200)
                .filter(|c| !c.is_whitespace())
                .collect()
        };
        // The mocks that something is expected of.
        let mut expecting = std::collections::BTreeSet::new();
        crate::walk::preorder(func, |n, _| {
            if n.kind() == "call_expression" {
                note_expectation(n, source, &mut expecting);
            }
            let (name, ty, value) = match n.kind() {
                "short_var_declaration" | "assignment_statement" => {
                    let one = |f: &str| {
                        n.child_by_field_name(f)
                            .filter(|l| l.named_child_count() == 1)
                            .and_then(|l| l.named_child(0))
                    };
                    (one("left"), None, one("right"))
                }
                "var_spec" => (
                    n.child_by_field_name("name"),
                    n.child_by_field_name("type"),
                    n.child_by_field_name("value")
                        .map(|v| v.named_child(0).unwrap_or(v)),
                ),
                "parameter_declaration" => (
                    n.child_by_field_name("name"),
                    n.child_by_field_name("type"),
                    None,
                ),
                _ => return crate::walk::Visit::Descend,
            };
            let Some(name) = name.filter(|n| n.kind() == "identifier") else {
                return crate::walk::Visit::Descend;
            };
            let name = node_text(name, source).trim().to_string();
            let ty = ty.map(compact).unwrap_or_default();
            let text = value.map(compact).unwrap_or_default();
            let handle = |a: &str| self.t.iter().any(|t| t == a) || a.ends_with(".T()");
            let first = value
                .filter(|v| v.kind() == "call_expression")
                .and_then(|v| v.child_by_field_name("arguments"))
                .and_then(|a| a.named_child(0))
                .map(compact);
            let made_by = text.split('(').next().unwrap_or("");
            let made = go_type_name(made_by);
            let kind = if text == "new(testing.T)" {
                "testing.T"
            } else if made_by == "new" {
                first.as_deref().unwrap_or("")
            } else {
                text.trim_start_matches('&').split('{').next().unwrap_or("")
            };
            if self.untested.contains(kind) || self.untested.contains(&ty) {
                self.untested_locals.push(name);
            } else if kind == "testing.T" || (text.is_empty() && ty == "testing.T") {
                self.fakes.push(name);
            } else if handle(&text)
                || text
                    .strip_prefix("testing.TB(")
                    .and_then(|a| a.strip_suffix(')'))
                    .is_some_and(handle)
                || carriers.contains(go_type_name(kind))
                || carriers.contains(go_type_name(&ty))
                || (first.is_some()
                    && h.go_makes
                        .get(made)
                        .is_some_and(|t| carriers.contains(t.trim_start_matches(CHECKED))))
            {
                // `func (t tester) Fatal(a ...any) {}`: its own, whatever
                // the test it holds would do.
                let of = [
                    go_type_name(kind),
                    go_type_name(&ty),
                    h.go_makes
                        .get(made)
                        .map_or("", |t| t.trim_start_matches(CHECKED)),
                ];
                for method in of.iter().filter_map(|t| own_failures.get(*t)).flatten() {
                    self.own_failures.push(format!("{name}.{method}"));
                }
                if !self.t.contains(&name) {
                    self.t.push(name);
                }
            } else if made.starts_with("New")
                && first.as_deref().is_some_and(handle)
                // Mockery's own is seldom committed. One that is, or that is
                // written by hand, says itself whether it checks.
                && h.go_makes
                    .get(made)
                    .map_or(
                        !h.returns_value.contains(made)
                            && made_by.to_ascii_lowercase().contains("mock"),
                        |t| t.starts_with(CHECKED),
                    )
            {
                self.mocks.push(name);
            }
            crate::walk::Visit::Descend
        });
        self.expecting = expecting;
    }

    /// `m.AssertExpectations(t)`, `mock.AssertExpectationsForObjects(t, m)`,
    /// where the test itself expects something of `m`: neither can fail
    /// otherwise. A method that the package defines itself is judged by its
    /// body.
    pub fn is_mock_check(&self, callee: &str, call: Node<'_>, source: &str) -> bool {
        let Some((on, m)) = callee.rsplit_once('.') else {
            return false;
        };
        let m = m.trim();
        if !GO_MOCK_CHECKS.contains(&m) || self.own_mock_checks.contains(m) {
            return false;
        }
        let Some(args) = call.child_by_field_name("arguments") else {
            return false;
        };
        let mut w = args.walk();
        let mut given = args
            .named_children(&mut w)
            .map(|a| super::inert::short(a, source).unwrap_or(""));
        given
            .next()
            .is_some_and(|t| self.is_t(t) || t.ends_with("T()"))
            && match m {
                "AssertExpectations" => self.expecting.contains(on.trim()),
                "AssertExpectationsForObjects" => {
                    given.any(|m| self.expecting.contains(m.trim_start_matches('&')))
                }
                _ => true,
            }
    }

    /// Whether `name` holds a mock that its constructor has checked when the
    /// test ends (`m := mocks.NewStore(t)`).
    pub fn is_checked_mock(&self, name: &str) -> bool {
        self.mocks.iter().any(|m| m == name)
    }

    /// Whether `arg` is a `testing.T` made by hand, which fails no test.
    pub fn is_fake(&self, arg: &str) -> bool {
        let arg = arg.trim();
        arg == "&testing.T{}"
            || arg == "new(testing.T)"
            || self.fakes.iter().any(|f| arg.trim_start_matches('&') == f)
    }

    /// The names of a testify suite test whose receiver is `receiver`;
    /// `defined` holds the methods the package's test files define.
    pub fn of_suite(
        func: Node<'_>,
        source: &str,
        file: &GoFileNames,
        receiver: String,
        defined: std::rc::Rc<std::collections::BTreeSet<String>>,
    ) -> Self {
        let mut names = Self::of(func, source, file);
        names.suites.push(receiver);
        names.defined = defined;
        names
    }

    /// `t.Error(...)`, `t.Fatalf(...)` and the like, on a testing name or
    /// a suite's `s.T()`.
    pub fn is_failure_call(&self, callee: &str) -> bool {
        callee.rsplit_once('.').is_some_and(|(recv, method)| {
            GO_FAILURES.contains(&method)
                && !self.own_failures.iter().any(|f| f == callee)
                && (self.is_t(recv.strip_suffix(".T").unwrap_or(recv))
                    || recv
                        .strip_suffix(".T()")
                        .is_some_and(|s| self.suites.iter().any(|x| x == s)))
        })
    }

    /// The testify method a suite assertion calls (`Equal` for
    /// `s.Equal`, `s.Require().Equal` or `s.Assert().Equal`), or `None`.
    fn suite_assert_method<'c>(&self, compact: &'c str) -> Option<&'c str> {
        let (recv, rest) = compact.split_once('.')?;
        if !self.suites.iter().any(|s| s == recv) {
            return None;
        }
        let method = rest
            .strip_prefix("Require().")
            .or_else(|| rest.strip_prefix("Assert()."))
            .unwrap_or(rest);
        let testify = !method.is_empty()
            && !method.contains(['.', '('])
            && method.starts_with(|c: char| c.is_ascii_uppercase())
            && !SUITE_NON_ASSERTIONS.contains(&method)
            && !self.defined.contains(method);
        testify.then_some(method)
    }

    /// `suite.Run(t, new(MySuite))`: hands the test to a testify suite,
    /// whose methods assert.
    pub fn is_suite_run(&self, callee: &str, first_arg: Option<&str>) -> bool {
        let compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
        let pkg = self.suite_pkg.as_deref().unwrap_or("suite");
        compact.strip_suffix(".Run") == Some(pkg) && first_arg.is_some_and(|a| self.is_t(a.trim()))
    }

    /// `suite.Run(t, new(S))` of a suite that has no test.
    pub fn runs_no_test(&self, call: Node<'_>, source: &str) -> bool {
        if self.untested.is_empty() {
            return false;
        }
        let Some(given) = call
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(1))
        else {
            return false;
        };
        let given = node_text(given, source).trim().trim_start_matches('&');
        let made = given
            .strip_prefix("new(")
            .and_then(|g| g.strip_suffix(')'))
            .or_else(|| given.split_once('{').map(|(ty, _)| ty));
        match made {
            Some(ty) => self.untested.contains(ty.trim()),
            None => self.untested_locals.iter().any(|v| v == given),
        }
    }

    /// A testify assertion: `assert.Equal(t, …)`, or a method on an object
    /// from `assert.New(t)`. The constructors themselves assert nothing.
    pub fn is_assert_call(&self, callee: &str) -> bool {
        let compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
        let compact = in_package(compact, &self.aliases);
        if self.suite_assert_method(&compact).is_some()
            || crate::dataflow::helpers::is_go_check_value(&compact, &self.checks)
        {
            return true;
        }
        if let Some(method) = chained_assert_method(&compact) {
            return !method.contains('.');
        }
        // `s.req.Equal`
        if let Some((recv, method)) = compact.rsplit_once('.')
            && recv.contains('.')
            && self.asserters.iter().any(|a| a == recv)
        {
            return method.starts_with(|c: char| c.is_ascii_uppercase());
        }
        let Some((recv, method)) = compact.split_once('.') else {
            return false;
        };
        if self.pretended.iter().any(|p| p == recv) {
            return false;
        }
        if method == "New" || method.contains('.') {
            return false;
        }
        matches!(recv, "assert" | "require")
            || (!GO_TEST_METHODS.contains(&method) && self.asserters.iter().any(|a| a == recv))
    }

    /// Testify's `assert.Fail(t, "…")` and `require.FailNow(t, "…")`: they
    /// fail the test where they run, and compare nothing.
    pub fn is_outright_failure(&self, callee: &str) -> bool {
        let method = callee.rsplit('.').next().unwrap_or(callee).trim();
        matches!(method, "Fail" | "Failf" | "FailNow" | "FailNowf") && self.is_assert_call(callee)
    }

    /// Whether `callee` is the test's own `t.Run`, and not a method `Run` that
    /// the project has and that asserts.
    pub fn is_t_run(&self, callee: &str) -> bool {
        callee
            .strip_suffix(".Run")
            .is_some_and(|t| self.is_t(t.trim()))
    }

    /// True when `arg` is a testing name (the leading `t` of a testify call).
    pub fn is_t(&self, arg: &str) -> bool {
        self.t.iter().any(|t| t == arg)
    }

    /// The call in package form, `assert.Equal(_,a,b)`, with whitespace
    /// removed, so `a.Equal(x, y)` and `assert.Equal(t, x, y)` read alike.
    pub fn canonical_assert_text(&self, call_text: &str) -> String {
        let compact: String = call_text.chars().filter(|c| !c.is_whitespace()).collect();
        let compact = in_package(compact, &self.aliases);
        if let Some(rest) = chained_assert_method(&compact) {
            return format!("assert.{}", rest.replacen('(', "(_,", 1));
        }
        // `s.Equal(a, b)`, `s.Require().Equal(a, b)`: no leading `t`.
        let skip = self
            .suites
            .iter()
            .flat_map(|s| [format!("{s}.Require()."), format!("{s}.Assert().")])
            .find(|p| compact.starts_with(p.as_str()))
            .map_or(0, |p| p.len());
        if let Some(open) = compact[skip..].find('(').map(|i| i + skip)
            && let Some(method) = self.suite_assert_method(&compact[..open])
        {
            return format!("assert.{method}(_,{}", &compact[open + 1..]);
        }
        let call = compact.find('(').unwrap_or(compact.len());
        if let Some(dot) = compact[..call].rfind('.')
            && let (recv, rest) = (&compact[..dot], &compact[dot + 1..])
            && self.asserters.iter().any(|a| a == recv)
            && let Some((method, args)) = rest.split_once('(')
        {
            return format!("assert.{method}(_,{args}");
        }
        compact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_escape_is_the_letter_that_it_stands_for() {
        for (after, is) in [
            ("n", (Some('\n'), 1)),
            ("u00e9 x", (Some('\u{e9}'), 5)),
            ("u{1F600}x", (Some('\u{1f600}'), 8)),
            ("uD83D\\uDE00x", (Some('\u{1f600}'), 11)),
            // Half of a character, and what is no escape at all.
            ("uD83Dx", (Some('\u{fffd}'), 5)),
            ("u{}", (Some('u'), 1)),
            ("u{", (Some('u'), 1)),
            ("u12", (Some('u'), 1)),
            ("u{fffffffff}", (Some('u'), 1)),
            ("x4", (Some('x'), 1)),
            ("x41", (Some('A'), 3)),
            ("0", (Some('\0'), 1)),
            ("1012", (Some('A'), 3)),
            ("777", (Some('?'), 2)),
            ("\"", (Some('"'), 1)),
            ("\u{e9}", (Some('\u{e9}'), 2)),
            ("\r\nx", (None, 2)),
            ("\u{2028}", (None, 3)),
            ("", (Some('\\'), 0)),
        ] {
            assert_eq!(js_escape(after), is, "{after:?}");
        }
    }

    #[test]
    fn rust_attributes() {
        assert_eq!(rust_test_attribute("#[test]"), Some(TestKind::Normal));
        assert_eq!(
            rust_test_attribute("#[tokio::test(flavor = \"multi_thread\")]"),
            Some(TestKind::Normal)
        );
        assert_eq!(
            rust_test_attribute("#[rstest]"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(
            rust_test_attribute("#[test_case(1, 2 ; \"one\")]"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(rust_test_attribute("#[cfg(test)]"), None);
        assert_eq!(rust_test_attribute("#[tokio::main]"), None);
        assert!(rust_ignore_attribute("#[cfg_attr(windows, ignore)]"));
        assert!(!rust_ignore_attribute("#[cfg_attr(miri, ignore)]"));
        assert!(rust_ignore_attribute(
            "#[cfg_attr(not(feature = \"x\"), ignore = \"slow\")]"
        ));
        assert!(!rust_ignore_attribute("#[cfg_attr(test, derive(Debug))]"));
        assert!(!rust_ignore_attribute(
            "#[cfg_attr(feature = \"ignore\", derive(X))]"
        ));
    }

    #[test]
    fn java_annotations() {
        assert_eq!(java_test_annotation("@Test"), Some(TestKind::Normal));
        assert_eq!(
            java_test_annotation("@org.junit.jupiter.api.Test"),
            Some(TestKind::Normal)
        );
        assert_eq!(
            java_test_annotation("@ParameterizedTest(name = \"{0}\")"),
            Some(TestKind::Parameterised)
        );
        assert_eq!(
            java_test_annotation("@Test(enabled = false)"),
            Some(TestKind::Skipped)
        );
        assert_eq!(java_test_annotation("@TestInstance(PER_CLASS)"), None);
        assert_eq!(java_test_annotation("@Override"), None);
    }

    fn parse(src: &str) -> tree_sitter::Tree {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
        p.parse(src, None).unwrap()
    }

    #[test]
    fn proptest_and_quickcheck_blocks() {
        let src = "proptest! {\n    #![proptest_config(X)]\n    #[test]\n    fn adds(a in 0..10u32) {\n        prop_assert_eq!(a + 0, a);\n        assert!(true);\n    }\n    fn strategy() -> u8 { 1 }\n}\nquickcheck! {\n    fn rev(xs: Vec<u32>) -> bool { xs == xs }\n}\n";
        let t = parse(src);
        let mut w = t.root_node().walk();
        let calls: Vec<_> = t.root_node().children(&mut w).collect();
        let p = rust_macro_tests(calls[0], src);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].name, "adds");
        assert_eq!(rust_token_assertions(p[0].body, src).0, 1);
        let q = rust_macro_tests(calls[1], src);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].name, "rev");
        assert!(q[0].returns);
        assert_eq!(rust_token_assertions(q[0].body, src).0, 0);
    }
}
