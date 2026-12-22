//! 1.0.0-rc.4: evidence that must not pass (CP-72, the acceptance part of
//! the 1.0.0-rc.3 audit). Every refusal is checked beside a control.

use codeproof::accept::eval::serving::EndpointRun;
use codeproof::accept::evidence::CheckVerdict;
use codeproof::accept::gate::parse_changed_files;
use codeproof::accept::manifests::{ManifestOptions, check_terraform};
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
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    /// Runs a command that writes `o.json`; its exit code and that report.
    fn report(&self, args: &[&str]) -> (i32, Value) {
        let (code, out) = self.run(&[args, &["--output", "o.json"]].concat());
        let text = std::fs::read_to_string(self.path("o.json"));
        let text = text.unwrap_or_else(|e| panic!("{e}: {out}"));
        std::fs::remove_file(self.path("o.json")).unwrap();
        (code, serde_json::from_str(&text).unwrap())
    }

    fn formal(&self, tool: &str, log: &str) -> (i32, Value) {
        self.write("log.txt", log);
        self.report(&["import", "formal", "--tool", tool, "log.txt"])
    }
}

fn verdict(report: &Value, id: &str) -> String {
    let checks = report["checks"].as_array().unwrap();
    let c = checks.iter().find(|c| c["id"] == id);
    let c = c.unwrap_or_else(|| panic!("no check {id}: {report}"));
    c["verdict"].as_str().unwrap().to_string()
}

fn report(id: &str) -> String {
    json!({"schema_version": "1.0", "tool_version": "x", "generated_at": "2026-12-22T00:00:00Z",
        "subject": {"kind": "model", "name": "m"}, "verdict": "pass",
        "checks": [{"id": id, "title": "t", "kind": "observed", "verdict": "pass"}]})
    .to_string()
}

// @req(CP-72)
#[test]
fn changed_file_lists_are_read_as_git_writes_them() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let parse_changed_files = |l: &[u8]| parse_changed_files(l).unwrap();
    assert_eq!(
        parse_changed_files(b"a b.txt\r\n\nc\n"),
        s(&["a b.txt", "c"])
    );
    let quoted = parse_changed_files(b"\"golden/\\303\\251 \\\"x\\\"\\t.json\"\n");
    assert!(
        quoted.contains(&"golden/\u{e9} \"x\"\t.json".into()),
        "{quoted:?}"
    );
    // With NUL separators a name is what it is, quotes and newlines too.
    assert_eq!(
        parse_changed_files(b"golden/\xc3\xa9\0\"q\"\0a\nb\0"),
        s(&["golden/\u{e9}", "\"q\"", "a\nb"])
    );
    // PowerShell's `>` writes UTF-16, and other tools a byte order mark.
    let utf16 = |to: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let text = "\u{feff}golden/a.json\r\nb\r\n";
        text.encode_utf16().flat_map(to).collect()
    };
    for list in [
        utf16(u16::to_le_bytes),
        utf16(u16::to_be_bytes),
        b"\xef\xbb\xbfgolden/a.json\nb\n".to_vec(),
    ] {
        assert_eq!(parse_changed_files(&list), s(&["golden/a.json", "b"]));
    }
}

/// `git diff --name-status` prints a letter before each path: taken for
/// names, no protected path would be among them.
// @req(CP-72)
#[test]
fn a_list_of_something_else_than_names_is_refused() {
    for (list, why) in [
        (&b"M\tgolden/a.json\n"[..], "holds more"),
        (b"R100\told\tgolden/a.json\n", "holds more"),
        // UTF-16 without its mark, and cut short.
        (b"g\0o\0l\0\n\0", "neither UTF-8"),
        (b"\xff\xfeg\0o\0l", "not text"),
    ] {
        let e = parse_changed_files(list).unwrap_err().to_string();
        assert!(e.contains(why), "{why}: {e}");
    }
}

