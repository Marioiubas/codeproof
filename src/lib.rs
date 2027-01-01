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
//! * [`rules`]: the rule registry, the one source of every rule's id, name,
//!   severity, languages, examples and false-positive notes.
//! * [`schemas`]: the JSON Schema of every artifact (also committed under
//!   `schemas/`).
//! * [`mcp`]: the stdio MCP server, and [`lsp`], the stdio language server.
//! * [`annotations`]: scan findings as GitHub Actions annotations or a GitLab
//!   Code Quality report.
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

/// Takes the place of the standard macro in the whole crate, whose panic
/// ended a run with exit 2 when nobody read standard error any more.
macro_rules! eprintln {
    ($($arg:tt)*) => {
        $crate::term::tell(format_args!($($arg)*))
    };
}

pub mod accept;
pub mod annotations;
pub mod api;
pub mod api_http;
pub mod config;
pub mod html;
#[doc(hidden)]
pub mod index;
pub mod lsp;
pub mod mcp;
pub mod model;
pub mod report;
pub mod rules;
pub mod sarif;
pub mod schemas;
#[doc(hidden)]
pub mod signer;
mod source_map;
pub(crate) mod unasserted;
pub mod verifier;
#[doc(hidden)]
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
pub mod confined;
#[doc(hidden)]
pub mod contracts;
#[doc(hidden)]
pub mod dataflow;
mod dead_names;
#[doc(hidden)]
pub mod deadline;
#[doc(hidden)]
pub mod discover;
#[doc(hidden)]
pub mod doctor;
pub mod earlier;
#[doc(hidden)]
pub mod exec;
mod exit_path;
#[doc(hidden)]
pub mod fuzzing;
#[doc(hidden)]
pub mod git;
#[doc(hidden)]
pub mod git_diff;
mod go_json;
#[doc(hidden)]
pub mod interrupt;
#[doc(hidden)]
pub mod language;
mod limitations;
mod listing;
#[doc(hidden)]
pub mod matcher;
#[doc(hidden)]
pub mod metrics;
#[doc(hidden)]
pub mod mutation;
mod node_run;
mod not_again;
#[doc(hidden)]
pub mod observed;
pub mod observed_match;
#[doc(hidden)]
pub mod oidc;
#[doc(hidden)]
pub mod output;
#[doc(hidden)]
pub mod packs;
#[doc(hidden)]
pub mod paths;
#[doc(hidden)]
pub mod perf;
mod plain;
#[doc(hidden)]
pub mod results_import;
mod results_xml;
#[doc(hidden)]
mod revision;
pub(crate) mod run_config;
pub(crate) mod run_lines;
mod run_outcome;
pub mod runner;
#[doc(hidden)]
pub mod runtime;
#[doc(hidden)]
pub mod sched;
mod shell;
#[doc(hidden)]
pub mod telemetry;
#[doc(hidden)]
pub mod term;
/// Iterative syntax-tree traversal (heap, not call stack).
pub mod walk;
mod zero_tests;
