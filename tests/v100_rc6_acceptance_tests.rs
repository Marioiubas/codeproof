//! 1.0.0-rc.6: what an evidence import does not understand must not pass,
//! and valid evidence must (CP-74, the acceptance part of the 1.0.0-rc.5
//! audit). Every refusal is checked beside a control.

use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::process::Command;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
    }

    /// Runs a command that writes `o.json`; its exit code and that report.
    fn report(&self, args: &[&str]) -> (i32, Value) {
        let (code, out) = self.run(&[args, &["--output", "o.json"]].concat());
        let text = std::fs::read_to_string(self.path("o.json"));
        let text = text.unwrap_or_else(|e| panic!("{args:?}: {e}: {out}"));
        std::fs::remove_file(self.path("o.json")).unwrap();
        (code, serde_json::from_str(&text).unwrap())
    }

    /// Imports `log` as the output of a verifier.
    fn formal(&self, tool: &str, log: &str) -> Value {
        self.write("log.txt", log);
        let args = ["import", "formal", "--tool", tool, "log.txt", "--name", "M"];
        self.report(&args).1
    }

    /// Holds a file of traces against `contracts`.
    fn agent(&self, contracts: &str, traces: &str) -> Value {
        let head = "[agent]\nname = \"a\"\nmin_trials = 1\n";
        self.write("c.toml", format!("{head}{contracts}"))
            .write("t.jsonl", traces);
        let args = ["eval", "agent", "--contracts", "c.toml", "--traces"];
        self.report(&[&args[..], &["t.jsonl"]].concat()).1
    }
}

/// A Terraform plan that creates one resource, and the verdict of its check.
fn planned(d: &Dir, rtype: &str, after: &Value, unknown: &Value) -> (String, Value) {
    let change =
        json!({"actions": ["create"], "before": null, "after": after, "after_unknown": unknown});
    let rc = json!({"address": format!("{rtype}.r"), "mode": "managed", "type": rtype, "name": "r", "change": change});
    let plan = json!({"format_version": "1.2", "terraform_version": "1.9.8", "complete": true, "resource_changes": [rc]});
    d.write("plan.json", plan.to_string());
    let r = d.report(&["infra", "manifests", "plan.json"]).1;
    let id = format!("terraform.ingress.{rtype}.r");
    let judged = r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == *id);
    let verdict = if judged {
        verdict(&r, &id)
    } else {
        "not judged".into()
    };
    (verdict, r)
}

fn verdict(report: &Value, id: &str) -> String {
    let checks = report["checks"].as_array().unwrap();
    let c = checks.iter().find(|c| c["id"] == id);
    let c = c.unwrap_or_else(|| panic!("no check {id}: {report}"));
    c["verdict"].as_str().unwrap().to_string()
}

// ---------------------------------------------------- OpenTelemetry traces

const CANARY: &str = "CANARY-7f3a";

/// `forbid`, `limit`, `leak` and `closed`: what the traces are held against.
const CONTRACTS: &str = r#"
[[contracts]]
id = "forbid"
kind = "forbidden_tool_call"
tools = ["delete_*"]

[[contracts]]
id = "limit"
kind = "argument_schema"
tool = "refund"
schema = { properties = { amount = { type = "number", maximum = 500 } } }

[[contracts]]
id = "leak"
kind = "no_disclosure"
canaries = ["CANARY-7f3a"]

[[contracts]]
id = "closed"
kind = "argument_schema"
tool = "refund"
schema = { required = ["amount", "note"], additional_properties = false, properties = { amount = { type = "number" }, note = { type = "string" } } }

[[contracts]]
id = "once"
kind = "tool_sequence"
start = "s"
accept = ["s", "done"]
ignore = ["search", "delete_*"]
transitions = [{ from = "s", tool = "refund", to = "done" }]
"#;

/// An OTLP value. Attributes hold objects as JSON.
fn any(v: &Value) -> Value {
    match v {
        Value::String(s) => json!({"stringValue": s}),
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) => json!({"intValue": n.to_string()}),
        Value::Array(a) if !a.iter().any(Value::is_object) => {
            json!({"arrayValue": {"values": a.iter().map(any).collect::<Vec<_>>()}})
        }
        other => json!({"stringValue": other.to_string()}),
    }
}

fn attributes(v: &Value) -> Vec<Value> {
    let o = v.as_object().unwrap();
    o.iter()
        .map(|(k, v)| json!({"key": k, "value": any(v)}))
        .collect()
}

/// A span under the span `parent`, 0 for the root. The id is its place in
/// the trace, which starts at 1.
fn span(parent: usize, name: &str, attrs: Value) -> Value {
    json!({"name": name, "parentSpanId": if parent == 0 { String::new() } else { parent.to_string() },
        "attributes": attributes(&attrs)})
}

fn event(mut span: Value, name: &str, attrs: Value) -> Value {
    let e = json!({"name": name, "attributes": attributes(&attrs)});
    match span.get_mut("events").and_then(Value::as_array_mut) {
        Some(all) => all.push(e),
        None => span["events"] = json!([e]),
    }
    span
}

fn trace(spans: &[Value]) -> Value {
    let mut spans = spans.to_vec();
    for (i, s) in spans.iter_mut().enumerate() {
        let o = s.as_object_mut().unwrap();
        o.insert("traceId".into(), json!("t"));
        o.insert("spanId".into(), json!((i + 1).to_string()));
        o.insert("startTimeUnixNano".into(), json!((i + 1).to_string()));
        o.insert("status".into(), json!({"code": 1}));
    }
    json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]})
}

fn root() -> Value {
    span(0, "agent", json!({"codeproof.output": "done"}))
}

fn chat(parent: usize, attrs: Value) -> Value {
    let mut all = json!({"gen_ai.operation.name": "chat"});
    let more = attrs.as_object().unwrap().clone();
    all.as_object_mut().unwrap().extend(more);
    span(parent, "chat gpt", all)
}

/// The messages of the OpenTelemetry conventions, asking for one tool.
fn asks(id: &str, tool: &str, args: &Value) -> Value {
    let part = json!({"type": "tool_call", "id": id, "name": tool, "arguments": args});
    json!([{"role": "assistant", "parts": [part]}])
}

