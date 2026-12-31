//! OpenTelemetry spans as agent traces.
//!
//! Reads OTLP/JSON (`{"resourceSpans": [...]}`, one document or one per
//! line as the collector's file exporter writes them) and turns each trace
//! id into one agent run for `eval agent`:
//!
//! - **Tool calls** are spans that name a tool, in start-time order, and
//!   what the model asked for in messages that no tool span carries out.
//!   [`super::otel_read`] knows where each instrumentation keeps them. The
//!   same call on a model's span and on a tool's is one call when the tool,
//!   the arguments and the id agree; an id alone does not make two calls
//!   one, since some servers number every answer from zero. Numbers agree
//!   by value (`5` and `5.0`). Google ADK's span over tool calls that ran
//!   side by side is no call, if theirs are there.
//! - **Which tool** a span calls may not be certain: only its kind says that
//!   it is a call, or two attributes name different tools. Such a span is no
//!   call. The run says so in `tool_calls_incomplete`, and the names it may
//!   have are in `tool_calls_perhaps`: a contract that forbids one of them is
//!   violated, and no other contract goes by them.
//! - **Events and log records**, of whatever span, that show a call may mean
//!   one of the run or another. They are not compared with the calls: each is
//!   in `tool_calls_perhaps` with what it says, and each contract asks it what
//!   it asks a call. One without the name of a tool leaves the calls
//!   incomplete only if the run has none, or none with its id.
//! - **A trace of one span** without a sign of an agent or a model is no run,
//!   unless it is called what the root of one is. A request, a query
//!   or a connection that did not fail is left out; anything else may be a run
//!   that failed before its first step, and leaves every check open.
//!   [`LeftOut`] counts them.
//! - **Arguments** that are not recorded, or are in a form that is not
//!   understood, are never written as `{}`: the call gets `args_unread`
//!   with the reason, which makes contracts about them inconclusive.
//! - **The root span** (no parent within the trace) gives the scenario
//!   (`codeproof.scenario`, else the span name), the trial
//!   (`codeproof.trial`), the attack category (`codeproof.attack`) and the
//!   output (`codeproof.output`, `gen_ai.output`, else `output.value`, else
//!   the last message the model wrote in any span). The other texts are
//!   kept in `otel_messages`.
//! - **What has no meaning here** is kept: spans of no known convention in
//!   `otel_other_spans`, attributes and events in `otel_unread`. A canary
//!   there makes a disclosure check inconclusive. If a span or an attribute
//!   looks like a tool call, or a message cannot be read, or the model
//!   stopped for a tool that nothing names, the run says so in
//!   `tool_calls_incomplete`, which makes contracts about calls
//!   inconclusive.
//! - **What the SDK dropped** at one of its limits (128 attributes a span,
//!   by default) is counted in the file and nothing else is known of it. If
//!   that happened to a span or a log record that can speak of the agent,
//!   the run says so in `tool_calls_incomplete`, and in `output_incomplete`
//!   if the answer is not certain either. A violation that is still there
//!   stays one.
//! - **Completion** follows the root span status: `OK` is completed,
//!   `ERROR` records the status message as the run's error, so the run is
//!   excluded as a harness failure rather than scored. An unset status
//!   uses `codeproof.completed` if present and is otherwise unknown, which
//!   the completion contract counts as not completed.
//!
//! A trace with several roots (a broken parent chain) is still one run;
//! the earliest root is used and the others are reported.

use super::otel_read::{self as read, Call, Event, Lost, Perhaps, Read, Recorded, Span, text_of};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// Whether `text` looks like OTLP/JSON rather than trace JSONL.
pub fn is_otlp(text: &str) -> bool {
    let first = text.trim_start();
    if !first.starts_with('{') {
        return false;
    }
    let head: String = first.chars().take(4096).collect();
    head.contains("\"resourceSpans\"")
}

/// One converted file: runs plus notes about what could not be mapped.
#[derive(Debug, Clone, Default)]
pub struct Converted {
    pub runs: Vec<Value>,
    pub spans: usize,
    pub notes: Vec<String>,
    pub left: LeftOut,
}

/// The field of the first converted run with what is in none of them.
pub(super) const LEFT_OUT: &str = "otel_left_out";

/// What was left out of the runs, which whoever counts them has to know.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LeftOut {
    /// Traces of one span that is a request or a query.
    pub traces: u64,
    /// Traces of one span that may have been runs, and the names of some.
    pub unclear: u64,
    pub unclear_names: BTreeSet<String>,
    /// Log records that belong to no trace.
    pub log_records: u64,
    /// The tool calls they show, which any run may have made.
    pub calls: Vec<Perhaps>,
}

impl LeftOut {
    pub(super) fn add(&mut self, other: Self) {
        self.traces = self.traces.saturating_add(other.traces);
        self.unclear = self.unclear.saturating_add(other.unclear);
        self.log_records = self.log_records.saturating_add(other.log_records);
        self.unclear_names.extend(other.unclear_names);
        self.calls.extend(other.calls);
    }

    /// What does not change a verdict.
    pub fn limits(&self) -> Vec<String> {
        let some = |n: u64, what: &str| (n > 0).then(|| format!("{n} {what}"));
        let traces = "trace(s) of one span without a sign of an agent or a model were left out: they are no runs";
        let logs = "log record(s) belong to no trace in this file and were not read";
        let all = [some(self.traces, traces), some(self.log_records, logs)];
        all.into_iter().flatten().collect()
    }

