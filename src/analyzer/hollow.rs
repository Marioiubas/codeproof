//! Calls that look like an assertion and check nothing as they are written:
//! `pytest.raises(E)` with nothing to run, `assertThat(x);` with nothing said
//! about `x`, `with pytest.raises(Exception)` around an assertion whose own
//! failure it takes for the expected one.

use super::inert::{callee, is, named, short, tail};
use super::node_text;
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::dataflow::js_names::OwnAssert;
use crate::dataflow::py_names::{canonical, holds};
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;
use tree_sitter::Node;

/// Whether nothing under `n` checks anything. `statement` when its value is
/// dropped.
pub(super) fn is_hollow(
    n: Node<'_>,
    statement: bool,
    source: &str,
    family: Family,
    helpers: &FileHelpers,
) -> bool {
    match (family, n.kind()) {
        (Family::Python, "expression_statement") => n
            .named_child(0)
            .is_some_and(|c| c.kind() == "call" && expects_of_nothing(c, source, helpers)),
        (Family::Python, "with_statement") => takes_its_own_failure(n, source, helpers),
        (Family::Python, "assert_statement") => asserts_on_a_mock(n, source, helpers),
        (Family::Java, "expression_statement") => n
            .named_child(0)
            .is_some_and(|c| c.kind() == "method_invocation" && says_nothing(c, source, helpers)),
        (Family::Kotlin, "call_expression") if statement => {
            says_nothing(n, source, helpers) || drops_result(n, source, helpers)
        }
        _ => false,
    }
}

/// The arguments given by position, and whether any is given by name.
fn arguments(call: Node<'_>) -> (Vec<Node<'_>>, bool) {
    let all = call
        .child_by_field_name("arguments")
        .map(named)
        .unwrap_or_default();
    let by_name = all.iter().any(|a| a.kind() == "keyword_argument");
    let by_position = all
        .into_iter()
        .filter(|a| a.kind() != "keyword_argument")
        .collect();
    (by_position, by_name)
}

/// `pytest.raises(ValueError)` and `self.assertRaises(ValueError)` as a
/// statement: a context manager nobody enters.
fn expects_of_nothing(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let Some(f) = call.child_by_field_name("function") else {
        return false;
    };
    let takes = match &*canonical(&helpers.py_names, node_text(f, source), f.start_byte()) {
        "pytest.raises" | "pytest.warns" | "pytest.RaisesGroup" | "self.assertRaises"
        | "self.assertWarns" => 1,
        "self.assertRaisesRegex" | "self.assertWarnsRegex" => 2,
        "pytest.deprecated_call" => 0,
        // The logger and the level: never something to run.
        "self.assertLogs" | "self.assertNoLogs" => 2,
        _ => return false,
    };
    let given = call
        .child_by_field_name("arguments")
        .map(named)
        .unwrap_or_default();
    // `*args` may hold the function to call.
    given.iter().all(|a| !a.kind().contains("splat"))
        && !given.iter().any(|a| {
            a.kind() == "keyword_argument"
                && a.child_by_field_name("name").is_some_and(|k| {
                    matches!(node_text(k, source), "func" | "callable" | "callable_obj")
                })
        })
        && arguments(call).0.len() <= takes
}

/// `with pytest.raises(Exception): assert price() == 100` passes when the
/// assertion fails: an `AssertionError` is an `Exception` too.
fn takes_its_own_failure(with: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let any = named(with)
        .into_iter()
        .filter(|c| c.kind() == "with_clause")
        .flat_map(named)
        .filter_map(|item| {
            let v = item.child_by_field_name("value").unwrap_or(item);
            // `pytest.raises(Exception) as e`
            if v.kind() == "as_pattern" {
                v.named_child(0)
            } else {
                Some(v)
            }
        })
        .any(|call| {
            let Some(f) = call
                .child_by_field_name("function")
                .filter(|_| call.kind() == "call")
            else {
                return false;
            };
            let (types, by_name) = arguments(call);
            matches!(
                &*canonical(&helpers.py_names, node_text(f, source), f.start_byte()),
                "pytest.raises" | "self.assertRaises"
            ) && !by_name
                && types.len() == 1
                && node_text(types[0], source)
                    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                    .any(|t| matches!(t, "Exception" | "BaseException"))
        });
    if !any {
        return false;
    }
    let Some(body) = with.child_by_field_name("body") else {
        return false;
    };
    let mut asserts = false;
    preorder(body, |n, _| {
        match n.kind() {
            "function_definition" | "lambda" => return Visit::Skip,
            "assert_statement" => asserts = true,
            "call" => {
                asserts |= n
                    .child_by_field_name("function")
                    .is_some_and(|f| node_text(f, source).starts_with("self.assert"));
            }
            _ => {}
        }
        if asserts { Visit::Stop } else { Visit::Descend }
    });
    asserts
}

