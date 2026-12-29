//! One assertion model, shared by every language.
//!
//! An assertion's text is read into a [`Check`]: two operands compared for
//! equality, identity or inequality, or one operand required to be truthy
//! or falsy. One rule then decides whether the check can fail at all, so
//! `self.assertEqual(x, x)`, `assert.strictEqual(x, x)`, `assert!(x == x)`,
//! `assertEquals("msg", x, x)` and `assert.Equal(t, x, x)` are judged
//! alike (CP004), and `assert not False` folds to a constant.
//!
//! A call compared with itself (`f() == f()`) is a repeatability check,
//! which can fail, so it is never a tautology.

/// The language an assertion is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Family {
    Python,
    JavaScript,
    Rust,
    Java,
    Go,
    Kotlin,
    CSharp,
    Ruby,
}

/// What an assertion checks, with operands as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// The operands are equal (or the same object).
    Equal(String, String),
    /// The operands differ.
    NotEqual(String, String),
    /// The operand is truthy.
    Truthy(String),
    /// The operand is falsy.
    Falsy(String),
}

impl Check {
    fn negated(self) -> Check {
        match self {
            Check::Equal(a, b) => Check::NotEqual(a, b),
            Check::NotEqual(a, b) => Check::Equal(a, b),
            Check::Truthy(a) => Check::Falsy(a),
            Check::Falsy(a) => Check::Truthy(a),
        }
    }
}

/// True when the assertion in `text` cannot fail.
pub fn is_tautological(family: Family, text: &str) -> bool {
    // Assertions are short; a pathological one (a 100k-term chain inside a
    // macro, which no depth guard sees) is not worth folding.
    if text.len() > MAX_ASSERTION_LEN {
        return false;
    }
    RUST_QUOTES.with(|q| q.set(family == Family::Rust));
    parse(family, text).is_some_and(|c| check_always_passes(family, &c))
}

/// True when the assertion in `text` is a tautology, or a literal that
/// fails (`assert(false)`): that marks a line which must not be reached,
/// and checks it well. `assert 2 == 3` is no such idiom.
pub fn is_constant(family: Family, text: &str) -> bool {
    if is_tautological(family, text) {
        return true;
    }
    if text.len() > MAX_ASSERTION_LEN {
        return false;
    }
    match parse(family, text) {
        Some(Check::Truthy(a)) => literal_truth(family, strip_parens(&a)) == Some(false),
        Some(Check::Falsy(a)) => literal_truth(family, strip_parens(&a)) == Some(true),
        Some(Check::Equal(a, b)) => {
            matches!((literal_bool(&a), literal_bool(&b)), (Some(a), Some(b)) if a != b)
        }
        _ => false,
    }
}

/// Longest assertion text the model reads.
const MAX_ASSERTION_LEN: usize = 4096;

/// Deepest nesting of `not`/`!`/`and`/`or` that [`truth`] folds.
const MAX_FOLD_DEPTH: usize = 64;

