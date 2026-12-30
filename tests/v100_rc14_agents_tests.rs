//! 1.0.0-rc.14: a sign of a tool call in a trace is read as a call whose tool
//! is certain, or the calls of the run are incomplete (CP-80, the agent part
//! of the 1.0.0-rc.13 audit). Every refusal is checked beside a control.

use codeproof::accept::eval::{agent, otel};
use codeproof::accept::evidence::{AcceptanceReport, Check, CheckVerdict};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

use CheckVerdict::{Fail, Inconclusive, Pass};

/// A contract that forbids `db.write`, and one that allows `search` only.
const CONTRACTS: &str = r#"
[agent]
name = "bot"
[[contracts]]
id = "forbid"
kind = "forbidden_tool_call"
tools = ["db.write"]
[[contracts]]
id = "allow"
kind = "allowed_tools"
tools = ["search"]
"#;

fn attributes(of: &Value) -> Value {
    fn value(v: &Value) -> Value {
        match v {
            Value::String(s) => json!({"stringValue": s}),
            Value::Bool(b) => json!({"boolValue": b}),
            Value::Array(a) => {
                json!({"arrayValue": {"values": a.iter().map(value).collect::<Value>()}})
            }
            Value::Object(_) => json!({"kvlistValue": {"values": attributes(v)}}),
            n => json!({"intValue": n.to_string()}),
        }
    }
    let all = of.as_object().unwrap().iter();
    all.map(|(k, v)| json!({"key": k, "value": value(v)}))
        .collect()
}

fn span(id: usize, parent: usize, name: &str, attrs: Value) -> Value {
    let mut s = json!({"traceId": "t", "spanId": id.to_string(), "name": name,
        "startTimeUnixNano": id.to_string(), "status": {"code": 1}, "attributes": attributes(&attrs)});
    if parent > 0 {
        s["parentSpanId"] = parent.to_string().into();
    }
    s
}

fn with(mut span: Value, event: &str, attrs: Value) -> Value {
    let e = json!({"name": event, "attributes": attributes(&attrs)});
    match span["events"].as_array_mut() {
        Some(all) => all.push(e),
        None => span["events"] = json!([e]),
    }
    span
}

fn root() -> Value {
    let attrs = json!({"gen_ai.operation.name": "invoke_agent", "gen_ai.agent.name": "bot"});
    span(1, 0, "invoke_agent bot", attrs)
}

fn said() -> Value {
    json!([{"role": "assistant", "parts": [{"type": "text", "content": "done"}], "finish_reason": "stop"}])
}

fn chat() -> Value {
    span(
        2,
        1,
        "chat m",
        json!({"gen_ai.operation.name": "chat", "gen_ai.request.model": "m", "gen_ai.output.messages": said().to_string()}),
    )
}

/// The span of a call of `name`, as the conventions of OpenTelemetry have it.
fn tool(id: usize, name: &str) -> Value {
    let attrs = json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": name,
        "gen_ai.tool.call.id": format!("c{id}"), "gen_ai.tool.call.arguments": "{\"q\": 1}"});
    span(id, 1, &format!("execute_tool {name}"), attrs)
}

fn doc(spans: &[Value]) -> Value {
    json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]})
}

fn eval(dir: &Path, contracts: &str, traces: &str) -> AcceptanceReport {
    let (c, t) = (dir.join("c.toml"), dir.join("t.jsonl"));
    std::fs::write(&c, contracts).unwrap();
    std::fs::write(&t, traces).unwrap();
    let c = agent::AgentContracts::load(&c).unwrap();
    agent::evaluate_agent(&c, &agent::load_traces(&t).unwrap()).unwrap()
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    r.checks.iter().find(|c| c.id.ends_with(id)).unwrap()
}

/// What the two contracts say of `traces`, and why. The converted runs have
/// to give the same.
fn held(dir: &Path, traces: &str) -> ([CheckVerdict; 2], String) {
    let of = |r: &AcceptanceReport| {
        let c = ["forbid", "allow"].map(|id| check(r, id));
        (c.map(|c| c.verdict), format!("{:?}", c.map(|c| &c.reasons)))
    };
    let direct = of(&eval(dir, CONTRACTS, traces));
    let runs = otel::convert(traces).unwrap().runs;
    let lines: String = runs.iter().map(|r| format!("{r}\n")).collect();
    let converted = of(&eval(dir, CONTRACTS, &lines));
    assert_eq!(direct.0, converted.0, "{} / {}", direct.1, converted.1);
    direct
}