/// The names of a mock's checks with the `assert_` left out.
pub(crate) fn looks_like_a_check(name: &str) -> bool {
    matches!(
        name,
        "called_once_with"
            | "called_with"
            | "called_once"
            | "not_called"
            | "has_calls"
            | "any_call"
            | "awaited_with"
            | "awaited_once"
            | "awaited_once_with"
            | "not_awaited"
            | "has_awaits"
            | "any_await"
    )
}

/// `assert m.called_once_with(3)`: any attribute of a mock is a mock, and
/// true. The method is `assert_called_once_with`.
fn asserts_on_a_mock(assert: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let Some(mut said) = assert.named_child(0) else {
        return false;
    };
    let called = said.kind() == "call";
    if called {
        match said.child_by_field_name("function") {
            Some(f) => said = f,
            None => return false,
        }
    }
    let Some(name) = said
        .child_by_field_name("attribute")
        .filter(|_| said.kind() == "attribute")
    else {
        return false;
    };
    let name = node_text(name, source);
    let receiver = said
        .child_by_field_name("object")
        .map_or("", |o| node_text(o, source).trim());
    // One made in the file; or, where it comes from is not seen, one called
    // so (`mock_send`). requests-mock's `called_once` says what it says.
    let is_mock = holds(&helpers.mocks, receiver)
        || (name != "called_once"
            && !helpers.methods.contains(name)
            && receiver
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w.starts_with("mock_") || w.ends_with("_mock") || w == "mock"));
    is_mock && looks_like_a_check(name)
}

/// The links of a fluent assertion that say what is looked at, or how, or
/// what to print: none of them checks anything.
fn only_describes(name: &str) -> bool {
    matches!(
        name,
        "about"
            | "as"
            | "asString"
            | "describedAs"
            | "extracting"
            | "extractingByKey"
            | "extractingByKeys"
            | "extractingResultOf"
            | "filteredOn"
            | "filteredOnNull"
            | "flatExtracting"
            | "flatMap"
            | "inBinary"
            | "inHexadecimal"
            | "map"
            | "named"
            | "overridingErrorMessage"
            | "prop"
            | "size"
            | "that"
            | "withFailMessage"
            | "withMessage"
            | "withRepresentation"
            | "withStrictTypeChecking"
            | "withThreadDumpOnError"
    ) || ["using", "ignoring", "withComparator", "withEquals"]
        .iter()
        .any(|p| {
            name.strip_prefix(p)
                .is_some_and(|r| r.starts_with(char::is_uppercase))
        })
}

