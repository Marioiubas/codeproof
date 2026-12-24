//! What node:test's `spec` reporter prints, the default of Node 24. Its lines
//! tell what was skipped, and are not read as evidence that a test passed: a
//! `describe` looks like a test with subtests, and no line names a file.

use super::is_js_file;
use crate::model::{LocatedResult, ObservedTests};
use std::collections::BTreeMap;

/// A line of a result: `  ﹣ refunds (0.2ms) # no db`.
struct Line<'a> {
    indent: usize,
    mark: char,
    name: &'a str,
    /// What follows the time: why it was skipped, or is still to be done.
    note: bool,
}

/// The title before its time, and whether a note comes after it. A title can
/// hold both itself, `takes (3ms)`.
fn timed(s: &str, has_note: bool) -> Option<(&str, bool)> {
    let mut found = None;
    for (at, _) in s.match_indices(" (") {
        let rest = &s[at + 2..];
        let Some((time, after)) = rest.split_once("ms)") else {
            break;
        };
        let is_time = time.starts_with(|c: char| c.is_ascii_digit())
            && time
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '-'));
        if !is_time {
            continue;
        }
        if after.is_empty() {
            found = found.filter(|_| has_note).or(Some((&s[..at], false)));
        } else if after.starts_with(" # ") && found.is_none() {
            found = Some((&s[..at], true));
        }
    }
    found
}

fn read_line(line: &str) -> Option<Line<'_>> {
    // What a test writes without ending its line stands before the mark.
    let (at, mark) = line
        .char_indices()
        .find(|(_, c)| matches!(c, '✔' | '✖' | '⚠' | '﹣' | '▶'))?;
    let title = line[at + mark.len_utf8()..].strip_prefix(' ')?;
    let before = &line[..at];
    let indent = before.len() - before.trim_end_matches(' ').len();
    // With a time, Node 20 ends the block that it opened without one.
    let (name, note) = match timed(title, mark == '﹣') {
        Some(found) => found,
        None if mark == '▶' && before.len() == indent => {
            return Some(Line {
                indent,
                mark,
                name: title,
                note: false,
            });
        }
        None => return None,
    };
    let mark = if mark == '▶' { '✔' } else { mark };
    Some(Line {
        indent,
        mark,
        name: name.trim(),
        note,
    })
}

/// The sums at the end of a run: `ℹ skipped 1`.
#[derive(Default)]
struct Sums {
    tests: usize,
    suites: usize,
    skipped: usize,
    runs: usize,
}

struct Result {
    indent: usize,
    /// What it is in, outermost first.
    path: Vec<String>,
    name: String,
    outcome: &'static str,
    /// Others were listed in it.
    around: bool,
}

/// The results in `text`, `None` when Node did not print it. They are
/// complete when they are as many as its sums say.
pub(super) fn read(text: &str) -> Option<ObservedTests> {
    if !text.contains('ℹ') && !text.contains('﹣') {
        return None;
    }
    let text = crate::term::strip_ansi(text);
    let mut sums = Sums::default();
    let mut results: Vec<Result> = Vec::new();
    let mut open: Vec<(usize, String)> = Vec::new();
    let mut before = "";
    for line in text.lines().map(str::trim_end) {
        let last = std::mem::replace(&mut before, line);
        if let Some(sum) = line.strip_prefix("ℹ ") {
            let Some((what, n)) = sum.split_once(' ') else {
                continue;
            };
            let to = match what {
                "tests" => &mut sums.tests,
                "suites" => &mut sums.suites,
                "skipped" => &mut sums.skipped,
                "duration_ms" => {
                    sums.runs += 1;
                    continue;
                }
                _ => continue,
            };
            *to += n.trim().parse::<usize>().unwrap_or(0);
            continue;
        }
        let Some(l) = read_line(line) else { continue };
        // The list of failures at the end has each once more.
        if last.starts_with("test at ") {
            continue;
        }
        if l.mark == '▶' {
            open.retain(|(i, _)| *i < l.indent);
            open.push((l.indent, l.name.trim().to_string()));
            continue;
        }
        let mut around = open.iter().any(|(i, n)| *i == l.indent && n == l.name);
        open.retain(|(i, _)| *i < l.indent);
        if !around {
            // What a test wrote without ending its line hid that this one
            // began: `..▶ refunds`. Those listed since are in it.
            let inner = results.iter_mut().rev();
            for r in inner.take_while(|r| r.indent > l.indent) {
                r.path
                    .insert(open.len().min(r.path.len()), l.name.to_string());
                around = true;
            }
        }
        results.push(Result {
            indent: l.indent,
            path: open.iter().map(|(_, n)| n.clone()).collect(),
            name: l.name.to_string(),
            outcome: match l.mark {
                '﹣' => "ignored",
                // Still to be done, as in TAP.
                _ if l.note => "ignored",
                '✔' => "passed",
                _ => "failed",
            },
            around,
        });
    }
    let skipped = results.iter().filter(|r| r.outcome == "ignored").count();
    if sums.runs == 0 && skipped == 0 {
        return None;
    }
    let mut out = ObservedTests {
        // Its lines say what those of TAP do.
        formats: vec!["tap".to_string()],
        complete: sums.runs > 0
            && results.len() == sums.tests + sums.suites
            && skipped >= sums.skipped,
        passed: Vec::new(),
        failed: Vec::new(),
        ignored: Vec::new(),
        located: Vec::new(),
        hints: Default::default(),
    };
    let mut located: BTreeMap<LocatedResult, u32> = BTreeMap::new();
    for r in results {
        // A `describe` or a test with subtests: where there is a `describe`,
        // the source has to tell (`tests_of_subtests`).
        let unsure = r.around && r.outcome == "passed" && sums.suites > 0;
        if unsure || (r.path.is_empty() && is_js_file(&r.name)) {
            continue;
        }
        let list = match r.outcome {
            "passed" => &mut out.passed,
            "failed" => &mut out.failed,
            _ => &mut out.ignored,
        };
        list.push(r.name.clone());
        let at = LocatedResult {
            name: r.name,
            file: String::new(),
            outcome: r.outcome.to_string(),
            // As in node's JUnit report.
            within: vec!["test".to_string()],
            suites: r.path,
            line: None,
            times: 1,
        };
        *located.entry(at).or_default() += 1;
    }
    let with_times = |(r, times)| LocatedResult { times, ..r };
    out.located = located.into_iter().map(with_times).collect();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_gives_its_title_without_the_time_and_the_note() {
        for (line, want) in [
            ("✔ adds (0.88ms)", Some((0, '✔', "adds", false))),
            ("  ﹣ a b (12ms) # no db", Some((2, '﹣', "a b", true))),
            ("﹣ a (1ms) # later (3ms)", Some((0, '﹣', "a", true))),
            (
                "✔ a (3ms) # b (0.1ms)",
                Some((0, '✔', "a (3ms) # b", false)),
            ),
            ("✔ a (3ms) (0.1ms)", Some((0, '✔', "a (3ms)", false))),
            ("⚠ a (0.1ms) # soon", Some((0, '⚠', "a", true))),
            ("..  ﹣ a (1e-3ms) # SKIP", Some((2, '﹣', "a", true))),
            ("▶ a", Some((0, '▶', "a", false))),
            ("▶ a (0.1ms)", Some((0, '✔', "a", false))),
            ("✔ adds", None),
            ("✔ adds (fast)", None),
            ("✖ failing tests:", None),
            ("see ▶ a", None),
        ] {
            let got = read_line(line).map(|l| (l.indent, l.mark, l.name, l.note));
            assert_eq!(got, want, "{line}");
        }
    }
}
