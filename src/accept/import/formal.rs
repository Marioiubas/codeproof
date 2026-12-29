//! Formal verification results as `formal` evidence: Kani, Prusti, Dafny,
//! TLC and SMT solvers (Z3, cvc5).
//!
//! This is the only source in CodeProof whose checks may say "proven", and
//! only within a stated scope, which every check carries in its `scope`
//! attribute:
//!
//! - **Kani**: bounded model checking of one harness. It holds for every
//!   input the harness admits, up to the loop bounds; a failed unwinding
//!   assertion means the bound was too small, so the result is
//!   inconclusive, not a defect.
//! - **Prusti**: deductive verification of Rust functions against their
//!   Prusti specifications. `#[trusted]` functions and external
//!   specifications are assumed, not proven, and unsupported features
//!   leave items unchecked, so they make the result inconclusive.
//! - **Dafny**: deductive verification of the program's annotated
//!   specifications. It is only as strong as the specifications, and
//!   `assume` statements weaken it.
//! - **TLC**: exhaustive exploration of a finite model, for the constants
//!   in the model's configuration only. Completeness relies on state
//!   fingerprints, whose collision probability TLC reports and is recorded.
//! - **SMT**: each `unsat` answer is read as "the negated property has no
//!   model", i.e. the property holds for the encoding as written. Whether
//!   the encoding models the system is not checked.
//!
//! The tool's text output is parsed as printed by the tool. Specification
//! files passed with `--spec` are recorded with their digests so a result
//! can be tied to what was proven.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Tool {
    Kani,
    Prusti,
    Dafny,
    Tlc,
    Smt,
}

impl Tool {
    fn label(&self) -> &'static str {
        match self {
            Self::Kani => "kani",
            Self::Prusti => "prusti",
            Self::Dafny => "dafny",
            Self::Tlc => "tlc",
            Self::Smt => "smt",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FormalOptions {
    pub tool: Tool,
    /// Subject (default: the output file's stem).
    pub subject: Option<String>,
    /// Name used in check ids for single-result tools (default: subject).
    pub name: Option<String>,
    /// Specification, harness or model files the result is about.
    pub specs: Vec<PathBuf>,
}

fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_:.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn formal(id: String, title: String, scope: &str) -> Check {
    Check::new(id, title, EvidenceKind::Formal).attr("scope", scope)
}

fn proven(c: Check) -> Check {
    c.verdict(CheckVerdict::Pass)
        .attr("claim", "proven within scope")
}

/// A log as it was printed: without colours, and with a line for each time
/// the cursor went back to the start of one.
fn plain(raw: &[u8]) -> String {
    static STYLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[()][A-Z0-9])",
        )
        .expect("a valid pattern")
    });
    let text = String::from_utf8_lossy(raw);
    let text = STYLE.replace_all(&text, "");
    if text.contains('\r') {
        return text.replace("\r\n", "\n").replace('\r', "\n");
    }
    text.into_owned()
}

fn first_number(s: &str) -> Option<f64> {
    // Thousands separators: "1,000" is 1000.
    let s = s.replace(',', "");
    s.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find(|t| !t.is_empty() && t.chars().any(|c| c.is_ascii_digit()))
        .and_then(|t| t.parse().ok())
}

/// The number written just before `word` in `s` ("5 verified" → 5).
/// Thousands separators ("4,219") are allowed in the number.
fn count_before(s: &str, word: &str) -> Option<f64> {
    let toks: Vec<&str> = s.split_whitespace().collect();
    toks.windows(2)
        .filter(|w| w[1].trim_end_matches(',').starts_with(word))
        .find_map(|w| w[0].trim_end_matches(',').replace(',', "").parse().ok())
}

/// The first line that says a run in the log ended early or was cut off.
/// A result printed before it does not cover what was not reached.
fn broken_run<'a>(text: &'a str, signs: &[&str]) -> Option<&'a str> {
    const ANY_TOOL: &[&str] = &[
        "segmentation fault",
        "core dumped",
        "out of memory",
        "outofmemoryerror",
        "unhandled exception",
        "exception in thread",
        "could not compile",
        "aborting due to",
        "unexpectedly panicked",
        "failed to open file",
        "unable to access jarfile",
        "fatal error",
    ];
    // What a shell says of a process that a signal ended: the word alone, or
    // `run.sh: line 3: 4242 Killed   cargo kani`.
    let signalled = |l: &str| {
        ["Killed", "Terminated", "Aborted", "Hangup"]
            .iter()
            .any(|w| l == *w || l.contains(": line ") && l.split_whitespace().any(|t| t == *w))
    };
    text.lines()
        .map(str::trim)
        // Kani quotes the program's own messages here.
        .filter(|l| !l.starts_with("- Description:"))
        .find(|l| {
            let low = l.to_lowercase();
            signalled(l) || ANY_TOOL.iter().chain(signs).any(|s| low.contains(s))
        })
}

/// Takes back every "proven" of a log that also shows a broken run.
fn withdraw(checks: &mut [Check], why: &str) {
    for c in checks {
        if c.verdict == CheckVerdict::Pass {
            c.verdict = CheckVerdict::Inconclusive;
            c.attributes.remove("claim");
            c.reasons.push(why.to_string());
        }
    }
}

// ---------------------------------------------------------------------------

