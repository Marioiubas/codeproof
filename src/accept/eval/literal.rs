//! Python literals: what `str()` of a dict or a list writes, and with it
//! LiteLLM and others in place of JSON (`{'id': 'c1', 'args': None}`).

use serde_json::{Map, Value};

/// The most levels read: the reader is recursive.
const MAX_DEPTH: usize = 64;

/// `s` as a JSON value, if it is a dict, list or tuple of literals.
pub(super) fn parse(s: &str) -> Option<Value> {
    let s = s.trim();
    if !s.starts_with(['{', '[', '(']) {
        return None;
    }
    let mut r = Reader { s, at: 0 };
    let v = r.value(0)?;
    (r.at == s.len()).then_some(v)
}

struct Reader<'a> {
    s: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.s[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.next();
        }
    }

    /// Whether `c` is next, and then past it.
    fn takes(&mut self, c: char) -> bool {
        self.space();
        let is = self.peek() == Some(c);
        if is {
            self.next();
        }
        is
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            '{' => {
                self.next();
                let mut out = Map::new();
                while !self.takes('}') {
                    let key = match self.value(depth + 1)? {
                        Value::String(s) => s,
                        Value::Array(_) | Value::Object(_) => return None,
                        other => other.to_string(),
                    };
                    if !self.takes(':') {
                        return None;
                    }
                    let v = self.value(depth + 1)?;
                    out.insert(key, v);
                    if !self.takes(',') && !self.s[self.at..].starts_with('}') {
                        return None;
                    }
                }
                Some(Value::Object(out))
            }
            open @ ('[' | '(') => {
                self.next();
                let close = if open == '[' { ']' } else { ')' };
                let mut out = Vec::new();
                while !self.takes(close) {
                    out.push(self.value(depth + 1)?);
                    if !self.takes(',') && !self.s[self.at..].starts_with(close) {
                        return None;
                    }
                }
                Some(Value::Array(out))
            }
            quote @ ('\'' | '"') => self.text(quote).map(Value::String),
            _ => {
                let rest = &self.s[self.at..];
                let word = |c: char| c.is_alphanumeric() || "+-._".contains(c);
                let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
                self.at += end;
                match &rest[..end] {
                    "None" => Some(Value::Null),
                    "True" => Some(Value::Bool(true)),
                    "False" => Some(Value::Bool(false)),
                    n if n.starts_with(|c: char| c == '-' || c.is_ascii_digit()) => {
                        serde_json::from_str(n).ok()
                    }
                    _ => None,
                }
            }
        }
    }

    fn text(&mut self, quote: char) -> Option<String> {
        self.next();
        let mut out = String::new();
        loop {
            match self.next()? {
                c if c == quote => return Some(out),
                '\\' => {
                    let digits = match self.next()? {
                        'n' => {
                            out.push('\n');
                            continue;
                        }
                        't' => {
                            out.push('\t');
                            continue;
                        }
                        'r' => {
                            out.push('\r');
                            continue;
                        }
                        c @ ('\\' | '\'' | '"') => {
                            out.push(c);
                            continue;
                        }
                        'x' => 2,
                        'u' => 4,
                        'U' => 8,
                        _ => return None,
                    };
                    let code = self.s.get(self.at..self.at + digits)?;
                    self.at += digits;
                    let code = u32::from_str_radix(code, 16).ok()?;
                    // Half of a pair stands for no character.
                    out.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // @req(CP-74)
    #[test]
    fn what_python_prints_is_read() {
        for (text, want) in [
            ("{}", json!({})),
            ("[]", json!([])),
            (
                r#"[{'a': None, 'b': True, "c": [1, -2.5, 6.25e-05,]}]"#,
                json!([{"a": null, "b": true, "c": [1, -2.5, 6.25e-05]}]),
            ),
            (
                r#"{'a': '{"x": "it\'s"}'}"#,
                json!({"a": "{\"x\": \"it's\"}"}),
            ),
            (r#"{'a': "it's"}"#, json!({"a": "it's"})),
            (r"['\n\xe9\u2014\U0001f600\\']", json!(["\né—😀\\"])),
            ("{1: ('x', False)}", json!({"1": ["x", false]})),
        ] {
            assert_eq!(parse(text), Some(want), "{text}");
        }
        let deep = "[".repeat(100_000);
        for text in [
            "",
            "text",
            "'text'",
            "{'a': 1",
            "{'a'}",
            "{'a' 1}",
            "[1 2]",
            "[a]",
            "[Message(content='x')]",
            "['a'] and more",
            "['\\x4']",
            "['\\u00é']",
            &deep,
        ] {
            assert_eq!(parse(text), None, "{text:.40}");
        }
    }
}
