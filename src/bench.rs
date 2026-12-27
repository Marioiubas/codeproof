use crate::analyzer::analyze_source;
use crate::language::Language;
use crate::model::FindingKind;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

pub mod cases;

/// Benchmark evaluation tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchSuite {
    Regression,
    Dev,
    Heldout,
    All,
    /// Every rule measured: the regression and dev suites plus the on-disk
    /// corpus (`fixtures/bench`), with per-rule negatives and the minimum
    /// case counts enforced.
    Accuracy,
}

impl BenchSuite {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Regression => "regression",
            Self::Dev => "dev",
            Self::Heldout => "heldout",
            Self::All => "all",
            Self::Accuracy => "accuracy",
        }
    }
}

/// 95% Wilson score confidence interval for a binomial proportion in `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfidenceInterval {
    pub lower: f64,
    pub upper: f64,
}

/// A single labeled benchmark case in CodeProof Bench.
#[derive(Debug, Clone)]
pub struct BenchCase {
    pub id: String,
    pub language: Language,
    pub file_path: String,
    pub expected_defect: Option<FindingKind>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleBenchMetrics {
    pub rule_id: String,
    pub label: String,
    pub expected: usize,
    pub tp: usize,
    pub fp: usize,
    pub fn_count: usize,
    /// `None` (JSON `null`) when the rule made no detection: undefined, not 100%.
    pub precision: Option<f64>,
    /// `None` when the suite has no case expecting this rule.
    pub recall: Option<f64>,
    pub precision_ci_95: Option<ConfidenceInterval>,
    pub recall_ci_95: Option<ConfidenceInterval>,
    /// Near-miss cases labelled as not this rule (the on-disk corpus).
    pub negatives: usize,
    /// Negatives on which the rule stayed silent.
    pub tn: usize,
    /// `tn / negatives`; `None` without negatives.
    pub specificity: Option<f64>,
    pub specificity_ci_95: Option<ConfidenceInterval>,
    /// Cases for this rule (positive or negative) excerpted from real
    /// repositories, and written for the corpus.
    pub real_cases: usize,
    pub authored_cases: usize,
}

/// One (rule, language) cell of the accuracy suite.
#[derive(Debug, Clone, Serialize)]
pub struct CellMetrics {
    pub rule_id: String,
    pub language: String,
    pub positives: usize,
    pub negatives: usize,
    pub tp: usize,
    pub tn: usize,
    pub recall: Option<f64>,
    pub recall_ci_95: Option<ConfidenceInterval>,
    pub specificity: Option<f64>,
    pub specificity_ci_95: Option<ConfidenceInterval>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LangBenchMetrics {
    pub language: String,
    pub total_cases: usize,
    pub tp: usize,
    pub fp: usize,
    pub tn: usize,
    pub fn_count: usize,
    pub precision: Option<f64>,
    pub recall: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BenchFailureDetail {
    pub case_id: String,
    pub kind: String,
    pub expected: Option<String>,
    pub observed: Vec<String>,
    /// For a near-miss negative: the rule it targets.
    pub negative_for: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BenchReport {
    pub suite: String,
    pub total_cases: usize,
    pub defective_cases: usize,
    pub clean_cases: usize,
    pub tp: usize,
    pub fp: usize,
    pub tn: usize,
    pub fn_count: usize,
    /// Detections of a rule other than the one a defective case expects.
    /// Each counts as a false positive for the rule that fired.
    pub wrong_rule_detections: usize,
    /// `None` (JSON `null`) when the ratio is undefined: no detections for
    /// precision, no defective cases for recall.
    pub precision: Option<f64>,
    pub recall: Option<f64>,
    pub f1: Option<f64>,
    pub false_verification_rate: Option<f64>,
    pub precision_ci_95: Option<ConfidenceInterval>,
    pub recall_ci_95: Option<ConfidenceInterval>,
    /// Set when the headline percentages are not a fair summary: some rule
    /// in the suite has fewer than [`MIN_RULE_CASES`] cases.
    pub headline_suppressed: Option<String>,
    pub elapsed_ms: u64,
    pub per_rule: Vec<RuleBenchMetrics>,
    pub per_language: Vec<LangBenchMetrics>,
    pub misclassified: Vec<BenchFailureDetail>,
    pub unsupported_defect_classes: Vec<String>,
    /// (rule, language) cells: the accuracy suite only.
    pub per_rule_language: Vec<CellMetrics>,
    /// Rules or cells below the accuracy suite's minimums ([`MIN_RULE_POSITIVES`],
    /// [`MIN_RULE_NEGATIVES`], [`MIN_CELL_CASES`]); empty for other suites.
    pub coverage_gaps: Vec<String>,
    /// The held-out suite read from a directory only: who contributed and
    /// labelled the cases, their agreement, and whether the run measures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heldout: Option<HeldoutSummary>,
}

/// Agreement between the two independent labels on every held-out case.
#[derive(Debug, Clone, Serialize)]
pub struct HeldoutSummary {
    /// Cases with two independent labels.
    pub cases: usize,
    /// Distinct labellers and contributors, sorted (handles, lower case).
    pub labellers: Vec<String>,
    pub contributors: Vec<String>,
    /// Share of cases where the two labels agree; `None` with no cases.
    pub raw_agreement: Option<f64>,
    /// Cohen's kappa over the two label slots (the labellers of a case
    /// ordered by handle). `None` when undefined: no cases, or chance
    /// agreement of 1 (every label the same).
    pub cohens_kappa: Option<f64>,
    /// Cases where the labellers disagreed and a third person settled it.
    pub disputed: usize,
    /// `MEASURED` or `INCONCLUSIVE`.
    pub verdict: String,
    /// Why the run is INCONCLUSIVE; `None` when it measures.
    pub reason: Option<String>,
}

/// Below this Cohen's kappa the labels are too unreliable to score against.
pub const MIN_HELDOUT_KAPPA: f64 = 0.6;

/// Where `bench --suite heldout` finds its corpus without `--corpus`.
pub const DEFAULT_HELDOUT_DIR: &str = "fixtures/heldout";

/// Cohen's kappa for two raters over binary labels given as (rater 1,
/// rater 2) pairs. `None` when there are no pairs or chance agreement is 1.
pub fn cohens_kappa(pairs: &[(bool, bool)]) -> Option<f64> {
    if pairs.is_empty() {
        return None;
    }
    // From integer counts: κ = (n·agree − Σ) / (n² − Σ), Σ = a·b + (n−a)(n−b).
    // One division of exact integers rounds once, to the double nearest
    // the true ratio, so a kappa of exactly 3/5 equals the literal 0.6.
    let n = pairs.len() as u128;
    let agree = pairs.iter().filter(|(a, b)| a == b).count() as u128;
    let a = pairs.iter().filter(|(a, _)| *a).count() as u128;
    let b = pairs.iter().filter(|(_, b)| *b).count() as u128;
    let chance = a * b + (n - a) * (n - b);
    let denominator = n * n - chance;
    if denominator == 0 {
        return None;
    }
    let numerator = (n * agree) as i128 - chance as i128;
    Some(numerator as f64 / denominator as f64)
}

/// The accuracy suite's minimum positives and negatives per rule, and cases
/// per (rule, language) pair the registry says the rule applies to. These
/// are coverage floors, not evidence of accuracy: 15 of 15 detected still
/// leaves a 95% recall interval of about [80%, 100%].
pub const MIN_RULE_POSITIVES: usize = 15;
pub const MIN_RULE_NEGATIVES: usize = 15;
pub const MIN_CELL_CASES: usize = 15;

/// A rule with fewer expected cases than this makes the suite-wide
/// percentages a poor summary, so the headline is suppressed.
pub const MIN_RULE_CASES: usize = 5;

fn ci(successes: usize, total: usize) -> Option<ConfidenceInterval> {
    (total > 0).then(|| wilson_ci_95(successes, total))
}

/// Computes a 95% Wilson score confidence interval (`z = 1.96`).
pub fn wilson_ci_95(successes: usize, total: usize) -> ConfidenceInterval {
    if total == 0 {
        return ConfidenceInterval {
            lower: 0.0,
            upper: 1.0,
        };
    }
    let n = total as f64;
    let p = successes as f64 / n;
    let z = 1.96_f64;
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = (z * ((p * (1.0 - p) + z2 / (4.0 * n)) / n).sqrt()) / denom;
    ConfidenceInterval {
        lower: round2((center - half).clamp(0.0, 1.0)),
        upper: round2((center + half).clamp(0.0, 1.0)),
    }
}

/// Runs the default 144-case regression benchmark corpus (77 defective + 67 clean controls).
pub fn run_benchmark() -> BenchReport {
    evaluate_cases(BenchSuite::Regression.label(), &build_corpus())
}

/// Where `bench --suite accuracy` finds its corpus by default (from a checkout).
pub const DEFAULT_CASES_DIR: &str = "fixtures/bench";

/// Runs a selected benchmark suite (`regression`, `dev`, `heldout`, or `all`).
pub fn run_benchmark_suite(suite: BenchSuite, corpus_path: Option<&Path>) -> Result<BenchReport> {
    let cases = match suite {
        BenchSuite::Regression => build_corpus(),
        BenchSuite::Dev => build_dev_corpus(),
        BenchSuite::Heldout => match corpus_path {
            Some(p) if !p.is_dir() => load_external_corpus(p)?,
            p => return run_heldout_suite(p.unwrap_or(Path::new(DEFAULT_HELDOUT_DIR))),
        },
        BenchSuite::Accuracy => {
            return run_accuracy_suite(corpus_path.unwrap_or(Path::new(DEFAULT_CASES_DIR)));
        }
        BenchSuite::All => {
            let mut combined = build_corpus();
            combined.extend(build_dev_corpus());
            if let Some(p) = corpus_path {
                combined.extend(load_external_corpus(p)?);
            }
            combined
        }
    };
    Ok(evaluate_cases(suite.label(), &cases))
}

#[derive(Debug, Deserialize)]
struct ExternalBenchCase {
    id: String,
    language: String,
    file_path: String,
    expected_defect: Option<String>,
    source: String,
}

/// Loads an external JSON held-out benchmark corpus without altering or tuning detectors.
pub fn load_external_corpus(path: &Path) -> Result<Vec<BenchCase>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read held-out corpus {}", path.display()))?;
    let items: Vec<ExternalBenchCase> = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse held-out corpus JSON {}", path.display()))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let language = parse_language_name(&item.language).ok_or_else(|| {
            anyhow::anyhow!(
                "Unsupported language `{}` in held-out case `{}`",
                item.language,
                item.id
            )
        })?;
        let expected_defect = match item.expected_defect {
            Some(ref spec) => Some(parse_finding_kind(spec).ok_or_else(|| {
                anyhow::anyhow!(
                    "Unknown expected_defect `{}` in held-out case `{}`",
                    spec,
                    item.id
                )
            })?),
            None => None,
        };
        out.push(BenchCase {
            id: item.id,
            language,
            file_path: item.file_path,
            expected_defect,
            source: item.source,
        });
    }
    Ok(out)
}

fn parse_language_name(name: &str) -> Option<Language> {
    match name.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => Some(Language::Rust),
        "typescript" | "ts" => Some(Language::TypeScript),
        "tsx" => Some(Language::Tsx),
        "javascript" | "js" => Some(Language::JavaScript),
        "python" | "py" => Some(Language::Python),
        "go" | "golang" => Some(Language::Go),
        "java" => Some(Language::Java),
        "kotlin" | "kt" => Some(Language::Kotlin),
        "csharp" | "c#" | "cs" => Some(Language::CSharp),
        "ruby" | "rb" => Some(Language::Ruby),
        _ => None,
    }
    .filter(|l| l.is_compiled_in())
}

fn parse_finding_kind(spec: &str) -> Option<FindingKind> {
    let norm = spec.trim();
    FindingKind::all()
        .iter()
        .copied()
        .find(|k| k.rule_id().eq_ignore_ascii_case(norm) || k.slug().eq_ignore_ascii_case(norm))
}

/// One case after the detector ran on it, whatever its origin.
struct Scored {
    id: String,
    /// Registry language name ("TypeScript" for TSX).
    language: &'static str,
    expected: Option<FindingKind>,
    /// A near-miss negative's target rule.
    negative_for: Option<FindingKind>,
    /// Rules not scored on this case.
    ignore: Vec<FindingKind>,
    origin: Option<cases::Origin>,
    observed: Vec<FindingKind>,
}

/// The registry's name for a language: TSX is analysed with its own grammar
/// but the registry lists it under TypeScript.
fn registry_language(l: Language) -> &'static str {
    match l {
        Language::Tsx => "TypeScript",
        other => other.display_name(),
    }
}

fn observed_kinds(id: &str, analysis: &crate::model::FileAnalysis) -> Vec<FindingKind> {
    if let Some(why) = &analysis.unanalyzed {
        eprintln!("note: bench case {id} is not wholly analysed: {why}");
    }
    let mut kinds: Vec<FindingKind> = Vec::new();
    for f in &analysis.findings {
        if !kinds.contains(&f.kind) {
            kinds.push(f.kind);
        }
    }
    kinds
}

/// Defects besides the labelled one that the built-in cases have by the
/// registry's own definitions, found when 0.36 triaged their errors: a test
/// whose only assertions are tautological has "zero non-tautological
/// assertions" (CP003), and `expect(2 + 2).toBe(4)` beside an ignored
/// production call "depends solely on literals" (CP009). They are not
/// scored on these cases rather than counted as extra positives, because
/// they were identified after seeing the detector's output.
const EMBEDDED_ALSO: &[(&str, &[FindingKind])] = {
    use FindingKind::{AssertionlessTest as A, DisconnectedAssertion as D};
    &[
        ("D15", &[A]),
        ("D16", &[A]),
        ("D17", &[A]),
        ("D18", &[A]),
        ("D19", &[A]),
        ("K06", &[A]),
        ("K07", &[A]),
        ("CS06", &[A]),
        ("CS07", &[A]),
        ("RB05", &[A]),
        ("RB09", &[A]),
        ("K19", &[A]),
        ("CS19", &[A]),
        ("RB19", &[A]),
        ("DEV-D20", &[A]),
        ("DEV-D10", &[A, FindingKind::TautologicalAssertion]),
        ("DEV-D13", &[A, FindingKind::TautologicalAssertion]),
        ("DEV-D14", &[A]),
        ("DEV-D09", &[D]),
        ("DEV-D11", &[D]),
        ("DEV-D12", &[D]),
        ("DEV-D23", &[D]),
        ("DEV-D24", &[D]),
        ("DEV-D27", &[D]),
        ("DEV-D34", &[D]),
        ("DEV-D35", &[D]),
        ("DEV-D39", &[D]),
        ("DEV-D40", &[D]),
    ]
};

fn score_embedded(cases: &[BenchCase]) -> Vec<Scored> {
    cases
        .iter()
        .map(|case| {
            let analysis = analyze_source(&case.file_path, case.language, &case.source)
                .expect("benchmark fixture must parse");
            Scored {
                id: case.id.clone(),
                language: registry_language(case.language),
                expected: case.expected_defect,
                negative_for: None,
                ignore: EMBEDDED_ALSO
                    .iter()
                    .find(|(id, _)| *id == case.id)
                    .map(|(_, ks)| ks.to_vec())
                    .unwrap_or_default(),
                origin: None,
                observed: observed_kinds(&case.id, &analysis),
            }
        })
        .collect()
}

