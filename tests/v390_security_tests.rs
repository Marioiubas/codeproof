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
        if cites.is_empty() && !gives_untested_reason(&block) {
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

/// Whether a claim says it is untested and why: `Untested:` opening a
/// sentence (the claim's first words, or after a `.`, `!` or `?`), followed
/// by a reason of a few words. A passing mention such as "see Untested:" or
/// a bare `Untested:` does not count.
fn gives_untested_reason(block: &str) -> bool {
    let body = list_marker(block).map_or(block, |n| &block[n..]);
    body.match_indices("Untested:").any(|(i, m)| {
        let before = body[..i].trim_end();
        let opens = before.is_empty() || before.ends_with(['.', '!', '?']);
        let reason = body[i + m.len()..]
            .split(['.', '\n'])
            .next()
            .unwrap_or("")
            .split_whitespace()
            .count();
        opens && reason >= 3
    })
}

/// The length of a list marker opening `line` at column 0 (`- `, `* `,
/// `+ ` or `1. `), if there is one.
fn list_marker(line: &str) -> Option<usize> {
    for m in ["- ", "* ", "+ "] {
        if line.starts_with(m) {
            return Some(m.len());
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    (digits > 0 && line[digits..].starts_with(". ")
        || digits > 0 && line[digits..].starts_with(") "))
    .then_some(digits + 2)
}

/// Top-level list items (any list style at column 0, and the indented lines
/// under each), each with the line it starts on. Every list item of the
/// threat model is a claim.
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
        if list_marker(line).is_some() {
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

/// `src` with every `/* ... */` block comment blanked (line breaks kept).
/// String and character literals and `//` comments are skipped over, so a
/// `/*` inside them (a glob such as `"src/**"`) opens nothing.
fn strip_block_comments(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if depth > 0 {
            match (c, next) {
                ('/', Some('*')) => {
                    depth += 1;
                    i += 2;
                }
                ('*', Some('/')) => {
                    depth -= 1;
                    i += 2;
                }
                _ => {
                    if c == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // A raw string, `r"..."` or `r#"..."#`: copied through its closing
        // quote and hashes, with nothing inside it read as code.
        let ident_before = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if c == 'r' && !ident_before && matches!(next, Some('"') | Some('#')) {
            let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
            if chars.get(i + 1 + hashes) == Some(&'"') {
                let close: String = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let start = i;
                i += 2 + hashes;
                let rest: String = chars[i..].iter().collect();
                let end = rest.find(&close).map_or(chars.len(), |at| {
                    i + rest[..at].chars().count() + close.chars().count()
                });
                out.extend(&chars[start..end]);
                i = end;
                continue;
            }
        }
        match (c, next) {
            ('/', Some('*')) => {
                depth = 1;
                i += 2;
            }
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            ('"', _) => {
                out.push(c);
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        out.push(chars[i]);
                        i += 1;
                    }
                    if i < chars.len() {
                        out.push(chars[i]);
                        i += 1;
                    }
                }
                if i < chars.len() {
                    out.push('"');
                    i += 1;
                }
            }
            ('\'', Some(n)) if n == '\\' || chars.get(i + 2) == Some(&'\'') => {
                // A character literal: copy through its closing quote.
                out.push(c);
                i += 1;
                if chars.get(i) == Some(&'\\') {
                    out.push('\\');
                    i += 1;
                }
                while i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                    if chars[i - 1] == '\'' {
                        break;
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Whether an attribute keeps the test from running: `#[ignore]`, a
/// `cfg_attr` that adds `ignore`, or a `cfg` that is never true.
fn disables_test(attr: &str) -> bool {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    compact.starts_with("#[ignore")
        || (compact.starts_with("#[cfg_attr(") && compact.contains("ignore"))
        || compact.starts_with("#[cfg(any())]")
        || compact.starts_with("#[cfg(all(any()")
        || compact.starts_with("#[cfg(FALSE)]")
        || compact.starts_with("#[cfg(not(all()))]")
}

/// Whether `file` defines `fn name` as a test (a `#[test]` attribute shortly
/// above it). A test that is `#[ignore]`d, compiled out or inside a block
/// comment does not count: it never runs. This reads the source; CI also
/// checks every citation against the list of tests cargo would actually run
/// (`examples/threat_model_cites.rs` in the suite-growth job), which a test
/// inside a string literal or a module that is compiled out cannot pass.
fn test_exists(root: &Path, c: &Citation) -> bool {
    let Ok(src) = std::fs::read_to_string(root.join(&c.file)) else {
        return false;
    };
    let src = strip_block_comments(&src);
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
        attrs.contains(&"#[test]") && !attrs.iter().any(|a| disables_test(a))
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

    // Tests that never run: compiled out, ignored through cfg_attr, or
    // inside a block comment.
    std::fs::write(
        dir.path().join("tests/y.rs"),
        "#[cfg(any())]\n#[test]\nfn gone() {}\n\
         #[cfg_attr(unix, ignore)]\n#[test]\nfn sometimes() {}\n\
         const GLOB: &str = \"src/**\";\nconst RAW: &str = r#\"a = [\"b/**\"]\"#;\n/*\n#[test]\nfn commented() {}\n*/\n#[test]\nfn runs() {}\n",
    )
    .unwrap();
    let probe = "- **C.** Tests: `tests/y.rs::gone`, `tests/y.rs::sometimes`, \
                 `tests/y.rs::commented`, `tests/y.rs::runs`.\n";
    let p = check_threat_model(probe, dir.path());
    assert_eq!(p.len(), 3, "{p:?}");
    for name in ["gone", "sometimes", "commented"] {
        assert!(p.iter().any(|m| m.contains(name)), "{name}: {p:?}");
    }

    // Every list style is a claim, and `Untested:` must open a sentence with
    // a reason.
    for claim in [
        "* **Star.** CodeProof never does X.\n",
        "+ **Plus.** CodeProof never does X.\n",
        "1. **Numbered.** CodeProof never does X.\n",
        "- **Buried.** CodeProof never does X (see Untested: elsewhere).\n",
        "- **Bare.** CodeProof never does X. Untested:\n",
    ] {
        let p = check_threat_model(claim, dir.path());
        assert_eq!(p.len(), 1, "{claim}: {p:?}");
    }
    let scoped =
        "- **Scope.** CodeProof never does X. Untested: a statement of scope, not a mechanism.\n";
    assert!(check_threat_model(scoped, dir.path()).is_empty());
}

/// The release workflow publishes what docs/RELEASE_VERIFICATION.md tells
/// users to check.
// @req(CP-67)
#[test]
fn the_release_workflow_signs_attests_and_checks_reproducibility() {
    let wf = std::fs::read_to_string(repo().join(".github/workflows/release.yml")).unwrap();
    // Only what runs counts: a step mentioned in a comment does nothing.
    let lower: String = wf
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| l.split(" # ").next().unwrap_or(l).to_lowercase() + "\n")
        .collect();
    for needle in [
        "cosign sign-blob",
        "attest-build-provenance",
        "cyclonedx",
        "sha256sums.txt",
    ] {
        assert!(lower.contains(needle), "release.yml lacks `{needle}`");
    }
    assert!(
        lower.contains("reproduc") && lower.contains("cmp "),
        "release.yml has no reproducible-build check that compares the binaries"
    );
    // The installer users pipe to a shell is covered by the signed checksums.
    assert!(
        lower.contains("cp scripts/install.sh dist/"),
        "release.yml does not ship install.sh among the checksummed files"
    );
    assert!(
        lower.contains("cosign verify-blob"),
        "release.yml does not check its own signature"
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
    assert!(
        openssl_available(),
        "openssl is needed to test keygen and signing; install it"
    );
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

    // Nor is one planted where the public key goes, and no private key is
    // left behind by the refusal.
    let third = tempfile::tempdir().unwrap();
    let pub_target = third.path().join("elsewhere.pub.pem");
    std::os::unix::fs::symlink(&pub_target, third.path().join("codeproof-ed25519.pub.pem"))
        .unwrap();
    let err = codeproof::artifact::generate_ed25519_keypair(third.path()).unwrap_err();
    assert!(format!("{err:#}").contains("already exists"), "{err:#}");
    assert!(!pub_target.exists());
    assert!(!third.path().join("codeproof-ed25519.pem").exists());

    // The public key is readable by others, as a public key may be.
    let pmode = std::fs::metadata(&pub_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(pmode, 0o644, "{pmode:o}");
}

// @req(CP-67)
#[cfg(unix)]
#[test]
fn a_signing_key_other_users_can_write_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    assert!(
        openssl_available(),
        "openssl is needed to test keygen and signing; install it"
    );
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
    std::fs::set_permissions(&priv_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    // A key in a directory others can write could be replaced: refused,
    // unless the directory is sticky (like /tmp), where only its owner may
    // replace it.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let err = codeproof::artifact::sign_message_ed25519(b"m", &priv_path).unwrap_err();
    assert!(
        format!("{err:#}").contains("which other users can write"),
        "{err:#}"
    );
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(codeproof::artifact::sign_message_ed25519(b"m", &priv_path).is_ok());
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();

    // A key owned by another user is refused. Only root can make one, so
    // this part runs where the tests run as root (as in CI's containers).
    let euid = std::process::Command::new("id").arg("-u").output().unwrap();
    if String::from_utf8_lossy(&euid.stdout).trim() == "0" {
        std::os::unix::fs::chown(&priv_path, Some(12345), None).unwrap();
        let err = codeproof::artifact::sign_message_ed25519(b"m", &priv_path).unwrap_err();
        assert!(
            format!("{err:#}").contains("owned by another user"),
            "{err:#}"
        );
    }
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

/// Review finding (0.39): a failing request inside the root (a report that
/// is not JSON) answered with the root's absolute path in the message.
// @req(CP-67)
#[test]
fn an_api_error_inside_the_root_names_no_root() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("bad.json"), "{ not json").unwrap();
    let token = "t0ken-0123456789abcdef";
    let cfg = HttpConfig {
        token: Some(token.into()),
        root: Some(root.path().to_path_buf()),
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 2);
    let body = |method: &str, params: Value| {
        json!({"id": 1, "method": method, "params": params}).to_string()
    };
    let (st_ev, ev) = post(
        &addr,
        token,
        &body("evidence", json!({"report": root.path().join("bad.json")})),
    );
    let (st_gate, gate) = post(
        &addr,
        token,
        &body(
            "gate",
            json!({"policy": root.path().join("bad.json"), "reports": [root.path().join("bad.json")]}),
        ),
    );
    h.join().unwrap();
    let real = root.path().canonicalize().unwrap();
    for (st, v) in [(st_ev, &ev), (st_gate, &gate)] {
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["ok"], json!(false), "{v}");
        let m = v["error"]["message"].as_str().unwrap();
        assert!(!m.contains(&*real.to_string_lossy()), "{m}");
        assert!(!m.contains(&*root.path().to_string_lossy()), "{m}");
        assert!(
            m.contains("<root>"),
            "the message still says which file: {m}"
        );
    }
}

#[test]
fn hiding_the_root_keeps_siblings_and_relative_parts() {
    let root = Path::new("/srv/repo");
    assert_eq!(
        api_http::hide_root("/srv/repo/a.json: bad; /srv/repo2/b and /srv/repo", root),
        "<root>/a.json: bad; /srv/repo2/b and <root>"
    );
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

/// rc.1 audit: a successful reply named the root too (`report.root_path`).
// @req(CP-69)
#[test]
fn a_successful_api_reply_names_no_root() {
    let root = tempfile::tempdir().unwrap();
    let proj = root.path().join("proj");
    std::fs::create_dir_all(proj.join("src")).unwrap();
    std::fs::write(proj.join("src/a.py"), "def f():\n    return 1\n").unwrap();
    std::fs::write(
        proj.join("codeproof.toml"),
        "[project]\nname = \"p\"\ntest_command = \"true\"\n",
    )
    .unwrap();
    let token = "t0ken-0123456789abcdef";
    let cfg = HttpConfig {
        token: Some(token.into()),
        root: Some(root.path().to_path_buf()),
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 1);
    let body = json!({"id": 1, "method": "verify", "params": {"path": proj, "skip_tests": true}})
        .to_string();
    let (st, v) = post(&addr, token, &body);
    h.join().unwrap();
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["ok"], json!(true), "{v}");
    let text = v.to_string();
    let real = root.path().canonicalize().unwrap();
    for form in [real.to_string_lossy(), root.path().to_string_lossy()] {
        assert!(!text.contains(&*form), "{form} in {text}");
    }
    let rp = v["result"]["report"]["root_path"].as_str().unwrap();
    assert!(rp.starts_with("<root>"), "{rp}");
}
