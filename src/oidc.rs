//! OIDC bearer validation for the shared server (v0.34).
//!
//! `codeproof api --listen … --oidc-issuer URL --oidc-audience AUD
//! --oidc-jwks jwks.json` accepts a JWT as the bearer token. The token is
//! accepted only when:
//!
//! - its header names `RS256`, `ES256` or `EdDSA` (never `none`, never an
//!   HMAC algorithm a public key could be misused for) and a key in the
//!   pinned JWKS file (by `kid`, or the only key when there is one), whose
//!   type matches the algorithm;
//! - its signature verifies against that key;
//! - `iss` equals the configured issuer, `aud` is (or contains) the
//!   configured audience, `exp` is present and in the future, and `nbf` and
//!   `iat`, when present, are not in the future (60 s leeway for clock
//!   skew);
//! - the tenant claim (default `codeproof_tenant`) names a tenant of the
//!   tenants file, which then supplies the rate, in-flight cap and weight.
//!
//! The JWKS is read from a file the operator pins (fetching it is left to
//! the operator, who decides which keys to trust); it is re-read when the
//! file changes, so keys can be rotated without a restart. Signatures are
//! checked with the `openssl` command, like every other signature in
//! CodeProof, so no cryptography is linked; a verified token is cached
//! (by its SHA-256) until it expires, so a client reusing a token pays for
//! the check once.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;

/// Clock skew tolerated on `exp`, `nbf` and `iat`.
pub const LEEWAY_SECS: i64 = 60;
const MAX_TOKEN: usize = 16 << 10;
const MAX_CACHE: usize = 10_000;

/// What a valid token must say.
#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub audience: String,
    pub jwks: PathBuf,
    /// Claim that names the tenant.
    pub tenant_claim: String,
}

/// A key from the JWKS, as a PEM file `openssl` can read.
struct Key {
    kid: Option<String>,
    kty: String,
    crv: Option<String>,
    pem: tempfile::NamedTempFile,
}

struct Keys {
    modified: Option<SystemTime>,
    keys: Vec<std::sync::Arc<Key>>,
}

/// Validates bearer JWTs against a pinned JWKS.
pub struct Validator {
    cfg: OidcConfig,
    keys: Mutex<Keys>,
    /// SHA-256 of a verified token → (tenant, expiry).
    cache: Mutex<HashMap<[u8; 32], (String, i64)>>,
}

impl std::fmt::Debug for Validator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Validator").field("cfg", &self.cfg).finish()
    }
}

fn b64url(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || s.contains('=') {
        return None;
    }
    let mut t: String = s
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            '+' | '/' => '!',
            c => c,
        })
        .collect();
    while !t.len().is_multiple_of(4) {
        t.push('=');
    }
    crate::accept::attest::base64_decode(&t)
}

fn der_len(n: usize) -> Vec<u8> {
    if n < 0x80 {
        return vec![n as u8];
    }
    let bytes: Vec<u8> = n
        .to_be_bytes()
        .into_iter()
        .skip_while(|&b| b == 0)
        .collect();
    let mut out = vec![0x80 | bytes.len() as u8];
    out.extend(bytes);
    out
}

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_len(content.len()));
    out.extend_from_slice(content);
    out
}

/// A DER INTEGER holding the unsigned big-endian `bytes`.
fn der_uint(bytes: &[u8]) -> Vec<u8> {
    let mut b: Vec<u8> = bytes.iter().copied().skip_while(|&x| x == 0).collect();
    if b.is_empty() {
        b.push(0);
    }
    if b[0] & 0x80 != 0 {
        b.insert(0, 0);
    }
    der(0x02, &b)
}

fn spki(algorithm: &[u8], key: &[u8]) -> Vec<u8> {
    let mut bits = vec![0u8];
    bits.extend_from_slice(key);
    let mut body = der(0x30, algorithm);
    body.extend(der(0x03, &bits));
    der(0x30, &body)
}

