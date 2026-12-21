//! v0.39 security readiness: every threat-model claim cites tests that exist,
//! the release workflow signs, attests and checks reproducibility, and the
//! re-audited secure defaults hold (owner-only keys, uniform path refusals,
//! `--allow-exec` behind a token).

use codeproof::api::ApiConfig;
use codeproof::api_http::{self, HttpConfig};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;

/// A cited test: `path/to/file.rs::name`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Citation {
    file: String,
    name: String,
}

/// What is wrong with a threat model: a claim that cites no test (and gives
/// no `Untested:` reason), or a cited test that does not exist.
fn check_threat_model(doc: &str, root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for (line_no, block) in claim_blocks(doc) {
        let cites = citations(&block);
        if cites.is_empty() && !block.contains("Untested:") {
            let head: String = block
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(70)
                .collect();
            problems.push(format!("line {line_no}: claim cites no test: {head}"));
        }
        if block.contains("Tests:") && cites.is_empty() {
            problems.push(format!("line {line_no}: `Tests:` names no test"));
        }
    }
    for c in citations(doc) {
        if !test_exists(root, &c) {
            problems.push(format!(
                "cited test {}::{} does not exist (removed or renamed?)",
                c.file, c.name
            ));
        }
    }
    problems
}

/// Top-level bullets (a `- ` at column 0 and the indented lines under it),
/// each with the line it starts on.
fn claim_blocks(doc: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut in_fence = false;
    let mut open = false;
    for (i, line) in doc.lines().enumerate() {
        if line.starts_with("```") {
            in_fence = !in_fence;
            open = false;
            continue;
        }
        if in_fence {
            continue;
        }
        if line.starts_with("- ") {
            out.push((i + 1, line.to_string()));
            open = true;
        } else if open && line.starts_with("  ") && !line.trim().is_empty() {
            if let Some((_, b)) = out.last_mut() {
                b.push('\n');
                b.push_str(line);
            }
        } else if !line.trim().is_empty() {
            // A heading, table or paragraph ends the block.
            open = false;
        }
    }
    out
}

/// Every `` `path.rs::name` `` in `text`.
fn citations(text: &str) -> Vec<Citation> {
    let mut out = Vec::new();
    for part in text.split('`').skip(1).step_by(2) {
        let Some((file, name)) = part.split_once("::") else {
            continue;
        };
        if (file.starts_with("tests/") || file.starts_with("src/"))
            && file.ends_with(".rs")
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            out.push(Citation {
                file: file.to_string(),
                name: name.to_string(),
            });
        }
    }
    out
}

/// Whether `file` defines `fn name` as a test (a `#[test]` attribute shortly
/// above it). A test that is `#[ignore]`d does not count: it never runs.
fn test_exists(root: &Path, c: &Citation) -> bool {
    let Ok(src) = std::fs::read_to_string(root.join(&c.file)) else {
        return false;
    };
    let lines: Vec<&str> = src.lines().collect();
    lines.iter().enumerate().any(|(i, l)| {
        let t = l.trim_start();
        let defines = ["fn ", "pub fn ", "async fn "].iter().any(|p| {
            t.strip_prefix(p)
                .and_then(|rest| rest.strip_prefix(c.name.as_str()))
                .is_some_and(|rest| rest.starts_with('('))
        });
        if !defines {
            return false;
        }
        // Only the attributes and comments directly above this function.
        let attrs: Vec<&str> = lines[..i]
            .iter()
            .rev()
            .map(|a| a.trim())
            .take_while(|a| a.starts_with("#[") || a.starts_with("//"))
            .collect();
        attrs.contains(&"#[test]") && !attrs.iter().any(|a| a.starts_with("#[ignore"))
    })
}

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

// @req(CP-67)
#[test]
fn every_threat_model_claim_cites_tests_that_exist() {
    let doc = std::fs::read_to_string(repo().join("docs/THREAT_MODEL.md")).unwrap();
    let problems = check_threat_model(&doc, repo());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // The model is not trivially satisfied: it cites dozens of tests.
    let distinct: std::collections::BTreeSet<_> = citations(&doc)
        .into_iter()
        .map(|c| format!("{}::{}", c.file, c.name))
        .collect();
    assert!(distinct.len() >= 60, "{}", distinct.len());
}