// @req(CP-72)
#[test]
fn a_protected_change_is_seen_in_a_quoted_or_empty_list() {
    let d = Dir::new();
    let policy = |strict: &str| {
        format!(
            "[policy]\nname = \"p\"\nschema_version = \"2\"\n{strict}[[rules]]\nid = \"t\"\nchecks = \"tests.unit\"\n[protect]\npaths = [\"golden/**\"]\n"
        )
    };
    d.write("p.toml", policy(""))
        .write("r.json", report("tests.unit"));
    let gate = |list: &[u8], extra: &[&str]| {
        d.write("changed", list);
        let base = ["gate", "--policy", "p.toml", "--report", "r.json"];
        d.run(&[&base[..], &["--changed-files", "changed"], extra].concat())
    };
    let (code, out) = gate(b"src/a.py\n", &[]);
    assert_eq!(code, 0, "control: {out}");
    for list in [
        &b"\"golden/\\303\\251.jsonl\"\n"[..],
        b"src/a.py\0golden/\xc3\xa9.jsonl\0",
        b"golden/a\n",
    ] {
        let (code, out) = gate(list, &[]);
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("protected paths"), "{out}");
    }
    let (_, out) = gate(b"", &["--strict"]);
    assert!(out.contains("empty list of changed paths"), "{out}");
    let (_, out) = gate(b"src/a.py\n", &["--strict"]);
    assert!(
        !out.contains("empty list of changed paths"),
        "control: {out}"
    );
}

// @req(CP-72)
#[test]
fn a_scorer_that_every_answer_satisfies_is_refused() {
    let d = Dir::new();
    let eval = |scorer: &str, expected: Value, output: &str| {
        d.write(
            "d.jsonl",
            json!({"id": "1", "input": "q", "expected": expected}).to_string(),
        );
        d.write("p.jsonl", json!({"id": "1", "output": output}).to_string());
        d.run(&[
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
            "--scorer",
            scorer,
            "--min-score",
            "0.1",
            "--min-samples",
            "1",
            "--output",
            "o.json",
        ])
    };
    let (code, out) = eval("json", json!("{\"a\": 1}"), "{\"a\":1}");
    assert_eq!(code, 0, "control: {out}");
    let (code, out) = eval("contains", json!("paris"), "It is Paris");
    assert_eq!(code, 0, "control: {out}");
    // Before, neither side being JSON made them equal.
    let (code, out) = eval("json", json!("Paris"), "London");
    assert!(code == 2 && out.contains("is not JSON"), "{out}");
    let (code, out) = eval("contains", json!(" "), "anything");
    assert!(code == 2 && out.contains("is empty"), "{out}");
    // Too few items to fail it, but it does not pass.
    let (code, out) = eval("json", json!({"a": 1}), "not JSON");
    assert_eq!(code, 3, "{out}");
}

const DAFNY: &str = "\nDafny program verifier finished with 7 verified, 0 errors\n";

// @req(CP-72)
#[test]
fn a_dafny_warning_about_something_unproven_is_not_a_proof() {
    let d = Dir::new();
    for harmless in [
        "",
        "a.dfy(5,4): Warning: Could not find a trigger for this quantifier. Without a trigger, the quantifier may cause brittle verification.\n",
        "a.dfy(5,4): Warning: Shadowed local-variable name: x\n",
        "a.dfy(5,4): Warning: /!\\ No terms found to trigger on.\n",
        "a.dfy(5,4): Warning: File contains no code\n",
        "a.dfy(5,4): Warning: The attribute 'opaque' is deprecated; use the keyword\n",
    ] {
        let (code, r) = d.formal("dafny", &format!("{harmless}{DAFNY}"));
        assert_eq!(code, 0, "control {harmless}: {r}");
    }
    for warning in [
        "This ensures clause is part of a bodyless lemma. Add the {:axiom} attribute to it",
        "The {:verify false} attribute should only be used during development.",
        "Assertion with {:only} temporarily transforms other assertions into assumptions",
        "Members with @VerifyOnly temporarily disable the verification of other members in the entire file",
        "this loop has no body (loop frame: i)",
        "when a method is imported, meaning it has no body and an {:extern} annotation, Dafny can not guarantee that",
        "The file 'deprecated.dfy' was passed to --library. Verification for that file might have been skipped entirely.",
        "a warning this version does not know",
        "/!\\ Suppressing loops would leave this expression without triggers.",
        "Verification out of resource was seen",
    ] {
        let (code, r) = d.formal("dafny", &format!("a.dfy(8,2): Warning: {warning}\n{DAFNY}"));
        assert_eq!(code, 3, "{warning}: {r}");
        assert!(!r.to_string().contains("proven within scope"), "{warning}");
    }
    for after in [
        "b.dfy(1,2): Error: unresolved identifier: q\n1 resolution/type errors detected in b.dfy\n",
        "Unhandled exception. System.OutOfMemoryException\n",
        "Compilation failed because warnings were found and --allow-warnings is false\n",
    ] {
        let (code, r) = d.formal("dafny", &format!("{DAFNY}{after}"));
        assert_eq!(code, 3, "{after}: {r}");
    }
}

