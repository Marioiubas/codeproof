//! The suite-growth gate (0.38): CI fails when the test suite grows more
//! than [`MAX_GROWTH`] over the last release without a note saying so in
//! the changelog. This is the lesson of 0.32, whose suite outgrew its CI
//! budget unnoticed.
//!
//! The gate counts tests (`cargo test --lib --bins --tests -- --list`),
//! which is deterministic; durations on shared CI runners vary by tens of
//! percent from run to run, so they are reported, not gated on.
//!
//! Shared by `examples/suite_growth/main.rs` and its tests in
//! `tests/v380_robustness_tests.rs`.

/// Largest growth over the baseline allowed without a changelog note.
pub const MAX_GROWTH: f64 = 0.20;

/// The marker that explains growth: a line of the changelog's top release
/// section that starts with it (a leading `- ` or `* ` is allowed), followed
/// by the reason.
pub const NOTE_MARKER: &str = "Test suite growth:";

/// The committed measurement of the last release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Baseline {
    pub release: String,
    pub tests: usize,
    pub test_binaries: usize,
}

impl Baseline {
    pub fn parse(text: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("baseline is not JSON: {e}"))?;
        let count = |k: &str| -> Result<usize, String> {
            v[k].as_u64()
                .map(|n| n as usize)
                .ok_or_else(|| format!("baseline has no integer `{k}`"))
        };
        let tests = count("tests")?;
        if tests == 0 {
            return Err("baseline `tests` must be positive".into());
        }
        Ok(Self {
            release: v["release"]
                .as_str()
                .ok_or("baseline has no `release`")?
                .to_string(),
            tests,
            test_binaries: count("test_binaries")?,
        })
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\n  \"release\": \"{}\",\n  \"tests\": {},\n  \"test_binaries\": {}\n}}\n",
            self.release, self.tests, self.test_binaries
        )
    }
}

/// The number of tests in `cargo test -- --list` output: libtest prints one
/// `name: test` line per test (benchmarks end in `: benchmark`).
pub fn count_listed_tests(list_output: &str) -> usize {
    list_output
        .lines()
        .filter(|l| l.trim_end().ends_with(": test"))
        .count()
}

/// The changelog's top release section: from the first `## ` heading to the
/// next one (or the end).
pub fn top_release_section(changelog: &str) -> &str {
    let Some(start) = changelog
        .match_indices("## ")
        .map(|(i, _)| i)
        .find(|&i| i == 0 || changelog.as_bytes()[i - 1] == b'\n')
    else {
        return "";
    };
    let rest = &changelog[start + 3..];
    let end = rest
        .match_indices("\n## ")
        .map(|(i, _)| i)
        .next()
        .unwrap_or(rest.len());
    &changelog[start..start + 3 + end]
}

/// The growth note in `section`, if any: the text after [`NOTE_MARKER`],
/// which must not be empty.
pub fn growth_note(section: &str) -> Option<&str> {
    section.lines().find_map(|l| {
        let l = l.trim_start();
        let l = l
            .strip_prefix("- ")
            .or_else(|| l.strip_prefix("* "))
            .unwrap_or(l);
        let reason = l
            .strip_prefix(NOTE_MARKER)
            .or_else(|| l.strip_prefix(&format!("**{NOTE_MARKER}**")))?
            .trim();
        (!reason.is_empty()).then_some(reason)
    })
}

/// Growth of `current` over `baseline`, as a fraction (0.25 = 25%).
pub fn growth(baseline: usize, current: usize) -> f64 {
    (current as f64 - baseline as f64) / baseline as f64
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Growth is within [`MAX_GROWTH`].
    Within { growth: f64 },
    /// Growth is over the limit, and the changelog explains it.
    Noted { growth: f64, note: String },
    /// Growth is over the limit with no note: the gate fails.
    Unexplained { growth: f64 },
}

impl Verdict {
    pub fn fails(&self) -> bool {
        matches!(self, Verdict::Unexplained { .. })
    }
}

pub fn evaluate(baseline: &Baseline, current_tests: usize, changelog: &str) -> Verdict {
    let g = growth(baseline.tests, current_tests);
    if g <= MAX_GROWTH {
        return Verdict::Within { growth: g };
    }
    match growth_note(top_release_section(changelog)) {
        Some(note) => Verdict::Noted {
            growth: g,
            note: note.to_string(),
        },
        None => Verdict::Unexplained { growth: g },
    }
}

/// The command line (`examples/suite_growth/main.rs`): returns the exit code
/// (0 pass, 1 unexplained growth) and the Markdown summary, or an error for
/// bad input (exit 2).
pub fn gate(argv: &[String]) -> Result<(i32, String), String> {
    let mut args = argv.iter();
    let (mut baseline, mut list, mut changelog, mut write, mut release) =
        (None, None, None, None, None);
    let (mut binaries, mut duration_ms) = (None, None);
    while let Some(a) = args.next() {
        let mut val = || args.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--baseline" => baseline = Some(val()?),
            "--list" => list = Some(val()?),
            "--changelog" => changelog = Some(val()?),
            "--write-baseline" => write = Some(val()?),
            "--release" => release = Some(val()?),
            "--binaries" => binaries = Some(val()?.parse::<usize>().map_err(|e| e.to_string())?),
            "--duration-ms" => {
                duration_ms = Some(val()?.parse::<u64>().map_err(|e| e.to_string())?)
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let read = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let tests = count_listed_tests(&read(&list.ok_or("--list is required")?)?);
    if tests == 0 {
        return Err("the test list holds no tests".into());
    }

    if let Some(path) = write {
        let b = Baseline {
            release: release.ok_or("--write-baseline needs --release")?,
            tests,
            test_binaries: binaries.ok_or("--write-baseline needs --binaries")?,
        };
        std::fs::write(&path, b.to_json()).map_err(|e| format!("{path}: {e}"))?;
        return Ok((0, format!("wrote {path}: {tests} tests\n")));
    }

    let base = Baseline::parse(&read(&baseline.ok_or("--baseline is required")?)?)?;
    let changelog = read(&changelog.ok_or("--changelog is required")?)?;
    let verdict = evaluate(&base, tests, &changelog);
    let limit = MAX_GROWTH * 100.0;
    let mut out = format!(
        "### Test suite size\n\n| | Release {} | Now |\n| --- | --- | --- |\n| Tests | {} | {tests} |\n",
        base.release, base.tests
    );
    if let Some(b) = binaries {
        out.push_str(&format!(
            "| Test binaries | {} | {b} |\n",
            base.test_binaries
        ));
    }
    if let Some(ms) = duration_ms {
        out.push_str(&format!(
            "| Test run | | {:.1} s (information only: shared runners are noisy) |\n",
            ms as f64 / 1000.0
        ));
    }
    out.push('\n');
    match &verdict {
        Verdict::Within { growth } => {
            out.push_str(&format!(
                "Growth {:+.1}%: within the {limit:.0}% limit.\n",
                growth * 100.0
            ));
        }
        Verdict::Noted { growth, note } => {
            out.push_str(&format!(
                "Growth {:+.1}% is over the {limit:.0}% limit and explained in the changelog: {note}\n",
                growth * 100.0
            ));
        }
        Verdict::Unexplained { growth } => {
            out.push_str(&format!(
                "**FAIL:** the suite grew {:+.1}% since {}, over the {limit:.0}% limit, and the changelog's top section has no `{NOTE_MARKER} <reason>` line.\n",
                growth * 100.0,
                base.release
            ));
        }
    }
    Ok((i32::from(verdict.fails()), out))
}
