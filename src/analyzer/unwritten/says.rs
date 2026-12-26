//! What the docstring of a Python function says of it (see [`super`]).

/// The words of a sentence, in lower case, with what follows a word but a
/// space or a quote as a word of its own.
fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in text.chars() {
        let part = c.is_alphanumeric() || matches!(c, '_' | '\'' | '-');
        let had = last.is_alphanumeric() || matches!(last, '_' | '\'' | '-');
        if part && had {
            out.last_mut()
                .expect("a word that goes on")
                .extend(c.to_lowercase());
        } else if part {
            out.push(c.to_lowercase().collect());
        }
        last = c;
    }
    out
}

/// Whether a docstring leaves the work to someone else: to a subclass, a
/// child class, a driver. It then is no sign of anything unwritten, whatever
/// the annotation promises.
pub(super) fn leaves_it_to_others(doc: &str) -> bool {
    let lower = doc.to_lowercase();
    if ["subclass", "sub-class", "overrid", "overload"]
        .iter()
        .any(|w| lower.contains(w))
    {
        return true;
    }
    lower.split(['.', ';', '\n']).any(|sentence| {
        let words = words(sentence);
        let at = |i: usize| words.get(i).map_or("", String::as_str);
        // `child classes`, `the derived class`
        let class = (0..words.len()).any(|i| {
            matches!(
                at(i),
                "child"
                    | "children"
                    | "concrete"
                    | "derived"
                    | "descendant"
                    | "extending"
                    | "inheriting"
            ) && (matches!(at(i + 1), "class" | "classes") || at(i) == "children")
        });
        let implement = words.iter().position(|w| w.starts_with("implement"));
        let provide = words.iter().position(|w| w.starts_with("provided"));
        // `implemented by each driver`, `not implemented for this backend`
        let left = implement.or(provide).is_some_and(|i| {
            at(i + 1) == "by"
                || words[i..].iter().any(|w| {
                    matches!(
                        w.trim_end_matches('s'),
                        "adapter"
                            | "backend"
                            | "dialect"
                            | "driver"
                            | "engine"
                            | "implementation"
                            | "implementer"
                            | "implementor"
                            | "platform"
                            | "plugin"
                            | "provider"
                    )
                })
        });
        class || left || others_do(&words) || is_extension_point(&words)
    })
}

/// `Each driver implements this`, `drivers must provide it`; not `the value
/// that the driver provides`.
fn others_do(words: &[String]) -> bool {
    let at = |i: usize| words.get(i).map_or("", String::as_str);
    let is_this = |i: usize| {
        matches!(
            at(i),
            "" | "it" | "its" | "one" | "that" | "their" | "them" | "these" | "this"
        )
    };
    (0..words.len()).any(|i| {
        let other = matches!(
            at(i).trim_end_matches('s'),
            "adapter"
                | "backend"
                | "dialect"
                | "driver"
                | "engine"
                | "implementation"
                | "implementer"
                | "implementor"
                | "platform"
                | "plugin"
                | "provider"
                | "subclasse"
        ) || (at(i) == "classes"
            && i > 0
            && matches!(
                at(i - 1),
                "child" | "concrete" | "derived" | "extending" | "inheriting"
            ));
        let must = match (at(i + 1), at(i + 2)) {
            ("can" | "may" | "must" | "shall" | "should", _) => 1,
            ("has" | "have" | "need" | "needs", "to") => 2,
            _ => 0,
        };
        other
            && match at(i + 1 + must) {
                "implement" | "override" => must > 0 || is_this(i + 2),
                "implements" | "overrides" => is_this(i + 2),
                "define" | "provide" | "supply" => is_this(i + 2 + must),
                "defines" | "provides" | "supplies" => !at(i + 2).is_empty() && is_this(i + 2),
                _ => false,
            }
    })
}

/// `Extension point: return the urls to add`; not `load the extension points`.
fn is_extension_point(words: &[String]) -> bool {
    let from = usize::from(matches!(
        words.first().map(String::as_str),
        Some("a" | "an" | "the")
    ));
    let mut begins = words[from..].iter().map(String::as_str);
    begins.next() == Some("extension") && begins.next() == Some("point")
}

/// How much of the docstring of a class is read, for each of its methods.
const OF_A_CLASS: usize = 4000;

