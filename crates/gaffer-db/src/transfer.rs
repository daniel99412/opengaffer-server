//! Atomic transfer signing.
//!
//! A signing touches four tables (`world.transfers`, `world.contracts` twice and
//! both clubs' budgets). [`Database::record_signing`] runs every write inside a
//! single transaction so a failure anywhere leaves the world untouched.

use chrono::NaiveDate;

use crate::{Club, Contract, Database, DbError, NewLedgerEntry, Transfer};

/// Input for [`Database::record_signing`].
///
/// The caller validates the move (auth, budget, squad rules) before calling. The
/// helper only persists it and applies the transfer-cash movement:
///
/// * the player's current active contract (if any) is deactivated;
/// * a `world.transfers` row is inserted;
/// * the new active contract is inserted at the buying club;
/// * the buyer's `budget_cents` drops by `fee_cents`, the seller's rises by it.
///
/// `wage_budget_cents` is a cap, not a wallet, so it is never mutated; wage room
/// is checked against the active wage bill by the caller.
#[derive(Debug, Clone)]
pub struct NewSigning {
    /// Transfer ULID.
    pub transfer_id: String,
    /// New contract ULID.
    pub contract_id: String,
    /// Season the transfer is recorded in.
    pub season_id: String,
    /// Player that moves.
    pub player_id: String,
    /// Club the player leaves; `None` for a free agent.
    pub from_club_id: Option<String>,
    /// Club the player joins.
    pub to_club_id: String,
    /// Transfer fee, in cents.
    pub fee_cents: i64,
    /// New wage, in cents.
    pub wage_cents: i64,
    /// Contract length in years.
    pub years_remaining: i16,
    /// Signing date.
    pub signed_on: NaiveDate,
    /// Expiry date.
    pub expires_on: NaiveDate,
}

/// Everything [`Database::record_signing`] persisted, read back in one go.
#[derive(Debug, Clone)]
pub struct SigningRecord {
    /// The recorded transfer row.
    pub transfer: Transfer,
    /// The player's new active contract.
    pub contract: Contract,
    /// Buyer club after the cash movement.
    pub buyer: Club,
    /// Seller club after the cash movement; `None` for a free agent.
    pub seller: Option<Club>,
}

const TRANSFER_COLUMNS: &str = "world_id, id, season_id, player_id, from_club_id, \
     to_club_id, fee_cents, wage_cents, created_at";

const CONTRACT_COLUMNS: &str = "world_id, id, player_id, club_id, wage_cents, \
     years_remaining, signed_on, expires_on, active";

const CLUB_COLUMNS: &str = "world_id, id, name, short_name, budget_cents, \
     wage_budget_cents, reputation, created_at";

impl Database {
    /// Persists a signing atomically.
    ///
    /// Deactivates any active contract for the player, records the transfer,
    /// inserts the new contract and moves the transfer cash between the clubs —
    /// all in one transaction. Returns [`DbError::NotFound`] when a club is
    /// missing and [`DbError::Sqlx`] when a constraint rejects a write (for
    /// example a budget going negative); in either case the transaction rolls
    /// back and no row is left behind.
    pub async fn record_signing(
        &self,
        world_id: &str,
        new: &NewSigning,
    ) -> Result<SigningRecord, DbError> {
        self.record_signing_with_ledger(world_id, new, &[]).await
    }