fn kani(text: &str, version: Option<&str>) -> Result<Vec<Check>> {
    const SCOPE: &str =
        "bounded model checking: all inputs the harness admits, up to its loop bounds";
    let mut checks = Vec::new();
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();
    // `cargo kani -j` runs harnesses side by side and writes `Thread N: `
    // before what each prints: the section that thread is in.
    let mut threads: std::collections::BTreeMap<u32, usize> = Default::default();
    let mut current = None;
    for line in text.lines() {
        let (thread, rest) = match kani_thread(line.trim()) {
            Some((n, rest)) => (Some(n), rest),
            None => (None, line),
        };
        if let Some(name) = rest.trim().strip_prefix("Checking harness ") {
            current = Some(sections.len());
            if let Some(n) = thread {
                threads.insert(n, sections.len());
            }
            sections.push((name.trim_end_matches("...").trim().to_string(), Vec::new()));
            continue;
        }
        if let Some(n) = thread {
            current = threads.get(&n).copied();
        }
        if let Some((_, body)) = current.and_then(|i| sections.get_mut(i)) {
            body.push(rest);
        }
    }
    if sections.is_empty() {
        bail!("no `Checking harness` lines: is this `cargo kani` output?");
    }
    for (harness, body) in sections {
        let mut c = formal(
            format!("formal.kani.{}", safe(&harness)),
            format!("Kani harness `{harness}`"),
            SCOPE,
        )
        .attr("harness", harness.clone());
        if let Some(v) = version {
            c = c.attr("tool_version", v);
        }
        let results: Vec<&str> = body
            .iter()
            .filter(|l| !l.trim().starts_with("- Description:"))
            // Wherever it stands: a CI log puts a time before it.
            .filter_map(|l| Some(l.split_once("VERIFICATION:- ")?.1.trim()))
            .collect();
        // Two results in one section: the worse one counts.
        let result = results
            .iter()
            .find(|r| !r.starts_with("SUCCESSFUL"))
            .or(results.first())
            .copied();
        let mut failures = Vec::new();
        // Vacuity: an assertion Kani never reached, or a `kani::cover!`
        // it could not satisfy, means the harness may admit no execution
        // that exercises the property. SUCCESSFUL then says nothing.
        let mut unreachable = Vec::new();
        let mut unsatisfiable = Vec::new();
        let mut status: Option<&str> = None;
        // The property class comes from the `Check N: <harness>.<class>.K`
        // line, not from the description, which for `assert!(c, "msg")` is
        // just the message.
        let mut class: Option<String> = None;
        for l in &body {
            let t = l.trim();
            if let Some(rest) = t.strip_prefix("Check ")
                && let Some((_, name)) = rest.split_once(':')
            {
                let parts: Vec<&str> = name.trim().rsplit('.').collect();
                class = parts.get(1).map(|c| c.to_string());
                status = None;
            } else if let Some(st) = t.strip_prefix("- Status:") {
                status = Some(st.trim());
            } else if let Some(d) = t.strip_prefix("- Description:") {
                let d = d.trim().trim_matches('"').to_string();
                let vacuity_class = class
                    .as_deref()
                    .is_none_or(|c| c == "assertion" || c == "cover" || c == "assert");
                match status.take() {
                    Some("FAILURE") => failures.push(d),
                    Some("UNREACHABLE") if vacuity_class => unreachable.push(d),
                    Some("UNSATISFIABLE") => unsatisfiable.push(d),
                    _ => {}
                }
            }
        }
        // The cover summary, e.g. `** 1 of 2 cover properties satisfied`,
        // possibly followed by `(1 unreachable)`.
        let unsatisfied_covers = body.iter().find_map(|l| {
            let t = l.trim().trim_start_matches('*').trim();
            let (head, _) = t.split_once("cover properties satisfied")?;
            let (sat, total) = head.trim().split_once(" of ")?;
            let (sat, total): (f64, f64) = (sat.trim().parse().ok()?, total.trim().parse().ok()?);
            Some(total - sat)
        });
        // The property summary, e.g. `** 0 of 2 failed (1 unreachable)`.
        // Kani's terse output prints only this line, so without `Check`
        // blocks to classify each property, any unreachable one counts.
        let saw_checks = body.iter().any(|l| l.trim().starts_with("Check "));
        let summary_unreachable = body
            .iter()
            .filter_map(|l| {
                let t = l.trim();
                if !t.starts_with("**") {
                    return None;
                }
                let (head, _) = t.rsplit_once(" unreachable)")?;
                let (_, n) = head.rsplit_once('(')?;
                n.trim().parse::<u64>().ok()
            })
            .max()
            .filter(|_| !saw_checks)
            .unwrap_or(0);
        let unreachable_asserts: Vec<&String> = unreachable.iter().collect();
        let vacuous = !unreachable_asserts.is_empty()
            || !unsatisfiable.is_empty()
            || unsatisfied_covers.is_some_and(|n| n > 0.0)
            || summary_unreachable > 0;
        let unsupported = body
            .iter()
            .any(|l| l.to_lowercase().contains("unsupported construct"));
        c = c
            .measure("failed_properties", failures.len() as f64)
            .measure("unreachable_properties", unreachable.len() as f64)
            .measure("unsatisfiable_covers", unsatisfiable.len() as f64);
        c = match result {
            Some(r) if r.starts_with("SUCCESSFUL") && !unsupported && vacuous => {
                let mut c = c
                    .verdict(CheckVerdict::Inconclusive)
                    .reason("possibly vacuous: the harness may admit no execution that reaches the property");
                for d in unreachable_asserts.iter().take(3) {
                    c = c.reason(format!("unreachable: {d}"));
                }
                for d in unsatisfiable.iter().take(3) {
                    c = c.reason(format!("cover never satisfied: {d}"));
                }
                if let Some(n) = unsatisfied_covers.filter(|n| *n > 0.0) {
                    c = c.reason(format!("{n} cover propert(ies) not satisfied"));
                }
                if summary_unreachable > 0 && unreachable_asserts.is_empty() {
                    c = c.reason(format!(
                        "the summary reports {summary_unreachable} unreachable propert(ies)"
                    ));
                }
                c
            }
            // `#[kani::should_panic]` prints `SUCCESSFUL (encountered one or
            // more panics as expected)`: some execution panics, which says
            // nothing about the others. Any other qualifier, or a failed
            // property under a success, is not understood either.
            Some(r)
                if r.starts_with("SUCCESSFUL")
                    && !unsupported
                    && (r.trim_end_matches('.') != "SUCCESSFUL" || !failures.is_empty()) =>
            {
                let mut c = c.verdict(CheckVerdict::Inconclusive).reason(format!(
                    "Kani reports {r:?} with {} failed propert(ies): a panic that was expected is not a property proven for every execution",
                    failures.len()
                ));
                for f in failures.iter().take(5) {
                    c = c.reason(format!("failed: {f}"));
                }
                c
            }
            Some(r) if r.starts_with("SUCCESSFUL") && !unsupported => proven(c),
            Some(r) if r.starts_with("FAILED") => {
                let unwind_only = !failures.is_empty()
                    && failures.iter().all(|f| f.contains("unwinding assertion"));
                if unsupported {
                    c.verdict(CheckVerdict::Inconclusive)
                        .reason("Kani reached a construct it does not support")
                } else if unwind_only {
                    c.verdict(CheckVerdict::Inconclusive).reason(
                        "only unwinding assertions failed: the loop bound is too small to decide",
                    )
                } else {
                    let mut c = c.verdict(CheckVerdict::Fail);
                    for f in failures
                        .iter()
                        .filter(|f| !f.contains("unwinding assertion"))
                        .take(5)
                    {
                        c = c.reason(format!("counterexample: {f}"));
                    }
                    c
                }
            }
            Some(_) if unsupported => c
                .verdict(CheckVerdict::Inconclusive)
                .reason("Kani reached a construct it does not support"),
            Some(r) => c
                .verdict(CheckVerdict::Inconclusive)
                .reason(format!("unrecognised result {r:?}")),
            None => c
                .verdict(CheckVerdict::Inconclusive)
                .reason("the harness has no VERIFICATION result (interrupted?)"),
        };
        checks.push(c);
    }
    let failed = text.lines().find(|l| {
        l.contains("successfully verified harnesses")
            && count_before(l, "failures").is_some_and(|n| n > 0.0)
    });
    let any_failed = checks.iter().any(|c| c.verdict == CheckVerdict::Fail);
    let announced: f64 = text
        .lines()
        .filter(|l| l.contains("successfully verified harnesses"))
        .filter_map(|l| count_before(l, "total"))
        .sum();
    // Each crate of a workspace has such a line of its own.
    let last = |what: &str| text.rfind(what);
    let complete = last("successfully verified harnesses") > last("Checking harness ");
    // Kani also lists, once for the crate, the constructs it cannot model.
    // That takes nothing back: a harness that reaches one fails.
    if let Some(l) = broken_run(text, &[]) {
        withdraw(
            &mut checks,
            &format!("the log shows a run that did not finish: {l}"),
        );
    } else if let Some(l) = failed.filter(|_| !any_failed) {
        withdraw(
            &mut checks,
            &format!(
                "the summary reports a failed harness the log does not show: {}",
                l.trim()
            ),
        );
    } else if announced > checks.len() as f64 {
        let shown = checks.len();
        withdraw(
            &mut checks,
            &format!("the summary counts {announced} harness(es), the log shows {shown}"),
        );
    } else if !complete && let Some(first) = checks.first_mut() {
        first.reasons.push(format!(
            "{}the log has no `Complete - …` line after its last harness, so a harness that was still to run when it ends is not known: give all that Kani printed",
            crate::limitations::MARK
        ));
    }
    Ok(checks)
}

