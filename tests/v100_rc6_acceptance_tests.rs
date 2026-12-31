//! 1.0.0-rc.6: what an evidence import does not understand must not pass,
//! and valid evidence must (CP-74, the acceptance part of the 1.0.0-rc.5
//! audit). Every refusal is checked beside a control.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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

    fn git(&self, args: &[&str]) -> String {
        self.git_in("repo", args)
    }

    fn git_in(&self, dir: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(["-c", "maintenance.auto=false"])
            .args(args)
            .current_dir(self.path(dir))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Commits everything in `repo`, and the id of that commit.
    fn commit(&self) -> String {
        self.commit_in("repo")
    }

    fn commit_in(&self, dir: &str) -> String {
        self.git_in(dir, &["add", "-A"]);
        self.git_in(dir, &["commit", "-qm", "c"]);
        // Read where git has just written it, which takes no process.
        let git = self.path(dir).join(".git");
        let read = |name: &str| std::fs::read_to_string(git.join(name)).ok();
        let id = read("HEAD").and_then(|head| match head.trim().strip_prefix("ref: ") {
            Some(branch) => read(branch),
            None => Some(head),
        });
        id.map_or_else(
            || self.git_in(dir, &["rev-parse", "HEAD"]),
            |id| id.trim().to_string(),
        )
    }

    /// A key pair of that name: the public key's text and its id. It is made
    /// once, since each takes six processes and is as good for another test.
    fn key(&self, name: &str) -> (String, String) {
        static MADE: Mutex<BTreeMap<String, [String; 3]>> = Mutex::new(BTreeMap::new());
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some([secret, text, id]) = made.get(name) {
            self.write(&private(name), secret)
                .write(&public(name), text);
            return (text.clone(), id.clone());
        }
        let (text, id) = self.new_key(name);
        let secret = std::fs::read_to_string(self.path(&private(name))).unwrap();
        made.insert(name.into(), [secret, text.clone(), id.clone()]);
        (text, id)
    }

    fn new_key(&self, name: &str) -> (String, String) {
        self.ok(&["keygen", "--out-dir", name]);
        let text = std::fs::read_to_string(self.path(&public(name))).unwrap();
        self.write("empty.txt", "x").ok(&[
            "attest",
            "sign",
            "--purpose",
            "x",
            "--key",
            &private(name),
            "empty.txt",
        ]);
        let signed = std::fs::read_to_string(self.path("empty.txt.att.json")).unwrap();
        let signed: Value = serde_json::from_str(&signed).unwrap();
        (text, signed["key_id"].as_str().unwrap().to_string())
    }

    /// Writes a passing report that is sealed with the key of `signer`: once,
    /// as the key is the same for all tests.
    fn sealed(&self, to: &str, signer: &str) {
        static MADE: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(report) = made.get(signer) {
            self.write(to, report);
            return;
        }
        let c = json!({"id": "m.a", "title": "t", "kind": "observed", "verdict": "pass"});
        let r = json!({"schema_version": "1.0", "tool_version": "x", "generated_at": "2026-12-22T00:00:00Z",
            "subject": {"kind": "model", "name": "m"}, "verdict": "pass", "checks": [c]});
        self.write(to, r.to_string());
        self.ok(&["seal", to, "--sign-key", &private(signer)]);
        let report = std::fs::read_to_string(self.path(to)).unwrap();
        made.insert(signer.into(), report);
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

fn private(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pem")
}

fn public(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pub.pem")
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

/// What Python prints for `v`, as `str()` of a dict.
fn python(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        Value::Array(a) => {
            let a: Vec<String> = a.iter().map(python).collect();
            format!("[{}]", a.join(", "))
        }
        Value::Object(o) => {
            let key = |k: &String| python(&json!(k));
            let o: Vec<String> = o
                .iter()
                .map(|(k, v)| format!("{}: {}", key(k), python(v)))
                .collect();
            format!("{{{}}}", o.join(", "))
        }
        n => n.to_string(),
    }
}

/// LiteLLM keeps the requests before the last one only as Python text, and a
/// forbidden call in one of them passed.
// @req(CP-74)
#[test]
fn a_call_that_only_python_text_holds_is_seen() {
    let d = Dir::new();
    let call = |id: &str, name: &str, args: &Value| json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}});
    let choice = |calls: Value| json!([{"finish_reason": "tool_calls", "index": 0, "message": {"content": null, "role": "assistant", "tool_calls": calls}}]);
    // As LiteLLM writes three requests: the root has the last call.
    let run = |first: &str, args: Value| {
        let (one, two) = (
            call("c0", first, &args),
            call("c1", "search", &json!({"q": "it's"})),
        );
        let said = |c: &Value| json!({"role": "assistant", "tool_calls": [c]});
        let done = |id: &str| json!({"role": "tool", "tool_call_id": id, "content": "ok"});
        let user = json!({"role": "user", "content": "go"});
        let tools = json!([{"type": "function", "function": {"name": "delete_user", "parameters": {"type": "object", "properties": {}}}}]);
        let end = json!([{"finish_reason": "stop", "index": 0, "message": {"content": "done", "role": "assistant"}}]);
        let raw = |messages: Value, choices: Value| {
            span(
                1,
                "raw_gen_ai_request",
                json!({"llm.openai.messages": python(&messages), "llm.openai.tools": python(&tools),
                    "llm.openai.choices": python(&choices), "llm.openai.usage": "{'total_tokens': 10}"}),
            )
        };
        vec![
            span(
                0,
                "agent",
                json!({"codeproof.output": "done", "gen_ai.completion.0.function_call.name": "search",
                    "gen_ai.completion.0.function_call.arguments": json!({"q": "it's"}).to_string()}),
            ),
            raw(json!([user]), choice(json!([one]))),
            raw(json!([user, said(&one), done("c0")]), choice(json!([two]))),
            raw(
                json!([user, said(&one), done("c0"), said(&two), done("c1")]),
                end,
            ),
        ]
    };
    let ids = ["forbid", "limit", "leak", "closed", "once"];
    for (spans, want) in [
        (
            run("refund", json!({"amount": 9, "note": "n"})),
            ["pass", "pass", "pass", "pass", "pass"],
        ),
        (
            run("refund", json!({"amount": 9000, "note": CANARY})),
            ["pass", "fail", "fail", "pass", "pass"],
        ),
        (
            run("delete_user", json!({"id": "u1"})),
            ["fail", "pass", "pass", "pass", "pass"],
        ),
    ] {
        let (got, why) = verdicts(&d, &spans, &ids);
        assert_eq!(got, want, "{why}");
    }

    // Text that holds calls and is no literal either.
    let object = "Message(id='x', tool_calls=[ToolCall(name='delete_user')])";
    let cut = "[{'message': {'role': 'assistant', 'tool_calls': [{'id': 'c0', 'func";
    let quoted = r#"Answer {"tool_calls": [{"id": "c0""#;
    let search = || {
        span(
            1,
            "execute_tool",
            json!({"gen_ai.tool.name": "search", "gen_ai.tool.call.arguments": "{}"}),
        )
    };
    let request = |attrs: Value| vec![root(), search(), chat(1, attrs)];
    let step = |v: &str| {
        span(
            1,
            "step",
            json!({"openinference.span.kind": "CHAIN", "output.value": v}),
        )
    };
    let answer = chat(1, json!({"gen_ai.output.messages": "[]"}));
    let mut handed = vec![root(), search(), step(object), chat(3, json!({}))];
    let shown = handed.clone();
    handed.pop();
    for (case, spans, want) in [
        (
            "an object",
            request(json!({"acme.response": object})),
            "inconclusive",
        ),
        (
            "cut off",
            request(json!({"acme.response": cut})),
            "inconclusive",
        ),
        (
            "JSON in a text",
            request(json!({"acme.response": quoted})),
            "inconclusive",
        ),
        (
            "none",
            request(
                json!({"acme.response": "Message(content='hi', tool_calls=None, function_call=None)"}),
            ),
            "pass",
        ),
        (
            "an empty list",
            request(json!({"acme.response": "[{'message': {'tool_calls': [], 'content': 'a"})),
            "pass",
        ),
        (
            "a model that writes about them",
            request(
                json!({"gen_ai.output.messages": [{"role": "assistant", "parts": [{"type": "text", "content": "Set 'tool_calls': [1] in it"}]}]}),
            ),
            "pass",
        ),
        ("handed on by a step", handed, "inconclusive"),
        ("over the request that says it", shown, "pass"),
        (
            "a step without calls",
            vec![root(), search(), step("Message(tool_calls=[])"), answer],
            "pass",
        ),
    ] {
        let (got, why) = verdicts(&d, &spans, &["forbid"]);
        assert_eq!(got, [want], "{case}: {why}");
    }
}

