//! JSON Schemas for every artifact CodeProof writes or reads from other
//! programs, generated from the Rust types that (de)serialise them.
//!
//! The schemas are committed under `schemas/`; `codeproof schema --write
//! schemas --check` (run by the test suite) fails when a type changed and
//! its committed schema did not. Each artifact names its own version in the
//! field listed by [`Artifact::version_field`]; the formats froze before
//! 0.35 under different field names, and renaming them would break readers.

use schemars::{JsonSchema, generate::SchemaSettings};
use serde::Deserialize;
use serde_json::Value;

/// The part of a semver schema version that must match for a reader to
/// understand an artifact: the major version, or `0.minor` before 1.0.
fn compatibility_key(v: &str) -> String {
    let mut parts = v.trim().split('.');
    let major = parts.next().unwrap_or_default();
    if major == "0" {
        format!("0.{}", parts.next().unwrap_or_default())
    } else {
        major.to_string()
    }
}

/// The numeric `MAJOR.MINOR.PATCH` of a version, missing parts as 0 and
/// any pre-release or build suffix ignored; `None` when it is not numeric.
fn numeric(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().split(['-', '+']).next().unwrap_or_default();
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = it.next()??;
    let minor = it.next().unwrap_or(Some(0))?;
    let patch = it.next().unwrap_or(Some(0))?;
    if it.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Checks that an artifact's semver `schema_version` is one this release
/// reads: the same major (or `0.minor` before 1.0) and not newer than the
/// version it writes. A newer version, even a minor one, may carry fields
/// this release would drop when it recomputes a digest, so it is refused
/// by name rather than reported as tampered or read with guessed meanings.
pub fn check_version(artifact: &str, found: &str, current: &str) -> Result<(), String> {
    let same_line = compatibility_key(found) == compatibility_key(current);
    let not_newer = matches!((numeric(found), numeric(current)), (Some(f), Some(c)) if f <= c);
    if same_line && not_newer {
        Ok(())
    } else {
        Err(format!(
            "{artifact} schema_version {found:?} is not supported: CodeProof {} reads {artifact} schema {}.x up to {current}",
            env!("CARGO_PKG_VERSION"),
            compatibility_key(current)
        ))
    }
}

fn de_checked<'de, D: serde::Deserializer<'de>>(
    d: D,
    artifact: &str,
    current: &str,
) -> Result<String, D::Error> {
    let s = String::deserialize(d)?;
    check_version(artifact, &s, current).map_err(serde::de::Error::custom)?;
    Ok(s)
}

pub(crate) fn de_report_version<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<String, D::Error> {
    de_checked(
        d,
        "verification report",
        crate::model::REPORT_SCHEMA_VERSION,
    )
}

pub(crate) fn de_acceptance_version<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<String, D::Error> {
    de_checked(
        d,
        "acceptance report",
        crate::accept::evidence::ACCEPTANCE_SCHEMA_VERSION,
    )
}

pub(crate) fn de_decision_version<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<String, D::Error> {
    de_checked(d, "decision", crate::accept::gate::DECISION_SCHEMA_VERSION)
}

/// One artifact kind with a published schema.
#[derive(Debug, Clone, Copy)]
pub struct Artifact {
    /// The name used by `codeproof schema <NAME>` and the file stem.
    pub name: &'static str,
    /// What the artifact is.
    pub title: &'static str,
    /// The JSON field (dotted path) that carries the artifact's version.
    pub version_field: &'static str,
    /// The version this release writes.
    pub current_version: &'static str,
    /// Whether the artifact is TOML written by people (its schema applies to
    /// the TOML document's JSON form) rather than JSON written by CodeProof.
    pub toml: bool,
    schema: fn() -> Value,
}

impl Artifact {
    /// The schema document.
    pub fn schema(&self) -> Value {
        let mut v = (self.schema)();
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "$id".into(),
                Value::String(format!(
                    "https://github.com/Marioiubas/codeproof/schemas/{}.schema.json",
                    self.name
                )),
            );
            obj.insert(
                "x-codeproof-version-field".into(),
                Value::String(self.version_field.into()),
            );
            obj.insert(
                "x-codeproof-version".into(),
                Value::String(self.current_version.into()),
            );
        }
        tighten(self, &mut v);
        v
    }

    /// The committed file name, `<name>.schema.json`.
    pub fn file_name(&self) -> String {
        format!("{}.schema.json", self.name)
    }
}

