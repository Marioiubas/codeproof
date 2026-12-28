//! The acceptance layer: evidence of any kind (software, model, agent,
//! dataset, infrastructure) in one report format, release policies over it,
//! and deployment gates that accept, block or escalate.
//!
//! See `ROADMAP.md` §1 for the rules on evidence kinds: statistical
//! evaluation is never presented as proof of correctness.

pub mod attest;
pub mod checkout;
pub mod eval;
pub mod evidence;
pub mod fleet;
pub mod gate;
pub mod golden;
pub mod import;
pub mod infra;
pub mod intelos;
pub mod keys;
pub mod limits;
mod links;
mod log_lock;
pub mod manifests;
pub mod monitor;
pub mod pack;
pub mod policy;
pub mod policy_layers;
pub mod remediation;
pub mod remote;
pub mod stats;
pub mod translog;
pub mod trust;

/// A call of `curl` for `url`, with nothing of the user's own `~/.curlrc`: a
/// proxy, a header, `location` or `insecure` there would change what is asked
/// and who reads it. What the environment says (`HTTPS_PROXY`, `NO_PROXY`,
/// `CURL_CA_BUNDLE`) holds as before, but for this machine itself: no proxy is
/// asked for that, which would read the key of a local server in clear.
fn curl(url: &str) -> std::process::Command {
    let mut c = std::process::Command::new("curl");
    // It counts as the first argument only.
    c.arg("-q");
    if is_loopback(host_of(url)) {
        c.args(["--noproxy", "*"]);
    }
    c
}

/// The host in an absolute URL, an IPv6 address without its brackets.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    }
}

/// Whether `host` is this machine, by its address or by the name for that.
fn is_loopback(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.parse().is_ok_and(|ip| match ip {
            std::net::IpAddr::V4(ip) => ip.is_loopback(),
            std::net::IpAddr::V6(ip) => {
                ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
            }
        })
}

pub use evidence::{
    ACCEPTANCE_SCHEMA_VERSION, AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind,
    Subject, SubjectKind,
};
pub use gate::{Decision, GateOptions, Outcome, decide};
pub use policy::{LoadedPolicy, Policy, RuleOutcome};