/// `Thread 3: rest`, as `cargo kani -j` writes it.
fn kani_thread(line: &str) -> Option<(u32, &str)> {
    let (n, rest) = line.strip_prefix("Thread ")?.split_once(':')?;
    Some((n.parse().ok()?, rest))
}

fn prusti(text: &str, name: &str, version: Option<&str>) -> Result<Vec<Check>> {
    const SCOPE: &str = "deductive verification of Rust functions against their Prusti specifications; #[trusted] functions and external specifications are assumed";
    let errors: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("[Prusti: verification error]"))
        .collect();
    let unchecked: Vec<&str> = text
        .lines()
        .filter(|l| {
            l.contains("[Prusti: unsupported feature]")
                || l.contains("[Prusti: internal error]")
                || l.contains("[Prusti: invalid specification]")
        })
        .collect();
    let success = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Successful verification of "))
        .and_then(first_number);
    let attempted = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Verification of "))
        .and_then(first_number);
    let failed_summary = text.lines().any(|l| l.trim() == "Verification failed");
    if errors.is_empty() && unchecked.is_empty() && success.is_none() && attempted.is_none() {
        bail!("no Prusti verification lines: is this `cargo prusti` output?");
    }
    let mut c = formal(
        format!("formal.prusti.{}", safe(name)),
        format!("Prusti verification of `{name}`"),
        SCOPE,
    )
    .measure("verification_errors", errors.len() as f64)
    .measure("unchecked", unchecked.len() as f64);
    if let Some(n) = attempted {
        c = c.measure("items", n);
    }
    if let Some(n) = success {
        c = c.measure("verified_items", n);
    }
    if let Some(v) = version {
        c = c.attr("tool_version", v);
    }
    c = if !errors.is_empty() {
        let mut c = c.verdict(CheckVerdict::Fail);
        for l in errors.iter().take(5) {
            c = c.reason(l.trim().to_string());
        }
        c
    } else if !unchecked.is_empty() {
        let mut c = c.verdict(CheckVerdict::Inconclusive);
        for l in unchecked.iter().take(5) {
            c = c.reason(l.trim().to_string());
        }
        c
    } else if failed_summary {
        c.verdict(CheckVerdict::Fail)
            .reason("Prusti reported `Verification failed`")
    } else {
        match success {
            Some(n) if n > 0.0 => proven(c),
            _ => c
                .verdict(CheckVerdict::Inconclusive)
                .reason("no successful verification was reported"),
        }
    };
    let mut checks = vec![c];
    // Of all runs in the log: how many, and how many items they had.
    let runs = |start: &str| {
        let lines = text.lines().filter_map(|l| l.trim().strip_prefix(start));
        lines.fold((0, 0.0), |(n, items), l| {
            (n + 1, items + first_number(l).unwrap_or(0.0))
        })
    };
    let started = runs("Verification of ");
    let finished = runs("Successful verification of ");
    if let Some(l) = broken_run(text, &[]) {
        withdraw(
            &mut checks,
            &format!("the log shows a run that did not finish: {l}"),
        );
    } else if started.0 > finished.0 {
        withdraw(&mut checks, "the log shows a run that did not finish");
    } else if started.1 > finished.1 {
        withdraw(
            &mut checks,
            &format!(
                "Prusti set out to verify {} item(s) and reports {} as verified",
                started.1, finished.1
            ),
        );
    }
    Ok(checks)
}

