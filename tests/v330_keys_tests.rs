//! v0.33: keys and trust anchors (CP-61).
//!
//! Signer backends (file, command, PKCS#11), keyrings with roles and
//! validity windows, revocation anchored in the transparency log, policy
//! layer rollback protection, checkpoint witnesses and stale-lock takeover.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::{keys, policy_layers, translog};
use codeproof::artifact::sign_message_ed25519;
#[cfg(unix)]
use codeproof::artifact::verify_message_ed25519;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn run_env(args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let o = Command::new(bin())
        .args(args)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    run_env(args, &[])
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// An Ed25519 key pair, or `None` where openssl lacks Ed25519 (never on
/// Linux, where CI must exercise signing).
fn ed25519(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let key = dir.join(format!("{name}.pem"));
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

fn id(p: &Path) -> String {
    keys::key_id(p).unwrap()
}

// ---------------------------------------------------------------- signers

/// A `command:` signer backed by `key`; with `lie_with`, it reports `key`'s
/// public key but signs with another one. Unix only, like the tests that use
/// it: the signer is a `#!/bin/sh` script run as an executable, which
/// Windows cannot do.
#[cfg(unix)]
fn command_signer(dir: &Path, name: &str, key: &Path, lie_with: Option<&Path>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join(name);
    let signing = lie_with.unwrap_or(key);
    let msg = dir.join(format!("{name}.msg"));
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  public-key) exec openssl pkey -in '{}' -pubout ;;\n  sign) cat > '{}'; openssl pkeyutl -sign -inkey '{}' -rawin -in '{}' | od -An -v -tx1 | tr -d ' \\n' ;;\n  *) exit 3 ;;\nesac\n",
            key.display(),
            msg.display(),
            signing.display(),
            msg.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

// @req(CP-61)
#[cfg(unix)]
#[test]
fn a_command_signer_signs_and_a_lying_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "k") else {
        return;
    };
    let Some((other, _)) = ed25519(dir.path(), "other") else {
        return;
    };
    let honest = command_signer(dir.path(), "honest.sh", &key, None);
    let r = PathBuf::from(format!("command:{}", honest.display()));
    let (kid, sig) = sign_message_ed25519(b"hello", &r).unwrap();
    assert_eq!(kid, id(&pubkey), "the command signer's key id is its key's");
    assert!(verify_message_ed25519(b"hello", &kid, &sig, &pubkey).unwrap());
    assert!(!verify_message_ed25519(b"hellO", &kid, &sig, &pubkey).unwrap());
    assert_eq!(
        keys::key_id(&r).unwrap(),
        kid,
        "key_id works on a signer ref"
    );

    // A signer whose signature does not match the public key it reports is
    // refused before its signature is used.
    let liar = command_signer(dir.path(), "liar.sh", &key, Some(&other));
    let r = PathBuf::from(format!("command:{}", liar.display()));
    let err = format!("{:#}", sign_message_ed25519(b"hello", &r).unwrap_err());
    assert!(err.contains("verify") || err.contains("does not"), "{err}");

    // Garbage output and an empty reference are errors, not signatures.
    let junk = dir.path().join("junk.sh");
    std::fs::write(&junk, "#!/bin/sh\necho not-a-key\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&junk, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let r = PathBuf::from(format!("command:{}", junk.display()));
    assert!(sign_message_ed25519(b"x", &r).is_err());
    assert!(sign_message_ed25519(b"x", Path::new("command:")).is_err());
    assert!(sign_message_ed25519(b"x", Path::new("pkcs11:")).is_err());

    // The CLI takes a command signer wherever it takes a key: a checkpoint
    // signed through one verifies against the file key's public half.
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"p":1}"#).unwrap();
    let cp = dir.path().join("cp.json");
    let (code, _, e) = run(&[
        "audit",
        "checkpoint",
        s(&log),
        "--sign-key",
        &format!("command:{}", honest.display()),
        "-o",
        s(&cp),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let (code, o, e) = run(&[
        "audit",
        "verify-log",
        s(&log),
        "--checkpoint",
        s(&cp),
        "--key",
        s(&pubkey),
    ]);
    assert_eq!(code, Some(0), "{o}{e}");
}

/// SoftHSM, its PKCS#11 module and the OpenSSL pkcs11 provider, or `None`
/// (CI sets CODEPROOF_REQUIRE_PKCS11 so the HSM job cannot skip).
fn hsm_parts() -> Option<(PathBuf, PathBuf)> {
    let find = |cands: &[&str]| cands.iter().map(PathBuf::from).find(|p| p.exists());
    let softhsm = find(&[
        "/usr/lib/softhsm/libsofthsm2.so",
        "/usr/lib/x86_64-linux-gnu/softhsm/libsofthsm2.so",
        "/usr/lib/aarch64-linux-gnu/softhsm/libsofthsm2.so",
        "/usr/local/lib/softhsm/libsofthsm2.so",
    ]);
    let provider = find(&[
        "/usr/lib/x86_64-linux-gnu/ossl-modules/pkcs11.so",
        "/usr/lib/aarch64-linux-gnu/ossl-modules/pkcs11.so",
        "/usr/lib64/ossl-modules/pkcs11.so",
    ]);
    let tools = ["softhsm2-util", "pkcs11-tool"]
        .iter()
        .all(|t| Command::new(t).arg("--help").output().is_ok_and(|_| true));
    match (softhsm, provider, tools) {
        (Some(a), Some(b), true) => Some((a, b)),
        _ => {
            assert!(
                std::env::var_os("CODEPROOF_REQUIRE_PKCS11").is_none(),
                "CODEPROOF_REQUIRE_PKCS11 is set but SoftHSM, pkcs11-tool or the OpenSSL pkcs11 provider is missing"
            );
            None
        }
    }
}

// @req(CP-61)
#[test]
fn a_pkcs11_key_in_softhsm_signs_a_checkpoint() {
    let Some((module, provider)) = hsm_parts() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let tokens = dir.path().join("tokens");
    std::fs::create_dir_all(&tokens).unwrap();
    let conf = dir.path().join("softhsm2.conf");
    std::fs::write(
        &conf,
        format!(
            "directories.tokendir = {}\nobjectstore.backend = file\n",
            tokens.display()
        ),
    )
    .unwrap();
    let ossl = dir.path().join("openssl.cnf");
    std::fs::write(
        &ossl,
        format!(
            "openssl_conf = openssl_init\n[openssl_init]\nproviders = provider_sect\n[provider_sect]\ndefault = default_sect\npkcs11 = pkcs11_sect\n[default_sect]\nactivate = 1\n[pkcs11_sect]\nmodule = {}\npkcs11-module-path = {}\npkcs11-module-token-pin = 1234\npkcs11-module-quirks = no-deinit\nactivate = 1\n",
            provider.display(),
            module.display()
        ),
    )
    .unwrap();
    let env = [("SOFTHSM2_CONF", s(&conf)), ("OPENSSL_CONF", s(&ossl))];
    // The SoftHSM tools link OpenSSL themselves: they get only the SoftHSM
    // config, so the pkcs11 provider is never loaded inside the token.
    let run_ok = |c: &mut Command, with_ossl: bool| {
        let n = if with_ossl { 2 } else { 1 };
        let o = c.envs(env[..n].iter().copied()).output().unwrap();
        assert!(
            o.status.success(),
            "{c:?} failed ({:?})\nstdout: {}\nstderr: {}",
            o.status,
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        o.stdout
    };
    let ok = |c: &mut Command| run_ok(c, false);
    ok(Command::new("softhsm2-util").args([
        "--init-token",
        "--free",
        "--label",
        "cp",
        "--pin",
        "1234",
        "--so-pin",
        "5678",
    ]));
    ok(Command::new("pkcs11-tool")
        .arg("--module")
        .arg(&module)
        .args([
            "--login",
            "--pin",
            "1234",
            "--token-label",
            "cp",
            "--keypairgen",
            "--key-type",
            "EC:edwards25519",
            "--label",
            "sig",
            "--id",
            "01",
        ]));
    let uri = "pkcs11:token=cp;object=sig;type=private";
    let pubkey = dir.path().join("hsm.pub.pem");
    std::fs::write(
        &pubkey,
        run_ok(
            Command::new("openssl").args(["pkey", "-in", uri, "-pubout"]),
            true,
        ),
    )
    .unwrap();
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"p":1}"#).unwrap();
    let cp = dir.path().join("cp.json");
    let (code, _, e) = run_env(
        &[
            "audit",
            "checkpoint",
            s(&log),
            "--sign-key",
            uri,
            "-o",
            s(&cp),
        ],
        &env,
    );
    assert_eq!(code, Some(0), "{e}");
    let c: Value = serde_json::from_str(&std::fs::read_to_string(&cp).unwrap()).unwrap();
    assert_eq!(c["key_id"], id(&pubkey).as_str());
    let (code, o, e) = run(&[
        "audit",
        "verify-log",
        s(&log),
        "--checkpoint",
        s(&cp),
        "--key",
        s(&pubkey),
    ]);
    assert_eq!(
        code,
        Some(0),
        "an HSM signature verifies with no HSM: {o}{e}"
    );

    // A decision signed through the HSM verifies against its public key.
    let pol = dir.path().join("p.toml");
    std::fs::write(
        &pol,
        "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n",
    )
    .unwrap();
    let rep = dir.path().join("r.json");
    report(&rep, None);
    let d = dir.path().join("d.json");
    let (code, o, e) = run_env(
        &[
            "--color",
            "never",
            "gate",
            "--policy",
            s(&pol),
            "--report",
            s(&rep),
            "--repo",
            s(dir.path()),
            "--sign-key",
            uri,
            "--decision-out",
            s(&d),
        ],
        &env,
    );
    assert_eq!(code, Some(0), "{o}{e}");
    let (code, o, _) = run(&["check-decision", s(&d), "--verify-key", s(&pubkey)]);
    assert_eq!(code, Some(0), "{o}");
}

// ---------------------------------------------------------------- keyrings

// @req(CP-61)
#[test]
fn a_keyring_grants_roles_inside_a_validity_window() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "a") else {
        return;
    };
    let Some((_, other)) = ed25519(dir.path(), "b") else {
        return;
    };
    let ring = dir.path().join("keyring.toml");
    let write = |t: &str| std::fs::write(&ring, t).unwrap();
    write(&format!(
        "[[key]]\npublic_key = \"a.pub.pem\"\nroles = [\"evidence\", \"layer:*\"]\nid = \"{}\"\nnot_before = \"2026-01-01T00:00:00Z\"\nnot_after = \"2126-01-01T00:00:00Z\"\n\n[[key]]\npublic_key = \"b.pub.pem\"\nroles = [\"layer:team\"]\n",
        id(&pubkey)
    ));
    let k = keys::Keyring::load(&ring).unwrap();
    let a = id(&pubkey);
    let b = id(&other);
    let t = |x: &str| x.parse::<jiff::Timestamp>().unwrap();
    let mid = t("2026-06-01T00:00:00Z");
    assert!(k.check(&a, "evidence", mid).is_ok());
    assert!(
        k.check(&a, "layer:org", mid).is_ok(),
        "layer:* covers any layer"
    );
    assert!(k.check(&a, "decision", mid).is_err(), "role not granted");
    assert!(k.check(&a, "evidence", t("2025-12-31T23:59:59Z")).is_err());
    assert!(k.check(&a, "evidence", t("2126-01-01T00:00:01Z")).is_err());
    assert!(k.check(&b, "layer:team", mid).is_ok());
    assert!(
        k.check(&b, "layer:org", mid).is_err(),
        "a team key cannot sign the org layer"
    );
    assert!(k.check("00112233", "evidence", mid).is_err(), "unknown key");
    // A private key file names the same key. This asks about the real time, so
    // the window has to be open whenever the test runs.
    assert!(k.check_file(&key, "layer:x").is_ok());
    assert!(k.check_file(&key, "approval").is_err());

    for (bad, why) in [
        ("roles = [\"admin\"]", "unknown role"),
        ("roles = [\"layer:a*b\"]", "wildcard inside a name"),
        ("roles = []", "no roles"),
        ("roles = [\"evidence\"]\nid = \"deadbeef\"", "wrong id"),
        (
            "roles = [\"evidence\"]\nnot_before = \"2027-01-01T00:00:00Z\"\nnot_after = \"2026-01-01T00:00:00Z\"",
            "window backwards",
        ),
        ("roles = [\"evidence\"]\nowner = \"x\"", "unknown field"),
    ] {
        write(&format!("[[key]]\npublic_key = \"b.pub.pem\"\n{bad}\n"));
        assert!(keys::Keyring::load(&ring).is_err(), "{why}");
    }
    write("[[key]]\npublic_key = \"a.pem\"\nroles = [\"evidence\"]\n");
    let err = format!("{:#}", keys::Keyring::load(&ring).unwrap_err());
    assert!(err.contains("private"), "{err}");
    write(
        "[[key]]\npublic_key = \"b.pub.pem\"\nroles = [\"evidence\"]\n[[key]]\npublic_key = \"b.pub.pem\"\nroles = [\"approval\"]\n",
    );
    assert!(keys::Keyring::load(&ring).is_err(), "duplicate key");
    write("# empty\n");
    assert!(
        keys::Keyring::load(&ring).is_err(),
        "an empty keyring trusts nothing"
    );
}