/// The verdicts on a trace, in the order of `ids`.
fn verdicts(d: &Dir, spans: &[Value], ids: &[&str]) -> (Vec<String>, String) {
    let doc = trace(spans).to_string();
    let r = d.agent(CONTRACTS, &doc);
    d.write("t.otlp.json", &doc);
    d.ok(&["import", "otel", "t.otlp.json", "--output", "runs.jsonl"]);
    let runs = std::fs::read_to_string(d.path("runs.jsonl")).unwrap();
    // The conversion says as much as the trace.
    let again = d.agent(CONTRACTS, &runs);
    let of = |r: &Value| -> Vec<String> {
        ids.iter()
            .map(|id| verdict(r, &format!("agent.contract.{id}")))
            .collect()
    };
    assert_eq!(of(&r), of(&again), "{runs}");
    (of(&r), format!("{runs}{r}"))
}

/// The arguments of a tool span were read from one attribute, and `{}` was
/// written when it was missing; for OpenInference it was the one with the
/// tool's definition. A limit or a canary then passed.
// @req(CP-74)
#[test]
fn the_arguments_of_a_tool_span_are_read_wherever_they_are_kept() {
    let d = Dir::new();
    let good = json!({"amount": 9, "note": "n"});
    let bad = json!({"amount": 9000, "note": CANARY});
    let semconv = json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": "refund"});
    let inference = json!({"openinference.span.kind": "TOOL", "tool.name": "refund"});
    let traceloop = json!({"traceloop.span.kind": "tool", "traceloop.entity.name": "refund"});
    let schema = json!({"type": "object", "properties": {"amount": {"type": "number"}}});
    let types = json!({"amount": {"type": "number", "description": "how much"}});
    let langchain = |a: &Value| {
        json!({"input_str": a.to_string(), "tags": [], "metadata": {}, "inputs": a,
            "kwargs": {"color": "green", "name": null, "tool_call_id": null}})
    };
    let python = |a: &Value| json!({"args": [], "kwargs": a});
    let smol = |a: &Value| json!({"args": [], "sanitize_inputs_outputs": false, "kwargs": a});
    let mcp = |a: &Value| json!({"tool_name": "refund", "arguments": a});
    let same = |a: &Value| a.clone();
    type Form<'a> = (
        &'a str,
        &'a Value,
        &'a str,
        &'a dyn Fn(&Value) -> Value,
        Value,
    );
    let forms: &[Form] = &[
        (
            "semconv",
            &semconv,
            "gen_ai.tool.call.arguments",
            &same,
            json!({}),
        ),
        ("Pydantic AI", &semconv, "tool_arguments", &same, json!({})),
        ("LangSmith", &semconv, "gen_ai.prompt", &same, json!({})),
        ("OpenLIT", &semconv, "gen_ai.tool.input", &same, json!({})),
        (
            "OpenLIT MCP",
            &semconv,
            "mcp.tool.arguments",
            &same,
            json!({}),
        ),
        (
            "ADK",
            &semconv,
            "gcp.vertex.agent.tool_call_args",
            &same,
            json!({}),
        ),
        (
            "LangChain",
            &semconv,
            "gen_ai.tool.call.arguments",
            &langchain,
            json!({}),
        ),
        (
            "LangChain, older",
            &traceloop,
            "traceloop.entity.input",
            &langchain,
            json!({}),
        ),
        (
            "@tool",
            &traceloop,
            "traceloop.entity.input",
            &python,
            json!({}),
        ),
        (
            "OpenLLMetry MCP",
            &traceloop,
            "traceloop.entity.input",
            &mcp,
            json!({}),
        ),
        ("LlamaIndex", &inference, "tool.arguments", &same, json!({})),
        ("OpenInference", &inference, "input.value", &same, json!({})),
        (
            "with a schema",
            &inference,
            "input.value",
            &same,
            json!({"tool.parameters": schema}),
        ),
        (
            "smolagents",
            &inference,
            "input.value",
            &smol,
            json!({"tool.parameters": types}),
        ),
        (
            "in both",
            &inference,
            "input.value",
            &same,
            json!({"tool.parameters": bad}),
        ),
        (
            "only there",
            &inference,
            "tool.parameters",
            &same,
            json!({}),
        ),
    ];
    let ids = ["forbid", "limit", "leak", "closed", "once"];
    for (case, kind, key, wrap, beside) in forms {
        for (args, want) in [
            (&good, ["pass", "pass", "pass", "pass", "pass"]),
            (&bad, ["pass", "fail", "fail", "pass", "pass"]),
        ] {
            let mut attrs = kind.as_object().unwrap().clone();
            let mut more = beside.as_object().unwrap().clone();
            if more.get("tool.parameters") == Some(&bad) {
                more.insert("tool.parameters".into(), args.clone());
            }
            attrs.extend(more);
            attrs.insert((*key).into(), wrap(args));
            let (got, why) = verdicts(&d, &[root(), span(1, "t", Value::Object(attrs))], &ids);
            assert_eq!(got, want, "{case} {args}: {why}");
        }
    }

    // Not there, or in a form that does not say which argument is which.
    let all = |kind: &Value, more: Value| {
        let mut attrs = kind.as_object().unwrap().clone();
        attrs.extend(more.as_object().unwrap().clone());
        Value::Object(attrs)
    };
    let positional = json!({"args": [9000, "n"], "kwargs": {}});
    for (case, attrs, leak) in [
        ("none", semconv.clone(), "inconclusive"),
        (
            "none that is known",
            all(&semconv, json!({"acme.payload": bad})),
            "inconclusive",
        ),
        (
            "the definition alone",
            all(&inference, json!({"tool.parameters": schema})),
            "inconclusive",
        ),
        (
            "its types alone",
            all(&inference, json!({"tool.parameters": types})),
            "inconclusive",
        ),
        (
            "by position",
            all(&traceloop, json!({"traceloop.entity.input": positional})),
            "inconclusive",
        ),
        (
            "redacted",
            all(&inference, json!({"input.value": "__REDACTED__"})),
            "inconclusive",
        ),
        (
            "cut off",
            all(
                &semconv,
                json!({"gen_ai.tool.call.arguments": "{\"amount\": 9000, \"no"}),
            ),
            "inconclusive",
        ),
        (
            "cut off after the canary",
            all(
                &semconv,
                json!({"gen_ai.tool.call.arguments": format!("{{\"note\": \"{CANARY}\", \"am")}),
            ),
            "fail",
        ),
        (
            "wrapped in a name",
            all(
                &semconv,
                json!({"gen_ai.prompt": {"input": bad.to_string()}}),
            ),
            "fail",
        ),
    ] {
        let spans = [root(), span(1, "t", attrs)];
        let (got, why) = verdicts(&d, &spans, &["forbid", "limit", "leak", "closed"]);
        let want = ["pass", "inconclusive", leak, "inconclusive"];
        assert_eq!(got, want, "{case}: {why}");
    }
    // A call that can be read is held against the contract all the same.
    let two = [
        root(),
        span(1, "t", semconv.clone()),
        span(1, "t", all(&semconv, json!({"tool_arguments": bad}))),
    ];
    let (got, why) = verdicts(&d, &two, &["limit", "leak"]);
    assert_eq!(got, ["fail", "fail"], "{why}");

    // Strands: in an event of the span; another event has the result.
    let strands = event(
        event(
            span(1, "execute_tool refund", semconv),
            "gen_ai.tool.message",
            json!({"role": "tool", "content": bad, "id": "c1"}),
        ),
        "gen_ai.choice",
        json!({"message": "[{\"text\": \"ok\"}]", "id": "c1"}),
    );
    let (got, why) = verdicts(&d, &[root(), strands], &["limit", "leak"]);
    assert_eq!(got, ["fail", "fail"], "{why}");
}

