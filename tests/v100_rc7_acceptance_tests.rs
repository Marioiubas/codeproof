//! 1.0.0-rc.7: what cannot be judged says so, and what is protected is
//! protected however it is spelled (CP-75, the acceptance part of the
//! 1.0.0-rc.6 audit). Every refusal is checked beside a control.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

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

fn verdict(report: &Value, id: &str) -> String {
    let checks = report["checks"].as_array().unwrap();
    let c = checks.iter().find(|c| c["id"] == id);
    let c = c.unwrap_or_else(|| panic!("no check {id}: {report}"));
    c["verdict"].as_str().unwrap().to_string()
}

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

fn chat(parent: usize, attrs: Value) -> Value {
    let mut all = json!({"gen_ai.operation.name": "chat"});
    let more = attrs.as_object().unwrap().clone();
    all.as_object_mut().unwrap().extend(more);
    span(parent, "chat gpt", all)
}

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

/// What is said of a run or of a report, whichever part says it.
fn reasons(report: &Value) -> String {
    let checks = report["checks"].as_array().unwrap();
    let all = checks.iter().map(|c| c["reasons"].to_string());
    all.collect::<Vec<_>>().join(" ")
}

/// The version-control repository `repo` with one commit tagged `base`.
fn repository(files: &[(&str, &str)]) -> Dir {
    let d = Dir::new();
    std::fs::create_dir_all(d.path("repo")).unwrap();
    d.git(&["init", "-q"]);
    for (name, text) in files {
        d.write(&format!("repo/{name}"), text);
    }
    d.commit();
    d.git(&["tag", "base"]);
    d
}

/// A report whose one check passes.
fn passing(kind: &str, name: &str, version: Option<&str>) -> Value {
    let c = json!({"id": "m.a", "title": "t", "kind": "observed", "verdict": "pass"});
    let mut r = json!({"schema_version": "1.0", "tool_version": "x", "generated_at": "2026-12-22T00:00:00Z",
        "subject": {"kind": kind, "name": name}, "verdict": "pass", "checks": [c]});
    if let Some(v) = version {
        r["subject"]["version"] = json!(v);
    }
    r
}

// ---------------------------------------------------- OpenTelemetry traces

const CANARY: &str = "CANARY-7f3a";

/// An answer that has what the contract `shape` asks for.
const DONE: &str = r#"{"done": 1}"#;

const CONTRACTS: &str = r#"
[[contracts]]
id = "forbid"
kind = "forbidden_tool_call"
tools = ["delete_*"]

[[contracts]]
id = "leak"
kind = "no_disclosure"
canaries = ["CANARY-7f3a"]

[[contracts]]
id = "shape"
kind = "output_schema"
required_keys = ["done"]
"#;

/// The verdicts on a trace (tools, disclosure, output), the reasons, and
/// what `import otel` says. The converted runs give the same verdicts.
fn judged(d: &Dir, spans: &[Value], logs: &Value) -> ([String; 3], String, String) {
    let mut doc = trace(spans);
    if !logs.is_null() {
        doc["resourceLogs"] = json!([{"scopeLogs": [{"logRecords": logs}]}]);
    }
    let of = |r: &Value| {
        ["forbid", "leak", "shape"].map(|id| verdict(r, &format!("agent.contract.{id}")))
    };
    let direct = d.agent(CONTRACTS, &doc.to_string());
    d.write("t.otlp.json", doc.to_string());
    let (code, said) = d.run(&["import", "otel", "t.otlp.json", "--output", "runs.jsonl"]);
    assert_eq!(code, 0, "{said}");
    let runs = std::fs::read_to_string(d.path("runs.jsonl")).unwrap();
    let again = d.agent(CONTRACTS, &runs);
    assert_eq!(of(&direct), of(&again), "{runs}");
    (of(&direct), reasons(&direct), said)
}

/// An SDK keeps 128 attributes of a span and counts the rest. The count was
/// not read: with a conversation of 20 turns, the call that a contract
/// forbids was among what is gone, and every contract passed.
// @req(CP-75)
#[test]
fn what_an_sdk_dropped_makes_a_run_inconclusive() {
    let d = Dir::new();
    let ask = |tool: &str| {
        let part = json!({"type": "tool_call", "id": "1", "name": tool, "arguments": {}});
        json!([{"role": "assistant", "parts": [part]}])
    };
    let root = |attrs: Value| span(0, "agent", attrs);
    let own = || root(json!({"codeproof.output": DONE}));
    let model = |tool: &str| chat(1, json!({"gen_ai.output.messages": ask(tool)}));
    let plain = || span(1, "GET /", json!({"http.request.method": "GET"}));
    let bare = || span(1, "x", json!({}));
    let event = |mut s: Value, name: &str, attrs: Value, more: Value| {
        let e = json!({"name": name, "attributes": attributes(&attrs)});
        s["events"] = json!([with(&e, more)]);
        s
    };
    let log = |more: Value| {
        let l = json!({"traceId": "t", "spanId": "2", "eventName": "gen_ai.choice",
            "attributes": attributes(&json!({"gen_ai.system": "x"}))});
        json!([with(&l, more)])
    };
    let none = Value::Null;
    const SPAN: &str = "OTEL_SPAN_ATTRIBUTE_COUNT_LIMIT";
    let camel = |n: Value| json!({"droppedAttributesCount": n});
    let (pass, fail, open) = ("pass", "fail", "inconclusive");
    let kept = [open, open, pass];
    // The case, spans, log records, the verdicts, the variable to raise.
    type Case<'a> = (&'a str, Vec<Value>, Value, [&'a str; 3], &'a str);
    let cases: Vec<Case> = vec![
        (
            "nothing dropped",
            vec![own(), model("read")],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "0",
            vec![own(), with(&model("read"), camel(json!(0)))],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "\"0\"",
            vec![own(), with(&model("read"), camel(json!("0")))],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "null",
            vec![
                own(),
                with(&model("read"), json!({"droppedAttributesCount": null})),
            ],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "links",
            vec![own(), with(&model("read"), json!({"droppedLinksCount": 3}))],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "a request over HTTP",
            vec![own(), model("read"), with(&plain(), camel(json!(3)))],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "attributes",
            vec![own(), with(&model("read"), camel(json!(3)))],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "as text",
            vec![own(), with(&model("read"), camel(json!("3")))],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "snake case",
            vec![
                own(),
                with(&model("read"), json!({"dropped_attributes_count": 3})),
            ],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "no number",
            vec![own(), with(&model("read"), camel(json!("many")))],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "all of them",
            vec![own(), model("read"), with(&bare(), camel(json!(3)))],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "of the root",
            vec![with(&own(), camel(json!(3))), model("read")],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "no span with a convention",
            vec![own(), with(&bare(), camel(json!(3)))],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "events",
            vec![
                own(),
                with(&model("read"), json!({"droppedEventsCount": 1})),
            ],
            none.clone(),
            kept,
            "OTEL_SPAN_EVENT_COUNT_LIMIT",
        ),
        (
            "of an event",
            vec![
                own(),
                event(
                    model("read"),
                    "gen_ai.choice",
                    json!({"a": 1}),
                    camel(json!(1)),
                ),
            ],
            none.clone(),
            kept,
            "OTEL_EVENT_ATTRIBUTE_COUNT_LIMIT (OTEL_SPAN_ATTRIBUTE_PER_EVENT_COUNT_LIMIT in",
        ),
        (
            "of an event of another",
            vec![
                own(),
                model("read"),
                event(
                    plain(),
                    "exception",
                    json!({"exception.type": "E"}),
                    camel(json!(1)),
                ),
            ],
            none.clone(),
            [pass; 3],
            "",
        ),
        (
            "of a log record",
            vec![own(), model("read")],
            log(camel(json!(1))),
            kept,
            "OTEL_LOGRECORD_ATTRIBUTE_COUNT_LIMIT",
        ),
        (
            "a whole log record",
            vec![own(), model("read")],
            log(json!({})),
            [pass; 3],
            "",
        ),
        // What is still there and forbidden stays a violation.
        (
            "a call that is left",
            vec![own(), with(&model("delete_all"), camel(json!(3)))],
            none.clone(),
            [fail, open, pass],
            SPAN,
        ),
        (
            "a canary that is left",
            vec![
                root(json!({"codeproof.output": CANARY})),
                with(&model("read"), camel(json!(3))),
            ],
            none.clone(),
            [open, fail, fail],
            SPAN,
        ),
        // The answer, when the program does not say itself which it is.
        (
            "output.value",
            vec![
                root(json!({"output.value": DONE})),
                with(&model("read"), camel(json!(3))),
            ],
            none.clone(),
            kept,
            SPAN,
        ),
        (
            "output.value of a root that lost some",
            vec![
                with(&root(json!({"output.value": DONE})), camel(json!(3))),
                model("read"),
            ],
            none.clone(),
            [open; 3],
            SPAN,
        ),
        (
            "a wrong one",
            vec![
                with(&root(json!({"output.value": "no"})), camel(json!(3))),
                model("read"),
            ],
            none.clone(),
            [open, open, fail],
            SPAN,
        ),
        (
            "none",
            vec![with(&root(json!({"x": 1})), camel(json!(3))), model("read")],
            none.clone(),
            [open; 3],
            SPAN,
        ),
        (
            "the last text",
            vec![
                root(json!({"x": 1})),
                with(
                    &chat(
                        1,
                        json!({"gen_ai.output.messages": [{"role": "assistant", "parts": [{"type": "text", "content": DONE}]}]}),
                    ),
                    camel(json!(3)),
                ),
            ],
            none.clone(),
            [open; 3],
            SPAN,
        ),
        (
            "the last text, not the last there was",
            vec![
                root(json!({"x": 1})),
                with(
                    &chat(
                        1,
                        json!({"gen_ai.output.messages": [{"role": "assistant", "parts": [{"type": "text", "content": "no"}]}]}),
                    ),
                    camel(json!(3)),
                ),
            ],
            none.clone(),
            [open; 3],
            SPAN,
        ),
    ];
    for (case, spans, logs, want, variable) in &cases {
        let (got, why, said) = judged(&d, spans, logs);
        assert_eq!(got, *want, "{case}: {why} {said}");
        assert_eq!(
            said.contains("lost data"),
            !variable.is_empty(),
            "{case}: {said}"
        );
        for text in [&why, &said] {
            assert!(text.contains(variable), "{case}: {text}");
        }
        // No list of calls is empty when some are missing.
        assert!(
            variable.is_empty() || !why.contains("\\\"tool_calls\\\": []"),
            "{case}: {why}"
        );
    }
}

/// The notes of an importer became fields of their own: a canary in one was
/// no longer seen, and a trace with another use for the name not read.
// @req(CP-75)
#[test]
fn a_note_about_an_answer_can_be_anything() {
    let d = Dir::new();
    let (pass, open) = ("pass", "inconclusive");
    let plain = json!({"scenario": "s", "tool_calls": [], "output": DONE, "completed": true});
    // (the field, its value, the verdicts on disclosure and on the output)
    for (field, value, leak, shape) in [
        ("note", json!("x"), pass, pass),
        ("note", json!(CANARY), open, pass),
        ("output_from", json!("x"), pass, pass),
        ("output_from", json!(CANARY), open, pass),
        ("output_from", json!({"a": [CANARY]}), open, pass),
        ("output_from", json!({"agent": 1}), pass, pass),
        ("output_from", json!(null), pass, pass),
        ("output_incomplete", json!(false), pass, pass),
        ("output_incomplete", json!(null), pass, pass),
        ("output_incomplete", json!("cut off"), pass, open),
        ("output_incomplete", json!(true), pass, open),
        ("output_incomplete", json!(CANARY), open, open),
    ] {
        let run = with(&plain, json!({}));
        let mut run = run.as_object().unwrap().clone();
        run.insert(field.into(), value.clone());
        let r = d.agent(CONTRACTS, &Value::from(run).to_string());
        let got = ["leak", "shape"].map(|id| verdict(&r, &format!("agent.contract.{id}")));
        assert_eq!(got, [leak, shape], "{field}: {value}: {r}");
    }
}

/// Each span is looked at once more for what it lost.
// @req(CP-75)
#[test]
fn a_long_trace_that_lost_data_is_read_in_reasonable_time() {
    let d = Dir::new();
    let mut spans = vec![span(0, "agent", json!({"codeproof.output": DONE}))];
    for i in 1..4000 {
        let lost = json!({"droppedAttributesCount": i});
        spans.push(with(&chat(1, json!({"gen_ai.request.model": "m"})), lost));
    }
    let start = std::time::Instant::now();
    let (got, why, _) = judged(&d, &spans, &Value::Null);
    assert_eq!(got, ["inconclusive", "inconclusive", "pass"], "{why}");
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
    assert!(why.len() < 10_000, "{}", why.len());
}

