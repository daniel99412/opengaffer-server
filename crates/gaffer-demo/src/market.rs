//! Deterministic transfer-window AI.
//!
//! Clubs look at their weakest position group, choose the best affordable
//! candidate from the free-agent pool or the listed players, and execute the
//! move only when the seller can survive it. Every guard that protects a squad
//! minimum lives here.

use gaffer_sim::Position;

use crate::artifact::TransferMove;
use crate::model::TransferRecord;
use crate::rng::{Rng, mix_seed};
use crate::world::World;

/// Passes over the clubs; each pass allows at most one signing per club.
const PASSES: usize = 3;
/// Hard cap on squad size during the window.
const MAX_SQUAD: usize = 28;

/// Runs the whole transfer window for one season and returns the moves in
/// execution order, both as display records and as structured persistence
/// artifacts.
pub(crate) fn run_transfer_window(
    world: &mut World,
    seed: u64,
    season: usize,
) -> (Vec<TransferRecord>, Vec<TransferMove>) {
    world.begin_window();
    let mut rng = Rng::from_seed(mix_seed(seed, 0x7A11_0001 + season as u64 * 2));
    let mut records = Vec::new();
    let mut moves = Vec::new();

    for _ in 0..PASSES {
        let mut order: Vec<usize> = (0..world.clubs.len()).collect();
        rng.shuffle(&mut order);
        for &buyer in &order {
            if let Some((record, movement)) = attempt_signing(world, buyer, season, &mut rng) {
                records.push(record);
                moves.push(movement);
            }
        }
    }

    (records, moves)
}

fn attempt_signing(
    world: &mut World,
    buyer: usize,
    season: usize,
    rng: &mut Rng,
) -> Option<(TransferRecord, TransferMove)> {
    if world.clubs[buyer].squad.len() >= MAX_SQUAD {
        return None;
    }

    let position = target_position(world, buyer);
    let (candidate, fee) = best_candidate(world, buyer, position)?;
    Some(complete_transfer(world, buyer, candidate, fee, season, rng))
}

/// The position group a club most wants to reinforce.
fn target_position(world: &World, club: usize) -> Position {
    const POSITIONS: [Position; 4] = [
        Position::Goalkeeper,
        Position::Defender,
        Position::Midfielder,
        Position::Forward,
    ];
    const MINIMUMS: [usize; 4] = [2, 7, 7, 4];

    let mut counts = [0usize; 4];
    let mut totals = [0i64; 4];
    for &player in &world.clubs[club].squad {
        let player = &world.players[player];
        let index = position_index(player.position);
        counts[index] += 1;
        totals[index] += i64::from(player.ability);
    }

    for (index, minimum) in MINIMUMS.iter().enumerate() {
        if counts[index] < *minimum {
            return POSITIONS[index];
        }
    }

    let mut weakest = 0usize;
    let mut lowest = i64::MAX;
    for (index, count) in counts.iter().enumerate() {
        if *count == 0 {
            return POSITIONS[index];
        }
        let average = totals[index] * 1_000 / *count as i64;
        if average < lowest {
            lowest = average;
            weakest = index;
        }
    }
    POSITIONS[weakest]
}

/// Best affordable, legal candidate at a position, with its fee.
fn best_candidate(world: &World, buyer: usize, position: Position) -> Option<(usize, i64)> {
    let squad_len = world.clubs[buyer].squad.len();
    let group_average = group_average(world, buyer, position);
    let upgrade_floor = if squad_len < 18 { 0 } else { group_average + 1 };
    let wage_room = world.clubs[buyer].wage_budget - world.squad_wage(buyer);

    let mut best: Option<(usize, i64)> = None;
    for (index, player) in world.players.iter().enumerate() {
        if player.position != position || player.club == Some(buyer) || player.injured > 0 {
            continue;
        }
        if world.transferred[index] {
            continue;
        }

        let on_market = player.club.is_none() || world.listed[index];
        if !on_market {
            continue;
        }

        if i64::from(player.ability) <= upgrade_floor {
            continue;
        }

        if let Some(seller) = player.club
            && !can_sell(world, seller, index)
        {
            continue;
        }

        let fee = if player.club.is_some() {
            asking_price(player.ability)
        } else {
            0
        };

        if fee > world.clubs[buyer].budget || player.wage > wage_room {
            continue;
        }

        let better = match best {
            None => true,
            Some((current, _)) => {
                player.ability > world.players[current].ability
                    || (player.ability == world.players[current].ability && index < current)
            }
        };
        if better {
            best = Some((index, fee));
        }
    }

    best
}

/// A club can sell when it stays at 16+ players and keeps two goalkeepers.
fn can_sell(world: &World, seller: usize, player: usize) -> bool {
    if world.clubs[seller].squad.len() <= 16 {
        return false;
    }

    if world.players[player].position == Position::Goalkeeper
        && world.position_count(seller, Position::Goalkeeper) <= 2
    {
        return false;
    }

    true
}

fn group_average(world: &World, club: usize, position: Position) -> i64 {
    let mut total = 0i64;
    let mut count = 0i64;
    for &player in &world.clubs[club].squad {
        let player = &world.players[player];
        if player.position == position {
            total += i64::from(player.ability);
            count += 1;
        }
    }
    if count == 0 { 0 } else { total / count }
}

fn position_index(position: Position) -> usize {
    match position {
        Position::Goalkeeper => 0,
        Position::Defender => 1,
        Position::Midfielder => 2,
        Position::Forward => 3,
    }
}

/// Transfer fee in thousands, quadratic in ability.
fn asking_price(ability: u8) -> i64 {
    let above = i64::from(ability.saturating_sub(40));
    (above * above * 8) * 11 / 10
}

fn complete_transfer(
    world: &mut World,
    buyer: usize,
    player: usize,
    fee: i64,
    season: usize,
    rng: &mut Rng,
) -> (TransferRecord, TransferMove) {
    let player_id = world.players[player].id.clone();
    let player_name = world.players[player].name.clone();
    let from_club_id = world.players[player]
        .club
        .map(|seller| world.clubs[seller].id.clone());
    let from = match world.players[player].club {
        Some(seller) => {
            world.clubs[seller].squad.retain(|&member| member != player);
            world.clubs[seller].budget += fee;
            world.clubs[seller].name.clone()
        }
        None => "Free agent".to_owned(),
    };
    let to = world.clubs[buyer].name.clone();

    world.clubs[buyer].squad.push(player);
    world.clubs[buyer].budget -= fee;
    world.players[player].club = Some(buyer);
    world.players[player].contract_years = 1 + rng.below(4) as u8;
    world.transferred[player] = true;

    let record = TransferRecord {
        season: season + 1,
        player_id: player_id.clone(),
        player: player_name,
        from,
        to,
        fee,
    };
    let movement = TransferMove {
        player_id,
        from_club_id,
        to_club_id: world.clubs[buyer].id.clone(),
        fee,
        wage: world.players[player].wage,
    };

    (record, movement)
}
