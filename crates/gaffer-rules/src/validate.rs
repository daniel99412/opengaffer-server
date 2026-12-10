//! Structural validation for competition definitions.
//!
//! Validation is pure and does not need a database or any team data. It checks
//! that the definition is internally coherent: unique phases, matching kinds,
//! sane group math, ordered tiebreakers and phase references that always point
//! backwards (except qualification, which points forwards).

use std::collections::HashMap;

use crate::error::RuleError;
use crate::ids::PhaseId;
use crate::model::{
    Aggregate, CompetitionDefinition, EntrantSource, Legs, PhaseDefinition, PhaseFormat, PhaseKind,
    QualificationSource,
};

impl CompetitionDefinition {
    /// Validates the whole definition.
    pub fn validate(&self) -> Result<(), RuleError> {
        if self.phases.is_empty() {
            return Err(RuleError::NoPhases);
        }

        let mut indices: HashMap<&str, usize> = HashMap::with_capacity(self.phases.len());
        for (index, phase) in self.phases.iter().enumerate() {
            if indices.insert(phase.id.as_str(), index).is_some() {
                return Err(RuleError::DuplicatePhase(phase.id.clone()));
            }
        }

        for (index, phase) in self.phases.iter().enumerate() {
            if phase.kind != phase.format.kind() {
                return Err(RuleError::PhaseKindMismatch {
                    phase: phase.id.clone(),
                });
            }

            validate_format(phase)?;
            validate_entrants(phase, index, &indices, &self.phases)?;
            validate_qualification(phase, index, &indices, &self.phases)?;
        }

        Ok(())
    }
}

fn validate_format(phase: &PhaseDefinition) -> Result<(), RuleError> {
    match &phase.format {
        PhaseFormat::League { tiebreakers, .. } => {
            if tiebreakers.is_empty() {
                return Err(RuleError::EmptyTiebreakers(phase.id.clone()));
            }
        }
        PhaseFormat::Groups {
            groups,
            teams_per_group,
            qualifiers_per_group,
            best_thirds,
            ..
        } => {
            if *groups == 0 {
                return Err(RuleError::InvalidGroupMath {
                    phase: phase.id.clone(),
                    reason: "at least one group is required".to_owned(),
                });
            }
            if *teams_per_group < 2 {
                return Err(RuleError::InvalidGroupMath {
                    phase: phase.id.clone(),
                    reason: "each group needs at least two teams".to_owned(),
                });
            }
            if qualifiers_per_group > teams_per_group {
                return Err(RuleError::InvalidGroupMath {
                    phase: phase.id.clone(),
                    reason: "qualifiers per group cannot exceed the group size".to_owned(),
                });
            }
            if best_thirds > groups {
                return Err(RuleError::InvalidGroupMath {
                    phase: phase.id.clone(),
                    reason: "best thirds cannot exceed the number of groups".to_owned(),
                });
            }
        }
        PhaseFormat::Knockout {
            legs,
            aggregate,
            away_goals,
            ..
        } => {
            match (legs, aggregate) {
                (Legs::Single, Aggregate::None) | (Legs::Double, Aggregate::Total) => {}
                (Legs::Single, Aggregate::Total) => {
                    return Err(RuleError::InvalidAggregate {
                        phase: phase.id.clone(),
                        reason: "single-leg ties cannot use an aggregate".to_owned(),
                    });
                }
                (Legs::Double, Aggregate::None) => {
                    return Err(RuleError::InvalidAggregate {
                        phase: phase.id.clone(),
                        reason: "two-legged ties require a total aggregate".to_owned(),
                    });
                }
            }

            if *away_goals && *legs == Legs::Single {
                return Err(RuleError::InvalidAggregate {
                    phase: phase.id.clone(),
                    reason: "away goals require two legs".to_owned(),
                });
            }
        }
    }

    Ok(())
}

