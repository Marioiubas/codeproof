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

pub use evidence::{
    ACCEPTANCE_SCHEMA_VERSION, AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind,
    Subject, SubjectKind,
};
pub use gate::{Decision, GateOptions, Outcome, decide};
pub use policy::{LoadedPolicy, Policy, RuleOutcome};