/// A log of `--json-diagnostics` with its messages the way Dafny prints them
/// otherwise: `a.dfy(4,2): Warning: …`.
fn dafny_text(log: &str) -> String {
    fn diagnostic(v: &Value) -> Option<&Value> {
        match v {
            Value::Object(m) if m.contains_key("severity") && m.contains_key("message") => Some(v),
            Value::Object(m) => m.values().find_map(diagnostic),
            Value::Array(a) => a.iter().find_map(diagnostic),
            _ => None,
        }
    }
    let mut out = String::with_capacity(log.len());
    for l in log.lines() {
        let json = l
            .find('{')
            .filter(|at| {
                let known = ["\"severity\"", "{\"location\""];
                known.iter().any(|k| l.contains(k)) || (*at == 0 && l.starts_with("{\""))
            })
            .map(|at| &l[at..]);
        let Some(json) = json else {
            out.push_str(l);
            out.push('\n');
            continue;
        };
        // One that was cut off is still a message.
        let whole = serde_json::from_str::<Value>(json).unwrap_or(Value::Null);
        if whole.is_object() && diagnostic(&whole).is_none() {
            out.push_str(l);
            out.push('\n');
            continue;
        }
        let (level, message) = match diagnostic(&whole) {
            Some(d) => (
                match d["severity"].as_u64() {
                    Some(1) => "Error",
                    Some(3 | 4) => "Info",
                    _ => "Warning",
                },
                d["message"].as_str().unwrap_or("").replace('\n', " "),
            ),
            None => ("Warning", format!("not understood: {json}")),
        };
        let place = |k: &str| whole.pointer(&format!("/location/{k}"));
        let file = place("filename").and_then(Value::as_str).unwrap_or("?");
        let at = |k: &str| {
            let n = place(&format!("range/start/{k}")).and_then(Value::as_u64);
            n.unwrap_or(0)
        };
        let message = message.trim_start_matches("Error: ");
        out.push_str(&format!(
            "{file}({},{}): {level}: {message}\n",
            at("line"),
            at("character")
        ));
    }
    out
}

/// A Dafny warning that takes nothing away from a proof: style, and hints
/// for the solver. Any other one (a lemma without a body, `{:verify false}`,
/// `{:only}`, an unverified library, and what later versions add) says that
/// something was assumed or not checked.
fn harmless_dafny_warning(text: &str) -> bool {
    // Names and paths of the program are quoted; they do not count.
    let mut plain = String::new();
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '`' | '"') => quote = Some(c),
            None => plain.push(c.to_ascii_lowercase()),
        }
    }
    let t = plain.trim();
    t.starts_with("could not find a trigger")
        || t.starts_with("/!\\ no trigger")
        || t.starts_with("/!\\ no terms found to trigger on")
        || t.starts_with("shadowed ")
        || t.starts_with("unusual indentation")
        || t.starts_with("this branch is redundant")
        || t.starts_with("file contains no code")
        || (t.starts_with("argument to") && t.contains("does not dereference the mutable heap"))
        || (t.starts_with("comparison with") && t.contains("will always return"))
        || t.starts_with("deprecated")
        || ["is deprecated", "are deprecated", "has been deprecated"]
            .iter()
            .any(|d| t.contains(d) && !t.contains("library") && !t.contains("assum"))
}