/// `assertThat(x);`, `assertThatCode(() -> …);` and Strikt's
/// `expectThat(x)`, with nothing after them that checks: not
/// `assertThat(x).as("total")` either.
fn says_nothing(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let mut call = call;
    let mut f = match callee(call) {
        Some(f) => f,
        None => return false,
    };
    // `verify(repo).get(3)` is the call that is looked for, and AssertJ's
    // `assertThat(optional).get()` fails for an empty one: Strikt's `get`
    // alone describes.
    let mut linked = false;
    let mut got = false;
    loop {
        let method = tail(f, source).rsplit('.').next().unwrap_or("").trim();
        let receiver = call.child_by_field_name("object").or_else(|| {
            (f.kind() == "navigation_expression")
                .then(|| f.named_child(0))
                .flatten()
        });
        let Some(receiver) = receiver.filter(|r| {
            matches!(r.kind(), "method_invocation" | "call_expression")
                // `assertThat(x).equals(4)` is what every object has.
                && (only_describes(method.trim_matches('`'))
                    || matches!(method, "get" | "equals" | "hashCode"))
        }) else {
            break;
        };
        // `extracting(o -> { assertThat(o.paid()).isTrue(); … })`
        let given = source.get(receiver.end_byte()..call.end_byte());
        if given.is_none_or(|g| g.contains("assert") || g.contains("expect")) {
            return false;
        }
        linked = true;
        got |= method == "get";
        call = receiver;
        f = match callee(call) {
            Some(f) => f,
            None => return false,
        };
    }
    let name = tail(f, source).rsplit('.').next().unwrap_or("").trim();
    if (linked && name == "verify") || (got && name != "expectThat") {
        return false;
    }
    let package = match name {
        "assertThat" | "assertThatCode" | "assertThatObject" | "assertThatIterable"
        | "assertWithMessage" => &["org.assertj.", "com.google.common.truth.", "assertk."][..],
        // `verify(mock)` waits for the call to look for; EasyMock's does not.
        "verify" => &["org.mockito."][..],
        "expectThat" => &["strikt."][..],
        _ => return false,
    };
    let arguments = call
        .child_by_field_name("arguments")
        .or_else(|| {
            named(call)
                .into_iter()
                .find(|c| c.kind() == "value_arguments")
        })
        .map(named)
        .unwrap_or_default();
    // Java names the receiver, Kotlin has it in the callee. One that is too
    // long to read is one all the same: `verify` is then its method, not
    // Mockito's.
    let object = call
        .child_by_field_name("object")
        .or_else(|| (f.kind() == "navigation_expression").then(|| f.named_child(0))?);
    let of_library = object.is_none_or(|o| {
        let last = short(o, source).map(|o| o.rsplit('.').next().unwrap_or(o).trim());
        matches!(last, Some("Assertions" | "Truth" | "Mockito"))
    });
    // Imports come before the first class.
    let header = &source[..source.find("class ").unwrap_or(source.len())];
    // assertk's `assertThat(x, "total")`; Hamcrest's second is the matcher.
    let named_too = arguments.len() == 2
        && header.contains("import assertk.")
        && !header.contains("org.hamcrest.")
        && name == "assertThat";
    // Without a receiver it is what the file imports under that name.
    // WireMock has a `verify` too.
    let wire = name == "verify" && object.is_none() && {
        let by_name = header.lines().find_map(|l| {
            let l = l.trim().trim_end_matches(';');
            l.strip_prefix("import ")
                .and_then(|l| l.trim().strip_suffix(".verify"))
        });
        match by_name {
            Some(from) => !from.contains("org.mockito."),
            None => arguments.first().is_some_and(|a| {
                let asked = callee(*a).map_or("", |f| tail(f, source));
                asked.ends_with("RequestedFor") || asked.ends_with("newRequestPattern")
            }),
        }
    };
    let easy = name == "verify" && header.contains("easymock");
    (arguments.len() == 1 || named_too)
        && !easy
        && !wire
        && of_library
        && !helpers.asserting.contains(name)
        && named(call)
            .last()
            .is_none_or(|l| l.kind() != "annotated_lambda")
        && package.iter().any(|p| header.contains(p))
}

/// `runCatching { assertEquals(…) }.getOrNull()` as a statement: what the
/// block threw is asked for and dropped. `repeat(0) { … }` never runs it.
///
/// What a function given to `onFailure`, `getOrElse` or `onSuccess` throws
/// comes through. But that of `onSuccess` only runs when the block went well: an
/// assertion in the block that fails is lost with it, whatever it would check.
fn drops_result(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    if callee(call).is_some_and(|c| is(c, source, "repeat(0)")) {
        return true;
    }
    let mut n = call;
    let (mut asked, mut checks) = (false, false);
    while let Some(f) = callee(n) {
        if f.kind() != "navigation_expression" {
            let caught = is(f, source, "runCatching");
            return asked && caught && (!checks || can_fail(n, source, helpers));
        }
        let method = tail(f, source).rsplit('.').next().unwrap_or("").trim();
        let given = || {
            let mut of = named(n).into_iter().filter(|c| c.id() != f.id());
            of.next_back().is_some_and(|h| can_fail(h, source, helpers))
        };
        let drops = match method {
            "getOrNull" | "exceptionOrNull" | "getOrDefault" => true,
            "onSuccess" => {
                checks |= given();
                true
            }
            // `.onFailure { println(it) }`, but not `{ throw it }`.
            "onFailure" | "getOrElse" => !given(),
            _ => false,
        };
        let Some(receiver) = f.named_child(0).filter(|_| drops) else {
            return false;
        };
        asked = true;
        n = receiver;
    }
    false
}