/// The JSON object at `pointer` (created when missing) in `v`.
fn at<'a>(v: &'a mut Value, pointer: &str) -> &'a mut serde_json::Map<String, Value> {
    let mut cur = v;
    for part in pointer.split('/').filter(|p| !p.is_empty()) {
        cur = cur
            .as_object_mut()
            .expect("schema node is an object")
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Default::default()));
    }
    cur.as_object_mut().expect("schema node is an object")
}

/// A pattern matching the semver versions in `current`'s compatibility
/// line (`0.8.x`, or `1.x.y`), as the loader accepts them.
fn version_pattern(current: &str) -> String {
    let key = compatibility_key(current).replace('.', "\\.");
    format!("^\\s*{key}(\\.[0-9]+){{0,2}}([-+].*)?\\s*$")
}

/// Constraints serde enforces but the derived schema cannot express: the
/// version each artifact's reader accepts, serde aliases, and the rules
/// `Envelope::validate` checks.
fn tighten(a: &Artifact, v: &mut Value) {
    if let Some(Value::Array(e)) = v.pointer_mut("/$defs/EvidenceLevel/enum")
        && !e.contains(&Value::from(crate::model::LEGACY_LEVEL_ALIAS))
    {
        // Read as `confirmed` (`#[serde(alias)]`); never written.
        e.push(crate::model::LEGACY_LEVEL_ALIAS.into());
    }
    let pointer = match a.name {
        "policy" => "/$defs/PolicyMeta/properties/schema_version",
        "pack-manifest" => "/$defs/PackMeta/properties/schema_version",
        "intelos-envelope" => "/properties/detail/properties/spec",
        _ => match a.version_field {
            "schema_version" => "/properties/schema_version",
            "schema" => "/properties/schema",
            "version" => "/properties/version",
            other => panic!("no schema constraint for version field {other}"),
        },
    };
    let field = at(v, pointer);
    match a.name {
        "verification-report" | "acceptance-report" | "decision" => {
            field.insert("pattern".into(), version_pattern(a.current_version).into());
        }
        "policy" => {
            let versions = crate::accept::policy::POLICY_SCHEMA_VERSIONS.join("|");
            field.insert(
                "pattern".into(),
                format!("^\\s*({versions})(\\.[0-9]+)*\\s*$").into(),
            );
            // `strict` is a version 2 setting.
            let meta = at(v, "/$defs/PolicyMeta");
            meta.insert(
                "if".into(),
                serde_json::json!({
                    "properties": {"strict": {"const": true}},
                    "required": ["strict"],
                }),
            );
            meta.insert(
                "then".into(),
                serde_json::json!({
                    "properties": {"schema_version": {"type": "string", "pattern": "^\\s*2(\\.[0-9]+)*\\s*$"}},
                    "required": ["schema_version"],
                }),
            );
        }
        "pack-manifest" => {
            field.insert(
                "pattern".into(),
                format!("^\\s*{}(\\.[0-9]+)*\\s*$", a.current_version).into(),
            );
        }
        "approval" => {
            field.insert("enum".into(), serde_json::json!([1, 2]));
        }
        "intelos-envelope" => {
            use crate::accept::intelos::{DETAIL_SPEC, DETAIL_SPEC_V1, DETAIL_SPEC_V1BETA1};
            field.insert("type".into(), "string".into());
            field.insert(
                "enum".into(),
                serde_json::json!([DETAIL_SPEC_V1, DETAIL_SPEC_V1BETA1, DETAIL_SPEC]),
            );
            at(v, "/properties/detail").remove("default");
            if let Some(Value::Array(req)) = v.pointer_mut("/required") {
                req.push("detail".into());
            }
            at(v, "/properties/subject").insert("pattern".into(), "\\S".into());
        }
        _ => {
            field.insert("const".into(), a.current_version.into());
        }
    }
}