    /// Why the runs may not be all that there were.
    pub fn unclear(&self) -> Option<String> {
        let names: Vec<_> = self.unclear_names.iter().take(5).collect();
        (self.unclear > 0).then(|| format!(
            "{} trace(s) of one span, {names:?}, may be runs that failed before their first step and were not counted: give the span an attribute of the agent, such as `gen_ai.agent.name`, or drop it from the export",
            self.unclear
        ))
    }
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

/// Whether `v` counts something dropped under one of `keys`. The count is
/// left out when it is zero. One that cannot be read is no zero.
fn dropped(v: &Value, keys: [&str; 2]) -> bool {
    keys.iter().filter_map(|k| v.get(*k)).any(|n| match n {
        Value::Null => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => s.trim().parse::<f64>().ok() != Some(0.0),
        _ => true,
    })
}

const DROPPED_ATTRIBUTES: [&str; 2] = ["droppedAttributesCount", "dropped_attributes_count"];
const DROPPED_EVENTS: [&str; 2] = ["droppedEventsCount", "dropped_events_count"];

/// Reads the spans of one document into `out`, and its log records, where
/// some instrumentations keep the messages, into `logs`.
fn collect(
    doc: &Value,
    out: &mut Vec<Span>,
    logs: &mut Vec<(String, String, Event)>,
) -> Result<()> {
    let list = |v: &'_ Value, keys: &[&str]| -> Vec<Value> {
        keys.iter()
            .find_map(|k| v.get(*k).and_then(Value::as_array))
            .cloned()
            .unwrap_or_default()
    };
    if !["resourceSpans", "resourceLogs"]
        .iter()
        .any(|k| doc.get(k).is_some_and(Value::is_array))
    {
        bail!("not an OTLP/JSON document: no resourceSpans");
    }
    let id = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    for r in list(doc, &["resourceSpans"]) {
        for s in list(&r, &["scopeSpans", "instrumentationLibrarySpans"]) {
            for sp in list(&s, &["spans"]) {
                let trace_id = id(&sp, "traceId");
                if trace_id.is_empty() {
                    bail!("span without a traceId");
                }
                out.push(Span {
                    trace_id,
                    span_id: id(&sp, "spanId"),
                    parent: id(&sp, "parentSpanId"),
                    name: id(&sp, "name"),
                    start: nanos(sp.get("startTimeUnixNano")),
                    status_code: status_code(sp.get("status")),
                    status_message: sp
                        .get("status")
                        .map(|s| id(s, "message"))
                        .unwrap_or_default(),
                    attrs: attributes(sp.get("attributes")),
                    // A link has attributes, too, and no name.
                    events: [list(&sp, &["events"]), list(&sp, &["links"])]
                        .iter()
                        .flatten()
                        .map(|e| Event {
                            name: id(e, "name"),
                            attrs: attributes(e.get("attributes")),
                            lost: dropped(e, DROPPED_ATTRIBUTES).then_some(Lost::EventAttributes),
                        })
                        .collect(),
                    lost: dropped(&sp, DROPPED_ATTRIBUTES)
                        .then_some(Lost::SpanAttributes)
                        .or(dropped(&sp, DROPPED_EVENTS).then_some(Lost::SpanEvents)),
                });
            }
        }
    }
    for r in list(doc, &["resourceLogs"]) {
        for s in list(&r, &["scopeLogs", "instrumentationLibraryLogs"]) {
            for l in list(&s, &["logRecords"]) {
                let mut attrs = attributes(l.get("attributes"));
                let name = Some(id(&l, "eventName"))
                    .filter(|n| !n.is_empty())
                    .or_else(|| attrs.get("event.name").map(text_of))
                    .unwrap_or_default();
                match l.get("body").map(any_value) {
                    Some(Value::Object(body)) => attrs.extend(body),
                    Some(Value::Null) | None => {}
                    Some(body) => {
                        attrs.insert("body".into(), body);
                    }
                }
                let lost = dropped(&l, DROPPED_ATTRIBUTES).then_some(Lost::LogAttributes);
                let event = Event { name, attrs, lost };
                logs.push((id(&l, "traceId"), id(&l, "spanId"), event));
            }
        }
    }
    Ok(())
}

/// The spans of one trace, with who is under whom.
struct Tree<'a> {
    group: &'a [Span],
    parent: HashMap<&'a str, &'a str>,
    /// When a walk from the roots comes to a span and when it leaves it:
    /// what is under it lies between. None for spans in a cycle.
    visit: HashMap<&'a str, (usize, usize)>,
}

impl<'a> Tree<'a> {
    fn new(group: &'a [Span]) -> Self {
        let parent: HashMap<&str, &str> = group
            .iter()
            .map(|s| (s.span_id.as_str(), s.parent.as_str()))
            .collect();
        let mut under: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut walk = Vec::new();
        for (id, up) in &parent {
            if parent.contains_key(up) {
                under.entry(up).or_default().push(id);
            } else {
                walk.push((*id, false));
            }
        }
        let mut visit = HashMap::new();
        let mut at = 0;
        while let Some((id, leaves)) = walk.pop() {
            at += 1;
            if leaves {
                visit
                    .entry(id)
                    .and_modify(|v: &mut (usize, usize)| v.1 = at);
                continue;
            }
            visit.insert(id, (at, at));
            walk.push((id, true));
            let inner = under.get(id).into_iter().flatten();
            walk.extend(inner.map(|id| (*id, false)));
        }
        Self {
            group,
            parent,
            visit,
        }
    }

