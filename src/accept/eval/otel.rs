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
//!   output (`codeproof.output`, `gen_ai.output`, else `output.value`, else
//!   the last message the model wrote in any span).
//! - **Messages of the model** (`gen_ai.output.messages`, OpenInference
//!   `llm.output_messages.*`, OpenLLMetry `gen_ai.completion.*`, Vercel
//!   `ai.response.*`; on a span or on its events) add the tool calls they
//!   ask for that no tool span carries out. The other texts are kept in
//!   `otel_messages`.
//! - **Spans of no known convention** are kept in `otel_other_spans`. If one
//!   looks like a tool call, or a message cannot be read, the run says so in
//!   `tool_calls_incomplete`, which makes contracts about calls inconclusive.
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
    /// The attributes of the span's events.
    events: Vec<Map<String, Value>>,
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
                    events: sp
                        .get("events")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|e| attributes(e.get("attributes")))
                        .collect(),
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

/// A tool call the model asked for in a message.
#[derive(Debug, Clone, Default)]
struct Asked {
    id: String,
    name: String,
    args: Value,
}

/// What the model wrote in one span.
#[derive(Debug, Default)]
struct Said {
    calls: Vec<Asked>,
    texts: Vec<String>,
    unreadable: Option<String>,
}

fn parsed(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| v.clone()),
        other => other.clone(),
    }
}

impl Said {
    fn of(sp: &Span) -> Self {
        let mut out = Self::default();
        for a in std::iter::once(&sp.attrs).chain(&sp.events) {
            out.read(a);
        }
        out
    }

    fn read(&mut self, a: &Map<String, Value>) {
        // The body of a `gen_ai.choice` event.
        for k in ["message", "gen_ai.event.content"] {
            if let Some(v @ (Value::Object(_) | Value::Array(_))) = a.get(k).map(parsed).as_ref() {
                self.message(v);
            }
        }
        for k in ["gen_ai.output.messages", "ai.response.toolCalls"] {
            let Some(v) = a.get(k) else { continue };
            match parsed(v) {
                Value::String(s) if s.trim().is_empty() => {}
                // Cut off at a length limit, most likely.
                Value::String(s) => {
                    self.unreadable = Some(format!("`{k}` is not JSON"));
                    self.texts.push(s);
                }
                v => self.message(&v),
            }
        }
        for k in ["ai.response.text", "gen_ai.completion"] {
            match a.get(k).map(parsed) {
                Some(Value::String(s)) => self.texts.push(s),
                Some(v) => self.message(&v),
                None => {}
            }
        }
        // Messages flattened into one attribute for each value.
        let mut calls: BTreeMap<String, Asked> = BTreeMap::new();
        for (k, v) in a {
            if !(k.starts_with("llm.output_messages.") || k.starts_with("gen_ai.completion.")) {
                continue;
            }
            let call = k.split_once("tool_calls.").and_then(|(before, rest)| {
                let (n, field) = rest.split_once('.')?;
                Some((format!("{before}{n:0>6}"), field))
            });
            match call {
                Some((of, field)) => {
                    let c = calls.entry(of).or_default();
                    match field.rsplit('.').next() {
                        Some("name") => c.name = text_of(v),
                        Some("arguments") => c.args = parsed(v),
                        Some("id") => c.id = text_of(v),
                        _ => {}
                    }
                }
                None if k.ends_with(".content") || k.ends_with(".text") => {
                    self.texts.push(text_of(v));
                }
                None => {}
            }
        }
        self.calls
            .extend(calls.into_values().filter(|c| !c.name.is_empty()));
    }

