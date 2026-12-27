//! Organisation policy layers (v0.32): org → team → repo.
//!
//! An organisation publishes a base policy, teams and repositories add to
//! it, and each layer may only make the policy stricter. [`merge`] combines
//! a base with an override and refuses any change that loosens the base:
//!
//! - every base rule stays; a rule with the same id may only tighten:
//!   a higher `min`, a lower `max`, higher `min_confidence`, `min_n`,
//!   `min_trials`, `min_checks`, `min_agreement` and `min_level`, a narrower
//!   `kinds` list, and the same `checks`, `metric` and `subject`;
//! - new rules may be added;
//! - a `min_confidence` below 80% may not be stated in a rule whose base is
//!   silent, nor in a new rule about checks that only
//!   `require_all_checks_pass` asks for: a strict gate leaves an interval
//!   below 80% unresolved unless a rule says that it is enough (1.0.0-rc.9
//!   audit). Where a base rule is about the same checks, that rule still asks
//!   for its own;
//! - where the gate is strict, by a layer or by its flag, nor may a
//!   `min_level` below `tested`, which it then asks of every requirement
//!   unless a rule says that less is enough (1.0.0-rc.11). Without it nothing
//!   is asked, and a level that is stated only adds to that. The
//!   verdict of a verification rests on its requirements, so a base that asks
//!   for that one asks for them;
//! - `on_inconclusive` may go from `escalate` to `block`, not back;
//!   `require_all_checks_pass`, `require_signed_evidence` and `strict` may
//!   be turned on, not off; `multiplicity` may only get stronger (none → by → holm)
//!   and `family_alpha` only lower; `subjects` may only narrow;
//! - protected paths may be added, not removed, and `accept_v1_approvals`
//!   may be turned off, not on.
//!
//! Layers are signed: each file carries an attestation for the purpose
//! `policy-layer`, checked against the key of the layer above's owner, so a
//! repository cannot swap the organisation's base. The merged policy's
//! digest is what a decision records.

use super::evidence::{EvidenceKind, SubjectKind};
use super::policy::{
    DEFAULT_MIN_CALIBRATION, LOW_CONFIDENCE, Multiplicity, OnInconclusive, Policy, Rule,
    SEEN_TO_RUN, VERIFICATION,
};
use anyhow::{Result, bail};
use globset::Glob;

pub const PURPOSE: &str = "policy-layer";

fn strength(m: Multiplicity) -> u8 {
    match m {
        Multiplicity::None => 0,
        Multiplicity::By => 1,
        Multiplicity::Holm => 2,
    }
}

/// Every way `over` loosens `base`, one line each. Only what a layer
/// states can loosen: rules with a base rule's id, and a `subjects` list
/// that admits a kind the base does not. Everything else in `[policy]` and
/// `[protect]` is combined strictest-wins by [`merge`], because a layer
/// that leaves a field out gets the loosest default.
pub fn loosenings(base: &Policy, over: &Policy) -> Vec<String> {
    loosenings_of(base, over, base.policy.strict || over.policy.strict)
}

