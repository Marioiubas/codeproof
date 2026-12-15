use super::*;

fn caps() -> Value {
    json!({
        "version": "broker.exec/v1",
        "contract_versions": ["broker.exec/v1"],
        "isolation": ["broker"],
        "layers": [{"name": "seatbelt", "ok": true, "required": true}],
        "policy_digest": format!("sha256:{}", "a".repeat(64)),
    })
}

#[test]
fn capabilities_must_offer_the_contract_the_tier_and_every_layer() {
    assert!(check_capabilities(&caps()).unwrap().starts_with("sha256:"));
    let mutations: [(&str, Value); 6] = [
        ("contract_versions", json!(["broker.exec/v2"])),
        ("isolation", json!(["microvm"])),
        ("layers", json!([])),
        (
            "layers",
            json!([{"name": "landlock", "ok": false, "required": true}]),
        ),
        ("layers", json!([{"name": "seccomp", "required": true}])),
        ("policy_digest", json!("sha256:short")),
    ];
    for (key, value) in mutations {
        let mut c = caps();
        c[key] = value.clone();
        assert!(
            check_capabilities(&c).is_err(),
            "{key} = {value} must refuse"
        );
    }
}

#[test]
fn only_finished_runs_count_as_test_results() {
    let r =
        |state: &str, code: Value| json!({"version": CONTRACT, "state": state, "exit_code": code});
    assert!(interpret_result(&r("succeeded", json!(0))).unwrap().passed);
    let failed = interpret_result(&r("failed", json!(3))).unwrap();
    assert_eq!((failed.passed, failed.exit_code), (false, 3));
    assert!(
        interpret_result(&r("timed_out", Value::Null))
            .unwrap()
            .timed_out
    );
    for state in ["refused", "error", "cancelled", "", "weird"] {
        assert!(interpret_result(&r(state, Value::Null)).is_err(), "{state}");
    }
    assert!(interpret_result(&json!({"state": "succeeded"})).is_err());
}

#[test]
fn the_request_narrows_to_the_named_grants_and_carries_no_host_env() {
    let cfg = BrokerConfig {
        binary: "broker".into(),
        network: parse_network(" crates-io, ,pypi "),
    };
    let digest = format!("sha256:{}", "b".repeat(64));
    let req = build_request(
        &cfg,
        "cargo test",
        Path::new("/tmp/ws"),
        &[("LANG".into(), "C".into())],
        Duration::from_secs(90),
        &digest,
    );
    assert_eq!(req["version"], CONTRACT);
    assert_eq!(req["argv"], json!(["sh", "-c", "cargo test"]));
    assert_eq!(req["network"], json!(["crates-io", "pypi"]));
    assert_eq!(req["credentials"], json!([]));
    assert_eq!(req["env"], json!({"LANG": "C"}));
    assert_eq!(req["limits"]["wall_secs"], 90);
    assert_eq!(req["isolation"], "broker");
    assert_eq!(req["policy_digest"], digest.as_str());
}

#[test]
fn staging_leaves_out_git_and_target() {
    let src = tempfile::tempdir().unwrap();
    for d in [".git/hooks", "target/debug", "src"] {
        std::fs::create_dir_all(src.path().join(d)).unwrap();
    }
    std::fs::write(src.path().join(".git/hooks/pre-commit"), "x").unwrap();
    std::fs::write(src.path().join("target/debug/bin"), "x").unwrap();
    std::fs::write(src.path().join("src/lib.rs"), "fn f() {}").unwrap();
    let dst = tempfile::tempdir().unwrap();
    stage_workspace(src.path(), dst.path()).unwrap();
    assert!(dst.path().join("src/lib.rs").is_file());
    assert!(!dst.path().join(".git").exists());
    assert!(!dst.path().join("target").exists());
}

#[test]
fn a_missing_broker_is_an_error_not_a_fallback() {
    let cfg = BrokerConfig {
        binary: "/nonexistent/broker".into(),
        network: vec![],
    };
    let err = probe(&cfg).unwrap_err().to_string();
    assert!(err.contains("refusing to fall back"), "{err}");
}
