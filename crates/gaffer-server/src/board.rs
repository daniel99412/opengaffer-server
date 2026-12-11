//! Board objectives: per-club, per-season expectations.
//!
//! Two responsibilities live here:
//!
//! * **Planning** the expectation tiers from club reputation, used by
//!   `world.create` (fresh season) and `world.offseason` (carry confidence
//!   between seasons).
//! * The read-only `clubs.board` request, which returns a club's current
//!   objective plus its recent history, newest first.
//!
//! The tiers are fixed: the two strongest clubs are asked to win the title, the
//! next four to finish top four, the next six top eight and everyone else to
//! survive (finishing 16th or worse fails). Confidence starts at 60 and moves
//! by ±10 between seasons, clamped to `20..=90`.

use std::collections::HashMap;

use gaffer_db::{BoardHistoryEntry, BoardObjective, Club, Database, NewBoardObjective, Season};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["clubs.board"];

/// Maximum number of history rows returned by `clubs.board`.
const MAX_HISTORY: i64 = 5;

/// Confidence for a club's first objective or when no previous result exists.
const FRESH_CONFIDENCE: i32 = 60;

/// Confidence movement after a met or failed objective.
const CONFIDENCE_STEP: i32 = 10;

/// Lower clamp for carried confidence.
const CONFIDENCE_MIN: i32 = 20;

/// Upper clamp for carried confidence.
const CONFIDENCE_MAX: i32 = 90;

/// A board objective computed for one club before it is persisted.
#[derive(Debug, Clone)]
pub(crate) struct PlannedObjective {
    /// Club the objective belongs to.
    pub club_id: String,
    /// Expectation tier.
    pub expectation: &'static str,
    /// Position the club must finish at or above.
    pub target_position: i32,
    /// Board confidence in `0..=100`.
    pub confidence: i32,
}

/// Returns whether `name` is a board request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a board request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "clubs.board" => clubs_board(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

// ── planning ───────────────────────────────────────────────────────────────

/// Maps a 1-based reputation rank to its expectation tier and target position.
pub(crate) fn tier_for_rank(rank: usize) -> (&'static str, i32) {
    match rank {
        1..=2 => ("title", 1),
        3..=6 => ("top4", 4),
        7..=12 => ("top8", 8),
        _ => ("survive", 15),
    }
}

/// Carries confidence from one season to the next.
pub(crate) fn next_confidence(previous: i32, met: bool) -> i32 {
    let delta = if met {
        CONFIDENCE_STEP
    } else {
        -CONFIDENCE_STEP
    };

    previous
        .saturating_add(delta)
        .clamp(CONFIDENCE_MIN, CONFIDENCE_MAX)
}

/// Ranks `clubs` by reputation descending and `id` ascending, then assigns one
/// objective per club.
///
/// `prior_confidence` supplies the confidence already carried into this season
/// per club. Clubs missing from the map (or a fresh world with no map) start at
/// [`FRESH_CONFIDENCE`].
pub(crate) fn plan_objectives(
    clubs: &[Club],
    prior_confidence: Option<&HashMap<String, i32>>,
) -> Vec<PlannedObjective> {
    let mut ranked: Vec<&Club> = clubs.iter().collect();
    ranked.sort_by(|left, right| {
        right
            .reputation
            .cmp(&left.reputation)
            .then_with(|| left.id.cmp(&right.id))
    });

    ranked
        .iter()
        .enumerate()
        .map(|(index, club)| {
            let (expectation, target_position) = tier_for_rank(index + 1);
            let confidence = prior_confidence
                .and_then(|map| map.get(&club.id).copied())
                .unwrap_or(FRESH_CONFIDENCE);

            PlannedObjective {
                club_id: club.id.clone(),
                expectation,
                target_position,
                confidence,
            }
        })
        .collect()
}

/// Persists a fresh season's objectives (used by `world.create`).
pub(crate) async fn create_season_objectives(
    db: &Database,
    world_id: &str,
    season_id: &str,
    clubs: &[Club],
) -> Result<usize, RequestError> {
    let planned = plan_objectives(clubs, None);

    for objective in &planned {
        db.insert_board_objective(
            world_id,
            &NewBoardObjective {
                season_id: season_id.to_owned(),
                club_id: objective.club_id.clone(),
                expectation: objective.expectation.to_owned(),
                target_position: objective.target_position,
                confidence: objective.confidence,
                status: "pending".to_owned(),
            },
        )
        .await?;
    }

    Ok(planned.len())
}

