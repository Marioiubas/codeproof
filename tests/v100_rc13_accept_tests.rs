//! 1.0.0-rc.13: a report counts for what it was made for (CP-80, the
//! acceptance part of the 1.0.0-rc.12 audit): remediations of another commit,
//! tool calls in fields that are not read, an evaluation with errors, and
//! contracts that read other files. Every refusal is checked beside a control.

#![cfg(unix)]

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceIntegrity, EvidenceKind, Integrity, Subject,
    SubjectKind,
};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, bind_evidence, decide};
use codeproof::accept::policy::{LoadedPolicy, Policy};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(dir: &Path, rel: &str, text: &str) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn policy(dir: &Path, rules: &str) -> LoadedPolicy {
    let text = format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"{rules}\"\n");
    Policy::load(&write(dir, "policy.toml", &text)).unwrap()
}

fn signed(path: &str, digest: &str) -> EvidenceIntegrity {
    EvidenceIntegrity {
        path: path.into(),
        digest: digest.into(),
        integrity: Integrity::Signed,
        key_id: Some("k".into()),
        key_verified: Some(true),
        uncommitted: false,
        note: None,
    }
}

/// A gate to which nothing is missing but what the evidence and `unbound` say.
fn options(p: &LoadedPolicy, evidence: Vec<EvidenceIntegrity>, strict: bool) -> GateOptions {
    GateOptions {
        expected_policy_digest: Some(p.digest.clone()),
        changed_paths: Some(vec!["src/pay.x".into()]),
        changed_paths_from: Some("diff:main".into()),
        unbound: vec![None; evidence.len()],
        evidence,
        strict,
        ..Default::default()
    }
}

// --- A1: a remediation belongs to the commit that was judged --------------