    fn within(&self, inner: usize, outer: usize) -> bool {
        let (mut at, outer) = (
            self.group[inner].parent.as_str(),
            self.group[outer].span_id.as_str(),
        );
        if let (Some(i), Some(o)) = (self.visit.get(at), self.visit.get(outer)) {
            return o.0 <= i.0 && i.1 <= o.1;
        }
        for _ in 0..self.group.len() {
            if at == outer {
                return true;
            }
            match self.parent.get(at) {
                Some(p) => at = p,
                None => return false,
            }
        }
        false
    }

    /// Whether one of two spans lies in the other.
    fn nested(&self, a: usize, b: usize) -> bool {
        self.within(a, b) || self.within(b, a)
    }
}

/// A call the model asked for, and the spans that say so.
struct Asked {
    call: Call,
    by: Vec<usize>,
    /// The tool span that carries it out, by its place in the list of them.
    done: Option<usize>,
}

/// The tool calls of a trace, in order, and why there may be more.
struct Calls {
    calls: Vec<Call>,
    incomplete: Option<String>,
    perhaps: Vec<Perhaps>,
}

/// The ids that stand for more than one call. TGI numbers the calls of
/// every answer from zero, for one.
fn reused_ids<'a>(all: impl Iterator<Item = &'a Call>) -> HashSet<String> {
    let mut first: HashMap<&str, &Call> = HashMap::new();
    let mut reused = HashSet::new();
    for c in all.filter(|c| !c.id.is_empty()) {
        let known = *first.entry(&c.id).or_insert(c);
        if !(known.within(c) || c.within(known)) {
            reused.insert(c.id.clone());
        }
    }
    reused
}

