//! `go test -json`: what each test did, by the fields `Action`, `Package` and
//! `Test` of its events. What a test prints is in `Output`, which is never
//! read: a test prints what it likes. The packages run at the same time, and
//! their events stand among each other.

use crate::observed::Outcome;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Event {
    action: String,
    package: String,
    /// None on what is about the package as a whole.
    test: Option<String>,
}

/// The results of the packages that have not ended.
#[derive(Default)]
pub(crate) struct Packages {
    open: BTreeMap<String, Vec<(String, Outcome)>>,
}

/// What one line says.
pub(crate) enum Line {
    /// Nothing: it is not an event.
    Other,
    Event,
    /// The end of a package, and all that its tests did.
    End(String, Vec<(String, Outcome)>),
}

impl Packages {
    pub fn line(&mut self, line: &str) -> Line {
        if !line.starts_with('{') || !line.contains("\"Action\"") {
            return Line::Other;
        }
        let Ok(e) = serde_json::from_str::<Event>(line) else {
            return Line::Other;
        };
        let outcome = match e.action.as_str() {
            "pass" => Outcome::Passed,
            "fail" => Outcome::Failed,
            "skip" => Outcome::Ignored,
            _ => return Line::Event,
        };
        match e.test {
            Some(test) => {
                self.open
                    .entry(e.package)
                    .or_default()
                    .push((test, outcome));
                Line::Event
            }
            None => {
                let all = self.open.remove(&e.package).unwrap_or_default();
                Line::End(e.package, all)
            }
        }
    }

    /// Those that did not end: the output is cut off.
    pub fn rest(self) -> BTreeMap<String, Vec<(String, Outcome)>> {
        self.open
    }
}
