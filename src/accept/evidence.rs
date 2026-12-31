//! The unified acceptance report (schema 1.0): one format for software,
//! model, agent, dataset and infrastructure evidence.
//!
//! Each [`Check`] states its [`EvidenceKind`]. Kinds are never ranked
//! against each other: statistical evidence is an estimate with an interval,
//! judgment evidence is an assessment with measured agreement, and only
//! formal evidence may claim a property holds for all inputs.

use crate::accept::policy::VERIFICATION;
use crate::limitations;
use crate::model::{
    ContractOutcome, EvidenceLevel, EvidenceStatus, RuntimeEvidenceStatus, VerificationReport,
};
use anyhow::{Context, Result};
use jiff::Timestamp;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

pub const ACCEPTANCE_SCHEMA_VERSION: &str = "1.1.0";

/// What kind of evidence a check is. See `ROADMAP.md` §1.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceKind {
    /// A pattern is present or absent in code or configuration as written.
    Static,
    /// These specific executions behaved this way.
    Observed,
    /// An estimate over samples, with a confidence interval.
    Statistical,
    /// An assessment by human reviewers or a calibrated judge.
    Judgment,
    /// A property holds for all inputs within a stated model. Only formal
    /// verification adapters produce it.
    Formal,
}

impl EvidenceKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Observed => "observed",
            Self::Statistical => "statistical",
            Self::Judgment => "judgment",
            Self::Formal => "formal",
        }
    }
}

/// What is being accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubjectKind {
    Software,
    Model,
    Agent,
    Dataset,
    Infrastructure,
}

impl SubjectKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Model => "model",
            Self::Agent => "agent",
            Self::Dataset => "dataset",
            Self::Infrastructure => "infrastructure",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Subject {
    pub kind: SubjectKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Content digest of the thing evaluated (source tree, model weights,
    /// agent build, dataset manifest), e.g. `sha256:…`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// Outcome of one check. `Info` records measurements without a verdict of
/// its own; policies may still set thresholds on its measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CheckVerdict {
    Pass,
    Fail,
    Inconclusive,
    Info,
}

impl CheckVerdict {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Inconclusive => "INCONCLUSIVE",
            Self::Info => "INFO",
        }
    }
}

/// A sampled estimate. Required for statistical evidence: without `n`,
/// trials, method and interval the estimate cannot support a decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Estimate {
    pub metric: String,
    pub value: f64,
    pub lower: f64,
    pub upper: f64,
    /// Two-sided confidence level of `[lower, upper]`, e.g. 0.95.
    pub confidence: f64,
    /// Number of independent items scored.
    pub n: usize,
    /// Number of repeated trials per item (1 for a single run).
    pub trials: usize,
    /// Interval method, e.g. `wilson`, `bootstrap-percentile`.
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset_digest: Option<String>,
}

impl Estimate {
    /// Problems that make this estimate unusable for a decision.
    pub fn defects(&self) -> Vec<String> {
        let mut d = Vec::new();
        if self.n == 0 {
            d.push("sample size n is 0".into());
        }
        if self.trials == 0 {
            d.push("trial count is 0".into());
        }
        if self.method.trim().is_empty() {
            d.push("interval method is not stated".into());
        }
        if !(self.confidence > 0.0 && self.confidence < 1.0) {
            d.push("confidence level is not in (0, 1)".into());
        }
        if !(self.lower.is_finite() && self.upper.is_finite()) || self.lower > self.upper {
            d.push("interval is missing or malformed".into());
        } else if self.upper - self.lower <= 0.0 {
            d.push("interval has zero width: the sample cannot measure its own uncertainty".into());
        }
        if !self.value.is_finite() {
            d.push("point estimate is not a finite number".into());
        }
        d
    }
}

/// One piece of acceptance evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Check {
    /// Stable dotted identifier, e.g. `requirement.CP-1`, `model.accuracy`.
    pub id: String,
    pub title: String,
    pub kind: EvidenceKind,
    pub verdict: CheckVerdict,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measurements: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<Estimate>,
    /// References to where the evidence came from (files, trace ids, URLs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

impl Check {
    pub fn new(id: impl Into<String>, title: impl Into<String>, kind: EvidenceKind) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind,
            verdict: CheckVerdict::Info,
            measurements: BTreeMap::new(),
            attributes: BTreeMap::new(),
            estimate: None,
            evidence: Vec::new(),
            reasons: Vec::new(),
        }
    }
    pub fn verdict(mut self, v: CheckVerdict) -> Self {
        self.verdict = v;
        self
    }
    pub fn measure(mut self, key: impl Into<String>, value: f64) -> Self {
        self.measurements.insert(key.into(), value);
        self
    }
    pub fn attr(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.insert(key.into(), value.into());
        self
    }
    pub fn reason(mut self, r: impl Into<String>) -> Self {
        self.reasons.push(r.into());
        self
    }
}