fn score_disk(cases: &[cases::DiskCase]) -> Result<Vec<Scored>> {
    let mut out = Vec::with_capacity(cases.len());
    for c in cases {
        let observed = match &c.subject {
            cases::Subject::File { path, source } => {
                let analysis = analyze_source(path, c.language, source)
                    .with_context(|| format!("bench case {}", c.id))?;
                observed_kinds(&c.id, &analysis)
            }
            cases::Subject::Project {
                head,
                base,
                coverage,
            } => cases::run_project(head, base.as_deref(), coverage.as_deref())
                .with_context(|| format!("bench case {}", c.id))?,
        };
        out.push(Scored {
            id: c.id.clone(),
            language: registry_language(c.language),
            expected: c.positive.then_some(c.rule),
            negative_for: (!c.positive).then_some(c.rule),
            ignore: c.also.clone(),
            origin: Some(c.origin),
            observed,
        });
    }
    Ok(out)
}

fn evaluate_cases(suite_label: &str, cases: &[BenchCase]) -> BenchReport {
    let start = Instant::now();
    let scored = score_embedded(cases);
    score(suite_label, &scored, start, false)
}

#[derive(Default, Clone, Copy)]
struct RuleCounts {
    expected: usize,
    tp: usize,
    fp: usize,
    fn_count: usize,
    negatives: usize,
    tn: usize,
    real: usize,
    authored: usize,
}

#[derive(Default, Clone, Copy)]
struct CellCounts {
    positives: usize,
    negatives: usize,
    tp: usize,
    tn: usize,
}

fn score(suite_label: &str, cases: &[Scored], start: Instant, gate: bool) -> BenchReport {
    // Scored per (case, rule): a defective case is a true positive when its
    // expected rule fires and a false negative when it does not; every other
    // rule that fires on any case is a false positive for that rule (unless
    // the case lists it as not scored). A clean case with no detection is a
    // true negative; a near-miss negative is also a true negative for the
    // rule it targets when that rule stays silent.
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut tn = 0usize;
    let mut fn_count = 0usize;
    let mut wrong_rule_detections = 0usize;
    let mut misclassified = Vec::new();

    let mut rule_stats: BTreeMap<&'static str, RuleCounts> = BTreeMap::new();
    for k in FindingKind::all() {
        rule_stats.insert(k.rule_id(), RuleCounts::default());
    }
    let mut cells: BTreeMap<(&'static str, &'static str), CellCounts> = BTreeMap::new();

    // Per-language counters: (total, tp, fp, tn, fn)
    let mut lang_stats: BTreeMap<&'static str, (usize, usize, usize, usize, usize)> =
        BTreeMap::new();

    let mut defective_cases = 0usize;
    let mut clean_cases = 0usize;

    for case in cases {
        let lang_entry = lang_stats.entry(case.language).or_insert((0, 0, 0, 0, 0));
        lang_entry.0 += 1;
        let observed: Vec<FindingKind> = case
            .observed
            .iter()
            .copied()
            .filter(|k| !case.ignore.contains(k))
            .collect();
        let observed_ids =
            || -> Vec<String> { observed.iter().map(|k| k.rule_id().to_string()).collect() };
        if let (Some(origin), Some(rule)) = (case.origin, case.expected.or(case.negative_for)) {
            let e = rule_stats.get_mut(rule.rule_id()).expect("every rule");
            match origin {
                cases::Origin::Real => e.real += 1,
                cases::Origin::Authored => e.authored += 1,
            }
        }

        let extras: Vec<FindingKind> = observed
            .iter()
            .copied()
            .filter(|k| Some(*k) != case.expected)
            .collect();
        for k in &extras {
            fp += 1;
            lang_entry.2 += 1;
            if let Some(entry) = rule_stats.get_mut(k.rule_id()) {
                entry.fp += 1;
            }
        }

        match case.expected {
            Some(expected) => {
                defective_cases += 1;
                let cell = cells
                    .entry((expected.rule_id(), case.language))
                    .or_default();
                cell.positives += 1;
                let entry = rule_stats.get_mut(expected.rule_id()).expect("every rule");
                entry.expected += 1;
                if observed.contains(&expected) {
                    tp += 1;
                    lang_entry.1 += 1;
                    entry.tp += 1;
                    cell.tp += 1;
                } else {
                    fn_count += 1;
                    lang_entry.4 += 1;
                    entry.fn_count += 1;
                    misclassified.push(BenchFailureDetail {
                        case_id: case.id.clone(),
                        kind: "false_negative".to_string(),
                        expected: Some(expected.rule_id().to_string()),
                        observed: observed_ids(),
                        negative_for: None,
                    });
                }
                if !extras.is_empty() {
                    wrong_rule_detections += extras.len();
                    misclassified.push(BenchFailureDetail {
                        case_id: case.id.clone(),
                        kind: "wrong_rule".to_string(),
                        expected: Some(expected.rule_id().to_string()),
                        observed: observed_ids(),
                        negative_for: None,
                    });
                }
            }
            None => {
                clean_cases += 1;
                if let Some(target) = case.negative_for {
                    let cell = cells.entry((target.rule_id(), case.language)).or_default();
                    cell.negatives += 1;
                    let entry = rule_stats.get_mut(target.rule_id()).expect("every rule");
                    entry.negatives += 1;
                    if !observed.contains(&target) {
                        entry.tn += 1;
                        cell.tn += 1;
                    }
                }
                if observed.is_empty() {
                    tn += 1;
                    lang_entry.3 += 1;
                } else {
                    misclassified.push(BenchFailureDetail {
                        case_id: case.id.clone(),
                        kind: "false_positive".to_string(),
                        expected: None,
                        observed: observed_ids(),
                        negative_for: case.negative_for.map(|k| k.rule_id().to_string()),
                    });
                }
            }
        }
    }

    let elapsed_ms = start.elapsed().as_millis() as u64;
    let precision = ratio(tp, tp + fp);
    let recall = ratio(tp, tp + fn_count);
    let f1 = match (precision, recall) {
        (Some(p), Some(r)) if p + r > 0.0 => Some(round2((2.0 * p * r) / (p + r))),
        (Some(_), Some(_)) => Some(0.0),
        _ => None,
    };
    let false_verification_rate = ratio(fn_count, defective_cases);
    let precision_ci_95 = ci(tp, tp + fp);
    let recall_ci_95 = ci(tp, tp + fn_count);

    let per_rule: Vec<RuleBenchMetrics> = FindingKind::all()
        .iter()
        .map(|k| {
            let c = rule_stats[k.rule_id()];
            RuleBenchMetrics {
                rule_id: k.rule_id().to_string(),
                label: k.label().to_string(),
                expected: c.expected,
                tp: c.tp,
                fp: c.fp,
                fn_count: c.fn_count,
                precision: ratio(c.tp, c.tp + c.fp),
                recall: ratio(c.tp, c.tp + c.fn_count),
                precision_ci_95: ci(c.tp, c.tp + c.fp),
                recall_ci_95: ci(c.tp, c.tp + c.fn_count),
                negatives: c.negatives,
                tn: c.tn,
                specificity: ratio(c.tn, c.negatives),
                specificity_ci_95: ci(c.tn, c.negatives),
                real_cases: c.real,
                authored_cases: c.authored,
            }
        })
        .collect();

    let thin: Vec<String> = per_rule
        .iter()
        .filter(|r| r.expected > 0 && r.expected < MIN_RULE_CASES)
        .map(|r| format!("{} (n={})", r.rule_id, r.expected))
        .collect();
    let headline_suppressed = if cases.is_empty() {
        Some("the corpus is empty".to_string())
    } else if !thin.is_empty() {
        Some(format!(
            "{} rule(s) have fewer than {MIN_RULE_CASES} cases: {}; read the per-rule rows",
            thin.len(),
            thin.join(", ")
        ))
    } else {
        None
    };

    let mut per_rule_language = Vec::new();
    let mut coverage_gaps = Vec::new();
    if gate {
        for k in FindingKind::all() {
            let c = rule_stats[k.rule_id()];
            if c.expected < MIN_RULE_POSITIVES {
                coverage_gaps.push(format!(
                    "{}: {} positive case(s), needs {MIN_RULE_POSITIVES}",
                    k.rule_id(),
                    c.expected
                ));
            }
            if c.negatives < MIN_RULE_NEGATIVES {
                coverage_gaps.push(format!(
                    "{}: {} negative case(s), needs {MIN_RULE_NEGATIVES}",
                    k.rule_id(),
                    c.negatives
                ));
            }
            let languages = crate::rules::lookup(k.rule_id())
                .map(|r| r.languages)
                .unwrap_or(&[]);
            for lang in languages {
                let cell = cells
                    .get(&(k.rule_id(), *lang))
                    .copied()
                    .unwrap_or_default();
                if cell.positives + cell.negatives < MIN_CELL_CASES {
                    coverage_gaps.push(format!(
                        "{} × {lang}: {} case(s), needs {MIN_CELL_CASES}",
                        k.rule_id(),
                        cell.positives + cell.negatives
                    ));
                }
            }
        }
        for ((rule, lang), c) in &cells {
            per_rule_language.push(CellMetrics {
                rule_id: rule.to_string(),
                language: lang.to_string(),
                positives: c.positives,
                negatives: c.negatives,
                tp: c.tp,
                tn: c.tn,
                recall: ratio(c.tp, c.positives),
                recall_ci_95: ci(c.tp, c.positives),
                specificity: ratio(c.tn, c.negatives),
                specificity_ci_95: ci(c.tn, c.negatives),
            });
        }
    }

    let per_language = lang_stats
        .into_iter()
        .map(|(lang, (total, l_tp, l_fp, l_tn, l_fn))| LangBenchMetrics {
            language: lang.to_string(),
            total_cases: total,
            tp: l_tp,
            fp: l_fp,
            tn: l_tn,
            fn_count: l_fn,
            precision: ratio(l_tp, l_tp + l_fp),
            recall: ratio(l_tp, l_tp + l_fn),
        })
        .collect();

    BenchReport {
        suite: suite_label.to_string(),
        total_cases: cases.len(),
        defective_cases,
        clean_cases,
        tp,
        fp,
        tn,
        fn_count,
        wrong_rule_detections,
        precision,
        recall,
        f1,
        false_verification_rate,
        precision_ci_95,
        recall_ci_95,
        headline_suppressed,
        elapsed_ms,
        per_rule,
        per_language,
        misclassified,
        unsupported_defect_classes: vec![
            "Concurrency race conditions / non-deterministic data races".to_string(),
            "Semantic business-logic or authorization bugs without static placeholder/mock/dataflow markers"
                .to_string(),
            "Semantically equivalent mutants".to_string(),
            "Multi-hop interprocedural call chains beyond direct imports and TS/JS test-helper summaries (use --coverage + behavioral contracts)".to_string(),
        ],
        per_rule_language,
        coverage_gaps,
        heldout: None,
    }
}

/// Runs the accuracy suite: the regression and dev suites plus the on-disk
/// corpus in `cases_dir`, with the minimum case counts checked.
pub fn run_accuracy_suite(cases_dir: &Path) -> Result<BenchReport> {
    let start = Instant::now();
    let disk = cases::load(cases_dir)?;
    let mut embedded = build_corpus();
    embedded.extend(build_dev_corpus());
    let mut scored = score_embedded(&embedded);
    scored.extend(score_disk(&disk)?);
    Ok(score(BenchSuite::Accuracy.label(), &scored, start, true))
}

/// Runs the external held-out corpus in `dir` (see `docs/HELDOUT_LABELLING.md`):
/// cases contributed and labelled twice by people who are not CodeProof
/// authors. Its verdict is INCONCLUSIVE when there are no cases, the corpus is
/// one-sided, or the labellers' Cohen's kappa is undefined or below
/// [`MIN_HELDOUT_KAPPA`].
pub fn run_heldout_suite(dir: &Path) -> Result<BenchReport> {
    let start = Instant::now();
    let disk = cases::load_heldout(dir)?;
    let scored = score_disk(&disk)?;
    let mut report = score(BenchSuite::Heldout.label(), &scored, start, false);
    report.heldout = Some(summarize_heldout(&disk, &report));
    Ok(report)
}

fn summarize_heldout(disk: &[cases::DiskCase], report: &BenchReport) -> HeldoutSummary {
    use std::collections::BTreeSet;
    let mut labellers = BTreeSet::new();
    let mut contributors = BTreeSet::new();
    let mut pairs = Vec::new();
    for c in disk {
        if let Some(who) = &c.contributor {
            contributors.insert(who.to_ascii_lowercase());
        }
        let mut ls: Vec<(String, bool)> = c
            .labels
            .iter()
            .map(|(by, pos)| (by.to_ascii_lowercase(), *pos))
            .collect();
        ls.sort();
        for (by, _) in &ls {
            labellers.insert(by.clone());
        }
        if let [a, b] = ls.as_slice() {
            pairs.push((a.1, b.1));
        }
    }
    let disputed = pairs.iter().filter(|(a, b)| a != b).count();
    let raw_agreement =
        (!pairs.is_empty()).then(|| round2((pairs.len() - disputed) as f64 / pairs.len() as f64));
    let kappa = cohens_kappa(&pairs);
    let reason = if pairs.is_empty() {
        Some("the held-out corpus has no cases yet".to_string())
    } else if let Some(why) = report.unusable() {
        Some(why)
    } else {
        match kappa {
            None => Some("Cohen's kappa is undefined (every label is the same)".to_string()),
            Some(k) if k < MIN_HELDOUT_KAPPA => Some(format!(
                "the labellers' Cohen's kappa is {:.2}, below {MIN_HELDOUT_KAPPA}",
                k
            )),
            Some(_) => None,
        }
    };
    HeldoutSummary {
        cases: pairs.len(),
        labellers: labellers.into_iter().collect(),
        contributors: contributors.into_iter().collect(),
        raw_agreement,
        cohens_kappa: kappa.map(round2),
        disputed,
        verdict: if reason.is_some() {
            "INCONCLUSIVE"
        } else {
            "MEASURED"
        }
        .to_string(),
        reason,
    }
}

impl BenchReport {
    /// Why this run cannot be read as a measurement at all: an empty corpus,
    /// or a held-out corpus with no defective or no clean cases (precision
    /// or recall cannot be measured from one side alone).
    pub fn unusable(&self) -> Option<String> {
        if self.total_cases == 0 {
            return Some("the corpus has no cases".into());
        }
        if self.suite == "heldout" && (self.defective_cases == 0 || self.clean_cases == 0) {
            return Some(format!(
                "the held-out corpus is one-sided ({} defective, {} clean): it needs both",
                self.defective_cases, self.clean_cases
            ));
        }
        None
    }
}

/// `num / den`, or `None` when `den` is zero: an undefined ratio is not 100%.
fn ratio(num: usize, den: usize) -> Option<f64> {
    (den > 0).then(|| round2(num as f64 / den as f64))
}

fn round2(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

/// Printed with every bench result so the numbers are not read as field accuracy.
/// Scope note for an external corpus the user supplied (`--suite heldout`).
pub const HELDOUT_SCOPE_NOTE: &str = "  Scope: an external corpus (fixtures/heldout, or the one supplied with --corpus). Its\n  labels and provenance are its contributors'; the numbers hold for that corpus only.\n\n";

fn scope_note(suite: &str) -> &'static str {
    if suite == "heldout" {
        HELDOUT_SCOPE_NOTE
    } else {
        BENCH_SCOPE_NOTE
    }
}

pub const BENCH_SCOPE_NOTE: &str = "  Scope: conformance on fixtures written by the CodeProof authors. These numbers show the\n  rules behave as specified on known cases; they are not real-world precision or recall.\n\n";

/// A percentage, or `n/a` when it is undefined (no cases to measure).
fn ratio_pct(value: Option<f64>) -> String {
    match value {
        Some(v) => format!("{:.1}%", v * 100.0),
        None => "n/a".to_string(),
    }
}

