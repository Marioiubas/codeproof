//! Key revocation (v0.32).
//!
//! A revocation list is a text file of Ed25519 key ids (the 16-hex-digit
//! ids CodeProof prints and records), one per line; `#` starts a comment.
//! The gate checks every key it is given (`--evidence-key`,
//! `--approver-key`, `--layer-key`, `--sign-key`, `--log-key`) and refuses to
//! run with a revoked one (exit 2), so a pipeline still configured with a rotated-out
//! key stops instead of trusting it. `check-decision --revoked` and
//! `audit verify-log --revoked` refuse records signed by a revoked key. Rotation is adding the old key's id here and
//! distributing the new public key; records signed before the revocation
//! stay readable but no longer verify as trusted.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevocationList {
    ids: BTreeSet<String>,
}

impl RevocationList {
    pub fn parse(text: &str) -> Result<Self> {
        let mut ids = BTreeSet::new();
        for (i, line) in text.lines().enumerate() {
            let id = line.split('#').next().unwrap_or_default().trim();
            if id.is_empty() {
                continue;
            }
            if !is_key_id(id) {
                bail!(
                    "line {}: {id:?} is not a key id (16 hex characters, as `codeproof` prints them)",
                    i + 1
                );
            }
            ids.insert(id.to_ascii_lowercase());
        }
        Ok(Self { ids })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read revocation list {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn is_revoked(&self, key_id: &str) -> bool {
        self.ids.contains(&key_id.to_ascii_lowercase())
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// Whether `s` has the form of a key id: 16 hex characters. Shorter or
/// longer ids would never match a signature's id, so they are refused
/// rather than silently ignored.
pub fn is_key_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Fields of a revocation record that may hold a key id, or anything like
/// one, that is not revoked, each also with `revocation_` before its name.
/// docs/OPERATIONS.md lists them.
const FREE: [&str; 15] = [
    "approved_by",
    "comment",
    "commit",
    "new_key_id",
    "note",
    "notes",
    "reason",
    "replaced_by",
    "request_id",
    "revocation_id",
    "revoked_by",
    "signature",
    "signed_by",
    "ticket",
    "url",
];
/// The same for a time, in digits.
const TIMES: [&str; 6] = ["at", "at_us", "date", "revoked_at", "time", "time_us"];

/// Refuses a record of a revocation of which a part would have no effect.
///
/// The general rule: whoever writes down that a key is revoked must not have
/// to know which spelling is read. What is read is `revoked_key_ids`, a list
/// of key ids, or, without it, one `key_id`. Whatever else looks like a key
/// id or a fingerprint (12 hex characters or more, [`hex_in`]), in any field
/// at any depth, has to be in that list as well, or in a field that is known
/// to say something else ([`FREE`]). A field that is called `revoked_keys` or
/// nearly so must not hold a text without an id either: that is one cut
/// short, or a name nobody can look up.
///
/// Records of other kinds revoke nothing: there, a key id in a field that
/// says `revoked` is an error. Only what is appended is checked: a log that
/// holds such a record stays readable ([`unread`]).
pub(super) fn check_revocation(kind: &str, text: &str, record: &Value) -> Result<()> {
    if kind != "revocation" {
        let nothing = BTreeSet::new();
        let look = Look { listed: &nothing };
        return match look.said_revoked(record) {
            None => Ok(()),
            Some(name) => bail!(
                "a record of kind {kind:?} revokes nothing, but this one names a key in {name:?}: log it with `--kind revocation`"
            ),
        };
    }
    if let Some(name) = crate::schemas::repeated_key(text) {
        bail!("the revocation record has the field {name:?} twice, and only one would count");
    }
    let listed = listed_ids(record)?;
    if let Some(id) = listed.iter().find(|id| !is_key_id(id)) {
        bail!("{id:?} is not a key id (16 hex characters, as `codeproof` prints them)");
    }
    match unread(record, &listed.into_iter().collect()) {
        None => Ok(()),
        Some(name) => bail!(
            "the revocation record has in {name:?} what may be a key, and is not read there: put every key id (16 hex characters) that is revoked into the list \"revoked_key_ids\", and anything else into \"note\""
        ),
    }
}

/// The first field of a revocation record that names what may be a key which
/// is not among the `revoked` ones, unless the field says something else.
pub fn unread(record: &Value, revoked: &BTreeSet<String>) -> Option<String> {
    let look = Look { listed: revoked };
    look.left_out(record, "", false)
}

/// The ids in the fields that are read, all of them.
fn listed_ids(record: &Value) -> Result<Vec<String>> {
    let field = |name| record.get(name).filter(|v| !v.is_null());
    let id = |v: &Value| v.as_str().map(|s| s.trim().to_ascii_lowercase());
    let single = match field("key_id") {
        None => None,
        Some(v) => match id(v) {
            Some(id) => Some(id),
            None => bail!("\"key_id\" of a revocation record must be a key id, not {v}"),
        },
    };
    let Some(list) = field("revoked_key_ids") else {
        let Some(id) = single else {
            bail!(
                "a revocation record needs \"revoked_key_ids\": [\"<key id>\", ...] (hex key ids)"
            );
        };
        return Ok(vec![id]);
    };
    let Some(list) = list.as_array().filter(|l| !l.is_empty()) else {
        bail!(
            "\"revoked_key_ids\" of a revocation record must be a list of key ids: [\"<key id>\", ...]"
        );
    };
    let mut ids = Vec::with_capacity(list.len());
    for v in list {
        match id(v) {
            Some(id) => ids.push(id),
            None => bail!("\"revoked_key_ids\" holds {v}, which is not a key id in quotes"),
        }
    }
    if let Some(id) = single
        && !ids.contains(&id)
    {
        bail!(
            "\"key_id\" ({id}) is not read beside \"revoked_key_ids\": put it into the list as well"
        );
    }
    Ok(ids)
}

/// Searches a record for keys that are not `listed`.
struct Look<'a> {
    listed: &'a BTreeSet<String>,
}

impl Look<'_> {
    /// The field, in or below `value`, that names one. `name` is the field
    /// that `value` is in; in a `free` one, only what says `revoked` counts.
    fn left_out(&self, value: &Value, name: &str, free: bool) -> Option<String> {
        let found = match value {
            Value::Object(fields) => {
                return fields.iter().find_map(|(inner, v)| {
                    if !free && self.is_other(inner) {
                        let at = if name.is_empty() { inner } else { name };
                        return Some(at.to_string());
                    }
                    let free = says_else(inner, v) || free && !says_revoked(inner);
                    if !free && is_list(inner) && self.is_no_id(v, false) {
                        return Some(inner.clone());
                    }
                    self.left_out(v, inner, free)
                });
            }
            Value::Array(items) => {
                return items.iter().find_map(|v| self.left_out(v, name, free));
            }
            Value::String(s) => !free && self.is_other(s),
            // Elsewhere than in a list of keys, a time or a count.
            Value::Number(_) | Value::Null | Value::Bool(_) => false,
        };
        found.then(|| name.to_string())
    }

    /// The field that says `revoked` and holds a key id.
    fn said_revoked(&self, record: &Value) -> Option<String> {
        match record {
            Value::Object(fields) => fields.iter().find_map(|(name, v)| {
                let mut ids = Vec::new();
                if says_revoked(name) && !says_else(name, v) {
                    each_text(v, &mut |text| ids.extend(ids_in(text).0));
                }
                let here = (!ids.is_empty()).then(|| name.clone());
                here.or_else(|| self.said_revoked(v))
            }),
            Value::Array(items) => items.iter().find_map(|v| self.said_revoked(v)),
            _ => None,
        }
    }

    /// Whether `text` holds what looks like a key and is not listed.
    fn is_other(&self, text: &str) -> bool {
        let of_listed = |hex: &String| {
            // Of the SHA-256 of a key, its id is the beginning.
            self.listed.contains(hex) || hex.len() == 64 && self.listed.contains(&hex[..16])
        };
        !hex_in(text).iter().all(of_listed)
    }

    /// Whether `value`, which is to hold keys, holds a text without an id. An
    /// object about a listed key may have others.
    fn is_no_id(&self, value: &Value, known: bool) -> bool {
        match value {
            Value::Null | Value::Bool(_) => false,
            Value::Number(n) => is_key_id(&n.to_string()),
            Value::String(s) => {
                let (ids, rest) = ids_in(s);
                !known && !s.trim().is_empty() && (ids.is_empty() || rest)
            }
            Value::Array(items) => items.iter().any(|v| self.is_no_id(v, known)),
            Value::Object(fields) => {
                let mut of_key = fields.iter().filter(|(name, _)| is_made_of(name, &[]));
                let known = known
                    || of_key
                        .clone()
                        .any(|(_, v)| v.as_str().is_some_and(|s| !ids_in(s).0.is_empty()));
                of_key.any(|(_, v)| self.is_no_id(v, known))
            }
        }
    }
}

/// Whether a field is one of those that say something else than which keys
/// are revoked.
fn says_else(name: &str, value: &Value) -> bool {
    let is_one_of = |names: &[&str]| {
        let short = name.strip_prefix("revocation_").unwrap_or(name);
        names.contains(&name) || names.contains(&short)
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    is_one_of(&FREE) || is_one_of(&TIMES) && value.as_str().is_some_and(digits)
}

/// `Revoked-Key_IDs` as `revokedkeyids`.
fn letters(name: &str) -> String {
    let kept = name.chars().filter(char::is_ascii_alphanumeric);
    kept.map(|c| c.to_ascii_lowercase()).collect()
}

/// Whether a field says that something is revoked: `alsoRevoked`,
/// `revokd_key_ids`.
fn says_revoked(name: &str) -> bool {
    let plain = letters(name);
    plain.contains("revok") || plain.contains("revoc") || edits_at_most(&plain, "revokedkeyids", 2)
}

/// Whether a field is called a list of revoked keys.
fn is_list(name: &str) -> bool {
    let words = ["revocation", "revoked", "revoke", "list"];
    let plain = letters(name);
    let of_key = ["key", "kid", "revokedid"]
        .iter()
        .any(|w| plain.contains(w));
    of_key && says_revoked(name) && is_made_of(name, &words)
        || edits_at_most(&plain, "revokedkeyids", 2)
}

/// Whether nothing is left of `name` but `words` and those for a key.
fn is_made_of(name: &str, words: &[&str]) -> bool {
    let name = letters(name);
    let mut rest = name.clone();
    let of_key = [
        "public", "signing", "keys", "key", "kids", "kid", "ids", "id",
    ];
    for word in words.iter().chain(&of_key) {
        rest = rest.replace(word, "");
    }
    !name.is_empty() && rest.is_empty()
}

/// The key ids in `text`, also within other text (`<id> (alice)`) and in
/// groups (`AA:BB:..`), and whether something of the length of a part of one
/// is left.
fn ids_in(text: &str) -> (Vec<String>, bool) {
    let (ids, rest): (Vec<String>, Vec<String>) =
        hex_runs(text).into_iter().partition(|hex| is_key_id(hex));
    let part = |hex: &String| hex.len() >= 8 && hex.bytes().any(|b| b.is_ascii_alphabetic());
    (ids, rest.iter().any(part))
}

/// What looks like a key id or a fingerprint in `text`: 12 hex characters or
/// more. A UUID is none.
fn hex_in(text: &str) -> Vec<String> {
    let mut found = hex_runs(text);
    found.retain(|hex| hex.len() >= 12);
    found
}

/// The runs of hex characters in `text`, in lower case; those that are of one
/// length and apart by one same character are one, unless they are ids
/// themselves.
fn hex_runs(text: &str) -> Vec<String> {
    if let Some(id) = underscored(text.trim()) {
        return vec![id];
    }
    let mut found = Vec::new();
    // Each run with what is between it and the next.
    let mut runs: Vec<(String, String)> = Vec::new();
    for c in text.chars() {
        let hex = c.is_ascii_hexdigit();
        match runs.last_mut() {
            Some((run, between)) if hex && between.is_empty() => run.push(c.to_ascii_lowercase()),
            _ if hex => runs.push((c.to_ascii_lowercase().into(), String::new())),
            Some((_, between)) => between.push(c),
            None => {}
        }
    }
    let mut at = 0;
    while let Some((run, between)) = runs.get(at) {
        if is_uuid(&runs[at..]) {
            at += 5;
            continue;
        }
        let mut end = at + 1;
        while matches!(between.as_str(), ":" | " " | "-" | ".")
            && runs[end - 1].1 == *between
            && runs
                .get(end)
                .is_some_and(|(next, _)| next.len() == run.len())
        {
            end += 1;
        }
        let group = &runs[at..end];
        let whole: String = group.iter().map(|(run, _)| run.as_str()).collect();
        // Digits in groups are a date or the number of something, letters
        // are words.
        let mixed = whole.bytes().any(|b| b.is_ascii_alphabetic())
            && (between != " " || whole.bytes().any(|b| b.is_ascii_digit()));
        if run.len() < 12 && mixed {
            found.push(whole);
        } else {
            found.extend(group.iter().map(|(run, _)| run.clone()));
        }
        at = end;
    }
    found
}

/// The key id or fingerprint that `text` is, when it is written as
/// `3095_abbc_efcd_e69c` and is nothing else: `ticket 1234_5678_90ab_cdef`
/// names none.
fn underscored(text: &str) -> Option<String> {
    let groups: Vec<&str> = text.split('_').collect();
    let whole = groups.concat().to_ascii_lowercase();
    let alike = groups.len() > 1 && groups.iter().all(|g| g.len() == groups[0].len());
    let is_hex = whole.bytes().all(|b| b.is_ascii_hexdigit())
        && whole.bytes().any(|b| b.is_ascii_alphabetic());
    (alike && is_hex && matches!(whole.len(), 16 | 64)).then_some(whole)
}

/// Whether the next runs are `3f2b8c1e-9d4a-4c6b-8a1f-0e2d4c6b8a1f`.
fn is_uuid(runs: &[(String, String)]) -> bool {
    runs.get(..5).is_some_and(|runs| {
        let lengths = runs.iter().map(|(run, _)| run.len());
        lengths.eq([8, 4, 4, 4, 12]) && runs[..4].iter().all(|(_, between)| between == "-")
    })
}

/// The key ids that a revocation record names without revoking them, each
/// with its field.
pub fn named_only(record: &Value) -> Vec<(String, String)> {
    let listed: BTreeSet<String> = super::translog::revoked_ids(record).into_iter().collect();
    let mut found = Vec::new();
    for (name, value) in record.as_object().into_iter().flatten() {
        let mut ids = BTreeSet::new();
        each_text(value, &mut |text| ids.extend(ids_in(text).0));
        found.extend(
            ids.into_iter()
                .filter(|id| !listed.contains(id))
                .map(|id| (name.clone(), id)),
        );
    }
    found
}

/// Calls `f` with every string and field name in `value`.
fn each_text(value: &Value, f: &mut dyn FnMut(&str)) {
    match value {
        Value::Object(fields) => {
            for (name, v) in fields {
                f(name);
                each_text(v, f);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| each_text(v, f)),
        Value::String(s) => f(s),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Whether `a` becomes `b` by at most `n` letters added, left out or changed.
fn edits_at_most(a: &str, b: &str, n: usize) -> bool {
    if a.len().abs_diff(b.len()) > n {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.bytes().enumerate() {
            let changed = before + usize::from(x != y);
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()] <= n
}

const BEGIN: &str = "-----BEGIN PUBLIC KEY-----";
const END: &str = "-----END PUBLIC KEY-----";

/// The ids of all public keys in a file: PEM blocks with nothing beside them
/// but blank lines and `#` comments, or one key as DER.
///
/// A file that holds none is an error, and so is a private key. Where a key
/// is looked for among others, the id of whatever the file holds matches
/// none, and that read as "not the proposer's" (1.0.0-rc.6 audit).
pub fn public_key_ids(path: &Path) -> Result<Vec<String>> {
    let ids = read_public_keys(path)?;
    let raw =
        std::fs::read(path).with_context(|| format!("Failed to read key {}", path.display()))?;
    // What is not read would be left out unseen, and it may well be a key: an
    // SSH key, a certificate, or a block with a mistake in its header
    // (1.0.0-rc.7 review). The line is not shown, it could be a secret.
    if let Some(line) = line_of_no_key(&raw) {
        bail!(
            "{}:{line}: this is no part of an Ed25519 public key as PEM (`-----BEGIN PUBLIC KEY-----`): a file of public keys can have blank lines and `#` comments beside them, and nothing else",
            path.display()
        );
    }
    Ok(ids)
}

/// The first line in a file of public keys that holds something else.
fn line_of_no_key(raw: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(raw);
    if !text.contains(BEGIN) {
        // One key as DER, which OpenSSL reads without a look at what follows.
        return (raw.len() != 44).then_some(1);
    }
    let mut line = 1;
    for (i, part) in text.trim_start_matches('\u{feff}').split(BEGIN).enumerate() {
        let (body, beside) = match i {
            0 => ("", part),
            _ => part.split_once(END).unwrap_or((part, "")),
        };
        // 44 bytes in base64.
        if i > 0 && body.chars().filter(|c| !c.is_whitespace()).count() != 60 {
            return Some(line);
        }
        line += body.matches('\n').count();
        for (n, l) in beside.split('\n').enumerate() {
            let l = l.trim();
            if !l.is_empty() && !l.starts_with('#') {
                return Some(line + n);
            }
        }
        line += beside.matches('\n').count();
    }
    None
}

fn read_public_keys(path: &Path) -> Result<Vec<String>> {
    let raw =
        std::fs::read(path).with_context(|| format!("Failed to read key {}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    if text.contains("PRIVATE KEY") {
        bail!(
            "{} is a private key: give the public key that belongs to it",
            path.display()
        );
    }
    let id = |key: &[u8]| {
        crate::artifact::ed25519_key_id(key).with_context(|| {
            format!(
                "{} is not an Ed25519 public key as PEM (`-----BEGIN PUBLIC KEY-----`), which `codeproof keygen` writes",
                path.display()
            )
        })
    };
    let mut blocks = text.split(BEGIN);
    blocks.next();
    let ids: Vec<String> = blocks
        .map(|b| {
            let body = b.split_once(END).map_or(b, |(body, _)| body);
            id(format!("{BEGIN}{body}{END}").as_bytes())
        })
        .collect::<Result<_>>()?;
    if ids.is_empty() {
        return Ok(vec![id(&raw)?]);
    }
    Ok(ids)
}

/// The id of the public key in a file. Of several, the first, which is also
/// the one OpenSSL checks a signature with.
pub fn public_key_id(path: &Path) -> Result<String> {
    Ok(read_public_keys(path)?.remove(0))
}

/// The key id of a public or private key PEM, as signatures record it.
pub fn key_id(path: &Path) -> Result<String> {
    let signer = crate::signer::SignerRef::parse(path)?;
    if signer.is_external() {
        return Ok(crate::artifact::compute_public_key_id(
            &signer.public_key_pem()?,
        ));
    }
    let pem =
        std::fs::read(path).with_context(|| format!("Failed to read key {}", path.display()))?;
    let text = String::from_utf8_lossy(&pem);
    if text.contains("PRIVATE KEY") {
        // Sign an empty message: the returned id is the public key's.
        let (id, _) = crate::artifact::sign_message_ed25519(b"codeproof-key-id", path)?;
        return Ok(id);
    }
    public_key_id(path)
}

/// A keyring (v0.33): which keys may sign what, and when.
///
/// ```toml
/// [[key]]
/// public_key = "org-2026.pub.pem"   # relative to the keyring file
/// roles = ["layer:org", "log"]
/// not_before = "2026-01-01T00:00:00Z"   # optional
/// not_after = "2027-01-01T00:00:00Z"    # optional
/// ```
///
/// Roles: `evidence`, `approval`, `decision`, `log`, `witness`, and
/// `layer:<name>` for the policy layer named `<name>` (`layer:*` for any
/// layer). A key is accepted only for a role it is given and inside its
/// window. For a key being used now (signing, or a key the gate is about
/// to trust), the window is checked against the clock. For an existing
/// record it is checked against the time the record states it was made,
/// which its signer chose: the window limits honest use of a key, while
/// revocation in the transparency log is what stops a compromised one.
#[derive(Debug, Clone, Default)]
pub struct Keyring {
    keys: Vec<KeyEntry>,
}

#[derive(Debug, Clone)]
pub struct KeyEntry {
    pub id: String,
    pub public_key: std::path::PathBuf,
    pub roles: Vec<String>,
    pub not_before: Option<jiff::Timestamp>,
    pub not_after: Option<jiff::Timestamp>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyringFile {
    #[serde(default)]
    key: Vec<KeyFileEntry>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFileEntry {
    public_key: std::path::PathBuf,
    roles: Vec<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    not_before: Option<jiff::Timestamp>,
    #[serde(default)]
    not_after: Option<jiff::Timestamp>,
}

/// Roles a keyring may grant.
pub const ROLES: &[&str] = &["evidence", "approval", "decision", "log", "witness"];

fn valid_role(r: &str) -> bool {
    ROLES.contains(&r)
        || r.strip_prefix("layer:").is_some_and(|n| {
            n == "*"
                || (!n.is_empty()
                    && n.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
        })
}

impl Keyring {
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_from(path, &|_, file| Ok(file.to_path_buf()))
    }

    /// Loads a keyring and the keys it names from where `read` says each
    /// file is to be read.
    pub fn load_from(
        path: &Path,
        read: &dyn Fn(&str, &Path) -> Result<std::path::PathBuf>,
    ) -> Result<Self> {
        let text = std::fs::read_to_string(read("--keyring", path)?)
            .with_context(|| format!("Failed to read keyring {}", path.display()))?;
        let file: KeyringFile = toml::from_str(&text)
            .with_context(|| format!("{} is not a keyring", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut keys: Vec<KeyEntry> = Vec::new();
        for (i, k) in file.key.into_iter().enumerate() {
            let at = format!("{} key {}", path.display(), i + 1);
            if k.roles.is_empty() {
                bail!("{at}: no roles");
            }
            for r in &k.roles {
                if !valid_role(r) {
                    bail!("{at}: unknown role {r:?} (expected one of {ROLES:?} or layer:<name>)");
                }
            }
            if let (Some(a), Some(b)) = (k.not_before, k.not_after)
                && b <= a
            {
                bail!("{at}: not_after is not after not_before");
            }
            let public_key = read("keyring key", &dir.join(&k.public_key))?;
            let pem = std::fs::read(&public_key)
                .with_context(|| format!("{at}: Failed to read {}", public_key.display()))?;
            if String::from_utf8_lossy(&pem).contains("PRIVATE KEY") {
                bail!(
                    "{at}: {} is a private key; a keyring holds public keys",
                    public_key.display()
                );
            }
            let id = public_key_id(&public_key).with_context(|| at.clone())?;
            if let Some(stated) = &k.id
                && !stated.eq_ignore_ascii_case(&id)
            {
                bail!(
                    "{at}: states id {stated} but {} has id {id}",
                    public_key.display()
                );
            }
            if keys.iter().any(|e| e.id == id) {
                bail!("{at}: key {id} is listed twice; give it every role in one entry");
            }
            keys.push(KeyEntry {
                id,
                public_key,
                roles: k.roles,
                not_before: k.not_before,
                not_after: k.not_after,
            });
        }
        if keys.is_empty() {
            bail!("{} lists no keys", path.display());
        }
        Ok(Self { keys })
    }

    pub fn get(&self, id: &str) -> Option<&KeyEntry> {
        self.keys.iter().find(|k| k.id.eq_ignore_ascii_case(id))
    }

    /// The key `id` if it may act as `role` at `at`; otherwise why not.
    pub fn check(&self, id: &str, role: &str, at: jiff::Timestamp) -> Result<&KeyEntry> {
        let Some(k) = self.get(id) else {
            bail!("key {id} is not in the keyring");
        };
        let granted = k
            .roles
            .iter()
            .any(|r| r == role || (r == "layer:*" && role.starts_with("layer:")));
        if !granted {
            bail!(
                "key {id} may not sign as {role} (its roles: {})",
                k.roles.join(", ")
            );
        }
        if let Some(nb) = k.not_before
            && at < nb
        {
            bail!("key {id} is not valid until {nb} (used at {at})");
        }
        if let Some(na) = k.not_after
            && at > na
        {
            bail!("key {id} expired at {na} (used at {at})");
        }
        Ok(k)
    }

    /// Checks a key file the operator configured, for use now.
    pub fn check_file(&self, key: &Path, role: &str) -> Result<&KeyEntry> {
        let id = key_id(key)?;
        self.check(&id, role, jiff::Timestamp::now())
            .with_context(|| format!("{} ({role})", key.display()))
    }
}
