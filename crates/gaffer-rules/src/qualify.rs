//! Resolution of entrants and qualification between phases.

use std::collections::HashSet;

use crate::error::RuleError;
use crate::ids::{PhaseId, TeamId};
use crate::model::{
    EntrantSource, GroupOutcome, PhaseOutcome, QualificationRule, QualificationSource,
    QualifiedEntrant, RankRange,
};
use crate::trace::{RuleTrace, TraceDecision, TraceEntry};

/// Resolves the teams that enter a phase.
///
/// `all_teams` is used only by [`EntrantSource::AllTeams`]; the rest read the
/// completed outcomes of earlier phases.
pub fn resolve_entrants(
    source: &EntrantSource,
    all_teams: &[TeamId],
    outcomes: &[PhaseOutcome],
) -> Result<Vec<TeamId>, RuleError> {
    let teams = match source {
        EntrantSource::AllTeams => all_teams.to_vec(),
        EntrantSource::FromPhase { phase, ranks } => {
            phase_ranks(find_outcome(outcomes, phase)?, *ranks)?
        }
        EntrantSource::GroupWinners { phase } => group_winners(find_outcome(outcomes, phase)?)?,
        EntrantSource::BestRanked { phase, count } => {
            best_ranked(find_outcome(outcomes, phase)?, *count)?
        }
    };

    let mut seen = HashSet::with_capacity(teams.len());
    for team in &teams {
        if !seen.insert(team.as_str()) {
            return Err(RuleError::DuplicateTeam(team.clone()));
        }
    }

    Ok(teams)
}

/// Resolves every qualification rule of a phase into concrete entrants.
///
/// The returned trace records which rule selected each team. Selecting the
/// same team twice is rejected as [`RuleError::DuplicateQualifier`].
pub fn resolve_qualification(
    phase: &PhaseId,
    rules: &[QualificationRule],
    outcomes: &[PhaseOutcome],
) -> Result<(Vec<QualifiedEntrant>, RuleTrace), RuleError> {
    let mut qualified = Vec::new();
    let mut trace = RuleTrace::default();
    let mut seen: HashSet<TeamId> = HashSet::new();

    for rule in rules {
        let teams = match &rule.source {
            QualificationSource::PhaseRanks {
                phase: source,
                ranks,
            } => phase_ranks(find_outcome(outcomes, source)?, *ranks)?,
            QualificationSource::GroupWinners { phase: source } => {
                group_winners(find_outcome(outcomes, source)?)?
            }
            QualificationSource::BestRanked {
                phase: source,
                count,
            } => best_ranked(find_outcome(outcomes, source)?, *count)?,
            QualificationSource::Winner { phase: source } => {
                let outcome = find_outcome(outcomes, source)?;
                vec![
                    outcome
                        .winner
                        .clone()
                        .ok_or_else(|| RuleError::MissingWinner(outcome.phase.clone()))?,
                ]
            }
        };

        let description = describe(&rule.source);

        for team in teams {
            if !seen.insert(team.clone()) {
                return Err(RuleError::DuplicateQualifier(team));
            }

            trace.push(TraceEntry {
                phase: Some(phase.clone()),
                team: Some(team.clone()),
                position: None,
                decision: TraceDecision::Qualification {
                    rule: description.clone(),
                },
                detail: format!("qualified for `{}`", rule.to),
            });

            qualified.push(QualifiedEntrant {
                team,
                to: rule.to.clone(),
            });
        }
    }

    Ok((qualified, trace))
}

/// Takes the top `per_group` teams of every group, in group order.
///
/// Useful for [`crate::model::PhaseFormat::Groups`] configurations that send
/// more than just the winner to the next phase.
pub fn group_qualifiers(groups: &[GroupOutcome], per_group: u8) -> Result<Vec<TeamId>, RuleError> {
    if groups.is_empty() {
        return Err(RuleError::InvalidGroupRequest {
            reason: "no group rankings were supplied".to_owned(),
        });
    }

    let mut ordered: Vec<&GroupOutcome> = groups.iter().collect();
    ordered.sort_by_key(|group| group.group);

    let take = usize::from(per_group);
    let mut qualified = Vec::with_capacity(ordered.len() * take);

    for group in ordered {
        if group.ranking.len() < take {
            return Err(RuleError::InvalidGroupRequest {
                reason: format!(
                    "group {} has {} teams but {} qualifiers were requested",
                    group.group,
                    group.ranking.len(),
                    take
                ),
            });
        }
        qualified.extend(group.ranking.iter().take(take).cloned());
    }

    Ok(qualified)
}

fn find_outcome<'a>(
    outcomes: &'a [PhaseOutcome],
    phase: &PhaseId,
) -> Result<&'a PhaseOutcome, RuleError> {
    outcomes
        .iter()
        .find(|outcome| &outcome.phase == phase)
        .ok_or_else(|| RuleError::UnknownPhaseOutcome(phase.clone()))
}

fn phase_ranks(outcome: &PhaseOutcome, ranks: RankRange) -> Result<Vec<TeamId>, RuleError> {
    ranks.validate()?;

    let start = usize::from(ranks.from) - 1;
    let end = usize::from(ranks.to);
    if end > outcome.ranking.len() {
        return Err(RuleError::MissingRank {
            phase: outcome.phase.clone(),
            rank: ranks.to,
        });
    }

    Ok(outcome.ranking[start..end].to_vec())
}

fn group_winners(outcome: &PhaseOutcome) -> Result<Vec<TeamId>, RuleError> {
    if outcome.groups.is_empty() {
        return Err(RuleError::MissingGroupOutcome(outcome.phase.clone()));
    }

    let mut groups: Vec<&GroupOutcome> = outcome.groups.iter().collect();
    groups.sort_by_key(|group| group.group);

    groups
        .into_iter()
        .map(|group| {
            group
                .ranking
                .first()
                .cloned()
                .ok_or_else(|| RuleError::MissingRank {
                    phase: outcome.phase.clone(),
                    rank: 1,
                })
        })
        .collect()
}

fn best_ranked(outcome: &PhaseOutcome, count: u8) -> Result<Vec<TeamId>, RuleError> {
    if count == 0 {
        return Err(RuleError::InvalidRankRange { from: 1, to: 0 });
    }

    let take = usize::from(count);
    if outcome.ranking.len() < take {
        return Err(RuleError::MissingRank {
            phase: outcome.phase.clone(),
            rank: u16::from(count),
        });
    }

    Ok(outcome.ranking[..take].to_vec())
}

fn describe(source: &QualificationSource) -> String {
    match source {
        QualificationSource::PhaseRanks { phase, ranks } => {
            format!("phase_ranks:{phase}:{}..={}", ranks.from, ranks.to)
        }
        QualificationSource::GroupWinners { phase } => format!("group_winners:{phase}"),
        QualificationSource::BestRanked { phase, count } => {
            format!("best_ranked:{phase}:{count}")
        }
        QualificationSource::Winner { phase } => format!("winner:{phase}"),
    }
}
