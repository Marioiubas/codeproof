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
//! init container breaks the rule. The rules are those of `K8S_RULES`: some
//! are in the Kubernetes Pod Security Standards ("restricted") as well, but
//! that profile asks for more, and the report's limitations say what. An
//! object of any other kind that has containers in it (an Argo `Rollout`, a
//! `PodTemplate`, a Knative `Service`) is inconclusive, by
//! `k8s.<Kind>.<namespace>.<name>.unknown_kind`: what runs is not judged.
//!
//! Terraform: `terraform.changes` counts creates, updates, deletes,
//! replacements and forgets (a resource left behind unmanaged) as an `info` check that policy rules can bound (`metric =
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

/// The [`SourceRef::kind`]s of files written from one commit.
pub(crate) const SOURCES: &[&str] = &["kubernetes", "terraform-plan"];

/// The kind of a dump of what runs in a cluster (`kubectl get … -o json`).
pub(crate) const LIVE: &str = "kubernetes-live";

/// Whether every object comes from an API server, which gives each an id and
/// a version: such a dump is of no commit.
fn is_live_dump(root: &Value) -> bool {
    let mut objects = Vec::new();
    flatten(root, &mut objects);
    let from_server = |o: &Value| {
        ["/metadata/uid", "/metadata/resourceVersion"]
            .iter()
            .all(|p| {
                o.pointer(p)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty())
            })
    };
    !objects.is_empty() && objects.iter().all(from_server)
}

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

/// The rule for an object that holds containers and is of no kind that the
/// others are about.
const UNKNOWN_KIND: &str = "unknown_kind";

#[derive(Debug, Clone, Default)]
pub struct ManifestOptions {
    /// Rules reported as `info` instead of judged (a documented exception).
    pub skip: BTreeSet<String>,
    /// Fail images pinned by tag only; by default a tag other than
    /// `latest` passes with a note that tags are mutable.
    pub require_digest: bool,
    /// Ports that may be open to the internet (e.g. 443 on a load balancer).
    pub allow_open_ports: BTreeSet<u16>,
    /// ICMP, which has no ports, may be open to the internet: `ping` and
    /// path MTU discovery use it.
    pub allow_open_icmp: bool,
}

pub enum Manifest {
    Kubernetes(Value),
    TerraformPlan(Value),
}

