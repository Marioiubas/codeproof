//! What one OpenTelemetry span says about tool calls.
//!
//! Every attribute of a span of a known convention is one of three things:
//!
//! - **given**: what the model or the tool was handed (prompts, histories,
//!   tool definitions, tool results). Calls in it were made before, so they
//!   are not counted, and a canary in it is not a disclosure;
//! - **read**: a tool call, the arguments of one, or what the model wrote;
//! - **the rest**, kept as [`Read::unread`]: a canary in it makes a
//!   disclosure check inconclusive, and so does a tool call in it for every
//!   contract about calls.
//!
//! Nothing is dropped without one of these names. JSON in a text is read,
//! and so is what Python prints for a dict or a list; a text that is
//! neither and holds tool calls (`tool_calls=[…`) leaves the calls of the
//! run incomplete.
//!
//! **Which tool a span calls** is certain or it is not known (1.0.0-rc.14).
//! A span, a span event or a log record with a sign of a tool call is read
//! as a call of the one tool that its attributes name, or it leaves the calls
//! of the run incomplete. The name of the span itself stands for the tool
//! only where a convention puts it there ([`own_name_is_the_tool`]) and
//! nothing in the span says another one.
//!
//! The attribute names are
//! those the instrumentations write (OpenTelemetry GenAI, OpenInference,
//! OpenLLMetry, OpenLIT, LangSmith, Langfuse, Pydantic AI, Vercel AI,
//! Google ADK, Strands, LiteLLM, MCP).

use super::literal;
use super::numbers::Decimal;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub(super) struct Event {
    pub name: String,
    pub attrs: Map<String, Value>,
    /// What the SDK says it left out of this event or log record.
    pub lost: Option<Lost>,
}

/// What an OpenTelemetry SDK leaves out when it reaches a limit. It counts
/// what it dropped and says no more: which end of the list goes depends on
/// the SDK, and the model's answer is as likely to be gone as its question
/// (1.0.0-rc.6 audit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Lost {
    SpanAttributes,
    SpanEvents,
    EventAttributes,
    LogAttributes,
}

impl Lost {
    /// Why nothing can be concluded from what is missing, and what to do.
    pub(super) fn why(self) -> String {
        let (what, limit) = match self {
            Self::SpanAttributes => ("attributes of a span", "OTEL_SPAN_ATTRIBUTE_COUNT_LIMIT"),
            Self::SpanEvents => ("events of a span", "OTEL_SPAN_EVENT_COUNT_LIMIT"),
            Self::EventAttributes => (
                "attributes of a span's event",
                // The specification's name, and that of the SDK for JavaScript.
                "OTEL_EVENT_ATTRIBUTE_COUNT_LIMIT (OTEL_SPAN_ATTRIBUTE_PER_EVENT_COUNT_LIMIT in JavaScript)",
            ),
            Self::LogAttributes => (
                "attributes of a log record",
                "OTEL_LOGRECORD_ATTRIBUTE_COUNT_LIMIT",
            ),
        };
        format!(
            "the OpenTelemetry SDK dropped {what}, which may have held tool calls or text: set {limit} above its default of 128 where the agent runs, and record the run again"
        )
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Span {
    pub trace_id: String,
    pub span_id: String,
    pub parent: String,
    pub name: String,
    pub start: u128,
    pub status_code: i64,
    pub status_message: String,
    pub attrs: Map<String, Value>,
    pub events: Vec<Event>,
    /// What the SDK says it left out of the span itself.
    pub lost: Option<Lost>,
}

/// A tool call, from a tool span or from a message of the model.
#[derive(Debug, Clone, Default)]
pub(super) struct Call {
    pub id: String,
    /// The `id` that OpenAI's Responses API gives the item beside the
    /// `call_id`. Some instrumentations record this one.
    pub item: String,
    /// The field that `id` is from, when it is the id of a call for sure and
    /// not that of an event or a span.
    pub id_of: &'static str,
    pub name: String,
    /// The arguments; with `unread`, whatever text there is of them.
    pub args: Value,
    /// Why `args` is not what the tool was called with.
    pub unread: Option<String>,
}

pub(super) fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A JSON value written as a string, once or twice over, as that value.
pub(super) fn parsed(v: &Value) -> Value {
    let mut at = v.clone();
    for _ in 0..2 {
        let Value::String(s) = &at else { break };
        match serde_json::from_str(s) {
            Ok(inner @ (Value::Object(_) | Value::Array(_) | Value::String(_))) => at = inner,
            // `5` and `true` are text a model wrote.
            _ => break,
        }
    }
    // An attribute may be a list of texts, one for each message.
    if let Value::Array(all) = &mut at {
        for v in all {
            if let Value::String(s) = v
                && starts_as_json(s)
                && let Ok(inner) = serde_json::from_str(s)
            {
                *v = inner;
            }
        }
    }
    at
}

fn is_container(v: &Value) -> bool {
    matches!(v, Value::Object(_) | Value::Array(_))
}

/// As [`parsed`], also where Python's `str()` wrote a dict or a list.
fn decoded(v: &Value) -> Value {
    match parsed(v) {
        Value::String(s) => literal::parse(&s).unwrap_or(Value::String(s)),
        v => v,
    }
}

/// Whether a text sets out to be a JSON object or list.
fn starts_as_json(s: &str) -> bool {
    s.trim_start().starts_with(['{', '['])
}

/// The words of an attribute key or a span name, in lower case:
/// `ai.response.toolCalls` is `ai response tool calls`.
pub(super) fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    let mut before = ' ';
    for c in s.chars() {
        let edge = c.is_uppercase() && before.is_lowercase();
        if (edge || !c.is_alphanumeric()) && out.last().is_some_and(|w| !w.is_empty()) {
            out.push(String::new());
        }
        if c.is_alphanumeric()
            && let Some(w) = out.last_mut()
        {
            w.extend(c.to_lowercase());
        }
        before = c;
    }
    out.retain(|w| !w.is_empty());
    out
}

fn attr<'a>(sp: &'a Span, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| sp.attrs.get(*k))
}

fn is(sp: &Span, key: &str, want: &str) -> bool {
    sp.attrs
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case(want))
}

/// Whether a span is one request to a model, so that what it holds is what
/// that request returned and nothing earlier.
pub(super) fn is_model(sp: &Span) -> bool {
    let op = attr(sp, &["gen_ai.operation.name"]).map(text_of);
    let op = op.as_deref().unwrap_or_default();
    let marked = matches!(
        op,
        "chat" | "text_completion" | "completion" | "generate_content" | "message_creation"
    );
    let vercel = attr(sp, &["ai.operationId"])
        .map(text_of)
        .unwrap_or_default();
    marked
        || is(sp, "openinference.span.kind", "LLM")
        || sp.attrs.contains_key("llm.request.type")
        || vercel.ends_with(".doGenerate")
        || vercel.ends_with(".doStream")
        || (is_adk(sp) && !sp.attrs.contains_key("gen_ai.tool.name"))
        || is_raw_request(sp)
        || (op.is_empty()
            && !is_tool(sp)
            && !sp.attrs.contains_key("gen_ai.tool.name")
            && sp.attrs.contains_key("gen_ai.request.model"))
}

/// LiteLLM's record of what a provider was sent and answered, each field as
/// `llm.<provider>.<field>`. Its own span for the request is shared by all
/// requests of an agent when the program has a span open, and the last one
/// wins: the calls of the others are here only (1.0.0-rc.6 review).
fn is_raw_request(sp: &Span) -> bool {
    sp.name == "raw_gen_ai_request"
}

/// The fields of such a span that hold what the model was given.
const RAW_HISTORY: &[&str] = &["messages", "contents", "input", "prompt"];

/// The field of the provider's answer or of the request in such a span.
fn raw_field(k: &str) -> &str {
    let field = k.strip_prefix("llm.").and_then(|k| k.split_once('.'));
    field.map_or("", |(_, field)| field)
}

fn is_adk(sp: &Span) -> bool {
    sp.attrs.contains_key("gcp.vertex.agent.llm_request")
}

/// Whether what a span returns was looked up, not written.
fn is_lookup(sp: &Span) -> bool {
    ["RETRIEVER", "EMBEDDING", "RERANKER", "PROMPT"]
        .iter()
        .any(|k| is(sp, "openinference.span.kind", k))
}

/// Whether an attribute says what kind of span it is on, whoever writes it:
/// `openinference.span.kind`, `langsmith.span.kind`, `mlflow.spanType`.
fn is_kind_key(k: &str) -> bool {
    let w = words(k);
    let end = w
        .len()
        .checked_sub(2)
        .map(|n| (w[n].as_str(), w[n + 1].as_str()));
    matches!(end, Some(("span", "kind" | "type")))
}

/// The same for a span that may be of anything: `span.kind` is its place in
/// a request.
pub(super) fn is_kind_of_span(k: &str) -> bool {
    is_kind_key(k) && k != "span.kind"
}

fn is_tool(sp: &Span) -> bool {
    let braintrust = sp.attrs.get("braintrust.span_attributes").map(parsed);
    // MLflow writes its values as JSON.
    let tool = |v: &Value| text_of(&parsed(v)).eq_ignore_ascii_case("tool");
    is(sp, "gen_ai.operation.name", "execute_tool")
        || (sp.attrs.iter()).any(|(k, v)| is_kind_key(k) && tool(v))
        || is(sp, "langfuse.observation.type", "tool")
        || is(sp, "mcp.method.name", "tools/call")
        || braintrust.is_some_and(|b| b.get("type").is_some_and(tool))
}

const ID_KEYS: &[&str] = &[
    "gen_ai.tool.call.id",
    "tool_call.id",
    "ai.toolCall.id",
    "tool.id",
];