/// Kotlin: whether something in `n` throws or asserts, by what it calls and not
/// by the text: `println("no failures")` does not.
fn can_fail(n: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let fails = |called: &str| {
        let (on, name) = called.rsplit_once('.').unwrap_or(("", called));
        let begins = ["assert", "should", "expect", "verify", "check", "require"];
        let word = |p: &&str| {
            let rest = name.strip_prefix(*p);
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_lowercase()))
        };
        let known = match name {
            // `logger.error { it.message }` only writes.
            "error" => !is_logger(on),
            _ => matches!(
                name,
                "fail" | "exitProcess" | "exit" | "getOrThrow" | "TODO"
            ),
        };
        known
            || begins.iter().any(word)
            // Helpers that throw say so: `failWith(it)`, `rethrow(it)`.
            || ["fail", "throw", "rethrow"].iter().any(word)
            || helpers.asserting.contains(name)
    };
    let mut open = vec![n];
    while let Some(n) = open.pop() {
        let name = match n.kind() {
            "throw_expression" => return true,
            // `onSuccess(::assertPaid)`
            "callable_reference" => node_text(n, source).rsplit(':').next(),
            "infix_expression" => n.named_child(1).map(|c| node_text(c, source)),
            "binary_expression" => typed_call(node_text(n, source)),
            _ => callee(n).map(|f| tail(f, source)),
        };
        if name.is_some_and(|name| fails(name.trim())) {
            return true;
        }
        open.extend(named(n));
    }
    false
}

/// `logger`, `AuditLog`, `this.log`, `LoggerFactory.getLogger(X::class.java)`,
/// `DBLogger`, and not `blogger`, `dialog`, `catalog` or `CATALOG`.
fn is_logger(on: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        let whole = r"(?:^|[^bB])logg(?:er|ing)|Logg(?:er|ing)|(?:^|[^B])LOGG(?:ER|ING)|(?i:slf4j|logback|log4j)|^(?:[lL]|(?i:k?logs?\d*))$";
        let words = r"(?i:timber|(?:app|sys|my|audit)logs?)(?:[^a-z]|$)";
        let part =
            r"Logs?(?:[^a-z]|$)|(?:^|[^A-Za-z])logs?(?:[^a-z]|$)|(?:^|[^A-Z])LOGS?(?:[^A-Z]|$)";
        Regex::new(&format!("{whole}|{words}|{part}")).expect("a pattern")
    });
    static DOORS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[lL]og(?:In|Out)").expect("a pattern"));
    NAMES.is_match(&DOORS.replace_all(on, ""))
}

/// `Assertions.fail<Unit>(it)`, `fail<Unit> { "x" }`: with one argument the
/// grammar reads two comparisons. Gives what it calls, without what stands
/// before (`it.message ?: fail<Unit>("x")`).
fn typed_call(text: &str) -> Option<&str> {
    let (before, rest) = text.split_once('<')?;
    let (types, given) = rest.split_once('>')?;
    let before = before.trim_end();
    let plain = |c: char| c.is_alphanumeric() || "_.".contains(c);
    let start = before.trim_end_matches(plain).len();
    let called = &before[start..];
    let kind = |c: char| plain(c) || "<?*, ".contains(c);
    let given = given.trim_start_matches(['>', '?']);
    // Not within a string.
    (before.matches('"').count().is_multiple_of(2)
        && !called.is_empty()
        && !types.is_empty()
        && types.chars().all(kind)
        && (given.starts_with('(') || given.trim_start().starts_with('{')))
    .then_some(called)
}

