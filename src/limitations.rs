//! The limitations of a report that a reader has to see beside its verdict.
//!
//! A requirement can be VERIFIED although something about it was not seen:
//! the runner named no test, a file it is mapped to does not exist, a contract
//! names no requirement. The report says so in `limitations`, and so does
//! everything that people read: terminal, Markdown, HTML, SARIF, `compare`,
//! converted evidence, and the gate with its decision. Each says the same,
//! from here.
//!
//! Left out is what is true of every report and tells nothing of this one. And
//! what several requirements have in common is said once, with their ids.

use crate::model::{RequirementResult, VerificationReport};

/// How those of a requirement begin that are true of all requirements.
const OF_ALL_REQUIREMENTS: &[&str] = &["Traceability links "];

/// The same of a report as a whole, and what is said elsewhere in it.
const OF_ALL_REPORTS: &[&str] = &[
    "Report proof_hash is signed ",
    "Integrity digest (",
    "Heuristic trust_score ",
    "AST-guided mutation testing ",
    "ExecutionMode::",
    "Runtime test evidence state: ",
    "Mutation run had ",
    "Istanbul coverage-final.json is aggregate ",
];

/// How a reason of a check begins that is one of these.
pub(crate) const MARK: &str = "Limitation: ";

/// How the two limitations begin that say of a requirement that a test of it
/// is left out in the source.
pub(crate) const SKIPPED_IN_SOURCE: &str = "Mapped test(s) that are skipped in the source";
pub(crate) const NOT_DECLARED: &str = "Tag(s) of this requirement stand over a test";

/// Whether the reasons of a check have one of the two: then a runner that
/// names each test changes nothing.
pub(crate) fn left_out_in_source(reasons: &[String]) -> bool {
    let told = reasons.iter().filter_map(|r| r.strip_prefix(MARK));
    let mut told = told.filter(|r| r.starts_with(SKIPPED_IN_SOURCE) || r.starts_with(NOT_DECLARED));
    told.next().is_some()
}

fn told<'a>(all: &'a [String], generic: &'static [&str]) -> impl Iterator<Item = &'a String> {
    all.iter()
        .filter(move |l| !generic.iter().any(|g| l.starts_with(g)))
}

/// Those of one requirement that are not of the whole report, too.
pub(crate) fn of_requirement<'a>(
    report: &'a VerificationReport,
    r: &'a RequirementResult,
) -> impl Iterator<Item = &'a String> {
    told(&r.limitations, OF_ALL_REQUIREMENTS).filter(|l| !report.limitations.contains(l))
}

/// Those of the report as a whole.
pub(crate) fn of_whole(report: &VerificationReport) -> impl Iterator<Item = &String> {
    told(&report.limitations, OF_ALL_REPORTS)
}

/// All of a report, a line each.
pub(crate) fn of_report(report: &VerificationReport) -> Vec<String> {
    let requirements = report.requirements.iter();
    let each = requirements
        .flat_map(move |r| of_requirement(report, r).map(|l| (r.id.as_str(), l.as_str())));
    let mut out = by_text(each);
    out.extend(of_whole(report).cloned());
    out
}

/// Each text once, behind the names of all that it is about.
pub(crate) fn by_text<'a>(each: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let mut names: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for (name, text) in each {
        let i = *at.entry(text).or_insert_with(|| {
            names.push((text, Vec::new()));
            names.len() - 1
        });
        if names[i].1.last() != Some(&name) {
            names[i].1.push(name);
        }
    }
    let line = |(text, names): (&str, Vec<&str>)| {
        const SHOWN: usize = 10;
        let mut of = names[..names.len().min(SHOWN)].join(", ");
        if names.len() > SHOWN {
            of.push_str(&format!(" and {} more", names.len() - SHOWN));
        }
        format!("{of}: {text}")
    };
    names.into_iter().map(line).collect()
}