fn schema_of<T: JsonSchema>() -> Value {
    let generator = SchemaSettings::draft2020_12().into_generator();
    serde_json::to_value(generator.into_root_schema_for::<T>())
        .expect("a schema serialises to JSON")
}

/// Every published artifact schema.
pub fn artifacts() -> Vec<Artifact> {
    use crate::accept;
    vec![
        Artifact {
            name: "verification-report",
            title: "Verification report (`verify --format json` on one project)",
            version_field: "schema_version",
            current_version: crate::model::REPORT_SCHEMA_VERSION,
            toml: false,
            schema: schema_of::<crate::model::VerificationReport>,
        },
        Artifact {
            name: "acceptance-report",
            title: "Acceptance report (`evidence`, `eval`, `import`, `golden`, `infra`, …)",
            version_field: "schema_version",
            current_version: accept::evidence::ACCEPTANCE_SCHEMA_VERSION,
            toml: false,
            schema: schema_of::<accept::evidence::AcceptanceReport>,
        },
        Artifact {
            name: "decision",
            title: "Gate decision (`gate`)",
            version_field: "schema_version",
            current_version: accept::gate::DECISION_SCHEMA_VERSION,
            toml: false,
            schema: schema_of::<accept::gate::Decision>,
        },
        Artifact {
            name: "policy",
            title: "Release policy (TOML)",
            version_field: "policy.schema_version",
            current_version: accept::policy::POLICY_SCHEMA_VERSION,
            toml: true,
            schema: schema_of::<accept::policy::Policy>,
        },
        Artifact {
            name: "approval",
            title: "Signed approval of protected changes (version 2)",
            version_field: "version",
            current_version: "2",
            toml: false,
            schema: schema_of::<accept::gate::Approval>,
        },
        Artifact {
            name: "pack-manifest",
            title: "Evaluation pack manifest (`pack.toml`)",
            version_field: "pack.schema_version",
            current_version: accept::pack::MANIFEST_SCHEMA_VERSION,
            toml: true,
            schema: schema_of::<accept::pack::Manifest>,
        },
        Artifact {
            name: "pack-bundle",
            title: "Evaluation pack bundle (`*.cpack.json`)",
            version_field: "schema",
            current_version: accept::pack::BUNDLE_SCHEMA,
            toml: false,
            schema: schema_of::<accept::pack::Bundle>,
        },
        Artifact {
            name: "log-entry",
            title: "Transparency-log entry (one JSON line)",
            version_field: "schema",
            current_version: accept::translog::SCHEMA,
            toml: false,
            schema: schema_of::<accept::translog::Entry>,
        },
        Artifact {
            name: "log-checkpoint",
            title: "Signed transparency-log checkpoint",
            version_field: "schema",
            current_version: accept::translog::CHECKPOINT_SCHEMA,
            toml: false,
            schema: schema_of::<accept::translog::Checkpoint>,
        },
        Artifact {
            name: "fleet-report",
            title: "Fleet report (`fleet --format json`)",
            version_field: "schema",
            current_version: accept::fleet::SCHEMA,
            toml: false,
            schema: schema_of::<accept::fleet::FleetReport>,
        },
        Artifact {
            name: "intelos-envelope",
            title: "Intelligence OS evidence envelope (`export intelos`)",
            version_field: "detail.spec",
            current_version: accept::intelos::DETAIL_SPEC_V1,
            toml: false,
            schema: schema_of::<accept::intelos::Envelope>,
        },
    ]
}

/// The artifact named `name`.
pub fn find(name: &str) -> Option<Artifact> {
    artifacts().into_iter().find(|a| a.name == name)
}

