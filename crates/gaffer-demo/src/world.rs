//! Fake clubs, players and in-memory world state.
//!
//! Everything here is generated from a seed with fixed name pools. A club owns
//! a squad of player indices into the shared player table, so a transfer is a
//! single move of an index between two squads.

use std::collections::{HashMap, HashSet};

use gaffer_sim::{CardKind, MatchReport, PlayerSnapshot, Position, TeamSide, TeamSnapshot};

use crate::artifact::{
    AvailabilitySnapshot, ClubSnapshot, PlayerSnapshot as PersistedPlayer, WorldSnapshot,
};
use crate::rng::{Rng, hash_str, mix_seed};

/// Fictional club names; the demo indexes into this pool.
const CLUB_NAMES: [&str; 20] = [
    "Atlético Volcanes",
    "Deportivo Marlín",
    "Club Tuzos del Norte",
    "Real Cardenales",
    "Jaguares de Tabasco",
    "Santos del Bajío",
    "Cañeros FC",
    "Toros de Monclova",
    "Águilas del Valle",
    "Pumas de la Sierra",
    "Delfines de Veracruz",
    "Rayos de Zacatecas",
    "Mineros de Hidalgo",
    "Leones de Yucatán",
    "Halcones de Querétaro",
    "Coyotes de Sonora",
    "Cimarrones del Pacífico",
    "Bravos de Chihuahua",
    "Venados de Sinaloa",
    "Tiburones de Campeche",
];

const FIRST_NAMES: [&str; 40] = [
    "Aarón",
    "Adrián",
    "Alan",
    "Alejandro",
    "Alexis",
    "Ángel",
    "Axel",
    "Benjamín",
    "Bruno",
    "Carlos",
    "César",
    "Cristian",
    "Damián",
    "Daniel",
    "Diego",
    "Eduardo",
    "Emilio",
    "Enrique",
    "Érick",
    "Esteban",
    "Fernando",
    "Francisco",
    "Gabriel",
    "Gerardo",
    "Gustavo",
    "Héctor",
    "Iván",
    "Javier",
    "Jesús",
    "Joaquín",
    "Jorge",
    "José",
    "Juan",
    "Luis",
    "Manuel",
    "Marco",
    "Mauricio",
    "Miguel",
    "Óscar",
    "Pablo",
];

const LAST_NAMES: [&str; 40] = [
    "Aguilar",
    "Alvarado",
    "Arroyo",
    "Bautista",
    "Bermúdez",
    "Cabrera",
    "Calderón",
    "Camacho",
    "Cárdenas",
    "Carrillo",
    "Castillo",
    "Cervantes",
    "Contreras",
    "Córdova",
    "Cruz",
    "Delgado",
    "Domínguez",
    "Escobar",
    "Espinoza",
    "Estrada",
    "Flores",
    "Fuentes",
    "García",
    "Gómez",
    "Gutiérrez",
    "Hernández",
    "Ibarra",
    "Jiménez",
    "Lara",
    "León",
    "López",
    "Luna",
    "Maldonado",
    "Martínez",
    "Medina",
    "Mendoza",
    "Mora",
    "Moreno",
    "Núñez",
    "Ortiz",
];

/// Baseline squad shape: 2 goalkeepers, 7 defenders, 7 midfielders, 4 forwards.
const SQUAD_TEMPLATE: [Position; 20] = [
    Position::Goalkeeper,
    Position::Goalkeeper,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
];

/// Free-agent market shape: 3 goalkeepers, 9 defenders, 8 midfielders, 8 forwards.
const FREE_AGENT_TEMPLATE: [Position; 28] = [
    Position::Goalkeeper,
    Position::Goalkeeper,
    Position::Goalkeeper,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
    Position::Forward,
];

/// Number of clubs the demo can build from the fixed name pool.
pub(crate) fn max_clubs() -> usize {
    CLUB_NAMES.len()
}

/// A player contract and availability state.
pub(crate) struct Player {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) position: Position,
    pub(crate) ability: u8,
    pub(crate) potential: u8,
    pub(crate) age: u8,
    pub(crate) wage: i64,
    pub(crate) contract_years: u8,
    pub(crate) club: Option<usize>,
    pub(crate) injured: u8,
    pub(crate) suspended: u8,
    pub(crate) minutes: u32,
}

/// A club with a transfer budget, wage ceiling and board expectations.
pub(crate) struct Club {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) budget: i64,
    pub(crate) wage_budget: i64,
    pub(crate) squad: Vec<usize>,
    pub(crate) target_position: usize,
    pub(crate) confidence: i16,
}

