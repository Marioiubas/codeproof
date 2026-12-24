//! v0.35: one rule registry, frozen contracts (CP-63).
//!
//! The rule registry is the only source of the README table, `explain`,
//! docs/RULES.md and the SARIF rule metadata; every artifact this release
//! writes validates against its committed JSON Schema; artifacts written by
//! every release from 0.23 load (or are refused by version, never misread);
//! and the exit-code table in docs/EXIT_CODES.md holds for every command.

use codeproof::accept::{evidence, fleet, gate, intelos, pack, policy, translog};
use codeproof::rules::RULES;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A log with one intact entry that this release refuses to append, because
/// it could not read it again.
fn log_as_a_newer_release(log: &Path, kind: &str, record: &str) {
    let e = translog::append(log, kind, record.as_bytes()).unwrap_err();
    assert!(format!("{e:#}").contains("not supported"), "{e:#}");
    assert!(!log.exists());
    let mut e = translog::append(log, "policy", b"{}").unwrap();
    e.kind = kind.into();
    e.record = record.into();
    e.record_sha256 = evidence::sha256_hex(record.as_bytes());
    e.hash = evidence::sha256_hex(
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            e.schema, e.seq, e.prev, e.kind, e.record_sha256, e.appended_at
        )
        .as_bytes(),
    );
    std::fs::write(log, serde_json::to_string(&e).unwrap() + "\n").unwrap();
}

/// Runs the binary with no colour and closed stdin.
fn run_in(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    run_stdin(dir, args, "")
}

