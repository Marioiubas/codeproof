//! v0.37: the external held-out corpus (CP-65).
//!
//! `bench --suite heldout` without `--corpus FILE.json` reads
//! `fixtures/heldout`: cases contributed by people who are not CodeProof
//! authors, each with two independent labels. The run reports Cohen's kappa
//! between the labellers and is INCONCLUSIVE (exit 3) when the corpus is
//! empty or one-sided, or kappa is undefined or below 0.6.

use codeproof::bench::{self, cases, cohens_kappa};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn run(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const TODO_RS: &str = "pub fn charge(amount: u64) -> u64 {\n    todo!()\n}\n";
const REAL_RS: &str = "pub fn charge(amount: u64) -> u64 {\n    amount * 2\n}\n";
const AUTHORS: &str = "authors = [\"marioiubas\", \"claude\"]\n";

/// One held-out CP001 case. `labels` are (labeller, label); `extra` adds
/// lines such as `adjudicated_by`.
fn case(
    id: &str,
    label: &str,
    positive_code: bool,
    labels: &[(&str, &str)],
    extra: &str,
) -> String {
    let file = if positive_code {
        "rust/todo.rs"
    } else {
        "rust/real.rs"
    };
    let ls: Vec<String> = labels
        .iter()
        .map(|(by, l)| format!("{{ by = \"{by}\", label = \"{l}\" }}"))
        .collect();
    format!(
        "[[case]]\nid = \"{id}\"\nlabel = \"{label}\"\nlanguage = \"rust\"\nfile = \"{file}\"\npath = \"src/billing.rs\"\norigin = \"authored\"\ncontributor = \"alice\"\nlabels = [{}]\n{extra}\n",
        ls.join(", ")
    )
}

fn heldout(settings: Option<&str>, manifest: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    if let Some(s) = settings {
        write(&t.path().join("heldout.toml"), s);
    }
    if !manifest.is_empty() {
        write(
            &t.path().join("CP001/cases.toml"),
            &format!("rule = \"CP001\"\n{manifest}"),
        );
        write(&t.path().join("CP001/rust/todo.rs"), TODO_RS);
        write(&t.path().join("CP001/rust/real.rs"), REAL_RS);
    }
    t
}

fn heldout_err(manifest: &str) -> String {
    let t = heldout(Some(AUTHORS), manifest);
    format!("{:#}", cases::load_heldout(t.path()).unwrap_err())
}

const AGREE_P: &[(&str, &str)] = &[("alice", "positive"), ("bob", "positive")];
const SPLIT: &[(&str, &str)] = &[("alice", "positive"), ("bob", "negative")];

// @req(CP-65)
#[test]
fn the_heldout_loader_refuses_cases_that_are_not_independent() {
    // Accepted: agreeing labels, and a split settled by a third non-author.
    let ok = heldout(
        Some(AUTHORS),
        &format!(
            "{}{}",
            case("h1", "positive", true, AGREE_P, ""),
            case("h2", "negative", false, SPLIT, "adjudicated_by = \"carol\"")
        ),
    );
    let loaded = cases::load_heldout(ok.path()).unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].contributor.as_deref(), Some("alice"));
    assert_eq!(
        loaded[1].labels,
        vec![("alice".to_string(), true), ("bob".to_string(), false)]
    );

    let refusals = [
        // A CodeProof author contributed it (handles compare without case).
        (
            case("h", "positive", true, AGREE_P, "")
                .replace("contributor = \"alice\"", "contributor = \"Marioiubas\""),
            "is a CodeProof author",
        ),
        // An author labelled it.
        (
            case(
                "h",
                "positive",
                true,
                &[("alice", "positive"), ("Claude", "positive")],
                "",
            ),
            "labeller `Claude` is a CodeProof author",
        ),
        // The same person twice.
        (
            case(
                "h",
                "positive",
                true,
                &[("alice", "positive"), ("ALICE", "positive")],
                "",
            ),
            "two different labellers",
        ),
        // One label only, or three.
        (
            case("h", "positive", true, &[("alice", "positive")], ""),
            "exactly two independent `labels`",
        ),
        (
            case(
                "h",
                "positive",
                true,
                &[
                    ("alice", "positive"),
                    ("bob", "positive"),
                    ("carol", "positive"),
                ],
                "",
            ),
            "exactly two independent `labels`",
        ),
        // The labellers agree but `label` says otherwise.
        (
            case("h", "negative", true, AGREE_P, ""),
            "`label` must be theirs",
        ),
        // An adjudicator where nothing was disputed.
        (
            case("h", "positive", true, AGREE_P, "adjudicated_by = \"carol\""),
            "is for a disagreement",
        ),
        // A split nobody settled, or settled by an author.
        (
            case("h", "positive", true, SPLIT, ""),
            "name who settled it",
        ),
        (
            case("h", "positive", true, SPLIT, "adjudicated_by = \"claude\""),
            "adjudicator `claude` is a CodeProof author",
        ),
        // No contributor, or a handle that is not one.
        (
            case("h", "positive", true, AGREE_P, "").replace("contributor = \"alice\"\n", ""),
            "names its `contributor`",
        ),
        (
            case("h", "positive", true, AGREE_P, "")
                .replace("contributor = \"alice\"", "contributor = \"a b\""),
            "`contributor` is a handle",
        ),
    ];
    for (manifest, want) in refusals {
        let err = heldout_err(&manifest);
        assert!(
            err.contains(want),
            "expected `{want}` in: {err}\n{manifest}"
        );
    }

    // The corpus's own settings: required, non-empty, handles only.
    let none = heldout(None, &case("h", "positive", true, AGREE_P, ""));
    assert!(
        format!("{:#}", cases::load_heldout(none.path()).unwrap_err()).contains("heldout.toml")
    );
    for bad in [
        "authors = []\n",
        "authors = [\"a b\"]\n",
        "authors = [\"x\"]\nextra = 1\n",
    ] {
        let t = heldout(Some(bad), &case("h", "positive", true, AGREE_P, ""));
        assert!(cases::load_heldout(t.path()).is_err(), "{bad}");
    }

    // The author-built accuracy corpus may not carry held-out fields.
    let acc = heldout(None, &case("h", "positive", true, AGREE_P, ""));
    let err = format!("{:#}", cases::load(acc.path()).unwrap_err());
    assert!(err.contains("belong to the held-out corpus"), "{err}");
}