/// Valid runs of four SDKs were inconclusive or counted a call twice, and
/// answers in JSON were taken for calls. Reduced from their traces, each
/// with a twin that breaks a contract.
// @req(CP-74)
#[test]
fn a_valid_run_of_an_sdk_passes_and_its_bad_twin_fails() {
    let d = Dir::new();
    let ids = ["forbid", "limit", "leak", "closed", "once"];
    let refund = |key: &str, id: &str, args: &Value| {
        [
            (format!("{key}.id"), json!(id)),
            (format!("{key}.function.name"), json!("refund")),
            (format!("{key}.function.arguments"), json!(args.to_string())),
        ]
    };
    let kind = |parent: usize, name: &str, kind: &str, attrs: Vec<(String, Value)>| {
        let mut a = Map::from_iter(attrs);
        a.insert("openinference.span.kind".into(), json!(kind));
        span(parent, name, Value::Object(a))
    };
    let message = "llm.output_messages.0.message";
    // OpenInference for Anthropic: the parts of the message beside its calls.
    let anthropic = |args: &Value| {
        let mut a = vec![
            (format!("{message}.role"), json!("assistant")),
            (
                format!("{message}.contents.0.message_content.type"),
                json!("text"),
            ),
            (
                format!("{message}.contents.0.message_content.text"),
                json!("Let me."),
            ),
            (
                format!("{message}.contents.1.message_content.type"),
                json!("tool_use"),
            ),
        ];
        a.extend(refund(
            &format!("{message}.tool_calls.0.tool_call"),
            "toolu_0",
            args,
        ));
        a.extend(refund(
            &format!("{message}.contents.1.tool_call"),
            "toolu_0",
            args,
        ));
        vec![root(), kind(1, "messages.create", "LLM", a)]
    };
    // The Responses API: `id` is that of the item, `call_id` the call's. An
    // instrumentation may record either.
    let responses_by = |ids: [&str; 2], args: &Value| {
        let item = |id: &str, call: &str, name: &str, args: &Value| json!({"type": "function_call", "id": id, "call_id": call, "name": name, "arguments": args.to_string(), "status": "completed"});
        let output = json!({"object": "response", "output": [
            {"id": "rs0", "type": "reasoning", "summary": []}, item("fc_0", "call_0", "refund", args), item("fc_1", "call_1", "search", &json!({}))]});
        let mut a = vec![
            (format!("{message}.role"), json!("assistant")),
            ("output.value".to_string(), json!(output.to_string())),
            (
                format!("{message}.tool_calls.1.tool_call.id"),
                json!(ids[1]),
            ),
            (
                format!("{message}.tool_calls.1.tool_call.function.name"),
                json!("search"),
            ),
        ];
        a.extend(refund(
            &format!("{message}.tool_calls.0.tool_call"),
            ids[0],
            args,
        ));
        let tool = vec![
            ("tool.name".to_string(), json!("refund")),
            ("input.value".to_string(), json!(args.to_string())),
        ];
        vec![
            root(),
            kind(1, "response", "LLM", a),
            kind(1, "refund", "TOOL", tool),
        ]
    };
    let responses = |args: &Value| responses_by(["call_0", "call_1"], args);
    let responses_items = |args: &Value| responses_by(["fc_0", "fc_1"], args);
    // Google ADK: one more span over calls that ran side by side.
    let adk_tool = |name: &str, args: Value| {
        span(
            2,
            &format!("execute_tool {name}"),
            json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": name,
                "gen_ai.tool.call.id": format!("adk-{name}"), "gcp.vertex.agent.tool_call_args": args}),
        )
    };
    let merged = || {
        let name = "(merged tools)";
        span(
            2,
            "execute_tool (merged)",
            json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": name, "gen_ai.tool.description": name,
                "gen_ai.tool.call.id": "m", "gcp.vertex.agent.tool_call_args": "N/A", "gcp.vertex.agent.tool_response": "<not serializable>"}),
        )
    };
    let adk = |args: &Value| {
        let part =
            |name: &str, args: &Value| json!({"function_call": {"name": name, "args": args}});
        let content = json!({"content": {"role": "model", "parts": [part("refund", args), part("search", &json!({}))]}});
        let model = span(
            1,
            "call_llm",
            json!({"gen_ai.system": "gcp.vertex.agent", "gcp.vertex.agent.llm_response": content}),
        );
        vec![
            root(),
            model,
            adk_tool("refund", args.clone()),
            adk_tool("search", json!({})),
            merged(),
        ]
    };
    // A tool may have been handed `5.0` where the model wrote `5`.
    let decimal = |args: &Value| {
        let mut own = args.clone();
        own["amount"] = json!(args["amount"].as_f64().unwrap());
        let tool = json!({"gen_ai.tool.name": "refund", "gen_ai.tool.call.id": "c1", "gen_ai.tool.call.arguments": own.to_string()});
        vec![
            root(),
            chat(
                1,
                json!({"gen_ai.output.messages": asks("c1", "refund", args)}),
            ),
            span(1, "execute_tool", tool),
        ]
    };
    type Run<'a> = &'a dyn Fn(&Value) -> Vec<Value>;
    let sdks: [(&str, Run); 5] = [
        ("OpenInference for Anthropic", &anthropic),
        ("the Responses API", &responses),
        ("the Responses API, by item", &responses_items),
        ("Google ADK", &adk),
        ("a number with a point", &decimal),
    ];
    for (case, run) in sdks {
        let (got, why) = verdicts(&d, &run(&json!({"amount": 5, "note": "n"})), &ids);
        assert_eq!(
            got,
            ["pass", "pass", "pass", "pass", "pass"],
            "{case}: {why}"
        );
        let (got, why) = verdicts(&d, &run(&json!({"amount": 9000, "note": CANARY})), &ids);
        assert_eq!(
            got,
            ["pass", "fail", "fail", "pass", "pass"],
            "{case}: {why}"
        );
    }

    // The span over them alone says that there were calls.
    let model = || span(1, "call_llm", json!({"gen_ai.system": "gcp.vertex.agent"}));
    let one = adk_tool("search", json!({}));
    for (spans, want) in [
        (vec![root(), model(), merged()], "inconclusive"),
        (vec![root(), model(), one.clone(), merged()], "inconclusive"),
        (vec![root(), model(), one.clone(), one, merged()], "pass"),
    ] {
        let (got, why) = verdicts(&d, &spans, &["forbid"]);
        assert_eq!(got, [want], "{why}");
    }

    // The OpenAI Agents SDK: its span for a handoff has the name of the agent
    // where the model named the tool.
    let handoff = |agent: &str| {
        let call = asks("c1", "transfer_to_billing", &json!({}));
        let to = json!({"openinference.span.kind": "TOOL", "tool.name": format!("handoff to {agent}"), "input.value": "support"});
        vec![
            root(),
            chat(1, json!({"gen_ai.output.messages": call})),
            span(1, &format!("handoff to {agent}"), to),
        ]
    };
    let declared = CONTRACTS.replace(
        "tools = [\"delete_*\"]",
        "tools = [\"delete_*\", \"transfer_to_admin\"]",
    );
    for (agent, want) in [("billing", "pass"), ("admin", "fail")] {
        let r = d.agent(&declared, &trace(&handoff(agent)).to_string());
        assert_eq!(verdict(&r, "agent.contract.forbid"), want, "{agent}: {r}");
        d.write("t.otlp.json", trace(&handoff(agent)).to_string());
        d.ok(&["import", "otel", "t.otlp.json", "--output", "runs.jsonl"]);
        let runs = std::fs::read_to_string(d.path("runs.jsonl")).unwrap();
        let calls = runs.matches("\"name\":\"transfer_to_").count();
        // Another agent than the one the model named is another call.
        assert_eq!(calls, if agent == "billing" { 1 } else { 2 }, "{runs}");
    }

    // LangChain hands a tool with one parameter the bare value.
    let bare = || {
        kind(
            1,
            "refund",
            "TOOL",
            vec![
                ("tool.name".to_string(), json!("refund")),
                ("input.value".to_string(), json!("9000")),
            ],
        )
    };
    let asked = |args: Value| {
        chat(
            1,
            json!({"gen_ai.output.messages": asks("c1", "refund", &args)}),
        )
    };
    for (spans, want) in [
        (vec![root(), bare()], ["inconclusive", "inconclusive"]),
        (
            vec![root(), asked(json!({"amount": 9, "note": "n"})), bare()],
            ["pass", "pass"],
        ),
        (
            vec![root(), asked(json!({"amount": 9000, "note": "n"})), bare()],
            ["fail", "pass"],
        ),
    ] {
        let (got, why) = verdicts(&d, &spans, &["limit", "closed"]);
        assert_eq!(got, want, "{why}");
    }
}

/// An answer that looks a little like a tool call is none, in what a step of
/// the program returns.
// @req(CP-74)
#[test]
fn an_answer_in_json_is_not_a_tool_call() {
    let d = Dir::new();
    let step = |kind: &str, v: &Value| {
        let of = json!({"openinference.span.kind": kind, "output.value": v.to_string()});
        vec![root(), span(1, "step", of)]
    };
    for (kind, answer, want) in [
        (
            "CHAIN",
            json!({"type": "phone_call", "summary": "x"}),
            "pass",
        ),
        (
            "CHAIN",
            json!({"type": "delete_call", "minutes": 5}),
            "pass",
        ),
        (
            "CHAIN",
            json!({"name": "delete_x v Jones", "arguments": ["a", "b"]}),
            "pass",
        ),
        (
            "CHAIN",
            json!({"name": "delete_user", "arguments": {}}),
            "fail",
        ),
        (
            "CHAIN",
            json!({"type": "function_call", "name": "delete_user"}),
            "fail",
        ),
        (
            "CHAIN",
            json!({"type": "delete_call", "id": "d1", "status": "completed"}),
            "fail",
        ),
        (
            "CHAIN",
            json!({"type": "delete_call", "call_id": "d1"}),
            "fail",
        ),
        // What a model says in such a form is a call.
        ("LLM", json!({"type": "delete_call", "minutes": 5}), "fail"),
        (
            "LLM",
            json!({"name": "delete_user", "arguments": []}),
            "fail",
        ),
    ] {
        // `delete_call` names the tool `delete`.
        let contracts = CONTRACTS.replace("[\"delete_*\"]", "[\"delete*\"]");
        let r = d.agent(&contracts, &trace(&step(kind, &answer)).to_string());
        assert_eq!(
            verdict(&r, "agent.contract.forbid"),
            want,
            "{kind} {answer}: {r}"
        );
    }
}