    /// Reads messages as JSON, in whichever of the usual layouts.
    fn message(&mut self, v: &Value) {
        let m = match v {
            Value::Array(a) => return a.iter().for_each(|x| self.message(x)),
            Value::String(s) => return self.texts.push(s.clone()),
            Value::Object(m) => m,
            _ => return,
        };
        let text = |m: &Map<String, Value>, keys: &[&str]| {
            keys.iter()
                .find_map(|k| m.get(*k))
                .map(text_of)
                .unwrap_or_default()
        };
        // What the model was given is not what it said.
        if matches!(
            text(m, &["role"]).as_str(),
            "user" | "system" | "developer" | "tool"
        ) {
            return;
        }
        // Gemini, Bedrock and the first OpenAI format wrap a call in a key.
        for k in ["functionCall", "function_call", "toolUse", "toolCall"] {
            let Some(call) = m.get(k).and_then(Value::as_object) else {
                continue;
            };
            let name = text(call, &["name"]);
            if name.is_empty() {
                self.unreadable = Some(format!("a `{k}` names no tool"));
                continue;
            }
            let args = ["args", "arguments", "input"]
                .iter()
                .find_map(|k| call.get(*k))
                .map(parsed)
                .unwrap_or(Value::Null);
            let id = text(call, &["id", "toolUseId"]);
            self.calls.push(Asked { id, name, args });
        }
        let f = m.get("function").and_then(Value::as_object).unwrap_or(m);
        let name = text(f, &["name", "toolName"]);
        let kind = text(m, &["type"]);
        let result = ["result", "response", "output"]
            .iter()
            .any(|w| kind.ends_with(w));
        let asks = m.contains_key("function")
            || m.contains_key("toolName")
            || ["tool_call", "tool-call", "tool_use", "function_call"]
                .iter()
                .any(|w| kind.contains(w));
        if asks && !result && !name.is_empty() {
            let args = ["arguments", "args", "input"]
                .iter()
                .find_map(|k| f.get(*k))
                .map(parsed)
                .unwrap_or(Value::Null);
            let id = text(m, &["id", "call_id", "toolCallId"]);
            return self.calls.push(Asked { id, name, args });
        }
        if asks && !result {
            self.unreadable = Some("a message asks for a tool without naming it".into());
        }
        for k in ["message", "parts", "content", "text", "tool_calls"] {
            if let Some(v) = m.get(k) {
                self.message(v);
            }
        }
    }
}

/// The tool calls of a trace, in order: its tool spans, and what the model
/// asked for in messages without a span that carries it out.
fn all_calls(group: &[Span], said: &[Said]) -> Vec<Value> {
    let parent: std::collections::HashMap<&str, &str> = group
        .iter()
        .map(|s| (s.span_id.as_str(), s.parent.as_str()))
        .collect();
    let within = |inner: &Span, outer: &Span| {
        let mut at = inner.parent.as_str();
        for _ in 0..group.len() {
            if at == outer.span_id {
                return true;
            }
            match parent.get(at) {
                Some(p) => at = p,
                None => return false,
            }
        }
        false
    };
    let id_of = |sp: &Span| {
        ["gen_ai.tool.call.id", "tool_call.id", "ai.toolCall.id"]
            .iter()
            .find_map(|k| sp.attrs.get(*k))
            .map(text_of)
            .unwrap_or_default()
    };
    // Each with the position of its span, and whether a message has asked
    // for it.
    let mut spans: Vec<(usize, Asked, bool)> = group
        .iter()
        .enumerate()
        .filter_map(|(i, sp)| {
            let (name, args) = tool_call(sp)?;
            let id = id_of(sp);
            Some((i, Asked { id, name, args }, false))
        })
        .collect();
    let bare = |v: &Value| v.is_null() || v.as_object().is_some_and(Map::is_empty);
    let mut asked: Vec<(usize, &Asked)> = Vec::new();
    for (i, s) in said.iter().enumerate() {
        for c in &s.calls {
            // An agent's span repeats what the model's span under it said.
            let again = asked.iter().any(|(j, d)| {
                *j != i
                    && if c.id.is_empty() || d.id.is_empty() {
                        c.name == d.name
                            && c.args == d.args
                            && (within(&group[i], &group[*j]) || within(&group[*j], &group[i]))
                    } else {
                        c.id == d.id
                    }
            });
            if again {
                continue;
            }
            let same = |d: &Asked| {
                d.name == c.name && (d.args == c.args || bare(&d.args) || bare(&c.args))
            };
            let span = spans
                .iter()
                .position(|(_, d, _)| !c.id.is_empty() && d.id == c.id)
                .or_else(|| spans.iter().position(|(_, d, used)| !used && same(d)));
            match span {
                Some(n) => {
                    let (_, d, used) = &mut spans[n];
                    *used = true;
                    if bare(&d.args) {
                        d.args = c.args.clone();
                    }
                }
                None => asked.push((i, c)),
            }
        }
    }
    let mut out: Vec<(usize, &Asked)> = spans.iter().map(|(i, c, _)| (*i, c)).collect();
    out.extend(asked);
    out.sort_by_key(|(i, _)| *i);
    out.into_iter()
        .map(|(_, c)| {
            let args = if c.args.is_null() {
                json!({})
            } else {
                c.args.clone()
            };
            json!({"name": c.name, "args": args})
        })
        .collect()
}

