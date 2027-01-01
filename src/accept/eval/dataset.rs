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
//! the model may be fine, but this dataset cannot show it. So is an item
//! whose question is shorter than that: a copy of it could not be seen.
//! A system prompt, choices or an answer beside it do not make it longer.
//! Both sides are compared as written and in a normal form without HTML
//! markup, accents and compatibility characters (see `text_forms`).
//! An item without a question of its own under a name known here is asked
//! by its other texts (`sentence`, `premise`, `review`).
//!
//! Paraphrases slip past n-grams, so a second, semantic check compares
//! embeddings. CodeProof does not run an embedding model: the vectors are
//! produced beforehand with one model for both sides and passed as JSONL,
//! `{"id", "vector", "model"?, "text_sha256"?}` per line. Items match their
//! vectors by `id`; `text_sha256` (SHA-256 of the item's text as CodeProof
//! reads it: `input`, `prompt`, `question`, `expected`, `answer` joined by
//! newlines) binds a vector to the text it was computed from, so a stale
//! vector is caught. An item whose cosine similarity to any corpus vector
//! reaches the threshold counts as semantically contaminated.

use crate::accept::eval::text_forms::{Overlap, Runs, Seen, length, length_as_written, words};
use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
    /// SHA-256 of the manifest file as [`load_manifest`] read it.
    #[serde(skip)]
    pub file_sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DatasetCheckOptions {
    pub corpora: Vec<PathBuf>,
    pub ngram: usize,
    /// Largest acceptable share of contaminated items, e.g. 0.01.
    pub max_overlap: f64,
    /// Embeddings of the dataset items (JSONL), for the semantic check.
    pub item_embeddings: Option<PathBuf>,
    /// Embeddings of the declared corpora (JSONL).
    pub corpus_embeddings: Vec<PathBuf>,
    /// Cosine similarity at or above which an item counts as contaminated.
    pub similarity: f64,
    /// Largest acceptable share of semantically contaminated items.
    pub max_semantic_overlap: f64,
}

impl Default for DatasetCheckOptions {
    fn default() -> Self {
        Self {
            corpora: vec![],
            ngram: 8,
            max_overlap: 0.0,
            item_embeddings: None,
            corpus_embeddings: vec![],
            similarity: 0.95,
            max_semantic_overlap: 0.0,
        }
    }
}

/// The text in a JSON value, in order, without its keys: what is left when
/// neither the escapes nor the layout of the file count.
fn leaves(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Null => {}
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| leaves(x, out)),
        Value::Object(m) => m.values().for_each(|x| leaves(x, out)),
        other => out.push(other.to_string()),
    }
}

fn item_text(v: &Value) -> String {
    // The parts a model sees or is scored on.
    let mut parts = Vec::new();
    for key in ["input", "prompt", "question", "expected", "answer"] {
        if let Some(x) = v.get(key) {
            leaves(x, &mut parts);
        }
    }
    if parts.is_empty() {
        leaves(v, &mut parts);
    }
    parts.join("\n")
}

/// Fields that number an item or say when it was written down, and are no part
/// of it. Only names that leave no doubt: an `image_id`, an `item_id`, a `date`,
/// a `timestamp` or a `sha256` can be all that tells two items apart
/// (1.0.0-rc.13 review).
const BOOKKEEPING: [&str; 18] = [
    "id",
    "uid",
    "uuid",
    "guid",
    "qid",
    "row_id",
    "question_id",
    "example_id",
    "sample_id",
    "task_id",
    "row",
    "index",
    "idx",
    "seed",
    "hash",
    "created",
    "created_at",
    "updated_at",
];

/// Not one with a list or an object: a `row` can be the whole item.
fn bookkeeping(field: &str, v: &Value) -> bool {
    !v.is_object() && !v.is_array() && BOOKKEEPING.iter().any(|b| field.eq_ignore_ascii_case(b))
}