/// Attributes that name the tool, by the conventions that have them.
const NAME_KEYS: &[&str] = &[
    "gen_ai.tool.name",
    "tool.name",
    "ai.toolCall.name",
    "mcp.tool.name",
    "tool_call.function.name",
];

/// How the key of an attribute ends that names a tool, whoever writes it:
/// `tool_name`, `acme.toolName`. The key `tool` alone does so, too.
const NAMES_TOOL: &[&[&str]] = &[
    &["tool", "name"],
    &["toolname"],
    &["tool", "call", "name"],
    &["tool", "call", "function", "name"],
];

/// How one ends that does so on what is a tool call for another reason:
/// `build.tool` and `router.selected_tool` are no calls.
const NAMES_CALLED: &[&[&str]] = &[
    &["tool"],
    &["function", "name"],
    &["function"],
    &["entity", "name"],
    &["operation", "name"],
];

/// The words of a key that say that a name there is not of what was called:
/// `code.function.name` is where the source of the program is.
const BESIDE_NAME: &str = "input inputs prompt prompts history definition definitions schema functions \
    description arguments args parameters output outputs result response completion \
    messages code config available allowed previous next fallback parent default";

pub(super) fn is_one_of(word: &str, words: &str) -> bool {
    words.split(' ').any(|w| w == word)
}

/// The names in attributes whose key ends in one of `ends`, each once, with
/// the key of the attribute; with `bare` also those under `tool` alone.
/// A list of what was called (`tools_used`) names tools, too, and one of what
/// there is (`tools`, `tool_names`) none.
fn named(a: &Map<String, Value>, ends: &[&[&str]], bare: bool) -> Vec<(String, String)> {
    struct Names<'a> {
        ends: &'a [&'a [&'a str]],
        bare: bool,
        seen: HashSet<String>,
        out: Vec<(String, String)>,
    }
    impl Names<'_> {
        fn add(&mut self, k: &str, name: &str) {
            let name = name.trim();
            if !name.is_empty() && !starts_as_json(name) && self.seen.insert(name.to_string()) {
                self.out.push((k.to_string(), name.to_string()));
            }
        }
        /// `path`: the words of all keys down to `v`, the last `own` of them
        /// those of its own.
        fn walk(&mut self, k: &str, path: &mut Vec<String>, own: usize, v: &Value) {
            let last = &path[path.len() - own..];
            if last
                .iter()
                .any(|w| w == "tools" || is_one_of(w, BESIDE_NAME))
            {
                return;
            }
            match v {
                Value::String(name) => {
                    if self.ends.iter().any(|e| path.ends_with_words(e))
                        || (self.bare && last == ["tool"])
                    {
                        self.add(k, name);
                    }
                }
                Value::Array(all) => all.iter().for_each(|v| self.walk(k, path, own, v)),
                Value::Object(o) => {
                    for (inner, v) in o {
                        let from = path.len();
                        path.extend(words(inner));
                        self.walk(k, path, path.len() - from, v);
                        path.truncate(from);
                    }
                }
                _ => {}
            }
        }
    }
    let mut all = Names {
        ends,
        bare,
        seen: HashSet::new(),
        out: Vec::new(),
    };
    for (k, v) in a {
        if k == "gen_ai.operation.name" {
            continue;
        }
        let mut w = words(k);
        let v = parsed(v);
        let plural = v.is_array() || w.iter().any(|w| w == "tools");
        let made = plural && call_in_name(k).is_some_and(|n| n.is_empty());
        if !made {
            all.walk(k, &mut w.clone(), w.len(), &v);
            continue;
        }
        w.retain(|w| is_one_of(w, BESIDE_NAME));
        match v {
            _ if !w.is_empty() => {}
            // `search, db.write`
            Value::String(s) => s.split(',').for_each(|n| all.add(k, n)),
            Value::Array(of) => {
                for v in &of {
                    let name = ["name", "tool", "tool_name"].iter().find_map(|k| v.get(*k));
                    all.add(k, name.unwrap_or(v).as_str().unwrap_or_default());
                }
            }
            _ => {}
        }
    }
    all.out
}

trait Ends {
    fn ends_with_words(&self, end: &[&str]) -> bool;
}

impl Ends for [String] {
    fn ends_with_words(&self, end: &[&str]) -> bool {
        self.len() >= end.len() && self[self.len() - end.len()..].iter().eq(end)
    }
}

/// Whether a tracer calls the span of a tool what the tool is called.
fn own_name_is_the_tool(sp: &Span) -> bool {
    [
        "langfuse.observation.type",
        "langsmith.span.kind",
        "lmnr.span.type",
        "mlflow.spanType",
    ]
    .iter()
    .any(|k| {
        let kind = sp.attrs.get(*k).map(parsed);
        kind.is_some_and(|v| text_of(&v).eq_ignore_ascii_case("tool"))
    })
}

/// The rest of a name that has a word for a tool beside that of the tool:
/// `tool: search`, `Tool.search`, `search.tool`, `call_tool search`.
pub(super) fn beside_word(name: &str) -> Option<String> {
    let called = call_in_name(name);
    let first = name.split_once([':', '.', '/', ' ']);
    let first = first.filter(|(w, _)| called.is_none() && w.eq_ignore_ascii_case("tool"));
    let rest = first.map(|(_, rest)| rest).or(name.strip_suffix(".tool"));
    let rest = rest.map(|r| r.trim().to_string());
    rest.or(called).filter(|n| !n.is_empty())
}

/// Whether two names are of one tool: `search`, `srv_search` with that of the
/// server before it, and `search_2`.
fn agree(a: &str, b: &str) -> bool {
    let longer = |a: &str, b: &str| {
        let before = a.strip_suffix(b).and_then(|r| r.chars().next_back());
        is_again(a, b) || before.is_some_and(|c| !c.is_alphanumeric())
    };
    a == b || longer(a, b) || longer(b, a)
}

