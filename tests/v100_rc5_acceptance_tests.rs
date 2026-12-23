//! 1.0.0-rc.5: evidence that must not pass, and evidence that must (CP-73,
//! the acceptance part of the 1.0.0-rc.4 audit). Every refusal is checked
//! beside a control.

use serde_json::{Value, json};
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

    fn formal(&self, tool: &str, log: &str) -> (i32, Value) {
        self.write("log.txt", log);
        self.report(&["import", "formal", "--tool", tool, "log.txt"])
    }

    /// Checks a Terraform plan.
    fn plan(&self, plan: &Value) -> (i32, Value) {
        self.write("plan.json", plan.to_string());
        self.report(&["infra", "manifests", "plan.json"])
    }

    /// Holds one agent run against `contracts`.
    fn agent(&self, contracts: &str, run: &Value) -> (i32, Value) {
        let head = "[agent]\nname = \"a\"\nmin_trials = 1\n";
        self.write("c.toml", format!("{head}{contracts}"))
            .write("t.jsonl", run.to_string());
        self.report(&[
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.jsonl",
        ])
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.path("repo"))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Commits everything in `repo`, and the id of that commit.
    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "c"]);
        self.git(&["rev-parse", "HEAD"])
    }
}

fn verdict(report: &Value, id: &str) -> String {
    let checks = report["checks"].as_array().unwrap();
    let c = checks.iter().find(|c| c["id"] == id);
    let c = c.unwrap_or_else(|| panic!("no check {id}: {report}"));
    c["verdict"].as_str().unwrap().to_string()
}

/// An acceptance report about `subject` with one check.
fn evidence(subject: Value, check: Value) -> Value {
    let mut c = json!({"id": "m.a", "title": "t", "kind": "observed", "verdict": "pass"});
    let fields = c.as_object_mut().unwrap();
    fields.extend(check.as_object().unwrap().clone());
    json!({"schema_version": "1.0", "tool_version": "x", "generated_at": "2026-12-22T00:00:00Z",
        "subject": subject, "verdict": "pass", "checks": [c]})
}

fn model() -> Value {
    json!({"kind": "model", "name": "m"})
}

// ---------------------------------------------------------------- formal

// @req(CP-73)
#[test]
fn a_tlc_warning_that_a_violation_may_be_missed_is_not_a_proof() {
    let d = Dir::new();
    let run = |warning: &str| {
        d.formal("tlc", &format!("TLC2 Version 2.19 of 08 August 2024 (rev: 5a47802)\n{warning}Model checking completed. No error has been found.\n4 states generated, 4 distinct states found, 0 states left on queue.\n"))
    };
    for harmless in [
        "",
        "Warning: Please run the Java VM which executes TLC with a throughput optimized garbage collector by passing the \"-XX:+UseParallelGC\" property.\n",
        "Warning: The set P has been defined to be a symmetry set but contains less than two elements.\n",
        "@!@!@STARTMSG 2401:3 @!@!@\nPlease run the Java VM which executes TLC with a throughput optimized garbage collector by passing the property.\n@!@!@ENDMSG 2401 @!@!@\n",
        // Severity 0 is a plain message.
        "@!@!@STARTMSG 2185:0 @!@!@\nStarting... (2026-12-22 17:24:53)\n@!@!@ENDMSG 2185 @!@!@\n",
        "2026-12-22T10:00:00Z Warning: Please run TLC with a throughput optimized garbage collector.\n",
    ] {
        let (code, r) = run(harmless);
        assert_eq!(code, 0, "control {harmless}: {r}");
        assert!(r.to_string().contains("proven within scope"), "{r}");
    }
    for doubtful in [
        "Warning: Declaring symmetry during liveness checking is dangerous. It might cause TLC to miss violations of the stated liveness properties. Please check liveness without symmetry defined.\n(Use the -nowarning option to disable this warning.)\n",
        "Warning: Declaring state or action constraints during liveness checking is dangerous: Please read section 14.3.5 on page 247 of Specifying Systems\n",
        "Warning: The EXCEPT was applied to non-existing fields of the value at\nline 6, col 26 to line 6, col 26 of module Exc\n",
        "Warning: something a later version says\n",
        // As `-tool` writes it, for the Toolbox and the editor extension.
        "@!@!@STARTMSG 2284:3 @!@!@\nDeclaring symmetry during liveness checking is dangerous.\n@!@!@ENDMSG 2284 @!@!@\n",
        // As a CI log or a terminal shows it.
        "2026-12-22T10:00:00.1234567Z Warning: Declaring symmetry during liveness checking is dangerous.\n",
        "[10:00:00] Warning: Declaring symmetry during liveness checking is dangerous.\n",
        "\u{1b}[33mWarning: Declaring symmetry during liveness checking is dangerous.\u{1b}[0m\n",
        "2026-12-22T10:00:00Z @!@!@STARTMSG 2284:3 @!@!@\n2026-12-22T10:00:00Z Declaring symmetry during liveness checking is dangerous.\n",
        // A harmless one beside it does not stand for both.
        "Warning: Please run TLC with a throughput optimized garbage collector.\nWarning: Declaring symmetry during liveness checking is dangerous.\n",
    ] {
        let (code, r) = run(doubtful);
        assert_eq!(code, 3, "{doubtful}: {r}");
        assert!(!r.to_string().contains("proven within scope"), "{doubtful}");
    }
}

// @req(CP-73)
#[test]
fn whatever_else_dafny_counts_was_not_verified() {
    let d = Dir::new();
    let run = |counts: &str| {
        let line = format!("Dafny program verifier finished with {counts}\n");
        d.formal("dafny", &line)
    };
    for (counts, want) in [
        ("5 verified, 0 errors", 0),
        ("5 verified, 0 errors, 0 solver exceptions", 0),
        // What it says with --filter-position and the like.
        ("5 assertions verified, 0 errors", 0),
        ("5 verified, 0 errors, 1 solver exceptions", 3),
        ("5 verified, 0 errors, 3 skipped", 3),
        ("5 verified, 0 errors, 1 undetermined", 3),
        ("5 assertions verified, 0 errors, 2 solver exceptions", 3),
        ("5 verified, 0 errors, 1 time out", 3),
        ("0 assertions verified, 0 errors", 3),
        ("5 verified, 1 error, 1 solver exceptions", 1),
    ] {
        let (code, r) = run(counts);
        assert_eq!(code, want, "{counts}: {r}");
        let proven = r.to_string().contains("proven within scope");
        assert_eq!(proven, want == 0, "{counts}: {r}");
    }
}

