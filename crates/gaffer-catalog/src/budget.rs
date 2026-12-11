//! Keeps club wage ceilings consistent with the squads a pack ships.
//!
//! Budgets are an input to the pack, while wages are produced by the squad
//! generators. When both are derived independently from reputation they drift:
//! the generated senior wage bill ends up around twice the computed ceiling, so
//! the first market move is rejected. The post-pass here rewrites every club's
//! `wage_budget` from the senior contracts that actually exist, leaving
//! headroom for one or two signings.

use std::collections::HashMap;

use crate::model::{AgeGroup, Club, ContractSeed, Team};

/// Percentage of the active senior wage bill granted as wage ceiling.
///
/// `125` leaves 25% headroom so a club can sign without first selling.
pub(crate) const WAGE_HEADROOM_PERCENT: u64 = 125;

/// Rewrites every club's `wage_budget` from its active senior wage bill.
///
/// Only contracts attached to a [`AgeGroup::Senior`] team count; youth wages do
/// not consume the first-team ceiling. The pass reads the already-generated
/// rows and never draws RNG values, so ids, names and row counts are unchanged.
/// Clubs without a senior squad keep a ceiling of zero.
pub(crate) fn normalize_wage_budgets(
    clubs: &mut [Club],
    teams: &[Team],
    contracts: &[ContractSeed],
) {
    let senior_teams: HashMap<&str, ()> = teams
        .iter()
        .filter(|team| team.age_group == AgeGroup::Senior)
        .map(|team| (team.id.as_str(), ()))
        .collect();

    let mut wage_bills: HashMap<&str, u64> = HashMap::new();
    for contract in contracts {
        if senior_teams.contains_key(contract.team_id.as_str()) {
            let bill = wage_bills.entry(contract.club_id.as_str()).or_insert(0);
            *bill = bill.saturating_add(contract.wage);
        }
    }

    for club in clubs.iter_mut() {
        let bill = wage_bills.get(club.id.as_str()).copied().unwrap_or(0);
        club.wage_budget = wage_ceiling(bill);
    }
}

/// Returns the ceiling for a senior wage bill, in the same unit as the bill.
///
/// Integer arithmetic keeps the result deterministic: `bill * 125 / 100`
/// (truncated), never a float.
pub(crate) fn wage_ceiling(active_senior_wages: u64) -> u64 {
    active_senior_wages
        .saturating_mul(WAGE_HEADROOM_PERCENT)
        .saturating_div(100)
}