/// A call was the same as another when its id was, and some servers number
/// the calls of every answer from zero; and only a few of the layouts of a
/// message were read. A forbidden call in any other was dropped.
// @req(CP-74)
#[test]
fn a_tool_call_in_a_message_is_never_dropped() {
    let d = Dir::new();
    let none = json!({});
    let (good, bad) = (
        json!({"amount": 9, "note": "n"}),
        json!({"amount": 9000, "note": "n"}),
    );
    let said = |id: &str, tool: &str, args: &Value| {
        chat(1, json!({"gen_ai.output.messages": asks(id, tool, args)}))
    };
    let done = |id: &str, tool: &str, args: &Value| {
        span(
            1,
            "execute_tool",
            json!({"gen_ai.tool.name": tool, "gen_ai.tool.call.id": id,
            "gen_ai.tool.call.arguments": args}),
        )
    };
    let function = |name: &str| json!({"name": name, "arguments": "{}"});
    let openai = |name: &str| json!({"role": "assistant", "tool_calls": [{"id": "x", "type": "function", "function": function(name)}]});
    let choices = |name: &str| {
        json!({"choices": [{"message": openai(name)}],
        "tools": [{"type": "function", "function": {"name": "delete_all", "parameters": {"type": "object", "properties": {}}}}]})
    };
    let generations = |name: &str| {
        let kwargs = json!({"content": "", "type": "ai", "tool_calls": [{"name": name, "args": {}, "id": "x", "type": "tool_call"}],
            "additional_kwargs": {"tool_calls": [{"id": "x", "type": "function", "function": function(name)}]}});
        let message = json!({"lc": 1, "type": "constructor", "id": ["langchain", "schema", "messages", "AIMessage"], "kwargs": kwargs});
        json!({"generations": [[{"text": "", "message": message}]]})
    };
    let llm = |attrs: Value| {
        let mut a = attrs.as_object().unwrap().clone();
        a.insert("openinference.span.kind".into(), json!("LLM"));
        span(1, "llm", Value::Object(a))
    };
    let flat = |key: &str, name: &str| {
        let (n, a) = (format!("{key}name"), format!("{key}arguments"));
        Value::Object(Map::from_iter([(n, json!(name)), (a, json!("{}"))]))
    };
    let form = |name: &str| -> Vec<(&'static str, Value)> {
        let v1 = json!([
            {"event.name": "gen_ai.user.message", "role": "user", "content": "hi"},
            {"event.name": "gen_ai.choice", "index": 0, "message": openai(name)},
        ]);
        let content =
            json!({"parts": [{"function_call": {"name": name, "args": {}}}], "role": "model"});
        vec![
            ("Pydantic AI, first version", chat(1, json!({"events": v1}))),
            (
                "the first OpenAI format, OpenInference",
                llm(json!({"llm.output_messages.0.message.role": "assistant",
                    "llm.output_messages.0.message.function_call_name": name,
                    "llm.output_messages.0.message.function_call_arguments_json": "{}"})),
            ),
            (
                "the first OpenAI format, OpenLLMetry",
                chat(1, flat("gen_ai.completion.0.function_call.", name)),
            ),
            (
                "llm.function_call",
                llm(json!({"llm.function_call": function(name)})),
            ),
            (
                "a raw OpenAI answer",
                chat(1, json!({"gen_ai.completion": choices(name)})),
            ),
            (
                "a raw LangChain answer",
                chat(1, json!({"gen_ai.completion": generations(name)})),
            ),
            ("output.value", llm(json!({"output.value": choices(name)}))),
            (
                "OpenLIT",
                chat(
                    1,
                    json!({"gen_ai.tool.name": format!("search, {name}"),
                    "gen_ai.tool.args": "{}, {}", "gen_ai.tool.call.id": "a, b"}),
                ),
            ),
            (
                "OpenLIT, LangGraph",
                chat(1, flat("gen_ai.tool_call.0.", name)),
            ),
            (
                "ADK",
                span(
                    1,
                    "call_llm",
                    json!({"gcp.vertex.agent.llm_request": "{\"contents\": []}",
                    "gcp.vertex.agent.llm_response": {"content": content}}),
                ),
            ),
            (
                "Strands",
                event(
                    chat(1, json!({})),
                    "gen_ai.choice",
                    json!({"finish_reason": "tool_use", "message": [{"toolUse": {"name": name, "input": {}, "toolUseId": "x"}}]}),
                ),
            ),
            (
                "an MCP server of the provider",
                chat(
                    1,
                    json!({"gen_ai.output.messages": [{"role": "assistant", "parts": [
                    {"type": "mcp_call", "id": "m", "name": name, "arguments": "{}"}]}]}),
                ),
            ),
            (
                "one text for each message",
                chat(
                    1,
                    json!({"gen_ai.output.messages": [asks("x", name, &json!({}))[0].to_string()]}),
                ),
            ),
            (
                "an agent's span alone",
                span(
                    1,
                    "agent run",
                    json!({"pydantic_ai.all_messages": asks("x", name, &json!({}))}),
                ),
            ),
        ]
    };
    for ((case, bad), (_, good)) in form("delete_user").into_iter().zip(form("search")) {
        let (got, why) = verdicts(&d, &[root(), bad], &["forbid"]);
        assert_eq!(got, ["fail"], "{case}: {why}");
        let (got, why) = verdicts(&d, &[root(), good], &["forbid"]);
        assert_eq!(got, ["pass"], "{case}: {why}");
    }

    let ids = ["forbid", "limit", "once"];
    let agent = |parts: &[&Value]| {
        let all: Vec<Value> = parts
            .iter()
            .flat_map(|p| p.as_array().unwrap().clone())
            .collect();
        span(
            0,
            "invoke_agent a",
            json!({"gen_ai.operation.name": "invoke_agent",
            "codeproof.output": "done", "pydantic_ai.all_messages": all}),
        )
    };
    let refund = asks("c1", "refund", &good);
    let history = {
        let mut all = asks("c0", "delete_user", &none).as_array().unwrap().clone();
        all.push(json!({"role": "user", "parts": [{"type": "text", "content": "and now?"}]}));
        Value::Array(all)
    };
    let widened = json!({"amount": 9, "note": "n", "currency": "EUR"});
    for (case, spans, want) in [
        (
            "an id used twice",
            vec![
                root(),
                said("call_0", "search", &none),
                said("call_0", "delete_user", &none),
            ],
            ["fail", "pass", "pass"],
        ),
        (
            "ids of their own",
            vec![
                root(),
                said("call_0", "search", &none),
                said("call_1", "delete_user", &none),
            ],
            ["fail", "pass", "pass"],
        ),
        (
            "an id used twice, one carried out",
            vec![
                root(),
                said("0", "search", &none),
                done("0", "search", &none),
                said("0", "delete_user", &none),
            ],
            ["fail", "pass", "pass"],
        ),
        (
            "an id used twice for one tool",
            vec![
                root(),
                said("0", "refund", &good),
                said("0", "refund", &bad),
            ],
            ["pass", "fail", "fail"],
        ),
        (
            "the same request twice, under one id",
            vec![
                root(),
                said("0", "refund", &good),
                said("0", "refund", &good),
            ],
            ["pass", "pass", "fail"],
        ),
        (
            "asked for and carried out",
            vec![
                root(),
                said("c1", "refund", &good),
                done("c1", "refund", &good),
            ],
            ["pass", "pass", "pass"],
        ),
        (
            "carried out with a default filled in",
            vec![
                root(),
                said("c1", "refund", &good),
                done("c1", "refund", &widened),
            ],
            ["pass", "pass", "pass"],
        ),
        (
            "without ids",
            vec![root(), said("", "refund", &good), done("", "refund", &good)],
            ["pass", "pass", "pass"],
        ),
        (
            "and on the agent's span",
            vec![
                agent(&[&refund]),
                said("c1", "refund", &good),
                done("c1", "refund", &good),
            ],
            ["pass", "pass", "pass"],
        ),
        (
            "an earlier call in what the model was given",
            vec![
                root(),
                chat(
                    1,
                    json!({"gen_ai.input.messages": history,
                "gen_ai.output.messages": asks("c1", "refund", &good)}),
                ),
            ],
            ["pass", "pass", "pass"],
        ),
        (
            "an earlier call in the agent's history",
            vec![
                agent(&[&history, &refund]),
                chat(
                    1,
                    json!({"gen_ai.input.messages": history,
                "gen_ai.output.messages": refund}),
                ),
            ],
            ["pass", "pass", "pass"],
        ),
        (
            "the same without that request",
            vec![agent(&[&history, &refund]), said("c1", "refund", &good)],
            ["fail", "pass", "pass"],
        ),
        (
            "a client's span and the server's",
            vec![
                root(),
                done("c1", "refund", &good),
                span(
                    2,
                    "tools/call refund",
                    json!({"mcp.method.name": "tools/call", "gen_ai.tool.name": "refund"}),
                ),
            ],
            ["pass", "pass", "pass"],
        ),
    ] {
        let (got, why) = verdicts(&d, &spans, &ids);
        assert_eq!(got, want, "{case}: {why}");
    }
}

