//! A small, strict XML reader for test results files. It reports elements,
//! and comments as such: CDATA and text cannot pass for results, and a document
//! that ends early or whose tags do not match is an error, never a shorter
//! list of results.

/// One start or end of an element. An empty element (`<a/>`) gives both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event<'a> {
    /// The name without its namespace prefix, and the text of the tag
    /// after the name.
    Open(&'a str, &'a str),
    Close(&'a str),
    /// What a comment says, between its marks.
    Comment(&'a str),
}

/// Several documents one after another are read as one: `cargo test --
/// --format junit` writes one for each test binary.
///
/// Calls `on` for each element of `text`, in order. Everything reported
/// before an error was read from a document that turned out to be damaged.
pub(crate) fn read<'a>(text: &'a str, on: &mut dyn FnMut(Event<'a>)) -> Result<(), String> {
    let mut open: Vec<&'a str> = Vec::new();
    let mut roots = 0usize;
    let mut rest = text.trim_start_matches('\u{feff}');
    while let Some(i) = rest.find('<') {
        if open.is_empty() && !rest[..i].trim().is_empty() {
            return Err("text outside the root element".into());
        }
        rest = &rest[i..];
        let skip = |end: &str, what: &str| {
            rest.find(end)
                .map(|e| &rest[e + end.len()..])
                .ok_or_else(|| format!("it ends inside {what}"))
        };
        if rest.starts_with("<!--") {
            let after = skip("-->", "a comment")?;
            let end = rest.len() - after.len() - "-->".len();
            on(Event::Comment(
                rest.get("<!--".len()..end).unwrap_or_default(),
            ));
            rest = after;
        } else if rest.starts_with("<![CDATA[") {
            rest = skip("]]>", "a CDATA section")?;
        } else if rest.starts_with("<?") {
            rest = skip("?>", "a processing instruction")?;
        } else if rest.starts_with("<!") {
            // Entities declared here could hide elements from this reader; a
            // mere name for the format hides nothing.
            let end = rest.find('>').ok_or("it ends inside a declaration")?;
            if !rest.starts_with("<!DOCTYPE") || rest[..end].contains('[') {
                return Err("it declares a document type of its own".into());
            }
            rest = &rest[end + 1..];
        } else if let Some(tag) = rest.strip_prefix("</") {
            let end = tag.find('>').ok_or("it ends inside a tag")?;
            let name = tag[..end].trim();
            match open.pop() {
                Some(o) if o == name => on(Event::Close(local(name))),
                Some(o) => return Err(format!("<{o}> is closed by </{name}>")),
                None => return Err(format!("</{name}> closes nothing")),
            }
            rest = &tag[end + 1..];
        } else {
            let tag = &rest[1..];
            let end = tag_end(tag).ok_or("it ends inside a tag")?;
            let inner = &tag[..end];
            let (inner, empty) = match inner.strip_suffix('/') {
                Some(i) => (i, true),
                None => (inner, false),
            };
            let len = inner
                .find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(inner.len());
            let (name, attrs) = inner.split_at(len);
            if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                return Err("a `<` that begins no tag".into());
            }
            if open.is_empty() {
                roots += 1;
            }
            on(Event::Open(local(name), attrs));
            if empty {
                on(Event::Close(local(name)));
            } else {
                open.push(name);
            }
            rest = &tag[end + 1..];
        }
    }
    match open.last() {
        Some(o) => Err(format!("it ends before </{o}>")),
        None if roots == 0 => Err("no element".into()),
        None if !rest.trim().is_empty() => Err("text outside the root element".into()),
        None => Ok(()),
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The `>` that ends a start tag, skipping quoted attribute values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(i),
            None => {}
        }
    }
    None
}

/// An attribute's value, with XML entities decoded.
pub(crate) fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag.trim_start();
    while !rest.is_empty() {
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let v = rest[eq + 1..].trim_start();
        let q = v.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        let end = v[1..].find(q)?;
        if key == name {
            return Some(unescape(&v[1..1 + end]));
        }
        rest = v[1 + end + 1..].trim_start();
    }
    None
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // The longest is `&#x10FFFF;`.
        let end = rest.bytes().take(12).position(|b| b == b';');
        let known = end.and_then(|end| Some((entity(&rest[1..end])?, end + 1)));
        let (c, len) = known.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// `quot`, `#39`, `#x27`
fn entity(name: &str) -> Option<char> {
    let number = match name.strip_prefix('#') {
        Some(n) => match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => n.parse(),
        },
        None => {
            return Some(match name {
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "amp" => '&',
                _ => return None,
            });
        }
    };
    char::from_u32(number.ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        read(text, &mut |e| {
            if let Event::Open(n, _) = e {
                out.push(n.to_string());
            }
        })?;
        Ok(out)
    }

    #[test]
    fn only_elements_are_reported() {
        let doc = "\u{feff}<?xml version='1.0'?>\n<!-- <x/> -->\n<a k=\">\"><![CDATA[<x/>]]>t &lt;x/><n:b/></a>\n";
        assert_eq!(names(doc).unwrap(), ["a", "b"]);
    }

    #[test]
    fn damaged_documents_are_errors() {
        for bad in [
            "",
            "text",
            "<a>",
            "<a><b></a>",
            "<a/>text",
            "<a",
            "<a k=\"",
            "<a><!-- ",
            "<a><![CDATA[",
            "</a>",
            "<a>1 < 2</a>",
            "<!DOCTYPE a [<!ENTITY e '<x/>'>]><a/>",
            "<a/><b>",
            "<a/>text<b/>",
            "<!DOCTYPE a",
        ] {
            assert!(names(bad).is_err(), "{bad}");
        }
        assert_eq!(names("<!DOCTYPE a>\n<a/>").unwrap(), ["a"]);
        assert_eq!(names("<?xml?><a></a>\n<?xml?><b/>").unwrap(), ["a", "b"]);
    }

    #[test]
    fn attributes_are_read_whole() {
        let tag = " file-name='x' name = \"a name='b' &amp;lt;\" n='1'";
        assert_eq!(attr(tag, "name").as_deref(), Some("a name='b' &lt;"));
        assert_eq!(attr(tag, "n").as_deref(), Some("1"));
        assert_eq!(attr(tag, "file"), None);
    }
}
