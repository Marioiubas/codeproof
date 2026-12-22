//! Fuzz entry points (v0.38): one function per `fuzz/` target, shared by
//! the libFuzzer targets and by the stable regression replay
//! (`tests/v380_fuzz_regressions_tests.rs`), so a saved crash is replayed
//! through exactly the code the fuzzer ran.
//!
//! Each function takes arbitrary bytes and runs the production parsing
//! path on them. None opens a socket, spawns a process or writes outside a
//! fresh temporary directory that it removes again; signatures are never
//! verified (that would start `openssl`), so key paths given to the code
//! under test do not exist and fail before any process would start.
//!
//! A function returns normally for every input: errors are the expected
//! outcome for malformed input. A panic, a stack overflow, a hang or
//! unbounded memory is a bug. See `docs/FUZZING.md`.
//!
//! Not a supported API: it exists for the fuzzers and may change in any
//! release.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use crate::accept::gate::{self, Approval, Decision, GateOptions};
use crate::accept::policy::{LoadedPolicy, Policy};
use crate::accept::{pack, policy_layers, translog};
use crate::language::Language;
use std::path::Path;

/// Every fuzz target, by the name of its `fuzz/fuzz_targets/<name>.rs`.
pub const TARGETS: &[&str] = &[
    "frontend", "config", "policy", "approval", "decision", "report", "pack", "translog", "http",
    "lsp", "mcp",
];

/// Runs the target named `target` on `data`. Panics on an unknown name.
pub fn run(target: &str, data: &[u8]) {
    match target {
        "frontend" => run_frontend(data),
        "config" => run_config(data),
        "policy" => run_policy(data),
        "approval" => run_approval(data),
        "decision" => run_decision(data),
        "report" => run_report(data),
        "pack" => run_pack(data),
        "translog" => run_translog(data),
        "http" => run_http(data),
        "lsp" => run_lsp(data),
        "mcp" => run_mcp(data),
        other => panic!("unknown fuzz target {other:?}"),
    }
}

/// A key path that does not exist: any signature check fails reading it,
/// before it could start `openssl`.
const NO_KEY: &str = "/nonexistent/codeproof-fuzz/key.pub.pem";

/// The languages compiled into this build, in a fixed order.
fn languages() -> Vec<Language> {
    [
        Language::Rust,
        Language::Python,
        Language::JavaScript,
        Language::TypeScript,
        Language::Tsx,
        Language::Go,
        Language::Java,
        Language::Kotlin,
        Language::CSharp,
        Language::Ruby,
    ]
    .into_iter()
    .filter(|l| l.is_compiled_in())
    .collect()
}

fn extension(l: Language) -> &'static str {
    match l {
        Language::Rust => "rs",
        Language::Python => "py",
        Language::JavaScript => "js",
        Language::TypeScript => "ts",
        Language::Tsx => "tsx",
        Language::Go => "go",
        Language::Java => "java",
        Language::Kotlin => "kt",
        Language::CSharp => "cs",
        Language::Ruby => "rb",
    }
}

/// The file stems a source may be written under: production code and the
/// test-file conventions of each language.
const STEMS: &[&str] = &[
    "src/main",
    "tests/test_main",
    "src/main_test",
    "src/MainTest",
    "spec/main_spec",
    "__tests__/main.test",
];

/// The language a front-end input is analysed as, and its file path: the
/// first byte picks the language, the second the path.
pub fn frontend_input(data: &[u8]) -> Option<(Language, String, String)> {
    let [lang, stem, source @ ..] = data else {
        return None;
    };
    let langs = languages();
    let language = langs[*lang as usize % langs.len()];
    let rel = format!(
        "{}.{}",
        STEMS[*stem as usize % STEMS.len()],
        extension(language)
    );
    Some((language, rel, String::from_utf8_lossy(source).into_owned()))
}

/// Every language front end: the file is written to a fresh temporary
/// project and analysed as `codeproof scan` analyses a repository (on the
/// analysis stack, with the package index), then measured for complexity,
/// mutated and searched for requirements, as `verify` and `discover` do.
pub fn run_frontend(data: &[u8]) {
    let Some((_, rel, source)) = frontend_input(data) else {
        return;
    };
    let Ok(dir) = tempfile::tempdir() else {
        return;
    };
    let path = dir.path().join(&rel);
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    if std::fs::write(&path, source.as_bytes()).is_err() {
        return;
    }
    let config = crate::config::CodeProofConfig::default();
    let options = crate::analyzer::AnalysisOptions::new(1, None);
    let Ok((files, analyses, _)) =
        crate::analyzer::analyze_repo_with(dir.path(), &config, &options)
    else {
        return;
    };
    let tests: Vec<_> = analyses.iter().flat_map(|a| a.tests.clone()).collect();
    let _ = crate::metrics::compute_quality_metrics(&files, &tests, 10);
    let _ = crate::mutation::operators::generate_mutants(&files, None, 64, None);
    let _ = crate::discover::discover_requirements(dir.path(), &config);
}

