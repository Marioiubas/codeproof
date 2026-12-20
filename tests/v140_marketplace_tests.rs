//! v0.14 evaluation marketplace: signed packs of benchmarks, contracts and
//! policies, a catalogue, and installs that check digest, signature and
//! licence before anything lands in the project.

use codeproof::accept::attest;
use codeproof::accept::evidence::CheckVerdict;
use codeproof::accept::pack::{self, LicencePolicy};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn keypair(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let key = dir.join(format!("{name}.key"));
    let pubkey = dir.join(format!("{name}.pub.pem"));
    let ok = Command::new("openssl")
        .args(["genpkey", "-algorithm", "ed25519", "-out"])
        .arg(&key)
        .status()
        .is_ok_and(|s| s.success())
        && Command::new("openssl")
            .args(["pkey", "-pubout", "-in"])
            .arg(&key)
            .arg("-out")
            .arg(&pubkey)
            .status()
            .is_ok_and(|s| s.success());
    if ok {
        return Some((key, pubkey));
    }
    if cfg!(target_os = "linux") {
        panic!("openssl with Ed25519 is required on Linux");
    }
    None
}

fn write(path: &Path, text: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

fn pack_source(dir: &Path, name: &str, version: &str, licence: &str) -> PathBuf {
    let src = dir.join(format!("src-{name}-{version}"));
    write(
        &src.join("codeproof-pack.toml"),
        &format!(
            "[pack]\nname = \"{name}\"\nversion = \"{version}\"\nkinds = [\"benchmark\", \"policy\"]\nlicence = \"{licence}\"\nsummary = \"Order extraction held-out set\"\nauthors = [\"ops team\"]\n\n[provenance]\nsource = \"support tickets 2026-Q3\"\nmethod = \"double-labelled\"\nexclusions = [\"training-2026\"]\n"
        ),
    );
    write(
        &src.join("data/heldout.jsonl"),
        "{\"id\":1,\"input\":\"order 12\",\"expected\":\"12\"}\n",
    );
    write(
        &src.join("release.policy.toml"),
        "[policy]\nname = \"orders\"\n[[rules]]\nid = \"acc\"\nchecks = \"model.*\"\n",
    );
    write(&src.join(".hidden"), "not packed");
    src
}

/// Builds, signs and writes a bundle into `market`; returns its path.
fn publish(market: &Path, src: &Path, key: &Path) -> PathBuf {
    let b = pack::build(src).unwrap();
    let out = market.join(pack::bundle_file_name(&b));
    std::fs::create_dir_all(market).unwrap();
    std::fs::write(&out, serde_json::to_string_pretty(&b).unwrap()).unwrap();
    let att = attest::sign(&out, pack::PURPOSE, key, Some("Acme Evals".into())).unwrap();
    std::fs::write(pack::att_path(&out), serde_json::to_string(&att).unwrap()).unwrap();
    out
}

fn write_index(market: &Path) -> String {
    let idx = pack::index(market, Some("acme".into())).unwrap();
    let p = market.join("index.json");
    std::fs::write(&p, serde_json::to_string_pretty(&idx).unwrap()).unwrap();
    p.to_string_lossy().into_owned()
}

fn verdict(r: &codeproof::accept::evidence::AcceptanceReport, id: &str) -> CheckVerdict {
    r.checks
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
        .verdict
}

fn cc_by() -> LicencePolicy {
    LicencePolicy {
        allowed: ["cc-by-4.0".to_string()].into(),
        any: false,
    }
}

// @req(CP-41)
#[test]
fn build_sign_index_install_and_verify_a_pack() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = keypair(dir.path(), "acme") else {
        return;
    };
    let market = dir.path().join("market");
    let b = pack::build(&pack_source(
        dir.path(),
        "orders-heldout",
        "1.0.0",
        "CC-BY-4.0",
    ))
    .unwrap();
    assert_eq!(
        b.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["data/heldout.jsonl", "release.policy.toml"],
        "hidden files and the manifest are not packed"
    );
    assert_eq!(b.manifest.provenance.exclusions, ["training-2026"]);
    // Builds are reproducible: same inputs, same bundle.
    assert_eq!(
        b,
        pack::build(&dir.path().join("src-orders-heldout-1.0.0")).unwrap()
    );

    publish(&market, &dir.path().join("src-orders-heldout-1.0.0"), &key);
    publish(
        &market,
        &pack_source(dir.path(), "orders-heldout", "1.1.0", "CC-BY-4.0"),
        &key,
    );
    publish(
        &market,
        &pack_source(dir.path(), "orders-heldout", "2.0.0-rc.1", "CC-BY-4.0"),
        &key,
    );
    let index = write_index(&market);
    let idx = pack::load_index(&index).unwrap();
    assert_eq!(idx.packs.len(), 3);
    assert_eq!(pack::search(&idx, Some("held-out")).len(), 3);
    assert_eq!(pack::search(&idx, Some("policy")).len(), 3);
    assert_eq!(pack::search(&idx, Some("nothing")).len(), 0);
    assert_eq!(
        pack::select(&idx, "orders-heldout").unwrap().version,
        "1.1.0",
        "newest release, not the rc"
    );
    assert_eq!(
        pack::select(&idx, "orders-heldout@2.0.0-rc.1")
            .unwrap()
            .version,
        "2.0.0-rc.1"
    );
    assert!(pack::select(&idx, "orders-heldout@9.9.9").is_err());

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let trusted = pack::trusted_keys(std::slice::from_ref(&pubkey)).unwrap();
    let i = pack::install(&project, &index, "orders-heldout", &trusted, &cc_by()).unwrap();
    assert_eq!(i.entry.version, "1.1.0");
    assert_eq!(
        std::fs::read_to_string(i.dir.join("data/heldout.jsonl")).unwrap(),
        "{\"id\":1,\"input\":\"order 12\",\"expected\":\"12\"}\n"
    );
    let lock = pack::load_lock(&project).unwrap();
    assert_eq!(lock.packs.len(), 1);
    assert_eq!(lock.packs[0].files.len(), 2);
    assert_eq!(lock.packs[0].licence, "CC-BY-4.0");

    let r = pack::verify(&project, &trusted, Some(&cc_by())).unwrap();
    assert_eq!(r.verdict, CheckVerdict::Pass, "{:#?}", r.checks);
    for k in ["integrity", "signature", "licence"] {
        assert_eq!(
            verdict(&r, &format!("pack.orders-heldout@1.1.0.{k}")),
            CheckVerdict::Pass
        );
    }
    // Without trusted keys the signature cannot be judged; without an
    // allow-list the licence is only reported.
    let r = pack::verify(&project, &BTreeMap::new(), None).unwrap();
    assert_eq!(
        verdict(&r, "pack.orders-heldout@1.1.0.signature"),
        CheckVerdict::Inconclusive
    );
    assert_eq!(
        verdict(&r, "pack.orders-heldout@1.1.0.licence"),
        CheckVerdict::Info
    );

    // Editing an installed benchmark is caught.
    write(
        &i.dir.join("data/heldout.jsonl"),
        "{\"id\":1,\"input\":\"x\",\"expected\":\"x\"}\n",
    );
    let r = pack::verify(&project, &trusted, Some(&cc_by())).unwrap();
    assert_eq!(
        verdict(&r, "pack.orders-heldout@1.1.0.integrity"),
        CheckVerdict::Fail
    );
    assert_eq!(r.verdict, CheckVerdict::Fail);
    // Reinstalling restores it and replaces the lock entry.
    pack::install(&project, &index, "orders-heldout@1.1.0", &trusted, &cc_by()).unwrap();
    assert_eq!(pack::load_lock(&project).unwrap().packs.len(), 1);
    assert_eq!(
        pack::verify(&project, &trusted, Some(&cc_by()))
            .unwrap()
            .verdict,
        CheckVerdict::Pass
    );
}