/// Where a report's checks came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SourceRef {
    pub kind: String,
    pub path: String,
    // Identifies the source as evidence; `digest_of` says by what. (A doc
    // comment would change the published schemas.)
    pub digest: String,
}

/// What the digest of a source is of. Only one of the file's bytes can be
/// compared with the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestOf {
    /// The bytes of the file.
    Bytes,
    /// A report's canonical JSON, so that the same report re-indented is the
    /// same evidence (v0.23).
    Report,
    /// A decision's content: its `decision_digest`.
    Decision,
}

impl SourceRef {
    pub fn digest_of(&self) -> DigestOf {
        match self.kind.as_str() {
            "report" => DigestOf::Report,
            "original-decision" | "fresh-decision" => DigestOf::Decision,
            _ => DigestOf::Bytes,
        }
    }
}

/// Digest of a report's canonical JSON (sorted keys, no whitespace).
pub(crate) fn canonical_digest(report: &serde_json::Value) -> Result<String> {
    let text = serde_json::to_string(report)?;
    Ok(format!("sha256:{}", sha256_hex(text.as_bytes())))
}

/// The file a report was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFrom {
    pub path: String,
    /// SHA-256 of the bytes that were read.
    pub digest: String,
}

/// Unified acceptance report, schema 1.0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AcceptanceReport {
    /// Refused on read when it names a schema this release does not read.
    #[serde(deserialize_with = "crate::schemas::de_acceptance_version")]
    #[schemars(with = "String")]
    pub schema_version: String,
    pub tool_version: String,
    pub generated_at: Timestamp,
    pub subject: Subject,
    pub verdict: CheckVerdict,
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
    /// The work tree a converted verification report is about, so that the
    /// gate can compare it as it does for the original (1.0.0-rc.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanned: Option<ScannedTree>,
    /// Digest of the report as written, and optionally a signature over it
    /// (`codeproof seal`). Reports without one are unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<ReportSeal>,
    /// The file this report was read from, by its bytes: `sources` names it
    /// by its canonical digest. Known to the reader only, never written.
    #[serde(skip)]
    pub read_from: Option<ReadFrom>,
}

/// What a verification report records of the tree it scanned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ScannedTree {
    pub root: String,
    pub source_tree_hash: String,
    pub config_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tree_digest: Option<String>,
    /// Whether the tree had uncommitted changes of any kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_dirty: Option<bool>,
    /// The changes among them that bear on the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted_digest: Option<String>,
}

/// Seal of an acceptance report: `digest` covers the report with `seal`
/// removed; `signature` signs the digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReportSeal {
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SealSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SealSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature_hex: String,
}

/// How far an evidence report can be shown to be the one its producer wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Integrity {
    /// The seal holds and its signature verifies against the evidence key.
    Signed,
    /// The seal holds; no signature was checked (or none verified).
    Sealed,
    /// The report carries no seal: anything could have written it.
    Unverified,
    /// The seal does not match the content; no check from it may pass.
    Broken,
}

impl Integrity {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Signed => "signed",
            Self::Sealed => "sealed",
            Self::Unverified => "unverified",
            Self::Broken => "broken",
        }
    }
}

/// Integrity of one evidence file, as recorded in a gate decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct EvidenceIntegrity {
    pub path: String,
    pub digest: String,
    pub integrity: Integrity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Whether the signature verified as one of `key_id`. When it did not,
    /// the report only claims that key (decision schema 1.2.0; older records
    /// say `signed` in `integrity` when it did).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_verified: Option<bool>,
    /// The report was made on a work tree with changes that are in no commit
    /// and bear on its result (decision schema 1.2.0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl EvidenceIntegrity {
    /// The key the report names but was not shown to be signed with.
    pub fn claimed_key(&self) -> Option<&str> {
        let verified = self
            .key_verified
            .unwrap_or(self.integrity != Integrity::Sealed);
        self.key_id.as_deref().filter(|_| !verified)
    }
}

impl AcceptanceReport {
    /// Whether the tree it was made on had changes that bear on the result
    /// and that the commit it names does not hold.
    pub fn has_uncommitted(&self) -> bool {
        let scanned = self.scanned.as_ref();
        let moved = |l: &String| l.starts_with(crate::artifact::HEAD_MOVED);
        scanned.is_some_and(|s| s.uncommitted.as_ref().is_some_and(|u| !u.is_empty()))
            || self.limitations.iter().any(moved)
    }