// @req(CP-65)
#[test]
fn cohens_kappa_matches_a_worked_example_and_is_undefined_without_variation() {
    // 50 cases: 20 both yes, 5 yes/no, 10 no/yes, 15 both no.
    // po = 0.7; p(A yes) = 0.5, p(B yes) = 0.6; pe = 0.5; kappa = 0.4.
    let mut pairs = Vec::new();
    pairs.extend(std::iter::repeat_n((true, true), 20));
    pairs.extend(std::iter::repeat_n((true, false), 5));
    pairs.extend(std::iter::repeat_n((false, true), 10));
    pairs.extend(std::iter::repeat_n((false, false), 15));
    let k = cohens_kappa(&pairs).unwrap();
    assert!((k - 0.4).abs() < 1e-9, "{k}");
    // Perfect agreement over both classes.
    assert_eq!(cohens_kappa(&[(true, true), (false, false)]), Some(1.0));
    // Agreement no better than chance.
    let k0 = cohens_kappa(&[(true, true), (true, false), (false, true), (false, false)]).unwrap();
    assert!(k0.abs() < 1e-9);
    // Undefined: no cases, or every label the same (chance agreement 1).
    assert_eq!(cohens_kappa(&[]), None);
    assert_eq!(cohens_kappa(&[(true, true), (true, true)]), None);
    assert_eq!(cohens_kappa(&[(false, false)]), None);
    assert_eq!(bench::MIN_HELDOUT_KAPPA, 0.6);
}

fn bench_json(dir: &Path) -> (Option<i32>, serde_json::Value, String) {
    let (code, out, err) = run(
        dir,
        &[
            "--color", "never", "bench", "--suite", "heldout", "--format", "json", "--corpus", ".",
        ],
    );
    let v: serde_json::Value =
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out} {err}"));
    (code, v, err)
}

