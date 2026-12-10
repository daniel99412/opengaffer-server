//! Resolution of knockout ties, including two-legged aggregates.

use crate::error::RuleError;
use crate::ids::TeamId;
use crate::model::{AggregateDecision, AggregateOutcome, AggregateRules, DecidedBy, MatchResult};

/// Resolves a two-legged tie from its two recorded results.
///
/// The first leg's home team is treated as the tie's "home" side. The function
/// applies, in order: aggregate goals, away goals (when enabled), the second
/// leg's extra time and the second leg's penalty shoot-out. A level tie with no
/// applicable rule returns [`RuleError::UnresolvedTie`].
pub fn resolve_aggregate(
    first_leg: &MatchResult,
    second_leg: &MatchResult,
    rules: AggregateRules,
) -> Result<AggregateOutcome, RuleError> {
    first_leg.validate()?;
    second_leg.validate()?;

    if first_leg.home != second_leg.away || first_leg.away != second_leg.home {
        return Err(RuleError::MismatchedLegs);
    }

    if first_leg.decided_by != DecidedBy::Normal {
        return Err(RuleError::InconsistentResult {
            reason: "the first leg cannot be decided by extra time or penalties".to_owned(),
        });
    }

    if second_leg.decided_by == DecidedBy::ExtraTime && !rules.extra_time {
        return Err(RuleError::InconsistentResult {
            reason: "the second leg used extra time but the rules forbid it".to_owned(),
        });
    }

    if second_leg.decided_by == DecidedBy::Penalties && !rules.penalties {
        return Err(RuleError::InconsistentResult {
            reason: "the second leg used penalties but the rules forbid them".to_owned(),
        });
    }

    let home_aggregate = u16::from(first_leg.home_goals) + u16::from(second_leg.away_goals);
    let away_aggregate = u16::from(second_leg.home_goals) + u16::from(first_leg.away_goals);

    if home_aggregate != away_aggregate {
        if second_leg.penalties.is_some() {
            return Err(RuleError::InconsistentResult {
                reason: "a shoot-out was recorded but the aggregate is not level".to_owned(),
            });
        }

        let winner = if home_aggregate > away_aggregate {
            first_leg.home.clone()
        } else {
            first_leg.away.clone()
        };
        let decided_by = if second_leg.decided_by == DecidedBy::ExtraTime {
            AggregateDecision::ExtraTime
        } else {
            AggregateDecision::Aggregate
        };

        return Ok(AggregateOutcome {
            home: first_leg.home.clone(),
            away: first_leg.away.clone(),
            home_aggregate,
            away_aggregate,
            winner,
            decided_by,
        });
    }

    if rules.away_goals {
        // The first-leg host scored its away goals in the second leg, and the
        // first-leg visitor scored its away goals in the first leg.
        let home_away_goals = u16::from(second_leg.away_goals);
        let away_away_goals = u16::from(first_leg.away_goals);

        if home_away_goals != away_away_goals {
            if second_leg.penalties.is_some() {
                return Err(RuleError::InconsistentResult {
                    reason: "a shoot-out was recorded but away goals decide the tie".to_owned(),
                });
            }

            let winner = if home_away_goals > away_away_goals {
                first_leg.home.clone()
            } else {
                first_leg.away.clone()
            };

            return Ok(AggregateOutcome {
                home: first_leg.home.clone(),
                away: first_leg.away.clone(),
                home_aggregate,
                away_aggregate,
                winner,
                decided_by: AggregateDecision::AwayGoals,
            });
        }
    }

    if second_leg.decided_by == DecidedBy::Penalties {
        let Some((home_penalties, away_penalties)) = second_leg.penalties else {
            return Err(RuleError::MissingPenalties);
        };

        // The second leg is hosted by the first-leg visitor.
        let winner = if home_penalties > away_penalties {
            second_leg.home.clone()
        } else {
            second_leg.away.clone()
        };

        return Ok(AggregateOutcome {
            home: first_leg.home.clone(),
            away: first_leg.away.clone(),
            home_aggregate,
            away_aggregate,
            winner,
            decided_by: AggregateDecision::Penalties,
        });
    }

    Err(RuleError::UnresolvedTie {
        reason: "aggregate is level and no away-goal or shoot-out rule applied".to_owned(),
    })
}

/// Resolves a single-leg tie.
///
/// A level score is only resolvable when the result carries a penalty
/// shoot-out.
pub fn resolve_single_leg(result: &MatchResult) -> Result<TeamId, RuleError> {
    result.validate()?;
    result
        .winner()
        .cloned()
        .ok_or_else(|| RuleError::UnresolvedTie {
            reason: "single-leg tie is level and no shoot-out was recorded".to_owned(),
        })
}
