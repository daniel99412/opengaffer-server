//! Deterministic demo data-pack generator for a fictional Mexico setup.
//!
//! The generator is a pure function of the seed. It never touches the clock,
//! the network or the filesystem, which makes the output byte-for-byte
//! reproducible and testable.

use gaffer_rules::{
    Aggregate, CompetitionDefinition, CompetitionId, EntrantSource, Legs, PhaseDefinition,
    PhaseFormat, PhaseId, PhaseKind, Points, QualificationRule, QualificationSource, Seeding,
    Tiebreaker,
};
use sha2::{Digest, Sha256};
use ulid::Ulid;

use crate::FIXED_CREATED_AT;
use crate::model::{
    AgeGroup, CalendarMode, Club, Competition, CompetitionKind, Confidence, ContractSeed, DataPack,
    Foot, Gender, Manifest, Method, Nation, PackCounts, Person, PersonKind, Position, Rating,
    Source, SourceInfo, SquadRole, Team,
};

/// Default seed used by the `build-seed` binary and the tests.
pub const DEFAULT_SEED: u64 = 42;

/// Pack name written into the manifest.
const PACK_NAME: &str = "opengaffer-demo-mexico";

/// Schema version of the generated files.
const SCHEMA_VERSION: u32 = 1;

/// Millisecond timestamp matching [`FIXED_CREATED_AT`], used for every ULID.
const FIXED_TIMESTAMP_MS: u64 = 1_767_225_600_000;

/// Year used to derive ages and contract dates.
const REFERENCE_YEAR: u32 = 2026;

/// Identifier of the demo rating model.
const RATING_MODEL: &str = "opengaffer-demo-v1";

/// One inaugural season start for every seeded contract.
const CONTRACT_START: &str = "2026-07-01";

/// Fixed, fictional club pool for Liga MX (18 clubs).
struct ClubSeed {
    name: &'static str,
    short: &'static str,
    city: &'static str,
}

const LIGA_CLUBS: [ClubSeed; 18] = [
    ClubSeed {
        name: "Club Atlético Aurora",
        short: "Aurora",
        city: "Ciudad de México",
    },
    ClubSeed {
        name: "Deportivo Halcones del Norte",
        short: "Halcones",
        city: "Monterrey",
    },
    ClubSeed {
        name: "Real Cuervos",
        short: "Cuervos",
        city: "Guadalajara",
    },
    ClubSeed {
        name: "Club Marino Azul",
        short: "Marino",
        city: "Veracruz",
    },
    ClubSeed {
        name: "Águilas del Valle",
        short: "Águilas",
        city: "Toluca",
    },
    ClubSeed {
        name: "Club Titanes Rojos",
        short: "Titanes",
        city: "Puebla",
    },
    ClubSeed {
        name: "Jaguares de la Costa",
        short: "Jaguares",
        city: "Acapulco",
    },
    ClubSeed {
        name: "Club Volcanes",
        short: "Volcanes",
        city: "Querétaro",
    },
    ClubSeed {
        name: "Leones del Bajío",
        short: "Leones",
        city: "León",
    },
    ClubSeed {
        name: "Club Soles de Oriente",
        short: "Soles",
        city: "Pachuca",
    },
    ClubSeed {
        name: "Toros del Desierto",
        short: "Toros",
        city: "Torreón",
    },
    ClubSeed {
        name: "Club Delfines",
        short: "Delfines",
        city: "Mazatlán",
    },
    ClubSeed {
        name: "Rayos del Norte",
        short: "Rayos",
        city: "Tijuana",
    },
    ClubSeed {
        name: "Club Cóndores",
        short: "Cóndores",
        city: "Oaxaca",
    },
    ClubSeed {
        name: "Serpientes de Yucatán",
        short: "Serpientes",
        city: "Mérida",
    },
    ClubSeed {
        name: "Club Lobos Grises",
        short: "Lobos",
        city: "Saltillo",
    },
    ClubSeed {
        name: "Flechas de Acero",
        short: "Flechas",
        city: "Ciudad Juárez",
    },
    ClubSeed {
        name: "Club Piratas del Golfo",
        short: "Piratas",
        city: "Tampico",
    },
];