fn ci_range(ci: &Option<ConfidenceInterval>, n: usize) -> String {
    match ci {
        Some(ci) if n > 0 => format!("[{:.0}%, {:.0}%] n={n}", ci.lower * 100.0, ci.upper * 100.0),
        _ => "n/a".to_string(),
    }
}

fn pct_ci(value: Option<f64>, ci: &Option<ConfidenceInterval>) -> String {
    match (value, ci) {
        (Some(v), Some(ci)) => format!(
            "{:.2}% (95% CI [{:.2}%, {:.2}%])",
            v * 100.0,
            ci.lower * 100.0,
            ci.upper * 100.0
        ),
        _ => "n/a".to_string(),
    }
}

pub fn render_bench_terminal(report: &BenchReport) -> String {
    let mut out = format!(
        "CodeProof Bench [{}] ({} cases: {} defective, {} clean) — {} ms\n\n",
        report.suite,
        report.total_cases,
        report.defective_cases,
        report.clean_cases,
        report.elapsed_ms
    );
    out.push_str(scope_note(&report.suite));
    if let Some(h) = &report.heldout {
        out.push_str(&format!(
            "  Held-out verdict: {}{}\n  Labellers: {}  Contributors: {}  Raw agreement: {}  Cohen's kappa: {}  Disputed: {}\n\n",
            h.verdict,
            h.reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default(),
            h.labellers.len(),
            h.contributors.len(),
            ratio_pct(h.raw_agreement),
            h.cohens_kappa.map_or_else(|| "undefined".to_string(), |k| format!("{k:.2}")),
            h.disputed,
        ));
    }
    out.push_str(&format!(
        "  TP: {}  FP: {} (wrong-rule: {})  TN: {}  FN: {}\n",
        report.tp, report.fp, report.wrong_rule_detections, report.tn, report.fn_count,
    ));
    match &report.headline_suppressed {
        Some(why) => out.push_str(&format!(
            "  Precision/Recall/F1: not summarised: {why}\n  False-verification rate: {}\n\n",
            ratio_pct(report.false_verification_rate)
        )),
        None => out.push_str(&format!(
            "  Precision: {}\n  Recall   : {}\n  F1       : {}  |  False-verification rate: {}\n\n",
            pct_ci(report.precision, &report.precision_ci_95),
            pct_ci(report.recall, &report.recall_ci_95),
            ratio_pct(report.f1),
            ratio_pct(report.false_verification_rate)
        )),
    }
    out.push_str(
        "  Rule   Label                                   Exp   TP   FP   FN    Prec     Rec  Rec 95% CI\n",
    );
    for r in &report.per_rule {
        out.push_str(&format!(
            "  {:<6} {:<38} {:>4} {:>4} {:>4} {:>4} {:>7} {:>7}  {}\n",
            r.rule_id,
            r.label,
            r.expected,
            r.tp,
            r.fp,
            r.fn_count,
            ratio_pct(r.precision),
            ratio_pct(r.recall),
            ci_range(&r.recall_ci_95, r.expected)
        ));
    }
    if !report.per_language.is_empty() {
        out.push_str("\n  Language         n   TP   FP   TN   FN    Prec     Rec\n");
        for l in &report.per_language {
            out.push_str(&format!(
                "  {:<12} {:>5} {:>4} {:>4} {:>4} {:>4} {:>7} {:>7}\n",
                l.language,
                l.total_cases,
                l.tp,
                l.fp,
                l.tn,
                l.fn_count,
                ratio_pct(l.precision),
                ratio_pct(l.recall)
            ));
        }
    }
    out.push_str("\nUnsupported defect classes (static bench):\n");
    for u in &report.unsupported_defect_classes {
        out.push_str(&format!("  - {u}\n"));
    }
    out
}

pub fn render_bench_markdown(report: &BenchReport) -> String {
    let headline = match &report.headline_suppressed {
        Some(why) => format!("- **Precision/Recall/F1:** not summarised: {why}\n"),
        None => format!(
            "- **Precision:** `{}` (Wilson)\n- **Recall:** `{}` (Wilson)\n- **F1:** `{}`\n",
            pct_ci(report.precision, &report.precision_ci_95),
            pct_ci(report.recall, &report.recall_ci_95),
            ratio_pct(report.f1)
        ),
    };
    let mut out = format!(
        "## CodeProof Bench Results — `{}` ({} cases)\n\n{headline}- **False-Verification Rate:** `{}`\n- **TP/FP/TN/FN:** `{}/{}/{}/{}` (wrong-rule detections: {})\n- **Runtime:** `{} ms`\n\n",
        report.suite,
        report.total_cases,
        ratio_pct(report.false_verification_rate),
        report.tp,
        report.fp,
        report.tn,
        report.fn_count,
        report.wrong_rule_detections,
        report.elapsed_ms
    );
    out.push_str(&format!("> {}\n", scope_note(&report.suite).trim()));
    out.push_str("| Rule | Name | Expected | TP | FP | FN | Precision | Recall | Recall 95% CI |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for r in &report.per_rule {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.rule_id,
            r.label,
            r.expected,
            r.tp,
            r.fp,
            r.fn_count,
            ratio_pct(r.precision),
            ratio_pct(r.recall),
            ci_range(&r.recall_ci_95, r.expected)
        ));
    }
    if !report.per_language.is_empty() {
        out.push_str("\n| Language | n | TP | FP | TN | FN | Precision | Recall |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for l in &report.per_language {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
                l.language,
                l.total_cases,
                l.tp,
                l.fp,
                l.tn,
                l.fn_count,
                ratio_pct(l.precision),
                ratio_pct(l.recall)
            ));
        }
    }
    out
}

fn case(
    id: &'static str,
    language: Language,
    file_path: &'static str,
    expected_defect: Option<FindingKind>,
    source: impl Into<String>,
) -> BenchCase {
    BenchCase {
        id: id.to_string(),
        language,
        file_path: file_path.to_string(),
        expected_defect,
        source: source.into(),
    }
}