/// Reads a JSON manifest and decides what it is.
pub fn load(path: &Path) -> Result<(Manifest, String)> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let v = crate::schemas::foreign_json(&raw).with_context(|| {
        format!(
            "{} is not JSON that can be read (convert YAML with `kubectl … -o json` or `terraform show -json`)",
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
    let list = v.get("kind").and_then(Value::as_str);
    let of = list.and_then(|k| k.strip_suffix("List"));
    match (of, v.get("items").and_then(Value::as_array)) {
        (Some(of), Some(items)) => {
            for i in items {
                let mut i = i.clone();
                // The items of a `DeploymentList` need not say what they are.
                if let Some(o) = i.as_object_mut().filter(|_| !of.is_empty()) {
                    for (key, value) in [
                        ("kind", Some(of.into())),
                        ("apiVersion", v.get("apiVersion").cloned()),
                    ] {
                        if let Some(value) = value.filter(|_| !o.contains_key(key)) {
                            o.insert(key.into(), value);
                        }
                    }
                }
                flatten(&i, out);
            }
        }
        _ => out.push(v.clone()),
    }
}

/// The lists of containers in a pod spec.
const CONTAINERS: [&str; 3] = ["containers", "initContainers", "ephemeralContainers"];

/// Whether `v`, an object of a kind that this check does not know, has
/// containers to run in it: a `spec` with a list of them, of any sort, in
/// which one names its image. Without any it is a part of a template that is merged with
/// another one, and in the schema of a CRD `containers` is no list.
fn holds_containers(v: &Value) -> bool {
    let whole = |spec: &Value| {
        let all = CONTAINERS.iter().filter_map(|k| spec.get(k)?.as_array());
        all.flatten()
            .any(|c| c.get("image").is_some_and(Value::is_string))
    };
    match v {
        Value::Object(m) => m.get("spec").is_some_and(whole) || m.values().any(holds_containers),
        Value::Array(a) => a.iter().any(holds_containers),
        _ => false,
    }
}

/// Whether an object with containers in it runs none: a rule of a policy
/// engine, which says what those of others may be, or a former state of a
/// workload that is judged itself.
fn is_no_workload(obj: &Value) -> bool {
    let group = api_group(obj);
    let engines = ["kyverno.io", "gatekeeper.sh", "kubewarden.io"];
    let of = |engine: &str| {
        let sub = group.strip_suffix(engine);
        sub.is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
    };
    engines.into_iter().any(of) || (group == "apps" && obj["kind"] == "ControllerRevision")
}

/// Whether an object is of Kubernetes itself: such kinds are known, and but
/// for `PodTemplate` those that run something are judged.
fn is_built_in(obj: &Value) -> bool {
    let group = api_group(obj);
    !group.contains('.') || group.ends_with(".k8s.io")
}

fn api_group(obj: &Value) -> &str {
    let version = obj.get("apiVersion").and_then(Value::as_str);
    let version = version.unwrap_or_default();
    version.split_once('/').map_or("", |(group, _)| group)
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
    let mut unknown: std::collections::BTreeMap<&str, usize> = Default::default();
    for obj in &objs {
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("?");
        let ns = obj
            .pointer("/metadata/namespace")
            .and_then(Value::as_str)
            .unwrap_or("default");
        let name = obj
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .unwrap_or("?");
        let Some(pod) = pod_spec(obj) else {
            others += 1;
            // A definition says what others may hold, by example too.
            if kind == "CustomResourceDefinition" {
                continue;
            }
            if !is_no_workload(obj) && holds_containers(obj) {
                let c = Check::new(
                    format!("k8s.{kind}.{ns}.{name}.{UNKNOWN_KIND}"),
                    format!("{kind} {ns}/{name}: containers in a kind this check does not know"),
                    EvidenceKind::Static,
                )
                .attr("rule", UNKNOWN_KIND);
                checks.push(if opts.skip.contains(UNKNOWN_KIND) {
                    c.verdict(CheckVerdict::Info)
                        .reason("rule skipped by --skip; not judged")
                } else {
                    c.verdict(CheckVerdict::Inconclusive).reason(format!(
                        "`{kind}` is not one of the kinds that are judged here, and it holds containers: check the pods it makes (`kubectl get pods -o json`), or have a policy engine judge it and import its result, and pass --skip {UNKNOWN_KIND}"
                    ))
                });
            } else if !is_built_in(obj) {
                *unknown.entry(kind).or_default() += 1;
            }
            continue;
        };
        workloads += 1;
        let containers: Vec<&Value> = CONTAINERS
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
    let mut summary = Check::new(
        "k8s.summary",
        "Kubernetes objects read",
        EvidenceKind::Static,
    )
    .measure("workloads", workloads as f64)
    .measure("other_objects", others as f64);
    for (kind, n) in &unknown {
        summary = summary.reason(format!(
            "{n} `{kind}` object(s) are not judged by this check"
        ));
    }
    checks.push(summary);
    checks
}

// ---------------------------------------------------------------------------
// Terraform
// ---------------------------------------------------------------------------

/// Words that stand for every address (Azure's `*`, `Internet` and `Any`).
const ANYWHERE: &[&str] = &["*", "internet", "any"];

/// The addresses of a CIDR range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Net {
    v6: bool,
    first: u128,
    last: u128,
}

fn parse_net(s: &str) -> Option<(Net, u8)> {
    let (addr, len) = match s.trim().split_once('/') {
        Some((a, l)) => (a, Some(l.parse::<u8>().ok()?)),
        None => (s.trim(), None),
    };
    let (v6, width, bits) = match addr.parse::<std::net::IpAddr>().ok()? {
        std::net::IpAddr::V4(a) => (false, 32, u128::from(u32::from(a))),
        std::net::IpAddr::V6(a) => (true, 128, u128::from(a)),
    };
    let mut len = len.unwrap_or(width);
    if len > width {
        return None;
    }
    let (mut v6, mut width, mut bits) = (v6, width, bits);
    // `::ffff:0:0/96` is all of IPv4, written as IPv6.
    if v6 && len >= 96 && bits >> 32 == 0xffff {
        (v6, width, bits, len) = (false, 32, bits & u128::from(u32::MAX), len - 96);
    }
    let host = (u128::MAX >> (128 - width)).checked_shr(len.into());
    let host = host.unwrap_or(0);
    let first = bits & !host;
    Some((
        Net {
            v6,
            first,
            last: first | host,
        },
        len,
    ))
}

/// Not routed on the internet, however large: the private and carrier
/// ranges of IPv4, and unique-local, link-local and multicast IPv6.
fn is_internal(n: &Net) -> bool {
    [
        "10.0.0.0/8",
        "100.64.0.0/10",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "224.0.0.0/3",
        "fc00::/7",
        "fe80::/10",
        "ff00::/8",
    ]
    .iter()
    .filter_map(|s| parse_net(s))
    .any(|(r, _)| r.v6 == n.v6 && r.first <= n.first && n.last <= r.last)
}

/// Whether a source on its own admits the internet: every address, or a
/// range no single network has (`0.0.0.0/1`, `2000::/3`).
fn is_anywhere(s: &str) -> bool {
    ANYWHERE.iter().any(|a| s.trim().eq_ignore_ascii_case(a))
        || parse_net(s).is_some_and(|(n, len)| len < if n.v6 { 16 } else { 8 } && !is_internal(&n))
}

/// Azure's own name for its addresses, or those of a region, which anyone
/// can rent.
fn any_tenant(source: &str) -> bool {
    let tag = source.split('.').next().unwrap_or_default();
    tag.eq_ignore_ascii_case("AzureCloud")
}

/// The service tags of Azure, without the region that may follow a dot.
const AZURE_TAGS: &str = "ActionGroup ApiManagement ApplicationInsightsAvailability AppConfiguration AppService AppServiceManagement AzureActiveDirectory AzureActiveDirectoryDomainServices AzureAdvancedThreatProtection AzureAPIForFHIR AzureArcInfrastructure AzureAttestation AzureBackup AzureBotService AzureCloud AzureCognitiveSearch AzureConnectors AzureContainerAppsService AzureContainerRegistry AzureCosmosDB AzureDatabricks AzureDataExplorerManagement AzureDeviceUpdate AzureDevOps AzureDevSpaces AzureDigitalTwins AzureEventGrid AzureFrontDoor AzureHealthcareAPIs AzureInformationProtection AzureIoTHub AzureKeyVault AzureLoadBalancer AzureLoadTestingInstanceManagement AzureMachineLearning AzureMachineLearningInference AzureManagedGrafana AzureMonitor AzureMonitorForSAP AzureOpenDatasets AzurePlatformDNS AzurePlatformIMDS AzurePlatformLKM AzureResourceManager AzureSentinel AzureSignalR AzureSiteRecovery AzureSphere AzureSpringCloud AzureStack AzureTrafficManager AzureUpdateDelivery AzureVideoAnalyzerForMedia AzureVirtualNetworkManager AzureWebPubSub BatchNodeManagement ChaosStudio CognitiveServicesFrontend CognitiveServicesManagement DataFactory DataFactoryManagement Dynamics365BusinessCentral Dynamics365ForMarketingEmail EOPExternalPublishedIPs EventHub GatewayManager GuestAndHybridManagement HDInsight Internet KustoAnalytics LogicApps LogicAppsManagement M365ManagementActivityApi M365ManagementActivityApiWebhook Marketplace MicrosoftAzureFluidRelay MicrosoftCloudAppSecurity MicrosoftContainerRegistry MicrosoftDefenderForEndpoint MicrosoftPurviewPolicyDistribution OfficeDesignatedServices OneDsCollector PowerBI PowerPlatformInfra PowerPlatformPlex PowerQueryOnline SCCservice Scuba SecurityCopilot SerialConsole ServiceBus ServiceFabric Sql SqlManagement Storage StorageMover StorageSyncService VideoIndexer VirtualDesktop VirtualNetwork WindowsAdminCenter WindowsVirtualDesktop";

/// Whether an Azure rule can be judged by this source. `/0` is taken by Azure
/// or refused, and `0.0.0.0` alone is one address or all of them.
fn is_azure_source(s: &str) -> bool {
    let s = s.trim();
    let tag = s.split('.').next().unwrap_or_default();
    let unset = matches!(s, "0.0.0.0" | "::");
    s.is_empty()
        || is_anywhere(s)
        || (parse_net(s).is_some() && !unset)
        || (AZURE_TAGS.split(' ')).any(|t| t.eq_ignore_ascii_case(tag))
}

/// Whether ranges that are each narrower together admit a good part of the
/// internet: an eighth of IPv4, or eight IPv6 `/16`s, of which little more
/// than a hundred are in use.
fn together_anywhere(nets: &[Net]) -> bool {
    [(false, 1u128 << 29), (true, 1u128 << 115)]
        .into_iter()
        .any(|(v6, limit)| {
            let mut of: Vec<&Net> = nets
                .iter()
                .filter(|n| n.v6 == v6 && !is_internal(n))
                .collect();
            of.sort();
            let (mut total, mut next) = (0u128, 0u128);
            for n in of {
                if n.last >= next {
                    total += n.last - n.first.max(next) + 1;
                    next = n.last.saturating_add(1);
                }
            }
            total >= limit
        })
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

/// What the ports of a rule mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Traffic {
    /// Of a protocol that has ports, or of one this check does not know.
    Ports,
    /// Everything, ICMP too.
    All,
    /// None: what AWS writes in their place is a message type and a code.
    /// Read as a range, `8` to `0` was one without a single port, and so
    /// open "on allowed ports" (1.0.0-rc.6 audit).
    Icmp { kind: Option<i64> },
    /// None either, such as IPsec (ESP). A range beside it narrows nothing:
    /// port 443 of protocol 50 was open "on allowed ports" (1.0.0-rc.7
    /// review).
    Portless,
}

impl Traffic {
    fn of(protocol: Option<&Value>) -> Self {
        let name = match protocol {
            Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return Traffic::Ports,
        };
        match name.as_str() {
            "-1" | "all" | "*" => Traffic::All,
            "icmp" | "icmpv6" | "icmp6" | "1" | "58" => Traffic::Icmp { kind: None },
            "esp" | "50" | "ah" | "51" | "gre" | "47" | "ipip" | "4" => Traffic::Portless,
            _ => Traffic::Ports,
        }
    }

    /// AWS reads a range for TCP and UDP only, and lets in all of any other
    /// protocol.
    fn of_aws(protocol: Option<&Value>) -> Self {
        let named = match protocol {
            Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return Traffic::Ports,
        };
        match Self::of(protocol) {
            Traffic::Ports if !["", "tcp", "6", "udp", "17"].contains(&&*named) => {
                Traffic::Portless
            }
            other => other,
        }
    }
}

#[derive(Debug, Clone)]
struct OpenRule {
    source: String,
    traffic: Traffic,
    ports: Ports,
}

/// Firewall resources this check reads. Network ACLs are not among them:
/// they are open by default, and the security groups behind them decide.
const NOT_JUDGED: &[&str] = &[
    "aws_network_acl",
    "aws_network_acl_rule",
    "aws_default_network_acl",
];

impl OpenRule {
    fn blocked(&self, opts: &ManifestOptions) -> bool {
        if matches!(self.traffic, Traffic::Icmp { .. }) {
            return !opts.allow_open_icmp;
        }
        self.ports.is_none_or(|(a, b)| {
            // Without a port between them, nothing says what is meant.
            a > b
                || !(a..=b)
                    .all(|p| u16::try_from(p).is_ok_and(|p| opts.allow_open_ports.contains(&p)))
        })
    }

    fn describe(&self) -> String {
        if let Traffic::Icmp { kind } = self.traffic {
            let kind = kind.map(|k| format!(" type {k}")).unwrap_or_default();
            return format!(
                "ICMP{kind} is open to {} (--allow-open-icmp accepts that, as `ping` needs it)",
                self.source
            );
        }
        if self.traffic == Traffic::Portless {
            return format!(
                "a protocol that has no ports is open to {}, whatever ports stand beside it",
                self.source
            );
        }
        match self.ports {
            Some((a, b)) if a == b => format!("port {a} is open to {}", self.source),
            Some((a, b)) => format!("ports {a}-{b} are open to {}", self.source),
            None => format!("all ports are open to {}", self.source),
        }
    }
}

/// What the ranges of narrow rules admit together, as rules: one for each
/// span of ports they open to a good part of the internet.
fn joined_rules(rules: &[OpenRule]) -> Vec<OpenRule> {
    let is_icmp = |r: &OpenRule| matches!(r.traffic, Traffic::Icmp { .. });
    let mut out = joined_ports(rules.iter().filter(|r| !is_icmp(r)));
    if rules.iter().any(is_icmp) {
        let icmp = rules
            .iter()
            .filter(|r| is_icmp(r) || r.traffic == Traffic::All);
        out.extend(joined_ports(icmp).into_iter().map(|r| OpenRule {
            traffic: Traffic::Icmp { kind: None },
            ports: None,
            ..r
        }));
    }
    out
}

fn joined_ports<'a>(rules: impl Iterator<Item = &'a OpenRule>) -> Vec<OpenRule> {
    let all = |r: &OpenRule| match r.ports {
        Some((a, b)) => (a.min(b), a.max(b)),
        None => (0, 65535),
    };
    let nets: Vec<((u32, u32), Net)> = rules
        .filter_map(|r| Some((all(r), parse_net(&r.source)?.0)))
        .collect();
    // Nothing changes between two of these ports.
    let edges: BTreeSet<u32> = nets
        .iter()
        .flat_map(|((a, b), _)| [*a, b.saturating_add(1)])
        .collect();
    let edges: Vec<u32> = edges.into_iter().collect();
    let mut out: Vec<(u32, u32, usize)> = Vec::new();
    for w in edges.windows(2) {
        let here: Vec<Net> = nets
            .iter()
            .filter(|((a, b), _)| *a <= w[0] && w[0] <= *b)
            .map(|(_, n)| *n)
            .collect();
        if !together_anywhere(&here) {
            continue;
        }
        match out.last_mut() {
            Some((_, end, n)) if *end + 1 == w[0] => {
                *end = w[1] - 1;
                *n = here.len().max(*n);
            }
            _ => out.push((w[0], w[1] - 1, here.len())),
        }
    }
    out.into_iter()
        .map(|(a, b, n)| OpenRule {
            source: format!("{n} ranges that together cover much of the internet"),
            traffic: Traffic::Ports,
            ports: ((a, b) != (0, 65535)).then_some((a, b)),
        })
        .collect()
}

/// The address of a planned change, and its ranges when they are known.
type PlannedEntries = (String, Option<Vec<String>>);

/// The AWS prefix lists a plan describes: named sets of ranges, which a rule
/// refers to by id.
#[derive(Default)]
struct PrefixLists {
    /// By id; `None` when the entries are not known before apply.
    known: std::collections::BTreeMap<String, Option<Vec<String>>>,
    /// Lists whose id is not known before apply, taken together.
    planned: Vec<Option<Vec<String>>>,
    /// What the plan adds to or leaves in a list that is there already, by
    /// id: the address of the change, and the ranges when they are known.
    changed: std::collections::BTreeMap<String, Vec<PlannedEntries>>,
}

impl PrefixLists {
    fn of(plan: &Value) -> Self {
        let mut out = Self::default();
        let mut modules: Vec<&Value> = plan
            .pointer("/prior_state/values/root_module")
            .into_iter()
            .collect();
        while let Some(m) = modules.pop() {
            modules.extend(items(m, "child_modules"));
            for r in items(m, "resources") {
                let v = r.get("values").unwrap_or(&Value::Null);
                if let (Some(ranges), Some(id)) = (
                    Self::entries(r, v, &Value::Null),
                    v.get("id").and_then(Value::as_str),
                ) {
                    out.known.insert(id.to_string(), ranges);
                }
            }
        }
        let changes = || items(plan, "resource_changes");
        let part = |rc: &Value, k: &str| rc.pointer(k).cloned().unwrap_or(Value::Null);
        for rc in changes() {
            let after = part(rc, "/change/after");
            if after.is_null() {
                continue;
            }
            let Some(ranges) = Self::entries(rc, &after, &part(rc, "/change/after_unknown")) else {
                continue;
            };
            match after.get("id").and_then(Value::as_str) {
                Some(id) => {
                    if changes_state(rc) {
                        out.note_change(id, rc, ranges.clone());
                    }
                    out.known.insert(id.to_string(), ranges);
                }
                None => out.planned.push(ranges),
            }
        }
        // Entries kept as resources of their own add to their list.
        for rc in changes() {
            let after = part(rc, "/change/after");
            if after.is_null()
                || rc.get("type").and_then(Value::as_str)
                    != Some("aws_ec2_managed_prefix_list_entry")
            {
                continue;
            }
            let cidr = after.get("cidr").and_then(Value::as_str);
            let entry = cidr.map(|c| vec![c.to_string()]);
            let list = after.get("prefix_list_id").and_then(Value::as_str);
            match list {
                None => out.planned.push(entry),
                Some(id) => {
                    if changes_state(rc) {
                        out.note_change(id, rc, entry.clone());
                    }
                    if let Some(ranges) = out.known.get_mut(id) {
                        *ranges = ranges.take().zip(entry).map(|(a, b)| [a, b].concat());
                    }
                }
            }
        }
        out
    }

    fn note_change(&mut self, id: &str, rc: &Value, ranges: Option<Vec<String>>) {
        let address = rc.get("address").and_then(Value::as_str).unwrap_or("?");
        self.changed
            .entry(id.to_string())
            .or_default()
            .push((address.to_string(), ranges));
    }

    /// The part of a resource kept as it is that refers to a list the plan
    /// changes, and so admits something else after apply. What it admitted
    /// before is not this plan's.
    fn changed_part(&self, rtype: &str, after: &Value) -> Option<Value> {
        let refers = |b: &Value| {
            ["prefix_list_ids", "prefix_list_id"]
                .iter()
                .flat_map(|k| strings(b.get(*k)))
                .any(|id| self.changed.contains_key(&id))
        };
        if !blocks(rtype, after).into_iter().any(refers) {
            return None;
        }
        let mut part = after.clone();
        let own = ["cidr_blocks", "ipv6_cidr_blocks", "cidr_ipv4", "cidr_ipv6"];
        let strip = |b: &mut Value| {
            if let Some(b) = b.as_object_mut() {
                b.retain(|k, _| !own.contains(&k.as_str()));
            }
        };
        match block_key(rtype) {
            Some(k) => {
                if let Some(all) = part.get_mut(k).and_then(Value::as_array_mut) {
                    all.retain(refers);
                    all.iter_mut().for_each(strip);
                }
            }
            None => strip(&mut part),
        }
        Some(part)
    }

    /// A list this plan opens to the internet that no resource of the plan
    /// uses: whoever uses it elsewhere is opened with it.
    fn opened_for_others(&self, plan: &Value) -> Vec<Check> {
        let used = |id: &str| {
            items(plan, "resource_changes").any(|rc| {
                let after = rc.pointer("/change/after").unwrap_or(&Value::Null);
                !matches!(
                    rc.get("type").and_then(Value::as_str),
                    Some("aws_ec2_managed_prefix_list" | "aws_ec2_managed_prefix_list_entry")
                ) && mentions(after, id)
            })
        };
        let mut out = Vec::new();
        for (id, changes) in &self.changed {
            let mut known = Vec::new();
            for (_, ranges) in changes {
                known.extend(ranges.iter().flatten().cloned());
            }
            known.extend(self.known.get(id).into_iter().flatten().flatten().cloned());
            let nets: Vec<Net> = known.iter().filter_map(|r| Some(parse_net(r)?.0)).collect();
            let open = known.iter().any(|r| is_anywhere(r)) || together_anywhere(&nets);
            let unclear = changes.iter().any(|(_, ranges)| ranges.is_none());
            if !(open || unclear) || used(id) {
                continue;
            }
            let address = &changes[0].0;
            out.push(
                Check::new(
                    format!("terraform.ingress.{address}"),
                    format!("{address}: no list of addresses opened to the internet"),
                    EvidenceKind::Static,
                )
                .verdict(CheckVerdict::Inconclusive)
                .reason(if open {
                    format!("prefix list {id} holds the internet after this plan, which does not say which rules use it")
                } else {
                    format!("what prefix list {id} holds is only known after apply, and the plan does not say which rules use it")
                }),
            );
        }
        out
    }

    /// The ranges of `v` if it is a prefix list; the inner `None` when they
    /// are not known.
    #[allow(clippy::option_option)]
    fn entries(r: &Value, v: &Value, unknown: &Value) -> Option<Option<Vec<String>>> {
        let keys: &[&str] = match r.get("type").and_then(Value::as_str)? {
            "aws_ec2_managed_prefix_list" => &["entry", "entries"],
            "aws_prefix_list" => &["cidr_blocks"],
            _ => return None,
        };
        if keys.iter().any(|k| unknown.get(*k).is_some_and(any_true)) {
            return Some(None);
        }
        let mut out = Vec::new();
        for k in keys {
            for e in items(v, k) {
                let cidr = e.as_str().or_else(|| e.get("cidr").and_then(Value::as_str));
                out.push(cidr?.to_string());
            }
        }
        Some((!out.is_empty()).then_some(out))
    }

    /// The ranges behind a rule's prefix lists, or why they are not known.
    fn ranges(&self, rule: &Value) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for id in [
            strings(rule.get("prefix_list_ids")),
            strings(rule.get("prefix_list_id")),
        ]
        .concat()
        {
            match self.known.get(&id) {
                Some(Some(ranges)) => out.extend(ranges.iter().cloned()),
                Some(None) => {
                    return Err(format!(
                        "the entries of prefix list {id} are only known after apply"
                    ));
                }
                None => {
                    return Err(format!(
                        "the plan does not say which addresses prefix list {id} holds (reading it with the data source `aws_ec2_managed_prefix_list` does)"
                    ));
                }
            }
        }
        Ok(out)
    }

    /// Why a rule whose prefix list has no id yet cannot be judged: it is
    /// one of those this plan makes, and not all of them are closed.
    fn undecided(&self) -> Option<String> {
        if self.planned.is_empty() {
            return Some("its prefix list is only known after apply".into());
        }
        let mut nets = Vec::new();
        for list in &self.planned {
            let Some(ranges) = list else {
                return Some("the entries of its prefix list are only known after apply".into());
            };
            if ranges.iter().any(|r| is_anywhere(r)) {
                return Some(
                    "it may use a prefix list of this plan that is open to the internet".into(),
                );
            }
            nets.extend(ranges.iter().filter_map(|r| Some(parse_net(r)?.0)));
        }
        together_anywhere(&nets).then(|| {
            "it may use prefix lists of this plan that together cover much of the internet".into()
        })
    }
}