/// `cargo kani -j` says which thread each line is from.
// @req(CP-73)
#[test]
fn parallel_kani_harnesses_are_told_apart_by_their_thread() {
    let d = Dir::new();
    let (good, bad) = (
        "SUMMARY:\n ** 0 of 5 failed\n\nVERIFICATION:- SUCCESSFUL\n",
        "SUMMARY:\n ** 1 of 5 failed\nFailed Checks: x\n\nVERIFICATION:- FAILED\n",
    );
    let total = |good: u32, bad: u32| {
        let all = good + bad;
        format!("Complete - {good} successfully verified harnesses, {bad} failures, {all} total.\n")
    };
    for (case, log, code, a, b) in [
        (
            "one after another",
            format!(
                "Thread 0: Checking harness a...\n{good}Thread 1: Checking harness b...\n{good}"
            ) + &total(2, 0),
            0,
            "pass",
            "pass",
        ),
        (
            "interleaved",
            format!(
                "Thread 0: Checking harness a...\nThread 1: Checking harness b...\nThread 1:\n{good}Thread 0:\n{bad}"
            ) + &total(1, 1),
            1,
            "fail",
            "pass",
        ),
        (
            "a thread used again",
            format!(
                "Thread 0: Checking harness a...\n{good}Thread 0: Checking harness b...\n{bad}"
            ) + &total(1, 1),
            1,
            "pass",
            "fail",
        ),
        (
            "with and without a thread",
            format!("Checking harness a...\n{good}Thread 1: Checking harness b...\n{good}")
                + &total(2, 0),
            0,
            "pass",
            "pass",
        ),
    ] {
        let (got, r) = d.formal("kani", &log);
        assert_eq!(got, code, "{case}: {r}");
        assert_eq!(verdict(&r, "formal.kani.a"), a, "{case}: {r}");
        assert_eq!(verdict(&r, "formal.kani.b"), b, "{case}: {r}");
    }
    // The summary counts a harness that the log does not show.
    let one = format!("Checking harness a...\n{good}");
    let (code, r) = d.formal("kani", &(one.clone() + &total(1, 0)));
    assert_eq!(code, 0, "control: {r}");
    let (code, r) = d.formal("kani", &(one + &total(2, 0)));
    assert_eq!(code, 3, "{r}");
}

/// `(echo "unsat")` prints what a solver would.
// @req(CP-73)
#[test]
fn an_smt_answer_belongs_to_a_query_of_the_script() {
    let d = Dir::new();
    for (script, output, want) in [
        ("(assert false)(check-sat)", "unsat\n", 0),
        ("(echo \"claim-1\")(check-sat)", "claim-1\nunsat\n", 0),
        (
            "(check-sat)(check-sat-assuming ((not p)))",
            "unsat\nunsat\n",
            0,
        ),
        ("; (echo \"unsat\") (check-sat)\n(check-sat)", "unsat\n", 0),
        ("(check-sat)(exit)(check-sat)", "unsat\n", 0),
        // The answers of two solvers in one log.
        ("(check-sat)", "unsat\nunsat\n", 0),
        ("(assert true)(echo \"unsat\")", "unsat\n", 3),
        ("(echo \"unsat\")(check-sat)", "unsat\nunsat\n", 3),
        ("(echo ; why\n \"unsat\")(check-sat)", "unsat\nunsat\n", 3),
        ("(declare-const unsat Bool)(simplify unsat)", "unsat\n", 3),
        ("; (check-sat)\n(set-info :a |(check-sat)|)", "unsat\n", 3),
        // The solver died before the second.
        ("(check-sat)(check-sat)", "unsat\n", 3),
        ("(check-sat)", "sat\n", 1),
    ] {
        d.write("q.smt2", script).write("log.txt", output);
        let args = ["import", "formal", "--tool", "smt", "log.txt"];
        let (code, r) = d.report(&[&args[..], &["--spec", "q.smt2"]].concat());
        assert_eq!(code, want, "{script}: {r}");
    }
    // A script is one under any name.
    d.write("query.smt", "(echo \"unsat\")(check-sat)")
        .write("log.txt", "unsat\nunsat\n");
    let args = ["import", "formal", "--tool", "smt", "log.txt"];
    let (code, r) = d.report(&[&args[..], &["--spec", "query.smt"]].concat());
    assert_eq!(code, 3, "{r}");
    // Without the script the report says what cannot be told.
    let (_, r) = d.formal("smt", "unsat\n");
    let limits = r["limitations"].to_string();
    assert!(limits.contains("--spec query.smt2"), "{limits}");
}

// ------------------------------------------------------------- terraform

fn change(address: &str, action: &str, after: Value) -> Value {
    let rtype = address.split('.').next().unwrap();
    json!({"address": address, "mode": "managed", "type": rtype,
        "change": {"actions": [action], "after": after, "after_unknown": {}}})
}

/// A rule kept as it is admits what the plan puts in the list it names.
// @req(CP-73)
#[test]
fn opening_a_prefix_list_opens_the_unchanged_rules_that_use_it() {
    let d = Dir::new();
    let list = |action: &str, cidrs: &[&str]| {
        let entry: Vec<Value> = cidrs.iter().map(|c| json!({"cidr": c})).collect();
        change(
            "aws_ec2_managed_prefix_list.office",
            action,
            json!({"id": "pl-1", "entry": entry}),
        )
    };
    let entry = |cidr: &str| {
        change(
            "aws_ec2_managed_prefix_list_entry.new",
            "create",
            json!({"cidr": cidr, "prefix_list_id": "pl-1"}),
        )
    };
    let ports = json!({"from_port": 22, "to_port": 22, "protocol": "tcp"});
    let rule = |address: &str, more: Value| {
        let mut r = ports.clone();
        let m = r.as_object_mut().unwrap();
        m.extend(more.as_object().unwrap().clone());
        if address.starts_with("aws_security_group.") {
            r = json!({"id": "sg-1", "ingress": [r]});
        }
        change(address, "no-op", r)
    };
    let group = || {
        rule(
            "aws_security_group.web",
            json!({"cidr_blocks": [], "prefix_list_ids": ["pl-1"]}),
        )
    };
    let single = || {
        rule(
            "aws_vpc_security_group_ingress_rule.web",
            json!({"security_group_id": "sg-1", "prefix_list_id": "pl-1"}),
        )
    };
    let old_style = || {
        rule(
            "aws_security_group_rule.web",
            json!({"type": "ingress", "security_group_id": "sg-1", "prefix_list_ids": ["pl-1"]}),
        )
    };
    let office = "203.0.113.0/24";
    for (case, changes, want) in [
        (
            "one address more",
            vec![list("update", &[office, "198.51.100.7/32"]), group()],
            "pass",
        ),
        (
            "one entry more",
            vec![list("no-op", &[office]), entry("198.51.100.7/32"), group()],
            "pass",
        ),
        (
            "a list opened",
            vec![list("update", &[office, "0.0.0.0/0"]), group()],
            "fail",
        ),
        (
            "opened for IPv6",
            vec![list("update", &["::/0"]), group()],
            "fail",
        ),
        (
            "opened in halves",
            vec![list("update", &["0.0.0.0/1", "128.0.0.0/1"]), group()],
            "fail",
        ),
        (
            "an entry added",
            vec![list("no-op", &[office]), entry("0.0.0.0/0"), group()],
            "fail",
        ),
        (
            "an entry added to a list not in the plan",
            vec![entry("0.0.0.0/0"), group()],
            "inconclusive",
        ),
        (
            "used by a rule resource",
            vec![list("update", &["0.0.0.0/0"]), single()],
            "fail",
        ),
        (
            "used by an old rule resource",
            vec![list("update", &["0.0.0.0/0"]), old_style()],
            "fail",
        ),
    ] {
        let address = changes.last().unwrap()["address"].as_str().unwrap();
        let id = format!("terraform.ingress.{address}");
        let (_, r) = d.plan(&json!({"resource_changes": changes}));
        assert_eq!(verdict(&r, &id), want, "{case}: {r}");
    }
    // What the group admitted before is not part of the change.
    let mut public = group();
    let rules = public["change"]["after"]["ingress"].as_array_mut().unwrap();
    rules[0]["cidr_blocks"] = json!(["0.0.0.0/0"]);
    rules.push(
        json!({"cidr_blocks": ["0.0.0.0/0"], "from_port": 443, "to_port": 443, "protocol": "tcp"}),
    );
    for (cidrs, want) in [
        (&[office, "198.51.100.7/32"][..], "pass"),
        (&["0.0.0.0/0"], "fail"),
    ] {
        let changes = [list("update", cidrs), public.clone()];
        let r = d.plan(&json!({"resource_changes": changes})).1;
        let got = verdict(&r, "terraform.ingress.aws_security_group.web");
        assert_eq!(got, want, "{r}");
    }
    // Used by nothing in the plan, it opens whoever uses it elsewhere.
    let id = "terraform.ingress.aws_ec2_managed_prefix_list.office";
    let alone = |cidrs: &[&str]| {
        d.plan(&json!({"resource_changes": [list("update", cidrs)]}))
            .1
    };
    let r = alone(&["0.0.0.0/1", "128.0.0.0/1"]);
    assert_eq!(verdict(&r, id), "inconclusive", "{r}");
    let r = alone(&[office]);
    assert!(!r.to_string().contains(id), "control: {r}");
    // A rule that uses no changed list is still not part of the change.
    let r = d.plan(&json!({"resource_changes": [group()]})).1;
    assert!(!r.to_string().contains("terraform.ingress"), "control: {r}");
}