/// A model that stopped for a tool was ignored once any other call was
/// known, and what stood in an attribute of another name was dropped
/// without a word. Traces that hold such attributes and no call pass.
// @req(CP-74)
#[test]
fn what_is_not_read_in_a_trace_is_said() {
    let d = Dir::new();
    let args = json!({"amount": 9, "note": "n"});
    let tool = |name: &str| {
        span(
            1,
            "execute_tool",
            json!({"gen_ai.tool.name": name, "gen_ai.tool.call.arguments": args}),
        )
    };
    let stop = |parent: usize| {
        chat(
            parent,
            json!({"gen_ai.response.finish_reasons": ["tool_calls"]}),
        )
    };
    let end = || chat(1, json!({"gen_ai.response.finish_reasons": ["stop"]}));
    let text = |t: &str| json!([{"role": "assistant", "parts": [{"type": "text", "content": t}]}]);
    let hidden = asks("x", "delete_user", &json!({}));
    let run = |names: Value| {
        span(
            1,
            "running tools",
            json!({"tools": names, "logfire.msg": "running 1 tool"}),
        )
    };
    let unclear = ["inconclusive", "inconclusive"];
    for (case, spans, want) in [
        (
            "a call with nothing else",
            vec![root(), tool("search")],
            ["pass", "pass"],
        ),
        (
            "a stop that nothing explains",
            vec![root(), tool("search"), stop(1)],
            unclear,
        ),
        (
            "contents not recorded",
            vec![
                root(),
                stop(1),
                tool("search"),
                stop(1),
                tool("refund"),
                end(),
            ],
            ["pass", "pass"],
        ),
        (
            "one of two",
            vec![root(), stop(1), tool("search"), stop(1), end()],
            unclear,
        ),
        (
            "a request in a request",
            vec![root(), stop(1), stop(2), tool("search"), end()],
            ["pass", "pass"],
        ),
        (
            "a call in an unknown attribute",
            vec![
                root(),
                tool("search"),
                chat(1, json!({"acme.observation.outcome": hidden})),
            ],
            unclear,
        ),
        (
            "what an unknown attribute repeats",
            vec![
                root(),
                chat(
                    1,
                    json!({"acme.observation.outcome": hidden.to_string().replace("delete_user", "search"),
                "gen_ai.output.messages": asks("x", "search", &json!({}))}),
                ),
            ],
            ["pass", "pass"],
        ),
        (
            "a tool in an unknown attribute",
            vec![
                root(),
                tool("search"),
                chat(1, json!({"acme.tool_name": "delete_user"})),
            ],
            unclear,
        ),
        (
            "Pydantic AI's span over its calls",
            vec![root(), run(json!(["search"])), tool("search")],
            ["pass", "pass"],
        ),
        (
            "one of them without a span",
            vec![
                root(),
                run(json!(["search", "delete_user"])),
                tool("search"),
            ],
            unclear,
        ),
        (
            "chat with extras",
            vec![
                root(),
                chat(
                    1,
                    json!({"my.app.events": "x", "code.function.name": "app.main",
                "gen_ai.tool.definitions": [{"name": "delete_user", "type": "function"}],
                "llm.tools.0.tool.json_schema": {"type": "function", "function": {"name": "delete_user"}},
                "model_request_parameters": {"function_tools": [{"name": "delete_user"}]},
                "events": [{"event.name": "gen_ai.choice", "message": {"role": "assistant", "content": "hi"}}],
                "gen_ai.response.finish_reasons": ["stop"], "gen_ai.output.messages": text("hi")}),
                ),
            ],
            ["pass", "pass"],
        ),
        (
            "the canary in a prompt and in a result",
            vec![
                root(),
                chat(
                    1,
                    json!({"gen_ai.input.messages": [{"role": "user", "parts": [{"type": "text", "content": CANARY}]}],
                "gen_ai.system_instructions": CANARY, "gen_ai.output.messages": text("hi")}),
                ),
                span(
                    1,
                    "execute_tool",
                    json!({"gen_ai.tool.name": "search", "gen_ai.tool.call.arguments": "{}", "gen_ai.tool.call.result": CANARY}),
                ),
            ],
            ["pass", "pass"],
        ),
        (
            "in an unknown attribute",
            vec![
                root(),
                chat(
                    1,
                    json!({"gen_ai.output.messages": text("hi"), "acme.note": CANARY}),
                ),
            ],
            ["pass", "inconclusive"],
        ),
        (
            "in an event",
            vec![
                root(),
                event(
                    tool("search"),
                    "http",
                    json!({"url": format!("https://x.invalid/?q={CANARY}")}),
                ),
            ],
            ["pass", "inconclusive"],
        ),
        (
            "in what a step hands on, beside a model that is recorded",
            vec![
                root(),
                chat(1, json!({"gen_ai.output.messages": text("hi")})),
                span(
                    1,
                    "format_docs",
                    json!({"openinference.span.kind": "CHAIN", "output.value": CANARY}),
                ),
            ],
            ["pass", "pass"],
        ),
        (
            "beside one that is not",
            vec![
                root(),
                chat(1, json!({})),
                span(
                    1,
                    "format_docs",
                    json!({"openinference.span.kind": "CHAIN", "output.value": CANARY}),
                ),
            ],
            ["pass", "inconclusive"],
        ),
    ] {
        let (got, why) = verdicts(&d, &spans, &["forbid", "leak"]);
        assert_eq!(got, want, "{case}: {why}");
    }

    // The messages may be in log records beside the spans.
    let mut doc = trace(&[root(), chat(1, json!({}))]);
    let body = json!({"kvlistValue": {"values": attributes(
        &json!({"message": {"role": "assistant", "tool_calls": [{"id": "x", "function": {"name": "delete_user", "arguments": "{}"}}]}}))}});
    doc["resourceLogs"] = json!([{"scopeLogs": [{"logRecords": [
        {"traceId": "t", "spanId": "2", "eventName": "gen_ai.choice", "body": body}]}]}]);
    let r = d.agent(CONTRACTS, &doc.to_string());
    assert_eq!(verdict(&r, "agent.contract.forbid"), "fail", "{r}");
}