/// [`loosenings`] for a gate that is strict or not, whatever the two say.
fn loosenings_of(base: &Policy, over: &Policy, strict: bool) -> Vec<String> {
    let mut out = Vec::new();
    if !base.policy.subjects.is_empty() {
        for s in &over.policy.subjects {
            if !base.policy.subjects.contains(s) {
                out.push(format!("subjects: adds {}", s.label()));
            }
        }
    }
    for or in &over.rules {
        if let Some(br) = base.rules.iter().find(|r| r.id == or.id) {
            rule_loosenings(br, or, &mut out);
        }
        if let Some(level) = or.min_confidence.filter(|l| *l < LOW_CONFIDENCE)
            && base_expects_more(base, or, |r| r.min_confidence.is_none(), false)
        {
            out.push(format!(
                "rule {}: min_confidence {level} accepts intervals below {}%, which the base does not say it does (state {LOW_CONFIDENCE} or more, or have the base state the level)",
                or.id,
                LOW_CONFIDENCE * 100.0
            ));
        }
        let software = |r: &Rule| r.subject.is_none_or(|s| s == SubjectKind::Software);
        let whole = |r: &Rule| software(r) && all_match(&r.checks, VERIFICATION);
        if let Some(level) = or
            .min_level
            .filter(|l| strict && *l < SEEN_TO_RUN && software(or))
            && base_expects_more(
                base,
                or,
                |r| r.min_level.is_none(),
                base.rules.iter().any(whole),
            )
        {
            out.push(format!(
                "rule {}: min_level {} accepts requirements whose tests were not seen to run, which the base does not say it does (state {} or more, or have the base state the level)",
                or.id,
                level.label(),
                SEEN_TO_RUN.label()
            ));
        }
    }
    out
}

/// Whether `rule` of a layer, which states less than a strict gate asks for by
/// itself, gives up what `base` asks of the same checks by saying nothing: a
/// rule is `silent`, or, where no rule is about them, they are `asked` for.
fn base_expects_more(
    base: &Policy,
    rule: &Rule,
    silent: impl Fn(&Rule) -> bool,
    asked: bool,
) -> bool {
    match base.rules.iter().find(|b| b.id == rule.id) {
        // A stated one is compared with the rest of the rule.
        Some(b) => silent(b),
        // The rules of the base stay, and one about the same checks still
        // asks for what it states, or for what a strict gate does. Without
        // one, the checks are looked at if all are.
        None => {
            (base.policy.require_all_checks_pass || asked)
                && !base.rules.iter().any(|b| {
                    all_match(&b.checks, &rule.checks)
                        && b.subject.is_none_or(|s| Some(s) == rule.subject)
                        && (b.metric.is_none() || b.metric == rule.metric)
                })
        }
    }
}

/// Whether every check that `inner` matches is one that `outer` does; `false`
/// also where that would take more than a look.
fn all_match(outer: &str, inner: &str) -> bool {
    let plain = |p: &str| !p.contains(['*', '?', '[', ']', '{', '}', '\\']);
    outer == inner
        || (plain(inner) && Glob::new(outer).is_ok_and(|g| g.compile_matcher().is_match(inner)))
        || outer
            .strip_suffix('*')
            .is_some_and(|start| plain(start) && inner.starts_with(start))
}