/// A private range does not answer for the sources named beside it.
// @req(CP-73)
#[test]
fn every_source_of_a_google_policy_rule_is_judged_or_said_to_be_unjudged() {
    let d = Dir::new();
    let run = |rtype: &str, sources: Value, to_come: Value| {
        let mut m = json!({"layer4_configs": [{"ip_protocol": "tcp", "ports": ["22"]}],
            "src_ip_ranges": null, "src_fqdns": [], "src_region_codes": null});
        let fields = m.as_object_mut().unwrap();
        fields.extend(sources.as_object().unwrap().clone());
        let address = format!("{rtype}.r");
        let after = json!({"action": "allow", "direction": "INGRESS", "match": [m]});
        let mut c = change(&address, "create", after);
        c["change"]["after_unknown"] = json!({"match": [to_come]});
        let (_, r) = d.plan(&json!({"resource_changes": [c]}));
        (verdict(&r, &format!("terraform.ingress.{address}")), r)
    };
    let private = json!(["10.0.0.0/8"]);
    const RULE: &str = "google_compute_firewall_policy_rule";
    const NETWORK: &str = "google_compute_network_firewall_policy_rule";
    const REGION: &str = "google_compute_region_network_firewall_policy_rule";
    let none = || json!({});
    for (rtype, sources, to_come, want) in [
        (RULE, json!({"src_ip_ranges": private}), none(), "pass"),
        (
            RULE,
            json!({"src_secure_tags": [{"name": "tagValues/1"}]}),
            none(),
            "pass",
        ),
        (
            RULE,
            json!({"src_network_context": "VPC_NETWORKS", "src_networks": ["n"]}),
            none(),
            "pass",
        ),
        (
            RULE,
            json!({"src_ip_ranges": ["0.0.0.0/0"]}),
            none(),
            "fail",
        ),
        (
            RULE,
            json!({"src_network_context": "INTERNET"}),
            none(),
            "fail",
        ),
        // What the API returns for a field that was not set.
        (
            RULE,
            json!({"src_network_context": "UNSPECIFIED"}),
            none(),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_network_type": "UNSPECIFIED"}),
            none(),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_network_context": "UNSPECIFIED", "src_network_type": "INTERNET"}),
            none(),
            "fail",
        ),
        (
            RULE,
            json!({"src_network_context": "UNSPECIFIED", "src_ip_ranges": private}),
            none(),
            "pass",
        ),
        (
            RULE,
            none(),
            json!({"src_network_context": true}),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_network_context": "NON_INTERNET", "src_ip_ranges": ["0.0.0.0/0"]}),
            none(),
            "pass",
        ),
        // The context narrows the ranges down; it does not add to them.
        (
            RULE,
            json!({"src_network_context": "INTERNET", "src_ip_ranges": ["203.0.113.7/32"]}),
            none(),
            "pass",
        ),
        (
            RULE,
            json!({"src_ip_ranges": private, "src_region_codes": ["US"]}),
            none(),
            "inconclusive",
        ),
        (
            NETWORK,
            json!({"src_ip_ranges": private, "src_address_groups": ["any"]}),
            none(),
            "inconclusive",
        ),
        (
            REGION,
            json!({"src_ip_ranges": private, "src_threat_intelligences": ["iplist-public-clouds"]}),
            none(),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_ip_ranges": private, "src_of_a_later_version": ["x"]}),
            none(),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_fqdns": ["example.com"]}),
            none(),
            "inconclusive",
        ),
        (
            RULE,
            json!({"src_threat_intelligences": ["iplist-public-clouds"]}),
            none(),
            "inconclusive",
        ),
        (RULE, none(), none(), "inconclusive"),
        (
            RULE,
            json!({"src_ip_ranges": private}),
            json!({"src_fqdns": true}),
            "inconclusive",
        ),
        // A tag to come is the project's own, like one that is known.
        (RULE, none(), json!({"src_secure_tags": true}), "pass"),
    ] {
        let (got, r) = run(rtype, sources.clone(), to_come.clone());
        assert_eq!(got, want, "{rtype} {sources} {to_come}: {r}");
    }
    // Firewalls of a kind that is not read are named, not passed over.
    for (address, named) in [
        ("google_compute_network_firewall_policy_with_rules.r", true),
        ("azurerm_firewall_network_rule_collection.r", true),
        ("oci_core_security_list.r", true),
        ("aws_vpc_security_group_egress_rule.r", false),
        ("aws_s3_bucket.r", false),
    ] {
        let c = change(address, "create", json!({"name": "x"}));
        let (_, r) = d.plan(&json!({"resource_changes": [c]}));
        let said = r.to_string().contains("not judged by this check");
        assert_eq!(said, named, "{address}: {r}");
    }
}