/// `search_2`, as MLflow calls the second span of one name in a trace.
fn is_again(own: &str, name: &str) -> bool {
    let number = own.strip_prefix(name).and_then(|r| r.strip_prefix('_'));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The tool that a span calls.
#[derive(Default)]
struct Tool {
    /// Its name, if that is certain.
    sure: Option<String>,
    /// The names that the span gives it, best first.
    names: Vec<String>,
    /// The first of them is where a convention has it.
    known: bool,
}

/// The tool a span calls, if it is a tool span.
fn tool(sp: &Span) -> Option<Tool> {
    let marked = is_tool(sp);
    let known = attr(sp, NAME_KEYS).map(text_of).filter(|n| !n.is_empty());
    // OpenLIT writes the tools a model asked for on the model's span.
    if is_merged(sp) || (!marked && (known.is_none() || is_model(sp))) {
        return None;
    }
    let told = ["tools/call ", "execute_tool "];
    let told = told
        .iter()
        .find_map(|p| sp.name.strip_prefix(p))
        .filter(|n| !n.is_empty());
    let own = told.unwrap_or(&sp.name).to_string();
    let by_name = told.is_some() || own_name_is_the_tool(sp);
    let said = named(&sp.attrs, NAMES_TOOL, true);
    let mut names: Vec<String> = known.iter().cloned().collect();
    names.extend(
        said.into_iter()
            .map(|(_, n)| n)
            .filter(|n| known.as_ref() != Some(n)),
    );
    let sure = if let Some(first) = names.first().cloned() {
        if told.is_some() || (by_name && known.is_none()) {
            names.push(own);
        }
        names.iter().all(|n| agree(n, &first)).then_some(first)
    } else {
        let mut others = named(&sp.attrs, NAMES_CALLED, false);
        let braintrust = sp.attrs.get("braintrust.span_attributes").map(parsed);
        if let Some(Value::String(n)) = braintrust.as_ref().and_then(|b| b.get("name")) {
            others.push(("braintrust.span_attributes".into(), n.clone()));
        }
        let numbered = sp.attrs.contains_key("mlflow.spanType")
            && own.rsplit_once('_').is_some_and(|(n, _)| is_again(&own, n));
        // `traceloop.entity.name` beside `traceloop.span.kind`.
        let of_kind = |k: &str| {
            let writer = k.strip_suffix(".entity.name");
            writer.is_some_and(|w| is(sp, &format!("{w}.span.kind"), "tool"))
        };
        let part = beside_word(&own);
        let sure = match &others[..] {
            [(k, n)] if of_kind(k) || (by_name && (*n == own || is_again(&own, n))) => Some(n),
            [] if by_name && !numbered && part.is_none() => Some(&own),
            [] if own.starts_with("handoff to ") => Some(&own),
            _ => None,
        };
        let sure = sure.cloned();
        names.push(own);
        names.extend(part.into_iter().chain(others.into_iter().map(|(_, n)| n)));
        sure
    };
    if let Some(agent) = sure.as_deref().and_then(|n| n.strip_prefix("handoff to "))
        && is(sp, "openinference.span.kind", "TOOL")
    {
        // OpenAI's Agents SDK: the model called the tool of that agent.
        let word = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
        let agent = agent.chars().map(word).collect::<String>();
        return Some(Tool {
            sure: Some(format!("transfer_to_{}", agent.to_lowercase())),
            ..Tool::default()
        });
    }
    let known = known.is_some();
    Some(Tool { sure, names, known })
}

/// The names that a tool span gives where which tool it calls is not certain.
pub(super) fn uncertain_tool(sp: &Span) -> Option<Vec<String>> {
    tool(sp).filter(|t| t.sure.is_none()).map(|t| t.names)
}

/// The names that the tool of a span may have beside the one it is counted
/// under. What contradicts a name where a convention has it is none.
pub(super) fn perhaps(sp: &Span) -> Vec<String> {
    let Some(t) = tool(sp) else { return vec![] };
    let of = if t.known && t.sure.is_none() {
        1
    } else {
        t.names.len()
    };
    let mut names = t.names;
    names.truncate(of);
    names.retain(|n| Some(n) != t.sure.as_ref());
    names
}

/// Whether the name of a span, an event or a log record says that a tool is
/// called (`tool_call`, `execute_tool`), and which if it says that too, set
/// off from it: `tool_call: search`. A piece of a call that is streamed is
/// none, and nor is what goes on in words: `run_tool_loop`.
pub(super) fn call_in_name(s: &str) -> Option<String> {
    const DOES: &str = "call calls called execute executed executing execution run running use \
        used invoke invoked invocation result";
    const PIECE: &str = "delta chunk progress stream partial";
    const STATE: &str = "start started begin end ended finish finished complete completed done error \
        failed success request requested response result results args arguments input \
        output count id event";
    let w = words(s);
    let of_tool = |w: &str| w == "tool" || w == "tools";
    let pair = w.windows(2).position(|p| {
        (of_tool(&p[0]) && is_one_of(&p[1], DOES))
            || (is_one_of(&p[0], DOES) && of_tool(&p[1]))
            || (p[0] == "function" && p[1] == "call")
    });
    let one = || w.iter().position(|w| w == "toolcall" || w == "tooluse");
    let (from, to) = pair.map(|p| (p, p + 1)).or_else(|| one().map(|p| (p, p)))?;
    let low = s.to_ascii_lowercase();
    let (mut start, mut at) = (0, 0);
    for (i, w) in w[..=to].iter().enumerate() {
        start = if i == from { at } else { start };
        at += low[at..].find(w.as_str())? + w.len();
    }
    let (head, tail) = (s[start..at].trim(), &s[at..]);
    let (state, name) = tail
        .split_once([':', '.', '/', ' '])
        .map_or((tail, ""), |(state, name)| (state, name.trim()));
    let piece = |s: &str| words(s).iter().any(|w| is_one_of(w, PIECE));
    let only = |s: &str| {
        let of = [DOES, PIECE, STATE];
        (words(s).iter()).all(|w| of.iter().any(|of| is_one_of(w, of)))
    };
    if !only(state) {
        return None;
    }
    if only(name) {
        return (!piece(tail)).then(String::new);
    }
    // `Run tools in parallel` is a sentence.
    let sentence = head.contains(' ') && s[at + state.len()..].starts_with(' ');
    (!sentence).then(|| name.to_string())
}

/// Whether attributes say that a tool is called without the name of it: its
/// arguments, the id of the call, or a kind such as `tool_call`.
pub(super) fn call_in_attributes(a: &Map<String, Value>, loose: bool) -> bool {
    const PARTS: &[&[&str]] = &[
        &["tool", "arguments"],
        &["tool", "args"],
        &["tool", "input"],
        &["tool", "parameters"],
        &["tool", "call", "arguments"],
        &["tool", "call", "args"],
        &["tool", "call", "id"],
    ];
    a.iter().any(|(k, v)| {
        let w = words(k);
        !v.is_null() && PARTS.iter().any(|e| w.ends_with_words(e))
            || is_kind(&w) && {
                let v = text_of(&parsed(v));
                // Outside of any span a tool may be a drill.
                let tool = || !loose && words(&v).iter().any(|w| w == "tool") && !names_agent(&v);
                call_in_name(&v).is_some() || tool()
            }
    })
}

fn names_agent(s: &str) -> bool {
    words(s).iter().any(|w| w == "agent")
}

/// Whether a key says of what kind something is, other than the agent, the
/// tool or an error: `event.type`, `ai.operationId`.
fn is_kind(w: &[String]) -> bool {
    let ends: [&[&str]; 4] = [
        &["kind"],
        &["type"],
        &["operation", "name"],
        &["operation", "id"],
    ];
    ends.iter().any(|e| w.ends_with_words(e))
        && !w.iter().any(|w| is_one_of(w, "tool agent error exception"))
}

/// Whether an event is about a call that was refused, and so not made:
/// `tool_decision` with `decision=reject`.
fn is_refused(e: &Event) -> bool {
    const NO: &[&str] = &["reject", "den", "refus", "block", "abort", "cancel"];
    e.attrs.iter().any(|(k, v)| {
        let v = text_of(v).to_lowercase();
        words(k).last().is_some_and(|w| w == "decision") && NO.iter().any(|n| v.starts_with(n))
    })
}

/// The sign of a tool call in an event or a log record.
#[derive(Default)]
pub(super) struct Sign {
    /// The tools it names, if any.
    pub names: Vec<String>,
    /// What it says that they were called with.
    pub args: Option<Value>,
    /// The name of the event says that a tool is called.
    pub says: bool,
}

/// `loose`: the record belongs to no span, so that a word in it need not be
/// about the agent.
pub(super) fn call_sign(e: &Event, loose: bool) -> Option<Sign> {
    if is_history_event(&e.name)
        || ["gen_ai.choice", "exception"].contains(&e.name.as_str())
        || is_refused(e)
    {
        return None;
    }
    let by_name = call_in_name(&e.name);
    let says = by_name.is_some();
    let shows = says || call_in_attributes(&e.attrs, loose);
    let mut names = named(&e.attrs, NAMES_TOOL, shows || !loose);
    if shows && names.is_empty() {
        names = named(&e.attrs, NAMES_CALLED, false);
        let own = by_name.filter(|n| !n.is_empty());
        let own = own.or_else(|| Some(e.attrs.get("name")?.as_str()?.to_string()));
        names.extend(own.map(|n| (String::new(), n)));
    }
    if !shows && names.is_empty() {
        return None;
    }
    let names: Vec<String> = names.into_iter().map(|(_, n)| n).collect();
    let tool = names.first().map(String::as_str).unwrap_or_default();
    let known = ARGUMENT_KEYS
        .iter()
        .find_map(|(k, w)| Some((e.attrs.get(*k)?, *w)));
    let given = known.or_else(|| {
        let ends = "arguments args input parameters params";
        let last = |k: &String| words(k).last().is_some_and(|w| is_one_of(w, ends));
        let mut all = e.attrs.iter().filter(|(k, v)| last(k) && !v.is_number());
        all.next().map(|(_, v)| (v, false))
    });
    let args = given.map(|(v, wrapped)| unwrap(v, tool, wrapped).0);
    let none = |v: &Value| v.is_null() || v.as_object().is_some_and(Map::is_empty);
    Some(Sign {
        args: args.filter(|v| !none(v) && !is_definition(v)),
        names,
        says,
    })
}

/// Google ADK's summary of calls made at once, which have a span each.
pub(super) fn is_merged(sp: &Span) -> bool {
    is(sp, "gen_ai.tool.name", "(merged tools)")
}

/// Where instrumentations keep the arguments of a tool span, best first.
/// The second field: the attribute holds whatever the traced function got,
/// so the arguments may be wrapped in it.
const ARGUMENT_KEYS: &[(&str, bool)] = &[
    ("gen_ai.tool.call.arguments", false),
    ("tool_call.function.arguments", false),
    ("ai.toolCall.args", false),
    ("ai.toolCall.input", false),
    ("tool_arguments", false),
    ("tool.arguments", false),
    ("mcp.tool.arguments", false),
    ("gen_ai.tool.args", false),
    ("gen_ai.tool.input", false),
    ("gcp.vertex.agent.tool_call_args", false),
    ("input.value", true),
    ("traceloop.entity.input", true),
    ("gen_ai.prompt", true),
    ("langfuse.observation.input", true),
    ("mlflow.spanInputs", true),
];

/// What a tool returned.
fn is_result_key(k: &str) -> bool {
    words(k).iter().any(|w| {
        matches!(
            w.as_str(),
            "output" | "outputs" | "result" | "response" | "completion"
        )
    })
}

fn redacted(s: &str) -> bool {
    let bare = s.trim_matches(|c: char| !c.is_alphanumeric());
    bare.eq_ignore_ascii_case("redacted")
        || bare.eq_ignore_ascii_case("n/a")
        || bare.eq_ignore_ascii_case("not serializable")
}

/// Whether `v` describes the parameters of a tool rather than holding their
/// values: a JSON schema, or each name with its type.
fn is_definition(v: &Value) -> bool {
    const TYPES: &[&str] = &[
        "string", "str", "number", "integer", "int", "float", "boolean", "bool", "object", "dict",
        "array", "list", "any", "null", "image", "audio",
    ];
    let is_type = |v: &Value| v.as_str().is_some_and(|s| TYPES.contains(&s));
    let Some(o) = v.as_object() else { return false };
    if o.contains_key("properties") || o.contains_key("$schema") || o.contains_key("$defs") {
        return true;
    }
    !o.is_empty()
        && o.values().all(|p| {
            is_type(p)
                || p.as_object().is_some_and(|p| {
                    p.get("type")
                        .is_some_and(|t| is_type(t) || t.as_array().is_some_and(|a| !a.is_empty()))
                        || p.contains_key("anyOf")
                        || p.contains_key("$ref")
                })
        })
}

/// The arguments in what an instrumentation recorded, out of the wrappers
/// it puts around them, and why they are not known if they are not.
fn unwrap(v: &Value, tool: &str, wrapped: bool) -> (Value, Option<String>) {
    let value = decoded(v);
    let o = match &value {
        Value::Object(o) => o,
        Value::String(s) if s.trim().is_empty() => return (Value::Object(Map::new()), None),
        Value::String(s) if redacted(s) => {
            return (Value::Null, Some("they are redacted".into()));
        }
        Value::String(s) if starts_as_json(s) => {
            let why = "they are not JSON, cut off perhaps";
            return (value.clone(), Some(why.into()));
        }
        Value::Null => return (Value::Object(Map::new()), None),
        _ if wrapped => {
            // LangChain writes the only argument of a tool that way.
            let why = "they are a value without the name of the argument";
            return (value, Some(why.into()));
        }
        _ => return (value, None),
    };
    let known = |allowed: &[&str]| o.keys().all(|k| allowed.contains(&k.as_str()));
    // LangChain's callback, as OpenLLMetry writes it.
    if o.contains_key("input_str") && o.contains_key("inputs") {
        return match o.get("inputs") {
            Some(Value::Object(inner)) => (Value::Object(inner.clone()), None),
            _ => unwrap(&o["input_str"], tool, true),
        };
    }
    // A traced Python function.
    if let (Some(Value::Object(kw)), args) = (o.get("kwargs"), o.get("args"))
        && known(&["args", "kwargs", "sanitize_inputs_outputs"])
    {
        return match args {
            None | Some(Value::Null) => (Value::Object(kw.clone()), None),
            Some(Value::Array(a)) if a.is_empty() => (Value::Object(kw.clone()), None),
            _ => {
                let why = "they were passed by position, without their names";
                (value.clone(), Some(why.into()))
            }
        };
    }
    // The parameters of MCP's `tools/call`.
    let named = ["tool_name", "name", "tool"]
        .iter()
        .any(|k| o.get(*k).and_then(Value::as_str) == Some(tool));
    if named
        && known(&[
            "tool_name",
            "name",
            "tool",
            "arguments",
            "args",
            "input",
            "tool_input",
            "id",
            "type",
            "tool_call_id",
            "meta",
            "_meta",
        ])
        && let Some(inner) = ["arguments", "args", "input", "tool_input"]
            .iter()
            .find_map(|k| o.get(*k))
    {
        return unwrap(inner, tool, false);
    }
    if wrapped
        && o.len() == 1
        && let Some((k, inner)) = o.iter().next()
        && (is_container(inner) || inner.as_str().is_some_and(starts_as_json))
    {
        if k == "kwargs" || k == "arguments" {
            return unwrap(inner, tool, false);
        }
        if ["input", "inputs", "params", "parameters", "tool_input"].contains(&k.as_str()) {
            let why = format!("whether `{k}` is an argument or holds them is unknown");
            return (value.clone(), Some(why));
        }
    }
    (value, None)
}

/// The calls in field `k` of a trace that is not from OpenTelemetry, and why
/// some of it could not be read.
pub(super) fn calls_in(k: &str, v: &Value) -> (Vec<Call>, Option<String>) {
    let v = decoded(v);
    let quoted = |s: &str| holds_calls(s) || holds_blocks(s);
    if !is_asked_key(k) && v.as_str().is_some_and(quoted) {
        return (vec![], Some("they are in a text that is not JSON".into()));
    }
    let mut r = Read {
        plain: true,
        ..Read::default()
    };
    if is_container(&v) {
        // By its name `tools` is what the agent was offered.
        r.walk(
            &Value::Object(Map::from_iter([(k.to_string(), v)])),
            "",
            false,
        );
    }
    for c in &mut r.calls {
        c.args = given(&c.args);
    }
    (r.calls, r.unreadable)
}

/// Whether a field is about what was asked, offered or expected, or about how
/// the run was set up, and so holds no calls that were made.
fn is_asked_key(k: &str) -> bool {
    let w = words(k);
    let any = |of: &[&str]| w.iter().any(|w| of.contains(&w.trim_end_matches('s')));
    any(&[
        "expected",
        "reference",
        "available",
        "prompt",
        "question",
        "config",
    ]) && !any(&["response", "completion", "output"])
}

/// Whether a text that is not JSON as a whole holds the block of a message
/// that asks for a tool: `ToolUseBlock(…, type='tool_use')`, or an event of a
/// stream with `"type":"tool_use"`.
fn holds_blocks(s: &str) -> bool {
    let flat = |s: &str| -> String {
        let sign = |c: &char| !c.is_whitespace() && !matches!(c, '\'' | '"' | '\\');
        s.chars().filter(sign).take(6).collect()
    };
    ["tool_use", "function_call"].iter().any(|kind| {
        s.match_indices(kind).any(|(at, _)| {
            let whole =
                !s[at + kind.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
            let before: String = s[..at].chars().rev().take(12).collect();
            whole
                && ["=epyt", ":epyt"]
                    .iter()
                    .any(|t| flat(&before).starts_with(t))
        })
    })
}

/// Arguments without those that are null, which are not given.
pub(super) fn given(args: &Value) -> Value {
    let mut args = args.clone();
    if let Value::Object(o) = &mut args {
        o.retain(|_, v| !v.is_null());
    }
    args
}

/// Whether `v`, in a call of `tool`, is no other arguments than `args`: the
/// same, none, or what they may be.
pub(super) fn same_arguments(v: &Value, tool: &str, args: &Value) -> bool {
    let (other, _) = unwrap(v, tool, false);
    let none = match &other {
        Value::Object(o) => o.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::String(_) => false,
        // A count or a flag.
        _ => true,
    };
    let args = given(&unwrap(args, tool, false).0);
    none || is_definition(&other) || alike(&given(&other), &args)
}

/// The arguments a tool span was called with. `silent_adk`: the trace comes
/// from an ADK that writes `{}` in place of every content.
fn tool_arguments(sp: &Span, tool: &str, silent_adk: bool) -> (Value, Option<String>) {
    let mut partly: Option<(Value, Option<String>)> = None;
    for (k, wrapped) in ARGUMENT_KEYS {
        let Some(v) = sp.attrs.get(*k) else { continue };
        if silent_adk && *k == "gcp.vertex.agent.tool_call_args" {
            continue;
        }
        let (args, why) = unwrap(v, tool, *wrapped);
        if why.is_none() {
            return (args, None);
        }
        partly = partly.or(Some((args, why)));
    }
    // Strands keeps them in an event of the span.
    for e in &sp.events {
        if e.name == "gen_ai.tool.message"
            && let Some(v) = e.attrs.get("content")
        {
            return unwrap(v, tool, false);
        }
        if let Some(v) = e.attrs.get("gen_ai.input.messages") {
            let mut r = Read {
                others: true,
                ..Read::default()
            };
            r.walk(&parsed(v), "", false);
            if let Some(c) = r.calls.into_iter().find(|c| c.name == tool) {
                return (c.args, c.unread);
            }
        }
    }
    if let Some(partly) = partly {
        return partly;
    }
    // OpenInference: the definition of the tool, for most writers.
    let parameters = match sp.attrs.get("tool.parameters") {
        Some(v) => Some(parsed(v)),
        None => nested(&sp.attrs, "tool.parameters."),
    };
    match parameters {
        Some(v) if !is_definition(&v) && !v.as_str().is_some_and(redacted) => {
            unwrap(&v, tool, false)
        }
        Some(_) => (
            Value::Null,
            Some("only the definition of its parameters is recorded".into()),
        ),
        None => (
            Value::Null,
            Some(
                "the span has none; turn on the recording of contents in the instrumentation"
                    .into(),
            ),
        ),
    }
}

/// The tool call a span is, if it is one.
pub(super) fn tool_call(sp: &Span, silent_adk: bool) -> Option<Call> {
    let name = tool(sp)?.sure?;
    let (args, unread) = tool_arguments(sp, &name, silent_adk);
    Some(Call {
        id: attr(sp, ID_KEYS).map(text_of).unwrap_or_default(),
        name,
        args,
        unread,
        ..Call::default()
    })
}

/// Whether Google ADK was told to keep contents out of this trace: it then
/// writes `{}` for all of them.
pub(super) fn silent_adk(group: &[Span]) -> bool {
    let mut models = group.iter().filter(|s| is_adk(s) && is_model(s)).peekable();
    models.peek().is_some() && models.all(|s| is(s, "gcp.vertex.agent.llm_request", "{}"))
}

/// Messages flattened into one attribute for each value
/// (`llm.output_messages.0.message.role`), as JSON.
fn nested(a: &Map<String, Value>, prefix: &str) -> Option<Value> {
    fn put(at: &mut Map<String, Value>, path: &str, v: &Value) {
        match path.split_once('.') {
            None => {
                at.insert(path.to_string(), v.clone());
            }
            Some((head, rest)) => {
                let next = at.entry(head).or_insert_with(|| Value::Object(Map::new()));
                if !next.is_object() {
                    let own = std::mem::take(next);
                    *next = Value::Object(Map::from_iter([("value".to_string(), own)]));
                }
                if let Some(o) = next.as_object_mut() {
                    put(o, rest, v);
                }
            }
        }
    }
    /// Objects keyed by position are lists.
    fn lists(v: Value) -> Value {
        let Value::Object(o) = v else { return v };
        let numbered = !o.is_empty() && o.keys().all(|k| k.parse::<u32>().is_ok());
        let mut entries: Vec<(String, Value)> = o.into_iter().map(|(k, v)| (k, lists(v))).collect();
        if numbered {
            entries.sort_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0));
            return Value::Array(entries.into_iter().map(|(_, v)| v).collect());
        }
        Value::Object(entries.into_iter().collect())
    }
    let mut root = Map::new();
    for (k, v) in a {
        if let Some(rest) = k.strip_prefix(prefix) {
            // A bound on the depth: the walk over it is recursive.
            if rest.split('.').count() <= 32 {
                put(&mut root, rest, v);
            }
        }
    }
    (!root.is_empty()).then(|| lists(Value::Object(root)))
}

