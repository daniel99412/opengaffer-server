//! Line-up selection and team strength.
//!
//! The engine always picks a deterministic best eleven: the strongest one
//! goalkeeper, four defenders, four midfielders and two forwards, filling any
//! shortfall with the best remaining players. Ties are broken by player id so
//! the same snapshot always produces the same eleven.

use crate::model::{PlayerSnapshot, Position, TeamSnapshot};

/// Number of players on the pitch per side.
pub(crate) const LINEUP_SIZE: usize = 11;

/// Attack and defence ratings derived from the selected eleven.
pub(crate) struct Strength {
    /// Attacking rating, or `None` when the eleven has no attacking weight.
    pub(crate) attack: Option<f64>,
    /// Defensive rating, or `None` when the eleven has no defensive weight.
    pub(crate) defense: Option<f64>,
}

/// Selects the deterministic best eleven from a squad as owned snapshots.
///
/// Interactive match flows need the exact eleven the engine would choose so
/// they can store it, show it and derive the bench. The selection itself is the
/// same one [`crate::simulate`] performs internally.
pub fn select_best_xi(team: &TeamSnapshot) -> Vec<PlayerSnapshot> {
    select_xi(team).into_iter().cloned().collect()
}

/// Selects the best eleven from a squad.
pub(crate) fn select_xi(team: &TeamSnapshot) -> Vec<&PlayerSnapshot> {
    const REQUIREMENTS: [(Position, usize); 4] = [
        (Position::Goalkeeper, 1),
        (Position::Defender, 4),
        (Position::Midfielder, 4),
        (Position::Forward, 2),
    ];

    let mut used = vec![false; team.players.len()];
    let mut xi: Vec<&PlayerSnapshot> = Vec::with_capacity(LINEUP_SIZE);

    for (position, needed) in REQUIREMENTS {
        let mut group: Vec<usize> = (0..team.players.len())
            .filter(|&index| !used[index] && team.players[index].position == position)
            .collect();
        group.sort_by(|&a, &b| compare_players(&team.players[a], &team.players[b]));

        for &index in group.iter().take(needed) {
            used[index] = true;
            xi.push(&team.players[index]);
        }
    }

    if xi.len() < LINEUP_SIZE {
        let mut rest: Vec<usize> = (0..team.players.len())
            .filter(|&index| !used[index])
            .collect();
        rest.sort_by(|&a, &b| compare_players(&team.players[a], &team.players[b]));

        let remaining = LINEUP_SIZE.saturating_sub(xi.len());
        for &index in rest.iter().take(remaining) {
            used[index] = true;
            xi.push(&team.players[index]);
        }
    }

    xi
}

/// Computes attack and defence ratings for an eleven.
pub(crate) fn strengths(xi: &[&PlayerSnapshot]) -> Strength {
    Strength {
        attack: weighted_average(xi, attack_weight),
        defense: weighted_average(xi, defense_weight),
    }
}

/// Unweighted mean ability of an eleven, used as a fallback rating.
pub(crate) fn overall(xi: &[&PlayerSnapshot]) -> f64 {
    if xi.is_empty() {
        return 50.0;
    }

    let sum: f64 = xi.iter().map(|player| f64::from(player.ability)).sum();
    sum / xi.len() as f64
}

fn compare_players(a: &PlayerSnapshot, b: &PlayerSnapshot) -> std::cmp::Ordering {
    b.ability.cmp(&a.ability).then_with(|| a.id.cmp(&b.id))
}

fn weighted_average(xi: &[&PlayerSnapshot], weight: fn(Position) -> f64) -> Option<f64> {
    let mut sum = 0.0;
    let mut total = 0.0;

    for player in xi {
        let w = weight(player.position);
        sum += w * f64::from(player.ability);
        total += w;
    }

    (total > 0.0).then(|| sum / total)
}

fn attack_weight(position: Position) -> f64 {
    match position {
        Position::Goalkeeper => 0.0,
        Position::Defender => 0.6,
        Position::Midfielder => 1.6,
        Position::Forward => 3.0,
    }
}

fn defense_weight(position: Position) -> f64 {
    match position {
        Position::Goalkeeper => 3.0,
        Position::Defender => 3.0,
        Position::Midfielder => 0.8,
        Position::Forward => 0.2,
    }
}
