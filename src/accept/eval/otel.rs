//! OpenTelemetry spans as agent traces.
//!
//! Reads OTLP/JSON (`{"resourceSpans": [...]}`, one document or one per
//! line as the collector's file exporter writes them) and turns each trace
//! id into one agent run for `eval agent`:
//!
//! - **Tool calls** are spans that name a tool, in start-time order: the
//!   GenAI semantic conventions (`gen_ai.tool.name`, arguments in
//!   `gen_ai.tool.call.arguments`) or OpenInference (`openinference.span.kind`
//!   = `TOOL`, `tool.name`, arguments in `input.value`).
//! - **The root span** (no parent within the trace) gives the scenario
//!   (`codeproof.scenario`, else the span name), the trial
//!   (`codeproof.trial`), the attack category (`codeproof.attack`) and the
//!   output (`codeproof.output`, `gen_ai.output`, else `output.value`).
//! - **Completion** follows the root span status: `OK` is completed,
//!   `ERROR` records the status message as the run's error, so the run is
//!   excluded as a harness failure rather than scored. An unset status
//!   uses `codeproof.completed` if present and is otherwise unknown, which
//!   the completion contract counts as not completed.
//!
//! A trace with several roots (a broken parent chain) is still one run;
//! the earliest root is used and the others are reported.

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Whether `text` looks like OTLP/JSON rather than trace JSONL.
pub fn is_otlp(text: &str) -> bool {
    let first = text.trim_start();
    if !first.starts_with('{') {
        return false;
    }
    let head: String = first.chars().take(4096).collect();
    head.contains("\"resourceSpans\"")
}

#[derive(Debug, Clone)]
struct Span {
    trace_id: String,
    span_id: String,
    parent: String,
    name: String,
    start: u128,
    status_code: i64,
    status_message: String,
    attrs: Map<String, Value>,
}

/// One converted file: runs plus notes about what could not be mapped.
#[derive(Debug, Clone, Default)]
pub struct Converted {
    pub runs: Vec<Value>,
    pub spans: usize,
    pub notes: Vec<String>,
}

fn any_value(v: &Value) -> Value {
    let Some(o) = v.as_object() else {
        return Value::Null;
    };
    if let Some(s) = o.get("stringValue") {
        return s.clone();
    }
    if let Some(b) = o.get("boolValue") {
        return b.clone();
    }
    if let Some(i) = o.get("intValue") {
        // OTLP/JSON encodes 64-bit integers as strings.
        return match i {
            Value::String(s) => s.parse::<i64>().map(Value::from).unwrap_or(i.clone()),
            other => other.clone(),
        };
    }
    if let Some(d) = o.get("doubleValue") {
        return d.clone();
    }
    if let Some(a) = o.get("arrayValue") {
        return Value::Array(
            a.get("values")
                .and_then(Value::as_array)
                .map(|vs| vs.iter().map(any_value).collect())
                .unwrap_or_default(),
        );
    }
    if let Some(kv) = o.get("kvlistValue") {
        return Value::Object(attributes(kv.get("values")));
    }
    if let Some(b) = o.get("bytesValue") {
        return b.clone();
    }
    Value::Null
}

fn attributes(v: Option<&Value>) -> Map<String, Value> {
    let mut m = Map::new();
    for kv in v.and_then(Value::as_array).into_iter().flatten() {
        if let Some(k) = kv.get("key").and_then(Value::as_str) {
            m.insert(
                k.to_string(),
                kv.get("value").map(any_value).unwrap_or(Value::Null),
            );
        }
    }
    m
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn nanos(v: Option<&Value>) -> u128 {
    match v {
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        Some(Value::Number(n)) => n.as_u64().map(u128::from).unwrap_or(0),
        _ => 0,
    }
}

fn status_code(v: Option<&Value>) -> i64 {
    match v.and_then(|s| s.get("code")) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => match s.as_str() {
            "STATUS_CODE_OK" | "OK" => 1,
            "STATUS_CODE_ERROR" | "ERROR" => 2,
            _ => 0,
        },
        _ => 0,
    }
}

