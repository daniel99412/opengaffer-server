//! Shared transfer-signing service.
//!
//! Both the manager command `transfers.sign` and the host command
//! `world.ai_market` funnel every move through [`sign_player`]. Keeping the
//! legality guards (budget, wage ceiling, squad caps and seller minimums) and
//! the atomic persistence call here means the two entry points can never drift
//! apart.

use chrono::{Duration, Utc};
use gaffer_db::{
    Club, Contract, Database, NewLedgerEntry, Player, Season, SigningRecord, ledger_entry_id,
};

use crate::service::RequestError;

/// Hard cap on a squad after a signing.
pub(crate) const MAX_SQUAD: usize = 26;
/// Minimum legal squad size.
pub(crate) const MIN_SQUAD: usize = 16;
/// Minimum number of goalkeepers a squad must keep.
pub(crate) const MIN_KEEPERS: usize = 2;
/// Maximum contract length accepted by a signing.
pub(crate) const MAX_YEARS: i64 = 5;

/// Durable money is stored in cents; the demo's market helpers reason in
/// thousands, so this is the conversion factor. Only the transfer fee keeps
/// using the demo scale; wages were realigned with the catalog (see
/// [`wage_cents_for`]).
const THOUSANDS_TO_CENTS: i64 = 100_000;

/// Senior wage coefficient, in cents per squared ability point.
///
/// The catalog ships senior wages as `ability² * 8_000` pesos and `world.create`
/// stores those pesos as cents (×100), so the live scale is
/// `ability² * 800_000` cents. This is the same unit as
/// `world.contracts.wage_cents` and every club's `wage_budget_cents`.
const WAGE_CENTS_PER_ABILITY_SQUARED: i64 = 800_000;

/// Ability floor for the wage curve.
///
/// The catalog's senior squads never ship below this, so it also keeps the
/// formula sane for degenerate inputs: an ability of 40 or less still earns the
/// ability-40 wage instead of collapsing toward zero.
const MIN_WAGE_ABILITY: i16 = 40;

/// One validated signing, already resolved to concrete ids and terms.
pub(crate) struct SigningRequest<'a> {
    /// World the move happens in.
    pub world_id: &'a str,
    /// Season the transfer is recorded in.
    pub season_id: &'a str,
    /// Player that moves.
    pub player_id: &'a str,
    /// Club the player joins.
    pub to_club_id: &'a str,
    /// Club the player leaves; `None` for a free agent.
    pub from_club_id: Option<&'a str>,
    /// Transfer fee, in cents.
    pub fee_cents: i64,
    /// New wage, in cents.
    pub wage_cents: i64,
    /// Contract length in years.
    pub years: i64,
}

/// Loads the player, clubs and active contract, enforces every legality guard
/// and persists the move atomically.
///
/// This is the single implementation shared by `transfers.sign` and
/// `world.ai_market`; callers are responsible for authentication and choosing
/// the buyer/seller ids.
pub(crate) async fn sign_player(
    db: &Database,
    request: &SigningRequest<'_>,
) -> Result<SigningRecord, RequestError> {
    let player = db
        .load_player(request.world_id, request.player_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("player not found: {}", request.player_id))
        })?;

    let to_club = db
        .load_club(request.world_id, request.to_club_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("club not found: {}", request.to_club_id))
        })?;

    let active_contract = load_active_contract(db, request.world_id, request.player_id).await?;

    let from_club = resolve_seller(db, request, &active_contract).await?;

    // A signing may never undercut the player's deterministic market wage.
    // This is the same floor the AI market pays, so legal AI moves pass
    // unchanged while a human cannot grab a player for a token salary.
    let market_wage_cents = wage_cents_for(player.ability);
    if request.wage_cents < market_wage_cents {
        return Err(RequestError::invalid_args(format!(
            "wage_cents is below the player's market value of {market_wage_cents}"
        )));
    }

    check_buyer_affordable(db, &to_club, request.fee_cents, request.wage_cents).await?;
    check_buyer_squad(db, request.world_id, &to_club, &player).await?;
    if let Some(from_club) = &from_club {
        check_seller_squad(db, request.world_id, from_club, &player).await?;
    }

    let signed_on = Utc::now().date_naive();
    let expires_on = signed_on + Duration::days(365 * request.years);
    let signing = gaffer_db::NewSigning {
        transfer_id: ulid::Ulid::new().to_string(),
        contract_id: ulid::Ulid::new().to_string(),
        season_id: request.season_id.to_owned(),
        player_id: request.player_id.to_owned(),
        from_club_id: from_club.as_ref().map(|club| club.id.clone()),
        to_club_id: request.to_club_id.to_owned(),
        fee_cents: request.fee_cents,
        wage_cents: request.wage_cents,
        years_remaining: i16::try_from(request.years).unwrap_or(i16::MAX),
        signed_on,
        expires_on,
    };

    let ledger = transfer_ledger(request, &player, from_club.as_ref());

    db.record_signing_with_ledger(request.world_id, &signing, &ledger)
        .await
        .map_err(Into::into)
}