/// The first field of `value` that the artifact's format does not define,
/// as a dotted path. A digest is computed over the fields this release
/// knows, so it says nothing about such a field: an artifact with one is not
/// intact, whoever signed the rest (1.0.0-rc.3 audit).
pub fn unknown_field(artifact: &str, value: &Value) -> Option<String> {
    static SCHEMAS: std::sync::LazyLock<std::collections::HashMap<&'static str, Value>> =
        std::sync::LazyLock::new(|| {
            let strict = |a: &Artifact| {
                let mut schema = a.schema();
                // Reading takes the old name of a level for the new one, so
                // the digest does not tell them apart. A signed file never
                // had it: one that does was changed after it was signed.
                if let Some(Value::Array(e)) = schema.pointer_mut("/$defs/EvidenceLevel/enum") {
                    e.retain(|v| v != crate::model::LEGACY_LEVEL_ALIAS);
                }
                schema
            };
            artifacts().iter().map(|a| (a.name, strict(a))).collect()
        });
    let root = SCHEMAS.get(artifact)?;
    undefined(root, root, value).map(|p| p.trim_start_matches('.').to_string())
}

fn undefined(root: &Value, schema: &Value, value: &Value) -> Option<String> {
    if !describes(schema, value) {
        return Some(String::new());
    }
    if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
        let target = root.pointer(target.trim_start_matches('#'))?;
        return undefined(root, target, value);
    }
    if let Some(any) = ["anyOf", "oneOf"]
        .iter()
        .find_map(|k| schema.get(k)?.as_array())
    {
        // Reading already refused a value that fits no alternative.
        // The alternative that fits best says what is wrong.
        let mut found: Option<String> = None;
        for s in any {
            match undefined(root, s, value) {
                None if value.is_object() && !describes_object(root, s) => {}
                None => return None,
                Some(at) if found.as_ref().is_none_or(|f| f.len() < at.len()) => found = Some(at),
                Some(_) => {}
            }
        }
        return found;
    }
    match value {
        Value::Object(fields) => {
            let known = schema.get("properties").and_then(Value::as_object);
            let others = schema.get("additionalProperties").filter(|s| **s != false);
            fields.iter().find_map(|(k, v)| {
                match (known.and_then(|p| p.get(k)), others, known) {
                    (Some(s), _, _) | (None, Some(s), _) => undefined(root, s, v),
                    (None, None, Some(_)) => Some(String::new()),
                    // Free-form.
                    (None, None, None) => None,
                }
                .map(|rest| format!(".{k}{rest}"))
            })
        }
        Value::Array(items) => {
            let one = schema.get("items");
            let each = schema.get("prefixItems").and_then(Value::as_array);
            items.iter().enumerate().find_map(|(i, v)| {
                let s = each.and_then(|e| e.get(i)).or(one)?;
                undefined(root, s, v).map(|rest| format!("[{i}]{rest}"))
            })
        }
        _ => None,
    }
}

/// Whether `value` is of a type and, for a listed value, one of those the
/// schema gives. Reading is more lenient: it takes a struct written as an
/// array of its fields, and old names of a value, which the digest, being
/// computed over what was read, does not tell from the usual form.
fn describes(schema: &Value, value: &Value) -> bool {
    let is = |t: &Value| match t.as_str().unwrap_or_default() {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" | "number" => value.is_number(),
        "null" => value.is_null(),
        _ => true,
    };
    let typed = match schema.get("type") {
        Some(Value::Array(types)) => types.iter().any(is),
        Some(t) => is(t),
        None => true,
    };
    typed
        && schema.get("const").is_none_or(|c| c == value)
        && schema
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|e| e.contains(value))
}

/// Whether the schema is one an object can match.
fn describes_object(root: &Value, schema: &Value) -> bool {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(t) => root
            .pointer(t.trim_start_matches('#'))
            .is_some_and(|s| describes_object(root, s)),
        None => {
            schema.is_boolean()
                || schema.get("properties").is_some()
                || schema.get("type").is_none_or(|t| {
                    t == "object" || t.as_array().is_some_and(|a| a.contains(&"object".into()))
                }) && schema.get("const").is_none()
                    && schema.get("enum").is_none()
        }
    }
}

/// Reads a decision record or an approval, refusing a field its digest or
/// signature would not cover ([`unknown_field`]).
pub fn read_signed<T: serde::de::DeserializeOwned>(
    artifact: &str,
    bytes: &[u8],
) -> anyhow::Result<T> {
    let typed = serde_json::from_slice(bytes)?;
    if let Some(why) = unsigned_part(artifact, std::str::from_utf8(bytes)?)? {
        anyhow::bail!("{why}");
    }
    Ok(typed)
}