thread_local! {
    /// In Rust, `'` opens a char literal only (`'a'`, `'\n'`); a lifetime
    /// (`&'static str`) opens nothing.
    static RUST_QUOTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True when `check` holds whatever the code under test does.
pub fn check_always_passes(family: Family, check: &Check) -> bool {
    match check {
        Check::Equal(a, b) => {
            (same_operand(a, b) && !(family == Family::Ruby && ruby_sends_message(a)))
                || (literal_bool(b) == Some(true) && truth(family, a) == Some(true))
                || (literal_bool(a) == Some(true) && truth(family, b) == Some(true))
                || (literal_bool(b) == Some(false) && truth(family, a) == Some(false))
                || (literal_bool(a) == Some(false) && truth(family, b) == Some(false))
        }
        Check::NotEqual(a, b) => literal_equal(strip_parens(a), strip_parens(b)) == Some(false),
        Check::Truthy(a) => truth(family, a) == Some(true),
        Check::Falsy(a) => truth(family, a) == Some(false),
    }
}

/// The two operands a check requires to be equal, `assert a == b` included.
pub fn compared(check: Check) -> Option<(String, String)> {
    match check {
        Check::Equal(a, b) => Some((a, b)),
        Check::Truthy(e) => {
            let (a, equal, b) = split_comparison(Family::Python, strip_parens(e.trim()))?;
            equal.then(|| (a.trim().to_string(), b.trim().to_string()))
        }
        _ => None,
    }
}

/// Reads an assertion statement, call or macro into a [`Check`].
pub fn parse(family: Family, text: &str) -> Option<Check> {
    let text = text.trim().trim_end_matches(';').trim();
    match family {
        Family::Python => parse_python(text),
        Family::JavaScript => parse_js(text),
        Family::Rust => parse_rust(text),
        Family::Java => parse_java(text),
        Family::Go => parse_go(text),
        Family::Kotlin => parse_kotlin(text),
        Family::CSharp => parse_csharp(text),
        Family::Ruby => parse_ruby(text),
    }
}

/// Kotlin: JUnit and `kotlin.test` calls read as in Java (named arguments
/// `expected = a` included), and Kotest matchers, infix (`a shouldBe b`)
/// or called (`a.shouldBe(b)`).
fn parse_kotlin(text: &str) -> Option<Check> {
    for (op, equal) in [(" shouldNotBe ", false), (" shouldBe ", true)] {
        if let Some((a, b)) = split_top(text, &[op]) {
            let (a, b) = (a.to_string(), b.to_string());
            return Some(if equal {
                Check::Equal(a, b)
            } else {
                Check::NotEqual(a, b)
            });
        }
    }
    if let Some((callee, args, rest)) = split_call(text)
        && rest.trim().is_empty()
        && let Some((subject, method)) = callee.rsplit_once('.')
        && matches!(method.trim(), "shouldBe" | "shouldNotBe")
    {
        let (a, b) = (subject.trim().to_string(), args.trim().to_string());
        return Some(if method.trim() == "shouldBe" {
            Check::Equal(a, b)
        } else {
            Check::NotEqual(a, b)
        });
    }
    // MockK: `verify(atLeast = 0) { mail.send(any()) }`.
    if let Some((callee, args, _)) = split_call(text)
        && matches!(callee.trim(), "verify" | "coVerify")
    {
        let args: Vec<String> = split_args(args)
            .iter()
            .map(|a| a.replace(' ', ""))
            .collect();
        if args.iter().any(|a| a == "atLeast=0") && !args.iter().any(|a| a.starts_with("atMost")) {
            return Some(Check::Truthy("true".into()));
        }
    }
    // `assertTrue { true }`, `assertTrue("message") { true }`
    if let Some((callee, body)) = text.strip_suffix('}').and_then(|t| t.split_once('{')) {
        let callee = callee.split('(').next().unwrap_or("").trim();
        let said = matches!(last_segment(callee), "assertTrue" | "assertFalse" | "check");
        let body = body.trim();
        if said && !body.contains(['{', '\n', ';']) && !callee.contains(' ') {
            return Some(match last_segment(callee) {
                "assertFalse" => Check::Falsy(body.to_string()),
                _ => Check::Truthy(body.to_string()),
            });
        }
    }
    // `assertEquals(expected = 1, actual = x)`: drop the argument names,
    // then read it as JUnit. Named arguments may come in either order;
    // equality is symmetric, so the order does not matter.
    let (callee, args, rest) = split_call(text)?;
    let unnamed: Vec<String> = split_args(args)
        .iter()
        .map(|a| match a.split_once('=') {
            Some((name, v))
                if !v.starts_with('=')
                    && !name.ends_with(['!', '<', '>', '='])
                    && name.trim().chars().all(|c| c.is_alphanumeric() || c == '_') =>
            {
                v.trim().to_string()
            }
            _ => a.to_string(),
        })
        .collect();
    parse_java(&format!("{callee}({}){rest}", unnamed.join(", ")))
}

/// C#: xUnit (`Assert.Equal`), NUnit (`Assert.That(a, Is.EqualTo(b))`,
/// `Assert.AreEqual`), MSTest (`Assert.AreEqual`, `Assert.IsTrue`),
/// FluentAssertions (`a.Should().Be(b)`) and Shouldly (`a.ShouldBe(b)`).
fn parse_csharp(text: &str) -> Option<Check> {
    let (callee, args, rest) = split_call(text)?;
    let callee_ng = strip_generic(callee);
    // FluentAssertions: `subject.Should().Be(x)`.
    if let Some(subject) = callee_ng.strip_suffix(".Should")
        && args.trim().is_empty()
    {
        let chain = rest.trim().strip_prefix('.')?;
        let (name, arg, after) = split_call(chain)?;
        if !after.trim().is_empty() {
            return None;
        }
        let first = split_args(arg).first().map(|s| s.to_string());
        let subject = subject.trim().to_string();
        return match strip_generic(name) {
            "Be" | "BeSameAs" | "Equal" => Some(Check::Equal(subject, first?)),
            "NotBe" | "NotBeSameAs" => Some(Check::NotEqual(subject, first?)),
            "BeTrue" => Some(Check::Equal(subject, "true".into())),
            "BeFalse" => Some(Check::Equal(subject, "false".into())),
            _ => None,
        };
    }
    if !rest.trim().is_empty() {
        return None;
    }
    let args = split_args(args);
    // Moq: `m.Verify(x => x.Send(), Times.AtLeast(0))`.
    if callee_ng.ends_with(".Verify") && args.last().is_some_and(|a| *a == "Times.AtLeast(0)") {
        return Some(Check::Truthy("true".into()));
    }
    // Shouldly: `subject.ShouldBe(x)`.
    if let Some((subject, method)) = callee_ng.rsplit_once('.')
        && matches!(
            method,
            "ShouldBe" | "ShouldNotBe" | "ShouldBeTrue" | "ShouldBeFalse"
        )
        && !subject.trim_end().ends_with("Assert")
    {
        let s = subject.trim().to_string();
        return match method {
            "ShouldBe" => Some(Check::Equal(s, args.first()?.to_string())),
            "ShouldNotBe" => Some(Check::NotEqual(s, args.first()?.to_string())),
            "ShouldBeTrue" => Some(Check::Equal(s, "true".into())),
            _ => Some(Check::Equal(s, "false".into())),
        };
    }
    let (class, method) = callee_ng.rsplit_once('.')?;
    if !matches!(last_segment(class), "Assert" | "ClassicAssert") {
        return None;
    }
    match method {
        "Equal" | "AreEqual" | "Same" | "AreSame" | "StrictEqual" => Some(Check::Equal(
            args.first()?.to_string(),
            args.get(1)?.to_string(),
        )),
        "NotEqual" | "AreNotEqual" | "NotSame" | "AreNotSame" | "NotStrictEqual" => Some(
            Check::NotEqual(args.first()?.to_string(), args.get(1)?.to_string()),
        ),
        "True" | "IsTrue" => Some(Check::Truthy(args.first()?.to_string())),
        "False" | "IsFalse" => Some(Check::Falsy(args.first()?.to_string())),
        "That" => match args.len() {
            1 => Some(Check::Truthy(args[0].to_string())),
            _ => {
                let (name, inner, after) = split_call(args[1])?;
                if !after.trim().is_empty() {
                    return None;
                }
                match name.trim() {
                    "Is.EqualTo" | "Is.SameAs" => {
                        Some(Check::Equal(args[0].to_string(), inner.trim().to_string()))
                    }
                    "Is.Not.EqualTo" => Some(Check::NotEqual(
                        args[0].to_string(),
                        inner.trim().to_string(),
                    )),
                    _ => None,
                }
            }
        },
        _ => None,
    }
}

/// `Assert.Equal<int>` → `Assert.Equal`.
fn strip_generic(callee: &str) -> &str {
    let c = callee.trim();
    match c.find('<') {
        Some(i) if c.ends_with('>') => &c[..i],
        _ => c,
    }
}

/// `name args` or `name(args)` (Ruby calls need no parentheses):
/// the name and the argument text.
fn ruby_call(text: &str) -> Option<(&str, &str)> {
    let t = text.trim();
    let end = t
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '?' || c == '!'))
        .unwrap_or(t.len());
    let (name, rest) = t.split_at(end);
    if name.is_empty() {
        return None;
    }
    if rest.starts_with('(') {
        let (_, args, after) = split_call(t)?;
        if after.trim().is_empty() {
            return Some((name, args));
        }
        return None;
    }
    if rest.is_empty() || rest.starts_with([' ', '\t']) {
        return Some((name, rest.trim()));
    }
    None
}

