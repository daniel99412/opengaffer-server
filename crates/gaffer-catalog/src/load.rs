//! Reads a serialised data pack from disk.
//!
//! [`load_data_pack`] is the inverse of [`crate::write_demo_pack`]: it reads the
//! layout written under `catalog/seed/`, rebuilds a [`DataPack`] and validates
//! it (row counts, content checksum and every competition rule set). The
//! loader never touches the network, the clock or a database.

use std::fs;
use std::io;
use std::path::Path;

use serde::de::DeserializeOwned;

use crate::error::CatalogError;
use crate::model::{
    Club, Competition, ContractSeed, DataPack, Manifest, Nation, Person, Rating, Team,
};

/// Loads and validates a data pack from the directory `dir`.
///
/// The directory must contain the files written by
/// [`crate::write_demo_pack`]: `manifest.json`, one JSON file per entity and
/// (optionally) the `rules/<slug>.json` copies. A missing directory or file is
/// reported as [`CatalogError::MissingFile`]; malformed JSON, mismatched counts
/// or a checksum mismatch are reported as [`CatalogError::InvalidPack`].
pub fn load_data_pack(dir: impl AsRef<Path>) -> Result<DataPack, CatalogError> {
    let dir = dir.as_ref();
    if !dir.is_dir() {
        return Err(CatalogError::MissingFile {
            path: dir.to_path_buf(),
        });
    }

    let manifest: Manifest = read_json(&dir.join("manifest.json"))?;
    let nations: Vec<Nation> = read_json(&dir.join("nations.json"))?;
    let competitions: Vec<Competition> = read_json(&dir.join("competitions.json"))?;
    let clubs: Vec<Club> = read_json(&dir.join("clubs.json"))?;
    let teams: Vec<Team> = read_json(&dir.join("teams.json"))?;
    let people: Vec<Person> = read_json(&dir.join("people.json"))?;
    let contracts: Vec<ContractSeed> = read_json(&dir.join("contracts.json"))?;
    let ratings: Vec<Rating> = read_json(&dir.join("ratings.json"))?;

    let pack = DataPack {
        manifest,
        nations,
        competitions,
        clubs,
        teams,
        people,
        contracts,
        ratings,
    };

    pack.validate()?;

    Ok(pack)
}

/// Reads and deserialises one JSON file of the pack.
fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, CatalogError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            return Err(CatalogError::MissingFile {
                path: path.to_path_buf(),
            });
        }
        Err(source) => {
            return Err(CatalogError::Io {
                operation: "read file",
                path: path.to_path_buf(),
                source,
            });
        }
    };

    serde_json::from_str(&text).map_err(|error| CatalogError::InvalidPack {
        reason: format!("`{}` is not valid JSON: {error}", path.display()),
    })
}