// @req(CP-67)
#[test]
fn the_threat_model_check_catches_a_removed_test_and_an_uncited_claim() {
    let doc = std::fs::read_to_string(repo().join("docs/THREAT_MODEL.md")).unwrap();
    // A cited test that was renamed.
    let renamed = doc.replace(
        "a_background_child_cannot_outlive_or_hang_the_run`",
        "a_background_child_cannot_outlive_the_run`",
    );
    assert_ne!(renamed, doc);
    let p = check_threat_model(&renamed, repo());
    assert!(
        p.iter()
            .any(|m| m.contains("a_background_child_cannot_outlive_the_run")),
        "{p:?}"
    );
    // A claim without citations.
    let uncited = format!("{doc}\n- **New claim.** CodeProof never does X.\n");
    let p = check_threat_model(&uncited, repo());
    assert!(p.iter().any(|m| m.contains("New claim")), "{p:?}");
    // A function that exists but is not a test, and an ignored test.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("tests")).unwrap();
    std::fs::write(
        dir.path().join("tests/x.rs"),
        "fn helper() {}\n#[test]\n#[ignore]\nfn skipped() {}\n#[test]\nfn real() {}\n",
    )
    .unwrap();
    let probe =
        "- **C.** Tests: `tests/x.rs::helper`, `tests/x.rs::skipped`, `tests/x.rs::real`.\n";
    let p = check_threat_model(probe, dir.path());
    assert_eq!(p.len(), 2, "{p:?}");
    assert!(p[0].contains("helper") && p[1].contains("skipped"), "{p:?}");
}

/// The release workflow publishes what docs/RELEASE_VERIFICATION.md tells
/// users to check.
// @req(CP-67)
#[test]
fn the_release_workflow_signs_attests_and_checks_reproducibility() {
    let wf = std::fs::read_to_string(repo().join(".github/workflows/release.yml")).unwrap();
    let lower = wf.to_lowercase();
    for needle in [
        "cosign sign-blob",
        "attest-build-provenance",
        "cyclonedx",
        "sha256sums.txt",
    ] {
        assert!(lower.contains(needle), "release.yml lacks `{needle}`");
    }
    assert!(
        lower.contains("reproduc"),
        "release.yml has no reproducible-build check"
    );
    let guide = std::fs::read_to_string(repo().join("docs/RELEASE_VERIFICATION.md")).unwrap();
    for needle in ["cosign verify-blob", "gh attestation verify", "sha256sum"] {
        assert!(
            guide.contains(needle),
            "RELEASE_VERIFICATION.md lacks `{needle}`"
        );
    }
}

#[cfg(unix)]
fn openssl_available() -> bool {
    std::process::Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success())
}