/// Ruby: Minitest (`assert_equal a, b`, `assert x`, `refute x`) and RSpec
/// (`expect(a).to eq(b)`, `expect(a).not_to eq b`, `be(true)`,
/// `be_truthy`).
fn parse_ruby(text: &str) -> Option<Check> {
    if let Some((callee, args, rest)) = split_call(text)
        && matches!(callee, "expect" | "wait_for")
    {
        let subject = args.trim().to_string();
        let rest = rest.trim().strip_prefix('.')?;
        let (positive, matcher) = if let Some(m) = rest.strip_prefix("to_not") {
            (false, m)
        } else if let Some(m) = rest.strip_prefix("not_to") {
            (false, m)
        } else {
            (true, rest.strip_prefix("to")?)
        };
        let matcher = strip_parens(matcher.trim());
        let (name, arg) = ruby_call(matcher)?;
        let arg = strip_parens(arg).to_string();
        let check = match name {
            "eq" | "eql" | "equal" | "be" if !arg.is_empty() => Check::Equal(subject, arg),
            "be_truthy" if arg.is_empty() => Check::Truthy(subject),
            "be_falsey" | "be_falsy" if arg.is_empty() => Check::Falsy(subject),
            _ => return None,
        };
        return Some(if positive { check } else { check.negated() });
    }
    let (name, args) = ruby_call(text)?;
    let args = split_args(args);
    match name {
        "assert_equal" | "assert_same" => Some(Check::Equal(
            args.first()?.to_string(),
            args.get(1)?.to_string(),
        )),
        "refute_equal" | "refute_same" => Some(Check::NotEqual(
            args.first()?.to_string(),
            args.get(1)?.to_string(),
        )),
        "assert" => Some(Check::Truthy(args.first()?.to_string())),
        "refute" => Some(Check::Falsy(args.first()?.to_string())),
        _ => None,
    }
}

fn parse_python(text: &str) -> Option<Check> {
    if let Some(rest) = text.strip_prefix("assert")
        && rest.starts_with([' ', '(', '\t'])
    {
        let args = split_args(rest.trim());
        let first = args.first()?;
        // `assert (x, "msg")` asserts a non-empty tuple, which is always
        // true; `assert x, "msg"` is an expression and a message.
        let inner = strip_parens(first);
        if inner.len() < first.len() && split_args(inner).len() >= 2 {
            return Some(Check::Truthy("True".into()));
        }
        return Some(Check::Truthy(first.to_string()));
    }
    let (callee, args, _) = split_call(text)?;
    let method = last_segment(callee);
    let args = split_args(args);
    let pair = || Some((args.first()?.to_string(), args.get(1)?.to_string()));
    match method {
        "assertEqual"
        | "assertEquals"
        | "assertIs"
        | "assertAlmostEqual"
        | "assertAlmostEquals"
        | "assertListEqual"
        | "assertDictEqual"
        | "assertSetEqual"
        | "assertTupleEqual"
        | "assertSequenceEqual"
        | "assertMultiLineEqual"
        | "assertCountEqual"
        | "assert_equal"
        | "assert_array_equal"
        | "assert_allclose"
        | "assert_almost_equal"
        | "assert_frame_equal"
        | "assert_series_equal" => pair().map(|(a, b)| Check::Equal(a, b)),
        "assertNotEqual" | "assertNotEquals" | "assertIsNot" | "assertNotAlmostEqual" => {
            pair().map(|(a, b)| Check::NotEqual(a, b))
        }
        "assertGreaterEqual" => pair().map(|(a, b)| Check::Truthy(format!("{a} >= {b}"))),
        "assertGreater" => pair().map(|(a, b)| Check::Truthy(format!("{a} > {b}"))),
        "assertLessEqual" => pair().map(|(a, b)| Check::Truthy(format!("{a} <= {b}"))),
        "assertLess" => pair().map(|(a, b)| Check::Truthy(format!("{a} < {b}"))),
        "assertIn" => pair().map(|(a, b)| Check::Truthy(format!("{a} in {b}"))),
        "assertTrue" | "assert_" => Some(Check::Truthy(args.first()?.to_string())),
        "assertFalse" => Some(Check::Falsy(args.first()?.to_string())),
        _ => None,
    }
}

fn parse_js(text: &str) -> Option<Check> {
    let text = &*super::helpers::without_types(text);
    if text.starts_with("expect(") || text.starts_with("expect.soft(") {
        let (_, actual, rest) = split_call(text)?;
        return parse_js_chain(actual.trim(), rest);
    }
    // should-style: `x.should.equal(y)`, `x.should.be.true`.
    if let Some((actual, rest)) = js_should_split(text) {
        return parse_js_chain(strip_parens(actual.trim()), rest);
    }
    let (callee, args, _) = split_call(text)?;
    let args = split_args(args);
    let (recv, method) = match callee.rsplit_once('.') {
        Some((r, m)) => (last_segment(r), m),
        None => ("", callee),
    };
    if recv.is_empty() {
        return match method {
            "assert" | "ok" => Some(Check::Truthy(args.first()?.to_string())),
            _ => None,
        };
    }
    // node `assert.*`, Chai `assert.*`, AVA and node:test `t.*`.
    if !matches!(recv, "assert" | "t") {
        return None;
    }
    let pair = || Some((args.first()?.to_string(), args.get(1)?.to_string()));
    match method {
        "equal" | "strictEqual" | "deepEqual" | "deepStrictEqual" | "equals" | "eql" | "is"
        | "same" | "deepInclude" | "sameMembers" => pair().map(|(a, b)| Check::Equal(a, b)),
        "notEqual" | "notStrictEqual" | "notDeepEqual" | "notDeepStrictEqual" | "not"
        | "notSame" => pair().map(|(a, b)| Check::NotEqual(a, b)),
        "ok" | "isOk" | "isTrue" | "true" | "truthy" | "assert" => {
            Some(Check::Truthy(args.first()?.to_string()))
        }
        "notOk" | "isNotOk" | "isFalse" | "false" | "falsy" => {
            Some(Check::Falsy(args.first()?.to_string()))
        }
        _ => None,
    }
}