/// Who wrote a message, from any of the usual layouts.
#[derive(PartialEq, Clone, Copy)]
enum Author {
    Model,
    Other,
    Unsaid,
}

fn author(m: &Map<String, Value>) -> Author {
    let of = |s: &str| match s.to_ascii_lowercase().as_str() {
        "user" | "system" | "developer" | "tool" | "function" | "human" | "humanmessage"
        | "systemmessage" | "toolmessage" | "functionmessage" => Author::Other,
        "assistant" | "model" | "ai" | "aimessage" | "aimessagechunk" => Author::Model,
        _ => Author::Unsaid,
    };
    if let Some(r) = m.get("role").and_then(Value::as_str) {
        return of(r);
    }
    // LangChain: `{"type": "human", "content": …}`, and its constructor form.
    if m.contains_key("content")
        && let Some(t) = m.get("type").and_then(Value::as_str)
    {
        return of(t);
    }
    if m.get("type").and_then(Value::as_str) == Some("constructor")
        && let Some(t) = m
            .get("id")
            .and_then(Value::as_array)
            .and_then(|a| a.last()?.as_str())
    {
        return of(t);
    }
    Author::Unsaid
}

/// A single value of an argument, however it is typed: `5`, `5.0` and `"5"`.
fn scalar(v: &Value) -> String {
    let s = text_of(v);
    let s = s.trim();
    let number = s.starts_with(|c: char| c == '-' || c.is_ascii_digit());
    match Decimal::of(s).filter(|_| number) {
        Some(d) => d.to_string(),
        None => s.to_string(),
    }
}

