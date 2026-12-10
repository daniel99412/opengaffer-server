//! League-table ranking with ordered tiebreakers.
//!
//! Ranking is deterministic. Ties are resolved by walking the configured
//! tiebreaker list; head-to-head is computed only among the teams that are
//! still tied when the criterion is reached.

use std::collections::{HashMap, HashSet};

use crate::error::RuleError;
use crate::ids::TeamId;
use crate::model::{MatchResult, Table, TableRow, Tiebreaker};
use crate::trace::{RuleTrace, TraceDecision, TraceEntry};

/// Ranks rows according to the supplied tiebreakers.
///
/// Points are assumed to be already accumulated in [`TableRow::points`]. The
/// `results` slice is used only for [`Tiebreaker::HeadToHead`], which builds a
/// mini-league with the standard 3/1/0 points among the teams still tied when
/// the criterion is reached. [`Tiebreaker::FairPlay`] treats
/// [`TableRow::fair_play`] as a bonus score where higher is better. `seed`
/// feeds [`Tiebreaker::SeededDraw`], making the draw reproducible.
pub fn rank_table(
    tiebreakers: &[Tiebreaker],
    rows: Vec<TableRow>,
    results: &[MatchResult],
    seed: u64,
) -> Result<Table, RuleError> {
    if rows.is_empty() {
        return Err(RuleError::NotEnoughTeams(0));
    }

    let mut by_team: HashMap<&str, &TableRow> = HashMap::with_capacity(rows.len());
    for row in &rows {
        if by_team.insert(row.team.as_str(), row).is_some() {
            return Err(RuleError::DuplicateTeam(row.team.clone()));
        }
    }

    let mut sorted: Vec<&TableRow> = rows.iter().collect();
    sorted.sort_by(|left, right| {
        right
            .points
            .cmp(&left.points)
            .then_with(|| left.team.cmp(&right.team))
    });

    let mut ordered: Vec<(TeamId, Decision)> = Vec::with_capacity(rows.len());
    for group in sorted.chunk_by(|left, right| left.points == right.points) {
        if group.len() == 1 {
            ordered.push((group[0].team.clone(), Decision::Points));
        } else {
            rank_tied_group(group, tiebreakers, results, seed, &mut ordered);
        }
    }

    let mut ranked = Vec::with_capacity(ordered.len());
    let mut trace = RuleTrace::default();

    for (index, (team, decision)) in ordered.iter().enumerate() {
        let row = by_team
            .get(team.as_str())
            .copied()
            .ok_or_else(|| RuleError::DuplicateTeam(team.clone()))?;

        let position = index + 1;
        let mut row = row.clone();
        row.position = position;

        trace.push(TraceEntry {
            phase: None,
            team: Some(team.clone()),
            position: Some(position),
            decision: match decision {
                Decision::Points => TraceDecision::Points,
                Decision::Rule(rule) => TraceDecision::Tiebreaker { rule: *rule },
                Decision::Stable => TraceDecision::StableOrder,
            },
            detail: String::new(),
        });

        ranked.push(row);
    }

    Ok(Table {
        rows: ranked,
        trace,
    })
}

/// How the order of a team was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// Separated by points.
    Points,
    /// Separated by a tiebreaker.
    Rule(Tiebreaker),
    /// All criteria were equal, so a stable order was used.
    Stable,
}

fn rank_tied_group(
    group: &[&TableRow],
    tiebreakers: &[Tiebreaker],
    results: &[MatchResult],
    seed: u64,
    ordered: &mut Vec<(TeamId, Decision)>,
) {
    if group.len() <= 1 {
        if let Some(row) = group.first() {
            ordered.push((row.team.clone(), Decision::Stable));
        }
        return;
    }

    let Some((index, rule)) = tiebreakers
        .iter()
        .enumerate()
        .find(|(_, rule)| keys_differ(group, **rule, results, seed))
        .map(|(index, rule)| (index, *rule))
    else {
        let mut stable = group.to_vec();
        stable.sort_by(|left, right| left.team.cmp(&right.team));
        for row in stable {
            ordered.push((row.team.clone(), Decision::Stable));
        }
        return;
    };

    let mut sorted = group.to_vec();
    sorted.sort_by(|left, right| {
        let left_key = key_of(left, rule, group, results, seed);
        let right_key = key_of(right, rule, group, results, seed);
        right_key
            .cmp(&left_key)
            .then_with(|| left.team.cmp(&right.team))
    });

    let mut start = 0;
    while start < sorted.len() {
        let group_key = key_of(sorted[start], rule, group, results, seed);
        let mut end = start + 1;
        while end < sorted.len() && key_of(sorted[end], rule, group, results, seed) == group_key {
            end += 1;
        }

        let slice = &sorted[start..end];
        if slice.len() == 1 {
            ordered.push((slice[0].team.clone(), Decision::Rule(rule)));
        } else {
            rank_tied_group(slice, &tiebreakers[index + 1..], results, seed, ordered);
        }

        start = end;
    }
}

fn keys_differ(group: &[&TableRow], rule: Tiebreaker, results: &[MatchResult], seed: u64) -> bool {
    let Some(first) = group.first() else {
        return false;
    };
    let base = key_of(first, rule, group, results, seed);
    group
        .iter()
        .skip(1)
        .any(|row| key_of(row, rule, group, results, seed) != base)
}

/// Three-component sort key; every component is "higher is better".
fn key_of(
    row: &TableRow,
    rule: Tiebreaker,
    group: &[&TableRow],
    results: &[MatchResult],
    seed: u64,
) -> (i64, i64, i64) {
    match rule {
        Tiebreaker::GoalDifference => (i64::from(row.goal_difference()), 0, 0),
        Tiebreaker::GoalsFor => (i64::from(row.goals_for), 0, 0),
        Tiebreaker::FairPlay => (i64::from(row.fair_play), 0, 0),
        Tiebreaker::HeadToHead => head_to_head_key(&row.team, group, results),
        Tiebreaker::SeededDraw => (fnv1a(row.team.as_str(), seed) as i64, 0, 0),
    }
}

/// Mini-table built only from matches among the still-tied teams.
fn head_to_head_key(
    team: &TeamId,
    group: &[&TableRow],
    results: &[MatchResult],
) -> (i64, i64, i64) {
    let tied: HashSet<&str> = group.iter().map(|row| row.team.as_str()).collect();
    let mut points = 0i64;
    let mut goals_for = 0i64;
    let mut goals_against = 0i64;

    for result in results {
        if !tied.contains(result.home.as_str()) || !tied.contains(result.away.as_str()) {
            continue;
        }

        if result.home == *team {
            goals_for += i64::from(result.home_goals);
            goals_against += i64::from(result.away_goals);
            points += match result.home_goals.cmp(&result.away_goals) {
                std::cmp::Ordering::Greater => 3,
                std::cmp::Ordering::Equal => 1,
                std::cmp::Ordering::Less => 0,
            };
        } else if result.away == *team {
            goals_for += i64::from(result.away_goals);
            goals_against += i64::from(result.home_goals);
            points += match result.away_goals.cmp(&result.home_goals) {
                std::cmp::Ordering::Greater => 3,
                std::cmp::Ordering::Equal => 1,
                std::cmp::Ordering::Less => 0,
            };
        }
    }

    (points, goals_for - goals_against, goals_for)
}

/// FNV-1a, seeded, used for deterministic draws.
fn fnv1a(value: &str, seed: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
