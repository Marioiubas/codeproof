//! `go test -json`: what each test did, by the fields `Action`, `Package` and
//! `Test` of its events. The packages run at the same time, and their events
//! stand among each other.
//!
//! What a test prints is in `Output`, and it prints what it likes: that is
//! read only for the end of a test that began and has no event for its end,
//! as when it printed no line end before. An event that stands in the output
//! of `go test -v` is one that a test printed.

use crate::observed::Outcome;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Event {
    action: String,
    package: String,
    /// None on what is about the package as a whole.
    test: Option<String>,
    output: Option<String>,
}

/// What a test did that began: by its events, once for each time that it
/// ended, and by what was printed last.
type Tests = BTreeMap<String, (Vec<Outcome>, Option<Outcome>)>;

/// The results of the packages that have not ended.
#[derive(Default)]
pub(crate) struct Packages {
    ignored: bool,
    open: BTreeMap<String, Tests>,
}

/// What one line says.
pub(crate) enum Line {
    /// Nothing: it is not an event.
    Other,
    Event,
    /// The end of a package, and all that its tests did.
    End(String, Vec<(String, Outcome)>),
}

pub(crate) fn is_event(line: &str) -> bool {
    line.starts_with('{') && line.contains("\"Action\"")
}

impl Packages {
    /// Those in `text`, which must be all of the output.
    pub fn new(text: &str) -> Self {
        let plain = |l: &str| l.contains("=== RUN   ") && !is_event(l);
        Self {
            ignored: text.lines().any(plain),
            open: BTreeMap::new(),
        }
    }

    pub fn line(&mut self, line: &str) -> Line {
        if self.ignored || !is_event(line) {
            return Line::Other;
        }
        let Ok(e) = serde_json::from_str::<Event>(line) else {
            return Line::Other;
        };
        let outcome = match e.action.as_str() {
            "pass" => Some(Outcome::Passed),
            "fail" => Some(Outcome::Failed),
            "skip" => Some(Outcome::Ignored),
            _ => None,
        };
        let Some(test) = e.test else {
            return match outcome {
                Some(_) => {
                    let all = self.open.remove(&e.package).unwrap_or_default();
                    Line::End(e.package, results(all))
                }
                None => Line::Event,
            };
        };
        let tests = self.open.entry(e.package).or_default();
        if e.action == "run" {
            tests.entry(test).or_default();
        } else if let Some(outcome) = outcome {
            if let Some((did, _)) = tests.get_mut(&test) {
                did.push(outcome);
            }
        } else if let Some((name, outcome)) = e.output.as_deref().and_then(printed_end)
            // The end of a test can also stand in the output of its subtest.
            && test.strip_prefix(name).is_some_and(|t| t.is_empty() || t.starts_with('/'))
            && let Some((_, printed)) = tests.get_mut(name)
        {
            *printed = Some(outcome);
        }
        Line::Event
    }

    /// Those that did not end: the output is cut off.
    pub fn rest(self) -> impl Iterator<Item = (String, Vec<(String, Outcome)>)> {
        self.open.into_iter().map(|(p, tests)| (p, results(tests)))
    }
}

fn results(tests: Tests) -> Vec<(String, Outcome)> {
    let mut out = Vec::new();
    for (name, (mut did, printed)) in tests {
        if did.is_empty() {
            did.extend(printed);
        }
        out.extend(did.into_iter().map(|o| (name.clone(), o)));
    }
    out
}

/// `total: 2--- PASS: TestAdd (0.00s)`.
fn printed_end(output: &str) -> Option<(&str, Outcome)> {
    let line = output.trim_end();
    let at = line.rfind("--- ")?;
    line.ends_with("s)")
        .then(|| crate::observed::parse_go_test(&line[at..]))?
}