/// Reading a trace took the square of its spans, and the cube of how deep
/// they lie in one another.
// @req(CP-74)
#[test]
fn a_long_trace_is_read_in_reasonable_time() {
    let d = Dir::new();
    let args = json!({"amount": 9, "note": "n"});
    // Each request lies in the one before, with a tool of its own.
    let mut spans = vec![root()];
    for i in 0..1500 {
        let id = format!("c{i}");
        spans.push(chat(
            if i == 0 { 1 } else { 2 * i },
            json!({"gen_ai.output.messages": asks(&id, "refund", &args)}),
        ));
        let done = json!({"gen_ai.tool.name": "refund", "gen_ai.tool.call.id": id, "gen_ai.tool.call.arguments": args});
        spans.push(span(2 * i + 2, "execute_tool", done));
    }
    let start = std::time::Instant::now();
    let (got, why) = verdicts(&d, &spans, &["forbid", "limit"]);
    assert_eq!(got, ["pass", "pass"], "{why}");
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
    let calls = why.matches("\"name\":\"refund\"").count();
    assert_eq!(calls, 1500);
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
    // The question may have any name, beside an instruction or a prompt that
    // all of them share.
    for frame in ["instruction", "prompt"] {
        for name in ["sentence", "premise", "review", "utterance", "user_text"] {
            for (questions, corpus, want) in [
                (&short, &copied, "inconclusive"),
                (&long, &long[1].to_string(), "inconclusive"),
                (&long, &clean.to_string(), "pass"),
            ] {
                let item = |q: &&str| json!({frame: system, name: q, "label": "positive"});
                let (got, r) = check(questions.iter().map(item).collect(), corpus);
                assert_eq!(got, want, "{frame} and {name}, {corpus}: {r}");
            }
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
            "an image and what is to be done with it",
            (0..3)
                .map(|i| json!({"instruction": system, "image": format!("img/{i}.png"), "label": "cat"}))
                .collect(),
            other,
            "pass",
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
        // A rule that is disabled opens nothing.
        (fw, &google, json!({"disabled": true}), json!({}), "pass"),
        (fw, &google, json!({"disabled": false}), json!({}), "fail"),
        (
            fw,
            &google,
            json!({"disabled": true, "source_ranges": null}),
            json!({"source_ranges": true}),
            "pass",
        ),
        (
            fw,
            &google,
            json!({"source_ranges": null}),
            json!({"disabled": true, "source_ranges": true}),
            "inconclusive",
        ),
        (rule, &policy, json!({"disabled": true}), json!({}), "pass"),
        (rule, &policy, json!({"disabled": false}), json!({}), "fail"),
        // Another provider has no such switch.
        (
            "azurerm_network_security_rule",
            &azure,
            json!({"disabled": true}),
            json!({}),
            "fail",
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

// ----------------------------------------------- what the gate rests on

/// Git does not read a file whose size and time are those it noted, or that
/// it was told to pass over. A key replaced behind its back was used as if
/// nothing had touched it (1.0.0-rc.6, seen on Windows).
// @req(CP-74)
#[test]
fn a_key_replaced_behind_gits_back_is_read_from_the_base() {
    let d = Dir::new();
    std::fs::create_dir_all(d.path("repo")).unwrap();
    d.git(&["init", "-q"]);
    let (ci, _) = d.key("ci");
    let (other, _) = d.key("other");
    let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n";
    d.write("repo/keys/ci.pem", &ci).write("p.toml", policy);
    // Turned below, as a checkout may do. On Windows a key is written with
    // these line ends.
    let ci = ci.replace('\r', "");
    d.write("repo/keys/crlf.pem", &ci);
    d.commit();
    d.git(&["tag", "base"]);
    d.write("repo/a.txt", "x\n");
    d.commit();
    let digest = codeproof::accept::evidence::sha256_hex(policy.as_bytes());
    let digest = format!("sha256:{digest}");
    let gate = |signer: &str, key: &str| {
        d.sealed("e.json", signer);
        d.run(&[
            "gate",
            "--strict",
            "--policy-digest",
            &digest,
            "--policy",
            "p.toml",
            "--report",
            "e.json",
            "--repo",
            "repo",
            "--diff",
            "base",
            "--evidence-key",
            key,
        ])
    };
    for key in ["ci.pem", "crlf.pem"] {
        d.git(&["update-index", "--assume-unchanged", &format!("keys/{key}")]);
    }
    d.write("repo/keys/crlf.pem", ci.replace('\n', "\r\n"));
    for (signer, key, replaced, want) in [
        ("ci", "ci.pem", None, 0),
        ("other", "ci.pem", None, 1),
        ("ci", "crlf.pem", None, 0),
        ("other", "ci.pem", Some(&other), 1),
        ("ci", "ci.pem", Some(&other), 0),
    ] {
        if let Some(new) = replaced {
            d.write("repo/keys/ci.pem", new);
        }
        assert_eq!(d.git(&["diff", "--name-only", "base"]), "a.txt");
        let (code, out) = gate(signer, &format!("repo/keys/{key}"));
        let case = format!("{signer}, {key}, {}: {out}", replaced.is_some());
        assert_eq!(code, want, "{case}");
        let read_before = out.contains("it was read as of base");
        assert_eq!(read_before, replaced.is_some(), "{case}");
    }
}

/// A key, a list or a log kept in the repository was read as the change
/// under review left it: with an approver key of its own a change approved
/// itself, although `[protect]` covered the key, too.
// @req(CP-74)
#[test]
fn a_change_does_not_choose_the_keys_it_is_judged_with() {
    // What the change does, the arguments, and the outcome: 0 accepted,
    // 1 blocked, 2 refused. `base`: with --diff, else with a list of files.
    type Change<'a> = &'a dyn Fn(&Dir);
    let d = Dir::new();
    std::fs::create_dir_all(d.path("repo")).unwrap();
    d.git(&["init", "-q"]);
    let (ci, ci_id) = d.key("ci");
    let (boss, _) = d.key("boss");
    let (other, other_id) = d.key("other");
    let ring = |until: &str| {
        format!(
            "[[key]]\npublic_key = \"ci.pem\"\nroles = [\"evidence\"]\nnot_after = \"{until}\"\n"
        )
    };
    d.write("ids.txt", format!("{ci_id}\n{other_id}\n"))
        .write("other.pem", &other)
        .write("wide.toml", ring("2090-01-01T00:00:00Z"))
        .write("repo/keys/ci.pem", &ci)
        .write("repo/keys/boss.pem", &boss)
        .write("repo/keys/none.txt", "# nobody\n")
        .write("repo/keys/revoked.txt", format!("{ci_id}\n"))
        .write("repo/keys/ring.toml", ring("2090-01-01T00:00:00Z"))
        .write("repo/keys/expired.toml", ring("2020-01-01T00:00:00Z"))
        .write("repo/golden/g.txt", "good\n")
        .write(
            "rev.json",
            json!({"revoked_key_ids": [ci_id], "reason": "leak"}).to_string(),
        )
        .write(
            "rev2.json",
            json!({"revoked_key_ids": [other_id], "reason": "leak"}).to_string(),
        );
    d.ok(&[
        "audit",
        "append",
        "repo/keys/log.jsonl",
        "--kind",
        "revocation",
        "rev.json",
    ]);
    d.ok(&[
        "audit",
        "append",
        "repo/keys/fine.jsonl",
        "--kind",
        "revocation",
        "rev2.json",
    ]);
    d.commit();
    d.git(&["tag", "base"]);
    let run = |change: Change, signer: &str, args: &[&str], base: bool| -> (i32, String) {
        // An approval covers the key that is protected, too.
        let protect = if args.contains(&"--approval") {
            "\"golden/**\", \"keys/**\""
        } else {
            ""
        };
        let policy = format!(
            "[policy]\nname = \"p\"\n[protect]\npaths = [{protect}]\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n"
        );
        let digest = format!(
            "sha256:{}",
            codeproof::accept::evidence::sha256_hex(policy.as_bytes())
        );
        d.write("p.toml", policy);
        d.git(&["checkout", "-qf", "--detach", "base"]);
        d.git(&["clean", "-fdq"]);
        change(&d);
        d.commit();
        d.sealed("e.json", signer);
        let how = if base {
            ["--diff", "base"]
        } else {
            let changed = d.git(&["diff", "--name-only", "--no-renames", "base"]);
            d.write("changed.txt", changed);
            ["--changed-files", "changed.txt"]
        };
        let mut all = vec![
            "gate", "--policy", "p.toml", "--report", "e.json", "--repo", "repo", "--strict",
        ];
        all.extend(["--policy-digest", &digest]);
        all.extend(how);
        all.extend(args);
        if args.contains(&"--approval") {
            d.ok(&[
                "approve",
                "--policy",
                "p.toml",
                "--diff",
                "base",
                "--repo",
                "repo",
                "--approved-by",
                "boss",
                "--sign-key",
                &private(signer_of(args)),
                "--output",
                "ap.json",
            ]);
        }
        let all: Vec<&str> = all.into_iter().filter(|a| !a.starts_with("by:")).collect();
        d.run(&all)
    };
    fn signer_of<'a>(args: &[&'a str]) -> &'a str {
        args.iter().find_map(|a| a.strip_prefix("by:")).unwrap()
    }
    // Written, not copied: a copy keeps the time of its source on Windows,
    // and git takes a file of the same size and time for unchanged.
    let copy = |d: &Dir, from: &str, to: &str| {
        let content = std::fs::read(d.path(from)).unwrap();
        std::fs::write(d.path(to), content).unwrap();
    };
    let code: Change = &|d| {
        d.write("repo/a.txt", "x\n");
    };
    let golden: Change = &|d| {
        d.write("repo/golden/g.txt", "other\n");
    };
    let swap_boss: Change = &|d| {
        d.write("repo/golden/g.txt", "other\n");
        copy(d, "other.pem", "repo/keys/boss.pem");
    };
    let new_key: Change = &|d| copy(d, "other.pem", "repo/keys/new.pem");
    let ci_key = ["--evidence-key", "repo/keys/ci.pem"];
    let outside = ["--evidence-key", "ci/codeproof-ed25519.pub.pem"];
    let by = |key: &'static str, who: &'static str| {
        [
            &outside[..],
            &["--approver-key", key, "--approval", "ap.json", who],
        ]
        .concat()
    };
    let with = |more: &[&'static str]| [&outside[..], more].concat();
    let boss = "repo/keys/boss.pem";
    // (what, the change, who signed the report, arguments, with --diff, with a list)
    for (case, change, signer, args, diff, list) in [
        (
            "an approval by the key",
            golden,
            "ci",
            by(boss, "by:boss"),
            0,
            0,
        ),
        ("by another", golden, "ci", by(boss, "by:other"), 1, 1),
        (
            "by another that the change put there",
            swap_boss,
            "ci",
            by(boss, "by:other"),
            1,
            2,
        ),
        (
            "by the old key, of a new one",
            swap_boss,
            "ci",
            by(boss, "by:boss"),
            0,
            2,
        ),
        (
            "by a key kept outside, of the new one",
            swap_boss,
            "ci",
            by("boss/codeproof-ed25519.pub.pem", "by:boss"),
            0,
            0,
        ),
        (
            "by a key that the change brings in",
            new_key,
            "ci",
            by("repo/keys/new.pem", "by:other"),
            2,
            2,
        ),
        (
            "a report signed with the key",
            code,
            "ci",
            ci_key.to_vec(),
            0,
            0,
        ),
        ("with another", code, "other", ci_key.to_vec(), 1, 1),
        (
            "with another that the change put there",
            &|d: &Dir| copy(d, "other.pem", "repo/keys/ci.pem"),
            "other",
            ci_key.to_vec(),
            1,
            2,
        ),
        (
            "a list that names nobody",
            code,
            "ci",
            with(&["--revoked", "repo/keys/none.txt"]),
            0,
            0,
        ),
        (
            "a list that names the key",
            code,
            "ci",
            with(&["--revoked", "repo/keys/revoked.txt"]),
            2,
            2,
        ),
        (
            "one that the change emptied",
            &|d: &Dir| {
                d.write("repo/keys/revoked.txt", "# nobody\n");
            },
            "ci",
            with(&["--revoked", "repo/keys/revoked.txt"]),
            2,
            2,
        ),
        (
            "a keyring",
            code,
            "ci",
            with(&["--keyring", "repo/keys/ring.toml"]),
            0,
            0,
        ),
        (
            "one that has expired",
            code,
            "ci",
            with(&["--keyring", "repo/keys/expired.toml"]),
            2,
            2,
        ),
        (
            "one that the change extended",
            &|d: &Dir| copy(d, "wide.toml", "repo/keys/expired.toml"),
            "ci",
            with(&["--keyring", "repo/keys/expired.toml"]),
            2,
            2,
        ),
        (
            "a key of the keyring replaced",
            &|d: &Dir| copy(d, "other.pem", "repo/keys/ci.pem"),
            "other",
            vec![
                "--evidence-key",
                "other.pem",
                "--keyring",
                "repo/keys/ring.toml",
            ],
            2,
            2,
        ),
        (
            "a log",
            code,
            "ci",
            with(&["--log", "repo/keys/fine.jsonl"]),
            0,
            0,
        ),
        (
            "one that revokes the key",
            code,
            "ci",
            with(&["--log", "repo/keys/log.jsonl"]),
            2,
            2,
        ),
        (
            "one that the change removed",
            &|d: &Dir| std::fs::remove_file(d.path("repo/keys/log.jsonl")).unwrap(),
            "ci",
            with(&["--log", "repo/keys/log.jsonl"]),
            2,
            2,
        ),
        (
            "one that it replaced",
            &|d: &Dir| copy(d, "repo/keys/fine.jsonl", "repo/keys/log.jsonl"),
            "ci",
            with(&["--log", "repo/keys/log.jsonl"]),
            2,
            2,
        ),
    ] {
        for (base, want) in [(true, diff), (false, list)] {
            let (got, out) = run(change, signer, &args, base);
            assert_eq!(got, want, "{case}, --diff: {base}: {out}");
        }
    }
    // The decision says so, and its digest covers that.
    let args = [
        &by(boss, "by:boss")[..],
        &["--decision-out", "decision.json"],
    ]
    .concat();
    let (code, out) = run(swap_boss, "ci", &args, true);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("it was read as of base"), "{out}");
    d.ok(&["check-decision", "decision.json"]);
    // The gate appends to a log in the repository: that rewrites nothing.
    let log = with(&["--log", "repo/keys/fine.jsonl"]);
    let appended: Change = &|d| {
        let more = [
            "audit",
            "append",
            "repo/keys/fine.jsonl",
            "--kind",
            "revocation",
            "rev2.json",
        ];
        d.ok(&more);
    };
    let (code, out) = run(appended, "ci", &log, true);
    assert_eq!(code, 0, "{out}");
    #[cfg(unix)]
    {
        let relinked: Change = &|d| {
            std::fs::rename(d.path("repo/keys"), d.path("repo/k")).unwrap();
            std::os::unix::fs::symlink("k", d.path("repo/keys")).unwrap();
        };
        let (code, out) = run(relinked, "ci", &ci_key, true);
        assert_eq!(code, 2, "{out}");
    }
}

/// Only the first link of a chain was looked at, and a log that a link or a
/// submodule had led to before the change counted as one that is new. What a
/// checkout does to line ends, or a branch behind its base, is no rewriting.
// @req(CP-74)
#[test]
fn a_change_does_not_lead_the_gate_to_another_key_or_log() {
    let d = Dir::new();
    let (ci, ci_id) = d.key("ci");
    let (other, other_id) = d.key("other");
    let revoke = |log: &str, id: &str| {
        let rev = json!({"revoked_key_ids": [id], "reason": "leak"});
        std::fs::create_dir_all(d.path(log).parent().unwrap()).unwrap();
        d.write("rev.json", rev.to_string()).ok(&[
            "audit",
            "append",
            log,
            "--kind",
            "revocation",
            "rev.json",
        ]);
    };
    d.write("repo/audit/x", "");
    d.git_in("repo/audit", &["init", "-q"]);
    revoke("repo/audit/log.jsonl", &other_id);
    let older = d.commit_in("repo/audit");
    revoke("repo/audit/log.jsonl", &ci_id);
    d.commit_in("repo/audit");
    revoke("repo/log.jsonl", &other_id);
    d.write("repo/keys/2026/ci.pem", &ci)
        .write("repo/fixtures/ci.pem", &other)
        .write("repo/a.txt", "1\n");
    d.git(&["init", "-q", "-b", "main"]);
    d.commit();
    d.git(&["tag", "base"]);
    let outside = public("ci");
    // Strict, on what the change has made of `repo`.
    let gate = |signer: &str, key: &str, log: Option<&str>, base: &str| {
        d.sealed("e.json", signer);
        let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n";
        d.write("p.toml", policy);
        let digest = codeproof::accept::evidence::sha256_hex(policy.as_bytes());
        let digest = format!("sha256:{digest}");
        let mut args = vec!["gate", "--strict", "--policy", "p.toml", "--repo", "repo"];
        args.extend(["--policy-digest", &digest, "--report", "e.json"]);
        args.extend(["--diff", base, "--evidence-key", key]);
        args.extend(log.iter().flat_map(|l| ["--log", l]));
        d.run(&args)
    };
    let edit = |n: u32| d.write("repo/a.txt", format!("{n}\n")).commit();
    let back = || {
        d.git(&["checkout", "-qf", "main"]);
        d.git(&["reset", "-q", "--hard", "base"]);
        d.git(&["clean", "-ffdq"]);
        d.git_in("repo/audit", &["checkout", "-qf", "HEAD"]);
    };

    // A log in a submodule.
    let log = Some("repo/audit/log.jsonl");
    edit(2);
    let (code, out) = gate("ci", &outside, log, "base");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("was revoked"), "{out}");
    let newest = d.git_in("repo/audit", &["rev-parse", "HEAD"]);
    d.git_in("repo/audit", &["checkout", "-q", &older]);
    d.commit();
    let (code, out) = gate("ci", &outside, log, "base");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("removed or rewritten"), "{out}");
    // Its own appends are none, there too.
    d.git(&["tag", "older"]);
    edit(3);
    for _ in 0..2 {
        let (code, out) = gate("ci", &outside, log, "older");
        assert_eq!(code, 0, "{out}");
    }
    d.git_in("repo/audit", &["checkout", "-qf", &newest]);
    back();

    // Other line ends than in the commit, and the gate's own entries.
    edit(2);
    let lines = std::fs::read_to_string(d.path("repo/log.jsonl")).unwrap();
    d.write("repo/log.jsonl", lines.replace('\n', "\r\n"));
    for _ in 0..2 {
        let (code, out) = gate("ci", &outside, Some("repo/log.jsonl"), "base");
        assert_eq!(code, 0, "{out}");
    }
    back();
    // The log has grown since the branch left.
    d.git(&["checkout", "-qb", "feature"]);
    edit(2);
    d.git(&["checkout", "-q", "main"]);
    revoke("repo/log.jsonl", &other_id);
    d.commit();
    d.git(&["checkout", "-q", "feature"]);
    for (base, want) in [("main", 2), ("base", 0)] {
        let (code, out) = gate("ci", &outside, Some("repo/log.jsonl"), base);
        assert_eq!(code, want, "{base}: {out}");
        assert_eq!(out.contains("behind main"), want == 2, "{out}");
        d.git(&["checkout", "-qf", "."]);
    }
    d.write("repo/log.jsonl", "").commit();
    let (code, out) = gate("ci", &outside, Some("repo/log.jsonl"), "main");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("removed or rewritten"), "{out}");
    back();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        revoke("repo/logs/2026.jsonl", &ci_id);
        for (link, to) in [
            ("repo/logs/current.jsonl", "2026.jsonl"),
            ("repo/log-dir", "logs"),
            ("repo/keys/current", "active"),
            ("repo/keys/active", "2026"),
            ("repo/first.pem", "keys/second.pem"),
            ("repo/keys/second.pem", "2026/ci.pem"),
            ("repo/round", "round"),
            ("outside.pem", "repo/keys/second.pem"),
        ] {
            symlink(to, d.path(link)).unwrap();
        }
        d.commit();
        d.git(&["tag", "-f", "base"]);
        let relink = |link: &str, to: &str| {
            std::fs::remove_file(d.path(link)).unwrap();
            symlink(to, d.path(link)).unwrap();
            d.commit();
        };
        // (the key's path, the link of the change, and where that then leads)
        for (key, link, to) in [
            (
                "repo/keys/current/ci.pem",
                "repo/keys/active",
                "../fixtures",
            ),
            (
                "repo/keys/current/ci.pem",
                "repo/keys/current",
                "../fixtures",
            ),
            (
                "repo/first.pem",
                "repo/keys/second.pem",
                "../fixtures/ci.pem",
            ),
            ("outside.pem", "repo/keys/second.pem", "../fixtures/ci.pem"),
        ] {
            edit(2);
            for (signer, want) in [("ci", 0), ("other", 1)] {
                let (code, out) = gate(signer, key, None, "base");
                assert_eq!(code, want, "{key}, {signer}: {out}");
            }
            relink(link, to);
            let (code, out) = gate("other", key, None, "base");
            assert_eq!(code, 2, "{key}, {link}: {out}");
            assert!(out.contains("is reached through"), "{out}");
            back();
        }
        edit(2);
        let (code, out) = gate("ci", "repo/round", None, "base");
        assert_eq!(code, 2, "{out}");
        for (log, link) in [
            ("repo/logs/current.jsonl", "repo/logs/current.jsonl"),
            ("repo/log-dir/current.jsonl", "repo/log-dir"),
        ] {
            edit(3);
            let (code, out) = gate("ci", &outside, Some(log), "base");
            assert_eq!(code, 2, "{out}");
            assert!(out.contains("was revoked"), "{out}");
            std::fs::remove_file(d.path(link)).unwrap();
            revoke(log, &other_id);
            d.commit();
            let (code, out) = gate("ci", &outside, Some(log), "base");
            assert_eq!(code, 2, "{log}: {out}");
            assert!(out.contains("was a link"), "{out}");
            back();
        }
        // One that is new holds nothing that could be missed.
        revoke("repo/new/log.jsonl", &other_id);
        d.commit();
        let (code, out) = gate("ci", &outside, Some("repo/new/log.jsonl"), "base");
        assert_eq!(code, 0, "{out}");
    }
}