/// What in the JSON text of an artifact its digest does not cover, if
/// anything: a field given twice, of which only the last was read, or an
/// [`unknown_field`].
pub fn unsigned_part(artifact: &str, text: &str) -> anyhow::Result<Option<String>> {
    if let Some(key) = repeated_key(text) {
        return Ok(Some(format!(
            "it has the field `{key}` twice, and its digest covers only one of them"
        )));
    }
    Ok(unknown_field(artifact, &serde_json::from_str(text)?).map(|f| uncovered(&f)))
}

/// Reads the JSON that another tool wrote. An object that has a name twice is
/// refused: only the last would be read, and `"failures": []` behind the
/// failures made a pass of them (1.0.0-rc.12). No tool writes such a file.
pub(crate) fn foreign_json(bytes: &[u8]) -> anyhow::Result<Value> {
    let value = serde_json::from_slice(bytes)?;
    if let Some(key) = std::str::from_utf8(bytes).ok().and_then(repeated_key) {
        anyhow::bail!(
            "an object in it has the field {key:?} twice, and which of them counts is not known: have the tool write the file again"
        );
    }
    Ok(value)
}

/// The first name that an object in the JSON `text` has twice.
pub(crate) fn repeated_key(text: &str) -> Option<String> {
    use serde::de::{DeserializeSeed, Error, MapAccess, SeqAccess, Visitor};
    struct Walk<'a>(&'a mut Option<String>);
    impl<'de> DeserializeSeed<'de> for Walk<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for Walk<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON")
        }
        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }
        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            Ok(())
        }
        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            Ok(())
        }
        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            Ok(())
        }
        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            Ok(())
        }
        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
            while a.next_element_seed(Walk(self.0))?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
            let mut seen = std::collections::HashSet::new();
            while let Some(key) = a.next_key::<String>()? {
                if seen.contains(&key) {
                    *self.0 = Some(key);
                    return Err(A::Error::custom("a repeated key"));
                }
                seen.insert(key);
                a.next_value_seed(Walk(self.0))?;
            }
            Ok(())
        }
    }
    let mut found = None;
    let _ = Walk(&mut found).deserialize(&mut serde_json::Deserializer::from_str(text));
    found
}

/// What is said of an artifact with an [`unknown_field`].
fn uncovered(field: &str) -> String {
    format!(
        "it has the field `{field}`, which its format does not define, or not in that form, and its digest does not cover"
    )
}

/// The schema files as they should be committed: (file name, pretty JSON
/// with a trailing newline).
pub fn rendered() -> Vec<(String, String)> {
    artifacts()
        .iter()
        .map(|a| {
            let text = serde_json::to_string_pretty(&a.schema()).expect("schema serialises");
            (a.file_name(), text + "\n")
        })
        .collect()
}

/// Writes every schema into `dir`, or with `check` writes nothing and
/// returns the files that differ from what would be written (or are
/// missing). An extra `*.schema.json` file in `dir` (an artifact this
/// release no longer publishes) is an error either way: it is never
/// deleted for you, and `--check` must not pass while it is there.
pub fn write_all(dir: &std::path::Path, check: bool) -> anyhow::Result<Vec<String>> {
    let mut stale = Vec::new();
    let want = rendered();
    let mut extra: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".schema.json") && !want.iter().any(|(w, _)| w == n))
                .collect()
        })
        .unwrap_or_default();
    if !extra.is_empty() {
        extra.sort();
        anyhow::bail!(
            "{} holds schemas this release does not publish: {}. Remove them (and record the removal in CHANGELOG.md) if the artifact is really gone.",
            dir.display(),
            extra.join(", ")
        );
    }
    if !check {
        std::fs::create_dir_all(dir)?;
    }
    for (name, text) in &want {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            if !check {
                crate::output::write_file(&path, text)?;
            }
            stale.push(name.clone());
        }
    }
    stale.sort();
    Ok(stale)
}
