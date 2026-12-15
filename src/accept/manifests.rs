//! Static checks of deployment manifests: Kubernetes objects and Terraform
//! plans, both read as JSON.
//!
//! Input is what the tools themselves print: `kubectl get … -o json`,
//! `kubectl apply --dry-run=client -o json`, `helm template … | kubectl
//! … -o json`, or `terraform show -json plan.out`. YAML is not read; convert
//! it with the tool that owns it so the bytes checked are the bytes applied.
//!
//! Kubernetes: every workload (Pod, Deployment, StatefulSet, DaemonSet,
//! ReplicaSet, ReplicationController, Job, CronJob) gets one check per rule,
//! `k8s.<Kind>.<namespace>.<name>.<rule>`, which fails when any container or
//! init container breaks the rule. The rules follow the Kubernetes Pod
//! Security Standards "restricted" profile where it has an opinion, plus
//! resource limits and image pinning.
//!
//! Terraform: `terraform.changes` counts creates, updates, deletes and
//! replacements as an `info` check that policy rules can bound (`metric =
//! "deletes"`, `max = 0`). Firewall resources whose planned state admits
//! ingress from anywhere (`0.0.0.0/0`, `::/0`, `*`, `Internet`) fail
//! `terraform.ingress.<address>` unless every opened port is in the allowed
//! list.
//!
//! All of this is `static` evidence: it describes what the manifest asks for,
//! not what the cluster or cloud did with it.
//!
//! Drift (v0.31) is `observed`: with `--live`, every object of a Kubernetes
//! manifest is looked up in a live dump (`kubectl get … -o json`) by kind,
//! namespace and name, and every top-level field it sets (`spec`, `data`,
//! `rules`, `subjects`, `roleRef`, `webhooks`, …; `stringData` as the
//! base64 `data` the server stores) and its labels must appear in the live
//! object as written; lists must have the same length (`k8s.drift.<Kind>.<namespace>.<name>`).
//! Fields the API server adds are not drift; a missing object is. A
//! Terraform plan's own `resource_drift` (what `terraform plan` found
//! changed outside Terraform during refresh) becomes `terraform.drift`.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// Rule ids, in the order they are reported.
pub const K8S_RULES: &[&str] = &[
    "run_as_non_root",
    "privileged",
    "privilege_escalation",
    "read_only_root_fs",
    "resource_limits",
    "image_pinned",
    "host_namespaces",
    "capabilities",
];

#[derive(Debug, Clone, Default)]
pub struct ManifestOptions {
    /// Rules reported as `info` instead of judged (a documented exception).
    pub skip: BTreeSet<String>,
    /// Fail images pinned by tag only; by default a tag other than
    /// `latest` passes with a note that tags are mutable.
    pub require_digest: bool,
    /// Ports that may be open to the internet (e.g. 443 on a load balancer).
    pub allow_open_ports: BTreeSet<u16>,
}

pub enum Manifest {
    Kubernetes(Value),
    TerraformPlan(Value),
}

/// Reads a JSON manifest and decides what it is.
pub fn load(path: &Path) -> Result<(Manifest, String)> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let v: Value = serde_json::from_slice(&raw).with_context(|| {
        format!(
            "{} is not JSON (convert YAML with `kubectl … -o json` or `terraform show -json`)",
            path.display()
        )
    })?;
    let digest = sha256_hex(&raw);
    if v.get("resource_changes").is_some()
        || v.get("format_version").is_some() && v.get("planned_values").is_some()
    {
        return Ok((Manifest::TerraformPlan(v), digest));
    }
    if v.get("kind").and_then(Value::as_str).is_some() {
        return Ok((Manifest::Kubernetes(v), digest));
    }
    bail!(
        "{} is neither a Kubernetes object (no `kind`) nor a Terraform plan (no `resource_changes`)",
        path.display()
    )
}

// ---------------------------------------------------------------------------
// Kubernetes
// ---------------------------------------------------------------------------

fn flatten(v: &Value, out: &mut Vec<Value>) {
    match v.get("items").and_then(Value::as_array) {
        Some(items)
            if v.get("kind")
                .and_then(Value::as_str)
                .is_some_and(|k| k.ends_with("List")) =>
        {
            for i in items {
                flatten(i, out);
            }
        }
        _ => out.push(v.clone()),
    }
}