/// Whether the docstring of a class says that others extend it: `Base class of
/// all plugins`, `Subclass this to …`, `Interface for …`. Not that it extends
/// one itself: `A subclass of Store`, `Extends the base class`.
pub(super) fn is_of_a_base(doc: &str) -> bool {
    let end = doc
        .char_indices()
        .nth(OF_A_CLASS)
        .map_or(doc.len(), |c| c.0);
    let text = doc[..end]
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .to_lowercase();
    // A sentence goes on over a line, and ends before an empty one.
    let text = text.replace("\r\n", "\n");
    text.split("\n\n")
        .flat_map(|part| part.split(['.', ';', ':']))
        .any(|sentence| {
            let words = words(sentence);
            let at = |i: usize| words.get(i).map_or("", String::as_str);
            let first = (0..words.len())
                .find(|i| {
                    !matches!(
                        at(*i),
                        "a" | "abstract"
                            | "an"
                            | "class"
                            | "common"
                            | "generic"
                            | "is"
                            | "it"
                            | "shared"
                            | "simple"
                            | "the"
                            | "this"
                    )
                })
                .unwrap_or(0);
            // `Plugin base class`, not `Extends the base class`
            let is_name = |w: &String| {
                !w.ends_with('s')
                    && !matches!(
                        w.as_str(),
                        "a" | "an" | "from" | "in" | "of" | "on" | "our" | "the" | "to" | "with"
                    )
            };
            let base = (first..words.len().min(first + 3))
                .find(|i| at(*i) == "base")
                .is_some_and(|i| {
                    words[first..i].iter().all(is_name)
                        && match at(i + 1) {
                            "class" | "classes" => {
                                matches!(
                                    at(i + 2),
                                    "" | "all" | "for" | "of" | "that" | "to" | "which"
                                )
                            }
                            "for" | "of" => true,
                            _ => false,
                        }
                });
            let interface = at(first) == "interface"
                && (at(first + 1) == "for" || words.iter().any(|w| w.starts_with("implement")));
            let no = words
                .iter()
                .any(|w| matches!(w.as_str(), "cannot" | "don't" | "never" | "no" | "not"));
            let extended = !no
                && (0..words.len()).any(|i| match at(i) {
                    // `Subclass this`, `subclass it`
                    "extend" | "inherit" | "override" | "subclass" => {
                        i == first && matches!(at(i + 1), "from" | "it" | "me" | "this" | "to")
                            || matches!(at(i.wrapping_sub(1)), "and" | "must" | "please" | "should")
                                && matches!(at(i + 1), "it" | "this")
                    }
                    "extended" | "inherited" | "overridden" | "subclassed" => {
                        matches!(at(i.wrapping_sub(1)), "be" | "being")
                    }
                    "subclassing" => at(i.wrapping_sub(1)) == "for",
                    _ => false,
                });
            base || interface || extended || others_do(&words)
        })
}

/// What begins a phrase that names a value.
fn names_a_value(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        || matches!(
            word,
            "a" | "all"
                | "an"
                | "another"
                | "both"
                | "bool"
                | "boolean"
                | "bytes"
                | "dict"
                | "each"
                | "every"
                | "false"
                | "float"
                | "her"
                | "his"
                | "how"
                | "instance"
                | "int"
                | "integer"
                | "it"
                | "its"
                | "iterator"
                | "json"
                | "list"
                | "new"
                | "number"
                | "one"
                | "self"
                | "set"
                | "string"
                | "that"
                | "the"
                | "their"
                | "them"
                | "these"
                | "this"
                | "those"
                | "true"
                | "tuple"
                | "two"
                | "what"
                | "whether"
                | "which"
        )
}