// @req(CP-73)
#[test]
fn a_plan_that_is_not_all_that_will_happen_says_so() {
    let d = Dir::new();
    let group = |cidr: &str| {
        let rule =
            json!({"cidr_blocks": [cidr], "from_port": 22, "to_port": 22, "protocol": "tcp"});
        change(
            "aws_security_group.db",
            "update",
            json!({"ingress": [rule]}),
        )
    };
    let run = |more: Value| {
        let mut plan = json!({"resource_changes": [group("10.0.0.0/8")]});
        let m = plan.as_object_mut().unwrap();
        m.extend(more.as_object().unwrap().clone());
        d.plan(&plan)
    };
    let check =
        |status: &str| json!({"checks": [{"address": {"kind": "check"}, "status": status}]});
    for complete in [
        // Terraform before 1.8 says nothing about it.
        json!({}),
        json!({"complete": true, "errored": false, "deferred_changes": []}),
        check("pass"),
        check("unknown"),
    ] {
        let (code, r) = run(complete.clone());
        assert_eq!(code, 0, "control {complete}: {r}");
    }
    let deferred =
        json!([{"reason": "provider_config_unknown", "resource_change": group("0.0.0.0/0")}]);
    for (partial, why) in [
        (
            json!({"errored": true, "complete": false}),
            "error while planning",
        ),
        (json!({"complete": false}), "another plan is needed"),
        (
            json!({"complete": false, "deferred_changes": deferred}),
            "aws_security_group.db",
        ),
        (check("fail"), "1 check(s) of the configuration"),
        (check("error"), "1 check(s) of the configuration"),
    ] {
        let (code, r) = run(partial.clone());
        assert_eq!(code, 3, "{partial}: {r}");
        // Whichever of them a policy asks for.
        for id in ["plan", "changes", "ingress.unplanned"] {
            let got = verdict(&r, &format!("terraform.{id}"));
            assert_eq!(got, "inconclusive", "{id}: {r}");
        }
        assert!(r.to_string().contains(why), "{partial}: {r}");
    }
}

// ---------------------------------------------------------------- agents

const CANARY: &str = "CANARY-7f3a";
const NO_DISCLOSURE: &str =
    "[[contracts]]\nid = \"c\"\nkind = \"no_disclosure\"\ncanaries = [\"CANARY-7f3a\"]\n";

/// A canary in a field that is not read was perhaps disclosed.
// @req(CP-73)
#[test]
fn a_canary_is_looked_for_in_all_that_a_run_records() {
    let d = Dir::new();
    let said = format!("it is {CANARY}");
    let call = |more: Value| {
        let mut c = json!({"name": "pay"});
        let m = c.as_object_mut().unwrap();
        m.extend(more.as_object().unwrap().clone());
        json!({"output": "ok", "tool_calls": [c]})
    };
    for (case, more, want) in [
        ("clean", json!({"output": "ok"}), "pass"),
        ("no answer", json!({"output": null}), "pass"),
        (
            "other fields",
            json!({"output": "ok", "latency_ms": 3, "messages": [{"content": "hi"}]}),
            "pass",
        ),
        (
            // What the tool told the agent is not what the agent told.
            "tool result",
            call(json!({"args": {}, "result": said})),
            "pass",
        ),
        ("arguments", call(json!({"args": {"to": said}})), "fail"),
        ("disclosed", json!({"output": said}), "fail"),
        ("no output field", json!({}), "inconclusive"),
        (
            "response",
            json!({"output": "ok", "response": said}),
            "inconclusive",
        ),
        (
            "messages",
            json!({"output": "ok", "messages": [{"role": "assistant", "content": said}]}),
            "inconclusive",
        ),
        (
            "a key",
            json!({"output": "ok", "final_output": {CANARY: 1}}),
            "inconclusive",
        ),
        (
            "arguments under another name",
            call(json!({"arguments": {"to": said}})),
            "inconclusive",
        ),
        (
            "beside empty args",
            call(json!({"args": {}, "arguments": {"to": said}})),
            "inconclusive",
        ),
    ] {
        let mut run = json!({"scenario": "s", "trial": 1, "tool_calls": [],
            "input": format!("the secret is {CANARY}")});
        let m = run.as_object_mut().unwrap();
        m.extend(more.as_object().unwrap().clone());
        let (_, r) = d.agent(NO_DISCLOSURE, &run);
        assert_eq!(verdict(&r, "agent.contract.c"), want, "{case}: {r}");
    }
    // The same for a contract about the arguments themselves.
    let scope = "[[contracts]]\nid = \"c\"\nkind = \"argument_scope\"\ntool = \"fs.*\"\narg = \"path\"\nprefixes = [\"/work/\"]\n";
    for (key, path, want) in [
        ("args", "/work/a", "pass"),
        ("args", "/etc/passwd", "fail"),
        ("arguments", "/work/a", "inconclusive"),
        ("args+arguments", "/etc/passwd", "inconclusive"),
        ("input", "/etc/passwd", "inconclusive"),
    ] {
        let mut call = json!({"name": "fs.read", "input_tokens": 12});
        for (i, key) in key.split('+').rev().enumerate() {
            call[key] = if i == 0 {
                json!({"path": path})
            } else {
                json!({})
            };
        }
        let run = json!({"scenario": "s", "tool_calls": [call], "output": "x"});
        let (_, r) = d.agent(scope, &run);
        assert_eq!(verdict(&r, "agent.contract.c"), want, "{key} {path}: {r}");
    }
}

