//! Wikidata adapter.
//!
//! The adapter reads a local JSON file of Wikidata-shaped entity rows
//! (`id`, `labels`, `claims`). It does not call the Wikidata API: callers
//! download a snapshot first and store it next to the OpenFootball fixture.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CatalogError;
use crate::model::SourceInfo;
use crate::source::{Ingested, SourceAdapter, is_iso_date, is_qid, read_source_json, unit_qid};

/// File name read by [`WikidataAdapter`].
pub const WIKIDATA_FILE: &str = "wikidata.json";

/// Adapter for a local Wikidata entity fixture.
#[derive(Debug, Clone, Copy, Default)]
pub struct WikidataAdapter;

impl SourceAdapter for WikidataAdapter {
    fn id(&self) -> &'static str {
        "wikidata"
    }

    fn info(&self) -> SourceInfo {
        SourceInfo {
            name: "Wikidata".to_owned(),
            url: "https://www.wikidata.org".to_owned(),
            license: "CC0-1.0".to_owned(),
            retrieved_at: None,
        }
    }

    fn ingest(&self, dir: &Path) -> Result<Ingested, CatalogError> {
        let path = dir.join(WIKIDATA_FILE);
        let data: WikidataData = read_source_json(self.id(), &path)?;
        data.validate()
            .map_err(|reason| CatalogError::InvalidSource {
                adapter: self.id(),
                path,
                reason,
            })?;
        Ok(Ingested::Wikidata(data))
    }
}

/// Text label in one language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikidataLabel {
    /// Language code (`es`, `en`).
    #[serde(default)]
    pub language: String,
    /// Label text.
    pub value: String,
}

/// Snak payload with the resolved value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WikidataDatavalue {
    /// Raw value: string, entity reference, time object or quantity object.
    pub value: Value,
}

/// Main snak of a claim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WikidataSnak {
    /// Snak datatype (`wikibase-item`, `time`, `quantity`, `string`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datatype: Option<String>,
    /// Resolved value, absent for `novalue`/`somevalue` snaks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datavalue: Option<WikidataDatavalue>,
}

/// A single Wikidata claim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WikidataClaim {
    /// Main snak carrying the value.
    pub mainsnak: WikidataSnak,
}

/// Parsed quantity and its unit QID.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WikidataQuantity<'a> {
    /// Numeric amount.
    pub amount: f64,
    /// Unit QID extracted from the unit URI, when present.
    pub unit: Option<&'a str>,
}

/// One Wikidata entity row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WikidataEntity {
    /// QID (`Q215522`).
    pub id: String,
    /// Labels keyed by language code.
    #[serde(default)]
    pub labels: BTreeMap<String, WikidataLabel>,
    /// Descriptions keyed by language code (not used for normalization).
    #[serde(default)]
    pub descriptions: BTreeMap<String, WikidataLabel>,
    /// Claims keyed by property id (`P569`).
    #[serde(default)]
    pub claims: BTreeMap<String, Vec<WikidataClaim>>,
}

impl WikidataEntity {
    /// Best available label: Spanish, then English, then any language.
    pub fn label(&self) -> Option<&str> {
        for language in ["es", "en"] {
            if let Some(label) = self.labels.get(language)
                && !label.value.trim().is_empty()
            {
                return Some(label.value.as_str());
            }
        }

        self.labels
            .values()
            .find(|label| !label.value.trim().is_empty())
            .map(|label| label.value.as_str())
    }

    /// Raw values of every claim for `property`.
    pub fn claim_values(&self, property: &str) -> Vec<&Value> {
        self.claims
            .get(property)
            .map(|claims| {
                claims
                    .iter()
                    .filter_map(|claim| claim.mainsnak.datavalue.as_ref().map(|value| &value.value))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Entity QIDs referenced by `property`.
    pub fn claim_item_ids(&self, property: &str) -> Vec<&str> {
        self.claim_values(property)
            .into_iter()
            .filter_map(|value| value.get("id").and_then(Value::as_str))
            .collect()
    }

    /// String values referenced by `property`.
    pub fn claim_strings(&self, property: &str) -> Vec<&str> {
        self.claim_values(property)
            .into_iter()
            .filter_map(Value::as_str)
            .collect()
    }

    /// First time claim normalized to `YYYY-MM-DD`.
    pub fn claim_time(&self, property: &str) -> Option<String> {
        self.claim_values(property)
            .into_iter()
            .find_map(|value| value.get("time").and_then(Value::as_str))
            .and_then(normalize_time)
    }

    /// Quantity claims for `property`.
    pub fn claim_quantities(&self, property: &str) -> Vec<WikidataQuantity<'_>> {
        self.claim_values(property)
            .into_iter()
            .filter_map(parse_quantity)
            .collect()
    }

    /// Returns `true` when the entity looks like a footballer.
    ///
    /// People carry a date of birth and/or a position; a club does not.
    pub fn is_person(&self) -> bool {
        !self.claim_item_ids("P569").is_empty() || !self.claim_item_ids("P413").is_empty()
    }

    /// Returns `true` when the entity looks like a football club.
    pub fn is_club(&self) -> bool {
        self.claim_item_ids("P31").contains(&"Q476028") || !self.claim_item_ids("P118").is_empty()
    }
}

/// Complete Wikidata payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WikidataData {
    /// Timestamp of the snapshot used for provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<String>,
    /// Entity rows.
    pub entities: Vec<WikidataEntity>,
}

impl WikidataData {
    /// Looks up an entity by QID.
    pub fn entity(&self, id: &str) -> Option<&WikidataEntity> {
        self.entities.iter().find(|entity| entity.id == id)
    }

    /// Builds an index from QID to entity.
    pub fn index(&self) -> HashMap<&str, &WikidataEntity> {
        self.entities
            .iter()
            .map(|entity| (entity.id.as_str(), entity))
            .collect()
    }

    /// Validates the fixture shape before normalization.
    pub fn validate(&self) -> Result<(), String> {
        if self.entities.is_empty() {
            return Err("fixture must contain at least one entity".to_owned());
        }

        let mut ids = HashSet::new();
        for entity in &self.entities {
            if !is_qid(&entity.id) {
                return Err(format!("invalid Wikidata id `{}`", entity.id));
            }
            if !ids.insert(entity.id.as_str()) {
                return Err(format!("duplicate entity `{}`", entity.id));
            }
            if entity.label().is_none() {
                return Err(format!("entity `{}` has no usable label", entity.id));
            }
            for property in entity.claims.keys() {
                if !is_property_id(property) {
                    return Err(format!(
                        "entity `{}` has invalid claim key `{property}`",
                        entity.id
                    ));
                }
            }
        }

        Ok(())
    }
}

/// Normalizes a Wikidata time value (`+1985-07-13T00:00:00Z`) to a date.
pub fn normalize_time(raw: &str) -> Option<String> {
    let raw = raw.strip_prefix('+').unwrap_or(raw);
    let date = raw.get(..10)?;
    is_iso_date(date).then(|| date.to_owned())
}

fn is_property_id(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('P') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_quantity(value: &Value) -> Option<WikidataQuantity<'_>> {
    let amount = match value.get("amount")? {
        Value::String(text) => text.parse::<f64>().ok()?,
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    let unit = value.get("unit").and_then(Value::as_str).and_then(unit_qid);

    Some(WikidataQuantity { amount, unit })
}