/// Fixed, fictional cup-only club pool (Copa MX invites 14 extra clubs).
const COPA_CLUBS: [ClubSeed; 14] = [
    ClubSeed {
        name: "Cimarrones de la Sierra",
        short: "Cimarrones",
        city: "Chihuahua",
    },
    ClubSeed {
        name: "Club Arrecifes",
        short: "Arrecifes",
        city: "Cancún",
    },
    ClubSeed {
        name: "Búhos Nocturnos",
        short: "Búhos",
        city: "Morelia",
    },
    ClubSeed {
        name: "Club Centauros",
        short: "Centauros",
        city: "Aguascalientes",
    },
    ClubSeed {
        name: "Vigías del Pacífico",
        short: "Vigías",
        city: "Manzanillo",
    },
    ClubSeed {
        name: "Club Panteras",
        short: "Panteras",
        city: "Villahermosa",
    },
    ClubSeed {
        name: "Corceles de Hidalgo",
        short: "Corceles",
        city: "Tulancingo",
    },
    ClubSeed {
        name: "Club Mantarrayas",
        short: "Mantarrayas",
        city: "La Paz",
    },
    ClubSeed {
        name: "Zorros Plateados",
        short: "Zorros",
        city: "Zacatecas",
    },
    ClubSeed {
        name: "Club Faros",
        short: "Faros",
        city: "Tuxpan",
    },
    ClubSeed {
        name: "Gamos del Altiplano",
        short: "Gamos",
        city: "San Luis Potosí",
    },
    ClubSeed {
        name: "Club Escualos",
        short: "Escualos",
        city: "Campeche",
    },
    ClubSeed {
        name: "Felinos del Bosque",
        short: "Felinos",
        city: "Cuernavaca",
    },
    ClubSeed {
        name: "Club Tejones",
        short: "Tejones",
        city: "Colima",
    },
];

/// Fixed pool of fictional given names.
const FIRST_NAMES: [&str; 32] = [
    "Alejandro",
    "Andrés",
    "Bruno",
    "Carlos",
    "Diego",
    "Eduardo",
    "Emiliano",
    "Fernando",
    "Gael",
    "Hugo",
    "Iván",
    "Javier",
    "Kevin",
    "Leonardo",
    "Luis",
    "Mateo",
    "Mauricio",
    "Nicolás",
    "Óscar",
    "Pablo",
    "Raúl",
    "Ricardo",
    "Rodrigo",
    "Santiago",
    "Sergio",
    "Tomás",
    "Ulises",
    "Víctor",
    "Xavier",
    "Yael",
    "Zaid",
    "Adrián",
];

/// Fixed pool of fictional family names.
const LAST_NAMES: [&str; 40] = [
    "Hernández",
    "García",
    "Martínez",
    "López",
    "González",
    "Pérez",
    "Rodríguez",
    "Sánchez",
    "Ramírez",
    "Cruz",
    "Flores",
    "Gómez",
    "Díaz",
    "Reyes",
    "Morales",
    "Jiménez",
    "Ortega",
    "Ruiz",
    "Vargas",
    "Castillo",
    "Mendoza",
    "Rojas",
    "Silva",
    "Torres",
    "Aguilar",
    "Medina",
    "Castro",
    "Guzmán",
    "Chávez",
    "Ríos",
    "Salazar",
    "Domínguez",
    "Cabrera",
    "Núñez",
    "Pacheco",
    "Escobar",
    "Trejo",
    "Zamora",
    "Lozano",
    "Ibarra",
];