fn validate_entrants(
    phase: &PhaseDefinition,
    index: usize,
    indices: &HashMap<&str, usize>,
    phases: &[PhaseDefinition],
) -> Result<(), RuleError> {
    match &phase.entrants {
        EntrantSource::AllTeams => Ok(()),
        EntrantSource::FromPhase {
            phase: source,
            ranks,
        } => {
            ranks.validate()?;
            let _ = resolve_backward(phase, index, source, indices, false)?;
            Ok(())
        }
        EntrantSource::GroupWinners { phase: source } => {
            let source_index = resolve_backward(phase, index, source, indices, false)?;
            if phases[source_index].kind != PhaseKind::GroupStage {
                return Err(RuleError::InvalidEntrants {
                    phase: phase.id.clone(),
                    reason: "group winners can only be read from a group stage".to_owned(),
                });
            }
            Ok(())
        }
        EntrantSource::BestRanked {
            phase: source,
            count,
        } => {
            let _ = resolve_backward(phase, index, source, indices, false)?;
            if *count == 0 {
                return Err(RuleError::InvalidEntrants {
                    phase: phase.id.clone(),
                    reason: "best ranked must select at least one team".to_owned(),
                });
            }
            Ok(())
        }
    }
}

fn validate_qualification(
    phase: &PhaseDefinition,
    index: usize,
    indices: &HashMap<&str, usize>,
    phases: &[PhaseDefinition],
) -> Result<(), RuleError> {
    for rule in &phase.qualification {
        let target = indices
            .get(rule.to.as_str())
            .ok_or_else(|| RuleError::UnknownPhase {
                phase: phase.id.clone(),
                reference: rule.to.clone(),
            })?;
        if *target <= index {
            return Err(RuleError::InvalidQualification {
                phase: phase.id.clone(),
                to: rule.to.clone(),
            });
        }

        match &rule.source {
            QualificationSource::PhaseRanks {
                phase: source,
                ranks,
            } => {
                ranks.validate()?;
                let _ = resolve_backward(phase, index, source, indices, true)?;
            }
            QualificationSource::GroupWinners { phase: source } => {
                let source_index = resolve_backward(phase, index, source, indices, true)?;
                if phases[source_index].kind != PhaseKind::GroupStage {
                    return Err(RuleError::InvalidQualificationSource {
                        phase: phase.id.clone(),
                        reason: "group winners can only be read from a group stage".to_owned(),
                    });
                }
            }
            QualificationSource::BestRanked {
                phase: source,
                count,
            } => {
                let _ = resolve_backward(phase, index, source, indices, true)?;
                if *count == 0 {
                    return Err(RuleError::InvalidQualificationSource {
                        phase: phase.id.clone(),
                        reason: "best ranked must select at least one team".to_owned(),
                    });
                }
            }
            QualificationSource::Winner { phase: source } => {
                let source_index = resolve_backward(phase, index, source, indices, true)?;
                if phases[source_index].kind != PhaseKind::Knockout {
                    return Err(RuleError::InvalidQualificationSource {
                        phase: phase.id.clone(),
                        reason: "a winner can only be read from a knockout phase".to_owned(),
                    });
                }
            }
        }
    }

    Ok(())
}

/// Resolves a reference that must point backwards.
///
/// Entrants must come from a strictly earlier phase; qualification sources may
/// read the current phase's outcome.
fn resolve_backward(
    phase: &PhaseDefinition,
    index: usize,
    reference: &PhaseId,
    indices: &HashMap<&str, usize>,
    allow_current: bool,
) -> Result<usize, RuleError> {
    let reference_index =
        *indices
            .get(reference.as_str())
            .ok_or_else(|| RuleError::UnknownPhase {
                phase: phase.id.clone(),
                reference: reference.clone(),
            })?;

    if reference_index == index && !allow_current {
        return Err(RuleError::SelfReference {
            phase: phase.id.clone(),
        });
    }
    if reference_index > index {
        return Err(RuleError::ForwardReference {
            phase: phase.id.clone(),
            reference: reference.clone(),
        });
    }

    Ok(reference_index)
}