    pub fn new(subject: Subject, checks: Vec<Check>) -> Self {
        let verdict = overall_verdict(&checks);
        Self {
            schema_version: ACCEPTANCE_SCHEMA_VERSION.to_string(),
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            generated_at: Timestamp::now(),
            subject,
            verdict,
            checks,
            sources: Vec::new(),
            limitations: Vec::new(),
            scanned: None,
            seal: None,
            read_from: None,
        }
    }

    /// Digest of the report with its seal removed.
    pub fn content_digest(&self) -> Result<String> {
        let mut copy = self.clone();
        copy.seal = None;
        Ok(format!(
            "sha256:{}",
            sha256_hex(serde_json::to_string(&copy)?.as_bytes())
        ))
    }

    /// Refuses the report at `path`, whose text is `raw`, if it was changed
    /// since it was sealed: nothing may sign it for what it says now.
    pub fn refuse_broken_seal(&self, raw: &str, path: &Path) -> Result<()> {
        let Some(seal) = &self.seal else {
            return Ok(());
        };
        if self.content_digest()? != seal.digest {
            anyhow::bail!(
                "{} was modified after it was sealed: make the report again, or, if the change is meant, remove its `seal` first",
                path.display()
            );
        }
        if let Some(why) = crate::schemas::unsigned_part("acceptance-report", raw)? {
            anyhow::bail!("{}: {why}", path.display());
        }
        Ok(())
    }

    /// Seals the report and, with a key, signs the seal.
    pub fn seal(&mut self, key: Option<&Path>) -> Result<()> {
        self.seal = None;
        let digest = self.content_digest()?;
        let signature = match key {
            Some(k) => {
                let (key_id, sig) = crate::artifact::sign_message_ed25519(digest.as_bytes(), k)?;
                Some(SealSignature {
                    algorithm: "ed25519".into(),
                    key_id,
                    signature_hex: sig,
                })
            }
            None => None,
        };
        self.seal = Some(ReportSeal { digest, signature });
        Ok(())
    }

    /// Recomputes `verdict` from the checks.
    pub fn refresh_verdict(&mut self) {
        self.verdict = overall_verdict(&self.checks);
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }
}

/// FAIL if any check failed, INCONCLUSIVE if any is inconclusive or nothing
/// gave a verdict, PASS otherwise. Missing evidence is never a pass.
pub fn overall_verdict(checks: &[Check]) -> CheckVerdict {
    if checks.iter().any(|c| c.verdict == CheckVerdict::Fail) {
        CheckVerdict::Fail
    } else if checks
        .iter()
        .any(|c| c.verdict == CheckVerdict::Inconclusive)
        || !checks.iter().any(|c| c.verdict == CheckVerdict::Pass)
    {
        CheckVerdict::Inconclusive
    } else {
        CheckVerdict::Pass
    }
}

/// Words that claim proof, which only formal evidence may use.
const PROOF_WORDS: [&str; 4] = ["proven", "proved", "provably", "proof"]; // formal only

/// Folds the look-alikes a forger could use to slip past a word match into
/// plain ASCII: invisible format characters (zero-width spaces and joiners,
/// soft hyphens, the byte-order mark) are dropped, fullwidth Latin letters
/// and the Cyrillic and Greek letters that look like Latin ones become their
/// Latin twins.
fn fold_lookalikes(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\u{00AD}'
            | '\u{034F}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}' => None,
            '\u{FF21}'..='\u{FF3A}' => char::from_u32(c as u32 - 0xFF21 + 'A' as u32),
            '\u{FF41}'..='\u{FF5A}' => char::from_u32(c as u32 - 0xFF41 + 'a' as u32),
            'а' | 'А' | 'α' | 'Α' => Some('a'),
            'е' | 'Е' | 'ε' | 'Ε' => Some('e'),
            'о' | 'О' | 'ο' | 'Ο' => Some('o'),
            'р' | 'Р' | 'ρ' | 'Ρ' => Some('p'),
            'ѵ' | 'Ѵ' | 'ν' | 'Ν' => Some('v'),
            'у' | 'У' | 'γ' => Some('y'),
            'к' | 'К' | 'κ' | 'Κ' => Some('k'),
            'і' | 'І' | 'ι' | 'Ι' => Some('i'),
            'ԁ' => Some('d'),
            'Ь' | 'ь' => Some('b'),
            'г' => Some('r'),
            _ => Some(c),
        })
        .collect()
}

/// Whether `s` claims proof: one of [`PROOF_WORDS`] in any case, as a whole
/// word (so `unproven` and `provenance` do not count), after look-alike
/// letters and invisible characters are folded away.
pub fn claims_proof(s: &str) -> bool {
    fold_lookalikes(s)
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| PROOF_WORDS.iter().any(|p| w.eq_ignore_ascii_case(p)))
}