fn build_corpus() -> Vec<BenchCase> {
    let synth_sk = format!(
        "pub const KEY: &str = \"{}{}\";\n",
        concat!("sk", "-"),
        "benchtoken0123456789abcdef"
    );
    let synth_gh = format!(
        "const GH_TOKEN = \"{}{}\";\n",
        concat!("ghp", "_"),
        "benchtoken0123456789abcdef"
    );

    vec![
        // === 30 DEFECTIVE CASES ===
        // Placeholders (8)
        case(
            "D01",
            Language::Rust,
            "src/d01.rs",
            Some(FindingKind::PlaceholderImpl),
            "pub fn charge() { todo!(\"pay\") }",
        ),
        case(
            "D02",
            Language::Rust,
            "src/d02.rs",
            Some(FindingKind::PlaceholderImpl),
            "pub fn settle() { unimplemented!() }",
        ),
        case(
            "D03",
            Language::Rust,
            "src/d03.rs",
            Some(FindingKind::PlaceholderImpl),
            "pub fn empty_fn() {}",
        ),
        case(
            "D04",
            Language::TypeScript,
            "src/d04.ts",
            Some(FindingKind::PlaceholderImpl),
            "export function refund(): void { throw new Error(\"Not implemented\"); }",
        ),
        case(
            "D05",
            Language::TypeScript,
            "src/d05.ts",
            Some(FindingKind::PlaceholderImpl),
            "export function emptyTs(): void {}",
        ),
        case(
            "D06",
            Language::Python,
            "src/d06.py",
            Some(FindingKind::PlaceholderImpl),
            "def ship():\n    raise NotImplementedError(\"todo\")\n",
        ),
        case(
            "D07",
            Language::Go,
            "src/d07.go",
            Some(FindingKind::PlaceholderImpl),
            "package p\nfunc Pending() { panic(\"not implemented\") }\n",
        ),
        case(
            "D08",
            Language::Java,
            "src/D08.java",
            Some(FindingKind::PlaceholderImpl),
            "class D08 { void run() { throw new UnsupportedOperationException(\"todo\"); } }",
        ),
        // Skipped tests (6)
        case(
            "D09",
            Language::Rust,
            "src/d09.rs",
            Some(FindingKind::SkippedTest),
            "#[cfg(test)]\nmod t { #[test] #[ignore] fn skip_me() { assert_eq!(1, 2); } }",
        ),
        case(
            "D10",
            Language::TypeScript,
            "src/d10.test.ts",
            Some(FindingKind::SkippedTest),
            "test.skip(\"auth\", () => { expect(1).toBe(2); });",
        ),
        case(
            "D11",
            Language::JavaScript,
            "src/d11.spec.js",
            Some(FindingKind::SkippedTest),
            "it.skip(\"calc\", () => { expect(1).toBe(2); });",
        ),
        case(
            "D12",
            Language::Python,
            "tests/test_d12.py",
            Some(FindingKind::SkippedTest),
            "import pytest\n@pytest.mark.skip(reason=\"wip\")\ndef test_a():\n    assert 1 == 2\n",
        ),
        case(
            "D13",
            Language::Go,
            "src/d13_test.go",
            Some(FindingKind::SkippedTest),
            "package p\nimport \"testing\"\nfunc TestSkip(t *testing.T) { t.Skip(\"later\") }\n",
        ),
        case(
            "D14",
            Language::Java,
            "src/D14Test.java",
            Some(FindingKind::SkippedTest),
            "class D14Test { @Test @Disabled void skip() { assertEquals(1, 2); } }",
        ),
        // Tautological & assertionless tests (8)
        case(
            "D15",
            Language::Rust,
            "src/d15.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[cfg(test)]\nmod t { #[test] fn bad() { assert!(true); } }",
        ),
        case(
            "D16",
            Language::Rust,
            "src/d16.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[cfg(test)]\nmod t { #[test] fn bad() { assert_eq!(x, x); } }",
        ),
        case(
            "D17",
            Language::TypeScript,
            "src/d17.test.ts",
            Some(FindingKind::TautologicalAssertion),
            "test(\"bad\", () => { expect(true).toBe(true); });",
        ),
        case(
            "D18",
            Language::Python,
            "tests/test_d18.py",
            Some(FindingKind::TautologicalAssertion),
            "def test_bad():\n    assert True\n",
        ),
        case(
            "D19",
            Language::Java,
            "src/D19Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class D19Test { @Test void bad() { assertTrue(true); } }",
        ),
        case(
            "D20",
            Language::Rust,
            "src/d20.rs",
            Some(FindingKind::AssertionlessTest),
            "#[cfg(test)]\nmod t { #[test] fn empty() { let x = 1 + 1; let _ = x; } }",
        ),
        case(
            "D21",
            Language::TypeScript,
            "src/d21.test.ts",
            Some(FindingKind::AssertionlessTest),
            "test(\"no assert\", () => { const a = 1 + 2; });",
        ),
        case(
            "D22",
            Language::Go,
            "src/d22_test.go",
            Some(FindingKind::AssertionlessTest),
            "package p\nimport \"testing\"\nfunc TestNoAssert(t *testing.T) { _ = 1 + 1 }\n",
        ),
        // Swallowed errors (4)
        case(
            "D23",
            Language::Rust,
            "src/d23.rs",
            Some(FindingKind::SwallowedError),
            "pub fn f(r: Result<(), ()>) { match r { Ok(()) => {}, Err(_) => {} } }",
        ),
        case(
            "D24",
            Language::TypeScript,
            "src/d24.ts",
            Some(FindingKind::SwallowedError),
            "export function f() { try { work(); } catch (e) {} }",
        ),
        case(
            "D25",
            Language::Python,
            "src/d25.py",
            Some(FindingKind::SwallowedError),
            "def f():\n    try:\n        work()\n    except Exception:\n        pass\n",
        ),
        case(
            "D26",
            Language::Go,
            "src/d26.go",
            Some(FindingKind::SwallowedError),
            "package p\nfunc f(fn func() error) { if err := fn(); err != nil {} }\n",
        ),
        // Mocked prod, excessive mocking, hardcoded secrets (4)
        case(
            "D27",
            Language::Rust,
            "src/d27.rs",
            Some(FindingKind::MockedProduction),
            "pub fn mock_gateway() -> bool { true }",
        ),
        case(
            "D28",
            Language::TypeScript,
            "src/d28.test.ts",
            Some(FindingKind::ExcessiveMocking),
            "test(\"m\", () => { jest.mock(\"./a\"); jest.fn().mockReturnValue(1); expect(run()).toBe(1); });",
        ),
        case(
            "D29",
            Language::Rust,
            "src/d29.rs",
            Some(FindingKind::HardcodedSecret),
            synth_sk,
        ),
        case(
            "D30",
            Language::TypeScript,
            "src/d30.ts",
            Some(FindingKind::HardcodedSecret),
            synth_gh,
        ),
        // === 30 CLEAN CONTROL CASES ===
        case(
            "C01",
            Language::Rust,
            "src/c01.rs",
            None,
            "pub fn add(a: i32, b: i32) -> i32 { a + b }",
        ),
        case(
            "C02",
            Language::Rust,
            "src/c02.rs",
            None,
            "pub fn div(a: i32, b: i32) -> Result<i32, &'static str> { if b == 0 { Err(\"zero\") } else { Ok(a / b) } }",
        ),
        case(
            "C03",
            Language::Rust,
            "src/c03.rs",
            None,
            "pub trait Hook { fn on_tick(&self) {} }\npub struct S; impl Drop for S { fn drop(&mut self) {} }",
        ),
        case(
            "C04",
            Language::Rust,
            "src/c04.rs",
            None,
            "pub fn noop() { /* intentionally empty */ }",
        ),
        case(
            "C05",
            Language::Rust,
            "src/c05.rs",
            None,
            "pub fn check(r: Result<i32, i32>) -> i32 { match r { Ok(v) => v, Err(e) => { eprintln!(\"{e}\"); 0 } } }",
        ),
        case(
            "C06",
            Language::Rust,
            "src/c06.rs",
            None,
            "#[cfg(test)]\nmod t { #[test] fn ok() { assert_eq!(2 + 3, 5); assert!(5 > 4); } }",
        ),
        case(
            "C07",
            Language::Rust,
            "src/c07.rs",
            None,
            "#[cfg(test)]\nmod t { #[test] #[should_panic] fn panics() { panic!(\"boom\"); } }",
        ),
        case(
            "C08",
            Language::Rust,
            "src/c08.rs",
            None,
            "pub fn suppressed() {\n    // codeproof:ignore[placeholder_impl]\n    todo!(\"intentional\")\n}",
        ),
        case(
            "C09",
            Language::Rust,
            "src/c09.rs",
            None,
            "pub fn short_prefix() -> &'static str { \"sk-short\" }",
        ),
        case(
            "C10",
            Language::Rust,
            "src/c10.rs",
            None,
            "pub fn read_key() -> Option<String> { std::env::var(\"API_KEY\").ok() }",
        ),
        case(
            "C11",
            Language::TypeScript,
            "src/c11.ts",
            None,
            "export function tax(cents: number): number { return Math.round(cents * 0.2); }",
        ),
        case(
            "C12",
            Language::TypeScript,
            "src/c12.ts",
            None,
            "export function parse(s: string): number { try { return JSON.parse(s); } catch (e) { throw e; } }",
        ),
        case(
            "C13",
            Language::TypeScript,
            "src/c13.ts",
            None,
            "export function noop(): void { /* intentionally empty */ }",
        ),
        case(
            "C14",
            Language::TypeScript,
            "src/c14.test.ts",
            None,
            "test(\"adds\", () => { expect(add(2, 3)).toBe(5); });",
        ),
        case(
            "C15",
            Language::TypeScript,
            "src/c15.test.ts",
            None,
            "test(\"single mock\", () => { const fn1 = jest.fn().mockReturnValue(5); expect(run(fn1)).toBe(5); expect(fn1).toHaveBeenCalled(); });",
        ),
        case(
            "C16",
            Language::JavaScript,
            "src/c16.js",
            None,
            "function clamp(x, lo, hi) { return Math.min(hi, Math.max(lo, x)); }",
        ),
        case(
            "C17",
            Language::Python,
            "src/c17.py",
            None,
            "def total(prices):\n    return sum(p for p in prices if p > 0)\n",
        ),
        case(
            "C18",
            Language::Python,
            "src/c18.py",
            None,
            "def safe_int(s):\n    try:\n        return int(s)\n    except ValueError:\n        return 0\n",
        ),
        case(
            "C19",
            Language::Python,
            "tests/test_c19.py",
            None,
            "def test_total():\n    assert total([1, 2, 3]) == 6\n",
        ),
        case(
            "C20",
            Language::Python,
            "tests/test_c20.py",
            None,
            "def test_raises():\n    with pytest.raises(ValueError):\n        int('x')\n",
        ),
        case(
            "C21",
            Language::Go,
            "src/c21.go",
            None,
            "package p\nfunc Clamp(x, lo, hi int) int { if x < lo { return lo }; if x > hi { return hi }; return x }\n",
        ),
        case(
            "C22",
            Language::Go,
            "src/c22.go",
            None,
            "package p\nfunc Handle(fn func() error) error { if err := fn(); err != nil { return err }; return nil }\n",
        ),
        case(
            "C23",
            Language::Go,
            "src/c23_test.go",
            None,
            "package p\nimport \"testing\"\nfunc TestClamp(t *testing.T) { if Clamp(5, 0, 3) != 3 { t.Fatal(\"bad\") } }\n",
        ),
        case(
            "C24",
            Language::Java,
            "src/C24.java",
            None,
            "interface Repo { void save(String id); }",
        ),
        case(
            "C25",
            Language::Java,
            "src/C25.java",
            None,
            "class C25 { int add(int a, int b) { return a + b; } }",
        ),
        case(
            "C26",
            Language::Java,
            "src/C26.java",
            None,
            "class C26 { void run(Runnable r) { try { r.run(); } catch (RuntimeException e) { throw e; } } }",
        ),
        case(
            "C27",
            Language::Java,
            "src/C27Test.java",
            None,
            "class C27Test { @Test void adds() { assertEquals(5, C25.add(2, 3)); } }",
        ),
        case(
            "C28",
            Language::Rust,
            "src/c28.rs",
            None,
            "pub fn explain() -> &'static str { \"Note: TODO comments in docs are ignored\" }",
        ),
        case(
            "C29",
            Language::TypeScript,
            "src/c29.ts",
            None,
            "// comment mentioning todo!(x) does not trigger\nexport const READY = true;",
        ),
        case(
            "C30",
            Language::Python,
            "src/c30.py",
            None,
            concat!(
                "# ",
                "sk",
                "-",
                "commentonly0123456789\ndef ok():\n    return True\n"
            ),
        ),
        // === v0.26 TEST-DECLARATION CASES: 25 defective, 23 clean ===
        case(
            "T01",
            Language::TypeScript,
            "src/t01.test.ts",
            Some(FindingKind::AssertionlessTest),
            "test.each([[1, 2]])(\"adds %i\", (a, b) => { add(a, b); });",
        ),
        case(
            "T02",
            Language::JavaScript,
            "src/t02.test.js",
            Some(FindingKind::AssertionlessTest),
            "it.each`\n  a | b\n  ${1} | ${2}\n`(\"adds\", ({ a, b }) => { add(a, b); });",
        ),
        case(
            "T03",
            Language::TypeScript,
            "src/t03.test.ts",
            Some(FindingKind::AssertionlessTest),
            "test.concurrent(\"loads\", async () => { await load(\"a\"); });",
        ),
        case(
            "T04",
            Language::TypeScript,
            "src/t04.test.ts",
            Some(FindingKind::AssertionlessTest),
            "test(\"with options\", { timeout: 500 }, () => { run(); });",
        ),
        case(
            "T05",
            Language::JavaScript,
            "src/t05.test.js",
            Some(FindingKind::AssertionlessTest),
            "it.failing(\"known bug\", () => { doIt(); });",
        ),
        case(
            "T06",
            Language::TypeScript,
            "src/t06.test.mts",
            Some(FindingKind::AssertionlessTest),
            "test(\"esm module\", () => { const out = parse(\"x\"); });",
        ),
        case(
            "T07",
            Language::JavaScript,
            "src/t07.test.js",
            Some(FindingKind::FocusedTest),
            "fit(\"charges\", () => { expect(charge(1)).toBe(true); });
it(\"refunds\", () => { expect(refund(1)).toBe(true); });",
        ),
        case(
            "T08",
            Language::TypeScript,
            "src/t08.test.ts",
            Some(FindingKind::FocusedTest),
            "describe.only(\"billing\", () => {
  it(\"charges\", () => { expect(charge(1)).toBe(true); });
});
it(\"refunds\", () => { expect(refund(1)).toBe(true); });",
        ),
        case(
            "T09",
            Language::TypeScript,
            "src/t09.test.ts",
            Some(FindingKind::FocusedTest),
            "it.only.each([1, 2])(\"doubles %i\", (n) => { expect(double(n)).toBe(n * 2); });",
        ),
        case(
            "T10",
            Language::JavaScript,
            "src/t10.test.js",
            Some(FindingKind::FocusedTest),
            "fdescribe(\"auth\", () => { it(\"logs in\", () => { expect(login(\"a\")).toBe(true); }); });",
        ),
        case(
            "T11",
            Language::TypeScript,
            "src/t11.test.ts",
            Some(FindingKind::SkippedTest),
            "test.todo(\"refunds partially\");",
        ),
        case(
            "T12",
            Language::TypeScript,
            "src/t12.test.ts",
            Some(FindingKind::SkippedTest),
            "test.skip.each([1])(\"doubles %i\", (n) => { expect(double(n)).toBe(2); });",
        ),
        case(
            "T13",
            Language::TypeScript,
            "src/t13.test.ts",
            Some(FindingKind::UnawaitedAssertion),
            "test(\"loads\", () => {
  expect(load(\"a\")).resolves.toEqual({ id: \"a\" });
});",
        ),
        case(
            "T14",
            Language::JavaScript,
            "src/t14.test.js",
            Some(FindingKind::UnawaitedAssertion),
            "it(\"rejects\", async () => {
  expect(load(\"\")).rejects.toThrow(\"empty\");
});",
        ),
        case(
            "T15",
            Language::Java,
            "src/test/java/T15Test.java",
            Some(FindingKind::AssertionlessTest),
            "class T15Test {
  @ParameterizedTest
  @ValueSource(ints = {1, 2})
  void parses(int n) { int out = parser.parse(n); }
}
",
        ),
        case(
            "T16",
            Language::Java,
            "src/test/java/T16Test.java",
            Some(FindingKind::AssertionlessTest),
            "class T16Test {
  @RepeatedTest(3)
  void retries() { var out = client.call(); }
}
",
        ),
        case(
            "T17",
            Language::Java,
            "src/test/java/T17Test.java",
            Some(FindingKind::AssertionlessTest),
            "class T17Test {
  @org.junit.jupiter.api.Test
  void runs() { var out = service.run(); }
}
",
        ),
        case(
            "T18",
            Language::Java,
            "src/test/java/T18Test.java",
            Some(FindingKind::SkippedTest),
            "class T18Test {
  @Test(enabled = false)
  public void off() { assertEquals(1, f()); }
}
",
        ),
        case(
            "T19",
            Language::Rust,
            "tests/t19.rs",
            Some(FindingKind::AssertionlessTest),
            "#[rstest]
#[case(1)]
fn doubles(#[case] n: u32) {
    let _out = double(n);
}
",
        ),
        case(
            "T20",
            Language::Rust,
            "tests/t20.rs",
            Some(FindingKind::AssertionlessTest),
            "#[test_case(1 ; \"one\")]
fn halves(n: u32) {
    let _out = half(n);
}
",
        ),
        case(
            "T21",
            Language::Rust,
            "tests/t21.rs",
            Some(FindingKind::AssertionlessTest),
            "proptest! {
    #[test]
    fn roundtrip(x in 0..10u32) {
        encode(x);
    }
}
",
        ),
        case(
            "T22",
            Language::Rust,
            "tests/t22.rs",
            Some(FindingKind::SkippedTest),
            "#[test]
#[cfg_attr(windows, ignore)]
fn slow() {
    assert_eq!(f(), 1);
}
",
        ),
        case(
            "T23",
            Language::Rust,
            "tests/t23.rs",
            Some(FindingKind::AssertionlessTest),
            "#[wasm_bindgen_test]
fn renders() {
    let _html = render();
}
",
        ),
        case(
            "T24",
            Language::Go,
            "src/t24_test.go",
            Some(FindingKind::AssertionlessTest),
            "package p
import (
  \"testing\"
  \"github.com/stretchr/testify/assert\"
)
func TestAdd(t *testing.T) {
  a := assert.New(t)
  _ = a
  sum := 1 + 2
  _ = sum
}
",
        ),
        case(
            "T25",
            Language::Go,
            "src/t25_test.go",
            Some(FindingKind::TautologicalAssertion),
            "package p
import (
  \"testing\"
  \"github.com/stretchr/testify/assert\"
)
func TestTrue(t *testing.T) {
  a := assert.New(t)
  a.True(true)
  a.Equal(3, Add(1, 2))
}
",
        ),
        case(
            "U01",
            Language::JavaScript,
            "src/u01.test.js",
            None,
            "const assert = require(\"assert\");
it(\"valid\", () => { assert(true === isValid(\"x\")); });",
        ),
        case(
            "U02",
            Language::TypeScript,
            "src/u02.test.ts",
            None,
            "test(\"with options\", { retry: 2 }, () => { expect(add(1, 2)).toBe(3); });",
        ),
        case(
            "U03",
            Language::TypeScript,
            "src/u03.test.ts",
            None,
            "test.each([[1, 2, 3]])(\"adds %i\", (a, b, c) => { expect(add(a, b)).toBe(c); });",
        ),
        case(
            "U04",
            Language::TypeScript,
            "src/u04.test.ts",
            None,
            "test.concurrent(\"loads\", async () => { expect(await load(\"a\")).toEqual(1); });",
        ),
        case(
            "U05",
            Language::TypeScript,
            "src/u05.test.ts",
            None,
            "it(\"loads\", async () => {
  await expect(load(\"a\")).resolves.toEqual({ id: \"a\" });
});",
        ),
        case(
            "U06",
            Language::TypeScript,
            "src/u06.test.ts",
            None,
            "it(\"loads\", () => expect(load(\"a\")).resolves.toEqual({ id: \"a\" }));",
        ),
        case(
            "U07",
            Language::JavaScript,
            "src/u07.test.js",
            None,
            "it(\"rejects\", () => {
  return expect(load(\"\")).rejects.toThrow(\"empty\");
});",
        ),
        case(
            "U08",
            Language::JavaScript,
            "src/u08.test.js",
            None,
            "test(\"with timeout\", () => { expect(f()).toBe(1); }, 5000);",
        ),
        case(
            "U09",
            Language::TypeScript,
            "src/u09.test.mts",
            None,
            "test(\"esm module\", () => { expect(parse(\"x\")).toEqual({ v: \"x\" }); });",
        ),
        case(
            "U10",
            Language::Go,
            "src/u10_test.go",
            None,
            "package p
import \"testing\"
func TestAdd(tt *testing.T) {
  if Add(1, 2) != 3 {
    tt.Errorf(\"bad sum\")
  }
}
",
        ),
        case(
            "U11",
            Language::Go,
            "src/u11_test.go",
            None,
            "package p
import \"testing\"
func TestSub(t *testing.T) {
  t.Run(\"small\", func(st *testing.T) {
    if Add(1, 2) != 3 {
      st.Fatal(\"bad sum\")
    }
  })
}
",
        ),
        case(
            "U12",
            Language::Go,
            "src/u12_test.go",
            None,
            "package p
import (
  \"testing\"
  \"github.com/stretchr/testify/assert\"
)
func TestAdd(t *testing.T) {
  a := assert.New(t)
  a.Equal(3, Add(1, 2))
}
",
        ),
        case(
            "U13",
            Language::Go,
            "src/u13_test.go",
            None,
            "package p
import (
  \"testing\"
  \"github.com/stretchr/testify/require\"
)
func TestDo(t *testing.T) {
  r := require.New(t)
  r.Equal(4, Double(2))
}
",
        ),
        case(
            "U14",
            Language::Java,
            "src/test/java/U14Test.java",
            None,
            "class U14Test {
  @ParameterizedTest
  @ValueSource(ints = {1, 2})
  void parses(int n) { assertEquals(n, parser.parse(String.valueOf(n))); }
}
",
        ),
        case(
            "U15",
            Language::Java,
            "src/test/java/U15Test.java",
            None,
            "class U15Test {
  @RepeatedTest(2)
  void stable() { assertTrue(service.healthy()); }
}
",
        ),
        case(
            "U16",
            Language::Java,
            "src/test/java/U16Test.java",
            None,
            "class U16Test {
  @org.junit.jupiter.api.Test
  void runs() { assertEquals(2, service.run(1)); }
}
",
        ),
        case(
            "U17",
            Language::Rust,
            "tests/u17.rs",
            None,
            "#[rstest]
#[case(2, 4)]
fn doubles(#[case] n: u32, #[case] want: u32) {
    assert_eq!(double(n), want);
}
",
        ),
        case(
            "U18",
            Language::Rust,
            "tests/u18.rs",
            None,
            "#[test_case(2 => 1 ; \"two\")]
fn halves(n: u32) -> u32 {
    half(n)
}
",
        ),
        case(
            "U19",
            Language::Rust,
            "tests/u19.rs",
            None,
            "proptest! {
    #[test]
    fn roundtrip(x in 0..10u32) {
        prop_assert_eq!(decode(encode(x)), x);
    }
}
",
        ),
        case(
            "U20",
            Language::Rust,
            "tests/u20.rs",
            None,
            "#[quickcheck]
fn rev_rev(xs: Vec<u32>) -> bool {
    rev(&rev(&xs)) == xs
}
",
        ),
        case(
            "U21",
            Language::Rust,
            "tests/u21.rs",
            None,
            "quickcheck! {
    fn rev_rev(xs: Vec<u32>) -> bool {
        rev(&rev(&xs)) == xs
    }
}
",
        ),
        case(
            "U22",
            Language::Rust,
            "tests/u22.rs",
            None,
            "#[tokio::test]
async fn fetches() {
    assert_eq!(fetch().await, 1);
}
",
        ),
        case(
            "U23",
            Language::JavaScript,
            "src/u23.test.js",
            None,
            "function it(name, fn) { return fn; }
it(\"helper call\", () => {});
",
        ),
        // === v0.27 ASSERTION-MODEL CASES: 22 defective, 14 clean ===
        case(
            "A01",
            Language::Python,
            "tests/test_a01.py",
            Some(FindingKind::TautologicalAssertion),
            "from app import add\n\ndef test_x():\n    x = add(1, 2)\n    assert x == 3\n    assert not False\n",
        ),
        case(
            "A02",
            Language::Python,
            "tests/test_a02.py",
            Some(FindingKind::TautologicalAssertion),
            "from app import add\n\ndef test_x():\n    x = add(1, 2)\n    assert x == 3\n    assert (x == x)\n",
        ),
        case(
            "A03",
            Language::Python,
            "tests/test_a03.py",
            Some(FindingKind::TautologicalAssertion),
            "from app import add\n\ndef test_x():\n    x = add(1, 2)\n    assert x == 3\n    assert x is x\n",
        ),
        case(
            "A04",
            Language::Python,
            "tests/test_a04.py",
            Some(FindingKind::TautologicalAssertion),
            "import unittest\nfrom app import add\n\nclass T(unittest.TestCase):\n    def test_x(self):\n        x = add(1, 2)\n        self.assertEqual(x, 3)\n        self.assertEqual(x, x)\n",
        ),
        case(
            "A05",
            Language::Python,
            "tests/test_a05.py",
            Some(FindingKind::TautologicalAssertion),
            "import unittest\nfrom app import add\n\nclass T(unittest.TestCase):\n    def test_x(self):\n        x = add(1, 2)\n        self.assertEqual(x, 3)\n        self.assertTrue(not None)\n",
        ),
        case(
            "A06",
            Language::JavaScript,
            "src/a06.test.js",
            Some(FindingKind::TautologicalAssertion),
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  assert.strictEqual(x, x);\n});\n",
        ),
        case(
            "A07",
            Language::JavaScript,
            "src/a07.test.js",
            Some(FindingKind::TautologicalAssertion),
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  expect(x).to.equal(x);\n});\n",
        ),
        case(
            "A08",
            Language::TypeScript,
            "src/a08.test.ts",
            Some(FindingKind::TautologicalAssertion),
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  assert.ok(!false);\n});\n",
        ),
        case(
            "A09",
            Language::JavaScript,
            "src/a09.test.js",
            Some(FindingKind::TautologicalAssertion),
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  expect(x === x).toBeTruthy();\n});\n",
        ),
        case(
            "A10",
            Language::Rust,
            "tests/a10.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert!(x == x);\n}\n",
        ),
        case(
            "A11",
            Language::Rust,
            "tests/a11.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert!(!false);\n}\n",
        ),
        case(
            "A12",
            Language::Rust,
            "tests/a12.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert_ne!(1, 2);\n}\n",
        ),
        case(
            "A13",
            Language::Rust,
            "tests/a13.rs",
            Some(FindingKind::TautologicalAssertion),
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert_eq!(x, x, \"same {}\", x);\n}\n",
        ),
        case(
            "A14",
            Language::Java,
            "src/test/java/A14Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertEquals(\"same\", x, x);\n    }\n}\n",
        ),
        case(
            "A15",
            Language::Java,
            "src/test/java/A15Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertThat(x).isEqualTo(x);\n    }\n}\n",
        ),
        case(
            "A16",
            Language::Java,
            "src/test/java/A16Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertTrue(\"msg\", x == x);\n    }\n}\n",
        ),
        case(
            "A17",
            Language::Java,
            "src/test/java/A17Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertThat(x, is(x));\n    }\n}\n",
        ),
        case(
            "A18",
            Language::Go,
            "a18_test.go",
            Some(FindingKind::TautologicalAssertion),
            "package add\n\nimport (\n	\"testing\"\n	\"github.com/stretchr/testify/assert\"\n)\n\nfunc TestX(t *testing.T) {\n	x := Add(1, 2)\n	assert.Equal(t, 3, x)\n	assert.False(t, false)\n}\n",
        ),
        case(
            "A19",
            Language::Go,
            "a19_test.go",
            Some(FindingKind::TautologicalAssertion),
            "package add\n\nimport (\n	\"testing\"\n	\"github.com/stretchr/testify/assert\"\n)\n\nfunc TestX(t *testing.T) {\n	x := Add(1, 2)\n	assert.Equal(t, 3, x)\n	assert.True(t, x == x)\n}\n",
        ),
        case(
            "A20",
            Language::Go,
            "a20_test.go",
            Some(FindingKind::TautologicalAssertion),
            "package add\n\nimport (\n	\"testing\"\n	\"github.com/stretchr/testify/assert\"\n)\n\nfunc TestX(t *testing.T) {\n	x := Add(1, 2)\n	assert.Equal(t, 3, x)\n	assert.NotEqual(t, 1, 2)\n}\n",
        ),
        case(
            "A21",
            Language::JavaScript,
            "src/a21.test.js",
            Some(FindingKind::AssertionlessTest),
            "import ReactDOM from 'react-dom';\nfunction render(c) { expect(c).toBeDefined(); return c; }\ntest(\"mounts\", () => { ReactDOM.render(add(1, 2), null); });\n",
        ),
        case(
            "A22",
            Language::Python,
            "tests/test_a22.py",
            Some(FindingKind::AssertionlessTest),
            "import subprocess\nfrom app import add\n\ndef run(cmd):\n    assert cmd() == 0\n\ndef test_x():\n    out = add(1, 2)\n    subprocess.run([\"true\"])\n",
        ),
        case(
            "B01",
            Language::Python,
            "tests/test_b01.py",
            None,
            "from app import add\n\ndef test_x():\n    x = add(1, 2)\n    assert x == 3\n    assert add(2, 2) == add(2, 2)\n",
        ),
        case(
            "B02",
            Language::Python,
            "tests/test_b02.py",
            None,
            "from app import add\n\ndef test_x():\n    x = add(1, 2)\n    assert x == 3\n    assert not add(0, 0)\n",
        ),
        case(
            "B03",
            Language::Python,
            "tests/test_b03.py",
            None,
            "import unittest\nfrom app import add\n\nclass T(unittest.TestCase):\n    def test_x(self):\n        x = add(1, 2)\n        self.assertEqual(x, 3)\n        self.assertIsNot(x, None)\n",
        ),
        case(
            "B04",
            Language::JavaScript,
            "src/b04.test.js",
            None,
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  assert.strictEqual(add(2, 2), 4);\n});\n",
        ),
        case(
            "B05",
            Language::JavaScript,
            "src/b05.test.js",
            None,
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  expect(x).not.toBe(4);\n});\n",
        ),
        case(
            "B06",
            Language::TypeScript,
            "src/b06.test.ts",
            None,
            "test(\"x\", () => {\n  const x = add(1, 2);\n  expect(x).toBe(3);\n  assert(true === isOdd(x));\n});\n",
        ),
        case(
            "B07",
            Language::Rust,
            "tests/b07.rs",
            None,
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert_eq!(add(2, 2), add(2, 2));\n}\n",
        ),
        case(
            "B08",
            Language::Rust,
            "tests/b08.rs",
            None,
            "#[test]\nfn x() {\n    let x = add(1, 2);\n    assert_eq!(x, 3);\n    assert_ne!(x, 4);\n}\n",
        ),
        case(
            "B09",
            Language::Java,
            "src/test/java/B09Test.java",
            None,
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertEquals(\"sum\", 3, add(1, 2));\n    }\n}\n",
        ),
        case(
            "B10",
            Language::Java,
            "src/test/java/B10Test.java",
            None,
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertEquals(3.0, x, 0.5);\n    }\n}\n",
        ),
        case(
            "B11",
            Language::Java,
            "src/test/java/B11Test.java",
            None,
            "class ATest {\n    @Test\n    void x() {\n        int x = add(1, 2);\n        assertEquals(3, x);\n        assertThat(add(2, 2)).isEqualTo(4);\n    }\n}\n",
        ),
        case(
            "B12",
            Language::Go,
            "b12_test.go",
            None,
            "package add\n\nimport (\n	\"testing\"\n	\"github.com/stretchr/testify/assert\"\n)\n\nfunc TestX(t *testing.T) {\n	x := Add(1, 2)\n	assert.Equal(t, 3, x)\n	assert.True(t, x > 2)\n}\n",
        ),
        case(
            "B13",
            Language::JavaScript,
            "src/b13.test.js",
            None,
            "import * as utils from './utils';\nfunction check(c) { expect(c).toBe(3); }\ntest(\"checks\", () => { check(add(1, 2)); });\ntest(\"via module\", () => { const ok = utils.check(add(1, 2)); });\n",
        ),
        case(
            "B14",
            Language::Python,
            "tests/test_b14.py",
            None,
            "from app import add\n\ndef run(cmd):\n    assert cmd() == 0\n\ndef test_x():\n    run(lambda: add(1, -1))\n",
        ),
    ]
    .into_iter()
    .chain(polyglot_cases().into_iter().filter(|c| c.language.is_compiled_in()))
    .collect()
}