/// Whether the plan creates or updates this resource.
fn changes_state(rc: &Value) -> bool {
    strings(rc.pointer("/change/actions"))
        .iter()
        .any(|a| a == "create" || a == "update")
}

fn mentions(v: &Value, what: &str) -> bool {
    match v {
        Value::String(s) => s == what,
        Value::Array(a) => a.iter().any(|v| mentions(v, what)),
        Value::Object(m) => m.values().any(|v| mentions(v, what)),
        _ => false,
    }
}

/// A Google policy rule that says nothing about where traffic comes from.
const NO_SOURCE: &str = "the rule names no source";

/// The parts of a Google policy rule that name a source this check can
/// place: ranges are judged, tags and networks are the project's own.
fn placed_source(key: &str) -> bool {
    [
        "src_ip_ranges",
        "src_secure_tags",
        "src_networks",
        "src_network_type",
        "src_network_scope",
        "src_network_context",
    ]
    .contains(&key)
}

/// What a firewall resource admits, whatever the source.
#[derive(Default)]
struct Ingress {
    rules: Vec<OpenRule>,
    /// Sources the plan does not spell out as addresses.
    undecided: Vec<String>,
}

/// The rules in a planned resource state that admit traffic, or None when
/// the resource is not a firewall this checker knows.
fn ingress_rules(rtype: &str, after: &Value, lists: &PrefixLists) -> Option<Ingress> {
    let mut out = Vec::new();
    let mut undecided = Vec::new();
    let mut add = |sources: Vec<String>, ports: &[(Traffic, Ports)]| {
        for source in sources {
            out.extend(ports.iter().map(|(traffic, ports)| OpenRule {
                source: source.clone(),
                traffic: *traffic,
                ports: *ports,
            }));
        }
    };
    let many = |v: &Value, keys: &[&str]| -> Vec<String> {
        keys.iter().flat_map(|k| strings(v.get(*k))).collect()
    };
    let ranges = |ports: Vec<String>, protocol: Option<&Value>| -> Vec<(Traffic, Ports)> {
        let traffic = Traffic::of(protocol);
        if ports.is_empty() || matches!(traffic, Traffic::Icmp { .. } | Traffic::Portless) {
            return vec![(traffic, None)];
        }
        let ports = ports.iter();
        ports.map(|p| (traffic, range_from_str(p))).collect()
    };
    match rtype {
        _ if is_disabled(rtype, after) => {}
        "aws_security_group"
        | "aws_default_security_group"
        | "aws_security_group_rule"
        | "aws_vpc_security_group_ingress_rule" => {
            for r in blocks(rtype, after) {
                let protocol = r.get("protocol").or_else(|| r.get("ip_protocol"));
                let port = match Traffic::of_aws(protocol) {
                    Traffic::Portless => (Traffic::Portless, None),
                    Traffic::Icmp { .. } => {
                        let kind = r.get("from_port").and_then(Value::as_i64);
                        let kind = kind.filter(|k| *k >= 0);
                        (Traffic::Icmp { kind }, None)
                    }
                    other => (
                        other,
                        range_from_nums(r.get("from_port"), r.get("to_port"), protocol),
                    ),
                };
                let mut sources = many(r, source_keys(rtype));
                match lists.ranges(r) {
                    Ok(more) => sources.extend(more),
                    Err(why) => undecided.push(why),
                }
                add(sources, &[port]);
            }
        }
        "google_compute_firewall" => {
            let dir = after
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("INGRESS");
            if dir.eq_ignore_ascii_case("INGRESS") {
                let mut ports = Vec::new();
                for a in items(after, "allow") {
                    ports.extend(ranges(strings(a.get("ports")), a.get("protocol")));
                }
                let mut sources = strings(after.get("source_ranges"));
                // Google reads a rule without any source as one for all.
                let any_source = ["source_ranges", "source_tags", "source_service_accounts"]
                    .iter()
                    .any(|k| {
                        after
                            .get(*k)
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty())
                    });
                if !any_source {
                    sources.push("any".into());
                }
                add(sources, &ports);
            }
        }
        t if t.starts_with("google_compute_") && t.ends_with("firewall_policy_rule") => {
            // A security profile inspects the traffic it lets in.
            let admits =
                is(after, "action", "allow") || is(after, "action", "apply_security_profile_group");
            if is(after, "direction", "INGRESS") && admits {
                for m in blocks(rtype, after) {
                    let mut ports = Vec::new();
                    for l4 in items(m, "layer4_configs") {
                        ports.extend(ranges(strings(l4.get("ports")), l4.get("ip_protocol")));
                    }
                    if ports.is_empty() {
                        ports.push((Traffic::All, None));
                    }
                    let mut sources = many(m, source_keys(rtype));
                    let given = |v: &Value| match v {
                        Value::Array(a) => !a.is_empty(),
                        Value::String(s) => !s.is_empty() && !s.eq_ignore_ascii_case("UNSPECIFIED"),
                        _ => false,
                    };
                    let named: Vec<&String> = m
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, v)| k.starts_with("src_") && given(v))
                        .map(|(k, _)| k)
                        .collect();
                    // Where the traffic comes from as a whole; the sources
                    // named beside it only narrow that down.
                    let context = [
                        "src_network_context",
                        "src_network_type",
                        "src_network_scope",
                    ]
                    .iter()
                    .find_map(|k| {
                        m.get(*k)
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("UNSPECIFIED"))
                    });
                    match context.map(str::to_ascii_uppercase).as_deref() {
                        Some("NON_INTERNET" | "INTRA_VPC" | "VPC_NETWORKS") => continue,
                        Some("INTERNET")
                            if !named.iter().any(|k| !k.starts_with("src_network_")) =>
                        {
                            sources.push("internet".into());
                        }
                        Some("INTERNET") | None => {}
                        Some(other) => {
                            undecided.push(format!("this check does not know the network {other}"));
                        }
                    }
                    if named.is_empty() {
                        undecided.push(NO_SOURCE.into());
                    }
                    // A rule admits what any of its sources names.
                    for k in named.iter().filter(|k| !placed_source(k)) {
                        undecided.push(format!("this check does not judge `{k}`"));
                    }
                    add(sources, &ports);
                }
            }
        }
        "azurerm_network_security_rule" | "azurerm_network_security_group" => {
            for r in blocks(rtype, after) {
                if is(r, "direction", "Inbound") && is(r, "access", "Allow") {
                    let ports = many(r, &["destination_port_range", "destination_port_ranges"]);
                    let ports = ports.into_iter().filter(|p| !p.is_empty()).collect();
                    let sources = many(r, source_keys(rtype));
                    let odd = sources.iter().filter(|s| !is_azure_source(s));
                    undecided.extend(odd.map(|s| {
                        format!("the source {s:?} is no address and no service tag that this check knows")
                    }));
                    add(sources, &ranges(ports, r.get("protocol")));
                }
            }
        }
        "digitalocean_firewall" => {
            for r in blocks(rtype, after) {
                let port = r.get("port_range").and_then(Value::as_str).unwrap_or("");
                let port = match port {
                    "" | "all" | "0" => Vec::new(),
                    p => vec![p.to_string()],
                };
                add(
                    many(r, source_keys(rtype)),
                    &ranges(port, r.get("protocol")),
                );
            }
        }
        _ => return None,
    }
    Some(Ingress {
        rules: out,
        undecided,
    })
}