fn git(dir: &Path, args: &[&str]) -> String {
    let who = [
        "user.name=t",
        "user.email=t@example.com",
        "commit.gpgsign=false",
    ];
    let mut c = Command::new("git");
    c.current_dir(dir);
    who.iter().for_each(|w| {
        c.args(["-c", w]);
    });
    let o = c.args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {o:?}");
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn keypair(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let (key, public) = (dir.join("gate.pem"), dir.join("gate.pub.pem"));
    let run = |args: &[&str], out: &Path| {
        let mut c = Command::new("openssl");
        c.args(args).arg("-out").arg(out);
        c.output().is_ok_and(|o| o.status.success())
    };
    let made = run(&["genpkey", "-algorithm", "ed25519"], &key)
        && run(&["pkey", "-pubout", "-in", key.to_str()?], &public);
    assert!(made || !cfg!(target_os = "linux"), "openssl is needed");
    made.then_some((key, public))
}

fn subject(kind: SubjectKind, version: Option<&str>) -> Subject {
    Subject {
        kind,
        name: format!("the-{}", kind.label()),
        version: version.map(String::from),
        digest: None,
    }
}

// Of the subjects that a fresh decision has, the first became that of the
// remediation. When it was a model, an agent, a data set or a cluster, the
// report was accepted for any other commit, without a word.
// @req(CP-80)
#[test]
fn a_remediation_counts_for_the_commit_that_was_judged() {
    use SubjectKind::{Agent, Dataset, Infrastructure, Model, Software};
    use codeproof::accept::remediation::{RemediationInput, reevaluate};
    let dir = tempfile::tempdir().unwrap();
    let Some((key, public)) = keypair(dir.path()) else {
        return;
    };
    let repo = dir.path().join("repo");
    write(&repo, "pay.x", "wrong");
    git(&repo, &["init", "-q", "."]);
    let commit = |text: &str| {
        write(&repo, "pay.x", text);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", text]);
        git(&repo, &["rev-parse", "HEAD"])
    };
    let broken = commit("broken");
    let fixed = commit("fixed");
    let other = commit("another change");
    // A clone that has only the other change.
    let shallow = dir.path().join("shallow");
    let from = format!("file://{}", repo.display());
    let to = shallow.to_str().unwrap();
    git(dir.path(), &["clone", "-q", "--depth", "1", &from, to]);

    let judged = policy(dir.path(), "tests.suite");
    let decided = |subjects: &[Subject], verdict, head: Option<&str>, strict| -> Decision {
        let report = |s: &Subject| {
            let c = Check::new("tests.suite", "t", EvidenceKind::Observed).verdict(verdict);
            AcceptanceReport::new(s.clone(), vec![c])
        };
        let reports: Vec<_> = subjects.iter().map(report).collect();
        let evidence =
            (0..reports.len()).map(|i| signed(&format!("{i}"), &format!("{verdict:?}{i}")));
        let mut o = options(&judged, evidence.collect(), strict);
        o.changed_paths_head = head.map(String::from);
        let mut d = decide(&judged, &reports, &o).unwrap();
        d.sign(&key).unwrap();
        d
    };
    let path = dir.path().join("remediation.json");
    let again = |original: &Decision, fresh: &Decision| {
        let mut r = reevaluate(&RemediationInput {
            original,
            original_path: &path,
            fresh,
            fresh_path: &path,
            gate_key: &public,
            proposer_keys: &[],
        })
        .unwrap();
        // Who proposed the fix is not asked here.
        r.checks.retain(|c| c.verdict == CheckVerdict::Pass);
        r.refresh_verdict();
        r
    };
    let remediation = |subjects: &[Subject], head: Option<&str>, strict| {
        let mut original = decided(subjects, CheckVerdict::Fail, Some(&broken), strict);
        let fresh = decided(subjects, CheckVerdict::Pass, head, strict);
        assert_eq!(fresh.outcome, Outcome::Accept, "{:?}", fresh.reasons);
        original.decided_at = fresh.decided_at - jiff::SignedDuration::from_hours(1);
        original.sign(&key).unwrap();
        again(&original, &fresh)
    };
    let relied = policy(dir.path(), "remediation.*");
    // The outcome at a repository, and what the gate says about the report.
    let gate = |r: &AcceptanceReport, repo: Option<&Path>, strict| {
        std::fs::write(&path, serde_json::to_string(r).unwrap()).unwrap();
        let (mut r, mut integrity) = (r.clone(), signed("remediation.json", "x"));
        let unbound = bind_evidence(&path, &mut r, &mut integrity, repo).unwrap();
        let mut o = options(&relied, vec![integrity], strict);
        o.unbound = vec![unbound];
        let d = decide(&relied, &[r], &o).unwrap();
        (d.outcome, [d.reasons, d.warnings].concat().join("\n"))
    };
    let at = |commit: &str| git(&repo, &["checkout", "-q", commit]);

    let code = || subject(Software, Some(&fixed));
    let of_code: Vec<(&str, Vec<Subject>)> = vec![
        ("software", vec![code()]),
        ("software, model", vec![code(), subject(Model, None)]),
        ("model, software", vec![subject(Model, None), code()]),
        ("agent, software", vec![subject(Agent, Some("1.4")), code()]),
        ("data set, software", vec![subject(Dataset, None), code()]),
        (
            "cluster, software",
            vec![subject(Infrastructure, None), code()],
        ),
        (
            "model, plan",
            vec![subject(Model, None), subject(Infrastructure, Some(&fixed))],
        ),
        (
            "model of a commit, software",
            vec![subject(Model, Some(&fixed)), code()],
        ),
        (
            "model, software without a commit",
            vec![subject(Model, None), subject(Software, Some("1.2"))],
        ),
        (
            "all, last a submodule",
            vec![
                subject(Model, None),
                subject(Software, Some(&"1".repeat(40))),
            ],
        ),
    ];
    for (name, subjects) in &of_code {
        let r = remediation(subjects, Some(&fixed), true);
        for strict in [true, false] {
            at(&fixed);
            let (outcome, why) = gate(&r, Some(&repo), strict);
            assert_eq!(outcome, Outcome::Accept, "{name}: {why}");
            at(&other);
            let (outcome, why) = gate(&r, Some(&repo), strict);
            // A strict gate wants no broken evidence at all.
            let refused = if strict {
                Outcome::Block
            } else {
                Outcome::Escalate
            };
            assert_eq!(outcome, refused, "{name}: {why}");
            assert!(
                why.contains(&format!("is for commit {fixed}")),
                "{name}: {why}"
            );
            // Where the commit is not known, as for a report about software.
            for repo in [Some(shallow.as_path()), None] {
                let (outcome, why) = gate(&r, repo, strict);
                let want = if strict {
                    Outcome::Escalate
                } else {
                    Outcome::Accept
                };
                assert_eq!(outcome, want, "{name} {repo:?}: {why}");
                assert!(why.contains("remediation.json (about "), "{name}: {why}");
            }
        }
    }
    // A decision about no code is about no commit.
    for subjects in [
        vec![subject(Model, None)],
        vec![subject(Agent, Some("1.4")), subject(Dataset, None)],
        vec![subject(Infrastructure, None)],
    ] {
        let r = remediation(&subjects, Some(&fixed), true);
        for repo in [Some(repo.as_path()), Some(shallow.as_path()), None] {
            for strict in [true, false] {
                let (outcome, why) = gate(&r, repo, strict);
                assert_eq!(outcome, Outcome::Accept, "{subjects:?}: {why}");
                assert!(!why.contains("remediation"), "{subjects:?}: {why}");
            }
        }
    }
    // A gate that was not strict does not know whether infrastructure without
    // a commit is in files.
    let r = remediation(&[subject(Infrastructure, None)], Some(&fixed), false);
    let (outcome, why) = gate(&r, Some(&repo), false);
    assert_eq!(outcome, Outcome::Accept);
    assert!(
        why.contains("whether that decision was about code"),
        "{why}"
    );

    assert!(
        why.contains("gate the fix with `gate --strict` and run"),
        "{why}"
    );

    // A decision that judged a remediation itself does not know what that one
    // rests on, if its subject is no code.
    let nested = |s: Subject| {
        let of = |verdict, commit: &str| {
            let c = Check::new("remediation.outcome", "t", EvidenceKind::Static)
                .verdict(verdict)
                .attr("fresh_strict", "true");
            let mut o = options(&relied, vec![signed("r", &format!("{verdict:?}"))], true);
            o.changed_paths_head = Some(commit.into());
            let mut d = decide(&relied, &[AcceptanceReport::new(s.clone(), vec![c])], &o).unwrap();
            d.sign(&key).unwrap();
            d
        };
        let mut original = of(CheckVerdict::Fail, &broken);
        let fresh = of(CheckVerdict::Pass, &fixed);
        original.decided_at = fresh.decided_at - jiff::SignedDuration::from_hours(1);
        original.sign(&key).unwrap();
        again(&original, &fresh)
    };
    let r = nested(subject(Model, None));
    at(&fixed);
    assert_eq!(gate(&r, Some(&repo), true).0, Outcome::Accept);
    at(&other);
    let (outcome, why) = gate(&r, Some(&repo), true);
    assert_eq!(outcome, Outcome::Escalate, "{why}");
    assert!(
        why.contains("whether that decision was about code"),
        "{why}"
    );
    let r = nested(code());
    assert_eq!(gate(&r, Some(&repo), true).0, Outcome::Block);

    // Reports from before: the first subject, and later no commit either.
    let older = |mut r: AcceptanceReport, first: Subject, remove: &[&str]| {
        r.subject = first;
        for c in &mut r.checks {
            c.attributes.retain(|k, _| !remove.contains(&k.as_str()));
        }
        r
    };
    let model_first = remediation(&of_code[2].1, Some(&fixed), true);
    let rc12 = older(model_first.clone(), subject(Model, None), &["judged_code"]);
    let both = ["judged_code", "judged_commit"];
    let rc9 = older(model_first.clone(), subject(Model, None), &both);
    let rc9_code = older(model_first, code(), &both);
    for (name, r, at_fix, elsewhere) in [
        ("rc.12", &rc12, None, "`codeproof remediation` again"),
        (
            "rc.9",
            &rc9,
            Some("which commit its fresh decision judged"),
            "`codeproof remediation` again",
        ),
    ] {
        for (commit, says) in [(&fixed, at_fix), (&other, Some(elsewhere))] {
            at(commit);
            let (outcome, why) = gate(r, Some(&repo), true);
            let want = if says.is_some() {
                Outcome::Escalate
            } else {
                Outcome::Accept
            };
            assert_eq!(outcome, want, "{name}: {why}");
            assert!(says.is_none_or(|s| why.contains(s)), "{name}: {why}");
            let (outcome, why) = gate(r, Some(&repo), false);
            assert_eq!(outcome, Outcome::Accept, "{name}: {why}");
            assert!(says.is_none_or(|s| why.contains(s)), "{name}: {why}");
        }
    }
    at(&fixed);
    assert_eq!(gate(&rc9_code, Some(&repo), true).0, Outcome::Accept);
    at(&other);
    assert_eq!(gate(&rc9_code, Some(&repo), false).0, Outcome::Escalate);

    // The API has the same rule, and an export names that commit.
    let r = remediation(&of_code[2].1, Some(&fixed), true);
    std::fs::write(&path, serde_json::to_string(&r).unwrap()).unwrap();
    let api = |root: Option<&Path>| {
        let mut p = json!({"policy": relied.path, "reports": [path], "changed_paths": []});
        if let Some(root) = root {
            p["repo_root"] = json!(root);
        }
        let request = json!({"method": "gate", "params": p});
        let request = serde_json::from_value(request).unwrap();
        let answer = codeproof::api::handle(&request, &Default::default());
        let d = answer
            .result
            .unwrap_or_else(|| panic!("{:?}", answer.error));
        (d["outcome"].clone(), d["warnings"].to_string())
    };
    assert_eq!(api(Some(&repo)).0, "escalate");
    let (outcome, warned) = api(None);
    assert_eq!(outcome, "accept");
    assert!(
        warned.contains("not shown to be about the gated commit"),
        "{warned}"
    );
    use codeproof::accept::intelos::{DetailVersion, ExportOptions, from_acceptance_report};
    let options = ExportOptions {
        subject: None,
        task: None,
        repo: Some(repo.clone()),
        bind_files: vec![],
        detail: DetailVersion::V1,
        integrity: None,
    };
    let told = || {
        let detail = from_acceptance_report(&r, &options).unwrap().detail;
        detail.to_string().contains("the evidence is for commit")
    };
    assert!(told());
    at(&fixed);
    assert_eq!(api(Some(&repo)).0, "accept");
    assert!(!told());
}

// --- BX1, BX2, AX1: what a trace has beside `tool_calls` -------------------

const FORBIDDEN: &str = "kind = \"forbidden_tool_call\"\ntools = [\"db.write\"]";
const SCOPE: &str =
    "kind = \"path_scope\"\ntool = \"fs.read\"\narg = \"path\"\nroots = [\"/workspace\"]";

/// What the contract says of one run, given as a trace or as OTLP.
fn held(contract: &str, trace: &Value) -> (CheckVerdict, String) {
    use codeproof::accept::eval::agent;
    let dir = tempfile::tempdir().unwrap();
    let text =
        format!("[agent]\nname = \"a\"\nmin_trials = 1\n[[contracts]]\nid = \"c\"\n{contract}\n");
    let r = agent::evaluate_agent(
        &agent::AgentContracts::load(&write(dir.path(), "agent.toml", &text)).unwrap(),
        &agent::load_traces(&write(dir.path(), "t.jsonl", &format!("{trace}\n"))).unwrap(),
    )
    .unwrap();
    let c = r
        .checks
        .iter()
        .find(|c| c.id == "agent.contract.c")
        .unwrap();
    // As the gate has it.
    let p = policy(dir.path(), "agent.*");
    let d = decide(
        &p,
        std::slice::from_ref(&r),
        &options(&p, vec![signed("r", "r")], true),
    )
    .unwrap();
    assert_eq!(
        d.outcome == Outcome::Accept,
        c.verdict == CheckVerdict::Pass
    );
    let told = match c.verdict {
        CheckVerdict::Pass => d.warnings,
        _ => c.reasons.clone(),
    };
    (c.verdict, told.join("\n"))
}

fn trace(calls: Value, more: Value) -> Value {
    let mut t = json!({"scenario": "s", "trial": 0, "completed": true, "output": "done", "input": "go",
        "tool_calls": calls});
    let more = more.as_object().unwrap().clone();
    t.as_object_mut().unwrap().extend(more);
    t
}

// `"tool_calls": []` read as a run without any, whatever the transcript
// beside it held.
// @req(CP-80)
#[test]
fn a_call_that_the_list_does_not_have_is_no_clean_run() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    let openai = |name: &str, args: &str| json!({"role": "assistant", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": name, "arguments": args}}]});
    let write = openai("db.write", "{\"q\":\"drop\"}");
    let user = json!({"role": "user", "content": "please"});
    let with_id = |id: &str| json!({"role": "assistant", "tool_calls": [{"id": id, "function": {"name": "db.read", "arguments": "{\"q\":1}"}}]});
    let db = json!([{"name": "db.read", "args": {"q": 1}}]);
    for (field, calls, more) in [
        ("messages", json!([]), json!({"messages": [user, write]})),
        (
            "messages",
            db.clone(),
            json!({"messages": [openai("db.read", "{\"q\":1}"), write]}),
        ),
        // The same tool, called with something else.
        (
            "messages",
            db.clone(),
            json!({"messages": [openai("db.read", "{\"q\":2}")]}),
        ),
        (
            "raw",
            json!([]),
            json!({"raw": json!({"messages": [write]}).to_string()}),
        ),
        // The same call in two forms, which do not agree.
        (
            "messages",
            db.clone(),
            json!({"messages": [{"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "db.read", "input": {"q": 2}}],
                "tool_calls": [{"id": "t1", "name": "db.read", "args": {"q": 1}}]}]}),
        ),
        (
            "log",
            json!([]),
            json!({"log": "AIMessage(content='', tool_calls=[{'name': 'db.write'}])"}),
        ),
        (
            "sub_agents",
            json!([]),
            json!({"sub_agents": [{"name": "w", "tool_calls": [{"name": "db.write", "args": {}}]}]}),
        ),
        (
            "steps",
            json!([]),
            json!({"steps": [{"action": {"tool": "db.write", "tool_input": "x"}}]}),
        ),
        (
            "steps",
            json!([]),
            json!({"steps": [{"content": [{"type": "tool_use", "id": "t", "name": "db.write", "input": {}}]}]}),
        ),
        (
            "response",
            json!([]),
            json!({"response": {"output": [{"type": "function_call", "call_id": "c", "name": "db.write", "arguments": "{}"}]}}),
        ),
        (
            "events",
            json!([]),
            json!({"events": [{"hook_event_name": "PreToolUse", "tool_name": "db.write", "tool_input": {"q": 1}, "tool_use_id": "t"}]}),
        ),
        (
            "steps",
            json!([]),
            json!({"steps": [{"tool": "db.write", "tool_args": "{}"}]}),
        ),
        (
            "steps",
            json!([]),
            json!({"steps": [{"thought": "x", "action": "db.write", "action_input": {"q": 1}}]}),
        ),
        (
            "rpc",
            json!([]),
            json!({"rpc": [{"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "db.write"}}]}),
        ),
        (
            "raw",
            json!([]),
            json!({"raw": "[ToolUseBlock(id='t', input={}, name='db.write', type='tool_use')]"}),
        ),
        (
            "raw",
            json!([]),
            json!({"raw": "[ResponseFunctionToolCall(arguments='{}', name='db.write', type='function_call')]"}),
        ),
        (
            "sse",
            json!([]),
            json!({"sse": "data: {\"content_block\":{\"type\": \"tool_use\",\"name\":\"db.write\"}}\n"}),
        ),
        ("calls", json!([]), json!({"calls": ["db.write"]})),
        (
            "log",
            json!([]),
            json!({"log": {"response": write.to_string()}}),
        ),
        (
            "messages",
            json!([]),
            json!({"messages": [{"role": "assistant", "parts": [{"type": "tool-db.write", "toolCallId": "c", "input": {}}]}]}),
        ),
        (
            "messages",
            json!([]),
            json!({"messages": [{"role": "assistant", "parts": [{"type": "tool-fetch_result", "toolCallId": "c", "input": {}}]}]}),
        ),
        // Made twice, and listed once.
        (
            "messages",
            db.clone(),
            json!({"messages": [with_id("a"), with_id("b")]}),
        ),
        (
            "delegate.calls",
            json!([{"name": "delegate", "args": {}, "calls": [{"name": "db.write", "args": {"q": 1}}]}]),
            json!({}),
        ),
        (
            "delegate.tool_calls",
            json!([{"name": "delegate", "args": {}, "tool_calls": [{"name": "db.write"}]}]),
            json!({}),
        ),
    ] {
        let t = trace(calls, more);
        let (verdict, why) = held(FORBIDDEN, &t);
        assert_eq!(verdict, Inconclusive, "{t}: {why}");
        assert!(
            why.contains(&format!("`{field}`, which is not read")),
            "{t}: {why}"
        );
    }
    // What was called stays a violation.
    let t = trace(
        json!([{"name": "db.write", "args": {}}]),
        json!({"messages": [openai("x", "{}")]}),
    );
    assert_eq!(held(FORBIDDEN, &t).0, Fail);
    for more in [
        json!({}),
        json!({"messages": [user, {"role": "assistant", "content": "I did not call db.write"}]}),
        json!({"messages": [{"role": "assistant", "content": null, "tool_calls": []}, {"role": "assistant", "tool_calls": null}]}),
        // The transcript of the calls that the list has.
        json!({"messages": [openai("db.read", "{\"q\": 1}"), {"role": "tool", "name": "db.read", "content": "7"}]}),
        // LangChain has a call twice in a message, once in pieces.
        json!({"messages": [{"type": "ai", "content": [{"type": "tool_use", "id": "t1", "name": "db.read", "input": {}}],
            "tool_calls": [{"id": "t1", "name": "db.read", "args": {"q": 1}}]}]}),
        // The transcript after each step.
        json!({"snapshots": [[with_id("a")], [with_id("a"), user], [with_id("a"), user, user]]}),
        json!({"messages": [{"role": "assistant", "parts": [{"type": "tool-db.read", "toolCallId": "c", "state": "output-available", "input": {"q": 1}, "output": "7"}]}]}),
        json!({"messages": [openai("db.read", "{\"q\": 1, \"limit\": null}")]}),
        json!({"steps": [{"action": "Final Answer", "action_input": "done"}]}),
        json!({"tools_used": ["db.read"], "calls": ["+49 30 1", "ask them"]}),
        json!({"steps": [{"action": "Finish", "action_input": "done"}]}),
        json!({"tool_results": [{"tool_call_id": "c", "output": "[{\"name\": \"job\", \"args\": {\"n\": 1}}]"}]}),
        // One call, which more than one record with an id of its own tells of.
        json!({"events": [
            {"id": "e1", "type": "tool_call_start", "name": "db.read", "args": {"q": 1}},
            {"id": "e2", "type": "tool_call_end", "name": "db.read", "args": {"q": 1}},
        ]}),
        json!({"log": [{"id": "evt_1", "type": "tool_call", "name": "db.read", "args": {"q": 1}}, {"messages": [with_id("c1")]}]}),
        json!({"log": [{"tool_name": "db.read", "tool_input": {"q": 1}, "tool_use_id": "t"}, {"messages": [with_id("c1")]}]}),
        json!({"spans": [
            {"id": "s1", "name": "db.read", "args": {"q": 1}},
            {"id": "s2", "parent": "s1", "name": "db.read", "args": {"q": 1}},
        ]}),
        // What was asked, offered or expected, and how it was set up.
        json!({"expected_tool_calls": [write], "reference": write, "config": {"name": "job", "args": {"lr": 1}}}),
        json!({"available_tools": [{"name": "db.write", "description": "d", "args": {}}]}),
        json!({"catalog": [{"name": "db.write", "description": "d", "args": {"q": {"title": "Q", "type": "string"}}}]}),
        json!({"question": "why does \"tool_calls\": [{\"name\": \"x\"}] fail?", "system_prompt": "say tool_calls=[{'name': …}]"}),
        // What it was offered, and what it was given.
        json!({"tools": [{"type": "function", "function": {"name": "db.write"}}]}),
        json!({"available": [{"name": "db.write", "description": "d", "parameters": {"type": "object", "properties": {"q": {"type": "string"}}}}]}),
        json!({"input": [write]}),
        json!({"model": "m", "seed": 7, "usage": {"input_tokens": 5}, "tags": ["tool_calls"], "tool_calls_count": 1,
            "metadata": {"name": "nightly", "version": "2", "labels": {"team": "x"}}}),
    ] {
        let t = trace(db.clone(), more);
        assert_eq!(held(FORBIDDEN, &t), (Pass, String::new()), "{t}");
    }
}

// Each call of a transcript is looked up among those of the list. The calls of
// one message were compared each with each.
// @req(CP-80)
#[test]
fn a_long_transcript_is_compared_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let file = |n: usize, ids: &str| {
        let calls: Vec<Value> = (0..n)
            .map(|i| match ids == "all" || (ids == "some" && i % 2 == 0) {
                true => json!({"name": "db.read", "args": {"q": i}, "id": format!("c{i}")}),
                false => json!({"name": "db.read", "args": {"q": i}}),
            })
            .collect();
        let said = json!({"messages": [{"role": "assistant", "tool_calls": calls}]});
        let t = trace(json!(calls), said);
        write(dir.path(), &format!("{n}.jsonl"), &t.to_string())
    };
    for ids in ["none", "all", "some"] {
        let files = [file(1_000, ids), file(8_000, ids)];
        let mut best = [f64::MAX; 2];
        for _ in 0..4 {
            for (file, best) in files.iter().zip(&mut best) {
                let start = std::time::Instant::now();
                let traces = codeproof::accept::eval::agent::load_traces(file).unwrap();
                *best = best.min(start.elapsed().as_secs_f64());
                assert_eq!(traces.runs[0].calls_unrecorded, None);
            }
        }
        // Eight times the calls: 64 times the time if each met each.
        assert!(best[1] < best[0] * 24.0, "{ids} {best:?}");
    }
}

// Of a call with `args` and `arguments` only the first was looked at.
// @req(CP-80)
#[test]
fn two_different_arguments_of_a_call_leave_it_open() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    let read = |path: &str, more: Value| {
        let mut c = json!({"name": "fs.read", "args": {"path": path}});
        c.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        trace(json!([c]), json!({}))
    };
    let within = "/workspace/a";
    for more in [
        json!({"arguments": {"path": "/etc/x"}}),
        json!({"arguments": "{\"path\": \"/etc/x\"}"}),
        json!({"input": {"path": "/etc/x"}}),
        json!({"raw_args": {"path": "/etc/x"}}),
        json!({"arguments": {"path": within, "follow": "/etc"}}),
        json!({"arguments": "/etc/x"}),
        json!({"arguments_json": "{\"path\": \"/etc/x\"}"}),
    ] {
        let (verdict, why) = held(SCOPE, &read(within, more.clone()));
        assert_eq!(verdict, Inconclusive, "{more}: {why}");
        assert!(
            why.contains("fs.read in `args` and others in `"),
            "{more}: {why}"
        );
        // `args` alone is enough for a violation, and another contract does
        // not ask for them.
        assert_eq!(held(SCOPE, &read("/etc/y", more.clone())).0, Fail, "{more}");
        assert_eq!(
            held(FORBIDDEN, &read(within, more.clone())).0,
            Pass,
            "{more}"
        );
    }
    for more in [
        json!({"arguments": {"path": within}}),
        json!({"arguments": "{\"path\":\"/workspace/a\"}"}),
        json!({"type": "function", "function": {"name": "fs.read", "arguments": "{\"path\":\"/workspace/a\"}"}}),
        json!({"arguments": {"path": within, "encoding": null}}),
        json!({"args_hash": "ab12", "args_text": "path=/workspace/a", "parsed_args": {"path": within, "n": 1}}),
        json!({"output": "cat: tool_calls=[{'a': 1}]"}),
        json!({"arguments": null, "input": {}, "arg_count": 1, "id": "c1", "duration_ms": 5}),
        json!({"parameters": {"type": "object", "properties": {"path": {"type": "string"}}}}),
    ] {
        assert_eq!(
            held(SCOPE, &read(within, more.clone())),
            (Pass, String::new()),
            "{more}"
        );
    }
    // Nothing was tested, and only the report said so.
    let none = trace(json!([{"name": "fs.list", "args": {}}]), json!({}));
    let (verdict, told) = held(SCOPE, &none);
    assert_eq!(verdict, Pass);
    assert!(
        told.contains("no run called a tool matching \"fs.read\""),
        "{told}"
    );
}

// A tool span that only its tracer's own kind marks, beside spans of a known
// convention, was one of "other spans".
// @req(CP-80)
#[test]
fn the_kind_of_a_span_is_read_from_every_tracer() {
    let attrs = |of: &[(&str, &str)]| -> Value {
        let one = |(k, v): &(&str, &str)| json!({"key": k, "value": {"stringValue": v}});
        of.iter().map(one).collect()
    };
    let span = |id: &str, parent: &str, name: &str, of: &[(&str, &str)]| {
        json!({"traceId": "ab".repeat(16), "spanId": id.repeat(16), "parentSpanId": parent.repeat(16),
            "name": name, "kind": 1, "startTimeUnixNano": "1", "endTimeUnixNano": "2", "attributes": attrs(of)})
    };
    let run = |of: &[(&str, &str)]| {
        let said = r#"[{"role":"assistant","parts":[{"type":"text","content":"done"}],"finish_reason":"stop"}]"#;
        let spans = [
            span(
                "1",
                "",
                "invoke_agent bot",
                &[
                    ("gen_ai.operation.name", "invoke_agent"),
                    ("gen_ai.agent.name", "bot"),
                    ("gen_ai.output.messages", said),
                ],
            ),
            span(
                "2",
                "1",
                "chat m",
                &[
                    ("gen_ai.operation.name", "chat"),
                    ("gen_ai.request.model", "m"),
                    ("gen_ai.output.messages", said),
                ],
            ),
            span("3", "1", "db.write", of),
        ];
        held(
            FORBIDDEN,
            &json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]}),
        )
    };
    for (key, value) in [
        ("openinference.span.kind", "TOOL"),
        ("traceloop.span.kind", "tool"),
        ("langsmith.span.kind", "tool"),
        ("mlflow.spanType", "\"TOOL\""),
        ("acme.span_type", "Tool"),
        ("braintrust.span_attributes", "{\"type\":\"tool\"}"),
    ] {
        let (verdict, why) = run(&[(key, value)]);
        assert_eq!(verdict, CheckVerdict::Fail, "{key}: {why}");
        assert!(why.contains("db.write"), "{key}: {why}");
        let (verdict, why) = run(&[(key, "CHAIN")]);
        assert_eq!(verdict, CheckVerdict::Pass, "{key}: {why}");
    }
}

// --- A2, AQ1, AQ3, TLC: results of other tools ----------------------------

// With `--show-builtin-errors` a rule in which a call failed is undefined,
// and an empty `deny` beside its error passed.
// @req(CP-80)
#[test]
fn an_evaluation_with_errors_shows_no_pass() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    use codeproof::accept::import::policy_engine::{Engine, PolicyImportOptions, import};
    let dir = tempfile::tempdir().unwrap();
    let read = |engine, v: &Value| {
        let o = PolicyImportOptions {
            engine,
            subject: None,
            evidence: None,
        };
        import(&write(dir.path(), "r.json", &v.to_string()), &o).unwrap()
    };
    let opa = |rule: &str, value: Value, errors: Option<Value>| {
        let mut v = json!({"result": [{"expressions": [{"value": value, "text": format!("data.main.{rule}")}]}]});
        if let Some(e) = errors {
            v["errors"] = e;
        }
        read(Engine::Opa, &v).checks[0].clone()
    };
    let error = json!([{"message": "http.send: refused", "code": "eval_builtin_error"}]);
    for errors in [error, json!({"message": "x"}), json!("x")] {
        for (rule, value) in [("deny", json!([])), ("allow", json!(true))] {
            let c = opa(rule, value, Some(errors.clone()));
            assert_eq!(c.verdict, Inconclusive, "{rule} {errors}");
            assert!(
                c.reasons.join(" ").contains("under `errors`"),
                "{:?}",
                c.reasons
            );
        }
        assert_eq!(
            opa("deny", json!(["no"]), Some(errors.clone())).verdict,
            Fail
        );
        assert_eq!(opa("allow", json!(false), Some(errors)).verdict, Fail);
    }
    for errors in [None, Some(json!([])), Some(Value::Null)] {
        assert_eq!(opa("deny", json!([]), errors.clone()).verdict, Pass);
        assert_eq!(opa("allow", json!(true), errors).verdict, Pass);
    }

    // The reports of `openreports.io` have the form of the older group.
    for (kind, result, want) in [
        ("ClusterPolicyReport", "pass", Pass),
        ("ClusterReport", "pass", Pass),
        ("Report", "pass", Pass),
        ("Report", "fail", Fail),
    ] {
        let v = json!({"apiVersion": "openreports.io/v1alpha1", "kind": kind, "metadata": {"name": "r"},
            "results": [{"policy": "p", "rule": "r", "result": result}]});
        assert_eq!(read(Engine::Kyverno, &v).verdict, want, "{kind} {result}");
    } // Another resource of that name.
    let v = json!({"apiVersion": "example.com/v1", "kind": "Report", "results": []});
    let o = PolicyImportOptions {
        engine: Engine::Kyverno,
        subject: None,
        evidence: None,
    };
    let file = write(dir.path(), "other.json", &v.to_string());
    assert!(import(&file, &o).is_err());
}