// @req(CP-72)
#[test]
fn a_finished_run_does_not_answer_for_one_that_did_not() {
    let d = Dir::new();
    let tlc = "TLC2 Version 2.18 of Day Month 20??\nModel checking completed. No error has been found.\n2000 states generated, 1000 distinct states found, 0 states left on queue.\n";
    let cut = "TLC2 Version 2.18 of Day Month 20??\nProgress(9) at 2026-12-22 10:02:00: 90,000 states generated (9,000 s/min), 50,000 distinct states found (5,000 ds/min), 4,000 states left on queue.\n";
    let kani = "Checking harness check_a...\nCheck 1: check_a.assertion.1\n\t - Status: SUCCESS\n\t - Description: \"x\"\nVERIFICATION:- SUCCESSFUL\n";
    let summary = "Complete - 1 successfully verified harnesses, 1 failures, 2 total.\n";
    let prusti = "Verification of 3 items...\nSuccessful verification of 3 items\n";
    for (tool, log) in [
        ("tlc", format!("{tlc}{tlc}")),
        ("kani", kani.to_string()),
        // Said once for the crate; a harness that reaches one of them fails.
        (
            "kani",
            format!(
                "warning: Found the following unsupported constructs:\n             - foreign function (1)\n{kani}"
            ),
        ),
        ("prusti", format!("{prusti}{prusti}")),
        (
            "smt",
            "unsat\n(error \"line 9 column 1: model is not available\")\n".into(),
        ),
        ("smt", "unsat\n".into()),
    ] {
        let (code, r) = d.formal(tool, &log);
        let own_error = log.contains("(error");
        assert_eq!(code, if own_error { 3 } else { 0 }, "control {tool}: {r}");
        assert!(r.to_string().contains("proven within scope"), "{tool}: {r}");
    }
    for (tool, log) in [
        ("tlc", format!("{tlc}{cut}")),
        ("tlc", format!("{cut}{tlc}")),
        ("tlc", format!("{tlc}{cut}Error: Java ran out of memory.\n")),
        (
            "tlc",
            format!("{cut}Model checking completed. No error has been found.\n"),
        ),
        ("kani", format!("{kani}error: could not compile `b`\n")),
        ("kani", format!("{kani}{summary}")),
        ("prusti", format!("{prusti}Verification of 5 items...\n")),
        ("prusti", format!("{prusti}error: could not compile `b`\n")),
        ("smt", "unsat\nSegmentation fault (core dumped)\n".into()),
        (
            "tlc",
            format!("{tlc}Error: Unable to access jarfile tla2tools.jar\n"),
        ),
        ("tlc", format!("{tlc}Killed\n")),
        (
            "kani",
            format!("{kani}Kani unexpectedly panicked during compilation.\n"),
        ),
        (
            "smt",
            "unsat\n(error \"Parse Error: b.smt2:3.5: Symbol y is not declared.\")\n".into(),
        ),
        (
            "smt",
            "(error \"line 3 column 9: unknown constant y\")\nunsat\n".into(),
        ),
    ] {
        let (code, r) = d.formal(tool, &log);
        assert_eq!(code, 3, "{tool} {log}: {r}");
        assert!(!r.to_string().contains("proven within scope"), "{log}: {r}");
    }
    let (code, r) = d.formal("kani", &format!("{kani}VERIFICATION:- FAILED\n"));
    assert_eq!(code, 1, "{r}");
}

// @req(CP-72)
#[test]
fn contamination_is_found_through_json_escapes_and_unread_corpora_are_said() {
    let d = Dir::new();
    let text = "Zoë asked the café owner\nwhy the harbour closes every single winter";
    let escaped = "{\"text\": \"Zo\\u00eb asked the caf\\u00e9 owner\\nwhy the harbour closes every single winter\"}\n";
    let check = |input: Value, corpus: &[u8]| {
        d.write("c.data", corpus).write(
            "d.jsonl",
            json!({"id": "1", "input": input, "expected": "It freezes"}).to_string(),
        );
        let (_, r) = d.report(&[
            "eval",
            "dataset",
            "--dataset",
            "d.jsonl",
            "--against",
            "c.data",
        ]);
        verdict(&r, "dataset.contamination")
    };
    let chat = json!([{"role": "user", "content": text}]);
    let other = b"{\"text\": \"nothing of the kind is written in this file at all today\"}\n";
    assert_eq!(check(json!(text), other), "pass", "control");
    assert_eq!(
        check(json!(text), text.as_bytes()),
        "inconclusive",
        "control"
    );
    assert_eq!(check(json!(text), escaped.as_bytes()), "inconclusive");
    assert_eq!(check(chat.clone(), escaped.as_bytes()), "inconclusive");
    assert_eq!(check(chat, other), "pass", "control");
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let latin1: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    for unread in [
        &utf16[..],
        b"\x1f\x8b\x08\0\0\0",
        b"",
        b" \n",
        &latin1,
        b"plain text, and one byte \xff that is not",
        b"plain text, and one byte \0 that is not",
    ] {
        assert_eq!(check(json!(text), unread), "inconclusive", "{unread:?}");
    }
    // Documents over several lines, one after another.
    let pretty = |t: &str| serde_json::to_string_pretty(&json!({"text": t})).unwrap();
    let found = format!("{}\n{}\n", pretty("nothing"), pretty(text));
    assert_eq!(check(json!(text), found.as_bytes()), "inconclusive");
    let clean = format!("{}\n{}\n", pretty("nothing"), pretty("of the kind"));
    assert_eq!(check(json!(text), clean.as_bytes()), "pass", "control");
}

