//! Terminal colour policy.
//!
//! Renderers always emit ANSI styling; this module decides once, at startup,
//! whether to keep it. Colour is kept only for an interactive stdout, unless
//! the user forces it. `NO_COLOR` (any non-empty value) and `TERM=dumb`
//! disable it; `CLICOLOR_FORCE` or `--color always` force it.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static COLOR: AtomicBool = AtomicBool::new(false);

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

/// Returns `s` unchanged when colour is enabled, otherwise with ANSI escapes removed.
pub fn paint(s: &str) -> String {
    if color_enabled() {
        s.to_string()
    } else {
        strip_ansi(s)
    }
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
    fn explicit_choices_win() {
        assert!(resolve(ColorChoice::Always, false));
        assert!(!resolve(ColorChoice::Never, true));
        assert!(!resolve(ColorChoice::Auto, false));
    }
}
