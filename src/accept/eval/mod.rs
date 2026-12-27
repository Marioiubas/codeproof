//! Evaluation adapters that produce acceptance evidence for models, agents
//! and datasets.
//!
//! Each adapter reads recorded artifacts (predictions, traces, datasets),
//! not live systems, so a result can be reproduced from its inputs: every
//! report lists them with their digests in `sources`.

pub mod adversarial;
pub mod agent;
pub mod dataset;
pub mod judge;
mod literal;
pub mod model;
mod numbers;
pub mod otel;
mod otel_read;
pub mod serving;
mod text_forms;