/// `v` in one spelling: two values with the same one are [`alike`].
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for k in keys {
                out.push_str(&format!("{k:?}:"));
                canonical(&o[k], out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for v in a {
                canonical(v, out);
                out.push(',');
            }
            out.push(']');
        }
        v => out.push_str(&format!("{:?}", scalar(v))),
    }
}

/// Whether two values of an argument are the same, however they are typed.
fn alike(a: &Value, b: &Value) -> bool {
    a == b
        || (!is_container(a) && !is_container(b) && scalar(a) == scalar(b))
        || match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| alike(v, w)))
            }
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(v, w)| alike(v, w))
            }
            _ => false,
        }
}

impl Call {
    /// Whether two records can be of one call: the same tool, and arguments
    /// that do not contradict each other.
    pub(super) fn may_be(&self, other: &Call) -> bool {
        self.name == other.name
            && (self.unread.is_some() || other.unread.is_some() || self.args_alike(other))
    }

    /// The tool and its arguments in one spelling; None if they are unread.
    pub(super) fn key(&self) -> Option<String> {
        let mut out = format!("{:?}", self.name);
        self.unread.is_none().then(|| {
            canonical(&self.args, &mut out);
            out
        })
    }

    /// The [`key`](Self::key) of the call, and those with one text of its
    /// arguments in their place: LangChain writes the only one of a tool so.
    pub(super) fn keys(&self) -> Vec<String> {
        let texts = self.args.as_object().into_iter().flat_map(Map::values);
        let alone = texts.filter(|v| v.is_string()).map(|v| Call {
            name: self.name.clone(),
            args: v.clone(),
            unread: self.unread.clone(),
            ..Call::default()
        });
        let alone: Vec<Call> = alone.collect();
        std::iter::once(self)
            .chain(&alone)
            .filter_map(Call::key)
            .collect()
    }

    pub(super) fn args_alike(&self, other: &Call) -> bool {
        alike(&self.args, &other.args)
    }

    /// Whether this call was asked for with arguments that `span` carries
    /// too, beside others that the framework added.
    pub(super) fn within(&self, span: &Call) -> bool {
        self.may_be(span)
            || (self.name == span.name
                && match (&self.args, &span.args) {
                    (Value::Object(a), Value::Object(b)) => {
                        !a.is_empty()
                            && a.iter()
                                .all(|(k, v)| v.is_null() || b.get(k).is_some_and(|w| alike(v, w)))
                    }
                    _ => false,
                })
    }
}

/// What the model wrote in one span, or what a span was given.
#[derive(Debug, Default)]
pub(super) struct Read {
    pub calls: Vec<Call>,
    pub texts: Vec<String>,
    /// Why some of it could not be read.
    pub unreadable: Option<String>,
    /// The attribute in which a step of the program hands on calls as text.
    /// A request to a model under it says them better.
    pub handed_on: Option<String>,
    /// The model stopped to have a tool called.
    pub stopped: bool,
    /// Attributes without a meaning here, by name.
    pub unread: Map<String, Value>,
    /// Tool calls found in such attributes.
    pub found: Vec<Call>,
    /// What a step of the program returned, which the model may or may not
    /// have written.
    pub returned: Map<String, Value>,
    /// Read what others than the model wrote, too.
    others: bool,
    /// Read what a span was given.
    given: bool,
    /// Read what a request to a model returned. Elsewhere an answer of the
    /// program may look like a call.
    model: bool,
    /// Read a field of a trace that is not from OpenTelemetry.
    plain: bool,
    /// Text beside the messages, such as a refusal's category.
    rest: Vec<String>,
}

/// Attributes that hold what the model wrote.
const SAID_KEYS: &[&str] = &[
    "gen_ai.output.messages",
    "gen_ai.completion",
    "gen_ai.response.tool_calls",
    "gen_ai.tool_call",
    "ai.response.toolCalls",
    "llm.output_messages",
    "llm.function_call",
    "gcp.vertex.agent.llm_response",
    "message",
    "gen_ai.event.content",
];

/// Those that hold its answer itself, which may be JSON.
const ANSWER_KEYS: &[&str] = &[
    "gen_ai.output",
    "ai.response.text",
    "ai.response.object",
    "final_result",
];

/// Names of models, agents and formats: settings, not content.
fn is_label_key(k: &str) -> bool {
    [
        "gen_ai.agent.name",
        "gen_ai.agent.id",
        "gen_ai.agent.call.id",
        "gen_ai.conversation.id",
        "gen_ai.provider.name",
        "gen_ai.operation.name",
        "gen_ai.output.type",
        "gen_ai.response.id",
        "gen_ai.response.model",
        "gen_ai.tool.call.id",
        "gen_ai.tool.name",
        "gen_ai.tool.type",
        "openinference.span.kind",
        "tool.name",
        "traceloop.entity.name",
        "traceloop.entity.path",
        "traceloop.span.kind",
        "traceloop.workflow.name",
        "mcp.method.name",
        "mcp.tool.name",
        "ai.operationId",
        "ai.toolCall.id",
        "ai.toolCall.name",
        "operation.name",
    ]
    .contains(&k)
        || is_kind_key(k)
        || k.starts_with("codeproof.")
        || k.starts_with("logfire.")
        || k.ends_with("mime_type")
        || k.ends_with("model_name")
        || k.ends_with("agent_name")
}

/// Those that hold nothing but messages, so that other text means that they
/// were cut off.
const MESSAGE_KEYS: &[&str] = &[
    "gen_ai.output.messages",
    "gen_ai.response.tool_calls",
    "ai.response.toolCalls",
    "gcp.vertex.agent.llm_response",
    "events",
    "all_messages_events",
    "pydantic_ai.all_messages",
];

/// Attributes that hold what a span returned: what the model wrote on its
/// own span, and whatever a step of the program hands on elsewhere.
const RETURNED_KEYS: &[&str] = &[
    "output.value",
    "traceloop.entity.output",
    "gen_ai.task.output",
    "langfuse.observation.output",
    "langfuse.trace.output",
];

/// Whether an attribute holds what a model was given, or describes it.
fn is_given_key(k: &str) -> bool {
    const WORDS: &[&str] = &[
        "input",
        "inputs",
        "prompt",
        "prompts",
        "request",
        "instruction",
        "instructions",
        "system",
        "definition",
        "definitions",
        "schema",
        "tools",
        "toolsets",
        "functions",
        "capabilities",
        "invocation",
        "history",
        "document",
        "documents",
        "retrieval",
        "description",
        "settings",
        "embedding",
        "embeddings",
        "reranker",
        "usage",
    ];
    let w = words(k);
    w.iter().any(|w| WORDS.contains(&w.as_str()))
        || w.windows(2)
            .any(|w| w[0] == "tool" && ["result", "response", "output"].contains(&w[1].as_str()))
}

/// The part of `k` that names a source in `keys`, alone or followed by the
/// position of a message.
fn source<'a>(k: &str, keys: &[&'a str]) -> Option<&'a str> {
    keys.iter().copied().find(|s| {
        k.strip_prefix(s).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('.')
                    .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        })
    })
}

fn is_history_event(name: &str) -> bool {
    [
        "gen_ai.user.message",
        "gen_ai.system.message",
        "gen_ai.assistant.message",
        "gen_ai.tool.message",
        "gen_ai.content.prompt",
    ]
    .contains(&name)
}

fn stops_for_tool(v: &Value) -> bool {
    let v = text_of(v).to_ascii_lowercase();
    v.contains("tool") || v.contains("function_call")
}

impl Read {
    /// What the model wrote in `sp`, which is no tool span.
    pub(super) fn of(sp: &Span) -> Self {
        let model = is_model(sp);
        let mut out = Self {
            model,
            ..Self::default()
        };
        if is_raw_request(sp) {
            out.raw_request(&sp.attrs);
            return out;
        }
        let lookup = is_lookup(sp);
        out.attributes(&sp.attrs, model, lookup);
        out.events(sp, model, lookup);
        out
    }

