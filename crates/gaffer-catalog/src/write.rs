//! Serialisation of a data pack as pretty JSON.

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::error::CatalogError;
use crate::model::DataPack;

/// Writes every file of `pack` under `dir`.
///
/// The layout is stable: one JSON file per entity, one manifest and one rule
/// file per competition (`rules/<slug>.json`). Files are written in a fixed
/// order with a trailing newline, and the input vectors are already sorted and
/// deterministic, so repeated runs produce identical bytes.
pub fn write_demo_pack(pack: &DataPack, dir: &Path) -> Result<(), CatalogError> {
    create_dir(dir)?;

    write_json(&dir.join("manifest.json"), &pack.manifest)?;
    write_json(&dir.join("nations.json"), &pack.nations)?;
    write_json(&dir.join("competitions.json"), &pack.competitions)?;
    write_json(&dir.join("clubs.json"), &pack.clubs)?;
    write_json(&dir.join("teams.json"), &pack.teams)?;
    write_json(&dir.join("people.json"), &pack.people)?;
    write_json(&dir.join("contracts.json"), &pack.contracts)?;
    write_json(&dir.join("ratings.json"), &pack.ratings)?;

    let rules_dir = dir.join("rules");
    create_dir(&rules_dir)?;
    for competition in &pack.competitions {
        write_json(
            &rules_dir.join(format!("{}.json", competition.slug)),
            &competition.definition,
        )?;
    }

    Ok(())
}

fn create_dir(path: &Path) -> Result<(), CatalogError> {
    fs::create_dir_all(path).map_err(|source| CatalogError::Io {
        operation: "create directory",
        path: path.to_path_buf(),
        source,
    })
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), CatalogError> {
    let mut json = serde_json::to_string_pretty(value)?;
    json.push('\n');

    fs::write(path, json).map_err(|source| CatalogError::Io {
        operation: "write file",
        path: path.to_path_buf(),
        source,
    })
}
