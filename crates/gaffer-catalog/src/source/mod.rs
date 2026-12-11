//! Adapters that read local open-data fixtures into ingestion models.
//!
//! The importer never downloads anything: callers fetch the raw files first
//! (see `catalog/sources/README.md`) and point [`load_real_sources`] at the
//! directory that holds them. Each adapter owns one file:
//!
//! - [`OpenFootballAdapter`] reads `openfootball.json` (competition metadata,
//!   clubs and match results).
//! - [`WikidataAdapter`] reads `wikidata.json` (entity rows with labels and
//!   claims).
//!
//! Both adapters validate their payload before it reaches the builder, so a
//! malformed fixture fails as [`crate::CatalogError::InvalidSource`] instead of
//! silently producing a partial world.

use std::fs;
use std::io;
use std::path::Path;

use serde::de::DeserializeOwned;

use crate::error::CatalogError;
use crate::model::SourceInfo;

mod openfootball;
mod wikidata;

pub use openfootball::{
    OpenFootballAdapter, OpenFootballClub, OpenFootballCompetition, OpenFootballData,
    OpenFootballMatch, OpenFootballScore,
};
pub use wikidata::{
    WikidataAdapter, WikidataClaim, WikidataData, WikidataDatavalue, WikidataEntity, WikidataLabel,
    WikidataQuantity, WikidataSnak, normalize_time,
};

/// One ingestion adapter.
pub trait SourceAdapter {
    /// Stable adapter identifier written into row provenance.
    fn id(&self) -> &'static str;

    /// Manifest metadata for the source.
    fn info(&self) -> SourceInfo;

    /// Reads and validates the adapter payload from `dir`.
    fn ingest(&self, dir: &Path) -> Result<Ingested, CatalogError>;
}

/// Typed payload produced by an adapter.
#[derive(Debug, Clone)]
pub enum Ingested {
    /// Parsed OpenFootball fixture.
    OpenFootball(OpenFootballData),
    /// Parsed Wikidata entity fixture.
    Wikidata(WikidataData),
}

/// All source payloads needed by [`crate::build_real_pack`].
#[derive(Debug, Clone)]
pub struct RealSources {
    /// Competition, club and match data.
    pub openfootball: OpenFootballData,
    /// Entity rows used for clubs, people and nationalities.
    pub wikidata: WikidataData,
    /// Manifest entries for every input source.
    pub sources: Vec<SourceInfo>,
}

/// Loads and validates every adapter payload from `dir`.
///
/// `dir` must contain both `openfootball.json` and `wikidata.json`. The function
/// is pure filesystem I/O: no network, clock or database access.
pub fn load_real_sources(dir: impl AsRef<Path>) -> Result<RealSources, CatalogError> {
    let dir = dir.as_ref();
    if !dir.is_dir() {
        return Err(CatalogError::MissingFile {
            path: dir.to_path_buf(),
        });
    }

    let adapters: [&dyn SourceAdapter; 2] = [&OpenFootballAdapter, &WikidataAdapter];
    let mut sources = Vec::with_capacity(adapters.len());
    let mut openfootball = None;
    let mut wikidata = None;

    for adapter in adapters {
        let mut info = adapter.info();
        match adapter.ingest(dir)? {
            Ingested::OpenFootball(data) => {
                info.retrieved_at = data.retrieved_at.clone();
                openfootball = Some(data);
            }
            Ingested::Wikidata(data) => {
                info.retrieved_at = data.retrieved_at.clone();
                wikidata = Some(data);
            }
        }
        sources.push(info);
    }

    let openfootball = openfootball.ok_or_else(|| CatalogError::InvalidSource {
        adapter: "openfootball",
        path: dir.join("openfootball.json"),
        reason: "adapter did not produce an OpenFootball payload".to_owned(),
    })?;
    let wikidata = wikidata.ok_or_else(|| CatalogError::InvalidSource {
        adapter: "wikidata",
        path: dir.join("wikidata.json"),
        reason: "adapter did not produce a Wikidata payload".to_owned(),
    })?;

    Ok(RealSources {
        openfootball,
        wikidata,
        sources,
    })
}

/// Reads one source file as JSON, mapping I/O and parse failures to catalog errors.
pub(crate) fn read_source_json<T: DeserializeOwned>(
    source: &'static str,
    path: &Path,
) -> Result<T, CatalogError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(CatalogError::MissingFile {
                path: path.to_path_buf(),
            });
        }
        Err(source_error) => {
            return Err(CatalogError::Io {
                operation: "read source file",
                path: path.to_path_buf(),
                source: source_error,
            });
        }
    };

    serde_json::from_str(&text).map_err(|error| CatalogError::InvalidSource {
        adapter: source,
        path: path.to_path_buf(),
        reason: format!("not valid JSON: {error}"),
    })
}

/// Returns `true` when `value` is a `YYYY-MM-DD` date.
pub(crate) fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }

    let year = value[0..4].parse::<u32>().ok();
    let month = value[5..7].parse::<u32>().ok();
    let day = value[8..10].parse::<u32>().ok();

    matches!(year, Some(1900..=2100))
        && matches!(month, Some(1..=12))
        && matches!(day, Some(1..=31))
}

/// Returns `true` when `value` looks like a Wikidata QID (`Q` plus digits).
pub(crate) fn is_qid(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('Q') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// Extracts the QID from a Wikidata unit URI (`.../entity/Q174728`).
pub(crate) fn unit_qid(unit: &str) -> Option<&str> {
    let candidate = unit.rsplit('/').next()?;
    is_qid(candidate).then_some(candidate)
}