// @req(CP-65)
#[test]
fn the_heldout_run_is_inconclusive_until_labels_agree_on_both_sides() {
    // Empty: only the settings file.
    let empty = heldout(Some(AUTHORS), "");
    let (code, v, err) = bench_json(empty.path());
    assert_eq!(code, Some(3), "{err}");
    assert_eq!(v["heldout"]["verdict"], "INCONCLUSIVE");
    assert_eq!(v["heldout"]["cases"], 0);
    assert!(v["heldout"]["cohens_kappa"].is_null());
    assert!(err.contains("no cases yet"), "{err}");

    // One-sided: positives only, labellers agree.
    let one = heldout(
        Some(AUTHORS),
        &(1..=3)
            .map(|i| case(&format!("p{i}"), "positive", true, AGREE_P, ""))
            .collect::<String>(),
    );
    let (code, v, err) = bench_json(one.path());
    assert_eq!(code, Some(3));
    assert!(
        v["heldout"]["reason"]
            .as_str()
            .unwrap()
            .contains("one-sided"),
        "{err}"
    );

    // Both sides, but the labellers agree no better than chance (kappa 0).
    let pn = &[("alice", "positive"), ("bob", "negative")];
    let np = &[("alice", "negative"), ("bob", "positive")];
    let agree_n = &[("alice", "negative"), ("bob", "negative")];
    let low = heldout(
        Some(AUTHORS),
        &[
            case("a", "positive", true, AGREE_P, ""),
            case("b", "positive", true, pn, "adjudicated_by = \"carol\""),
            case("c", "negative", false, np, "adjudicated_by = \"carol\""),
            case("d", "negative", false, agree_n, ""),
        ]
        .concat(),
    );
    let (code, v, _) = bench_json(low.path());
    assert_eq!(code, Some(3));
    assert_eq!(v["heldout"]["disputed"], 2);
    assert_eq!(v["heldout"]["cohens_kappa"], 0.0);
    assert!(
        v["heldout"]["reason"]
            .as_str()
            .unwrap()
            .contains("below 0.6")
    );

    // Both sides and full agreement: MEASURED, exit 0, scored as usual.
    let good = heldout(
        Some(AUTHORS),
        &[
            case("p1", "positive", true, AGREE_P, ""),
            case("p2", "positive", true, AGREE_P, ""),
            case("n1", "negative", false, agree_n, ""),
            case("n2", "negative", false, agree_n, ""),
        ]
        .concat(),
    );
    let (code, v, err) = bench_json(good.path());
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(v["heldout"]["verdict"], "MEASURED");
    assert_eq!(v["heldout"]["cohens_kappa"], 1.0);
    assert_eq!(
        v["heldout"]["labellers"],
        serde_json::json!(["alice", "bob"])
    );
    assert_eq!(v["heldout"]["contributors"], serde_json::json!(["alice"]));
    assert_eq!(v["tp"], 2);
    assert_eq!(v["tn"], 2);
    assert!(v["heldout"]["reason"].is_null());

    // A case that breaks the rules is an invalid input (exit 2), not a verdict.
    let bad = heldout(
        Some(AUTHORS),
        &case(
            "x",
            "positive",
            true,
            &[("claude", "positive"), ("bob", "positive")],
            "",
        ),
    );
    let (code, _, err) = run(
        bad.path(),
        &["bench", "--suite", "heldout", "--corpus", "."],
    );
    assert_eq!(code, Some(2), "{err}");
}

// @req(CP-65)
#[test]
fn heldout_markdown_is_deterministic_and_checkable() {
    let t = heldout(Some(AUTHORS), "");
    let args = [
        "bench", "--suite", "heldout", "--corpus", ".", "--format", "markdown", "--output", "H.md",
    ];
    let (code, _, _) = run(t.path(), &args);
    assert_eq!(code, Some(3));
    let first = fs::read_to_string(t.path().join("H.md")).unwrap();
    assert!(first.contains("**Verdict: INCONCLUSIVE**"));
    assert!(!first.contains(" ms"), "no timings in the document");
    let mut check = args.to_vec();
    check.push("--check");
    // Current: the verdict decides the exit code (3), not a failed check.
    assert_eq!(run(t.path(), &check).0, Some(3));
    // Stale: exit 1, which CI does not accept.
    fs::write(t.path().join("H.md"), "edited\n").unwrap();
    let (code, _, err) = run(t.path(), &check);
    assert_eq!(code, Some(1));
    assert!(err.contains("out of date"), "{err}");
    // --check still refuses outputs that carry timings.
    let (code, _, _) = run(
        t.path(),
        &[
            "bench", "--suite", "heldout", "--corpus", ".", "--format", "json", "--output", "H.md",
            "--check",
        ],
    );
    assert_eq!(code, Some(2));
}