/// The whole in-memory world: clubs, players and the market flags.
pub(crate) struct World {
    pub(crate) clubs: Vec<Club>,
    pub(crate) players: Vec<Player>,
    pub(crate) listed: Vec<bool>,
    pub(crate) transferred: Vec<bool>,
    pub(crate) index_by_id: HashMap<String, usize>,
    used_names: HashSet<String>,
}

/// Constructor data for a generated player.
struct PlayerSeed {
    position: Position,
    ability: u8,
    potential: u8,
    age: u8,
    club: Option<usize>,
}

impl World {
    /// Builds clubs, squads, contracts and the free-agent pool from a seed.
    pub(crate) fn generate(seed: u64, club_count: usize) -> Self {
        let mut rng = Rng::from_seed(mix_seed(seed, 0xC1B5_0001));
        let mut clubs = Vec::with_capacity(club_count);
        let mut players: Vec<Player> = Vec::new();
        let mut used_names: HashSet<String> = HashSet::new();

        for (index, club_name) in CLUB_NAMES.iter().take(club_count).enumerate() {
            let base = rng.range(55, 80) as u8;
            let mut squad = Vec::with_capacity(SQUAD_TEMPLATE.len());
            for position in SQUAD_TEMPLATE {
                let player_index = players.len();
                let ability = (i64::from(base) + rng.range(-12, 12)).clamp(45, 90) as u8;
                let age = rng.range(18, 34) as u8;
                let potential = potential_for(&mut rng, ability, age);
                players.push(make_player(
                    &mut rng,
                    &mut used_names,
                    player_index,
                    PlayerSeed {
                        position,
                        ability,
                        potential,
                        age,
                        club: Some(index),
                    },
                ));
                squad.push(player_index);
            }

            let wage_sum: i64 = squad.iter().map(|&player| players[player].wage).sum();
            let budget = 25_000 + i64::from(base) * 1_200 + rng.range(0, 40_000);
            let wage_budget = wage_sum + rng.range(4_000, 12_000);

            clubs.push(Club {
                id: format!("club-{:02}", index + 1),
                name: (*club_name).to_owned(),
                budget,
                wage_budget,
                squad,
                target_position: index + 1,
                confidence: 50,
            });
        }

        for position in FREE_AGENT_TEMPLATE {
            let player_index = players.len();
            let ability = rng.range(50, 88) as u8;
            let age = rng.range(18, 33) as u8;
            let potential = potential_for(&mut rng, ability, age);
            players.push(make_player(
                &mut rng,
                &mut used_names,
                player_index,
                PlayerSeed {
                    position,
                    ability,
                    potential,
                    age,
                    club: None,
                },
            ));
        }

        // Every club lists its two weakest players; the sale checks still
        // guarantee the squad minimums are respected.
        let mut listed = vec![false; players.len()];
        for club in &clubs {
            let mut weakest: Vec<usize> = club.squad.clone();
            weakest.sort_by(|&left, &right| {
                players[left]
                    .ability
                    .cmp(&players[right].ability)
                    .then_with(|| left.cmp(&right))
            });
            for &player in weakest.iter().take(2) {
                listed[player] = true;
            }
        }

        let mut index_by_id = HashMap::with_capacity(players.len());
        for (index, player) in players.iter().enumerate() {
            index_by_id.insert(player.id.clone(), index);
        }

        let transferred = vec![false; players.len()];

        // Board targets follow the initial sporting hierarchy: the strongest
        // squad is expected to win the league, the weakest to finish last.
        let mut ranked: Vec<usize> = (0..clubs.len()).collect();
        let averages: Vec<i64> = (0..clubs.len())
            .map(|club| average_ability(&clubs[club].squad, &players))
            .collect();
        ranked.sort_by(|&left, &right| {
            averages[right]
                .cmp(&averages[left])
                .then_with(|| left.cmp(&right))
        });
        for (rank, &club) in ranked.iter().enumerate() {
            clubs[club].target_position = rank + 1;
        }

        Self {
            clubs,
            players,
            listed,
            transferred,
            index_by_id,
            used_names,
        }
    }

    /// Sum of the wages currently paid by a club.
    pub(crate) fn squad_wage(&self, club: usize) -> i64 {
        self.clubs[club]
            .squad
            .iter()
            .map(|&player| self.players[player].wage)
            .sum()
    }

