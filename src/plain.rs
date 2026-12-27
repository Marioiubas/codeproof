//! What a runner printed, as plain text.
//!
//! Colours, links, progress bars and other codes for a terminal say nothing of
//! a test, but each can stand in the middle of what does. So the output of a
//! command is cleaned once, where it comes in, and every reader of it gets
//! [`plain`] text (1.0.0-rc.10 audit: each reader that forgot to, or knew only
//! colours, missed skips or refused valid work). What the report shows of the
//! output is kept as it was printed.
//!
//! - A sequence goes, with all that belongs to it. Of a link its text stays.
//!   One that is broken off loses only its start, so that it cannot hide what
//!   stands behind it, and none goes on in the next line.
//! - Other control characters go.
//! - A carriage return, or the code that moves to the first column, ends the
//!   line. What stood before it is kept, as a line of its own: it can be the
//!   name of a test that then printed a progress bar.

use std::borrow::Cow;

/// `text` without what is only for a terminal, and as it is if there is none.
pub(crate) fn plain(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let next = |from: usize| {
        let after = |i: usize| bytes.get(i + 1).copied().unwrap_or(0);
        (from..bytes.len()).find(|&i| is_control(bytes[i], after(i)))
    };
    let Some(mut at) = next(0) else {
        return Cow::Borrowed(text);
    };
    let mut out = String::with_capacity(text.len());
    let (mut from, mut new_line) = (0, false);
    loop {
        let kept = &text[from..at];
        if !kept.is_empty() {
            let ends = kept.starts_with('\n') || out.is_empty() || out.ends_with('\n');
            if std::mem::take(&mut new_line) && !ends {
                out.push('\n');
            }
            out.push_str(kept);
        }
        if at == text.len() {
            return Cow::Owned(out);
        }
        let (len, returns) = code(&text[at..]);
        new_line |= returns;
        from = at + len;
        at = next(from).unwrap_or(text.len());
    }
}

/// Whether a control character starts here, of one byte or, from U+0080 to
/// U+009F, of two.
fn is_control(byte: u8, next: u8) -> bool {
    match byte {
        b'\n' | b'\t' => false,
        0xc2 => matches!(next, 0x80..=0x9f),
        _ => byte.is_ascii_control(),
    }
}

/// How long the code is that `text` starts with, and whether it goes back to
/// the first column.
fn code(text: &str) -> (usize, bool) {
    let mut chars = text.chars();
    match chars.next() {
        Some('\r') => (1, true),
        Some('\u{1b}') => match chars.next() {
            Some('[') => control_sequence(text, 2),
            Some(']' | 'P' | 'X' | '^' | '_') => (string(text, 2), false),
            _ => {
                let rest = &text.as_bytes()[1..];
                let between = count(rest, 0x20..=0x2f);
                match rest.get(between) {
                    Some(0x30..=0x7e) => (between + 2, false),
                    _ => (1, false),
                }
            }
        },
        Some('\u{9b}') => control_sequence(text, 2),
        Some('\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}') => (string(text, 2), false),
        c => (c.map_or(0, char::len_utf8), false),
    }
}

fn count(bytes: &[u8], of: std::ops::RangeInclusive<u8>) -> usize {
    bytes.iter().take_while(|b| of.contains(b)).count()
}

/// `ESC [`, numbers, and a letter that says what it does.
fn control_sequence(text: &str, start: usize) -> (usize, bool) {
    let rest = &text.as_bytes()[start..];
    let numbers = count(rest, 0x30..=0x3f);
    let len = numbers + count(&rest[numbers..], 0x20..=0x2f);
    match rest.get(len) {
        Some(b'G') => {
            let first = matches!(&rest[..len], b"" | b"0" | b"1");
            (start + len + 1, first)
        }
        Some(0x40..=0x7e) => (start + len + 1, false),
        // The output, or its line, is cut off here.
        None | Some(b'\n') => (start + len, false),
        _ => (start, false),
    }
}

/// `ESC ]`, a text, and BEL or `ESC \`: a title, or one end of a link.
fn string(text: &str, start: usize) -> usize {
    let rest = &text[start..];
    let Some(at) = rest.find(char::is_control) else {
        return start;
    };
    let ends = ["\u{7}", "\u{1b}\\", "\u{9c}"];
    let end = ends.iter().find(|e| rest[at..].starts_with(**e));
    end.map_or(start, |e| start + at + e.len())
}

#[cfg(test)]
mod tests {
    use super::plain;
    use std::borrow::Cow;

    #[test]
    fn codes_go_and_the_text_stays() {
        for (printed, text) in [
            ("a\u{1b}[1m\u{1b}[38;5;2mPASS\u{1b}[0m · é", "aPASS · é"),
            // tput's sgr0, as libtest prints it.
            ("\u{1b}[32mok\u{1b}(B\u{1b}[m\nb", "ok\nb"),
            ("\u{1b}[32mok\u{1b}[m\u{f}\nb", "ok\nb"),
            (
                "\u{1b}]8;;http://x/a?b=1\u{1b}\\t.py\u{1b}]8;;\u{1b}\\ ok",
                "t.py ok",
            ),
            ("\u{1b}]8;;http://x\u{7}t.py\u{1b}]8;;\u{7} ok", "t.py ok"),
            ("\u{1b}]0;title\u{7}ok\u{1b}7\u{1b}M", "ok"),
            ("\u{9b}31mok\u{9b}0m \u{9d}0;t\u{9c}b", "ok b"),
            ("\u{1b}P1$r0m\u{1b}\\ok\u{8}\u{0}\u{7f}\u{85}", "ok"),
            // A line that is written again.
            ("1/2\r2/2\u{1b}[K\r\ndone", "1/2\n2/2\ndone"),
            (
                "\u{1b}[2K\u{1b}[1Ga\u{1b}[2K\u{1b}[Gb\r\r\n\r\nc\r",
                "a\nb\n\nc",
            ),
            ("a\u{1b}[12Gb", "ab"),
            // Cut off, or no sequence at all.
            ("ok\u{1b}", "ok"),
            ("ok\u{1b}[3\nb\u{1b}[", "ok\nb"),
            ("\u{1b}[3é SKIPPED", "3é SKIPPED"),
            ("\u{1b}]8;;http://x\nSKIPPED\u{7}", "8;;http://x\nSKIPPED"),
            ("\u{1b}(\u{1b}]\u{1b}[\u{1b}é", "(é"),
            ("\u{1b}\u{1b}[1mok", "ok"),
        ] {
            assert_eq!(plain(printed), text, "{printed:?}");
            // Cleaned line by line, as the part of a long output that is not
            // kept, it is the same.
            let lines = printed.split('\n').map(|l| plain(l).into_owned());
            let lines: Vec<String> = lines.collect();
            assert_eq!(plain(printed).trim_end(), lines.join("\n").trim_end());
        }
        for text in ["", "a", "tab\tand é — ✔ · \u{a0}\n\n"] {
            assert!(matches!(plain(text), Cow::Borrowed(t) if t == text));
        }
    }

    #[test]
    fn hostile_codes_are_read_in_linear_time() {
        for part in [
            "\u{1b}[", "\u{1b}]", "\u{1b}[;", "\u{1b}]a", "\r", "\u{9d}", "\u{1b}(",
        ] {
            for tail in ["", ";", "a", " "] {
                let text = part.repeat(200_000) + &tail.repeat(400_000);
                let start = std::time::Instant::now();
                assert!(plain(&text).len() <= text.len());
                assert!(start.elapsed().as_secs() < 5, "{part:?} {tail:?}");
            }
        }
    }
}
