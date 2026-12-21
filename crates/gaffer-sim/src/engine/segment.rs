//! Segmented, minute-by-minute simulation for interactive matches.
//!
//! [`simulate`](super::simulate) remains the one-shot AI path. This module adds
//! [`simulate_segment`], which plays the minutes between an explicit start and
//! end from a cumulative state and explicit elevens, and [`merge_segments`],
//! which folds the reports into a normal [`MatchReport`].
//!
//! Every segment derives its random stream from the match seed and the segment
//! range, so there is no hidden RNG state across calls: the same segment input
//! always yields the same report.

use crate::error::SimError;
use crate::model::{
    Assist, Card, CardKind, EventKind, Injury, MatchEvent, MatchInput, MatchReport, MatchState,
    MatchStats, PlayerSnapshot, Scorer, SegmentInput, SegmentReport, SideTactics, TeamSide,
    TeamSnapshot,
};
use crate::rng::Roller;
use crate::strength::{overall, strengths};
use crate::trace::{derive_seed, trace_hash};

use super::{
    ASSIST_STREAM_SALT, HALF_TIME_MINUTE, INJURY_CHANCE, MAX_GOALS_PER_SIDE, MAX_YELLOWS_PER_SIDE,
    OWN_GOAL_CHANCE, PENALTY_CHANCE, Plan, PlanKind, PlayerState, RED_CHANCE, SECOND_INJURY_CHANCE,
    STATS_STREAM_SALT, Side, YELLOW_LAMBDA, booking_weight, build_assists, build_stats,
    expected_goals, pick_injury, pick_own_goal, pick_red, pick_scorer, pick_weighted, side_mut,
};

/// Salt that separates the segment stream from the match seed.
const SEGMENT_SALT: u64 = 0x5345_474D_454E_5401;

/// Minutes in a full match.
const FULL_MATCH_MINUTES: f64 = 90.0;

/// Minimum players a side can field and still simulate a segment.
const MIN_SEGMENT_PLAYERS: usize = 7;
/// Maximum players a side may field in a segment.
const MAX_SEGMENT_PLAYERS: usize = 11;

/// Splits the match seed into a deterministic stream for one segment.
fn segment_seed(seed: u64, start_minute: u8, end_minute: u8) -> u64 {
    seed ^ SEGMENT_SALT ^ (u64::from(start_minute) << 32) ^ u64::from(end_minute)
}