/// What says whether a rule admits incoming traffic at all, for the kinds
/// that say it, with the values that do: of the resource, and of each of
/// its blocks (or of the resource, when it has none).
#[allow(clippy::type_complexity)]
fn admitting(rtype: &str) -> (&'static [(&'static str, &'static str)], bool) {
    match rtype {
        "azurerm_network_security_rule" | "azurerm_network_security_group" => {
            (&[("direction", "Inbound"), ("access", "Allow")], true)
        }
        t if t.ends_with("firewall_policy_rule") => {
            (&[("direction", "INGRESS"), ("action", "allow")], false)
        }
        _ => (&[], false),
    }
}

/// `after` with a value that admits traffic in place of each one that is
/// only known after apply and decides that; None when there is none.
fn at_worst(rtype: &str, after: &Value, unknown: &Value) -> Option<Value> {
    let mut worst = after.clone();
    let mut changed = false;
    let (keys, of_blocks) = admitting(rtype);
    let mut fill = |at: &mut Value, unknown: &Value| {
        for (k, admits) in keys {
            if unknown.get(*k).is_some_and(any_true)
                && let Some(o) = at.as_object_mut()
            {
                o.insert((*k).into(), Value::from(*admits));
                changed = true;
            }
        }
    };
    match block_key(rtype).filter(|_| of_blocks) {
        Some(k) => {
            let all = worst.get_mut(k).and_then(Value::as_array_mut);
            for (at, unknown) in all.into_iter().flatten().zip(items(unknown, k)) {
                fill(at, unknown);
            }
        }
        None => fill(&mut worst, unknown),
    }
    // A rule either allows or denies: one that denies has nothing to allow.
    let denies = items(after, "deny").next().is_some();
    if rtype == "google_compute_firewall"
        && unknown.get("allow") == Some(&Value::Bool(true))
        && !denies
    {
        worst["allow"] = serde_json::json!([{}]);
        changed = true;
    }
    changed.then_some(worst)
}