/// Squad plan of a 20-player first team.
const SENIOR_PLAN: [Position; 20] = [
    Position::Gk,
    Position::Gk,
    Position::Cb,
    Position::Cb,
    Position::Cb,
    Position::Cb,
    Position::Lb,
    Position::Lb,
    Position::Rb,
    Position::Rb,
    Position::Dm,
    Position::Dm,
    Position::Cm,
    Position::Cm,
    Position::Cm,
    Position::Am,
    Position::Am,
    Position::Lw,
    Position::Rw,
    Position::St,
];

/// Squad plan of an 18-player youth side.
const YOUTH_PLAN: [Position; 18] = [
    Position::Gk,
    Position::Gk,
    Position::Cb,
    Position::Cb,
    Position::Cb,
    Position::Cb,
    Position::Lb,
    Position::Lb,
    Position::Rb,
    Position::Rb,
    Position::Dm,
    Position::Dm,
    Position::Cm,
    Position::Cm,
    Position::Am,
    Position::Lw,
    Position::Rw,
    Position::St,
];

/// Minimal SplitMix64 generator: small, fast and fully deterministic.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Inclusive range on `u32`.
    fn range(&mut self, min: u32, max: u32) -> u32 {
        debug_assert!(min <= max);
        let span = u64::from(max - min) + 1;
        min + u32::try_from(self.next_u64() % span).expect("the remainder fits in u32")
    }

    /// Inclusive range on `i32`.
    fn range_i32(&mut self, min: i32, max: i32) -> i32 {
        debug_assert!(min <= max);
        let span = u64::try_from(i64::from(max) - i64::from(min) + 1)
            .expect("the span of an inclusive i32 range is positive");
        min + i32::try_from(self.next_u64() % span).expect("the remainder fits in i32")
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let index = self.range(
            0,
            u32::try_from(items.len() - 1).expect("the pool is not empty"),
        );
        &items[index as usize]
    }
}

/// Deterministic ULID factory.
///
/// ULIDs keep a fixed 48-bit timestamp and pack a monotonic counter plus a
/// seed-derived salt into the 80 random bits. The counter guarantees uniqueness
/// inside a pack, while the salt makes identifiers change with the seed.
struct IdFactory {
    seed: u64,
    counter: u64,
}

impl IdFactory {
    fn new(seed: u64) -> Self {
        Self { seed, counter: 0 }
    }

    fn next(&mut self, kind: &str) -> String {
        self.counter += 1;
        debug_assert!(
            self.counter <= u64::from(u32::MAX),
            "the demo pack stays below the 32-bit counter limit"
        );

        let mut hasher = Sha256::new();
        hasher.update(self.seed.to_le_bytes());
        hasher.update(self.counter.to_le_bytes());
        hasher.update(kind.as_bytes());
        let digest = hasher.finalize();

        // 48 hash-derived bits keep identifiers looking like real ULIDs and make
        // them change with the seed; the low 32 bits are a monotonic counter, so
        // uniqueness inside a pack is structural rather than probabilistic.
        let mut salt_bytes = [0u8; 8];
        salt_bytes[2..].copy_from_slice(&digest[..6]);
        let salt = u64::from_be_bytes(salt_bytes);
        let random = (u128::from(salt) << 32) | u128::from(self.counter);

        Ulid::from_parts(FIXED_TIMESTAMP_MS, random).to_string()
    }
}

/// Club information the squad generator needs.
struct ClubContext {
    id: String,
    name: String,
    reputation: u8,
    tier: u8,
    is_liga: bool,
}

/// Accumulates teams, people, contracts and ratings while generating.
struct DemoBuilder {
    ids: IdFactory,
    rng: SplitMix64,
    nation_id: String,
    people: Vec<Person>,
    teams: Vec<Team>,
    contracts: Vec<ContractSeed>,
    ratings: Vec<Rating>,
}