/// A should-style chain (`x.should.equal(y)`, `(a === b).should.be.true`):
/// the subject and the matcher chain after `.should`, split at the first
/// top-level `.should` that is followed by a matcher. `should.equal(a, b)`
/// (should.js's static form) has no subject and is not split.
pub fn js_should_split(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut it = Scanner::new(text);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '.' if depth == 0 && text[i..].starts_with(".should.") => {
                let actual = text[..i].trim();
                let rest = &text[i + ".should".len()..];
                if actual.is_empty() || rest.trim() == "." {
                    return None;
                }
                return Some((actual, rest));
            }
            _ => {}
        }
    }
    None
}

/// The matcher chain after `expect(actual)`: `.toBe(x)`, `.not.toEqual(x)`,
/// `.to.be.true`, `.to.deep.equal(x)`.
fn parse_js_chain(actual: &str, rest: &str) -> Option<Check> {
    let rest = rest.trim();
    let (path, arg) = match split_call(rest) {
        Some((path, arg, after)) => {
            if !after.trim().is_empty() {
                return None;
            }
            (path, Some(arg.trim()))
        }
        None => (rest, None),
    };
    let segments: Vec<&str> = path
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments
        .iter()
        .any(|s| matches!(*s, "resolves" | "rejects"))
    {
        // The operand is a promise's eventual value, not the promise.
        return None;
    }
    let negated = segments.contains(&"not");
    let actual = actual.to_string();
    let check = match &*super::helpers::without_types(segments.last()?) {
        "toBe" | "toEqual" | "toStrictEqual" | "equal" | "equals" | "eql" | "eq" => {
            Check::Equal(actual, arg.filter(|a| !a.is_empty())?.to_string())
        }
        "toBeTrue" | "true" => Check::Equal(actual, "true".into()),
        "toBeFalse" | "false" => Check::Equal(actual, "false".into()),
        "toBeTruthy" | "ok" => Check::Truthy(actual),
        "toBeFalsy" => Check::Falsy(actual),
        "toBeGreaterThanOrEqual" | "least" | "gte" => {
            Check::Truthy(format!("{} >= {}", actual.trim(), arg?))
        }
        "toBeGreaterThan" | "above" | "gt" => {
            Check::Truthy(format!("{} > {}", actual.trim(), arg?))
        }
        // `expect([r]).toContain(r)`
        "toContain" => Check::Truthy(format!("{}.includes({})", actual.trim(), arg?)),
        _ => return None,
    };
    Some(if negated { check.negated() } else { check })
}