/// The parts of `unknown` that belong to rules which admit traffic: where
/// it is denied, or goes out, no other value matters. `worst` is the
/// resource as [`at_worst`] has it.
fn of_admitting(rtype: &str, worst: &Value, unknown: &Value) -> Value {
    // A rule for outgoing traffic lets nothing in, whatever its addresses.
    let outgoing = is(worst, "type", "egress")
        || is(worst, "direction", "EGRESS")
        || is_disabled(rtype, worst);
    let denies = rtype == "google_compute_firewall" && items(worst, "allow").next().is_none();
    let (keys, of_blocks) = admitting(rtype);
    let shut = |at: &Value| {
        keys.iter().any(|(k, admits)| {
            let v = at.get(*k).and_then(Value::as_str);
            v.is_some_and(|v| {
                !v.eq_ignore_ascii_case(admits) && v != "apply_security_profile_group"
            })
        })
    };
    let mut out = unknown.clone();
    match block_key(rtype).filter(|_| of_blocks) {
        Some(k) => {
            let rules: Vec<&Value> = items(worst, k).collect();
            if let Some(all) = out.get_mut(k).and_then(Value::as_array_mut)
                && all.len() == rules.len()
            {
                for (at, rule) in all.iter_mut().zip(rules) {
                    if shut(rule) {
                        *at = Value::Null;
                    }
                }
            }
        }
        None if outgoing || denies || shut(worst) => return Value::Null,
        None => {}
    }
    out
}

