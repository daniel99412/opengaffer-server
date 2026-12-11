//! Headless, deterministic, end-to-end career demo for OpenGaffer.
//!
//! The demo is an in-memory vertical slice: it generates fictional clubs and
//! players from a seed, then runs a multi-season career with transfer windows,
//! league and Liguilla football, contracts, development, youth intake,
//! finances and board confidence. No database, network or clock is involved,
//! so the same seed and arguments always produce the same career.
//!
//! ```bash
//! cargo run -p gaffer-demo
//! cargo run -p gaffer-demo -- --seed 7 --seasons 5
//! cargo run -p gaffer-demo -- --seasons 1
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt::Write;

mod artifact;
mod career;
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
    BestSigning, BoardUpdate, CareerReport, ClubFinance, ClubSummary, ClubTitles, ContractEvent,
    ContractKind, CupReport, CupTieReport, DemoConfig, DevelopmentEvent, ScorerLine, SeasonReport,
    TableLine, TransferRecord, YouthSigning,
};
pub use persist::{
    CreateWorldSummary, PersistSummary, SeasonSummary, create_world, persist_season,
};
pub use report::{render, render_career};

use artifact::{SeasonArtifacts, SeasonCore};
use gaffer_sim::Position;
use world::World;

/// Minimum number of clubs that still makes a top-eight Liguilla possible.
const MIN_CLUBS: usize = 8;

/// Maximum career length accepted by the demo.
const MAX_SEASONS: usize = 10;

/// Runs a full career and returns the structured report.
///
/// # Errors
///
/// Returns [`DemoError`] when the club count is outside `8..=20`, the season
/// count is outside `1..=10`, or the rules or match engines reject generated
/// input.
pub fn run_career(config: DemoConfig) -> Result<CareerReport, DemoError> {
    career::run(config)
}

/// Runs a one-season demo and returns that season's report.
///
/// The [`DemoConfig::seasons`] field is ignored here; use [`run_career`] for
/// multiple seasons.
///
/// # Errors
///
/// Returns [`DemoError`] when the club count is outside `8..=20` or the rules
/// or match engines reject generated input.
pub fn run_demo(config: DemoConfig) -> Result<SeasonReport, DemoError> {
    let mut career = run_career(DemoConfig {
        seasons: 1,
        ..config
    })?;
    career
        .seasons
        .pop()
        .ok_or_else(|| DemoError::InvalidConfig("career produced no seasons".to_owned()))
}

/// Plays one season and keeps the in-memory world plus per-match artifacts.
///
/// The report is rendered for humans; the extra artifacts are what
/// [`persist_season`] needs to write the same season to PostgreSQL.
pub(crate) fn play(config: DemoConfig) -> Result<SeasonArtifacts, DemoError> {
    validate_clubs(config)?;

    let mut world = World::generate(config.seed, config.clubs);
    let core = play_core(&mut world, config.seed, 0)?;
    let SeasonCore {
        transfers,
        transfer_moves,
        table,
        top_scorers,
        cup,
        champion,
        league_matches,
        cup_matches,
        goals,
        yellow_cards,
        red_cards,
        injuries,
        matches,
        tally: _,
    } = core;

    let mut report = SeasonReport {
        season: 1,
        seed: config.seed,
        clubs: config.clubs,
        transfers,
        table,
        top_scorers,
        cup,
        champion,
        league_matches,
        cup_matches,
        goals,
        yellow_cards,
        red_cards,
        injuries,
        digest: String::new(),
        club_summaries: club_summaries(&world),
        finances: Vec::new(),
        board: Vec::new(),
        youth: Vec::new(),
        contracts: Vec::new(),
        development: Vec::new(),
    };
    report.digest = season_digest(&report);

    Ok(SeasonArtifacts {
        report,
        world,
        matches,
        transfers: transfer_moves,
    })
}

/// Runs the transfer window, league and Liguilla for one season.
pub(crate) fn play_core(
    world: &mut World,
    seed: u64,
    season: usize,
) -> Result<SeasonCore, DemoError> {
    let (transfers, transfer_moves) = market::run_transfer_window(world, seed, season);

    let mut tally = vec![0u32; world.players.len()];
    let league = league::play_league(world, seed, &mut tally)?;
    let (cup, cup_matches, cup_played) = cup::play_cup(world, seed, &league.top_eight, &mut tally)?;
    let champion = cup.champion.clone();
    let top_scorers = top_scorers(world, &tally);

    let mut matches = league.played;
    matches.extend(cup_played);

    Ok(SeasonCore {
        transfers,
        transfer_moves,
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
        matches,
        tally,
    })
}

/// Validates the full demo configuration.
pub(crate) fn validate_config(config: DemoConfig) -> Result<(), DemoError> {
    validate_clubs(config)?;
    if !(1..=MAX_SEASONS).contains(&config.seasons) {
        return Err(DemoError::InvalidConfig(format!(
            "seasons must be between 1 and {MAX_SEASONS}"
        )));
    }
    Ok(())
}

fn validate_clubs(config: DemoConfig) -> Result<(), DemoError> {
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
    Ok(())
}

/// Stable 64-bit FNV-1a digest of the season's results, as 16 hex digits.
///
/// The digest covers the final table, scorers, transfers, bracket, champion,
/// match totals and the career systems (finances, board, youth, contracts and
/// development). It does not include the seed directly, so it only changes
/// when the simulated season changes.
pub fn season_digest(report: &SeasonReport) -> String {
    let mut canonical = String::new();

    let _ = writeln!(canonical, "N|{}", report.season);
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
            "X|{}|{}|{}|{}|{}",
            transfer.season, transfer.player, transfer.from, transfer.to, transfer.fee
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
    for finance in &report.finances {
        let _ = writeln!(
            canonical,
            "F|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            finance.club,
            finance.position,
            finance.matchday,
            finance.prize,
            finance.sponsorship,
            finance.wages,
            finance.transfers,
            finance.net,
            finance.budget
        );
    }
    for update in &report.board {
        let _ = writeln!(
            canonical,
            "B|{}|{}|{}|{}|{}",
            update.club, update.target, update.position, update.delta, update.confidence
        );
    }
    for signing in &report.youth {
        let _ = writeln!(
            canonical,
            "Y|{}|{}|{}|{}|{}",
            signing.club, signing.player, signing.age, signing.ability, signing.potential
        );
    }
    for event in &report.contracts {
        let _ = writeln!(
            canonical,
            "C|{}|{}|{}",
            event.club,
            event.player,
            event.kind.label()
        );
    }
    for change in &report.development {
        let _ = writeln!(
            canonical,
            "D|{}|{}|{}|{}|{}",
            change.club, change.player, change.age, change.from, change.to
        );
    }
    let _ = writeln!(
        canonical,
        "Z|{}|{}|{}|{}",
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

pub(crate) fn club_summaries(world: &world::World) -> Vec<ClubSummary> {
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
