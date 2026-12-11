//! Fake clubs, players and in-memory world state.
//!
//! Everything here is generated from a seed with fixed name pools. A club owns
//! a squad of player indices into the shared player table, so a transfer is a
//! single move of an index between two squads.

use std::collections::{HashMap, HashSet};

use gaffer_sim::{CardKind, MatchReport, PlayerSnapshot, Position, TeamSide, TeamSnapshot};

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
    pub(crate) wage: i64,
    pub(crate) contract_years: u8,
    pub(crate) club: Option<usize>,
    pub(crate) injured: u8,
    pub(crate) suspended: u8,
}

/// A club with a transfer budget and wage ceiling.
pub(crate) struct Club {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) budget: i64,
    pub(crate) wage_budget: i64,
    pub(crate) squad: Vec<usize>,
}

/// The whole in-memory world: clubs, players and the market flag.
pub(crate) struct World {
    pub(crate) clubs: Vec<Club>,
    pub(crate) players: Vec<Player>,
    pub(crate) listed: Vec<bool>,
    pub(crate) transferred: Vec<bool>,
    pub(crate) index_by_id: HashMap<String, usize>,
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
                players.push(make_player(
                    &mut rng,
                    &mut used_names,
                    player_index,
                    position,
                    ability,
                    Some(index),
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
            });
        }

        for position in FREE_AGENT_TEMPLATE {
            let player_index = players.len();
            let ability = rng.range(50, 88) as u8;
            players.push(make_player(
                &mut rng,
                &mut used_names,
                player_index,
                position,
                ability,
                None,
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

        Self {
            clubs,
            players,
            listed,
            transferred,
            index_by_id,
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

    /// Number of players at a position for a club.
    pub(crate) fn position_count(&self, club: usize, position: Position) -> usize {
        self.clubs[club]
            .squad
            .iter()
            .filter(|&&player| self.players[player].position == position)
            .count()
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
    pub(crate) fn tick_availability(&mut self, club: usize) {
        for &player in &self.clubs[club].squad {
            let player = &mut self.players[player];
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
}

fn make_player(
    rng: &mut Rng,
    used_names: &mut HashSet<String>,
    index: usize,
    position: Position,
    ability: u8,
    club: Option<usize>,
) -> Player {
    let name = unique_name(rng, used_names);
    Player {
        id: format!("p{:04}", index + 1),
        name,
        position,
        ability,
        wage: wage_for(ability),
        contract_years: if club.is_some() {
            rng.range(1, 4) as u8
        } else {
            0
        },
        club,
        injured: 0,
        suspended: 0,
    }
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