/// Whether a rule of Google's is there without being in force.
fn is_disabled(rtype: &str, v: &Value) -> bool {
    let google = rtype == "google_compute_firewall"
        || (rtype.starts_with("google_compute_") && rtype.ends_with("firewall_policy_rule"));
    google && v.get("disabled") == Some(&Value::Bool(true))
}

fn is(v: &Value, key: &str, want: &str) -> bool {
    v.get(key)
        .and_then(Value::as_str)
        .is_some_and(|d| d.eq_ignore_ascii_case(want))
}

fn items<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// The parts of a firewall resource that each name a source: its blocks,
/// or the resource itself. Also used on `after_unknown`, which has the
/// same shape.
fn blocks<'a>(rtype: &str, v: &'a Value) -> Vec<&'a Value> {
    match block_key(rtype) {
        Some(k) => items(v, k).collect(),
        // An egress rule has no ingress; `after_unknown` states no type.
        None if v.get("type").and_then(Value::as_str) == Some("egress") => Vec::new(),
        None => vec![v],
    }
}

fn block_key(rtype: &str) -> Option<&'static str> {
    match rtype {
        "aws_security_group" | "aws_default_security_group" => Some("ingress"),
        "azurerm_network_security_group" => Some("security_rule"),
        "digitalocean_firewall" => Some("inbound_rule"),
        t if t.ends_with("firewall_policy_rule") => Some("match"),
        _ => None,
    }
}

fn source_keys(rtype: &str) -> &'static [&'static str] {
    match rtype {
        "google_compute_firewall" => &["source_ranges"],
        "azurerm_network_security_rule" | "azurerm_network_security_group" => {
            &["source_address_prefix", "source_address_prefixes"]
        }
        "digitalocean_firewall" => &["source_addresses"],
        t if t.ends_with("firewall_policy_rule") => &["src_ip_ranges"],
        _ => &["cidr_blocks", "ipv6_cidr_blocks", "cidr_ipv4", "cidr_ipv6"],
    }
}

fn any_true(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Array(a) => a.iter().any(any_true),
        Value::Object(m) => m.values().any(any_true),
        _ => false,
    }
}

/// Whether a source is only known after apply. `after_unknown` mirrors the
/// resource with `true` for each value not known yet; Terraform writes out
/// the known ones as `false`, or as empty lists and objects.
fn unknown_source(rtype: &str, unknown: &Value) -> bool {
    if let Some(k) = block_key(rtype)
        && unknown.get(k) == Some(&Value::Bool(true))
    {
        return true;
    }
    blocks(rtype, unknown).into_iter().any(|b| {
        b == &Value::Bool(true)
            || source_keys(rtype)
                .iter()
                .any(|k| b.get(*k).is_some_and(any_true))
            || (block_key(rtype) == Some("match")
                && b.as_object().into_iter().flatten().any(|(k, v)| {
                    (k.starts_with("src_network_") || k.starts_with("src_") && !placed_source(k))
                        && any_true(v)
                }))
    })
}

/// What a rule kept in its own resource belongs to, when the plan knows.
/// The flag says whether it does.
fn rule_group(rtype: &str, after: &Value) -> Option<(String, bool)> {
    let key = match rtype {
        "aws_security_group_rule" | "aws_vpc_security_group_ingress_rule" => "security_group_id",
        "azurerm_network_security_rule" => "network_security_group_name",
        "google_compute_firewall" => "network",
        t if t.ends_with("firewall_policy_rule") => "firewall_policy",
        _ => return None,
    };
    let of = after.get(key).and_then(Value::as_str);
    Some((
        format!("{rtype} {}", of.unwrap_or("(known after apply)")),
        of.is_some(),
    ))
}