/// Kotlin, C# and Ruby (v0.30): 16 cases per language, defective and clean.
fn polyglot_cases() -> Vec<BenchCase> {
    vec![
        case(
            "K01",
            Language::Kotlin,
            "src/main/kotlin/K01.kt",
            Some(FindingKind::PlaceholderImpl),
            "fun ship(): Int = TODO()\n",
        ),
        case(
            "K02",
            Language::Kotlin,
            "src/main/kotlin/K02.kt",
            Some(FindingKind::PlaceholderImpl),
            "fun ship(): Int { throw NotImplementedError() }\n",
        ),
        case(
            "K03",
            Language::Kotlin,
            "src/main/kotlin/K03.kt",
            Some(FindingKind::SwallowedError),
            "fun load() { try { read() } catch (e: Exception) { } }\n",
        ),
        case(
            "K04",
            Language::Kotlin,
            "src/test/kotlin/K04Test.kt",
            Some(FindingKind::SkippedTest),
            "class K04Test { @Test @Disabled fun adds() { assertEquals(2, add(1, 1)) } }\n",
        ),
        case(
            "K05",
            Language::Kotlin,
            "src/test/kotlin/K05Test.kt",
            Some(FindingKind::AssertionlessTest),
            "class K05Test { @Test fun adds() { add(1, 1) } }\n",
        ),
        case(
            "K06",
            Language::Kotlin,
            "src/test/kotlin/K06Test.kt",
            Some(FindingKind::TautologicalAssertion),
            "class K06Test { @Test fun adds() { val x = add(1, 1); assertEquals(x, x) } }\n",
        ),
        case(
            "K07",
            Language::Kotlin,
            "src/test/kotlin/K07Spec.kt",
            Some(FindingKind::TautologicalAssertion),
            "class K07Spec : FunSpec({ test(\"adds\") { val x = add(1, 1); x shouldBe x } })\n",
        ),
        case(
            "K08",
            Language::Kotlin,
            "src/test/kotlin/K08Spec.kt",
            Some(FindingKind::SkippedTest),
            "class K08Spec : FunSpec({ xtest(\"adds\") { add(1, 1) shouldBe 2 } })\n",
        ),
        case(
            "K09",
            Language::Kotlin,
            "src/test/kotlin/K09Spec.kt",
            Some(FindingKind::AssertionlessTest),
            "class K09Spec : StringSpec({ \"adds\" { add(1, 1) } })\n",
        ),
        case(
            "K10",
            Language::Kotlin,
            "src/main/kotlin/K10.kt",
            None,
            "fun add(a: Int, b: Int): Int = a + b\n",
        ),
        case(
            "K11",
            Language::Kotlin,
            "src/test/kotlin/K11Test.kt",
            None,
            "class K11Test { @Test fun adds() { assertEquals(2, add(1, 1)) } }\n",
        ),
        case(
            "K12",
            Language::Kotlin,
            "src/test/kotlin/K12Spec.kt",
            None,
            "class K12Spec : FunSpec({ test(\"adds\") { add(1, 1) shouldBe 2 } })\n",
        ),
        case(
            "K13",
            Language::Kotlin,
            "src/test/kotlin/K13Test.kt",
            None,
            "class K13Test {\n    @Test fun adds() { check(add(1, 1)) }\n    private fun check(v: Int) { assertTrue(v > 0) }\n}\n",
        ),
        case(
            "K14",
            Language::Kotlin,
            "src/main/kotlin/K14.kt",
            None,
            "fun load() { try { read() } catch (ignored: IOException) { } }\n",
        ),
        case(
            "K15",
            Language::Kotlin,
            "src/main/kotlin/K15.kt",
            None,
            "class Sink : Listener { override fun onEvent(e: Event) {} }\n",
        ),
        case(
            "K16",
            Language::Kotlin,
            "src/test/kotlin/K16Test.kt",
            None,
            "class K16Test { @Test fun calls() { val m = mockk<Repo>(); service(m).run(); verify { m.save(any()) } } }\n",
        ),
        case(
            "CS01",
            Language::CSharp,
            "src/Billing/CS01.cs",
            Some(FindingKind::PlaceholderImpl),
            "public class Billing { public int Charge() { throw new NotImplementedException(); } }\n",
        ),
        case(
            "CS02",
            Language::CSharp,
            "src/Billing/CS02.cs",
            Some(FindingKind::SwallowedError),
            "public class Store { public void Load() { try { Read(); } catch (Exception) { } } }\n",
        ),
        case(
            "CS03",
            Language::CSharp,
            "src/Billing/CS03.cs",
            Some(FindingKind::PlaceholderImpl),
            "public class Store { public void Flush() { } }\n",
        ),
        case(
            "CS04",
            Language::CSharp,
            "Billing.Tests/CS04Tests.cs",
            Some(FindingKind::SkippedTest),
            "public class CS04Tests { [Fact(Skip = \"flaky\")] public void Adds() { Assert.Equal(2, Calc.Add(1, 1)); } }\n",
        ),
        case(
            "CS05",
            Language::CSharp,
            "Billing.Tests/CS05Tests.cs",
            Some(FindingKind::AssertionlessTest),
            "public class CS05Tests { [Fact] public void Adds() { Calc.Add(1, 1); } }\n",
        ),
        case(
            "CS06",
            Language::CSharp,
            "Billing.Tests/CS06Tests.cs",
            Some(FindingKind::TautologicalAssertion),
            "public class CS06Tests { [Fact] public void Adds() { var x = Calc.Add(1, 1); Assert.Equal(x, x); } }\n",
        ),
        case(
            "CS07",
            Language::CSharp,
            "Billing.Tests/CS07Tests.cs",
            Some(FindingKind::TautologicalAssertion),
            "public class CS07Tests { [Test] public void Adds() { Assert.That(true); } }\n",
        ),
        case(
            "CS08",
            Language::CSharp,
            "Billing.Tests/CS08Tests.cs",
            Some(FindingKind::SkippedTest),
            "public class CS08Tests { [Test] [Ignore(\"later\")] public void Adds() { Assert.AreEqual(2, Calc.Add(1, 1)); } }\n",
        ),
        case(
            "CS09",
            Language::CSharp,
            "Billing.Tests/CS09Tests.cs",
            Some(FindingKind::AssertionlessTest),
            "public class CS09Tests { [TestMethod] public void Adds() { var r = Calc.Add(1, 1); } }\n",
        ),
        case(
            "CS10",
            Language::CSharp,
            "src/Billing/CS10.cs",
            None,
            "public class Calc { public static int Add(int a, int b) { return a + b; } }\n",
        ),
        case(
            "CS11",
            Language::CSharp,
            "Billing.Tests/CS11Tests.cs",
            None,
            "public class CS11Tests { [Fact] public void Adds() { Assert.Equal(2, Calc.Add(1, 1)); } }\n",
        ),
        case(
            "CS12",
            Language::CSharp,
            "Billing.Tests/CS12Tests.cs",
            None,
            "public class CS12Tests { [Fact] public void Adds() { Calc.Add(1, 1).Should().Be(2); } }\n",
        ),
        case(
            "CS13",
            Language::CSharp,
            "Billing.Tests/CS13Tests.cs",
            None,
            "public class CS13Tests {\n    [Theory] [InlineData(1)] public void Positive(int v) { Check(Calc.Add(v, 1)); }\n    private static void Check(int v) { Assert.True(v > 0); }\n}\n",
        ),
        case(
            "CS14",
            Language::CSharp,
            "src/Billing/CS14.cs",
            None,
            "public class Store { public void Load() { try { Read(); } catch (IOException) { /* best effort: the cache is optional */ } } }\n",
        ),
        case(
            "CS15",
            Language::CSharp,
            "src/Billing/CS15.cs",
            None,
            "public class Sink : Listener { public override void OnEvent(Event e) { } }\n",
        ),
        case(
            "CS16",
            Language::CSharp,
            "Billing.Tests/CS16Tests.cs",
            None,
            "public class CS16Tests { [Fact] public void Saves() { var repo = new Mock<IRepo>(); new Service(repo.Object).Run(); repo.Verify(r => r.Save(It.IsAny<Order>())); } }\n",
        ),
        case(
            "RB01",
            Language::Ruby,
            "lib/rb01.rb",
            Some(FindingKind::PlaceholderImpl),
            "class Billing\n  def charge\n    raise NotImplementedError, \"TODO: charge the card\"\n  end\nend\n",
        ),
        case(
            "RB02",
            Language::Ruby,
            "lib/rb02.rb",
            Some(FindingKind::SwallowedError),
            "class Store\n  def load\n    read\n  rescue StandardError\n  end\nend\n",
        ),
        case(
            "RB03",
            Language::Ruby,
            "spec/rb03_spec.rb",
            Some(FindingKind::SkippedTest),
            "RSpec.describe Calc do\n  xit \"adds\" do\n    expect(Calc.add(1, 1)).to eq(2)\n  end\nend\n",
        ),
        case(
            "RB04",
            Language::Ruby,
            "spec/rb04_spec.rb",
            Some(FindingKind::AssertionlessTest),
            "RSpec.describe Calc do\n  it \"adds\" do\n    Calc.add(1, 1)\n  end\nend\n",
        ),
        case(
            "RB05",
            Language::Ruby,
            "spec/rb05_spec.rb",
            Some(FindingKind::TautologicalAssertion),
            "RSpec.describe Calc do\n  it \"adds\" do\n    x = Calc.add(1, 1)\n    expect(x).to eq(x)\n  end\nend\n",
        ),
        case(
            "RB06",
            Language::Ruby,
            "spec/rb06_spec.rb",
            Some(FindingKind::FocusedTest),
            "RSpec.describe Calc do\n  fit \"adds\" do\n    expect(Calc.add(1, 1)).to eq(2)\n  end\n  it \"subtracts\" do\n    expect(Calc.sub(2, 1)).to eq(1)\n  end\nend\n",
        ),
        case(
            "RB07",
            Language::Ruby,
            "spec/rb07_spec.rb",
            Some(FindingKind::SkippedTest),
            "RSpec.describe Calc do\n  it \"adds\"\nend\n",
        ),
        case(
            "RB08",
            Language::Ruby,
            "test/rb08_test.rb",
            Some(FindingKind::AssertionlessTest),
            "class CalcTest < Minitest::Test\n  def test_add\n    Calc.add(1, 1)\n  end\nend\n",
        ),
        case(
            "RB09",
            Language::Ruby,
            "test/rb09_test.rb",
            Some(FindingKind::TautologicalAssertion),
            "class CalcTest < Minitest::Test\n  def test_add\n    assert true\n  end\nend\n",
        ),
        case(
            "RB10",
            Language::Ruby,
            "test/rb10_test.rb",
            Some(FindingKind::SkippedTest),
            "class CalcTest < Minitest::Test\n  def test_add\n    skip \"later\"\n    assert_equal 2, Calc.add(1, 1)\n  end\nend\n",
        ),
        case(
            "RB11",
            Language::Ruby,
            "lib/rb11.rb",
            None,
            "class Calc\n  def self.add(a, b)\n    a + b\n  end\nend\n",
        ),
        case(
            "RB12",
            Language::Ruby,
            "spec/rb12_spec.rb",
            None,
            "RSpec.describe Calc do\n  it \"adds\" do\n    expect(Calc.add(1, 1)).to eq(2)\n  end\nend\n",
        ),
        case(
            "RB13",
            Language::Ruby,
            "test/rb13_test.rb",
            None,
            "class CalcTest < Minitest::Test\n  def test_add\n    assert_equal 2, Calc.add(1, 1)\n  end\nend\n",
        ),
        case(
            "RB14",
            Language::Ruby,
            "lib/rb14.rb",
            None,
            "class Shape\n  def area\n    raise NotImplementedError, \"#{self.class} must implement area\"\n  end\nend\n",
        ),
        case(
            "RB15",
            Language::Ruby,
            "lib/rb15.rb",
            None,
            "begin\n  require \"oj\"\nrescue LoadError\nend\n\nclass Codec\n  def load(s)\n    s\n  rescue LoadError\n  end\nend\n",
        ),
        case(
            "RB16",
            Language::Ruby,
            "spec/rb16_spec.rb",
            None,
            "RSpec.describe Calc do\n  it \"adds\" do\n    check_sum(Calc.add(1, 1))\n  end\n\n  def check_sum(v)\n    expect(v).to be > 0\n  end\nend\n",
        ),
        // 0.37: the data-flow rules (CP009, CP012, CP013), each with a
        // near miss that must stay clean.
        case(
            "K17",
            Language::Kotlin,
            "src/test/kotlin/K17Test.kt",
            Some(FindingKind::DisconnectedAssertion),
            "class InvoiceTest {\n    @Test fun totals() {\n        val expected = 42\n        assertEquals(42, expected)\n    }\n}\n",
        ),
        case(
            "K18",
            Language::Kotlin,
            "src/test/kotlin/K18Test.kt",
            None,
            "class InvoiceTest {\n    @Test fun totals() {\n        val expected = 42\n        assertEquals(expected, Invoice().total())\n    }\n}\n",
        ),
        case(
            "K19",
            Language::Kotlin,
            "src/test/kotlin/K19Test.kt",
            Some(FindingKind::IgnoredProductionReturn),
            "class InvoiceTest {\n    @Test fun totals() {\n        val invoice = Invoice()\n        invoice.total()\n    }\n}\n",
        ),
        case(
            "K20",
            Language::Kotlin,
            "src/test/kotlin/K20Test.kt",
            None,
            "class InvoiceTest {\n    @Test fun totals() {\n        val invoice = Invoice()\n        invoice.total()\n        assertEquals(42, invoice.total())\n    }\n}\n",
        ),
        case(
            "K21",
            Language::Kotlin,
            "src/test/kotlin/K21Test.kt",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "class CheckoutTest {\n    private val prices = mockk<PriceService>()\n\n    @Test fun charges() {\n        every { prices.price(\"a\") } returns 42\n        assertEquals(42, prices.price(\"a\"))\n    }\n}\n",
        ),
        case(
            "K22",
            Language::Kotlin,
            "src/test/kotlin/K22Test.kt",
            None,
            "class CheckoutTest {\n    private val prices = mockk<PriceService>()\n\n    @Test fun charges() {\n        every { prices.price(\"a\") } returns 42\n        assertEquals(42, prices.price(\"a\"))\n        assertEquals(42, Checkout(prices).total(\"a\"))\n    }\n}\n",
        ),
        case(
            "CS17",
            Language::CSharp,
            "tests/CS17Tests.cs",
            Some(FindingKind::DisconnectedAssertion),
            "public class InvoiceTests\n{\n    [Fact]\n    public void Totals()\n    {\n        var expected = 42;\n        Assert.Equal(42, expected);\n    }\n}\n",
        ),
        case(
            "CS18",
            Language::CSharp,
            "tests/CS18Tests.cs",
            None,
            "public class InvoiceTests\n{\n    [Fact]\n    public void Totals()\n    {\n        var expected = 42;\n        Assert.Equal(expected, new Invoice().Total());\n    }\n}\n",
        ),
        case(
            "CS19",
            Language::CSharp,
            "tests/CS19Tests.cs",
            Some(FindingKind::IgnoredProductionReturn),
            "public class InvoiceTests\n{\n    [Fact]\n    public void Totals()\n    {\n        var invoice = new Invoice();\n        invoice.Total();\n    }\n}\n",
        ),
        case(
            "CS20",
            Language::CSharp,
            "tests/CS20Tests.cs",
            None,
            "public class InvoiceTests\n{\n    [Fact]\n    public void Totals()\n    {\n        var invoice = new Invoice();\n        invoice.Total();\n        Assert.Equal(42, invoice.Total());\n    }\n}\n",
        ),
        case(
            "CS21",
            Language::CSharp,
            "tests/CS21Tests.cs",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "public class CheckoutTests\n{\n    [Fact]\n    public void Charges()\n    {\n        var prices = new Mock<IPriceService>();\n        prices.Setup(p => p.Price(\"a\")).Returns(42);\n        Assert.Equal(42, prices.Object.Price(\"a\"));\n    }\n}\n",
        ),
        case(
            "CS22",
            Language::CSharp,
            "tests/CS22Tests.cs",
            None,
            "public class CheckoutTests\n{\n    [Fact]\n    public void Charges()\n    {\n        var prices = new Mock<IPriceService>();\n        prices.Setup(p => p.Price(\"a\")).Returns(42);\n        Assert.Equal(42, prices.Object.Price(\"a\"));\n        Assert.Equal(42, new Checkout(prices.Object).Total(\"a\"));\n    }\n}\n",
        ),
        case(
            "RB17",
            Language::Ruby,
            "spec/rb17_spec.rb",
            Some(FindingKind::DisconnectedAssertion),
            "RSpec.describe Invoice do\n  it \"totals\" do\n    expected = 42\n    expect(expected).to eq(42)\n  end\nend\n",
        ),
        case(
            "RB18",
            Language::Ruby,
            "spec/rb18_spec.rb",
            None,
            "RSpec.describe Invoice do\n  it \"totals\" do\n    expected = 42\n    expect(Invoice.new.total).to eq(expected)\n  end\nend\n",
        ),
        case(
            "RB19",
            Language::Ruby,
            "spec/rb19_spec.rb",
            Some(FindingKind::IgnoredProductionReturn),
            "RSpec.describe Invoice do\n  it \"totals\" do\n    invoice = Invoice.new\n    invoice.calculate_total\n  end\nend\n",
        ),
        case(
            "RB20",
            Language::Ruby,
            "spec/rb20_spec.rb",
            None,
            "RSpec.describe Invoice do\n  it \"totals\" do\n    invoice = Invoice.new\n    invoice.calculate_total\n    expect(invoice.calculate_total).to eq(42)\n  end\nend\n",
        ),
        case(
            "RB21",
            Language::Ruby,
            "spec/rb21_spec.rb",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "RSpec.describe Checkout do\n  let(:prices) { instance_double(PriceService, price: 42) }\n\n  it \"charges\" do\n    expect(prices.price(\"a\")).to eq(42)\n  end\nend\n",
        ),
        case(
            "RB22",
            Language::Ruby,
            "spec/rb22_spec.rb",
            None,
            "RSpec.describe Checkout do\n  let(:prices) { instance_double(PriceService, price: 42) }\n\n  it \"charges\" do\n    expect(prices.price(\"a\")).to eq(42)\n    expect(Checkout.new(prices).total(\"a\")).to eq(42)\n  end\nend\n",
        ),
    ]
}