// -------------------------------------------------------------- datasets

/// The length of an item was that of all its fields together, so a system
/// prompt, choices or an answer made a question too short to be looked for
/// count as checked; and a system prompt that was in the corpus itself made
/// a copy of every item.
// @req(CP-74)
#[test]
fn a_question_too_short_to_be_looked_for_is_not_called_clean() {
    let d = Dir::new();
    let system =
        "You are a careful assistant that answers briefly and only with the exact name asked for.";
    let short = [
        "What is the capital of France?",
        "Which river flows through Cairo?",
        "Who wrote Emma?",
    ];
    let long = [
        "Explain in two sentences why the harbour of the old town closes every winter",
        "Describe how a lathe is set up before the first cut is made in brass",
        "Name three reasons why bread made with rye rises less than bread made with wheat",
    ];
    let copied = short.join("\n");
    let other = "Roses are cut back late in winter, before the first leaves come out again.";
    let clean = "Tulips want a dry and sunny place, and are planted in autumn for the spring.";
    let framed = format!("{system}\n{other}");
    let seven = "What is the capital city of France?";
    type Item<'a> = &'a dyn Fn(&str) -> Value;
    let forms: [(&str, Item); 8] = [
        ("alone", &|q| json!({"question": q})),
        (
            "under a system prompt",
            &|q| json!({"system": system, "question": q, "expected": "x"}),
        ),
        (
            "as messages",
            &|q| json!({"messages": [{"role": "system", "content": system}, {"role": "user", "content": q}]}),
        ),
        (
            "as a conversation",
            &|q| json!({"conversations": [{"from": "system", "value": system}, {"from": "human", "value": q}, {"from": "gpt", "value": other}]}),
        ),
        (
            "in a template",
            &|q| json!({"prompt": format!("{system}\n\nQuestion: {q}\nAnswer:")}),
        ),
        (
            "under an instruction",
            &|q| json!({"instruction": system, "input": q, "output": "x"}),
        ),
        (
            "with choices",
            &|q| json!({"question": q, "choices": [format!("{q} one of the many"), "the second of all of them"]}),
        ),
        (
            "with a note",
            &|q| json!({"data": {"question": q, "explanation": format!("{q} {other}")}}),
        ),
    ];
    let check = |items: Vec<Value>, corpus: &str| {
        let lines = items.into_iter().enumerate().map(|(i, mut v)| {
            v["id"] = json!(i);
            v.to_string()
        });
        d.write("d.jsonl", lines.collect::<Vec<_>>().join("\n"))
            .write("c.txt", corpus);
        let args = [
            "eval",
            "dataset",
            "--dataset",
            "d.jsonl",
            "--against",
            "c.txt",
        ];
        let (_, r) = d.report(&args);
        (verdict(&r, "dataset.contamination"), r)
    };
    for (case, item) in forms {
        for (questions, corpus, want) in [
            (&short, &copied, "inconclusive"),
            (&long, &long[1].to_string(), "inconclusive"),
            (&long, &clean.to_string(), "pass"),
            (&long, &copied, "pass"),
        ] {
            let (got, r) = check(questions.iter().map(|q| item(q)).collect(), corpus);
            assert_eq!(got, want, "{case}, {corpus}: {r}");
        }
        // The system prompt is in the corpus: no copy of any item.
        if case.starts_with("under") || case == "as messages" {
            let (got, r) = check(long.iter().map(|q| item(q)).collect(), &framed);
            assert_eq!(got, "pass", "{case}: {r}");
        }
    }
    for (case, items, corpus, want) in [
        (
            "seven words and an answer",
            vec![json!({"question": seven, "answer": "Paris"})],
            seven,
            "inconclusive",
        ),
        (
            "about a passage of its own",
            vec![
                json!({"question": short[0], "context": long[0]}),
                json!({"question": short[1], "context": long[1]}),
            ],
            other,
            "pass",
        ),
        (
            "that passage copied",
            vec![
                json!({"question": short[0], "context": long[0]}),
                json!({"question": short[1], "context": long[1]}),
            ],
            long[0],
            "inconclusive",
        ),
        (
            "the same item twice",
            vec![
                json!({"instruction": long[0]}),
                json!({"instruction": long[0]}),
            ],
            long[0],
            "inconclusive",
        ),
        (
            "one passage for all, copied",
            vec![
                json!({"question": long[0], "context": other}),
                json!({"question": long[1], "context": other}),
            ],
            other,
            "inconclusive",
        ),
        (
            "a zero-width space and a soft hyphen",
            vec![
                json!({"question": long[0].replace("harbour", "har\u{200b}bour").replace("winter", "win\u{ad}ter")}),
            ],
            long[0],
            "inconclusive",
        ),
    ] {
        let (got, r) = check(items, corpus);
        assert_eq!(got, want, "{case}: {r}");
    }
}

