//! The pure, deterministic match kernel.

use crate::error::SimError;
use crate::model::{
    Card, CardKind, EventKind, Injury, MatchEvent, MatchInput, MatchReport, Position, Scorer,
    TeamSide, TeamSnapshot,
};
use crate::rng::Roller;
use crate::strength::{overall, select_xi, strengths};
use crate::trace::trace_hash;
use crate::validate::validate;

/// Baseline expected goals per side before strength and venue adjustments.
const BASE_GOALS: f64 = 1.30;
/// Modest multiplicative home advantage on the home side's expected goals.
const HOME_ADVANTAGE: f64 = 1.20;
/// Hard ceiling that keeps scorelines plausible.
const MAX_GOALS_PER_SIDE: u32 = 8;
/// Hard ceiling on bookings per side.
const MAX_YELLOWS_PER_SIDE: u32 = 5;
/// Probability that a goal is instead scored into the wrong net.
const OWN_GOAL_CHANCE: f64 = 0.025;
/// Probability that an open-play goal is a penalty instead.
const PENALTY_CHANCE: f64 = 0.07;
/// Mean bookings per side.
const YELLOW_LAMBDA: f64 = 1.7;
/// Probability of a straight red card per side.
const RED_CHANCE: f64 = 0.045;
/// Probability of at least one injury per side.
const INJURY_CHANCE: f64 = 0.12;
/// Probability of a second injury per side.
const SECOND_INJURY_CHANCE: f64 = 0.03;

/// Simulates one match.
///
/// The function is pure: no clock, network, database or file access. The same
/// [`MatchInput`] (including its seed) always yields a byte-identical
/// [`MatchReport`], including its `trace_hash`.
///
/// # Errors
///
/// Returns [`SimError`] when the input is invalid, for example a squad with
/// fewer than eleven players, duplicate player ids, duplicate team ids or an
/// ability outside `1..=100`.
pub fn simulate(input: &MatchInput) -> Result<MatchReport, SimError> {
    validate(input)?;

    let mut home = Side::from_team(&input.home);
    let mut away = Side::from_team(&input.away);
    let mut roller = Roller::new(input.seed);

    let lambda_home = expected_goals(home.attack, away.defense, true);
    let lambda_away = expected_goals(away.attack, home.defense, false);

    let home_goals = roller.poisson(lambda_home).min(MAX_GOALS_PER_SIDE) as u8;
    let away_goals = roller.poisson(lambda_away).min(MAX_GOALS_PER_SIDE) as u8;

    let mut plans = Vec::new();
    plan_goals(&mut roller, TeamSide::Home, home_goals, &mut plans);
    plan_goals(&mut roller, TeamSide::Away, away_goals, &mut plans);
    plan_cards(&mut roller, TeamSide::Home, &mut plans);
    plan_cards(&mut roller, TeamSide::Away, &mut plans);
    plan_injuries(&mut roller, TeamSide::Home, &mut plans);
    plan_injuries(&mut roller, TeamSide::Away, &mut plans);
    plans.push(Plan {
        minute: 90,
        kind: PlanKind::FullTime,
        side: TeamSide::Neutral,
    });

    // Stable sort: incidents on the same minute keep their plan order, and the
    // final whistle is appended last so it always closes the 90th minute.
    plans.sort_by_key(|plan| plan.minute);

    let mut events = Vec::with_capacity(plans.len());
    let mut home_scorers = Vec::new();
    let mut away_scorers = Vec::new();
    let mut injuries = Vec::new();
    let mut cards = Vec::new();

    for plan in plans {
        match plan.kind {
            PlanKind::Goal | PlanKind::Penalty => {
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

                if let Some((id, name)) = picked {
                    events.push(MatchEvent {
                        minute: plan.minute,
                        kind: event_kind,
                        team: plan.side,
                        player: Some(id.clone()),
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
                        detail: format!("a goal for {team_name}"),
                    });
                }
            }
            PlanKind::OwnGoal => {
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
                let (player, detail) = match picked {
                    Some((id, name)) => (
                        Some(id),
                        format!("{name} scores an own goal for {team_name}"),
                    ),
                    None => (None, format!("an own goal for {team_name}")),
                };
                events.push(MatchEvent {
                    minute: plan.minute,
                    kind: EventKind::OwnGoal,
                    team: beneficiary,
                    player,
                    detail,
                });
            }
            PlanKind::Yellow => {
                let picked = {
                    let Some(state) = side_mut(plan.side, &mut home, &mut away) else {
                        continue;
                    };
                    pick_bookable(state, &mut roller).map(|index| {
                        state.players[index].booked = true;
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
                    kind: EventKind::YellowCard,
                    team: plan.side,
                    player: Some(id.clone()),
                    detail: format!("{name} is booked"),
                });
                cards.push(Card {
                    player_id: id,
                    player_name: name,
                    team: plan.side,
                    minute: plan.minute,
                    kind: CardKind::Yellow,
                });
            }
            PlanKind::Red => {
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
                    detail: format!("{name} is sent off"),
                });
                cards.push(Card {
                    player_id: id,
                    player_name: name,
                    team: plan.side,
                    minute: plan.minute,
                    kind: CardKind::Red,
                });
            }
            PlanKind::Injury => {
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
                    detail: format!("{name} is forced off injured"),
                });
                injuries.push(Injury {
                    player_id: id,
                    player_name: name,
                    team: plan.side,
                    minute: plan.minute,
                });
            }
            PlanKind::FullTime => {
                events.push(MatchEvent {
                    minute: 90,
                    kind: EventKind::FullTime,
                    team: TeamSide::Neutral,
                    player: None,
                    detail: format!(
                        "full time: {} {home_goals}-{away_goals} {}",
                        home.name, away.name
                    ),
                });
            }
        }
    }

    let mut report = MatchReport {
        home_goals,
        away_goals,
        events,
        home_scorers,
        away_scorers,
        injuries,
        cards,
        trace_hash: String::new(),
    };
    report.trace_hash = trace_hash(&report)?;

    Ok(report)
}