/// Simulates the minutes strictly after `start_minute` up to `end_minute`.
///
/// # Errors
///
/// Returns [`SimError`] when the range is malformed or a side brings fewer than
/// seven (or more than eleven) players.
pub fn simulate_segment(input: &SegmentInput) -> Result<SegmentReport, SimError> {
    validate_segment(input)?;

    let start_minute = input.start_minute;
    let end_minute = input.end_minute;
    let length = f64::from(end_minute.saturating_sub(start_minute)) / FULL_MATCH_MINUTES;

    let mut home = side_from_xi(&input.input.home, &input.state);
    let mut away = side_from_xi(&input.input.away, &input.state);
    apply_tactics(&mut home, input.tactics.home);
    apply_tactics(&mut away, input.tactics.away);

    let mut roller = Roller::new(segment_seed(input.input.seed, start_minute, end_minute));

    let lambda_home = expected_goals(home.attack, away.defense, true) * length;
    let lambda_away = expected_goals(away.attack, home.defense, false) * length;
    let planned_home = roller.poisson(lambda_home).min(MAX_GOALS_PER_SIDE) as u8;
    let planned_away = roller.poisson(lambda_away).min(MAX_GOALS_PER_SIDE) as u8;

    let mut plans = Vec::new();
    plan_goals(
        &mut roller,
        TeamSide::Home,
        planned_home,
        start_minute,
        end_minute,
        &mut plans,
    );
    plan_goals(
        &mut roller,
        TeamSide::Away,
        planned_away,
        start_minute,
        end_minute,
        &mut plans,
    );
    plan_cards(
        &mut roller,
        TeamSide::Home,
        length,
        start_minute,
        end_minute,
        &mut plans,
    );
    plan_cards(
        &mut roller,
        TeamSide::Away,
        length,
        start_minute,
        end_minute,
        &mut plans,
    );
    plan_injuries(
        &mut roller,
        TeamSide::Home,
        length,
        start_minute,
        end_minute,
        &mut plans,
    );
    plan_injuries(
        &mut roller,
        TeamSide::Away,
        length,
        start_minute,
        end_minute,
        &mut plans,
    );

    // Half-time and full-time markers are ordinary chronological events; a
    // pause earlier in the segment filters them out with the rest of the plan.
    if start_minute < HALF_TIME_MINUTE && HALF_TIME_MINUTE <= end_minute {
        plans.push(Plan {
            minute: HALF_TIME_MINUTE,
            kind: PlanKind::HalfTime,
            side: TeamSide::Neutral,
        });
    }
    if end_minute == 90 {
        plans.push(Plan {
            minute: 90,
            kind: PlanKind::FullTime,
            side: TeamSide::Neutral,
        });
    }

    // Stable sort keeps same-minute incidents in plan order and leaves any
    // whistle after the incidents on its minute.
    plans.sort_by_key(|plan| plan.minute);

    let mut actual_end = end_minute;
    let mut events = Vec::with_capacity(plans.len());
    let mut home_scorers = Vec::new();
    let mut away_scorers = Vec::new();
    let mut injuries = Vec::new();
    let mut cards = Vec::new();
    let mut booked = input.state.booked.clone();
    let mut sent_off = input.state.sent_off.clone();
    let mut injured = input.state.injured.clone();
    let mut running_home = input.state.home_goals;
    let mut running_away = input.state.away_goals;

    for plan in plans {
        if plan.minute > end_minute {
            continue;
        }

        let mut key_event = false;

        match plan.kind {
            PlanKind::Goal | PlanKind::Penalty => {
                key_event = true;
                let is_penalty = matches!(plan.kind, PlanKind::Penalty);
                let (event_kind, penalty, phrase) = if is_penalty {
                    (EventKind::Penalty, true, "converts a penalty")
                } else {
                    (EventKind::Goal, false, "scores")
                };

                let Some(state) = side_mut(plan.side, &mut home, &mut away) else {
                    continue;
                };
                let team_name = state.name.clone();
                let picked = pick_scorer(state, &mut roller).map(|index| {
                    (
                        state.players[index].id.clone(),
                        state.players[index].name.clone(),
                    )
                });

                match plan.side {
                    TeamSide::Home => running_home = running_home.saturating_add(1),
                    TeamSide::Away => running_away = running_away.saturating_add(1),
                    TeamSide::Neutral => {}
                }

                if let Some((id, name)) = picked {
                    events.push(MatchEvent {
                        minute: plan.minute,
                        kind: event_kind,
                        team: plan.side,
                        player: Some(id.clone()),
                        player_name: Some(name.clone()),
                        detail: format!("{name} {phrase} for {team_name}"),
                    });
                    let scorer = Scorer {
                        player_id: id,
                        player_name: name,
                        minute: plan.minute,
                        penalty,
                    };
                    match plan.side {
                        TeamSide::Home => home_scorers.push(scorer),
                        TeamSide::Away => away_scorers.push(scorer),
                        TeamSide::Neutral => {}
                    }
                } else {
                    events.push(MatchEvent {
                        minute: plan.minute,
                        kind: event_kind,
                        team: plan.side,
                        player: None,
                        player_name: None,
                        detail: format!("a goal for {team_name}"),
                    });
                }
            }
            PlanKind::OwnGoal => {
                key_event = true;
                let beneficiary = plan.side;
                let picked = {
                    let Some(state) = side_mut(beneficiary.other(), &mut home, &mut away) else {
                        continue;
                    };
                    pick_own_goal(state, &mut roller).map(|index| {
                        (
                            state.players[index].id.clone(),
                            state.players[index].name.clone(),
                        )
                    })
                };

                let team_name = match beneficiary {
                    TeamSide::Home => home.name.clone(),
                    TeamSide::Away => away.name.clone(),
                    TeamSide::Neutral => String::new(),
                };
                match beneficiary {
                    TeamSide::Home => running_home = running_home.saturating_add(1),
                    TeamSide::Away => running_away = running_away.saturating_add(1),
                    TeamSide::Neutral => {}
                }
                let (player, player_name, detail) = match picked {
                    Some((id, name)) => (
                        Some(id),
                        Some(name.clone()),
                        format!("{name} scores an own goal for {team_name}"),
                    ),
                    None => (None, None, format!("an own goal for {team_name}")),
                };
                events.push(MatchEvent {
                    minute: plan.minute,
                    kind: EventKind::OwnGoal,
                    team: beneficiary,
                    player,
                    player_name,
                    detail,
                });
            }
            PlanKind::Yellow => {
                let picked = {
                    let Some(state) = side_mut(plan.side, &mut home, &mut away) else {
                        continue;
                    };
                    pick_bookable(state, &mut roller).map(|index| {
                        let player = &mut state.players[index];
                        let second = player.booked;
                        if second {
                            player.available = false;
                        } else {
                            player.booked = true;
                        }
                        (player.id.clone(), player.name.clone(), second)
                    })
                };
                let Some((id, name, second)) = picked else {
                    continue;
                };

                if second {
                    key_event = true;
                    events.push(MatchEvent {
                        minute: plan.minute,
                        kind: EventKind::RedCard,
                        team: plan.side,
                        player: Some(id.clone()),
                        player_name: Some(name.clone()),
                        detail: format!("{name} is sent off for a second yellow"),
                    });
                    cards.push(Card {
                        player_id: id.clone(),
                        player_name: name,
                        team: plan.side,
                        minute: plan.minute,
                        kind: CardKind::Red,
                    });
                    push_unique(&mut sent_off, id);
                } else {
                    events.push(MatchEvent {
                        minute: plan.minute,
                        kind: EventKind::YellowCard,
                        team: plan.side,
                        player: Some(id.clone()),
                        player_name: Some(name.clone()),
                        detail: format!("{name} is booked"),
                    });
                    cards.push(Card {
                        player_id: id.clone(),
                        player_name: name,
                        team: plan.side,
                        minute: plan.minute,
                        kind: CardKind::Yellow,
                    });
                    push_unique(&mut booked, id);
                }
            }
            PlanKind::Red => {
                key_event = true;
                let picked = {
                    let Some(state) = side_mut(plan.side, &mut home, &mut away) else {
                        continue;
                    };
                    pick_red(state, &mut roller).map(|index| {
                        state.players[index].available = false;
                        (
                            state.players[index].id.clone(),
                            state.players[index].name.clone(),
                        )
                    })
                };
                let Some((id, name)) = picked else {
                    continue;
                };
                events.push(MatchEvent {
                    minute: plan.minute,
                    kind: EventKind::RedCard,
                    team: plan.side,
                    player: Some(id.clone()),
                    player_name: Some(name.clone()),
                    detail: format!("{name} is sent off"),
                });
                cards.push(Card {
                    player_id: id.clone(),
                    player_name: name,
                    team: plan.side,
                    minute: plan.minute,
                    kind: CardKind::Red,
                });
                push_unique(&mut sent_off, id);
            }
            PlanKind::Injury => {
                key_event = true;
                let picked = {
                    let Some(state) = side_mut(plan.side, &mut home, &mut away) else {
                        continue;
                    };
                    pick_injury(state, &mut roller).map(|index| {
                        state.players[index].available = false;
                        (
                            state.players[index].id.clone(),
                            state.players[index].name.clone(),
                        )
                    })
                };
                let Some((id, name)) = picked else {
                    continue;
                };
                events.push(MatchEvent {
                    minute: plan.minute,
                    kind: EventKind::Injury,
                    team: plan.side,
                    player: Some(id.clone()),
                    player_name: Some(name.clone()),
                    detail: format!("{name} is forced off injured"),
                });
                injuries.push(Injury {
                    player_id: id.clone(),
                    player_name: name,
                    team: plan.side,
                    minute: plan.minute,
                });
                push_unique(&mut injured, id);
            }
            PlanKind::HalfTime => {
                events.push(MatchEvent {
                    minute: HALF_TIME_MINUTE,
                    kind: EventKind::HalfTime,
                    team: TeamSide::Neutral,
                    player: None,
                    player_name: None,
                    detail: format!(
                        "half time: {} {running_home}-{running_away} {}",
                        home.name, away.name
                    ),
                });
            }
            PlanKind::FullTime => {
                events.push(MatchEvent {
                    minute: 90,
                    kind: EventKind::FullTime,
                    team: TeamSide::Neutral,
                    player: None,
                    player_name: None,
                    detail: format!(
                        "full time: {} {running_home}-{running_away} {}",
                        home.name, away.name
                    ),
                });
            }
        }

        if input.pause_on_key_event && key_event {
            actual_end = plan.minute;
            break;
        }
    }

    // If the pause cut the segment just before a whistle, still close the half
    // or match so a merged report always carries the right markers.
    if start_minute < HALF_TIME_MINUTE
        && actual_end >= HALF_TIME_MINUTE
        && !events.iter().any(|event| event.kind == EventKind::HalfTime)
    {
        events.push(MatchEvent {
            minute: HALF_TIME_MINUTE,
            kind: EventKind::HalfTime,
            team: TeamSide::Neutral,
            player: None,
            player_name: None,
            detail: format!(
                "half time: {} {running_home}-{running_away} {}",
                home.name, away.name
            ),
        });
    }
    if actual_end == 90 && !events.iter().any(|event| event.kind == EventKind::FullTime) {
        events.push(MatchEvent {
            minute: 90,
            kind: EventKind::FullTime,
            team: TeamSide::Neutral,
            player: None,
            player_name: None,
            detail: format!(
                "full time: {} {running_home}-{running_away} {}",
                home.name, away.name
            ),
        });
    }
    events.sort_by_key(|event| event.minute);

    let home_goals = running_home.saturating_sub(input.state.home_goals);
    let away_goals = running_away.saturating_sub(input.state.away_goals);

    Ok(SegmentReport {
        start_minute,
        end_minute: actual_end,
        home_goals,
        away_goals,
        events,
        home_scorers,
        away_scorers,
        injuries,
        cards,
        state: MatchState {
            home_goals: running_home,
            away_goals: running_away,
            booked,
            sent_off,
            injured,
        },
    })
}

