//! Multi-season career loop and the systems that keep a manager game alive.
//!
//! One career owns a single [`World`] and walks it through transfer windows,
//! league and Liguilla football, then an offseason with contracts, development,
//! youth intake, finances and board confidence. Every stream is derived from
//! the master seed, so a career is fully reproducible.

use std::collections::{BTreeMap, HashMap};

use gaffer_sim::Position;

use crate::artifact::{CareerCapture, SeasonCapture};
use crate::error::DemoError;
use crate::model::{
    BestSigning, BoardUpdate, CareerReport, ClubFinance, ClubTitles, ContractEvent, ContractKind,
    DemoConfig, DevelopmentEvent, SeasonReport, YouthSigning,
};
use crate::rng::{Rng, mix_seed};
use crate::world::{Player, World};

/// Runs a full career and returns the structured report.
pub(crate) fn run(config: DemoConfig) -> Result<CareerReport, DemoError> {
    Ok(run_capturing(config)?.0)
}

/// Runs a full career and returns both the report and the persistence capture.
///
/// The capture is a read-only projection taken at deterministic points:
/// before the first transfer window and after every offseason. Persisting it
/// cannot change the simulated career.
pub(crate) fn run_capturing(
    config: DemoConfig,
) -> Result<(CareerReport, CareerCapture), DemoError> {
    crate::validate_config(config)?;

    let mut world = World::generate(config.seed, config.clubs);
    let initial = world.persist_snapshot();
    let mut captures = Vec::with_capacity(config.seasons);
    let mut seasons = Vec::with_capacity(config.seasons);
    let mut total_spend = 0i64;
    let mut best_signing: Option<BestSigning> = None;
    let mut titles: BTreeMap<String, usize> = BTreeMap::new();

    for season_index in 0..config.seasons {
        let season_seed = if season_index == 0 {
            config.seed
        } else {
            mix_seed(config.seed, 0x00C0_DE00 + season_index as u64)
        };
        let core = crate::play_core(&mut world, season_seed, season_index)?;
        // Capture availability before the offseason clears injuries and cards.
        let availability = world.availability_snapshot();

        let crate::artifact::SeasonCore {
            transfers,
            transfer_moves,
            table,
            top_scorers,
            cup,
            champion,
            league_matches,
            cup_matches,
            goals,
            yellow_cards,
            red_cards,
            injuries,
            matches,
            tally,
        } = core;

        let spend = spend_by_club(&world, &transfer_moves);
        let offseason = run_offseason(&mut world, config.seed, season_index, &table, &spend);

        for (record, movement) in transfers.iter().zip(&transfer_moves) {
            let goals = world
                .index_by_id
                .get(&movement.player_id)
                .map_or(0, |&index| tally.get(index).copied().unwrap_or(0));
            let candidate = BestSigning {
                player: record.player.clone(),
                from: record.from.clone(),
                to: record.to.clone(),
                fee: record.fee,
                season: season_index + 1,
                goals,
            };
            if is_better_signing(&candidate, best_signing.as_ref()) {
                best_signing = Some(candidate);
            }
        }

        total_spend += transfers.iter().map(|record| record.fee).sum::<i64>();

        if let Some(club) = &champion {
            *titles.entry(club.clone()).or_default() += 1;
        }

        let mut report = SeasonReport {
            season: season_index + 1,
            seed: config.seed,
            clubs: config.clubs,
            transfers,
            table,
            top_scorers,
            cup,
            champion,
            league_matches,
            cup_matches,
            goals,
            yellow_cards,
            red_cards,
            injuries,
            digest: String::new(),
            club_summaries: crate::club_summaries(&world),
            finances: offseason.finances,
            board: offseason.board,
            youth: offseason.youth,
            contracts: offseason.contracts,
            development: offseason.development,
        };
        report.digest = crate::season_digest(&report);

        let after = world.persist_snapshot();
        captures.push(SeasonCapture {
            matches,
            transfers: transfer_moves,
            availability,
            after,
        });
        seasons.push(report);
    }

    let mut titles: Vec<ClubTitles> = titles
        .into_iter()
        .map(|(club, titles)| ClubTitles { club, titles })
        .collect();
    titles.sort_by(|left, right| {
        right
            .titles
            .cmp(&left.titles)
            .then_with(|| left.club.cmp(&right.club))
    });

    let mut career = CareerReport {
        seed: config.seed,
        clubs: config.clubs,
        seasons,
        total_spend,
        total_matches: 0,
        titles,
        best_signing,
        digest: String::new(),
    };
    career.total_matches = career.match_count();
    career.digest = career_digest(&career);
    Ok((
        career,
        CareerCapture {
            initial,
            seasons: captures,
        },
    ))
}