/// `self.assertTrue(price(), 100)`, `assert.ok(price(), 100)`: the second
/// operand is the message, so this only checks that the first is truthy.
/// Gives what is checked, and what is not.
pub(super) fn misplaced<'s>(
    n: Node<'_>,
    callee_text: &str,
    source: &'s str,
    family: Family,
    helpers: &FileHelpers,
) -> Option<(&'s str, &'s str)> {
    let operands = match (family, n.kind()) {
        (Family::Python, "assert_statement") => named(n),
        (Family::Python, "call")
            if callee_text.strip_prefix("self.").is_some_and(|m| {
                matches!(m, "assertTrue" | "assertFalse")
                    // The project's own may compare the two.
                    && !helpers.methods.contains(m)
            }) =>
        {
            arguments(n).0
        }
        (Family::JavaScript, "call_expression")
            if match callee_text {
                "assert" => helpers.js_names.own_assert == OwnAssert::No,
                "assert.ok" => helpers.js_names.own_assert != OwnAssert::Yes,
                _ => false,
            } =>
        {
            n.child_by_field_name("arguments").map(named)?
        }
        // Minitest's and Test::Unit's with one operand: `assert v, 99`.
        (Family::Ruby, "call")
            if n.child_by_field_name("receiver").is_none()
                && RUBY_ONE_OPERAND.contains(&callee_text)
                // The project's own may compare the two.
                && helpers.verdict(n).is_none()
                && !helpers.calls.contains_key(callee_text)
                && !helpers.asserting.contains(callee_text) =>
        {
            n.child_by_field_name("arguments").map(named)?
        }
        _ => return None,
    };
    let [subject, message] = operands[..] else {
        return None;
    };
    // A test's own yes or no, with an odd message.
    let is_condition = answers_yes_or_no(subject, source)
        || (family == Family::Ruby && is_ruby_condition(subject, source))
        || matches!(
            subject.kind(),
            "comparison_operator" | "not_operator" | "boolean_operator" | "true" | "false"
        )
        || (subject.kind() == "unary_expression" && node_text(subject, source).starts_with('!'))
        || (subject.kind() == "binary_expression"
            && subject.child_by_field_name("operator").is_some_and(|o| {
                node_text(o, source).contains(['=', '<', '>', '&', '|'])
                    || matches!(node_text(o, source), "in" | "instanceof")
            }));
    let is_value = match family {
        Family::Ruby => is_ruby_value(message, source, &helpers.ruby_constants),
        _ => is_value(message, source),
    };
    (is_value && !is_condition).then(|| {
        let shown = |n| short(n, source).unwrap_or("…");
        (shown(subject), shown(message))
    })
}

/// Ruby's assertions whose second operand is a message.
const RUBY_ONE_OPERAND: &[&str] = &[
    "assert",
    "refute",
    "assert_nil",
    "refute_nil",
    "assert_not_nil",
    "assert_empty",
    "refute_empty",
    "assert_not_empty",
    "assert_not",
    "assert_true",
    "assert_false",
];

/// `a == b`, `!paid`, `list.include?(3)`; but `v.nil?` says little of `v`.
fn is_ruby_condition(subject: Node<'_>, source: &str) -> bool {
    let text = |field: &str| {
        subject
            .child_by_field_name(field)
            .map_or("", |c| node_text(c, source).trim())
    };
    match subject.kind() {
        "binary" => {
            text("operator").contains(['=', '<', '>', '&', '|', '~'])
                || matches!(text("operator"), "and" | "or")
        }
        "unary" => matches!(text("operator"), "!" | "not" | "defined?"),
        "call" => text("method").ends_with('?') && text("method") != "nil?",
        _ => false,
    }
}

/// Whether Ruby cannot have been given `message` to print: a number, yes, no
/// or nothing, a list or hash with nothing worked out in it,
/// a constant that holds one of these, or a class of Ruby's own.
fn is_ruby_value(message: Node<'_>, source: &str, constants: &BTreeSet<String>) -> bool {
    const CLASSES: &[&str] = &[
        "Array",
        "FalseClass",
        "Float",
        "Hash",
        "Integer",
        "NilClass",
        "Numeric",
        "String",
        "Symbol",
        "TrueClass",
    ];
    let name = node_text(message, source).trim();
    match message.kind() {
        // `:failed_to_price` says what is wrong, and so does `message: "…"`.
        "simple_symbol" => false,
        "pair" if name.starts_with("message:") => false,
        "constant" => CLASSES.contains(&name) || constants.contains(name),
        _ => is_ruby_literal(message),
    }
}

