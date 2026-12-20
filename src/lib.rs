//! CodeProof: evidence-based verification of whether code does what its
//! requirements say, with tests that would catch it if it did not.
//!
//! # Supported library surface
//!
//! The command-line tool is the primary interface. For embedding, these
//! items are the supported API and follow semantic versioning:
//!
//! * [`verifier::verify_project`], [`verifier::scan_only`] and
//!   [`verifier::VerifyOptions`]: run verification or a static scan.
//! * [`model`]: the report types ([`model::VerificationReport`] and what it
//!   contains). Serialized reports carry [`model::REPORT_SCHEMA_VERSION`].
//! * [`config::CodeProofConfig`] and [`config::CodeProofConfig::load`]: `codeproof.toml`.
//! * [`report`], [`sarif`] and [`html`]: renderers for a report.
//! * [`mcp`]: the stdio MCP server.
//! * [`accept`]: acceptance reports (schema 1.0), release policies and
//!   deployment gates for software, model, agent, dataset and
//!   infrastructure evidence.
//! * [`api`]: the JSON request/response verification API used by
//!   `codeproof api`, and [`api_http`], its HTTP transport.
//!
//! Every other module is public so the integration tests and the binary can
//! reach it, but it is an implementation detail and may change in any
//! release. Those modules are hidden from the generated documentation.
//!
//! See `docs/ARCHITECTURE.md` for how the pieces fit together.

pub mod accept;
pub mod annotations;
pub mod api;
pub mod api_http;
pub mod config;
pub mod html;
pub mod index;
pub mod lsp;
pub mod mcp;
pub mod model;
pub mod report;
pub mod sarif;
pub mod signer;
pub mod verifier;
pub mod workspace;

#[doc(hidden)]
pub mod analysis_cache;
#[doc(hidden)]
pub mod analyzer;
#[doc(hidden)]
pub mod artifact;
#[doc(hidden)]
pub mod bench;
#[doc(hidden)]
pub mod broker_exec;
#[doc(hidden)]
pub mod cache;
#[doc(hidden)]
pub mod compare;
#[doc(hidden)]
pub mod contracts;
#[doc(hidden)]
pub mod dataflow;
#[doc(hidden)]
pub mod deadline;
#[doc(hidden)]
pub mod discover;
#[doc(hidden)]
pub mod doctor;
#[doc(hidden)]
pub mod exec;
#[doc(hidden)]
pub mod git;
#[doc(hidden)]
pub mod git_diff;
#[doc(hidden)]
pub mod language;
#[doc(hidden)]
pub mod matcher;
#[doc(hidden)]
pub mod metrics;
#[doc(hidden)]
pub mod mutation;
#[doc(hidden)]
pub mod observed;
#[doc(hidden)]
pub mod oidc;
#[doc(hidden)]
pub mod packs;
#[doc(hidden)]
pub mod perf;
#[doc(hidden)]
pub mod results_import;
#[doc(hidden)]
pub mod runner;
#[doc(hidden)]
pub mod runtime;
#[doc(hidden)]
pub mod sched;
#[doc(hidden)]
pub mod telemetry;
#[doc(hidden)]
pub mod term;