fn report(path: &Path, key: Option<&Path>) {
    let checks = (0..3)
        .map(|i| {
            Check::new(format!("c{i}"), "check", EvidenceKind::Observed).verdict(CheckVerdict::Pass)
        })
        .collect();
    let mut r = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: "svc".into(),
            version: None,
            digest: None,
        },
        checks,
    );
    r.seal(key).unwrap();
    std::fs::write(path, r.to_json().unwrap()).unwrap();
}

/// A layer file signed (attested) with `key`.
fn layer(dir: &Path, file: &str, name: &str, serial: Option<u64>, key: &Path) -> PathBuf {
    let p = dir.join(file);
    let serial = serial
        .map(|n| format!("serial = {n}\n"))
        .unwrap_or_default();
    std::fs::write(
        &p,
        format!("[policy]\nname = \"{name}\"\n{serial}\n[[rules]]\nid = \"{name}-tests\"\nchecks = \"c*\"\nmin_checks = 1\n"),
    )
    .unwrap();
    let (code, _, e) = run(&[
        "attest",
        "sign",
        s(&p),
        "--purpose",
        policy_layers::PURPOSE,
        "--key",
        s(key),
        "--signer",
        name,
    ]);
    assert_eq!(code, Some(0), "{e}");
    p
}

struct Fixture {
    dir: tempfile::TempDir,
    org: (PathBuf, PathBuf),
    team: (PathBuf, PathBuf),
    gate_key: (PathBuf, PathBuf),
    repo_policy: PathBuf,
    report: PathBuf,
}

fn fixture() -> Option<Fixture> {
    let dir = tempfile::tempdir().unwrap();
    let org = ed25519(dir.path(), "org")?;
    let team = ed25519(dir.path(), "team")?;
    let gate_key = ed25519(dir.path(), "gate")?;
    let repo_policy = dir.path().join("repo.toml");
    std::fs::write(
        &repo_policy,
        "[policy]\nname = \"repo\"\nrequire_all_checks_pass = true\n",
    )
    .unwrap();
    let report_path = dir.path().join("r.json");
    report(&report_path, None);
    Some(Fixture {
        dir,
        org,
        team,
        gate_key,
        repo_policy,
        report: report_path,
    })
}

impl Fixture {
    fn p(&self, f: &str) -> PathBuf {
        self.dir.path().join(f)
    }
    fn gate(&self, extra: &[&str]) -> (Option<i32>, String, String) {
        let mut a = vec![
            "--color",
            "never",
            "gate",
            "--policy",
            s(&self.repo_policy),
            "--report",
            s(&self.report),
            "--repo",
            s(self.dir.path()),
        ];
        a.extend_from_slice(extra);
        run(&a)
    }
}