/// Ruby: the constants to which a file only gives what is no message:
/// `WANT = 4`.
pub(super) fn ruby_constants(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let (mut values, mut others) = (BTreeSet::new(), BTreeSet::new());
    preorder(root, |n, _| {
        if n.kind() == "assignment"
            && let Some(name) = n.child_by_field_name("left")
            && name.kind() == "constant"
        {
            let name = node_text(name, source).trim().to_string();
            match n.child_by_field_name("right").is_some_and(is_ruby_literal) {
                true => values.insert(name),
                false => others.insert(name),
            };
        }
        Visit::Descend
    });
    &values - &others
}

fn is_ruby_literal(value: Node<'_>) -> bool {
    if value.kind() == "string" {
        return false;
    }
    let mut literal = true;
    preorder(value, |n, _| {
        let kind = n.kind();
        let holds = matches!(
            kind,
            "array" | "hash" | "pair" | "range" | "unary" | "comment"
        );
        if !n.is_named() || holds {
            return Visit::Descend;
        }
        literal &= matches!(
            kind,
            "integer"
                | "float"
                | "rational"
                | "complex"
                | "true"
                | "false"
                | "nil"
                | "simple_symbol"
                | "hash_key_symbol"
                | "string_array"
                | "symbol_array"
        ) || kind == "string" && n.named_child_count() <= 1 && {
            let part = n.named_child(0);
            part.is_none_or(|p| p.kind() == "string_content")
        };
        if literal { Visit::Skip } else { Visit::Stop }
    });
    literal
}

/// `isinstance(v, int)`, `path.is_file()`, `s.startsWith("a")`: comparing one
/// with a number is not what was meant.
fn answers_yes_or_no(subject: Node<'_>, source: &str) -> bool {
    let Some(f) = subject
        .child_by_field_name("function")
        .filter(|_| matches!(subject.kind(), "call" | "call_expression"))
    else {
        return false;
    };
    let f = tail(f, source);
    let name = f.rsplit('.').next().unwrap_or(f).trim();
    matches!(
        name,
        "all"
            | "any"
            | "callable"
            | "endswith"
            | "endsWith"
            | "every"
            | "exists"
            | "hasattr"
            | "includes"
            | "isinstance"
            | "issubclass"
            | "some"
            | "startswith"
            | "startsWith"
    ) || ["is_", "has_"].iter().any(|p| name.starts_with(p))
        || ["is", "has"].iter().any(|p| {
            name.strip_prefix(p)
                .is_some_and(|r| r.starts_with(char::is_uppercase))
        })
}

/// Whether a message is a value to compare with: a number, or a list or
/// dictionary with nothing worked out in it. `(r.status_code, r.text)` tells
/// whoever reads the failure what was there.
fn is_value(message: Node<'_>, source: &str) -> bool {
    let number = |n: Node<'_>| {
        matches!(n.kind(), "integer" | "float" | "number")
            // `-1`
            || (matches!(n.kind(), "unary_operator" | "unary_expression")
                && n.named_child(0)
                    .is_some_and(|c| matches!(c.kind(), "integer" | "float" | "number")))
    };
    if number(message) || matches!(message.kind(), "true" | "false") {
        return true;
    }
    let collection = |kind: &str| {
        matches!(
            kind,
            "list" | "tuple" | "dictionary" | "set" | "array" | "object"
        )
    };
    if !collection(message.kind()) {
        return false;
    }
    let mut literal = true;
    preorder(message, |n, _| {
        let kind = n.kind();
        if !n.is_named() || collection(kind) || kind == "pair" || kind == "comment" {
            return Visit::Descend;
        }
        let plain = number(n)
            || matches!(
                kind,
                "true" | "false" | "none" | "null" | "undefined" | "property_identifier"
            )
            || (matches!(kind, "string" | "template_string" | "concatenated_string") && {
                let t = node_text(n, source);
                // An f-string, a template.
                !t.contains(['{', '$'])
            });
        literal &= plain;
        if literal { Visit::Skip } else { Visit::Stop }
    });
    literal
}