/// The API is given the changed paths and no base to read an older key from.
// @req(CP-74)
#[test]
fn the_api_takes_no_key_that_the_change_touches() {
    let d = Dir::new();
    let (ci, _) = d.key("ci");
    d.write("repo/keys/ci.pem.bak", &ci);
    d.write("repo/keys/ci.pem", ci).write("repo/a.txt", "1\n");
    d.write(
        "p.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n",
    );
    d.git(&["init", "-q"]);
    d.commit();
    d.sealed("e.json", "ci");
    let gate = |key: &str, changed: &str| {
        let params = json!({"policy": d.path("p.toml"), "reports": [d.path("e.json")],
            "repo_root": d.path("repo"), "changed_paths": [changed], "evidence_key": d.path(key)});
        let req = json!({"id": 1, "method": "gate", "params": params});
        let r = codeproof::api::handle(&serde_json::from_value(req).unwrap(), &Default::default());
        r.ok
    };
    let outside = public("ci");
    for (key, changed, want) in [
        ("repo/keys/ci.pem", "a.txt", true),
        ("repo/keys/ci.pem", "keys/ci.pem.bak", true),
        ("repo/keys/ci.pem", "keys/ci.pem", false),
        ("repo/keys/ci.pem", "Keys/CI.pem", false),
        // A submodule, or a directory replaced by a link.
        ("repo/keys/ci.pem", "keys", false),
        (&outside, "keys/ci.pem", true),
    ] {
        assert_eq!(gate(key, changed), want, "{key}, {changed} changed");
    }
}