/// `v` however it is spaced. `row` is given within a question: a `(#n)` at the
/// end then counts from there, so that one that only numbers the rows is the
/// same in each.
fn plain(v: &Value, row: Option<usize>) -> Value {
    match v {
        Value::String(s) => {
            let words = s.split_whitespace().collect::<Vec<_>>().join(" ");
            let counter = || {
                let (rest, n) = words.strip_suffix(')')?.rsplit_once(" (#")?;
                let n: u32 = n.parse().ok()?;
                Some(format!("{rest} (#row{:+})", i64::from(n) - row? as i64))
            };
            Value::String(counter().unwrap_or(words))
        }
        Value::Array(a) => a.iter().map(|x| plain(x, row)).collect(),
        Value::Object(m) => {
            let fields = m.iter().map(|(k, x)| (k.clone(), plain(x, row)));
            Value::Object(fields.collect())
        }
        other => other.clone(),
    }
}

/// Counts the items of a set that are left when copies count once.
#[derive(Default)]
pub(super) struct Distinct {
    seen: HashSet<String>,
    rows: usize,
    pub(super) count: usize,
}

impl Distinct {
    /// Where in doubt, `item` is one of its own; so is one without a question
    /// or another text of several words, of which nothing can be said.
    pub(super) fn add(&mut self, item: &Value) {
        let question = |k: &str| ["input", "prompt", "question"].contains(&k);
        let given = |k: &str| question(k) || ["expected", "answer"].contains(&k);
        let row = self.rows;
        self.rows += 1;
        let text = |row: Option<usize>| {
            let mut asks = false;
            let mut kept = serde_json::Map::new();
            for (k, v) in item.as_object()? {
                if given(k) || !bookkeeping(k, v) {
                    let v = plain(v, row.filter(|_| question(k)));
                    let mut texts = Vec::new();
                    leaves(&v, &mut texts);
                    asks |= question(k) || (!given(k) && texts.iter().any(|t| t.contains(' ')));
                    kept.insert(k.clone(), v);
                }
            }
            asks.then(|| sha256_hex(Value::Object(kept).to_string().as_bytes()))
        };
        // As it is, and with a counter of rows taken off.
        let keys: BTreeSet<_> = [text(None), text(Some(row))]
            .into_iter()
            .flatten()
            .collect();
        let known = keys
            .into_iter()
            .filter(|k| !self.seen.insert(k.clone()))
            .count();
        self.count += usize::from(known == 0);
    }
}

/// What the gate shows of a set of `n` items if more than a twentieth of them
/// repeat another one. It is no error, because a set may do so on purpose.
pub(super) fn repeats(n: usize, distinct: usize) -> Option<String> {
    let again = n - distinct;
    (again * 20 > n).then(|| {
        format!(
            "{}{again} of {n} item(s) repeat the text of another one in every field but those that only number or date an item (`id`, `row`, `seed`, `hash`, `created_at` and the like), {distinct} are distinct: they inflate the sample size, and an interval over {n} items is narrower than so few support. Leave the copies out, unless they repeat on purpose",
            crate::limitations::MARK
        )
    })
}

/// What a text of an item is for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    /// The system prompt.
    System,
    /// An instruction, which is the question or stands before each of them.
    Instruction,
    /// The question and what it is about.
    Question,
    /// Choices and answers: a copy of the question lacks them.
    Beside,
    /// Under a name that says nothing.
    Other,
}

/// What the name of a field says about its text.
fn named(field: &str) -> Part {
    match field.to_ascii_lowercase().as_str() {
        "system" | "system_prompt" | "system_message" => Part::System,
        "instruction" | "instructions" => Part::Instruction,
        "context" | "passage" | "input" | "inputs" | "prompt" | "question" | "problem"
        | "query" | "text" | "messages" | "conversations" | "conversation" => Part::Question,
        "choices" | "options" | "expected" | "answer" | "answers" | "output" | "response"
        | "completion" | "solution" | "target" | "reference" | "label" | "labels" | "category"
        | "explanation" | "rationale" | "reasoning" => Part::Beside,
        _ => Part::Other,
    }
}