fn dafny(text: &str, name: &str, version: Option<&str>) -> Result<Vec<Check>> {
    const SCOPE: &str =
        "deductive verification of the program against its own annotated specifications";
    // A log may hold several runs: all of them count, not the first.
    let summaries: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("Dafny program verifier finished with"))
        .map(|l| l.split("finished with").nth(1).unwrap_or(""))
        .collect();
    if summaries.is_empty() {
        bail!("no `Dafny program verifier finished with` line: is this `dafny verify` output?");
    }
    // `3 verified, 0 errors, 1 time out`; also `5 assertions verified, …`.
    let counters = |t: &str| -> Vec<(f64, String)> {
        t.split(", ")
            .filter_map(|part| {
                let (n, what) = part.trim().split_once(' ')?;
                Some((n.replace(',', "").parse().ok()?, what.trim().to_lowercase()))
            })
            .collect()
    };
    let verified_in = |t: &str| -> f64 {
        let named = |what: &str| what.split_whitespace().any(|w| w == "verified");
        counters(t)
            .iter()
            .filter_map(|(n, what)| named(what).then_some(*n))
            .sum()
    };
    let total =
        |what: &str| -> f64 { summaries.iter().filter_map(|t| count_before(t, what)).sum() };
    // One run that verified nothing is not covered by another that did.
    let empty_run = summaries.iter().any(|t| verified_in(t) == 0.0);
    // Whatever else is counted (`1 solver exceptions`) was not verified.
    let undecided = summaries.iter().find(|t| {
        counters(t).iter().any(|(n, what)| {
            *n != 0.0
                && !what.starts_with("error")
                && !what.split_whitespace().any(|w| w == "verified")
        })
    });
    let verified: f64 = summaries.iter().map(|t| verified_in(t)).sum();
    let errors = total("error");
    let timeouts = total("time");
    let resource = total("out");
    let inconclusive = total("inconclusive");
    let mut c = formal(
        format!("formal.dafny.{}", safe(name)),
        format!("Dafny verification of `{name}`"),
        SCOPE,
    )
    .measure("verified", verified)
    .measure("errors", errors)
    .measure("timeouts", timeouts + resource)
    .measure("inconclusive", inconclusive);
    if let Some(v) = version {
        c = c.attr("tool_version", v);
    }
    let error_lines: Vec<&str> = text.lines().filter(|l| l.contains(": Error:")).collect();
    let assumes = text
        .lines()
        .filter(|l| l.contains("Warning") && l.contains("assume") && !l.contains("contradictory"))
        .count();
    // `--warn-contradictory-assumptions` / `--warn-redundant-assumptions`:
    // a proof that goes through only because its assumptions contradict
    // each other proves nothing.
    let vacuous: Vec<&str> = text
        .lines()
        .filter(|l| {
            let l = l.to_lowercase();
            l.contains("warning")
                && (l.contains("contradictory assumptions") || l.contains("vacuous"))
        })
        .collect();
    let doubtful: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            let (_, w) = l
                .split_once("Warning:")
                .or_else(|| l.split_once("warning:"))?;
            (!harmless_dafny_warning(w)).then_some(l.trim())
        })
        .collect();
    let broken = broken_run(
        text,
        &[
            "compilation failed because warnings were found",
            "resolution/type errors detected",
            "parse errors detected",
            "did not attempt verification",
            "proverexception",
        ],
    );
    c = if errors > 0.0 {
        let mut c = c.verdict(CheckVerdict::Fail);
        for l in error_lines.iter().take(5) {
            c = c.reason(l.trim().to_string());
        }
        c
    } else if timeouts + resource + inconclusive > 0.0 {
        c.verdict(CheckVerdict::Inconclusive)
            .reason("some verification conditions timed out or ran out of resources")
    } else if let Some(t) = undecided {
        c.verdict(CheckVerdict::Inconclusive)
            .reason(format!("not everything was decided: {}", t.trim()))
    } else if empty_run {
        c.verdict(CheckVerdict::Inconclusive)
            .reason("nothing was verified")
    } else if !vacuous.is_empty() {
        let mut c = c
            .verdict(CheckVerdict::Inconclusive)
            .reason("possibly vacuous: Dafny proved something from contradictory assumptions");
        for l in vacuous.iter().take(3) {
            c = c.reason(l.trim().to_string());
        }
        c
    } else if assumes > 0 {
        c.verdict(CheckVerdict::Inconclusive).reason(format!(
            "{assumes} assume statement warning(s): the proof rests on unproven assumptions"
        ))
    } else if !doubtful.is_empty() {
        let mut c = c.verdict(CheckVerdict::Inconclusive).reason(format!(
            "{} warning(s) not known to be harmless: something may have been assumed or not verified",
            doubtful.len()
        ));
        for l in doubtful.iter().take(3) {
            c = c.reason((*l).to_string());
        }
        c
    } else if let Some(l) = broken.or(error_lines.first().copied()) {
        c.verdict(CheckVerdict::Inconclusive)
            .reason(format!("the log shows a run that did not finish: {l}"))
    } else {
        proven(c)
    };
    Ok(vec![c])
}

