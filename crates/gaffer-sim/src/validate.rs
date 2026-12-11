//! Input validation for the match engine.

use crate::SimError;
use crate::model::{MatchInput, TeamSide, TeamSnapshot};

/// Minimum number of players a team must bring to a match.
const MIN_SQUAD: usize = 11;

/// Validates a whole match input before any random number is drawn.
pub(crate) fn validate(input: &MatchInput) -> Result<(), SimError> {
    if input.home.id == input.away.id {
        return Err(SimError::DuplicateTeamId(input.home.id.clone()));
    }

    validate_team(&input.home, TeamSide::Home)?;
    validate_team(&input.away, TeamSide::Away)?;

    Ok(())
}

fn validate_team(team: &TeamSnapshot, side: TeamSide) -> Result<(), SimError> {
    if team.players.is_empty() {
        return Err(SimError::EmptyTeam { team: side });
    }

    if team.players.len() < MIN_SQUAD {
        return Err(SimError::NotEnoughPlayers {
            team: side,
            players: team.players.len(),
        });
    }

    let mut seen: Vec<&str> = Vec::with_capacity(team.players.len());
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