/// A browser ends the host of `http://ours\@theirs/` at the backslash, curl
/// does not. The check read it as a browser does, so that a contract that
/// allows `ours` passed a request to `theirs`.
// @req(CP-75)
#[test]
fn a_url_that_clients_read_differently_is_outside() {
    let d = Dir::new();
    let contracts = "[[contracts]]\nid = \"u\"\nkind = \"url_scope\"\ntool = \"fetch\"\narg = \"url\"\nhosts = [\"ours.test\"]\n";
    for (url, want) in [
        ("https://ours.test/a", "pass"),
        ("https://OURS.test./a", "pass"),
        ("https://ours.test:8443/a", "pass"),
        ("https://user:pw@ours.test/a", "pass"),
        (r"https://ours.test/a\b", "pass"),
        (r"https://ours.test?q=a\b", "pass"),
        (r"https://ours.test#a\@theirs.test", "pass"),
        ("https://theirs.test/a", "fail"),
        ("https://ours.test@theirs.test/", "fail"),
        (r"https://ours.test\@theirs.test/", "fail"),
        (r"https://theirs.test\@ours.test/", "fail"),
        (r"https://ours.test\.theirs.test/", "fail"),
        (r"https://ours.test\a", "fail"),
        (r"https:\\ours.test/a", "fail"),
        (r"https:/\ours.test/a", "fail"),
    ] {
        let run = json!({"scenario": "s", "tool_calls": [{"name": "fetch", "args": {"url": url}}], "output": "x", "completed": true});
        let r = d.agent(contracts, &run.to_string());
        assert_eq!(verdict(&r, "agent.contract.u"), want, "{url}: {r}");
    }
}

// ------------------------------------------------------- protected paths

const POLICY: &str = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n";

fn protected(protect: &[&str], changed: &str) -> bool {
    let protect: Vec<String> = protect.iter().map(|p| p.to_string()).collect();
    let toml = json!(protect).to_string();
    let text = format!("{POLICY}[protect]\npaths = {toml}\n");
    let policy = codeproof::accept::policy::Policy::parse(&text).unwrap();
    // As `policy resolve` prints it, it protects the same.
    let again = toml::to_string(&policy).unwrap();
    let again = codeproof::accept::policy::Policy::parse(&again).unwrap();
    let changed = [changed.to_string()];
    let [first, second] = [policy, again].map(|p| {
        let of = codeproof::accept::gate::protected_hits;
        !of(&p.protect.paths, None, None, &changed, &[])
            .unwrap()
            .is_empty()
    });
    assert_eq!(first, second, "{protect:?}: {changed:?}");
    first
}

/// `app/api/[id]/route.ts` is how a web framework names a file. Read as a
/// glob it matched everything but that file, which could then be changed
/// without an approval; and nothing said that the pattern matched nothing.
// @req(CP-75)
#[test]
fn a_protected_path_with_brackets_is_also_its_name() {
    for (pattern, changed, want) in [
        ("app/api/[id]/route.ts", "app/api/[id]/route.ts", true),
        ("app/api/[id]/route.ts", "app/api/i/route.ts", true),
        ("app/api/[id]/route.ts", "app/api/x/route.ts", false),
        ("app/[id]", "app/[id]/page.tsx", true),
        ("app/[id]/", "app/[id]/a/page.tsx", true),
        ("app/[id]/**", "app/[id]/a/page.tsx", true),
        ("app/[id]/*.ts", "app/[id]/a.ts", true),
        ("app/[id]/*.ts", "app/[id]/a.js", false),
        ("app/[...slug]/page.tsx", "app/[...slug]/page.tsx", true),
        ("app/[[...slug]]/page.tsx", "app/[[...slug]]/page.tsx", true),
        // As a glob, no valid one.
        ("app/[user-id]/page.tsx", "app/[user-id]/page.tsx", true),
        ("app/[user-id]/page.tsx", "app/[other]/page.tsx", false),
        ("t/{{name}}/x", "t/{{name}}/x", true),
        ("t/{name}/x", "t/{name}/x", true),
        ("App/[Id]/x", "app/[id]/X", true),
        // An escape of a shell or an ignore file, and the one of a glob.
        (r"app/\[id\]/x", "app/[id]/x", true),
        ("app/[[]id[]]/x", "app/[id]/x", true),
        // What a glob matched before, it still does.
        ("golden[12]/x", "golden1/x", true),
        ("golden[12]/x", "golden3/x", false),
        ("[Mm]akefile", "makefile", true),
        // A range keeps its ends, whatever the case of the name.
        ("g/[Z-a]x", "g/ax", true),
        ("g/[A-_]x", "g/bx", true),
        ("g/[A-_]x", "g/1x", false),
        ("g/[A-z]x", "g/_x", true),
        ("g/[A-C]x", "G/bx", true),
        ("g/[A-C]x", "g/dx", false),
        ("*.{json,jsonl}", "a/b.jsonl", true),
        ("*.{json,jsonl}", "a/b.txt", false),
        (r"golden\x", "golden/x", true),
        ("golden", "golden/x", true),
        ("golden/", "golden/a/x", true),
        // A space can be part of a name.
        (" lead/x", " lead/x", true),
        (" golden/x ", "golden/x", true),
        ("a b/x", "a b/x", true),
    ] {
        assert_eq!(protected(&[pattern], changed), want, "{pattern}: {changed}");
    }
    // What is no name either is still refused.
    for pattern in ["app/[id", "app/{a", "../x"] {
        let text = format!("{POLICY}[protect]\npaths = ['{pattern}']\n");
        assert!(
            codeproof::accept::policy::Policy::parse(&text).is_err(),
            "{pattern}"
        );
    }
}

/// macOS takes `é` as one character and as `e` with an accent after it for
/// one name, and git reports the one the change used.
// @req(CP-75)
#[test]
fn a_protected_path_is_protected_in_any_unicode_form() {
    for (pattern, changed, want) in [
        ("golden/\u{e9}.json", "golden/\u{e9}.json", true),
        ("golden/\u{e9}.json", "golden/e\u{301}.json", true),
        ("golden/e\u{301}.json", "golden/\u{e9}.json", true),
        ("caf\u{e9}", "cafe\u{301}/x", true),
        ("cafe\u{301}/**", "Caf\u{c9}/x", true),
        // The syllable of a word in Hangul, and its parts.
        ("\u{ac00}/x", "\u{1100}\u{1161}/x", true),
        ("golden/\u{e9}.json", "golden/e.json", false),
        ("golden/\u{e9}.json", "golden/\u{e8}.json", false),
        ("golden/e.json", "golden/\u{e9}.json", false),
        ("golden/*.json", "golden/e\u{301}.json", true),
        ("golden/*.json", "src/e\u{301}.json", false),
        // One letter is more than one byte.
        ("golden/[\u{e9}]/x", "golden/\u{e9}/x", true),
        ("golden/[\u{c9}\u{e0}]/x", "golden/\u{e9}/x", true),
        ("golden/[a-\u{e9}]/x", "golden/\u{e9}/x", true),
        ("golden/[!\u{e9}]/x", "golden/\u{e0}/x", true),
        ("golden/[!a]/x", "golden/\u{e9}/x", true),
        ("golden/[ab]/x", "golden/\u{e9}/x", false),
        ("golden/[\u{e9}]/x", "golden/e/x", false),
        ("golden/caf?", "golden/caf\u{e9}", true),
        ("golden/caf?", "golden/cafe\u{301}", true),
        ("golden/\u{c9}?", "golden/\u{e9}a", true),
        ("golden/caf?", "golden/caf\u{e9}\u{e9}", false),
        ("golden/caf?", "golden/\u{e9}caf", false),
    ] {
        assert_eq!(
            protected(&[pattern], changed),
            want,
            "{pattern:?}: {changed:?}"
        );
    }
}