fn parse_rust(text: &str) -> Option<Check> {
    let (name, rest) = text.split_once('!')?;
    let name = last_segment(name.trim());
    let rest = rest.trim();
    let inner = rest
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .or_else(|| rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .or_else(|| rest.strip_prefix('{').and_then(|s| s.strip_suffix('}')))?;
    let args = split_args(inner);
    let pair = || Some((args.first()?.to_string(), args.get(1)?.to_string()));
    match name {
        "assert" | "debug_assert" | "prop_assert" => Some(Check::Truthy(args.first()?.to_string())),
        "assert_eq" | "debug_assert_eq" | "prop_assert_eq" => {
            pair().map(|(a, b)| Check::Equal(a, b))
        }
        "assert_ne" | "debug_assert_ne" | "prop_assert_ne" => {
            pair().map(|(a, b)| Check::NotEqual(a, b))
        }
        _ => None,
    }
}

fn parse_java(text: &str) -> Option<Check> {
    // The keyword: `assert total == 6 : "total";`. The `:` of a `?` is not
    // told from that of a message.
    if let Some(said) = text.strip_prefix("assert")
        && said.starts_with(|c: char| c == '(' || c.is_whitespace())
    {
        let (said, _) = split_top(said, &[":"]).unwrap_or((said, ""));
        return (!said.contains('?')).then(|| Check::Truthy(said.trim().to_string()));
    }
    let (callee, args, rest) = split_call(text)?;
    let method = last_segment(callee);
    let args = split_args(args);
    // Mockito: `verify(mail, atLeast(0)).send(x)`.
    if method == "verify" && args.iter().skip(1).any(|a| last_segment(a) == "atLeast(0)") {
        return Some(Check::Truthy("true".into()));
    }
    if matches!(method, "assertThat" | "that" | "assertWithMessage") && !rest.trim().is_empty() {
        // AssertJ / Truth: `assertThat(a).isEqualTo(b)`, possibly after
        // `.as("…")` or `assertWithMessage("…").that(a)`.
        let (subject, chain) = if method == "assertWithMessage" {
            let rest = rest.trim().strip_prefix('.')?;
            let (_, subject, chain) = split_call(rest)?;
            (subject.to_string(), chain.to_string())
        } else {
            (args.first()?.to_string(), rest.to_string())
        };
        let mut calls = Vec::new();
        let mut cur = chain.trim().to_string();
        while let Some(stripped) = cur.strip_prefix('.') {
            let (name, a, after) = split_call(stripped)?;
            calls.push((name.to_string(), a.to_string()));
            cur = after.trim().to_string();
        }
        let (name, arg) = calls.pop()?;
        // Only descriptions may come before the check: `extracting(...)`
        // and the like change the subject.
        if !calls.iter().all(|(n, _)| {
            matches!(
                n.as_str(),
                "as" | "describedAs" | "withFailMessage" | "overridingErrorMessage"
            )
        }) {
            return None;
        }
        let arg = arg.trim().to_string();
        return match name.as_str() {
            "isEqualTo" | "isSameAs" | "containsExactly" => Some(Check::Equal(subject, arg)),
            "isNotEqualTo" | "isNotSameAs" => Some(Check::NotEqual(subject, arg)),
            "isTrue" => Some(Check::Equal(subject, "true".into())),
            "isFalse" => Some(Check::Equal(subject, "false".into())),
            // One of what is given is the subject.
            "isIn" if split_args(&arg).iter().any(|a| same_operand(a, &subject)) => {
                Some(Check::Truthy("true".into()))
            }
            "isGreaterThanOrEqualTo" | "isAtLeast" => {
                Some(Check::Truthy(format!("{subject} >= {arg}")))
            }
            "isGreaterThan" => Some(Check::Truthy(format!("{subject} > {arg}"))),
            _ => None,
        };
    }
    let is_msg = |s: &str| is_string_literal(s.trim());
    match method {
        "assertEquals"
        | "assertArrayEquals"
        | "assertIterableEquals"
        | "assertSame"
        | "assertNotEquals"
        | "assertNotSame" => {
            // JUnit 4 puts a message first, JUnit 5 last; a third
            // non-message argument is a delta.
            // Without types, `assertEquals(m, x, y)` with a non-literal
            // message reads only as JUnit 4 when the last two agree.
            let (a, b) = match args.len() {
                2 => (args[0], args[1]),
                3 if is_msg(args[0]) && !is_msg(args[2]) => (args[1], args[2]),
                3 if is_msg(args[2]) || number(args[2]).is_some() => (args[0], args[1]),
                3 if same_operand(args[1], args[2]) => (args[1], args[2]),
                3 => return None,
                4 if is_msg(args[3]) => (args[0], args[1]),
                4 => (args[1], args[2]),
                _ => return None,
            };
            let (a, b) = (a.to_string(), b.to_string());
            if method.starts_with("assertNot") {
                Some(Check::NotEqual(a, b))
            } else {
                Some(Check::Equal(a, b))
            }
        }
        "assertTrue" | "assertFalse" => {
            let cond = match args.len() {
                1 => args[0],
                2 if is_msg(args[0]) => args[1],
                2 => args[0],
                _ => return None,
            }
            .to_string();
            if method == "assertTrue" {
                Some(Check::Truthy(cond))
            } else {
                Some(Check::Falsy(cond))
            }
        }
        "assertThat" => {
            // Hamcrest: `assertThat([reason,] actual, is(expected))`.
            let (actual, matcher) = match args.len() {
                2 => (args[0], args[1]),
                3 => (args[1], args[2]),
                _ => return None,
            };
            let mut m = matcher.trim();
            loop {
                let (name, inner, after) = split_call(m)?;
                if !after.trim().is_empty() {
                    return None;
                }
                match last_segment(name) {
                    "is" | "equalTo" | "sameInstance" | "theInstance" => {
                        let inner = inner.trim();
                        if split_call(inner).is_some_and(|(n, _, r)| {
                            r.trim().is_empty()
                                && matches!(last_segment(n), "is" | "equalTo" | "sameInstance")
                        }) {
                            m = inner;
                            continue;
                        }
                        return Some(Check::Equal(actual.to_string(), inner.to_string()));
                    }
                    _ => return None,
                }
            }
        }
        _ => None,
    }
}

fn parse_go(text: &str) -> Option<Check> {
    let (callee, args, _) = split_call(text)?;
    let (recv, method) = callee.rsplit_once('.')?;
    if !matches!(last_segment(recv), "assert" | "require") {
        return None;
    }
    let args = split_args(args);
    // `Equalf` and the like take a format after the operands.
    let method = method
        .strip_suffix('f')
        .filter(|m| {
            matches!(
                *m,
                "Equal"
                    | "EqualValues"
                    | "Exactly"
                    | "Same"
                    | "NotEqual"
                    | "NotSame"
                    | "True"
                    | "False"
            )
        })
        .unwrap_or(method);
    // The first argument is the `*testing.T` (`_` once canonicalised).
    let pair = || Some((args.get(1)?.to_string(), args.get(2)?.to_string()));
    match method {
        "Equal" | "EqualValues" | "Exactly" | "Same" | "ElementsMatch" => {
            pair().map(|(a, b)| Check::Equal(a, b))
        }
        "NotEqual" | "NotEqualValues" | "NotSame" => pair().map(|(a, b)| Check::NotEqual(a, b)),
        "True" => Some(Check::Truthy(args.get(1)?.to_string())),
        "False" => Some(Check::Falsy(args.get(1)?.to_string())),
        _ => None,
    }
}

/// Whether `expr` is always true or always false, when that can be told
/// from its text alone: literals, negation, a pure operand compared with
/// itself, and `and`/`or` of those.
pub fn truth(family: Family, expr: &str) -> Option<bool> {
    if expr.len() > MAX_ASSERTION_LEN {
        return None;
    }
    truth_at(family, expr, 0)
}

fn truth_at(family: Family, expr: &str, depth: usize) -> Option<bool> {
    if depth > MAX_FOLD_DEPTH {
        return None;
    }
    let truth = |family: Family, e: &str| truth_at(family, e, depth + 1);
    let e = strip_parens(expr.trim());
    if e.is_empty() {
        return None;
    }
    let (and_op, or_op): (&[&str], &[&str]) = match family {
        Family::Python => (&[" and "], &[" or "]),
        _ => (&["&&"], &["||"]),
    };
    if let Some((l, r)) = split_top(e, or_op) {
        if has_complement(family, l, r, or_op) {
            return Some(true);
        }
        return match (truth(family, l), truth(family, r)) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        };
    }
    if let Some((l, r)) = split_top(e, and_op) {
        if has_complement(family, l, r, and_op) {
            return Some(false);
        }
        return match (truth(family, l), truth(family, r)) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        };
    }
    if family == Family::Python
        && let Some(rest) = e
            .strip_prefix("not ")
            .or_else(|| e.starts_with("not(").then(|| &e[3..]))
    {
        return truth(family, rest).map(|t| !t);
    }
    if let Some((l, op, r)) = split_comparison(family, e) {
        let (l, r) = (strip_parens(l), strip_parens(r));
        let equal = if same_operand(l, r) {
            Some(true)
        } else {
            literal_equal(l, r).or_else(|| {
                // `len(x) != -1`
                let negative = |n: &str| number(n).is_some_and(|n| n < 0.0);
                ((is_length(l) && negative(r)) || (is_length(r) && negative(l))).then_some(false)
            })
        }?;
        return Some(if op { equal } else { !equal });
    }
    // `assert!(5 > 4)` is left to the reader; what never holds is known.
    let never = || numbers_in_order(e).filter(|holds| !holds);
    if let Some(holds) = length_against_zero(e).or_else(never) {
        return Some(holds);
    }
    if is_among(family, e) {
        return Some(true);
    }
    if family != Family::Python
        && let Some(rest) = e.strip_prefix('!')
        && !rest.starts_with('=')
    {
        return truth(family, rest).map(|t| !t);
    }
    literal_truth(family, e)
}