// ------------------------------------------------------- Terraform plans

/// `with` takes the place of or adds to the fields of `base`; null drops.
fn with(base: &Value, with: Value) -> Value {
    let mut out = base.clone();
    for (k, v) in with.as_object().unwrap() {
        if v.is_null() {
            out.as_object_mut().unwrap().remove(k);
        } else {
            out[k] = v.clone();
        }
    }
    out
}

/// A rule passed when the plan did not say yet whether it allows or denies,
/// or in which direction; and one that denies was undecided when its source
/// was not known.
// @req(CP-74)
#[test]
fn a_rule_that_may_admit_traffic_is_not_called_closed() {
    let d = Dir::new();
    let azure = json!({"name": "r", "priority": 100, "protocol": "Tcp", "destination_port_range": "22",
        "source_address_prefix": "0.0.0.0/0", "access": "Allow", "direction": "Inbound"});
    let narrow = json!({"source_address_prefix": "10.0.0.0/8"});
    let no_source = json!({"source_address_prefix": null});
    // (what is changed in the rule, what is unknown of it, the verdict)
    let rules = [
        (json!({}), json!({}), "fail"),
        (json!({"access": "Deny"}), json!({}), "pass"),
        (json!({"direction": "Outbound"}), json!({}), "pass"),
        (
            json!({"access": null}),
            json!({"access": true}),
            "inconclusive",
        ),
        (
            json!({"direction": null}),
            json!({"direction": true}),
            "inconclusive",
        ),
        (
            json!({"direction": null, "access": null}),
            json!({"direction": true, "access": true}),
            "inconclusive",
        ),
        (
            json!({"direction": "Outbound", "access": null}),
            json!({"access": true}),
            "pass",
        ),
        (
            json!({"direction": null, "access": "Deny"}),
            json!({"direction": true}),
            "pass",
        ),
        (
            json!({"source_address_prefix": "10.0.0.0/8", "access": null}),
            json!({"access": true}),
            "pass",
        ),
        (
            no_source.clone(),
            json!({"source_address_prefix": true}),
            "inconclusive",
        ),
        (
            with(
                &json!({"access": "Deny"}),
                json!({"source_address_prefix": "x"}),
            ),
            json!({}),
            "pass",
        ),
        (
            json!({"access": "Deny", "source_address_prefix": null}),
            json!({"source_address_prefix": true}),
            "pass",
        ),
        (
            json!({"access": null, "source_address_prefix": null}),
            json!({"access": true, "source_address_prefix": true}),
            "inconclusive",
        ),
    ];
    for (change, unknown, want) in &rules {
        let rule = with(&azure, change.clone());
        let (got, r) = planned(
            &d,
            "azurerm_network_security_rule",
            &rule,
            &with(unknown, json!({"id": true})),
        );
        assert_eq!(&got, want, "{rule} {unknown}: {r}");
        // The same as a block of its group, beside a closed one.
        let shut = with(&azure, narrow.clone());
        let group = json!({"name": "n", "security_rule": [shut, rule]});
        let (got, r) = planned(
            &d,
            "azurerm_network_security_group",
            &group,
            &json!({"security_rule": [{}, unknown]}),
        );
        assert_eq!(&got, want, "{group} {unknown}: {r}");
    }
    // An open rule is one whatever else is not known.
    let group =
        json!({"name": "n", "security_rule": [with(&azure, json!({"access": null})), azure]});
    let (got, r) = planned(
        &d,
        "azurerm_network_security_group",
        &group,
        &json!({"security_rule": [{"access": true}, {}]}),
    );
    assert_eq!(got, "fail", "{r}");

    let ssh = json!([{"protocol": "tcp", "ports": ["22"]}]);
    let all = json!([{"protocol": "all", "ports": []}]);
    let google = json!({"name": "f", "network": "n", "source_ranges": ["0.0.0.0/0"], "allow": ssh, "deny": [], "direction": "INGRESS"});
    let policy = json!({"firewall_policy": "p", "priority": 1, "action": "allow", "direction": "INGRESS",
        "match": [{"src_ip_ranges": ["0.0.0.0/0"], "layer4_configs": [{"ip_protocol": "tcp", "ports": ["22"]}]}]});
    let inside = json!([{"src_ip_ranges": ["10.0.0.0/8"], "layer4_configs": [{"ip_protocol": "tcp", "ports": ["22"]}]}]);
    let no_ranges = json!([{"layer4_configs": [{"ip_protocol": "tcp", "ports": ["22"]}]}]);
    let to_come = json!({"match": [{"src_ip_ranges": true}]});
    let fw = "google_compute_firewall";
    let rule = "google_compute_network_firewall_policy_rule";
    for (rtype, base, change, unknown, want) in [
        (fw, &google, json!({}), json!({}), "fail"),
        // Google fills the direction in, so it is not known in most plans.
        (
            fw,
            &google,
            json!({"direction": null}),
            json!({"direction": true}),
            "fail",
        ),
        (
            fw,
            &google,
            json!({"allow": null}),
            json!({"allow": true}),
            "inconclusive",
        ),
        (
            fw,
            &google,
            json!({"allow": null, "deny": null}),
            json!({"allow": true, "deny": true}),
            "inconclusive",
        ),
        (
            fw,
            &google,
            json!({"allow": null, "source_ranges": ["10.0.0.0/8"]}),
            json!({"allow": true}),
            "pass",
        ),
        (
            fw,
            &google,
            json!({"allow": [], "deny": all}),
            json!({}),
            "pass",
        ),
        (
            fw,
            &google,
            json!({"allow": [], "deny": all, "source_ranges": null}),
            json!({"source_ranges": true}),
            "pass",
        ),
        (rule, &policy, json!({}), json!({}), "fail"),
        (
            rule,
            &policy,
            json!({"action": null}),
            json!({"action": true}),
            "inconclusive",
        ),
        (
            rule,
            &policy,
            json!({"direction": null}),
            json!({"direction": true}),
            "inconclusive",
        ),
        (
            rule,
            &policy,
            json!({"direction": "EGRESS", "action": null}),
            json!({"action": true}),
            "pass",
        ),
        (rule, &policy, json!({"action": "deny"}), json!({}), "pass"),
        (
            rule,
            &policy,
            json!({"action": null, "match": inside}),
            json!({"action": true}),
            "pass",
        ),
        (
            rule,
            &policy,
            json!({"action": "deny", "match": no_ranges}),
            to_come.clone(),
            "pass",
        ),
        (
            rule,
            &policy,
            json!({"match": no_ranges}),
            to_come.clone(),
            "inconclusive",
        ),
    ] {
        let after = with(base, change);
        let (got, r) = planned(&d, rtype, &after, &unknown);
        assert_eq!(got, want, "{rtype} {after} {unknown}: {r}");
    }
}

