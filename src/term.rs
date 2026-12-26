//! Terminal colour policy.
//!
//! Renderers always emit ANSI styling; this module decides once, at startup,
//! whether to keep it. Colour is kept only for an interactive stdout, unless
//! the user forces it. `NO_COLOR` (any non-empty value) and `TERM=dumb`
//! disable it; `CLICOLOR_FORCE` or `--color always` force it.

use std::io::{ErrorKind, IsTerminal, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static COLOR: AtomicBool = AtomicBool::new(false);
/// What first went wrong with standard output. Nothing is written after it.
static STDOUT_ERROR: OnceLock<std::io::Error> = OnceLock::new();

/// Writes to standard output. An error is kept for the end of the command
/// ([`stdout_error`]): the verdict stands whether or not anybody reads it,
/// and `println!` would end the command in a panic.
pub fn print(text: std::fmt::Arguments) {
    if stdout_gone() {
        return;
    }
    let mut out = std::io::stdout().lock();
    // At the end of the process an error would be lost.
    if let Err(e) = out.write_fmt(text).and_then(|()| out.flush()) {
        let _ = STDOUT_ERROR.set(e);
    }
}

/// Writes a line to standard error, if anybody reads it.
pub fn tell(text: std::fmt::Arguments) {
    let mut line = text.to_string();
    line.push('\n');
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// Whether nothing written to standard output arrives any more.
pub fn stdout_gone() -> bool {
    STDOUT_ERROR.get().is_some()
}

/// Why the output of this command is incomplete. A reader that has left
/// (`codeproof … | head`) had what it wanted, which is no error.
pub fn stdout_error() -> Option<&'static std::io::Error> {
    STDOUT_ERROR
        .get()
        .filter(|e| e.kind() != ErrorKind::BrokenPipe)
}

/// User choice from `--color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

/// Resolves the colour policy from the flag and environment, and stores it.
pub fn init(choice: ColorChoice) {
    COLOR.store(
        resolve(choice, std::io::stdout().is_terminal()),
        Ordering::Relaxed,
    );
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

fn resolve(choice: ColorChoice, stdout_is_tty: bool) -> bool {
    match choice {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            if env_set("NO_COLOR") {
                false
            } else if env_set("CLICOLOR_FORCE") {
                true
            } else {
                stdout_is_tty && std::env::var("TERM").map_or(true, |t| t != "dumb")
            }
        }
    }
}

/// Whether styled output should be kept.
pub fn color_enabled() -> bool {
    COLOR.load(Ordering::Relaxed)
}

/// Returns `s` for the terminal: control characters other than newline,
/// tab and colour (SGR) sequences are always made visible, whatever the
/// colour policy; SGR sequences are then removed unless colour is enabled.
pub fn paint(s: &str) -> String {
    let safe = neutralize(s);
    if color_enabled() {
        safe
    } else {
        strip_ansi(&safe)
    }
}

/// Makes every C0/C1 control character, DEL, and every character that takes
/// no space or changes the reading order visible (as `\u{..}`), keeping only newline, tab and well-formed SGR colour sequences
/// (`ESC [ digits/; m`). Repository content can then never move the cursor,
/// set the window title, write hyperlinks (OSC 8) or reach the clipboard.
pub fn neutralize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '\u{1b}'
            && let Some(len) = sgr_len(rest)
        {
            out.push_str(&rest[..len]);
            rest = &rest[len..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        push_visible(&mut out, c, rest);
    }
    out
}

/// Escapes every control character (including newline): for untrusted
/// single-line fields such as file names, test names and messages.
pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        if c == '\t' {
            out.push(' ');
        } else if c == '\n' {
            out.push_str("\\n");
        } else {
            push_visible(&mut out, c, &s[i + c.len_utf8()..]);
        }
    }
    out
}

/// [`sanitize`] for a Markdown code span or table cell: backticks (which
/// would close the span) and pipes (which would split the cell) are
/// replaced, so a file name cannot forge headings, HTML or table rows.
pub fn md_inline(s: &str) -> String {
    sanitize(s).replace('`', "'").replace('|', "\\|")
}