/// What a comparison of two numbers says: `1 > 2` never holds.
pub(crate) fn numbers_in_order(e: &str) -> Option<bool> {
    let at = e.find(['<', '>'])?;
    let (l, r) = (&e[..at], &e[at + 1..]);
    let (or_equal, r) = r.strip_prefix('=').map_or((false, r), |r| (true, r));
    let (l, r) = (number(l.trim())?, number(r.trim())?);
    let less = e[at..].starts_with('<');
    Some((or_equal && l == r) || if less { l < r } else { l > r })
}

/// Whether an operand of `l op r` is the exact opposite of another one, so
/// that one of them always holds: `r.is_ok() || r.is_err()`,
/// `x is None or x is not None`, `v || !v`.
fn has_complement(family: Family, l: &str, r: &str, op: &[&str]) -> bool {
    let mut seen: Vec<(String, bool)> = Vec::new();
    let mut rest = Some(r);
    let mut part = l;
    // More operands than anyone writes by hand are not compared.
    for _ in 0..32 {
        if let Some((key, holds)) = condition_key(family, part) {
            if seen.iter().any(|(k, h)| *k == key && *h != holds) {
                return true;
            }
            seen.push((key, holds));
        }
        let Some(next) = rest else { break };
        (part, rest) = match split_top(next, op) {
            Some((a, b)) => (a, Some(b)),
            None => (next, None),
        };
    }
    false
}

/// A condition as what it asks and the answer it wants: `!r.is_err()` and
/// `r.is_ok()` ask the same with the same answer. `None` for one that may
/// change between two evaluations (`next() || !next()`).
fn condition_key(family: Family, e: &str) -> Option<(String, bool)> {
    const OPPOSITES: [(&str, &str); 6] = [
        (".is_ok()", ".is_err()"),
        (".is_some()", ".is_none()"),
        (".isPresent()", ".isEmpty()"),
        (".isSuccess", ".isFailure"),
        (".present?", ".blank?"),
        (".any?", ".none?"),
    ];
    // A Ruby call needs no parentheses (`stack.pop`).
    let pure = |o: &str| {
        crate::analyzer::is_pure_repeat(o) && !(family == Family::Ruby && ruby_sends_message(o))
    };
    let mut e = strip_parens(e.trim());
    let mut holds = true;
    loop {
        let inner = match family {
            Family::Python => e
                .strip_prefix("not ")
                .or_else(|| e.starts_with("not(").then(|| &e[3..])),
            _ => e.strip_prefix('!').filter(|r| !r.starts_with('=')),
        };
        // `!a == b` negates `a` in the languages with `!`, but the whole
        // comparison in Python.
        let Some(inner) =
            inner.filter(|_| family == Family::Python || split_comparison(family, e).is_none())
        else {
            break;
        };
        e = strip_parens(inner.trim());
        holds = !holds;
    }
    if let Some((l, equal, r)) = split_comparison(family, e) {
        let (l, r) = (strip_parens(l), strip_parens(r));
        let pure = |o: &str| pure(o) || literal_truth(family, o).is_some();
        return (pure(l) && pure(r)).then(|| (format!("{}=={}", norm(l), norm(r)), holds == equal));
    }
    for (yes, no) in OPPOSITES {
        for (suffix, answer) in [(yes, true), (no, false)] {
            if let Some(on) = e.strip_suffix(suffix)
                && pure(on)
            {
                return Some((format!("{}{yes}", norm(on)), holds == answer));
            }
        }
    }
    // A question asked without arguments (`v.is_empty()`, `list.empty?`).
    let on = match e.strip_suffix("()").unwrap_or(e).rsplit_once('.') {
        Some((on, q)) if q.starts_with("is") || q.ends_with('?') => on,
        _ => e,
    };
    pure(on).then(|| (norm(e), holds))
}

/// `r in [r]`, `[r].includes(r)`: looked for in a list that is written with
/// it. A set, `r in {r}`, also asks for its hash.
fn is_among(family: Family, e: &str) -> bool {
    let (list, sought) = match family {
        Family::Python => match split_top(e, &[" in "]) {
            // `r not in [r]`
            Some((l, _)) if l.trim_end().ends_with(" not") => return false,
            Some((l, r)) => (r.trim(), l.trim()),
            None => return false,
        },
        Family::JavaScript => {
            let Some((list, rest)) = split_top(e, &[".includes("]) else {
                return false;
            };
            let Some(sought) = rest.strip_suffix(')') else {
                return false;
            };
            (list.trim(), sought.trim())
        }
        _ => return false,
    };
    let inner = [('[', ']'), ('(', ')')]
        .iter()
        .find_map(|(open, close)| list.strip_prefix(*open)?.strip_suffix(*close));
    // `(r)` is `r`.
    inner.is_some_and(|i| {
        !(list.starts_with('(') && !i.contains(','))
            && split_args(i).iter().any(|a| same_operand(a, sought))
    })
}

/// `len(x) >= 0` and `x.length > -1` always hold, and `len(x) < 0` never
/// does: a length is not negative. `None` for any other expression.
fn length_against_zero(e: &str) -> Option<bool> {
    let (l, op, r) = [" >= ", " < ", " <= ", " > "]
        .iter()
        .find_map(|op| split_top(e, &[op]).map(|(l, r)| (l.trim(), op.trim(), r.trim())))?;
    // As if the length came first.
    let (op, to) = if is_length(l) {
        (op, number(r)?)
    } else if is_length(r) {
        let turned = match op {
            ">=" => "<=",
            "<=" => ">=",
            "<" => ">",
            _ => "<",
        };
        (turned, number(l)?)
    } else {
        return None;
    };
    match op {
        ">=" if to <= 0.0 => Some(true),
        ">" if to < 0.0 => Some(true),
        "<" if to <= 0.0 => Some(false),
        "<=" if to < 0.0 => Some(false),
        _ => None,
    }
}

