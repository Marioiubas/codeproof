//! 1.0.0-rc.15: what an evaluation leaves out is no better than what it has
//! (CP-82).

use codeproof::accept::eval::dataset::{DatasetCheckOptions, check_dataset};
use codeproof::accept::eval::judge;
use codeproof::accept::evidence::CheckVerdict;
use codeproof::accept::import::policy_engine::{Engine, PolicyImportOptions, import};
use codeproof::runtime::load_runtime_coverage;
use serde_json::json;
use std::path::Path;

fn write(root: &Path, path: &str, text: &str) -> std::path::PathBuf {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

// One report of a cluster in a list made the others, which `kyverno apply` wrote
// from files, `observed` too.
// @req(CP-82)
#[test]
fn one_report_of_a_cluster_does_not_speak_for_those_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let report = |name: &str, uid: Option<&str>| {
        let mut r = json!({
            "apiVersion": "wgpolicyk8s.io/v1alpha2",
            "kind": "PolicyReport",
            "metadata": {"name": name, "namespace": "prod"},
            "results": [{"policy": "limits", "rule": "cpu", "result": "pass",
                "resources": [{"kind": "Pod", "name": name, "namespace": "prod"}]}],
            "summary": {"pass": 1, "fail": 0, "warn": 0, "error": 0, "skip": 0}
        });
        if let Some(uid) = uid {
            r["metadata"]["uid"] = json!(uid);
        }
        r
    };
    let kinds = |items: Vec<serde_json::Value>| {
        let list = json!({"apiVersion": "v1", "kind": "List", "items": items});
        let path = write(dir.path(), "list.json", &list.to_string());
        let options = PolicyImportOptions {
            engine: Engine::Kyverno,
            subject: None,
            evidence: None,
        };
        let r = import(&path, &options).unwrap();
        let all: std::collections::BTreeSet<String> = (r.checks.iter())
            .map(|c| serde_json::to_value(c.kind).unwrap())
            .map(|k| k.as_str().unwrap().to_string())
            .collect();
        all.into_iter().collect::<Vec<_>>()
    };
    let (live, file) = (report("a", Some("1f")), report("b", None));
    assert_eq!(kinds(vec![live.clone(), file]), ["static"]);
    assert_eq!(
        kinds(vec![live.clone(), report("c", Some(" "))]),
        ["static"]
    );
    assert_eq!(kinds(vec![live.clone(), live]), ["observed"]);
}

// The vector of an id that came last stood for all: a second one, far from the
// corpora, hid that an item is in them.
// @req(CP-82)
#[test]
fn a_second_vector_of_an_item_hides_no_contamination() {
    let dir = tempfile::tempdir().unwrap();
    let items = write(
        dir.path(),
        "items.jsonl",
        "{\"id\":\"q1\",\"input\":\"one\",\"expected\":\"1\"}\n{\"id\":\"q2\",\"input\":\"two\",\"expected\":\"2\"}\n",
    );
    let corpus = write(
        dir.path(),
        "corpus.jsonl",
        "{\"id\":\"c\",\"embedding\":[1.0,0.0]}\n",
    );
    let verdict = |vectors: &str| {
        let options = DatasetCheckOptions {
            item_embeddings: Some(write(dir.path(), "vectors.jsonl", vectors)),
            corpus_embeddings: vec![corpus.clone()],
            ..DatasetCheckOptions::default()
        };
        let r = check_dataset(&items, None, &options).unwrap();
        let c = r
            .checks
            .iter()
            .find(|c| c.id == "dataset.semantic_contamination");
        let c = c.unwrap();
        (c.measurements["contaminated_items"], c.reasons.join("\n"))
    };
    let (near, far, other) = (
        "{\"id\":\"q1\",\"embedding\":[1.0,0.0]}\n",
        "{\"id\":\"q1\",\"embedding\":[0.0,1.0]}\n",
        "{\"id\":\"q2\",\"embedding\":[0.0,1.0]}\n",
    );
    for vectors in [[near, far, other], [far, near, other]] {
        let (n, why) = verdict(&vectors.concat());
        assert_eq!(n, 1.0, "{why}");
        assert!(why.contains("repeat an id"), "{why}");
    }
    // One that is of another text leaves it open what the one beside it is of,
    // unless that names the text of the item.
    let text = |text: &str| {
        let digest = codeproof::accept::evidence::sha256_hex(text.as_bytes());
        far.replace("}", &format!(",\"text_sha256\":\"{digest}\"}}"))
    };
    let (old, own) = (text("older"), text("one\n1"));
    for (vectors, stale) in [
        ([far, &old, other], 1.0),
        ([&old, far, other], 1.0),
        ([&old, &own, other], 0.0),
        ([&own, &old, other], 0.0),
    ] {
        let (_, why) = verdict(&vectors.concat());
        assert!(
            why.contains("1 item vector(s) are of another text"),
            "{why}"
        );
        assert_eq!(
            why.contains("1 vector(s) were computed from different text"),
            stale == 1.0,
            "{why}"
        );
    }
    // A vector of zeros leaves the item open, and hides nothing.
    let zero = near.replace("1.0", "0.0");
    for vectors in [[near, &zero, other], [&zero, near, other]] {
        let (n, why) = verdict(&vectors.concat());
        assert_eq!(n, 1.0, "{why}");
        assert!(why.contains("1 item(s) have no usable vector"), "{why}");
    }
    assert_eq!(verdict(&[far, other].concat()).0, 0.0);
    assert_eq!(verdict(&[near, other].concat()).0, 1.0);
}