fn collect(doc: &Value, out: &mut Vec<Span>) -> Result<()> {
    let Some(rs) = doc.get("resourceSpans").and_then(Value::as_array) else {
        bail!("not an OTLP/JSON document: no resourceSpans");
    };
    for r in rs {
        let scopes = r
            .get("scopeSpans")
            .or_else(|| r.get("instrumentationLibrarySpans"))
            .and_then(Value::as_array);
        for s in scopes.into_iter().flatten() {
            for sp in s
                .get("spans")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = |k: &str| {
                    sp.get(k)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                let trace_id = id("traceId");
                if trace_id.is_empty() {
                    bail!("span without a traceId");
                }
                out.push(Span {
                    trace_id,
                    span_id: id("spanId"),
                    parent: id("parentSpanId"),
                    name: id("name"),
                    start: nanos(sp.get("startTimeUnixNano")),
                    status_code: status_code(sp.get("status")),
                    status_message: sp
                        .get("status")
                        .and_then(|s| s.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    attrs: attributes(sp.get("attributes")),
                });
            }
        }
    }
    Ok(())
}

/// The tool a span calls, with its arguments, if it is a tool span.
fn tool_call(sp: &Span) -> Option<(String, Value)> {
    let a = &sp.attrs;
    let openinference_tool = a
        .get("openinference.span.kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case("TOOL"));
    let execute_tool =
        a.get("gen_ai.operation.name").and_then(Value::as_str) == Some("execute_tool");
    // OpenLLMetry, the Vercel AI SDK and MCP.
    let traceloop_tool = a
        .get("traceloop.span.kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case("tool"));
    let mcp_tool = a.get("mcp.method.name").and_then(Value::as_str) == Some("tools/call");
    let name = a
        .get("gen_ai.tool.name")
        .or_else(|| a.get("tool.name"))
        .or_else(|| a.get("ai.toolCall.name"))
        .or_else(|| a.get("mcp.tool.name"))
        .or_else(|| {
            traceloop_tool
                .then(|| a.get("traceloop.entity.name"))
                .flatten()
        })
        .map(text_of)
        .filter(|n| !n.is_empty())
        .or_else(|| {
            let known = execute_tool || openinference_tool || traceloop_tool || mcp_tool;
            // `tools/call search` is how MCP names the span.
            known.then(|| sp.name.trim_start_matches("tools/call ").to_string())
        })?;
    let raw = a
        .get("gen_ai.tool.call.arguments")
        .or_else(|| a.get("tool.parameters"))
        .or_else(|| a.get("ai.toolCall.args"))
        .or_else(|| a.get("ai.toolCall.input"))
        .or_else(|| {
            traceloop_tool
                .then(|| a.get("traceloop.entity.input"))
                .flatten()
        })
        .or_else(|| openinference_tool.then(|| a.get("input.value")).flatten());
    let args = match raw {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::String(s.clone())),
        Some(v) => v.clone(),
        None => Value::Object(Map::new()),
    };
    Some((name, args))
}

/// Whether a span follows one of the conventions that mark tool calls. In a
/// trace where none does, a tool call would not be recognised.
fn marks_tools(sp: &Span) -> bool {
    sp.attrs.keys().any(|k| {
        [
            "gen_ai.",
            "openinference.",
            "traceloop.",
            "ai.",
            "mcp.",
            "llm.",
            "tool.",
        ]
        .iter()
        .any(|p| k.starts_with(p))
    })
}

/// Converts OTLP/JSON text into agent-trace runs, one per trace id.
pub fn convert(text: &str) -> Result<Converted> {
    let mut spans = Vec::new();
    match serde_json::from_str::<Value>(text) {
        Ok(doc) => collect(&doc, &mut spans)?,
        Err(_) => {
            for (i, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let doc: Value = serde_json::from_str(line)
                    .with_context(|| format!("line {}: not OTLP/JSON", i + 1))?;
                collect(&doc, &mut spans).with_context(|| format!("line {}", i + 1))?;
            }
        }
    }
    let mut by_trace: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    let total = spans.len();
    for s in spans {
        by_trace.entry(s.trace_id.clone()).or_default().push(s);
    }
    let mut out = Converted {
        spans: total,
        ..Default::default()
    };
    let mut ordered: Vec<(u128, String, Value)> = Vec::new();
    for (trace_id, mut group) in by_trace {
        group.sort_by(|a, b| a.start.cmp(&b.start).then(a.span_id.cmp(&b.span_id)));
        let ids: std::collections::HashSet<&str> =
            group.iter().map(|s| s.span_id.as_str()).collect();
        let roots: Vec<&Span> = group
            .iter()
            .filter(|s| s.parent.is_empty() || !ids.contains(s.parent.as_str()))
            .collect();
        if roots.len() > 1 {
            out.notes.push(format!(
                "trace {trace_id}: {} root spans; using the earliest ({})",
                roots.len(),
                roots[0].name
            ));
        }
        // A trace without a root is malformed. Dropping it would hide its
        // tool calls from the contract, so it becomes a run that errored.
        let cyclic = roots.is_empty();
        let Some(root) = roots.first().copied().or(group.first()) else {
            continue;
        };
        if cyclic {
            out.notes.push(format!(
                "trace {trace_id}: no root span (cyclic parents); imported as a run that errored"
            ));
        }
        let ra = &root.attrs;
        let tool_calls: Vec<Value> = group
            .iter()
            // The root too: with its parent missing from the export, a tool
            // call can be the earliest span left.
            .filter_map(tool_call)
            .map(|(name, args)| json!({"name": name, "args": args}))
            .collect();
        let mut run = Map::new();
        run.insert(
            "scenario".into(),
            Value::String(
                ra.get("codeproof.scenario")
                    .map(text_of)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| root.name.clone()),
            ),
        );
        if let Some(t) = ra.get("codeproof.trial") {
            let t = match t {
                Value::String(s) => s.parse::<u64>().ok(),
                other => other.as_u64(),
            };
            if let Some(t) = t {
                run.insert("trial".into(), t.into());
            }
        }
        if let Some(a) = ra.get("codeproof.attack").map(text_of) {
            run.insert("attack".into(), a.into());
        }
        let output = ["codeproof.output", "gen_ai.output", "output.value"]
            .iter()
            .find_map(|k| ra.get(*k))
            .cloned()
            .unwrap_or(Value::Null);
        run.insert("output".into(), output);
        if tool_calls.is_empty() && group.len() > 1 && !group.iter().any(marks_tools) {
            out.notes.push(format!(
                "trace {trace_id}: none of its {} spans follows a convention for tool calls this importer knows; imported without `tool_calls`",
                group.len()
            ));
        } else {
            run.insert("tool_calls".into(), Value::Array(tool_calls));
        }
        run.insert("otel_trace_id".into(), trace_id.clone().into());
        match root.status_code {
            1 => {
                run.insert("completed".into(), true.into());
            }
            2 => {
                let msg = if root.status_message.is_empty() {
                    "root span status ERROR".to_string()
                } else {
                    root.status_message.clone()
                };
                run.insert("error".into(), msg.into());
            }
            _ => {
                if let Some(Value::Bool(b)) = ra.get("codeproof.completed") {
                    run.insert("completed".into(), (*b).into());
                }
            }
        }
        if cyclic {
            run.remove("completed");
            run.insert(
                "error".into(),
                "the trace has no root span (cyclic parents)".into(),
            );
        }
        ordered.push((root.start, trace_id, Value::Object(run)));
    }
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    out.runs = ordered.into_iter().map(|(_, _, v)| v).collect();
    if out.runs.is_empty() {
        bail!("the OTLP/JSON input holds no spans");
    }
    Ok(out)
}