/// `codeproof.toml`, its framework packs and exclusion globs.
pub fn run_config(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(cfg) = crate::config::CodeProofConfig::from_toml_str(text, Path::new("codeproof.toml"))
    else {
        return;
    };
    let _ = crate::packs::vocabulary(&cfg.framework_packs);
    let _ = crate::packs::project_markers(&cfg.framework_packs);
    let _ = crate::analyzer::build_exclude_globset(&cfg.project.exclude);
}

/// A report every gate input below is evaluated against.
fn sample_report() -> AcceptanceReport {
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "fuzz".into(),
            version: Some("1.0.0".into()),
            digest: None,
        },
        vec![
            Check::new("tests.suite", "suite", EvidenceKind::Observed)
                .verdict(CheckVerdict::Pass)
                .measure("passed", 10.0),
            Check::new("model.accuracy", "accuracy", EvidenceKind::Statistical)
                .verdict(CheckVerdict::Pass)
                .measure("accuracy", 0.93)
                .measure("ci_low", 0.9)
                .measure("ci_high", 0.95)
                .measure("n", 400.0),
            Check::new("judge.quality", "quality", EvidenceKind::Judgment)
                .verdict(CheckVerdict::Fail)
                .measure("agreement", 0.7),
        ],
    )
}

fn loaded(policy: Policy, text: &str) -> LoadedPolicy {
    LoadedPolicy {
        policy,
        digest: format!(
            "sha256:{}",
            crate::accept::evidence::sha256_hex(text.as_bytes())
        ),
        path: "policy.toml".into(),
    }
}

/// Release policies: one, or an organisation, team and repository layer
/// separated by NUL bytes, merged as `--org-policy`/`--team-policy` merge
/// them, then evaluated by the gate.
pub fn run_policy(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut layers = Vec::new();
    for part in text.split('\0').take(3) {
        match Policy::parse(part) {
            Ok(p) => layers.push(p),
            Err(_) => return,
        }
    }
    for pair in layers.windows(2) {
        let _ = policy_layers::loosenings(&pair[0], &pair[1]);
    }
    let Ok(policy) = policy_layers::merge_all(&layers) else {
        return;
    };
    let opts = GateOptions {
        changed_paths: Some(vec!["src/lib.rs".into(), "golden/a.json".into()]),
        ..GateOptions::default()
    };
    if let Ok(d) = gate::decide(&loaded(policy, text), &[sample_report()], &opts) {
        let _ = gate::render_decision(&d);
    }
}

/// Approvals, as the gate checks one against a change to protected paths.
pub fn run_approval(data: &[u8]) {
    let Ok(approval) = crate::schemas::read_signed::<Approval>("approval", data) else {
        return;
    };
    let _ = approval.signed_message();
    let text = "[policy]\nname = \"fuzz\"\nversion = \"1\"\nrequire_all_checks_pass = true\n\
                [protect]\npaths = [\"golden/**\"]\naccept_v1_approvals = true\n";
    let Ok(policy) = Policy::parse(text) else {
        return;
    };
    let opts = GateOptions {
        changed_paths: Some(vec!["golden/a.json".into()]),
        approval: Some(approval),
        approver_key: Some(NO_KEY.into()),
        ..GateOptions::default()
    };
    if let Ok(d) = gate::decide(&loaded(policy, text), &[sample_report()], &opts) {
        let _ = gate::render_decision(&d);
    }
}

/// Gate decision records, as `accept check-decision` reads them.
pub fn run_decision(data: &[u8]) {
    let Ok(d) = crate::schemas::read_signed::<Decision>("decision", data) else {
        return;
    };
    let _ = d.verify(None);
    let _ = d.verify(Some(Path::new(NO_KEY)));
    let _ = gate::render_decision(&d);
}

