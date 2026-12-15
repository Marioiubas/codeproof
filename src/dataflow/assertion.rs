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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Python,
    JavaScript,
    Rust,
    Java,
    Go,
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
    parse(family, text).is_some_and(|c| check_always_passes(family, &c))
}

/// True when `check` holds whatever the code under test does.
pub fn check_always_passes(family: Family, check: &Check) -> bool {
    match check {
        Check::Equal(a, b) => {
            same_operand(a, b)
                || (literal_bool(b) == Some(true) && truth(family, a) == Some(true))
                || (literal_bool(a) == Some(true) && truth(family, b) == Some(true))
                || (literal_bool(b) == Some(false) && truth(family, a) == Some(false))
                || (literal_bool(a) == Some(false) && truth(family, b) == Some(false))
        }
        Check::NotEqual(a, b) => {
            let (a, b) = (strip_parens(a), strip_parens(b));
            is_literal(a) && is_literal(b) && norm(a) != norm(b)
        }
        Check::Truthy(a) => truth(family, a) == Some(true),
        Check::Falsy(a) => truth(family, a) == Some(false),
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
    }
}

fn parse_python(text: &str) -> Option<Check> {
    if let Some(rest) = text.strip_prefix("assert")
        && rest.starts_with([' ', '(', '\t'])
    {
        let args = split_args(rest.trim());
        // `assert (x, "msg")` is a non-empty tuple; `assert x, "msg"` is
        // an expression and a message.
        return Some(Check::Truthy(args.first()?.to_string()));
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
        "assertTrue" | "assert_" => Some(Check::Truthy(args.first()?.to_string())),
        "assertFalse" => Some(Check::Falsy(args.first()?.to_string())),
        _ => None,
    }
}

fn parse_js(text: &str) -> Option<Check> {
    let text = text.strip_prefix("await ").unwrap_or(text).trim();
    if text.starts_with("expect(") || text.starts_with("expect.soft(") {
        let (_, actual, rest) = split_call(text)?;
        return parse_js_chain(actual.trim(), rest);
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
    let negated = segments.contains(&"not");
    let actual = actual.to_string();
    let check = match *segments.last()? {
        "toBe" | "toEqual" | "toStrictEqual" | "equal" | "equals" | "eql" | "eq" => {
            Check::Equal(actual, arg.filter(|a| !a.is_empty())?.to_string())
        }
        "toBeTrue" | "true" => Check::Equal(actual, "true".into()),
        "toBeFalse" | "false" => Check::Equal(actual, "false".into()),
        "toBeTruthy" | "ok" => Check::Truthy(actual),
        "toBeFalsy" => Check::Falsy(actual),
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
    let (callee, args, rest) = split_call(text)?;
    let method = last_segment(callee);
    let args = split_args(args);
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
        let mut last = None;
        let mut cur = chain.trim().to_string();
        while let Some(stripped) = cur.strip_prefix('.') {
            let (name, a, after) = split_call(stripped)?;
            last = Some((name.to_string(), a.to_string()));
            cur = after.trim().to_string();
        }
        let (name, arg) = last?;
        let arg = arg.trim().to_string();
        return match name.as_str() {
            "isEqualTo" | "isSameAs" | "containsExactly" => Some(Check::Equal(subject, arg)),
            "isNotEqualTo" | "isNotSameAs" => Some(Check::NotEqual(subject, arg)),
            "isTrue" => Some(Check::Equal(subject, "true".into())),
            "isFalse" => Some(Check::Equal(subject, "false".into())),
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
            let (a, b) = match args.len() {
                2 => (args[0], args[1]),
                3 if is_msg(args[0]) && !is_msg(args[2]) => (args[1], args[2]),
                3 => (args[0], args[1]),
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
    let e = strip_parens(expr.trim());
    if e.is_empty() {
        return None;
    }
    let (and_op, or_op): (&[&str], &[&str]) = match family {
        Family::Python => (&[" and "], &[" or "]),
        _ => (&["&&"], &["||"]),
    };
    if let Some((l, r)) = split_top(e, or_op) {
        return match (truth(family, l), truth(family, r)) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        };
    }
    if let Some((l, r)) = split_top(e, and_op) {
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
        } else if is_literal(l) && is_literal(r) {
            Some(norm(l) == norm(r))
        } else {
            None
        }?;
        return Some(if op { equal } else { !equal });
    }
    if family != Family::Python
        && let Some(rest) = e.strip_prefix('!')
        && !rest.starts_with('=')
    {
        return truth(family, rest).map(|t| !t);
    }
    literal_truth(family, e)
}

/// A boolean literal in any family.
fn literal_bool(e: &str) -> Option<bool> {
    match strip_parens(e.trim()) {
        "true" | "True" => Some(true),
        "false" | "False" => Some(false),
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
    if family == Family::Python && matches!(e, "[]" | "()" | "{}" | "\"\"" | "''") {
        return Some(false);
    }
    if let Ok(n) = e.replace('_', "").parse::<f64>() {
        return Some(n != 0.0);
    }
    if matches!(family, Family::Python | Family::JavaScript) && is_string_literal(e) {
        return Some(e.len() > 2);
    }
    None
}

/// `x == x`, `x is x`, `x === x`: the same pure operand on both sides.
fn same_operand(a: &str, b: &str) -> bool {
    let (a, b) = (strip_parens(a.trim()), strip_parens(b.trim()));
    crate::analyzer::is_pure_repeat(a) && norm(a) == norm(b)
}

fn is_literal(e: &str) -> bool {
    let e = e.trim();
    literal_bool(e).is_some()
        || matches!(e, "None" | "null" | "nil" | "undefined")
        || e.replace('_', "").parse::<f64>().is_ok()
        || is_string_literal(e)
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
    chars: std::str::CharIndices<'a>,
}

impl<'a> Scanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            chars: s.char_indices(),
        }
    }

    /// The next character outside a string literal.
    fn next_code(&mut self) -> Option<(usize, char)> {
        let (i, c) = self.chars.next()?;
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
    let bytes = e.as_bytes();
    while let Some((i, c)) = it.next_code() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' | '!' if depth == 0 => {
                let prev = if i > 0 { bytes[i - 1] } else { b' ' };
                if matches!(prev, b'<' | b'>' | b'=' | b'!') {
                    continue;
                }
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