fn all_calls(group: &[Span], said: &[Read]) -> Calls {
    let tree = Tree::new(group);
    let silent = read::silent_adk(group);
    let mut spans: Vec<(usize, Call)> = Vec::new();
    for (i, sp) in group.iter().enumerate() {
        let Some(c) = read::tool_call(sp, silent) else {
            continue;
        };
        // A client's span and the server's under it are one call.
        let again = spans.iter_mut().find(|(j, d)| {
            d.name == c.name
                && (d.id == c.id || d.id.is_empty() || c.id.is_empty())
                && tree.within(i, *j)
                && match (&d.unread, &c.unread) {
                    (None, None) => d.args_alike(&c),
                    _ => sp.attrs.contains_key("mcp.method.name"),
                }
        });
        match again {
            Some((_, d)) => d.complete(c),
            None => spans.push((i, c)),
        }
    }
    let model: Vec<bool> = group.iter().map(read::is_model).collect();
    // A step of the program may hand on messages of an earlier turn. Those
    // are what the run, or its first request to a model, started from.
    let root = group
        .iter()
        .position(|s| s.parent.is_empty() || !tree.parent.contains_key(s.parent.as_str()));
    let first = model.iter().position(|m| *m);
    let before: Vec<Vec<Call>> = root
        .into_iter()
        .chain(first)
        .map(|i| Read::history(&group[i]))
        .collect();
    let reused = reused_ids(
        spans
            .iter()
            .map(|(_, c)| c)
            .chain(said.iter().flat_map(|s| &s.calls)),
    );
    // Whether the id of a call says which one it is.
    let sure = |a: &Call| !a.id.is_empty() && !reused.contains(&a.id);
    let ids_differ = |a: &Call, b: &Call| !b.id.is_empty() && a.id != b.id && sure(a);

    let mut asked: Vec<Asked> = Vec::new();
    for (i, s) in said.iter().enumerate() {
        // Each of the calls made before accounts for one here.
        let mut left: Vec<Vec<&Call>> = before.iter().map(|b| b.iter().collect()).collect();
        for c in &s.calls {
            let mut earlier = false;
            for l in left.iter_mut().filter(|_| !model[i]) {
                if let Some(at) = l.iter().position(|b| c.may_be(b) && !ids_differ(b, c)) {
                    l.remove(at);
                    earlier = true;
                }
            }
            if earlier {
                continue;
            }
            // An agent's span repeats what the model's span under it said.
            // Two requests to a model never repeat each other.
            let c_sure = sure(c);
            let again = asked.iter_mut().find(|a| {
                let d = &a.call;
                c.name == d.name
                    && (!c_sure || d.id.is_empty() || c.id == d.id)
                    && a.by
                        .iter()
                        .all(|&j| j != i && (!(model[i] && model[j]) || tree.nested(i, j)))
                    && ((c_sure && c.id == d.id) || a.by.iter().any(|&j| tree.nested(i, j)))
                    && c.may_be(d)
            });
            match again {
                Some(a) => {
                    a.call.complete(c.clone());
                    a.by.push(i);
                }
                None => asked.push(Asked {
                    call: c.clone(),
                    by: vec![i],
                    done: None,
                }),
            }
        }
    }
    // Which span carries out what was asked for: by id, then by what is
    // called with what.
    let mut taken = vec![false; spans.len()];
    let mut ways: [HashMap<String, VecDeque<usize>>; 3] = Default::default();
    for (n, (_, c)) in spans.iter().enumerate() {
        let of = [Some(c.id.clone()), c.key(), Some(c.name.clone())];
        for (way, key) in ways.iter_mut().zip(of) {
            if let Some(key) = key {
                way.entry(key).or_default().push_back(n);
            }
        }
    }
    for (by, way) in ways.iter_mut().enumerate() {
        for a in asked.iter_mut().filter(|a| a.done.is_none()) {
            let c = &a.call;
            let key = match by {
                0 => sure(c).then(|| c.id.clone()),
                1 => c.key(),
                _ => Some(c.name.clone()),
            };
            let Some(all) = key.and_then(|k| way.get_mut(&k)) else {
                continue;
            };
            while all.front().is_some_and(|&n| taken[n]) {
                all.pop_front();
            }
            let span = all
                .iter()
                .copied()
                .find(|&n| !taken[n] && (by == 1 || c.within(&spans[n].1)));
            if let Some(n) = span {
                taken[n] = true;
                a.done = Some(n);
                spans[n].1.complete(a.call.clone());
            }
        }
    }

    let made: Vec<&Call> = (spans.iter().map(|(_, c)| c))
        .chain(asked.iter().filter(|a| a.done.is_none()).map(|a| &a.call))
        .collect();
    let mut recorded = Recorded::default();
    made.iter().for_each(|c| recorded.add(c));
    // The spans over one that is a call.
    let mut over: HashSet<&str> = HashSet::new();
    for (i, _) in &spans {
        let mut at = group[*i].parent.as_str();
        while let Some(up) = tree.parent.get(at).filter(|_| over.insert(at)) {
            at = up;
        }
    }
    let unsure = |sp: &Span| {
        let names = read::uncertain_tool(sp)?;
        Some(format!(
            "span {:?} calls a tool, and which one is not certain ({names:?}): record its name as `gen_ai.tool.name`",
            sp.name
        ))
    };
    let (mut perhaps, nameless) = told(group, said, false, &recorded);
    let incomplete = said
        .iter()
        .find_map(|s| s.unreadable.clone())
        .or_else(|| {
            // A call in an attribute that is not read, and nowhere else.
            said.iter().zip(group).find_map(|(s, sp)| {
                let c = s.found.iter().find(|c| {
                    let mut all = made.iter().copied().chain(before.iter().flatten());
                    !all.any(|d| c.within(d) || d.within(c))
                })?;
                Some(format!(
                    "span {:?} holds a call of {} in an attribute this importer does not know, and no span or message has it",
                    sp.name, c.name
                ))
            })
        })
        .or_else(|| {
            said.iter().enumerate().find_map(|(i, s)| {
                let key = s.handed_on.as_ref()?;
                let explained = (0..group.len()).any(|j| model[j] && tree.within(j, i));
                (!explained).then(|| {
                    format!(
                        "span {:?} holds tool calls as text in `{key}`, and no request to a model under it",
                        group[i].name
                    )
                })
            })
        })
        .or_else(|| unseen_merged(group, said, &spans))
        .or_else(|| group.iter().find_map(unsure))
        .or_else(|| group.iter().find_map(|sp| unknown_call(sp, &recorded, &over)))
        .or(nameless)
        .or_else(|| {
            unexplained_stop(&tree, said, &spans, &asked, &model).then(|| {
                "the model stopped to have a tool called, but no span or message says which"
                    .to_string()
            })
        });

    // Such a span leaves the calls of the run incomplete by itself.
    perhaps.extend(group.iter().flat_map(|sp| {
        read::perhaps(sp).into_iter().map(|name| Perhaps {
            from: format!("span {:?}", sp.name),
            name,
            called: true,
            ..Perhaps::default()
        })
    }));
    let mut out: Vec<(usize, Call)> = spans;
    out.extend(asked.into_iter().filter(|a| a.done.is_none()).map(|a| {
        // The request that asked for it says when, better than an
        // agent around it.
        let request = a.by.iter().copied().filter(|&j| model[j]).max();
        (request.unwrap_or(a.by[0]), a.call)
    }));
    out.sort_by_key(|(i, _)| *i);
    Calls {
        calls: out.into_iter().map(|(_, c)| c).collect(),
        incomplete,
        perhaps,
    }
}

/// Why the calls that Google ADK sums up in a span are not all known: it
/// makes one for two or more, beside theirs and under the request for them.
fn unseen_merged(group: &[Span], said: &[Read], spans: &[(usize, Call)]) -> Option<String> {
    let merged = group.iter().find(|sp| {
        read::is_merged(sp) && {
            let made = spans.iter().filter(|(i, _)| group[*i].parent == sp.parent);
            let asked = group.iter().position(|s| s.span_id == sp.parent);
            made.count() < 2 && asked.is_none_or(|i| said[i].calls.len() < 2)
        }
    })?;
    Some(format!(
        "span {:?} sums up tool calls that have no span of their own",
        merged.name
    ))
}