/// Characters that render as nothing (format controls, fillers, variation
/// selectors, tag characters) or only decorate the letter before them
/// (combining marks): a forger can put them inside a word without changing
/// how it reads, so they are removed before a word is judged.
fn is_invisible_or_mark(c: char) -> bool {
    is_invisible(c)
        || matches!(c,
        '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// The first of the two.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}'
        | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Letters and marks of the scripts that a joiner is part of the spelling of:
/// `علی‌رضا`, `ශ්‍රී`.
static JOINING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[[\p{L}\p{M}]&&[\p{Arabic}\p{Syriac}\p{Nko}\p{Mandaic}\p{Mongolian}\p{Devanagari}\p{Bengali}\p{Gurmukhi}\p{Gujarati}\p{Oriya}\p{Tamil}\p{Telugu}\p{Kannada}\p{Malayalam}\p{Sinhala}\p{Myanmar}\p{Khmer}\p{Tibetan}\x{64B}-\x{655}\x{670}]]$",
    )
    .expect("a valid pattern")
});
static PICTURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{Extended_Pictographic}$").expect("a valid pattern"));
/// Those that have forms which a selector tells apart: `葛城`.
static WITH_FORMS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[[\p{L}\p{Nl}]&&[\p{Han}\p{Mongolian}\p{Myanmar}\p{Phags_Pa}\p{Manichaean}]]$")
        .expect("a valid pattern")
});

/// Whether the character at `i`, which is not shown itself, belongs there: it
/// is how the name is written, and changes how what is beside it looks.
fn belongs(name: &[char], i: usize) -> bool {
    let is = |re: &Regex, c: Option<&char>| c.is_some_and(|c| re.is_match(&c.to_string()));
    let before = i.checked_sub(1).and_then(|b| name.get(b));
    let after = name.get(i + 1);
    match name[i] {
        // Malayalam also ends a word with one, behind the sign that takes the
        // vowel away.
        '\u{200D}' if before == Some(&'\u{0D4D}') => true,
        '\u{200C}' | '\u{200D}' | '\u{180E}' if is(&JOINING, before) => is(&JOINING, after),
        '\u{200D}' => {
            let colour = |c: &&char| !matches!(**c, '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}');
            is(&PICTURE, name[..i].iter().rev().take(3).find(colour)) && is(&PICTURE, after)
        }
        '\u{180B}'..='\u{180D}' | '\u{180F}' => is(&JOINING, before),
        '\u{FE00}'..='\u{FE0D}' | '\u{E0100}'..='\u{E01EF}' => is(&WITH_FORMS, before),
        // As text or as a picture: `❤️`, `1️⃣`.
        '\u{FE0E}' | '\u{FE0F}' => {
            is(&PICTURE, before)
                || before.is_some_and(|c| c.is_ascii_digit() || matches!(c, '#' | '*'))
        }
        _ => false,
    }
}

/// Why `name` does not say who approved something: nobody can read it, or it
/// does not read as it is written (it turns the text around it).
pub fn unreadable_name(name: &str) -> Option<String> {
    let all: Vec<char> = name.chars().collect();
    let hidden = |i: &usize| {
        let c = all[*i];
        (c.is_control() || is_invisible(c)) && !belongs(&all, *i)
    };
    if let Some(i) = (0..all.len()).find(hidden) {
        let what = match all[i] {
            '\u{200E}' => ", a left-to-right mark",
            '\u{200F}' => ", a right-to-left mark",
            _ => "",
        };
        return Some(format!(
            "has a character that is not shown or changes how the text reads (U+{:04X}{what}, character {} of the name): take it out",
            all[i] as u32,
            i + 1
        ));
    }
    (!name.chars().any(char::is_alphanumeric)).then(|| "has no letter or digit".into())
}

/// Whether the word `w` (invisibles removed, look-alikes folded) could be
/// `target` spelt with letters outside ASCII that no fold list names
/// (mathematical letters, small capitals, letter-like symbols): it has a
/// character outside ASCII, about as many characters as `target` (one more
/// or fewer, for an invisible no list names), and its ASCII letters appear
/// in `target` in the same order. `région` is not `claim`, and `Île` is not
/// `proof`; `c\u{217C}aim` is `claim`.
fn could_spell(w: &str, target: &str) -> bool {
    if w.is_ascii() {
        return false;
    }
    let n = w.chars().count();
    if n + 1 < target.len() || n > target.len() + 1 {
        return false;
    }
    let mut t = target.chars();
    w.chars()
        .filter(char::is_ascii_alphabetic)
        .all(|c| t.any(|x| x.eq_ignore_ascii_case(&c)))
}

pub(super) fn clean(s: &str) -> String {
    fold_lookalikes(
        &s.chars()
            .filter(|c| !is_invisible_or_mark(*c))
            .collect::<String>(),
    )
}