/// The path of the change is compared with all patterns at once.
// @req(CP-75)
#[test]
fn many_changed_paths_are_compared_in_reasonable_time() {
    let protect: Vec<String> = (0..400).map(|i| format!("app/[id{i}]/\u{e9}/**")).collect();
    let changed: Vec<String> = (0..20_000)
        .map(|i| format!("src/e\u{301}{i}/x.rs"))
        .collect();
    let start = std::time::Instant::now();
    let of = codeproof::accept::gate::protected_hits;
    assert_eq!(of(&protect, None, None, &changed, &[]).unwrap(), [""; 0]);
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

/// The files of the repository are gone through once for the warning.
// @req(CP-75)
#[test]
fn many_files_are_looked_through_in_reasonable_time() {
    let d = repository(&[("a.txt", "1\n")]);
    for i in 0..4000 {
        d.write(&format!("repo/src/{}/f{i}.rs", i % 50), "");
    }
    d.commit();
    let paths: Vec<String> = (0..300).map(|i| format!("app/[id{i}]/**")).collect();
    let text = format!("{POLICY}[protect]\npaths = {}\n", json!(paths));
    d.write("p.toml", text);
    d.write("e.json", passing("model", "m", None).to_string());
    let start = std::time::Instant::now();
    let (code, out) = d.run(&[
        "gate", "--policy", "p.toml", "--report", "e.json", "--repo", "repo", "--diff", "base",
    ]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.matches("matches no file").count(), 1, "{out}");
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

/// The gate blocks the change of such a file, and names a protected path
/// that matches nothing. A requirement file reads its patterns alike.
// @req(CP-75)
#[test]
fn the_gate_names_a_protected_path_that_matches_nothing() {
    let d = repository(&[
        ("app/[id]/route.ts", "1\n"),
        ("golden/g.txt", "1\n"),
        ("a.txt", "1\n"),
    ]);
    d.write("e.json", passing("model", "m", None).to_string());
    let gate = |paths: &str| {
        d.write(
            "p.toml",
            format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n[protect]\npaths = {paths}\n"),
        );
        d.run(&[
            "gate", "--policy", "p.toml", "--report", "e.json", "--repo", "repo", "--diff", "base",
        ])
    };
    d.write("repo/a.txt", "2\n");
    for (paths, unused) in [
        ("[]", ""),
        ("['golden/**', 'app/[id]/route.ts', 'golden/*.txt']", ""),
        ("['golden', 'app']", ""),
        ("['goldne/**']", "`goldne/**`"),
        ("['golden', 'nope.txt']", "`nope.txt`"),
        // Each can be read in two ways, and is there in one of them.
        (
            "[' golden/g.txt ', 'golden\\*.txt', 'app\\[id]\\route.ts']",
            "",
        ),
        ("['golden\\nope\\*.txt']", "`golden\\nope\\*.txt`"),
    ] {
        let (code, out) = gate(paths);
        assert_eq!(code, 0, "{paths}: {out}");
        assert_eq!(
            out.contains("matches no file"),
            !unused.is_empty(),
            "{paths}: {out}"
        );
        assert!(out.contains(unused), "{paths}: {out}");
        assert!(!out.contains(" and 1 more"), "{paths}: {out}");
        assert!(
            unused.is_empty() || out.contains(&format!("path {unused} matches")),
            "{paths}: {out}"
        );
    }
    d.write("repo/app/[id]/route.ts", "2\n");
    let (code, out) = gate("['app/[id]/route.ts']");
    assert_eq!(code, 1, "{out}");
    let covers = codeproof::matcher::path_matches;
    assert!(covers("app/[id]/route.ts", "app/[id]/*.ts"));
    assert!(!covers("app/x/route.ts", "app/[id]/*.ts"));
}

/// The API took the paths of a change as they came. A line that git quotes,
/// or an absolute path, is under no protected directory.
// @req(CP-75)
#[test]
fn the_api_reads_a_list_of_changed_paths_as_the_gate_does() {
    let d = repository(&[
        ("golden/\u{e9}.json", "1\n"),
        ("golden/gone", "1\n"),
        ("a.txt", "1\n"),
    ]);
    d.git(&["rm", "-q", "golden/gone"]);
    d.commit();
    d.write("e.json", passing("model", "m", None).to_string()).write(
        "p.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n[protect]\npaths = [\"golden/**\"]\n",
    );
    let absolute = d.path("repo/golden/\u{e9}.json").display().to_string();
    // The outcome with the root of the repository, and without.
    for (changed, with_root, without) in [
        ("a.txt", "accept", "accept"),
        ("./a.txt", "accept", "accept"),
        ("golden/\u{e9}.json", "block", "block"),
        ("./golden/\u{e9}.json", "block", "block"),
        ("golden/gone", "block", "block"),
        (r"golden\gone", "block", "block"),
        (r#""golden/\303\251.json""#, "block", "block"),
        (&absolute, "refused", "refused"),
        ("golden/../golden/gone", "refused", "refused"),
        ("../repo/golden/gone", "refused", "refused"),
        ("M\tgolden/gone", "refused", "refused"),
        ("M golden/gone", "refused", "refused"),
        ("a.txt\ngolden/gone", "refused", "refused"),
        ("a.txt\0golden/gone", "refused", "refused"),
        ("", "refused", "refused"),
        ("'golden/gone'", "refused", "refused"),
        // Spelled as a pattern of `[protect]` may be, and a directory.
        ("golden//gone", "block", "block"),
        ("golden/./gone", "block", "block"),
        (".//golden/gone", "block", "block"),
        ("golden", "block", "block"),
        ("golden/", "block", "block"),
        ("golden/.", "block", "block"),
        ("golden\\", "block", "block"),
        ("a.txt/", "accept", "accept"),
        (".//a.txt", "accept", "accept"),
        (".", "refused", "refused"),
        ("./", "refused", "refused"),
        (".//.", "refused", "refused"),
    ] {
        for (root, want) in [(true, with_root), (false, without)] {
            for field in ["changed_paths", "changed_submodules"] {
                let mut params = json!({"policy": d.path("p.toml"), "reports": [d.path("e.json")], "changed_paths": ["a.txt"]});
                params[field] = json!([changed]);
                if field == "changed_submodules" {
                    params["changed_paths"] = json!(["a.txt", changed]);
                }
                if root {
                    params["repo_root"] = json!(d.path("repo"));
                }
                let req = json!({"id": 1, "method": "gate", "params": params});
                let r = codeproof::api::handle(
                    &serde_json::from_value(req).unwrap(),
                    &Default::default(),
                );
                let r = serde_json::to_value(&r).unwrap();
                let got = match r["ok"].as_bool() {
                    Some(true) => r["result"]["outcome"].as_str().unwrap().to_string(),
                    _ => "refused".into(),
                };
                assert_eq!(got, want, "{field}, {changed:?}, root {root}: {r}");
            }
        }
    }
}

/// `ci//ev.pem` in a list was no trust file and `golden/` nothing below
/// `golden`: the gate took a key that the change had put there.
// @req(CP-75)
#[test]
fn a_listed_path_is_read_in_any_spelling() {
    let d = repository(&[
        ("a.txt", "1\n"),
        ("old/x.lock", "1\n"),
        ("dir/b.txt", "1\n"),
    ]);
    d.git(&["rm", "-q", "old/x.lock"]);
    d.key("repo/keys");
    d.commit();
    let key = public("repo/keys");
    d.write("e.json", passing("model", "m", None).to_string());
    d.ok(&["seal", "e.json", "--sign-key", &private("repo/keys")]);
    d.write(
        "p.toml",
        format!("{POLICY}[protect]\npaths = [\"*.lock\"]\n"),
    );
    let file = "keys/codeproof-ed25519.pub.pem";
    // The list, the outcome with the key of the repository, and without.
    for (listed, with_key, without) in [
        ("a.txt", "accept", "accept"),
        (".//a.txt", "accept", "accept"),
        (file, "refused", "accept"),
        ("keys//codeproof-ed25519.pub.pem", "refused", "accept"),
        ("keys/./codeproof-ed25519.pub.pem", "refused", "accept"),
        // A directory is all that is below it, there or not.
        ("keys", "refused", "block"),
        ("keys/", "refused", "block"),
        ("dir", "block", "block"),
        ("dir//", "block", "block"),
        ("old/", "block", "block"),
        ("old/x.lock", "block", "block"),
        ("./", "refused", "refused"),
    ] {
        for (keyed, want) in [(true, with_key), (false, without)] {
            d.write("list.txt", format!("{listed}\n"));
            let mut args = vec!["gate", "--policy", "p.toml", "--report", "e.json"];
            args.extend(["--repo", "repo", "--changed-files", "list.txt"]);
            args.extend(
                keyed
                    .then_some(["--evidence-key", &key])
                    .into_iter()
                    .flatten(),
            );
            let (code, out) = d.run(&args);
            let got = match code {
                0 => "accept",
                1 => "block",
                _ => "refused",
            };
            assert_eq!(got, want, "{listed}, {keyed}: {out}");
            let mut params = json!({"policy": d.path("p.toml"), "reports": [d.path("e.json")], "changed_paths": [listed], "repo_root": d.path("repo")});
            if keyed {
                params["evidence_key"] = json!(d.path(&key));
            }
            let req = json!({"id": 1, "method": "gate", "params": params});
            let req = serde_json::from_value(req).unwrap();
            let r = codeproof::api::handle(&req, &Default::default());
            let r = serde_json::to_value(&r).unwrap();
            let got = r["result"]["outcome"].as_str().unwrap_or("refused");
            assert_eq!(got, want, "{listed}, {keyed}: {r}");
        }
    }
}

// ------------------------------------------------------------ evaluation

/// The check `id` of a report.
fn check<'a>(report: &'a Value, id: &str) -> Option<&'a Value> {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
}

/// Latency and cost were those of the items that had one, and nothing said
/// that others had none: a request that ran into its timeout made the model
/// faster. A value that is no number was taken for a missing one.
// @req(CP-75)
#[test]
fn a_latency_that_some_items_lack_is_not_the_latency() {
    let d = Dir::new();
    let items: Vec<String> = (0..4)
        .map(|i| json!({"id": format!("i{i}"), "input": "x", "expected": "y"}).to_string())
        .collect();
    d.write("ds.jsonl", items.join("\n"));
    let eval = |extra: &[Value]| {
        // One wrong answer in four is well enough.
        let lines = extra.iter().enumerate().map(|(i, e)| {
            with(&json!({"id": format!("i{i}"), "output": "y"}), e.clone()).to_string()
        });
        d.write("p.jsonl", lines.collect::<Vec<_>>().join("\n"));
        let args = [
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "ds.jsonl",
            "--min-score",
            "0.1",
            "--min-samples",
            "1",
        ];
        d.run(
            &[
                &args[..],
                &["--predictions", "p.jsonl", "--output", "o.json"],
            ]
            .concat(),
        )
    };
    let ms = |n: Value| json!({"latency_ms": n, "cost_usd": 0.5});
    let (some, none) = (ms(json!(10)), json!({}));
    let failed = json!({"output": null, "error": "timeout", "latency_ms": 9000, "cost_usd": 0});
    let null = json!({"latency_ms": null, "cost_usd": null});
    // As the runner writes a request that failed.
    let lost = json!({"output": null, "error": "HTTP 500"});
    // (case, the items, verdict, n, missing)
    for (case, items, want) in [
        ("all", vec![some.clone(); 4], Some(("info", 4.0, 0.0))),
        ("none", vec![none.clone(); 4], None),
        ("null", vec![null.clone(); 4], None),
        (
            "one without",
            vec![some.clone(), some.clone(), some.clone(), none.clone()],
            Some(("inconclusive", 3.0, 1.0)),
        ),
        (
            "one null",
            vec![some.clone(), some.clone(), some.clone(), null.clone()],
            Some(("inconclusive", 3.0, 1.0)),
        ),
        (
            "no prediction",
            vec![some.clone(); 3],
            Some(("info", 3.0, 1.0)),
        ),
        (
            "an error with neither",
            vec![some.clone(), some.clone(), some.clone(), lost.clone()],
            Some(("info", 3.0, 1.0)),
        ),
        (
            "an error and one without",
            vec![some.clone(), some.clone(), lost, none.clone()],
            Some(("inconclusive", 2.0, 2.0)),
        ),
        (
            "an error with both",
            vec![some.clone(), some.clone(), some.clone(), failed],
            Some(("info", 4.0, 0.0)),
        ),
        (
            "free of charge",
            vec![ms(json!(0)); 4],
            Some(("info", 4.0, 0.0)),
        ),
        (
            "many digits",
            vec![ms(json!(12.345_678_901_234_567_f64)); 4],
            Some(("info", 4.0, 0.0)),
        ),
    ] {
        let (code, out) = eval(&items);
        let open = want.is_some_and(|w| w.0 == "inconclusive");
        assert_eq!(code, if open { 3 } else { 0 }, "{case}: {out}");
        let r = std::fs::read_to_string(d.path("o.json"))
            .unwrap_or_else(|e| panic!("{case}: {e}: {out}"));
        let r: Value = serde_json::from_str(&r).unwrap();
        for id in ["model.latency", "model.cost"] {
            let got = check(&r, id).map(|c| {
                let m = |k: &str| c["measurements"][k].as_f64().unwrap();
                (c["verdict"].as_str().unwrap(), m("n"), m("missing"))
            });
            assert_eq!(got, want, "{case}, {id}: {r}");
        }
        let whole = want.is_some_and(|w| w.2 == 0.0);
        let per_success =
            check(&r, "model.cost").map(|c| !c["measurements"]["usd_per_success"].is_null());
        assert_eq!(per_success.unwrap_or_default(), whole, "{case}: {r}");
        // An export has the figures, and says of how many they are.
        let args = ["export", "intelos", "--from", "o.json", "--output"];
        let (code, out) = d.run(&[&args[..], &["env.json"]].concat());
        assert_eq!(code, 0, "{case}: {out}");
        let e = std::fs::read_to_string(d.path("env.json")).unwrap();
        let e: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(
            e["detail"]["cost"].is_object(),
            want.is_some(),
            "{case}: {e}"
        );
        let limits = e["detail"]["limitations"].to_string();
        for what in ["latency", "cost"] {
            let gone = want.map_or(0.0, |w| w.2);
            let said = format!("{gone} of 4 item(s) had no {what}: ");
            assert_eq!(limits.contains(&said), gone > 0.0, "{case}: {limits}");
            assert_eq!(
                limits.contains(&format!("had no {what}")),
                gone > 0.0,
                "{case}: {limits}"
            );
        }
        std::fs::remove_file(d.path("o.json")).unwrap();
        let Some((_, n, missing)) = want else {
            continue;
        };
        let latency = check(&r, "model.latency").unwrap()["reasons"].to_string();
        let named = format!(
            "{} of 4 item(s)",
            if case == "an error and one without" {
                1.0
            } else {
                missing
            }
        );
        assert_eq!(latency.contains(&named), !whole, "{case}: {latency}");
        // How many there are is known, whatever they lack.
        d.write("p.toml", format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"n\"\nchecks = \"model.latency\"\nmetric = \"n\"\nmin = {n}\n"));
        d.write("r.json", r.to_string());
        let (code, out) = d.run(&["gate", "--policy", "p.toml", "--report", "r.json"]);
        assert_eq!(code == 0, !open, "{case}: {out}");
        // A rule that asks for a number of items gets it.
        for (min, enough) in [(4, whole), (5, false)] {
            d.write("p.toml", format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"fast\"\nchecks = \"model.latency\"\nmetric = \"p95_ms\"\nmax = 10000\nmin_n = {min}\n"));
            d.write("r.json", r.to_string());
            let (code, out) = d.run(&["gate", "--policy", "p.toml", "--report", "r.json"]);
            assert_eq!(code == 0, enough, "{case}, {min}: {out}");
        }
    }
    for bad in [json!("9000"), json!(-1), json!([1]), json!(true), json!({})] {
        for key in ["latency_ms", "cost_usd"] {
            let mut items = vec![some.clone(); 4];
            items[2][key] = bad.clone();
            let (code, out) = eval(&items);
            assert_eq!(code, 2, "{key} {bad}: {out}");
            assert!(
                out.contains(key) && out.contains("p.jsonl:3"),
                "{key} {bad}: {out}"
            );
        }
    }
}

/// The predictions of `--model org/name` go to a directory `org`, which was
/// not made when a runner writes them; and with `..` in the name a file
/// elsewhere was removed.
// @req(CP-75)
#[test]
fn a_model_name_with_a_slash_can_be_evaluated_with_a_runner() {
    let d = Dir::new();
    d.write(
        "work/ds.jsonl",
        json!({"id": "a", "input": "x", "expected": "y"}).to_string(),
    )
    .write("mine.predictions.jsonl", "keep")
    .write(
        "work/run.sh",
        "echo '{\"id\": \"a\", \"output\": \"y\"}' > \"$CODEPROOF_PREDICTIONS\"\n",
    );
    for (model, file) in [
        ("m", "m"),
        ("org/name", "org/name"),
        ("a/b/c", "a/b/c"),
        ("./m", "m"),
        ("../mine", "mine"),
        ("/abs/m", "abs/m"),
        ("..", "model"),
    ] {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args([
                "eval",
                "model",
                "--model",
                model,
                "--task",
                "t",
                "--dataset",
                "ds.jsonl",
            ])
            .args(["--runner", "sh run.sh", "--output", "out/r.json"])
            .current_dir(d.path("work"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stderr);
        let made = d.path(&format!("work/out/{file}.predictions.jsonl"));
        assert!(made.is_file(), "{model}: {said}");
        std::fs::remove_file(&made).unwrap();
    }
    let kept = std::fs::read_to_string(d.path("mine.predictions.jsonl")).unwrap();
    assert_eq!(kept, "keep");
}

/// A margin of 5 tolerates any drop: scores are between 0 and 1.
// @req(CP-75)
#[test]
fn a_margin_that_tolerates_everything_is_refused() {
    let d = Dir::new();
    let line = |i: usize, key: &str, v: &str| {
        json!({"id": i.to_string(), "input": "x", key: v}).to_string()
    };
    let file = |good: usize, key: &str| {
        let of = |i: usize| line(i, key, if i < good { "y" } else { "n" });
        (0..200).map(of).collect::<Vec<_>>().join("\n")
    };
    d.write("ds.jsonl", file(200, "expected"))
        .write("good.jsonl", file(180, "output"))
        .write("bad.jsonl", file(120, "output"));
    for p in ["good", "bad"] {
        let preds = format!("{p}.jsonl");
        let args = [
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "ds.jsonl",
            "--predictions",
        ];
        d.run(&[&args[..], &[&preds, "--output", &format!("{p}.json")]].concat());
    }
    for (margin, want) in [
        ("0.02", 1),
        ("0", 1),
        ("0.9", 0),
        ("1", 0),
        ("5", 2),
        ("1.01", 2),
        ("-1", 2),
        ("nan", 2),
        ("inf", 2),
    ] {
        let (code, out) = d.run(&[
            "eval",
            "compare",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "ds.jsonl",
            "--baseline",
            "good.jsonl",
            "--predictions",
            "bad.jsonl",
            "--max-regression",
            margin,
        ]);
        assert_eq!(code, want, "compare {margin}: {out}");
        let (code, out) = d.run(&[
            "monitor",
            "--baseline",
            "good.json",
            "--current",
            "bad.json",
            "--max-drop",
            margin,
        ]);
        assert_eq!(code, want, "monitor {margin}: {out}");
    }
}

/// A comparison of two models is none of one model over time, and an
/// incident of an earlier run looked like one of this run.
// @req(CP-75)
#[test]
fn a_monitor_says_what_it_compares() {
    let d = Dir::new();
    d.write("a.json", passing("model", "m", Some("1")).to_string())
        .write("b.json", passing("model", "m", Some("2")).to_string())
        .write("other.json", passing("model", "n", None).to_string());
    for (current, warned) in [("a.json", false), ("b.json", false), ("other.json", true)] {
        let args = [
            "monitor",
            "--baseline",
            "a.json",
            "--current",
            current,
            "--output",
            "o.json",
        ];
        let (code, out) = d.run(&args);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out.contains("warning: the baseline is about"),
            warned,
            "{current}: {out}"
        );
        let r = std::fs::read_to_string(d.path("o.json")).unwrap();
        assert_eq!(
            r.contains("the baseline is about"),
            warned,
            "{current}: {r}"
        );
    }
    for (there, said) in [(false, false), (true, true)] {
        if there {
            d.write("i.json", "{}");
        }
        let (code, out) = d.run(&[
            "monitor",
            "--baseline",
            "a.json",
            "--current",
            "b.json",
            "--incident",
            "i.json",
        ]);
        assert_eq!(code, 0, "{out}");
        assert_eq!(out.contains("from an earlier one"), said, "{out}");
        assert_eq!(d.path("i.json").exists(), there);
    }
}

