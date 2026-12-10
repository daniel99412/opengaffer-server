//! Deterministic fixture generation: round robin, group stages and knockout
//! brackets.
//!
//! Every function here is pure: the same input always produces the same
//! schedule. No randomness, clock or I/O is involved.

use std::collections::HashSet;

use crate::error::RuleError;
use crate::ids::TeamId;
use crate::model::{
    Bracket, BracketRound, BracketSide, BracketTie, Fixture, Group, GroupStage, Legs, Seeding,
};

/// Generates a round-robin schedule using the circle method.
///
/// An odd number of teams is supported: one team rests every round. Home and
/// away are assigned greedily to keep each team's home count within one of the
/// ideal split, so a single 18-team round robin gives every team 8 or 9 home
/// games.
///
/// With [`Legs::Double`] the second leg is appended with venues reversed and
/// rounds offset by the number of first-leg rounds.
pub fn round_robin(teams: &[TeamId], legs: Legs) -> Result<Vec<Fixture>, RuleError> {
    if teams.len() < 2 {
        return Err(RuleError::NotEnoughTeams(teams.len()));
    }
    ensure_unique(teams)?;

    let mut slots: Vec<Option<usize>> = (0..teams.len()).map(Some).collect();
    if slots.len() % 2 == 1 {
        slots.push(None);
    }

    let slot_count = slots.len();
    let round_count = slot_count - 1;
    let matches_per_round = slot_count / 2;

    let mut home_count = vec![0u32; teams.len()];
    let mut away_count = vec![0u32; teams.len()];
    let mut fixtures =
        Vec::with_capacity(matches_per_round * round_count * usize::from(legs.count()));

    for round in 0..round_count {
        for position in 0..matches_per_round {
            let left = slots[position];
            let right = slots[slot_count - 1 - position];
            let (Some(home), Some(away)) = (left, right) else {
                continue;
            };

            let (home, away) = orient(home, away, position, round, &home_count, &away_count);
            home_count[home] += 1;
            away_count[away] += 1;

            fixtures.push(Fixture {
                round: (round + 1) as u32,
                leg: 1,
                home: teams[home].clone(),
                away: teams[away].clone(),
            });
        }

        slots[1..].rotate_right(1);
    }

    if legs == Legs::Double {
        let first_leg = fixtures.clone();
        let offset = round_count as u32;
        for fixture in first_leg {
            fixtures.push(Fixture {
                round: fixture.round + offset,
                leg: 2,
                home: fixture.away,
                away: fixture.home,
            });
        }
    }

    Ok(fixtures)
}

/// Splits teams into groups with a snake seeding assignment and schedules each
/// group as a round robin.
///
/// `teams.len()` must be exactly `groups * teams_per_group`. Seeds are dealt
/// left-to-right, then right-to-left, so consecutive seeds do not stack in the
/// same group.
pub fn group_stage(
    teams: &[TeamId],
    groups: u8,
    teams_per_group: u8,
    legs: Legs,
) -> Result<GroupStage, RuleError> {
    if groups == 0 || teams_per_group < 2 {
        return Err(RuleError::InvalidGroupRequest {
            reason: "a group stage needs at least one group of two or more teams".to_owned(),
        });
    }

    let group_count = usize::from(groups);
    let group_size = usize::from(teams_per_group);
    let expected = group_count * group_size;
    if teams.len() != expected {
        return Err(RuleError::GroupSizeMismatch {
            teams: teams.len(),
            groups: group_count,
            teams_per_group: group_size,
            expected,
        });
    }
    ensure_unique(teams)?;

    let mut buckets: Vec<Vec<TeamId>> = vec![Vec::with_capacity(group_size); group_count];
    for (seed, team) in teams.iter().enumerate() {
        let row = seed / group_count;
        let column = seed % group_count;
        let group = if row % 2 == 0 {
            column
        } else {
            group_count - 1 - column
        };
        buckets[group].push(team.clone());
    }

    let mut result = Vec::with_capacity(group_count);
    for (index, bucket) in buckets.into_iter().enumerate() {
        let fixtures = round_robin(&bucket, legs)?;
        result.push(Group {
            index: index as u8,
            teams: bucket,
            fixtures,
        });
    }

    Ok(GroupStage { groups: result })
}