/// Whether an attribute key names a claim: `claim` in any case, ignoring
/// surrounding blanks, invisible characters and look-alike letters; any key
/// whose ASCII letters alone spell `claim`; and any key that could be
/// `claim` spelt in letters outside ASCII ([`could_spell`]). Other keys with
/// characters outside ASCII (`région`) are ordinary attributes (1.0.0-rc.1
/// review: every non-ASCII key used to count as a claim).
fn is_claim_key(k: &str) -> bool {
    let c = clean(k);
    let c = c.trim();
    if c.eq_ignore_ascii_case("claim") || could_spell(c, "claim") {
        return true;
    }
    let letters: String = k
        .chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    letters == "claim"
}

/// Whether a claim value claims proof: [`claims_proof`] after invisible
/// characters are removed, or a word that could be a proof word spelt in
/// letters outside ASCII ([`could_spell`]). Text such as
/// `measured – 95% CI` is not a proof claim because it has a dash.
fn value_claims_proof(v: &str) -> bool {
    let c = clean(v);
    claims_proof(&c)
        || c.split(|ch: char| !ch.is_alphanumeric())
            .any(|w| PROOF_WORDS.iter().any(|p| could_spell(w, p)))
}

/// Whether the attribute `key = value` is a proof claim that only a passing
/// formal check may make: a claim key ([`is_claim_key`]) whose value claims
/// proof ([`value_claims_proof`]). Plain claims such as `estimated`, and
/// claims in other scripts that spell no proof word, are not proof claims.
#[doc(hidden)]
pub fn is_proof_claim(key: &str, value: &str) -> bool {
    is_claim_key(key) && value_claims_proof(value)
}

/// Why a statistical check cannot carry a PASS or INFO: an estimate without `n`,
/// trials, an interval, a method or a dataset digest supports no decision.
pub fn statistical_pass_defects(c: &Check) -> Vec<String> {
    let Some(e) = &c.estimate else {
        return vec!["it has no estimate (n, interval, method, dataset digest)".into()];
    };
    let mut d = e.defects();
    if e.dataset_digest
        .as_deref()
        .and_then(crate::accept::intelos::bare_sha256)
        .is_none()
    {
        d.push("its estimate names no SHA-256 dataset digest".into());
    }
    d
}

/// Holds every check of a report read from outside to what its evidence
/// kind may show (v0.39):
///
/// - only a passing `formal` check may claim proof. On any other check a
///   `claim` attribute (the key in any case, spacing or look-alike spelling)
///   that claims proof (in any case or look-alike spelling) is removed; on a
///   check that is not formal the claim was forged, so a PASS or INFO
///   verdict becomes INCONCLUSIVE;
/// - a statistical PASS or INFO needs a complete estimate with a dataset
///   digest ([`statistical_pass_defects`]); without one it becomes
///   INCONCLUSIVE. A FAIL stays a FAIL: weakening it to INCONCLUSIVE could
///   turn a block into an escalation.
pub fn enforce_evidence_kinds(r: &mut AcceptanceReport) {
    for c in &mut r.checks {
        let formal_pass = c.kind == EvidenceKind::Formal && c.verdict == CheckVerdict::Pass;
        let claim_keys: Vec<String> = if formal_pass {
            Vec::new()
        } else {
            c.attributes
                .iter()
                .filter(|(k, v)| is_proof_claim(k, v))
                .map(|(k, _)| k.clone())
                .collect()
        };
        if !claim_keys.is_empty() {
            for k in &claim_keys {
                c.attributes.remove(k);
            }
            if c.kind == EvidenceKind::Formal {
                c.reasons.push(format!(
                    "evidence kind: a formal check that is {} establishes nothing for all inputs; its claim attribute was removed",
                    c.verdict.label()
                ));
            } else {
                if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
                    c.verdict = CheckVerdict::Inconclusive;
                }
                c.reasons.push(format!(
                    "evidence kind: {} evidence cannot establish a property for all inputs (only a passing formal check can); its claim attribute was removed",
                    c.kind.label()
                ));
            }
        }
        if c.kind == EvidenceKind::Statistical
            && matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info)
        {
            let defects = statistical_pass_defects(c);
            if !defects.is_empty() {
                c.reasons.push(format!(
                    "evidence kind: a statistical {} needs n, an interval, a method and a dataset digest, but {}",
                    c.verdict.label(),
                    defects.join("; ")
                ));
                c.verdict = CheckVerdict::Inconclusive;
            }
        }
    }
    r.refresh_verdict();
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    Ok(format!("sha256:{}", sha256_hex(&bytes)))
}