fn tlc(text: &str, name: &str, version: Option<&str>) -> Result<Vec<Check>> {
    const SCOPE: &str =
        "finite-model check: holds for the model's configured constants and state space only";
    if !text.contains("TLC") && !text.contains("states generated") {
        bail!("this does not look like TLC output");
    }
    let mut c = formal(
        format!("formal.tlc.{}", safe(name)),
        format!("TLC model check of `{name}`"),
        SCOPE,
    );
    if let Some(v) = version {
        c = c.attr("tool_version", v);
    }
    // Each run starts with its version line. A run that finished does not
    // answer for one that did not.
    let mut runs: Vec<String> = vec![String::new()];
    for l in text.lines() {
        if l.contains("TLC2 Version") && runs.last().is_some_and(|r| r.contains("TLC2 Version")) {
            runs.push(String::new());
        }
        if let Some(r) = runs.last_mut() {
            r.push_str(l);
            r.push('\n');
        }
    }
    let results: Vec<TlcRun> = runs.iter().map(|r| tlc_run(r)).collect();
    let mut measures: std::collections::BTreeMap<&str, f64> = Default::default();
    for (k, v) in results.iter().flat_map(|r| &r.measures) {
        let m = measures.entry(k).or_insert(0.0);
        // Counts add up; a depth or a probability is that of the worst run.
        *m = if k.contains("states") {
            *m + v
        } else {
            m.max(*v)
        };
    }
    for (k, v) in measures {
        c = c.measure(k, v);
    }
    if results.len() > 1 {
        c = c.measure("runs", results.len() as f64);
    }
    let worst = results
        .iter()
        .find(|r| r.verdict == CheckVerdict::Fail)
        .or_else(|| results.iter().find(|r| r.verdict != CheckVerdict::Pass));
    c = match worst {
        Some(r) => {
            let mut c = c.verdict(r.verdict);
            for why in &r.reasons {
                c = c.reason(why.clone());
            }
            c
        }
        None => proven(c),
    };
    Ok(vec![c])
}

/// The errors and the warnings in a TLC log: `Error: …` and `Warning: …`,
/// or the messages of those severities between the markers that `-tool`
/// writes. Wherever they stand in a line: CI, compose and others put a
/// time or a name before it.
fn tlc_messages(text: &str) -> (Vec<&str>, Vec<&str>) {
    const START: &str = "@!@!@STARTMSG ";
    let (mut errors, mut warnings) = (Vec::new(), Vec::new());
    let mut severity = None;
    for l in text.lines().map(str::trim) {
        if let Some((_, head)) = l.split_once(START) {
            let code = head.split_whitespace().next().unwrap_or_default();
            // 2 is a bug of TLC itself, 4 a state.
            severity = match code.rsplit(':').next() {
                Some("0" | "4") => None,
                s => s,
            };
            continue;
        }
        let severity = severity.take();
        if let Some(at) = l.find("Error:") {
            errors.push(&l[at..]);
        } else if let Some((_, w)) = l.split_once("Warning:") {
            warnings.push(w.trim());
        } else if severity == Some("3") {
            warnings.push(l);
        } else if severity.is_some() || tlc_violation(l) {
            errors.push(l);
        }
    }
    (errors, warnings)
}

/// Whether a message says that something the model promises does not hold.
fn tlc_violation(l: &str) -> bool {
    [
        "is violated",
        "was violated",
        "were violated",
        "Deadlock reached",
    ]
    .iter()
    .any(|s| l.contains(s))
}

/// A TLC warning about speed, or a symmetry set too small to matter. Others
/// (symmetry or a constraint with a liveness property, `EXCEPT` on a field
/// that is not there, and what later versions add) say that the check may
/// not have been of what was meant.
fn harmless_tlc_warning(w: &str) -> bool {
    let w = w.to_lowercase();
    w.contains("throughput optimized garbage collector")
        || (w.contains("symmetry set") && w.contains("less than two elements"))
        || w.contains("costmodel")
}

/// One TLC run in a log.
struct TlcRun {
    verdict: CheckVerdict,
    reasons: Vec<String>,
    measures: Vec<(&'static str, f64)>,
}

fn tlc_run(text: &str) -> TlcRun {
    let mut left_on_queue = None;
    let mut distinct_states = None;
    let mut generated = None;
    let mut measures = Vec::new();
    for l in text.lines() {
        // `… 5,000 distinct states found (900 ds/min), 40 states left on queue.`
        if l.contains("distinct states found") {
            distinct_states = count_before(l, "distinct").or(distinct_states);
            generated = count_before(l, "states").or(generated);
            left_on_queue = l
                .split("states left on queue")
                .next()
                .filter(|head| head.len() < l.len())
                .and_then(|head| head.split_whitespace().next_back())
                .and_then(first_number);
        }
        if l.contains("calculated (optimistic)")
            && let Some(p) = l
                .split('=')
                .nth(1)
                .and_then(|v| v.trim().parse::<f64>().ok())
        {
            measures.push(("fingerprint_collision_probability", p));
        }
        if let Some(rest) = l
            .split("depth of the complete state graph search is")
            .nth(1)
            && let Some(d) = first_number(rest)
        {
            measures.push(("depth", d));
        }
    }
    measures.extend(distinct_states.map(|n| ("distinct_states", n)));
    measures.extend(generated.map(|n| ("states_generated", n)));
    let (errors, warnings) = tlc_messages(text);
    let violations: Vec<String> = errors
        .iter()
        .filter(|l| {
            l.contains("violated")
                || l.contains("Deadlock")
                || l.contains("is false")
                || l.contains("Assumption")
        })
        .take(5)
        .map(|l| (*l).to_string())
        .collect();
    let completed = text.contains("Model checking completed. No error has been found.");
    let doubtful = warnings.into_iter().find(|w| !harmless_tlc_warning(w));
    let inconclusive = |why: &str| (CheckVerdict::Inconclusive, vec![why.to_string()]);
    let (verdict, reasons) = if !violations.is_empty() {
        (CheckVerdict::Fail, violations)
    } else if !completed {
        inconclusive(
            "TLC did not report a completed check (stopped, simulation mode, or an error in the spec)",
        )
    } else if let Some(l) = errors.first().copied().or_else(|| broken_run(text, &[])) {
        inconclusive(&format!("the log shows a run that did not finish: {l}"))
    } else if let Some(w) = doubtful {
        inconclusive(&format!(
            "a warning not known to be harmless: TLC may have missed a violation: {w}"
        ))
    } else if text.contains("depth-first search Model-Checking") {
        inconclusive(
            "TLC searched depth first (-dfid), only as deep as it was told: run it without -dfid",
        )
    } else if left_on_queue.is_some_and(|n| n > 0.0) {
        inconclusive("states were left on the queue: the state space was not exhausted")
    } else if distinct_states.is_some_and(|n| n <= 1.0) {
        inconclusive(
            "possibly vacuous: the model has at most one reachable state, so no behaviour was explored",
        )
    } else if distinct_states.is_none() {
        inconclusive("TLC did not report how many states it explored")
    } else {
        (CheckVerdict::Pass, Vec::new())
    };
    TlcRun {
        verdict,
        reasons,
        measures,
    }
}

/// Where in an s-expression a reader of solver output is. A bracket in a
/// quoted symbol (`|a(b|`) or a string opens nothing.
#[derive(Default)]
struct Inside {
    depth: usize,
    quote: Option<char>,
}

impl Inside {
    fn open(&self) -> bool {
        self.depth > 0 || self.quote.is_some()
    }