// @req(CP-61)
#[test]
fn each_layer_needs_its_own_key_and_role() {
    let Some(f) = fixture() else {
        return;
    };
    let org_by_team = layer(f.dir.path(), "org.toml", "org", None, &f.team.0);
    let team_layer = layer(f.dir.path(), "team.toml", "team", None, &f.team.0);
    let named = |n: &str, k: &Path| format!("{n}={}", k.display());
    // The org layer must verify with the org key: a team-signed file that
    // names itself `org` is refused.
    let (code, o, e) = f.gate(&[
        "--base-policy",
        s(&org_by_team),
        "--base-policy",
        s(&team_layer),
        "--layer-key-for",
        &named("org", &f.org.1),
        "--layer-key-for",
        &named("team", &f.team.1),
    ]);
    assert_eq!(code, Some(2), "{o}{e}");
    let org_layer = layer(f.dir.path(), "org2.toml", "org", None, &f.org.0);
    let ok_args = [
        "--base-policy",
        s(&org_layer),
        "--base-policy",
        s(&team_layer),
    ];
    let (code, o, e) = f.gate(
        &[
            &ok_args[..],
            &[
                "--layer-key-for",
                &named("org", &f.org.1),
                "--layer-key-for",
                &named("team", &f.team.1),
                "--decision-out",
                s(&f.p("d.json")),
            ],
        ]
        .concat(),
    );
    assert_eq!(code, Some(0), "{o}{e}");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(f.p("d.json")).unwrap()).unwrap();
    assert_eq!(d["policy"]["layers"][0]["key_id"], id(&f.org.1).as_str());
    assert_eq!(d["policy"]["layers"][1]["key_id"], id(&f.team.1).as_str());
    // No key for a layer is an error, as is a base policy with no key.
    let (code, _, e) =
        f.gate(&[&ok_args[..], &["--layer-key-for", &named("org", &f.org.1)]].concat());
    assert_eq!(code, Some(2));
    assert!(e.contains("no key for policy layer `team`"), "{e}");
    let (code, _, e) = f.gate(&ok_args);
    assert_eq!(code, Some(2));
    assert!(e.contains("--layer-key"), "{e}");

    // With a keyring, a key needs the role for what it signs: the team key
    // may sign `layer:team` only, so it cannot be bound to the org layer
    // even when the org file is signed by it.
    let ring = f.p("keyring.toml");
    std::fs::write(
        &ring,
        "[[key]]\npublic_key = \"org.pub.pem\"\nroles = [\"layer:org\"]\n[[key]]\npublic_key = \"team.pub.pem\"\nroles = [\"layer:team\"]\n[[key]]\npublic_key = \"gate.pub.pem\"\nroles = [\"decision\"]\n",
    )
    .unwrap();
    let (code, o, e) = f.gate(&[
        "--base-policy",
        s(&org_by_team),
        "--layer-key-for",
        &named("org", &f.team.1),
        "--keyring",
        s(&ring),
    ]);
    assert_eq!(code, Some(2), "{o}{e}");
    assert!(e.contains("may not sign as layer:org"), "{e}");
    let with_ring = |extra: &[&str]| {
        f.gate(
            &[
                &ok_args[..],
                &[
                    "--layer-key-for",
                    &named("org", &f.org.1),
                    "--layer-key-for",
                    &named("team", &f.team.1),
                    "--keyring",
                    s(&ring),
                ],
                extra,
            ]
            .concat(),
        )
    };
    let (code, o, e) = with_ring(&["--sign-key", s(&f.gate_key.0)]);
    assert_eq!(code, Some(0), "{o}{e}");
    // The org key holds no decision role.
    let (code, _, e) = with_ring(&["--sign-key", s(&f.org.0)]);
    assert_eq!(code, Some(2));
    assert!(e.contains("may not sign as decision"), "{e}");
    // Nor an evidence role.
    let (code, _, e) = with_ring(&["--evidence-key", s(&f.org.1)]);
    assert_eq!(code, Some(2));
    assert!(e.contains("as evidence"), "{e}");

    // check-decision applies the keyring at decided_at.
    let (code, _, e) = with_ring(&[
        "--sign-key",
        s(&f.gate_key.0),
        "--decision-out",
        s(&f.p("signed.json")),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let (code, o, _) = run(&[
        "check-decision",
        s(&f.p("signed.json")),
        "--verify-key",
        s(&f.gate_key.1),
        "--keyring",
        s(&ring),
    ]);
    assert_eq!(code, Some(0), "{o}");
    std::fs::write(
        f.p("narrow.toml"),
        "[[key]]\npublic_key = \"org.pub.pem\"\nroles = [\"layer:org\"]\n[[key]]\npublic_key = \"team.pub.pem\"\nroles = [\"layer:team\"]\n[[key]]\npublic_key = \"gate.pub.pem\"\nroles = [\"decision\"]\nnot_before = \"2099-01-01T00:00:00Z\"\n",
    )
    .unwrap();
    let (code, o, _) = run(&[
        "check-decision",
        s(&f.p("signed.json")),
        "--keyring",
        s(&f.p("narrow.toml")),
    ]);
    assert_eq!(code, Some(2), "signed before the key was valid: {o}");
    assert!(o.contains("not valid until"), "{o}");
}

// ---------------------------------------------------------------- rollback

// @req(CP-61)
#[test]
fn an_older_policy_layer_is_refused_once_a_newer_one_is_logged() {
    let Some(f) = fixture() else {
        return;
    };
    let v1 = layer(f.dir.path(), "org1.toml", "org", Some(1), &f.org.0);
    let v2 = layer(f.dir.path(), "org2.toml", "org", Some(2), &f.org.0);
    let unnumbered = layer(f.dir.path(), "org0.toml", "org", None, &f.org.0);
    let log = f.p("audit.jsonl");
    let with = |l: &Path, extra: &[&str]| {
        f.gate(
            &[
                &[
                    "--base-policy",
                    s(l),
                    "--layer-key",
                    s(&f.org.1),
                    "--log",
                    s(&log),
                ][..],
                extra,
            ]
            .concat(),
        )
    };
    // v1, then v2, are accepted and logged with their serials.
    assert_eq!(with(&v1, &[]).0, Some(0));
    assert_eq!(with(&v2, &[]).0, Some(0));
    let serials = translog::layer_serials(&translog::read(&log).unwrap(), |_| true);
    assert_eq!(serials.get(&("org".to_string(), id(&f.org.1))), Some(&2));
    // Replaying the older, validly signed v1 is a rollback.
    let (code, o, e) = with(&v1, &[]);
    assert_eq!(code, Some(2), "{o}{e}");
    assert!(e.contains("serial 1, older than 2"), "{e}");
    // A layer with no serial cannot dodge the floor.
    let (code, _, e) = with(&unnumbered, &[]);
    assert_eq!(code, Some(2));
    assert!(e.contains("states no serial"), "{e}");
    // A pinned floor applies without a log.
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&v2),
        "--layer-key",
        s(&f.org.1),
        "--min-layer-version",
        "org=3",
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("older than 3"), "{e}");
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&v2),
        "--layer-key",
        s(&f.org.1),
        "--min-layer-version",
        "org=2",
    ]);
    assert_eq!(code, Some(0), "{e}");
    assert_eq!(f.gate(&["--min-layer-version", "org=x"]).0, Some(2));
    // A decision for a layer without a serial keeps the old decision shape.
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&unnumbered),
        "--layer-key",
        s(&f.org.1),
        "--decision-out",
        s(&f.p("d0.json")),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(f.p("d0.json")).unwrap()).unwrap();
    assert!(d["policy"]["layers"][0].get("serial").is_none(), "{d}");
}

// The gate read the log, another one logged a newer layer or a revocation,
// and the gate logged its decision after that. It reads its policy from a
// pipe here, which happens in between.
// @req(CP-61)
#[cfg(unix)]
#[test]
fn a_gate_checks_the_log_again_when_it_logs_its_decision() {
    let Some(f) = fixture() else {
        return;
    };
    let v1 = layer(f.dir.path(), "org1.toml", "org", Some(1), &f.org.0);
    let v2 = layer(f.dir.path(), "org2.toml", "org", Some(2), &f.org.0);
    let (log, out) = (f.p("audit.jsonl"), f.p("d.json"));
    let content = std::fs::read(&f.repo_policy).unwrap();
    let args = |l: &Path| -> Vec<String> {
        [
            "--base-policy",
            s(l),
            "--layer-key",
            s(&f.org.1),
            "--log",
            s(&log),
        ]
        .map(String::from)
        .to_vec()
    };
    let gate = |l: &Path, extra: &[&str]| {
        let all = args(l);
        f.gate(&[&all.iter().map(String::as_str).collect::<Vec<_>>(), extra].concat())
    };
    let revoke = f.p("rev.json");
    std::fs::write(
        &revoke,
        json!({"revoked_key_ids": [id(&f.team.1)]}).to_string(),
    )
    .unwrap();
    // What the second gate is given, what happens meanwhile, and why the
    // second gate is refused, if it is.
    type Meanwhile<'a> = &'a dyn Fn();
    let newer: Meanwhile = &|| assert_eq!(gate(&v2, &[]).0, Some(0));
    let revoked: Meanwhile = &|| {
        let (code, _, e) = run(&[
            "audit",
            "append",
            s(&log),
            "--kind",
            "revocation",
            s(&revoke),
        ]);
        assert_eq!(code, Some(0), "{e}");
    };
    let removed: Meanwhile = &|| std::fs::remove_file(&log).unwrap();
    let exchanged: Meanwhile = &|| {
        std::fs::remove_file(&log).unwrap();
        for _ in 0..3 {
            assert_eq!(gate(&v2, &[]).0, Some(0));
        }
    };
    let team = ["--approver-key", s(&f.team.1)];
    for (l, extra, meanwhile, why) in [
        (&v2, &[][..], removed, "cut or exchanged"),
        (&v2, &[], exchanged, "cut or exchanged"),
        (&v1, &[], newer, "serial 1, older than 2"),
        (&v2, &[], newer, ""),
        (&v2, &team, revoked, "was revoked at entry"),
    ] {
        let _ = std::fs::remove_file(&log);
        assert_eq!(gate(&v1, &["--decision-out", s(&out)]).0, Some(0));
        let pipe = f.p("pipe.toml");
        let _ = std::fs::remove_file(&pipe);
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        let second = Command::new(bin())
            .args(["gate", "--policy", s(&pipe), "--repo"])
            .arg(f.dir.path())
            .args(["--report", s(&f.report)])
            .args(["--decision-out", s(&out)])
            .args(args(l))
            .args(extra)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Opens once the gate opens it to read.
        let mut w = std::fs::OpenOptions::new().write(true).open(&pipe).unwrap();
        meanwhile();
        let held = std::fs::read(&log).unwrap_or_default();
        std::io::Write::write_all(&mut w, &content).unwrap();
        drop(w);
        let o = second.wait_with_output().unwrap();
        let e = String::from_utf8_lossy(&o.stderr);
        let now = std::fs::read(&log).unwrap_or_default();
        if why.is_empty() {
            assert_eq!(o.status.code(), Some(0), "{e}");
            let written = std::fs::read_to_string(&out).unwrap();
            let last = translog::read(&log).unwrap().pop().unwrap();
            assert_eq!(last.record.trim(), written.trim());
            assert!(now.len() > held.len());
        } else {
            assert_eq!(o.status.code(), Some(2), "{e}");
            assert!(now == held, "{e}");
            assert!(e.contains(why), "{e}");
            // Neither this decision, which is not in the log, nor the one
            // that an earlier run had written there: what it leaves is empty.
            assert_eq!(std::fs::read(&out).unwrap_or_default(), b"");
            assert!(o.stdout.is_empty());
        }
    }
}