// @req(CP-67)
#[cfg(unix)]
#[test]
fn keygen_creates_the_private_key_owner_only_and_never_overwrites() {
    use std::os::unix::fs::PermissionsExt;
    if !openssl_available() {
        eprintln!("openssl not available; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (priv_path, pub_path) = codeproof::artifact::generate_ed25519_keypair(dir.path()).unwrap();
    let mode = std::fs::metadata(&priv_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
    assert!(
        std::fs::read_to_string(&priv_path)
            .unwrap()
            .contains("PRIVATE KEY")
    );
    assert!(
        std::fs::read_to_string(&pub_path)
            .unwrap()
            .contains("PUBLIC KEY")
    );

    // A second keygen refuses rather than replacing the key.
    let before = std::fs::read(&priv_path).unwrap();
    let err = codeproof::artifact::generate_ed25519_keypair(dir.path()).unwrap_err();
    assert!(format!("{err:#}").contains("already exists"), "{err:#}");
    assert_eq!(std::fs::read(&priv_path).unwrap(), before);

    // A link planted where the key goes is not written through.
    let other = tempfile::tempdir().unwrap();
    let target = other.path().join("elsewhere.pem");
    std::os::unix::fs::symlink(&target, other.path().join("codeproof-ed25519.pem")).unwrap();
    assert!(codeproof::artifact::generate_ed25519_keypair(other.path()).is_err());
    assert!(!target.exists());
}

// @req(CP-67)
#[cfg(unix)]
#[test]
fn a_signing_key_other_users_can_write_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    if !openssl_available() {
        eprintln!("openssl not available; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (priv_path, _) = codeproof::artifact::generate_ed25519_keypair(dir.path()).unwrap();
    assert!(codeproof::artifact::sign_message_ed25519(b"m", &priv_path).is_ok());
    for mode in [0o620, 0o602, 0o666] {
        std::fs::set_permissions(&priv_path, std::fs::Permissions::from_mode(mode)).unwrap();
        let err = codeproof::artifact::sign_message_ed25519(b"m", &priv_path).unwrap_err();
        assert!(
            format!("{err:#}").contains("writable by other users"),
            "{err:#}"
        );
    }
    // Readable by others is the operator's choice; only writability is refused.
    std::fs::set_permissions(&priv_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(codeproof::artifact::sign_message_ed25519(b"m", &priv_path).is_ok());
}

fn start(cfg: HttpConfig, n: usize) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let h = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(n)).unwrap());
    (addr, h)
}

fn post(addr: &str, token: &str, body: &str) -> (u16, Value) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(
        format!(
            "POST /v1 HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    let status: u16 = resp.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = resp.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

// @req(CP-67)
#[test]
fn a_refused_path_gets_one_answer_that_names_no_root() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("app.py"), "def f():\n    return 1\n").unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("exists.py"), "x = 1\n").unwrap();
    let token = "t0ken-0123456789abcdef";
    let cfg = HttpConfig {
        token: Some(token.into()),
        root: Some(root.path().to_path_buf()),
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 3);
    let scan = |p: &Path| json!({"id": 1, "method": "scan", "params": {"path": p}}).to_string();
    let (st_exists, exists) = post(&addr, token, &scan(&outside.path().join("exists.py")));
    let (st_missing, missing) = post(&addr, token, &scan(&outside.path().join("missing.py")));
    let (st_inside_missing, inside_missing) =
        post(&addr, token, &scan(&root.path().join("missing.py")));
    h.join().unwrap();
    for (st, v) in [
        (st_exists, &exists),
        (st_missing, &missing),
        (st_inside_missing, &inside_missing),
    ] {
        assert_eq!(st, 403, "{v}");
        assert_eq!(v["error"]["code"], "forbidden", "{v}");
    }
    // The same words whether the path exists, is missing, or is inside the
    // root but missing; and the root is never named.
    let msg = |v: &Value| v["error"]["message"].as_str().unwrap().to_string();
    assert_eq!(msg(&exists), msg(&missing));
    assert_eq!(msg(&exists), msg(&inside_missing));
    let root_text = root
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(!msg(&exists).contains(&root_text), "{}", msg(&exists));
    assert!(!msg(&exists).contains("exists.py"), "{}", msg(&exists));
}

// @req(CP-67)
#[test]
fn allow_exec_needs_a_token_on_every_listener() {
    let local: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let exec = HttpConfig {
        api: ApiConfig { allow_exec: true },
        ..HttpConfig::default()
    };
    let err = api_http::check_bind(&local, &exec).unwrap_err();
    assert!(format!("{err:#}").contains("--allow-exec"), "{err:#}");
    // With a token it is allowed on loopback; without --allow-exec no token
    // is needed there.
    let with_token = HttpConfig {
        token: Some("t".repeat(20)),
        ..exec.clone()
    };
    assert!(api_http::check_bind(&local, &with_token).is_ok());
    assert!(api_http::check_bind(&local, &HttpConfig::default()).is_ok());
    // And `serve` applies the same check before answering anything.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(api_http::serve(listener, &exec, Some(1)).is_err());
}