/// The pod spec of a workload object, or None for other kinds.
fn pod_spec(obj: &Value) -> Option<&Value> {
    let kind = obj.get("kind")?.as_str()?;
    match kind {
        "Pod" => obj.get("spec"),
        "Deployment"
        | "StatefulSet"
        | "DaemonSet"
        | "ReplicaSet"
        | "ReplicationController"
        | "Job" => obj.pointer("/spec/template/spec"),
        "CronJob" => obj.pointer("/spec/jobTemplate/spec/template/spec"),
        _ => None,
    }
}

fn truthy(v: Option<&Value>) -> Option<bool> {
    v.and_then(Value::as_bool)
}

struct Finding {
    fail: Vec<String>,
    note: Vec<String>,
}

fn container_rule(rule: &str, pod: &Value, c: &Value, opts: &ManifestOptions, f: &mut Finding) {
    let name = c.get("name").and_then(Value::as_str).unwrap_or("?");
    let sc = c.get("securityContext");
    let psc = pod.get("securityContext");
    let csc = |k: &str| sc.and_then(|s| s.get(k));
    match rule {
        "run_as_non_root" => {
            let user = csc("runAsUser")
                .or_else(|| psc.and_then(|s| s.get("runAsUser")))
                .and_then(Value::as_i64);
            let non_root = truthy(csc("runAsNonRoot"))
                .or_else(|| truthy(psc.and_then(|s| s.get("runAsNonRoot"))));
            if user == Some(0) {
                f.fail.push(format!("{name}: runAsUser is 0"));
            } else if non_root != Some(true) && user.is_none() {
                f.fail.push(format!(
                    "{name}: runAsNonRoot is not true and no runAsUser is set"
                ));
            }
        }
        "privileged" => {
            if truthy(csc("privileged")) == Some(true) {
                f.fail.push(format!("{name}: privileged"));
            }
        }
        "privilege_escalation" => {
            if truthy(csc("allowPrivilegeEscalation")) != Some(false) {
                f.fail.push(format!(
                    "{name}: allowPrivilegeEscalation is not false (it defaults to true)"
                ));
            }
        }
        "read_only_root_fs" => {
            if truthy(csc("readOnlyRootFilesystem")) != Some(true) {
                f.fail
                    .push(format!("{name}: readOnlyRootFilesystem is not true"));
            }
        }
        "resource_limits" => {
            let lim = c.pointer("/resources/limits");
            for r in ["cpu", "memory"] {
                if lim.and_then(|l| l.get(r)).is_none() {
                    f.fail.push(format!("{name}: no {r} limit"));
                }
            }
        }
        "image_pinned" => {
            let image = c.get("image").and_then(Value::as_str).unwrap_or("");
            match image_pin(image) {
                Pin::Digest => {}
                Pin::Tag(t) if !opts.require_digest => f.note.push(format!(
                    "{name}: {image} is pinned by tag `{t}`; tags can be moved, a digest cannot"
                )),
                Pin::Tag(_) => f
                    .fail
                    .push(format!("{name}: {image} is not pinned by digest")),
                Pin::Latest => f.fail.push(format!("{name}: {image} uses `latest`")),
                Pin::None => f
                    .fail
                    .push(format!("{name}: {image:?} has no tag or digest")),
            }
        }
        "capabilities" => {
            let drop: Vec<&str> = c
                .pointer("/securityContext/capabilities/drop")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !drop.iter().any(|d| d.eq_ignore_ascii_case("ALL")) {
                f.fail
                    .push(format!("{name}: capabilities.drop does not include ALL"));
            }
            let add: Vec<&str> = c
                .pointer("/securityContext/capabilities/add")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            for a in add {
                let bare = a.trim_start_matches("CAP_");
                if !bare.eq_ignore_ascii_case("NET_BIND_SERVICE") {
                    f.fail.push(format!("{name}: adds capability {a}"));
                }
            }
        }
        _ => {}
    }
}

enum Pin {
    Digest,
    Tag(String),
    Latest,
    None,
}