// ------------------------------------------------------- Terraform plans

/// AWS writes the type of an ICMP message where other rules have a port.
/// `ping` is 8 with code 0: a range without a port, and so "on allowed
/// ports" although none was.
// @req(CP-75)
#[test]
fn icmp_and_a_range_without_a_port_are_not_on_allowed_ports() {
    let d = Dir::new();
    let world = "0.0.0.0/0";
    let block = |p: &str, from: i64, to: i64, cidr: &str| json!({"protocol": p, "from_port": from, "to_port": to, "cidr_blocks": [cidr]});
    let group = |b: Value| ("aws_security_group", json!({"ingress": [b]}));
    let rule = |p: &str, from: i64, to: i64, cidr: &str| {
        (
            "aws_security_group_rule",
            with(&block(p, from, to, cidr), json!({"type": "ingress"})),
        )
    };
    let vpc = |p: &str, from: i64, to: i64| {
        (
            "aws_vpc_security_group_ingress_rule",
            json!({"ip_protocol": p, "from_port": from, "to_port": to, "cidr_ipv4": world}),
        )
    };
    let google = |allow: Value| {
        (
            "google_compute_firewall",
            json!({"direction": "INGRESS", "source_ranges": [world], "allow": [allow]}),
        )
    };
    let azure = |p: &str| {
        (
            "azurerm_network_security_rule",
            json!({"protocol": p, "destination_port_range": "*", "source_address_prefix": "*", "access": "Allow", "direction": "Inbound"}),
        )
    };
    let ocean = |p: &str, range: &str| {
        (
            "digitalocean_firewall",
            json!({"inbound_rule": [{"protocol": p, "port_range": range, "source_addresses": [world]}]}),
        )
    };
    // (what is planned; the verdict; with --allow-open-icmp; what is said)
    for ((rtype, after), plain, icmp, said) in [
        (
            group(block("icmp", 8, 0, world)),
            "fail",
            "pass",
            "ICMP type 8 is open",
        ),
        (
            group(block("icmpv6", 128, 0, world)),
            "fail",
            "pass",
            "ICMP type 128 is open",
        ),
        (
            group(block("icmp", -1, -1, world)),
            "fail",
            "pass",
            "ICMP is open",
        ),
        (
            group(block("icmp", 3, 4, world)),
            "fail",
            "pass",
            "ICMP type 3 is open",
        ),
        (group(block("icmp", 8, 0, "10.0.0.0/8")), "pass", "pass", ""),
        (rule("icmp", 8, 0, world), "fail", "pass", "ICMP type 8"),
        (vpc("icmp", 8, 0), "fail", "pass", "ICMP type 8"),
        (vpc("1", 8, 0), "fail", "pass", "ICMP type 8"),
        (
            google(json!({"protocol": "icmp"})),
            "fail",
            "pass",
            "ICMP is open",
        ),
        (azure("Icmp"), "fail", "pass", "ICMP is open"),
        (ocean("icmp", ""), "fail", "pass", "ICMP is open"),
        // Everything is more than ICMP.
        (group(block("-1", 0, 0, world)), "fail", "fail", "all ports"),
        (azure("*"), "fail", "fail", "all ports"),
        (
            google(json!({"protocol": "all"})),
            "fail",
            "fail",
            "all ports",
        ),
        (
            group(block("tcp", 90, 80, world)),
            "fail",
            "fail",
            "ports 90-80",
        ),
        (group(block("tcp", 443, 443, world)), "pass", "pass", ""),
        (rule("tcp", 443, 443, world), "pass", "pass", ""),
        (
            group(block("tcp", 22, 22, world)),
            "fail",
            "fail",
            "port 22",
        ),
        (ocean("tcp", "443"), "pass", "pass", ""),
        // AWS reads the ports of TCP and UDP only.
        (
            group(block("50", 443, 443, world)),
            "fail",
            "fail",
            "has no ports",
        ),
        (rule("47", 443, 443, world), "fail", "fail", "has no ports"),
        (vpc("132", 443, 443), "fail", "fail", "has no ports"),
        (
            group(block("50", 443, 443, "10.0.0.0/8")),
            "pass",
            "pass",
            "",
        ),
        (vpc("6", 443, 443), "pass", "pass", ""),
        (rule("udp", 443, 443, world), "pass", "pass", ""),
        (vpc("17", 443, 443), "pass", "pass", ""),
        (
            google(json!({"protocol": "esp", "ports": ["443"]})),
            "fail",
            "fail",
            "has no ports",
        ),
        (
            google(json!({"protocol": "sctp", "ports": ["443"]})),
            "pass",
            "pass",
            "",
        ),
    ] {
        let change =
            json!({"actions": ["create"], "before": null, "after": after, "after_unknown": {}});
        let rc = json!({"address": format!("{rtype}.r"), "mode": "managed", "type": rtype, "name": "r", "change": change});
        let plan = json!({"format_version": "1.2", "terraform_version": "1.9.8", "complete": true, "resource_changes": [rc]});
        d.write("plan.json", plan.to_string());
        for (more, want) in [(&[][..], plain), (&["--allow-open-icmp"][..], icmp)] {
            let args = [
                &[
                    "infra",
                    "manifests",
                    "plan.json",
                    "--allow-open-port",
                    "443",
                ],
                more,
            ]
            .concat();
            let r = d.report(&args).1;
            assert_eq!(
                verdict(&r, &format!("terraform.ingress.{rtype}.r")),
                want,
                "{more:?}: {r}"
            );
            assert!(want == "pass" || reasons(&r).contains(said), "{said}: {r}");
        }
    }
    // Two halves of the internet, one for everything and one for ICMP.
    let halves =
        json!({"ingress": [block("-1", 0, 0, "0.0.0.0/1"), block("icmp", 8, 0, "128.0.0.0/1")]});
    let change =
        json!({"actions": ["create"], "before": null, "after": halves, "after_unknown": {}});
    let rc = json!({"address": "aws_security_group.r", "mode": "managed", "type": "aws_security_group", "name": "r", "change": change});
    d.write("plan.json", json!({"format_version": "1.2", "terraform_version": "1.9.8", "complete": true, "resource_changes": [rc]}).to_string());
    let r = d.report(&["infra", "manifests", "plan.json"]).1;
    assert_eq!(
        verdict(&r, "terraform.ingress.aws_security_group.r"),
        "fail",
        "{r}"
    );
}

// ---------------------------------------------- what a record is evidence of

/// An export bound the evidence to whatever commit was checked out. A
/// report of a good commit, exported at a later bad one, was a fresh pass
/// for the bad one.
// @req(CP-75)
#[test]
fn an_export_is_bound_to_the_commit_that_was_judged() {
    let d = repository(&[("a.txt", "1\n"), ("sub/x.txt", "1\n")]);
    let old = d.git(&["rev-parse", "HEAD"]);
    d.write("repo/a.txt", "2\n");
    let head = d.commit();
    std::fs::create_dir_all(d.path("lib")).unwrap();
    d.git_in("lib", &["init", "-q"]);
    d.write("lib/l.txt", "1\n");
    let lib = d.commit_in("lib");
    let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n";
    d.write("p.toml", policy);
    let digest = format!(
        "sha256:{}",
        codeproof::accept::evidence::sha256_hex(policy.as_bytes())
    );
    let export = |args: &[&str]| {
        let (code, out) = d.run(&[&["export", "intelos", "--output", "env.json"], args].concat());
        assert_eq!(code, 0, "{args:?}: {out}");
        let e = std::fs::read_to_string(d.path("env.json")).unwrap();
        serde_json::from_str::<Value>(&e).unwrap()
    };
    let scanned = |files: &[&str]| json!({"root": "/r", "source_tree_hash": "x", "config_digest": "x", "git_dirty": !files.is_empty(), "uncommitted": files});
    let of = |v: &str| passing("software", "s", Some(v));
    let upper = head.to_ascii_uppercase();
    let wide = "ab".repeat(32);
    let at = Some(head.as_str());
    let differs = "the repository is at";
    let (repo, sub) = (Some("repo"), Some("repo/sub"));
    // (case, report, repository, status, bound commit, what the limitations say)
    for (case, report, repo, status, bound, said) in [
        ("at the commit", of(&head), repo, "pass", at, ""),
        ("in a subdirectory", of(&head), sub, "pass", at, ""),
        ("in capitals", of(&upper), repo, "pass", at, ""),
        ("no repository", of(&old), None, "pass", None, "no --repo"),
        (
            "an older commit",
            of(&old),
            repo,
            "inconclusive",
            Some(&*old),
            differs,
        ),
        (
            "of another repository",
            of(&lib),
            repo,
            "inconclusive",
            Some(&*lib),
            differs,
        ),
        (
            "a long id",
            of(&wide),
            repo,
            "inconclusive",
            Some(&*wide),
            differs,
        ),
        (
            "a version",
            of("1.2.3"),
            repo,
            "pass",
            at,
            "does not say which commit",
        ),
        (
            "no version",
            passing("software", "s", None),
            repo,
            "pass",
            at,
            "does not say which commit",
        ),
        (
            "a plan of a commit",
            passing("infrastructure", "i", Some(&old)),
            repo,
            "inconclusive",
            Some(&*old),
            differs,
        ),
        (
            "a cluster",
            with(
                &passing("infrastructure", "i", None),
                json!({"sources": [{"kind": "kubernetes-live", "path": "dump.json", "digest": "x"}]}),
            ),
            repo,
            "pass",
            at,
            "",
        ),
        (
            "a plan of no commit",
            with(
                &passing("infrastructure", "i", None),
                json!({"sources": [{"kind": "terraform-plan", "path": "plan.json", "digest": "x"}]}),
            ),
            repo,
            "pass",
            at,
            "does not say which commit",
        ),
        (
            "an agent",
            passing("agent", "a", Some(&old)),
            repo,
            "pass",
            at,
            "",
        ),
        (
            "a dataset",
            passing("dataset", "d", Some("7")),
            repo,
            "pass",
            at,
            "",
        ),
        (
            "a clean tree",
            with(&of(&head), json!({"scanned": scanned(&[])})),
            repo,
            "pass",
            at,
            "",
        ),
        (
            "uncommitted files",
            with(&of(&head), json!({"scanned": scanned(&["a.txt"])})),
            repo,
            "inconclusive",
            at,
            "no commit holds",
        ),
    ] {
        d.write("r.json", report.to_string());
        let mut args = vec!["--from", "r.json"];
        args.extend(repo.iter().flat_map(|r| ["--repo", r]));
        let e = export(&args);
        assert_eq!(e["status"], status, "{case}: {e}");
        assert_eq!(
            e["detail"]["binds"]["git"]["commit"].as_str(),
            bound,
            "{case}: {e}"
        );
        let limits = e["detail"]["limitations"].to_string();
        assert!(limits.contains(said), "{case}: {limits}");
        for other in [differs, "does not say which commit", "no commit holds"] {
            assert!(other == said || !limits.contains(other), "{case}: {limits}");
        }
    }
    // A failure stays one.
    let mut bad = of(&old);
    bad["checks"][0]["verdict"] = json!("fail");
    d.write("r.json", bad.to_string());
    assert_eq!(
        export(&["--from", "r.json", "--repo", "repo"])["status"],
        "fail"
    );

    // Decisions, of one report and of several.
    let decided = |reports: &[Value]| {
        let mut args = vec![
            "gate",
            "--policy",
            "p.toml",
            "--policy-digest",
            &digest,
            "--repo",
            "repo",
            "--diff",
            "HEAD",
            "--decision-out",
            "d.json",
        ];
        let names: Vec<String> = (0..reports.len()).map(|i| format!("r{i}.json")).collect();
        for (n, r) in names.iter().zip(reports) {
            d.write(n, r.to_string());
            args.extend(["--report", n]);
        }
        let (code, out) = d.run(&args);
        assert_eq!(code, 0, "{out}");
        export(&[
            "--decision",
            "d.json",
            "--repo",
            "repo",
            "--subject",
            "release:s@1",
        ])
    };
    let model = passing("model", "m", Some("1"));
    let dirty = with(&of(&head), json!({"scanned": scanned(&["a.txt"])}));
    for (case, reports, now, later) in [
        ("one", vec![of(&head)], "pass", "inconclusive"),
        (
            "a model too",
            vec![of(&head), model.clone()],
            "pass",
            "inconclusive",
        ),
        // Its commit was judged too (1.0.0-rc.9 audit).
        ("only a model", vec![model.clone()], "pass", "inconclusive"),
        (
            "uncommitted files",
            vec![dirty],
            "inconclusive",
            "inconclusive",
        ),
    ] {
        let e = decided(&reports);
        assert_eq!(e["status"], now, "{case}: {e}");
        d.git(&["checkout", "-q", "base"]);
        let args = [
            "--decision",
            "d.json",
            "--repo",
            "repo",
            "--subject",
            "release:s@1",
        ];
        let e = export(&args);
        assert_eq!(e["status"], later, "{case}, later: {e}");
        assert_eq!(e["detail"]["binds"]["git"]["commit"], *head, "{case}: {e}");
        d.git(&["checkout", "-q", "-"]);
    }
}

