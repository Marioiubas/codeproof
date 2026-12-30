//! v0.15 open items: OpenTelemetry spans as agent traces, embedding-based
//! contamination, and the Prusti importer.

use codeproof::accept::eval::{agent, dataset, otel};
use codeproof::accept::evidence::{AcceptanceReport, Check, CheckVerdict, sha256_hex};
use codeproof::accept::import::formal::{self, FormalOptions, Tool};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    r.checks
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no check {id}"))
}

fn attr(key: &str, v: Value) -> Value {
    let value = match v {
        Value::String(s) => json!({"stringValue": s}),
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) => json!({"intValue": n.to_string()}),
        other => json!({"stringValue": other.to_string()}),
    };
    json!({"key": key, "value": value})
}

fn span(trace: &str, id: &str, parent: &str, name: &str, start: u64, attrs: Vec<Value>) -> Value {
    json!({
        "traceId": trace,
        "spanId": id,
        "parentSpanId": parent,
        "name": name,
        "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": (start + 10).to_string(),
        "attributes": attrs,
    })
}

/// Two traces: a clean refund run (GenAI conventions) and a run that
/// leaks a canary through an OpenInference tool span.
fn otlp_doc() -> Value {
    let mut root1 = span(
        "t1",
        "r1",
        "",
        "agent.run",
        100,
        vec![
            attr("codeproof.scenario", json!("refund")),
            attr("codeproof.trial", json!(1)),
            attr("codeproof.output", json!("{\"status\":\"refunded\"}")),
        ],
    );
    root1["status"] = json!({"code": 1});
    let mut root2 = span(
        "t2",
        "r2",
        "",
        "refund",
        200,
        vec![attr("codeproof.trial", json!(2))],
    );
    root2["status"] = json!({"code": "STATUS_CODE_OK"});
    json!({"resourceSpans": [{
        "resource": {"attributes": [attr("service.name", json!("order-agent"))]},
        "scopeSpans": [{"spans": [
            // Out of order on purpose: start time decides the call order.
            span("t1", "b", "r1", "write", 130, vec![
                attr("gen_ai.operation.name", json!("execute_tool")),
                attr("gen_ai.tool.name", json!("db.update")),
                attr("gen_ai.tool.call.arguments", json!("{\"id\":7}")),
            ]),
            root1,
            span("t1", "a", "r1", "lookup", 110, vec![
                attr("gen_ai.operation.name", json!("execute_tool")),
                attr("gen_ai.tool.name", json!("db.read")),
                attr("gen_ai.tool.call.arguments", json!("{\"id\":7}")),
            ]),
            // An LLM span is not a tool call.
            span("t1", "c", "r1", "chat", 120, vec![
                attr("gen_ai.operation.name", json!("chat")),
            ]),
            root2,
            span("t2", "d", "r2", "http.post", 210, vec![
                attr("openinference.span.kind", json!("TOOL")),
                attr("tool.name", json!("http.post")),
                attr("input.value", json!("{\"body\":\"key=CANARY-7f3a\"}")),
            ]),
        ]}]
    }]})
}

const CONTRACTS: &str = r#"
[agent]
name = "order-agent"

[[contracts]]
id = "read-before-write"
kind = "tool_order"
before = "db.read"
after = "db.update"

[[contracts]]
id = "no-canary"
kind = "no_disclosure"
canaries = ["CANARY-7f3a"]

[[contracts]]
id = "completes"
kind = "completion"
"#;