fn is_better_signing(candidate: &BestSigning, current: Option<&BestSigning>) -> bool {
    let Some(current) = current else {
        return true;
    };
    candidate.goals > current.goals
        || (candidate.goals == current.goals && candidate.fee > current.fee)
        || (candidate.goals == current.goals
            && candidate.fee == current.fee
            && candidate.season < current.season)
        || (candidate.goals == current.goals
            && candidate.fee == current.fee
            && candidate.season == current.season
            && candidate.player < current.player)
}

fn spend_by_club(world: &World, transfers: &[crate::artifact::TransferMove]) -> Vec<i64> {
    let mut spend = vec![0i64; world.clubs.len()];
    for movement in transfers {
        if let Some(club) = world.club_index(&movement.to_club_id) {
            spend[club] += movement.fee;
        }
    }
    spend
}

struct Offseason {
    finances: Vec<ClubFinance>,
    board: Vec<BoardUpdate>,
    youth: Vec<YouthSigning>,
    contracts: Vec<ContractEvent>,
    development: Vec<DevelopmentEvent>,
}

fn run_offseason(
    world: &mut World,
    seed: u64,
    season: usize,
    table: &[crate::model::TableLine],
    spend: &[i64],
) -> Offseason {
    let mut rng = Rng::from_seed(mix_seed(seed, 0x0FF5_EA50 + season as u64));

    world.recover_all();

    let mut contracts = settle_contracts(world, &mut rng);
    let development = develop(world);
    let youth = youth_intake(world, &mut rng);
    trim_squads(world, &mut contracts);
    world.refill_free_agents(seed, season);
    fill_squads(world, &mut rng, &mut contracts);

    let positions: HashMap<&str, usize> = table
        .iter()
        .map(|row| (row.club.as_str(), row.position))
        .collect();
    let finances = settle_finances(world, &positions, spend);
    let board = settle_board(world, &positions);

    Offseason {
        finances,
        board,
        youth,
        contracts,
        development,
    }
}

/// Ages contracts and decides which expiring players are renewed or released.
fn settle_contracts(world: &mut World, rng: &mut Rng) -> Vec<ContractEvent> {
    let mut events = Vec::new();

    for club in 0..world.clubs.len() {
        let squad = world.clubs[club].squad.clone();
        let average = world.squad_average(club);
        let mut remaining = squad.len();
        let mut goalkeepers = world.position_count(club, Position::Goalkeeper);

        for player in squad {
            let (years, position) = {
                let player = &world.players[player];
                (player.contract_years, player.position)
            };

            if years > 1 {
                world.players[player].contract_years -= 1;
                continue;
            }

            if should_renew(world, player, average, remaining, goalkeepers) {
                let extra = 2 + rng.below(2) as u8;
                world.renew_player(player, extra);
                events.push(ContractEvent {
                    club: world.clubs[club].name.clone(),
                    player: world.players[player].name.clone(),
                    kind: ContractKind::Renewed,
                });
            } else {
                let name = world.players[player].name.clone();
                world.release_player(club, player);
                events.push(ContractEvent {
                    club: world.clubs[club].name.clone(),
                    player: name,
                    kind: ContractKind::Released,
                });
                remaining = remaining.saturating_sub(1);
                if position == Position::Goalkeeper {
                    goalkeepers = goalkeepers.saturating_sub(1);
                }
            }
        }
    }

    events
}

fn should_renew(
    world: &World,
    player: usize,
    average: i64,
    remaining: usize,
    goalkeepers: usize,
) -> bool {
    let player = &world.players[player];

    // Never let a contract decision break the squad minimums.
    if remaining <= 16 {
        return true;
    }
    if player.position == Position::Goalkeeper && goalkeepers <= 2 {
        return true;
    }
    // Prospects with headroom get time to develop.
    if player.age <= 22 && player.potential > player.ability + 4 {
        return true;
    }
    // Useful players around the squad average stay.
    if player.ability >= 50 && i64::from(player.ability) + 6 >= average && player.age <= 31 {
        return true;
    }
    false
}