fn rule_loosenings(b: &Rule, o: &Rule, out: &mut Vec<String>) {
    let id = &b.id;
    // For a judgment by a model, leaving a field out is the strictest
    // setting, not the loosest: without `min_agreement` no such judgment
    // counts, and without `min_n` its calibration needs 30 items. Stating
    // either can therefore loosen (1.0.0-rc.2 audit).
    let judges = o.kinds.is_empty() || o.kinds.contains(&EvidenceKind::Judgment);
    if judges && b.min_agreement.is_none() && o.min_agreement.is_some() {
        out.push(format!(
            "rule {id}: min_agreement added, which admits model judgments the base refuses (leave `judgment` out of `kinds`, or add a rule of your own)"
        ));
    }
    if judges
        && o.min_agreement.is_some()
        && b.min_n.is_none()
        && let Some(n) = o.min_n.filter(|n| *n < DEFAULT_MIN_CALIBRATION)
    {
        out.push(format!(
            "rule {id}: min_n {DEFAULT_MIN_CALIBRATION} (the calibration floor for model judgments when unset) → {n}"
        ));
    }
    if b.checks != o.checks {
        out.push(format!("rule {id}: checks {:?} → {:?}", b.checks, o.checks));
    }
    if b.metric != o.metric {
        out.push(format!("rule {id}: metric {:?} → {:?}", b.metric, o.metric));
    }
    if b.subject != o.subject {
        out.push(format!("rule {id}: subject changed"));
    }
    // (name, base, override, higher is stricter)
    let floats = [
        ("min", b.min, o.min, true),
        ("max", b.max, o.max, false),
        ("min_confidence", b.min_confidence, o.min_confidence, true),
        ("min_agreement", b.min_agreement, o.min_agreement, true),
    ];
    for (name, bv, ov, up) in floats {
        match (bv, ov) {
            (Some(_), None) => out.push(format!("rule {id}: {name} removed")),
            (Some(x), Some(y)) if (up && y < x) || (!up && y > x) => {
                out.push(format!("rule {id}: {name} {x} → {y}"));
            }
            _ => {}
        }
    }
    let counts = [
        ("min_n", b.min_n, o.min_n),
        ("min_trials", b.min_trials, o.min_trials),
        ("min_checks", Some(b.min_checks), Some(o.min_checks)),
    ];
    for (name, bv, ov) in counts {
        match (bv, ov) {
            (Some(_), None) => out.push(format!("rule {id}: {name} removed")),
            (Some(x), Some(y)) if y < x => out.push(format!("rule {id}: {name} {x} → {y}")),
            _ => {}
        }
    }
    match (b.min_level, o.min_level) {
        (Some(_), None) => out.push(format!("rule {id}: min_level removed")),
        (Some(x), Some(y)) if y < x => {
            out.push(format!(
                "rule {id}: min_level {} → {}",
                x.label(),
                y.label()
            ));
        }
        _ => {}
    }
    if !b.kinds.is_empty() {
        if o.kinds.is_empty() {
            out.push(format!("rule {id}: kinds dropped (any kind)"));
        }
        for k in &o.kinds {
            if !b.kinds.contains(k) {
                out.push(format!("rule {id}: kinds adds {}", k.label()));
            }
        }
    }
}

/// The base tightened by the override, or an error listing every
/// loosening:
/// - rules: base rules, each replaced by the override's rule of the same
///   id (checked to be at least as strict), then the override's new rules;
/// - `[policy]`: the override's name and version; the stricter of each
///   setting (block over escalate, either `require_*` flag or `strict`, the stronger
///   multiplicity, the lower family alpha, the narrower subject list);
/// - `[protect]`: the union of protected paths; v1 approvals only if both
///   layers accept them.
pub fn merge(base: &Policy, over: &Policy) -> Result<Policy> {
    merge_for(base, over, base.policy.strict || over.policy.strict)
}