// @req(CP-41)
#[test]
fn install_refuses_tampered_untrusted_or_unlicensed_packs() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = keypair(dir.path(), "acme") else {
        return;
    };
    let (mallory_key, mallory_pub) = keypair(dir.path(), "mallory").unwrap();
    let market = dir.path().join("market");
    let bundle = publish(
        &market,
        &pack_source(dir.path(), "orders", "1.0.0", "CC-BY-NC-4.0"),
        &key,
    );
    let index = write_index(&market);
    let project = dir.path().join("p");
    std::fs::create_dir_all(&project).unwrap();
    let trusted = pack::trusted_keys(std::slice::from_ref(&pubkey)).unwrap();
    let nc = LicencePolicy {
        allowed: ["CC-BY-NC-4.0".to_string()].into(),
        any: false,
    };

    // Licence not allowed.
    let e = pack::install(&project, &index, "orders", &trusted, &cc_by()).unwrap_err();
    assert!(e.to_string().contains("CC-BY-NC-4.0"), "{e}");
    // No trusted keys, or only someone else's.
    assert!(pack::install(&project, &index, "orders", &BTreeMap::new(), &nc).is_err());
    let other = pack::trusted_keys(std::slice::from_ref(&mallory_pub)).unwrap();
    assert!(
        pack::install(&project, &index, "orders", &other, &nc)
            .unwrap_err()
            .to_string()
            .contains("not trusted")
    );
    assert!(
        !project.join(pack::LOCK_FILE).exists(),
        "nothing was installed"
    );

    // The bundle is swapped after indexing: digest mismatch.
    let original = std::fs::read(&bundle).unwrap();
    let swapped = String::from_utf8(original.clone())
        .unwrap()
        .replace("order 12", "order 13");
    std::fs::write(&bundle, &swapped).unwrap();
    let e = pack::install(&project, &index, "orders", &trusted, &nc).unwrap_err();
    assert!(e.to_string().contains("refusing"), "{e}");

    // A well-formed replacement pack, signed by an untrusted key and
    // re-indexed: the publisher key is not trusted.
    let evil = dir.path().join("evil");
    let evil_src = pack_source(&evil, "orders", "1.0.0", "CC-BY-NC-4.0");
    write(
        &evil_src.join("data/heldout.jsonl"),
        "{\"id\":1,\"input\":\"x\",\"expected\":\"x\"}\n",
    );
    let rebuilt = pack::build(&evil_src).unwrap();
    std::fs::write(&bundle, serde_json::to_string_pretty(&rebuilt).unwrap()).unwrap();
    let att = attest::sign(&bundle, pack::PURPOSE, &mallory_key, None).unwrap();
    std::fs::write(
        pack::att_path(&bundle),
        serde_json::to_string(&att).unwrap(),
    )
    .unwrap();
    let index2 = write_index(&market);
    // A tampered bundle cannot even be indexed.
    std::fs::write(market.join("tampered.cpack.json"), &swapped).unwrap();
    assert!(pack::index(&market, None).is_err());
    std::fs::remove_file(market.join("tampered.cpack.json")).unwrap();
    assert!(pack::install(&project, &index2, "orders", &trusted, &nc).is_err());

    // An attestation for another purpose does not publish a pack.
    std::fs::write(&bundle, &original).unwrap();
    let att = attest::sign(&bundle, attest::HUMAN_LABELS, &key, None).unwrap();
    std::fs::write(
        pack::att_path(&bundle),
        serde_json::to_string(&att).unwrap(),
    )
    .unwrap();
    assert!(pack::index(&market, None).is_err());

    // Restored and correctly signed: installs.
    let att = attest::sign(&bundle, pack::PURPOSE, &key, None).unwrap();
    std::fs::write(
        pack::att_path(&bundle),
        serde_json::to_string(&att).unwrap(),
    )
    .unwrap();
    let index3 = write_index(&market);
    pack::install(&project, &index3, "orders", &trusted, &nc).unwrap();
}