/// The texts of an item with what they are for, by the names datasets use.
fn parts_of(v: &Value, part: Part, out: &mut Vec<(Part, String)>) {
    let m = match v {
        Value::Null => return,
        Value::String(s) => return out.push((part, s.clone())),
        Value::Array(a) => return a.iter().for_each(|x| parts_of(x, part, out)),
        Value::Object(m) => m,
        other => return out.push((part, other.to_string())),
    };
    let author = ["role", "from"]
        .iter()
        .find_map(|k| m.get(*k).and_then(Value::as_str));
    let within = match author {
        Some("system" | "developer") => Part::System,
        Some("user" | "human") => Part::Question,
        Some(_) => Part::Beside,
        None => part,
    };
    for (k, x) in m {
        let part = match named(k) {
            Part::Other if author.is_some() && ["role", "from"].contains(&k.as_str()) => continue,
            Part::Other => within,
            // The text of a message, or of an answer.
            Part::Question if within != Part::Other => within,
            p => p,
        };
        parts_of(x, part, out);
    }
}

/// The lines that stand in more than half of the items, in the texts that
/// `of` takes: a system prompt or a template, which says nothing about any
/// one of them.
fn shared_lines(items: &[Vec<(Part, String)>], of: impl Fn(Part) -> bool) -> HashSet<Vec<String>> {
    let mut seen: HashMap<Vec<String>, usize> = HashMap::new();
    for item in items {
        let lines: HashSet<Vec<String>> = item
            .iter()
            .filter(|(p, _)| of(*p))
            .flat_map(|(_, t)| t.lines().map(words))
            .filter(|w| !w.is_empty())
            .collect();
        for l in lines {
            *seen.entry(l).or_default() += 1;
        }
    }
    seen.retain(|_, n| *n > 1 && *n * 2 > items.len());
    seen.into_keys().collect()
}

/// `text` without the lines in `shared`.
fn own_lines(text: &str, shared: &HashSet<Vec<String>>) -> String {
    if shared.is_empty() {
        return text.to_string();
    }
    let own = text.lines().filter(|l| !shared.contains(&words(l)));
    own.collect::<Vec<_>>().join("\n")
}

/// The texts in which an item asks: its questions and passages, without what
/// most items share. If the longest has fewer words than an n-gram, a copy of
/// it in a corpus cannot be seen. An item that has no question of its own
/// under a known name asks it under another one (`sentence`, `premise`);
/// there, `shared_beside` is what most items share.
fn questions(
    item: &[(Part, String)],
    shared: &HashSet<Vec<String>>,
    shared_beside: &HashSet<Vec<String>>,
) -> Vec<String> {
    let of = |keep: &dyn Fn(Part, &str) -> bool, shared: &HashSet<Vec<String>>| {
        let texts = item.iter().filter(|(p, t)| keep(*p, t));
        let texts = texts.map(|(_, t)| own_lines(t, shared));
        let texts = texts.filter(|t| length_as_written(t) > 0);
        Some(texts.collect::<Vec<_>>()).filter(|t| !t.is_empty())
    };
    let asks = |p: Part, _: &str| matches!(p, Part::Question | Part::Instruction);
    // An id, a label or a path is one word.
    let unnamed = |p: Part, t: &str| p == Part::Other && t.trim().contains(char::is_whitespace);
    of(&asks, shared)
        .or_else(|| of(&unnamed, shared_beside))
        // The same question in most items is a question all the same.
        .or_else(|| of(&asks, &HashSet::new()))
        .or_else(|| of(&|p, _| !asks(p, ""), shared))
        .unwrap_or_default()
}

/// How an item can be compared with a corpus.
enum Asks {
    /// By its n-grams.
    Long,
    /// Not at all.
    Short,
    /// By its n-grams as written, but it has none apart from its markup. All
    /// words of a question are looked for as one run: with that in a corpus
    /// nobody can say whether it is a copy, and without it there is none.
    /// There is no such run if one has a single word or none.
    ShortApartFromMarkup(Option<Vec<u64>>),
}

