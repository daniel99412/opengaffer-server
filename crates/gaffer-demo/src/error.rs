//! Error type for the demo pipeline.

use std::fmt;

use gaffer_rules::RuleError;
use gaffer_sim::SimError;

/// Something went wrong while building or simulating the demo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoError {
    /// The requested configuration is not supported.
    InvalidConfig(String),
    /// The rules engine rejected a definition or result.
    Rules(String),
    /// The match engine rejected an input.
    Sim(String),
}

impl fmt::Display for DemoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(reason) => write!(formatter, "invalid configuration: {reason}"),
            Self::Rules(reason) => write!(formatter, "rules error: {reason}"),
            Self::Sim(reason) => write!(formatter, "simulation error: {reason}"),
        }
    }
}

impl std::error::Error for DemoError {}

impl From<RuleError> for DemoError {
    fn from(error: RuleError) -> Self {
        Self::Rules(error.to_string())
    }
}

impl From<SimError> for DemoError {
    fn from(error: SimError) -> Self {
        Self::Sim(error.to_string())
    }
}