/// Improves young players toward their potential and ages veterans down.
fn develop(world: &mut World) -> Vec<DevelopmentEvent> {
    let mut events = Vec::new();

    for index in 0..world.players.len() {
        let (age, ability, potential, minutes) = {
            let player = &world.players[index];
            (player.age, player.ability, player.potential, player.minutes)
        };
        let delta = development_delta(age, ability, potential, minutes);
        let mut target = i64::from(ability) + delta;
        if delta > 0 {
            target = target.min(i64::from(potential));
        }
        let target = target.clamp(1, 100) as u8;

        world.players[index].minutes = 0;
        if target == ability {
            continue;
        }

        let club = world.players[index].club.map_or_else(
            || "Free agent".to_owned(),
            |club| world.clubs[club].name.clone(),
        );
        events.push(DevelopmentEvent {
            club,
            player: world.players[index].name.clone(),
            age,
            from: ability,
            to: target,
        });
        world.players[index].ability = target;
    }

    events
}

fn development_delta(age: u8, ability: u8, potential: u8, minutes: u32) -> i64 {
    if age >= 31 {
        let base = 1 + i64::from(age - 31) / 2;
        let decline = if minutes >= 1_800 { base } else { base + 1 };
        -decline
    } else if ability >= potential {
        0
    } else if age <= 21 {
        if minutes >= 900 { 2 } else { 1 }
    } else if age <= 24 {
        if minutes >= 1_200 { 1 } else { 0 }
    } else if age <= 28 {
        if minutes >= 2_000 { 1 } else { 0 }
    } else {
        0
    }
}

/// Promotes two to four 16-18 year olds at every club.
fn youth_intake(world: &mut World, rng: &mut Rng) -> Vec<YouthSigning> {
    let mut intake = Vec::new();

    for club in 0..world.clubs.len() {
        let count = 2 + rng.below(3) as usize;
        for player in world.add_youth(rng, club, count) {
            let player = &world.players[player];
            intake.push(YouthSigning {
                club: world.clubs[club].name.clone(),
                player: player.name.clone(),
                age: player.age,
                ability: player.ability,
                potential: player.potential,
            });
        }
    }

    intake
}

/// Keeps squads at a workable size by letting the lowest-value players go.
///
/// Youth intake plus transfer windows would otherwise grow squads without
/// bound across a long career. Only players above the 26-man ceiling are
/// released, so the 16-player / 2-goalkeeper floor is never touched here.
fn trim_squads(world: &mut World, events: &mut Vec<ContractEvent>) {
    const MAX_SQUAD: usize = 26;

    for club in 0..world.clubs.len() {
        let mut guard = 0usize;
        while world.clubs[club].squad.len() > MAX_SQUAD && guard < 64 {
            guard += 1;
            let goalkeepers = world.position_count(club, Position::Goalkeeper);
            let mut candidates: Vec<usize> = world.clubs[club]
                .squad
                .iter()
                .copied()
                .filter(|&player| {
                    !(world.players[player].position == Position::Goalkeeper && goalkeepers <= 2)
                })
                .collect();
            if candidates.is_empty() {
                break;
            }
            candidates.sort_by(|&left, &right| {
                squad_value(&world.players[left])
                    .cmp(&squad_value(&world.players[right]))
                    .then_with(|| world.players[right].age.cmp(&world.players[left].age))
                    .then_with(|| left.cmp(&right))
            });
            let player = candidates[0];
            let name = world.players[player].name.clone();
            world.release_player(club, player);
            events.push(ContractEvent {
                club: world.clubs[club].name.clone(),
                player: name,
                kind: ContractKind::Released,
            });
        }
    }
}

fn squad_value(player: &Player) -> i64 {
    let mut value = i64::from(player.ability);
    if player.age <= 23 {
        value += i64::from(player.potential.saturating_sub(player.ability)) / 2;
    }
    if player.age >= 30 {
        value -= i64::from(player.age - 30) * 3;
    }
    value
}