impl DemoBuilder {
    fn add_team(
        &mut self,
        club: &ClubContext,
        age_group: AgeGroup,
        competition_ids: Vec<String>,
        size: usize,
    ) {
        let team_id = self.ids.next("team");
        let name = match age_group {
            AgeGroup::Senior => club.name.clone(),
            AgeGroup::U21 => format!("{} Sub-21", club.name),
            AgeGroup::U19 => format!("{} Sub-19", club.name),
        };

        self.teams.push(Team {
            id: team_id.clone(),
            club_id: club.id.clone(),
            competition_ids,
            name,
            gender: Gender::Male,
            age_group,
            tier: club.tier,
            active: true,
            source: Source::UserSupplied,
            confidence: Confidence::High,
            provenance: None,
        });

        let plan = match age_group {
            AgeGroup::Senior => SENIOR_PLAN.as_slice(),
            AgeGroup::U21 | AgeGroup::U19 => YOUTH_PLAN.as_slice(),
        };

        for &position in &plan[..size] {
            self.add_player(club, &team_id, age_group, position);
        }
    }

    fn add_player(
        &mut self,
        club: &ClubContext,
        team_id: &str,
        age_group: AgeGroup,
        position: Position,
    ) {
        let person_id = self.ids.next("person");

        let age = match age_group {
            AgeGroup::Senior => self.rng.range(19, 35),
            AgeGroup::U21 => self.rng.range(18, 20),
            AgeGroup::U19 => self.rng.range(16, 18),
        };
        let birth_year = REFERENCE_YEAR - age;
        let month = self.rng.range(1, 12);
        let day = self.rng.range(1, 28);
        let birth_date = format!("{birth_year:04}-{month:02}-{day:02}");

        let first_name = self.rng.pick(&FIRST_NAMES).to_string();
        let last_name = self.fictional_surname();

        let ability = self.ability_for(club.reputation, age_group);
        let potential = self.potential_for(ability, age_group);

        let height_cm = match position {
            Position::Gk => self.rng.range(182, 198),
            _ => self.rng.range(165, 192),
        };

        let foot = match self.rng.range(0, 99) {
            0..=73 => Foot::Right,
            74..=95 => Foot::Left,
            _ => Foot::Both,
        };

        let confidence = match age_group {
            AgeGroup::Senior => Confidence::High,
            AgeGroup::U21 => Confidence::Medium,
            AgeGroup::U19 => Confidence::Low,
        };

        self.people.push(Person {
            id: person_id.clone(),
            kind: PersonKind::Player,
            first_name,
            last_name,
            common_name: None,
            birth_date,
            nation_id: self.nation_id.clone(),
            position,
            ability,
            potential,
            height_cm: u8::try_from(height_cm).expect("height fits in u8"),
            foot,
            source: Source::Estimated,
            confidence,
            provenance: None,
        });

        let years = match age_group {
            AgeGroup::Senior => self.rng.range(1, 5),
            AgeGroup::U21 | AgeGroup::U19 => self.rng.range(2, 4),
        };
        let wage = match age_group {
            AgeGroup::Senior => u64::from(ability).pow(2) * 8_000,
            AgeGroup::U21 | AgeGroup::U19 => u64::from(ability).pow(2) * 1_500,
        };
        let squad_role = match age_group {
            AgeGroup::Senior => {
                let delta = i32::from(ability) - i32::from(club.reputation);
                if delta >= 0 {
                    SquadRole::Star
                } else if delta >= -8 {
                    SquadRole::FirstTeam
                } else if delta >= -16 {
                    SquadRole::Rotation
                } else {
                    SquadRole::Backup
                }
            }
            AgeGroup::U21 | AgeGroup::U19 => SquadRole::Prospect,
        };

        self.contracts.push(ContractSeed {
            id: self.ids.next("contract"),
            person_id: person_id.clone(),
            club_id: club.id.clone(),
            team_id: team_id.to_owned(),
            wage,
            years: u8::try_from(years).expect("contract length fits in u8"),
            start_date: CONTRACT_START.to_owned(),
            end_date: format!("{}-06-30", REFERENCE_YEAR + years),
            squad_role,
            source: Source::Estimated,
            confidence,
            provenance: None,
        });

        self.ratings.push(Rating {
            id: self.ids.next("rating"),
            person_id,
            model: RATING_MODEL.to_owned(),
            ability,
            potential,
            source: Source::Estimated,
            method: Method::Estimated,
            confidence,
            computed_at: FIXED_CREATED_AT.to_owned(),
            provenance: None,
        });
    }