    fn read(&mut self, line: &str) {
        for c in line.chars() {
            match (self.quote, c) {
                (Some(q), _) if c == q => self.quote = None,
                (Some(_), _) => {}
                (None, '|' | '"') => self.quote = Some(c),
                (None, '(') => self.depth += 1,
                (None, ')') => self.depth = self.depth.saturating_sub(1),
                (None, ';') => return,
                (None, _) => {}
            }
        }
    }
}

fn smt(text: &str, name: &str, version: Option<&str>) -> Result<Vec<Check>> {
    const SCOPE: &str = "unsat of the negated property: holds for the SMT encoding as written";
    let mut checks = Vec::new();
    let mut label: Option<String> = None;
    let mut n = 0usize;
    let mut inside = Inside::default();
    // An answer in a place where none is read.
    let mut stray: Option<&str> = None;
    for raw in text.lines() {
        let l = raw.trim();
        if l.is_empty() {
            continue;
        }
        let last = l.split_whitespace().next_back();
        if (inside.open() && ["sat", "unsat", "unknown"].contains(&l))
            || (l.contains(' ')
                && !l.starts_with('(')
                && !inside.open()
                && matches!(last, Some("sat" | "unknown")))
        {
            stray = stray.or(Some(l));
        }
        // Skip models and other s-expressions, which can span lines.
        if inside.open() || l.starts_with('(') {
            if l.starts_with("(error") {
                n += 1;
                checks.push(
                    formal(
                        format!(
                            "formal.smt.{}.{}",
                            safe(name),
                            safe(&label.take().unwrap_or_else(|| n.to_string()))
                        ),
                        format!("SMT query {n} of `{name}`"),
                        SCOPE,
                    )
                    .verdict(CheckVerdict::Inconclusive)
                    .reason(format!("solver error: {l}")),
                );
            }
            inside.read(l);
            continue;
        }
        let verdict = match l {
            "unsat" => Some(CheckVerdict::Pass),
            "sat" => Some(CheckVerdict::Fail),
            "unknown" | "timeout" => Some(CheckVerdict::Inconclusive),
            _ => None,
        };
        let Some(v) = verdict else {
            if !l.contains(' ') {
                label = Some(l.trim_matches('"').to_string());
            }
            continue;
        };
        n += 1;
        let tag = label.take().unwrap_or_else(|| n.to_string());
        let mut c = formal(
            format!("formal.smt.{}.{}", safe(name), safe(&tag)),
            format!("SMT query `{tag}` of `{name}`"),
            SCOPE,
        )
        .attr("answer", l);
        if let Some(v) = version {
            c = c.attr("tool_version", v);
        }
        c = match v {
            CheckVerdict::Pass => proven(c),
            CheckVerdict::Fail => c
                .verdict(CheckVerdict::Fail)
                .reason("sat: the negated property has a model (a counterexample)"),
            _ => c
                .verdict(CheckVerdict::Inconclusive)
                .reason(format!("the solver answered {l}")),
        };
        checks.push(c);
    }
    if checks.is_empty() {
        bail!("no sat/unsat/unknown answers found: is this solver output?");
    }
    // After an error the solver goes on without the command it refused, an
    // assertion perhaps. Asking for a model or core there is none of is fine.
    let refused = text.lines().map(str::trim).find(|l| {
        l.starts_with("(error")
            && ![
                "model is not available",
                "unsat core",
                "get-model",
                "cannot get",
            ]
            .iter()
            .any(|fine| l.to_lowercase().contains(fine))
    });
    if let Some(l) = stray {
        withdraw(
            &mut checks,
            &format!("the output holds an answer that could not be read as one: {l}"),
        );
    } else if inside.open() {
        withdraw(&mut checks, "the output ends inside an expression");
    }
    if let Some(l) = refused {
        withdraw(&mut checks, &format!("the solver refused a command: {l}"));
    }
    if let Some(l) = broken_run(text, &["interrupted by"]) {
        withdraw(
            &mut checks,
            &format!("the log shows a run that did not finish: {l}"),
        );
    }
    Ok(checks)
}

/// What an SMT-LIB script asks: the number of `(check-sat…)` commands, and
/// whether it prints an answer of its own (`(echo "unsat")`).
fn smt_script(text: &str) -> (usize, bool) {
    let mut code = String::with_capacity(text.len());
    let mut chars = text.chars();
    let mut answers = false;
    while let Some(c) = chars.next() {
        match c {
            ';' => {
                chars.by_ref().find(|c| *c == '\n');
                code.push('\n');
            }
            // A quoted symbol, or a string.
            '|' | '"' => {
                let quoted: String = chars.by_ref().take_while(|x| *x != c).collect();
                answers |= c == '"'
                    && code.trim_end().ends_with("echo")
                    && quoted
                        .lines()
                        .any(|l| ["sat", "unsat", "unknown"].contains(&l.trim()));
                code.push(' ');
            }
            c => code.push(c),
        }
    }
    let commands = code
        .split('(')
        // Nothing after `(exit)` runs.
        .take_while(|rest| !rest.trim_start().starts_with("exit"))
        .filter(|rest| rest.trim_start().starts_with("check-sat"))
        .count();
    (commands, answers)
}

/// An `unsat` in the output answers a query of the script, or nothing.
fn compare_with_script(checks: &mut [Check], scripts: &[String]) {
    let (mut asked, mut echoes) = (0, false);
    for s in scripts {
        let (n, e) = smt_script(s);
        asked += n;
        echoes |= e;
    }
    let answered = checks
        .iter()
        .filter(|c| c.attributes.contains_key("answer"))
        .count();
    if echoes {
        withdraw(checks, "the script itself prints an answer with `echo`");
    } else if asked == 0 || !answered.is_multiple_of(asked) {
        // A whole multiple: more than one solver, or run, in one log.
        withdraw(
            checks,
            &format!("the script has {asked} `(check-sat)`, the output {answered} answer(s)"),
        );
    }
}

fn version_line(tool: Tool, text: &str) -> Option<String> {
    let needle = match tool {
        Tool::Kani => "Kani Rust Verifier",
        Tool::Prusti => "Prusti version",
        Tool::Dafny => "Dafny ",
        Tool::Tlc => "TLC2 Version",
        Tool::Smt => return None,
    };
    text.lines()
        .find(|l| l.contains(needle) && l.chars().any(|c| c.is_ascii_digit()))
        .map(|l| l.trim().chars().take(120).collect())
}

pub fn import(output: &Path, opts: &FormalOptions) -> Result<AcceptanceReport> {
    let raw =
        std::fs::read(output).with_context(|| format!("Failed to read {}", output.display()))?;
    let mut text = plain(&raw);
    if opts.tool == Tool::Dafny {
        text = dafny_text(&text);
    }
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "formal".into());
    let subject = opts.subject.clone().unwrap_or(stem);
    let name = opts.name.clone().unwrap_or_else(|| subject.clone());
    let version = version_line(opts.tool, &text);
    let mut checks = match opts.tool {
        Tool::Kani => kani(&text, version.as_deref())?,
        Tool::Prusti => prusti(&text, &name, version.as_deref())?,
        Tool::Dafny => dafny(&text, &name, version.as_deref())?,
        Tool::Tlc => tlc(&text, &name, version.as_deref())?,
        Tool::Smt => smt(&text, &name, version.as_deref())?,
    };
    let mut report_sources = vec![SourceRef {
        kind: format!("{}-output", opts.tool.label()),
        path: output.to_string_lossy().into_owned(),
        digest: format!("sha256:{}", sha256_hex(&raw)),
    }];
    let mut spec_digests = Vec::new();
    let mut scripts = Vec::new();
    for s in &opts.specs {
        let b = std::fs::read(s).with_context(|| format!("Failed to read {}", s.display()))?;
        let d = format!("sha256:{}", sha256_hex(&b));
        spec_digests.push(d.clone());
        let text = String::from_utf8_lossy(&b);
        if s.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("smt2"))
            || text.contains("(check-sat")
        {
            scripts.push(text.into_owned());
        }
        report_sources.push(SourceRef {
            kind: "specification".into(),
            path: s.to_string_lossy().into_owned(),
            digest: d,
        });
    }
    if opts.tool == Tool::Smt && !scripts.is_empty() {
        compare_with_script(&mut checks, &scripts);
    }
    for c in &mut checks {
        if spec_digests.is_empty() {
            c.reasons.push(
                "no specification file was recorded (--spec); the result is not tied to what was checked"
                    .into(),
            );
        } else {
            c.attributes
                .insert("spec_sha256".into(), spec_digests.join(","));
        }
        c.attributes.insert("tool".into(), opts.tool.label().into());
    }
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: subject,
            version: None,
            digest: None,
        },
        checks,
    );
    report.sources = report_sources;
    report.limitations = vec![
        "A formal result holds within its stated scope (see each check's `scope`); it says nothing outside it".into(),
        "The tool's output is trusted as printed; CodeProof does not re-run the tool".into(),
    ];
    if opts.tool == Tool::Dafny {
        report.limitations.push(
            "Dafny prints no warning for what `{:axiom}` marks as assumed, nor when warnings are turned off: such assumptions are not seen here".into(),
        );
    }
    if opts.tool == Tool::Tlc {
        report.limitations.push(
            "The log does not show what TLC was asked: a model with no invariant or property, or a run with -nowarning, looks the same here".into(),
        );
    }
    if opts.tool == Tool::Smt && scripts.is_empty() {
        report.limitations.push(
            "Without the script (--spec query.smt2), an answer the script prints itself cannot be told from the solver's".into(),
        );
    }
    report.refresh_verdict();
    Ok(report)
}