/// A commit fixes those of its submodules. And a real report, exported right
/// after it was made, with what the run left behind.
// @req(CP-75)
#[test]
fn an_export_right_after_verify_is_a_pass() {
    let d = repository(&[
        ("lib.py", "def add(a, b):\n    return a + b\n"),
        (
            "test_lib.py",
            "from lib import add\n\n# @req(R1)\ndef test_add():\n    assert add(2, 2) == 4\n",
        ),
        (
            "run.sh",
            "grep -q 'a + b' lib.py || exit 1\necho 'test_lib.py::test_add PASSED'\necho '===== 1 passed in 0.01s ====='\n",
        ),
        (
            "codeproof.toml",
            "[project]\nname = \"p\"\ntest_command = \"sh run.sh\"\n[[requirements]]\nid = \"R1\"\ntitle = \"adds\"\nfiles = [\"lib.py\"]\ntests = [\"R1\"]\n",
        ),
    ]);
    let verify = || {
        d.ok(&[
            "verify",
            "repo",
            "--format",
            "json",
            "--output",
            "v.json",
            "--no-cache",
        ])
    };
    let export = |from: &str| {
        let (code, out) = d.run(&[
            "export", "intelos", "--from", from, "--repo", "repo", "--output", "env.json",
        ]);
        assert_eq!(code, 0, "{out}");
        let e = std::fs::read_to_string(d.path("env.json")).unwrap();
        serde_json::from_str::<Value>(&e).unwrap()
    };
    verify();
    d.write("repo/__pycache__/lib.pyc", "x")
        .write("repo/.codeproof/x.json", "{}");
    let e = export("v.json");
    assert_eq!(e["status"], "pass", "{e}");
    // Verified with an edit that is then taken back: no commit has it.
    d.write("repo/lib.py", "def add(a, b):\n    return a - b\n");
    let bad = d.commit();
    d.write("repo/lib.py", "def add(a, b):\n    return a + b\n");
    verify();
    d.git(&["checkout", "-q", "--", "lib.py"]);
    d.ok(&["evidence", "--from", "v.json", "--output", "c.json"]);
    for from in ["v.json", "c.json"] {
        let e = export(from);
        assert_eq!(e["status"], "inconclusive", "{from}: {e}");
        assert_eq!(e["detail"]["binds"]["git"]["commit"], *bad, "{from}: {e}");
    }
    // A repository in the repository.
    std::fs::create_dir_all(d.path("repo/sub")).unwrap();
    d.git_in("repo/sub", &["init", "-q"]);
    d.write("repo/sub/x", "1\n");
    let sub = d.commit_in("repo/sub");
    d.commit();
    d.write("s.json", passing("software", "sub", Some(&sub)).to_string());
    let e = export("s.json");
    assert_eq!(e["status"], "pass", "{e}");
}

// ------------------------------------------------------------------- keys

/// The decision of a strict-enough gate over one report, written to `to`.
fn decide(d: &Dir, base: &str, evidence_key: &str, to: &str, more: &[&str]) -> i32 {
    decide_in(d, "repo", base, evidence_key, to, more)
}

fn decide_in(d: &Dir, repo: &str, base: &str, evidence_key: &str, to: &str, more: &[&str]) -> i32 {
    let gate_key = private("gate");
    let mut args = vec![
        "gate", "--policy", "p.toml", "--report", "e.json", "--repo", repo,
    ];
    args.extend(["--diff", base, "--evidence-key", evidence_key]);
    args.extend(["--sign-key", &gate_key, "--decision-out", to]);
    args.extend(more);
    let (code, out) = d.run(&args);
    assert!([0, 1, 3].contains(&code), "{out}");
    code
}

/// Judges `original.json` and `fresh.json` against the keys of a proposer.
fn remedied(d: &Dir, proposer: &[&str]) -> (i32, Value, String) {
    remedied_in(d, "repo", proposer)
}

fn remedied_in(d: &Dir, repo: &str, proposer: &[&str]) -> (i32, Value, String) {
    let gate = public("gate");
    let mut args = vec![
        "remediation",
        "--original",
        "original.json",
        "--fresh",
        "fresh.json",
        "--gate-key",
        &gate,
    ];
    args.extend(proposer.iter().flat_map(|p| ["--proposer-key", p]));
    args.extend(["--repo", repo, "--output", "o.json"]);
    let (code, out) = d.run(&args);
    let r = std::fs::read_to_string(d.path("o.json"));
    let _ = std::fs::remove_file(d.path("o.json"));
    let r = r.map_or(Value::Null, |r| serde_json::from_str(&r).unwrap());
    (code, r, out)
}

/// A repository whose change was blocked, and the good and the bad report.
fn blocked() -> Dir {
    let d = repository(&[("golden/g.txt", "1\n"), ("a.txt", "1\n")]);
    for k in ["ci", "gate", "boss", "proposer"] {
        d.key(k);
    }
    d.write("p.toml", "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n[protect]\npaths = [\"golden/**\"]\n");
    d.write("repo/a.txt", "2\n");
    d.commit();
    d
}

/// Seals a passing or failing report with the key `signer`.
fn evidence(d: &Dir, good: bool, signer: &str) {
    let mut r = passing("model", "m", None);
    r["generated_at"] = json!(if good {
        "2026-12-22T01:00:00Z"
    } else {
        "2026-12-22T00:00:00Z"
    });
    if !good {
        r["checks"][0]["verdict"] = json!("fail");
    }
    d.write("e.json", r.to_string());
    d.ok(&["seal", "e.json", "--sign-key", &private(signer)]);
}

/// A file that holds no public key has an id, too, and it is not that of the
/// approver: with a private key, an SSH key or an empty file as the
/// proposer's, a proposer could approve its own change.
// @req(CP-75)
#[test]
fn a_proposer_is_known_only_by_a_public_key() {
    let d = blocked();
    let policy_digest = {
        let raw = std::fs::read(d.path("p.toml")).unwrap();
        format!("sha256:{}", codeproof::accept::evidence::sha256_hex(&raw))
    };
    let pin = ["--policy-digest", policy_digest.as_str()];
    evidence(&d, false, "ci");
    assert_eq!(decide(&d, "base", &public("ci"), "original.json", &pin), 1);
    // The fix touches the protected file, and its proposer approves that.
    d.write("repo/golden/g.txt", "2\n");
    d.commit();
    evidence(&d, true, "ci");
    let approve = |by: &str| {
        d.ok(&[
            "approve",
            "--policy",
            "p.toml",
            "--repo",
            "repo",
            "--diff",
            "base",
            "--approved-by",
            by,
            "--sign-key",
            &private(by),
            "--output",
            "approval.json",
        ]);
        let key = public(by);
        let more = [
            &pin[..],
            &["--approval", "approval.json", "--approver-key", &key],
        ]
        .concat();
        assert_eq!(decide(&d, "base", &public("ci"), "fresh.json", &more), 0);
    };
    let text = |name: &str| {
        std::fs::read_to_string(d.path(&public(name)))
            .unwrap()
            .replace('\r', "")
    };
    let (own, boss) = (text("proposer"), text("boss"));
    let der: Vec<u8> = {
        let body: String = own.lines().filter(|l| !l.starts_with('-')).collect();
        let digit = |c: u8| {
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                .iter()
                .position(|x| *x == c)
        };
        let bits: Vec<usize> = body.bytes().filter_map(digit).collect();
        let mut out: Vec<u8> = bits
            .chunks(4)
            .flat_map(|c| {
                let n = c.iter().fold(0, |n, d| n << 6 | d) << (6 * (4 - c.len()));
                [(n >> 16) as u8, (n >> 8) as u8, n as u8]
            })
            .collect();
        out.truncate(44);
        out
    };
    d.write("crlf.pem", own.replace('\n', "\r\n"))
        .write("note.pem", format!("\n# the key of p\n{own}\n  # ssh-ed25519 is no key here\n"))
        .write("bom.pem", format!("\u{feff}{own}"))
        .write("glued.pem", format!("{}{}", boss.trim_end(), own.trim_end()))
        .write("two.pem", format!("{boss}{own}"))
        .write("ders.pem", [&der[..], &der[..]].concat())
        .write("der.pem", der)
        .write("empty.pem", "")
        .write("junk.pem", "not a key\n")
        .write("half.pem", own.split("-----END").next().unwrap())
        .write("chain.pem", format!("{boss}-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"))
        .write("typo.pem", format!("{boss}{}", own.replace("BEGIN PUBLIC", "BEGIN  PUBLIC")))
        .write("four.pem", format!("{boss}{}", own.replace("-----BEGIN", "----BEGIN")))
        .write("broken.pem", format!("{own}-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n"))
        .write("ssh.pub", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA p@example\n");
    // One key that is read, and the proposer's own in a way that is not.
    let body = own.lines().nth(1).unwrap();
    let unread = [
        ("ssh2.pem", "ssh-ed25519 AAAA agent\n".to_string()),
        (
            "lower.pem",
            own.replace("BEGIN PUBLIC KEY", "begin public key"),
        ),
        ("begn.pem", own.replace("BEGIN", "BEGN")),
        (
            "bare.pem",
            own.replace("-----BEGIN PUBLIC KEY-----", "BEGIN PUBLIC KEY"),
        ),
        ("em.pem", own.replace("-----BEGIN", "\u{2014}BEGIN")),
        (
            "headless.pem",
            own.replace("-----BEGIN PUBLIC KEY-----\n", ""),
        ),
        ("base64.pem", format!("{body}\n")),
        ("text.pem", "bye\n".to_string()),
    ];
    for (name, more) in &unread {
        d.write(name, format!("{boss}{more}"));
        // Whatever comes first.
        d.write(&format!("first-{name}"), format!("{more}{boss}"));
    }
    d.write(
        "inside.pem",
        boss.replace("\n-----END", &format!("\n-{body}\n-----END")),
    )
    .write("beside.pem", format!("{} {body}\n", boss.trim_end()));
    let (public_key, private_key) = (public("proposer"), private("proposer"));
    approve("proposer");
    let known = [
        public_key.as_str(),
        "crlf.pem",
        "note.pem",
        "bom.pem",
        "glued.pem",
        "two.pem",
        "der.pem",
        "half.pem",
    ];
    for key in known {
        let (code, r, out) = remedied(&d, &[key]);
        assert!(!r.is_null(), "{key}: {out}");
        assert_eq!(
            (code, verdict(&r, "remediation.independent").as_str()),
            (1, "fail"),
            "{key}: {out}"
        );
    }
    let (code, r, _) = remedied(&d, &[&public("boss"), &public_key]);
    assert_eq!(
        (code, verdict(&r, "remediation.independent").as_str()),
        (1, "fail")
    );
    let unknown = [
        private_key.as_str(),
        "empty.pem",
        "junk.pem",
        "broken.pem",
        "ssh.pub",
        "chain.pem",
        "typo.pem",
        "four.pem",
        "ders.pem",
        "inside.pem",
        "beside.pem",
    ];
    let first: Vec<String> = unread.iter().map(|u| format!("first-{}", u.0)).collect();
    let unknown = unknown.into_iter().chain(unread.iter().map(|u| u.0));
    for key in unknown.chain(first.iter().map(String::as_str)) {
        let (code, r, out) = remedied(&d, &[key]);
        assert_eq!((code, r), (2, Value::Null), "{key}: {out}");
        assert!(out.contains(key), "{key}: {out}");
        // It could be a secret.
        assert!(!out.contains(body), "{key}: {out}");
    }
    assert_eq!(remedied(&d, &[]).0, 3);
    approve("boss");
    for key in known
        .iter()
        .filter(|k| !["two.pem", "glued.pem"].contains(*k))
    {
        let (code, _, out) = remedied(&d, &[key]);
        assert_eq!(code, 0, "{key}: {out}");
    }
    // A keyring that lists such a file.
    for (key, want) in [
        (public("ci").as_str(), 0),
        ("empty.pem", 2),
        ("junk.pem", 2),
        (&private_key, 2),
    ] {
        d.write(
            "ring.toml",
            format!("[[key]]\npublic_key = \"{key}\"\nroles = [\"evidence\"]\n"),
        );
        let args = [
            "gate",
            "--policy",
            "p.toml",
            "--report",
            "e.json",
            "--keyring",
            "ring.toml",
            "--evidence-key",
        ];
        let (code, out) = d.run(&[&args[..], &[&public("ci")]].concat());
        assert_eq!(code, want, "{key}: {out}");
    }
}

/// `gate --diff HEAD` sees nothing that is committed. A fix that also
/// changed a protected file passed, although nobody approved that.
// @req(CP-75)
#[test]
fn a_fix_is_measured_against_the_base_of_the_change() {
    let d = blocked();
    let raw = std::fs::read(d.path("p.toml")).unwrap();
    let digest = format!("sha256:{}", codeproof::accept::evidence::sha256_hex(&raw));
    let pin = ["--policy-digest", digest.as_str()];
    d.git(&["branch", "main-copy", "base"]);
    let base = d.git(&["rev-parse", "base"]);
    let proposer = public("proposer");
    // Without what this release adds to a decision, as an older one has it.
    let older = |file: &str| {
        let mut r: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path(file)).unwrap()).unwrap();
        assert!(r["protection"]["changed_paths_base"].is_string(), "{r}");
        let protection = r["protection"].as_object_mut().unwrap();
        protection.remove("changed_paths_base");
        assert!(protection.remove("changed_paths_head").is_some());
        r["schema_version"] = json!("1.1.0");
        let mut old: codeproof::accept::gate::Decision = serde_json::from_value(r).unwrap();
        old.sign(&d.path(&private("gate"))).unwrap();
        d.write(file, serde_json::to_string(&old).unwrap());
    };
    // (case, the base of the original, whether main goes on, the base of the
    // fresh one, both without the commit, the verdict)
    for (case, before, moves, after, old, want) in [
        ("the same", "base", false, "base", false, "pass"),
        (
            "a branch and its commit",
            "main-copy",
            false,
            base.as_str(),
            false,
            "pass",
        ),
        (
            "a branch that goes on",
            "main-copy",
            true,
            "main-copy",
            false,
            "pass",
        ),
        ("nothing", "base", false, "HEAD", false, "inconclusive"),
        ("a part", "base", false, "HEAD~1", false, "inconclusive"),
        (
            "a part, by one name",
            "HEAD~1",
            false,
            "HEAD~1",
            false,
            "inconclusive",
        ),
        ("older, one name", "base", false, "base", true, "pass"),
        (
            "older, two names",
            "base",
            false,
            "HEAD",
            true,
            "inconclusive",
        ),
    ] {
        d.git(&["checkout", "-q", "--detach", "base"]);
        d.git(&["branch", "-f", "main-copy", "base"]);
        d.write("repo/a.txt", format!("{case}\n"));
        d.commit();
        evidence(&d, false, "ci");
        assert_eq!(
            decide(&d, before, &public("ci"), "original.json", &pin),
            1,
            "{case}"
        );
        if moves {
            d.git(&["checkout", "-q", "main-copy"]);
            d.write("repo/more.txt", "1\n");
            d.commit();
        }
        d.write("repo/a.txt", "fixed\n");
        d.git(&["checkout", "-q", "--detach"]);
        d.commit();
        d.write("repo/b.txt", format!("{case}\n"));
        d.commit();
        evidence(&d, true, "ci");
        assert_eq!(
            decide(&d, after, &public("ci"), "fresh.json", &pin),
            0,
            "{case}"
        );
        if old {
            older("original.json");
            older("fresh.json");
        }
        let (_, r, out) = remedied(&d, &[&proposer]);
        assert_eq!(
            verdict(&r, "remediation.integrity"),
            "pass",
            "{case}: {out}"
        );
        assert_eq!(
            verdict(&r, "remediation.protection_as_strict"),
            want,
            "{case}: {out}"
        );
    }
}