/// Whether a docstring says in prose that the function returns or yields
/// something: `Refund the order and return the receipt.` Not where that is
/// nothing, may be nothing (`if any`), is what another should do (`should
/// return the row`), or is what an event does with it (`return True to stop`).
pub(super) fn says_it_returns(doc: &str) -> bool {
    let text = doc
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim_matches(['"', '\'']);
    let lower = text.to_lowercase();
    // A hook, or what is called for an event: what it gives is asked for.
    if [
        "callback", "called ", "default", "disabled", "event", "fired", "fires", "hook", "invoked",
        "no-op", "noop", "nothing", "null", "optional",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return false;
    }
    // Not what an example or a section says.
    let mut prose = String::new();
    for line in text.lines().map(str::trim) {
        if line.ends_with(':') || line.starts_with([':', '@', '>']) {
            break;
        }
        prose.push_str(if line.is_empty() { "." } else { line });
        prose.push(' ');
    }
    prose.split(['.', ';', '!', '?']).any(|sentence| {
        // `return "paid"`, return `order.id`
        let quoted = |rest: &str| {
            rest.trim_start()
                .starts_with(['`', '"', '\'', '[', '{', '('])
        };
        let mut from = 0;
        // Its places are asked for in the sentence too: `to_lowercase` gives
        // other lengths (`İ`), also ones that add up to the same.
        let lower = sentence.to_ascii_lowercase();
        let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
        while let Some(at) = ["return", "yield"]
            .iter()
            .filter_map(|w| lower[from..].find(w).map(|i| from + i))
            .min()
        {
            let end = at
                + lower[at..]
                    .find(|c: char| !is_word(c))
                    .unwrap_or(lower.len() - at);
            from = end;
            if lower[..at].ends_with(is_word)
                || !matches!(&lower[at..end], "return" | "returns" | "yield" | "yields")
            {
                continue;
            }
            let before = words(&lower[..at]);
            let rest = &lower[end..];
            let what = words(rest);
            let next = what.first().map_or("", String::as_str);
            // A verb of its own: where a sentence or a part of it begins, or
            // said of the function. Not `product returns`, `a hook that returns`.
            let starts = sentence[at..].starts_with(char::is_uppercase)
                || lower[..at].trim_end().ends_with([',', ':', '-'])
                || before.last().is_none_or(|w| {
                    matches!(
                        w.as_str(),
                        "also"
                            | "always"
                            | "and"
                            | "but"
                            | "function"
                            | "generator"
                            | "it"
                            | "just"
                            | "method"
                            | "only"
                            | "simply"
                            | "then"
                    )
                });
            let maybe = what.iter().enumerate().any(|(i, w)| match w.as_str() {
                "none" | "unless" | "otherwise" => true,
                "any" | "available" | "there" | "found" | "known" | "present" | "set" => {
                    i > 0 && what[i - 1] == "if"
                }
                "if" | "when" => !matches!(next, "true" | "false" | "whether"),
                // `the book to the shelf`, `a response to stop here`
                "to" => what.get(i + 1).is_some_and(|w| {
                    matches!(
                        w.as_str(),
                        "abort"
                            | "cancel"
                            | "change"
                            | "continue"
                            | "ignore"
                            | "its"
                            | "keep"
                            | "modify"
                            | "override"
                            | "prevent"
                            | "reject"
                            | "replace"
                            | "skip"
                            | "stop"
                            | "suppress"
                            | "the"
                            | "veto"
                    )
                }),
                _ => false,
            });
            if starts && !maybe && (names_a_value(next) || quoted(rest)) {
                return true;
            }
        }
        false
    })
}

/// Whether a name is one of a hook: what runs at some time, and mostly does
/// nothing.
pub(super) fn is_hook_name(name: &str) -> bool {
    let name = name.trim_start_matches('_');
    ["after_", "before_", "handle_", "on_", "post_", "pre_", "visit_"]
        .iter()
        .any(|p| name.starts_with(p))
        // `return_book`: that is what it does.
        || name.starts_with("return")
        || name.ends_with("_hook")
}

/// Whether a docstring has a section on what the function returns: `Returns:`,
/// `Returns` underlined, `:return:`, `:rtype:`, `@return`.
pub(super) fn has_returns_section(doc: &str) -> bool {
    let mut lines = doc
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim_matches(['"', '\''])
        .lines()
        .map(str::trim)
        .peekable();
    while let Some(line) = lines.next() {
        let word = line.trim_start_matches([':', '@']);
        let head = word.split([':', ' ']).next().unwrap_or("");
        let (field, rest) = (word.len() < line.len(), word[head.len()..].trim());
        let underlined = lines
            .peek()
            .is_some_and(|l| l.len() > 2 && l.chars().all(|c| c == '-' || c == '='));
        let section = match head {
            "return" | "returns" | "rtype" | "yield" | "yields" => field,
            "Return" | "Returns" | "Yield" | "Yields" => {
                rest.starts_with(':') || rest.is_empty() && underlined
            }
            _ => false,
        };
        if !section {
            continue;
        }
        if underlined {
            lines.next();
        }
        let what = rest.trim_start_matches(':').trim();
        let what = if what.is_empty() {
            lines.by_ref().find(|l| !l.is_empty()).unwrap_or("")
        } else {
            what
        };
        let nothing = what
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "None" | "none" | "Nothing" | "nothing"));
        if !what.is_empty() && !nothing {
            return true;
        }
    }
    false
}

/// Whether a docstring says that the function is not written yet. A word that
/// may as well be what the function is about (`Delete the todo.`) says it only
/// where it stands as a mark.
pub(super) fn says_unfinished(doc: &str) -> bool {
    says_work_is_left(doc) || is_called_a_stub(doc)
}

