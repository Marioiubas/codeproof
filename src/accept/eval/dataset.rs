//! Dataset integrity: provenance, digest, well-formedness, duplicates and
//! contamination against declared corpora.
//!
//! A manifest (TOML) declares where an evaluation set came from:
//! ```toml
//! name = "order-extraction-heldout"
//! source = "support tickets 2026-Q3, sampled and labelled by the ops team"
//! licence = "internal"
//! collected = "2026-10-01"
//! split = "heldout"
//! sha256 = "…"                  # digest of the dataset file
//! ```
//! Contamination is measured as the share of items whose text shares at
//! least one word n-gram (default 8 words) with any declared corpus file,
//! such as training data or few-shot prompts. Overlap above the limit makes
//! the evaluation untrustworthy, so the check is inconclusive, not failed:
//! the model may be fine, but this dataset cannot show it.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub licence: Option<String>,
    #[serde(default)]
    pub collected: Option<String>,
    #[serde(default)]
    pub split: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DatasetCheckOptions {
    pub corpora: Vec<PathBuf>,
    pub ngram: usize,
    /// Largest acceptable share of contaminated items, e.g. 0.01.
    pub max_overlap: f64,
}

impl Default for DatasetCheckOptions {
    fn default() -> Self {
        Self {
            corpora: vec![],
            ngram: 8,
            max_overlap: 0.0,
        }
    }
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn ngrams(ws: &[String], n: usize) -> impl Iterator<Item = String> + '_ {
    ws.windows(n).map(|w| w.join(" "))
}

fn item_text(v: &Value) -> String {
    // The parts a model sees or is scored on.
    let mut parts = Vec::new();
    for key in ["input", "prompt", "question", "expected", "answer"] {
        match v.get(key) {
            Some(Value::String(s)) => parts.push(s.clone()),
            Some(Value::Null) | None => {}
            Some(other) => parts.push(other.to_string()),
        }
    }
    if parts.is_empty() {
        parts.push(v.to_string());
    }
    parts.join("\n")
}