/// Firewall resources of providers and kinds this check does not read.
fn firewall_like(rtype: &str) -> bool {
    [
        "firewall",
        "security_list",
        "security_group",
        "secgroup",
        "security_policy",
    ]
    .iter()
    .any(|k| rtype.contains(k))
        && !rtype.contains("egress")
        && !rtype.ends_with("_policy")
        && !rtype.ends_with("_association")
        && !rtype.ends_with("_attachment")
}

/// Whether a resource of another kind names the whole internet somewhere
/// that is not about outgoing traffic.
fn names_everyone(v: &Value) -> bool {
    match v {
        Value::String(s) => parse_net(s).is_some() && is_anywhere(s),
        Value::Array(a) => a.iter().any(names_everyone),
        Value::Object(m) => {
            let outgoing = is(v, "direction", "egress") || is(v, "direction", "outbound");
            !outgoing
                && m.iter().any(|(k, v)| {
                    !["dest", "egress", "outbound", "route"]
                        .iter()
                        .any(|w| k.contains(w))
                        && names_everyone(v)
                })
        }
        _ => false,
    }
}

/// A plan that says of itself that it is not all that will happen.
fn unfinished_plan(plan: &Value) -> Option<Check> {
    let mut why = Vec::new();
    if plan.get("errored") == Some(&Value::Bool(true)) {
        why.push("Terraform stopped with an error while planning (`errored`)".to_string());
    }
    let deferred: Vec<&str> = items(plan, "deferred_changes")
        .map(|d| {
            d.pointer("/resource_change/address")
                .and_then(Value::as_str)
                .unwrap_or("?")
        })
        .collect();
    if !deferred.is_empty() {
        let shown = deferred.iter().take(5).copied().collect::<Vec<_>>();
        why.push(format!(
            "{} change(s) are put off to a later plan: {}",
            deferred.len(),
            shown.join(", ")
        ));
    }
    if why.is_empty() && plan.get("complete") == Some(&Value::Bool(false)) {
        why.push(
            "another plan is needed after this one (`complete` is false, as with -target)".into(),
        );
    }
    let failed = items(plan, "checks")
        .filter(|c| is(c, "status", "fail") || is(c, "status", "error"))
        .count();
    if failed > 0 {
        why.push(format!(
            "{failed} check(s) of the configuration itself do not hold"
        ));
    }
    if why.is_empty() {
        return None;
    }
    let mut c = Check::new(
        "terraform.plan",
        "The plan is complete and its own checks hold",
        EvidenceKind::Static,
    )
    .verdict(CheckVerdict::Inconclusive);
    for w in why {
        c = c.reason(w);
    }
    Some(c)
}