fn merge_for(base: &Policy, over: &Policy, strict: bool) -> Result<Policy> {
    let bad = loosenings_of(base, over, strict);
    if !bad.is_empty() {
        bail!(
            "policy `{}` loosens `{}`:\n  - {}",
            over.policy.name,
            base.policy.name,
            bad.join("\n  - ")
        );
    }
    let (b, o) = (&base.policy, &over.policy);
    let mut m = over.clone();
    m.policy.on_inconclusive = if b.on_inconclusive == OnInconclusive::Block
        || o.on_inconclusive == OnInconclusive::Block
    {
        OnInconclusive::Block
    } else {
        OnInconclusive::Escalate
    };
    m.policy.require_all_checks_pass = b.require_all_checks_pass || o.require_all_checks_pass;
    m.policy.require_signed_evidence = b.require_signed_evidence || o.require_signed_evidence;
    m.policy.strict = b.strict || o.strict;
    if m.policy.strict {
        // The merged policy uses a version 2 setting, whatever the
        // repository's layer states.
        m.policy.schema_version = Some(super::policy::POLICY_SCHEMA_VERSION.into());
    }
    m.policy.multiplicity = if strength(b.multiplicity) >= strength(o.multiplicity) {
        b.multiplicity
    } else {
        o.multiplicity
    };
    // An unset family alpha is the default 0.05, not "no bound": compare
    // effective levels, or a layer could raise the org's alpha by stating
    // a value the org left at its default.
    let effective = |p: &crate::accept::policy::PolicyMeta| {
        (p.multiplicity != Multiplicity::None).then(|| p.family_alpha.unwrap_or(0.05))
    };
    m.policy.family_alpha = match (effective(b), effective(o)) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    };
    if m.policy.multiplicity == Multiplicity::None {
        m.policy.family_alpha = None;
    }
    m.policy.correcting_rules = b.correcting_rules.clone().or_else(|| {
        (b.require_all_checks_pass && b.multiplicity != Multiplicity::None)
            .then(|| base.rules.iter().map(|r| r.id.clone()).collect())
    });
    m.policy.correcting_for = b.correcting_for.clone();
    if b.multiplicity != Multiplicity::None {
        let of_base = || base.rules.iter().map(|r| r.id.clone()).collect();
        for r in base.rules.iter().filter(|r| r.metric.is_none()) {
            let known = m.policy.correcting_for.entry(r.id.clone());
            known.or_insert_with(of_base);
        }
    }
    if o.subjects.is_empty() {
        m.policy.subjects = b.subjects.clone();
    }
    let mut rules: Vec<Rule> = base
        .rules
        .iter()
        .map(|br| {
            over.rules
                .iter()
                .find(|r| r.id == br.id)
                .cloned()
                .unwrap_or_else(|| br.clone())
        })
        .collect();
    for r in &over.rules {
        if !base.rules.iter().any(|b| b.id == r.id) {
            rules.push(r.clone());
        }
    }
    m.rules = rules;
    let mut paths = base.protect.paths.clone();
    for p in &over.protect.paths {
        if !paths.contains(p) {
            paths.push(p.clone());
        }
    }
    m.protect.paths = paths;
    m.protect.accept_v1_approvals =
        base.protect.accept_v1_approvals && over.protect.accept_v1_approvals;
    Ok(m)
}

/// Merges layers in order (org first), each checked against the result of
/// the ones above it.
pub fn merge_all(layers: &[Policy]) -> Result<Policy> {
    merge_all_for(layers, false)
}

/// [`merge_all`] for a gate that is strict by its flag, or by any layer.
pub fn merge_all_for(layers: &[Policy], strict: bool) -> Result<Policy> {
    let strict = strict || layers.iter().any(|l| l.policy.strict);
    let Some((first, rest)) = layers.split_first() else {
        bail!("no policy layers");
    };
    let mut acc = first.clone();
    for l in rest {
        acc = merge_for(&acc, l, strict)?;
    }
    Ok(acc)
}

/// One base layer as a decision records it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LayerRef {
    pub name: String,
    pub path: String,
    pub digest: String,
    pub key_id: String,
    /// The layer's `serial`, when it states one (v0.33).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<u64>,
}

/// Which key signs which layer, and the oldest serial accepted (v0.33).
#[derive(Debug, Default)]
pub struct LayerTrust<'a> {
    /// Key for a layer with no key of its own.
    pub default_key: Option<&'a std::path::Path>,
    /// Key per layer name (`--layer-key-for NAME=PATH`).
    pub named: &'a [(String, std::path::PathBuf)],
    /// When given, each layer's key must hold the role `layer:<name>`.
    pub keyring: Option<&'a super::keys::Keyring>,
    /// Lowest serial accepted per layer name (`--min-layer-version`). Each
    /// name must match a layer. A layer with a floor must state a serial.
    pub min_serial: std::collections::BTreeMap<String, u64>,
    /// Highest serial seen per (layer name, layer key id), from the log.
    pub logged_serial: std::collections::BTreeMap<(String, String), u64>,
    /// Whether the gate is strict by its flag, whatever the layers say.
    pub strict: bool,
}

fn refuse_below(name: &str, serial: Option<u64>, floor: u64) -> Result<()> {
    match serial {
        None => {
            bail!("policy layer `{name}` states no serial, but serial {floor} or later is required")
        }
        Some(s) if s < floor => bail!(
            "policy layer `{name}` is serial {s}, older than {floor}: refusing a rolled-back layer"
        ),
        _ => Ok(()),
    }
}