/// Builds the `transfer` ledger rows for a signing.
///
/// A paid move debits the buyer and credits the seller with the same fee, so
/// the two rows always net to zero for the league. Free-agent moves (fee 0)
/// move no cash and leave no ledger row; the budget update remains the
/// authoritative change either way.
///
/// Entry ids derive from the world, season, player, both clubs, the fee and the
/// side, so the same move always yields the same ids instead of depending on
/// the generated transfer ULID.
fn transfer_ledger(
    request: &SigningRequest<'_>,
    player: &Player,
    seller: Option<&Club>,
) -> Vec<NewLedgerEntry> {
    if request.fee_cents <= 0 {
        return Vec::new();
    }

    let seller_id = seller.map_or("", |club| club.id.as_str());
    let base = format!(
        "transfer|{}|{}|{}|{}|{}|{}",
        request.world_id,
        request.season_id,
        request.player_id,
        request.to_club_id,
        seller_id,
        request.fee_cents
    );

    let mut entries = Vec::with_capacity(2);
    entries.push(NewLedgerEntry {
        id: ledger_entry_id(&format!("{base}|buyer")),
        club_id: request.to_club_id.to_owned(),
        season_id: request.season_id.to_owned(),
        entry_kind: "transfer".to_owned(),
        amount_cents: -request.fee_cents,
        fixture_id: None,
        description: format!("Signed {}", player.name),
    });

    if let Some(seller) = seller {
        entries.push(NewLedgerEntry {
            id: ledger_entry_id(&format!("{base}|seller")),
            club_id: seller.id.clone(),
            season_id: request.season_id.to_owned(),
            entry_kind: "transfer".to_owned(),
            amount_cents: request.fee_cents,
            fixture_id: None,
            description: format!("Sold {}", player.name),
        });
    }

    entries
}

/// Resolves the selling club from the declared `from_club_id` and the player's
/// live contract, rejecting mismatches.
async fn resolve_seller(
    db: &Database,
    request: &SigningRequest<'_>,
    active_contract: &Option<Contract>,
) -> Result<Option<Club>, RequestError> {
    match request.from_club_id {
        Some(from_club_id) => {
            if from_club_id == request.to_club_id {
                return Err(RequestError::same_club(
                    "the selling club and buying club are the same",
                ));
            }

            let from_club = db
                .load_club(request.world_id, from_club_id)
                .await?
                .ok_or_else(|| {
                    RequestError::not_found(format!("club not found: {from_club_id}"))
                })?;

            match active_contract {
                Some(contract) if contract.club_id == from_club_id => Ok(Some(from_club)),
                _ => Err(RequestError::free_agent_mismatch(format!(
                    "player {} is not under an active contract at {from_club_id}",
                    request.player_id
                ))),
            }
        }
        None => {
            if let Some(contract) = active_contract {
                return Err(RequestError::free_agent_mismatch(format!(
                    "player {} is under contract at {}",
                    request.player_id, contract.club_id
                )));
            }
            Ok(None)
        }
    }
}

/// Loads the player's most recent active contract, if any.
pub(crate) async fn load_active_contract(
    db: &Database,
    world_id: &str,
    player_id: &str,
) -> Result<Option<Contract>, RequestError> {
    let contract = sqlx::query_as::<_, Contract>(
        "SELECT world_id, id, player_id, club_id, wage_cents, years_remaining,
                signed_on, expires_on, active
         FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND active
         ORDER BY signed_on DESC, id
         LIMIT 1",
    )
    .bind(world_id)
    .bind(player_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(contract)
}

/// Sum of a club's active wages, in cents.
pub(crate) async fn active_wage_bill(
    db: &Database,
    world_id: &str,
    club_id: &str,
) -> Result<i64, RequestError> {
    let bill: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(wage_cents), 0)::bigint
         FROM world.contracts
         WHERE world_id = $1 AND club_id = $2 AND active",
    )
    .bind(world_id)
    .bind(club_id)
    .fetch_one(db.pool())
    .await?;

    Ok(bill)
}