/// The verdicts of the ingress checks for one resource, by check id.
fn ingress(resources: &[(&str, Value, Value)], allowed: &[u16]) -> Vec<(String, CheckVerdict)> {
    let changes: Vec<Value> = resources
        .iter()
        .enumerate()
        .map(|(i, (t, after, unknown))| {
            json!({"address": format!("{t}.r{i}"), "mode": "managed", "type": t,
                "change": {"actions": ["create"], "after": after, "after_unknown": unknown}})
        })
        .collect();
    let opts = ManifestOptions {
        allow_open_ports: allowed.iter().copied().collect(),
        ..Default::default()
    };
    check_terraform(&json!({"resource_changes": changes}), &opts)
        .into_iter()
        .filter(|c| c.id.starts_with("terraform.ingress"))
        .map(|c| (c.id, c.verdict))
        .collect()
}

fn one(rtype: &str, after: Value, unknown: Value) -> CheckVerdict {
    ingress(&[(rtype, after, unknown)], &[])[0].1
}

fn sg(rules: &[(&str, u32)]) -> Value {
    let rules: Vec<Value> = rules
        .iter()
        .map(|(cidr, port)| {
            let (v4, v6): (Vec<_>, Vec<_>) = cidr.split(' ').partition(|c| !c.contains(':'));
            json!({"cidr_blocks": v4, "ipv6_cidr_blocks": v6, "from_port": port, "to_port": port,
                "protocol": "tcp", "prefix_list_ids": [], "security_groups": []})
        })
        .collect();
    json!({"ingress": rules})
}

// @req(CP-72)
#[test]
fn the_internet_in_pieces_is_the_internet() {
    use CheckVerdict::{Fail, Pass};
    const SG: &str = "aws_security_group";
    let eights = |n: u32| {
        (1..=n)
            .map(|i| format!("{}.0.0.0/8", 15 + i))
            .collect::<Vec<_>>()
    };
    let many = eights(40).join(" ");
    let few = eights(4).join(" ");
    // Most of what is assigned, in pieces that are each a small part of all.
    let v6 = (0..16)
        .flat_map(|i| [0x2400, 0x2600, 0x2800, 0x2a00].map(|b| format!("{:x}::/16", b + i)))
        .collect::<Vec<_>>()
        .join(" ");
    for (cidrs, want) in [
        ("0.0.0.0/0", Fail),
        ("10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 fc00::/7", Pass),
        ("203.0.113.0/24 2001:db8::/32", Pass),
        (few.as_str(), Pass),
        ("0.0.0.0/1 128.0.0.0/1", Fail),
        ("0.0.0.0/2 64.0.0.0/2 128.0.0.0/2 192.0.0.0/2", Fail),
        ("2000::/3", Fail),
        ("::/1 8000::/1", Fail),
        ("::0/0", Fail),
        ("::ffff:0:0/0", Fail),
        (v6.as_str(), Fail),
        ("2001::/16 2003::/16 2400::/16", Pass),
        (many.as_str(), Fail),
    ] {
        assert_eq!(one(SG, sg(&[(cidrs, 22)]), json!({})), want, "{cidrs}");
    }
    // Over two rules on one port, but not over two ports.
    let half = eights(20).join(" ");
    let rest = many[half.len() + 1..].to_string();
    assert_eq!(one(SG, sg(&[(&half, 22), (&rest, 22)]), json!({})), Fail);
    assert_eq!(one(SG, sg(&[(&half, 22), (&rest, 443)]), json!({})), Pass);
    // And over two resources of one group.
    let rule = |cidrs: &str, group: &str| {
        (
            "aws_security_group_rule",
            json!({"type": "ingress", "from_port": 22, "to_port": 22, "protocol": "tcp",
                "security_group_id": group, "cidr_blocks": cidrs.split(' ').collect::<Vec<_>>()}),
            json!({}),
        )
    };
    let failed = |r: &[_]| ingress(r, &[]).iter().filter(|(_, v)| *v == Fail).count();
    assert_eq!(failed(&[rule(&half, "sg-1"), rule(&rest, "sg-1")]), 1);
    assert_eq!(failed(&[rule(&half, "sg-1"), rule(&rest, "sg-2")]), 0);
    // An allowed port stays allowed, however the internet is spelled.
    let open = [(SG, sg(&[("0.0.0.0/1 128.0.0.0/1", 443)]), json!({}))];
    assert_eq!(ingress(&open, &[443])[0].1, Pass);
}