/// Looks for the word n-grams of the dataset in a corpus file: in its raw text
/// and, where it holds JSON or JSON lines, in the text those stand for
/// (`caf\u00e9`, `\n`), each in all its forms (see `text_forms`).
/// `Err` says why the file could not be read as text.
fn look_in_corpus(bytes: &[u8], overlap: &mut Overlap) -> Result<(), String> {
    const NOT_TEXT: &[(&[u8], &str)] = &[
        (&[0x1f, 0x8b], "is gzip-compressed"),
        (b"PK\x03\x04", "is a zip archive"),
        (&[0x28, 0xb5, 0x2f, 0xfd], "is zstd-compressed"),
        (b"BZh", "is bzip2-compressed"),
        (&[0xfd, b'7', b'z', b'X', b'Z'], "is xz-compressed"),
        (&[0xff, 0xfe], "is UTF-16, not UTF-8"),
        (&[0xfe, 0xff], "is UTF-16, not UTF-8"),
        (b"PAR1", "is a Parquet file"),
    ];
    if let Some((_, why)) = NOT_TEXT.iter().find(|(magic, _)| bytes.starts_with(magic)) {
        return Err((*why).into());
    }
    if bytes.contains(&0) {
        return Err("holds NUL bytes, so it is not text".into());
    }
    // In another encoding every word with an accent, or every word, would
    // read as something else and match nothing.
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Err("is not UTF-8 (convert it, for example with iconv)".into());
    };
    let text = text.trim_start_matches('\u{feff}');
    if !text.contains(char::is_alphanumeric) {
        return Err("holds no words".into());
    }
    overlap.look(text);
    let mut add = |v: &Value| {
        let mut parts = Vec::new();
        leaves(v, &mut parts);
        overlap.look(&parts.join("\n"));
    };
    // One document, one per line, or several one after another.
    let mut whole = true;
    for v in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        match v {
            Ok(v) => add(&v),
            Err(_) => {
                whole = false;
                break;
            }
        }
    }
    if !whole {
        for l in text.lines() {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                add(&v);
            } else if l.contains('\\') {
                // Not JSON as a whole (a comma too many, a comment, code),
                // but its strings are written the same way.
                add(&Value::Array(string_literals(l)));
            }
        }
    }
    Ok(())
}

/// The strings in double quotes on a line, with their escapes decoded.
fn string_literals(line: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut start = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match (start, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), '\\') => escaped = true,
            (Some(s), '"') => {
                out.extend(serde_json::from_str::<Value>(&line[s..=i]));
                start = None;
            }
            (None, '"') => start = Some(i),
            _ => {}
        }
    }
    out
}

/// One embedding line.
#[derive(Debug, Clone)]
struct Embedding {
    id: Option<String>,
    vector: Vec<f64>,
    model: Option<String>,
    text_sha256: Option<String>,
}

/// Reads an embeddings JSONL file; returns the lines and the file digest.
fn load_embeddings(path: &Path) -> Result<(Vec<Embedding>, String)> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let text = String::from_utf8(bytes.clone())
        .with_context(|| format!("{} is not UTF-8", path.display()))?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line)
            .with_context(|| format!("{}:{}: not JSON", path.display(), i + 1))?;
        let raw = v
            .get("vector")
            .or_else(|| v.get("embedding"))
            .and_then(Value::as_array)
            .with_context(|| format!("{}:{}: no `vector` array", path.display(), i + 1))?;
        let mut vector = Vec::with_capacity(raw.len());
        for x in raw {
            let f = x.as_f64().filter(|f| f.is_finite()).with_context(|| {
                format!("{}:{}: non-numeric vector value", path.display(), i + 1)
            })?;
            vector.push(f);
        }
        out.push(Embedding {
            id: v.get("id").map(|x| x.to_string()),
            vector,
            model: v.get("model").and_then(Value::as_str).map(str::to_string),
            text_sha256: v
                .get("text_sha256")
                .and_then(Value::as_str)
                .map(|s| s.trim_start_matches("sha256:").to_ascii_lowercase()),
        });
    }
    Ok((out, sha256_hex(&bytes)))
}