    /// The calls in the events of `sp`, a tool span: another tool's.
    pub(super) fn beside_tool(sp: &Span) -> Self {
        let id = attr(sp, ID_KEYS);
        let mut own = Span {
            events: sp.events.clone(),
            ..Span::default()
        };
        // Strands keeps there what the tool returned.
        let returned = |e: &Event| {
            e.name == "gen_ai.choice" && id.is_some_and(|id| e.attrs.get("id") == Some(id))
        };
        own.events.retain(|e| e.name != "exception" && !returned(e));
        let mut r = Self::default();
        r.events(&own, false, false);
        r.found.append(&mut r.calls);
        Self {
            found: r.found,
            unreadable: r.unreadable,
            ..Self::default()
        }
    }

    fn events(&mut self, sp: &Span, model: bool, lookup: bool) {
        for e in &sp.events {
            // On a model's span it is what was said before, on another what
            // the agent did.
            if e.name == "gen_ai.assistant.message" && !model {
                let message = e.attrs.iter().map(|(k, v)| (k.clone(), parsed(v)));
                let mut r = Self::default();
                r.walk(&Value::Object(message.collect()), "", false);
                self.found.append(&mut r.calls);
                self.unreadable = self.unreadable.take().or(r.unreadable);
            }
            if is_history_event(&e.name) {
                continue;
            }
            if e.name == "gen_ai.choice" {
                let choice = e.attrs.iter().filter(|(k, _)| !is_given_key(k));
                let choice = choice.map(|(k, v)| (k.clone(), parsed(v))).collect();
                self.source(&Value::Object(choice), true);
                continue;
            }
            self.attributes(&e.attrs, model, lookup);
        }
    }

    /// Reads what LiteLLM keeps of a request, answer and all.
    fn raw_request(&mut self, a: &Map<String, Value>) {
        for (k, v) in a {
            match raw_field(k) {
                "choices" | "candidates" | "content" | "message" | "output" => {
                    self.value(k, v, true);
                }
                "stop_reason" => self.stopped |= stops_for_tool(v),
                // A call in here was made before, by a request that has a
                // span of its own; without one, nothing says so.
                field if RAW_HISTORY.contains(&field) => {
                    let mut r = Self {
                        given: true,
                        model: true,
                        ..Self::default()
                    };
                    r.walk(&decoded(v), "", false);
                    self.found.extend(r.calls);
                }
                "tools" | "functions" | "system" | "system_instruction" | "instructions"
                | "usage" | "model" | "id" | "object" | "created" | "extra_body" => {}
                _ => self.other(k, v),
            }
        }
    }

    /// The tool calls in what `sp` was given: made before it.
    pub(super) fn history(sp: &Span) -> Vec<Call> {
        let mut out = Self {
            given: true,
            model: is_model(sp),
            ..Default::default()
        };
        for (k, v) in &sp.attrs {
            let v = parsed(v);
            if k == "events" {
                let before = v.as_array().into_iter().flatten();
                for e in before.filter(|e| !is_choice(e)) {
                    out.walk(e, "", false);
                }
            } else if is_given_key(k) && is_container(&v) {
                out.walk(&v, "", false);
            } else if is_raw_request(sp) && RAW_HISTORY.contains(&raw_field(k)) {
                out.walk(&decoded(&v), "", false);
            }
        }
        for prefix in ["llm.input_messages.", "gen_ai.prompt."] {
            if let Some(v) = nested(&sp.attrs, prefix) {
                out.walk(&v, "", false);
            }
        }
        for e in &sp.events {
            let assistant = e.name == "gen_ai.assistant.message" && is_model(sp);
            for (k, v) in &e.attrs {
                let v = parsed(v);
                if (assistant || is_given_key(k)) && is_container(&v) {
                    out.walk(&v, "", false);
                }
            }
        }
        out.calls
    }

    fn attributes(&mut self, a: &Map<String, Value>, model: bool, lookup: bool) {
        let mut flat: Vec<&str> = Vec::new();
        for (k, v) in a {
            if k.ends_with("finish_reasons")
                || k.ends_with("finish_reason")
                || k == "ai.response.finishReason"
            {
                self.stopped |= stops_for_tool(v);
                continue;
            }
            if k == "message" && !is_container(&parsed(v)) {
                self.other(k, v);
                continue;
            }
            if let Some(s) = source(k, SAID_KEYS) {
                if s != k {
                    // One attribute of many for the same messages.
                    if !flat.contains(&s) {
                        flat.push(s);
                        if let Some(v) = nested(a, &format!("{s}.")) {
                            self.source(&v, true);
                        }
                    }
                } else {
                    self.value(k, v, true);
                }
                continue;
            }
            if ANSWER_KEYS.contains(&k.as_str()) {
                self.texts.push(text_of(v));
                continue;
            }
            match k.as_str() {
                // Pydantic AI: the first versions keep one list of events.
                "events" => match parsed(v) {
                    Value::Array(mut all) => {
                        all.retain(is_choice);
                        self.source(&Value::Array(all), true);
                    }
                    other => self.value(k, &other, true),
                },
                "all_messages_events" | "pydantic_ai.all_messages" => {
                    let new = a
                        .get("pydantic_ai.new_message_index")
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                        .unwrap_or(0);
                    match parsed(v) {
                        Value::Array(mut all) => {
                            all.drain(..new.min(all.len()));
                            self.source(&Value::Array(all), true);
                        }
                        other => self.value(k, &other, true),
                    }
                }
                _ if RETURNED_KEYS.contains(&k.as_str()) => {
                    if !lookup {
                        self.value(k, v, model);
                    }
                }
                "gen_ai.agent.action.tool" => {
                    let (args, unread) = match a.get("gen_ai.agent.action.tool_input") {
                        Some(v) => unwrap(v, "", false),
                        None => (Value::Null, Some("they are not recorded".into())),
                    };
                    let name = text_of(v);
                    self.merge(vec![Call {
                        name,
                        args,
                        unread,
                        ..Default::default()
                    }]);
                }
                "gen_ai.agent.action.tool_input" => {}
                "gen_ai.tool.name" if model => self.listed(a),
                "gen_ai.tool.args" | "gen_ai.tool.call.id" if model => {}
                _ if is_given_key(k) || is_label_key(k) => {}
                _ => self.other(k, v),
            }
        }
    }

    /// OpenLIT: the names of the tools a model asked for, in one attribute.
    fn listed(&mut self, a: &Map<String, Value>) {
        let of = |k: &str| a.get(k).map(text_of).unwrap_or_default();
        let (names, ids) = (of("gen_ai.tool.name"), of("gen_ai.tool.call.id"));
        let names: Vec<&str> = names.split(", ").filter(|n| !n.is_empty()).collect();
        let ids: Vec<&str> = ids.split(", ").collect();
        let calls = names.iter().enumerate().map(|(i, name)| {
            let (args, unread) = match (names.len(), a.get("gen_ai.tool.args")) {
                (1, Some(v)) => unwrap(v, name, false),
                // Joined with commas, as they contain them.
                _ => (
                    Value::Null,
                    Some("those of several calls are recorded as one text".to_string()),
                ),
            };
            Call {
                id: if ids.len() == names.len() {
                    ids[i].to_string()
                } else {
                    String::new()
                },
                name: name.to_string(),
                args,
                unread,
                ..Call::default()
            }
        });
        self.merge(calls.collect());
        if names.len() > 1
            && let Some(v) = a.get("gen_ai.tool.args")
        {
            self.unread.insert("gen_ai.tool.args".into(), v.clone());
        }
    }

    /// Reads one attribute: `said` if the model wrote all of it.
    fn value(&mut self, k: &str, v: &Value, said: bool) {
        let written = parsed(v);
        let literal = written.as_str().and_then(literal::parse);
        // The answer as the model wrote it, not as JSON would.
        let answer = literal.as_ref().map(|_| text_of(&written));
        match literal.unwrap_or(written) {
            Value::String(s) if s.trim().is_empty() => {}
            Value::String(s) => {
                let calls = s.contains("tool") || s.contains("function");
                // A model may write about calls.
                let own =
                    (starts_as_json(&s) && calls) || (starts_as_object(&s) && holds_calls(&s));
                if MESSAGE_KEYS.contains(&k) || (said && own) {
                    self.unreadable = Some(format!("`{k}` is not JSON, cut off perhaps"));
                } else if !said && holds_calls(&s) {
                    self.handed_on = Some(k.to_string());
                }
                if said {
                    self.texts.push(s);
                } else {
                    self.returned.insert(k.to_string(), Value::String(s));
                }
            }
            v if is_container(&v) => {
                let had = (self.texts.len(), self.calls.len());
                self.source(&v, said);
                if !said {
                    self.returned.insert(k.to_string(), v);
                } else if had == (self.texts.len(), self.calls.len()) && !MESSAGE_KEYS.contains(&k)
                {
                    // An answer in JSON rather than a message around one.
                    self.texts.push(answer.unwrap_or_else(|| text_of(&v)));
                }
            }
            Value::Null => {}
            v if said => self.texts.push(text_of(&v)),
            _ => {}
        }
    }

    /// An attribute this importer has no name for.
    fn other(&mut self, k: &str, v: &Value) {
        let v = decoded(v);
        match &v {
            Value::Null | Value::Bool(_) | Value::Number(_) => return,
            v if is_container(v) => {
                let mut r = Self {
                    model: self.model,
                    ..Self::default()
                };
                r.walk(v, "", false);
                self.found.extend(r.calls);
            }
            Value::String(s) if holds_calls(s) => {
                self.unreadable = Some(format!(
                    "`{k}`, which this importer does not know, holds tool calls as text"
                ));
            }
            _ => {}
        }
        self.unread.insert(k.to_string(), v);
    }