/// `len(x)`, `x.len()`, `x.length`, `x.size()`, `x.Count`: a length, by the
/// spelling every one of these languages gives it. So is how often a mock
/// was called.
fn is_length(e: &str) -> bool {
    if e.contains([' ', '+', '-', '*', '/', '&', '|']) {
        return false;
    }
    if let Some((callee, _, after)) = split_call(e)
        && after.trim().is_empty()
        && callee == "len"
    {
        return true;
    }
    [
        ".len()",
        ".length",
        ".length()",
        ".size()",
        ".Length",
        ".Count",
        ".call_count",
        ".await_count",
    ]
    .iter()
    .any(|s| e.ends_with(s))
}

/// A boolean literal in any family.
fn literal_bool(e: &str) -> Option<bool> {
    let e = strip_parens(e.trim());
    // Java's and Kotlin's boxed constants: `assertTrue(Boolean.TRUE)`.
    let e = e.strip_prefix("java.lang.").unwrap_or(e);
    match e {
        "true" | "True" | "Boolean.TRUE" => Some(true),
        "false" | "False" | "Boolean.FALSE" => Some(false),
        _ => None,
    }
}

fn literal_truth(family: Family, e: &str) -> Option<bool> {
    if let Some(b) = literal_bool(e) {
        return Some(b);
    }
    match e {
        "None" | "null" | "nil" | "undefined" => return Some(false),
        _ => {}
    }
    if family == Family::Ruby {
        // Only `nil` and `false` are falsy: `0` and `""` are true.
        return (number(e).is_some() || is_string_literal(e) || e.starts_with(':')).then_some(true);
    }
    if family == Family::Python && matches!(e, "[]" | "()" | "{}" | "\"\"" | "''") {
        return Some(false);
    }
    if let Some(n) = number(e) {
        return Some(n != 0.0);
    }
    if matches!(family, Family::Python | Family::JavaScript) && is_string_literal(e) {
        return Some(e.len() > 2);
    }
    None
}

/// Ruby calls need no parentheses: `stack.pop` sends a message each time
/// it is evaluated, so `expect(stack.pop).to eq(stack.pop)` can fail. Only
/// a literal or a local name is a pure repeat.
fn ruby_sends_message(operand: &str) -> bool {
    let o = strip_parens(operand.trim());
    number(o).is_none() && (o.contains('.') || o.contains('[') || o.contains("::"))
}

/// `x == x`, `x is x`, `x === x`: the same pure operand on both sides.
fn same_operand(a: &str, b: &str) -> bool {
    let (a, b) = (strip_parens(a.trim()), strip_parens(b.trim()));
    // A fresh object (`[]`, `{}`, `new Foo`) is a new identity each time,
    // and `i++` changes between the sides.
    let fresh =
        a.starts_with(['[', '{']) || a.starts_with("new ") || a.contains("++") || a.contains("--");
    crate::analyzer::is_pure_repeat(a) && !fresh && norm(a) == norm(b)
}

/// A numeric literal's value: decimal (with `_` separators), or hex.
fn number(e: &str) -> Option<f64> {
    let t = e.trim();
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b.trim()),
        None => (false, t),
    };
    let v = if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        i64::from_str_radix(&hex.replace('_', ""), 16).ok()? as f64
    } else {
        if !body.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            || !body
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '_' | 'e' | 'E' | '+' | '-'))
        {
            return None;
        }
        body.replace('_', "").parse::<f64>().ok()?
    };
    Some(if neg { -v } else { v })
}

/// Whether two literals are equal, compared by value within one kind
/// (numbers, strings, booleans, null): `None` across kinds, where the
/// answer depends on the language's coercions (`1 == '1'`, `0 == False`).
fn literal_equal(a: &str, b: &str) -> Option<bool> {
    let (a, b) = (a.trim(), b.trim());
    if let (Some(x), Some(y)) = (number(a), number(b)) {
        return Some(x == y);
    }
    if is_string_literal(a) && is_string_literal(b) {
        return Some(a[1..a.len() - 1] == b[1..b.len() - 1]);
    }
    if let (Some(x), Some(y)) = (literal_bool(a), literal_bool(b)) {
        return Some(x == y);
    }
    let null = |e: &str| matches!(e, "None" | "null" | "nil" | "undefined");
    if null(a) && null(b) {
        return Some(a == b);
    }
    None
}

fn is_string_literal(e: &str) -> bool {
    let b = e.as_bytes();
    if b.len() < 2 {
        return false;
    }
    let q = b[0];
    if !matches!(q, b'"' | b'\'' | b'`') || b[b.len() - 1] != q {
        return false;
    }
    if q == b'`' && e.contains("${") {
        return false;
    }
    // A single literal: no unescaped quote of its own kind inside.
    let inner = &e[1..e.len() - 1];
    let mut escaped = false;
    for c in inner.bytes() {
        if escaped {
            escaped = false;
        } else if c == b'\\' {
            escaped = true;
        } else if c == q {
            return false;
        }
    }
    true
}