/// Converts a software `VerificationReport` into acceptance checks.
pub fn from_verification_report(report: &VerificationReport) -> AcceptanceReport {
    let mut checks = Vec::new();

    // A run in which nobody saw a test. A report from before 1.0.0-rc.14 does
    // not say so, but its command may be one that starts nothing.
    let unseen = report.test_run.as_ref().is_some_and(|run| {
        crate::verifier::saw_no_test(report)
            || report.requirements.is_empty()
                && crate::listing::starts_nothing(&run.command)
                && !crate::zero_tests::shows_a_test(&run.stdout_tail, &run.stderr_tail)
    });
    let mut contracts = report.contract_results.iter().map(|c| c.outcome);
    let observed = report.test_run.is_some() && !unseen
        || contracts.any(|o| matches!(o, ContractOutcome::Passed | ContractOutcome::Failed));
    let overall = Check::new(
        VERIFICATION,
        format!("CodeProof verification of {}", report.project_name),
        // Without a run it rests on the source: see `policy::without_a_run`.
        if observed {
            EvidenceKind::Observed
        } else {
            EvidenceKind::Static
        },
    )
    .verdict(match report.verdict {
        crate::model::Verdict::Pass => CheckVerdict::Pass,
        crate::model::Verdict::Fail => CheckVerdict::Fail,
        crate::model::Verdict::Inconclusive => CheckVerdict::Inconclusive,
    })
    .measure("files_scanned", report.files_scanned as f64)
    .measure("test_cases_found", report.test_cases_found as f64);
    let mut overall = overall;
    overall
        .reasons
        .extend(report.threshold_failures.iter().cloned());
    overall
        .reasons
        .extend(report.inconclusive_gates.iter().cloned());
    let limitation = |l: &String| format!("{}{l}", limitations::MARK);
    overall
        .reasons
        .extend(limitations::of_whole(report).map(limitation));
    checks.push(overall);

    if let Some(run) = &report.test_run {
        // It exited 0, and its runner counts failures.
        let failed = crate::run_outcome::gate_in(&report.inconclusive_gates);
        let mut c = Check::new("tests.suite", "Test suite run", EvidenceKind::Observed)
            .verdict(
                if run.timed_out
                    || run.zero_tests_detected
                    || failed.is_some()
                    || unseen && run.passed
                {
                    CheckVerdict::Inconclusive
                } else if run.passed {
                    CheckVerdict::Pass
                } else {
                    CheckVerdict::Fail
                },
            )
            .measure("exit_code", run.exit_code as f64)
            .measure("duration_ms", run.duration_ms as f64)
            .attr("command", run.command.clone());
        if let Some(obs) = &run.observed_tests {
            c = c
                .measure("observed_passed", obs.passed_count() as f64)
                .measure("observed_failed", obs.failed_count() as f64);
        }
        c.reasons.extend(failed.cloned());
        checks.push(c);
    }

    for r in &report.requirements {
        let verdict = match r.status {
            EvidenceStatus::Verified => CheckVerdict::Pass,
            EvidenceStatus::Failed | EvidenceStatus::Weak => CheckVerdict::Fail,
            EvidenceStatus::Inconclusive | EvidenceStatus::NotTested => CheckVerdict::Inconclusive,
            EvidenceStatus::NotApplicable => continue,
        };
        let executed = matches!(
            r.runtime_evidence,
            RuntimeEvidenceStatus::Passed | RuntimeEvidenceStatus::Failed
        );
        let mut c = Check::new(
            format!("requirement.{}", r.id),
            r.title.clone(),
            if executed {
                EvidenceKind::Observed
            } else {
                EvidenceKind::Static
            },
        )
        .verdict(verdict)
        .measure("matched_tests", r.matched_tests.len() as f64)
        .measure("assertions", r.total_assertions as f64)
        .measure("surviving_mutants", r.surviving_mutants as f64)
        .measure("evidence_level", level_rank(r.evidence_level) as f64)
        .attr("evidence_level", r.evidence_level.label())
        .attr("criticality", format!("{:?}", r.criticality).to_lowercase())
        .attr("status", format!("{:?}", r.status));
        c.reasons.extend(r.reasons.iter().cloned());
        c.reasons
            .extend(limitations::of_requirement(report, r).map(limitation));
        c.evidence.extend(r.matched_tests.iter().cloned());
        checks.push(c);
    }

    let mut static_check = Check::new(
        "static.findings",
        "Static analysis findings by rule",
        EvidenceKind::Static,
    )
    .measure("total", report.findings.len() as f64);
    // Every rule is measured, so "no findings" reads as 0 rather than missing.
    for kind in crate::model::FindingKind::all() {
        static_check
            .measurements
            .insert(kind.rule_id().to_string(), 0.0);
    }
    for f in &report.findings {
        *static_check
            .measurements
            .entry(f.kind.rule_id().to_string())
            .or_default() += 1.0;
    }
    checks.push(static_check);

    if let Some(m) = &report.mutation {
        let mut c = Check::new("mutation", "Mutation testing", EvidenceKind::Observed)
            .measure("killed", m.killed as f64)
            .measure("survived", m.survived as f64)
            .measure("tested", m.tested as f64)
            .measure("timeouts", m.timeouts as f64);
        if let Some(score) = m.conclusive_score_pct {
            c = c.measure("score_pct", score);
        }
        checks.push(c);
    }

    for contract in &report.contract_results {
        checks.push(
            Check::new(
                format!("contract.{}", contract.name),
                format!("Contract {} for {}", contract.name, contract.requirement_id),
                EvidenceKind::Observed,
            )
            .verdict(match contract.outcome {
                ContractOutcome::Passed => CheckVerdict::Pass,
                ContractOutcome::Failed => CheckVerdict::Fail,
                ContractOutcome::Error | ContractOutcome::Skipped => CheckVerdict::Inconclusive,
            })
            .measure("duration_ms", contract.duration_ms as f64)
            .attr("target", contract.target.clone())
            .reason(contract.message.clone()),
        );
    }

    let mut acc = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: report.project_name.clone(),
            version: report.git_commit.clone(),
            digest: Some(format!("sha256:{}", report.source_tree_hash)),
        },
        checks,
    );
    // The overall verdict of a converted report is the verification verdict;
    // informational checks do not change it.
    acc.limitations = report.limitations.clone();
    acc.scanned = Some(ScannedTree {
        root: report.root_path.clone(),
        source_tree_hash: report.source_tree_hash.clone(),
        config_digest: report.manifest.config_digest.clone(),
        input_tree_digest: report.manifest.input_tree_digest.clone(),
        git_dirty: report.manifest.git_dirty,
        uncommitted: report.manifest.uncommitted.clone(),
        uncommitted_digest: report.manifest.uncommitted_digest.clone(),
    });
    // The verification's own time (covered by its proof hash), not the time
    // it was loaded: fleet ordering by signed time relies on it.
    acc.generated_at = report.generated_at;
    acc.refresh_verdict();
    acc
}