    /// Picks two different surnames from the fixed pool.
    fn fictional_surname(&mut self) -> String {
        let pool_len = u32::try_from(LAST_NAMES.len()).expect("pool length fits in u32");
        let first = self.rng.range(0, pool_len - 1);
        let second = (first + 1 + self.rng.range(0, pool_len - 2)) % pool_len;
        format!(
            "{} {}",
            LAST_NAMES[first as usize], LAST_NAMES[second as usize]
        )
    }

    fn ability_for(&mut self, reputation: u8, age_group: AgeGroup) -> u8 {
        let (base, spread) = match age_group {
            AgeGroup::Senior => (i32::from(reputation) - 6, 10),
            AgeGroup::U21 => (44 + i32::from(reputation) / 4, 8),
            AgeGroup::U19 => (38 + i32::from(reputation) / 4, 8),
        };
        let value = (base + self.rng.range_i32(-spread, spread)).clamp(45, 90);
        u8::try_from(value).expect("clamped ability fits in u8")
    }

    fn potential_for(&mut self, ability: u8, age_group: AgeGroup) -> u8 {
        let growth = match age_group {
            AgeGroup::Senior => self.rng.range_i32(0, 7),
            AgeGroup::U21 => self.rng.range_i32(4, 22),
            AgeGroup::U19 => self.rng.range_i32(8, 30),
        };
        let ceiling = i32::from(ability) + growth;
        let potential = ceiling.clamp(i32::from(ability), 99);
        u8::try_from(potential).expect("clamped potential fits in u8")
    }
}