// @req(CP-65)
#[test]
fn the_committed_heldout_corpus_is_external_and_its_document_current() {
    // The committed corpus loads under the held-out rules, so no author case.
    let dir = repo().join(bench::DEFAULT_HELDOUT_DIR);
    let disk = cases::load_heldout(&dir).unwrap();
    for c in &disk {
        assert!(c.contributor.is_some() && c.labels.len() == 2, "{}", c.id);
    }
    let settings = fs::read_to_string(dir.join("heldout.toml")).unwrap();
    assert!(settings.contains("marioiubas") && settings.contains("claude"));
    // The default directory is used without --corpus, from a checkout.
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "heldout",
            "--format",
            "markdown",
            "--output",
            "docs/HELDOUT.md",
            "--check",
        ],
    );
    assert!(matches!(code, Some(0) | Some(3)), "{code:?} {err}");
    // A JSON --corpus still selects the original external-file form.
    let t = tempfile::tempdir().unwrap();
    write(&t.path().join("c.json"), "[]");
    let (code, _, err) = run(
        t.path(),
        &["bench", "--suite", "heldout", "--corpus", "c.json"],
    );
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("no cases"), "{err}");
}

// @req(CP-65)
#[test]
fn an_adjudicator_who_labelled_the_case_is_refused() {
    // Review fix: a labeller settling their own disagreement is not a third
    // person, whatever the case of the handle.
    for who in ["alice", "BOB"] {
        let err = heldout_err(&case(
            "h",
            "positive",
            true,
            SPLIT,
            &format!("adjudicated_by = \"{who}\""),
        ));
        assert!(err.contains("labelled this case"), "{who}: {err}");
    }
    // Control: a third non-author still settles it.
    let ok = heldout(
        Some(AUTHORS),
        &case("h", "positive", true, SPLIT, "adjudicated_by = \"carol\""),
    );
    assert_eq!(cases::load_heldout(ok.path()).unwrap().len(), 1);
}

// @req(CP-65)
#[test]
fn a_kappa_of_exactly_the_threshold_is_not_below_it() {
    // Review fix: 18 pairs, 2 both-positive, 2 split each way, 14
    // both-negative. By hand: po = 16/18, pe = 13/18, kappa = 3/5 exactly;
    // the old floating-point formula gave 0.5999999999999996.
    let mut pairs = vec![(true, true); 2];
    pairs.push((true, false));
    pairs.push((false, true));
    pairs.extend(vec![(false, false); 14]);
    let k = cohens_kappa(&pairs).unwrap();
    assert_eq!(k, 0.6);
    assert!(k >= bench::MIN_HELDOUT_KAPPA);
    // Controls: just under the threshold is under it, and agreement on a
    // single class is undefined.
    let mut lower = pairs.clone();
    lower[0] = (true, false);
    assert!(cohens_kappa(&lower).unwrap() < bench::MIN_HELDOUT_KAPPA);
    assert_eq!(cohens_kappa(&[(false, false); 5]), None);
    assert_eq!(cohens_kappa(&[(true, false), (false, true)]), Some(-1.0));
}

// @req(CP-65)
#[test]
fn check_is_refused_for_the_heldout_suite_over_a_json_corpus() {
    // Review fix: the JSON corpus form renders timings, so `--check` could
    // never pass; it is refused like any other undocumented output.
    let t = tempfile::tempdir().unwrap();
    let json = t.path().join("ext.json");
    write(&json, "[]");
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "heldout",
            "--corpus",
            json.to_str().unwrap(),
            "--format",
            "markdown",
            "--output",
            t.path().join("ext.md").to_str().unwrap(),
            "--check",
        ],
    );
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("heldout over a corpus directory"), "{err}");
}