fn pem(der_bytes: &[u8]) -> String {
    let b64 = crate::accept::attest::base64_encode(der_bytes);
    let mut s = String::from("-----BEGIN PUBLIC KEY-----\n");
    for line in b64.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(line).unwrap_or_default());
        s.push('\n');
    }
    s.push_str("-----END PUBLIC KEY-----\n");
    s
}

/// The DER SubjectPublicKeyInfo of one JWK.
pub fn jwk_to_spki(jwk: &Value) -> Result<Vec<u8>> {
    let field = |k: &str| -> Result<Vec<u8>> {
        let v = jwk
            .get(k)
            .and_then(Value::as_str)
            .with_context(|| format!("the key has no `{k}`"))?;
        b64url(v).with_context(|| format!("the key's `{k}` is not base64url"))
    };
    match jwk.get("kty").and_then(Value::as_str) {
        Some("RSA") => {
            let n = field("n")?;
            let e = field("e")?;
            if n.len() < 256 {
                bail!("RSA keys shorter than 2048 bits are refused");
            }
            let mut alg = der(
                0x06,
                &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
            );
            alg.extend([0x05, 0x00]);
            let mut ints = der_uint(&n);
            ints.extend(der_uint(&e));
            Ok(spki(&alg, &der(0x30, &ints)))
        }
        Some("EC") => {
            if jwk.get("crv").and_then(Value::as_str) != Some("P-256") {
                bail!("only P-256 EC keys are supported");
            }
            let (x, y) = (field("x")?, field("y")?);
            if x.len() != 32 || y.len() != 32 {
                bail!("a P-256 key's x and y are 32 bytes");
            }
            let mut alg = der(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]);
            alg.extend(der(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]));
            let mut point = vec![0x04];
            point.extend(x);
            point.extend(y);
            Ok(spki(&alg, &point))
        }
        Some("OKP") => {
            if jwk.get("crv").and_then(Value::as_str) != Some("Ed25519") {
                bail!("only Ed25519 OKP keys are supported");
            }
            let x = field("x")?;
            if x.len() != 32 {
                bail!("an Ed25519 key is 32 bytes");
            }
            Ok(spki(&der(0x06, &[0x2b, 0x65, 0x70]), &x))
        }
        other => bail!("unsupported key type {other:?}"),
    }
}

fn load_keys(path: &Path) -> Result<Keys> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read JWKS {}", path.display()))?;
    let v: Value =
        serde_json::from_str(&raw).with_context(|| format!("{} is not JSON", path.display()))?;
    let list = v
        .get("keys")
        .and_then(Value::as_array)
        .with_context(|| format!("{} has no `keys` array", path.display()))?;
    let mut keys = Vec::new();
    for (i, k) in list.iter().enumerate() {
        // Encryption keys are not signing keys.
        if k.get("use")
            .and_then(Value::as_str)
            .is_some_and(|u| u != "sig")
        {
            continue;
        }
        // A key of a type CodeProof does not verify is ignored (RFC 7517
        // §5), so one such key does not disable the others.
        let spki = match jwk_to_spki(k) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("codeproof: {}: key {i} is not used: {e:#}", path.display());
                continue;
            }
        };
        let mut f = tempfile::NamedTempFile::new()?;
        f.write_all(pem(&spki).as_bytes())?;
        f.flush()?;
        keys.push(std::sync::Arc::new(Key {
            kid: k.get("kid").and_then(Value::as_str).map(str::to_string),
            kty: k
                .get("kty")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            crv: k.get("crv").and_then(Value::as_str).map(str::to_string),
            pem: f,
        }));
    }
    if keys.is_empty() {
        bail!("{} holds no signing keys", path.display());
    }
    Ok(Keys { modified, keys })
}

/// An ES256 signature (`r || s`, 64 bytes) as DER.
fn ecdsa_der(sig: &[u8]) -> Option<Vec<u8>> {
    if sig.len() != 64 {
        return None;
    }
    let mut ints = der_uint(&sig[..32]);
    ints.extend(der_uint(&sig[32..]));
    Some(der(0x30, &ints))
}