// @req(CP-61)
#[test]
fn a_decision_that_cannot_be_written_is_not_logged_and_replaces_no_log() {
    let Some(f) = fixture() else {
        return;
    };
    let log = f.p("audit.jsonl");
    let gate = |out: &Path| f.gate(&["--log", s(&log), "--decision-out", s(out)]);
    // One that is not there yet, in a directory that is not, and the lock.
    let new = f.p("new/a.jsonl");
    for out in [&new, &f.p("new/a.jsonl.lock")] {
        let (code, _, e) = f.gate(&["--log", s(&new), "--decision-out", s(out)]);
        assert_eq!(code, Some(2), "{e}");
        assert!(!new.exists() && e.contains("would be replaced"), "{e}");
    }
    #[cfg(unix)]
    {
        let link = f.p("link.jsonl");
        std::os::unix::fs::symlink("nothing.jsonl", &link).unwrap();
        for (log, out) in [
            (&link, f.p("nothing.jsonl")),
            (&f.p("nothing.jsonl"), link.clone()),
        ] {
            let (code, _, e) = f.gate(&["--log", s(log), "--decision-out", s(&out)]);
            assert_eq!(code, Some(2), "{e}");
            assert!(e.contains("would be replaced"), "{e}");
        }
    }
    // Neither the log nor any lock is touched when only a directory that the
    // gate has to make shows that they are one.
    let old = f.p("old.jsonl");
    assert_eq!(f.gate(&["--log", s(&old)]).0, Some(0));
    let kept = std::fs::read(&old).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("old.jsonl", f.p("to-old")).unwrap();
    for (n, (log, out)) in [
        ("old.jsonl", "x0/../old.jsonl"),
        ("x1/../old.jsonl", "old.jsonl"),
        ("old.jsonl", "x2/../old.jsonl.lock"),
        #[cfg(unix)]
        ("x3/../to-old", "x3/../old.jsonl.lock"),
    ]
    .into_iter()
    .enumerate()
    {
        let lock = f.p("old.jsonl.lock");
        std::fs::write(&lock, "1 elsewhere\n").unwrap();
        // Joined as text: these paths must reach the gate as they are.
        let at = |p: &str| format!("{}/{p}", s(f.dir.path()));
        let (code, _, e) = f.gate(&["--log", &at(log), "--decision-out", &at(out)]);
        assert_eq!(code, Some(2), "{n}: {e}");
        assert!(std::fs::read(&old).unwrap() == kept, "{n}: {e}");
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), "1 elsewhere\n");
        std::fs::remove_file(&lock).unwrap();
    }
    #[cfg(unix)]
    {
        // The lock of the name behind a link, and a link to a lock.
        std::fs::create_dir(f.p("ln")).unwrap();
        std::os::unix::fs::symlink("../old.jsonl", f.p("ln/a.jsonl")).unwrap();
        std::os::unix::fs::symlink("old.jsonl.lock", f.p("to-lock")).unwrap();
        // And a directory by two names, with a log that is not there yet.
        std::os::unix::fs::symlink(".", f.p("ln/same")).unwrap();
        for (log, out) in [
            ("ln/a.jsonl", "old.jsonl.lock"),
            ("old.jsonl", "to-lock"),
            ("ln/new.jsonl", "ln/same/new.jsonl"),
            ("ln/new.jsonl", "ln/same/new.jsonl.lock"),
            ("ln/new.jsonl", "ln/same/new.jsonl.lock/d.json"),
        ] {
            let (code, _, e) = f.gate(&["--log", s(&f.p(log)), "--decision-out", s(&f.p(out))]);
            assert_eq!(code, Some(2), "{e}");
            assert!(e.contains("would be replaced"), "{e}");
            assert!(!f.p("old.jsonl.lock").exists());
        }
        assert_eq!(std::fs::read_dir(f.p("ln")).unwrap().count(), 2);
    }
    // The log itself, before and after there is one, by another spelling.
    std::fs::create_dir(f.p("sub")).unwrap();
    let same = f.p("sub/../audit.jsonl");
    let (code, _, e) = gate(&same);
    assert_eq!(code, Some(2), "{e}");
    assert!(!log.exists() && e.contains("would be replaced"), "{e}");
    assert_eq!(gate(&f.p("d.json")).0, Some(0));
    let before = std::fs::read(&log).unwrap();
    assert_eq!(gate(&same).0, Some(2));
    assert!(std::fs::read(&log).unwrap() == before);
    // Below a file, where nothing can be made, and a directory.
    for out in ["d.json/x.json", "sub"] {
        let (code, _, e) = gate(&f.p(out));
        assert_eq!(code, Some(2), "{e}");
        assert!(std::fs::read(&log).unwrap() == before, "{out}");
    }
}

// @req(CP-61)
#[test]
fn gates_that_make_one_directory_at_once_all_decide() {
    let Some(f) = fixture() else {
        return;
    };
    for round in 0..6 {
        std::thread::scope(|s_| {
            for n in 0..6 {
                let (log, f) = (f.p("audit.jsonl"), &f);
                let out = f.p(&format!("art{round}/a/b/c/d{n}.json"));
                s_.spawn(move || {
                    let (code, _, e) = f.gate(&["--log", s(&log), "--decision-out", s(&out)]);
                    assert_eq!(code, Some(0), "{e}");
                    assert!(std::fs::metadata(&out).unwrap().len() > 0);
                });
            }
        });
    }
    assert_eq!(translog::read(&f.p("audit.jsonl")).unwrap().len(), 36);
}

// Every signature in the log was checked, by a program started for each.
// @req(CP-61)
#[test]
fn a_signature_is_checked_only_where_it_can_raise_a_floor() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("audit.jsonl");
    for serial in [1, 1, 1, 3, 2, 3, 3, 4] {
        let d = json!({"policy": {"layers": [{"name": "org", "key_id": "AB", "serial": serial}]}});
        translog::append(&log, "decision", d.to_string().as_bytes()).unwrap();
    }
    translog::append(&log, "decision", b"{}").unwrap();
    let entries = translog::read(&log).unwrap();
    let checked = std::cell::RefCell::new(Vec::new());
    let floors = translog::layer_serials(&entries, |record| {
        let v: Value = serde_json::from_str(record).unwrap();
        let serial = v["policy"]["layers"][0]["serial"].as_u64().unwrap();
        checked.borrow_mut().push(serial);
        serial != 4
    });
    assert_eq!(floors[&("org".to_string(), "ab".to_string())], 3);
    assert_eq!(*checked.borrow(), [1, 3, 4]);
}