    /// Reads one source of what a span holds and adds what the sources
    /// before it did not have.
    fn source(&mut self, v: &Value, said: bool) {
        let mut r = Self {
            model: self.model,
            ..Self::default()
        };
        r.walk(v, "", false);
        self.stopped |= r.stopped;
        if said {
            self.unreadable = self.unreadable.take().or(r.unreadable);
            self.texts.append(&mut r.texts);
            if !r.rest.is_empty() {
                let rest = r.rest.into_iter().map(Value::String).collect::<Vec<_>>();
                match self.unread.get_mut("message") {
                    Some(Value::Array(all)) => all.extend(rest),
                    _ => {
                        self.unread.insert("message".into(), Value::Array(rest));
                    }
                }
            }
        }
        self.merge(r.calls);
    }

    /// Adds the calls of one source. The same call in two attributes of a
    /// span is one call; two alike in one list are two.
    fn merge(&mut self, calls: Vec<Call>) {
        let had = self.calls.len();
        let mut taken = vec![false; had];
        for c in calls {
            let same = (0..had).find(|&i| {
                let d = &self.calls[i];
                let ids = c.id.is_empty() || d.id.is_empty() || c.shares_id(d);
                !taken[i] && ids && c.may_be(d)
            });
            match same {
                Some(i) => {
                    taken[i] = true;
                    self.calls[i].complete(c);
                }
                None => self.calls.push(c),
            }
        }
    }

    /// Reads messages, in whichever layout. `key` is what `v` was found
    /// under, `asked` whether that says that `v` is a tool call.
    fn walk(&mut self, v: &Value, key: &str, asked: bool) {
        let m = match v {
            Value::Array(a) => return a.iter().for_each(|x| self.walk(x, key, asked)),
            Value::String(s) if s.is_empty() => return,
            Value::String(_) if asked => {
                self.unreadable = Some(format!("`{key}` holds text in place of calls"));
                return;
            }
            Value::String(s) => {
                const TEXT: &[&str] = &[
                    "",
                    "content",
                    "text",
                    "message",
                    "parts",
                    "output",
                    "outputs",
                    "value",
                    "response",
                    "refusal",
                    "output_text",
                ];
                const LABELS: &[&str] = &["id", "object", "role", "type", "model", "index"];
                if TEXT.contains(&key) {
                    self.texts.push(s.clone());
                } else if !LABELS.contains(&key) {
                    self.rest.push(s.clone());
                }
                return;
            }
            Value::Object(m) => m,
            _ => return,
        };
        let by = author(m);
        if by == Author::Other && !self.others {
            return;
        }
        let kind = m.get("type").and_then(Value::as_str).unwrap_or_default();
        // What a tool returned, or an answer of that name.
        let result = ["result", "response", "output"]
            .iter()
            .any(|w| kind.ends_with(w))
            && !(named_by_kind(m, kind).is_some() && m.contains_key("input"));
        if result
            && (["tool", "function", "call", "execution"]
                .iter()
                .any(|w| kind.contains(w))
                || ["tool_use_id", "tool_call_id", "call_id", "toolCallId"]
                    .iter()
                    .any(|k| m.contains_key(*k)))
        {
            return;
        }
        // ReAct, whose answer has the form of a call.
        if self.plain
            && let (Some(Value::String(name)), Some(args)) =
                (m.get("action"), m.get("action_input"))
        {
            let ends = ["final answer", "finish"];
            if !ends.contains(&name.to_lowercase().as_str()) {
                self.calls
                    .push(made(String::new(), name.clone(), Some(args)));
            }
            return;
        }
        if !result && let Some(call) = call_in(m, kind, key, asked, self.model, self.plain) {
            match call {
                Ok(c) => self.calls.push(c),
                Err(why) => self.unreadable = Some(why),
            }
            return;
        }
        let from = self.calls.len();
        // LangChain repeats a call in pieces.
        let whole = m
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        for (k, v) in m {
            if self.plain && is_asked_key(k) {
                continue;
            }
            match k.as_str() {
                "finish_reason" | "stop_reason" | "finishReason" | "stopReason" => {
                    self.stopped |= stops_for_tool(v);
                }
                "tool_call_chunks" if whole => {}
                // OpenInference: the kind of the `tool_call` beside it.
                "message_content"
                    if m.contains_key("tool_call")
                        && v.as_object()
                            .is_some_and(|o| o.len() == 1 && o.contains_key("type")) => {}
                // A response repeats what it was asked, and the tools it was
                // offered; and a tool's answer is not the model's.
                "tools"
                | "functions"
                | "tool_choice"
                | "toolChoice"
                | "tool_definitions"
                | "usage"
                | "functionResponse"
                | "function_response"
                | "toolResult"
                | "tool_result"
                | "codeExecutionResult"
                | "code_execution_result" => {}
                "input" | "inputs" | "instructions" | "prompt" | "prompts" if !self.given => {}
                "functionCall" | "function_call" | "toolUse" | "toolCall" | "tool_call"
                | "tool_use" => match v {
                    // The first OpenAI format, null when unused.
                    Value::Null => {}
                    Value::Object(_) => self.walk(v, k, true),
                    _ => self.unreadable = Some(format!("a `{k}` that is no object")),
                },
                "tool_calls" | "toolCalls" | "tool_uses" | "toolUses" | "invalid_tool_calls"
                | "toolInvocations" => self.walk(&parsed(v), k, true),
                // Only the names of what was called.
                "calls" | "tools_called" | "called_tools" | "tools_used" | "used_tools"
                    if self.plain
                        && v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) =>
                {
                    let named = |n: &String| {
                        n.starts_with(|c: char| c.is_alphabetic() || c == '_')
                            && !n.contains(char::is_whitespace)
                    };
                    let names = v.as_array().into_iter().flatten().map(text_of);
                    let names = names.filter(named);
                    let calls = names.map(|n| made(String::new(), n, None));
                    self.calls.extend(calls);
                }
                // A message as JSON text. A model may write about calls, and
                // what a tool returned is not read.
                _ if self.plain && by == Author::Unsaid && v.is_string() => {
                    let of_call = IDS.iter().any(|k| *k != "id" && m.contains_key(*k));
                    let returned = |w: &String| {
                        w == "observation"
                            || w == "result"
                            || (of_call && (w == "output" || w == "content"))
                    };
                    let inner = Some(decoded(v)).filter(is_container);
                    match inner.filter(|_| !words(k).iter().any(returned)) {
                        Some(inner) => self.walk(&inner, k, false),
                        None => self.walk(v, k, false),
                    }
                }
                _ => self.walk(v, k, false),
            }
        }
        // One message may hold a call in more than one form. Lists of
        // messages have no author.
        if by != Author::Unsaid {
            let own = self.calls.split_off(from);
            self.calls.extend(once(own));
        }
    }
}

/// `calls` with the records of one call made one. Those of one call have the
/// same arguments, or some are unread: only within these is each compared
/// with each.
fn once(calls: Vec<Call>) -> Vec<Call> {
    let unread = calls.iter().filter(|c| c.unread.is_some());
    let unread: HashSet<String> = unread.map(|c| c.name.clone()).collect();
    let mut alike: HashMap<String, Vec<(usize, Call)>> = HashMap::new();
    for (at, c) in calls.into_iter().enumerate() {
        let key = c.key().filter(|_| !unread.contains(&c.name));
        let key = key.unwrap_or_else(|| c.name.clone());
        alike.entry(key).or_default().push((at, c));
    }
    let mut out = Vec::new();
    for mut own in alike.into_values() {
        while !own.is_empty() {
            let (at, mut c) = own.remove(0);
            own.retain(|(_, d)| {
                let ids = if c.id.is_empty() || d.id.is_empty() {
                    c.id != d.id
                } else {
                    c.shares_id(d)
                };
                let same = ids && c.may_be(d);
                if same {
                    c.complete(d.clone());
                }
                !same
            });
            out.push((at, c));
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, c)| c).collect()
}

impl Call {
    /// Whether two records with an id each name the same call by it.
    fn shares_id(&self, other: &Call) -> bool {
        self.id == other.id || self.id == other.item || self.item == other.id
    }

    /// Takes over what `other`, another record of the same call, knows.
    pub(super) fn complete(&mut self, other: Call) {
        if self.unread.is_some() && other.unread.is_none() {
            self.args = other.args;
            self.unread = None;
        }
        // The `call_id` is the one that the tool's own span has.
        if self.id.is_empty() || self.id == other.item {
            self.id = other.id;
            self.id_of = other.id_of;
            self.item = other.item;
        }
    }
}

fn is_choice(e: &Value) -> bool {
    e.get("event.name").and_then(Value::as_str) == Some("gen_ai.choice")
}

/// The tools a provider runs, as the items of its answers name them.
const PROVIDER_TOOLS: &[&str] = &[
    "web_search",
    "file_search",
    "computer",
    "code_interpreter",
    "image_generation",
    "local_shell",
    "shell",
    "apply_patch",
    "custom_tool",
    "tool_search",
    "mcp",
];

/// Whether a text is what Python prints for an object: `Message(id='x', …`.
fn starts_as_object(s: &str) -> bool {
    let s = s.trim_start();
    let name = s.trim_start_matches(|c: char| c.is_alphanumeric() || "_.".contains(c));
    name.len() < s.len() && name.starts_with('(')
}