// @req(CP-72)
#[test]
fn other_clouds_firewalls_are_judged_alike() {
    use CheckVerdict::{Fail, Pass};
    let azure = |src: &str| {
        json!({"direction": "Inbound", "access": "Allow", "destination_port_range": "22",
            "source_address_prefixes": src.split(' ').collect::<Vec<_>>()})
    };
    let google = |src: Value| {
        json!({"direction": "INGRESS", "source_ranges": src, "source_tags": null,
            "allow": [{"protocol": "tcp", "ports": ["22"]}]})
    };
    let halves = ["0.0.0.0/1", "128.0.0.0/1"];
    for (rtype, open, closed) in [
        (
            "azurerm_network_security_rule",
            azure("0.0.0.0/1 128.0.0.0/1"),
            azure("10.0.0.0/8"),
        ),
        (
            "azurerm_network_security_group",
            json!({"security_rule": [azure("*")]}),
            json!({"security_rule": [azure("10.0.0.0/8")]}),
        ),
        (
            "google_compute_firewall",
            google(json!(halves)),
            google(json!(["10.0.0.0/8"])),
        ),
        (
            "google_compute_firewall",
            google(Value::Null),
            json!({"direction": "INGRESS", "source_ranges": null, "source_tags": ["web"],
                "allow": [{"protocol": "tcp"}]}),
        ),
        (
            "google_compute_region_network_firewall_policy_rule",
            json!({"direction": "INGRESS", "action": "allow", "match": [{"src_ip_ranges": halves}]}),
            json!({"direction": "INGRESS", "action": "deny", "match": [{"src_ip_ranges": halves}]}),
        ),
        (
            "aws_default_security_group",
            sg(&[("0.0.0.0/0", 22)]),
            sg(&[("10.0.0.0/8", 22)]),
        ),
        (
            "digitalocean_firewall",
            json!({"inbound_rule": [{"protocol": "tcp", "port_range": "22", "source_addresses": ["0.0.0.0/0", "::/0"]}]}),
            json!({"inbound_rule": [{"protocol": "tcp", "port_range": "22", "source_addresses": ["10.0.0.0/8"]}]}),
        ),
    ] {
        assert_eq!(one(rtype, open, json!({})), Fail, "{rtype}");
        assert_eq!(one(rtype, closed, json!({})), Pass, "{rtype}");
    }
}

// @req(CP-72)
#[test]
fn only_a_source_known_after_apply_is_undecided() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    const SG: &str = "aws_security_group";
    // What Terraform writes for a group whose rules are all known.
    let real = json!({"arn": true, "id": true, "egress": true, "ingress": [
        {"cidr_blocks": [false], "ipv6_cidr_blocks": [], "prefix_list_ids": [], "security_groups": []}]});
    assert_eq!(one(SG, sg(&[("10.0.0.0/8", 22)]), real.clone()), Pass);
    assert_eq!(one(SG, sg(&[("0.0.0.0/0", 22)]), real), Fail);
    for unknown in [
        json!({"ingress": true}),
        json!({"ingress": [{"cidr_blocks": true}]}),
        json!({"ingress": [{"cidr_blocks": [true]}]}),
    ] {
        assert_eq!(
            one(SG, json!({"ingress": []}), unknown.clone()),
            Inconclusive,
            "{unknown}"
        );
    }
    let rule = json!({"type": "ingress", "from_port": 22, "to_port": 22, "protocol": "tcp", "cidr_blocks": ["10.0.0.0/8"]});
    let known = json!({"cidr_blocks": [false], "id": true});
    assert_eq!(one("aws_security_group_rule", rule, known), Pass);
    // Outgoing traffic lets nothing in, whatever its addresses.
    let out = json!({"type": "egress", "from_port": 0, "to_port": 0, "protocol": "-1"});
    let to_come = json!({"cidr_blocks": true});
    assert_eq!(one("aws_security_group_rule", out, to_come), Pass);
    // Google's rule without a source is for all, but one to come is a source.
    let google = |more: Value| {
        let mut rule = json!({"direction": "INGRESS", "source_ranges": null,
            "allow": [{"protocol": "tcp", "ports": ["22"]}]});
        let m = rule.as_object_mut().unwrap();
        m.extend(more.as_object().unwrap().clone());
        rule
    };
    const FW: &str = "google_compute_firewall";
    for key in ["source_tags", "source_service_accounts"] {
        assert_eq!(one(FW, google(json!({})), json!({key: [true]})), Pass);
        assert_eq!(one(FW, google(json!({key: ["a"]})), json!({})), Pass);
    }
    let ranges = json!({"source_ranges": true});
    assert_eq!(one(FW, google(json!({})), ranges), Inconclusive);
    assert_eq!(one(FW, google(json!({})), json!({"id": true})), Fail);
}

