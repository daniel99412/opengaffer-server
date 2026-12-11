//! Two-legged Liguilla bracket for the top eight.

use gaffer_rules::{
    AggregateDecision, AggregateRules, BracketSide, DecidedBy, Legs, MatchResult, Seeding, TeamId,
    knockout_bracket, resolve_aggregate,
};
use gaffer_sim::{MatchInput, MatchReport, TeamSide, simulate};

use crate::artifact::PlayedMatch;
use crate::error::DemoError;
use crate::model::{CupReport, CupTieReport};
use crate::rng::{Rng, mix_seed};
use crate::world::World;

/// Builds and plays the Liguilla, returning the report, match count and
/// per-match artifacts.
pub(crate) fn play_cup(
    world: &mut World,
    seed: u64,
    qualifiers: &[TeamId],
    tally: &mut [u32],
) -> Result<(CupReport, usize, Vec<PlayedMatch>), DemoError> {
    let bracket = knockout_bracket(qualifiers, Legs::Double, 0, Seeding::Standard)?;
    let mut winners: Vec<Option<TeamId>> = vec![None; bracket.tie_count()];
    let rules = AggregateRules {
        away_goals: false,
        extra_time: false,
        penalties: true,
    };

    let mut ties = Vec::new();
    let mut matches = 0usize;
    let mut played = Vec::new();

    for (round_index, round) in bracket.rounds.iter().enumerate() {
        let label = round_label(round.ties.len());
        for tie in &round.ties {
            let home_id = resolve_side(&tie.home, &winners)?;
            let away_id = resolve_side(&tie.away, &winners)?;
            let home_club = world.club_index(home_id.as_str()).ok_or_else(|| {
                DemoError::InvalidConfig("Liguilla team is not in the world".to_owned())
            })?;
            let away_club = world.club_index(away_id.as_str()).ok_or_else(|| {
                DemoError::InvalidConfig("Liguilla team is not in the world".to_owned())
            })?;

            let base_salt = 0x2000_0000 + (tie.index as u64) * 2;
            let first_leg = play_match(world, home_club, away_club, seed, base_salt, tally)?;
            let second_leg = play_match(world, away_club, home_club, seed, base_salt + 1, tally)?;
            matches += 2;

            // Liguilla rounds are offset past the league matchdays so the
            // persisted fixture list keeps a stable, non-overlapping ordering.
            let round_number = 100 + i32::try_from(round_index).unwrap_or(i32::MAX);
            played.push(PlayedMatch {
                round: round_number,
                leg: 1,
                home_club: home_id.to_string(),
                away_club: away_id.to_string(),
                report: first_leg.clone(),
            });
            played.push(PlayedMatch {
                round: round_number,
                leg: 2,
                home_club: away_id.to_string(),
                away_club: home_id.to_string(),
                report: second_leg.clone(),
            });

            let first = MatchResult {
                home: home_id.clone(),
                away: away_id.clone(),
                home_goals: first_leg.home_goals,
                away_goals: first_leg.away_goals,
                decided_by: DecidedBy::Normal,
                penalties: None,
            };

            let home_aggregate = u16::from(first.home_goals) + u16::from(second_leg.away_goals);
            let away_aggregate = u16::from(second_leg.home_goals) + u16::from(first.away_goals);

            let mut second = MatchResult {
                home: away_id.clone(),
                away: home_id.clone(),
                home_goals: second_leg.home_goals,
                away_goals: second_leg.away_goals,
                decided_by: DecidedBy::Normal,
                penalties: None,
            };

            let penalties = if home_aggregate == away_aggregate {
                let (host, visitor) = shootout(seed, tie.index);
                // The second leg is hosted by the first-leg visitor, so the
                // shoot-out tuple is stored visitor first.
                second.decided_by = DecidedBy::Penalties;
                second.penalties = Some((visitor, host));
                Some((host, visitor))
            } else {
                None
            };

            let outcome = resolve_aggregate(&first, &second, rules)?;
            winners[tie.index] = Some(outcome.winner.clone());

            ties.push(CupTieReport {
                round: label.clone(),
                home: club_name(world, home_id.as_str()),
                away: club_name(world, away_id.as_str()),
                legs: vec![
                    (first_leg.home_goals, first_leg.away_goals),
                    // Normalise the second leg to the tie's home/away order so
                    // every displayed score matches the aggregate.
                    (second_leg.away_goals, second_leg.home_goals),
                ],
                aggregate: (outcome.home_aggregate, outcome.away_aggregate),
                penalties,
                winner: club_name(world, outcome.winner.as_str()),
                decided_by: decision_label(outcome.decided_by).to_owned(),
            });
        }
    }

    let champion = bracket
        .final_tie()
        .and_then(|tie| winners[tie.index].clone())
        .map(|team| club_name(world, team.as_str()));

    Ok((CupReport { ties, champion }, matches, played))
}

fn play_match(
    world: &mut World,
    home: usize,
    away: usize,
    seed: u64,
    salt: u64,
    tally: &mut [u32],
) -> Result<MatchReport, DemoError> {
    let input = MatchInput {
        home: world.snapshot(home),
        away: world.snapshot(away),
        seed: mix_seed(seed, salt),
    };
    let report = simulate(&input)?;

    world.tally_goals(&report, tally);
    world.tick_availability(home);
    world.tick_availability(away);
    world.apply_match(TeamSide::Home, &report, input.seed);
    world.apply_match(TeamSide::Away, &report, input.seed);

    Ok(report)
}

fn resolve_side(side: &BracketSide, winners: &[Option<TeamId>]) -> Result<TeamId, DemoError> {
    match side {
        BracketSide::Seed { team, .. } => Ok(team.clone()),
        BracketSide::WinnerOf { tie } => winners
            .get(*tie)
            .and_then(|winner| winner.clone())
            .ok_or_else(|| {
                DemoError::InvalidConfig(format!("bracket tie {tie} has no winner yet"))
            }),
        BracketSide::Bye => Err(DemoError::InvalidConfig(
            "unexpected bye in an eight-team bracket".to_owned(),
        )),
    }
}

fn round_label(ties: usize) -> String {
    match ties {
        1 => "Final".to_owned(),
        2 => "Semi-finals".to_owned(),
        4 => "Quarter-finals".to_owned(),
        count => format!("Round of {}", count * 2),
    }
}

fn decision_label(decision: AggregateDecision) -> &'static str {
    match decision {
        AggregateDecision::Aggregate => "aggregate",
        AggregateDecision::AwayGoals => "away goals",
        AggregateDecision::ExtraTime => "extra time",
        AggregateDecision::Penalties => "penalties",
    }
}

fn club_name(world: &World, team_id: &str) -> String {
    world
        .club_by_id(team_id)
        .map_or_else(|| team_id.to_owned(), |club| club.name.clone())
}

/// Deterministic shoot-out score from the first-leg host perspective.
fn shootout(seed: u64, tie: usize) -> (u8, u8) {
    let mut rng = Rng::from_seed(mix_seed(seed, 0x5A00_0000 + tie as u64));
    let host = 3 + rng.below(3) as u8;
    let mut visitor = 3 + rng.below(3) as u8;
    if visitor == host {
        visitor = if host < 5 { host + 1 } else { host - 1 };
    }
    (host, visitor)
}