/// Refuses `layers` if one is older than the log's highest `serials` for it
/// ([`super::translog::layer_serials`]).
#[doc(hidden)]
pub fn refuse_older(
    layers: &[LayerRef],
    serials: &std::collections::BTreeMap<(String, String), u64>,
) -> Result<()> {
    for l in layers {
        if let Some(floor) = serials.get(&(l.name.clone(), l.key_id.to_ascii_lowercase())) {
            refuse_below(&l.name, l.serial, *floor)?;
        }
    }
    Ok(())
}

/// Loads base layers (outermost first), each with its attestation
/// (`<file>.att.json`, purpose [`PURPOSE`]) checked against `key`, and
/// merges `repo` under them.
pub fn resolve(
    bases: &[std::path::PathBuf],
    key: &std::path::Path,
    repo: &Policy,
) -> Result<(Policy, Vec<LayerRef>)> {
    resolve_with(
        bases,
        &LayerTrust {
            default_key: Some(key),
            ..LayerTrust::default()
        },
        repo,
    )
}

/// [`resolve`] with a key per layer, keyring roles and rollback floors.
/// The layer's stated name only selects which key must have signed it, so
/// a file that claims another layer's name needs that layer's key.
pub fn resolve_with(
    bases: &[std::path::PathBuf],
    trust: &LayerTrust,
    repo: &Policy,
) -> Result<(Policy, Vec<LayerRef>)> {
    use anyhow::Context;
    let mut layers = Vec::new();
    let mut refs: Vec<LayerRef> = Vec::new();
    for b in bases {
        let mut att_path = b.as_os_str().to_owned();
        att_path.push(".att.json");
        let att_path = std::path::PathBuf::from(att_path);
        let att = super::attest::load(&att_path).with_context(|| {
            format!(
                "base policy {} has no attestation {} (sign it with `attest sign --purpose {PURPOSE}`)",
                b.display(),
                att_path.display()
            )
        })?;
        let lp = Policy::load(b)?;
        let name = lp.policy.policy.name.clone();
        if refs.iter().any(|r| r.name == name) {
            bail!(
                "two base policies are named `{name}` ({}): each layer needs its own name",
                b.display()
            );
        }
        let key = trust
            .named
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, k)| k.as_path())
            .or(trust.default_key)
            .with_context(|| {
                format!(
                    "no key for policy layer `{name}` ({}): give --layer-key-for {name}=<public key>",
                    b.display()
                )
            })?;
        if let Some(ring) = trust.keyring {
            ring.check_file(key, &format!("layer:{name}"))?;
        }
        super::attest::require(&att, b, PURPOSE, key)?;
        let serial = lp.policy.policy.serial;
        let logged = trust
            .logged_serial
            .get(&(name.clone(), att.key_id.to_ascii_lowercase()))
            .copied();
        let floor = match (trust.min_serial.get(&name).copied(), logged) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(floor) = floor {
            refuse_below(&name, serial, floor)?;
        }
        refs.push(LayerRef {
            name,
            path: lp.path.clone(),
            digest: lp.digest.clone(),
            key_id: att.key_id.clone(),
            serial,
        });
        layers.push(lp.policy);
    }
    // A key or floor named for a layer that is not there means the layer
    // was dropped or replaced: refuse rather than ignore it.
    for (n, _) in trust.named {
        if !refs.iter().any(|r| &r.name == n) {
            bail!("--layer-key-for names layer `{n}`, but no base policy is named `{n}`");
        }
    }
    for n in trust.min_serial.keys() {
        if !refs.iter().any(|r| &r.name == n) {
            bail!("--min-layer-version names layer `{n}`, but no base policy is named `{n}`");
        }
    }
    layers.push(repo.clone());
    Ok((merge_all_for(&layers, trust.strict)?, refs))
}