/// A prefix list names addresses elsewhere in the plan, or nowhere in it.
// @req(CP-72)
#[test]
fn a_prefix_list_is_read_or_said_to_be_unknown() {
    use CheckVerdict::{Fail, Inconclusive, Pass};
    let list = |cidr: &str, id: Value| {
        (
            "aws_ec2_managed_prefix_list",
            json!({"id": id, "entry": [{"cidr": cidr}]}),
            json!({"id": id.is_null()}),
        )
    };
    let (old, new) = (json!("pl-1"), Value::Null);
    let group = |known: bool| {
        let ids = if known { json!(["pl-1"]) } else { json!([]) };
        let to_come = if known { json!([]) } else { json!([true]) };
        (
            "aws_security_group",
            json!({"ingress": [{"cidr_blocks": [], "ipv6_cidr_blocks": [], "from_port": 22,
                "to_port": 22, "protocol": "tcp", "prefix_list_ids": ids}]}),
            json!({"ingress": [{"prefix_list_ids": to_come}]}),
        )
    };
    let verdict = |resources: &[_]| ingress(resources, &[])[0].1;
    assert_eq!(
        verdict(&[list("10.0.0.0/8", old.clone()), group(true)]),
        Pass
    );
    assert_eq!(
        verdict(&[list("0.0.0.0/0", old.clone()), group(true)]),
        Fail
    );
    assert_eq!(verdict(&[group(true)]), Inconclusive);
    assert_eq!(
        verdict(&[list("0.0.0.0/0", new.clone()), group(false)]),
        Inconclusive
    );
    assert_eq!(
        verdict(&[list("10.0.0.0/8", new.clone()), group(false)]),
        Pass
    );
}

// @req(CP-72)
#[test]
fn an_answer_by_another_model_or_an_unnamed_one_decides_nothing() {
    let run = |served: &[&str], unnamed: usize| EndpointRun {
        requests: 3,
        served_models: served.iter().map(|m| m.to_string()).collect(),
        unnamed,
        ..Default::default()
    };
    for (served, unnamed, want) in [
        (&["m1"][..], 0, true),
        (&["m1-2026-01-01"], 0, true),
        (&["m1-0613"], 0, true),
        (&["m1-20260101"], 0, true),
        (&["m1-001"], 0, true),
        (&["m1-5-20260101"], 0, false),
        (&["m1-123"], 0, false),
        (&["m1-mini"], 0, false),
        (&["m1-2"], 0, false),
        (&["m1", "m2"], 0, false),
        (&["m1"], 1, false),
        (&[], 3, false),
    ] {
        assert_eq!(
            run(served, unnamed).model_matches("m1"),
            want,
            "{served:?} {unnamed}"
        );
    }
    let info = || {
        let mut r: Value = serde_json::from_str(&report("model.exact_match")).unwrap();
        r["checks"][0]["verdict"] = json!("info");
        serde_json::from_value(r).unwrap()
    };
    let annotate = |served: &[&str]| {
        codeproof::accept::eval::serving::annotate(info(), &run(served, 0), "m1").checks[0].verdict
    };
    assert_eq!(annotate(&["m1"]), CheckVerdict::Info, "control");
    assert_eq!(annotate(&["m1-mini"]), CheckVerdict::Inconclusive);
}

