//! Pure, deterministic football match engine for OpenGaffer.
//!
//! The crate is deliberately side-effect free: no database, network, clock or
//! file access. Given the same [`MatchInput`], [`simulate`] always produces a
//! byte-identical [`MatchReport`] and `trace_hash`.
//!
//! # Model
//!
//! - Each [`TeamSnapshot`] supplies a squad; the engine deterministically picks
//!   the best eleven by position and ability.
//! - Team strength is split into attack and defence ratings. Expected goals
//!   follow a strength ratio with a modest home advantage, are sampled from a
//!   capped Poisson distribution, and stay in a plausible football range.
//! - Goals, penalties, own goals, bookings, red cards and injuries are planned
//!   in chronological order. Scorers are weighted by position and ability, and
//!   injured or sent-off players take no further part.
//! - The report fingerprint is a SHA-256 over a canonical view of the report,
//!   so it never depends on map iteration or wall-clock time.
//!
//! # Example
//!
//! ```
//! use gaffer_sim::{
//!     EventKind, MatchInput, PlayerSnapshot, Position, TeamSnapshot, simulate,
//! };
//!
//! fn side(id: &str) -> TeamSnapshot {
//!     let positions = [
//!         Position::Goalkeeper,
//!         Position::Defender,
//!         Position::Defender,
//!         Position::Defender,
//!         Position::Defender,
//!         Position::Midfielder,
//!         Position::Midfielder,
//!         Position::Midfielder,
//!         Position::Midfielder,
//!         Position::Forward,
//!         Position::Forward,
//!     ];
//!
//!     TeamSnapshot {
//!         id: id.to_owned(),
//!         name: id.to_owned(),
//!         players: positions
//!             .iter()
//!             .enumerate()
//!             .map(|(index, position)| PlayerSnapshot {
//!                 id: format!("{id}-{index}"),
//!                 name: format!("Player {index}"),
//!                 position: *position,
//!                 ability: 70,
//!             })
//!             .collect(),
//!     }
//! }
//!
//! let input = MatchInput {
//!     home: side("home"),
//!     away: side("away"),
//!     seed: 7,
//! };
//! let report = simulate(&input).expect("valid input");
//! assert_eq!(report.events.last().map(|event| event.kind), Some(EventKind::FullTime));
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod engine;
mod error;
mod model;
mod rng;
mod strength;
mod trace;
mod validate;

pub use engine::{merge_segments, simulate, simulate_segment};
pub use error::SimError;
pub use model::{
    Assist, Card, CardKind, EventKind, Formation, Injury, MatchEvent, MatchInput, MatchReport,
    MatchState, MatchStats, MatchTactics, Mentality, PlayerSnapshot, Position, Scorer,
    SegmentInput, SegmentReport, SideTactics, TeamId, TeamSide, TeamSnapshot, TeamStats,
};
pub use strength::select_best_xi;