/// Checks a JSONL dataset against its manifest and the declared corpora.
pub fn check_dataset(
    dataset: &Path,
    manifest: Option<(&Path, &Manifest)>,
    opts: &DatasetCheckOptions,
) -> Result<AcceptanceReport> {
    let bytes =
        std::fs::read(dataset).with_context(|| format!("Failed to read {}", dataset.display()))?;
    let digest = sha256_hex(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    let mut checks = Vec::new();

    // Well-formedness and duplicates.
    let mut items: Vec<Value> = Vec::new();
    let mut bad_lines = Vec::new();
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut texts: BTreeMap<String, usize> = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(v) => {
                if let Some(id) = v.get("id") {
                    *ids.entry(id.to_string()).or_default() += 1;
                }
                *texts.entry(item_text(&v)).or_default() += 1;
                items.push(v);
            }
            Err(_) => bad_lines.push(i + 1),
        }
    }
    let dup_ids = ids.values().filter(|n| **n > 1).count();
    let dup_items: usize = texts.values().filter(|n| **n > 1).map(|n| n - 1).sum();
    let missing_ids = items.iter().filter(|v| v.get("id").is_none()).count();
    let mut wf = Check::new(
        "dataset.integrity",
        "Dataset is well-formed and matches its manifest digest",
        EvidenceKind::Observed,
    )
    .measure("items", items.len() as f64)
    .measure("malformed_lines", bad_lines.len() as f64)
    .measure("duplicate_ids", dup_ids as f64)
    .measure("missing_ids", missing_ids as f64)
    .measure("duplicate_items", dup_items as f64)
    .attr("sha256", digest.clone());
    let mut wf_verdict = CheckVerdict::Pass;
    if items.is_empty() {
        wf = wf.reason("the dataset has no items");
        wf_verdict = CheckVerdict::Inconclusive;
    }
    if !bad_lines.is_empty() {
        wf = wf.reason(format!(
            "lines that are not JSON: {:?}",
            &bad_lines[..bad_lines.len().min(10)]
        ));
        wf_verdict = CheckVerdict::Fail;
    }
    if dup_ids > 0 || missing_ids > 0 {
        wf = wf.reason(format!(
            "{dup_ids} duplicated id(s), {missing_ids} item(s) without an id"
        ));
        wf_verdict = CheckVerdict::Fail;
    }
    if dup_items > 0 {
        // Duplicates inflate n and narrow intervals; a warning, not a failure.
        wf = wf.reason(format!(
            "{dup_items} item(s) repeat another item's text; they inflate the sample size"
        ));
    }
    if let Some((_, m)) = manifest
        && let Some(expected) = &m.sha256
    {
        let expected = expected.trim_start_matches("sha256:").to_ascii_lowercase();
        if expected != digest {
            wf = wf.reason(format!(
                "digest {digest} does not match the manifest's {expected}: the dataset changed since it was declared"
            ));
            wf_verdict = CheckVerdict::Fail;
        }
    }
    checks.push(wf.verdict(wf_verdict));

    // Provenance.
    let mut prov = Check::new(
        "dataset.provenance",
        "Dataset provenance is declared",
        EvidenceKind::Static,
    );
    match manifest {
        None => {
            prov = prov
                .reason("no manifest: source, licence and collection date are unknown")
                .verdict(CheckVerdict::Inconclusive);
        }
        Some((_, m)) => {
            let missing: Vec<&str> = [
                ("source", m.source.is_none()),
                ("licence", m.licence.is_none()),
                ("collected", m.collected.is_none()),
                ("sha256", m.sha256.is_none()),
            ]
            .into_iter()
            .filter_map(|(k, miss)| miss.then_some(k))
            .collect();
            for (k, v) in [
                ("source", &m.source),
                ("licence", &m.licence),
                ("collected", &m.collected),
                ("split", &m.split),
            ] {
                if let Some(v) = v {
                    prov = prov.attr(k, v.clone());
                }
            }
            prov = if missing.is_empty() {
                prov.verdict(CheckVerdict::Pass)
            } else {
                prov.reason(format!("manifest lacks {}", missing.join(", ")))
                    .verdict(CheckVerdict::Inconclusive)
            };
        }
    }
    checks.push(prov);

    // Contamination.
    let mut sources = vec![SourceRef {
        kind: "dataset".into(),
        path: dataset.to_string_lossy().into_owned(),
        digest: format!("sha256:{digest}"),
    }];
    if let Some((p, _)) = manifest {
        let mb = std::fs::read(p).with_context(|| format!("Failed to read {}", p.display()))?;
        sources.push(SourceRef {
            kind: "dataset_manifest".into(),
            path: p.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", sha256_hex(&mb)),
        });
    }
    if !opts.corpora.is_empty() {
        let n = opts.ngram.max(1);
        let mut grams: HashSet<String> = HashSet::new();
        for c in &opts.corpora {
            let cb = std::fs::read(c).with_context(|| format!("Failed to read {}", c.display()))?;
            sources.push(SourceRef {
                kind: "corpus".into(),
                path: c.to_string_lossy().into_owned(),
                digest: format!("sha256:{}", sha256_hex(&cb)),
            });
            let ws = words(&String::from_utf8_lossy(&cb));
            grams.extend(ngrams(&ws, n));
        }
        let mut contaminated = 0usize;
        let mut too_short = 0usize;
        for v in &items {
            let ws = words(&item_text(v));
            if ws.len() < n {
                too_short += 1;
                continue;
            }
            if ngrams(&ws, n).any(|g| grams.contains(&g)) {
                contaminated += 1;
            }
        }
        let share = if items.is_empty() {
            0.0
        } else {
            contaminated as f64 / items.len() as f64
        };
        let mut c = Check::new(
            "dataset.contamination",
            format!("Overlap with declared corpora ({n}-word n-grams)"),
            EvidenceKind::Observed,
        )
        .measure("items", items.len() as f64)
        .measure("contaminated_items", contaminated as f64)
        .measure("contaminated_share", share)
        .measure("max_overlap", opts.max_overlap)
        .measure("items_shorter_than_ngram", too_short as f64)
        .measure("ngram", n as f64);
        if too_short > 0 {
            c = c.reason(format!(
                "{too_short} item(s) are shorter than {n} words and could not be checked"
            ));
        }
        c = if share > opts.max_overlap {
            c.reason(format!(
                "{contaminated} of {} item(s) ({:.1}%) overlap the declared corpora, above the {:.1}% limit: scores on this set may reflect memorisation",
                items.len(),
                share * 100.0,
                opts.max_overlap * 100.0
            ))
            .verdict(CheckVerdict::Inconclusive)
        } else {
            c.verdict(CheckVerdict::Pass)
        };
        checks.push(c);
    }

    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Dataset,
            name: manifest
                .map(|(_, m)| m.name.clone())
                .unwrap_or_else(|| dataset.to_string_lossy().into_owned()),
            version: manifest.and_then(|(_, m)| m.split.clone()),
            digest: Some(format!("sha256:{digest}")),
        },
        checks,
    );
    report.sources = sources;
    report.limitations = vec![
        "contamination is checked by exact word n-gram overlap against the declared corpora only; paraphrased or undeclared overlap is not detected".into(),
    ];
    Ok(report)
}

pub fn load_manifest(path: &Path) -> Result<Manifest> {
    let t = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    toml::from_str(&t).with_context(|| format!("Invalid dataset manifest {}", path.display()))
}