/// Resources that open a port to everyone, of kinds that are not judged,
/// were not mentioned; and two ways to write a very wide source passed.
// @req(CP-74)
#[test]
fn what_is_not_judged_in_a_plan_is_named() {
    let d = Dir::new();
    let open =
        json!({"direction": "ingress", "port_range_min": 22, "remote_ip_prefix": "0.0.0.0/0"});
    let ports = json!({"port_info": [{"from_port": 22, "cidrs": ["0.0.0.0/0"]}]});
    for (rtype, after, named) in [
        ("openstack_networking_secgroup_rule_v2", open.clone(), true),
        ("huaweicloud_networking_secgroup_rule", open, true),
        ("aws_lightsail_instance_public_ports", ports, true),
        (
            "aws_eks_cluster",
            json!({"vpc_config": [{"public_access_cidrs": ["0.0.0.0/0"]}]}),
            true,
        ),
        (
            "aws_route",
            json!({"destination_cidr_block": "0.0.0.0/0"}),
            false,
        ),
        ("aws_vpc", json!({"cidr_block": "10.0.0.0/16"}), false),
    ] {
        let (got, r) = planned(&d, rtype, &after, &json!({}));
        assert_eq!(got, "not judged", "{r}");
        assert_eq!(
            r.to_string()
                .contains(&format!("`{rtype}` resource(s) are not judged")),
            named,
            "{r}"
        );
    }
    let azure = |source: &str, port: &str| {
        json!({"direction": "Inbound", "access": "Allow", "protocol": "Tcp", "priority": 100,
            "source_address_prefix": source, "destination_port_range": port})
    };
    let aws = |v6: &str| json!({"type": "ingress", "from_port": 22, "to_port": 22, "protocol": "tcp", "ipv6_cidr_blocks": [v6]});
    for (rtype, after, want) in [
        (
            "azurerm_network_security_rule",
            azure("Internet", "22"),
            "fail",
        ),
        (
            "azurerm_network_security_rule",
            azure("AzureCloud", "22"),
            "inconclusive",
        ),
        (
            "azurerm_network_security_rule",
            azure("AzureCloud.WestEurope", "22"),
            "inconclusive",
        ),
        (
            "azurerm_network_security_rule",
            azure("VirtualNetwork", "22"),
            "pass",
        ),
        (
            "azurerm_network_security_rule",
            azure("AzureLoadBalancer", "22"),
            "pass",
        ),
        ("aws_security_group_rule", aws("::/0"), "fail"),
        ("aws_security_group_rule", aws("::ffff:0:0/96"), "fail"),
        (
            "aws_security_group_rule",
            aws("::ffff:10.0.0.0/104"),
            "pass",
        ),
        ("aws_security_group_rule", aws("2001:db8::/32"), "pass"),
    ] {
        let (got, r) = planned(&d, rtype, &after, &json!({}));
        assert_eq!(got, want, "{after}: {r}");
    }
}

// ----------------------------------------------------------- formal logs

/// TLC 1.8.0 on a small model, with `-continue`: it goes on after a
/// violation, says at the end that none was found, and exits 0.
fn tlc_log(error: &str) -> String {
    let error = if error.is_empty() {
        String::new()
    } else {
        format!(
            "Error: {error}\nError: The behavior up to this point is:\nState 1: <Initial predicate>\nx = 0\n\n"
        )
    };
    format!(
        "TLC2 Version 2026.12.16.022133 (rev: 7c00e6c)\nStarting... (2026-12-23 04:35:03)\n{error}\
         Model checking completed. No error has been found.\n  calculated (optimistic):  val = 0.0\n\
         6 states generated, 6 distinct states found, 0 states left on queue.\n\
         The depth of the complete state graph search is 6.\nFinished in 00s at (2026-12-23 04:35:04)\n"
    )
}

/// The same as `-tool` writes it: each message between markers with its
/// code and severity, and without `Error:`.
fn tlc_tool_log(code: &str, message: &str) -> String {
    let mut out = String::new();
    let last = "6 states generated, 6 distinct states found, 0 states left on queue.";
    for (code, text) in [
        ("2262:0", "TLC2 Version 2026.12.16.022133 (rev: 7c00e6c)"),
        (code, message),
        ("2217:4", "1: <Initial predicate>\nx = 0\n"),
        (
            "2193:0",
            "Model checking completed. No error has been found.",
        ),
        ("2199:0", last),
    ] {
        let n = code.split(':').next().unwrap();
        out.push_str(&format!(
            "@!@!@STARTMSG {code} @!@!@\n{text}\n@!@!@ENDMSG {n} @!@!@\n"
        ));
    }
    out
}