// @req(CP-41)
#[test]
fn bundles_with_unsafe_paths_or_bad_metadata_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let src = pack_source(dir.path(), "orders", "1.0.0", "MIT");
    let good = pack::build(&src).unwrap();

    // `C:x` is a plain name on Unix but drive-relative on Windows: a pack
    // is judged the same on every platform.
    for path in [
        "../escape.txt",
        "/etc/passwd",
        "a/../../b",
        "a\\b",
        "C:escape.txt",
        "c:/escape.txt",
    ] {
        let mut b = good.clone();
        b.files[0].path = path.into();
        assert!(b.validate().is_err(), "{path} must be refused");
    }
    let mut b = good.clone();
    b.files[0].text.push('x');
    assert!(b.validate().is_err(), "content must match its digest");
    let mut b = good.clone();
    b.files.pop();
    assert!(
        b.validate().is_err(),
        "dropping a file breaks the content digest"
    );

    for (field, value) in [
        ("name = \"orders\"", "name = \"Orders!\""),
        ("version = \"1.0.0\"", "version = \"1.0\""),
        ("licence = \"MIT\"", "licence = \"\""),
        (
            "kinds = [\"benchmark\", \"policy\"]",
            "kinds = [\"weights\"]",
        ),
    ] {
        let m = std::fs::read_to_string(src.join("codeproof-pack.toml")).unwrap();
        let bad = dir.path().join(format!("bad-{}", field.len()));
        std::fs::create_dir_all(&bad).unwrap();
        write(&bad.join("codeproof-pack.toml"), &m.replace(field, value));
        write(&bad.join("x.txt"), "x");
        assert!(pack::build(&bad).is_err(), "{value} must be refused");
    }

    // Binary files are refused rather than mangled.
    let bin = pack_source(dir.path(), "binpack", "1.0.0", "MIT");
    std::fs::write(bin.join("model.bin"), [0xff, 0xfe, 0x00]).unwrap();
    assert!(pack::build(&bin).is_err());

    // Only local paths and https URLs are fetched.
    for loc in [
        "http://example.com/index.json",
        "file:///etc/passwd",
        "ftp://x/y",
    ] {
        assert!(pack::fetch(loc).is_err(), "{loc}");
    }
}