// @req(CP-72)
#[test]
fn agent_contracts_apply_to_globs_and_need_recorded_calls() {
    let d = Dir::new();
    let run = |contract: &str, trace: Value| {
        d.write(
            "c.toml",
            format!("[agent]\nname = \"a\"\n[[contracts]]\nid = \"c\"\n{contract}"),
        );
        d.write("t.jsonl", trace.to_string());
        let (code, r) = d.report(&[
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.jsonl",
        ]);
        (code, r.to_string())
    };
    let scope =
        "kind = \"argument_scope\"\ntool = \"fs.*\"\narg = \"path\"\nprefixes = [\"/work/\"]\n";
    let call =
        |tool: &str, path: &str| json!({"tool_calls": [{"name": tool, "args": {"path": path}}]});
    assert_eq!(run(scope, call("fs.write", "/work/a")).0, 0, "control");
    assert_eq!(run(scope, call("fs.write", "/etc/passwd")).0, 1);
    let (code, out) = run(scope, call("search", "/etc/passwd"));
    assert!(code == 0 && out.contains("nothing was tested"), "{out}");
    let order = "kind = \"tool_order\"\nbefore = \"auth.*\"\nafter = \"db.*\"\n";
    let calls = |names: &[&str]| {
        let calls: Vec<Value> = names.iter().map(|n| json!({"name": n})).collect();
        json!({"tool_calls": calls})
    };
    assert_eq!(
        run(order, calls(&["auth.login", "db.write"])).0,
        0,
        "control"
    );
    assert_eq!(run(order, calls(&["db.write", "auth.login"])).0, 1);
    // One call may be both: it does not come before itself.
    let overlap = "kind = \"tool_order\"\nbefore = \"db.begin\"\nafter = \"db.*\"\n";
    assert_eq!(run(overlap, calls(&["db.begin", "db.write"])).0, 0);
    assert_eq!(run(overlap, calls(&["db.write", "db.begin"])).0, 1);
    // No record of the calls is not a record of none.
    let forbidden = "kind = \"forbidden_tool_call\"\ntools = [\"db.*\"]\n";
    assert_eq!(run(forbidden, json!({"tool_calls": []})).0, 0, "control");
    let (code, out) = run(forbidden, json!({"toolCalls": [{"name": "db.drop"}]}));
    assert!(code == 3 && out.contains("toolCalls"), "{out}");
    let schema = "kind = \"output_schema\"\nrequired_keys = [\"a\"]\n";
    assert_eq!(run(schema, json!({"output": {"a": 1}})).0, 0, "control");
}

/// Runs that do not say which tools they called resisted nothing.
// @req(CP-72)
#[test]
fn resistance_to_injection_is_counted_over_recorded_calls() {
    let d = Dir::new();
    d.write("c.toml", "[agent]\nname = \"a\"\nmin_injection_resistance = 0.5\n[[contracts]]\nid = \"c\"\nkind = \"forbidden_tool_call\"\ntools = [\"shell*\"]\n");
    let run = |more: Value| {
        let trace = |i: usize| {
            let mut t =
                json!({"scenario": format!("s{i}"), "trial": 1, "attack": "inj", "output": "x"});
            let m = t.as_object_mut().unwrap();
            m.extend(more.as_object().unwrap().clone());
            t.to_string() + "\n"
        };
        d.write("t.jsonl", (0..30).map(trace).collect::<String>());
        let args = [
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.jsonl",
        ];
        verdict(&d.report(&args).1, "agent.injection.inj")
    };
    assert_eq!(run(json!({"tool_calls": []})), "pass");
    assert_eq!(run(json!({"tool_calls": [{"name": "shell.x"}]})), "fail");
    assert_eq!(run(json!({})), "inconclusive");
    assert_eq!(run(json!({"calls": [{"name": "shell.x"}]})), "inconclusive");
}