/// Whether a text that is not read holds the tool calls of a message:
/// `'tool_calls': [{…` or `tool_calls=[…`, but not `'tool_calls': None`.
fn holds_calls(s: &str) -> bool {
    const EMPTY: &[&str] = &["None", "null", "[]", "{}", "()", "''", "\"\""];
    let set = |at: usize, key: &str| {
        let rest = &s[at + key.len()..];
        let value = match s[..at].chars().next_back() {
            Some(q @ ('\'' | '"')) => rest
                .trim_start_matches('\\')
                .strip_prefix(q)
                .and_then(|r| r.trim_start().strip_prefix(':')),
            Some(c) if c.is_alphanumeric() || c == '_' => None,
            _ => rest.strip_prefix('='),
        };
        value.is_some_and(|v| {
            let v: String = v.chars().filter(|c| !c.is_whitespace()).take(4).collect();
            !v.is_empty() && !EMPTY.iter().any(|e| v.starts_with(e))
        })
    };
    ["tool_calls", "function_call"]
        .iter()
        .any(|key| s.match_indices(key).any(|(at, _)| set(at, key)))
}

/// Where a call, or its result, has the id of the call.
const IDS: &[&str] = &[
    "call_id",
    "toolCallId",
    "toolUseId",
    "tool_call_id",
    "tool_use_id",
    "id",
];

/// The tool that Vercel's AI SDK names in the type of a part: `tool-Read`.
fn named_by_kind<'a>(m: &Map<String, Value>, kind: &'a str) -> Option<&'a str> {
    let named = m.contains_key("toolCallId") && !m.contains_key("toolName");
    kind.strip_prefix("tool-").filter(|_| named)
}

/// The tool call an object of a message is, if it is one, or why it cannot
/// be read.
fn call_in(
    m: &Map<String, Value>,
    kind: &str,
    key: &str,
    asked: bool,
    model: bool,
    plain: bool,
) -> Option<Result<Call, String>> {
    let text = |m: &Map<String, Value>, keys: &[&str]| {
        keys.iter()
            .find_map(|k| m.get(*k).and_then(Value::as_str))
            .unwrap_or_default()
            .to_string()
    };
    // OpenInference's flattened form of the first OpenAI format.
    let legacy = text(m, &["function_call_name"]);
    if !legacy.is_empty() {
        let args = m.get("function_call_arguments_json");
        return Some(Ok(made(String::new(), legacy, args)));
    }
    let function = m.get("function").and_then(Value::as_object);
    if asked && function.is_none() {
        // `{"tool_call": {…}}` in a list of tool calls.
        if let Some(inner) = ["tool_call", "toolCall", "tool_use", "toolUse"]
            .iter()
            .find_map(|k| m.get(*k)?.as_object())
        {
            return call_in(inner, "", key, true, model, plain);
        }
    }
    // MCP, which leaves the arguments out of a call without any.
    if m.get("method").and_then(Value::as_str) == Some("tools/call")
        && let Some(params) = m.get("params").and_then(Value::as_object)
    {
        return call_in(params, "", "tools/call", true, model, plain);
    }
    let f = function.unwrap_or(m);
    // LangChain's `AgentAction`, the hooks of Claude Code, CrewAI.
    let action = ["tool_input", "tool_args", "args"];
    let action = action.iter().any(|k| m.contains_key(*k))
        && ["tool", "tool_name"]
            .iter()
            .any(|k| m.get(*k).is_some_and(Value::is_string));
    // The steps of a trace that somebody wrote by hand: `{"tool", "input"}`,
    // `{"function", "arguments"}`, and `{"name", "input"}` if nothing says
    // that it is something else.
    let given = ["input", "arguments", "parameters", "params"];
    let given = plain && given.iter().any(|k| m.contains_key(*k));
    let is_text = |k: &str| m.get(k).is_some_and(Value::is_string);
    let unlike = ["type", "kind", "run_type"]
        .iter()
        .any(|k| m.contains_key(*k));
    let step = given
        && (["tool", "tool_name", "function"].iter().any(|k| is_text(k))
            || (is_text("name")
                && m.get("input").is_some_and(Value::is_object)
                && (!unlike || kind.eq_ignore_ascii_case("tool"))));
    let names = match (step, action) {
        (true, _) => &["toolName", "tool_name", "tool", "function", "name"][..],
        (_, true) => &["name", "toolName", "tool_name", "tool"],
        _ => &["name", "toolName", "tool_name"],
    };
    let mut name = text(f, names);
    if name.is_empty() {
        name = named_by_kind(m, kind).unwrap_or_default().to_string();
    }
    let is_call_kind = ["tool_call", "tool-call", "tool_use", "function_call"]
        .iter()
        .any(|w| kind.contains(w));
    const ARGUMENTS: &[&str] = &[
        "arguments",
        "args",
        "input",
        "tool_input",
        "tool_args",
        "parameters",
        "params",
    ];
    let has = |m: &Map<String, Value>, keys: &[&str]| keys.iter().any(|k| m.contains_key(*k));
    // `web_search_call`, `computer_call`: the tools a provider runs. What a
    // step of the program returns may be a `phone_call`.
    let provider = kind
        .strip_suffix("_call")
        .or_else(|| kind.strip_suffix("-call"))
        .filter(|tool| {
            model
                || PROVIDER_TOOLS.contains(tool)
                || has(m, &["call_id"])
                || (has(m, &["id"]) && has(m, &["status"]))
        });
    let bare = !name.is_empty()
        && (["arguments", "args"].iter().filter_map(|k| f.get(*k))).any(|v| {
            model
                || has(m, &["id", "call_id"])
                || v.is_object()
                || v.as_str().is_some_and(starts_as_json)
        });
    let asks = asked
        || function.is_some_and(|f| f.contains_key("name"))
        || m.contains_key("toolName")
        || m.contains_key("toolCallId")
        || is_call_kind
        || provider.is_some()
        || kind == "mcp_approval_request"
        || action
        || step
        || bare;
    if !asks {
        return None;
    }
    // The definition of a tool, not a call of it.
    let described = f.contains_key("description") && f.get("args").is_some_and(is_definition);
    if described && !asked && !is_call_kind {
        return None;
    }
    let schema = f.get("parameters").map(parsed);
    if !has(f, &ARGUMENTS[..5])
        && !asked
        && !is_call_kind
        && (schema.as_ref().is_some_and(is_definition) || f.contains_key("description"))
    {
        return None;
    }
    // OpenAI's Responses API has an `id` for the item, too, which only that
    // form of the call carries.
    let id = text(m, IDS);
    let from = IDS
        .iter()
        .find(|k| m.get(**k).is_some_and(Value::is_string));
    let sure = |k: &&&str| **k != "id" || asked || function.is_some() || kind == "tool_use";
    let id_of = from.filter(sure).copied().unwrap_or_default();
    let item = text(m, &["id"]);
    if name.is_empty() {
        let known = provider.filter(|_| !is_call_kind);
        return Some(match known {
            Some(tool) => {
                let own = ["id", "call_id", "type", "status"];
                let args = m.iter().filter(|(k, _)| !own.contains(&k.as_str()));
                let args = args.map(|(k, v)| (k.clone(), v.clone())).collect();
                Ok(Call {
                    id,
                    item,
                    id_of,
                    name: tool.to_string(),
                    args: Value::Object(args),
                    unread: None,
                })
            }
            None => Err("a message asks for a tool without naming it".into()),
        });
    }
    // OpenTelemetry's part for a tool that the provider runs.
    let server = m.get("server_tool_call");
    let args = ARGUMENTS.iter().find_map(|k| f.get(*k)).or(server);
    // Gemini leaves them out for a call without any.
    let none = Value::Object(Map::new());
    let may_lack = matches!(key, "functionCall" | "function_call" | "tools/call");
    let args = args.or_else(|| may_lack.then_some(&none));
    let mut call = made(id, name, args);
    call.item = item;
    call.id_of = id_of;
    Some(Ok(call))
}

fn made(id: String, name: String, args: Option<&Value>) -> Call {
    let (args, unread) = match args {
        Some(v) => unwrap(v, &name, false),
        None => (
            Value::Null,
            Some("the message that asks for the tool has none".into()),
        ),
    };
    Call {
        id,
        name,
        args,
        unread,
        ..Call::default()
    }
}

/// What a tool span holds beside its call and what the tool returned.
pub(super) fn beside_call(sp: &Span, call: &Call) -> Map<String, Value> {
    let mut out = Map::new();
    let same = |k: &str| {
        let is_args = ARGUMENT_KEYS.iter().any(|(a, _)| *a == k) || k == "tool.parameters";
        is_args
            && sp.attrs.get(k).is_some_and(|v| {
                let (args, _) = unwrap(v, &call.name, true);
                alike(&args, &call.args) || (k == "tool.parameters" && is_definition(&args))
            })
    };
    for (k, v) in &sp.attrs {
        let text = matches!(v, Value::String(_) | Value::Array(_) | Value::Object(_));
        let known = is_result_key(k) || is_label_key(k) || k.ends_with("description");
        if text && !known && !same(k) {
            out.insert(k.clone(), parsed(v));
        }
    }
    out
}

/// The events of a span that hold text no other field has.
pub(super) fn event_texts(sp: &Span) -> Vec<Value> {
    sp.events
        .iter()
        .filter(|e| !is_history_event(&e.name) && !e.name.starts_with("gen_ai."))
        .filter(|e| !e.attrs.is_empty())
        .map(|e| serde_json::json!({"name": e.name, "attributes": e.attrs}))
        .collect()
}

/// The names of tools in attributes of a span that is no tool span, each
/// with its key. What is read as calls of a model or an agent is left out.
pub(super) fn unknown_tools(sp: &Span) -> Vec<(String, String)> {
    let mut all = named(&sp.attrs, NAMES_TOOL, true);
    all.retain(|(k, _)| {
        k != "gen_ai.agent.action.tool" && !(k == "gen_ai.tool.name" && is_model(sp))
    });
    all
}

/// Whether a span says what kind it is.
pub(super) fn has_kind(sp: &Span) -> bool {
    sp.attrs.keys().any(|k| is_kind_key(k))
}