    /// Average ability of a club's squad, in whole points.
    pub(crate) fn squad_average(&self, club: usize) -> i64 {
        average_ability(&self.clubs[club].squad, &self.players)
    }

    /// Number of players at a position for a club.
    pub(crate) fn position_count(&self, club: usize, position: Position) -> usize {
        self.clubs[club]
            .squad
            .iter()
            .filter(|&&player| self.players[player].position == position)
            .count()
    }

    /// Position group with the lowest headcount, ignoring goalkeepers.
    pub(crate) fn weakest_outfield_position(&self, club: usize) -> Position {
        const OUT_FIELD: [Position; 3] =
            [Position::Defender, Position::Midfielder, Position::Forward];
        OUT_FIELD
            .into_iter()
            .min_by_key(|&position| self.position_count(club, position))
            .unwrap_or(Position::Forward)
    }

    /// Finds a club index by team id.
    pub(crate) fn club_index(&self, team_id: &str) -> Option<usize> {
        self.clubs.iter().position(|club| club.id == team_id)
    }

    /// Finds a club by team id.
    pub(crate) fn club_by_id(&self, team_id: &str) -> Option<&Club> {
        self.clubs.iter().find(|club| club.id == team_id)
    }

    /// Builds a validated snapshot with at least eleven players.
    ///
    /// Injured and suspended players are left out first; if that drops the
    /// list below eleven, the best unavailable players are called up anyway so
    /// the engine always receives a legal squad.
    pub(crate) fn snapshot(&self, club: usize) -> TeamSnapshot {
        let roster = &self.clubs[club].squad;
        let mut called_up: Vec<usize> = roster
            .iter()
            .copied()
            .filter(|&player| {
                self.players[player].injured == 0 && self.players[player].suspended == 0
            })
            .collect();

        if called_up.len() < 11 {
            let mut forced: Vec<usize> = roster
                .iter()
                .copied()
                .filter(|player| !called_up.contains(player))
                .collect();
            forced.sort_by(|&left, &right| {
                self.players[right]
                    .ability
                    .cmp(&self.players[left].ability)
                    .then_with(|| left.cmp(&right))
            });
            let missing = 11 - called_up.len();
            called_up.extend(forced.into_iter().take(missing));
        }

        let players = called_up
            .into_iter()
            .map(|player| {
                let player = &self.players[player];
                PlayerSnapshot {
                    id: player.id.clone(),
                    name: player.name.clone(),
                    position: player.position,
                    ability: player.ability,
                }
            })
            .collect();

        TeamSnapshot {
            id: self.clubs[club].id.clone(),
            name: self.clubs[club].name.clone(),
            players,
        }
    }

    /// Ages every injury and suspension on a club by one match.
    ///
    /// Available players also bank 90 minutes, which the offseason uses to
    /// weight development toward players who actually featured.
    pub(crate) fn tick_availability(&mut self, club: usize) {
        for &player in &self.clubs[club].squad {
            let player = &mut self.players[player];
            if player.injured == 0 && player.suspended == 0 {
                player.minutes = player.minutes.saturating_add(90);
            }
            player.injured = player.injured.saturating_sub(1);
            player.suspended = player.suspended.saturating_sub(1);
        }
    }

    /// Applies the injuries and red cards from a match to one side.
    pub(crate) fn apply_match(&mut self, side: TeamSide, report: &MatchReport, seed: u64) {
        for injury in &report.injuries {
            if injury.team != side {
                continue;
            }
            let Some(&player) = self.index_by_id.get(&injury.player_id) else {
                continue;
            };
            let mut rng = Rng::from_seed(mix_seed(seed, 0x1A2B ^ hash_str(&injury.player_id)));
            let duration = 1 + rng.below(3) as u8;
            if duration > self.players[player].injured {
                self.players[player].injured = duration;
            }
        }

        for card in &report.cards {
            if card.team != side || card.kind != CardKind::Red {
                continue;
            }
            if let Some(&player) = self.index_by_id.get(&card.player_id) {
                self.players[player].suspended = self.players[player].suspended.max(1);
            }
        }
    }

    /// Adds the goals in a match report to the per-player scorer tally.
    pub(crate) fn tally_goals(&self, report: &MatchReport, tally: &mut [u32]) {
        for scorer in report.home_scorers.iter().chain(report.away_scorers.iter()) {
            if let Some(&player) = self.index_by_id.get(&scorer.player_id) {
                tally[player] += 1;
            }
        }
    }