/// Builds the complete demo data pack for `seed`.
///
/// The same seed always produces the same pack, including identifiers,
/// timestamps and checksum. Different seeds change identifiers, names, squads
/// and ratings while keeping the structure fixed.
pub fn build_demo_pack(seed: u64) -> DataPack {
    let mut builder = DemoBuilder {
        ids: IdFactory::new(seed),
        rng: SplitMix64::new(seed ^ 0x9E37_79B9_7F4A_7C15),
        nation_id: String::new(),
        people: Vec::new(),
        teams: Vec::new(),
        contracts: Vec::new(),
        ratings: Vec::new(),
    };

    let nation_id = builder.ids.next("nation");
    builder.nation_id = nation_id.clone();

    let nations = vec![Nation {
        id: nation_id,
        name: "México".to_owned(),
        code: "MEX".to_owned(),
        confederation: "CONCACAF".to_owned(),
        provenance: None,
    }];

    let liga_id = builder.ids.next("competition");
    let copa_id = builder.ids.next("competition");

    let competitions = vec![
        Competition {
            id: liga_id.clone(),
            nation_id: nations[0].id.clone(),
            name: "Liga MX".to_owned(),
            short_name: "LIGA MX".to_owned(),
            slug: "liga_mx".to_owned(),
            tier: 1,
            kind: CompetitionKind::League,
            gender: Gender::Male,
            age_group: AgeGroup::Senior,
            calendar_mode: CalendarMode::Independent,
            mirror_of: None,
            definition: liga_mx_definition(&liga_id),
            provenance: None,
        },
        Competition {
            id: copa_id.clone(),
            nation_id: nations[0].id.clone(),
            name: "Copa MX".to_owned(),
            short_name: "COPA MX".to_owned(),
            slug: "copa_mx".to_owned(),
            tier: 1,
            kind: CompetitionKind::Cup,
            gender: Gender::Male,
            age_group: AgeGroup::Senior,
            calendar_mode: CalendarMode::Independent,
            mirror_of: None,
            definition: copa_mx_definition(&copa_id),
            provenance: None,
        },
    ];

    let mut clubs = Vec::with_capacity(LIGA_CLUBS.len() + COPA_CLUBS.len());
    let mut contexts = Vec::with_capacity(clubs.capacity());

    for (index, seed_club) in LIGA_CLUBS.iter().enumerate() {
        let index = i32::try_from(index).expect("club index fits in i32");
        let reputation = (86 - index * 2 + builder.rng.range_i32(-2, 2)).clamp(52, 90);
        let reputation = u8::try_from(reputation).expect("clamped reputation fits in u8");
        let tier = 1;
        let club = make_club(
            &mut builder.ids,
            &nations[0].id,
            seed_club,
            reputation,
            tier,
        );

        contexts.push(ClubContext {
            id: club.id.clone(),
            name: club.name.clone(),
            reputation,
            tier,
            is_liga: true,
        });
        clubs.push(club);
    }

    for (index, seed_club) in COPA_CLUBS.iter().enumerate() {
        let index = i32::try_from(index).expect("club index fits in i32");
        let reputation = (58 - index + builder.rng.range_i32(-2, 2)).clamp(45, 60);
        let reputation = u8::try_from(reputation).expect("clamped reputation fits in u8");
        let tier = 2;
        let club = make_club(
            &mut builder.ids,
            &nations[0].id,
            seed_club,
            reputation,
            tier,
        );

        contexts.push(ClubContext {
            id: club.id.clone(),
            name: club.name.clone(),
            reputation,
            tier,
            is_liga: false,
        });
        clubs.push(club);
    }

    for context in &contexts {
        if context.is_liga {
            builder.add_team(
                context,
                AgeGroup::Senior,
                vec![liga_id.clone(), copa_id.clone()],
                20,
            );
            builder.add_team(context, AgeGroup::U21, vec![liga_id.clone()], 18);
            builder.add_team(context, AgeGroup::U19, vec![liga_id.clone()], 18);
        } else {
            builder.add_team(context, AgeGroup::Senior, vec![copa_id.clone()], 20);
        }
    }

    let DemoBuilder {
        mut people,
        mut teams,
        mut contracts,
        mut ratings,
        ..
    } = builder;

    // Budgets are an input, wages are generated. Deriving the ceiling from the
    // finished senior squads keeps the pack playable without changing ids,
    // names or row counts.
    crate::budget::normalize_wage_budgets(&mut clubs, &teams, &contracts);

    // Every vector is appended in identifier order; sorting makes the ordering
    // contract explicit and protects against future generator changes.
    clubs.sort_by(|a, b| a.id.cmp(&b.id));
    teams.sort_by(|a, b| a.id.cmp(&b.id));
    people.sort_by(|a, b| a.id.cmp(&b.id));
    contracts.sort_by(|a, b| a.id.cmp(&b.id));
    ratings.sort_by(|a, b| a.id.cmp(&b.id));

    let counts = PackCounts {
        nations: nations.len(),
        competitions: competitions.len(),
        clubs: clubs.len(),
        teams: teams.len(),
        people: people.len(),
        contracts: contracts.len(),
        ratings: ratings.len(),
    };

    let mut pack = DataPack {
        manifest: Manifest {
            name: PACK_NAME.to_owned(),
            schema_version: SCHEMA_VERSION,
            created_at: FIXED_CREATED_AT.to_owned(),
            seed,
            generator: "gaffer-catalog build-demo-pack".to_owned(),
            notes: "Fictional Mexican demo: Liga MX, Copa MX and Sub-21/Sub-19 \
                    mirror squads. All club and player names are invented."
                .to_owned(),
            sources: vec![SourceInfo {
                name: "OpenGaffer demo generator".to_owned(),
                url: "local://gaffer-catalog".to_owned(),
                license: "CC0-1.0 (fictional data, own work)".to_owned(),
                retrieved_at: None,
            }],
            checksum: String::new(),
            counts,
        },
        nations,
        competitions,
        clubs,
        teams,
        people,
        contracts,
        ratings,
    };

    pack.refresh_checksum();
    pack
}