/// Whitespace removed outside string literals, for comparing operands.
fn norm(e: &str) -> String {
    let mut out = String::with_capacity(e.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in e.chars() {
        if let Some(q) = quote {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

/// Removes parentheses that wrap the whole expression.
fn strip_parens(e: &str) -> &str {
    let mut e = e.trim();
    while e.starts_with('(') && e.ends_with(')') && closes_at_end(e) {
        e = e[1..e.len() - 1].trim();
    }
    e
}

/// True when the `(` at the start of `e` is closed by its last character.
fn closes_at_end(e: &str) -> bool {
    let mut depth = 0i32;
    let mut it = Scanner::new(e);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return i == e.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

/// Walks a source fragment, skipping string literals.
struct Scanner<'a> {
    s: &'a str,
    chars: std::str::CharIndices<'a>,
}

impl<'a> Scanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s,
            chars: s.char_indices(),
        }
    }

    /// The next character outside a string literal.
    fn next_code(&mut self) -> Option<(usize, char)> {
        let (i, c) = self.chars.next()?;
        let rust = RUST_QUOTES.with(std::cell::Cell::get);
        if c == '\'' && rust {
            // A char literal is `'x'` or an escape; anything else is a
            // lifetime or label.
            let rest = &self.s[i + 1..];
            let mut it = rest.chars();
            let first = it.next();
            let is_char = match first {
                Some('\\') => true,
                Some(_) => it.next() == Some('\''),
                None => false,
            };
            if !is_char {
                return Some((i, c));
            }
        }
        if matches!(c, '"' | '\'' | '`') {
            // A Rust lifetime or char literal is short; any quote opens a
            // literal that ends at the next unescaped quote of its kind.
            let mut escaped = false;
            for (_, d) in self.chars.by_ref() {
                if escaped {
                    escaped = false;
                } else if d == '\\' {
                    escaped = true;
                } else if d == c {
                    break;
                }
            }
            return Some((i, ' '));
        }
        Some((i, c))
    }
}

/// `callee(args)rest`: the callee, the argument text and what follows the
/// closing parenthesis.
fn split_call(text: &str) -> Option<(&str, &str, &str)> {
    let open = {
        let mut it = Scanner::new(text);
        loop {
            let (i, c) = it.next_code()?;
            if c == '(' {
                break i;
            }
        }
    };
    let mut depth = 0i32;
    let mut it = Scanner::new(&text[open..]);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    let close = open + i;
                    return Some((
                        text[..open].trim(),
                        &text[open + 1..close],
                        &text[close + 1..],
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

/// Arguments split at top-level commas, trimmed, empties dropped.
fn split_args(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut it = Scanner::new(args);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(args[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(args[start..].trim());
    out.retain(|a| !a.is_empty());
    out
}

/// Splits at the first top-level occurrence of any of `ops`.
fn split_top<'a>(e: &'a str, ops: &[&str]) -> Option<(&'a str, &'a str)> {
    let mut depth = 0i32;
    let mut it = Scanner::new(e);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if depth == 0 => {
                for op in ops {
                    if e[i..].starts_with(op) {
                        return Some((&e[..i], &e[i + op.len()..]));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// A top-level equality or identity comparison: `(lhs, is_equal, rhs)`.
fn split_comparison(family: Family, e: &str) -> Option<(&str, bool, &str)> {
    let mut depth = 0i32;
    let mut it = Scanner::new(e);
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            // The first `=`/`!` of an operator is reached first, so `<=`,
            // `>=` and the tail of `==` never match here.
            '=' | '!' if depth == 0 => {
                let rest = &e[i..];
                for (op, eq) in [("===", true), ("!==", false), ("==", true), ("!=", false)] {
                    if rest.starts_with(op) {
                        return Some((&e[..i], eq, &e[i + op.len()..]));
                    }
                }
            }
            ' ' if depth == 0 && family == Family::Python => {
                let rest = &e[i..];
                if rest.starts_with(" is not ") {
                    return Some((&e[..i], false, &e[i + 8..]));
                }
                if rest.starts_with(" is ") {
                    return Some((&e[..i], true, &e[i + 4..]));
                }
            }
            _ => {}
        }
    }
    None
}

fn last_segment(path: &str) -> &str {
    path.trim().rsplit(['.', ':']).next().unwrap_or(path).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_folding() {
        let py = Family::Python;
        assert_eq!(truth(py, "not False"), Some(true));
        assert_eq!(truth(py, "not not True"), Some(true));
        assert_eq!(truth(py, "(x == x)"), Some(true));
        assert_eq!(truth(py, "x is x"), Some(true));
        assert_eq!(truth(py, "x is not x"), Some(false));
        assert_eq!(truth(py, "not None"), Some(true));
        assert_eq!(truth(py, "not []"), Some(true));
        assert_eq!(truth(py, "\"text\""), Some(true));
        assert_eq!(truth(py, "1 == 1 and True"), Some(true));
        assert_eq!(truth(py, "f() == f()"), None);
        assert_eq!(truth(py, "x == y"), None);
        assert_eq!(truth(py, "x"), None);
        let js = Family::JavaScript;
        assert_eq!(truth(js, "!false"), Some(true));
        assert_eq!(truth(js, "x === x"), Some(true));
        assert_eq!(truth(js, "x !== x"), Some(false));
        assert_eq!(truth(js, "true === isValid(x)"), None);
        assert_eq!(truth(js, "a || true"), Some(true));
        assert_eq!(truth(Family::Rust, "x != y"), None);
    }

    #[test]
    fn spellings_parse_to_one_check() {
        let eq = |a: &str, b: &str| Some(Check::Equal(a.into(), b.into()));
        assert_eq!(
            parse(Family::Python, "self.assertEqual(x, y)"),
            eq("x", "y")
        );
        assert_eq!(parse(Family::JavaScript, "expect(x).toBe(y)"), eq("x", "y"));
        assert_eq!(
            parse(Family::JavaScript, "expect(x).to.deep.equal(y)"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::JavaScript, "expect(x).not.toBe(y)"),
            Some(Check::NotEqual("x".into(), "y".into()))
        );
        assert_eq!(
            parse(Family::JavaScript, "assert.strictEqual(x, y)"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::Rust, "assert_eq!(x, y, \"msg {}\", z)"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::Java, "assertEquals(\"msg\", x, y)"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::Java, "assertEquals(x, y, \"msg\")"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::Java, "assertThat(x).as(\"d\").isEqualTo(y)"),
            eq("x", "y")
        );
        assert_eq!(
            parse(Family::Java, "assertThat(x, is(equalTo(y)))"),
            eq("x", "y")
        );
        assert_eq!(parse(Family::Go, "assert.Equal(t, x, y)"), eq("x", "y"));
        assert_eq!(
            parse(Family::Python, "assert x == y, \"a, b\""),
            Some(Check::Truthy("x == y".into()))
        );
    }
}