    /// Clears the per-season market flags and lists each club's weakest pair.
    pub(crate) fn begin_window(&mut self) {
        let mut listed = vec![false; self.players.len()];
        for club in 0..self.clubs.len() {
            let mut weakest: Vec<usize> = self.clubs[club].squad.clone();
            weakest.sort_by(|&left, &right| {
                self.players[left]
                    .ability
                    .cmp(&self.players[right].ability)
                    .then_with(|| left.cmp(&right))
            });
            for &player in weakest.iter().take(2) {
                listed[player] = true;
            }
        }
        self.listed = listed;
        self.transferred = vec![false; self.players.len()];
    }

    /// Tops the free-agent pool back up so every window has candidates.
    pub(crate) fn refill_free_agents(&mut self, seed: u64, season: usize) {
        let target = (self.clubs.len() * 2).max(18);
        let mut pool = self
            .players
            .iter()
            .filter(|player| player.club.is_none())
            .count();
        if pool >= target {
            return;
        }
        let mut rng = Rng::from_seed(mix_seed(seed, 0xFA00_0000 + season as u64));
        let mut slot = 0usize;
        while pool < target {
            let position = FREE_AGENT_TEMPLATE[slot % FREE_AGENT_TEMPLATE.len()];
            slot += 1;
            self.add_free_agent(&mut rng, position);
            pool += 1;
        }
    }

    /// Adds one free agent at a position and returns its index.
    pub(crate) fn add_free_agent(&mut self, rng: &mut Rng, position: Position) -> usize {
        let index = self.players.len();
        let ability = rng.range(45, 82) as u8;
        let age = rng.range(18, 33) as u8;
        let potential = potential_for(rng, ability, age);
        let player = make_player(
            rng,
            &mut self.used_names,
            index,
            PlayerSeed {
                position,
                ability,
                potential,
                age,
                club: None,
            },
        );
        self.index_by_id.insert(player.id.clone(), index);
        self.players.push(player);
        self.listed.push(false);
        self.transferred.push(false);
        index
    }

    /// Adds `count` academy players to a club and returns their indices.
    pub(crate) fn add_youth(&mut self, rng: &mut Rng, club: usize, count: usize) -> Vec<usize> {
        let need_goalkeeper = self.position_count(club, Position::Goalkeeper) < 3;
        const OUT_FIELD: [Position; 3] =
            [Position::Defender, Position::Midfielder, Position::Forward];
        let mut added = Vec::with_capacity(count);
        for slot in 0..count {
            let position = if slot == 0 && need_goalkeeper {
                Position::Goalkeeper
            } else {
                OUT_FIELD[(slot + club) % OUT_FIELD.len()]
            };
            let index = self.players.len();
            let ability = rng.range(34, 48) as u8;
            let age = rng.range(16, 18) as u8;
            let potential = (rng.range(72, 94) as u8).max(ability + 10).min(100);
            let player = make_player(
                rng,
                &mut self.used_names,
                index,
                PlayerSeed {
                    position,
                    ability,
                    potential,
                    age,
                    club: Some(club),
                },
            );
            self.clubs[club].squad.push(index);
            self.index_by_id.insert(player.id.clone(), index);
            self.players.push(player);
            added.push(index);
        }
        self.listed.resize(self.players.len(), false);
        self.transferred.resize(self.players.len(), false);
        added
    }

    /// Releases a player, removing them from the squad and making them a free agent.
    pub(crate) fn release_player(&mut self, club: usize, player: usize) {
        self.clubs[club].squad.retain(|&member| member != player);
        let player = &mut self.players[player];
        player.club = None;
        player.contract_years = 0;
    }

    /// Extends a contract for a number of years, bumping the wage if needed.
    pub(crate) fn renew_player(&mut self, player: usize, years: u8) {
        let player = &mut self.players[player];
        player.contract_years = years;
        player.wage = (player.wage * 11 / 10).max(wage_for(player.ability));
    }

    /// Signs a free agent for a club.
    pub(crate) fn sign_free_agent(&mut self, club: usize, player: usize, years: u8) {
        self.clubs[club].squad.push(player);
        let player = &mut self.players[player];
        player.club = Some(club);
        player.contract_years = years;
        player.wage = wage_for(player.ability);
    }