/// Whether it says that there is work to do: `TODO`, `not implemented yet`.
pub(super) fn says_work_is_left(doc: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if doc
        .split(|c: char| !is_word(c))
        .any(|w| matches!(w, "TODO" | "FIXME" | "XXX" | "TBD"))
    {
        return true;
    }
    let lower = doc.to_lowercase();
    if leaves_it_to_others(doc) {
        return false;
    }
    [
        "not implemented",
        "not yet implemented",
        "to be implemented",
        "not written yet",
        "not yet written",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || crate::analyzer::says_implement_me(&lower)
}

/// `Stub.`, `Placeholder for the refund`, not `Stub hook.`
fn is_called_a_stub(doc: &str) -> bool {
    if leaves_it_to_others(doc) {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let lower = doc.to_lowercase();
    let start = lower.trim_start_matches(|c: char| !is_word(c));
    let first = start.split(|c: char| !is_word(c)).next().unwrap_or("");
    let then = start[first.len()..].trim_start_matches(' ');
    let next = then.split(|c: char| !is_word(c)).next().unwrap_or("");
    let is_mark = next.is_empty()
        || matches!(
            next,
            "for" | "function" | "implementation" | "method" | "only" | "that" | "until"
        );
    matches!(first, "stub" | "placeholder" | "unimplemented") && is_mark
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req(CP-76)
    #[test]
    fn a_section_on_what_is_returned_is_told_from_prose() {
        for (doc, has) in [
            (
                "\"\"\"Pay.\n\n    Returns:\n        The receipt.\n    \"\"\"",
                true,
            ),
            (
                "\"\"\"Pay.\n\n    Returns\n    -------\n    Receipt\n    \"\"\"",
                true,
            ),
            ("\"\"\"Pay.\n\n    :returns: the receipt\n    \"\"\"", true),
            ("\"\"\"Pay.\n\n    :rtype: Receipt\"\"\"", true),
            ("\"\"\"Pay.\n\n    Yields: receipts\"\"\"", true),
            ("\"\"\"Pay.\n\n    Returns: None\"\"\"", false),
            (
                "\"\"\"Pay.\n\n    Returns\n    -------\n    None\"\"\"",
                false,
            ),
            ("\"\"\"Pay.\n\n    :rtype: None\"\"\"", false),
            ("\"\"\"Pay and return the receipt.\"\"\"", false),
            ("\"\"\"Returns nothing.\"\"\"", false),
            ("\"\"\"Return the thing.\"\"\"", false),
        ] {
            assert_eq!(has_returns_section(doc), has, "{doc}");
        }
    }

    // @req(CP-76)
    #[test]
    fn a_mark_is_told_from_what_a_function_is_about() {
        for (doc, says) in [
            ("\"\"\"TODO\"\"\"", true),
            ("\"\"\"Refund. FIXME: write it.\"\"\"", true),
            ("\"\"\"Not implemented yet.\"\"\"", true),
            ("\"\"\"Stub.\"\"\"", true),
            ("\"\"\"Delete the todo.\"\"\"", false),
            ("\"\"\"Implemented by subclasses.\"\"\"", false),
            ("\"\"\"Not implemented by this backend.\"\"\"", false),
            ("\"\"\"Return the price. Must be implemented.\"\"\"", false),
            ("\"\"\"Format the placeholder of a field.\"\"\"", false),
        ] {
            assert_eq!(says_unfinished(doc), says, "{doc}");
        }
    }
    // @req(CP-76)
    #[test]
    fn who_is_to_write_it_is_told_from_who_is_named() {
        for (doc, others) in [
            ("\"\"\"Each driver implements this.\"\"\"", true),
            ("\"\"\"Drivers must implement it.\"\"\"", true),
            (
                "\"\"\"The quote char. Backends have to provide their own.\"\"\"",
                true,
            ),
            ("\"\"\"Extension point: return the urls to add.\"\"\"", true),
            (
                "\"\"\"Return the value that the driver provides.\"\"\"",
                false,
            ),
            (
                "\"\"\"Load the extension points and return them.\"\"\"",
                false,
            ),
            (
                "\"\"\"Return the plugin that implements the hook.\"\"\"",
                false,
            ),
        ] {
            assert_eq!(leaves_it_to_others(doc), others, "{doc}");
        }
        for (doc, base) in [
            ("\"\"\"Base class of all plugins.\"\"\"", true),
            ("\"\"\"An abstract base class for stores.\"\"\"", true),
            ("\"\"\"Plugin base class.\"\"\"", true),
            ("\"\"\"Subclass this to define a policy.\"\"\"", true),
            (
                "\"\"\"A policy.\n\n    It is meant to be\n    subclassed.\n    \"\"\"",
                true,
            ),
            ("\"\"\"Interface for payment services.\"\"\"", true),
            ("\"\"\"Rows. Drivers must implement all of it.\"\"\"", true),
            ("\"\"\"A subclass of Store that keeps rows.\"\"\"", false),
            ("\"\"\"Extends the base class for stores.\"\"\"", false),
            ("\"\"\"Overrides the default cart.\"\"\"", false),
            ("\"\"\"A cart. It must not be subclassed.\"\"\"", false),
            ("\"\"\"The user interface for carts.\"\"\"", false),
            ("\"\"\"Rows of the data base for a cart.\"\"\"", false),
            ("\"\"\"Implements the driver of the bank.\"\"\"", false),
        ] {
            assert_eq!(is_of_a_base(doc), base, "{doc}");
        }
    }
}