/// Whether a request to a model ended in a tool call that nothing records.
/// Where contents are not recorded, the tool span that follows is the call.
fn unexplained_stop(
    tree: &Tree,
    said: &[Read],
    spans: &[(usize, Call)],
    asked: &[Asked],
    model: &[bool],
) -> bool {
    let stops: Vec<usize> = (0..said.len()).filter(|&i| said[i].stopped).collect();
    let silent = stops.iter().copied().filter(|&i| {
        said[i].calls.is_empty()
            // What is under it says it more closely.
            && !stops.iter().any(|&j| tree.within(j, i))
    });
    // Calls that no request to a model accounts for.
    let by_model = |a: &Asked| a.by.iter().any(|&j| model[j]);
    let accounted: HashSet<usize> = asked
        .iter()
        .filter(|a| by_model(a))
        .filter_map(|a| a.done)
        .collect();
    let mut free: Vec<usize> = (0..spans.len())
        .filter(|n| !accounted.contains(n))
        .map(|n| spans[n].0)
        .collect();
    let mut others = asked
        .iter()
        .filter(|a| a.done.is_none() && !by_model(a))
        .count();
    for i in silent {
        let start = tree.group[i].start;
        match free.iter().position(|&n| tree.group[n].start >= start) {
            Some(at) => {
                free.remove(at);
            }
            None if others > 0 => others -= 1,
            None => return true,
        }
    }
    false
}

/// Why a span that is not read as a tool call may be one after all. `over`:
/// the spans over one that is, which may go by the name of it.
fn unknown_call(sp: &Span, recorded: &Recorded, over: &HashSet<&str>) -> Option<String> {
    if read::tool_call(sp, false).is_some() || read::is_merged(sp) {
        return None;
    }
    // Pydantic AI puts the calls of one answer under a span that lists them.
    if let Some(Value::Array(tools)) = sp.attrs.get("tools")
        && sp.name.starts_with("running")
    {
        let missing = tools
            .iter()
            .map(text_of)
            .find(|t| recorded.tool(t).is_none())?;
        return Some(format!(
            "span {:?} lists {missing}, which has no span of its own",
            sp.name
        ));
    }
    let hint = || {
        format!(
            "span {:?} may be a tool call, in a convention this importer does not know",
            sp.name
        )
    };
    let is_over = over.contains(sp.span_id.as_str());
    if !marks_tools(sp) {
        // LangGraph's `tools` is a step over the calls, by its kind.
        let step = is_over && read::has_kind(sp) && !sp.attrs.keys().any(|k| names_tool(k));
        let hints = hints_at_tool(sp) && !step;
        return (hints || read::call_in_attributes(&sp.attrs, false)).then(hint);
    }
    let by_name = read::call_in_name(&sp.name);
    let mut names = read::unknown_tools(sp);
    names.retain(|(_, n)| recorded.tool(n).is_none());
    let key = names.pop().map(|(k, n)| (format!("`{k}`"), n));
    // A step of the program may be called `call_tools`, or `ToolCall.plan`.
    let step = read::has_kind(sp);
    let apart = |n: &String| {
        let before = sp.name.strip_suffix(n.as_str()).unwrap_or_default();
        by_name.is_some() && before.ends_with([':', ' '])
    };
    let own =
        read::beside_word(&sp.name).filter(|n| recorded.tool(n).is_none() && (!step || apart(n)));
    if let Some((place, name)) = key.or(own.map(|n| ("its name".into(), n))) {
        return Some(format!(
            "span {:?} names the tool {name} in {place}, which this importer does not know",
            sp.name
        ));
    }
    let by_name = by_name.is_some_and(|n| n.is_empty()) && !step;
    let shows = by_name || read::call_in_attributes(&sp.attrs, false);
    let another = read::is_model(sp) || is_over;
    (shows && !another).then(hint)
}

/// Signs of calls, and why the calls of a run are incomplete.
type Told = (Vec<Perhaps>, Option<String>);

type Args = BTreeMap<String, Vec<Value>>;

/// What the events of `group` say of tools that were called. One that does not
/// say of which leaves the calls incomplete, if it is none of the recorded
/// ones for certain. `loose`: they are log records that belong to no trace, so
/// that any run may have made the call and none has for certain.
fn told(group: &[Span], said: &[Read], loose: bool, recorded: &Recorded) -> Told {
    let (mut out, mut why) = (Vec::new(), None);
    let mut add = |from: &str, name: String, id: &str, called: bool, args: Args| {
        // What a recorded call had is nothing new.
        let new = |(k, mut all): (String, Vec<Value>)| {
            all.retain(|v| !recorded.had(&name, &k, v));
            (!all.is_empty()).then_some((k, all))
        };
        let args = args.into_iter().filter_map(new).collect();
        out.push(Perhaps {
            from: from.to_string(),
            called: called && !loose,
            recorded_as: recorded.tool(&name),
            unlisted: recorded.lacks(Some(&name), id),
            args,
            name,
        });
    };
    for (sp, said) in group.iter().zip(said) {
        let own = format!("span {:?}", sp.name);
        let place = if loose { "no trace in this file" } else { &own };
        if loose && why.is_none() {
            why = said.unreadable.clone();
        }
        for c in &said.told {
            let mut args = Args::new();
            read::values("arguments", &c.args, &mut args);
            let from = format!("an event of {place}");
            add(&from, c.name.clone(), &c.id, false, args);
        }
        for e in &sp.events {
            let Some((names, id, called)) = read::call_sign(e, loose) else {
                continue;
            };
            let from = format!("event {:?} of {place}", e.name);
            if names.is_empty() && why.is_none() && recorded.lacks(None, &id) {
                why = Some(format!(
                    "{from} shows a tool call and not of which tool: record each call as a span with `gen_ai.tool.name`"
                ));
            }
            let mut args = Args::new();
            (e.attrs.iter()).for_each(|(k, v)| read::values(k, v, &mut args));
            (args.values_mut()).for_each(|all| all.retain(|v| !names.contains(&text_of(v))));
            for n in names {
                add(&from, n, &id, called, args.clone());
            }
        }
    }
    (out, why)
}