/// Closes the finished season's objectives and creates the next season's.
///
/// Runs inside the offseason transaction so a failure cannot leave statuses and
/// next-season rows out of sync. Returns how many objectives were created for
/// the next season.
pub(crate) async fn roll_season_objectives(
    tx: &mut Transaction<'_, Postgres>,
    world_id: &str,
    closed_season_id: &str,
    next_season_id: &str,
    clubs: &[Club],
    closing_positions: &HashMap<String, i32>,
    closed_objectives: &[BoardObjective],
) -> Result<usize, sqlx::Error> {
    let by_club: HashMap<&str, &BoardObjective> = closed_objectives
        .iter()
        .map(|objective| (objective.club_id.as_str(), objective))
        .collect();

    let mut statuses: Vec<(String, String)> = Vec::new();
    let mut next_confidences: HashMap<String, i32> = HashMap::new();

    for club in clubs {
        let prior = by_club.get(club.id.as_str());
        let position = closing_positions.get(&club.id).copied();

        // A club with no standings row still fails its objective, but the
        // missing result carries no confidence signal: the next one starts at
        // the fresh value.
        let met = match (prior, position) {
            (Some(prior), Some(position)) => position <= prior.target_position,
            _ => false,
        };

        if let Some(prior) = prior {
            statuses.push((
                prior.club_id.clone(),
                if met { "met" } else { "failed" }.to_owned(),
            ));
        }

        let confidence = match (prior, position) {
            (Some(prior), Some(_)) => next_confidence(prior.confidence, met),
            _ => FRESH_CONFIDENCE,
        };
        next_confidences.insert(club.id.clone(), confidence);
    }

    for (club_id, status) in &statuses {
        sqlx::query(
            "UPDATE world.board_objectives
             SET status = $4, updated_at = now()
             WHERE world_id = $1 AND season_id = $2 AND club_id = $3",
        )
        .bind(world_id)
        .bind(closed_season_id)
        .bind(club_id)
        .bind(status)
        .execute(&mut **tx)
        .await?;
    }

    let planned = plan_objectives(clubs, Some(&next_confidences));
    for objective in &planned {
        sqlx::query(
            "INSERT INTO world.board_objectives
             (world_id, season_id, club_id, expectation, target_position, confidence, status)
             VALUES ($1, $2, $3, $4, $5, $6, 'pending')
             ON CONFLICT (world_id, season_id, club_id) DO UPDATE
             SET expectation = EXCLUDED.expectation,
                 target_position = EXCLUDED.target_position,
                 confidence = EXCLUDED.confidence,
                 status = EXCLUDED.status,
                 updated_at = now()",
        )
        .bind(world_id)
        .bind(next_season_id)
        .bind(&objective.club_id)
        .bind(objective.expectation)
        .bind(objective.target_position)
        .bind(objective.confidence)
        .execute(&mut **tx)
        .await?;
    }

    Ok(planned.len())
}

// ── read handler ───────────────────────────────────────────────────────────

async fn clubs_board(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let club_id = required_id(args, "club_id")?;
    let requested_season = optional_id(args, "season_id")?;

    ensure_world(db, &world_id).await?;

    let club = db
        .load_club(&world_id, &club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;

    let season = match requested_season.as_deref() {
        Some(season_id) => Some(
            db.load_season(&world_id, season_id)
                .await?
                .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))?,
        ),
        None => newest_season(db, &world_id).await?,
    };

    let objective = match &season {
        Some(season) => {
            db.load_board_objective(&world_id, &season.id, &club_id)
                .await?
        }
        None => None,
    };

    // History is trimmed at the requested season so a historical board view
    // never shows objectives from seasons that have not happened yet.
    let history = db
        .list_club_board_history(
            &world_id,
            &club_id,
            season.as_ref().map(|season| season.starts_on),
            MAX_HISTORY,
        )
        .await?;

    Ok(json!({
        "world_id": world_id,
        "club_id": club_id,
        "club_name": club.name,
        "season_id": season.as_ref().map(|season| &season.id),
        "objective": objective.as_ref().map(objective_value),
        "history": history.iter().map(history_value).collect::<Vec<_>>(),
    }))
}

fn objective_value(objective: &BoardObjective) -> Value {
    json!({
        "expectation": &objective.expectation,
        "target_position": objective.target_position,
        "confidence": objective.confidence,
        "status": &objective.status,
        "updated_at": objective.updated_at,
    })
}

fn history_value(entry: &BoardHistoryEntry) -> Value {
    json!({
        "season_id": &entry.season_id,
        "season_name": &entry.season_name,
        "expectation": &entry.expectation,
        "target_position": entry.target_position,
        "confidence": entry.confidence,
        "status": &entry.status,
    })
}

// ── helpers ────────────────────────────────────────────────────────────────

async fn newest_season(db: &Database, world_id: &str) -> Result<Option<Season>, RequestError> {
    let season = sqlx::query_as::<_, Season>(
        "SELECT world_id, id, competition_id, edition_id, name, status, seed,
                starts_on, ends_on
         FROM world.seasons
         WHERE world_id = $1
         ORDER BY starts_on DESC, id DESC
         LIMIT 1",
    )
    .bind(world_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(season)
}

async fn ensure_world(db: &Database, world_id: &str) -> Result<(), RequestError> {
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(world_id)
        .fetch_optional(db.pool())
        .await?;

    found
        .map(|_| ())
        .ok_or_else(|| RequestError::not_found(format!("world not found: {world_id}")))
}

fn required_id(args: &Value, key: &str) -> Result<String, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn optional_id(args: &Value, key: &str) -> Result<Option<String>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string when present"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{next_confidence, tier_for_rank};

    #[test]
    fn tiers_follow_the_reputation_rank() {
        assert_eq!(tier_for_rank(1), ("title", 1));
        assert_eq!(tier_for_rank(2), ("title", 1));
        assert_eq!(tier_for_rank(3), ("top4", 4));
        assert_eq!(tier_for_rank(6), ("top4", 4));
        assert_eq!(tier_for_rank(7), ("top8", 8));
        assert_eq!(tier_for_rank(12), ("top8", 8));
        assert_eq!(tier_for_rank(13), ("survive", 15));
        assert_eq!(tier_for_rank(18), ("survive", 15));
        assert_eq!(tier_for_rank(19), ("survive", 15));
    }

    #[test]
    fn confidence_moves_ten_and_clamps() {
        assert_eq!(next_confidence(60, true), 70);
        assert_eq!(next_confidence(60, false), 50);
        assert_eq!(next_confidence(85, true), 90);
        assert_eq!(next_confidence(95, true), 90);
        assert_eq!(next_confidence(25, false), 20);
        assert_eq!(next_confidence(10, false), 20);
    }
}