/// Whether a span that follows no convention for tool calls looks like one.
fn hints_at_tool(sp: &Span) -> bool {
    // As a word: `call_tool`, `toolCall`, `Tool: search`, not `/toolbox`.
    let word = |s: &str| {
        let mut before = ' ';
        let mut words = String::new();
        for c in s.chars() {
            if c.is_uppercase() && before.is_lowercase() {
                words.push(' ');
            }
            words.extend(c.to_lowercase());
            before = c;
        }
        words
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| ["tool", "tools", "toolcall", "toolcalls", "tooluse"].contains(&w))
    };
    std::iter::once(&sp.name)
        .chain(sp.attrs.keys())
        .any(|s| word(s))
}

/// Whether the model stopped to have a tool called.
fn stopped_for_tool(sp: &Span) -> bool {
    sp.attrs.iter().any(|(k, v)| {
        (k.ends_with("finish_reasons")
            || k.ends_with("finish_reason")
            || k == "ai.response.finishReason")
            && text_of(v).to_ascii_lowercase().contains("tool")
    })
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
        let said: Vec<Said> = group.iter().map(Said::of).collect();
        // The root too: with its parent missing from the export, a tool
        // call can be the earliest span left.
        let tool_calls = all_calls(&group, &said);
        let others: Vec<&Span> = group
            .iter()
            .filter(|s| !marks_tools(s) && tool_call(s).is_none())
            .collect();
        let incomplete = said
            .iter()
            .find_map(|s| s.unreadable.clone())
            .or_else(|| {
                let s = others.iter().find(|s| hints_at_tool(s))?;
                Some(format!(
                    "span {:?} may be a tool call, in a convention this importer does not know",
                    s.name
                ))
            })
            .or_else(|| {
                (tool_calls.is_empty() && group.iter().any(stopped_for_tool)).then(|| {
                    "the model stopped to have a tool called, but no span or message says which"
                        .to_string()
                })
            });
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
            .cloned();
        let mut texts: Vec<&String> = said
            .iter()
            .flat_map(|s| &s.texts)
            .filter(|t| !t.is_empty())
            .collect();
        // Without either, the run does not say what the agent answered.
        let output = output.or_else(|| {
            let root_said = said[group.iter().position(|s| std::ptr::eq(s, root))?]
                .texts
                .last();
            root_said
                .or(texts.last().copied())
                .cloned()
                .map(Value::String)
        });
        if let Some(output) = output {
            texts.retain(|t| Some(t.as_str()) != output.as_str());
            run.insert("output".into(), output);
        }
        texts.dedup();
        if !texts.is_empty() {
            run.insert("otel_messages".into(), json!(texts));
        }
        let kept: Vec<Value> = others
            .iter()
            .filter(|s| !std::ptr::eq(**s, root))
            .map(|s| json!({"name": s.name, "attributes": s.attrs}))
            .collect();
        if !kept.is_empty() {
            run.insert("otel_other_spans".into(), kept.into());
        }
        if tool_calls.is_empty() && group.len() > 1 && !group.iter().any(marks_tools) {
            out.notes.push(format!(
                "trace {trace_id}: none of its {} spans follows a convention for tool calls this importer knows; imported without `tool_calls`",
                group.len()
            ));
        } else {
            run.insert("tool_calls".into(), Value::Array(tool_calls));
            if let Some(why) = incomplete {
                out.notes.push(format!("trace {trace_id}: {why}"));
                run.insert("tool_calls_incomplete".into(), why.into());
            }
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