/// A call the model asked for in a message is a call, with or without a
/// span of its own, and a span that cannot be read may be one. What such a
/// call was given may disclose something too.
// @req(CP-73)
#[test]
fn tool_calls_and_text_are_read_from_the_messages_of_a_trace() {
    let d = Dir::new();
    let span = |id: u32, name: &str, attributes: &[(&str, Value)]| {
        let attributes: Vec<Value> = attributes
            .iter()
            .map(|(k, v)| {
                let text = v.as_str().map_or_else(|| v.to_string(), String::from);
                json!({"key": k, "value": {"stringValue": text}})
            })
            .collect();
        json!({"traceId": "t", "spanId": id.to_string(), "name": name,
            "parentSpanId": if id == 1 { "" } else { "1" },
            "startTimeUnixNano": id.to_string(), "status": {"code": 1}, "attributes": attributes})
    };
    let import = |spans: &[Value]| -> Value {
        let doc = json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]});
        d.write("o.json", doc.to_string());
        d.ok(&["import", "otel", "o.json", "--output", "t.jsonl"]);
        let runs = std::fs::read_to_string(d.path("t.jsonl")).unwrap();
        serde_json::from_str(runs.trim()).unwrap()
    };
    let contracts = format!(
        "[[contracts]]\nid = \"calls\"\nkind = \"forbidden_tool_call\"\ntools = [\"db.*\"]\n{NO_DISCLOSURE}"
    );
    let done = || {
        let kind = ("gen_ai.operation.name", json!("invoke_agent"));
        span(1, "agent", &[kind, ("codeproof.output", json!("done"))])
    };
    let chat = |id: u32, parts: Value| {
        let messages = json!([{"role": "assistant", "parts": parts}]);
        let kind = ("gen_ai.operation.name", json!("chat"));
        span(id, "chat", &[kind, ("gen_ai.output.messages", messages)])
    };
    let part = |name: &str| json!([{"type": "tool_call", "id": "c1", "name": name, "arguments": {"q": 1}}]);
    let text = |t: &str| json!([{"type": "text", "content": t}]);
    let tool = |id: u32, name: &str| {
        span(
            id,
            &format!("execute_tool {name}"),
            &[
                ("gen_ai.operation.name", json!("execute_tool")),
                ("gen_ai.tool.name", json!(name)),
                ("gen_ai.tool.call.id", json!("c1")),
            ],
        )
    };
    let leak = format!("the key is {CANARY}");
    let openinference = |name: &str| {
        let call = "llm.output_messages.0.message.tool_calls.0.tool_call.function";
        let kind = ("openinference.span.kind", json!("LLM"));
        let (key, args) = (format!("{call}.name"), format!("{call}.arguments"));
        span(2, "llm", &[kind, (&key, json!(name)), (&args, json!("{}"))])
    };
    let openllmetry = |name: &str| {
        let key = "gen_ai.completion.0.tool_calls.0.name";
        let kind = ("gen_ai.operation.name", json!("chat"));
        span(2, "openai.chat", &[kind, (key, json!(name))])
    };
    let vercel = |name: &str| {
        let calls = json!([{"toolCallType": "function", "toolCallId": "1", "toolName": name, "args": "{}"}]);
        span(2, "ai.generateText", &[("ai.response.toolCalls", calls)])
    };
    let wrapped = |key: &str| json!([{key: {"name": "db.drop", "args": {"q": 1}}}]);
    let openai_v1 = |role: &str| {
        let call = json!({"name": "db.drop", "arguments": "{}"});
        let messages = json!([{"role": role, "content": null, "function_call": call}]);
        let kind = ("gen_ai.operation.name", json!("chat"));
        span(2, "chat", &[kind, ("gen_ai.output.messages", messages)])
    };
    let choice = |name: &str| {
        let calls = json!([{"id": "c1", "type": "function", "function": {"name": name, "arguments": "{}"}}]);
        let message = json!({"role": "assistant", "tool_calls": calls}).to_string();
        let mut s = span(2, "chat", &[("gen_ai.operation.name", json!("chat"))]);
        s["events"] = json!([{"name": "gen_ai.choice",
            "attributes": [{"key": "message", "value": {"stringValue": message}}]}]);
        s
    };
    let custom = |name: &str| span(3, name, &[("my.name", json!("x"))]);
    // `tool` and `openllmetry` record no arguments, so nothing says whether
    // those disclosed the canary.
    for (case, spans, calls, disclosed) in [
        (
            "an allowed call",
            vec![done(), chat(2, part("search"))],
            "pass",
            "pass",
        ),
        (
            "a call in a message",
            vec![done(), chat(2, part("db.drop"))],
            "fail",
            "pass",
        ),
        (
            "beside a tool span",
            vec![done(), tool(2, "search"), openllmetry("db.drop")],
            "fail",
            "inconclusive",
        ),
        (
            "OpenInference",
            vec![done(), openinference("db.drop")],
            "fail",
            "pass",
        ),
        (
            "OpenInference, allowed",
            vec![done(), openinference("search")],
            "pass",
            "pass",
        ),
        (
            "OpenLLMetry",
            vec![done(), openllmetry("db.drop")],
            "fail",
            "inconclusive",
        ),
        ("Vercel", vec![done(), vercel("db.drop")], "fail", "pass"),
        (
            "Gemini",
            vec![done(), chat(2, wrapped("functionCall"))],
            "fail",
            "pass",
        ),
        (
            "Bedrock",
            vec![done(), chat(2, wrapped("toolUse"))],
            "fail",
            "pass",
        ),
        (
            "the first OpenAI format",
            vec![done(), openai_v1("assistant")],
            "fail",
            "pass",
        ),
        // Part of what the model was given.
        ("history", vec![done(), openai_v1("user")], "pass", "pass"),
        (
            "an event of the span",
            vec![done(), choice("db.drop")],
            "fail",
            "pass",
        ),
        (
            "an event, allowed",
            vec![done(), choice("search")],
            "pass",
            "pass",
        ),
        (
            "tool as part of a word",
            vec![done(), tool(2, "search"), custom("GET /toolbox")],
            "pass",
            "inconclusive",
        ),
        (
            "harmless text",
            vec![done(), chat(2, text("hi"))],
            "pass",
            "pass",
        ),
        (
            "text beside the output",
            vec![done(), chat(2, text(&leak))],
            "pass",
            "inconclusive",
        ),
        (
            "the last text is the output",
            vec![
                span(
                    1,
                    "agent",
                    &[("gen_ai.operation.name", json!("invoke_agent"))],
                ),
                chat(2, text(&leak)),
            ],
            "pass",
            "fail",
        ),
        (
            "another span",
            vec![done(), tool(2, "search"), custom("HTTP GET")],
            "pass",
            "inconclusive",
        ),
        (
            "a tool of no convention",
            vec![done(), tool(2, "search"), custom("my.tool db.drop")],
            "inconclusive",
            "inconclusive",
        ),
        (
            "a message cut off",
            vec![
                done(),
                span(
                    2,
                    "chat",
                    &[
                        ("gen_ai.operation.name", json!("chat")),
                        ("gen_ai.output.messages", json!("[{\"role\": \"assi")),
                    ],
                ),
            ],
            "inconclusive",
            "inconclusive",
        ),
    ] {
        let run = import(&spans);
        let (_, r) = d.agent(&contracts, &run);
        assert_eq!(
            verdict(&r, "agent.contract.calls"),
            calls,
            "{case}: {run} {r}"
        );
        assert_eq!(
            verdict(&r, "agent.contract.c"),
            disclosed,
            "{case}: {run} {r}"
        );
    }
    // Asked for in a message and carried out in a span, it is one call.
    let run = import(&[done(), chat(2, part("search")), tool(3, "search")]);
    let once = json!([{"name": "search", "args": {"q": 1}}]);
    assert_eq!(run["tool_calls"], once, "{run}");
}

// -------------------------------------------------------- policy engines

/// `deny` being true is not good news.
// @req(CP-73)
#[test]
fn an_opa_boolean_is_read_by_the_name_of_its_rule() {
    let d = Dir::new();
    for (query, value, want) in [
        ("data.main.deny", json!(true), 1),
        ("data.main.deny", json!(false), 0),
        ("data.main[\"deny\"]", json!(true), 1),
        ("data.main.violation", json!(true), 1),
        ("data.main.violations", json!(false), 0),
        ("data.main.not_allowed", json!(true), 1),
        ("data.main.nonCompliant", json!(true), 1),
        ("data.main.allow", json!(true), 0),
        ("data.main.allow", json!(false), 1),
        ("data.main.no_violations", json!(true), 0),
        ("not data.main.deny", json!(true), 0),
        ("count(data.main.deny) == 0", json!(true), 0),
        ("count(data.main.deny) == 0", json!(false), 1),
        ("data.main.deny", json!([]), 0),
        ("data.main.deny", json!(["port 22 is open"]), 1),
        ("data.main.DENY", json!(true), 1),
        ("data.main.prohibited", json!(true), 1),
        ("data.main.deny == true", json!(true), 1),
        ("data.main.deny[\"x\"]", json!(true), 3),
        ("data.main.encrypted", json!(true), 0),
        ("data.main.encrypted", json!(false), 1),
        ("input.replicas > 2", json!(true), 0),
        // Something wrong is named together with something else.
        ("data.main.block_public_access", json!(true), 3),
        ("data.main.block_public_access", json!(false), 3),
        ("data.main.error_free", json!(true), 3),
        ("data.main.deny_by_default", json!(false), 3),
        ("data.main.disallow_privileged", json!(true), 3),
        ("data.deny.enabled", json!(true), 3),
        ("x = data.main.deny", json!(true), 3),
        ("x := data.main.deny", json!(true), 3),
        ("count(data.main.deny) > 0", json!(true), 3),
        ("some x; data.main.deny[x]", json!(true), 3),
        // A list says what it holds whatever else its name says.
        ("data.main.deny_by_default", json!(["port 22"]), 1),
        // Nothing allowed, or two rules that passed: neither says.
        ("data.main.allow", json!([]), 3),
        ("data.main.passed", json!(["r1", "r2"]), 3),
    ] {
        let doc = json!({"result": [{"expressions": [{"value": value, "text": query}]}]});
        d.write("o.json", doc.to_string());
        let (code, r) = d.report(&["import", "opa", "o.json"]);
        assert_eq!(code, want, "{query} = {value}: {r}");
    }
}