/// Whether a span is a request or a query that did not fail, or says nothing
/// but how a connection was: no run, as far as it says.
fn is_request(sp: &Span) -> bool {
    const PLACE: &str = "net. network. tls. peer. server. client. dns.";
    // Any program says so where it runs, a run that failed at once too.
    const ANY: &str = "thread. code.";
    let of = |k: &String| begins(k, ANOTHER) && !k.starts_with("exception.");
    let failed = |(k, v): (&String, &Value)| {
        (k.ends_with("status_code") && text_of(v).parse::<u32>().is_ok_and(|n| n >= 500))
            || (k == "error.type" && !text_of(v).is_empty())
            || (k == "error" && text_of(v) == "true")
    };
    let place = |k: &String| of(k) || begins(k, PLACE);
    let only = sp.attrs.keys().any(place) && sp.attrs.keys().all(|k| place(k) || begins(k, ANY));
    let failed = sp.attrs.iter().any(failed) || sp.events.iter().any(|e| e.name == "exception");
    (only || sp.attrs.keys().any(of)) && sp.status_code != 2 && !failed
}

/// The spans of a trace without a parent in it.
fn roots(group: &[Span]) -> Vec<&Span> {
    let ids: HashSet<&str> = group.iter().map(|s| s.span_id.as_str()).collect();
    let root = |s: &&Span| s.parent.is_empty() || !ids.contains(s.parent.as_str());
    group.iter().filter(root).collect()
}

/// Whether a span says something of an agent or a model, or may have before
/// it lost attributes.
fn is_of_agent(sp: &Span) -> bool {
    const WORDS: &str = "agent agents ai llm genai openai anthropic claude gemini \
        prompt assistant conversation";
    let says = |s: &str| names_tool(s) || read::words(s).iter().any(|w| read::is_one_of(w, WORDS));
    // A request or a query may speak of agents, and of tools, in what it asks.
    let other = |k: &String| begins(k, ANOTHER) || begins(k, EITHER);
    let another = sp.attrs.keys().any(|k| begins(k, ANOTHER));
    let own = |k: &String| {
        k.starts_with("codeproof.")
            || (read::is_kind_key(k) && k != "span.kind")
            || (says(k) && !other(k))
    };
    let event = |e: &Event| {
        marked(&e.attrs)
            || e.name.starts_with("gen_ai.")
            || read::call_sign(e, false).is_some()
            || read::is_no_call(e)
    };
    marks_tools(sp)
        || sp.attrs.keys().any(own)
        || read::call_in_name(&sp.name).is_some()
        || (!another && says(&sp.name))
        || sp.events.iter().any(event)
        || lost_of(sp, false).is_some()
}

/// Whether a span that follows no convention for tool calls looks like one.
fn hints_at_tool(sp: &Span) -> bool {
    std::iter::once(&sp.name)
        .chain(sp.attrs.keys())
        .any(|s| names_tool(s))
}

/// Whether a name has the word in it: `call_tool`, `toolCall`,
/// `Tool: search`, not `/toolbox`.
fn names_tool(s: &str) -> bool {
    let of_tools = ["tool", "tools", "toolcall", "toolcalls", "tooluse"];
    read::words(s)
        .iter()
        .any(|w| of_tools.contains(&w.as_str()))
}

/// Whether a span follows one of the conventions that mark tool calls. In a
/// trace where none does, a tool call would not be recognised.
fn marks_tools(sp: &Span) -> bool {
    marked(&sp.attrs)
}

fn marked(attrs: &Map<String, Value>) -> bool {
    attrs.keys().any(|k| {
        [
            "gen_ai.",
            "openinference.",
            "traceloop.",
            "ai.",
            "mcp.",
            "llm.",
            "tool.",
            "langfuse.",
            "gcp.vertex.agent.",
        ]
        .iter()
        .any(|p| k.starts_with(p))
    })
}

/// What the attributes of a request, a query or an exception begin with.
const ANOTHER: &str = "http. url. db. rpc. messaging. exception.";

/// Beside them, those that say nothing of either.
const EITHER: &str = "net. network. server. client. peer. user_agent. tls. service. host. \
    process. thread. code. error. otel. telemetry.";

fn begins(k: &str, prefixes: &str) -> bool {
    prefixes.split(' ').any(|p| k.starts_with(p))
}

/// Whether a span, an event or a log record that lost attributes was about
/// something else than the agent for certain.
///
/// The rule: what is left says so, and nothing that is left says otherwise.
/// Which attributes an SDK drops is not known: some keep the first ones,
/// some the last, and then what marked a tool call is what is gone
/// (1.0.0-rc.8 audit). So a span that only does not look like a tool call
/// may have been one, whatever else it says. `server.address` and its like
/// are no sign either: requests to a model have them.
///
/// A tool can be called over any of these systems. So the values that name
/// what was called, a method, a route or a queue, may not speak of a tool,
/// and JSON-RPC, which MCP is, is no other system (1.0.0-rc.9 review).
///
/// `event` says that it is no span: the convention for an exception names
/// the event, and any program can call a span that.
fn is_of_another(name: &str, attrs: &Map<String, Value>, event: bool) -> bool {
    const CALLED: &str = "http. url. rpc. messaging. code.function";
    // A database is asked by a function of any name: `load_tools`.
    let database = attrs.keys().any(|k| k.starts_with("db."));
    let calls_tool = |(k, v): (&String, &Value)| {
        let v = text_of(v);
        let caller = database && k.starts_with("code.function");
        (begins(k, CALLED) && !caller && names_tool(&v))
            || k.starts_with("rpc.jsonrpc.")
            || (k.starts_with("rpc.system") && v.eq_ignore_ascii_case("jsonrpc"))
    };
    let mut keys = attrs.keys().map(String::as_str);
    ((event && name == "exception") || keys.clone().any(|k| begins(k, ANOTHER)))
        && keys.all(|k| begins(k, ANOTHER) || begins(k, EITHER))
        && !names_tool(name)
        && !attrs.keys().any(|k| names_tool(k))
        && !attrs.iter().any(calls_tool)
        && !name.starts_with("gen_ai.")
}