// @req(CP-66)
#[cfg(unix)]
#[test]
fn an_interrupted_gate_stops_its_signer() {
    use std::os::unix::fs::PermissionsExt;
    let Some(f) = fixture() else {
        return;
    };
    let (signer, pid) = (f.p("slow.sh"), f.p("pid"));
    std::fs::write(
        &signer,
        format!(
            "#!/bin/sh\nsleep 50 &\necho $! > {0}.tmp\nmv {0}.tmp {0}\nwait\n",
            s(&pid)
        ),
    )
    .unwrap();
    std::fs::set_permissions(&signer, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut gate = Command::new(bin())
        .args(["gate", "--policy", s(&f.repo_policy), "--report"])
        .args([s(&f.report), "--repo", s(f.dir.path()), "--sign-key"])
        .arg(format!("command:{}", s(&signer)))
        .spawn()
        .unwrap();
    let gone = |pid: i32| {
        // SAFETY: signal 0 only asks whether the process is there.
        let there = unsafe { libc::kill(pid, 0) } == 0;
        !there
            || std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| s.contains(") Z "))
    };
    let start = std::time::Instant::now();
    while !pid.exists() {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let sleeper: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: a signal to the process this test started.
    unsafe { libc::kill(gate.id() as i32, libc::SIGTERM) };
    gate.wait().unwrap();
    while !gone(sleeper) {
        assert!(start.elapsed().as_secs() < 40, "the signer goes on");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------- revocation

// @req(CP-61)
#[test]
fn revocation_in_the_log_stops_a_key_from_that_entry_on() {
    let Some(f) = fixture() else {
        return;
    };
    let log = f.p("audit.jsonl");
    let gate_key = s(&f.gate_key.0);
    let (code, _, e) = f.gate(&[
        "--sign-key",
        gate_key,
        "--log",
        s(&log),
        "--decision-out",
        s(&f.p("before.json")),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let kid = id(&f.gate_key.1);
    let rev = f.p("rev.json");
    std::fs::write(
        &rev,
        json!({"revoked_key_ids": [kid], "reason": "laptop lost"}).to_string(),
    )
    .unwrap();
    let (code, _, e) = run(&["audit", "append", s(&log), "--kind", "revocation", s(&rev)]);
    assert_eq!(code, Some(0), "{e}");

    // The decision logged before the revocation keeps its standing.
    let (code, o, _) = run(&[
        "check-decision",
        s(&f.p("before.json")),
        "--verify-key",
        s(&f.gate_key.1),
        "--log",
        s(&log),
    ]);
    assert_eq!(code, Some(0), "{o}");
    // The gate refuses the revoked key from now on, and logs nothing.
    let (code, _, e) = f.gate(&["--sign-key", gate_key, "--log", s(&log)]);
    assert_eq!(code, Some(2));
    assert!(e.contains("revoked at entry 1"), "{e}");
    assert_eq!(translog::read(&log).unwrap().len(), 2);
    // A decision signed by it (made without the log) cannot be logged later.
    let (code, _, e) = f.gate(&[
        "--sign-key",
        gate_key,
        "--decision-out",
        s(&f.p("after.json")),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let (code, _, e) = run(&[
        "audit",
        "append",
        s(&log),
        "--kind",
        "decision",
        s(&f.p("after.json")),
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("revoked at entry 1"), "{e}");
    // ...and check-decision with the log refuses it as unlogged.
    let (code, o, _) = run(&["check-decision", s(&f.p("after.json")), "--log", s(&log)]);
    assert_eq!(code, Some(2));
    assert!(o.contains("not in"), "{o}");
    assert_eq!(run(&["audit", "verify-log", s(&log)]).0, Some(0));
    // A log that does not verify is not a trust anchor: the gate refuses it.
    let tampered = f.p("tampered.jsonl");
    std::fs::write(
        &tampered,
        std::fs::read_to_string(&log)
            .unwrap()
            .replace("laptop lost", "laptop found"),
    )
    .unwrap();
    let (code, _, e) = f.gate(&["--log", s(&tampered)]);
    assert_eq!(code, Some(2));
    assert!(e.contains("does not verify"), "{e}");

    // A revocation record must name key ids.
    for bad in [
        json!({"reason": "x"}),
        json!({"revoked_key_ids": ["not hex!"]}),
        json!({"revoked_key_ids": []}),
    ] {
        std::fs::write(&rev, bad.to_string()).unwrap();
        assert_eq!(
            run(&["audit", "append", s(&log), "--kind", "revocation", s(&rev)]).0,
            Some(2),
            "{bad}"
        );
    }

    // verify finds an entry that relies on a key revoked before it.
    let entry = |seq: u64, kind: &str, record: Value| translog::Entry {
        schema: translog::SCHEMA.into(),
        seq,
        appended_at: jiff::Timestamp::now(),
        kind: kind.into(),
        record_sha256: String::new(),
        record: record.to_string(),
        prev: String::new(),
        hash: String::new(),
    };
    let signed = |k: &str| json!({"signature": {"key_id": k}});
    let rev = |k: &str| json!({"revoked_key_ids": [k]});
    let es = vec![
        entry(0, "decision", signed("aabbccdd")),
        entry(1, "revocation", rev("AABBCCDD")),
    ];
    assert_eq!(
        translog::revoked_signature(&es),
        None,
        "before the revocation stays valid"
    );
    let mut es2 = es.clone();
    es2.push(entry(
        2,
        "decision",
        json!({"evidence": [{"path": "r", "key_id": "aabbccdd"}]}),
    ));
    let why = translog::revoked_signature(&es2).unwrap();
    assert!(
        why.contains("entry 2") && why.contains("revoked at entry 1"),
        "{why}"
    );
    let mut es3 = es;
    es3.push(entry(
        2,
        "decision",
        json!({"policy": {"layers": [{"name": "org", "key_id": "aabbccdd"}]}}),
    ));
    assert!(
        translog::revoked_signature(&es3).is_some(),
        "layer keys count"
    );
    // Pre-0.33 revocation records with a single key_id still revoke.
    assert_eq!(
        translog::revoked_ids(&json!({"key_id": "AbCd1234"})),
        vec!["abcd1234"]
    );
}

// ---------------------------------------------------------------- witnesses

// @req(CP-61)
#[test]
fn checkpoint_witnesses_are_counted_and_refuse_a_rewritten_log() {
    let dir = tempfile::tempdir().unwrap();
    let Some((lk, lpub)) = ed25519(dir.path(), "log") else {
        return;
    };
    let Some((w1, w1pub)) = ed25519(dir.path(), "w1") else {
        return;
    };
    let Some((w2, w2pub)) = ed25519(dir.path(), "w2") else {
        return;
    };
    let log = dir.path().join("log.jsonl");
    for i in 0..3 {
        translog::append(&log, "policy", json!({"n": i}).to_string().as_bytes()).unwrap();
    }
    let cp = translog::checkpoint(&log, &lk).unwrap();
    let c1 = translog::cosign(&log, &cp, &w1, None).unwrap();
    let c2 = translog::cosign(&log, &c1, &w2, None).unwrap();
    assert_eq!(c2.witnesses.len(), 2);
    // Cosigning twice with one key replaces, not duplicates.
    assert_eq!(
        translog::cosign(&log, &c2, &w1, None)
            .unwrap()
            .witnesses
            .len(),
        2
    );
    // The log's own key is not a witness.
    assert!(translog::cosign(&log, &cp, &lk, None).is_err());

    let both = [w1pub.clone(), w2pub.clone()];
    let opts = |c: &translog::Checkpoint, need: usize, keys: &[PathBuf]| {
        translog::verify_with(
            &log,
            &translog::VerifyOptions {
                checkpoint: Some((c, lpub.as_path())),
                witness_keys: keys,
                witnesses: need,
            },
        )
        .unwrap()
    };
    assert!(opts(&c2, 2, &both).valid);
    let v = opts(&c1, 2, &both);
    assert!(!v.valid && v.reason.unwrap().contains("1 of the 2"));
    assert!(
        !opts(&c2, 2, &both[..1]).valid,
        "an untrusted witness does not count"
    );
    let mut forged = c2.clone();
    forged.witnesses[1].signature_hex = forged.witnesses[0].signature_hex.clone();
    assert!(
        !opts(&forged, 2, &both).valid,
        "a copied signature does not verify"
    );
    let mut dup = c1.clone();
    dup.witnesses.push(dup.witnesses[0].clone());
    assert!(!opts(&dup, 2, &both).valid, "one witness counts once");

    // A witness refuses a log that no longer holds the head, and a new
    // checkpoint that does not extend the one it signed before.
    translog::append(&log, "policy", br#"{"n":3}"#).unwrap();
    let later = translog::checkpoint(&log, &lk).unwrap();
    assert!(
        translog::cosign(&log, &later, &w1, Some(&c1)).is_ok(),
        "the log grew"
    );
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let fork = dir.path().join("fork.jsonl");
    std::fs::write(&fork, format!("{}\n", lines[0])).unwrap();
    for i in 0..3 {
        translog::append(&fork, "policy", json!({"forked": i}).to_string().as_bytes()).unwrap();
    }
    let forked = translog::checkpoint(&fork, &lk).unwrap();
    let err = format!(
        "{:#}",
        translog::cosign(&fork, &forked, &w1, Some(&c1)).unwrap_err()
    );
    assert!(err.contains("rewritten"), "{err}");
    assert!(
        translog::cosign(&fork, &cp, &w1, None).is_err(),
        "fork lacks the head"
    );
    let short = translog::cosign(&log, &cp, &w1, Some(&later));
    assert!(format!("{:#}", short.unwrap_err()).contains("truncated"));

    // The CLI: cosign, then verify-log --witnesses.
    let cpf = dir.path().join("cp.json");
    std::fs::write(&cpf, serde_json::to_string(&later).unwrap()).unwrap();
    let cs = dir.path().join("cs.json");
    let (code, _, e) = run(&[
        "audit",
        "cosign",
        s(&log),
        "--checkpoint",
        s(&cpf),
        "--sign-key",
        s(&w2),
        "-o",
        s(&cs),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let verify = |need: &str| {
        run(&[
            "audit",
            "verify-log",
            s(&log),
            "--checkpoint",
            s(&cs),
            "--key",
            s(&lpub),
            "--witness-key",
            s(&w1pub),
            "--witness-key",
            s(&w2pub),
            "--witnesses",
            need,
        ])
    };
    assert_eq!(verify("1").0, Some(0));
    let (code, o, _) = verify("2");
    assert_eq!(code, Some(1), "{o}");
    assert_eq!(
        verify("3").0,
        Some(2),
        "more witnesses than keys is a usage error"
    );
    let rev = dir.path().join("rev.txt");
    std::fs::write(&rev, format!("{}\n", id(&w2pub))).unwrap();
    let (code, o, _) = run(&[
        "audit",
        "verify-log",
        s(&log),
        "--checkpoint",
        s(&cs),
        "--key",
        s(&lpub),
        "--witness-key",
        s(&w2pub),
        "--witnesses",
        "1",
        "--revoked",
        s(&rev),
    ]);
    assert_eq!(code, Some(1), "{o}");
    // The log's own key does not count as a witness, even when listed.
    let mut own = cp.clone();
    let at = jiff::Timestamp::now();
    let msg = format!(
        "{}\nsize:{}\nhead:{}\nsigned_at:{at}\n",
        translog::WITNESS_SCHEMA,
        cp.size,
        cp.head
    );
    let (kid, sig) = sign_message_ed25519(msg.as_bytes(), &lk).unwrap();
    own.witnesses.push(translog::WitnessSignature {
        key_id: kid,
        signed_at: at,
        signature_hex: sig,
    });
    let with_log_key = [lpub.clone()];
    let v = translog::verify_with(
        &log,
        &translog::VerifyOptions {
            checkpoint: Some((&own, lpub.as_path())),
            witness_keys: &with_log_key,
            witnesses: 1,
        },
    )
    .unwrap();
    assert!(!v.valid, "the log key witnessing itself");
    // A checkpoint without witnesses still parses as before.
    let plain: Value = serde_json::to_value(&cp).unwrap();
    assert!(plain.get("witnesses").is_none());
}

// ---------------------------------------------------------------- locks

// Unix only: whether a lock's writer is gone is checked with `kill(pid, 0)`
// and the PID namespace; on Windows a stale lock is never taken over
// automatically (`process_gone` is false there) and is removed by hand.
// @req(CP-61)
#[cfg(unix)]
#[test]
fn a_stale_lock_is_taken_over_only_when_its_writer_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.jsonl");
    let lock = dir.path().join("log.jsonl.lock");
    let rec = dir.path().join("r.json");
    std::fs::write(&rec, r#"{"p":1}"#).unwrap();
    let host = std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty());
    let host = std::env::var("HOSTNAME")
        .ok()
        .or(host)
        .unwrap_or_else(|| "unknown-host".into());
    let env = [
        ("HOSTNAME", host.as_str()),
        ("CODEPROOF_LOG_LOCK_WAIT_SECS", "1"),
    ];
    let ns = std::fs::read_link("/proc/self/ns/pid")
        .map(|p| p.to_string_lossy().replace(char::is_whitespace, ""))
        .unwrap_or_else(|_| "-".into());
    let append = || {
        run_env(
            &["audit", "append", s(&log), "--kind", "policy", s(&rec)],
            &env,
        )
    };

    // A writer that has exited: its lock is taken over.
    let mut dead = Command::new("true").spawn().unwrap();
    let dead_pid = dead.id();
    dead.wait().unwrap();
    std::fs::write(
        &lock,
        format!("{dead_pid} {host} 2026-01-01T00:00:00Z {ns}\n"),
    )
    .unwrap();
    let (code, _, e) = append();
    assert_eq!(code, Some(0), "{e}");
    assert!(e.contains("taking over"), "{e}");
    assert!(!lock.exists());

    // A live writer keeps its lock, however old.
    let mut live = Command::new("sleep").arg("30").spawn().unwrap();
    std::fs::write(
        &lock,
        format!("{} {host} 2026-01-01T00:00:00Z {ns}\n", live.id()),
    )
    .unwrap();
    let (code, _, e) = append();
    live.kill().unwrap();
    let _ = live.wait();
    assert_eq!(code, Some(2), "{e}");
    assert!(e.contains("locked by another writer"), "{e}");
    assert!(lock.exists(), "a live writer's lock is never removed");

    // A lock from another host is never broken: its pid means nothing here.
    std::fs::write(
        &lock,
        format!("{dead_pid} some-other-host 2026-01-01T00:00:00Z {ns}\n"),
    )
    .unwrap();
    let (code, _, e) = append();
    assert_eq!(code, Some(2), "{e}");
    assert!(e.contains("remove"), "{e}");
    // A dead pid from another PID namespace (a container sharing the host
    // name) is not taken over: that pid means nothing here (debug pass).
    std::fs::write(
        &lock,
        format!("{dead_pid} {host} 2026-01-01T00:00:00Z pid:[4026599999]\n"),
    )
    .unwrap();
    assert_eq!(append().0, Some(2));
    // A lock in the pre-0.33 format (no namespace) is not taken over.
    std::fs::write(&lock, format!("{dead_pid} {host} 2026-01-01T00:00:00Z\n")).unwrap();
    assert_eq!(append().0, Some(2));
    // Unparseable contents are not taken over either.
    std::fs::write(&lock, "garbage\n").unwrap();
    assert_eq!(append().0, Some(2));
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(append().0, Some(0));
    assert_eq!(translog::read(&log).unwrap().len(), 2);
}

// ---------------------------------------------------------------- debug pass

fn edit_decision(from: &Path, to: &Path, f: impl FnOnce(&mut codeproof::accept::gate::Decision)) {
    let mut d: codeproof::accept::gate::Decision =
        serde_json::from_str(&std::fs::read_to_string(from).unwrap()).unwrap();
    f(&mut d);
    d.seal().unwrap();
    std::fs::write(to, serde_json::to_string_pretty(&d).unwrap()).unwrap();
}

// @req(CP-61)
#[test]
fn a_keyring_check_verifies_the_signature_it_vouches_for() {
    let Some(f) = fixture() else {
        return;
    };
    let ring = f.p("ring.toml");
    std::fs::write(
        &ring,
        "[[key]]\npublic_key = \"gate.pub.pem\"\nroles = [\"decision\"]\n",
    )
    .unwrap();
    let real = f.p("real.json");
    let (code, _, e) = f.gate(&["--sign-key", s(&f.gate_key.0), "--decision-out", s(&real)]);
    assert_eq!(code, Some(0), "{e}");
    let check = |p: &Path| run(&["check-decision", s(p), "--keyring", s(&ring)]);
    assert_eq!(check(&real).0, Some(0));
    // A re-sealed record whose signature is garbage under the right key id.
    let forged = f.p("forged.json");
    edit_decision(&real, &forged, |d| {
        d.reasons.push("forged".into());
        d.signature.as_mut().unwrap().signature_hex = "00".repeat(64);
    });
    let (code, o, _) = check(&forged);
    assert_eq!(code, Some(2), "{o}");
    assert!(o.contains("does not verify against keyring key"), "{o}");
    // An unsigned record is refused outright.
    let unsigned = f.p("unsigned.json");
    edit_decision(&real, &unsigned, |d| d.signature = None);
    let (code, o, _) = check(&unsigned);
    assert_eq!(code, Some(2), "{o}");
    assert!(o.contains("not signed"), "{o}");
}

// @req(CP-61)
#[test]
fn a_named_layer_cannot_be_dropped_or_replaced() {
    let Some(f) = fixture() else {
        return;
    };
    let team = layer(f.dir.path(), "team.toml", "team", Some(1), &f.team.0);
    let team_copy = layer(f.dir.path(), "org.toml", "team", Some(1), &f.team.0);
    let named = |n: &str, k: &Path| format!("{n}={}", k.display());
    // The org file replaced by a copy of the team layer: the org key named
    // on the command line matches no layer.
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&team_copy),
        "--base-policy",
        s(&team),
        "--layer-key",
        s(&f.team.1),
        "--layer-key-for",
        &named("org", &f.org.1),
    ]);
    assert_eq!(code, Some(2), "{e}");
    assert!(
        e.contains("two base policies are named `team`")
            || e.contains("no base policy is named `org`"),
        "{e}"
    );
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&team),
        "--layer-key",
        s(&f.team.1),
        "--layer-key-for",
        &named("org", &f.org.1),
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("no base policy is named `org`"), "{e}");
    // Two layers with one name are refused even with a single key.
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&team_copy),
        "--base-policy",
        s(&team),
        "--layer-key",
        s(&f.team.1),
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("two base policies are named `team`"), "{e}");
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&team),
        "--layer-key",
        s(&f.team.1),
        "--min-layer-version",
        "org=7",
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("no base policy is named `org`"), "{e}");
}

// @req(CP-61)
#[test]
fn log_revocation_covers_every_signer_and_needs_full_ids() {
    let Some(f) = fixture() else {
        return;
    };
    let log = f.p("audit.jsonl");
    let tid = id(&f.team.1);
    // A shortened id would never match, so it is refused, in the log and
    // in a revocation list.
    let rev = f.p("rev.json");
    std::fs::write(&rev, json!({"revoked_key_ids": [&tid[..8]]}).to_string()).unwrap();
    assert_eq!(
        run(&["audit", "append", s(&log), "--kind", "revocation", s(&rev)]).0,
        Some(2)
    );
    assert!(keys::RevocationList::parse(&format!("{}\n", &tid[..8])).is_err());
    assert!(keys::RevocationList::parse(&format!("{tid}00\n")).is_err());
    assert!(keys::RevocationList::parse(&format!("{tid}\n")).is_ok());
    std::fs::write(
        &rev,
        json!({"revoked_key_ids": [tid.to_uppercase()]}).to_string(),
    )
    .unwrap();
    assert_eq!(
        run(&["audit", "append", s(&log), "--kind", "revocation", s(&rev)]).0,
        Some(0)
    );
    // Approvals and attestations name their signer at the top level.
    for kind in ["approval", "policy"] {
        let rec = f.p("rec.json");
        std::fs::write(
            &rec,
            json!({"key_id": tid, "signature_hex": "00"}).to_string(),
        )
        .unwrap();
        let (code, _, e) = run(&["audit", "append", s(&log), "--kind", kind, s(&rec)]);
        assert_eq!(code, Some(2), "{kind}: {e}");
    }
    // The gate refuses a configured key revoked in the log, even one the
    // decision would not record (mutation check).
    let (code, _, e) = f.gate(&["--layer-key", s(&f.team.1), "--log", s(&log)]);
    assert_eq!(code, Some(2), "{e}");
    assert!(e.contains("was revoked at entry 0"), "{e}");
    // A checkpoint key and a witness revoked in the log are refused.
    let lk = &f.team.0;
    assert!(translog::checkpoint(&log, lk).is_err());
    let cp = translog::checkpoint(&log, &f.org.0).unwrap();
    assert!(translog::cosign(&log, &cp, lk, None).is_err());
}

// @req(CP-61)
#[test]
fn a_checkpoint_is_bound_by_revocations_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let Some((lk, lpub)) = ed25519(dir.path(), "log") else {
        return;
    };
    let Some((wk, wpub)) = ed25519(dir.path(), "w") else {
        return;
    };
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"n":0}"#).unwrap();
    let cp = translog::checkpoint(&log, &lk).unwrap();
    let cs = translog::cosign(&log, &cp, &wk, None).unwrap();
    let keys_ = [wpub.clone()];
    let verify = |c: &translog::Checkpoint, need: usize| {
        translog::verify_with(
            &log,
            &translog::VerifyOptions {
                checkpoint: Some((c, lpub.as_path())),
                witness_keys: &keys_,
                witnesses: need,
            },
        )
        .unwrap()
        .valid
    };
    assert!(verify(&cs, 1));
    // Revoked after the checkpoint: the checkpoint keeps its standing.
    translog::append(
        &log,
        "revocation",
        json!({"revoked_key_ids": [id(&lpub), id(&wpub)]})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert!(
        verify(&cs, 1),
        "revocations after the checkpoint do not reach back"
    );
    // A checkpoint covering the revocation is not vouched for by those keys
    // (signed directly, as `checkpoint` itself now refuses).
    let mut later = cs.clone();
    let entries = translog::read(&log).unwrap();
    later.size = 2;
    later.head = entries[1].hash.clone();
    let at = later.signed_at;
    let msg = format!(
        "codeproof-log-checkpoint/1\nsize:2\nhead:{}\nsigned_at:{at}\n",
        later.head
    );
    let (_, sig) = sign_message_ed25519(msg.as_bytes(), &lk).unwrap();
    later.signature_hex = sig;
    later.witnesses.clear();
    let v = translog::verify(&log, Some((&later, lpub.as_path()))).unwrap();
    assert!(!v.valid, "{v:?}");
    assert!(v.reason.unwrap().contains("revoked"));
    // A witness revoked inside the range does not count, even on a
    // checkpoint by a sound key (its signature is made directly, as
    // `cosign` refuses).
    let Some((l2, l2pub)) = ed25519(dir.path(), "log2") else {
        return;
    };
    let mut fresh = translog::checkpoint(&log, &l2).unwrap();
    let at = jiff::Timestamp::now();
    let wmsg = format!(
        "{}\nsize:{}\nhead:{}\nsigned_at:{at}\n",
        translog::WITNESS_SCHEMA,
        fresh.size,
        fresh.head
    );
    let (wid, wsig) = sign_message_ed25519(wmsg.as_bytes(), &wk).unwrap();
    fresh.witnesses.push(translog::WitnessSignature {
        key_id: wid,
        signed_at: at,
        signature_hex: wsig,
    });
    let v = translog::verify_with(
        &log,
        &translog::VerifyOptions {
            checkpoint: Some((&fresh, l2pub.as_path())),
            witness_keys: &keys_,
            witnesses: 1,
        },
    )
    .unwrap();
    assert!(!v.valid, "a revoked witness: {v:?}");
    let v = translog::verify(&log, Some((&fresh, l2pub.as_path()))).unwrap();
    assert!(v.valid, "the checkpoint itself is sound: {v:?}");
}