fn image_pin(image: &str) -> Pin {
    if image.contains("@sha256:") {
        return Pin::Digest;
    }
    // The tag follows the last ':' after the last '/', so a registry port
    // (`registry:5000/app`) is not mistaken for one.
    let last = image.rsplit('/').next().unwrap_or(image);
    match last.rsplit_once(':') {
        Some((_, "latest")) => Pin::Latest,
        Some((_, t)) if !t.is_empty() => Pin::Tag(t.to_string()),
        _ => Pin::None,
    }
}

pub fn check_kubernetes(root: &Value, opts: &ManifestOptions) -> Vec<Check> {
    let mut objs = Vec::new();
    flatten(root, &mut objs);
    let mut checks = Vec::new();
    let mut workloads = 0usize;
    let mut others = 0usize;
    for obj in &objs {
        let Some(pod) = pod_spec(obj) else {
            others += 1;
            continue;
        };
        workloads += 1;
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("?");
        let ns = obj
            .pointer("/metadata/namespace")
            .and_then(Value::as_str)
            .unwrap_or("default");
        let name = obj
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .unwrap_or("?");
        let containers: Vec<&Value> = ["containers", "initContainers", "ephemeralContainers"]
            .iter()
            .filter_map(|k| pod.get(*k).and_then(Value::as_array))
            .flatten()
            .collect();
        for rule in K8S_RULES {
            let id = format!("k8s.{kind}.{ns}.{name}.{rule}");
            let title = format!("{kind} {ns}/{name}: {}", rule.replace('_', " "));
            let mut c = Check::new(id, title, EvidenceKind::Static)
                .attr("rule", *rule)
                .measure("containers", containers.len() as f64);
            if opts.skip.contains(*rule) {
                checks.push(
                    c.verdict(CheckVerdict::Info)
                        .reason("rule skipped by --skip; not judged"),
                );
                continue;
            }
            let mut f = Finding {
                fail: Vec::new(),
                note: Vec::new(),
            };
            if *rule == "host_namespaces" {
                for k in ["hostNetwork", "hostPID", "hostIPC"] {
                    if truthy(pod.get(k)) == Some(true) {
                        f.fail.push(format!("pod sets {k}"));
                    }
                }
            } else {
                for ct in &containers {
                    container_rule(rule, pod, ct, opts, &mut f);
                }
            }
            if containers.is_empty() && *rule != "host_namespaces" {
                c = c
                    .verdict(CheckVerdict::Inconclusive)
                    .reason("the pod spec lists no containers");
            } else if f.fail.is_empty() {
                c = c.verdict(CheckVerdict::Pass);
            } else {
                c = c.verdict(CheckVerdict::Fail);
            }
            for r in f.fail.into_iter().chain(f.note) {
                c = c.reason(r);
            }
            checks.push(c);
        }
    }
    checks.push(
        Check::new(
            "k8s.summary",
            "Kubernetes objects read",
            EvidenceKind::Static,
        )
        .measure("workloads", workloads as f64)
        .measure("other_objects", others as f64),
    );
    checks
}

// ---------------------------------------------------------------------------
// Terraform
// ---------------------------------------------------------------------------

const ANYWHERE: &[&str] = &["0.0.0.0/0", "::/0", "*", "internet", "any"];