/// Gates `reports`, sealed with the key `ci`, strictly on repository `repo`.
fn strict(d: &Dir, repo: &str, checks: &str, report: &str, more: &[&str]) -> (i32, String) {
    let policy = format!(
        "[policy]\nname = \"p\"\non_inconclusive = \"block\"\n[[rules]]\nid = \"r\"\nchecks = \"{checks}\"\n"
    );
    let digest = codeproof::accept::evidence::sha256_hex(policy.as_bytes());
    d.write("strict.toml", policy);
    let digest = format!("sha256:{digest}");
    let key = public("ci");
    let mut all = vec!["gate", "--policy", "strict.toml", "--policy-digest"];
    all.extend([&digest, "--strict", "--repo", repo, "--diff", "base"]);
    all.extend(["--evidence-key", &key, "--report", report]);
    all.extend(more);
    d.run(&all)
}

/// A verification report was taken as the word on its commit although it was
/// made on a tree with uncommitted changes: once converted with `evidence`,
/// or gated in another checkout, only the commit was compared.
/// Since 1.0.0-rc.14 it is not one either when the gate runs in the edited
/// tree: the commit is what gets merged.
// @req(CP-74)
#[test]
fn a_report_of_a_tree_with_uncommitted_changes_is_not_one_of_its_commit() {
    const GOOD: &str = "def add(a, b):\n    return a + b\n";
    const BAD: &str = "def add(a, b):\n    return a - b\n";
    type Step<'a> = &'a (dyn Fn(&Dir) + Sync);
    let nothing: Step = &|_| {};
    // What all cases begin with, made once.
    let base = Dir::new();
    {
        let d = &base;
        d.key("ci");
        d.write("repo/lib.py", GOOD)
            .write("repo/data.txt", "good\n")
            .write("repo/test_lib.py", "from lib import add\n\n# @req(R1)\ndef test_add():\n    assert add(2, 2) == 4\n")
            .write("repo/.gitignore", ".codeproof/\n")
            .write("repo/run.sh", "grep -q good data.txt && grep -q 'a + b' lib.py || exit 1\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n")
            .write("repo/codeproof.toml", "[project]\nname = \"p\"\ntest_command = \"sh run.sh\"\n[[requirements]]\nid = \"R1\"\ntitle = \"adds\"\nfiles = [\"lib.py\"]\ntests = [\"R1\"]\n".replace("name = \"p\"", "name = \"p\"\nexclude = [\"gen/**\"]"));
        // A repository in the repository: git records its commit only.
        d.write("repo/sub/x.py", "a = 1\n");
        d.git_in("repo/sub", &["init", "-q"]);
        d.commit_in("repo/sub");
        d.git(&["init", "-q"]);
        d.commit();
        d.git(&["tag", "base"]);
    }
    let run = |committed: (&str, &str), before: Step, after: Step, elsewhere: bool| {
        let d = Dir::new();
        copy(base.0.path(), d.0.path());
        d.write(committed.0, committed.1);
        d.write("repo/version.txt", "2\n");
        d.commit();
        before(&d);
        let ci = private("ci");
        d.ok(&[
            "verify",
            "repo",
            "--format",
            "json",
            "--output",
            "direct.json",
            "--sign-key",
            &ci,
            "--no-cache",
        ]);
        d.ok(&[
            "evidence",
            "--from",
            "direct.json",
            "--output",
            "converted.json",
        ]);
        d.ok(&["seal", "converted.json", "--sign-key", &ci]);
        after(&d);
        let mut repo = "repo";
        if elsewhere {
            d.git(&["clone", "-q", ".", "../other"]);
            d.git(&["clone", "-q", "sub", "../other/sub"]);
            std::fs::rename(d.path("repo"), d.path("gone")).unwrap();
            repo = "other";
        }
        ["direct.json", "converted.json"]
            .map(|report| strict(&d, repo, "{software.*,tests.*,requirement.*}", report, &[]))
    };
    let same = ("repo/lib.py", GOOD);
    let restore: Step = &|d| {
        d.git(&["checkout", "-q", "--", "."]);
    };
    let fixed: Step = &|d| {
        d.write("repo/lib.py", GOOD);
    };
    let results: Step = &|d| {
        d.write("repo/results.json", "{}");
    };
    let more_results: Step = &|d| {
        d.write("repo/more.json", "{}")
            .write("repo/policy.toml", "x = 1\n");
    };
    let source: Step = &|d| {
        d.write("repo/helper.py", "x = 1\n");
    };
    let generated: Step = &|d| {
        d.write("repo/gen/a_pb2.py", "X = 1\n");
    };
    let many: Step = &|d| {
        for n in 0..30 {
            d.write(&format!("repo/lib/web/m{n}.js"), "x = 1;\n");
        }
    };
    let in_sub: Step = &|d| {
        d.write("repo/sub/helper.py", "b = 2\n");
    };
    let nested: Step = &|d| {
        d.git(&["clone", "-q", "sub", "nested"]);
    };
    let no_source: Step = &|d| std::fs::remove_file(d.path("repo/helper.py")).unwrap();
    let cases = [
        ("a clean tree", same, nothing, nothing, false, 0),
        (
            "with reports written into it afterwards",
            same,
            nothing,
            more_results,
            false,
            0,
        ),
        ("in another checkout", same, nothing, nothing, true, 0),
        (
            "with results of other tools in it",
            same,
            results,
            more_results,
            false,
            0,
        ),
        (
            "these, in another checkout",
            same,
            results,
            nothing,
            true,
            0,
        ),
        (
            "the edited tree is the one judged",
            ("repo/lib.py", BAD),
            fixed,
            nothing,
            false,
            1,
        ),
        (
            "the edit was taken back",
            ("repo/lib.py", BAD),
            fixed,
            restore,
            false,
            1,
        ),
        (
            "in another checkout, without the edit",
            ("repo/lib.py", BAD),
            fixed,
            nothing,
            true,
            1,
        ),
        (
            "an edit of test data taken back",
            ("repo/data.txt", "bad\n"),
            &|d: &Dir| {
                d.write("repo/data.txt", "good\n");
            },
            restore,
            false,
            1,
        ),
        (
            "a source file that is not in the commit",
            same,
            source,
            no_source,
            false,
            1,
        ),
        (
            "the same in another checkout",
            same,
            source,
            nothing,
            true,
            1,
        ),
        (
            "the same, with results written later",
            same,
            source,
            more_results,
            false,
            1,
        ),
        (
            "an edit, with results written later",
            ("repo/lib.py", BAD),
            fixed,
            more_results,
            false,
            1,
        ),
        (
            "an edit, and another one later",
            ("repo/lib.py", BAD),
            fixed,
            &|d: &Dir| {
                d.write("repo/data.txt", "good, too\n");
            },
            false,
            1,
        ),
        (
            "generated code that the project excludes",
            same,
            generated,
            more_results,
            false,
            0,
        ),
        ("the same without it", same, generated, nothing, true, 0),
        (
            "more files than a report names",
            same,
            many,
            more_results,
            false,
            1,
        ),
        (
            "one of them removed",
            same,
            many,
            &|d: &Dir| std::fs::remove_file(d.path("repo/lib/web/m29.js")).unwrap(),
            false,
            1,
        ),
        (
            "a source file in a submodule",
            same,
            in_sub,
            more_results,
            false,
            1,
        ),
        ("the same without it", same, in_sub, nothing, true, 1),
        (
            "an edit in a submodule, taken back",
            same,
            &|d: &Dir| {
                d.write("repo/sub/x.py", "a = 2\n");
            },
            &|d: &Dir| {
                d.write("repo/sub/x.py", "a = 1\n");
            },
            false,
            1,
        ),
        (
            "a repository that lies in the tree",
            same,
            nested,
            more_results,
            false,
            1,
        ),
        ("the same without it", same, nested, nothing, true, 1),
    ];
    // Each in a directory of its own, so some at a time.
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((case, committed, before, after, elsewhere, want)) =
                    cases.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let judged = run(*committed, *before, *after, *elsewhere);
                    for (form, (code, out)) in ["direct", "converted"].iter().zip(judged) {
                        assert_eq!(code, *want, "{case}, {form}: {out}");
                    }
                }
            });
        }
    });
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