/// An incident waiting to be resolved against the current squad state.
struct Plan {
    minute: u8,
    kind: PlanKind,
    side: TeamSide,
}

#[derive(Clone, Copy)]
enum PlanKind {
    Goal,
    Penalty,
    OwnGoal,
    Yellow,
    Red,
    Injury,
    FullTime,
}

/// Mutable per-side match state.
struct Side {
    name: String,
    players: Vec<PlayerState>,
    attack: f64,
    defense: f64,
}

impl Side {
    fn from_team(team: &TeamSnapshot) -> Self {
        let xi = select_xi(team);
        let ratings = strengths(&xi);
        let baseline = overall(&xi);

        let players = xi
            .iter()
            .map(|player| PlayerState {
                id: player.id.clone(),
                name: player.name.clone(),
                position: player.position,
                ability: player.ability,
                available: true,
                booked: false,
            })
            .collect();

        Self {
            name: team.name.clone(),
            players,
            attack: ratings.attack.unwrap_or(baseline),
            defense: ratings.defense.unwrap_or(baseline),
        }
    }
}

/// One player of the selected eleven.
struct PlayerState {
    id: String,
    name: String,
    position: Position,
    ability: u8,
    available: bool,
    booked: bool,
}

fn expected_goals(attack: f64, defense: f64, home: bool) -> f64 {
    let ratio = (attack / defense.max(1.0)).clamp(0.35, 2.6);
    let mut lambda = BASE_GOALS * ratio.powf(1.15);

    if home {
        lambda *= HOME_ADVANTAGE;
    }

    lambda.clamp(0.12, 4.2)
}