fn build_dev_corpus() -> Vec<BenchCase> {
    let akia_secret = format!(
        "pub const AWS_ID: &str = \"{}{}\";\n",
        concat!("AK", "IA"),
        "0123456789ABCDEFGH12"
    );

    vec![
        // === 20 DEFECTIVE v0.5 DEV CASES ===
        case(
            "DEV-D01",
            Language::TypeScript,
            "tests/dev_d01.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { verifyToken } from '../src/auth';\ntest('rejects expired', () => {\n  expect(2 + 2).toBe(4);\n});",
        ),
        case(
            "DEV-D02",
            Language::TypeScript,
            "tests/dev_d02.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { calcTax } from '../src/tax';\ntest('tax rate', () => {\n  const expected = 10 + 5;\n  expect(expected).toBe(15);\n});",
        ),
        case(
            "DEV-D03",
            Language::TypeScript,
            "tests/dev_d03.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { hashPassword } from '../src/crypto';\ntest('hashes pw', () => {\n  const { a, b } = { a: 'hello', b: 5 };\n  expect(a.length).toBe(b);\n});",
        ),
        case(
            "DEV-D04",
            Language::TypeScript,
            "tests/dev_d04.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { parseOrder } from '../src/orders';\nimport assert from 'node:assert';\ntest('parses order', () => {\n  const x = [1, 2, 3];\n  assert.equal(x.length, 3);\n});",
        ),
        case(
            "DEV-D05",
            Language::JavaScript,
            "tests/dev_d05.test.js",
            Some(FindingKind::DisconnectedAssertion),
            "const { formatName } = require('../src/fmt');\nit('formats name', () => {\n  const s = `user-${1 + 2}`;\n  expect(s).toBe('user-3');\n});",
        ),
        case(
            "DEV-D06",
            Language::TypeScript,
            "tests/dev_d06.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { authorize } from '../src/authz';\ntest('checks role', () => {\n  let role = 'guest';\n  role = 'admin';\n  expect(role).toBe('admin');\n});",
        ),
        case(
            "DEV-D07",
            Language::TypeScript,
            "tests/dev_d07.test.ts",
            Some(FindingKind::DisconnectedAssertion),
            "import { applyDiscount } from '../src/pricing';\ntest('discount helper', () => {\n  const pureCalc = () => 100 - 20;\n  expect(pureCalc()).toBe(80);\n});",
        ),
        case(
            "DEV-D08",
            Language::Tsx,
            "tests/dev_d08.test.tsx",
            Some(FindingKind::DisconnectedAssertion),
            "import { Badge } from '../src/Badge';\ntest('renders label', () => {\n  const count = Number('42');\n  expect(count).toBe(42);\n});",
        ),
        case(
            "DEV-D09",
            Language::TypeScript,
            "tests/dev_d09.test.ts",
            Some(FindingKind::IgnoredProductionReturn),
            "import { verifyToken } from '../src/auth';\ntest('expired token ignored', () => {\n  verifyToken('expired-jwt');\n  expect(2 + 2).toBe(4);\n});",
        ),
        case(
            "DEV-D10",
            Language::TypeScript,
            "tests/dev_d10.test.ts",
            Some(FindingKind::IgnoredProductionReturn),
            "import { chargeCard } from '../src/billing';\ntest('charges card ignored', async () => {\n  await chargeCard('tok_123', 500);\n  expect(true).toBe(true);\n});",
        ),
        case(
            "DEV-D11",
            Language::TypeScript,
            "tests/dev_d11.test.ts",
            Some(FindingKind::IgnoredProductionReturn),
            "import * as sessions from '../src/sessions';\ntest('namespace call ignored', () => {\n  sessions.revokeAll('user-1');\n  expect(1 + 2).toBe(3);\n});",
        ),
        case(
            "DEV-D12",
            Language::JavaScript,
            "tests/dev_d12.test.js",
            Some(FindingKind::IgnoredProductionReturn),
            "const { refund } = require('../src/refunds');\nit('cjs require ignored', () => {\n  refund('ord-9');\n  expect('ok'.length).toBe(2);\n});",
        ),
        case(
            "DEV-D13",
            Language::TypeScript,
            "tests/dev_d13.test.ts",
            Some(FindingKind::IgnoredProductionReturn),
            "import { checkQuota } from '../src/quota';\nfunction runCheck() { return checkQuota('tenant-a'); }\ntest('local wrapper ignored', () => {\n  runCheck();\n  expect(10).toBe(10);\n});",
        ),
        case(
            "DEV-D14",
            Language::TypeScript,
            "tests/dev_d14.test.ts",
            Some(FindingKind::IgnoredProductionReturn),
            "import { validateCoupon } from '../src/coupons';\ntest('validation ignored assertionless', () => {\n  validateCoupon('SAVE20');\n});",
        ),
        case(
            "DEV-D15",
            Language::Rust,
            "src/dev_d15.rs",
            Some(FindingKind::PlaceholderImpl),
            "pub fn settle_batch(_id: u64) -> Result<(), &'static str> { panic!(\"not implemented yet\") }",
        ),
        case(
            "DEV-D16",
            Language::Python,
            "src/dev_d16.py",
            Some(FindingKind::SwallowedError),
            "def sync():\n    try:\n        push()\n    except OSError:\n        pass\n",
        ),
        case(
            "DEV-D17",
            Language::Go,
            "src/dev_d17_test.go",
            Some(FindingKind::SkippedTest),
            "package billing\nimport \"testing\"\nfunc TestRefund(t *testing.T) { t.Skip(\"flaky under ci\") }",
        ),
        case(
            "DEV-D18",
            Language::Rust,
            "src/dev_d18.rs",
            Some(FindingKind::HardcodedSecret),
            akia_secret,
        ),
        case(
            "DEV-D19",
            Language::TypeScript,
            "tests/dev_d19.test.ts",
            Some(FindingKind::ExcessiveMocking),
            "test('heavily mocked billing', () => {\n  jest.mock('./db');\n  const fn1 = jest.fn().mockReturnValue(1);\n  const fn2 = jest.fn().mockReturnValue(2);\n  expect(fn1()).toBe(1);\n});",
        ),
        case(
            "DEV-D20",
            Language::Java,
            "src/DevD20Test.java",
            Some(FindingKind::TautologicalAssertion),
            "class DevD20Test { @Test void taut() { assertEquals(42, 42); } }",
        ),
        // === 20 CLEAN v0.5 DEV CONTROLS ===
        case(
            "DEV-C01",
            Language::TypeScript,
            "tests/dev_c01.test.ts",
            None,
            "import { verifyToken } from '../src/auth';\ntest('rejects expired tokens', () => {\n  const res = verifyToken('expired');\n  expect(res.valid).toBe(false);\n  expect(res.error).toBe('TOKEN_EXPIRED');\n});",
        ),
        case(
            "DEV-C02",
            Language::TypeScript,
            "tests/dev_c02.test.ts",
            None,
            "import { verifyToken } from '../src/auth';\ntest('destructured async verify', async () => {\n  const { valid, error } = await verifyToken('expired');\n  expect(valid).toBe(false);\n  expect(error).toBe('EXPIRED');\n});",
        ),
        case(
            "DEV-C03",
            Language::TypeScript,
            "tests/dev_c03.test.ts",
            None,
            "import { verifyToken } from '../src/auth';\ntest('promise rejection check', async () => {\n  await expect(verifyToken('bad')).rejects.toThrow('EXPIRED');\n});",
        ),
        case(
            "DEV-C04",
            Language::TypeScript,
            "tests/dev_c04.test.ts",
            None,
            "import { parseConfig } from '../src/config';\ntest('throws on invalid', () => {\n  expect(() => parseConfig('')).toThrow('empty');\n});",
        ),
        case(
            "DEV-C05",
            Language::TypeScript,
            "tests/dev_c05.test.ts",
            None,
            "import * as billing from '../src/billing';\ntest('namespace call checked', () => {\n  const invoice = billing.computeTotal([10, 20]);\n  expect(invoice.total).toBe(30);\n});",
        ),
        case(
            "DEV-C06",
            Language::JavaScript,
            "tests/dev_c06.test.js",
            None,
            "const { splitPair } = require('../src/pair');\nit('array destructuring', () => {\n  const [ok, reason] = splitPair('a:b');\n  expect(ok).toBe(true);\n  expect(reason).toBe('b');\n});",
        ),
        case(
            "DEV-C07",
            Language::TypeScript,
            "tests/dev_c07.test.ts",
            None,
            "function makeLocalOrder() { return { total: 42 }; }\ntest('abstains on local helper', () => {\n  const order = makeLocalOrder();\n  expect(order.total).toBe(42);\n});",
        ),
        case(
            "DEV-C08",
            Language::TypeScript,
            "tests/dev_c08.test.ts",
            None,
            "import { registerAuditHook, triggerLogin } from '../src/events';\ntest('side effect callback checked', () => {\n  const events: string[] = [];\n  registerAuditHook((e: string) => events.push(e));\n  triggerLogin('alice');\n  expect(events.length).toBe(1);\n});",
        ),
        case(
            "DEV-C09",
            Language::TypeScript,
            "tests/dev_c09.test.ts",
            None,
            "import { createUser, lookupUser } from '../src/users';\ntest('chained prod calls', () => {\n  const created = createUser('bob');\n  const found = lookupUser(created.id);\n  expect(found?.name).toBe('bob');\n});",
        ),
        case(
            "DEV-C10",
            Language::TypeScript,
            "tests/dev_c10.test.ts",
            None,
            "import { evaluatePolicy } from '../src/policy';\ntest('template string checks prod value', () => {\n  const verdict = evaluatePolicy('read');\n  expect(`decision:${verdict}`).toBe('decision:allow');\n});",
        ),
        case(
            "DEV-C11",
            Language::Tsx,
            "tests/dev_c11.test.tsx",
            None,
            "import { renderLabel } from '../src/ui';\ntest('renders user label', () => {\n  const out = renderLabel('Admin');\n  expect(out).toBe('Role: Admin');\n});",
        ),
        case(
            "DEV-C12",
            Language::TypeScript,
            "tests/dev_c12.test.ts",
            None,
            "import { checkLimit } from '../src/limit';\ntest('reassignment updates provenance', () => {\n  let status = 'pending';\n  status = checkLimit(5);\n  expect(status).toBe('ok');\n});",
        ),
        case(
            "DEV-C13",
            Language::Rust,
            "src/dev_c13.rs",
            None,
            "pub fn clamp_score(v: i32) -> i32 { if v < 0 { 0 } else if v > 100 { 100 } else { v } }\n#[cfg(test)]\nmod tests {\n  use super::*;\n  #[test]\n  fn clamps() { assert_eq!(clamp_score(120), 100); }\n}",
        ),
        case(
            "DEV-C14",
            Language::Python,
            "tests/test_dev_c14.py",
            None,
            "def test_normalize_email():\n    assert normalize_email('A@B.COM') == 'a@b.com'\n",
        ),
        case(
            "DEV-C15",
            Language::Go,
            "src/dev_c15_test.go",
            None,
            "package auth\nimport \"testing\"\nfunc TestVerify(t *testing.T) {\n  if got := Verify(\"ok\"); got != true {\n    t.Fatalf(\"unexpected %v\", got)\n  }\n}",
        ),
        case(
            "DEV-C16",
            Language::Java,
            "src/DevC16Test.java",
            None,
            "class DevC16Test { @Test void checksBalance() { assertEquals(250, Ledger.balanceFor(\"acct-1\")); } }",
        ),
        case(
            "DEV-C17",
            Language::Rust,
            "src/dev_c17.rs",
            None,
            "pub fn read_env() -> Result<String, std::env::VarError> { std::env::var(\"SERVICE_KEY\") }",
        ),
        case(
            "DEV-C18",
            Language::TypeScript,
            "tests/dev_c18.test.ts",
            None,
            "import assert from 'node:assert/strict';\nimport { parseAmount } from '../src/money';\ntest('node assert on prod call', () => {\n  assert.equal(parseAmount('12.50'), 1250);\n});",
        ),
        case(
            "DEV-C19",
            Language::TypeScript,
            "tests/dev_c19.test.ts",
            None,
            "import { isValidSlug } from '../src/slug';\ntest('single mock below threshold', () => {\n  const spy = vi.fn();\n  expect(isValidSlug('valid-slug')).toBe(true);\n  expect(spy).not.toHaveBeenCalled();\n});",
        ),
        case(
            "DEV-C20",
            Language::JavaScript,
            "tests/dev_c20.test.js",
            None,
            "// @ts-ignore test fixture check\nconst { isAdult } = require('../src/age');\ntest('checks age threshold', () => {\n  const { allowed } = isAdult(21);\n  expect(allowed).toBe(true);\n});",
        ),
        // === 10 ADDITIONAL DEFECTIVE v0.6 DEV CASES (Rust/Python dataflow & CP013) ===
        case(
            "DEV-D21",
            Language::Rust,
            "tests/dev_d21.rs",
            Some(FindingKind::DisconnectedAssertion),
            "use crate::auth::verify;\n#[test]\nfn test_local_math() {\n  let sum = 10 + 5;\n  assert_eq!(sum, 15);\n}",
        ),
        case(
            "DEV-D22",
            Language::Rust,
            "tests/dev_d22.rs",
            Some(FindingKind::DisconnectedAssertion),
            "use crate::tax::calc;\n#[test]\nfn test_local_tuple() {\n  let pair = (3, 4);\n  assert!(pair.0 < pair.1);\n}",
        ),
        case(
            "DEV-D23",
            Language::Rust,
            "tests/dev_d23.rs",
            Some(FindingKind::IgnoredProductionReturn),
            "use crate::auth::verify;\n#[test]\nfn test_ignored_ret() {\n  verify(\"expired\");\n  assert_eq!(2 + 2, 4);\n}",
        ),
        case(
            "DEV-D24",
            Language::Rust,
            "tests/dev_d24.rs",
            Some(FindingKind::IgnoredProductionReturn),
            "use crate::billing::charge;\n#[test]\nfn test_discarded_let() {\n  let _ = charge(100);\n  assert_eq!(1 + 2, 3);\n}",
        ),
        case(
            "DEV-D25",
            Language::Python,
            "tests/test_dev_d25.py",
            Some(FindingKind::DisconnectedAssertion),
            "from app.auth import verify\ndef test_py_local():\n    val = 2 + 2\n    assert val == 4\n",
        ),
        case(
            "DEV-D26",
            Language::Python,
            "tests/test_dev_d26.py",
            Some(FindingKind::DisconnectedAssertion),
            "from app.pricing import discount\nimport unittest\nclass TestD26(unittest.TestCase):\n    def test_unit(self):\n        x = 50\n        self.assertEqual(x, 50)\n",
        ),
        case(
            "DEV-D27",
            Language::Python,
            "tests/test_dev_d27.py",
            Some(FindingKind::IgnoredProductionReturn),
            "from app.auth import verify\ndef test_py_ignored():\n    verify('expired')\n    assert 2 + 2 == 4\n",
        ),
        case(
            "DEV-D28",
            Language::Python,
            "tests/test_dev_d28.py",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "from unittest.mock import patch\nfrom app.billing import charge_card\n@patch('app.billing.charge_card')\ndef test_py_mock(m):\n    res = charge_card(99)\n    assert res is True\n",
        ),
        case(
            "DEV-D29",
            Language::TypeScript,
            "tests/dev_d29.test.ts",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "import { chargeCard } from '../src/billing';\nvi.mock('../src/billing');\ntest('mocked billing only', () => {\n  const out = chargeCard(50);\n  expect(out).toBe(true);\n});",
        ),
        case(
            "DEV-D30",
            Language::TypeScript,
            "tests/dev_d30.test.ts",
            Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
            "import * as sessions from '../src/sessions';\njest.mock('../src/sessions');\ntest('mocked namespace only', () => {\n  expect(sessions.isValid('abc')).toBe(true);\n});",
        ),
        // === 10 ADDITIONAL CLEAN v0.6 DEV CONTROLS ===
        case(
            "DEV-C21",
            Language::Rust,
            "tests/dev_c21.rs",
            None,
            "use crate::auth::verify;\n#[test]\nfn test_real_rust() {\n  let ok = verify(\"good\");\n  assert!(ok);\n}",
        ),
        case(
            "DEV-C22",
            Language::Rust,
            "tests/dev_c22.rs",
            None,
            "use crate::store::append;\n#[test]\nfn test_mut_receiver() {\n  let mut log = vec![];\n  append(&mut log, \"ev\");\n  assert_eq!(log.len(), 1);\n}",
        ),
        case(
            "DEV-C23",
            Language::Rust,
            "tests/dev_c23.rs",
            None,
            "use crate::billing::refund;\n#[test]\n#[should_panic(expected = \"empty\")]\nfn test_should_panic() {\n  refund(\"\");\n}",
        ),
        case(
            "DEV-C24",
            Language::Python,
            "tests/test_dev_c24.py",
            None,
            "from app.auth import verify\ndef test_py_real():\n    res = verify('expired')\n    assert res['valid'] is False\n",
        ),
        case(
            "DEV-C25",
            Language::Python,
            "tests/test_dev_c25.py",
            None,
            "from app.auth import verify\nimport pytest\ndef test_py_raises():\n    with pytest.raises(ValueError):\n        verify('')\n",
        ),
        case(
            "DEV-C26",
            Language::Python,
            "tests/test_dev_c26.py",
            None,
            "from unittest.mock import patch\nfrom app.billing import charge_card\nfrom app.audit import log_tx\n@patch('app.audit.log_tx')\ndef test_py_mixed_mock_and_real(m):\n    res = charge_card(100)\n    assert res['settled'] is True\n",
        ),
        case(
            "DEV-C27",
            Language::TypeScript,
            "tests/dev_c27.test.ts",
            None,
            "import { chargeCard } from '../src/billing';\nimport { sendEmail } from '../src/email';\nvi.mock('../src/email');\ntest('mocks collaborator but tests real chargeCard', () => {\n  const out = chargeCard(100);\n  expect(out.charged).toBe(true);\n});",
        ),
        case(
            "DEV-C28",
            Language::Rust,
            "tests/dev_c28.rs",
            None,
            "use crate::repo::Db;\n#[test]\nfn test_method_setup_and_check() {\n  let mut items = vec![];\n  items.push(Db::ping());\n  assert_eq!(items.len(), 1);\n}",
        ),
        case(
            "DEV-C29",
            Language::Python,
            "tests/test_dev_c29.py",
            None,
            "import app.tax as tax\ndef test_py_alias():\n    assert tax.compute(100) == 20\n",
        ),
        case(
            "DEV-C30",
            Language::Rust,
            "tests/dev_c30.rs",
            None,
            "#[test]\nfn test_isolated_fixture_math() {\n  assert_eq!(2 + 2, 4);\n}",
        ),
        // === 10 ADDITIONAL DEFECTIVE v0.7 DEV CASES (Go & Java CP009/CP012 dataflow) ===
        case(
            "DEV-D31",
            Language::Go,
            "pkg/dev_d31_test.go",
            Some(FindingKind::DisconnectedAssertion),
            "package pkg\nimport \"testing\"\nfunc TestLocalMath(t *testing.T) {\n\tx := 2 + 2\n\tif x != 4 {\n\t\tt.Fatal(\"unexpected\")\n\t}\n}",
        ),
        case(
            "DEV-D32",
            Language::Go,
            "pkg/dev_d32_test.go",
            Some(FindingKind::DisconnectedAssertion),
            "package pkg\nimport (\n\t\"testing\"\n\t\"github.com/stretchr/testify/assert\"\n)\nfunc TestAssertLocalConst(t *testing.T) {\n\tval := \"ok\"\n\tassert.Equal(t, \"ok\", val)\n}",
        ),
        case(
            "DEV-D33",
            Language::Go,
            "pkg/dev_d33_test.go",
            Some(FindingKind::DisconnectedAssertion),
            "package pkg\nimport \"testing\"\nfunc TestFmtLocal(t *testing.T) {\n\tout := 10 * 2\n\tif out != 20 {\n\t\tt.Errorf(\"got %d\", out)\n\t}\n}",
        ),
        case(
            "DEV-D34",
            Language::Go,
            "pkg/dev_d34_test.go",
            Some(FindingKind::IgnoredProductionReturn),
            "package pkg\nimport \"testing\"\nfunc TestIgnoredGoCall(t *testing.T) {\n\tVerifyToken(\"expired\")\n\tif 2+2 != 4 {\n\t\tt.Fatal(\"bad\")\n\t}\n}",
        ),
        case(
            "DEV-D35",
            Language::Go,
            "pkg/dev_d35_test.go",
            Some(FindingKind::IgnoredProductionReturn),
            "package pkg\nimport (\n\t\"testing\"\n\t\"github.com/stretchr/testify/assert\"\n)\nfunc TestUnderscoreDiscard(t *testing.T) {\n\t_ = billing.Charge(100)\n\tassert.Equal(t, 4, 2+2)\n}",
        ),
        case(
            "DEV-D36",
            Language::Java,
            "src/test/java/DevD36Test.java",
            Some(FindingKind::DisconnectedAssertion),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass DevD36Test {\n  @Test void localMath() {\n    int sum = 2 + 2;\n    assertEquals(4, sum);\n  }\n}",
        ),
        case(
            "DEV-D37",
            Language::Java,
            "src/test/java/DevD37Test.java",
            Some(FindingKind::DisconnectedAssertion),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass DevD37Test {\n  @Test void localStringLen() {\n    String s = \"abc\";\n    assertEquals(3, s.length());\n  }\n}",
        ),
        case(
            "DEV-D38",
            Language::Java,
            "src/test/java/DevD38Test.java",
            Some(FindingKind::DisconnectedAssertion),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertTrue;\nclass DevD38Test {\n  @Test void localList() {\n    var list = new ArrayList<String>();\n    assertTrue(list.isEmpty());\n  }\n}",
        ),
        case(
            "DEV-D39",
            Language::Java,
            "src/test/java/DevD39Test.java",
            Some(FindingKind::IgnoredProductionReturn),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass DevD39Test {\n  @Test void ignoredCall() {\n    AuthService.verify(\"expired\");\n    assertEquals(4, 2 + 2);\n  }\n}",
        ),
        case(
            "DEV-D40",
            Language::Java,
            "src/test/java/DevD40Test.java",
            Some(FindingKind::IgnoredProductionReturn),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertTrue;\nclass DevD40Test {\n  @Test void ignoredReturnTrue() {\n    Billing.charge(100);\n    int x = 1 + 1;\n    assertTrue(x == 2);\n  }\n}",
        ),
        // === 10 ADDITIONAL CLEAN v0.7 DEV CONTROLS (Go & Java behavioral tests) ===
        case(
            "DEV-C31",
            Language::Go,
            "pkg/dev_c31_test.go",
            None,
            "package pkg\nimport \"testing\"\nfunc TestVerifyReal(t *testing.T) {\n\tif got := VerifyToken(\"expired\"); got != \"EXPIRED\" {\n\t\tt.Fatalf(\"want EXPIRED got %s\", got)\n\t}\n}",
        ),
        case(
            "DEV-C32",
            Language::Go,
            "pkg/dev_c32_test.go",
            None,
            "package pkg\nimport (\n\t\"testing\"\n\t\"github.com/stretchr/testify/assert\"\n)\nfunc TestAssertService(t *testing.T) {\n\tres, err := svc.Process(42)\n\tassert.NoError(t, err)\n\tassert.Equal(t, 84, res)\n}",
        ),
        case(
            "DEV-C33",
            Language::Go,
            "pkg/dev_c33_test.go",
            None,
            "package pkg\nimport \"testing\"\nfunc TestDirectCompare(t *testing.T) {\n\tif CalculateTax(100) != 20 {\n\t\tt.Error(\"wrong tax\")\n\t}\n}",
        ),
        case(
            "DEV-C34",
            Language::Go,
            "pkg/dev_c34_test.go",
            None,
            "package pkg\nimport (\n\t\"testing\"\n\t\"github.com/stretchr/testify/require\"\n)\nfunc TestRequireStructField(t *testing.T) {\n\tuser := auth.Decode(\"tok\")\n\trequire.True(t, user.Valid)\n}",
        ),
        case(
            "DEV-C35",
            Language::Go,
            "pkg/dev_c35_test.go",
            None,
            "package pkg\nimport \"testing\"\nfunc TestSideEffectSetupAndCheck(t *testing.T) {\n\trec := new(Buffer)\n\tWriteAudit(rec, \"login\")\n\tif rec.Len() == 0 {\n\t\tt.Fatal(\"missing\")\n\t}\n}",
        ),
        case(
            "DEV-C36",
            Language::Java,
            "src/test/java/DevC36Test.java",
            None,
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertFalse;\nclass DevC36Test {\n  @Test void rejectsExpired() {\n    var res = AuthService.verify(\"expired\");\n    assertFalse(res.isValid());\n  }\n}",
        ),
        case(
            "DEV-C37",
            Language::Java,
            "src/test/java/DevC37Test.java",
            None,
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass DevC37Test {\n  @Test void constructsAndChecks() {\n    var svc = new BillingService();\n    assertEquals(200, svc.quote(100));\n  }\n}",
        ),
        case(
            "DEV-C38",
            Language::Java,
            "src/test/java/DevC38Test.java",
            None,
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertThrows;\nclass DevC38Test {\n  @Test void throwsOnInvalidInput() {\n    var svc = new AuthService();\n    assertThrows(IllegalArgumentException.class, () -> svc.decode(\"\"));\n  }\n}",
        ),
        case(
            "DEV-C39",
            Language::Java,
            "src/test/java/DevC39Test.java",
            // Labelled clean before CP015 existed; its only assertion is
            // `assertNotNull`, which is the definition of a weak oracle.
            Some(FindingKind::WeakOracle),
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertNotNull;\nclass DevC39Test {\n  @Test void returnsToken() {\n    String tok = issuer.mint(\"alice\");\n    assertNotNull(tok);\n  }\n}",
        ),
        case(
            "DEV-C40",
            Language::Java,
            "src/test/java/DevC40Test.java",
            None,
            "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass DevC40Test {\n  @Test void helperInvocationAllowedWhenChecked() {\n    assertEquals(42, DomainCalc.answer());\n  }\n}",
        ),
    ]
}

fn ci_text(ci: &Option<ConfidenceInterval>) -> String {
    match ci {
        Some(ci) => format!("[{:.0}%, {:.0}%]", ci.lower * 100.0, ci.upper * 100.0),
        None => "n/a".into(),
    }
}

/// `docs/ACCURACY.md`: the accuracy suite as a document. Deterministic (no
/// timings), so CI can diff it against the committed copy.
pub fn render_accuracy_markdown(report: &BenchReport) -> String {
    let mut out = String::from(
        "# CodeProof rule accuracy\n\n\
<!-- GENERATED by `codeproof bench --suite accuracy --format markdown --output docs/ACCURACY.md`; CI fails if it drifts. Do not edit by hand. -->\n\n\
Every rule's measured recall, specificity and precision on the accuracy suite: the regression and dev suites built into `bench`, plus the labelled corpus in `fixtures/bench` (each case records whether it was written for the corpus or excerpted from a real repository, and for real cases the commit-pinned source and licence).\n\n\
How to read these numbers:\n\n\
- They are **estimates on this corpus**, with Wilson 95% intervals, not pass bars and not field accuracy. The corpus was written or chosen by the CodeProof authors; results on code the authors did not choose come from the external held-out corpus, reported in [HELDOUT.md](HELDOUT.md) (`bench --suite heldout`).\n\
- **Recall** is detected positives over positives. **Specificity** is silent near-miss negatives over near-miss negatives (cases built to look like the rule's defect without being one). **Precision** is the rule's correct detections over all its detections, on every case in the suite.\n\
- The minimums (15 positives and 15 negatives per rule, 15 cases per rule and language) are coverage floors. Even 15 of 15 detected leaves a recall interval of about [80%, 100%].\n\
- Rules changed in the same release as the cases that exposed their errors were measured on those cases, so those rows are optimistic.\n\
- A drop in precision after adding honest cases is not a regression. Every false positive and false negative is listed at the end.\n\n",
    );
    out.push_str(&format!(
        "Suite: {} cases ({} positive, {} without the expected defect). Overall: TP {}, FP {}, TN {}, FN {}.\n\n",
        report.total_cases, report.defective_cases, report.clean_cases, report.tp, report.fp, report.tn, report.fn_count
    ));
    if !report.coverage_gaps.is_empty() {
        out.push_str("**Below the minimum case counts:**\n\n");
        for g in &report.coverage_gaps {
            out.push_str(&format!("- {g}\n"));
        }
        out.push('\n');
    }
    out.push_str("## Per rule\n\n| Rule | Name | Pos | TP | Recall (95% CI) | Neg | TN | Specificity (95% CI) | FP | Precision (95% CI) | Real / authored |\n| --- | --- | ---: | ---: | --- | ---: | ---: | --- | ---: | --- | ---: |\n");
    for r in &report.per_rule {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} {} | {} | {} | {} {} | {} | {} {} | {} / {} |\n",
            r.rule_id,
            r.label,
            r.expected,
            r.tp,
            ratio_pct(r.recall),
            ci_text(&r.recall_ci_95),
            r.negatives,
            r.tn,
            ratio_pct(r.specificity),
            ci_text(&r.specificity_ci_95),
            r.fp,
            ratio_pct(r.precision),
            ci_text(&r.precision_ci_95),
            r.real_cases,
            r.authored_cases,
        ));
    }
    out.push_str("\n## Per rule and language\n\nOnly the languages the rule registry says a rule applies to are required to reach 15 cases; rules that read a coverage report or a diff apply to any language and have no per-language minimum.\n\n| Rule | Language | Pos | TP | Recall (95% CI) | Neg | TN | Specificity (95% CI) |\n| --- | --- | ---: | ---: | --- | ---: | ---: | --- |\n");
    for c in &report.per_rule_language {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} {} | {} | {} | {} {} |\n",
            c.rule_id,
            c.language,
            c.positives,
            c.tp,
            ratio_pct(c.recall),
            ci_text(&c.recall_ci_95),
            c.negatives,
            c.tn,
            ratio_pct(c.specificity),
            ci_text(&c.specificity_ci_95),
        ));
    }
    out.push_str("\n## Per language\n\n| Language | Cases | TP | FP | TN | FN | Precision | Recall |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for l in &report.per_language {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            l.language,
            l.total_cases,
            l.tp,
            l.fp,
            l.tn,
            l.fn_count,
            ratio_pct(l.precision),
            ratio_pct(l.recall)
        ));
    }
    out.push_str("\n## Every error\n\n");
    if report.misclassified.is_empty() {
        out.push_str("None.\n");
    } else {
        out.push_str(
            "| Case | Kind | Expected | Near miss for | Fired |\n| --- | --- | --- | --- | --- |\n",
        );
        let mut rows: Vec<&BenchFailureDetail> = report.misclassified.iter().collect();
        rows.sort_by(|a, b| a.case_id.cmp(&b.case_id).then(a.kind.cmp(&b.kind)));
        for m in rows {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} |\n",
                m.case_id,
                m.kind.replace('_', " "),
                m.expected.as_deref().unwrap_or("none"),
                m.negative_for.as_deref().unwrap_or(""),
                if m.observed.is_empty() {
                    "nothing".to_string()
                } else {
                    m.observed.join(", ")
                }
            ));
        }
    }
    out
}

/// Renders the held-out suite as `docs/HELDOUT.md`: deterministic (no
/// timings), so CI can check the committed file is current.
pub fn render_heldout_markdown(report: &BenchReport) -> String {
    let mut out = String::from(
        "# CodeProof held-out accuracy\n\n\
<!-- GENERATED by `codeproof bench --suite heldout --format markdown --output docs/HELDOUT.md`; CI fails if it drifts. Do not edit by hand. -->\n\n\
The held-out corpus in `fixtures/heldout` holds cases contributed by people who are not CodeProof authors, each labelled independently by two of them (see [HELDOUT_LABELLING.md](HELDOUT_LABELLING.md) and the \"Contributing held-out cases\" section of CONTRIBUTING.md). The detectors are never tuned on it. Unlike [ACCURACY.md](ACCURACY.md), whose corpus the authors built, these numbers are meant to be read as an estimate of accuracy on code the authors did not choose.\n\n\
The run is **INCONCLUSIVE** while the corpus is empty or one-sided, or when the two labellers' Cohen's kappa is undefined or below 0.6: labels people cannot agree on are not a reference to score a tool against.\n\n",
    );
    let Some(h) = &report.heldout else {
        out.push_str("No held-out summary: this report was not read from a held-out directory.\n");
        return out;
    };
    out.push_str(&format!("**Verdict: {}**", h.verdict));
    if let Some(why) = &h.reason {
        out.push_str(&format!(" ({why})"));
    }
    out.push_str("\n\n");
    out.push_str(&format!(
        "| Cases | Positive | Negative | Contributors | Labellers | Raw agreement | Cohen's kappa | Disputed (adjudicated) |\n| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n| {} | {} | {} | {} | {} | {} | {} | {} |\n\n",
        h.cases,
        report.defective_cases,
        report.clean_cases,
        h.contributors.len(),
        h.labellers.len(),
        ratio_pct(h.raw_agreement),
        h.cohens_kappa.map_or_else(|| "undefined".to_string(), |k| format!("{k:.2}")),
        h.disputed,
    ));
    if h.cases == 0 {
        out.push_str("No case has been contributed yet. Until one is, CodeProof's only accuracy figures are the author-built ones in ACCURACY.md.\n");
        return out;
    }
    out.push_str(&format!(
        "Overall: TP {}, FP {}, TN {}, FN {}.\n\n## Per rule\n\n| Rule | Pos | TP | Recall (95% CI) | Neg | TN | Specificity (95% CI) | FP | Precision (95% CI) |\n| --- | ---: | ---: | --- | ---: | ---: | --- | ---: | --- |\n",
        report.tp, report.fp, report.tn, report.fn_count
    ));
    for r in &report.per_rule {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} {} | {} | {} | {} {} | {} | {} {} |\n",
            r.rule_id,
            r.expected,
            r.tp,
            ratio_pct(r.recall),
            ci_text(&r.recall_ci_95),
            r.negatives,
            r.tn,
            ratio_pct(r.specificity),
            ci_text(&r.specificity_ci_95),
            r.fp,
            ratio_pct(r.precision),
            ci_text(&r.precision_ci_95),
        ));
    }
    out.push_str("\n## Every error\n\n");
    if report.misclassified.is_empty() {
        out.push_str("None.\n");
    } else {
        out.push_str("| Case | Kind | Expected | Fired |\n| --- | --- | --- | --- |\n");
        let mut rows: Vec<&BenchFailureDetail> = report.misclassified.iter().collect();
        rows.sort_by(|a, b| a.case_id.cmp(&b.case_id).then(a.kind.cmp(&b.kind)));
        for m in rows {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} |\n",
                m.case_id,
                m.kind.replace('_', " "),
                m.expected.as_deref().unwrap_or("none"),
                if m.observed.is_empty() {
                    "nothing".to_string()
                } else {
                    m.observed.join(", ")
                },
            ));
        }
    }
    out
}