// @req(CP-61)
#[test]
fn one_witness_key_in_two_encodings_counts_once() {
    let dir = tempfile::tempdir().unwrap();
    let Some((lk, lpub)) = ed25519(dir.path(), "log") else {
        return;
    };
    let Some((wk, wpub)) = ed25519(dir.path(), "w") else {
        return;
    };
    let crlf = dir.path().join("w-crlf.pub.pem");
    std::fs::write(
        &crlf,
        std::fs::read_to_string(&wpub)
            .unwrap()
            .replace('\n', "\r\n"),
    )
    .unwrap();
    assert_eq!(id(&wpub), id(&crlf), "one key has one id (CP-70)");
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"n":0}"#).unwrap();
    let cp = translog::checkpoint(&log, &lk).unwrap();
    let mut cs = translog::cosign(&log, &cp, &wk, None).unwrap();
    let mut dup = cs.witnesses[0].clone();
    dup.key_id = id(&crlf);
    cs.witnesses.push(dup);
    let both = [wpub.clone(), crlf.clone()];
    let v = translog::verify_with(
        &log,
        &translog::VerifyOptions {
            checkpoint: Some((&cs, lpub.as_path())),
            witness_keys: &both,
            witnesses: 2,
        },
    )
    .unwrap();
    assert!(!v.valid, "{v:?}");
    // The log key in another encoding is not a witness either.
    let lcrlf = dir.path().join("l-crlf.pub.pem");
    std::fs::write(
        &lcrlf,
        std::fs::read_to_string(&lpub)
            .unwrap()
            .replace('\n', "\r\n"),
    )
    .unwrap();
    let only_log = [lcrlf];
    let v = translog::verify_with(
        &log,
        &translog::VerifyOptions {
            checkpoint: Some((&cs, lpub.as_path())),
            witness_keys: &only_log,
            witnesses: 1,
        },
    )
    .unwrap();
    assert!(!v.valid);
}

