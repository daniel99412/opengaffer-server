//! Ingesta, normalización, ratings y data packs.
//!
//! The crate ships two builders:
//!
//! - [`build_demo_pack`] produces a self-contained, fictional Mexico data pack
//!   (Liga MX, Copa MX and the Sub-21/Sub-19 mirror teams). It is deterministic
//!   in a seed and kept as the offline demo.
//! - [`build_real_pack`] normalizes local open-data fixtures loaded through
//!   [`load_real_sources`] (OpenFootball + Wikidata) into the same [`DataPack`]
//!   model, attaching [`Provenance`] to every imported row.
//!
//! [`write_data_pack`] serialises either pack as pretty JSON under a directory
//! and [`load_data_pack`] reads that layout back into a validated [`DataPack`].
//! Every rule set is stored as a [`gaffer_rules::CompetitionDefinition`] that
//! passes [`gaffer_rules::CompetitionDefinition::validate`].
//!
//! Everything is a pure function of a seed and local files: no clock, no
//! network, no database.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod budget;
mod error;
mod generate;
mod load;
mod model;
mod real;
mod source;
mod util;
mod write;

pub use error::CatalogError;
pub use generate::{DEFAULT_SEED, build_demo_pack};
pub use load::load_data_pack;
pub use model::*;
pub use real::{REAL_RATING_MODEL, build_real_pack};
pub use source::{
    Ingested, OpenFootballAdapter, OpenFootballClub, OpenFootballCompetition, OpenFootballData,
    OpenFootballMatch, OpenFootballScore, RealSources, SourceAdapter, WikidataAdapter,
    WikidataClaim, WikidataData, WikidataDatavalue, WikidataEntity, WikidataLabel,
    WikidataQuantity, WikidataSnak, load_real_sources, normalize_time,
};
pub use write::{write_data_pack, write_demo_pack};

/// Fixed creation timestamp written into the manifest and the rules.
///
/// A data pack must be reproducible, so the builder never reads the wall clock.
pub const FIXED_CREATED_AT: &str = "2026-01-01T00:00:00Z";