/// Merges segment reports into a full [`MatchReport`].
///
/// Events are concatenated and sorted by minute. Goals, scorers, cards and
/// injuries are accumulated. The deterministic statistics, assists and trace
/// hash are derived from the merged outcome and `input.seed`, so the same
/// segments always produce the same full report.
///
/// `input` should carry the final elevens; it supplies the team ratings and
/// player pool used for the merged statistics and assists.
pub fn merge_segments(
    segments: &[SegmentReport],
    input: &MatchInput,
) -> Result<MatchReport, SimError> {
    if segments.is_empty() {
        return Err(SimError::NoSegments);
    }

    let home_goals = segments.iter().fold(0u8, |total, segment| {
        total.saturating_add(segment.home_goals)
    });
    let away_goals = segments.iter().fold(0u8, |total, segment| {
        total.saturating_add(segment.away_goals)
    });

    let mut events = Vec::new();
    let mut home_scorers = Vec::new();
    let mut away_scorers = Vec::new();
    let mut injuries = Vec::new();
    let mut cards = Vec::new();
    for segment in segments {
        events.extend(segment.events.iter().cloned());
        home_scorers.extend(segment.home_scorers.iter().cloned());
        away_scorers.extend(segment.away_scorers.iter().cloned());
        injuries.extend(segment.injuries.iter().cloned());
        cards.extend(segment.cards.iter().cloned());
    }
    events.sort_by_key(|event| event.minute);

    let mut report = MatchReport {
        home_goals,
        away_goals,
        events,
        home_scorers,
        away_scorers,
        injuries,
        cards,
        stats: MatchStats::default(),
        assists: Vec::<Assist>::new(),
        trace_hash: String::new(),
    };

    let home = side_from_xi(&input.home, &MatchState::default());
    let away = side_from_xi(&input.away, &MatchState::default());

    let stats_seed = derive_seed(input.seed ^ STATS_STREAM_SALT, &report)?;
    let assist_seed = derive_seed(input.seed ^ ASSIST_STREAM_SALT, &report)?;
    report.assists = build_assists(&home, &away, &report.events, assist_seed);
    report.stats = build_stats(&home, &away, &report.events, stats_seed);
    report.trace_hash = trace_hash(&report)?;

    Ok(report)
}