// @req(CP-61)
#[test]
fn verify_log_applies_keyring_roles_and_refuses_a_missing_log() {
    let dir = tempfile::tempdir().unwrap();
    let Some((lk, lpub)) = ed25519(dir.path(), "log") else {
        return;
    };
    let Some((wk, wpub)) = ed25519(dir.path(), "w") else {
        return;
    };
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"n":0}"#).unwrap();
    let cp = translog::cosign(&log, &translog::checkpoint(&log, &lk).unwrap(), &wk, None).unwrap();
    let cpf = dir.path().join("cp.json");
    std::fs::write(&cpf, serde_json::to_string(&cp).unwrap()).unwrap();
    let ring = dir.path().join("ring.toml");
    let verify = |ringtext: &str| {
        std::fs::write(&ring, ringtext).unwrap();
        run(&[
            "audit",
            "verify-log",
            s(&log),
            "--checkpoint",
            s(&cpf),
            "--key",
            s(&lpub),
            "--witness-key",
            s(&wpub),
            "--witnesses",
            "1",
            "--keyring",
            s(&ring),
        ])
    };
    let good = "[[key]]\npublic_key = \"log.pub.pem\"\nroles = [\"log\"]\n[[key]]\npublic_key = \"w.pub.pem\"\nroles = [\"witness\"]\n";
    assert_eq!(verify(good).0, Some(0));
    let (code, o, _) = verify(
        "[[key]]\npublic_key = \"log.pub.pem\"\nroles = [\"decision\"]\n[[key]]\npublic_key = \"w.pub.pem\"\nroles = [\"witness\"]\n",
    );
    assert_eq!(code, Some(1), "{o}");
    let (code, o, _) = verify(
        "[[key]]\npublic_key = \"log.pub.pem\"\nroles = [\"log\"]\n[[key]]\npublic_key = \"w.pub.pem\"\nroles = [\"evidence\"]\n",
    );
    assert_eq!(code, Some(1), "a witness key without the witness role: {o}");
    // A log that does not exist is not "VALID: 0 entries".
    let (code, _, e) = run(&["audit", "verify-log", s(&dir.path().join("nope.jsonl"))]);
    assert_eq!(code, Some(2), "{e}");
}

