//! Single round-robin league season.

use gaffer_rules::{
    DecidedBy, Legs, MatchResult, Points, Table, TeamId, Tiebreaker, rank_table, round_robin,
};
use gaffer_sim::{CardKind, MatchInput, TeamSide, simulate};

use crate::artifact::PlayedMatch;
use crate::error::DemoError;
use crate::model::TableLine;
use crate::rng::mix_seed;
use crate::world::World;

/// Result of playing the league phase.
pub(crate) struct LeagueOutcome {
    /// Final standings, best first.
    pub(crate) table: Vec<TableLine>,
    /// The eight qualified teams in table order.
    pub(crate) top_eight: Vec<TeamId>,
    /// Fixtures played.
    pub(crate) matches: usize,
    /// Every played fixture with its engine report, in playing order.
    pub(crate) played: Vec<PlayedMatch>,
    /// Goals scored.
    pub(crate) goals: u32,
    /// Yellow cards.
    pub(crate) yellow_cards: u32,
    /// Red cards.
    pub(crate) red_cards: u32,
    /// Injuries.
    pub(crate) injuries: u32,
}

/// Plays every league fixture and ranks the final table.
pub(crate) fn play_league(
    world: &mut World,
    seed: u64,
    tally: &mut [u32],
) -> Result<LeagueOutcome, DemoError> {
    let teams: Vec<TeamId> = world
        .clubs
        .iter()
        .map(|club| TeamId::new(club.id.clone()))
        .collect();
    let fixtures = round_robin(&teams, Legs::Single)?;

    let mut results = Vec::with_capacity(fixtures.len());
    let mut played = Vec::with_capacity(fixtures.len());
    let mut goals = 0u32;
    let mut yellow_cards = 0u32;
    let mut red_cards = 0u32;
    let mut injuries = 0u32;

    for (index, fixture) in fixtures.iter().enumerate() {
        let home = world.club_index(fixture.home.as_str()).ok_or_else(|| {
            DemoError::InvalidConfig("fixture team is not in the world".to_owned())
        })?;
        let away = world.club_index(fixture.away.as_str()).ok_or_else(|| {
            DemoError::InvalidConfig("fixture team is not in the world".to_owned())
        })?;

        let input = MatchInput {
            home: world.snapshot(home),
            away: world.snapshot(away),
            seed: mix_seed(seed, 0x1000_0000 + index as u64),
        };
        let report = simulate(&input)?;

        played.push(PlayedMatch {
            round: i32::try_from(fixture.round).unwrap_or(i32::MAX),
            leg: i16::from(fixture.leg),
            home_club: fixture.home.to_string(),
            away_club: fixture.away.to_string(),
            report: report.clone(),
        });

        results.push(MatchResult {
            home: fixture.home.clone(),
            away: fixture.away.clone(),
            home_goals: report.home_goals,
            away_goals: report.away_goals,
            decided_by: DecidedBy::Normal,
            penalties: None,
        });

        goals += u32::from(report.home_goals) + u32::from(report.away_goals);
        yellow_cards += report
            .cards
            .iter()
            .filter(|card| card.kind == CardKind::Yellow)
            .count() as u32;
        red_cards += report
            .cards
            .iter()
            .filter(|card| card.kind == CardKind::Red)
            .count() as u32;
        injuries += report.injuries.len() as u32;

        world.tally_goals(&report, tally);
        world.tick_availability(home);
        world.tick_availability(away);
        world.apply_match(TeamSide::Home, &report, input.seed);
        world.apply_match(TeamSide::Away, &report, input.seed);
    }

    let raw = Table::from_results(&teams, &results, Points::default());
    let ranked = rank_table(
        &[Tiebreaker::GoalDifference, Tiebreaker::GoalsFor],
        raw.rows,
        &results,
        seed,
    )?;

    let mut table = Vec::with_capacity(ranked.rows.len());
    for row in &ranked.rows {
        let club = world
            .club_by_id(row.team.as_str())
            .map_or_else(|| row.team.to_string(), |club| club.name.clone());
        table.push(TableLine {
            position: row.position,
            club,
            played: row.played,
            won: row.won,
            drawn: row.drawn,
            lost: row.lost,
            goals_for: row.goals_for,
            goals_against: row.goals_against,
            goal_difference: row.goal_difference(),
            points: row.points,
        });
    }

    let top_eight: Vec<TeamId> = ranked
        .rows
        .iter()
        .take(8)
        .map(|row| row.team.clone())
        .collect();

    Ok(LeagueOutcome {
        table,
        top_eight,
        matches: fixtures.len(),
        played,
        goals,
        yellow_cards,
        red_cards,
        injuries,
    })
}
