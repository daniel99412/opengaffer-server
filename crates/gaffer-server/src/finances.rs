//! Read-only club finances: `clubs.finances`.
//!
//! Returns a club's transfer budget, wage ceiling and current annual wage bill
//! together with its money ledger. No token is required: like `clubs.squad`, the
//! method exposes read-only game data.
//!
//! `season_id` is optional. When present, both the totals and the entries are
//! scoped to that season. When absent, the totals cover the newest season while
//! the entries span every season, newest first, capped at [`MAX_ENTRIES`]. The
//! `season_id` field in the response echoes the season the totals describe (the
//! requested one or, when omitted, the newest) and is `null` only when the world
//! has no seasons.
//!
//! `annual_wage_cents` is always the club's *current* active wage bill: contracts
//! are not tagged with a season, so this figure does not change with the filter.

use gaffer_db::{Database, LedgerEntry, Season};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["clubs.finances"];

/// Maximum number of ledger entries returned by one call.
const MAX_ENTRIES: i64 = 50;

/// Returns whether `name` is a finances request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a finances request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "clubs.finances" => clubs_finances(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn clubs_finances(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let club_id = required_id(args, "club_id")?;
    let requested_season = optional_id(args, "season_id")?;

    ensure_world(db, &world_id).await?;

    let club = db
        .load_club(&world_id, &club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;

    // Resolve the season the totals describe. A requested season must exist; when
    // omitted we fall back to the newest season (or no season at all).
    let totals_season = match requested_season.as_deref() {
        Some(season_id) => Some(
            db.load_season(&world_id, season_id)
                .await?
                .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))?,
        ),
        None => newest_season(db, &world_id).await?,
    };

    let entries = db
        .list_ledger_entries(
            &world_id,
            &club_id,
            requested_season.as_deref(),
            MAX_ENTRIES,
        )
        .await?;

    let annual_wage_cents = db.annual_wage_total(&world_id, &club_id).await?;

    let mut totals = Totals::default();
    if let Some(season) = &totals_season {
        for row in db.ledger_totals(&world_id, &club_id, &season.id).await? {
            totals.add(&row.entry_kind, row.amount_cents);
        }
    }

    Ok(json!({
        "world_id": world_id,
        "club_id": club_id,
        "season_id": totals_season.as_ref().map(|season| &season.id),
        "budget_cents": club.budget_cents,
        "wage_budget_cents": club.wage_budget_cents,
        "annual_wage_cents": annual_wage_cents,
        "entries": entries.iter().map(entry_value).collect::<Vec<_>>(),
        "totals": {
            "matchday": totals.matchday,
            "wages": totals.wages,
            "transfer": totals.transfer,
            "prize": totals.prize,
            "other": totals.other,
            "net": totals.net(),
        },
    }))
}

/// Ledger totals per entry kind for one season.
#[derive(Debug, Default)]
struct Totals {
    matchday: i64,
    wages: i64,
    transfer: i64,
    prize: i64,
    other: i64,
}

impl Totals {
    fn add(&mut self, entry_kind: &str, amount_cents: i64) {
        let bucket = match entry_kind {
            "matchday" => &mut self.matchday,
            "wages" => &mut self.wages,
            "transfer" => &mut self.transfer,
            "prize" => &mut self.prize,
            _ => &mut self.other,
        };
        *bucket = bucket.saturating_add(amount_cents);
    }

    fn net(&self) -> i64 {
        self.matchday
            .saturating_add(self.wages)
            .saturating_add(self.transfer)
            .saturating_add(self.prize)
            .saturating_add(self.other)
    }
}

fn entry_value(entry: &LedgerEntry) -> Value {
    json!({
        "id": &entry.id,
        "entry_kind": &entry.entry_kind,
        "amount_cents": entry.amount_cents,
        "fixture_id": &entry.fixture_id,
        "description": &entry.description,
        "created_at": entry.created_at,
    })
}

/// Newest season by `starts_on`, then `id`.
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

async fn ensure_world(db: &Database, world_id: &str) -> Result<(), RequestError> {
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(world_id)
        .fetch_optional(db.pool())
        .await?;

    found
        .map(|_| ())
        .ok_or_else(|| RequestError::not_found(format!("world not found: {world_id}")))
}