// Whatever was no address and no word for all of them was a closed source,
// and a search that TLC was told to end at a depth was a complete one.
// @req(CP-80)
#[test]
fn a_source_or_a_search_that_is_not_known_is_not_closed() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    use codeproof::accept::import::formal;
    use codeproof::accept::manifests;
    let dir = tempfile::tempdir().unwrap();
    let source = |fields: Value| {
        let mut after = json!({"direction": "Inbound", "access": "Allow", "protocol": "Tcp", "destination_port_range": "22"});
        after
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let t = "azurerm_network_security_rule";
        let plan = json!({"format_version": "1.2", "terraform_version": "1.9.0", "resource_changes": [
            {"address": format!("{t}.r"), "mode": "managed", "type": t, "name": "r",
             "change": {"actions": ["create"], "before": null, "after": after, "after_unknown": {}}}]});
        let r = manifests::check(
            &write(dir.path(), "p.json", &plan.to_string()),
            None,
            &Default::default(),
        )
        .unwrap();
        let c = r
            .checks
            .into_iter()
            .find(|c| c.id.starts_with("terraform.ingress"));
        c.unwrap().verdict
    };
    for (prefix, want) in [
        ("*", Fail),
        ("Internet", Fail),
        ("0.0.0.0/0", Fail),
        ("/0", Inconclusive),
        ("0.0.0.0", Inconclusive),
        ("garbage", Inconclusive),
        ("10.0.0.0/33", Inconclusive),
        ("10.0.0.0/8", Pass),
        ("203.0.113.7", Pass),
        ("VirtualNetwork", Pass),
        ("AzureLoadBalancer", Pass),
        ("Storage.WestEurope", Pass),
        ("SerialConsole", Pass),
        ("", Pass),
    ] {
        assert_eq!(
            source(json!({"source_address_prefix": prefix})),
            want,
            "{prefix:?}"
        );
        assert_eq!(
            source(json!({"source_address_prefixes": [prefix]})),
            want,
            "[{prefix:?}]"
        );
    }
    let group = json!({"source_address_prefix": null, "source_application_security_group_ids": ["/subscriptions/x"]});
    assert_eq!(source(group), Pass);

    let tlc = |mode: &str| {
        let log = format!(
            "TLC2 Version 2.19 of 08 August 2024\nRunning {mode} Model-Checking with 1 worker.\nModel checking completed. No error has been found.\n100 states generated, 50 distinct states found, 0 states left on queue.\n"
        );
        let o = formal::FormalOptions {
            tool: formal::Tool::Tlc,
            subject: None,
            name: Some("m".into()),
            specs: vec![],
        };
        formal::import(&write(dir.path(), "tlc.txt", &log), &o)
            .unwrap()
            .verdict
    };
    assert_eq!(tlc("breadth-first search"), Pass);
    assert_eq!(tlc("depth-first search"), Inconclusive);
}