    /// Persists a signing and its ledger rows atomically.
    ///
    /// Behaves exactly like [`Database::record_signing`], and additionally
    /// inserts `ledger` inside the same transaction. The budget movement stays
    /// authoritative: the ledger rows are the explanation, not a second charge.
    pub async fn record_signing_with_ledger(
        &self,
        world_id: &str,
        new: &NewSigning,
        ledger: &[NewLedgerEntry],
    ) -> Result<SigningRecord, DbError> {
        let mut tx = self.pool().begin().await?;

        // Retire the player's current active contract, if any.
        sqlx::query(
            "UPDATE world.contracts
             SET active = FALSE
             WHERE world_id = $1 AND player_id = $2 AND active",
        )
        .bind(world_id)
        .bind(&new.player_id)
        .execute(&mut *tx)
        .await?;

        let transfer_sql = format!(
            "INSERT INTO world.transfers
             (world_id, id, season_id, player_id, from_club_id, to_club_id,
              fee_cents, wage_cents)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             RETURNING {TRANSFER_COLUMNS}"
        );
        let transfer = sqlx::query_as::<_, Transfer>(&transfer_sql)
            .bind(world_id)
            .bind(&new.transfer_id)
            .bind(&new.season_id)
            .bind(&new.player_id)
            .bind(new.from_club_id.as_deref())
            .bind(&new.to_club_id)
            .bind(new.fee_cents)
            .bind(new.wage_cents)
            .fetch_one(&mut *tx)
            .await?;

        let contract_sql = format!(
            "INSERT INTO world.contracts
             (world_id, id, player_id, club_id, wage_cents, years_remaining,
              signed_on, expires_on, active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, TRUE)
             RETURNING {CONTRACT_COLUMNS}"
        );
        let contract = sqlx::query_as::<_, Contract>(&contract_sql)
            .bind(world_id)
            .bind(&new.contract_id)
            .bind(&new.player_id)
            .bind(&new.to_club_id)
            .bind(new.wage_cents)
            .bind(new.years_remaining)
            .bind(new.signed_on)
            .bind(new.expires_on)
            .fetch_one(&mut *tx)
            .await?;

        let buyer_sql = format!(
            "UPDATE world.clubs
             SET budget_cents = budget_cents - $3
             WHERE world_id = $1 AND id = $2
             RETURNING {CLUB_COLUMNS}"
        );
        let buyer = sqlx::query_as::<_, Club>(&buyer_sql)
            .bind(world_id)
            .bind(&new.to_club_id)
            .bind(new.fee_cents)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "club",
                id: new.to_club_id.clone(),
            })?;

        let seller = match &new.from_club_id {
            Some(from_club_id) => {
                let seller_sql = format!(
                    "UPDATE world.clubs
                     SET budget_cents = budget_cents + $3
                     WHERE world_id = $1 AND id = $2
                     RETURNING {CLUB_COLUMNS}"
                );
                let seller = sqlx::query_as::<_, Club>(&seller_sql)
                    .bind(world_id)
                    .bind(from_club_id)
                    .bind(new.fee_cents)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or_else(|| DbError::NotFound {
                        entity: "club",
                        id: from_club_id.clone(),
                    })?;
                Some(seller)
            }
            None => None,
        };

        for entry in ledger {
            sqlx::query(
                "INSERT INTO world.club_ledger
                 (world_id, id, club_id, season_id, entry_kind, amount_cents,
                  fixture_id, description)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(world_id)
            .bind(&entry.id)
            .bind(&entry.club_id)
            .bind(&entry.season_id)
            .bind(&entry.entry_kind)
            .bind(entry.amount_cents)
            .bind(entry.fixture_id.as_deref())
            .bind(&entry.description)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;

        Ok(SigningRecord {
            transfer,
            contract,
            buyer,
            seller,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NewClub, NewContract, NewPlayer};
    use chrono::NaiveDate;
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const BUYER: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
    const SELLER: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
    const PLAYER: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D1";
    const CONTRACT: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G1";
    const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    async fn seed(pool: &PgPool, buyer_budget: i64) {
        let db = Database::from_pool(pool.clone());
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        db.create_season(
            WORLD,
            &crate::NewSeason {
                id: SEASON.to_owned(),
                competition_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0J1".to_owned(),
                edition_id: None,
                name: "Apertura 2026".to_owned(),
                status: "scheduled".to_owned(),
                seed: 7,
                starts_on: date(1),
                ends_on: date(31),
            },
        )
        .await
        .unwrap();

        for (id, budget) in [(BUYER, buyer_budget), (SELLER, 500_000)] {
            db.insert_club(
                WORLD,
                &NewClub {
                    id: id.to_owned(),
                    name: id.to_owned(),
                    short_name: id[..3].to_owned(),
                    budget_cents: budget,
                    wage_budget_cents: 5_000_000,
                    reputation: 0,
                },
            )
            .await
            .unwrap();
        }

        db.insert_player(
            WORLD,
            &NewPlayer {
                id: PLAYER.to_owned(),
                name: "Ana".to_owned(),
                birth_date: date(1),
                position: "forward".to_owned(),
                ability: 70,
                potential: 80,
            },
        )
        .await
        .unwrap();
        db.insert_contract(
            WORLD,
            &NewContract {
                id: CONTRACT.to_owned(),
                player_id: PLAYER.to_owned(),
                club_id: SELLER.to_owned(),
                wage_cents: 100_000,
                years_remaining: 2,
                signed_on: date(1),
                expires_on: date(28),
                active: true,
            },
        )
        .await
        .unwrap();
    }

    fn signing(fee_cents: i64, from_club_id: Option<String>) -> NewSigning {
        NewSigning {
            transfer_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0H1".to_owned(),
            contract_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0G9".to_owned(),
            season_id: SEASON.to_owned(),
            player_id: PLAYER.to_owned(),
            from_club_id,
            to_club_id: BUYER.to_owned(),
            fee_cents,
            wage_cents: 200_000,
            years_remaining: 3,
            signed_on: date(10),
            expires_on: date(20),
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn record_signing_persists_and_moves_cash(pool: PgPool) {
        seed(&pool, 1_000_000).await;
        let db = Database::from_pool(pool.clone());

        let record = db
            .record_signing(WORLD, &signing(300_000, Some(SELLER.to_owned())))
            .await
            .unwrap();

        assert_eq!(record.transfer.player_id, PLAYER);
        assert_eq!(record.transfer.from_club_id.as_deref(), Some(SELLER));
        assert_eq!(record.contract.club_id, BUYER);
        assert!(record.contract.active);
        assert_eq!(record.buyer.budget_cents, 700_000);
        assert_eq!(record.seller.as_ref().unwrap().budget_cents, 800_000);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn record_signing_rolls_back_on_constraint_failure(pool: PgPool) {
        // The budget check is gone (budgets may go negative), so force the
        // failure on the contract INSERT: reusing an existing contract id
        // violates the primary key after the transfer row was already written.
        seed(&pool, 1_000_000).await;
        let db = Database::from_pool(pool.clone());

        let mut bad = signing(100, Some(SELLER.to_owned()));
        bad.contract_id = CONTRACT.to_owned();

        assert!(db.record_signing(WORLD, &bad).await.is_err());

        let transfers: i64 =
            sqlx::query_scalar("SELECT count(*) FROM world.transfers WHERE world_id = $1")
                .bind(WORLD)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(transfers, 0, "transfer insert must roll back");

        let old_active: bool = sqlx::query_scalar(
            "SELECT active FROM world.contracts WHERE world_id = $1 AND id = $2",
        )
        .bind(WORLD)
        .bind(CONTRACT)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(old_active, "old contract must stay active after rollback");

        let buyer_budget: i64 = sqlx::query_scalar(
            "SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2",
        )
        .bind(WORLD)
        .bind(BUYER)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(buyer_budget, 1_000_000, "budget must be unchanged");
    }
}
