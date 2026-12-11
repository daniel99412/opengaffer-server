//! Canonical fingerprinting of a match report.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::SimError;
use crate::model::{Assist, Card, Injury, MatchEvent, MatchReport, MatchStats, Scorer};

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
    stats: &'a MatchStats,
    assists: &'a [Assist],
}

/// The outcome-only subset used to derive extra deterministic streams.
///
/// It excludes the stats and assists so the derived seed never depends on the
/// values those streams produce.
#[derive(Serialize)]
struct OutcomeView<'a> {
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
        stats: &report.stats,
        assists: &report.assists,
    };

    let bytes =
        serde_json::to_vec(&view).map_err(|error| SimError::Serialization(error.to_string()))?;
    let digest = Sha256::digest(&bytes);

    Ok(to_hex(&digest))
}

/// Derives a deterministic seed for a secondary stream from the match seed and
/// the finished outcome.
pub(crate) fn derive_seed(seed: u64, report: &MatchReport) -> Result<u64, SimError> {
    let view = OutcomeView {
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

    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(bytes);
    let digest = hasher.finalize();

    let mut word = [0u8; 8];
    word.copy_from_slice(&digest[..8]);

    Ok(u64::from_le_bytes(word))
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
