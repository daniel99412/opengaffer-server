//! Canonical fingerprinting of a match report.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::SimError;
use crate::model::{Card, Injury, MatchEvent, MatchReport, Scorer};

/// The subset of a report covered by [`MatchReport::trace_hash`].
///
/// The fingerprint deliberately excludes the hash itself and keeps a fixed
/// field order, so it never depends on map iteration or serialisation order.
#[derive(Serialize)]
struct DigestView<'a> {
    home_goals: u8,
    away_goals: u8,
    events: &'a [MatchEvent],
    home_scorers: &'a [Scorer],
    away_scorers: &'a [Scorer],
    injuries: &'a [Injury],
    cards: &'a [Card],
}

/// Computes the stable SHA-256 fingerprint of a report.
pub(crate) fn trace_hash(report: &MatchReport) -> Result<String, SimError> {
    let view = DigestView {
        home_goals: report.home_goals,
        away_goals: report.away_goals,
        events: &report.events,
        home_scorers: &report.home_scorers,
        away_scorers: &report.away_scorers,
        injuries: &report.injuries,
        cards: &report.cards,
    };

    let bytes =
        serde_json::to_vec(&view).map_err(|error| SimError::Serialization(error.to_string()))?;
    let digest = Sha256::digest(&bytes);

    Ok(to_hex(&digest))
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);

    for &byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }

    output
}