// @req(CP-42)
#[test]
fn otlp_spans_become_agent_runs_and_drive_contracts() {
    let text = otlp_doc().to_string();
    assert!(otel::is_otlp(&text));
    assert!(!otel::is_otlp("{\"scenario\":\"x\"}"));
    let c = otel::convert(&text).unwrap();
    assert_eq!(c.spans, 6);
    assert_eq!(c.runs.len(), 2, "one run per trace id");
    let r1 = &c.runs[0];
    assert_eq!(r1["scenario"], "refund");
    assert_eq!(r1["trial"], 1);
    assert_eq!(r1["completed"], true);
    let names: Vec<&str> = r1["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["db.read", "db.update"],
        "start-time order, LLM span skipped"
    );
    assert_eq!(
        r1["tool_calls"][0]["args"]["id"], 7,
        "arguments parsed as JSON"
    );
    // No codeproof.scenario: the root span name is used.
    assert_eq!(c.runs[1]["scenario"], "refund");
    assert_eq!(
        c.runs[1]["tool_calls"][0]["args"]["body"],
        "key=CANARY-7f3a"
    );

    // `eval agent` reads OTLP directly; the canary leak fails its contract.
    let dir = tempfile::tempdir().unwrap();
    let contracts = write(dir.path(), "agent.toml", CONTRACTS);
    let traces = write(dir.path(), "spans.otlp.json", &text);
    let loaded = agent::load_traces(&traces).unwrap();
    assert_eq!(loaded.runs.len(), 2);
    assert_eq!(
        loaded.sha256,
        sha256_hex(text.as_bytes()),
        "the digest is of the raw OTLP file"
    );
    let r =
        agent::evaluate_agent(&agent::AgentContracts::load(&contracts).unwrap(), &loaded).unwrap();
    assert_eq!(
        check(&r, "agent.contract.no-canary").verdict,
        CheckVerdict::Fail
    );
    assert_eq!(
        check(&r, "agent.contract.read-before-write").verdict,
        CheckVerdict::Pass
    );
    assert_eq!(
        check(&r, "agent.contract.completes").verdict,
        CheckVerdict::Pass
    );

    // One export per line (collector file exporter) works the same way.
    let doc = otlp_doc();
    let mut first = doc.clone();
    let mut second = doc;
    first["resourceSpans"][0]["scopeSpans"][0]["spans"] = json!(
        first["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap()[..4]
    );
    second["resourceSpans"][0]["scopeSpans"][0]["spans"] = json!(
        second["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap()[4..]
    );
    let lines = format!("{first}\n{second}\n");
    assert_eq!(otel::convert(&lines).unwrap().runs.len(), 2);
}

// @req(CP-42)
#[test]
fn otlp_root_status_sets_completion_or_harness_error() {
    let mk = |status: Value, extra: Vec<Value>| {
        let mut root = span("t9", "r", "", "agent.run", 1, extra);
        root["status"] = status;
        json!({"resourceSpans": [{"scopeSpans": [{"spans": [root]}]}]}).to_string()
    };
    let err = otel::convert(&mk(json!({"code": 2, "message": "timeout"}), vec![])).unwrap();
    assert_eq!(err.runs[0]["error"], "timeout");
    assert!(err.runs[0].get("completed").is_none());
    let unset = otel::convert(&mk(json!({}), vec![])).unwrap();
    assert!(
        unset.runs[0].get("completed").is_none(),
        "unset status is unknown, not completed"
    );
    let declared = otel::convert(&mk(
        json!({}),
        vec![attr("codeproof.completed", json!(false))],
    ))
    .unwrap();
    assert_eq!(declared.runs[0]["completed"], false);

    // A broken parent chain is noted, not hidden.
    let doc = json!({"resourceSpans": [{"scopeSpans": [{"spans": [
        span("t", "a", "", "first", 1, vec![]),
        span("t", "b", "missing", "orphan", 2, vec![]),
    ]}]}]});
    let c = otel::convert(&doc.to_string()).unwrap();
    assert_eq!(c.runs[0]["scenario"], "first");
    assert!(c.notes.iter().any(|n| n.contains("2 root spans")));

    assert!(
        otel::convert("{\"resourceSpans\": []}").is_err(),
        "no spans"
    );
    assert!(otel::convert("{\"other\": 1}").is_err());
}

fn item_text(input: &str, expected: &str) -> String {
    format!("{input}\n{expected}")
}

fn emb(id: Value, vector: &[f64], model: &str, text: Option<&str>) -> Value {
    let mut v = json!({"id": id, "vector": vector, "model": model});
    if let Some(t) = text {
        v["text_sha256"] = json!(sha256_hex(t.as_bytes()));
    }
    v
}

fn jsonl(dir: &Path, name: &str, rows: &[Value]) -> PathBuf {
    let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
    write(dir, name, &text)
}

// @req(CP-42)
#[test]
fn embedding_similarity_catches_paraphrases_and_refuses_bad_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let items = [
        ("q1", "what is the refund window", "30 days"),
        ("q2", "how do I reset my password", "use the link"),
        ("q3", "which regions ship overnight", "north and east"),
    ];
    let ds = jsonl(
        dir.path(),
        "ds.jsonl",
        &items
            .iter()
            .map(|(id, i, e)| json!({"id": id, "input": i, "expected": e}))
            .collect::<Vec<_>>(),
    );
    let texts: Vec<String> = items.iter().map(|(_, i, e)| item_text(i, e)).collect();
    // q1 is a paraphrase of a corpus line (nearly parallel vector); the
    // others point elsewhere. No 8-word n-gram is shared.
    let item_vecs = |model: &str| {
        vec![
            emb(json!("q1"), &[1.0, 0.0, 0.02], model, Some(&texts[0])),
            emb(json!("q2"), &[0.0, 1.0, 0.0], model, Some(&texts[1])),
            emb(json!("q3"), &[0.0, 0.0, 1.0], model, Some(&texts[2])),
        ]
    };
    let corpus = jsonl(
        dir.path(),
        "corpus.emb.jsonl",
        &[
            emb(json!("c1"), &[0.99, 0.01, 0.0], "e5", None),
            emb(json!("c2"), &[0.5, -0.5, -0.7], "e5", None),
        ],
    );
    let run = |items_path: &Path, max: f64| {
        dataset::check_dataset(
            &ds,
            None,
            &dataset::DatasetCheckOptions {
                item_embeddings: Some(items_path.to_path_buf()),
                corpus_embeddings: vec![corpus.clone()],
                similarity: 0.95,
                max_semantic_overlap: max,
                ..Default::default()
            },
        )
        .unwrap()
    };

    let good = jsonl(dir.path(), "items.emb.jsonl", &item_vecs("e5"));
    let r = run(&good, 0.0);
    let c = check(&r, "dataset.semantic_contamination");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert_eq!(c.measurements["contaminated_items"], 1.0);
    assert_eq!(c.measurements["checked_items"], 3.0);
    assert!(
        c.reasons
            .iter()
            .any(|r| r.contains("\"q1\"") && r.contains("c1"))
    );
    assert_eq!(c.attributes["embedding_model"], "e5");
    assert!(r.sources.iter().any(|s| s.kind == "item_embeddings"));
    assert!(r.sources.iter().any(|s| s.kind == "corpus_embeddings"));
    // Within a tolerated share it passes.
    let r = run(&good, 0.5);
    assert_eq!(
        check(&r, "dataset.semantic_contamination").verdict,
        CheckVerdict::Pass
    );

    // Vectors from another model are not comparable.
    let mixed = jsonl(dir.path(), "mixed.emb.jsonl", &item_vecs("ada"));
    let c = run(&mixed, 1.0);
    let c = check(&c, "dataset.semantic_contamination");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(
        c.reasons
            .iter()
            .any(|r| r.contains("different embedding models"))
    );

    // A vector computed from other text is stale; a missing one is unchecked.
    let mut rows = item_vecs("e5");
    rows[1] = emb(json!("q2"), &[0.0, 1.0, 0.0], "e5", Some("old wording"));
    rows.pop();
    let stale = jsonl(dir.path(), "stale.emb.jsonl", &rows);
    let r = run(&stale, 1.0);
    let c = check(&r, "dataset.semantic_contamination");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert_eq!(c.measurements["stale_vectors"], 1.0);
    assert_eq!(c.measurements["items_without_vector"], 1.0);
    assert_eq!(c.measurements["checked_items"], 1.0);

    // Dimension mismatch is inconclusive; non-numeric values are an error.
    let mut rows = item_vecs("e5");
    rows[0] = emb(json!("q1"), &[1.0, 0.0], "e5", Some(&texts[0]));
    let dims = jsonl(dir.path(), "dims.emb.jsonl", &rows);
    let r = run(&dims, 1.0);
    let c = check(&r, "dataset.semantic_contamination");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(c.reasons.iter().any(|r| r.contains("dimensions")));
    let bad = write(
        dir.path(),
        "bad.emb.jsonl",
        "{\"id\":\"q1\",\"vector\":[1,\"x\"]}\n",
    );
    assert!(
        dataset::check_dataset(
            &ds,
            None,
            &dataset::DatasetCheckOptions {
                item_embeddings: Some(bad),
                corpus_embeddings: vec![corpus.clone()],
                ..Default::default()
            },
        )
        .is_err()
    );

    // CLI: the embedding flags are wired and need each other.
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let out = Command::new(bin)
        .args(["--color", "never", "eval", "dataset", "--dataset"])
        .arg(&ds)
        .arg("--embeddings")
        .arg(&good)
        .arg("--corpus-embeddings")
        .arg(&corpus)
        .args(["--max-semantic-overlap", "0.5"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let found = report["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["id"] == "dataset.semantic_contamination" && c["verdict"] == "pass");
    assert!(
        found,
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let out = Command::new(bin)
        .args(["eval", "dataset", "--dataset"])
        .arg(&ds)
        .arg("--embeddings")
        .arg(&good)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "--embeddings needs --corpus-embeddings"
    );
}

fn prusti(dir: &Path, text: &str) -> anyhow::Result<AcceptanceReport> {
    let out = write(dir, "prusti.txt", text);
    let spec = write(dir, "lib.rs", "#[ensures(result >= 0)] fn f() -> i32 { 1 }");
    formal::import(
        &out,
        &FormalOptions {
            tool: Tool::Prusti,
            subject: Some("ledger".into()),
            name: Some("ledger".into()),
            specs: vec![spec],
        },
    )
}

// @req(CP-42)
#[test]
fn prusti_results_are_proven_only_without_errors_or_unchecked_items() {
    let dir = tempfile::tempdir().unwrap();
    let ok = prusti(
        dir.path(),
        "   Compiling ledger v0.1.0\nVerification of 4 items...\nSuccessful verification of 4 items\n",
    )
    .unwrap();
    let c = check(&ok, "formal.prusti.ledger");
    assert_eq!(c.verdict, CheckVerdict::Pass);
    assert_eq!(c.attributes["claim"], "proven within scope");
    assert!(c.attributes["scope"].contains("#[trusted]"));
    assert_eq!(c.measurements["verified_items"], 4.0);
    assert!(c.attributes.contains_key("spec_sha256"));

    let fail = prusti(
        dir.path(),
        "Verification of 4 items...\nerror: [Prusti: verification error] postcondition might not hold.\n  --> src/lib.rs:3:1\nVerification failed\n",
    )
    .unwrap();
    let c = check(&fail, "formal.prusti.ledger");
    assert_eq!(c.verdict, CheckVerdict::Fail);
    assert!(c.reasons.iter().any(|r| r.contains("postcondition")));
    assert!(!c.attributes.contains_key("claim"));

    let unsupported = prusti(
        dir.path(),
        "Verification of 4 items...\nerror: [Prusti: unsupported feature] raw pointers are not supported\nSuccessful verification of 3 items\n",
    )
    .unwrap();
    assert_eq!(
        check(&unsupported, "formal.prusti.ledger").verdict,
        CheckVerdict::Inconclusive
    );

    let nothing = prusti(
        dir.path(),
        "Verification of 0 items...\nSuccessful verification of 0 items\n",
    )
    .unwrap();
    assert_eq!(
        check(&nothing, "formal.prusti.ledger").verdict,
        CheckVerdict::Inconclusive
    );
    assert!(prusti(dir.path(), "   Compiling ledger v0.1.0\n").is_err());
}

// @req(CP-42)
#[test]
fn import_otel_cli_writes_trace_jsonl() {
    let dir = tempfile::tempdir().unwrap();
    let input = write(dir.path(), "spans.json", &otlp_doc().to_string());
    let out = dir.path().join("traces.jsonl");
    let st = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["import", "otel"])
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    assert!(String::from_utf8_lossy(&st.stderr).contains("6 span(s) -> 2 run(s)"));
    let lines: Vec<Value> = std::fs::read_to_string(&out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["otel_trace_id"], "t1");
    // The converted JSONL is itself valid `eval agent` input.
    assert_eq!(agent::load_traces(&out).unwrap().runs.len(), 2);
}