// @req(CP-61)
#[test]
fn the_gate_log_anchor_and_its_serial_floors_resist_tampering() {
    let Some(f) = fixture() else {
        return;
    };
    let log = f.p("audit.jsonl");
    let v2 = layer(f.dir.path(), "org2.toml", "org", Some(2), &f.org.0);
    let gate_key = s(&f.gate_key.0);
    let base = [
        "--base-policy",
        s(&v2),
        "--layer-key",
        s(&f.org.1),
        "--log",
        s(&log),
    ];
    let (code, _, e) = f.gate(
        &[
            &base[..],
            &["--sign-key", gate_key, "--decision-out", s(&f.p("d.json"))],
        ]
        .concat(),
    );
    assert_eq!(code, Some(0), "{e}");
    // An unsigned record claiming a huge serial does not raise the floor
    // for a gate that signs its decisions.
    let poison = f.p("poison.json");
    edit_decision(&f.p("d.json"), &poison, |d| {
        d.policy.layers[0].serial = Some(u64::MAX);
        d.signature = None;
    });
    let (code, _, e) = run(&["audit", "append", s(&log), "--kind", "decision", s(&poison)]);
    assert_eq!(code, Some(0), "{e}");
    let (code, _, e) = f.gate(&[&base[..], &["--sign-key", gate_key]].concat());
    assert_eq!(code, Some(0), "the poisoned floor is ignored: {e}");
    // A floor follows the layer key: the signed v2 decision sets it.
    let v1 = layer(f.dir.path(), "org1.toml", "org", Some(1), &f.org.0);
    let (code, _, e) = f.gate(&[
        "--base-policy",
        s(&v1),
        "--layer-key",
        s(&f.org.1),
        "--log",
        s(&log),
        "--sign-key",
        gate_key,
    ]);
    assert_eq!(code, Some(2));
    assert!(e.contains("older than 2"), "{e}");
    // With a checkpoint, a truncated log is not accepted as the anchor.
    let cpf = f.p("cp.json");
    let (code, _, e) = run(&[
        "audit",
        "checkpoint",
        s(&log),
        "--sign-key",
        s(&f.team.0),
        "-o",
        s(&cpf),
    ]);
    assert_eq!(code, Some(0), "{e}");
    let anchored = ["--log-checkpoint", s(&cpf), "--log-key", s(&f.team.1)];
    assert_eq!(
        f.gate(&[&base[..], &anchored[..], &["--sign-key", gate_key]].concat())
            .0,
        Some(0)
    );
    let first = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_string();
    std::fs::write(&log, format!("{first}\n")).unwrap();
    let (code, _, e) = f.gate(&[&base[..], &anchored[..]].concat());
    assert_eq!(code, Some(2));
    assert!(e.contains("does not hold checkpoint"), "{e}");
    // check-decision --log wants an intact decision in the log, not a stub.
    let stub_log = f.p("stub.jsonl");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(f.p("d.json")).unwrap()).unwrap();
    translog::append(
        &stub_log,
        "decision",
        json!({"decision_digest": d["decision_digest"]})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let (code, o, _) = run(&["check-decision", s(&f.p("d.json")), "--log", s(&stub_log)]);
    assert_eq!(code, Some(2), "{o}");
}

// Unix only: the hanging signer is a `#!/bin/sh` script run as an executable.
// @req(CP-61)
#[cfg(unix)]
#[test]
fn a_command_signer_is_bounded_and_named_by_absolute_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let Some((key, _)) = ed25519(dir.path(), "k") else {
        return;
    };
    // Prints its key, then leaves a child holding stdout open.
    let hang = dir.path().join("hang.sh");
    std::fs::write(
        &hang,
        format!(
            "#!/bin/sh\nopenssl pkey -in '{}' -pubout\n( sleep 300 ) &\nexit 0\n",
            key.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    let log = dir.path().join("log.jsonl");
    translog::append(&log, "policy", br#"{"n":0}"#).unwrap();
    // Bounded here too, so a regression fails instead of hanging the suite.
    let start = std::time::Instant::now();
    let mut child = Command::new(bin())
        .args(["audit", "checkpoint", s(&log), "--sign-key"])
        .arg(format!("command:{}", hang.display()))
        .env("CODEPROOF_SIGNER_TIMEOUT_SECS", "2")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let code = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st.code();
        }
        if start.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("a signer that leaves its output open stalled the CLI");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let mut e = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut e).unwrap();
    assert_eq!(code, Some(2), "{e}");
    assert!(e.contains("past 2 s") || e.contains("within 2 s"), "{e}");
    let err = format!(
        "{:#}",
        sign_message_ed25519(b"x", Path::new("command:sh")).unwrap_err()
    );
    assert!(err.contains("absolute path"), "{err}");
}

/// A signer script that is briefly "text file busy" (another thread's fork
/// still holds a descriptor open for writing, `ETXTBSY` on Linux) is run
/// once it is free, not refused: CI hit this race with parallel tests.
// @req(CP-61)
#[cfg(unix)]
#[test]
fn a_signer_script_that_is_briefly_busy_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "k") else {
        return;
    };
    let script = command_signer(dir.path(), "busy.sh", &key, None);
    // Hold the script open for writing, as a forked child would, and let
    // it go shortly after the signer is first started.
    let writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&script)
        .unwrap();
    // Linux refuses to run a file open for writing; other systems run it.
    let busy = std::process::Command::new(&script)
        .arg("public-key")
        .output();
    if cfg!(target_os = "linux") {
        assert_eq!(
            busy.unwrap_err().kind(),
            std::io::ErrorKind::ExecutableFileBusy,
            "positive control: the script is busy while open for writing"
        );
    } else {
        assert!(busy.unwrap().status.success());
    }
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        drop(writer);
    });
    let r = PathBuf::from(format!("command:{}", script.display()));
    let (kid, sig) = sign_message_ed25519(b"busy", &r).unwrap();
    release.join().unwrap();
    assert!(verify_message_ed25519(b"busy", &kid, &sig, &pubkey).unwrap());
}