fn normalised(v: &[f64]) -> Option<Vec<f64>> {
    // Scaled first, so that squaring neither overflows nor vanishes.
    let largest = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if largest == 0.0 {
        return None;
    }
    let v: Vec<f64> = v.iter().map(|x| x / largest).collect();
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    norm.is_normal()
        .then(|| v.iter().map(|x| x / norm).collect())
}

/// The semantic-contamination check.
fn semantic_check(
    items: &[Value],
    opts: &DatasetCheckOptions,
    item_path: &Path,
    sources: &mut Vec<SourceRef>,
) -> Result<Check> {
    let (item_vecs, item_digest) = load_embeddings(item_path)?;
    sources.push(SourceRef {
        kind: "item_embeddings".into(),
        path: item_path.to_string_lossy().into_owned(),
        digest: format!("sha256:{item_digest}"),
    });
    let mut corpus = Vec::new();
    for p in &opts.corpus_embeddings {
        let (vs, d) = load_embeddings(p)?;
        sources.push(SourceRef {
            kind: "corpus_embeddings".into(),
            path: p.to_string_lossy().into_owned(),
            digest: format!("sha256:{d}"),
        });
        corpus.extend(vs);
    }
    let threshold = opts.similarity;
    let mut c = Check::new(
        "dataset.semantic_contamination",
        format!("Embedding similarity to declared corpora (cosine >= {threshold})"),
        EvidenceKind::Observed,
    )
    .measure("items", items.len() as f64)
    .measure("corpus_vectors", corpus.len() as f64)
    .measure("similarity_threshold", threshold)
    .measure("max_semantic_overlap", opts.max_semantic_overlap);

    // One model, one dimension, or the comparison means nothing.
    let models: std::collections::BTreeSet<&str> = item_vecs
        .iter()
        .chain(&corpus)
        .filter_map(|e| e.model.as_deref())
        .collect();
    let unlabelled = item_vecs
        .iter()
        .chain(&corpus)
        .filter(|e| e.model.is_none())
        .count();
    let dims: std::collections::BTreeSet<usize> = item_vecs
        .iter()
        .chain(&corpus)
        .map(|e| e.vector.len())
        .collect();
    if models.len() > 1 {
        return Ok(c
            .reason(format!(
                "vectors come from different embedding models ({}); their similarities are not comparable",
                models.iter().copied().collect::<Vec<_>>().join(", ")
            ))
            .verdict(CheckVerdict::Inconclusive));
    }
    if let Some(m) = models.iter().next() {
        c = c.attr("embedding_model", *m);
        if unlabelled > 0 {
            c = c.reason(format!(
                "{unlabelled} vector(s) do not name their model; assumed to be {m}"
            ));
        }
    } else {
        c = c.reason(
            "no vector names its embedding model; both sides are assumed to use the same one",
        );
    }
    if dims.len() > 1 || dims.contains(&0) {
        return Ok(c
            .reason(format!("vector dimensions differ or are empty: {dims:?}"))
            .verdict(CheckVerdict::Inconclusive));
    }
    if corpus.is_empty() {
        return Ok(c
            .reason("no corpus vectors to compare against")
            .verdict(CheckVerdict::Inconclusive));
    }
    let corpus_n: Vec<(Option<&str>, Vec<f64>)> = corpus
        .iter()
        .filter_map(|e| normalised(&e.vector).map(|v| (e.id.as_deref(), v)))
        .collect();
    let unusable = corpus.len() - corpus_n.len();
    c = c.measure("unusable_corpus_vectors", unusable as f64);

    // All that an id has, each with what is closest to it in the corpora: which
    // of several is the item's is not known.
    type Closest<'a> = (f64, Option<&'a str>);
    let mut by_id: BTreeMap<String, Vec<(&Embedding, Option<Closest>)>> = BTreeMap::new();
    let mut dup_vectors = 0usize;
    let mut nameless = 0usize;
    for e in &item_vecs {
        match &e.id {
            Some(id) => {
                let of = by_id.entry(id.clone()).or_default();
                dup_vectors += usize::from(!of.is_empty());
                let near = normalised(&e.vector).map(|v| {
                    let all = corpus_n.iter().map(|(cid, cv)| {
                        let same = v.iter().zip(cv).map(|(a, b)| a * b).sum::<f64>();
                        (same, *cid)
                    });
                    let none = (f64::NEG_INFINITY, None);
                    all.fold(none, |best, x| if x.0 > best.0 { x } else { best })
                });
                of.push((e, near));
            }
            None => nameless += 1,
        }
    }
    let mut missing = 0usize;
    let mut stale = 0usize;
    let mut of_other_text = 0usize;
    let mut unbound = 0usize;
    let mut contaminated = Vec::new();
    let mut highest = f64::NEG_INFINITY;
    let mut matched_ids = HashSet::new();
    for item in items {
        let Some(id) = item.get("id").map(|x| x.to_string()) else {
            missing += 1;
            continue;
        };
        let Some(all) = by_id.get(&id) else {
            missing += 1;
            continue;
        };
        matched_ids.insert(id.clone());
        let text = sha256_hex(item_text(item).as_bytes());
        let own = all
            .iter()
            .filter(|(e, _)| e.text_sha256.as_ref().is_none_or(|d| *d == text));
        let own: Vec<_> = own.collect();
        let others = all.len() - own.len();
        of_other_text += others;
        let loose = own.iter().filter(|(e, _)| e.text_sha256.is_none()).count();
        unbound += loose;
        // Beside one of another text, one that names no text may be of that too.
        if own.len() == loose && others > 0 {
            stale += 1;
        } else if own.iter().any(|(_, near)| near.is_none()) {
            missing += 1;
        }
        let near = own.iter().filter_map(|(_, near)| *near);
        let none = (f64::NEG_INFINITY, None);
        let (best, best_id) = near.fold(none, |best, x| if x.0 > best.0 { x } else { best });
        highest = highest.max(best);
        if best >= threshold {
            contaminated.push((id, best_id.map(str::to_string), best));
        }
    }
    let extra = by_id.keys().filter(|k| !matched_ids.contains(*k)).count();
    let checked = items.len() - missing - stale;
    let share = if items.is_empty() {
        0.0
    } else {
        contaminated.len() as f64 / items.len() as f64
    };
    c = c
        .measure("checked_items", checked as f64)
        .measure("items_without_vector", missing as f64)
        .measure("stale_vectors", stale as f64)
        .measure("contaminated_items", contaminated.len() as f64)
        .measure("contaminated_share", share);
    if highest.is_finite() {
        c = c.measure("highest_similarity", highest);
    }
    if dup_vectors > 0 {
        c = c.reason(format!(
            "{dup_vectors} item vector(s) repeat an id: all that may be of an item's text were compared, and the closest counts"
        ));
    }
    if of_other_text > 0 && dup_vectors > 0 {
        c = c.reason(format!(
            "{of_other_text} item vector(s) are of another text than the item has now and were not compared"
        ));
    }
    if nameless > 0 {
        c = c.reason(format!(
            "{nameless} item vector(s) have no id and were ignored"
        ));
    }
    if extra > 0 {
        c = c.reason(format!(
            "{extra} item vector(s) match no dataset id: the embeddings may come from another version of the dataset"
        ));
    }
    if unbound > 0 {
        c = c.reason(format!(
            "{unbound} vector(s) carry no text_sha256, so they are not bound to the item text"
        ));
    }
    for (id, cid, sim) in contaminated.iter().take(5) {
        c = c.reason(format!(
            "item {id} is {sim:.3} similar to corpus vector {}",
            cid.as_deref().unwrap_or("(no id)")
        ));
    }
    let mut verdict = CheckVerdict::Pass;
    if missing + stale > 0 {
        c = c.reason(format!(
            "{missing} item(s) have no usable vector and {stale} vector(s) were computed from different text: those items were not checked"
        ));
        verdict = CheckVerdict::Inconclusive;
    }
    if unusable > 0 {
        c = c.reason(format!(
            "{unusable} of {} corpus vector(s) are zero: nothing was compared with them",
            corpus.len()
        ));
        verdict = CheckVerdict::Inconclusive;
    }
    if share > opts.max_semantic_overlap {
        c = c.reason(format!(
            "{} of {} item(s) ({:.1}%) are semantically close to the declared corpora, above the {:.1}% limit: scores on this set may reflect memorisation",
            contaminated.len(),
            items.len(),
            share * 100.0,
            opts.max_semantic_overlap * 100.0
        ));
        verdict = CheckVerdict::Inconclusive;
    }
    Ok(c.verdict(verdict))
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
    // Read any other way, its words would match nothing in the corpora.
    let text = std::str::from_utf8(&bytes).with_context(|| {
        format!(
            "{} is not UTF-8 (convert it, for example with iconv)",
            dataset.display()
        )
    })?;
    let mut checks = Vec::new();

    // Well-formedness and duplicates.
    let mut items: Vec<Value> = Vec::new();
    let mut bad_lines = Vec::new();
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut texts: BTreeMap<String, usize> = BTreeMap::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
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
    let mut distinct = Distinct::default();
    items.iter().for_each(|v| distinct.add(v));
    let distinct = distinct.count;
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
    .measure("distinct_items", distinct as f64)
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
    if let Some(why) = repeats(items.len(), distinct) {
        wf = wf.reason(why);
    } else if dup_items > 0 {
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
    if let Some((p, m)) = manifest {
        let digest = match &m.file_sha256 {
            Some(d) => d.clone(),
            None => sha256_hex(
                &std::fs::read(p).with_context(|| format!("Failed to read {}", p.display()))?,
            ),
        };
        sources.push(SourceRef {
            kind: "dataset_manifest".into(),
            path: p.to_string_lossy().into_owned(),
            digest: format!("sha256:{digest}"),
        });
    }
    let mut only_markup = 0usize;
    if !opts.corpora.is_empty() {
        let n = opts.ngram.max(1);
        let mut overlap = Overlap::new(n);
        let mut parts = vec![Vec::new(); items.len()];
        for (v, parts) in items.iter().zip(&mut parts) {
            parts_of(v, Part::Other, parts);
        }
        let shared = shared_lines(&parts, |p| !matches!(p, Part::Beside | Part::Other));
        let shared_beside = shared_lines(&parts, |p| p == Part::Other);
        let mut wanted = Vec::with_capacity(items.len());
        for parts in &parts {
            // A system prompt that most items share may well be in the
            // corpus too: that is no copy of an item.
            let framed = parts.iter().any(|(p, t)| {
                matches!(p, Part::Question | Part::Instruction)
                    && !words(&own_lines(t, &shared)).is_empty()
            });
            let of = |keep: &dyn Fn(Part) -> bool| {
                let texts = parts.iter().filter(|(p, _)| keep(*p));
                let texts = texts.map(|(p, t)| match p {
                    Part::System | Part::Instruction if framed => own_lines(t, &shared),
                    _ => t.clone(),
                });
                texts.collect::<Vec<_>>().join("\n")
            };
            // Any field may hold what the model sees; the order in which
            // they follow one another differs.
            let order = [
                Part::System,
                Part::Instruction,
                Part::Question,
                Part::Beside,
                Part::Other,
            ];
            let texts = [
                order
                    .map(|part| of(&|p| p == part))
                    .into_iter()
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                of(&|_| true),
            ];
            // Mostly they are in that order already.
            let texts = if texts[0] == texts[1] {
                &texts[..1]
            } else {
                &texts[..]
            };
            let mut own = Runs::new();
            for t in texts {
                overlap.want(t, &mut own);
            }
            let mut asks = questions(parts, &shared, &shared_beside);
            asks.retain(|t| length_as_written(t) >= n);
            let asks = if asks.is_empty() {
                Asks::Short
            } else if asks.iter().any(|t| length(t) >= n) {
                Asks::Long
            } else {
                let runs = asks.iter().map(|t| overlap.want_whole(t));
                Asks::ShortApartFromMarkup(runs.collect())
            };
            wanted.push((own, asks));
        }
        let mut unread: Vec<String> = Vec::new();
        for c in &opts.corpora {
            let cb = std::fs::read(c).with_context(|| format!("Failed to read {}", c.display()))?;
            sources.push(SourceRef {
                kind: "corpus".into(),
                path: c.to_string_lossy().into_owned(),
                digest: format!("sha256:{}", sha256_hex(&cb)),
            });
            if let Err(why) = look_in_corpus(&cb, &mut overlap) {
                unread.push(format!("corpus {} {why}", c.display()));
            }
        }
        let mut contaminated = 0usize;
        let mut in_normal_form = 0usize;
        let mut too_short = 0usize;
        let mut too_short_apart_from_markup = 0usize;
        for (wanted, asks) in &wanted {
            match overlap.found(wanted) {
                Seen::AsWritten => contaminated += 1,
                Seen::Normal => {
                    contaminated += 1;
                    in_normal_form += 1;
                }
                Seen::Not => match asks {
                    Asks::Long => {}
                    Asks::Short => too_short += 1,
                    Asks::ShortApartFromMarkup(None) => only_markup += 1,
                    Asks::ShortApartFromMarkup(Some(runs)) => {
                        let there = runs.iter().any(|run| overlap.has(*run));
                        too_short_apart_from_markup += usize::from(there);
                    }
                },
            }
        }
        let unsure = too_short + too_short_apart_from_markup;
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
        .measure("items_shorter_than_ngram", unsure as f64)
        .measure("ngram", n as f64);
        if too_short > 0 {
            c = c.reason(format!(
                "{too_short} item(s) ask in fewer than {n} words and could not be checked"
            ));
        }
        if too_short_apart_from_markup > 0 {
            c = c.reason(format!(
                "{too_short_apart_from_markup} item(s) have fewer than {n} words apart from markup, and a corpus has them all in a row: too short to tell whether that is a copy"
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
        } else if (contaminated + unsure) as f64 > opts.max_overlap * items.len() as f64 {
            // The unchecked items alone could carry the share over it.
            c.reason(format!(
                "with those the share could be above the {:.1}% limit: check them with a shorter --ngram, or allow for them with --max-overlap",
                opts.max_overlap * 100.0
            ))
            .verdict(CheckVerdict::Inconclusive)
        } else if !unread.is_empty() {
            for why in unread {
                c = c.reason(format!("{why}: nothing was compared with it"));
            }
            c.verdict(CheckVerdict::Inconclusive)
        } else {
            c.verdict(CheckVerdict::Pass)
        };
        if in_normal_form > 0 {
            c = c.reason(format!(
                "{in_normal_form} of the {contaminated} overlapping item(s) match only once HTML tags, character references, accents or compatibility characters are undone, and not as written"
            ));
        }
        checks.push(c);
    }
    if let Some(p) = &opts.item_embeddings {
        checks.push(semantic_check(&items, opts, p, &mut sources)?);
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
    let mut limits = if opts.item_embeddings.is_some() {
        "contamination is checked against the declared corpora only, by word n-gram overlap and by embedding similarity from vectors computed outside CodeProof; overlap with undeclared data is not detected"
    } else {
        "contamination is checked by exact word n-gram overlap against the declared corpora only; paraphrased or undeclared overlap is not detected"
    }
    .to_string();
    if !opts.corpora.is_empty() {
        limits.push_str("; HTML tags, character references by number or by a name of HTML 4, accents and compatibility characters of Latin, Greek, Cyrillic, kana and Hangul make no difference to it. Other scripts are compared as they are written, and a copy in another encoding is not seen: other named references, percent-encoding, JSON within a JSON string, quoted-printable, LaTeX accents, words hyphenated at the end of a line");
    }
    report.limitations = vec![limits];
    if only_markup > 0 {
        report.limitations.push(format!(
            "{only_markup} item(s) ask in fewer than two words apart from markup: only a copy with the same markup is seen"
        ));
    }
    Ok(report)
}

pub fn load_manifest(path: &Path) -> Result<Manifest> {
    let t = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let mut m: Manifest = toml::from_str(&t)
        .with_context(|| format!("Invalid dataset manifest {}", path.display()))?;
    m.file_sha256 = Some(sha256_hex(t.as_bytes()));
    Ok(m)
}