/// Checks the buyer can absorb both the fee and the new wage.
pub(crate) async fn check_buyer_affordable(
    db: &Database,
    buyer: &Club,
    fee_cents: i64,
    wage_cents: i64,
) -> Result<(), RequestError> {
    if buyer.budget_cents < fee_cents {
        return Err(RequestError::budget_exceeded(format!(
            "fee {fee_cents} exceeds the transfer budget {}",
            buyer.budget_cents
        )));
    }

    let wage_bill = active_wage_bill(db, &buyer.world_id, &buyer.id).await?;

    if wage_bill.saturating_add(wage_cents) > buyer.wage_budget_cents {
        return Err(RequestError::budget_exceeded(format!(
            "wage bill {} plus {wage_cents} exceeds the wage budget {}",
            wage_bill, buyer.wage_budget_cents
        )));
    }

    Ok(())
}

/// Checks the signing keeps the buyer within the squad size and keeper floors.
pub(crate) async fn check_buyer_squad(
    db: &Database,
    world_id: &str,
    buyer: &Club,
    player: &Player,
) -> Result<(), RequestError> {
    let squad = db.list_players(world_id, &buyer.id).await?;
    let total = squad.len().saturating_add(1);
    let keepers = squad
        .iter()
        .filter(|squad_player| squad_player.position == "goalkeeper")
        .count()
        .saturating_add(usize::from(player.position == "goalkeeper"));

    if total > MAX_SQUAD {
        return Err(RequestError::squad_limit(format!(
            "buyer squad would reach {total} players (max {MAX_SQUAD})"
        )));
    }
    if total < MIN_SQUAD || keepers < MIN_KEEPERS {
        return Err(RequestError::squad_limit(format!(
            "buyer squad would have {total} players and {keepers} goalkeepers"
        )));
    }

    Ok(())
}

/// Checks the sale leaves the seller above the squad and keeper floors.
pub(crate) async fn check_seller_squad(
    db: &Database,
    world_id: &str,
    seller: &Club,
    player: &Player,
) -> Result<(), RequestError> {
    let squad = db.list_players(world_id, &seller.id).await?;
    let total = squad.len().saturating_sub(1);
    let keepers = squad
        .iter()
        .filter(|squad_player| squad_player.position == "goalkeeper")
        .count()
        .saturating_sub(usize::from(player.position == "goalkeeper"));

    if total < MIN_SQUAD {
        return Err(RequestError::squad_limit(format!(
            "seller squad would drop to {total} players (min {MIN_SQUAD})"
        )));
    }
    if keepers < MIN_KEEPERS {
        return Err(RequestError::squad_limit(format!(
            "seller squad would be left with {keepers} goalkeepers (min {MIN_KEEPERS})"
        )));
    }

    Ok(())
}

/// Resolves an optional season id to a season, defaulting to the newest one.
pub(crate) async fn resolve_season(
    db: &Database,
    world_id: &str,
    season_id: Option<&str>,
) -> Result<Season, RequestError> {
    match season_id {
        Some(season_id) => db
            .load_season(world_id, season_id)
            .await?
            .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}"))),
        None => {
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

            season
                .ok_or_else(|| RequestError::not_found(format!("world has no season: {world_id}")))
        }
    }
}

/// Ensures the world row exists.
pub(crate) async fn ensure_world(db: &Database, world_id: &str) -> Result<(), RequestError> {
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(world_id)
        .fetch_optional(db.pool())
        .await?;

    found
        .map(|_| ())
        .ok_or_else(|| RequestError::not_found(format!("world not found: {world_id}")))
}

/// Deterministic wage for a player ability, in cents.
///
/// Aligned with the catalog's senior wage scale: `ability² * 800_000` cents,
/// which is `world.create`'s `ability² * 8_000` pesos converted to cents. The
/// ability is floored at [`MIN_WAGE_ABILITY`] so low or degenerate inputs never
/// produce a near-zero wage. Deterministic and independent of the player id.
pub(crate) fn wage_cents_for(ability: i16) -> i64 {
    let ability = i64::from(ability.max(MIN_WAGE_ABILITY));
    ability
        .saturating_mul(ability)
        .saturating_mul(WAGE_CENTS_PER_ABILITY_SQUARED)
}

/// Deterministic asking price for a contracted player, in cents.
///
/// This is the transfer fee, not a wage: it keeps the demo market's quadratic
/// curve above ability 40, `ability² * 8.8` thousands, scaled to cents by
/// [`THOUSANDS_TO_CENTS`]. Fees stay in cents (the same money unit as budgets)
/// but are intentionally not derived from [`wage_cents_for`]; the two scales are
/// independent by design.
pub(crate) fn asking_price_cents(ability: i16) -> i64 {
    let above = i64::from(ability.saturating_sub(40));
    (above * above * 8 * 11 / 10).saturating_mul(THOUSANDS_TO_CENTS)
}