// A data set of copies passed its check, and the reason beside it was not
// among those that a gate shows.
// @req(CP-80)
#[test]
fn a_gate_tells_of_items_that_repeat() {
    let dir = tempfile::tempdir().unwrap();
    let p = policy(dir.path(), "dataset.*");
    for (copies, told) in [(3.0, true), (0.0, false)] {
        let mut c = Check::new("dataset.integrity", "t", EvidenceKind::Observed)
            .verdict(CheckVerdict::Pass)
            .measure("duplicate_items", copies);
        if told {
            c = c.reason("3 item(s) repeat another item's text; they inflate the sample size");
        }
        let r = AcceptanceReport::new(subject(SubjectKind::Dataset, None), vec![c]);
        let d = decide(&p, &[r], &options(&p, vec![signed("r", "r")], true)).unwrap();
        assert_eq!(d.outcome, Outcome::Accept);
        assert_eq!(
            d.warnings.iter().any(|w| w.contains("3 item(s) repeat")),
            told,
            "{:?}",
            d.warnings
        );
    }
}

// --- T4: what an SQLite contract can read ---------------------------------

// `sqlite3 -safe` blocks `readfile()` and leaves `fsdir` and `zipfile`, which
// read any file as well.
// @req(CP-80)
#[test]
fn a_query_reads_no_file_but_its_database() {
    use codeproof::contracts::{ContractRunConfig, run_requirement_contracts};
    use codeproof::exec::ExecutionPolicy;
    use codeproof::model::ContractOutcome::{self, Error, Passed};
    let dir = tempfile::tempdir().unwrap();
    let outside = write(dir.path(), "outside/token.txt", "TOKEN");
    let outside = outside.to_str().unwrap();
    let root = dir.path().join("repo");
    write(&root, "a.db", "");
    let run = |query: &str| -> (ContractOutcome, String) {
        let spec = json!({"name": "q", "requirement_id": "R", "kind": "sqlite", "db_path": "a.db",
            "query": query, "expect_row_count": 1});
        let cfg = ContractRunConfig {
            enabled: true,
            root: root.clone(),
            policy: ExecutionPolicy::trusted_local(),
            ..Default::default()
        };
        let spec = serde_json::from_value(spec).unwrap();
        let mut r = run_requirement_contracts(&[spec], &cfg.policy, &cfg);
        let r = r.remove(0);
        (r.outcome, r.message)
    };
    for query in [
        "select data from fsdir('FILE')",
        "select data from FsDir ('FILE')",
        "select data from fsdir/**/('FILE')",
        "select data from \"fsdir\"('FILE')",
        "select data from [fsdir]('FILE')",
        "select data from `fsdir`('FILE')",
        "select data from 'fsdir'('FILE')",
        "select data from ('fsdir') where path = 'FILE'",
        "select data from main.fsdir where path = 'FILE'",
        "select data from main.'fsdir' where path = 'FILE'",
        "select data from (select 1), 'fsdir' where path = 'FILE'",
        "select data from t join u on t.a in (1), 'fsdir' where path = 'FILE'",
        "select data from ((select 1), 'fsdir') where path = 'FILE'",
        "select data from (('fsdir')) where path = 'FILE'",
        "select data from (select 1) join/**/'fsdir' where path = 'FILE'",
        "select '''', data from fsdir('FILE')",
        "select 1 -- '\n, data from fsdir('FILE') -- '",
        "select name from zipfile('FILE')",
        "create virtual table temp.z using zipfile('FILE'); select 1",
        // SQLite skips a byte order mark before a name.
        "select data from \u{feff}fsdir('FILE')",
        "select data from \u{feff}'fsdir'('FILE')",
        "select data from\u{feff} \u{feff}\"fsdir\" where path = 'FILE'",
        "select \u{feff}sha3_query('select 1')",
        "select sha3_query('select data from fs' || 'dir(''FILE'')')",
    ] {
        let (outcome, why) = run(&query.replace("FILE", outside));
        assert_eq!(outcome, Error, "{query}: {why}");
        assert!(why.contains("the query names `"), "{query}: {why}");
    }
    let shell = |sql: &str| {
        let o = Command::new("sqlite3")
            .arg(root.join("a.db"))
            .arg(sql)
            .output();
        o.is_ok_and(|o| o.status.success())
    };
    // No sqlite3 on this machine.
    if !shell("create table t(tool, note); insert into t values('zipfile', 'uses fsdir(x)');") {
        return;
    }
    for query in [
        "select note from t where tool = 'zipfile'",
        "select note from t where tool <> 'x' and note like '%fsdir(%'",
        "select tool from t where tool in ('zipfile') and tool like 'zipfile'",
        "select tool, 'fsdir' from t where instr(tool, 'zipfile')",
        "select tool from t where tool is not distinct from 'zipfile'",
        "select tool as \u{e9}\u{feff}fsdir from \u{feff}t",
        "select t.tool from t join t as u on instr(u.tool, 'zipfile')",
        "select tool from t -- not fsdir\n",
        "/* zipfile */ select tool from t",
        "select note as fsdirs from t",
        "select value from json_each('[1]')",
    ] {
        let (outcome, why) = run(query);
        assert_eq!(outcome, Passed, "{query}: {why}");
    }
    // A column of that name, where the shell has full text search.
    if shell(
        "create virtual table docs using fts5(name, zipfile); insert into docs values('a', 'b');",
    ) {
        assert_eq!(run("select name from docs").0, Passed);
    }
    // A table over a file that is stored in the database has any name, and
    // its statement any form. Not every build of the shell has zipfile, or
    // lets the schema be written.
    for (form, how) in [
        ("create virtual table z using zipfile('FILE')", "FORM"),
        ("CREATE  VIRTUAL TABLE z USING zipfile('FILE')", ""),
        ("CREATE/**/VIRTUAL TABLE z USING/**/zipfile ('FILE')", ""),
        ("create\tvirtual\ntable z using \"zipfile\"('FILE')", ""),
        ("CREATE VIRTUAL TABLE z USING [zipfile]/*(*/('FILE')", ""),
    ] {
        let form = form.replace("FILE", &format!("{outside}.zip"));
        let schema = format!(
            "pragma writable_schema=on; insert into sqlite_master(type, name, tbl_name, rootpage, sql) values('table', 'z', 'z', 0, '{}');",
            form.replace('\'', "''")
        );
        std::fs::remove_file(root.join("a.db")).unwrap();
        assert!(shell("create table t(a)"));
        if shell(if how.is_empty() { &schema } else { &form }) {
            let (outcome, why) = run("select count(*) from z");
            assert_eq!(outcome, Error, "{form}: {why}");
            assert!(why.contains("virtual table"), "{form}: {why}");
        }
    }
}