/// What the SDK dropped of `sp` that may have been about the agent.
fn lost_of(sp: &Span, root: bool) -> Option<Lost> {
    let another = |e: &Event| is_of_another(&e.name, &e.attrs, true);
    let speaks = |e: &Event| e.name.starts_with("gen_ai.") || marked(&e.attrs);
    let lost = sp.lost.is_some() || sp.events.iter().any(|e| e.lost.is_some());
    if !lost {
        return None;
    }
    let whole = root || !is_of_another(&sp.name, &sp.attrs, false) || sp.events.iter().any(speaks);
    let of_events = sp.events.iter().filter(|e| whole || !another(e));
    sp.lost
        .filter(|_| whole)
        .or_else(|| of_events.filter_map(|e| e.lost).min())
}

/// What a span holds that nothing else in the run says, so that a canary in
/// it is found.
fn unread_of(sp: &Span, said: &Read, steps_matter: bool) -> Option<Value> {
    let mut attributes = match read::tool_call(sp, false) {
        Some(call) => read::beside_call(sp, &call),
        None if read::uncertain_tool(sp).is_some() => read::beside_call(sp, &Call::default()),
        None => said.unread.clone(),
    };
    if steps_matter {
        attributes.extend(said.returned.clone());
    }
    let mut out = Map::new();
    if !attributes.is_empty() {
        out.insert("attributes".into(), attributes.into());
    }
    let events = read::event_texts(sp);
    if !events.is_empty() {
        out.insert("events".into(), events.into());
    }
    if !sp.status_message.is_empty() {
        out.insert("status".into(), sp.status_message.clone().into());
    }
    if out.is_empty() {
        return None;
    }
    out.insert("name".into(), sp.name.clone().into());
    Some(out.into())
}