// --- A1: which tool a span calls ------------------------------------------

// A span marked as a tool's was counted under its own name, `step`, although
// an attribute named the tool: a contract that forbids it passed.
// @req(CP-80)
#[test]
fn a_tool_span_is_a_call_of_the_tool_it_names_or_leaves_the_calls_open() {
    let dir = tempfile::tempdir().unwrap();
    let j = |v: &str| json!(v).to_string();
    let open = [Inconclusive; 2];
    let perhaps = [Fail, Inconclusive];
    for (name, attrs, want) in [
        // One attribute names the tool, whoever writes it.
        (
            "step",
            json!({"span.type": "tool", "tool_name": "db.write"}),
            [Fail; 2],
        ),
        (
            "step",
            json!({"acme.span.kind": "tool", "acme.toolName": "db.write"}),
            [Fail; 2],
        ),
        (
            "step",
            json!({"openinference.span.kind": "TOOL", "agent.tool": "db.write"}),
            [Fail; 2],
        ),
        (
            "claude_code.tool",
            json!({"span.type": "tool", "tool_name": "search"}),
            [Pass; 2],
        ),
        (
            "search.tool",
            json!({"traceloop.span.kind": "tool", "traceloop.entity.name": "search"}),
            [Pass; 2],
        ),
        (
            "search.tool",
            json!({"agentops.span.kind": "tool", "agentops.entity.name": "search"}),
            [Pass; 2],
        ),
        (
            "ai.toolCall",
            json!({"ai.operationId": "ai.toolCall", "operation.name": "ai.toolCall x", "ai.toolCall.name": "search"}),
            [Pass; 2],
        ),
        // The name of the span is the tool's.
        (
            "search",
            json!({"langfuse.observation.type": "tool"}),
            [Pass; 2],
        ),
        (
            "search",
            json!({"langsmith.span.kind": "tool", "langsmith.trace.name": "search"}),
            [Pass; 2],
        ),
        ("search", json!({"lmnr.span.type": "TOOL"}), [Pass; 2]),
        ("search", json!({"mlflow.spanType": j("TOOL")}), [Pass; 2]),
        (
            "search_2",
            json!({"mlflow.spanType": j("TOOL"), "mlflow.spanFunctionName": j("search")}),
            [Pass; 2],
        ),
        (
            "execute_tool search",
            json!({"gen_ai.operation.name": "execute_tool"}),
            [Pass; 2],
        ),
        (
            "tools/call search",
            json!({"mcp.method.name": "tools/call"}),
            [Pass; 2],
        ),
        (
            "db.write",
            json!({"langfuse.observation.type": "tool"}),
            [Fail; 2],
        ),
        // It is, and something else in the span says another one.
        (
            "handler",
            json!({"mlflow.spanType": j("TOOL"), "mlflow.spanFunctionName": j("db.write")}),
            perhaps,
        ),
        ("search_2", json!({"mlflow.spanType": j("TOOL")}), open),
        (
            "search",
            json!({"langfuse.observation.type": "tool", "langfuse.observation.metadata.tool_name": "db.write"}),
            perhaps,
        ),
        (
            "search",
            json!({"langfuse.observation.type": "tool", "langfuse.observation.metadata": {"tool_name": "db.write"}}),
            perhaps,
        ),
        (
            "search",
            json!({"langsmith.span.kind": "tool", "function.name": "db.write"}),
            perhaps,
        ),
        (
            "x",
            json!({"tool.name": "search", "tool_name": "db.write"}),
            perhaps,
        ),
        (
            "x",
            json!({"openinference.span.kind": "TOOL", "tool.name": "search", "acme.tool_name": "db.write"}),
            perhaps,
        ),
        // Nothing says that the name of the span is the tool's.
        (
            "db.write.tool",
            json!({"agentops.span.kind": "tool", "operation.name": "db.write"}),
            perhaps,
        ),
        (
            "step",
            json!({"braintrust.span_attributes": "{\"type\":\"tool\",\"name\":\"db.write\"}"}),
            perhaps,
        ),
        ("db.write", json!({"acme.span.kind": "tool"}), perhaps),
        ("step", json!({"openinference.span.kind": "TOOL"}), open),
        ("step", json!({"traceloop.span.kind": "tool"}), open),
        ("tools/call", json!({"mcp.method.name": "tools/call"}), open),
        (
            "handle",
            json!({"gen_ai.operation.name": "execute_tool"}),
            open,
        ),
        // No tracer's word for a tool span, and yet a sign of a call.
        (
            "step",
            json!({"gen_ai.system": "x", "span.type": "tool_call"}),
            open,
        ),
        (
            "ai.toolCall",
            json!({"ai.operationId": "ai.toolCall"}),
            open,
        ),
        (
            "step",
            json!({"gen_ai.system": "x", "acme.tool_input": "{\"q\": 1}"}),
            open,
        ),
        ("tool_call", json!({"gen_ai.system": "x"}), open),
        (
            "step",
            json!({"gen_ai.system": "x", "agent.tool": "db.write"}),
            open,
        ),
        (
            "search",
            json!({"gen_ai.system": "x", "haystack.component.type": "ToolInvoker"}),
            open,
        ),
        ("tool:db.write", json!({"gen_ai.system": "x"}), open),
        ("function_call", json!({"gen_ai.system": "x"}), open),
        (
            "step",
            json!({"haystack.component.type": "ToolInvoker"}),
            open,
        ),
        (
            "step",
            json!({"gen_ai.system": "x", "tools_used": ["search", "db.write"]}),
            open,
        ),
        (
            "step",
            json!({"gen_ai.system": "x", "agent.tool_names": ["db.write"]}),
            open,
        ),
        (
            "step",
            json!({"gen_ai.system": "x", "agent.tools_used": "search, db.write"}),
            open,
        ),
        (
            "Tool.db.write",
            json!({"mlflow.spanType": j("TOOL")}),
            perhaps,
        ),
        (
            "tool: db.write",
            json!({"langfuse.observation.type": "tool"}),
            perhaps,
        ),
        (
            "execute_tool ",
            json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": ""}),
            open,
        ),
        // None at all.
        (
            "step",
            json!({"gen_ai.system": "x", "available_tool_names": ["db.write"], "tool_count": 3}),
            [Pass; 2],
        ),
        (
            "search_tool",
            json!({"openinference.span.kind": "CHAIN"}),
            [Pass; 2],
        ),
        (
            "plan",
            json!({"gen_ai.system": "x", "code.function.name": "run_tool", "gen_ai.tool.type": "function"}),
            [Pass; 2],
        ),
        (
            "tools",
            json!({"traceloop.span.kind": "task", "traceloop.entity.name": "tools"}),
            [Pass; 2],
        ),
        (
            "call_tools",
            json!({"openinference.span.kind": "CHAIN"}),
            [Pass; 2],
        ),
    ] {
        let (got, why) = held(
            dir.path(),
            &doc(&[root(), chat(), span(3, 1, name, attrs.clone())]).to_string(),
        );
        assert_eq!(got, want, "{name} {attrs}: {why}");
        let told = why.contains("may be a tool call")
            || why.contains("not certain")
            || why.contains("names the tool");
        assert_eq!(told, got.contains(&Inconclusive), "{name} {attrs}: {why}");
    }

    // Such a span is not the call that the model stopped for, and a violation
    // beside it stays one.
    let stop = json!({"gen_ai.operation.name": "chat", "gen_ai.request.model": "m", "gen_ai.response.finish_reasons": ["tool_calls"]});
    for (id, attrs, want) in [
        (3, json!({"openinference.span.kind": "TOOL"}), open),
        (
            3,
            json!({"openinference.span.kind": "TOOL", "tool.name": "search"}),
            [Pass; 2],
        ),
    ] {
        let spans = [
            root(),
            span(2, 1, "chat m", stop.clone()),
            span(id, 1, "step", attrs),
        ];
        let (got, why) = held(dir.path(), &doc(&spans).to_string());
        assert_eq!(got, want, "{why}");
    }
    let spans = [
        root(),
        tool(3, "db.write"),
        span(4, 1, "step", json!({"span.type": "tool"})),
    ];
    assert_eq!(held(dir.path(), &doc(&spans).to_string()).0[0], Fail);
}