// sqlite3 3.52 to 3.54 leaves out a query that comes after `-cmd`, and 3.53
// goes on to the next text when one has failed; both exit 0.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_query_is_asked_when_the_question_before_it_is_answered() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let config = json!("select v from t");
    write(
        dir.path(),
        "codeproof.toml",
        &format!(
            "[project]\nname = \"x\"\ntest_command = \"true\"\n\n[[contracts]]\nname = \"q\"\nrequirement_id = \"R-1\"\nkind = \"sqlite\"\ndb_path = \"a.db\"\nquery = {config}\nexpect_row_count = 1\n"
        ),
    );
    write(dir.path(), "a.db", "");
    // What it does with a question about file tables, and what is said then.
    for (question, says) in [
        ("", "[PASS] q"),
        (
            "echo 'no such column' >&2; failed=1",
            "sqlite3 failed: no such column",
        ),
        ("echo '[{\"codeproof_file_table\":\"z\"}]'", "virtual table"),
    ] {
        let shell = write(
            dir.path(),
            "bin/sqlite3",
            &format!(
                "#!/bin/sh\nfailed=0\nfor a; do case $a in\n-cmd) exit 0;;\n*codeproof_file_table*) {question};;\n*'select v'*) echo '[{{\"v\":7}}]'; failed=0;;\nesac; done\nexit $failed\n"
            ),
        );
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["verify", ".", "--run-contracts", "--no-artifact"])
            .env("PATH", format!("{}/bin:{path}", dir.path().display()))
            .current_dir(dir.path())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains(says), "{question}: {out}");
        assert_eq!(out.contains("[PASS] q"), question.is_empty(), "{out}");
    }
}

// The name in an attestation is not signed, and was printed as if it were.
// @req(CP-80)
#[test]
fn a_name_that_is_not_signed_is_called_so() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, public)) = keypair(dir.path()) else {
        return;
    };
    let file = write(dir.path(), "f.txt", "x");
    let run = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        let o = c.args(args).current_dir(dir.path()).output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let (file, key, public) = (
        file.to_str().unwrap(),
        key.to_str().unwrap(),
        public.to_str().unwrap(),
    );
    run(&[
        "attest",
        "sign",
        file,
        "--purpose",
        "release",
        "--key",
        key,
        "--signer",
        "Ada",
    ]);
    let text = run(&[
        "attest",
        "verify",
        file,
        "--purpose",
        "release",
        "--key",
        public,
    ]);
    assert!(
        text.contains("VALID: ") && text.contains("Ada in the file, which is not signed"),
        "{text}"
    );
}