fn plan_goals(roller: &mut Roller, side: TeamSide, count: u8, plans: &mut Vec<Plan>) {
    for _ in 0..count {
        let minute = roller.minute();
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

fn plan_cards(roller: &mut Roller, side: TeamSide, plans: &mut Vec<Plan>) {
    let yellows = roller.poisson(YELLOW_LAMBDA).min(MAX_YELLOWS_PER_SIDE);
    for _ in 0..yellows {
        plans.push(Plan {
            minute: roller.minute(),
            kind: PlanKind::Yellow,
            side,
        });
    }

    if roller.chance(RED_CHANCE) {
        plans.push(Plan {
            minute: roller.minute(),
            kind: PlanKind::Red,
            side,
        });
    }
}

fn plan_injuries(roller: &mut Roller, side: TeamSide, plans: &mut Vec<Plan>) {
    if roller.chance(INJURY_CHANCE) {
        plans.push(Plan {
            minute: roller.minute(),
            kind: PlanKind::Injury,
            side,
        });
    }

    if roller.chance(SECOND_INJURY_CHANCE) {
        plans.push(Plan {
            minute: roller.minute(),
            kind: PlanKind::Injury,
            side,
        });
    }
}

fn side_mut<'a>(side: TeamSide, home: &'a mut Side, away: &'a mut Side) -> Option<&'a mut Side> {
    match side {
        TeamSide::Home => Some(home),
        TeamSide::Away => Some(away),
        TeamSide::Neutral => None,
    }
}

fn pick_scorer(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| {
            if player.available {
                scoring_weight(player.position).saturating_mul(u32::from(player.ability))
            } else {
                0
            }
        })
        .collect();

    if let Some(index) = pick_weighted(&weights, roller) {
        return Some(index);
    }

    // A squad made only of goalkeepers still needs a scorer: fall back to any
    // available player.
    let fallback: Vec<u32> = side
        .players
        .iter()
        .map(|player| if player.available { 1 } else { 0 })
        .collect();
    pick_weighted(&fallback, roller)
}

fn pick_own_goal(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| {
            if player.available {
                own_goal_weight(player.position).saturating_mul(u32::from(player.ability))
            } else {
                0
            }
        })
        .collect();
    pick_weighted(&weights, roller)
}

fn pick_bookable(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| {
            if player.available && !player.booked {
                booking_weight(player.position).saturating_mul(u32::from(player.ability))
            } else {
                0
            }
        })
        .collect();
    pick_weighted(&weights, roller)
}

fn pick_red(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| {
            if player.available {
                red_weight(player.position).saturating_mul(u32::from(player.ability))
            } else {
                0
            }
        })
        .collect();
    pick_weighted(&weights, roller)
}

fn pick_injury(side: &Side, roller: &mut Roller) -> Option<usize> {
    let weights: Vec<u32> = side
        .players
        .iter()
        .map(|player| if player.available { 1 } else { 0 })
        .collect();
    pick_weighted(&weights, roller)
}

fn pick_weighted(weights: &[u32], roller: &mut Roller) -> Option<usize> {
    let total: u64 = weights.iter().map(|&weight| u64::from(weight)).sum();
    if total == 0 {
        return None;
    }

    let mut roll = roller.below(total);
    for (index, &weight) in weights.iter().enumerate() {
        let weight = u64::from(weight);
        if roll < weight {
            return Some(index);
        }
        roll -= weight;
    }

    weights.iter().rposition(|&weight| weight > 0)
}

fn scoring_weight(position: Position) -> u32 {
    match position {
        Position::Goalkeeper => 0,
        Position::Defender => 1,
        Position::Midfielder => 4,
        Position::Forward => 8,
    }
}

fn own_goal_weight(position: Position) -> u32 {
    match position {
        Position::Goalkeeper => 1,
        Position::Defender => 5,
        Position::Midfielder => 3,
        Position::Forward => 1,
    }
}

fn booking_weight(position: Position) -> u32 {
    match position {
        Position::Goalkeeper => 1,
        Position::Defender => 3,
        Position::Midfielder => 3,
        Position::Forward => 2,
    }
}

fn red_weight(position: Position) -> u32 {
    match position {
        Position::Goalkeeper => 1,
        Position::Defender => 4,
        Position::Midfielder => 3,
        Position::Forward => 2,
    }
}