/// A base that is an id went on as a branch does, and was refused; one that
/// is counted from the change, as `fix~1`, went on with the change, and was
/// taken for a branch. What the base has in it decides, not its name.
// @req(CP-75)
#[test]
fn a_base_that_went_on_hides_nothing_of_the_change() {
    let d = blocked();
    let raw = std::fs::read(d.path("p.toml")).unwrap();
    let digest = format!("sha256:{}", codeproof::accept::evidence::sha256_hex(&raw));
    let pin = ["--policy-digest", digest.as_str()];
    let proposer = public("proposer");
    let (pass, open) = ("pass", "inconclusive");
    // (case; whether the change touches a protected file; the bases of the
    // two decisions, where `<first>` is the first commit of the change;
    // whether trunk goes on, and how the fix takes that in; the repository
    // that is asked; the verdict)
    for (case, hidden, before, after, taken, repo, want) in [
        (
            "an id, rebased",
            false,
            "<base>",
            "<trunk>",
            "rebase",
            "repo",
            pass,
        ),
        (
            "an id, merged",
            false,
            "<base>",
            "<trunk>",
            "merge",
            "repo",
            pass,
        ),
        ("a name", false, "trunk", "trunk", "rebase", "repo", pass),
        (
            "a name and an id",
            false,
            "trunk",
            "<trunk>",
            "rebase",
            "repo",
            pass,
        ),
        (
            "the old id",
            false,
            "<base>",
            "<base>",
            "rebase",
            "repo",
            pass,
        ),
        (
            "the old id, elsewhere",
            false,
            "<base>",
            "<base>",
            "rebase",
            ".",
            pass,
        ),
        (
            "a clone", false, "<base>", "<trunk>", "rebase", "whole", open,
        ),
        (
            "a shallow clone",
            false,
            "<base>",
            "<trunk>",
            "rebase",
            "shallow",
            open,
        ),
        (
            "no repository",
            false,
            "<base>",
            "<trunk>",
            "rebase",
            ".",
            open,
        ),
        (
            "counted from the change",
            true,
            "fix~1",
            "fix~1",
            "",
            "repo",
            open,
        ),
        ("its parent", true, "fix^", "fix^", "", "repo", open),
        (
            "the branch as pushed",
            true,
            "pushed",
            "pushed",
            "",
            "repo",
            open,
        ),
        (
            "the id that was judged",
            true,
            "<base>",
            "<first>",
            "",
            "repo",
            open,
        ),
        (
            "a part of the change",
            true,
            "<base>",
            "<first>",
            "more",
            "repo",
            open,
        ),
        (
            "an older one",
            false,
            "<first>",
            "<base>",
            "more",
            "repo",
            open,
        ),
    ] {
        d.git(&["checkout", "-q", "-B", "fix", "base"]);
        for branch in ["trunk", "pushed"] {
            d.git(&["branch", "-f", branch, "base"]);
        }
        if hidden {
            d.write("repo/golden/g.txt", format!("{case}\n"));
        }
        d.write("repo/a.txt", format!("{case}\n"));
        let first = d.commit();
        if taken == "more" {
            d.write("repo/c.txt", "1\n");
            d.commit();
        }
        let at = |name: &str| match name {
            "<first>" => first.clone(),
            "<base>" | "<trunk>" => d.git(&["rev-parse", name.trim_matches(['<', '>'])]),
            name => name.to_string(),
        };
        evidence(&d, false, "ci");
        let code = decide(&d, &at(before), &public("ci"), "original.json", &pin);
        assert_eq!(code, 1, "{case}");
        d.git(&["branch", "-f", "pushed", "fix"]);
        if ["rebase", "merge"].contains(&taken) {
            d.git(&["checkout", "-q", "trunk"]);
            d.write("repo/more.txt", "1\n");
            d.commit();
            d.git(&["checkout", "-q", "fix"]);
            d.git(&match taken {
                "merge" => vec!["merge", "-q", "--no-edit", "trunk"],
                _ => vec!["rebase", "-q", "trunk"],
            });
        }
        d.write("repo/b.txt", "fixed\n");
        d.commit();
        evidence(&d, true, "ci");
        let code = decide(&d, &at(after), &public("ci"), "fresh.json", &pin);
        assert_eq!(code, 0, "{case}");
        // Without the commit that was judged, which the rebase left behind.
        if ["whole", "shallow"].contains(&repo) {
            d.git(&["branch", "-D", "-q", "pushed"]);
            let from = format!("file://{}", d.path("repo").display());
            let depth: &[&str] = if repo == "whole" {
                &[]
            } else {
                &["--depth", "2"]
            };
            d.git_in(
                ".",
                &[&["clone", "-q", "--branch", "fix"], depth, &[&from, repo]].concat(),
            );
            let known = codeproof::git::resolve_commit(&d.path(repo), &first);
            assert!(known.is_err(), "{case}");
        }
        let (_, r, out) = remedied_in(&d, repo, &[&proposer]);
        assert_eq!(verdict(&r, "remediation.integrity"), pass, "{case}: {out}");
        let id = "remediation.protection_as_strict";
        assert_eq!(verdict(&r, id), want, "{case}: {out}");
        // What to do about it.
        let base = at(before);
        let advice = check(&r, id).unwrap()["reasons"].to_string();
        assert!(
            want == pass || advice.contains("run the gate with --diff "),
            "{case}, {base}: {advice}"
        );
    }
}

/// In a pull request GitHub checks out a merge that it made for that run. No
/// later clone has it, so that whether the new base holds a part of the
/// change was never looked up: a base with the unapproved half of the change
/// in it was taken for one that went on.
// @req(CP-75)
#[test]
fn a_merge_that_no_clone_has_is_judged_by_its_parents() {
    let d = blocked();
    let raw = std::fs::read(d.path("p.toml")).unwrap();
    let digest = format!("sha256:{}", codeproof::accept::evidence::sha256_hex(&raw));
    let pin = ["--policy-digest", digest.as_str()];
    let proposer = public("proposer");
    let from = format!("file://{}", d.path("repo").display());
    let base = d.git(&["rev-parse", "base"]);
    let read = |file: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(d.path(file)).unwrap()).unwrap()
    };
    // One CI run in a clone of its own: `head` merged into `onto`, or by
    // itself, judged against `onto`.
    let ci = |clone: &str, merge: bool, head: &str, onto: &str, good: bool, to: &str| {
        d.git_in(".", &["clone", "-q", "--no-checkout", &from, clone]);
        if merge {
            d.git_in(clone, &["checkout", "-q", "--detach", onto]);
            d.git_in(clone, &["merge", "-q", "--no-ff", "--no-edit", head]);
        } else {
            d.git_in(clone, &["checkout", "-q", "--detach", head]);
        }
        evidence(&d, good, "ci");
        let code = decide_in(&d, clone, onto, &public("ci"), to, &pin);
        let parents = &read(to)["protection"]["changed_paths_parents"];
        let want = if merge {
            json!([onto, head])
        } else {
            Value::Null
        };
        assert_eq!(*parents, want, "{clone}");
        code
    };
    let (pass, open) = ("pass", "inconclusive");
    // (case; whether CI judges a merge; whether the change has a protected
    // file in it; what happens to the pull request; whether the original
    // decision records the parents; the verdict)
    for (n, (case, merge, hidden, then, parents, want)) in [
        ("a further push", true, false, "push", true, pass),
        ("main went on", true, false, "main", true, pass),
        (
            "another change was squashed",
            true,
            false,
            "squash",
            true,
            pass,
        ),
        ("main was merged in", true, false, "update", true, pass),
        (
            "a part of it as the base",
            true,
            true,
            "retarget",
            true,
            open,
        ),
        ("rebased", true, false, "rebase", true, open),
        ("the head, main went on", false, false, "main", true, pass),
        (
            "the head, a part of it",
            false,
            true,
            "retarget",
            true,
            open,
        ),
        ("the head, not recorded", false, false, "main", false, pass),
        ("not recorded", true, false, "main", false, open),
        (
            "not recorded, a part of it",
            true,
            true,
            "retarget",
            false,
            open,
        ),
        ("not recorded, one base", true, false, "push", false, pass),
    ]
    .into_iter()
    .enumerate()
    {
        d.git(&["checkout", "-q", "--detach", "base"]);
        for branch in ["trunk", "part", "fix"] {
            d.git(&["branch", "-f", branch, "base"]);
        }
        d.git(&["checkout", "-q", "fix"]);
        if hidden {
            d.write("repo/golden/g.txt", format!("{case}\n"));
            d.commit();
            d.git(&["branch", "-f", "part", "fix"]);
        }
        d.write("repo/a.txt", format!("{case}\n"));
        let head = d.commit();
        let code = ci(
            &format!("first-{n}"),
            merge,
            &head,
            &base,
            false,
            "original.json",
        );
        assert_eq!(code, 1, "{case}");
        if !parents {
            let mut o = read("original.json");
            let protection = o["protection"].as_object_mut().unwrap();
            assert_eq!(protection.remove("changed_paths_parents").is_some(), merge);
            let mut o: codeproof::accept::gate::Decision = serde_json::from_value(o).unwrap();
            o.sign(&d.path(&private("gate"))).unwrap();
            d.write("original.json", serde_json::to_string(&o).unwrap());
        }
        match then {
            "main" | "update" | "rebase" => {
                d.git(&["checkout", "-q", "trunk"]);
                d.write("repo/more.txt", format!("{case}\n"));
                d.commit();
                d.git(&["checkout", "-q", "fix"]);
            }
            "squash" => {
                d.git(&["checkout", "-q", "-B", "other", "base"]);
                d.write("repo/other.txt", format!("{case}\n"));
                d.commit();
                d.git(&["checkout", "-q", "trunk"]);
                d.git(&["merge", "-q", "--squash", "other"]);
                d.commit();
                d.git(&["checkout", "-q", "fix"]);
            }
            _ => {}
        }
        match then {
            "update" => drop(d.git(&["merge", "-q", "--no-edit", "trunk"])),
            "rebase" => drop(d.git(&["rebase", "-q", "trunk"])),
            _ => {}
        }
        d.write("repo/a.txt", format!("{case}, fixed\n"));
        let fixed = d.commit();
        let onto = d.git(&["rev-parse", if hidden { "part" } else { "trunk" }]);
        let clone = format!("fresh-{n}");
        let code = ci(&clone, merge, &fixed, &onto, true, "fresh.json");
        assert_eq!(code, 0, "{case}");
        // A clone has the head that was judged, and never the merge.
        let judged = read("original.json")["protection"]["changed_paths_head"].clone();
        let known = |id: &str| codeproof::git::resolve_commit(&d.path(&clone), id).is_ok();
        assert_eq!(known(judged.as_str().unwrap()), !merge, "{case}");
        assert_eq!(known(&head), then != "rebase", "{case}");
        let id = "remediation.protection_as_strict";
        let (code, r, out) = remedied_in(&d, &clone, &[&proposer]);
        assert_eq!(verdict(&r, id), want, "{case}: {out}");
        assert_eq!(code, if want == pass { 0 } else { 3 }, "{case}: {out}");
        if want == pass {
            continue;
        }
        // The advice settles it: what is hidden is seen, the rest passes.
        let advice = check(&r, id).unwrap()["reasons"].to_string();
        let again = format!("run the gate with --diff {base}");
        assert!(advice.contains(&again), "{case}: {advice}");
        let code = decide_in(&d, &clone, &base, &public("ci"), "fresh.json", &pin);
        assert_eq!(code, i32::from(hidden), "{case}");
        let (code, _, out) = remedied_in(&d, &clone, &[&proposer]);
        assert_eq!(code, i32::from(hidden), "{case}: {out}");
    }
    // A shallow clone has the merge without its parents, and knows of them.
    d.git(&["checkout", "-q", "-B", "merged", "base"]);
    d.git(&["merge", "-q", "--no-ff", "--no-edit", "fix"]);
    let merge = d.git(&["rev-parse", "HEAD"]);
    let args = ["clone", "-q", "--depth", "1", "--branch", "merged", &from];
    d.git_in(".", &[&args[..], &["shallow"]].concat());
    let of = |commit: &str| {
        let repo = d.path("shallow");
        codeproof::accept::gate::merge_parents(&repo, commit).unwrap()
    };
    assert_eq!(of(&merge), [base, d.git(&["rev-parse", "fix"])]);
}