/// Builds a seeded single-elimination bracket.
///
/// `byes` is the number of empty slots to add; `teams.len() + byes` must be a
/// power of two. Seeded brackets place seeds with the canonical order
/// (1 vs N, 2 vs N-1, …) and give the byes to the best seeds. Unseeded
/// brackets keep the supplied order and therefore do not allow byes.
pub fn knockout_bracket(
    teams: &[TeamId],
    legs: Legs,
    byes: u8,
    seeding: Seeding,
) -> Result<Bracket, RuleError> {
    if teams.len() < 2 {
        return Err(RuleError::NotEnoughTeams(teams.len()));
    }
    ensure_unique(teams)?;

    let bye_count = usize::from(byes);
    if seeding == Seeding::None && bye_count > 0 {
        return Err(RuleError::InvalidBracket {
            teams: teams.len(),
            byes: bye_count,
        });
    }

    let slots = teams.len() + bye_count;
    if slots < 2 || !slots.is_power_of_two() {
        return Err(RuleError::InvalidBracket {
            teams: teams.len(),
            byes: bye_count,
        });
    }

    let mut sides = vec![BracketSide::Bye; slots];
    match seeding {
        Seeding::Standard => {
            for (position, seed) in seeding_slots(slots).into_iter().enumerate() {
                if seed <= teams.len() {
                    sides[position] = BracketSide::Seed {
                        seed,
                        team: teams[seed - 1].clone(),
                    };
                }
            }
        }
        Seeding::None => {
            for (position, team) in teams.iter().enumerate() {
                sides[position] = BracketSide::Seed {
                    seed: position + 1,
                    team: team.clone(),
                };
            }
        }
    }

    let mut rounds = Vec::new();
    let mut ties_in_round = slots / 2;
    let mut tie_cursor = 0usize;
    let mut previous_round_start = 0usize;
    let mut round_number = 1u32;

    while ties_in_round > 0 {
        let round_start = tie_cursor;
        let mut ties = Vec::with_capacity(ties_in_round);

        for position in 0..ties_in_round {
            let (home, away) = if round_number == 1 {
                (sides[position * 2].clone(), sides[position * 2 + 1].clone())
            } else {
                (
                    BracketSide::WinnerOf {
                        tie: previous_round_start + position * 2,
                    },
                    BracketSide::WinnerOf {
                        tie: previous_round_start + position * 2 + 1,
                    },
                )
            };

            ties.push(BracketTie {
                index: tie_cursor + position,
                round: round_number,
                home,
                away,
            });
        }

        rounds.push(BracketRound {
            round: round_number,
            ties,
        });

        previous_round_start = round_start;
        tie_cursor += ties_in_round;

        if ties_in_round == 1 {
            break;
        }

        ties_in_round /= 2;
        round_number += 1;
    }

    let byes = rounds.first().map_or_else(Vec::new, |round| {
        round
            .ties
            .iter()
            .filter_map(|tie| match (&tie.home, &tie.away) {
                (BracketSide::Seed { team, .. }, BracketSide::Bye)
                | (BracketSide::Bye, BracketSide::Seed { team, .. }) => Some(team.clone()),
                _ => None,
            })
            .collect()
    });

    Ok(Bracket {
        slots,
        legs,
        byes,
        rounds,
    })
}

/// Assigns home and away without unbalancing the schedule.
fn orient(
    left: usize,
    right: usize,
    position: usize,
    round: usize,
    home_count: &[u32],
    away_count: &[u32],
) -> (usize, usize) {
    match home_count[left].cmp(&home_count[right]) {
        std::cmp::Ordering::Less => (left, right),
        std::cmp::Ordering::Greater => (right, left),
        std::cmp::Ordering::Equal => {
            let total_left = home_count[left] + away_count[left];
            let total_right = home_count[right] + away_count[right];
            match total_left.cmp(&total_right) {
                std::cmp::Ordering::Less => (right, left),
                std::cmp::Ordering::Greater => (left, right),
                std::cmp::Ordering::Equal => {
                    if (round + position).is_multiple_of(2) {
                        (left, right)
                    } else {
                        (right, left)
                    }
                }
            }
        }
    }
}

/// Canonical bracket positions: `slots[position]` is the seed that plays there.
///
/// For example, for eight slots the result is `[1, 8, 4, 5, 2, 7, 3, 6]`,
/// which pairs 1v8, 4v5, 2v7 and 3v6.
fn seeding_slots(slots: usize) -> Vec<usize> {
    let mut order = vec![1usize, 2];
    while order.len() < slots {
        let mirror = order.len() * 2 + 1;
        let mut next = Vec::with_capacity(order.len() * 2);
        for seed in &order {
            next.push(*seed);
            next.push(mirror - *seed);
        }
        order = next;
    }
    order
}

fn ensure_unique(teams: &[TeamId]) -> Result<(), RuleError> {
    let mut seen = HashSet::with_capacity(teams.len());
    for team in teams {
        if !seen.insert(team.as_str()) {
            return Err(RuleError::DuplicateTeam(team.clone()));
        }
    }
    Ok(())
}