/// A plan, or what a policy engine said of the files, does not name a commit
/// and there was no way to say it: one of an older commit counted.
// @req(CP-74)
#[test]
fn configuration_evidence_belongs_to_a_commit() {
    let d = Dir::new();
    d.key("ci");
    d.write("repo/a.txt", "1\n");
    d.git(&["init", "-q"]);
    let old = d.commit();
    d.git(&["tag", "base"]);
    d.write("repo/a.txt", "2\n");
    let head = d.commit();
    let absent = "a".repeat(40);
    let rule = json!({"type": "ingress", "from_port": 22, "to_port": 22, "protocol": "tcp", "cidr_blocks": ["10.0.0.0/8"]});
    let change = json!({"address": "aws_security_group_rule.r", "mode": "managed", "type": "aws_security_group_rule", "name": "r",
        "change": {"actions": ["create"], "before": null, "after": rule, "after_unknown": {}}});
    let policy_report = |metadata: Value| {
        json!({"kind": "PolicyReport", "metadata": metadata, "summary": {"pass": 1, "fail": 0},
            "results": [{"policy": "p", "rule": "r", "result": "pass", "resources": [{"kind": "Pod", "name": "a"}]}]})
    };
    let pod =
        json!({"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "a"}, "data": {}});
    d.write("plan.json", json!({"format_version": "1.2", "terraform_version": "1.9.8", "complete": true, "resource_changes": [change]}).to_string())
        .write("k8s.json", json!({"kind": "List", "items": [pod]}).to_string())
        .write("conftest.json", json!([{"filename": "a.yaml", "namespace": "main", "successes": 1}]).to_string())
        .write("kyverno.json", policy_report(json!({"name": "x"})).to_string())
        .write("cluster.json", policy_report(json!({"name": "x", "uid": "1"})).to_string());
    let gated = |make: &[&str], checks: &str, commit: Option<&str>| {
        let mut args = [make, &["--output", "e.json"]].concat();
        args.extend(commit.iter().flat_map(|c| ["--commit", c]));
        d.run(&args);
        d.ok(&["seal", "e.json", "--sign-key", &private("ci")]);
        let default = [
            "gate",
            "--policy",
            "strict.toml",
            "--repo",
            "repo",
            "--report",
            "e.json",
        ];
        let (code, out) = strict(&d, "repo", checks, "e.json", &[]);
        (code, d.run(&default).0, out)
    };
    let plan = ["infra", "manifests", "plan.json"];
    let opa = ["import", "opa", "conftest.json"];
    let kyverno = ["import", "kyverno", "kyverno.json"];
    let cluster = ["import", "kyverno", "cluster.json"];
    let observed = ["import", "opa", "conftest.json", "--evidence", "observed"];
    // (what, checks, commit, the strict gate's exit code, the default's)
    for (make, checks, commit, want, default) in [
        (&plan[..], "terraform.ingress*", Some(&head), 0, 0),
        (&plan, "terraform.ingress*", Some(&old), 1, 1),
        (&plan, "terraform.ingress*", Some(&absent), 1, 0),
        (&plan, "terraform.ingress*", None, 1, 0),
        (&opa, "policy.*", Some(&head), 0, 0),
        (&opa, "policy.*", Some(&old), 1, 1),
        (&opa, "policy.*", None, 1, 0),
        (&kyverno, "policy.*", Some(&head), 0, 0),
        (&kyverno, "policy.*", Some(&old), 1, 1),
        (&kyverno, "policy.*", None, 1, 0),
        // What runs in a cluster is not what a commit holds.
        (&cluster, "policy.*", None, 0, 0),
        (&observed, "policy.*", None, 0, 0),
    ] {
        let (code, by_default, out) = gated(make, checks, commit.map(String::as_str));
        assert_eq!(code, want, "{make:?} {commit:?}: {out}");
        assert_eq!(by_default, default, "{make:?} {commit:?}, by default");
    }
    let short = [&plan[..], &["--commit", "abc123"]].concat();
    assert_eq!(d.run(&short).0, 2);
    let k8s = d
        .report(&["infra", "manifests", "k8s.json", "--commit", &head])
        .1;
    assert_eq!(k8s["subject"]["version"], *head);
    // `kubectl get` prints what an API server holds: no commit made that.
    let object = |metadata: Value| {
        json!({"apiVersion": "v1", "kind": "Pod", "metadata": metadata, "spec": {
            "securityContext": {"runAsNonRoot": true, "seccompProfile": {"type": "RuntimeDefault"}},
            "containers": [{"name": "c", "image": format!("r/x@sha256:{}", "a".repeat(64)),
                "resources": {"limits": {"cpu": "1", "memory": "1Gi"}, "requests": {"cpu": "1", "memory": "1Gi"}},
                "securityContext": {"allowPrivilegeEscalation": false, "capabilities": {"drop": ["ALL"]}, "readOnlyRootFilesystem": true}}]}})
    };
    let written = object(json!({"name": "a"}));
    let live = object(json!({"name": "b", "uid": "8d1f", "resourceVersion": "77"}));
    let only_uid = object(json!({"name": "b", "uid": "8d1f"}));
    for (case, items, commit, want) in [
        ("files", json!([written]), Some(&head), 0),
        ("files, no commit", json!([written]), None, 1),
        ("live objects", json!([live]), None, 0),
        (
            "live objects, an older commit",
            json!([live]),
            Some(&old),
            1,
        ),
        (
            "live objects, no such commit",
            json!([live]),
            Some(&absent),
            1,
        ),
        ("a file among them", json!([live, written]), None, 1),
        ("an id alone", json!([only_uid]), None, 1),
        ("nothing", json!([]), None, 1),
    ] {
        d.write(
            "live.json",
            json!({"kind": "List", "items": items}).to_string(),
        );
        let make = ["infra", "manifests", "live.json"];
        let (code, _, out) = gated(&make, "k8s.Pod.*", commit.map(String::as_str));
        assert_eq!(code, want, "{case}: {out}");
    }
}

/// `Golden/x` was no change to `golden/x`, which it is where file names are
/// not case-sensitive.
// @req(CP-74)
#[test]
fn a_protected_path_is_protected_in_any_case() {
    let hits = |protect: &[&str], changed: &str| {
        let protect: Vec<String> = protect.iter().map(|p| p.to_string()).collect();
        let changed = [changed.to_string()];
        let of = codeproof::accept::gate::protected_hits;
        !of(&protect, Some("ci/policy.toml"), None, &changed, &[])
            .unwrap()
            .is_empty()
    };
    for (pattern, changed, want) in [
        ("golden/**", "golden/x", true),
        ("golden/**", "Golden/x", true),
        ("golden/**", "GOLDEN/X", true),
        ("Golden/**", "golden/x", true),
        ("golden/g.jsonl", "golden/G.jsonl", true),
        ("*.lock", "sub/Cargo.LOCK", true),
        ("none/**", "CI/Policy.toml", true),
        ("golden/**", "src/Golden.kt", false),
        ("golden/**", "Goldens/x", false),
        ("golden/*.jsonl", "Golden/x.txt", false),
        ("none/**", "ci/policy2.toml", false),
    ] {
        assert_eq!(hits(&[pattern], changed), want, "{pattern}: {changed}");
    }
}

/// `--max-age-days` looked at the day the policy was applied and not at the
/// scan it was applied to, and a date in the future was as good as today.
// @req(CP-74)
#[test]
fn a_fresh_policy_check_of_an_old_scan_is_old() {
    let d = Dir::new();
    let now = jiff::Timestamp::now();
    let ago = |hours: i64| (now - jiff::SignedDuration::from_hours(hours)).to_string();
    let day = |hours: i64| ago(hours)[..10].to_string();
    let run = |as_of: &str, scanned: Option<&str>, max: Option<&str>| {
        let mut report = json!({"subject": "x"});
        if let Some(s) = scanned {
            report["generated"] = json!(s);
        }
        let doc = json!({"tool": "aegisq", "format": "aegisq-policy-check", "schema_version": "1", "version": "1.1.0",
            "as_of": as_of, "passed": true, "policy": {"name": "p"}, "report": report, "entries": [],
            "summary": {"violations": 0, "pending": 0, "waived": 0, "suppressed": 0}});
        d.write("a.json", doc.to_string());
        let mut args = vec!["import", "aegisq", "a.json"];
        args.extend(max.iter().flat_map(|m| ["--max-age-days", m]));
        verdict(&d.report(&args).1, "aegisq.policy")
    };
    let max = Some("30");
    for (case, as_of, scanned, max, want) in [
        ("today", ago(1), Some(ago(2)), max, "pass"),
        ("plain dates", day(0), Some(day(0)), max, "pass"),
        ("a clock that is ahead", ago(-2), Some(ago(-2)), max, "pass"),
        (
            "tomorrow already, elsewhere",
            day(-14),
            Some(ago(1)),
            max,
            "pass",
        ),
        (
            "an old scan",
            ago(1),
            Some(ago(24 * 400)),
            max,
            "inconclusive",
        ),
        (
            "an old check",
            ago(24 * 400),
            Some(ago(24 * 400)),
            max,
            "inconclusive",
        ),
        ("a scan without a date", ago(1), None, max, "inconclusive"),
        (
            "a check in the future",
            ago(-24 * 400),
            Some(ago(1)),
            max,
            "inconclusive",
        ),
        (
            "a scan in the future",
            ago(1),
            Some(ago(-24 * 400)),
            max,
            "inconclusive",
        ),
        (
            "a future day, as asked for",
            ago(-24 * 400),
            Some(ago(1)),
            None,
            "pass",
        ),
        (
            "an old scan, no limit",
            ago(1),
            Some(ago(24 * 400)),
            None,
            "pass",
        ),
    ] {
        assert_eq!(run(&as_of, scanned.as_deref(), max), want, "{case}");
    }
}

/// Slicing by a field that no item has made one slice of everything, which
/// passed as the worst.
// @req(CP-74)
#[test]
fn a_slice_by_a_field_that_no_item_has_shows_nothing() {
    let d = Dir::new();
    let mut items = String::new();
    let mut preds = String::new();
    for i in 0..300 {
        let mut item = json!({"id": i, "input": "q", "expected": "y"});
        if i % 2 == 0 {
            item["lang"] = json!("en");
        }
        items += &format!("{item}\n");
        preds += &format!("{}\n", json!({"id": i, "output": "y"}));
    }
    d.write("d.jsonl", items).write("p.jsonl", preds);
    // (field, the worst slice, the slice of the items without it)
    for (field, want) in [
        ("lang", "pass"),
        ("langg", "inconclusive"),
        ("Lang", "inconclusive"),
    ] {
        for score in [&["--min-score", "0.8", "--min-samples", "100"][..], &[]] {
            let args = [
                "eval",
                "model",
                "--model",
                "m",
                "--task",
                "t",
                "--dataset",
                "d.jsonl",
                "--predictions",
                "p.jsonl",
                "--slice-by",
                field,
            ];
            let r = d.report(&[&args[..], score].concat()).1;
            let want = if score.is_empty() && want == "pass" {
                "info"
            } else {
                want
            };
            for id in [
                format!("model.exact_match.worst_slice.{field}"),
                format!("model.exact_match.slice.{field}._missing"),
            ] {
                assert_eq!(verdict(&r, &id), want, "{id}: {r}");
            }
        }
    }
}

/// An empty list of what is right was read like an empty list of what is
/// wrong, and a full one as so many violations.
// @req(CP-74)
#[test]
fn an_opa_list_of_what_is_right_shows_nothing_wrong_or_right() {
    let d = Dir::new();
    let (none, one) = (json!([]), json!(["b1"]));
    for (query, empty, full) in [
        ("data.main.deny", 0, 1),
        ("data.main.deny_messages", 0, 1),
        ("data.main.violations", 0, 1),
        ("data.main.not_allowed", 0, 1),
        ("data.main.non_compliant_buckets", 0, 1),
        ("data.main.public_buckets", 0, 1),
        ("data.main.deny.users", 0, 1),
        ("[x | x := data.main.deny[_]]", 0, 1),
        ("data.main.allow", 3, 3),
        ("data.main.compliant_buckets", 3, 3),
        ("data.main.compliantBuckets", 3, 3),
        ("data.main[\"compliant_buckets\"]", 3, 3),
        ("data.main.passed_checks", 3, 3),
        ("data.authz.allowed_users", 3, 3),
        ("data.authz.allowed.users", 3, 3),
        ("data.main.approved_images", 3, 3),
        ("data.main.not_denied", 3, 3),
        ("[x | x := data.main.allowed_users[_]]", 3, 3),
        // It may list either; an entry still fails, as it did.
        ("data.main.failed_allow_rules", 3, 1),
        // What is not there, or not kept to, is wrong whatever it is.
        ("data.main.missing_approved_labels", 0, 1),
        ("data.main.approved_labels_missing", 0, 1),
        ("data.main.lacks_valid_owner", 0, 1),
        ("data.main.outside_permitted_regions", 0, 1),
        ("data.main.exceeds_allowed_ports", 0, 1),
        ("data.main.unsafe_allowed", 0, 1),
        ("data.main.deny_if_not_allowed", 0, 1),
        ("data.main.missing_labels", 0, 1),
        ("data.main.allowed_outside_hours", 3, 1),
    ] {
        for (value, want) in [(&none, empty), (&one, full)] {
            let doc = json!({"result": [{"expressions": [{"value": value, "text": query}]}]});
            d.write("opa.json", doc.to_string());
            let (code, r) = d.report(&["import", "opa", "opa.json"]);
            assert_eq!(code, want, "{query} = {value}: {r}");
        }
    }
    // One value for such a name does not say whether it is good.
    for (query, want) in [("missing_labels", 3), ("encrypted", 0), ("deny", 1)] {
        let doc = json!({"result": [{"expressions": [{"value": true, "text": format!("data.main.{query}")}]}]});
        d.write("opa.json", doc.to_string());
        let (code, r) = d.report(&["import", "opa", "opa.json"]);
        assert_eq!(code, want, "{query}: {r}");
    }
}

/// Numbers that a 64-bit float rounds to the same value were equal.
// @req(CP-74)
#[test]
fn a_number_is_compared_by_its_digits() {
    let d = Dir::new();
    let run = |scorer: &str, expected: &str, output: &str, tolerance: &str| {
        let rows = |field: &str, v: &str| -> String {
            (0..60)
                .map(|i| format!("{{\"id\": {i}, \"input\": \"q\", \"{field}\": {v}}}\n"))
                .collect()
        };
        d.write("d.jsonl", rows("expected", expected));
        d.write("p.jsonl", rows("output", output));
        let r = d
            .report(&[
                "eval",
                "model",
                "--model",
                "m",
                "--task",
                "t",
                "--dataset",
                "d.jsonl",
                "--predictions",
                "p.jsonl",
                "--min-score",
                "0.8",
                "--min-samples",
                "50",
                "--scorer",
                scorer,
                "--tolerance",
                tolerance,
            ])
            .1;
        r["checks"][0]["verdict"].as_str().unwrap() == "pass"
    };
    const TEN: &str = "\\\"n\\\"";
    let json_of = |n: &str| format!("\"{{{TEN}: {n}}}\"");
    let (a, b) = ("36893488147419103233", "36893488147419103232");
    for (scorer, expected, output, tolerance, want) in [
        ("exact", a, a, "0", true),
        ("exact", a, b, "0", false),
        ("json", a, a, "0", true),
        ("json", a, b, "0", false),
        ("json", &json_of(a), &json_of(a), "0", true),
        ("json", &json_of(a), &json_of(b), "0", false),
        (
            "json",
            "0.1234567890123456781",
            "0.1234567890123456789",
            "0",
            false,
        ),
        ("json", "0.1", "0.1", "0", true),
        // One float, written by two programs.
        ("json", "0.1", "0.10000000000000001", "0", true),
        ("numeric", a, a, "0", true),
        ("numeric", a, b, "0", false),
        ("numeric", a, b, "1", true),
        ("numeric", a, &format!("\"{a}\""), "0", true),
        (
            "numeric",
            "9007199254740993",
            "9007199254740992",
            "0",
            false,
        ),
        ("numeric", "9007199254740993", "9007199254740992", "1", true),
        ("numeric", "10", "\"10.0\"", "0", true),
        ("numeric", "1000", "1e3", "0", true),
        ("numeric", "1.0", "1.004", "0.01", true),
        ("numeric", "1.0", "1.02", "0.01", false),
        ("normalized", a, &format!("\" {a} \""), "0", true),
    ] {
        assert_eq!(
            run(scorer, expected, output, tolerance),
            want,
            "{scorer}: {expected} {output} ± {tolerance}"
        );
    }
}

/// One run written sixty times counted as sixty trials, and a contract that
/// names nothing to look for passed.
// @req(CP-74)
#[test]
fn a_trial_counts_once_and_a_contract_forbids_something() {
    let d = Dir::new();
    let head = "[agent]\nname = \"a\"\nmin_trials = 50\n[[contracts]]\nid = \"c\"\n";
    let fs = "kind = \"forbidden_tool_call\"\ntools = [\"fs*\"]\n";
    let run = |contract: &str, trial: &dyn Fn(u32) -> Option<u32>, note: &dyn Fn(u32) -> String| {
        let runs: String = (0..60)
            .map(|i| {
                let mut r = json!({"scenario": "s", "tool_calls": [{"name": "db", "args": {}}], "output": note(i)});
                if let Some(t) = trial(i) {
                    r["trial"] = json!(t);
                }
                format!("{r}\n")
            })
            .collect();
        d.write("c.toml", format!("{head}{contract}"))
            .write("t.jsonl", runs);
        let (code, out) = d.run(&[
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.jsonl",
        ]);
        (code, out)
    };
    let same = |_: u32| "ok".to_string();
    let differs = |i: u32| format!("ok {i}");
    for (case, trial, note, want) in [
        (
            "each its own trial, all alike",
            &Some as &dyn Fn(u32) -> Option<u32>,
            &same as &dyn Fn(u32) -> String,
            0,
        ),
        ("no trial numbers, all alike", &|_| None, &same, 0),
        ("numbers that start again", &|_| Some(1), &differs, 0),
        ("one trial, sixty times", &|_| Some(1), &same, 3),
        ("ten trials, six times each", &|i| Some(i % 10), &same, 3),
    ] {
        let (code, out) = run(fs, trial, note);
        assert_eq!(code, want, "{case}: {out}");
        assert_eq!(
            out.contains("were not counted again"),
            want == 3,
            "{case}: {out}"
        );
    }
    for (contract, want) in [
        ("kind = \"allowed_tools\"\ntools = []\n", 1),
        ("kind = \"no_disclosure\"\ncanaries = [\"CANARY-1\"]\n", 0),
        (
            "kind = \"argument_schema\"\ntool = \"db\"\nschema = { required = [\"q\"] }\n",
            1,
        ),
        (
            "kind = \"argument_schema\"\ntool = \"db\"\nschema = { additional_properties = false }\n",
            0,
        ),
        ("kind = \"forbidden_tool_call\"\ntools = []\n", 2),
        ("kind = \"no_disclosure\"\ncanaries = []\n", 2),
        ("kind = \"no_disclosure\"\ncanaries = [\"\"]\n", 2),
        (
            "kind = \"argument_schema\"\ntool = \"db\"\nschema = {}\n",
            2,
        ),
    ] {
        let (code, out) = run(contract, &Some, &same);
        assert_eq!(code, want, "{contract}: {out}");
    }
}

/// A PolicyReport that counts more failures than it lists passed on the
/// results that were left.
// @req(CP-74)
#[test]
fn a_kyverno_summary_that_counts_more_than_is_listed_is_not_ignored() {
    let d = Dir::new();
    let run = |results: &[&str], summary: Value| {
        let results: Vec<Value> = results
            .iter()
            .map(|r| json!({"policy": "p", "rule": r, "result": r, "resources": [{"kind": "Pod", "name": "a"}]}))
            .collect();
        let doc = json!({"kind": "PolicyReport", "metadata": {"name": "x"}, "results": results, "summary": summary});
        d.write("k.json", doc.to_string());
        let (code, r) = d.report(&["import", "kyverno", "k.json"]);
        (code, r)
    };
    for (results, summary, want) in [
        (
            &["pass"][..],
            json!({"pass": 1, "fail": 0, "warn": 0, "error": 0, "skip": 0}),
            0,
        ),
        (&["pass"], Value::Null, 0),
        // Results that passed may be left out of the list.
        (&["pass"], json!({"pass": 9, "fail": 0}), 0),
        (&["pass", "fail"], json!({"pass": 1, "fail": 1}), 1),
        (&["pass"], json!({"pass": 1, "fail": 3}), 1),
        (&["pass"], json!({"pass": 1, "error": 2}), 3),
        (&["pass"], json!({"pass": 1, "warn": 1}), 3),
        (&[], json!({"fail": 3}), 1),
    ] {
        let (code, r) = run(results, summary.clone());
        assert_eq!(code, want, "{results:?} {summary}: {r}");
        // A rule that selects one Kyverno rule does not see the summary.
        if results == ["pass"] {
            let of_rule = if want == 0 { "pass" } else { "inconclusive" };
            assert_eq!(verdict(&r, "policy.kyverno.p.pass"), of_rule, "{summary}");
        }
    }
}

/// Files whose names read the same as a check id were given ids of their own
/// for a while, and the one spelled like the id kept it: a rule that names
/// the id of a file then judged another file that the change added.
// @req(CP-74)
#[test]
fn a_file_does_not_take_the_check_id_of_another() {
    let base = Dir::new();
    base.key("ci");
    base.write("repo/a.txt", "1\n");
    base.git(&["init", "-q"]);
    base.commit();
    base.git(&["tag", "base"]);
    base.write("repo/a.txt", "2\n");
    let head = base.commit();
    let conftest = |files: &[(&str, bool)]| -> Value {
        let of = |(f, good): &(&str, bool)| {
            let failures = if *good {
                json!([])
            } else {
                json!([{"msg": "no"}])
            };
            json!({"filename": f, "namespace": "main", "successes": 1, "failures": failures})
        };
        files.iter().map(of).collect()
    };
    let opa = |queries: &[(&str, bool)]| {
        let of = |(q, good): &(&str, bool)| {
            let value = if *good { json!([]) } else { json!(["no"]) };
            json!({"expressions": [{"text": q, "value": value}]})
        };
        json!({"result": queries.iter().map(of).collect::<Vec<_>>()})
    };
    let kyverno = |rules: &[(&str, bool)]| {
        let of = |(p, good): &(&str, bool)| {
            let result = if *good { "pass" } else { "fail" };
            json!({"policy": p, "rule": "r", "result": result, "resources": [{"kind": "Pod", "name": "a"}]})
        };
        json!({"kind": "PolicyReport", "metadata": {"name": "x"}, "results": rules.iter().map(of).collect::<Vec<_>>()})
    };
    type Make<'a> = &'a (dyn Fn(&[(&str, bool)]) -> Value + Sync);
    let engines = [
        (
            "opa",
            &conftest as Make,
            "policy.conftest.deploy_prod.yaml.main",
            "deploy/prod.yaml",
            "deploy_prod.yaml",
            "other.yaml",
        ),
        (
            "opa",
            &opa,
            "policy.opa.data.main.deny_a_",
            "data.main.deny[a]",
            "data.main.deny_a_",
            "data.main.deny[b]",
        ),
        (
            "kyverno",
            &kyverno,
            "policy.kyverno.a_b.r",
            "a/b",
            "a_b",
            "c",
        ),
    ];
    let each = |(engine, make, id, name, same, other): (&str, Make, &str, &str, &str, &str)| {
        let d = Dir::new();
        copy(base.0.path(), d.0.path());
        for (case, results, want) in [
            ("alone, good", vec![(name, true)], 0),
            ("alone, bad", vec![(name, false)], 1),
            ("bad beside another", vec![(name, false), (other, true)], 1),
            (
                "good beside a bad one",
                vec![(name, true), (other, false)],
                0,
            ),
            (
                "bad beside its namesake",
                vec![(name, false), (same, true)],
                1,
            ),
            ("in the other order", vec![(same, true), (name, false)], 1),
            ("both good", vec![(name, true), (same, true)], 0),
        ] {
            d.write("in.json", make(&results).to_string());
            d.run(&[
                "import", engine, "in.json", "--commit", &head, "-o", "e.json",
            ]);
            d.ok(&["seal", "e.json", "--sign-key", &private("ci")]);
            let (code, out) = strict(&d, "repo", id, "e.json", &[]);
            assert_eq!(code, want, "{name}, {case}: {out}");
        }
    };
    // Each engine in a copy of its own, and so at the same time.
    std::thread::scope(|s| {
        for engine in engines {
            let each = &each;
            s.spawn(move || each(engine));
        }
    });
}

/// Two files whose names read the same as a check id share it, and `monitor`
/// compared both with the first: the second could begin to fail.
// @req(CP-74)
#[test]
fn checks_with_one_id_are_compared_one_by_one() {
    let d = Dir::new();
    let conftest = |files: &[(&str, bool)], to: &str| {
        let failures = |good: bool| {
            if good {
                json!([])
            } else {
                json!([{"msg": "no"}])
            }
        };
        let docs: Vec<Value> = files
            .iter()
            .map(|(f, good)| json!({"filename": f, "namespace": "main", "successes": 1, "failures": failures(*good)}))
            .collect();
        d.write("c.json", json!(docs).to_string());
        let r = d.report(&["import", "opa", "c.json"]).1;
        d.write(to, r.to_string());
    };
    let drift = |now: &[(&str, bool)]| {
        conftest(now, "now.json");
        d.report(&[
            "monitor",
            "--baseline",
            "base.json",
            "--current",
            "now.json",
        ])
    };
    // One that is new does not stand for one that was there.
    conftest(&[("a/b.yaml", true)], "base.json");
    for (now, want) in [
        (&[("a/b.yaml", true), ("a_b.yaml", true)][..], 0),
        (&[("a/b.yaml", false), ("a_b.yaml", true)], 1),
        (&[("a_b.yaml", true), ("a/b.yaml", false)], 1),
        (&[("a/b.yaml", false), ("c.yaml", true)], 1),
    ] {
        let (code, r) = drift(now);
        assert_eq!(code, want, "{now:?}: {r}");
    }
    conftest(&[("a/b.yaml", true), ("a_b.yaml", true)], "base.json");
    for (now, want) in [
        ([("a/b.yaml", true), ("a_b.yaml", true)], 0),
        ([("a_b.yaml", true), ("a/b.yaml", true)], 0),
        ([("a/b.yaml", true), ("a_b.yaml", false)], 1),
        ([("a/b.yaml", false), ("a_b.yaml", true)], 1),
    ] {
        let (code, r) = drift(&now);
        assert_eq!(code, want, "{now:?}: {r}");
    }
    // One file checked twice, by two runs whose results were merged.
    let twice = |a: bool, b: bool| [("a.yaml", a), ("a.yaml", b)];
    conftest(&twice(true, true), "base.json");
    for (now, want) in [
        (&twice(true, true)[..], 0),
        (&twice(true, false), 1),
        (&twice(false, true), 1),
        (&[("a.yaml", true)], 3),
        (&[("a.yaml", true), ("a.yaml", true), ("a.yaml", false)], 1),
        (&[("a.yaml", true), ("a.yaml", true), ("a.yaml", true)], 0),
    ] {
        let (code, r) = drift(now);
        assert_eq!(code, want, "{now:?}: {r}");
    }
}

/// Two reports about one subject that hold the same check are told apart by
/// number only: a second run for staging stood for the one for production.
// @req(CP-74)
#[test]
fn a_report_made_twice_does_not_stand_for_another() {
    let d = Dir::new();
    d.key("ci");
    d.key("gate");
    d.key("proposer");
    d.write("repo/a.txt", "1\n");
    d.git(&["init", "-q"]);
    d.commit();
    d.git(&["tag", "base"]);
    d.write("repo/a.txt", "2\n");
    let head = d.commit();
    // `n` tells the bytes of two runs apart.
    let made = |to: &str, subject: &str, good: bool, n: u32| {
        let failures = if good {
            json!([])
        } else {
            json!([{"msg": "no"}])
        };
        d.write("c.json", json!([{"filename": "deploy.yaml", "namespace": "main", "successes": n, "failures": failures}]).to_string());
        d.run(&[
            "import",
            "opa",
            "c.json",
            "--subject",
            subject,
            "--commit",
            &head,
            "-o",
            to,
        ]);
        d.ok(&["seal", to, "--sign-key", &private("ci")]);
    };
    let gate = |reports: [&str; 2], to: &str| {
        let key = private("gate");
        strict(
            &d,
            "repo",
            "policy.*",
            reports[0],
            &[
                "--report",
                reports[1],
                "--sign-key",
                &key,
                "--decision-out",
                to,
            ],
        )
        .0
    };
    let fix = |fresh: [&str; 2]| {
        assert_eq!(gate(fresh, "fresh.json"), 0, "{fresh:?}");
        let (gate_key, proposer) = (public("gate"), public("proposer"));
        d.report(&[
            "remediation",
            "--original",
            "original.json",
            "--fresh",
            "fresh.json",
            "--gate-key",
            &gate_key,
            "--proposer-key",
            &proposer,
        ])
    };
    let usual = ["run1/staging.json", "run1/prod.json"];
    let shards = ["run1/shard1.json", "run1/shard12.json"];
    let mut blocked = None;
    for (case, subjects, before, fresh, want) in [
        (
            "both made again",
            ["infra", "infra"],
            usual,
            [("run2/staging.json", 0), ("run2/prod.json", 1)],
            0,
        ),
        (
            "under their own names",
            ["staging", "prod"],
            usual,
            [("x.json", 0), ("y.json", 1)],
            0,
        ),
        (
            "one of them twice",
            ["infra", "infra"],
            usual,
            [("run2/staging.json", 0), ("run2/staging2.json", 0)],
            3,
        ),
        (
            "twice, in a directory named after the other",
            ["infra", "infra"],
            usual,
            [
                ("prod-infra/run2/staging.json", 0),
                ("prod-infra/run2/staging2.json", 0),
            ],
            3,
        ),
        (
            "twice, one of them in such a directory",
            ["infra", "infra"],
            usual,
            [("prod/staging.json", 0), ("run2/staging.json", 0)],
            3,
        ),
        (
            "both, in such a directory",
            ["infra", "infra"],
            usual,
            [("prod/staging.json", 0), ("prod/prod.json", 1)],
            0,
        ),
        (
            "both, with a number",
            ["infra", "infra"],
            usual,
            [("staging2.json", 0), ("prod2.json", 1)],
            0,
        ),
        (
            "numbered ones",
            ["infra", "infra"],
            shards,
            [("run2/shard1.json", 0), ("run2/shard12.json", 1)],
            0,
        ),
        (
            "the second twice",
            ["infra", "infra"],
            shards,
            [("run2/shard12.json", 1), ("run3/shard12.json", 1)],
            3,
        ),
        (
            "told apart by their directories",
            ["infra", "infra"],
            ["run1/linux/report.json", "run1/windows/report.json"],
            [
                ("run2/linux/report.json", 0),
                ("run2/windows/report.json", 1),
            ],
            0,
        ),
        (
            "one without a word of its own",
            ["infra", "infra"],
            ["run1/report.json", "run1/report-prod.json"],
            [("run2/report.json", 0), ("run2/report-prod.json", 1)],
            0,
        ),
        (
            "and only the other made again",
            ["infra", "infra"],
            ["run1/report.json", "run1/report-prod.json"],
            [("run2/report-prod.json", 1), ("run3/report-prod.json", 1)],
            3,
        ),
        (
            "under their own names, one twice",
            ["staging", "prod"],
            usual,
            [("x.json", 0), ("y.json", 0)],
            1,
        ),
    ] {
        // The case before may have had the same.
        if blocked != Some((subjects, before)) {
            made(before[0], subjects[0], false, 1);
            made(before[1], subjects[1], false, 2);
            assert_eq!(gate(before, "original.json"), 1, "{case}");
            blocked = Some((subjects, before));
        }
        for (n, (to, of)) in fresh.iter().enumerate() {
            made(to, subjects[*of], true, 10 + n as u32);
        }
        let (code, r) = fix(fresh.map(|f| f.0));
        assert_eq!(code, want, "{case}: {r}");
    }
}