fn validate_segment(input: &SegmentInput) -> Result<(), SimError> {
    if input.start_minute >= input.end_minute || input.end_minute > 90 {
        return Err(SimError::InvalidSegmentRange {
            start: input.start_minute,
            end: input.end_minute,
        });
    }

    if input.input.home.id == input.input.away.id {
        return Err(SimError::DuplicateTeamId(input.input.home.id.clone()));
    }

    validate_side(&input.input.home, TeamSide::Home)?;
    validate_side(&input.input.away, TeamSide::Away)?;

    Ok(())
}

fn validate_side(team: &TeamSnapshot, side: TeamSide) -> Result<(), SimError> {
    let players = team.players.len();
    if !(MIN_SEGMENT_PLAYERS..=MAX_SEGMENT_PLAYERS).contains(&players) {
        return Err(SimError::InvalidLineup {
            team: side,
            players,
            minimum: MIN_SEGMENT_PLAYERS,
        });
    }

    let mut seen: Vec<&str> = Vec::with_capacity(players);
    for player in &team.players {
        if !(1..=100).contains(&player.ability) {
            return Err(SimError::AbilityOutOfRange {
                team: side,
                player_id: player.id.clone(),
                ability: player.ability,
            });
        }
        if seen.contains(&player.id.as_str()) {
            return Err(SimError::DuplicatePlayerId {
                team: side,
                player_id: player.id.clone(),
            });
        }
        seen.push(&player.id);
    }

    Ok(())
}