fn level_rank(level: EvidenceLevel) -> u8 {
    match level {
        EvidenceLevel::None => 0,
        EvidenceLevel::Traced => 1,
        EvidenceLevel::Tested => 2,
        EvidenceLevel::Confirmed => 3,
    }
}

/// Loads an acceptance report, converting a software `VerificationReport`
/// when that is what the file holds.
pub fn load_any_report(path: &Path) -> Result<AcceptanceReport> {
    Ok(load_report_checked(path, None)?.0)
}

/// Has a decision say something that `r` does not show, whatever the rules
/// make of it.
pub(crate) fn limit(r: &mut AcceptanceReport, what: String) {
    if let Some(check) = r.checks.first_mut() {
        check.reasons.push(format!("{}{what}", limitations::MARK));
    }
}

/// Demotes every passing or informational check: evidence that cannot be
/// shown to be the report its producer wrote proves nothing.
pub(crate) fn demote(r: &mut AcceptanceReport, reason: &str) {
    for c in &mut r.checks {
        if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
            c.verdict = CheckVerdict::Inconclusive;
        }
        c.reasons.push(format!("integrity: {reason}"));
    }
    r.refresh_verdict();
}

fn signature_verifies(
    message: &str,
    key_id: &str,
    signature_hex: &str,
    key: &Path,
) -> Result<bool> {
    crate::artifact::verify_message_ed25519(message.as_bytes(), key_id, signature_hex, key)
}

/// Loads a report and establishes its integrity. With `evidence_key`, a
/// signature over the seal (an acceptance report's `seal`, a verification
/// report's `proof_hash`) is checked against that public key.
pub fn load_report_checked(
    path: &Path,
    evidence_key: Option<&Path>,
) -> Result<(AcceptanceReport, EvidenceIntegrity)> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read report {}", path.display()))?;
    report_from_str(&raw, path, evidence_key)
}

const NO_EVIDENCE_KEY: &str =
    "it is signed, but no evidence key was given to check the signature (--evidence-key)";