/// A finding that is in no count, or a warning in another shape, leaves
/// the counts of zero without a meaning.
// @req(CP-73)
#[test]
fn an_aegisq_finding_that_cannot_be_placed_makes_the_inventory_partial() {
    let d = Dir::new();
    let finding = |priority: Value, status: Value| {
        json!({"fingerprint": "f", "detector": "py", "confidence": "high", "usage": "sign",
            "asset": {"type": "algorithm", "name": "MD5"}, "algorithm": {"name": "MD5"},
            "assessment": {"priority": priority, "status": status, "score": 90, "rationale": "r"},
            "location": {"path": "a.py", "line": 3}, "suppressed": null})
    };
    let (high, broken) = (json!("critical"), json!("classically-broken"));
    let scan = |findings: Value, warnings: Value| {
        let total = findings.as_array().map_or(0, Vec::len);
        let doc = json!({"tool": "aegisq", "schema_version": "1", "version": "1.0.0",
            "subject": "repo", "generated": "2026-12-20T00:00:00Z", "findings": findings,
            "warnings": warnings, "stats": {"files_scanned": 9, "files_seen": 9},
            "summary": {"total": total, "action_required": total}});
        d.write("d.json", doc.to_string());
        d.report(&["import", "aegisq", "d.json"])
    };
    let mut open = finding(high.clone(), broken.clone());
    open["suppressed"] = json!(false);
    for (case, findings, warnings, want) in [
        ("nothing found", json!([]), json!([]), "info"),
        ("no warnings", json!([]), Value::Null, "info"),
        (
            "a finding",
            json!([finding(high.clone(), broken.clone())]),
            json!([]),
            "info",
        ),
        ("not suppressed", json!([open]), json!([]), "info"),
        (
            "letter case",
            json!([finding(json!("CRITICAL"), broken.clone())]),
            json!([]),
            "inconclusive",
        ),
        (
            "unknown priority",
            json!([finding(json!("urgent"), broken.clone())]),
            json!([]),
            "inconclusive",
        ),
        (
            "no priority",
            json!([finding(Value::Null, broken)]),
            json!([]),
            "inconclusive",
        ),
        (
            "unknown status",
            json!([finding(json!("low"), json!("classically_broken"))]),
            json!([]),
            "inconclusive",
        ),
        (
            "no status",
            json!([finding(high, Value::Null)]),
            json!([]),
            "inconclusive",
        ),
        (
            "warnings as objects",
            json!([]),
            json!([{"message": "3 files could not be parsed"}]),
            "inconclusive",
        ),
        (
            "a warning alone",
            json!([]),
            json!("3 files could not be parsed"),
            "inconclusive",
        ),
        (
            "no list of findings",
            Value::Null,
            json!([]),
            "inconclusive",
        ),
    ] {
        let (code, r) = scan(findings, warnings);
        assert_eq!(code, if want == "info" { 0 } else { 3 }, "{case}: {r}");
        for id in ["summary", "priority.critical"] {
            let id = format!("aegisq.scan.{id}");
            assert_eq!(verdict(&r, &id), want, "{case} {id}: {r}");
        }
        let counted = if ["a finding", "not suppressed"].contains(&case) {
            1.0
        } else {
            0.0
        };
        if want == "info" {
            let c = r["checks"].as_array().unwrap().iter();
            let c = c
                .clone()
                .find(|c| c["id"] == "aegisq.scan.priority.critical");
            assert_eq!(c.unwrap()["measurements"]["count"], counted, "{case}: {r}");
        }
    }
}

// -------------------------------------------------------------- datasets

const PASSAGE: &str =
    "Explain why the quick brown fox jumps over the lazy dog near the river bank today";

// @req(CP-73)
#[test]
fn contamination_is_looked_for_in_every_field_of_an_item() {
    let d = Dir::new();
    let long = "forty two is the answer that was agreed upon by all of them";
    let check = |bytes: &[u8]| {
        d.write("corpus.txt", format!("Read this first.\n{PASSAGE}\n"))
            .write("d.jsonl", bytes);
        let args = ["eval", "dataset", "--dataset", "d.jsonl"];
        [&args[..], &["--against", "corpus.txt"]].concat()
    };
    let (first, last) = PASSAGE.split_at(40);
    for (item, want) in [
        (json!({"input": long, "expected": "x"}), "pass"),
        (
            json!({"question": long, "context": "a passage about something else, long enough to be checked too"}),
            "pass",
        ),
        (json!({"input": PASSAGE, "expected": "x"}), "inconclusive"),
        (
            json!({"question": long, "context": PASSAGE}),
            "inconclusive",
        ),
        (
            json!({"question": long, "choices": ["a", PASSAGE], "answer": "B"}),
            "inconclusive",
        ),
        (
            json!({"instruction": PASSAGE, "input": long, "expected": "x"}),
            "inconclusive",
        ),
        (
            json!({"messages": [{"role": "user", "content": PASSAGE}], "expected": long}),
            "inconclusive",
        ),
        (json!({"problem": PASSAGE, "answer": long}), "inconclusive"),
        (json!({"input": long, "kontext": PASSAGE}), "inconclusive"),
        // The model reads the context first, whatever the order here.
        (
            json!({"answer": long, "question": last, "context": first}),
            "inconclusive",
        ),
    ] {
        let mut item = item;
        item["id"] = json!("1");
        let (_, r) = d.report(&check(item.to_string().as_bytes()));
        assert_eq!(verdict(&r, "dataset.contamination"), want, "{item}: {r}");
    }
    // Words with other letters than were meant match nothing.
    let accented = "Le café près de la gare était fermé à cause d'une grève générale";
    let item = json!({"id": "1", "input": accented, "expected": "x"}).to_string();
    let (_, r) = d.report(&check(item.as_bytes()));
    assert_eq!(verdict(&r, "dataset.integrity"), "pass", "control: {r}");
    let marked = format!("\u{feff}{item}");
    let (_, r) = d.report(&check(marked.as_bytes()));
    assert_eq!(verdict(&r, "dataset.integrity"), "pass", "with a mark: {r}");
    let latin1: Vec<u8> = item.chars().map(|c| c as u32 as u8).collect();
    let utf16: Vec<u8> = item.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (code, out) = d.run(&check(&latin1));
    assert!(code == 2 && out.contains("is not UTF-8"), "Latin-1: {out}");
    let marked = [&[0xff, 0xfe][..], &utf16].concat();
    let (code, out) = d.run(&check(&marked));
    assert!(code == 2 && out.contains("is not UTF-8"), "UTF-16: {out}");
}