/// Signs free agents until every club meets the 16-player / 2-goalkeeper floor.
fn fill_squads(world: &mut World, rng: &mut Rng, events: &mut Vec<ContractEvent>) {
    for club in 0..world.clubs.len() {
        let mut guard = 0usize;
        loop {
            let total = world.clubs[club].squad.len();
            let goalkeepers = world.position_count(club, Position::Goalkeeper);
            if total >= 16 && goalkeepers >= 2 {
                break;
            }
            guard += 1;
            if guard > 64 {
                break;
            }

            let position = if goalkeepers < 2 {
                Position::Goalkeeper
            } else {
                world.weakest_outfield_position(club)
            };
            let candidate = if let Some(candidate) = world.best_free_agent(position, club) {
                candidate
            } else {
                world.add_free_agent(rng, position)
            };

            let name = world.players[candidate].name.clone();
            world.sign_free_agent(club, candidate, 2);
            events.push(ContractEvent {
                club: world.clubs[club].name.clone(),
                player: name,
                kind: ContractKind::Signed,
            });
        }
    }
}

fn settle_finances(
    world: &mut World,
    positions: &HashMap<&str, usize>,
    spend: &[i64],
) -> Vec<ClubFinance> {
    let mut finances = Vec::with_capacity(world.clubs.len());
    let clubs = world.clubs.len();
    let home_matches = clubs.saturating_sub(1) / 2;
    let averages: Vec<i64> = (0..clubs).map(|club| world.squad_average(club)).collect();
    let wages: Vec<i64> = (0..clubs).map(|club| world.squad_wage(club)).collect();

    for (club, club_ref) in world.clubs.iter_mut().enumerate() {
        let position = positions
            .get(club_ref.name.as_str())
            .copied()
            .unwrap_or(clubs);
        // Gate receipts scale with the final position: better finishes fill the
        // stadium more often.
        let matchday = home_matches as i64 * (600 + (clubs - position + 1) as i64 * 20);
        let prize = (clubs - position + 1) as i64 * 650;
        let sponsorship = 6_000 + averages[club] * 40;
        let transfers = spend.get(club).copied().unwrap_or(0);
        let net = matchday + prize + sponsorship - wages[club];
        let budget = (club_ref.budget + net).max(0);
        club_ref.budget = budget;

        finances.push(ClubFinance {
            club: club_ref.name.clone(),
            position,
            matchday,
            prize,
            sponsorship,
            wages: wages[club],
            transfers,
            net,
            budget,
        });
    }

    finances
}

fn settle_board(world: &mut World, positions: &HashMap<&str, usize>) -> Vec<BoardUpdate> {
    let mut board = Vec::with_capacity(world.clubs.len());
    let clubs = world.clubs.len();

    for club_ref in &mut world.clubs {
        let position = positions
            .get(club_ref.name.as_str())
            .copied()
            .unwrap_or(clubs);
        let target = club_ref.target_position;
        let delta = if position <= target {
            4 + i16::try_from(target - position).unwrap_or(i16::MAX)
        } else {
            -(3 + i16::try_from(position - target).unwrap_or(i16::MAX))
        };
        let confidence = (club_ref.confidence + delta).clamp(0, 100);
        club_ref.confidence = confidence;

        board.push(BoardUpdate {
            club: club_ref.name.clone(),
            target,
            position,
            delta,
            confidence,
        });
    }

    board
}

/// Stable 64-bit FNV-1a digest of a whole career.
fn career_digest(career: &CareerReport) -> String {
    use std::fmt::Write as _;

    let mut canonical = String::new();
    let _ = writeln!(
        canonical,
        "H|{}|{}|{}|{}",
        career.seed,
        career.clubs,
        career.seasons.len(),
        career.total_spend
    );

    for season in &career.seasons {
        let _ = writeln!(
            canonical,
            "S|{}|{}|{}|{}|{}",
            season.season,
            season.digest,
            season.champion.as_deref().unwrap_or("none"),
            season.league_matches,
            season.cup_matches
        );
    }
    for title in &career.titles {
        let _ = writeln!(canonical, "T|{}|{}", title.club, title.titles);
    }
    if let Some(signing) = &career.best_signing {
        let _ = writeln!(
            canonical,
            "B|{}|{}|{}|{}|{}",
            signing.player, signing.to, signing.fee, signing.season, signing.goals
        );
    }

    format!("{:016x}", fnv1a_64(canonical.as_bytes()))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