// A judge that gives no label where people did was measured on the others only.
// @req(CP-82)
#[test]
fn an_item_without_a_label_of_the_judge_is_one_it_did_not_agree_on() {
    let label = |i: usize, l: &str| judge::Label {
        id: i.to_string(),
        label: l.into(),
        reviewer: None,
    };
    let truth = |i: usize| if i.is_multiple_of(2) { "pass" } else { "fail" };
    let humans: Vec<judge::Label> = (0..60).map(|i| label(i, truth(i))).collect();
    let of = |judged: usize| {
        let labels: Vec<judge::Label> = (0..judged).map(|i| label(i, truth(i))).collect();
        let config = judge::JudgeConfig {
            name: "j".into(),
            pass_label: "pass".into(),
            min_agreement: Some(0.8),
            ..judge::JudgeConfig::default()
        };
        let r = judge::calibrate("s", &config, &labels, "a", &humans, "b").unwrap();
        let c = &r.report.checks[0];
        (c.verdict, c.reasons.join("\n"))
    };
    assert_eq!(of(60).0, CheckVerdict::Pass);
    // Two of sixty are missing: still well above what is asked for.
    assert_eq!(of(58).0, CheckVerdict::Pass);
    let (verdict, why) = of(35);
    assert_eq!(verdict, CheckVerdict::Inconclusive, "{why}");
    assert!(
        why.contains("25 item(s)") && why.contains("count as not agreed"),
        "{why}"
    );
}

/// The percentage of lines, the lines counted, and what is said of them.
fn lines(files: &[(&str, &str)], report: &str) -> (usize, usize, String) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        write(dir.path(), path, text);
    }
    let r = load_runtime_coverage(dir.path(), Path::new(report))
        .unwrap()
        .summary;
    let counted = r
        .files
        .iter()
        .map(|f| (f.lines_executed, f.lines_instrumented));
    let (run, all) = counted.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    (run, all, r.limitations.join("\n"))
}

// @req(CP-82)
#[test]
fn coverage_counts_what_the_report_says_was_missed() {
    let pay = "one\ntwo\nthree\nfour\n";
    // A file that is not there: its lines were run in no source of the project.
    let gone = "SF:src/pay.js\nDA:1,1\nDA:2,0\nend_of_record\nSF:src/old.js\nDA:1,1\nDA:2,1\nDA:3,0\nend_of_record\n";
    let (run, all, said) = lines(&[("src/pay.js", pay), ("lcov.info", gone)], "lcov.info");
    assert_eq!((run, all), (1, 3), "{said}");
    assert!(said.contains("src/old.js (2 run, 1 missed)"), "{said}");
    let there = [
        ("src/pay.js", pay),
        ("src/old.js", pay),
        ("lcov.info", gone),
    ];
    assert_eq!(lines(&there, "lcov.info").0, 3);

    // `LF:` counts four lines, and only those that were run are listed.
    let short = "SF:src/pay.js\nDA:1,1\nDA:2,1\nLF:4\nLH:2\nend_of_record\n";
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", short)], "lcov.info");
    assert_eq!((run, all), (2, 4));
    let whole = short.replace("LF:4", "LF:2");
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", &whole)], "lcov.info");
    assert_eq!((run, all), (2, 2));

    // Two tests of Node that ran one half each, and list all lines.
    let halves = "SF:src/pay.js\nDA:1,1\nDA:2,1\nDA:3,0\nDA:4,0\nLF:4\nLH:2\nend_of_record\nSF:src/pay.js\nDA:1,0\nDA:2,0\nDA:3,1\nDA:4,1\nLF:4\nLH:2\nend_of_record\n";
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", halves)], "lcov.info");
    assert_eq!((run, all), (4, 4));
    // Node 22 does not list a line behind `node:coverage ignore`, and counts it
    // in both sums. Where no line was hit, such a sum is no measurement.
    let ignored = "SF:src/pay.js\nDA:1,1\nDA:2,1\nDA:3,0\nLF:4\nLH:3\nend_of_record\n";
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", ignored)], "lcov.info");
    assert_eq!((run, all), (2, 3));
    let claim = "SF:src/pay.js\nDA:1,0\nLF:4\nLH:4\nend_of_record\n";
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", claim)], "lcov.info");
    assert_eq!((run, all), (0, 4));
    // A line past the end takes nothing off what the total counts as missed.
    let past = "SF:src/pay.js\nDA:1,1\nDA:900,1\nLF:40\nLH:2\nend_of_record\n";
    let (run, all, _) = lines(&[("src/pay.js", pay), ("lcov.info", past)], "lcov.info");
    assert_eq!((run, all), (1, 39));

    // A total that leaves out the lines that were missed.
    let doc = json!({"attribution": "per_test", "tests": [{"test_name": "t", "test_file": "t.js", "files": [
        {"file": "src/pay.js", "executed_lines": [1], "missed_lines": [2, 3], "lines_instrumented": 1}]}]});
    let (run, all, _) = lines(
        &[("src/pay.js", pay), ("cov.json", &doc.to_string())],
        "cov.json",
    );
    assert_eq!((run, all), (1, 3));
}