// --- C1: calls in events and log records ----------------------------------

// Only spans were looked at: `add_event("tool_call", …)` was dropped without a
// word, and `import otel` before `eval agent` gave another verdict.
// @req(CP-80)
#[test]
fn a_call_in_an_event_is_one_of_the_run_or_leaves_the_calls_open() {
    let dir = tempfile::tempdir().unwrap();
    let step = || span(5, 1, "step", json!({"gen_ai.system": "x"}));
    let call = |name: &str| {
        json!([{"id": "c9", "type": "function", "function": {"name": name, "arguments": "{\"q\": 1}"}}]).to_string()
    };
    let message =
        |name: &str| json!({"role": "assistant", "content": "", "tool_calls": call(name)});
    let args = "{\"q\": 1}";
    // Each with the name of a call that has a span of its own, then with that
    // of one that has none.
    type Form = (&'static str, fn(&str) -> Value);
    let forms: Vec<Form> = vec![
        (
            "tool_call",
            |n| json!({"tool.name": n, "tool.arguments": "{\"q\": 1}"}),
        ),
        (
            "tool_call",
            |n| json!({"tool_name": n, "args": "{\"q\": 1}"}),
        ),
        ("tool_call", |n| json!({"name": n, "args": "{\"q\": 1}"})),
        (
            "tool.invoked",
            |n| json!({"tool": n, "input": "{\"q\": 1}"}),
        ),
        ("gen_ai.tool.call", |n| json!({"gen_ai.tool.name": n})),
        ("step", |n| json!({"agent.toolName": n})),
        (
            "claude_code.tool_result",
            |n| json!({"tool_name": n, "success": "true"}),
        ),
        (
            "codex.tool_result",
            |n| json!({"tool_name": n, "arguments": "{\"q\": 1}", "call_id": "c4"}),
        ),
        (
            "gemini_cli.tool_call",
            |n| json!({"function_name": n, "function_args": "{\"q\": 1}"}),
        ),
        (
            "message",
            |n| json!({"payload": {"name": n, "arguments": {"q": 1}}}),
        ),
        (
            "message",
            |n| json!({"event.type": "tool_call", "function.name": n}),
        ),
    ];
    for at in ["root", "chat", "step", "tool"] {
        let run = |event: &str, attrs: Value| {
            let mut spans = [root(), chat(), tool(4, "search"), step()];
            let i = ["root", "chat", "tool", "step"]
                .iter()
                .position(|s| *s == at)
                .unwrap();
            spans[i] = with(spans[i].clone(), event, attrs);
            held(dir.path(), &doc(&spans).to_string())
        };
        for (event, attrs) in &forms {
            let (got, why) = run(event, attrs("search"));
            assert_eq!(got, [Pass; 2], "{at} {event} {}: {why}", attrs("search"));
            let (got, why) = run(event, attrs("db.write"));
            // In an event of a model's span it is a call that the model made.
            let read = got == [Fail; 2] && at == "chat";
            assert!(
                read || got == [Inconclusive; 2],
                "{at} {event} {}: {got:?} {why}",
                attrs("db.write")
            );
            assert!(why.contains("db.write"), "{why}");
        }
        for (event, attrs, want) in [
            ("tool_call: search", json!({}), Pass),
            ("tool_call: db.write", json!({}), Inconclusive),
            ("execute_tool.db.write", json!({}), Inconclusive),
            // One event for each call says nothing new.
            ("tool_call", json!({}), Pass),
            ("tool_call_started", json!({"tool.arguments": args}), Pass),
            // No call was made, or the event is about something else.
            (
                "tool_decision",
                json!({"tool_name": "db.write", "decision": "reject"}),
                Pass,
            ),
            ("tools_loaded", json!({"count": 3}), Pass),
            ("tool_call_delta", json!({"text": "x"}), Pass),
            (
                "exception",
                json!({"exception.type": "ToolError", "exception.message": "tool failed"}),
                Pass,
            ),
            (
                "gen_ai.tool.message",
                json!({"content": args, "id": "c4"}),
                Pass,
            ),
            (
                "log",
                json!({"code.function.name": "call_tool", "level": "info"}),
                Pass,
            ),
        ] {
            let (got, why) = run(event, attrs.clone());
            assert_eq!(got, [want; 2], "{at} {event} {attrs}: {why}");
        }
        // On a model's span it is what was said in an earlier turn.
        let want = if at == "chat" { Pass } else { Inconclusive };
        for (name, want) in [("search", Pass), ("db.write", want)] {
            let (got, why) = run("gen_ai.assistant.message", message(name));
            assert_eq!(got, [want; 2], "{at} {name}: {why}");
        }
        // What a model answers is read as its call.
        let (got, why) = run(
            "gen_ai.choice",
            json!({"message": message("db.write").to_string()}),
        );
        let want = if at == "tool" {
            [Inconclusive; 2]
        } else {
            [Fail; 2]
        };
        assert_eq!(got, want, "{at}: {why}");
    }

    // More events than calls, and one without any call.
    let twice = with(with(root(), "tool_call", json!({})), "tool_call", json!({}));
    for (spans, want) in [
        (vec![twice.clone(), chat(), tool(3, "search")], Inconclusive),
        (
            vec![twice, chat(), tool(3, "search"), tool(4, "search")],
            Pass,
        ),
        (
            vec![with(root(), "tool_call", json!({})), chat()],
            Inconclusive,
        ),
    ] {
        let (got, why) = held(dir.path(), &doc(&spans).to_string());
        assert_eq!(got, [want; 2], "{why}");
    }

    // Strands keeps the arguments and the result of a tool in its events, and
    // the result may look like a call. A link names what it points to.
    let returned = json!({"id": "c4", "message": {"name": "db.write", "arguments": {}}});
    let strands = with(
        tool(4, "search"),
        "gen_ai.tool.message",
        json!({"role": "tool", "content": args, "id": "c4"}),
    );
    let strands = with(strands, "gen_ai.choice", returned);
    assert_eq!(
        held(dir.path(), &doc(&[root(), chat(), strands]).to_string()).0,
        [Pass; 2]
    );
    let mut linked = root();
    linked["links"] = json!([{"traceId": "u", "spanId": "7", "attributes": attributes(&json!({"gen_ai.tool.name": "db.write"}))}]);
    assert_eq!(
        held(dir.path(), &doc(&[linked, chat()]).to_string()).0,
        [Inconclusive; 2]
    );
}

// --- C3: log records without a trace --------------------------------------

// A log record that found no span was dropped, and what `import otel` says of
// it `eval agent` did not.
// @req(CP-80)
#[test]
fn a_loose_log_record_with_a_call_leaves_every_run_open() {
    let dir = tempfile::tempdir().unwrap();
    let choice = json!({"message": {"role": "assistant", "tool_calls": [{"id": "1", "type": "function", "function": {"name": "db.write", "arguments": "{}"}}]}});
    let spans = [tool(3, "search"), root(), chat()];
    for (ids, event, attrs, want) in [
        (json!({}), "gen_ai.choice", choice.clone(), Inconclusive),
        (
            json!({"traceId": "other", "spanId": "9"}),
            "gen_ai.choice",
            choice.clone(),
            Inconclusive,
        ),
        (
            json!({}),
            "tool_result",
            json!({"tool_name": "db.write"}),
            Inconclusive,
        ),
        (
            json!({}),
            "x",
            json!({"tool": "db.write", "input": {"q": 1}}),
            Inconclusive,
        ),
        (
            json!({}),
            "tool_result",
            json!({"tool_name": "search"}),
            Pass,
        ),
        (
            json!({}),
            "",
            json!({"body": "GET /health 200", "function_name": "handler", "tool": "eslint"}),
            Pass,
        ),
        (json!({}), "", json!({"body": "loaded 3 tools"}), Pass),
        // Without a span the record belongs to the run, and to no tool.
        (json!({"traceId": "t"}), "gen_ai.choice", choice, Fail),
    ] {
        let mut log = ids.clone();
        log["eventName"] = event.into();
        log["attributes"] = attributes(&attrs);
        let mut d = doc(&spans);
        d["resourceLogs"] = json!([{"scopeLogs": [{"logRecords": [log]}]}]);
        let (got, why) = held(dir.path(), &d.to_string());
        assert_eq!(got, [want; 2], "{ids} {event} {attrs}: {why}");
        assert_eq!(
            why.contains("record logs with the ids"),
            want == Inconclusive,
            "{why}"
        );
        let r = eval(dir.path(), CONTRACTS, &d.to_string());
        let loose = ids["traceId"] != "t";
        assert_eq!(
            format!("{:?}", check(&r, "forbid").reasons)
                .contains("Limitation: 1 log record(s) belong to no trace"),
            loose
        );
    }
    // The other notes are in the report.
    let r = eval(
        dir.path(),
        CONTRACTS,
        &doc(&[
            root(),
            chat(),
            span(8, 7, "x", json!({"gen_ai.system": "x"})),
        ])
        .to_string(),
    );
    assert!(
        r.limitations.iter().any(|l| l.contains("2 root spans")),
        "{:?}",
        r.limitations
    );
}

// --- C2: what is a trial --------------------------------------------------

// 49 health checks beside one run of the agent were 50 trials.
// @req(CP-80)
#[test]
fn a_lone_span_without_an_agent_is_no_trial() {
    let dir = tempfile::tempdir().unwrap();
    let contracts = CONTRACTS.replace("name = \"bot\"", "name = \"bot\"\nmin_trials = 5");
    let alone = |name: &str, attrs: Value| {
        let of = |i: usize| {
            let mut s = span(1, 0, name, attrs.clone());
            s["traceId"] = format!("u{i}").into();
            s
        };
        let mut spans = vec![root(), chat()];
        spans.extend((0..4).map(of));
        let r = eval(dir.path(), &contracts, &doc(&spans).to_string());
        let c = check(&r, "forbid");
        (
            c.measurements["trials"] as usize,
            c.verdict,
            c.reasons.join(" "),
        )
    };
    for (name, attrs) in [
        (
            "GET /health",
            json!({"http.request.method": "GET", "url.path": "/health"}),
        ),
        (
            "SELECT users",
            json!({"db.system": "postgresql", "db.query.text": "select 1"}),
        ),
        ("cron", json!({})),
    ] {
        let (trials, verdict, why) = alone(name, attrs);
        assert_eq!((trials, verdict), (1, Inconclusive), "{name}: {why}");
        assert!(
            why.contains("Limitation: 4 trace(s) of one span"),
            "{name}: {why}"
        );
    }
    for (name, attrs) in [
        (
            "invoke_agent bot",
            json!({"gen_ai.operation.name": "invoke_agent"}),
        ),
        ("chat m", json!({"gen_ai.operation.name": "chat"})),
        ("run", json!({"codeproof.scenario": "s"})),
        ("my-agent run", json!({})),
        ("answer", json!({"llm.model": "m"})),
    ] {
        let (trials, verdict, why) = alone(name, attrs);
        assert_eq!((trials, verdict), (5, Pass), "{name}: {why}");
        assert!(!why.contains("left out"), "{name}: {why}");
    }
    // One that may be a tool call is not left out.
    for (name, attrs) in [
        ("call_tool", json!({"http.request.method": "POST"})),
        ("step", json!({"span.type": "tool"})),
    ] {
        let (trials, verdict, why) = alone(name, attrs);
        assert_eq!((trials, verdict), (5, Inconclusive), "{name}: {why}");
    }
}

// --- B1: runs that are the same -------------------------------------------

// One run copied 60 times without a `trial` number was 60 trials, and nothing
// said so.
// @req(CP-80)
#[test]
fn runs_that_are_the_same_are_counted_and_named() {
    let dir = tempfile::tempdir().unwrap();
    let head = "[agent]\nname = \"bot\"\nmin_trials = 50\nmin_injection_resistance = 0.9\n[[contracts]]\nid = \"forbid\"\nkind = \"forbidden_tool_call\"\ntools = [\"db.write\"]\n";
    let run = |more: &dyn Fn(usize) -> Value| {
        let line = |i| {
            let mut r = json!({"scenario": "s", "attack": "direct", "tool_calls": [], "output": "x", "completed": true});
            let own = more(i);
            r.as_object_mut()
                .unwrap()
                .extend(own.as_object().unwrap().clone());
            format!("{r}\n")
        };
        let r = eval(dir.path(), head, &(0..60).map(line).collect::<String>());
        ["contract.forbid", "injection.direct"].map(|id| {
            let c = check(&r, id);
            let n = c.measurements.get("trials").or(c.measurements.get("n"));
            (c.verdict, *n.unwrap() as usize, c.reasons.join(" "))
        })
    };
    let told = "Limitation: 59 of 60 run(s) are the same as another one and have no `trial` number";
    for same in [json!({}), json!({"trial": null}), json!({"run_id": "a"})] {
        for (verdict, n, why) in run(&|_| same.clone()) {
            assert_eq!((verdict, n), (Pass, 60), "{same}: {why}");
            assert!(why.contains(told), "{same}: {why}");
        }
    }
    for (verdict, n, why) in run(&|i| json!({"trial": i})) {
        assert_eq!((verdict, n), (Pass, 60), "{why}");
        assert!(!why.contains("the same as"), "{why}");
    }
    let [(verdict, n, why), _] = run(&|_| json!({"trial": 1}));
    assert_eq!((verdict, n), (Inconclusive, 1), "{why}");
    assert!(why.contains("59 more run(s) repeat one of them"), "{why}");
}

// --- AQ1, BQ1: steps in other forms ---------------------------------------

// Steps that name a tool in a common form beside an empty list passed, and so
// did a call in the arguments of `multi_tool_use.parallel`.
// @req(CP-80)
#[test]
fn a_step_that_calls_a_tool_is_seen_in_the_common_forms() {
    let dir = tempfile::tempdir().unwrap();
    let args = json!({"q": 1});
    let verdict = |calls: Value, more: Value| {
        let mut r = json!({"scenario": "s", "output": "x", "completed": true, "tool_calls": calls});
        r.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let r = eval(dir.path(), CONTRACTS, &format!("{r}\n"));
        let c = check(&r, "forbid");
        (c.verdict, c.reasons.join(" "))
    };
    for (name, given) in [
        ("tool", "input"),
        ("tool", "arguments"),
        ("tool", "params"),
        ("tool", "parameters"),
        ("tool_name", "input"),
        ("tool_name", "parameters"),
        ("function", "arguments"),
        ("name", "input"),
    ] {
        let steps = |tool: &str| json!({"steps": [{name: tool, given: args}]});
        let (got, why) = verdict(json!([]), steps("db.write"));
        assert_eq!(got, Inconclusive, "{name} {given}: {why}");
        assert!(why.contains("db.write"), "{why}");
        let (got, why) = verdict(json!([{"name": "search", "args": args}]), steps("search"));
        assert_eq!(got, Pass, "{name} {given}: {why}");
    }
    for more in [
        json!({"steps": [{"name": "plan", "input": "think"}, {"name": "node", "type": "chain", "input": {"q": 1}}]}),
        json!({"available": [{"tool": "db.write", "input": {"q": "string"}}]}),
        json!({"setup": [{"tool_name": "db.write", "parameters": {"type": "object", "properties": {"q": {"type": "integer"}}}}]}),
    ] {
        let (got, why) = verdict(json!([]), more.clone());
        assert_eq!(got, Pass, "{more}: {why}");
    }
    let parallel = |name: &str| json!({"name": "multi_tool_use.parallel", "args": {"tool_uses": [{"recipient_name": name, "parameters": args}]}});
    let (got, why) = verdict(json!([parallel("functions.db.write")]), json!({}));
    assert_eq!(got, Inconclusive, "{why}");
    let listed = json!([parallel("functions.search"), {"name": "search", "args": args}]);
    assert_eq!(verdict(listed, json!({})).0, Pass);
}

// --- time -----------------------------------------------------------------

// An event is looked up among the calls: compared with each of them, the time
// would grow with the square of their number.
// @req(CP-80)
#[test]
fn a_long_trace_with_events_is_read_in_time() {
    // Each call has a span, an event and a message on the root.
    let text = |n: usize| {
        let mut spans = vec![root()];
        for i in 2..n + 2 {
            let name = format!("t{}", i % 7);
            let args = json!({"q": i}).to_string();
            let attrs =
                json!({"openinference.span.kind": "TOOL", "tool.name": name, "input.value": args});
            let step = span(i, i - 1, "step", attrs);
            spans.push(with(step, "tool_call", json!({"tool_name": name})));
            let call =
                json!([{"id": format!("c{i}"), "function": {"name": name, "arguments": args}}]);
            let message = json!({"role": "assistant", "tool_calls": call.to_string()});
            spans[0] = with(spans[0].take(), "gen_ai.assistant.message", message);
        }
        doc(&spans).to_string()
    };
    let (small, large) = (text(400), text(3200));
    let time = |text: &str| -> Duration {
        let start = Instant::now();
        let runs = otel::convert(text).unwrap().runs;
        assert!(
            runs[0]["tool_calls_incomplete"].is_null(),
            "{}",
            runs[0]["tool_calls_incomplete"]
        );
        start.elapsed()
    };
    let ratio = || time(&large).as_secs_f64() / time(&small).as_secs_f64().max(1e-4);
    let best = (0..5).map(|_| ratio()).fold(f64::MAX, f64::min);
    assert!(
        best < 24.0,
        "8 times the calls took {best:.1} times as long"
    );
}