/// [`sanitize`] for Markdown prose outside a code span (a table cell or a
/// list item): HTML, emphasis, links, images, headings and `@mentions`
/// from untrusted text are shown as text, not interpreted, and a pipe
/// cannot split a cell (1.0.0-rc.1 audit).
pub fn md_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in sanitize(s).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '@' => out.push_str("&#64;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '!' | '~' | '|' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// JSON text for the terminal: the characters [`neutralize`] would show as
/// `\u{..}` can only be inside JSON strings, where `\uXXXX` is the same
/// character, so the output stays valid JSON with the same content.
pub fn json_visible(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if unsafe_char(c) {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// What a command writes to standard output: JSON by [`json_visible`],
/// anything else by [`paint`].
pub fn for_stdout(content: &str) -> String {
    if content.starts_with(['{', '[']) {
        json_visible(content)
    } else {
        paint(content)
    }
}

/// At most the first `n` characters of a digest.
pub fn short(digest: &str, n: usize) -> &str {
    digest
        .char_indices()
        .nth(n)
        .map_or(digest, |(i, _)| &digest[..i])
}

fn unsafe_char(c: char) -> bool {
    let control = c.is_control() && c != '\n' && c != '\t';
    // Bidirectional overrides can reorder what a reviewer reads, and with
    // characters that take no space two names look like one. The line
    // separators end a line in some viewers and not in others.
    control
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}

/// Whether `c` joins or separates the letters around it in a script that
/// needs it (Persian, Hindi), or makes one emoji of two: between two
/// characters of ASCII it can only hide.
fn is_needed_joiner(before: Option<char>, c: char, after: Option<char>) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
        && before.is_some_and(|b| !b.is_ascii() && !unsafe_char(b))
        && after.is_some_and(|a| !a.is_ascii() && !unsafe_char(a))
}

/// `rest` is what follows `c`.
fn push_visible(out: &mut String, c: char, rest: &str) {
    if unsafe_char(c) && !is_needed_joiner(out.chars().next_back(), c, rest.chars().next()) {
        out.push_str(&format!("\\u{{{:x}}}", c as u32));
    } else {
        out.push(c);
    }
}

/// Length of a well-formed SGR sequence at the start of `s`, if any.
fn sgr_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 3 || b[0] != 0x1b || b[1] != b'[' {
        return None;
    }
    let mut i = 2;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b';') && i < 32 {
        i += 1;
    }
    (i < b.len() && b[i] == b'm').then_some(i + 1)
}

/// Removes ANSI CSI escape sequences (`ESC [ ... final-byte`).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for n in chars.by_ref() {
                if ('@'..='~').contains(&n) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_sgr_sequences() {
        assert_eq!(
            strip_ansi("\u{1b}[1m\u{1b}[32mPASS\u{1b}[39m\u{1b}[0m · é"),
            "PASS · é"
        );
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn neutralizes_everything_but_sgr() {
        let osc = "a\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}\u{1b}[2J\u{1b}[31mred\u{1b}[0m\r\u{9b}\u{202e}z\n";
        let n = neutralize(osc);
        assert!(!n.contains('\u{7}') && !n.contains('\r') && !n.contains('\u{9b}'));
        assert!(!n.contains("\u{1b}]") && !n.contains("\u{1b}[2J"));
        assert!(n.contains("\u{1b}[31mred\u{1b}[0m") && n.ends_with('\n'));
        assert_eq!(strip_ansi(&n).matches('\u{1b}').count(), 0);
        assert_eq!(sanitize("a\nb\u{1b}"), "a\\nb\\u{1b}");
    }

    #[test]
    fn explicit_choices_win() {
        assert!(resolve(ColorChoice::Always, false));
        assert!(!resolve(ColorChoice::Never, true));
        assert!(!resolve(ColorChoice::Auto, false));
    }
}