// @req(CP-41)
#[test]
fn pack_cli_round_trip_and_gate_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = keypair(dir.path(), "acme") else {
        return;
    };
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let src = pack_source(dir.path(), "orders", "1.0.0", "Apache-2.0");
    let market = dir.path().join("market");
    std::fs::create_dir_all(&market).unwrap();
    let bundle = market.join("orders-1.0.0.cpack.json");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(["--color", "never"])
            .args(args)
            .output()
            .unwrap()
    };
    let p = |x: &Path| x.to_string_lossy().into_owned();
    assert!(
        run(&["pack", "build", &p(&src), "-o", &p(&bundle)])
            .status
            .success()
    );
    assert!(
        run(&[
            "pack",
            "sign",
            &p(&bundle),
            "--key",
            &p(&key),
            "--publisher",
            "Acme"
        ])
        .status
        .success()
    );
    assert!(run(&["pack", "index", &p(&market)]).status.success());
    let index = p(&market.join("index.json"));
    let s = run(&["pack", "search", "--index", &index, "orders"]);
    assert!(String::from_utf8_lossy(&s.stdout).contains("Apache-2.0"));

    let project = dir.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let denied = run(&[
        "pack",
        "install",
        "orders",
        "--index",
        &index,
        "--trust",
        &p(&pubkey),
        "--root",
        &p(&project),
    ]);
    assert_eq!(denied.status.code(), Some(2), "no licence allowed: refused");
    let ok = run(&[
        "pack",
        "install",
        "orders",
        "--index",
        &index,
        "--trust",
        &p(&pubkey),
        "--allow-licence",
        "Apache-2.0",
        "--root",
        &p(&project),
    ]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let report = project.join("packs.json");
    let v = run(&[
        "pack",
        "verify",
        "--trust",
        &p(&pubkey),
        "--allow-licence",
        "Apache-2.0",
        "--root",
        &p(&project),
        "-o",
        &p(&report),
    ]);
    assert_eq!(v.status.code(), Some(0));

    // A release policy can require intact, signed packs.
    let policy = codeproof::accept::policy::Policy::parse(
        "[policy]\nname = \"r\"\n[[rules]]\nid = \"packs\"\nchecks = \"pack.*.signature\"\n",
    )
    .unwrap();
    let r = codeproof::accept::evidence::load_any_report(&report).unwrap();
    let res = codeproof::accept::policy::evaluate(&policy, &[r]);
    assert_eq!(
        res[0].outcome,
        codeproof::accept::policy::RuleOutcome::Satisfied
    );
}
