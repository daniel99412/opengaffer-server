//! Headless, deterministic, end-to-end season demo for OpenGaffer.
//!
//! The demo is an in-memory vertical slice: it generates fictional clubs and
//! players from a seed, runs a transfer window, plays a full single
//! round-robin, then runs a two-legged Liguilla for the top eight and prints a
//! report. No database, network or clock is involved, so the same seed always
//! produces the same season.
//!
//! ```bash
//! cargo run -p gaffer-demo
//! cargo run -p gaffer-demo -- --seed 7
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt::Write;

mod artifact;
mod cup;
mod error;
mod league;
mod market;
mod model;
mod persist;
mod report;
mod rng;
mod world;

pub use error::DemoError;
pub use model::{
    ClubSummary, CupReport, CupTieReport, DemoConfig, ScorerLine, SeasonReport, TableLine,
    TransferRecord,
};
pub use persist::{PersistSummary, persist_season};
pub use report::render;

use artifact::SeasonArtifacts;
use gaffer_sim::Position;

/// Minimum number of clubs that still makes a top-eight Liguilla possible.
const MIN_CLUBS: usize = 8;

/// Runs the whole demo and returns the structured season report.
///
/// # Errors
///
/// Returns [`DemoError`] when the club count is outside `8..=20` or when the
/// rules or match engines reject generated input.
pub fn run_demo(config: DemoConfig) -> Result<SeasonReport, DemoError> {
    Ok(play(config)?.report)
}

/// Plays the season and keeps the in-memory world plus per-match artifacts.
///
/// The report is rendered for humans; the extra artifacts are what
/// [`persist_season`] needs to write the same season to PostgreSQL.
pub(crate) fn play(config: DemoConfig) -> Result<SeasonArtifacts, DemoError> {
    if config.clubs < MIN_CLUBS {
        return Err(DemoError::InvalidConfig(format!(
            "at least {MIN_CLUBS} clubs are required for a top-eight Liguilla"
        )));
    }
    if config.clubs > world::max_clubs() {
        return Err(DemoError::InvalidConfig(format!(
            "at most {} clubs are supported by the demo name pool",
            world::max_clubs()
        )));
    }

    let mut world = world::World::generate(config.seed, config.clubs);
    let (transfers, transfer_moves) = market::run_transfer_window(&mut world, config.seed);

    let mut tally = vec![0u32; world.players.len()];
    let league = league::play_league(&mut world, config.seed, &mut tally)?;
    let (cup, cup_matches, cup_played) =
        cup::play_cup(&mut world, config.seed, &league.top_eight, &mut tally)?;

    let top_scorers = top_scorers(&world, &tally);
    let club_summaries = club_summaries(&world);
    let champion = cup.champion.clone();

    let mut report = SeasonReport {
        seed: config.seed,
        clubs: config.clubs,
        transfers,
        table: league.table,
        top_scorers,
        cup,
        champion,
        league_matches: league.matches,
        cup_matches,
        goals: league.goals,
        yellow_cards: league.yellow_cards,
        red_cards: league.red_cards,
        injuries: league.injuries,
        digest: String::new(),
        club_summaries,
    };
    report.digest = season_digest(&report);

    let mut matches = league.played;
    matches.extend(cup_played);

    Ok(SeasonArtifacts {
        report,
        world,
        matches,
        transfers: transfer_moves,
    })
}

/// Stable 64-bit FNV-1a digest of the season's results, as 16 hex digits.
///
/// The digest covers the final table, scorers, transfers, bracket, champion
/// and match totals; it does not include the seed directly, so it only changes
/// when the simulated season changes.
pub fn season_digest(report: &SeasonReport) -> String {
    let mut canonical = String::new();

    for row in &report.table {
        let _ = writeln!(
            canonical,
            "T|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            row.position,
            row.club,
            row.played,
            row.won,
            row.drawn,
            row.lost,
            row.goals_for,
            row.goals_against,
            row.points
        );
    }
    for scorer in &report.top_scorers {
        let _ = writeln!(
            canonical,
            "S|{}|{}|{}",
            scorer.player, scorer.club, scorer.goals
        );
    }
    for transfer in &report.transfers {
        let _ = writeln!(
            canonical,
            "X|{}|{}|{}|{}",
            transfer.player, transfer.from, transfer.to, transfer.fee
        );
    }
    for tie in &report.cup.ties {
        let _ = writeln!(
            canonical,
            "K|{}|{}|{}|{}|{}|{}|{}|{}",
            tie.round,
            tie.home,
            tie.away,
            tie.legs.first().map_or(0, |leg| leg.0),
            tie.legs.first().map_or(0, |leg| leg.1),
            tie.legs.get(1).map_or(0, |leg| leg.0),
            tie.legs.get(1).map_or(0, |leg| leg.1),
            tie.winner
        );
    }
    let _ = writeln!(
        canonical,
        "C|{}|{}|{}|{}",
        report.champion.as_deref().unwrap_or("none"),
        report.league_matches,
        report.cup_matches,
        report.goals
    );

    format!("{:016x}", fnv1a_64(canonical.as_bytes()))
}

fn top_scorers(world: &world::World, tally: &[u32]) -> Vec<ScorerLine> {
    let mut order: Vec<usize> = (0..world.players.len())
        .filter(|&player| tally[player] > 0)
        .collect();
    order.sort_by(|&left, &right| {
        tally[right]
            .cmp(&tally[left])
            .then_with(|| world.players[left].name.cmp(&world.players[right].name))
            .then_with(|| left.cmp(&right))
    });

    order
        .into_iter()
        .take(10)
        .map(|player| {
            let player_ref = &world.players[player];
            let club = player_ref
                .club
                .and_then(|index| world.clubs.get(index))
                .map_or_else(|| "Free agent".to_owned(), |club| club.name.clone());
            ScorerLine {
                player: player_ref.name.clone(),
                club,
                goals: tally[player],
            }
        })
        .collect()
}

fn club_summaries(world: &world::World) -> Vec<ClubSummary> {
    world
        .clubs
        .iter()
        .enumerate()
        .map(|(index, club)| ClubSummary {
            club: club.name.clone(),
            players: club.squad.len(),
            goalkeepers: world.position_count(index, Position::Goalkeeper),
            budget: club.budget,
            wage_bill: world.squad_wage(index),
        })
        .collect()
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