fn make_club(
    ids: &mut IdFactory,
    nation_id: &str,
    seed: &ClubSeed,
    reputation: u8,
    tier: u8,
) -> Club {
    Club {
        id: ids.next("club"),
        nation_id: nation_id.to_owned(),
        name: seed.name.to_owned(),
        short_name: seed.short.to_owned(),
        city: seed.city.to_owned(),
        tier,
        reputation,
        transfer_budget: u64::from(reputation).pow(3) * 500,
        // Filled from the finished senior squad by the budget post-pass.
        wage_budget: 0,
        source: Source::UserSupplied,
        confidence: Confidence::High,
        provenance: None,
    }
}

/// Liga MX: 18-team single round-robin plus a 10-team two-legged liguilla.
fn liga_mx_definition(id: &str) -> CompetitionDefinition {
    let regular = PhaseId::new("regular");
    let liguilla = PhaseId::new("liguilla");

    CompetitionDefinition {
        id: CompetitionId::new(id),
        name: "Liga MX".to_owned(),
        version: 1,
        phases: vec![
            PhaseDefinition {
                id: regular.clone(),
                name: "Temporada regular".to_owned(),
                kind: PhaseKind::League,
                entrants: EntrantSource::AllTeams,
                format: PhaseFormat::League {
                    legs: Legs::Single,
                    points: Points {
                        win: 3,
                        draw: 1,
                        loss: 0,
                    },
                    tiebreakers: vec![
                        Tiebreaker::GoalDifference,
                        Tiebreaker::GoalsFor,
                        Tiebreaker::HeadToHead,
                        Tiebreaker::FairPlay,
                    ],
                },
                qualification: vec![QualificationRule {
                    to: liguilla.clone(),
                    source: QualificationSource::BestRanked {
                        phase: regular.clone(),
                        count: 10,
                    },
                }],
            },
            PhaseDefinition {
                id: liguilla,
                name: "Liguilla".to_owned(),
                kind: PhaseKind::Knockout,
                entrants: EntrantSource::BestRanked {
                    phase: regular,
                    count: 10,
                },
                format: PhaseFormat::Knockout {
                    legs: Legs::Double,
                    aggregate: Aggregate::Total,
                    away_goals: false,
                    extra_time: true,
                    penalties: true,
                    seeding: Seeding::Standard,
                },
                qualification: Vec::new(),
            },
        ],
    }
}

/// Copa MX: 8 groups of 4 with the group winners advancing to a single-leg
/// knockout.
fn copa_mx_definition(id: &str) -> CompetitionDefinition {
    let grupos = PhaseId::new("grupos");
    let eliminatorias = PhaseId::new("eliminatorias");

    CompetitionDefinition {
        id: CompetitionId::new(id),
        name: "Copa MX".to_owned(),
        version: 1,
        phases: vec![
            PhaseDefinition {
                id: grupos.clone(),
                name: "Fase de grupos".to_owned(),
                kind: PhaseKind::GroupStage,
                entrants: EntrantSource::AllTeams,
                format: PhaseFormat::Groups {
                    groups: 8,
                    teams_per_group: 4,
                    legs: Legs::Single,
                    qualifiers_per_group: 1,
                    best_thirds: 0,
                },
                qualification: vec![QualificationRule {
                    to: eliminatorias.clone(),
                    source: QualificationSource::GroupWinners {
                        phase: grupos.clone(),
                    },
                }],
            },
            PhaseDefinition {
                id: eliminatorias,
                name: "Eliminatorias".to_owned(),
                kind: PhaseKind::Knockout,
                entrants: EntrantSource::GroupWinners { phase: grupos },
                format: PhaseFormat::Knockout {
                    legs: Legs::Single,
                    aggregate: Aggregate::None,
                    away_goals: false,
                    extra_time: false,
                    penalties: true,
                    seeding: Seeding::Standard,
                },
                qualification: Vec::new(),
            },
        ],
    }
}