    /// Best free agent at a position, preferring one the club can afford.
    pub(crate) fn best_free_agent(&self, position: Position, club: usize) -> Option<usize> {
        let wage_room = self.clubs[club].wage_budget - self.squad_wage(club);
        let mut affordable: Option<usize> = None;
        let mut any: Option<usize> = None;
        for (index, player) in self.players.iter().enumerate() {
            if player.club.is_some() || player.position != position {
                continue;
            }
            let better = |current: Option<usize>| match current {
                None => true,
                Some(current) => {
                    player.ability > self.players[current].ability
                        || (player.ability == self.players[current].ability && index < current)
                }
            };
            if better(any) {
                any = Some(index);
            }
            if player.wage <= wage_room && better(affordable) {
                affordable = Some(index);
            }
        }
        affordable.or(any)
    }

    /// Clears every injury and suspension between seasons.
    pub(crate) fn recover_all(&mut self) {
        for player in &mut self.players {
            player.injured = 0;
            player.suspended = 0;
        }
    }

    /// Captures the persistent slice of every club and player.
    ///
    /// This is a read-only projection: it never mutates the world, so the
    /// deterministic career output is unaffected by persistence.
    pub(crate) fn persist_snapshot(&self) -> WorldSnapshot {
        let clubs = self
            .clubs
            .iter()
            .map(|club| ClubSnapshot {
                id: club.id.clone(),
                name: club.name.clone(),
                budget: club.budget,
                wage_budget: club.wage_budget,
                reputation: i32::try_from(average_ability(&club.squad, &self.players)).unwrap_or(0),
            })
            .collect();

        let players = self
            .players
            .iter()
            .map(|player| PersistedPlayer {
                id: player.id.clone(),
                name: player.name.clone(),
                position: player.position,
                ability: player.ability,
                potential: player.potential,
                club: player.club.map(|club| self.clubs[club].id.clone()),
                wage: player.wage,
                contract_years: player.contract_years,
            })
            .collect();

        WorldSnapshot { clubs, players }
    }

    /// Captures every injury and suspension active right now.
    ///
    /// The offseason clears these, so availability is captured at the final
    /// whistle of each season, before recovery runs.
    pub(crate) fn availability_snapshot(&self) -> Vec<AvailabilitySnapshot> {
        let mut out = Vec::new();
        for player in &self.players {
            if player.injured > 0 {
                out.push(AvailabilitySnapshot {
                    player_id: player.id.clone(),
                    kind: "injury",
                    reason: format!("Out for {} match(es)", player.injured),
                    matches_remaining: i16::from(player.injured),
                });
            }
            if player.suspended > 0 {
                out.push(AvailabilitySnapshot {
                    player_id: player.id.clone(),
                    kind: "suspension",
                    reason: "Suspended after a red card".to_owned(),
                    matches_remaining: i16::from(player.suspended),
                });
            }
        }
        out
    }
}

fn average_ability(squad: &[usize], players: &[Player]) -> i64 {
    if squad.is_empty() {
        return 0;
    }
    let total: i64 = squad
        .iter()
        .map(|&player| i64::from(players[player].ability))
        .sum();
    total / squad.len() as i64
}

fn make_player(
    rng: &mut Rng,
    used_names: &mut HashSet<String>,
    index: usize,
    seed: PlayerSeed,
) -> Player {
    let name = unique_name(rng, used_names);
    Player {
        id: format!("p{:04}", index + 1),
        name,
        position: seed.position,
        ability: seed.ability,
        potential: seed.potential,
        age: seed.age,
        wage: wage_for(seed.ability),
        contract_years: if seed.club.is_some() {
            rng.range(1, 4) as u8
        } else {
            0
        },
        club: seed.club,
        injured: 0,
        suspended: 0,
        minutes: 0,
    }
}

/// Potential headroom shrinks with age.
fn potential_for(rng: &mut Rng, ability: u8, age: u8) -> u8 {
    let headroom = match age {
        0..=20 => rng.range(8, 22),
        21..=24 => rng.range(3, 14),
        25..=28 => rng.range(0, 8),
        _ => rng.range(0, 3),
    };
    (i64::from(ability) + headroom).min(100) as u8
}

fn unique_name(rng: &mut Rng, used_names: &mut HashSet<String>) -> String {
    loop {
        let first = FIRST_NAMES[rng.below(FIRST_NAMES.len() as u64) as usize];
        let middle = LAST_NAMES[rng.below(LAST_NAMES.len() as u64) as usize];
        let last = LAST_NAMES[rng.below(LAST_NAMES.len() as u64) as usize];
        let candidate = format!("{first} {middle} {last}");
        if used_names.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// Wage in thousands per year, growing with ability.
pub(crate) fn wage_for(ability: u8) -> i64 {
    let above = i64::from(ability.saturating_sub(40));
    100 + above * above / 4
}