fn run_stdin(dir: &Path, args: &[&str], stdin: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    run_in(&repo(), args)
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if e.file_name() == "target" {
            continue;
        }
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn read_json(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

// ---------------------------------------------------------------------------
// The rule registry.

// @req(CP-63)
#[test]
fn generated_rule_docs_and_schemas_match_the_source() {
    let root = repo();
    let (code, _, err) = run(&["rules", "--sync-docs", root.to_str().unwrap(), "--check"]);
    assert_eq!(code, Some(0), "{err}");
    let schemas = root.join("schemas");
    let (code, _, err) = run(&["schema", "--write", schemas.to_str().unwrap(), "--check"]);
    assert_eq!(code, Some(0), "{err}");
}

// @req(CP-63)
#[test]
fn editing_the_generated_rule_table_by_hand_fails_the_check() {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(t.path().join("docs")).unwrap();
    std::fs::copy(repo().join("README.md"), t.path().join("README.md")).unwrap();
    std::fs::copy(repo().join("docs/RULES.md"), t.path().join("docs/RULES.md")).unwrap();
    let root = t.path().to_str().unwrap();
    assert_eq!(run(&["rules", "--sync-docs", root, "--check"]).0, Some(0));

    let readme = std::fs::read_to_string(t.path().join("README.md")).unwrap();
    let cp001 = RULES.iter().find(|r| r.id == "CP001").unwrap();
    assert!(readme.contains(cp001.slug), "README lists CP001 by slug");
    let edited = readme.replacen(cp001.slug, "something_else", 1);
    std::fs::write(t.path().join("README.md"), &edited).unwrap();
    let (code, _, err) = run(&["rules", "--sync-docs", root, "--check"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("README.md"), "{err}");
    // `--check` writes nothing.
    assert_eq!(
        std::fs::read_to_string(t.path().join("README.md")).unwrap(),
        edited
    );
    // Syncing restores the generated text, and only that.
    assert_eq!(run(&["rules", "--sync-docs", root]).0, Some(0));
    assert_eq!(
        std::fs::read_to_string(t.path().join("README.md")).unwrap(),
        readme
    );

    // A README checked out with CRLF line endings is still current, and
    // syncing it keeps CRLF.
    let crlf = readme.replace('\n', "\r\n");
    std::fs::write(t.path().join("README.md"), &crlf).unwrap();
    assert_eq!(run(&["rules", "--sync-docs", root, "--check"]).0, Some(0));
    assert_eq!(run(&["rules", "--sync-docs", root]).0, Some(0));
    assert_eq!(
        std::fs::read_to_string(t.path().join("README.md")).unwrap(),
        crlf
    );
    // Two generated blocks are refused: the second would never be checked.
    let begin = "<!-- BEGIN GENERATED: rules (codeproof rules --sync-docs .) -->";
    let block = &readme[readme.find(begin).unwrap()..];
    std::fs::write(t.path().join("README.md"), format!("{readme}\n{block}")).unwrap();
    let (code, _, err) = run(&["rules", "--sync-docs", root, "--check"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("more than one"), "{err}");
    std::fs::write(t.path().join("README.md"), &readme).unwrap();

    // A stale docs/RULES.md is caught too.
    std::fs::write(t.path().join("docs/RULES.md"), "old\n").unwrap();
    let (code, _, err) = run(&["rules", "--sync-docs", root, "--check"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("RULES.md"), "{err}");
}

// @req(CP-63)
#[test]
fn every_rule_reaches_readme_explain_rules_md_and_sarif_from_one_entry() {
    let readme = std::fs::read_to_string(repo().join("README.md")).unwrap();
    let rules_md = std::fs::read_to_string(repo().join("docs/RULES.md")).unwrap();
    let (code, all, _) = run(&["explain", "all"]);
    assert_eq!(code, Some(0));

    // SARIF from a real scan carries the registry's metadata for every rule,
    // including the ones the scan did not trigger.
    let t = tempfile::tempdir().unwrap();
    let sarif_path = t.path().join("out.sarif");
    let (code, _, err) = run(&[
        "--color",
        "never",
        "scan",
        "fixtures/demo-auth",
        "--format",
        "sarif",
        "--output",
        sarif_path.to_str().unwrap(),
    ]);
    assert!(matches!(code, Some(0) | Some(1)), "{err}");
    let sarif = read_json(&sarif_path);
    let driver_rules = sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .expect("SARIF rules")
        .clone();
    let ids: Vec<&str> = driver_rules
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    let want: Vec<&str> = RULES.iter().map(|r| r.id).collect();
    assert_eq!(ids, want, "SARIF lists every registry rule, in order");

    for r in RULES {
        assert!(readme.contains(&format!("`{}`", r.id)), "README: {}", r.id);
        assert!(
            readme.contains(&format!("`{}`", r.slug)),
            "README: {}",
            r.slug
        );
        assert!(
            rules_md.contains(&format!("## {} {}", r.id, r.name)),
            "RULES.md: {}",
            r.id
        );
        assert!(
            rules_md.contains(r.false_positives),
            "RULES.md limits: {}",
            r.id
        );

        let (code, one, _) = run(&["explain", &r.id.to_lowercase()]);
        assert_eq!(code, Some(0), "explain {}", r.id);
        for text in [r.name, r.slug, r.detects, r.rationale, r.remediation] {
            assert!(one.contains(text), "explain {} lacks {text:?}", r.id);
        }
        assert!(all.contains(r.detects), "explain all: {}", r.id);
        // By slug as well as by id.
        assert_eq!(run(&["explain", r.slug]).1, one, "explain {}", r.slug);

        let s = driver_rules.iter().find(|d| d["id"] == r.id).unwrap();
        assert_eq!(s["name"], r.slug);
        assert_eq!(s["shortDescription"]["text"], r.name);
        assert!(
            s["fullDescription"]["text"]
                .as_str()
                .unwrap()
                .starts_with(r.detects),
            "{}",
            r.id
        );
        assert_eq!(
            s["defaultConfiguration"]["level"],
            r.severity.sarif_level(),
            "{}",
            r.id
        );
        assert!(
            s["help"]["text"].as_str().unwrap().contains(r.remediation),
            "{}",
            r.id
        );
    }

    // Only per-file findings can be suppressed inline.
    for r in RULES {
        let inline = !matches!(r.id, "CP010" | "CP011" | "CP014" | "CP100" | "CP101");
        assert_eq!(r.suppressible(), inline, "{}", r.id);
        let (_, one, _) = run(&["explain", r.id]);
        assert_eq!(
            one.contains("codeproof:ignore["),
            inline,
            "explain {}",
            r.id
        );
    }

    // An unknown rule names the registry's real range.
    let (code, _, err) = run(&["explain", "CP999"]);
    assert_eq!(code, Some(2));
    assert!(err.contains(&codeproof::rules::id_summary()), "{err}");
}

// ---------------------------------------------------------------------------
// Schemas.

/// The committed schema for an artifact, compiled.
fn validator(name: &str) -> jsonschema::Validator {
    let schema = read_json(&repo().join("schemas").join(format!("{name}.schema.json")));
    jsonschema::meta::validate(&schema)
        .unwrap_or_else(|e| panic!("{name}.schema.json is not a valid JSON Schema: {e}"));
    jsonschema::validator_for(&schema).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The artifact as JSON: TOML artifacts are converted, as their schema
/// describes the TOML document's JSON form.
fn instance(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap();
    if path.extension().is_some_and(|e| e == "toml") {
        toml::from_str::<Value>(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    } else {
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }
}

fn assert_valid(name: &str, path: &Path) {
    let v = validator(name);
    let inst = instance(path);
    let errors: Vec<String> = v
        .iter_errors(&inst)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .take(5)
        .collect();
    assert!(
        errors.is_empty(),
        "{} does not validate against {name}.schema.json: {errors:#?}",
        path.display()
    );
}

/// File name in a fixture/output directory → schema name.
const KINDS: &[(&str, &str)] = &[
    ("verification-report.json", "verification-report"),
    ("acceptance-report.json", "acceptance-report"),
    ("decision.json", "decision"),
    ("policy.toml", "policy"),
    ("approval.json", "approval"),
    ("pack-manifest.toml", "pack-manifest"),
    ("pack-bundle.json", "pack-bundle"),
    ("log-entry.json", "log-entry"),
    ("log-checkpoint.json", "log-checkpoint"),
    ("fleet-report.json", "fleet-report"),
    ("intelos-envelope.json", "intelos-envelope"),
    ("intelos-envelope-decision.json", "intelos-envelope"),
];

// @req(CP-63)
#[test]
fn every_published_schema_is_committed_valid_and_versioned() {
    let mut committed: Vec<String> = std::fs::read_dir(repo().join("schemas"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    committed.sort();
    let mut names: Vec<String> = codeproof::schemas::artifacts()
        .iter()
        .map(|a| a.file_name())
        .collect();
    names.sort();
    assert_eq!(committed, names);
    for a in codeproof::schemas::artifacts() {
        let s = a.schema();
        assert_eq!(s["x-codeproof-version"], a.current_version);
        assert_eq!(s["x-codeproof-version-field"], a.version_field);
        assert!(
            s["$schema"].as_str().unwrap().contains("2020-12"),
            "{}",
            a.name
        );
        let _ = validator(a.name);
        // `schema <NAME>` prints the committed document.
        let (code, out, _) = run(&["schema", a.name]);
        assert_eq!(code, Some(0));
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), s);
    }
    // Every kind the compatibility tests cover has a schema, and every
    // schema is covered.
    let covered: std::collections::BTreeSet<&str> = KINDS.iter().map(|k| k.1).collect();
    let published: std::collections::BTreeSet<&str> = codeproof::schemas::artifacts()
        .iter()
        .map(|a| a.name)
        .collect();
    assert_eq!(covered, published);
    // A stray schema file is never reported as written, and fails the check.
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().to_str().unwrap();
    assert_eq!(run(&["schema", "--write", dir]).0, Some(0));
    assert_eq!(run(&["schema", "--write", dir, "--check"]).0, Some(0));
    std::fs::write(t.path().join("gone.schema.json"), "{}").unwrap();
    for args in [
        vec!["schema", "--write", dir],
        vec!["schema", "--write", dir, "--check"],
    ] {
        let (code, out, err) = run(&args);
        assert_eq!(code, Some(2), "{args:?}");
        assert!(
            err.contains("gone.schema.json") && !out.contains("Wrote"),
            "{out}{err}"
        );
    }
    let (code, _, err) = run(&["schema", "no-such-artifact"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("verification-report"), "{err}");
}

// @req(CP-63)
#[test]
fn a_schema_rejects_an_artifact_that_breaks_its_contract() {
    // Positive controls: the schemas are not vacuous.
    let f = repo().join("fixtures/compat/0.35.0");
    let t = tempfile::tempdir().unwrap();
    type Breaker = fn(&mut Value);
    let cases: &[(&str, &str, Breaker)] = &[
        ("decision.json", "decision", |v| {
            v["outcome"] = "maybe".into();
        }),
        ("acceptance-report.json", "acceptance-report", |v| {
            v.as_object_mut().unwrap().remove("checks");
        }),
        ("verification-report.json", "verification-report", |v| {
            v["verdict"] = 7.into();
        }),
        ("intelos-envelope.json", "intelos-envelope", |v| {
            v["status"] = "great".into();
        }),
        ("intelos-envelope.json", "intelos-envelope", |v| {
            v["source"] = "Not Valid".into();
        }),
        ("log-entry.json", "log-entry", |v| {
            v["extra"] = true.into();
        }),
        ("approval.json", "approval", |v| {
            v["version"] = "two".into();
        }),
        ("fleet-report.json", "fleet-report", |v| {
            v["repositories"] = 1.into();
        }),
        ("pack-bundle.json", "pack-bundle", |v| {
            v["files"] = "none".into();
        }),
        ("log-checkpoint.json", "log-checkpoint", |v| {
            v["size"] = "ten".into();
        }),
    ];
    for (file, name, break_it) in cases {
        let mut v = read_json(&f.join(file));
        break_it(&mut v);
        let p = t.path().join(file);
        std::fs::write(&p, v.to_string()).unwrap();
        assert!(
            !validator(name).is_valid(&v),
            "{name} accepted a broken {file}"
        );
    }
    // The version fields carry the versions the loaders accept, so a
    // validator refuses a newer format just as the loader does.
    for (file, name, field, bad) in [
        (
            "decision.json",
            "decision",
            "schema_version",
            serde_json::json!("2.0.0"),
        ),
        (
            "acceptance-report.json",
            "acceptance-report",
            "schema_version",
            serde_json::json!("0.9.0"),
        ),
        (
            "verification-report.json",
            "verification-report",
            "schema_version",
            serde_json::json!("1.0.0"),
        ),
        (
            "log-entry.json",
            "log-entry",
            "schema",
            serde_json::json!("codeproof-log/2"),
        ),
        (
            "log-checkpoint.json",
            "log-checkpoint",
            "schema",
            serde_json::json!("codeproof-log-checkpoint/2"),
        ),
        (
            "pack-bundle.json",
            "pack-bundle",
            "schema",
            serde_json::json!("codeproof-pack/2"),
        ),
        (
            "fleet-report.json",
            "fleet-report",
            "schema",
            serde_json::json!("codeproof-fleet/2"),
        ),
        ("approval.json", "approval", "version", serde_json::json!(3)),
    ] {
        let mut v = read_json(&f.join(file));
        assert!(validator(name).is_valid(&v), "{file}");
        v[field] = bad;
        assert!(
            !validator(name).is_valid(&v),
            "{name} accepted {field} {}",
            v[field]
        );
    }
    let env = read_json(&f.join("intelos-envelope.json"));
    let mut broken = Vec::new();
    let mut e = env.clone();
    e["detail"]["spec"] = "intelligence.os/evidence/v2".into();
    broken.push(e);
    let mut e = env.clone();
    e.as_object_mut().unwrap().remove("detail");
    broken.push(e);
    let mut e = env.clone();
    e["subject"] = " ".into();
    broken.push(e);
    for e in broken {
        assert!(!validator("intelos-envelope").is_valid(&e), "{e}");
    }
    // A serde alias the loader accepts is in the schema too.
    let mut pol = instance(&f.join("policy.toml"));
    pol["rules"][0]["min_level"] = "proven".into();
    assert!(validator("policy").is_valid(&pol));
    pol["rules"][0]["min_level"] = "certain".into();
    assert!(!validator("policy").is_valid(&pol));
    let mut pol = instance(&f.join("policy.toml"));
    pol["policy"]["schema_version"] = "3".into();
    assert!(!validator("policy").is_valid(&pol));

    for (file, name) in [
        ("policy.toml", "policy"),
        ("pack-manifest.toml", "pack-manifest"),
    ] {
        let mut v = instance(&f.join(file));
        let table = if name == "policy" { "policy" } else { "pack" };
        v[table].as_object_mut().unwrap().remove("name");
        assert!(!validator(name).is_valid(&v), "{name} accepted no name");
    }
}

// ---------------------------------------------------------------------------
// Artifacts this build writes.

/// Writes one artifact of every kind into `out` with this build, the way a
/// user would, asserting each command's exit code on the way.
fn write_every_artifact(out: &Path) {
    let t = tempfile::tempdir().unwrap();
    let w = t.path();
    let r = w.join("repo");
    copy_dir(&repo().join("fixtures/demo-auth"), &r);
    std::fs::create_dir_all(r.join("golden")).unwrap();
    std::fs::write(r.join("golden/data.txt"), "one\n").unwrap();
    git(&r, &["init", "-q"]);
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-qm", "base"]);
    std::fs::write(r.join("golden/data.txt"), "two\n").unwrap();
    git(&r, &["commit", "-qam", "change golden"]);

    let s = |p: &Path| p.to_str().unwrap().to_string();
    let o = |n: &str| s(&out.join(n));
    let step = |args: &[String], want: i32| {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, _, err) = run_in(w, &a);
        assert_eq!(code, Some(want), "{a:?}: {err}");
    };
    let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();

    step(&v(&["keygen", "--out-dir", "gatek"]), 0);
    step(&v(&["keygen", "--out-dir", "reviewerk"]), 0);
    let gk = "gatek/codeproof-ed25519.pem";
    let gp = "gatek/codeproof-ed25519.pub.pem";
    let rk = "reviewerk/codeproof-ed25519.pem";
    let rp = "reviewerk/codeproof-ed25519.pub.pem";

    step(
        &[
            v(&["verify", "repo", "--format", "json", "--output"]),
            vec![o("verification-report.json")],
        ]
        .concat(),
        1,
    );
    step(
        &[
            v(&["evidence", "--from"]),
            vec![
                o("verification-report.json"),
                "--output".into(),
                o("acceptance-report.json"),
            ],
        ]
        .concat(),
        0,
    );
    std::fs::write(
        out.join("policy.toml"),
        "[policy]\nname = \"compat\"\nversion = \"1.0.0\"\nschema_version = \"1\"\n\n\
         [[rules]]\nid = \"suite\"\nchecks = \"tests.*\"\n\n[protect]\npaths = [\"golden/**\"]\n",
    )
    .unwrap();
    step(
        &[
            v(&["approve", "--policy"]),
            vec![o("policy.toml")],
            v(&[
                "--repo",
                "repo",
                "--diff",
                "HEAD~1",
                "--approved-by",
                "reviewer",
                "--sign-key",
                rk,
                "--output",
            ]),
            vec![o("approval.json")],
        ]
        .concat(),
        0,
    );
    let (code, _, err) = run_in(
        w,
        &[
            "gate",
            "--policy",
            &o("policy.toml"),
            "--report",
            &o("acceptance-report.json"),
            "--repo",
            "repo",
            "--diff",
            "HEAD~1",
            "--approval",
            &o("approval.json"),
            "--approver-key",
            rp,
            "--sign-key",
            gk,
            "--decision-out",
            &o("decision.json"),
        ],
    );
    assert!(matches!(code, Some(0 | 1 | 3)), "gate: {err}");
    std::fs::copy(w.join(gp), out.join("gate.pub.pem")).unwrap();

    let pk = w.join("pk");
    std::fs::create_dir_all(pk.join("data")).unwrap();
    let manifest = "[pack]\nname = \"compat-pack\"\nversion = \"1.0.0\"\nschema_version = \"1\"\n\
                    kinds = [\"benchmark\"]\nlicence = \"CC-BY-4.0\"\nsummary = \"compatibility fixture\"\n\n\
                    [provenance]\nsource = \"generated\"\n";
    std::fs::write(pk.join("codeproof-pack.toml"), manifest).unwrap();
    std::fs::write(out.join("pack-manifest.toml"), manifest).unwrap();
    std::fs::write(
        pk.join("data/set.jsonl"),
        "{\"id\":1,\"input\":\"a\",\"expected\":\"a\"}\n",
    )
    .unwrap();
    step(
        &[
            v(&["pack", "build", "pk", "-o"]),
            vec![o("pack-bundle.json")],
        ]
        .concat(),
        0,
    );

    step(
        &[
            v(&["audit", "append", "--kind", "decision", "log.jsonl"]),
            vec![o("decision.json")],
        ]
        .concat(),
        0,
    );
    let log = std::fs::read_to_string(w.join("log.jsonl")).unwrap();
    std::fs::write(out.join("log-entry.json"), log.lines().next().unwrap()).unwrap();
    step(
        &[
            v(&["audit", "checkpoint", "--sign-key", gk, "-o"]),
            vec![o("log-checkpoint.json"), "log.jsonl".into()],
        ]
        .concat(),
        0,
    );

    std::fs::create_dir_all(w.join("fleet/r1")).unwrap();
    std::fs::copy(
        out.join("acceptance-report.json"),
        w.join("fleet/r1/acceptance-report.json"),
    )
    .unwrap();
    std::fs::write(
        w.join("fleet/repos.txt"),
        format!("r1 {}\n", w.join("fleet/r1").display()),
    )
    .unwrap();
    step(
        &[
            v(&[
                "fleet",
                "report",
                "--repos",
                "fleet/repos.txt",
                "--format",
                "json",
                "-o",
            ]),
            vec![o("fleet-report.json")],
        ]
        .concat(),
        0,
    );
    step(
        &[
            v(&["export", "intelos", "--from"]),
            vec![
                o("acceptance-report.json"),
                "--output".into(),
                o("intelos-envelope.json"),
            ],
        ]
        .concat(),
        0,
    );
    step(
        &[
            v(&["export", "intelos", "--decision"]),
            vec![
                o("decision.json"),
                "--output".into(),
                o("intelos-envelope-decision.json"),
            ],
        ]
        .concat(),
        0,
    );
}

// @req(CP-63)
#[test]
fn every_artifact_this_release_writes_validates_against_its_schema() {
    let out = tempfile::tempdir().unwrap();
    write_every_artifact(out.path());
    for (file, name) in KINDS {
        let p = out.path().join(file);
        assert!(p.exists(), "this release wrote no {file}");
        assert_valid(name, &p);
    }
    // The versions are the ones the schemas name.
    for (file, name) in KINDS {
        let a = codeproof::schemas::find(name).unwrap();
        let mut v = instance(&out.path().join(file));
        for part in a.version_field.split('.') {
            v = v[part].clone();
        }
        if !a.toml {
            let found = v
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string());
            assert_eq!(found, a.current_version, "{file}: {}", a.version_field);
        }
    }
    // The default envelope is v1.
    let env = read_json(&out.path().join("intelos-envelope.json"));
    assert_eq!(env["detail"]["spec"], intelos::DETAIL_SPEC_V1);
}

// ---------------------------------------------------------------------------
// Artifacts written by earlier releases.

const RELEASES: &[&str] = &[
    "0.23.0", "0.27.0", "0.31.0", "0.32.0", "0.33.0", "0.34.0", "0.35.0", "0.39.0",
];

fn fixture(ver: &str) -> PathBuf {
    repo().join("fixtures/compat").join(ver)
}

/// Loads every artifact in a release's fixture directory through the same
/// code the commands use. Returns the kinds it found.
fn load_all(dir: &Path) -> Vec<&'static str> {
    let mut found = Vec::new();
    let has = |f: &str| dir.join(f).exists();
    if has("verification-report.json") {
        let raw = std::fs::read_to_string(dir.join("verification-report.json")).unwrap();
        serde_json::from_str::<codeproof::model::VerificationReport>(&raw).unwrap();
        evidence::load_any_report(&dir.join("verification-report.json")).unwrap();
        found.push("verification-report");
    }
    if has("acceptance-report.json") {
        evidence::load_any_report(&dir.join("acceptance-report.json")).unwrap();
        found.push("acceptance-report");
    }
    if has("decision.json") {
        let d: gate::Decision =
            serde_json::from_value(read_json(&dir.join("decision.json"))).unwrap();
        assert!(
            d.verify(Some(&dir.join("gate.pub.pem"))).unwrap(),
            "{}: the decision's digest and signature still verify",
            dir.display()
        );
        found.push("decision");
    }
    if has("policy.toml") {
        policy::Policy::parse(&std::fs::read_to_string(dir.join("policy.toml")).unwrap()).unwrap();
        found.push("policy");
    }
    if has("approval.json") {
        let a: gate::Approval =
            serde_json::from_value(read_json(&dir.join("approval.json"))).unwrap();
        a.signed_message().unwrap();
        found.push("approval");
    }
    if has("pack-manifest.toml") {
        let m: pack::Manifest =
            toml::from_str(&std::fs::read_to_string(dir.join("pack-manifest.toml")).unwrap())
                .unwrap();
        m.validate().unwrap();
        found.push("pack-manifest");
    }
    if has("pack-bundle.json") {
        pack::load_bundle_bytes(&std::fs::read(dir.join("pack-bundle.json")).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        found.push("pack-bundle");
    }
    if has("log-entry.json") {
        let e: translog::Entry =
            serde_json::from_value(read_json(&dir.join("log-entry.json"))).unwrap();
        assert_eq!(translog::verify_entries(&[e]), Ok(1));
        found.push("log-entry");
    }
    if has("log-checkpoint.json") {
        serde_json::from_value::<translog::Checkpoint>(read_json(&dir.join("log-checkpoint.json")))
            .unwrap();
        found.push("log-checkpoint");
    }
    if has("fleet-report.json") {
        serde_json::from_value::<fleet::FleetReport>(read_json(&dir.join("fleet-report.json")))
            .unwrap();
        found.push("fleet-report");
    }
    for f in ["intelos-envelope.json", "intelos-envelope-decision.json"] {
        if has(f) {
            serde_json::from_value::<intelos::Envelope>(read_json(&dir.join(f)))
                .unwrap()
                .validate()
                .unwrap();
            found.push("intelos-envelope");
        }
    }
    found
}

// @req(CP-63)
#[test]
fn artifacts_from_every_release_since_0_23_load_and_validate() {
    for ver in RELEASES {
        let dir = fixture(ver);
        let version = std::fs::read_to_string(dir.join("VERSION")).unwrap();
        assert!(version.contains(ver), "{ver}: {version}");
        let found = load_all(&dir);
        // Every release wrote every kind it had: audit and fleet arrived in
        // 0.32; every other kind is older than 0.23.
        let mut want = 12;
        if ver < &"0.32.0" {
            want -= 3;
            let skipped = std::fs::read_to_string(dir.join("SKIPPED")).unwrap();
            assert_eq!(
                skipped.split_whitespace().collect::<Vec<_>>(),
                ["audit", "fleet"]
            );
        }
        assert_eq!(found.len(), want, "{ver}: {found:?}");
        // The Backstage plugin's own schema reads every release's fleet
        // report too: one contract for codeproof-fleet/1.
        if dir.join("fleet-report.json").exists() {
            let backstage =
                read_json(&repo().join("integrations/backstage/fleet-report.schema.json"));
            let fleet = read_json(&dir.join("fleet-report.json"));
            let errors: Vec<String> = jsonschema::validator_for(&backstage)
                .unwrap()
                .iter_errors(&fleet)
                .map(|e| e.to_string())
                .collect();
            assert!(errors.is_empty(), "{ver}: {errors:?}");
        }
        for (file, name) in KINDS {
            let p = dir.join(file);
            if p.exists() {
                assert_valid(name, &p);
            }
        }
    }
}

// The 0.35 PR passed locally and failed in CI because `.gitignore` held
// back the fixtures' public keys: a fixture that exists only on one
// machine proves nothing. Every fixture file must be committable, and no
// fixture may hold a private key.
// @req(CP-63)
#[test]
fn compat_fixtures_are_all_committed_and_hold_only_public_keys() {
    let root = repo();
    for ver in RELEASES {
        let dir = fixture(ver);
        for key in ["gate.pub.pem", "reviewer.pub.pem"] {
            let p = dir.join(key);
            let text =
                std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            assert!(
                text.starts_with("-----BEGIN PUBLIC KEY-----"),
                "{} is not a public key",
                p.display()
            );
        }
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            let text = std::fs::read(&p).unwrap();
            assert!(
                !String::from_utf8_lossy(&text).contains("PRIVATE KEY"),
                "{} holds a private key",
                p.display()
            );
        }
    }
    // Outside a git checkout (a published crate) there is nothing to
    // compare against; inside one, nothing under fixtures/compat may be
    // ignored.
    let out = Command::new("git")
        .current_dir(&root)
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "fixtures/compat",
        ])
        .output();
    if let Ok(out) = out
        && out.status.success()
    {
        let ignored = String::from_utf8_lossy(&out.stdout);
        assert!(
            ignored.trim().is_empty(),
            "git ignores compat fixtures, so CI would not see them:\n{ignored}"
        );
    }
}

// @req(CP-63)
#[test]
fn old_artifacts_work_through_the_commands_that_read_them() {
    for ver in RELEASES {
        let dir = fixture(ver);
        let p = |f: &str| dir.join(f).to_str().unwrap().to_string();
        let (code, _, err) = run(&[
            "check-decision",
            &p("decision.json"),
            "--verify-key",
            &p("gate.pub.pem"),
        ]);
        assert!(matches!(code, Some(0 | 1 | 3)), "{ver}: {err}");
        let (code, _, err) = run(&["render", "--from", &p("verification-report.json")]);
        assert!(matches!(code, Some(0 | 1 | 3)), "{ver}: {err}");
        // An old report exports as a v1 envelope.
        let (code, out, err) = run(&["export", "intelos", "--from", &p("acceptance-report.json")]);
        assert_eq!(code, Some(0), "{ver}: {err}");
        let env: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(env["detail"]["spec"], intelos::DETAIL_SPEC_V1, "{ver}");
        if dir.join("log-checkpoint.json").exists() {
            let t = tempfile::tempdir().unwrap();
            let log = t.path().join("log.jsonl");
            let entry = std::fs::read_to_string(dir.join("log-entry.json")).unwrap();
            std::fs::write(&log, format!("{}\n", entry.trim_end())).unwrap();
            let (code, _, err) = run(&[
                "audit",
                "verify-log",
                log.to_str().unwrap(),
                "--checkpoint",
                &p("log-checkpoint.json"),
                "--key",
                &p("gate.pub.pem"),
            ]);
            assert_eq!(code, Some(0), "{ver}: {err}");
        }
    }
}

/// Writes `v` to a temporary file and returns it (kept alive by the dir).
fn write_tmp(t: &tempfile::TempDir, name: &str, text: &str) -> PathBuf {
    let p = t.path().join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn err_of<T>(r: anyhow::Result<T>) -> String {
    match r {
        Ok(_) => panic!("expected a refusal"),
        Err(e) => format!("{e:#}"),
    }
}

// @req(CP-63)
#[test]
fn an_artifact_from_a_newer_format_is_refused_by_its_version() {
    let f = fixture("0.35.0");
    let t = tempfile::tempdir().unwrap();

    // Semver-versioned JSON artifacts: another major (or 0.minor), or any
    // version newer than this release writes, is refused with a message
    // naming it; the version written, spelled loosely, is read.
    for (file, same, bogus) in [
        (
            "verification-report.json",
            "0.8",
            ["0.9.0", "1.0.0", "0.8.4", "x"],
        ),
        (
            "acceptance-report.json",
            "1.0",
            ["2.0.0", "0.9.0", "1.2.0", ""],
        ),
    ] {
        for v in bogus {
            let mut j = read_json(&f.join(file));
            j["schema_version"] = v.into();
            let p = write_tmp(&t, file, &j.to_string());
            let e = err_of(evidence::load_any_report(&p));
            assert!(
                e.contains(&format!("{v:?}")) && e.contains("not supported"),
                "{file} {v}: {e}"
            );
        }
        let mut j = read_json(&f.join(file));
        j["schema_version"] = same.into();
        let p = write_tmp(&t, file, &j.to_string());
        evidence::load_any_report(&p).unwrap();
    }
    for v in ["2.0.0", "0.1.0", "1.2.1"] {
        let mut j = read_json(&f.join("decision.json"));
        j["schema_version"] = v.into();
        let e = serde_json::from_value::<gate::Decision>(j.clone())
            .unwrap_err()
            .to_string();
        assert!(e.contains(&format!("{v:?}")), "decision {v}: {e}");
        // Through the command: refused, exit 2, naming the version.
        let p = write_tmp(&t, "decision.json", &j.to_string());
        let (code, _, err) = run(&["check-decision", p.to_str().unwrap()]);
        assert_eq!(code, Some(2));
        assert!(err.contains(v), "{err}");
    }

    // Approval v3.
    let mut a = read_json(&f.join("approval.json"));
    a["version"] = 3.into();
    let a: gate::Approval = serde_json::from_value(a).unwrap();
    assert!(a.signed_message().unwrap_err().contains("version 3"));

    // TOML: policy and pack manifest: the first version not read.
    let pol = std::fs::read_to_string(f.join("policy.toml"))
        .unwrap()
        .replace(
            "version = \"1.0.0\"",
            "version = \"1.0.0\"\nschema_version = \"3\"",
        );
    let e = err_of(policy::Policy::parse(&pol));
    assert!(e.contains("\"3\"") && e.contains("not supported"), "{e}");
    let man = std::fs::read_to_string(f.join("pack-manifest.toml"))
        .unwrap()
        .replace(
            "version = \"1.0.0\"",
            "version = \"1.0.0\"\nschema_version = \"2\"",
        );
    let m: pack::Manifest = toml::from_str(&man).unwrap();
    let e = err_of(m.validate());
    assert!(e.contains("\"2\"") && e.contains("not supported"), "{e}");

    // Pack bundle, log entry, checkpoint, envelope: the version string is
    // named in the refusal.
    let mut b = read_json(&f.join("pack-bundle.json"));
    b["schema"] = "codeproof-pack/2".into();
    let e = err_of(pack::load_bundle_bytes(b.to_string().as_bytes()).and_then(|b| b.validate()));
    assert!(e.contains("codeproof-pack/2"), "{e}");

    let mut entry = read_json(&f.join("log-entry.json"));
    entry["schema"] = "codeproof-log/2".into();
    let log = write_tmp(&t, "log.jsonl", &format!("{entry}\n"));
    let (code, out, err) = run(&["audit", "verify-log", log.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert!(
        format!("{out}{err}").contains("codeproof-log/2"),
        "{out}{err}"
    );

    // A log holding a decision in a newer format is refused by name by every
    // reader, never skipped (skipping it would drop the layer floors, fleet
    // anchors and revocations it carries).
    let mut newer = read_json(&f.join("decision.json"));
    newer["schema_version"] = "2.0.0".into();
    let newer_log = t.path().join("newer.jsonl");
    log_as_a_newer_release(&newer_log, "decision", &newer.to_string());
    let e = err_of(translog::read(&newer_log));
    assert!(
        e.contains("\"2.0.0\"") && e.contains("not supported"),
        "{e}"
    );
    let mut approval = read_json(&f.join("approval.json"));
    approval["version"] = 3.into();
    let approval_log = t.path().join("approval.jsonl");
    log_as_a_newer_release(&approval_log, "approval", &approval.to_string());
    let e = err_of(translog::read(&approval_log));
    assert!(e.contains("approval format version 3"), "{e}");
    let e = err_of(fleet::log_anchors(&newer_log));
    assert!(e.contains("\"2.0.0\""), "{e}");
    let (code, _, err) = run(&["audit", "verify-log", newer_log.to_str().unwrap()]);
    assert_eq!(code, Some(2));
    assert!(err.contains("2.0.0"), "{err}");
    let (code, _, err) = run(&[
        "check-decision",
        f.join("decision.json").to_str().unwrap(),
        "--log",
        newer_log.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2));
    assert!(err.contains("2.0.0"), "{err}");

    let good_log = write_tmp(
        &t,
        "good.jsonl",
        &format!(
            "{}\n",
            std::fs::read_to_string(f.join("log-entry.json"))
                .unwrap()
                .trim_end()
        ),
    );
    let mut cp = read_json(&f.join("log-checkpoint.json"));
    cp["schema"] = "codeproof-log-checkpoint/2".into();
    let cpp = write_tmp(&t, "cp.json", &cp.to_string());
    let (code, out, err) = run(&[
        "audit",
        "verify-log",
        good_log.to_str().unwrap(),
        "--checkpoint",
        cpp.to_str().unwrap(),
        "--key",
        f.join("gate.pub.pem").to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0));
    assert!(
        format!("{out}{err}").contains("codeproof-log-checkpoint/2"),
        "{out}{err}"
    );

    let mut env = read_json(&f.join("intelos-envelope.json"));
    env["detail"]["spec"] = "intelligence.os/evidence/v2".into();
    let env: intelos::Envelope = serde_json::from_value(env).unwrap();
    let e = err_of(env.validate());
    assert!(e.contains("intelligence.os/evidence/v2"), "{e}");
}

// ---------------------------------------------------------------------------
// The envelope default and its deprecations.

// @req(CP-63)
#[test]
fn envelope_v1_is_the_only_detail_written_and_the_removed_ones_are_refused() {
    let f = fixture("0.35.0");
    let report = f.join("acceptance-report.json");
    let r = report.to_str().unwrap();
    let (code, out, err) = run(&["export", "intelos", "--from", r]);
    assert_eq!(code, Some(0));
    assert!(!err.contains("deprecated"), "{err}");
    let v1: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v1["detail"]["spec"], intelos::DETAIL_SPEC_V1);
    assert!(
        v1["detail"]["evidence"].is_array(),
        "v1 carries per-check evidence"
    );

    // Deprecated in 0.35, removed in 1.0.0-rc.1: refused by name, and the
    // refusal says when they were deprecated (DEPRECATION.md rule 2).
    for detail in ["v1beta1", "v1alpha1"] {
        let (code, out, err) = run(&["export", "intelos", "--from", r, "--detail", detail]);
        assert_eq!(code, Some(2), "{detail}: {err}");
        assert!(
            err.contains(&format!("--detail {detail} was removed in 1.0.0-rc.1"))
                && err.contains("deprecated since 0.35"),
            "{detail}: {err}"
        );
        assert!(out.is_empty(), "{out}");
    }
    let (code, _, err) = run(&["export", "intelos", "--from", r, "--detail", "v2"]);
    assert_eq!(code, Some(2));
    assert!(err.contains("v2"), "{err}");

    // Library callers get v1 by default too.
    assert_eq!(
        intelos::ExportOptions::default().detail,
        intelos::DetailVersion::V1
    );
    let report = evidence::load_any_report(&report).unwrap();
    let env = intelos::from_acceptance_report(&report, &intelos::ExportOptions::default()).unwrap();
    assert_eq!(env.detail["spec"], intelos::DETAIL_SPEC_V1);

    // DEPRECATION.md records both, with the release that removed them.
    let dep = std::fs::read_to_string(repo().join("DEPRECATION.md"))
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for needle in [
        "v1alpha1",
        "v1beta1",
        "0.35",
        "0.37",
        "1.0.0-rc.1",
        "two minor releases",
    ] {
        assert!(dep.contains(needle), "DEPRECATION.md lacks {needle}");
    }
}

// ---------------------------------------------------------------------------
// Exit codes.

/// The table in docs/EXIT_CODES.md: command → codes it lists (besides 2).
fn exit_table() -> BTreeMap<String, Vec<i32>> {
    let doc = std::fs::read_to_string(repo().join("docs/EXIT_CODES.md")).unwrap();
    let mut out = BTreeMap::new();
    for line in doc.lines() {
        let Some(rest) = line.strip_prefix("| `") else {
            continue;
        };
        let (cmd, codes) = rest.split_once("` |").unwrap();
        let mut list = Vec::new();
        for part in codes.split('·') {
            let c = part.trim().trim_start_matches('`');
            let n: i32 = c[..1].parse().unwrap_or_else(|_| panic!("{line}"));
            list.push(n);
        }
        out.insert(cmd.to_string(), list);
    }
    out
}

fn subcommands() -> Vec<String> {
    let (_, help, _) = run(&["--help"]);
    help.lines()
        .skip_while(|l| !l.starts_with("Commands:"))
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.split_whitespace().next().unwrap().to_string())
        .filter(|c| c != "help")
        .collect()
}

// @req(CP-63)
#[test]
fn every_command_has_an_exit_code_row_and_exits_2_on_a_bad_argument() {
    let table = exit_table();
    let cmds = subcommands();
    assert!(cmds.len() > 30, "{cmds:?}");
    let listed: Vec<&String> = table.keys().collect();
    let mut sorted = cmds.clone();
    sorted.sort();
    assert_eq!(
        listed,
        sorted.iter().collect::<Vec<_>>(),
        "docs/EXIT_CODES.md rows"
    );
    for (cmd, codes) in &table {
        assert!(!codes.is_empty(), "{cmd}");
        assert!(
            codes.iter().all(|c| [0, 1, 3].contains(c)),
            "{cmd}: {codes:?}"
        );
        let (code, _, err) = run(&[cmd, "--no-such-flag"]);
        assert_eq!(code, Some(2), "{cmd} --no-such-flag: {err}");
    }
}

/// LSP framing for one JSON-RPC message.
fn lsp(msg: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{msg}", msg.len())
}

// @req(CP-63)
#[test]
fn the_listed_exit_codes_are_the_ones_commands_return() {
    let table = exit_table();
    let t = tempfile::tempdir().unwrap();
    let w = t.path();
    let out = w.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // Also covers verify 1, evidence/approve/keygen/pack/audit/fleet/export 0.
    write_every_artifact(&out);
    let o = |n: &str| out.join(n).to_str().unwrap().to_string();
    let mut seen: BTreeMap<String, Vec<i32>> = BTreeMap::new();
    for (c, n) in [
        ("verify", 1),
        ("evidence", 0),
        ("approve", 0),
        ("keygen", 0),
        ("pack", 0),
        ("audit", 0),
        ("fleet", 0),
        ("export", 0),
    ] {
        seen.entry(c.into()).or_default().push(n);
    }
    let mut check = |cmd: &str, args: &[&str], stdin: &str, want: i32| {
        let mut a = vec![cmd];
        a.extend_from_slice(args);
        let (code, _, err) = run_stdin(w, &a, stdin);
        assert_eq!(code, Some(want), "{a:?}: {err}");
        seen.entry(cmd.into()).or_default().push(want);
    };

    std::fs::create_dir_all(w.join("empty")).unwrap();
    check("verify", &["empty"], "", 3);
    check("scan", &["empty"], "", 0);
    let demo = repo().join("fixtures/demo-auth");
    let demo = demo.to_str().unwrap();
    check("scan", &[demo], "", 1);
    check("render", &["--from", &o("verification-report.json")], "", 1);
    check(
        "compare",
        &[
            &o("verification-report.json"),
            &o("verification-report.json"),
        ],
        "",
        0,
    );
    check("discover", &[demo], "", 0);
    check("index", &[demo], "", 0);
    check("doctor", &[demo], "", 0);
    check("explain", &["CP001"], "", 0);
    check("rules", &[], "", 0);
    check("schema", &["--list"], "", 0);
    std::fs::create_dir_all(w.join("docs")).unwrap();
    std::fs::write(
        w.join("README.md"),
        "<!-- BEGIN GENERATED: rules (codeproof rules --sync-docs .) -->\nstale\n<!-- END GENERATED: rules -->\n",
    )
    .unwrap();
    check("rules", &["--sync-docs", ".", "--check"], "", 1);
    check("schema", &["--write", "nowhere", "--check"], "", 1);
    std::fs::create_dir_all(w.join("proj")).unwrap();
    check("init", &["proj"], "", 0);
    check("policy", &["resolve", &o("policy.toml")], "", 0);
    check("eval", &["sample-size", "--margin", "0.1"], "", 0);
    check("api", &[], "", 0);
    check("mcp", &[], "", 0);
    check("lsp", &[], "", 1);
    let session = [
        lsp(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#),
        lsp(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#),
        lsp(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#),
        lsp(r#"{"jsonrpc":"2.0","method":"exit"}"#),
    ]
    .concat();
    check("lsp", &[], &session, 0);

    // The decision verdict decides check-decision; a tampered record is 2.
    let decision = read_json(&out.join("decision.json"));
    let want = match decision["outcome"].as_str().unwrap() {
        "accept" => 0,
        "block" => 1,
        _ => 3,
    };
    check(
        "check-decision",
        &[&o("decision.json"), "--verify-key", &o("gate.pub.pem")],
        "",
        want,
    );
    let mut tampered = decision.clone();
    tampered["reasons"] = serde_json::json!(["edited"]);
    std::fs::write(w.join("tampered.json"), tampered.to_string()).unwrap();
    check(
        "check-decision",
        &["tampered.json", "--verify-key", &o("gate.pub.pem")],
        "",
        2,
    );
    let gate_code = want;

    check(
        "seal",
        &[&o("acceptance-report.json"), "--output", "sealed.json"],
        "",
        0,
    );

    check("keygen", &["--out-dir", "gatek"], "", 0);
    std::fs::write(w.join("ref.txt"), "a\n").unwrap();
    check("golden", &["lock", "--name", "g", "ref.txt"], "", 0);
    check("golden", &["check"], "", 0);
    std::fs::write(w.join("ref.txt"), "b\n").unwrap();
    check("golden", &["check"], "", 1);

    check(
        "attest",
        &[
            "sign",
            "--purpose",
            "human-labels",
            "--key",
            "gatek/codeproof-ed25519.pem",
            "ref.txt",
        ],
        "",
        0,
    );
    check(
        "attest",
        &[
            "verify",
            "--purpose",
            "human-labels",
            "--key",
            "gatek/codeproof-ed25519.pub.pem",
            "ref.txt",
        ],
        "",
        0,
    );
    std::fs::write(w.join("ref.txt"), "c\n").unwrap();
    check(
        "attest",
        &[
            "verify",
            "--purpose",
            "human-labels",
            "--key",
            "gatek/codeproof-ed25519.pub.pem",
            "ref.txt",
        ],
        "",
        1,
    );

    // A log with a broken link fails verify-log.
    std::fs::copy(out.join("log-entry.json"), w.join("bad.jsonl")).unwrap();
    let mut e = read_json(&out.join("log-entry.json"));
    e["seq"] = 7.into();
    std::fs::write(w.join("bad.jsonl"), format!("{e}\n")).unwrap();
    check("audit", &["verify-log", "bad.jsonl"], "", 1);

    seen.entry("gate".into()).or_default().push(gate_code);
    // Every scenario returned a code its row lists.
    for (cmd, codes) in &seen {
        let listed = &table[cmd];
        for c in codes {
            assert!(
                *c == 2 || listed.contains(c),
                "{cmd} returned {c}, which docs/EXIT_CODES.md does not list ({listed:?})"
            );
        }
    }
    // Nearly every command has a scenario here; the rest (long-running or
    // needing external evidence) have their codes tested in the release
    // test that introduced them.
    let untested: Vec<&String> = table.keys().filter(|c| !seen.contains_key(*c)).collect();
    assert!(
        untested.len() <= 10,
        "commands with no exit-code scenario: {untested:?}"
    );
}