fn side_from_xi(team: &TeamSnapshot, state: &MatchState) -> Side {
    let xi: Vec<&PlayerSnapshot> = team.players.iter().collect();
    let ratings = strengths(&xi);
    let baseline = overall(&xi);

    let players = team
        .players
        .iter()
        .map(|player| {
            let unavailable = state.sent_off.iter().any(|id| id == &player.id)
                || state.injured.iter().any(|id| id == &player.id);
            PlayerState {
                id: player.id.clone(),
                name: player.name.clone(),
                position: player.position,
                ability: player.ability,
                available: !unavailable,
                booked: state.booked.iter().any(|id| id == &player.id),
            }
        })
        .collect();

    Side {
        name: team.name.clone(),
        players,
        attack: ratings.attack.unwrap_or(baseline),
        defense: ratings.defense.unwrap_or(baseline),
    }
}

fn apply_tactics(side: &mut Side, tactics: SideTactics) {
    let (mentality_attack, mentality_defense) = tactics.mentality.modifiers();
    let (formation_attack, formation_defense) = tactics.formation.modifiers();
    side.attack *= mentality_attack * formation_attack;
    side.defense *= mentality_defense * formation_defense;
}

fn segment_minute(roller: &mut Roller, start_minute: u8, end_minute: u8) -> u8 {
    if start_minute >= end_minute {
        return end_minute;
    }
    roller.minute_between(start_minute.saturating_add(1), end_minute)
}

fn plan_goals(
    roller: &mut Roller,
    side: TeamSide,
    count: u8,
    start_minute: u8,
    end_minute: u8,
    plans: &mut Vec<Plan>,
) {
    for _ in 0..count {
        let minute = segment_minute(roller, start_minute, end_minute);
        let kind = if roller.chance(OWN_GOAL_CHANCE) {
            PlanKind::OwnGoal
        } else if roller.chance(PENALTY_CHANCE) {
            PlanKind::Penalty
        } else {
            PlanKind::Goal
        };
        plans.push(Plan { minute, kind, side });
    }
}

fn plan_cards(
    roller: &mut Roller,
    side: TeamSide,
    length: f64,
    start_minute: u8,
    end_minute: u8,
    plans: &mut Vec<Plan>,
) {
    let yellows = roller
        .poisson(YELLOW_LAMBDA * length)
        .min(MAX_YELLOWS_PER_SIDE);
    for _ in 0..yellows {
        plans.push(Plan {
            minute: segment_minute(roller, start_minute, end_minute),
            kind: PlanKind::Yellow,
            side,
        });
    }

    if roller.chance(RED_CHANCE * length) {
        plans.push(Plan {
            minute: segment_minute(roller, start_minute, end_minute),
            kind: PlanKind::Red,
            side,
        });
    }
}

fn plan_injuries(
    roller: &mut Roller,
    side: TeamSide,
    length: f64,
    start_minute: u8,
    end_minute: u8,
    plans: &mut Vec<Plan>,
) {
    if roller.chance(INJURY_CHANCE * length) {
        plans.push(Plan {
            minute: segment_minute(roller, start_minute, end_minute),
            kind: PlanKind::Injury,
            side,
        });
    }

    if roller.chance(SECOND_INJURY_CHANCE * length) {
        plans.push(Plan {
            minute: segment_minute(roller, start_minute, end_minute),
            kind: PlanKind::Injury,
            side,
        });
    }
}

/// Picks a player to book, including players already carrying a yellow so a
/// second booking can be resolved to a red card.
fn pick_bookable(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| {
            if player.available {
                booking_weight(player.position).saturating_mul(u32::from(player.ability))
            } else {
                0
            }
        })
        .collect();
    pick_weighted(&weights, roller)
}

fn push_unique(list: &mut Vec<String>, id: String) {
    if !list.iter().any(|entry| entry == &id) {
        list.push(id);
    }
}