/// [`load_report_checked`] on text already read from `path` (which is
/// only named in errors and in the report's sources).
#[doc(hidden)]
pub fn report_from_str(
    raw: &str,
    path: &Path,
    evidence_key: Option<&Path>,
) -> Result<(AcceptanceReport, EvidenceIntegrity)> {
    let value: serde_json::Value = serde_json::from_str(raw)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    // Digest of the canonical JSON (sorted keys, no whitespace), so the
    // same report re-indented or re-ordered is recognisably the same
    // evidence (v0.23).
    let digest = canonical_digest(&value)?;
    let mut integrity = EvidenceIntegrity {
        path: path.display().to_string(),
        digest: digest.clone(),
        integrity: Integrity::Unverified,
        key_id: None,
        key_verified: None,
        uncommitted: false,
        note: None,
    };
    let acceptance = value.get("checks").is_some() && value.get("subject").is_some();
    let unknown = crate::schemas::unsigned_part(
        if acceptance {
            "acceptance-report"
        } else {
            "verification-report"
        },
        raw,
    )?;
    let mut report = if acceptance {
        let mut r = serde_json::from_value::<AcceptanceReport>(value)
            .with_context(|| format!("{} is not a valid acceptance report", path.display()))?;
        match r.seal.clone() {
            None => {
                integrity.note =
                    Some("the acceptance report carries no seal (`codeproof seal`)".into());
            }
            Some(seal) => {
                if r.content_digest()? != seal.digest {
                    integrity.integrity = Integrity::Broken;
                    let why = "the report's seal does not match its content: it was modified after it was sealed";
                    integrity.note = Some(why.into());
                    demote(&mut r, why);
                } else if let Some(why) = unknown {
                    integrity.integrity = Integrity::Broken;
                    demote(&mut r, &why);
                    integrity.note = Some(why);
                } else {
                    integrity.integrity = Integrity::Sealed;
                    if let (Some(key), Some(sig)) = (evidence_key, &seal.signature) {
                        integrity.key_id = Some(sig.key_id.clone());
                        if sig.algorithm == "ed25519"
                            && signature_verifies(
                                &seal.digest,
                                &sig.key_id,
                                &sig.signature_hex,
                                key,
                            )?
                        {
                            integrity.integrity = Integrity::Signed;
                        } else {
                            integrity.note = Some(
                                "the seal's signature does not verify against the evidence key"
                                    .into(),
                            );
                        }
                    } else if evidence_key.is_some() {
                        integrity.note = Some("the seal is not signed".into());
                    } else if seal.signature.is_some() {
                        integrity.note = Some(NO_EVIDENCE_KEY.into());
                    }
                }
            }
        }
        // The stored verdict is a summary; the checks are the evidence.
        r.refresh_verdict();
        r
    } else {
        let vr: VerificationReport = serde_json::from_value(value).with_context(|| {
            format!(
                "{} is neither an acceptance report nor a CodeProof verification report",
                path.display()
            )
        })?;
        let seal = match crate::artifact::compute_canonical_proof_hash(&vr) {
            Ok(actual) if !vr.proof_hash.is_empty() && actual == vr.proof_hash => unknown,
            Ok(_) if vr.proof_hash.is_empty() => {
                Some("the report carries no proof_hash seal".to_string())
            }
            Ok(_) => Some(format!(
                "the report's proof_hash does not match its content: it was modified after it was sealed, or written under another schema (this one says {})",
                vr.schema_version
            )),
            Err(e) => Some(format!("the report's seal could not be recomputed: {e}")),
        };
        let mut r = from_verification_report(&vr);
        match seal {
            Some(reason) => {
                integrity.integrity = if vr.proof_hash.is_empty() {
                    Integrity::Unverified
                } else {
                    Integrity::Broken
                };
                integrity.note = Some(reason.clone());
                demote(&mut r, &reason);
            }
            None => {
                integrity.integrity = Integrity::Sealed;
                if let Some(key) = evidence_key {
                    match &vr.signature {
                        Some(sig) => {
                            integrity.key_id = Some(sig.key_id.clone());
                            if sig.algorithm == "ed25519"
                                && signature_verifies(
                                    &vr.proof_hash,
                                    &sig.key_id,
                                    &sig.signature_hex,
                                    key,
                                )?
                            {
                                integrity.integrity = Integrity::Signed;
                            } else {
                                integrity.note = Some(
                                    "the report's signature does not verify against the evidence key"
                                        .into(),
                                );
                            }
                        }
                        None => integrity.note = Some("the report is not signed".into()),
                    }
                } else if vr.signature.is_some() {
                    integrity.note = Some(NO_EVIDENCE_KEY.into());
                }
            }
        }
        r
    };
    integrity.uncommitted = report.has_uncommitted();
    if integrity.key_id.is_some() {
        integrity.key_verified = Some(integrity.integrity == Integrity::Signed);
    }
    // What each check may claim follows from its evidence kind, whatever
    // the file says (v0.39).
    enforce_evidence_kinds(&mut report);
    report.sources.push(SourceRef {
        kind: "report".into(),
        path: path.display().to_string(),
        digest,
    });
    // Of the text that was parsed, not of the file as it is by now.
    report.read_from = Some(ReadFrom {
        path: path.display().to_string(),
        digest: format!("sha256:{}", sha256_hex(raw.as_bytes())),
    });
    Ok((report, integrity))
}