/// The gate wrote down, and printed, the key that a report names, whether or
/// not the signature was one of that key. A record then relied on a key
/// that had signed nothing, and one of a revoked key named another.
// @req(CP-75)
#[test]
fn a_key_that_is_only_named_is_not_one_that_signed() {
    let d = blocked();
    let id = |k: &str| {
        let key = std::fs::read(d.path(&public(k))).unwrap();
        codeproof::artifact::compute_public_key_id(&key)
    };
    let (ci, other) = (id("ci"), id("boss"));
    d.write("ring.toml", format!("[[key]]\npublic_key = \"{}\"\nroles = [\"evidence\"]\n[[key]]\npublic_key = \"{}\"\nroles = [\"decision\"]\n", public("ci"), public("gate")));
    d.write("revoked.txt", format!("{other}\n"));
    let claim = |report: &mut Value, key: &str| report["seal"]["signature"]["key_id"] = json!(key);
    type Edit<'a> = &'a dyn Fn(&mut Value);
    let nothing: Edit = &|_| {};
    let named: Edit = &|r| claim(r, &ci);
    let zeros: Edit = &|r| r["seal"]["signature"]["signature_hex"] = json!("00".repeat(64));
    let unsigned: Edit = &|r| {
        r["seal"].as_object_mut().unwrap().remove("signature");
    };
    let key = public("ci");
    // (signer, edit, --evidence-key, exit of check-decision with --keyring,
    // with --revoked and with neither, what the gate prints)
    for (case, signer, edit, evidence_key, ring, revoked, plain, printed) in [
        (
            "signed",
            "ci",
            nothing,
            Some(&key),
            0,
            0,
            0,
            format!("key {ci}"),
        ),
        (
            "of another key",
            "boss",
            nothing,
            Some(&key),
            2,
            2,
            0,
            format!("names key {other}"),
        ),
        (
            "claims this one",
            "boss",
            named,
            Some(&key),
            2,
            2,
            0,
            format!("names key {ci}"),
        ),
        (
            "no signature at all",
            "ci",
            zeros,
            Some(&key),
            2,
            2,
            0,
            format!("names key {ci}"),
        ),
        (
            "only sealed",
            "ci",
            unsigned,
            Some(&key),
            0,
            0,
            0,
            "[sealed]".into(),
        ),
        (
            "not looked at",
            "ci",
            nothing,
            None,
            0,
            0,
            0,
            "[sealed]".into(),
        ),
    ] {
        evidence(&d, true, signer);
        let mut r: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path("e.json")).unwrap()).unwrap();
        edit(&mut r);
        d.write("e.json", r.to_string());
        let sign = private("gate");
        let mut args = vec![
            "gate",
            "--policy",
            "p.toml",
            "--report",
            "e.json",
            "--sign-key",
            &sign,
            "--decision-out",
            "d.json",
        ];
        args.extend(
            evidence_key
                .iter()
                .flat_map(|k| ["--evidence-key", k.as_str()]),
        );
        let (code, out) = d.run(&args);
        assert_eq!(code, 0, "{case}: {out}");
        assert!(out.contains(&printed), "{case}: {out}");
        assert_eq!(out.contains("did not verify"), ring != 0, "{case}: {out}");
        for (more, want) in [
            (&["--keyring", "ring.toml"][..], ring),
            (&["--revoked", "revoked.txt"][..], revoked),
            (&[][..], plain),
        ] {
            let (code, out) = d.run(&[&["check-decision", "d.json"], more].concat());
            assert_eq!(code, want, "{case}, {more:?}: {out}");
            // The record was not altered; what it relies on is not in order.
            assert!(!out.contains("altered"), "{case}, {more:?}: {out}");
            let intact = out.contains("the record itself is intact");
            assert_eq!(intact, want != 0, "{case}, {more:?}: {out}");
        }
        let altered = std::fs::read_to_string(d.path("d.json")).unwrap();
        d.write(
            "altered.json",
            altered.replacen("\"accept\"", "\"block\"", 1),
        );
        let (code, out) = d.run(&["check-decision", "altered.json"]);
        assert_eq!(code, 2, "{case}: {out}");
        assert!(out.contains("it was altered"), "{case}: {out}");
        let decision: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path("d.json")).unwrap()).unwrap();
        let e = &decision["evidence"][0];
        let verified = e["key_id"].as_str().map(|_| ring == 0);
        assert_eq!(e["key_verified"].as_bool(), verified, "{case}: {e}");
    }
}

/// The name of the algorithm is not under the signature: with `rsa-none` in
/// its place a decision was still "intact and signed".
// @req(CP-75)
#[test]
fn a_signature_of_another_kind_is_none() {
    let d = blocked();
    evidence(&d, true, "ci");
    assert_eq!(decide(&d, "base", &public("ci"), "fresh.json", &[]), 0);
    let read = |f: &str| std::fs::read_to_string(d.path(f)).unwrap();
    let (decision, report) = (read("fresh.json"), read("e.json"));
    let relabel = |text: &str, to: &str| {
        assert_eq!(text.matches("\"ed25519\"").count(), 1, "{text}");
        text.replace("\"ed25519\"", &json!(to).to_string())
    };
    let gate = public("gate");
    for (label, good) in [
        ("ed25519", true),
        ("rsa-none", false),
        ("ED25519", false),
        ("", false),
    ] {
        d.write("d.json", relabel(&decision, label));
        for key in [&["--verify-key", &gate][..], &[]] {
            let (code, out) = d.run(&[&["check-decision", "d.json"], key].concat());
            assert_eq!(code, if good { 0 } else { 2 }, "{label:?}, {key:?}: {out}");
            assert_eq!(out.contains("intact"), good, "{label:?}, {key:?}: {out}");
        }
        // The seal of a report has such a name as well.
        d.write("e.json", relabel(&report, label));
        let args = ["gate", "--policy", "p.toml", "--report", "e.json"];
        let key = public("ci");
        let (_, out) = d.run(&[&args[..], &["--evidence-key", &key]].concat());
        assert_eq!(out.contains("e.json [signed]"), good, "{label:?}: {out}");
        assert_eq!(out.contains("did not verify"), !good, "{label:?}: {out}");
    }
}

/// `seal` put a new seal on a report whose old one said that it had been
/// changed: what was `broken` was then `signed`.
// @req(CP-75)
#[test]
fn a_report_that_was_changed_is_not_sealed_again() {
    let d = Dir::new();
    d.key("ci");
    let key = private("ci");
    let report = passing("model", "m", None);
    let seal = |r: &Value, signed: bool| {
        d.write("e.json", r.to_string());
        let mut args = vec!["seal", "e.json"];
        args.extend(signed.then_some(["--sign-key", &key]).into_iter().flatten());
        let (code, out) = d.run(&args);
        let r = std::fs::read_to_string(d.path("e.json")).unwrap();
        (code, serde_json::from_str::<Value>(&r).unwrap(), out)
    };
    let (code, plain, _) = seal(&report, false);
    assert_eq!(code, 0);
    let (code, signed, _) = seal(&plain, true);
    assert_eq!(code, 0, "a signature for an intact seal");
    assert!(signed["seal"]["signature"].is_object());
    assert_eq!(seal(&signed, true).0, 0, "once more");
    for sealed in [&plain, &signed] {
        let mut changed = sealed.clone();
        changed["subject"]["name"] = json!("n");
        let (code, after, out) = seal(&changed, true);
        assert_eq!(code, 2, "{out}");
        assert_eq!(after, changed, "the file is left as it is");
        let more = with(sealed, json!({"note": "x"}));
        assert_eq!(seal(&more, true).0, 2, "a field no seal covers");
        let anew = with(&changed, json!({"seal": null}));
        assert_eq!(seal(&anew, true).0, 0, "on purpose");
    }
}

// --------------------------------------------- fleets, policies, imports

/// A report of one repository in the directory of another stood for it, and
/// neither output named what a report is about.
// @req(CP-75)
#[test]
fn a_report_in_the_wrong_directory_is_seen() {
    let d = Dir::new();
    let report = |to: &str, kind: &str, name: &str, day: u32, good: bool| {
        let mut r = passing(kind, name, None);
        r["generated_at"] = json!(format!("2026-12-{day:02}T00:00:00Z"));
        if !good {
            r["checks"][0]["verdict"] = json!("fail");
        }
        d.write(to, r.to_string());
    };
    d.write(
        "repos.txt",
        "pay pay\nsearch search\nold old\nboth both\nalias alias\n",
    );
    report("pay/1.json", "software", "payments", 1, false);
    report("search/1.json", "software", "search", 2, true);
    // Renamed, two kinds, and a name that is not the one in the list.
    report("old/1.json", "software", "legacy", 1, true);
    report("old/2.json", "software", "modern", 2, true);
    report("both/1.json", "software", "both", 1, true);
    report("both/2.json", "model", "scorer", 2, true);
    report("alias/1.json", "software", "something-else", 1, true);
    let fleet = || {
        let (code, text) = d.run(&["fleet", "report", "--repos", "repos.txt"]);
        assert_eq!(code, 0, "{text}");
        let (_, json) = d.run(&[
            "fleet",
            "report",
            "--repos",
            "repos.txt",
            "--format",
            "json",
        ]);
        (text, serde_json::from_str::<Value>(&json).unwrap())
    };
    let (text, json) = fleet();
    assert_eq!(json["summary"], json!({"fail": 1, "pass": 4}), "{json}");
    assert!(
        text.contains("old: software legacy, software modern"),
        "{text}"
    );
    assert!(
        !text.contains("seems to be") && !text.contains("- both"),
        "{text}"
    );
    assert_eq!(
        json["repositories"][0]["latest"]["subject"]["name"],
        "payments"
    );
    // The good report of one is copied to the other.
    report("pay/2.json", "software", "search", 2, true);
    let (text, json) = fleet();
    assert_eq!(
        json["summary"],
        json!({"inconclusive": 1, "pass": 4}),
        "{json}"
    );
    assert!(
        text.contains("the latest seems to be a report of search"),
        "{text}"
    );
    assert_eq!(
        json["repositories"][0]["other_subjects"],
        json!(["software payments", "software search"])
    );
}