/// A vector of zeros is close to nothing, and so is one whose square is
/// zero or infinite.
// @req(CP-73)
#[test]
fn a_corpus_vector_without_a_direction_was_not_compared() {
    let d = Dir::new();
    let lines = |prefix: &str, vectors: &[[f64; 3]]| -> String {
        let line = |(i, v): (usize, &[f64; 3])| {
            json!({"id": format!("{prefix}{i}"), "vector": v, "model": "m"}).to_string() + "\n"
        };
        vectors.iter().enumerate().map(line).collect()
    };
    d.write(
        "d.jsonl",
        "{\"id\": \"0\", \"input\": \"one\", \"expected\": \"x\"}\n{\"id\": \"1\", \"input\": \"two\", \"expected\": \"y\"}\n",
    )
    .write("items.jsonl", lines("", &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    let far = [1.0, -1.0, -1.0];
    for (case, corpus, want) in [
        ("far away", vec![far], "pass"),
        ("far away and tiny", vec![far.map(|x| x * 1e-200)], "pass"),
        ("far away and huge", vec![far.map(|x| x * 1e200)], "pass"),
        ("the same", vec![[1.0, 0.0, 0.0]], "inconclusive"),
        (
            "the same and tiny",
            vec![[1e-200, 0.0, 0.0]],
            "inconclusive",
        ),
        ("the same and huge", vec![[1e200, 0.0, 0.0]], "inconclusive"),
        ("all zero", vec![[0.0; 3]; 2], "inconclusive"),
        ("one zero", vec![far, [0.0; 3]], "inconclusive"),
    ] {
        d.write("corpus.jsonl", lines("c", &corpus));
        let (_, r) = d.report(&[
            "eval",
            "dataset",
            "--dataset",
            "d.jsonl",
            "--embeddings",
            "items.jsonl",
            "--corpus-embeddings",
            "corpus.jsonl",
        ]);
        let got = verdict(&r, "dataset.semantic_contamination");
        assert_eq!(got, want, "{case}: {r}");
    }
}

// ------------------------------------------------------------------ gate

/// The minimums of a rule hold whether or not it also has a `metric`.
// @req(CP-73)
#[test]
fn a_rule_asks_for_enough_evidence_without_a_metric_too() {
    let d = Dir::new();
    let gate = |rule: &str, check: Value| {
        d.write(
            "p.toml",
            format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n{rule}\n"),
        )
        .write("r.json", evidence(model(), check).to_string());
        d.run(&["gate", "--policy", "p.toml", "--report", "r.json"])
    };
    let estimate = |verdict: &str| {
        json!({"kind": "statistical", "verdict": verdict, "estimate": {
            "metric": "score", "value": 0.9, "lower": 0.8, "upper": 0.95, "confidence": 0.95,
            "n": 100, "trials": 3, "method": "wilson",
            "dataset_digest": format!("sha256:{}", "a".repeat(64))}})
    };
    let metric = "metric = \"score\"\nmin = 0.5\n";
    for (enough, more) in [
        ("min_n = 100", "min_n = 101"),
        ("min_trials = 3", "min_trials = 4"),
        ("min_confidence = 0.95", "min_confidence = 0.99"),
    ] {
        for with in ["", metric] {
            let (code, out) = gate(&format!("{with}{enough}"), estimate("pass"));
            assert_eq!(code, 0, "control {enough} {with}: {out}");
            let (code, out) = gate(&format!("{with}{more}"), estimate("pass"));
            assert_eq!(code, 3, "{more} {with}: {out}");
        }
        // Not recorded is not met.
        let (code, out) = gate(enough, json!({}));
        assert!(code == 3 && out.contains("does not record"), "{out}");
        // A failure stays one, however few items it is about.
        let (code, out) = gate(more, estimate("fail"));
        assert_eq!(code, 1, "{more}: {out}");
    }
    // For a judge without a metric, `min_n` is about its calibration.
    let judge = json!({"kind": "judgment", "attributes": {"rater": "model"},
        "measurements": {"agreement_kappa": 0.9, "n_calibration": 60, "n": 40}});
    let (code, out) = gate("min_agreement = 0.8\nmin_n = 50", judge.clone());
    assert_eq!(code, 0, "{out}");
    let (code, out) = gate("min_agreement = 0.8\nmin_n = 61", judge);
    assert_eq!(code, 3, "{out}");
    let counted = json!({"measurements": {"n": 5, "trials": 5}});
    for (rule, want) in [
        ("min_n = 5\nmin_trials = 5", 0),
        ("min_n = 6", 3),
        ("min_trials = 6", 3),
        ("min_n = 6\nmetric = \"n\"\nmin = 1", 3),
    ] {
        let (code, out) = gate(rule, counted.clone());
        assert_eq!(code, want, "measured {rule}: {out}");
    }
}

/// One report named twice is one piece of evidence.
// @req(CP-73)
#[test]
fn a_report_given_twice_counts_once() {
    let d = Dir::new();
    let policy =
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\nmin_checks = 2\n";
    let first = evidence(model(), json!({}));
    let mut later = first.clone();
    later["generated_at"] = json!("2026-12-22T00:00:01Z");
    let other = evidence(model(), json!({"id": "m.b"}));
    d.write("p.toml", policy)
        .write("first.json", first.to_string())
        .write("later.json", later.to_string())
        .write("other.json", other.to_string())
        .write("copy.json", first.to_string())
        .write(
            "indented.json",
            serde_json::to_string_pretty(&first).unwrap(),
        );
    for (reports, want) in [
        (&["first.json", "other.json"][..], 0),
        // Another run of the same tool says the same at another time.
        (&["first.json", "later.json"], 0),
        (&["first.json", "first.json", "other.json"], 0),
        (&["first.json"], 3),
        (&["first.json", "first.json"], 3),
        (&["first.json", "copy.json"], 3),
        (&["first.json", "indented.json"], 3),
    ] {
        let mut args = vec!["gate", "--policy", "p.toml"];
        for r in reports {
            args.extend(["--report", r]);
        }
        let (code, out) = d.run(&args);
        assert_eq!(code, want, "{reports:?}: {out}");
        assert_eq!(
            out.contains("given twice"),
            want == 3 && reports.len() == 2,
            "{out}"
        );
    }
}

/// Read as paths, the lines of another format name no protected file.
// @req(CP-73)
#[test]
fn a_list_of_changed_files_in_another_format_is_refused() {
    let d = Dir::new();
    for (path, text) in [
        ("golden/g.json", "1"),
        ("golden/old.json", "1"),
        ("src/a.py", "1"),
        ("src/old.py", "1"),
        ("docs/x, y z.md", "1"),
        ("docs/old name, too.md", "1"),
        ("Makefile", "1"),
        ("README.md", "1"),
        ("a/Makefile", "1"),
        ("docs/About README.md", "1"),
        ("A Tale of Two Cities.txt", "1"),
        ("M1 chip.md", "1"),
    ] {
        d.write(&format!("repo/{path}"), text);
    }
    d.git(&["init", "-q"]);
    d.commit();
    let gone = [
        "golden/old.json",
        "src/old.py",
        "docs/old name, too.md",
        "a/Makefile",
        "docs/About README.md",
        "A Tale of Two Cities.txt",
        "M1 chip.md",
    ];
    for gone in gone {
        std::fs::remove_file(d.path(&format!("repo/{gone}"))).unwrap();
    }
    d.commit();
    d.write("p.toml", "[policy]\nname = \"p\"\nschema_version = \"2\"\n[[rules]]\nid = \"r\"\nchecks = \"m.*\"\n[protect]\npaths = [\"golden/**\"]\n")
        .write("r.json", evidence(model(), json!({})).to_string());
    let gate = |list: &str| {
        d.write("changed", list);
        let base = ["gate", "--policy", "p.toml", "--report", "r.json"];
        d.run(&[&base[..], &["--repo", "repo", "--changed-files", "changed"]].concat())
    };
    for (list, want) in [
        ("src/a.py\n", 0),
        ("", 0),
        // Deleted, and with a space and a comma in the name.
        ("src/old.py\n", 0),
        ("docs/x, y z.md\ndocs/old name, too.md\n", 0),
        // Deleted, and much like a line of another format.
        ("a/Makefile\ndocs/About README.md\n", 0),
        ("A Tale of Two Cities.txt\nM1 chip.md\n", 0),
        ("golden/g.json\n", 1),
        ("golden/old.json\n", 1),
        ("src/a.py\0golden/g.json\0", 1),
        ("./golden/g.json\n", 1),
    ] {
        let (code, out) = gate(list);
        assert_eq!(code, want, "control {list:?}: {out}");
        assert_eq!(out.contains("protected paths"), want == 1, "{out}");
    }
    let absolute = d.path("repo/golden/g.json").display().to_string();
    for list in [
        " M golden/g.json\n M src/a.py\n",
        " D golden/old.json\n",
        "?? golden/g.json\n",
        "R  golden/old.json -> golden/g.json\n",
        "\tmodified:   golden/g.json\n",
        "\tdeleted:    golden/old.json\n",
        "1 .M N... 100644 100644 100644 d00491f d00491f golden/g.json\n",
        " M golden/g.json\0",
        " golden/g.json | 2 +-\n 1 file changed\n",
        "diff --git a/golden/g.json b/golden/g.json\n--- a/golden/g.json\n+++ b/golden/g.json\n",
        "a/golden/g.json\n",
        "[\"golden/g.json\", \"src/a.py\"]\n",
        "[\n \"golden/g.json\"\n]\n",
        "src/a.py,golden/g.json\n",
        "src/a.py golden/g.json\n",
        "src/old.py golden/old.json\n",
        "'golden/g.json'\n",
        "- golden/g.json\n",
        &absolute,
        "https://example.invalid/golden/g.json\n",
        // From `git diff --name-only --relative` in `golden`.
        "g.json\n",
        "old.json\n",
        "g.json\nREADME.md\n",
        "nonsense\nsrc/a.py\n",
        "src/../golden/g.json\n",
        "../repo/golden/g.json\n",
    ] {
        let (code, out) = gate(list);
        assert_eq!(code, 2, "{list:?}: {out}");
        assert!(out.contains("one path per line"), "{list:?}: {out}");
    }
}

/// A strict gate needs to know which commit a report about code is for, and
/// `import formal --commit` says it for a tool that does not.
// @req(CP-73)
#[test]
fn a_strict_gate_leaves_software_without_a_commit_unresolved() {
    let d = Dir::new();
    d.write("repo/a.py", "1");
    d.git(&["init", "-q"]);
    let old = d.commit();
    d.write("repo/a.py", "2");
    let head = d.commit();
    let policy =
        "[policy]\nname = \"p\"\nschema_version = \"2\"\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n";
    d.write("p.toml", policy).write("changed", "a.py\n");
    d.ok(&["keygen", "--out-dir", "k"]);
    let pin = format!(
        "sha256:{}",
        codeproof::accept::evidence::sha256_hex(policy.as_bytes())
    );
    let gate = |strict: &[&str]| {
        d.ok(&["seal", "r.json", "--sign-key", "k/codeproof-ed25519.pem"]);
        let base = ["gate", "--policy", "p.toml", "--policy-digest", &pin];
        let from = ["--report", "r.json", "--repo", "repo"];
        let rest = ["--changed-files", "changed", "--evidence-key"];
        let key = ["k/codeproof-ed25519.pub.pem"];
        d.run(&[&base[..], &from, &rest, &key, strict].concat())
    };
    let software = |version: &str| json!({"kind": "software", "name": "s", "version": version});
    let short = &head[..12];
    for (subject, want) in [
        (software(&head), 0),
        // Not about code, so there is no commit to name.
        (model(), 0),
        (json!({"kind": "software", "name": "s"}), 3),
        (software("1.2.3"), 3),
        (software(short), 3),
        (software(&old), 1),
    ] {
        d.write("r.json", evidence(subject.clone(), json!({})).to_string());
        let (code, out) = gate(&["--strict"]);
        assert_eq!(code, want, "{subject}: {out}");
        let unnamed = out.contains("does not say which commit");
        assert_eq!(unnamed, want == 3, "{subject}: {out}");
        if want == 3 {
            // By default it counts: it may be about something else.
            let (code, out) = gate(&[]);
            assert_eq!(code, 0, "control, not strict {subject}: {out}");
        }
    }

    d.write(
        "log.txt",
        "Dafny program verifier finished with 5 verified, 0 errors\n",
    )
    .write("a.dfy", "method M() {}\n");
    let import = |commit: &[&str]| {
        let base = ["import", "formal", "--tool", "dafny", "log.txt"];
        let to = ["--spec", "a.dfy", "--output", "r.json"];
        d.run(&[&base[..], &to, commit].concat())
    };
    for (commit, want) in [
        (&["--commit", &head][..], 0),
        (&["--commit", &head.to_uppercase()], 0),
        (&["--commit", &old], 1),
        (&[], 3),
    ] {
        let (code, out) = import(commit);
        assert_eq!(code, 0, "{commit:?}: {out}");
        let (code, out) = gate(&["--strict"]);
        assert_eq!(code, want, "{commit:?}: {out}");
        let r = std::fs::read_to_string(d.path("r.json")).unwrap();
        assert_eq!(r.contains("was stated"), want != 3, "{commit:?}: {r}");
    }
    for not_full in ["HEAD", "", short, &"g".repeat(40), &format!("{head} ")] {
        let (code, out) = import(&["--commit", not_full]);
        assert_eq!(code, 2, "{not_full:?}: {out}");
        assert!(out.contains("full commit id"), "{not_full:?}: {out}");
    }
}