/// Evidence reports (acceptance or verification), as the gate loads them,
/// then evaluated by a permissive policy; a verification report is also
/// rendered in every output format.
pub fn run_report(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(vr) = serde_json::from_str::<crate::model::VerificationReport>(text) {
        let _ = crate::report::render_terminal(&vr);
        let _ = crate::report::render_markdown(&vr);
        let _ = crate::sarif::render_sarif(&vr);
        let _ = crate::html::render_html(&vr);
    }
    let Ok((report, _)) = crate::accept::evidence::report_from_str(
        text,
        Path::new("report.json"),
        Some(Path::new(NO_KEY)),
    ) else {
        return;
    };
    let policy_text =
        "[policy]\nname = \"fuzz\"\nversion = \"1\"\n\n[[rules]]\nid = \"all\"\nchecks = \"*\"\n";
    let Ok(policy) = Policy::parse(policy_text) else {
        return;
    };
    let _ = gate::decide(
        &loaded(policy, policy_text),
        &[report],
        &GateOptions::default(),
    );
}

/// Framework packs (`packs/*.toml`, `[[framework_pack]]`), and policy
/// packs: a manifest (`codeproof-pack.toml`) or a bundle (`.cpack.json`).
pub fn run_pack(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(fp) = toml::from_str::<crate::packs::FrameworkPack>(text) {
        let packs = [fp];
        let _ = crate::packs::vocabulary(&packs);
        let _ = crate::packs::project_markers(&packs);
    }
    if let Ok(m) = toml::from_str::<pack::Manifest>(text) {
        let _ = m.validate();
    }
    if let Ok(b) = pack::load_bundle_bytes(data) {
        let _ = pack::bundle_file_name(&b);
    }
}

/// Transparency-log lines, then (after a NUL byte) a checkpoint, as
/// `audit verify-log --checkpoint` reads them.
pub fn run_translog(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (log, checkpoint) = match text.split_once('\0') {
        Some((l, c)) => (l, Some(c)),
        None => (text, None),
    };
    let Ok(entries) = translog::parse(log, Path::new("log.jsonl")) else {
        return;
    };
    let _ = translog::revocations(&entries);
    let _ = translog::revoked_signature(&entries);
    let _ = translog::layer_serials(&entries, |_| true);
    let _ = translog::siem_lines(&entries);
    let _ = translog::verify_parsed(&entries, &translog::VerifyOptions::default());
    if let Some(c) = checkpoint
        && let Ok(cp) = serde_json::from_str::<translog::Checkpoint>(c)
    {
        let witness_keys = [std::path::PathBuf::from(NO_KEY)];
        let _ = translog::verify_parsed(
            &entries,
            &translog::VerifyOptions {
                checkpoint: Some((&cp, Path::new(NO_KEY))),
                witness_keys: &witness_keys,
                witnesses: 1,
            },
        );
    }
}

/// The HTTP API's request parser, authentication and request body, as
/// `codeproof api --listen` reads a connection.
pub fn run_http(data: &[u8]) {
    let Ok(root) = tempfile::tempdir() else {
        return;
    };
    crate::api_http::fuzz_exchange(data, root.path());
}

/// LSP base-protocol framing: every frame in `data`, as the server reads
/// them, and every document URI in them.
pub fn run_lsp(data: &[u8]) {
    let mut r = std::io::BufReader::new(data);
    // Each frame consumes input; the cap only bounds a pathological run.
    for _ in 0..1_000 {
        match crate::lsp::read_frame(&mut r) {
            Ok(crate::lsp::Frame::Message(v)) => {
                if let Some(uri) = v
                    .pointer("/params/textDocument/uri")
                    .and_then(|u| u.as_str())
                    && let Some(p) = crate::lsp::uri_to_path(uri)
                {
                    let _ = crate::lsp::path_to_uri(&p);
                }
            }
            Ok(crate::lsp::Frame::Malformed(_)) => {}
            Ok(crate::lsp::Frame::End) | Err(_) => break,
        }
    }
    let mut r = std::io::BufReader::new(data);
    for _ in 0..1_000 {
        match crate::lsp::read_message(&mut r) {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
}

/// MCP JSON-RPC over the stdio server's line loop. The allowed root does
/// not exist, so a tool call is parsed and dispatched but never reaches a
/// project (and never runs a test or a mutation).
pub fn run_mcp(data: &[u8]) {
    let cfg = crate::mcp::McpConfig {
        allow_root: "/nonexistent/codeproof-fuzz/root".into(),
        read_only: true,
    };
    let _ = crate::mcp::serve_lines(data, std::io::sink(), &cfg);
}
