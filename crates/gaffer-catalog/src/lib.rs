//! Ingesta, normalización, ratings y data packs.
//!
//! The crate currently ships a deterministic demo builder: [`build_demo_pack`]
//! produces a self-contained, fictional Mexico data pack (Liga MX, Copa MX and
//! the Sub-21/Sub-19 mirror teams), [`write_demo_pack`] serialises it as pretty
//! JSON under `catalog/seed/`, and [`load_data_pack`] reads that layout back
//! into a validated [`DataPack`].
//!
//! The same types are meant to feed the PostgreSQL catalog later, so every
//! derived row keeps its provenance (`source`, `method`, `confidence`) and every
//! rule set is stored as a [`gaffer_rules::CompetitionDefinition`] that passes
//! [`gaffer_rules::CompetitionDefinition::validate`].
//!
//! Everything is a pure function of a seed: no clock, no network, no database.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod error;
mod generate;
mod load;
mod model;
mod util;
mod write;

pub use error::CatalogError;
pub use generate::{DEFAULT_SEED, build_demo_pack};
pub use load::load_data_pack;
pub use model::*;
pub use write::write_demo_pack;

/// Fixed creation timestamp written into the manifest and the rules.
///
/// A data pack must be reproducible, so the builder never reads the wall clock.
pub const FIXED_CREATED_AT: &str = "2026-01-01T00:00:00Z";