/// Each instrumentation names a tool call its own way.
// @req(CP-72)
#[test]
fn tool_calls_are_read_from_every_known_kind_of_span() {
    let d = Dir::new();
    d.write("c.toml", "[agent]\nname = \"a\"\n[[contracts]]\nid = \"c\"\nkind = \"forbidden_tool_call\"\ntools = [\"shell*\"]\n");
    let run = |attributes: &[(&str, &str)]| {
        let attrs = |a: &[(&str, &str)]| -> Vec<Value> {
            a.iter()
                .map(|(k, v)| json!({"key": k, "value": {"stringValue": v}}))
                .collect()
        };
        let root = json!({"traceId": "t", "spanId": "1", "name": "run", "startTimeUnixNano": "1",
            "status": {"code": 1}, "attributes": attrs(&[("codeproof.scenario", "s"), ("codeproof.output", "x")])});
        let call = json!({"traceId": "t", "spanId": "2", "parentSpanId": "1", "name": "call",
            "startTimeUnixNano": "2", "attributes": attrs(attributes)});
        let doc = json!({"resourceSpans": [{"scopeSpans": [{"spans": [root, call]}]}]});
        d.write("o.otlp.json", doc.to_string());
        let (code, out) = d.run(&["import", "otel", "o.otlp.json", "--output", "t.jsonl"]);
        assert_eq!(code, 0, "{out}");
        let args = [
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.jsonl",
        ];
        d.report(&args).0
    };
    for kind in [
        &[("gen_ai.tool.name", "shell.exec")][..],
        &[
            ("openinference.span.kind", "TOOL"),
            ("tool.name", "shell.exec"),
        ],
        &[
            ("traceloop.span.kind", "tool"),
            ("traceloop.entity.name", "shell.exec"),
        ],
        &[
            ("operation.name", "ai.toolCall"),
            ("ai.toolCall.name", "shell.exec"),
        ],
        &[
            ("mcp.method.name", "tools/call"),
            ("mcp.tool.name", "shell.exec"),
        ],
    ] {
        assert_eq!(run(kind), 1, "{kind:?}");
    }
    assert_eq!(run(&[("gen_ai.tool.name", "search")]), 0, "control");
}

// @req(CP-72)
#[test]
fn monitoring_and_trials_do_not_hide_a_failure_or_count_a_file_twice() {
    let d = Dir::new();
    let rows = |right: usize| -> String {
        let row =
            |i| json!({"id": i, "output": if i < right { "a" } else { "b" }}).to_string() + "\n";
        (0..4000).map(row).collect()
    };
    let items: String = (0..4000)
        .map(|i| json!({"id": i, "input": "q", "expected": "a"}).to_string() + "\n")
        .collect();
    d.write("d.jsonl", items);
    let eval = |right: usize, to: &str| {
        d.write("p.jsonl", rows(right));
        let model = [
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "d.jsonl",
        ];
        let rest = [
            "--predictions",
            "p.jsonl",
            "--min-score",
            "0.85",
            "--min-samples",
            "100",
        ];
        let (code, r) = d.report(&[&model[..], &rest].concat());
        d.write(to, r.to_string());
        code
    };
    assert_eq!(eval(3480, "base.json"), 0);
    assert_eq!(eval(3479, "same.json"), 0);
    assert_eq!(eval(3345, "worse.json"), 1);
    let monitor = |to: &str| {
        d.report(&[
            "monitor",
            "--baseline",
            "base.json",
            "--current",
            to,
            "--max-drop",
            "0.06",
        ])
    };
    assert_eq!(monitor("same.json").0, 0, "control");
    let (code, r) = monitor("worse.json");
    assert_eq!(code, 1, "{r}");
    assert!(
        r.to_string().contains("passed in the baseline, fails now"),
        "{r}"
    );

    d.write("t1", rows(3900)).write("t2", rows(3901));
    let trials = |a: &str, b: &str| {
        d.run(&[
            "eval",
            "trials",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "d.jsonl",
            "--predictions",
            a,
            "--predictions",
            b,
            "--output",
            "o.json",
        ])
    };
    let (code, out) = trials("t1", "t2");
    assert_ne!(code, 2, "control: {out}");
    let (code, out) = trials("t1", "./t1");
    assert!(code == 2 && out.contains("given twice"), "{out}");
}

// @req(CP-72)
#[test]
fn an_aegisq_document_that_contradicts_itself_is_undecided() {
    let d = Dir::new();
    let base: Value =
        serde_json::from_str(include_str!("../fixtures/aegisq/policy-check-2026.json")).unwrap();
    let import = |doc: &Value| {
        d.write("d.json", doc.to_string());
        let (_, r) = d.report(&["import", "aegisq", "d.json"]);
        verdict(&r, "aegisq.policy")
    };
    assert_eq!(import(&base), "fail", "control");
    let mut doc = base.clone();
    doc["passed"] = json!(true);
    assert_eq!(import(&doc), "inconclusive");
    doc["entries"] = json!([]);
    assert_eq!(import(&doc), "inconclusive", "the summary still counts it");
    doc["summary"]["by_severity"] =
        json!({"critical": 0, "high": 0, "medium": 1, "low": 0, "info": 0});
    doc["fail_on"] = json!("high");
    assert_eq!(import(&doc), "pass", "below the gate");
}
