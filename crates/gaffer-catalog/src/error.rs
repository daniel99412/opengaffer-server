//! Errors raised while building or writing a data pack.

use std::io;
use std::path::PathBuf;

/// Everything that can go wrong while building or writing a data pack.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    /// A filesystem operation failed.
    #[error("failed to {operation} `{path}`: {source}")]
    Io {
        /// Human-readable operation that failed, for example `write file`.
        operation: &'static str,
        /// Path the operation was applied to.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// A file or directory of the data pack does not exist.
    #[error("catalog file not found: `{path}`")]
    MissingFile {
        /// Path that could not be found.
        path: PathBuf,
    },

    /// The pack on disk is incomplete or inconsistent.
    #[error("invalid data pack: {reason}")]
    InvalidPack {
        /// Human-readable description of the inconsistency.
        reason: String,
    },

    /// A source fixture is missing required data or is inconsistent.
    #[error("invalid source `{adapter}` at `{path}`: {reason}")]
    InvalidSource {
        /// Adapter identifier (`openfootball`, `wikidata`).
        adapter: &'static str,
        /// File the adapter tried to read.
        path: PathBuf,
        /// Human-readable description of the problem.
        reason: String,
    },

    /// JSON serialisation or deserialisation failed.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// A competition rule set did not pass [`gaffer_rules`] validation.
    #[error("rule set for competition `{competition}` is invalid: {source}")]
    InvalidRules {
        /// Slug of the competition whose rule set is invalid.
        competition: String,
        /// Validation error reported by the rules engine.
        #[source]
        source: gaffer_rules::RuleError,
    },
}