pub fn check_terraform(plan: &Value, opts: &ManifestOptions) -> Vec<Check> {
    let mut checks = Vec::new();
    let (mut creates, mut updates, mut deletes, mut replaces) = (0usize, 0, 0, 0);
    let (mut destroyed, mut forgets) = (Vec::new(), 0usize);
    let mut not_judged = 0usize;
    let mut unread: std::collections::BTreeMap<&str, usize> = Default::default();
    // Narrow rules in resources of their own, by what they belong to, and
    // whether the plan changes one of them.
    let mut groups: std::collections::BTreeMap<(String, bool), (Vec<OpenRule>, bool)> =
        Default::default();
    let lists = PrefixLists::of(plan);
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
        if NOT_JUDGED.contains(&rtype) {
            not_judged += 1;
        }
        let actions = strings(rc.pointer("/change/actions"));
        let has = |a: &str| actions.iter().any(|x| x == a);
        // `removed { lifecycle { destroy = false } }`, by itself or with a
        // new one in its place.
        if has("forget") {
            forgets += 1;
            destroyed.push(format!(
                "{address} is forgotten: it stays as it is, and Terraform no longer manages it"
            ));
        }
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
        let changed = has("create") || has("update");
        if !changed && has("delete") {
            continue;
        }
        let Some(planned) = rc.pointer("/change/after") else {
            continue;
        };
        let part = (!changed)
            .then(|| lists.changed_part(rtype, planned))
            .flatten();
        let after = part.as_ref().unwrap_or(planned);
        let Some(Ingress {
            rules,
            mut undecided,
        }) = ingress_rules(rtype, after, &lists)
        else {
            let outgoing = ["egress", "route"].iter().any(|w| rtype.contains(w));
            let known = NOT_JUDGED.contains(&rtype);
            if changed && !known && (firewall_like(rtype) || !outgoing && names_everyone(after)) {
                *unread.entry(rtype).or_default() += 1;
            }
            continue;
        };
        if !changed && part.is_none() {
            // Unchanged, but a new rule beside it may complete the internet.
            if let Some(group) = rule_group(rtype, after) {
                let narrow = rules.into_iter().filter(|r| !is_anywhere(&r.source));
                groups.entry(group).or_default().0.extend(narrow);
            }
            continue;
        }
        let unknown = rc.pointer("/change/after_unknown").unwrap_or(&Value::Null);
        // Whether a rule admits anything may itself be known only after
        // apply. That matters if it would be open.
        let worst = at_worst(rtype, after, unknown);
        if let Some(of) = worst.as_ref().and_then(|w| ingress_rules(rtype, w, &lists)) {
            undecided.extend(of.undecided);
            let (mut open, narrow): (Vec<OpenRule>, Vec<OpenRule>) =
                of.rules.into_iter().partition(|r| is_anywhere(&r.source));
            open.extend(joined_rules(&narrow));
            let more = open.iter().filter(|r| r.blocked(opts)).count();
            let sure = rules
                .iter()
                .filter(|r| is_anywhere(&r.source) && r.blocked(opts))
                .count();
            if more > sure {
                undecided.push(
                    "whether a rule that is open to the internet admits traffic or denies it, or which way, is only known after apply".into(),
                );
            }
        }
        let to_come = &of_admitting(rtype, worst.as_ref().unwrap_or(after), unknown);
        if let Some(k) = block_key(rtype).filter(|k| to_come.get(*k) == Some(&Value::Bool(true))) {
            // A new group without rules of its own looks like this, and so
            // does one whose `dynamic` block waits for a value: the plan
            // leaves `dynamic` blocks out of its configuration too.
            undecided.push(format!(
                "the plan does not say whether this resource has `{k}` blocks: they are only known after apply"
            ));
        } else if unknown_source(rtype, to_come) {
            undecided.push("the source ranges are only known after apply".into());
        }
        if blocks(rtype, to_come).iter().any(|b| {
            ["prefix_list_ids", "prefix_list_id"]
                .iter()
                .any(|k| b.get(*k).is_some_and(any_true))
        }) {
            undecided.extend(lists.undecided());
        }
        if blocks(rtype, to_come).iter().any(|b| {
            b.as_object()
                .into_iter()
                .flatten()
                .any(|(k, v)| k.starts_with("src_") && any_true(v))
        }) {
            undecided.retain(|why| why != NO_SOURCE);
        }
        // Google's rule for all: not when a tag or account is to come.
        let named = ["source_ranges", "source_tags", "source_service_accounts"]
            .iter()
            .any(|k| to_come.get(*k).is_some_and(any_true));
        let (mut open, narrow): (Vec<OpenRule>, Vec<OpenRule>) = rules
            .into_iter()
            // A source to come is not a missing one.
            .filter(|r| !(named && r.source == "any"))
            .partition(|r| is_anywhere(&r.source));
        if narrow
            .iter()
            .any(|r| any_tenant(&r.source) && r.blocked(opts))
        {
            undecided.push(
                "`AzureCloud` stands for the addresses of every Azure customer: name the sources, or a narrower service tag".into(),
            );
        }
        let joined = joined_rules(&narrow);
        if joined.is_empty()
            && let Some(group) = rule_group(rtype, after)
        {
            let entry = groups.entry(group).or_default();
            entry.0.extend(narrow);
            entry.1 = true;
        }
        open.extend(joined);
        let mut c = Check::new(
            format!("terraform.ingress.{address}"),
            format!("{address}: no ingress open to the internet"),
            EvidenceKind::Static,
        )
        .attr("resource_type", rtype);
        let blocked: Vec<&OpenRule> = open.iter().filter(|r| r.blocked(opts)).collect();
        c = c.measure("open_rules", open.len() as f64);
        if !blocked.is_empty() {
            c = c.verdict(CheckVerdict::Fail);
            for r in blocked.iter().take(5) {
                c = c.reason(r.describe());
            }
        } else if !undecided.is_empty() {
            c = c.verdict(CheckVerdict::Inconclusive);
            let mut said = BTreeSet::new();
            undecided.retain(|why| said.insert(why.clone()));
            for why in undecided.iter().take(5) {
                c = c.reason(why.clone());
            }
        } else {
            c = c.verdict(CheckVerdict::Pass);
            if !open.is_empty() {
                c = c.reason(format!(
                    "{} rule(s) open to the internet, all as allowed",
                    open.len()
                ));
            }
        }
        checks.push(c);
    }
    checks.extend(lists.opened_for_others(plan));
    for ((group, known), (narrow, changed)) in &groups {
        if !changed {
            continue;
        }
        let blocked: Vec<OpenRule> = joined_rules(narrow)
            .into_iter()
            .filter(|r| r.blocked(opts))
            .collect();
        if blocked.is_empty() {
            continue;
        }
        let mut c = Check::new(
            format!("terraform.ingress.combined.{group}"),
            format!("{group}: no ingress open to the internet by several rules together"),
            EvidenceKind::Static,
        )
        .verdict(if *known {
            CheckVerdict::Fail
        } else {
            CheckVerdict::Inconclusive
        });
        for r in blocked.iter().take(5) {
            c = c.reason(r.describe());
        }
        if !known {
            c = c.reason("which rules belong together is only known after apply");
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
    .measure("replacements", replaces as f64)
    .measure("forgets", forgets as f64);
    for d in destroyed.iter().take(10) {
        summary = summary.reason(d.clone());
    }
    if destroyed.len() > 10 {
        summary = summary.reason(format!("… and {} more", destroyed.len() - 10));
    }
    if not_judged > 0 {
        summary = summary.reason(format!(
            "{not_judged} network ACL resource(s) are not judged by this check"
        ));
    }
    for (rtype, n) in &unread {
        summary = summary.reason(format!(
            "{n} `{rtype}` resource(s) are not judged by this check"
        ));
    }
    if let Some(v) = plan.get("terraform_version").and_then(Value::as_str) {
        summary = summary.attr("terraform_version", v);
    }
    if let Some(whole) = unfinished_plan(plan) {
        // What the plan leaves out may destroy something or open a port, and
        // a policy may ask for one of these alone.
        for why in &whole.reasons {
            summary = summary.reason(format!("the counts are not final: {why}"));
        }
        summary = summary.verdict(CheckVerdict::Inconclusive);
        let mut ports = Check::new(
            "terraform.ingress.unplanned",
            "No port opened by what this plan leaves out",
            EvidenceKind::Static,
        )
        .verdict(CheckVerdict::Inconclusive);
        for why in &whole.reasons {
            ports = ports.reason(why.clone());
        }
        checks.extend([ports, whole]);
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
    let mut unnamed = 0;
    for obj in &want {
        let Some(key) = object_key(obj) else {
            unnamed += usize::from(obj.get("kind").is_some());
            continue;
        };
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
    if unnamed > 0 {
        summary = summary.reason(format!(
            "{}{unnamed} object(s) of the manifest have no `metadata.name` (`generateName`): the cluster names them, so they were not compared with the live state",
            crate::limitations::MARK
        ));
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
    let (m, mut report) = load_and_check(path, name, opts)?;
    let Manifest::Kubernetes(planned) = m else {
        bail!(
            "--live compares Kubernetes objects; a Terraform plan carries its own drift (`resource_drift`)"
        );
    };
    let raw = std::fs::read(live).with_context(|| format!("Failed to read {}", live.display()))?;
    let live_v = crate::schemas::foreign_json(&raw).with_context(|| {
        format!(
            "{} is not JSON that can be read (`kubectl get … -o json`)",
            live.display()
        )
    })?;
    report.checks.extend(kubernetes_drift(&planned, &live_v));
    report.sources.push(SourceRef {
        kind: LIVE.into(),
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
    Ok(load_and_check(path, name, opts)?.1)
}

fn load_and_check(
    path: &Path,
    name: Option<&str>,
    opts: &ManifestOptions,
) -> Result<(Manifest, AcceptanceReport)> {
    for s in &opts.skip {
        if !K8S_RULES.contains(&s.as_str()) && s != UNKNOWN_KIND {
            bail!(
                "unknown rule {s:?}; rules are {}, {UNKNOWN_KIND}",
                K8S_RULES.join(", ")
            );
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
            if is_live_dump(v) { LIVE } else { "kubernetes" },
            vec![
                "Checks the manifest as written; admission controllers, mutating webhooks and namespace defaults can change what runs".to_string(),
                "Covers the listed rules only; volume types (hostPath), hostPort, seccomp, AppArmor, SELinux, procMount, sysctls and network policies are not checked, so this is not the \"restricted\" Pod Security Standard".to_string(),
            ],
        ),
        Manifest::TerraformPlan(v) => (
            check_terraform(v, opts),
            "terraform-plan",
            vec![
                "Judges the ingress of AWS security groups and their rules, Google Compute firewalls and firewall policy rules, Azure network security groups and their rules, and DigitalOcean firewalls; other resources that open ports are counted under terraform.changes, not judged".to_string(),
                "Values known only after apply cannot be judged: a rule that depends on one is inconclusive".to_string(),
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
    Ok((m, report))
}