fn is_anywhere(s: &str) -> bool {
    ANYWHERE.iter().any(|a| s.eq_ignore_ascii_case(a))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// A port range opened to the internet; None means "all ports" or unknown.
type Ports = Option<(u32, u32)>;

fn range_from_str(s: &str) -> Ports {
    if s == "*" {
        return None;
    }
    match s.split_once('-') {
        Some((a, b)) => Some((a.trim().parse().ok()?, b.trim().parse().ok()?)),
        None => {
            let p = s.trim().parse().ok()?;
            Some((p, p))
        }
    }
}

fn range_from_nums(from: Option<&Value>, to: Option<&Value>, protocol: Option<&Value>) -> Ports {
    let proto = protocol.and_then(Value::as_str).unwrap_or("");
    if proto == "-1" || proto.eq_ignore_ascii_case("all") {
        return None;
    }
    let f = from.and_then(Value::as_i64)?;
    let t = to.and_then(Value::as_i64)?;
    if f <= 0 && (t <= 0 || t >= 65535) {
        return None;
    }
    Some((u32::try_from(f).ok()?, u32::try_from(t).ok()?))
}

struct OpenRule {
    source: String,
    ports: Ports,
}

/// Rules in a planned resource state that admit traffic from anywhere, or
/// None when the resource is not a firewall this checker knows.
fn open_ingress(rtype: &str, after: &Value) -> Option<Vec<OpenRule>> {
    let mut out = Vec::new();
    let mut aws_rule = |r: &Value| {
        let srcs: Vec<String> = strings(r.get("cidr_blocks"))
            .into_iter()
            .chain(strings(r.get("ipv6_cidr_blocks")))
            .chain(strings(r.get("cidr_ipv4")))
            .chain(strings(r.get("cidr_ipv6")))
            .collect();
        for s in srcs.into_iter().filter(|s| is_anywhere(s)) {
            out.push(OpenRule {
                source: s,
                ports: range_from_nums(
                    r.get("from_port"),
                    r.get("to_port"),
                    r.get("protocol").or_else(|| r.get("ip_protocol")),
                ),
            });
        }
    };
    match rtype {
        "aws_security_group" => {
            for r in after
                .get("ingress")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                aws_rule(r);
            }
        }
        "aws_security_group_rule" => {
            if after.get("type").and_then(Value::as_str) == Some("ingress") {
                aws_rule(after);
            }
        }
        "aws_vpc_security_group_ingress_rule" => aws_rule(after),
        "google_compute_firewall" => {
            let dir = after
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("INGRESS");
            if dir.eq_ignore_ascii_case("INGRESS") {
                let open: Vec<String> = strings(after.get("source_ranges"))
                    .into_iter()
                    .filter(|s| is_anywhere(s))
                    .collect();
                if !open.is_empty() {
                    let mut ranges = Vec::new();
                    for a in after
                        .get("allow")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let ports = strings(a.get("ports"));
                        if ports.is_empty() {
                            ranges.push(None);
                        }
                        ranges.extend(ports.iter().map(|p| range_from_str(p)));
                    }
                    for s in open {
                        for r in &ranges {
                            out.push(OpenRule {
                                source: s.clone(),
                                ports: *r,
                            });
                        }
                    }
                }
            }
        }
        "azurerm_network_security_rule" => {
            let inbound = after
                .get("direction")
                .and_then(Value::as_str)
                .is_some_and(|d| d.eq_ignore_ascii_case("Inbound"));
            let allow = after
                .get("access")
                .and_then(Value::as_str)
                .is_some_and(|d| d.eq_ignore_ascii_case("Allow"));
            if inbound && allow {
                let srcs: Vec<String> = strings(after.get("source_address_prefix"))
                    .into_iter()
                    .chain(strings(after.get("source_address_prefixes")))
                    .filter(|s| is_anywhere(s))
                    .collect();
                let mut ports: Vec<Ports> = strings(after.get("destination_port_range"))
                    .iter()
                    .chain(strings(after.get("destination_port_ranges")).iter())
                    .map(|p| range_from_str(p))
                    .collect();
                if ports.is_empty() {
                    ports.push(None);
                }
                for s in srcs {
                    for p in &ports {
                        out.push(OpenRule {
                            source: s.clone(),
                            ports: *p,
                        });
                    }
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

fn unknown_source(rtype: &str, unknown: &Value) -> bool {
    let keys: &[&str] = match rtype {
        "aws_security_group" => &["ingress"],
        "aws_security_group_rule" => &["cidr_blocks", "ipv6_cidr_blocks"],
        "aws_vpc_security_group_ingress_rule" => &["cidr_ipv4", "cidr_ipv6"],
        "google_compute_firewall" => &["source_ranges"],
        "azurerm_network_security_rule" => &["source_address_prefix", "source_address_prefixes"],
        _ => &[],
    };
    keys.iter().any(|k| match unknown.get(*k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Array(a)) => a.iter().any(|x| x != &Value::Bool(false)),
        Some(Value::Object(_)) => true,
        _ => false,
    })
}

pub fn check_terraform(plan: &Value, opts: &ManifestOptions) -> Vec<Check> {
    let mut checks = Vec::new();
    let (mut creates, mut updates, mut deletes, mut replaces) = (0usize, 0, 0, 0);
    let mut destroyed = Vec::new();
    let changes = plan
        .get("resource_changes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for rc in &changes {
        if rc.get("mode").and_then(Value::as_str) == Some("data") {
            continue;
        }
        let address = rc.get("address").and_then(Value::as_str).unwrap_or("?");
        let rtype = rc.get("type").and_then(Value::as_str).unwrap_or("");
        let actions = strings(rc.pointer("/change/actions"));
        let has = |a: &str| actions.iter().any(|x| x == a);
        if has("create") && has("delete") {
            replaces += 1;
            destroyed.push(format!("{address} is replaced"));
        } else if has("create") {
            creates += 1;
        } else if has("update") {
            updates += 1;
        } else if has("delete") {
            deletes += 1;
            destroyed.push(format!("{address} is destroyed"));
        }
        if !(has("create") || has("update")) {
            continue;
        }
        let Some(after) = rc.pointer("/change/after") else {
            continue;
        };
        let Some(open) = open_ingress(rtype, after) else {
            continue;
        };
        let mut c = Check::new(
            format!("terraform.ingress.{address}"),
            format!("{address}: no ingress open to the internet"),
            EvidenceKind::Static,
        )
        .attr("resource_type", rtype);
        let blocked: Vec<&OpenRule> = open
            .iter()
            .filter(|r| match r.ports {
                Some((a, b)) => !(a..=b)
                    .all(|p| u16::try_from(p).is_ok_and(|p| opts.allow_open_ports.contains(&p))),
                None => true,
            })
            .collect();
        let unknown = rc
            .pointer("/change/after_unknown")
            .is_some_and(|u| unknown_source(rtype, u));
        c = c.measure("open_rules", open.len() as f64);
        if !blocked.is_empty() {
            c = c.verdict(CheckVerdict::Fail);
            for r in blocked.iter().take(5) {
                c = c.reason(match r.ports {
                    Some((a, b)) if a == b => format!("port {a} is open to {}", r.source),
                    Some((a, b)) => format!("ports {a}-{b} are open to {}", r.source),
                    None => format!("all ports are open to {}", r.source),
                });
            }
        } else if unknown {
            c = c
                .verdict(CheckVerdict::Inconclusive)
                .reason("the source ranges are only known after apply");
        } else {
            c = c.verdict(CheckVerdict::Pass);
            if !open.is_empty() {
                c = c.reason(format!(
                    "{} rule(s) open to the internet, all on allowed ports",
                    open.len()
                ));
            }
        }
        checks.push(c);
    }
    let mut summary = Check::new(
        "terraform.changes",
        "Planned resource changes",
        EvidenceKind::Static,
    )
    .measure("creates", creates as f64)
    .measure("updates", updates as f64)
    .measure("deletes", deletes as f64)
    .measure("replacements", replaces as f64);
    for d in destroyed.iter().take(10) {
        summary = summary.reason(d.clone());
    }
    if destroyed.len() > 10 {
        summary = summary.reason(format!("… and {} more", destroyed.len() - 10));
    }
    if let Some(v) = plan.get("terraform_version").and_then(Value::as_str) {
        summary = summary.attr("terraform_version", v);
    }
    checks.push(summary);
    checks.extend(terraform_drift(plan));
    checks
}

fn object_key(obj: &Value) -> Option<(String, String, String)> {
    Some((
        obj.get("kind")?.as_str()?.to_string(),
        obj.pointer("/metadata/namespace")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string(),
        obj.pointer("/metadata/name")?.as_str()?.to_string(),
    ))
}

/// Paths where `want` is not contained in `have`: objects by key (extra
/// keys in `have` are allowed), arrays element by element with equal
/// length, scalars by value (numbers numerically).
fn subset_diffs(want: &Value, have: Option<&Value>, path: &str, out: &mut Vec<String>) {
    let Some(have) = have else {
        out.push(format!("{path}: missing"));
        return;
    };
    match (want, have) {
        (Value::Object(w), Value::Object(h)) => {
            for (k, v) in w {
                subset_diffs(v, h.get(k), &format!("{path}.{k}"), out);
            }
        }
        (Value::Array(w), Value::Array(h)) => {
            if w.len() != h.len() {
                out.push(format!(
                    "{path}: {} item(s) planned, {} live",
                    w.len(),
                    h.len()
                ));
                return;
            }
            for (i, (a, b)) in w.iter().zip(h).enumerate() {
                subset_diffs(a, Some(b), &format!("{path}[{i}]"), out);
            }
        }
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => {}
        (a, b) if a == b => {}
        (a, b) => out.push(format!("{path}: planned {a}, live {b}")),
    }
}

/// `observed` drift checks: each object of `planned` against `live`.
pub fn kubernetes_drift(planned: &Value, live: &Value) -> Vec<Check> {
    let mut want = Vec::new();
    flatten(planned, &mut want);
    let mut have = Vec::new();
    flatten(live, &mut have);
    let live_by_key: std::collections::BTreeMap<_, &Value> = have
        .iter()
        .filter_map(|o| Some((object_key(o)?, o)))
        .collect();
    let mut checks = Vec::new();
    let mut planned_keys = BTreeSet::new();
    for obj in &want {
        let Some(key) = object_key(obj) else { continue };
        planned_keys.insert(key.clone());
        let (kind, ns, name) = &key;
        let mut c = Check::new(
            format!("k8s.drift.{kind}.{ns}.{name}"),
            format!("Live {kind} {ns}/{name} matches the manifest"),
            EvidenceKind::Observed,
        );
        let Some(l) = live_by_key.get(&key) else {
            checks.push(
                c.verdict(CheckVerdict::Fail)
                    .reason("not found in the live state"),
            );
            continue;
        };
        let mut diffs = Vec::new();
        // Every top-level field the manifest sets: RBAC objects keep their
        // content in `rules`, `subjects` and `roleRef`, not in `spec`.
        let mut planned_fields = obj.as_object().cloned().unwrap_or_default();
        for skip in ["apiVersion", "kind", "metadata", "status"] {
            planned_fields.remove(skip);
        }
        // The API server stores a Secret's `stringData` base64-encoded in
        // `data` and never returns `stringData`.
        if let Some(Value::Object(sd)) = planned_fields.remove("stringData") {
            let data = planned_fields
                .entry("data")
                .or_insert_with(|| Value::Object(Default::default()));
            if let Value::Object(d) = data {
                for (k, v) in sd {
                    let text = v
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string());
                    d.insert(
                        k,
                        Value::from(crate::accept::attest::base64_encode(text.as_bytes())),
                    );
                }
            }
        }
        for (field, w) in &planned_fields {
            subset_diffs(w, l.get(field), field, &mut diffs);
        }
        if let Some(w) = obj.pointer("/metadata/labels") {
            subset_diffs(
                w,
                l.pointer("/metadata/labels"),
                "metadata.labels",
                &mut diffs,
            );
        }
        c = c.measure("differences", diffs.len() as f64);
        if diffs.is_empty() {
            c = c
                .verdict(CheckVerdict::Pass)
                .reason("every planned field is present in the live object as written");
        } else {
            for d in diffs.iter().take(5) {
                c = c.reason(d.clone());
            }
            if diffs.len() > 5 {
                c = c.reason(format!("… and {} more", diffs.len() - 5));
            }
            c = c.verdict(CheckVerdict::Fail);
        }
        checks.push(c);
    }
    let unmanaged: Vec<String> = live_by_key
        .keys()
        .filter(|k| !planned_keys.contains(*k))
        .map(|(k, n, m)| format!("{k} {n}/{m}"))
        .collect();
    let mut summary = Check::new(
        "k8s.drift",
        "Live state compared with the manifest",
        EvidenceKind::Observed,
    )
    .measure("planned_objects", planned_keys.len() as f64)
    .measure("live_objects", live_by_key.len() as f64)
    .measure("unmanaged_objects", unmanaged.len() as f64)
    .measure(
        "drifted_objects",
        checks
            .iter()
            .filter(|c| c.verdict == CheckVerdict::Fail)
            .count() as f64,
    )
    .verdict(if planned_keys.is_empty() {
        CheckVerdict::Inconclusive
    } else {
        CheckVerdict::Info
    });
    if planned_keys.is_empty() {
        summary = summary.reason("the manifest names no objects to compare");
    }
    if !unmanaged.is_empty() {
        summary = summary.reason(format!(
            "{} live object(s) are not in the manifest: {}",
            unmanaged.len(),
            unmanaged
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    checks.push(summary);
    checks
}

/// `terraform.drift` from a plan's `resource_drift`.
fn terraform_drift(plan: &Value) -> Option<Check> {
    let drift = plan.get("resource_drift")?.as_array()?;
    let addrs: Vec<String> = drift
        .iter()
        .filter(|d| {
            strings(d.pointer("/change/actions"))
                .iter()
                .any(|a| a != "no-op")
        })
        .filter_map(|d| d.get("address")?.as_str().map(str::to_string))
        .collect();
    let mut c = Check::new(
        "terraform.drift",
        "Resources changed outside Terraform (found during refresh)",
        EvidenceKind::Observed,
    )
    .measure("drifted", addrs.len() as f64);
    c = if addrs.is_empty() {
        c.verdict(CheckVerdict::Pass)
            .reason("refresh found no changes made outside Terraform")
    } else {
        for a in addrs.iter().take(10) {
            c = c.reason(format!("{a} changed outside Terraform"));
        }
        c.verdict(CheckVerdict::Fail)
    };
    Some(c)
}

/// Checks one manifest file against a live-state dump and returns an
/// acceptance report with the static checks and the drift checks.
pub fn check_with_live(
    path: &Path,
    live: &Path,
    name: Option<&str>,
    opts: &ManifestOptions,
) -> Result<AcceptanceReport> {
    let mut report = check(path, name, opts)?;
    let (m, _) = load(path)?;
    let Manifest::Kubernetes(planned) = m else {
        bail!(
            "--live compares Kubernetes objects; a Terraform plan carries its own drift (`resource_drift`)"
        );
    };
    let raw = std::fs::read(live).with_context(|| format!("Failed to read {}", live.display()))?;
    let live_v: Value = serde_json::from_slice(&raw)
        .with_context(|| format!("{} is not JSON (`kubectl get … -o json`)", live.display()))?;
    report.checks.extend(kubernetes_drift(&planned, &live_v));
    report.sources.push(SourceRef {
        kind: "kubernetes-live".into(),
        path: live.to_string_lossy().into_owned(),
        digest: format!("sha256:{}", sha256_hex(&raw)),
    });
    report.limitations.push(
        "Drift compares the fields the manifest sets; a field the manifest leaves out is not compared, and the live dump is as fresh as when it was taken".into(),
    );
    report.refresh_verdict();
    Ok(report)
}

/// Checks one manifest file and returns an acceptance report about it.
pub fn check(path: &Path, name: Option<&str>, opts: &ManifestOptions) -> Result<AcceptanceReport> {
    for s in &opts.skip {
        if !K8S_RULES.contains(&s.as_str()) {
            bail!("unknown rule {s:?}; rules are {}", K8S_RULES.join(", "));
        }
    }
    let (m, digest) = load(path)?;
    let default_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "manifest".into());
    let (checks, kind, limitations) = match &m {
        Manifest::Kubernetes(v) => (
            check_kubernetes(v, opts),
            "kubernetes",
            vec![
                "Checks the manifest as written; admission controllers, mutating webhooks and namespace defaults can change what runs".to_string(),
                "Covers the listed rules only; seccomp, AppArmor, volume types and network policies are not checked".to_string(),
            ],
        ),
        Manifest::TerraformPlan(v) => (
            check_terraform(v, opts),
            "terraform-plan",
            vec![
                "Checks the planned state of aws_security_group(_rule), aws_vpc_security_group_ingress_rule, google_compute_firewall and azurerm_network_security_rule only".to_string(),
                "Values known only after apply cannot be judged".to_string(),
            ],
        ),
    };
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Infrastructure,
            name: name.map(str::to_string).unwrap_or(default_name),
            version: None,
            digest: Some(format!("sha256:{digest}")),
        },
        checks,
    );
    report.sources.push(SourceRef {
        kind: kind.into(),
        path: path.to_string_lossy().into_owned(),
        digest: format!("sha256:{digest}"),
    });
    report.limitations = limitations;
    report.refresh_verdict();
    Ok(report)
}