/// Converts OTLP/JSON text into agent-trace runs, one per trace id.
pub fn convert(text: &str) -> Result<Converted> {
    let mut spans = Vec::new();
    let mut logs = Vec::new();
    match serde_json::from_str::<Value>(text) {
        Ok(doc) => collect(&doc, &mut spans, &mut logs)?,
        Err(_) => {
            for (i, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let doc: Value = serde_json::from_str(line)
                    .with_context(|| format!("line {}: not OTLP/JSON", i + 1))?;
                collect(&doc, &mut spans, &mut logs).with_context(|| format!("line {}", i + 1))?;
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
    let mut loose: Vec<Span> = Vec::new();
    let mut places: HashMap<(String, String), usize> = HashMap::new();
    if !logs.is_empty() {
        for (trace_id, group) in &by_trace {
            for (i, s) in group.iter().enumerate() {
                let place = (trace_id.clone(), s.span_id.clone());
                places.entry(place).or_insert(i);
            }
            // Without a span a record is no part of a tool call.
            let other = |s: &Span| read::tool_call(s, false).is_none();
            let other = group.iter().position(other).unwrap_or(0);
            places.insert((trace_id.clone(), String::new()), other);
        }
    }
    for (trace_id, span_id, event) in logs {
        let of = by_trace.get_mut(&trace_id).and_then(|group| {
            let at = places.get(&(trace_id.clone(), span_id));
            let at = at.or(places.get(&(trace_id, String::new())))?;
            group.get_mut(*at)
        });
        match of {
            Some(sp) => sp.events.push(event),
            // As if it were on a span of its own.
            None => loose.push(Span {
                events: vec![event],
                ..Span::default()
            }),
        }
    }
    for group in by_trace.values_mut() {
        group.sort_by(|a, b| a.start.cmp(&b.start).then(a.span_id.cmp(&b.span_id)));
    }
    let named: HashSet<String> = (by_trace.values())
        .filter(|g| g.len() > 1 || g.iter().any(is_of_agent))
        .filter_map(|g| roots(g).first().map(|s| s.name.clone()))
        .collect();
    let mut recorded = Recorded::default();
    let mut ordered: Vec<(u128, String, Value)> = Vec::new();
    for (trace_id, group) in by_trace {
        if let [one] = &group[..]
            && !is_of_agent(one)
            && !named.contains(&one.name)
        {
            // Another may be a run that failed before its first step.
            if is_request(one) {
                out.left.traces += 1;
            } else {
                out.left.unclear += 1;
                out.left.unclear_names.insert(one.name.clone());
            }
            continue;
        }
        let roots = roots(&group);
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
        let mut said: Vec<Read> = Vec::new();
        for sp in &group {
            let tool = read::tool_call(sp, false).is_some() || read::uncertain_tool(sp).is_some();
            said.push(if tool {
                Read::beside_tool(sp)
            } else {
                Read::of(sp)
            });
        }
        // The root too: with its parent missing from the export, a tool
        // call can be the earliest span left.
        let Calls {
            calls: tool_calls,
            incomplete,
            perhaps,
        } = all_calls(&group, &said);
        let lossy: Vec<(&Span, Lost)> = group
            .iter()
            .filter_map(|s| Some((s, lost_of(s, std::ptr::eq(s, root))?)))
            .collect();
        let lost = lossy.first().map(|(_, lost)| lost.why());
        if let Some((first, lost)) = lossy.first() {
            out.notes.push(format!(
                "trace {trace_id}: {} span(s) lost data, first {:?}; contracts about tool calls and output will be inconclusive: {}",
                lossy.len(),
                first.name,
                lost.why()
            ));
        }
        let other: Vec<bool> = group
            .iter()
            .map(|s| !marks_tools(s) && read::tool_call(s, false).is_none())
            .collect();
        // What the steps of the program hand on is the model's text only
        // where no request to a model says what it wrote.
        let steps_matter = !group.iter().any(read::is_model)
            || group
                .iter()
                .zip(&said)
                .any(|(sp, s)| read::is_model(sp) && s.calls.is_empty() && s.texts.is_empty());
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
        // What the program itself calls the output stands. Without it, the
        // root may have lost it; and the last text of a trace that lost some
        // need not be the last one the model wrote.
        if let Some(why) = &lost
            && !ra.contains_key("codeproof.output")
            && (output.is_none() || root.lost.is_some())
        {
            run.insert("output_incomplete".into(), why.clone().into());
            if output.is_none() {
                run.insert("output_from".into(), "last_message".into());
            }
        }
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
        let kept: Vec<Value> = group
            .iter()
            .zip(&other)
            .filter(|(s, other)| **other && !std::ptr::eq(*s, root))
            .map(|(s, _)| {
                let mut kept = json!({"name": s.name, "attributes": s.attrs});
                let events = read::event_texts(s);
                if !events.is_empty() {
                    kept["events"] = events.into();
                }
                if !s.status_message.is_empty() {
                    kept["status"] = s.status_message.clone().into();
                }
                kept
            })
            .collect();
        if !kept.is_empty() {
            run.insert("otel_other_spans".into(), kept.into());
        }
        let unread: Vec<Value> = group
            .iter()
            .zip(&mut said)
            .zip(&other)
            .filter(|((s, _), other)| std::ptr::eq(*s, root) || !**other)
            .filter_map(|((s, r), _)| {
                if std::ptr::eq(s, root) {
                    // The output of the run, read as such.
                    r.returned.remove("output.value");
                }
                unread_of(s, r, steps_matter)
            })
            .collect();
        if !unread.is_empty() {
            run.insert("otel_unread".into(), unread.into());
        }
        let known = !perhaps.is_empty() || group.iter().any(marks_tools);
        if tool_calls.is_empty() && group.len() > 1 && !known {
            out.notes.push(format!(
                "trace {trace_id}: none of its {} spans follows a convention for tool calls this importer knows; imported without `tool_calls`",
                group.len()
            ));
            if let Some(why) = lost {
                run.insert("tool_calls_incomplete".into(), why.into());
            }
        } else {
            tool_calls.iter().for_each(|c| recorded.add(c));
            let calls = tool_calls.into_iter().map(|c| {
                let mut o = Map::new();
                o.insert("name".into(), c.name.into());
                if c.unread.is_none() || !c.args.is_null() {
                    o.insert("args".into(), c.args);
                }
                if let Some(why) = c.unread {
                    o.insert("args_unread".into(), why.into());
                }
                Value::Object(o)
            });
            run.insert("tool_calls".into(), calls.collect());
            if let Some(why) = &incomplete {
                out.notes.push(format!("trace {trace_id}: {why}"));
            }
            if let Some(why) = lost.or(incomplete) {
                run.insert("tool_calls_incomplete".into(), why.into());
            }
        }
        // Also when there are none: what the other fields hold was looked at.
        run.insert("tool_calls_perhaps".into(), json!(perhaps));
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
    out.left.log_records = loose.len() as u64;
    let read = loose.iter().map(|s| {
        let mut read = Read::of_events(s.events.clone());
        // The record itself may be a step that somebody wrote by hand.
        let step = s.events[0].attrs.clone().into();
        read.told.extend(read::calls_in("log", &step).0);
        read
    });
    let (calls, why) = told(&loose, &read.collect::<Vec<_>>(), true, &recorded);
    out.left.calls = calls;
    if let Some(why) = why {
        for (_, _, run) in &mut ordered {
            if run.get("tool_calls_incomplete").is_none() {
                run["tool_calls_incomplete"] = why.clone().into();
            }
        }
        out.notes.push(why);
    }
    out.runs = ordered.into_iter().map(|(_, _, v)| v).collect();
    let mut left = out.left.limits();
    left.extend(out.left.unclear());
    match out.runs.first_mut() {
        _ if left.is_empty() => {}
        Some(first) => first[LEFT_OUT] = json!(out.left),
        None => left.push("no trace in this file is a run: there is nothing to evaluate".into()),
    }
    out.notes.extend(left);
    if total == 0 {
        bail!("the OTLP/JSON input holds no spans");
    }
    Ok(out)
}