fn openssl_verifies(alg: &str, key: &Path, message: &[u8], sig: &[u8]) -> Result<bool> {
    let mut msg = tempfile::NamedTempFile::new()?;
    msg.write_all(message)?;
    msg.flush()?;
    let sig = match alg {
        "ES256" => match ecdsa_der(sig) {
            Some(s) => s,
            None => return Ok(false),
        },
        _ => sig.to_vec(),
    };
    let mut sigf = tempfile::NamedTempFile::new()?;
    sigf.write_all(&sig)?;
    sigf.flush()?;
    let mut cmd = Command::new("openssl");
    match alg {
        "EdDSA" => {
            cmd.args(["pkeyutl", "-verify", "-pubin", "-inkey"])
                .arg(key)
                .args(["-rawin", "-in"])
                .arg(msg.path())
                .arg("-sigfile")
                .arg(sigf.path());
        }
        _ => {
            cmd.args(["dgst", "-sha256", "-verify"])
                .arg(key)
                .arg("-signature")
                .arg(sigf.path())
                .arg(msg.path());
        }
    }
    let out = cmd
        .output()
        .context("Failed to run `openssl` to verify a token")?;
    Ok(out.status.success())
}

fn now_secs() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Validator {
    pub fn new(cfg: OidcConfig) -> Result<Self> {
        if cfg.issuer.is_empty() || cfg.audience.is_empty() || cfg.tenant_claim.is_empty() {
            bail!("OIDC needs an issuer, an audience and a tenant claim");
        }
        let keys = load_keys(&cfg.jwks)?;
        Ok(Validator {
            cfg,
            keys: Mutex::new(keys),
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// Whether `token` looks like a JWT (so it is not a static token).
    pub fn is_jwt(token: &str) -> bool {
        token.split('.').count() == 3 && !token.contains(' ')
    }

    /// The tenant `token` is valid for, or why it is not valid.
    pub fn tenant(&self, token: &str) -> Result<String> {
        use sha2::{Digest, Sha256};
        if token.len() > MAX_TOKEN {
            bail!("token too long");
        }
        // A rotated JWKS empties the cache first, so a token from a key
        // that was removed is not served from it.
        self.reload_if_changed()?;
        let key: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let now = now_secs();
        if let Some((tenant, exp)) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
            && now < exp + LEEWAY_SECS
        {
            return Ok(tenant);
        }
        let (tenant, exp) = self.validate(token, now)?;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|_, (_, e)| now < *e + LEEWAY_SECS);
        if cache.len() >= MAX_CACHE {
            cache.clear();
        }
        cache.insert(key, (tenant.clone(), exp));
        Ok(tenant)
    }

    /// Re-reads the JWKS when the file changed (key rotation) and forgets
    /// every token verified under the old keys.
    fn reload_if_changed(&self) -> Result<()> {
        let mut keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        let modified = std::fs::metadata(&self.cfg.jwks)
            .and_then(|m| m.modified())
            .ok();
        if modified != keys.modified {
            *keys = load_keys(&self.cfg.jwks)?;
            self.cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        Ok(())
    }

    fn validate(&self, token: &str, now: i64) -> Result<(String, i64)> {
        let parts: Vec<&str> = token.split('.').collect();
        let [h, p, s] = parts.as_slice() else {
            bail!("not a JWT");
        };
        let header: Value = serde_json::from_slice(&b64url(h).context("bad header encoding")?)
            .context("header is not JSON")?;
        let claims: Value = serde_json::from_slice(&b64url(p).context("bad payload encoding")?)
            .context("payload is not JSON")?;
        let sig = b64url(s).context("bad signature encoding")?;
        let alg = header.get("alg").and_then(Value::as_str).unwrap_or("");
        let (kty, crv) = match alg {
            "RS256" => ("RSA", None),
            "ES256" => ("EC", Some("P-256")),
            "EdDSA" => ("OKP", Some("Ed25519")),
            other => bail!("algorithm {other:?} is not accepted"),
        };
        if header.get("crit").is_some() {
            bail!("tokens with critical header extensions are not accepted");
        }
        let kid = header.get("kid").and_then(Value::as_str);
        let key = {
            let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
            let candidates: Vec<&std::sync::Arc<Key>> = keys
                .keys
                .iter()
                .filter(|k| k.kty == kty && k.crv.as_deref() == crv)
                .filter(|k| match kid {
                    Some(id) => k.kid.as_deref() == Some(id),
                    None => true,
                })
                .collect();
            match (kid, candidates.as_slice()) {
                (_, [k]) => std::sync::Arc::clone(k),
                (Some(id), []) => bail!("no {kty} key with kid {id:?} in the JWKS"),
                (None, []) => bail!("no {kty} key in the JWKS"),
                (Some(id), _) => bail!("the JWKS has several keys with kid {id:?}"),
                (None, _) => bail!("the token names no kid and the JWKS has several keys"),
            }
        };
        // Verified without holding the key lock, so one slow check does not
        // hold up every other caller.
        let verified = openssl_verifies(alg, key.pem.path(), format!("{h}.{p}").as_bytes(), &sig)?;
        if !verified {
            bail!("the token's signature does not verify");
        }
        if claims.get("iss").and_then(Value::as_str) != Some(self.cfg.issuer.as_str()) {
            bail!("the token's issuer is not {}", self.cfg.issuer);
        }
        let aud_ok = match claims.get("aud") {
            Some(Value::String(a)) => *a == self.cfg.audience,
            Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(&self.cfg.audience)),
            _ => false,
        };
        if !aud_ok {
            bail!("the token is not for audience {}", self.cfg.audience);
        }
        let int = |k: &str| claims.get(k).and_then(Value::as_i64);
        let exp = int("exp").context("the token has no expiry")?;
        if now >= exp + LEEWAY_SECS {
            bail!("the token has expired");
        }
        for k in ["nbf", "iat"] {
            if claims.get(k).is_some() {
                let t = int(k).with_context(|| format!("the token's {k} is not a number"))?;
                if t > now + LEEWAY_SECS {
                    bail!("the token's {k} is in the future");
                }
            }
        }
        let tenant = claims
            .get(&self.cfg.tenant_claim)
            .and_then(Value::as_str)
            .with_context(|| format!("the token has no `{}` claim", self.cfg.tenant_claim))?;
        Ok((tenant.to_string(), exp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_integers_and_lengths() {
        assert_eq!(der_len(5), vec![5]);
        assert_eq!(der_len(200), vec![0x81, 200]);
        assert_eq!(der_len(300), vec![0x82, 1, 44]);
        assert_eq!(der_uint(&[0, 0, 5]), vec![2, 1, 5]);
        assert_eq!(der_uint(&[0x80]), vec![2, 2, 0, 0x80]);
        assert_eq!(der_uint(&[]), vec![2, 1, 0]);
    }

    #[test]
    fn base64url_is_strict() {
        assert_eq!(b64url("aGk").unwrap(), b"hi");
        assert_eq!(b64url("-_8").unwrap(), vec![0xfb, 0xff]);
        assert!(b64url("aGk=").is_none(), "padding is not base64url");
        assert!(b64url("a+8").is_none(), "standard alphabet is refused");
        assert!(b64url("").is_none());
    }

    #[test]
    fn ed25519_jwk_has_the_fixed_spki_prefix() {
        let x = [7u8; 32];
        let jwk = serde_json::json!({"kty": "OKP", "crv": "Ed25519", "x": crate::accept::attest::base64_encode(&x).trim_end_matches('=').replace('+', "-").replace('/', "_")});
        let d = jwk_to_spki(&jwk).unwrap();
        assert_eq!(
            &d[..12],
            &[
                0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00
            ]
        );
        assert_eq!(&d[12..], &x);
        assert!(jwk_to_spki(&serde_json::json!({"kty": "oct", "k": "AAAA"})).is_err());
        assert!(
            jwk_to_spki(&serde_json::json!({"kty": "EC", "crv": "P-384", "x": "AA", "y": "AA"}))
                .is_err()
        );
    }
}