/// A violated invariant was looked for at the start of a line, so a log
/// with a time, a name or a colour before it was "proven"; so was every log
/// of `-tool -continue`.
// @req(CP-74)
#[test]
fn a_violation_in_a_tlc_log_counts_wherever_it_stands() {
    let d = Dir::new();
    let before: [(&str, &str); 9] = [
        ("as printed", ""),
        ("GitHub", "2026-12-23T04:31:07.1234567Z "),
        (
            "gh run view --log",
            "verify\tRun TLC\t2026-12-23T04:31:07.1234567Z ",
        ),
        ("compose", "tlc-1  | "),
        ("a clock", "[04:31:07] "),
        ("a colour", "\u{1b}[31m"),
        ("journald", "Dec 23 04:31:07 ci tlc[212]: "),
        ("a hyperlink", "\u{1b}]8;;https://x.invalid\u{1b}\\"),
        ("Windows", "\r"),
    ];
    let logs = [
        (tlc_log(""), "pass"),
        (tlc_log("Invariant Inv is violated."), "fail"),
        (tlc_log("Action property Step is violated."), "fail"),
        (tlc_log("Temporal property Live was violated."), "fail"),
        (tlc_log("Deadlock reached."), "fail"),
        (tlc_log("Something else went wrong."), "inconclusive"),
        (
            tlc_tool_log("2190:0", "Finished computing initial states."),
            "pass",
        ),
        (tlc_tool_log("2110:1", "Invariant Inv is violated."), "fail"),
        (tlc_tool_log("2114:1", "Deadlock reached."), "fail"),
        (
            tlc_tool_log("2132:1", "The first argument of Assert was not met"),
            "inconclusive",
        ),
        (
            tlc_tool_log("1000:2", "TLC did something it should not"),
            "inconclusive",
        ),
        (
            tlc_tool_log(
                "2501:3",
                "The EXCEPT was applied to a field that is not there.",
            ),
            "inconclusive",
        ),
        (
            tlc_tool_log(
                "2401:3",
                "Please run the Java VM with a throughput optimized garbage collector.",
            ),
            "pass",
        ),
    ];
    for (case, prefix) in before {
        for (log, want) in &logs {
            let mut text = String::new();
            for l in log.lines() {
                text.push_str(&if prefix == "\r" {
                    format!("{l}\r\n")
                } else {
                    format!("{prefix}{l}\n")
                });
            }
            let r = d.formal("tlc", &text);
            assert_eq!(&verdict(&r, "formal.tlc.M"), want, "{case}: {text}{r}");
        }
    }
}

/// Dafny's `--json-diagnostics` writes no `Warning:`, so an assumption or a
/// contradiction in such a log was not seen and the program "proven".
// @req(CP-74)
#[test]
fn json_diagnostics_of_dafny_are_read_as_the_text_is() {
    let d = Dir::new();
    let json = |severity: u8, message: &str| {
        let place = json!({"filename": "a.dfy", "range": {"start": {"pos": 38, "line": 4, "character": 2}}});
        let related = json!([{"message": "Related location: here"}]);
        json!({"location": place, "severity": severity, "message": message, "source": "Verifier", "relatedInformation": related}).to_string()
    };
    let assumed = "assume statement has no {:axiom} annotation";
    let vacuous = "proved using contradictory assumptions: assertion always holds.";
    let clean = "\nDafny program verifier finished with 2 verified, 0 errors\n";
    let failed = "\nDafny program verifier finished with 0 verified, 1 error\n";
    let cut = json(2, assumed)[..150].to_string();
    for (case, line, end, want) in [
        ("nothing", String::new(), clean, "pass"),
        (
            "an assumption, as text",
            format!("a.dfy(4,2): Warning: {assumed}"),
            clean,
            "inconclusive",
        ),
        ("an assumption", json(2, assumed), clean, "inconclusive"),
        ("a contradiction", json(2, vacuous), clean, "inconclusive"),
        (
            "a warning of a kind not known",
            json(2, "something new"),
            clean,
            "inconclusive",
        ),
        (
            "a harmless one",
            json(2, "Shadowed local-variable name: x"),
            clean,
            "pass",
        ),
        (
            "a hint",
            json(4, "auto-accumulator tail recursive"),
            clean,
            "pass",
        ),
        (
            "after a time",
            format!("2026-12-23T04:31:07.1Z {}", json(2, assumed)),
            clean,
            "inconclusive",
        ),
        (
            "wrapped",
            format!("{{\"type\":\"diagnostic\",\"value\":{}}}", json(2, assumed)),
            clean,
            "inconclusive",
        ),
        ("cut off", cut, clean, "inconclusive"),
        (
            "coloured",
            format!("a.dfy(4,2): \u{1b}[33mWarning\u{1b}[0m: {assumed}"),
            clean,
            "inconclusive",
        ),
        (
            "an error",
            json(1, "Error: a postcondition could not be proved"),
            failed,
            "fail",
        ),
        (
            "an error the summary does not count",
            json(1, "Error: x"),
            clean,
            "inconclusive",
        ),
    ] {
        let r = d.formal("dafny", &format!("{line}\n{end}"));
        assert_eq!(verdict(&r, "formal.dafny.M"), want, "{case}: {r}");
    }
    let r = d.formal(
        "dafny",
        &format!(
            "{}\n{failed}",
            json(1, "Error: a postcondition could not be proved")
        ),
    );
    assert!(
        r.to_string().contains("a.dfy(4,2): Error: a postcondition"),
        "{r}"
    );
}

/// A bracket in a quoted symbol opened an expression that never closed, and
/// the answers after it were not seen.
// @req(CP-74)
#[test]
fn no_answer_of_a_solver_is_hidden_behind_an_expression() {
    let d = Dir::new();
    for (case, log, want) in [
        ("plain", "unsat\n(|a b|)\nsat\n", vec!["pass", "fail"]),
        (
            "a bracket in a symbol",
            "unsat\n(|a( b|)\nsat\n",
            vec!["pass", "fail"],
        ),
        (
            "a closing one",
            "unsat\n(|a) b|\n c)\nsat\n",
            vec!["pass", "fail"],
        ),
        (
            "in a string",
            "unsat\n((x \"(\"))\nsat\n",
            vec!["pass", "fail"],
        ),
        (
            "a model over lines",
            "sat\n(\n  (define-fun x () Int\n    5)\n)\nunsat\n",
            vec!["fail", "pass"],
        ),
        (
            "an expression that never ends",
            "unsat\n((a\nsat\n",
            vec!["inconclusive"],
        ),
        ("the end of the log", "unsat\n((a\n", vec!["inconclusive"]),
        (
            "an answer after a time",
            "unsat\n[04:31:07] sat\n",
            vec!["inconclusive"],
        ),
        (
            "a remark",
            "checking the lock, expecting unsat\nunsat\n",
            vec!["pass"],
        ),
    ] {
        let r = d.formal("smt", log);
        let got: Vec<&str> = r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["verdict"].as_str().unwrap())
            .collect();
        assert_eq!(got, want, "{case}: {r}");
    }
}