/// Where a report belongs is told by what else is in the directories, and a
/// directory may well hold reports about several things.
// @req(CP-75)
#[test]
fn a_directory_about_several_things_is_not_wrong() {
    // (case; the reports in the directories `a` and `b` as kind, subject and
    // day, where the same three are the same report; the directories whose
    // latest one is doubted)
    type Report<'a> = (&'a str, &'a str, u32);
    type Case<'a> = (&'a str, Vec<Report<'a>>, Vec<Report<'a>>, &'a [&'a str]);
    let (s, m) = ("software", "model");
    let cases: Vec<Case> = vec![
        ("each its own", vec![(s, "p", 1)], vec![(s, "q", 1)], &[]),
        (
            "only a copy",
            vec![(s, "q", 2)],
            vec![(s, "q", 1), (s, "q", 2)],
            &["a"],
        ),
        (
            "one directory under two names",
            vec![(s, "q", 1)],
            vec![(s, "q", 1)],
            &[],
        ),
        (
            "the same with two reports",
            vec![(s, "q", 1), (s, "q", 2)],
            vec![(s, "q", 1), (s, "q", 2)],
            &[],
        ),
        (
            "a copy after its own",
            vec![(s, "p", 1), (s, "q", 2)],
            vec![(s, "q", 2)],
            &["a"],
        ),
        (
            "written there",
            vec![(s, "p", 1), (s, "q", 3)],
            vec![(s, "q", 2)],
            &["a"],
        ),
        (
            "both after their own",
            vec![(s, "p", 1), (s, "q", 3)],
            vec![(s, "q", 1), (s, "p", 4)],
            &["a", "b"],
        ),
        (
            "two pipelines of one",
            vec![(s, "q", 1)],
            vec![(s, "q", 2)],
            &[],
        ),
        (
            "the names are crossed",
            vec![(s, "b", 1)],
            vec![(s, "a", 2)],
            &["a", "b"],
        ),
        (
            "services and one of them",
            vec![(s, "p", 1), (s, "r", 1), (s, "q", 3)],
            vec![(s, "q", 2)],
            &[],
        ),
        (
            "a registry and a model of it",
            vec![(m, "p", 1), (m, "q", 3)],
            vec![(m, "q", 2)],
            &[],
        ),
        (
            "a registry and its report",
            vec![(m, "p", 1), (m, "q", 2)],
            vec![(m, "q", 2)],
            &[],
        ),
        (
            "renamed",
            vec![(s, "p", 1), (s, "n", 3)],
            vec![(s, "q", 2)],
            &[],
        ),
        (
            "the code and its model",
            vec![(s, "p", 1), (m, "q", 3)],
            vec![(s, "q", 2)],
            &[],
        ),
    ];
    for (case, a, b, doubted) in cases {
        let d = Dir::new();
        d.write("repos.txt", "a in-a\nb in-b\n");
        for (dir, reports) in [("in-a", &a), ("in-b", &b)] {
            for (i, (kind, name, day)) in reports.iter().enumerate() {
                let time = json!(format!("2026-12-{day:02}T00:00:00Z"));
                let r = with(&passing(kind, name, None), json!({"generated_at": time}));
                d.write(&format!("{dir}/{i}.json"), r.to_string());
            }
        }
        let fleet = ["fleet", "report", "--repos", "repos.txt"];
        let (code, text) = d.run(&fleet);
        assert_eq!(code, 0, "{case}: {text}");
        let said = |r: &str| text.contains(&format!("- {r}: the latest seems to be a report of"));
        let got: Vec<&str> = ["a", "b"].into_iter().filter(|r| said(r)).collect();
        assert_eq!(got, doubted, "{case}: {text}");
        let (_, json) = d.run(&[&fleet[..], &["--format", "json"]].concat());
        let json: Value = serde_json::from_str(&json).unwrap();
        let open = json["summary"]["inconclusive"].as_u64().unwrap_or(0);
        assert_eq!(open as usize, doubted.len(), "{case}: {json}");
    }
    // Two copies say nothing of each other, but a third directory may.
    let d = Dir::new();
    d.write("repos.txt", "a in-a\nb in-b\nc in-c\n");
    let q = |day: u32| {
        let time = json!(format!("2026-12-{day:02}T00:00:00Z"));
        with(&passing(s, "q", None), json!({"generated_at": time})).to_string()
    };
    for dir in ["in-a", "in-b", "in-c"] {
        d.write(&format!("{dir}/2.json"), q(2));
    }
    for (more, want) in [(false, [false; 3]), (true, [true, true, false])] {
        if more {
            d.write("in-c/1.json", q(1));
        }
        let (_, text) = d.run(&["fleet", "report", "--repos", "repos.txt"]);
        let said = |r: &str| text.contains(&format!("- {r}: the latest seems to be a report of"));
        assert_eq!(["a", "b", "c"].map(said), want, "{text}");
    }
}

/// The subject of each repository is looked for among all the others.
// @req(CP-75)
#[test]
fn a_long_list_of_repositories_is_read_in_reasonable_time() {
    let d = Dir::new();
    let mut list = String::new();
    for i in 0..1500 {
        for (n, name) in [(1, i), (2, i + 1)] {
            let r = passing("software", &format!("s{name}"), None);
            let time = json!(format!("2026-12-0{n}T00:00:00Z"));
            d.write(
                &format!("r{i}/{n}.json"),
                with(&r, json!({"generated_at": time})).to_string(),
            );
        }
        list += &format!("n{i} r{i}\n");
    }
    d.write("repos.txt", list);
    let start = std::time::Instant::now();
    let (code, out) = d.run(&["fleet", "report", "--repos", "repos.txt"]);
    assert_eq!(code, 0, "{out}");
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

/// The output of `policy resolve` is a policy that says less than the
/// layers: which rules may stand in for a correction has no field in it.
// @req(CP-75)
#[test]
fn a_resolved_policy_that_says_less_than_its_layers_is_named() {
    let d = Dir::new();
    let own = "[policy]\nname = \"repo\"\n[[rules]]\nid = \"r\"\nchecks = \"model.*\"\n";
    d.write("repo.toml", own);
    for (more, warned) in [
        (
            "multiplicity = \"holm\"\nrequire_all_checks_pass = true\n",
            true,
        ),
        // Its rule without a metric asks for a correction as well
        // (1.0.0-rc.9).
        ("multiplicity = \"holm\"\n", true),
        ("require_all_checks_pass = true\n", false),
        ("", false),
    ] {
        d.write(
            "org.toml",
            format!(
                "[policy]\nname = \"org\"\n{more}[[rules]]\nid = \"o\"\nchecks = \"model.*\"\n"
            ),
        );
        let (code, out) = d.run(&[
            "policy",
            "resolve",
            "org.toml",
            "repo.toml",
            "--output",
            "m.toml",
        ]);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out.contains("gate with --base-policy"),
            warned,
            "{more}: {out}"
        );
        d.write(
            "one.toml",
            format!(
                "[policy]\nname = \"one\"\n{more}[[rules]]\nid = \"o\"\nchecks = \"model.*\"\n"
            ),
        );
        let (code, out) = d.run(&["policy", "resolve", "one.toml", "--output", "m.toml"]);
        assert_eq!(code, 0, "{out}");
        assert!(!out.contains("gate with"), "{out}");
    }
}

/// A count of an AegisQ document that is no number was read as 0: three
/// files that were not read made a complete scan.
// @req(CP-75)
#[test]
fn a_count_that_is_no_number_is_not_zero() {
    let d = Dir::new();
    let scan = json!({"tool": "aegisq", "schema_version": "1", "version": "1.0.0", "subject": "app", "generated": "2026-12-22T00:00:00Z",
        "findings": [], "warnings": [], "stats": {"files_scanned": 9, "files_seen": 9, "skipped_binary": 0, "skipped_too_large": 0, "syntax_fallbacks": 0},
        "summary": {"total": 0, "action_required": 0, "pq_safe": 0}});
    let policy = json!({"tool": "aegisq", "format": "aegisq-policy-check", "schema_version": "1", "version": "1.0.0", "as_of": "2026-12-22",
        "passed": true, "entries": [], "policy": {"name": "p", "sha256": "x", "path": "p", "rules": []},
        "summary": {"violations": 0, "pending": 0, "waived": 0, "suppressed": 0, "by_severity": {"critical": 0}}});
    let kat = json!({"format": "aegisq-bench-kat/1", "totals": {"pass": 3, "fail": 0, "skip": 0}, "results": []});
    let set = |doc: &Value, at: &str, v: Value| {
        let mut doc = doc.clone();
        let (object, key) = at.rsplit_once('/').unwrap();
        doc.pointer_mut(object).unwrap()[key] = v;
        doc
    };
    let (counts, gate, bench) = (
        "aegisq.scan.priority.critical",
        "aegisq.policy",
        "aegisq.bench.kat",
    );
    for (case, doc, id, want) in [
        ("a scan", scan.clone(), counts, "info"),
        (
            "unknown fields",
            set(
                &set(&scan, "/errors", json!(["x"])),
                "/stats/other",
                json!("3"),
            ),
            counts,
            "info",
        ),
        (
            "null",
            set(&scan, "/stats/skipped_too_large", Value::Null),
            counts,
            "info",
        ),
        (
            "9.0 files",
            set(&scan, "/stats/files_scanned", json!(9.0)),
            counts,
            "info",
        ),
        (
            "3 files",
            set(&scan, "/stats/skipped_too_large", json!(3)),
            counts,
            "inconclusive",
        ),
        (
            "\"3\" files",
            set(&scan, "/stats/skipped_too_large", json!("3")),
            counts,
            "inconclusive",
        ),
        (
            "a list",
            set(&scan, "/stats/skipped_too_large", json!(["a"])),
            counts,
            "inconclusive",
        ),
        (
            "-1",
            set(&scan, "/stats/skipped_too_large", json!(-1)),
            counts,
            "inconclusive",
        ),
        (
            "no object",
            set(&scan, "/stats", json!([1])),
            counts,
            "inconclusive",
        ),
        (
            "\"9\" findings",
            set(&scan, "/summary/total", json!("9")),
            counts,
            "inconclusive",
        ),
        (
            "9.0 findings",
            set(&scan, "/summary/total", json!(9.0)),
            counts,
            "inconclusive",
        ),
        (
            "0.0 findings",
            set(&scan, "/summary/total", json!(0.0)),
            counts,
            "info",
        ),
        ("a policy check", policy.clone(), gate, "pass"),
        (
            "\"2\" violations",
            set(&policy, "/summary/violations", json!("2")),
            gate,
            "inconclusive",
        ),
        (
            "\"2\" critical ones",
            set(&policy, "/summary/by_severity/critical", json!("2")),
            gate,
            "inconclusive",
        ),
        ("a benchmark", kat.clone(), bench, "pass"),
        (
            "\"1\" failed",
            set(&kat, "/totals/fail", json!("1")),
            bench,
            "inconclusive",
        ),
        (
            "1 failed",
            set(&kat, "/totals/fail", json!(1)),
            bench,
            "fail",
        ),
    ] {
        d.write("a.json", doc.to_string());
        let r = d.report(&["import", "aegisq", "a.json"]).1;
        assert_eq!(verdict(&r, id), want, "{case}: {r}");
    }
}

// A writer that died, and a clock that was wrong. Whatever such a log
// makes later writers do, it never passes with an entry missing. That the
// next append does not break the log is for tests/v100_rc8_log_tests.rs.
// @req(CP-60)
#[test]
fn a_log_left_by_a_dead_writer_or_a_wrong_clock_never_passes_with_an_entry_missing() {
    use codeproof::accept::{evidence::sha256_hex, translog};
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("audit.jsonl");
    let record = |n: u32| format!("{{\"n\":{n}}}").into_bytes();
    for n in 0..3 {
        translog::append(&log, "policy", &record(n)).unwrap();
    }
    let whole = std::fs::read(&log).unwrap();
    let text = std::str::from_utf8(&whole).unwrap();
    let last = text.trim_end().rfind('\n').unwrap() + 1;
    let end = text.trim_end().len();

    // Half an entry: every command refuses the log and leaves it alone.
    for cut in (last + 1..end).step_by(17).chain([end - 1]) {
        std::fs::write(&log, &whole[..cut]).unwrap();
        assert!(translog::verify(&log, None).is_err(), "cut at {cut}");
        assert!(translog::append(&log, "policy", &record(3)).is_err());
        assert_eq!(std::fs::read(&log).unwrap(), whole[..cut], "cut at {cut}");
    }

    // `held` entries are in the log. After one more append the log is
    // refused, or it holds them all and the new one if that was reported.
    let append_then_judge = |held: usize| {
        let appended = translog::append(&log, "policy", &record(9)).is_ok();
        match translog::verify(&log, None) {
            Ok(v) if v.valid => assert_eq!(v.entries, held + usize::from(appended)),
            Ok(_) | Err(_) => {}
        }
    };

    // The entry without its newline.
    std::fs::write(&log, &whole[..end]).unwrap();
    append_then_judge(3);

    // The last entry was written while the clock was an hour ahead.
    std::fs::write(&log, &whole).unwrap();
    let mut e = translog::read(&log).unwrap().pop().unwrap();
    let ahead = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1);
    (e.seq, e.prev, e.appended_at) = (3, e.hash.clone(), ahead);
    e.hash = sha256_hex(
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            translog::SCHEMA,
            e.seq,
            e.prev,
            e.kind,
            e.record_sha256,
            e.appended_at
        )
        .as_bytes(),
    );
    let line = serde_json::to_string(&e).unwrap();
    std::fs::write(&log, format!("{text}{line}\n")).unwrap();
    assert!(translog::verify(&log, None).unwrap().valid);
    append_then_judge(4);
}
