//! Real-data pipeline: open sources to a validated [`DataPack`].
//!
//! [`build_real_pack`] consumes already-downloaded fixtures (see
//! [`crate::load_real_sources`]) and normalizes them into the same model the
//! demo generator uses. It resolves entities by Wikidata QID, derives ratings
//! and budgets deterministically from the seed, attaches provenance to every
//! row and finally validates counts, checksum, referential integrity and the
//! competition rules exactly like [`crate::load_data_pack`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use gaffer_rules::{
    Aggregate, CompetitionDefinition, CompetitionId, EntrantSource, Legs, PhaseDefinition,
    PhaseFormat, PhaseId, PhaseKind, Points, Seeding, Tiebreaker,
};

use crate::FIXED_CREATED_AT;
use crate::error::CatalogError;
use crate::model::{
    AgeGroup, CalendarMode, Club, Competition, CompetitionKind, Confidence, ContractSeed, DataPack,
    Foot, Gender, Manifest, Method, Nation, PackCounts, Person, PersonKind, Position, Provenance,
    Rating, Source, SquadRole, Team,
};
use crate::source::{OpenFootballClub, OpenFootballData, RealSources, WikidataEntity};
use crate::util::{deterministic_ulid, stable_hash};

/// Rating model identifier written into real packs.
pub const REAL_RATING_MODEL: &str = "opengaffer-real-v1";

/// Schema version written into the manifest.
const SCHEMA_VERSION: u32 = 1;

/// Start date used for every imported contract.
const CONTRACT_START: &str = "2026-07-01";

/// Reference date used to compute ages.
const REFERENCE_DATE: &str = "2026-01-01";

/// Reference year used to derive contract end dates.
const REFERENCE_YEAR: u32 = 2026;

/// Builds a validated data pack from open source fixtures.
///
/// The pipeline is deterministic in `seed`: identifiers come from
/// [`deterministic_ulid`], estimates come from a stable hash and the output is
/// sorted before the checksum is computed. `sources` is normally produced by
/// [`crate::load_real_sources`], but tests can construct it in memory.
pub fn build_real_pack(sources: &RealSources, seed: u64) -> Result<DataPack, CatalogError> {
    sources
        .openfootball
        .validate()
        .map_err(|reason| invalid("openfootball", reason))?;
    sources
        .wikidata
        .validate()
        .map_err(|reason| invalid("wikidata", reason))?;

    let entities = sources.wikidata.index();
    let source_clubs = resolve_source_clubs(&sources.openfootball, &entities)?;
    let club_qids: HashMap<&str, &str> = source_clubs
        .iter()
        .map(|club| (club.qid, club.club.name.as_str()))
        .collect();

    let players = collect_players(&sources.wikidata, &club_qids)?;
    let mut nation_qids = BTreeMap::new();
    for club in &source_clubs {
        nation_qids.insert(club.nation_qid.to_owned(), ());
    }
    for player in &players {
        nation_qids.insert(player.nation_qid.to_owned(), ());
    }

    let (nations, nation_ids) = build_nations(
        &nation_qids,
        &entities,
        seed,
        sources.wikidata.retrieved_at.as_deref(),
    )?;
    let competition = build_competition(&sources.openfootball, &source_clubs, &nation_ids, seed)?;
    let (clubs, club_info) = build_clubs(
        &sources.openfootball,
        &source_clubs,
        &nation_ids,
        &entities,
        &competition,
        seed,
    )?;
    let teams = build_teams(
        &clubs,
        &source_clubs,
        &competition,
        seed,
        sources.openfootball.retrieved_at.as_deref(),
    );
    let (people, contracts, ratings) = build_people(
        &players,
        &club_info,
        &nation_ids,
        &entities,
        seed,
        sources.wikidata.retrieved_at.as_deref(),
    )?;

    let mut nations = nations;
    let mut competitions = vec![competition];
    let mut clubs = clubs;
    let mut teams = teams;
    let mut people = people;
    let mut contracts = contracts;
    let mut ratings = ratings;

    // Real-pack clubs only field senior teams; like the demo builder, derive
    // the ceiling from the contracts that were actually estimated.
    crate::budget::normalize_wage_budgets(&mut clubs, &teams, &contracts);

    nations.sort_by(|left, right| left.code.cmp(&right.code));
    competitions.sort_by(|left, right| left.slug.cmp(&right.slug));
    clubs.sort_by(|left, right| left.id.cmp(&right.id));
    teams.sort_by(|left, right| left.id.cmp(&right.id));
    people.sort_by(|left, right| left.id.cmp(&right.id));
    contracts.sort_by(|left, right| left.id.cmp(&right.id));
    ratings.sort_by(|left, right| left.id.cmp(&right.id));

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
            name: format!("opengaffer-real-{}", competitions[0].slug),
            schema_version: SCHEMA_VERSION,
            created_at: FIXED_CREATED_AT.to_owned(),
            seed,
            generator: "gaffer-catalog build-real-pack".to_owned(),
            notes: "Real-data pipeline proof: Liga MX sample imported from \
                    OpenFootball fixtures and Wikidata entity rows. Ratings, \
                    budgets and contract terms are estimated by OpenGaffer."
                .to_owned(),
            sources: sources.sources.clone(),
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

    validate_integrity(&pack)?;
    pack.refresh_checksum();
    pack.validate()?;

    Ok(pack)
}

/// OpenFootball club paired with the Wikidata entity that identifies it.
struct ResolvedClub<'a> {
    club: &'a OpenFootballClub,
    entity: &'a WikidataEntity,
    qid: &'a str,
    nation_qid: &'a str,
}

/// Player entity and the first source club it belongs to.
struct PlayerSource<'a> {
    entity: &'a WikidataEntity,
    club_qid: &'a str,
    nation_qid: &'a str,
}

/// Rows produced while normalizing people and their derived records.
type PeopleRows = (Vec<Person>, Vec<ContractSeed>, Vec<Rating>);

/// Club facts needed to build contracts.
struct ClubInfo {
    id: String,
    name: String,
    reputation: u8,
}

fn resolve_source_clubs<'a>(
    openfootball: &'a OpenFootballData,
    entities: &HashMap<&str, &'a WikidataEntity>,
) -> Result<Vec<ResolvedClub<'a>>, CatalogError> {
    let mut resolved = Vec::with_capacity(openfootball.clubs.len());
    let mut seen = HashSet::new();

    for club in &openfootball.clubs {
        let qid = club.wikidata.as_deref().ok_or_else(|| {
            invalid(
                "openfootball",
                format!("club `{}` has no Wikidata id", club.name),
            )
        })?;
        if !seen.insert(qid) {
            return Err(invalid(
                "openfootball",
                format!("duplicate Wikidata id `{qid}` for club `{}`", club.name),
            ));
        }

        let entity = entities.get(qid).copied().ok_or_else(|| {
            invalid(
                "wikidata",
                format!("club `{}` references missing entity `{qid}`", club.name),
            )
        })?;
        if !entity.is_club() {
            return Err(invalid(
                "wikidata",
                format!(
                    "entity `{qid}` for club `{}` is not a football club",
                    club.name
                ),
            ));
        }

        let nation_qid = entity
            .claim_item_ids("P17")
            .first()
            .copied()
            .ok_or_else(|| {
                invalid(
                    "wikidata",
                    format!("club `{qid}` has no country claim (P17)"),
                )
            })?;

        resolved.push(ResolvedClub {
            club,
            entity,
            qid,
            nation_qid,
        });
    }

    Ok(resolved)
}

fn collect_players<'a>(
    wikidata: &'a crate::source::WikidataData,
    club_qids: &HashMap<&str, &str>,
) -> Result<Vec<PlayerSource<'a>>, CatalogError> {
    let mut players = Vec::new();

    for entity in &wikidata.entities {
        if !entity.is_person() {
            continue;
        }

        let Some(club_qid) = entity
            .claim_item_ids("P54")
            .into_iter()
            .find(|qid| club_qids.contains_key(*qid))
        else {
            continue;
        };

        let nation_qid = entity
            .claim_item_ids("P27")
            .first()
            .copied()
            .ok_or_else(|| {
                invalid(
                    "wikidata",
                    format!("person `{}` has no citizenship claim (P27)", entity.id),
                )
            })?;

        players.push(PlayerSource {
            entity,
            club_qid,
            nation_qid,
        });
    }

    players.sort_by(|left, right| left.entity.id.cmp(&right.entity.id));
    Ok(players)
}

fn build_nations(
    nation_qids: &BTreeMap<String, ()>,
    entities: &HashMap<&str, &WikidataEntity>,
    seed: u64,
    updated_at: Option<&str>,
) -> Result<(Vec<Nation>, HashMap<String, String>), CatalogError> {
    let mut nations = Vec::with_capacity(nation_qids.len());
    let mut ids = HashMap::with_capacity(nation_qids.len());

    for qid in nation_qids.keys() {
        let spec = nation_spec(qid).ok_or_else(|| {
            invalid(
                "wikidata",
                format!("no ISO/confederation mapping for nation `{qid}`"),
            )
        })?;
        let name = entities
            .get(qid.as_str())
            .and_then(|entity| entity.label())
            .unwrap_or(spec.name)
            .to_owned();
        let id = deterministic_ulid(seed, "nation", qid);

        ids.insert(qid.clone(), id.clone());
        nations.push(Nation {
            id,
            name,
            code: spec.code.to_owned(),
            confederation: spec.confederation.to_owned(),
            provenance: Some(provenance(
                "wikidata",
                Method::Derived,
                Confidence::High,
                updated_at.map(str::to_owned),
                format!("{qid} label plus ISO 3166/confederation mapping"),
            )),
        });
    }

    Ok((nations, ids))
}

fn build_competition(
    openfootball: &OpenFootballData,
    clubs: &[ResolvedClub<'_>],
    nation_ids: &HashMap<String, String>,
    seed: u64,
) -> Result<Competition, CatalogError> {
    let mut competition_nations: HashSet<&str> = HashSet::new();
    for club in clubs {
        competition_nations.insert(club.nation_qid);
    }
    if competition_nations.len() != 1 {
        return Err(invalid(
            "openfootball",
            "clubs reference multiple nations; competition nation is ambiguous",
        ));
    }
    let nation_qid = competition_nations
        .iter()
        .next()
        .copied()
        .ok_or_else(|| invalid("openfootball", "no clubs to derive competition nation"))?;
    let nation_id = nation_ids
        .get(nation_qid)
        .cloned()
        .ok_or_else(|| invalid("wikidata", format!("missing nation id for `{nation_qid}`")))?;

    let slug = openfootball.competition.slug.as_str();
    let id = deterministic_ulid(seed, "competition", slug);
    let season = openfootball.season.as_deref().unwrap_or("unknown season");

    Ok(Competition {
        id: id.clone(),
        nation_id,
        name: openfootball.competition.name.clone(),
        short_name: openfootball.competition.short_name.clone(),
        slug: slug.to_owned(),
        tier: openfootball.competition.tier,
        kind: openfootball.competition.kind,
        gender: Gender::Male,
        age_group: AgeGroup::Senior,
        calendar_mode: CalendarMode::Independent,
        mirror_of: None,
        definition: competition_definition(
            &id,
            &openfootball.competition.name,
            openfootball.competition.kind,
        ),
        provenance: Some(provenance(
            "openfootball",
            Method::Derived,
            Confidence::High,
            openfootball.retrieved_at.clone(),
            format!(
                "{season}; {} clubs, {} matches",
                openfootball.clubs.len(),
                openfootball.matches.len()
            ),
        )),
    })
}

fn build_clubs(
    openfootball: &OpenFootballData,
    resolved: &[ResolvedClub<'_>],
    nation_ids: &HashMap<String, String>,
    entities: &HashMap<&str, &WikidataEntity>,
    competition: &Competition,
    seed: u64,
) -> Result<(Vec<Club>, HashMap<String, ClubInfo>), CatalogError> {
    let mut clubs = Vec::with_capacity(resolved.len());
    let mut info = HashMap::with_capacity(resolved.len());

    for source in resolved {
        let nation_id = nation_ids.get(source.nation_qid).cloned().ok_or_else(|| {
            invalid(
                "wikidata",
                format!("missing nation id for `{}`", source.nation_qid),
            )
        })?;
        let (matches, points) = openfootball.points_for(&source.club.name);
        let hash = stable_hash(seed, "club", source.qid);
        let (reputation, method, confidence) = club_reputation(matches, points, hash);
        let city = source
            .club
            .city
            .clone()
            .or_else(|| {
                source
                    .entity
                    .claim_item_ids("P159")
                    .first()
                    .and_then(|qid| entities.get(qid).and_then(|entity| entity.label()))
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "Desconocida".to_owned());

        let tier = source.club.tier.unwrap_or(competition.tier);
        let id = deterministic_ulid(seed, "club", source.qid);
        let reputation_u64 = u64::from(reputation);

        clubs.push(Club {
            id: id.clone(),
            nation_id,
            name: source.club.name.clone(),
            short_name: source.club.short_name.clone(),
            city,
            tier,
            reputation,
            transfer_budget: reputation_u64.pow(3) * 350,
            // Filled from the estimated contracts by the budget post-pass.
            wage_budget: 0,
            source: Source::Open,
            confidence,
            provenance: Some(provenance(
                "openfootball+wikidata",
                method,
                confidence,
                openfootball.retrieved_at.clone(),
                format!(
                    "{}; {matches} matches, {points} points; budgets estimated",
                    source.qid
                ),
            )),
        });

        info.insert(
            source.qid.to_owned(),
            ClubInfo {
                id,
                name: source.club.name.clone(),
                reputation,
            },
        );
    }

    Ok((clubs, info))
}

fn build_teams(
    clubs: &[Club],
    resolved: &[ResolvedClub<'_>],
    competition: &Competition,
    seed: u64,
    updated_at: Option<&str>,
) -> Vec<Team> {
    let mut teams = Vec::with_capacity(clubs.len());

    for (club, source) in clubs.iter().zip(resolved) {
        let team_id = deterministic_ulid(seed, "team", &format!("{}:senior", source.qid));

        teams.push(Team {
            id: team_id,
            club_id: club.id.clone(),
            competition_ids: vec![competition.id.clone()],
            name: source.club.name.clone(),
            gender: Gender::Male,
            age_group: AgeGroup::Senior,
            tier: competition.tier,
            active: true,
            source: Source::Open,
            confidence: Confidence::High,
            provenance: Some(provenance(
                "openfootball",
                Method::Derived,
                Confidence::High,
                updated_at.map(str::to_owned),
                format!("senior team for {} in {}", source.qid, competition.slug),
            )),
        });
    }

    teams
}

fn build_people(
    players: &[PlayerSource<'_>],
    club_info: &HashMap<String, ClubInfo>,
    nation_ids: &HashMap<String, String>,
    entities: &HashMap<&str, &WikidataEntity>,
    seed: u64,
    updated_at: Option<&str>,
) -> Result<PeopleRows, CatalogError> {
    let mut people = Vec::with_capacity(players.len());
    let mut contracts = Vec::with_capacity(players.len());
    let mut ratings = Vec::with_capacity(players.len());

    for player in players {
        let entity = player.entity;
        let qid = entity.id.as_str();
        let label = entity
            .label()
            .ok_or_else(|| invalid("wikidata", format!("person `{qid}` has no label")))?;
        let (first_name, last_name) = split_name(label).ok_or_else(|| {
            invalid(
                "wikidata",
                format!("person `{qid}` label `{label}` cannot be split into names"),
            )
        })?;
        let birth_date = entity.claim_time("P569").ok_or_else(|| {
            invalid(
                "wikidata",
                format!("person `{qid}` has no usable date of birth (P569)"),
            )
        })?;
        let nation_id = nation_ids.get(player.nation_qid).cloned().ok_or_else(|| {
            invalid(
                "wikidata",
                format!("missing nation id for `{}`", player.nation_qid),
            )
        })?;
        let position = resolve_position(entity, entities)?;
        let age = age_on(&birth_date, REFERENCE_DATE)
            .map_err(|reason| invalid("wikidata", format!("person `{qid}`: {reason}")))?;
        let club = club_info.get(player.club_qid).ok_or_else(|| {
            invalid(
                "openfootball",
                format!("missing normalized club for `{}`", player.club_qid),
            )
        })?;
        let hash = stable_hash(seed, "person", qid);
        let (ability, potential) = estimate_ability(hash, position, age, club.reputation);
        let (height_cm, height_source) = resolve_height(entity, hash);
        let foot = estimate_foot(hash);
        let person_id = deterministic_ulid(seed, "person", qid);

        people.push(Person {
            id: person_id.clone(),
            kind: PersonKind::Player,
            first_name,
            last_name,
            common_name: None,
            birth_date: birth_date.clone(),
            nation_id,
            position,
            ability,
            potential,
            height_cm,
            foot,
            source: Source::Open,
            confidence: Confidence::Medium,
            provenance: Some(provenance(
                "wikidata",
                Method::Derived,
                Confidence::Medium,
                updated_at.map(str::to_owned),
                format!(
                    "{qid}; position and identity from Wikidata; {height_source}; \
                     ability and foot estimated"
                ),
            )),
        });

        let years = 1 + u8::try_from(hash % 4).unwrap_or(0);
        let wage = u64::from(ability).pow(2) * 5_000 + u64::from(club.reputation) * 40_000;
        let team_id = deterministic_ulid(seed, "team", &format!("{}:senior", player.club_qid));

        contracts.push(ContractSeed {
            id: deterministic_ulid(seed, "contract", qid),
            person_id: person_id.clone(),
            club_id: club.id.clone(),
            team_id,
            wage,
            years,
            start_date: CONTRACT_START.to_owned(),
            end_date: format!("{}-06-30", REFERENCE_YEAR + u32::from(years)),
            squad_role: squad_role(ability, club.reputation),
            source: Source::Estimated,
            confidence: Confidence::Medium,
            provenance: Some(provenance(
                "wikidata+openfootball",
                Method::Derived,
                Confidence::Medium,
                updated_at.map(str::to_owned),
                format!(
                    "member of {} ({}); wage, length and role estimated",
                    player.club_qid, club.name
                ),
            )),
        });

        ratings.push(Rating {
            id: deterministic_ulid(seed, "rating", qid),
            person_id,
            model: REAL_RATING_MODEL.to_owned(),
            ability,
            potential,
            source: Source::Estimated,
            method: Method::Estimated,
            confidence: Confidence::Medium,
            computed_at: FIXED_CREATED_AT.to_owned(),
            provenance: Some(provenance(
                "opengaffer-catalog",
                Method::Estimated,
                Confidence::Medium,
                Some(FIXED_CREATED_AT.to_owned()),
                format!("estimated from age {age}, position and club level"),
            )),
        });
    }

    Ok((people, contracts, ratings))
}

fn resolve_position(
    entity: &WikidataEntity,
    entities: &HashMap<&str, &WikidataEntity>,
) -> Result<Position, CatalogError> {
    let qid = entity
        .claim_item_ids("P413")
        .first()
        .copied()
        .ok_or_else(|| {
            invalid(
                "wikidata",
                format!("person `{}` has no position claim (P413)", entity.id),
            )
        })?;
    let label = entities
        .get(qid)
        .and_then(|position| position.label())
        .ok_or_else(|| {
            invalid(
                "wikidata",
                format!(
                    "position `{qid}` referenced by `{}` has no label",
                    entity.id
                ),
            )
        })?;
    position_from_label(label).ok_or_else(|| {
        invalid(
            "wikidata",
            format!("cannot map position label `{label}` (`{qid}`) to OpenGaffer"),
        )
    })
}

fn position_from_label(label: &str) -> Option<Position> {
    let label = label.to_lowercase();

    if contains_any(&label, &["goalkeeper", "guardameta", "portero", "arquero"]) {
        return Some(Position::Gk);
    }
    if contains_any(
        &label,
        &["defensive midfielder", "mediocampista defensivo", "pivote"],
    ) {
        return Some(Position::Dm);
    }
    if contains_any(
        &label,
        &["attacking midfielder", "mediocampista ofensivo", "enganche"],
    ) {
        return Some(Position::Am);
    }
    if contains_any(
        &label,
        &["left winger", "extremo izquierdo", "left midfield"],
    ) {
        return Some(Position::Lw);
    }
    if contains_any(
        &label,
        &["right winger", "extremo derecho", "right midfield"],
    ) {
        return Some(Position::Rw);
    }
    if contains_any(
        &label,
        &["centre-back", "central defender", "defensa central"],
    ) {
        return Some(Position::Cb);
    }
    if contains_any(&label, &["left-back", "lateral izquierdo"]) {
        return Some(Position::Lb);
    }
    if contains_any(
        &label,
        &["right-back", "lateral derecho", "full-back", "lateral"],
    ) {
        return Some(Position::Rb);
    }
    if contains_any(&label, &["winger", "extremo", "wing half"]) {
        return Some(Position::Rw);
    }
    if contains_any(&label, &["defender", "defensa"]) {
        return Some(Position::Cb);
    }
    if contains_any(
        &label,
        &[
            "midfielder",
            "centrocampista",
            "mediocampista",
            "medio campo",
        ],
    ) {
        return Some(Position::Cm);
    }
    if contains_any(&label, &["forward", "striker", "delantero", "atacante"]) {
        return Some(Position::St);
    }

    None
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn split_name(label: &str) -> Option<(String, String)> {
    let mut parts = label.split_whitespace();
    let first = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return None;
    }

    Some((first.to_owned(), rest.join(" ")))
}

fn age_on(birth_date: &str, reference: &str) -> Result<u8, String> {
    let birth_year = birth_date
        .get(0..4)
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or_else(|| format!("invalid birth date `{birth_date}`"))?;
    let birth_month = birth_date
        .get(5..7)
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or_else(|| format!("invalid birth date `{birth_date}`"))?;
    let birth_day = birth_date
        .get(8..10)
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or_else(|| format!("invalid birth date `{birth_date}`"))?;
    let reference_year = reference
        .get(0..4)
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or_else(|| format!("invalid reference date `{reference}`"))?;

    let mut age = reference_year.saturating_sub(birth_year);
    if (birth_month, birth_day) > (1, 1) {
        age = age.saturating_sub(1);
    }

    u8::try_from(age).map_err(|_| format!("age {age} does not fit in a byte"))
}

fn estimate_ability(hash: u64, position: Position, age: u8, reputation: u8) -> (u8, u8) {
    let noise = i32::try_from(hash % 15).unwrap_or(0);
    let age_adjustment = match age {
        0..=21 => -4,
        22..=29 => 0,
        30..=33 => -2,
        _ => -6,
    };
    let position_adjustment = match position {
        Position::Gk => 2,
        Position::St => 1,
        _ => 0,
    };
    let club_adjustment = (i32::from(reputation) - 65) / 4;
    let ability = to_score(56 + noise + age_adjustment + position_adjustment + club_adjustment);

    let growth = match age {
        0..=21 => 10 + i32::try_from(hash % 12).unwrap_or(0),
        22..=25 => 5 + i32::try_from(hash % 8).unwrap_or(0),
        26..=29 => i32::try_from(hash % 4).unwrap_or(0),
        _ => 0,
    };
    let potential = to_score(i32::from(ability) + growth).max(ability);

    (ability, potential)
}

fn to_score(value: i32) -> u8 {
    u8::try_from(value.clamp(1, 99)).unwrap_or(99)
}

fn resolve_height(entity: &WikidataEntity, hash: u64) -> (u8, &'static str) {
    for quantity in entity.claim_quantities("P2048") {
        let centimetres = match quantity.unit {
            Some("Q174728") => quantity.amount,
            Some("Q11573") => quantity.amount * 100.0,
            Some(_) => {
                if (1.4..=2.3).contains(&quantity.amount) {
                    quantity.amount * 100.0
                } else {
                    quantity.amount
                }
            }
            None => quantity.amount,
        };

        if (140.0..=230.0).contains(&centimetres) {
            return (
                centimetres.round().clamp(140.0, 220.0) as u8,
                "height from Wikidata",
            );
        }
    }

    let estimated = 170 + u8::try_from(hash % 20).unwrap_or(0);
    (estimated, "height estimated")
}

fn estimate_foot(hash: u64) -> Foot {
    match hash % 10 {
        0..=6 => Foot::Right,
        7..=8 => Foot::Left,
        _ => Foot::Both,
    }
}

fn squad_role(ability: u8, reputation: u8) -> SquadRole {
    let delta = i32::from(ability) - i32::from(reputation);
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

fn club_reputation(matches: usize, points: usize, hash: u64) -> (u8, Method, Confidence) {
    let jitter = i32::try_from(hash % 5).unwrap_or(0) - 2;

    if matches >= 3 {
        let points_per_match = points as f64 / matches as f64;
        let reputation = (52.0 + points_per_match * 12.0 + f64::from(jitter)).clamp(50.0, 90.0);
        let confidence = if matches >= 5 {
            Confidence::High
        } else {
            Confidence::Medium
        };
        (
            reputation.round().clamp(50.0, 90.0) as u8,
            Method::Derived,
            confidence,
        )
    } else {
        let reputation = 58 + i32::try_from(hash % 15).unwrap_or(0);
        (to_score(reputation), Method::Estimated, Confidence::Low)
    }
}

fn competition_definition(id: &str, name: &str, kind: CompetitionKind) -> CompetitionDefinition {
    let phase_id = PhaseId::new("regular");
    let (phase_kind, format) = match kind {
        CompetitionKind::League => (
            PhaseKind::League,
            PhaseFormat::League {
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
        ),
        CompetitionKind::Cup => (
            PhaseKind::Knockout,
            PhaseFormat::Knockout {
                legs: Legs::Single,
                aggregate: Aggregate::None,
                away_goals: false,
                extra_time: true,
                penalties: true,
                seeding: Seeding::Standard,
            },
        ),
    };

    CompetitionDefinition {
        id: CompetitionId::new(id),
        name: name.to_owned(),
        version: 1,
        phases: vec![PhaseDefinition {
            id: phase_id,
            name: "Temporada regular".to_owned(),
            kind: phase_kind,
            entrants: EntrantSource::AllTeams,
            format,
            qualification: Vec::new(),
        }],
    }
}

fn provenance(
    source_id: &str,
    method: Method,
    confidence: Confidence,
    updated_at: Option<String>,
    evidence: String,
) -> Provenance {
    Provenance {
        source_id: source_id.to_owned(),
        method,
        confidence,
        updated_at,
        evidence: Some(evidence),
    }
}

fn invalid(source: &'static str, reason: impl Into<String>) -> CatalogError {
    CatalogError::InvalidSource {
        adapter: source,
        path: PathBuf::from("<sources>"),
        reason: reason.into(),
    }
}

fn validate_integrity(pack: &DataPack) -> Result<(), CatalogError> {
    let mut ids = HashSet::new();

    for id in pack
        .nations
        .iter()
        .map(|row| row.id.as_str())
        .chain(pack.competitions.iter().map(|row| row.id.as_str()))
        .chain(pack.clubs.iter().map(|row| row.id.as_str()))
        .chain(pack.teams.iter().map(|row| row.id.as_str()))
        .chain(pack.people.iter().map(|row| row.id.as_str()))
        .chain(pack.contracts.iter().map(|row| row.id.as_str()))
        .chain(pack.ratings.iter().map(|row| row.id.as_str()))
    {
        if !ids.insert(id) {
            return Err(CatalogError::InvalidPack {
                reason: format!("duplicate row id `{id}`"),
            });
        }
    }

    let nation_ids: HashSet<&str> = pack.nations.iter().map(|row| row.id.as_str()).collect();
    let competition_ids: HashSet<&str> = pack
        .competitions
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    let club_ids: HashSet<&str> = pack.clubs.iter().map(|row| row.id.as_str()).collect();
    let team_ids: HashSet<&str> = pack.teams.iter().map(|row| row.id.as_str()).collect();
    let people: HashMap<&str, &Person> = pack
        .people
        .iter()
        .map(|person| (person.id.as_str(), person))
        .collect();

    for club in &pack.clubs {
        if !nation_ids.contains(club.nation_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("club `{}` references an unknown nation", club.id),
            });
        }
    }

    for team in &pack.teams {
        if !club_ids.contains(team.club_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("team `{}` references an unknown club", team.id),
            });
        }
        if team.competition_ids.is_empty() {
            return Err(CatalogError::InvalidPack {
                reason: format!("team `{}` has no competitions", team.id),
            });
        }
        for competition_id in &team.competition_ids {
            if !competition_ids.contains(competition_id.as_str()) {
                return Err(CatalogError::InvalidPack {
                    reason: format!("team `{}` references an unknown competition", team.id),
                });
            }
        }
    }

    for person in &pack.people {
        if !nation_ids.contains(person.nation_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("person `{}` references an unknown nation", person.id),
            });
        }
        if person.potential < person.ability {
            return Err(CatalogError::InvalidPack {
                reason: format!("person `{}` has potential below ability", person.id),
            });
        }
    }

    for contract in &pack.contracts {
        if !people.contains_key(contract.person_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("contract `{}` references an unknown person", contract.id),
            });
        }
        if !club_ids.contains(contract.club_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("contract `{}` references an unknown club", contract.id),
            });
        }
        if !team_ids.contains(contract.team_id.as_str()) {
            return Err(CatalogError::InvalidPack {
                reason: format!("contract `{}` references an unknown team", contract.id),
            });
        }
    }

    for rating in &pack.ratings {
        let Some(person) = people.get(rating.person_id.as_str()) else {
            return Err(CatalogError::InvalidPack {
                reason: format!("rating `{}` references an unknown person", rating.id),
            });
        };
        if rating.ability != person.ability || rating.potential != person.potential {
            return Err(CatalogError::InvalidPack {
                reason: format!("rating `{}` disagrees with its person scores", rating.id),
            });
        }
    }

    Ok(())
}

/// Minimal nation mapping used to turn a Wikidata country QID into our codes.
struct NationSpec {
    name: &'static str,
    code: &'static str,
    confederation: &'static str,
}

fn nation_spec(qid: &str) -> Option<NationSpec> {
    let spec = match qid {
        "Q96" => NationSpec {
            name: "México",
            code: "MEX",
            confederation: "CONCACAF",
        },
        "Q30" => NationSpec {
            name: "Estados Unidos",
            code: "USA",
            confederation: "CONCACAF",
        },
        "Q16" => NationSpec {
            name: "Canadá",
            code: "CAN",
            confederation: "CONCACAF",
        },
        "Q800" => NationSpec {
            name: "Costa Rica",
            code: "CRC",
            confederation: "CONCACAF",
        },
        "Q142" => NationSpec {
            name: "Francia",
            code: "FRA",
            confederation: "UEFA",
        },
        "Q29" => NationSpec {
            name: "España",
            code: "ESP",
            confederation: "UEFA",
        },
        "Q183" => NationSpec {
            name: "Alemania",
            code: "GER",
            confederation: "UEFA",
        },
        "Q38" => NationSpec {
            name: "Italia",
            code: "ITA",
            confederation: "UEFA",
        },
        "Q145" => NationSpec {
            name: "Reino Unido",
            code: "GBR",
            confederation: "UEFA",
        },
        "Q55" => NationSpec {
            name: "Países Bajos",
            code: "NED",
            confederation: "UEFA",
        },
        "Q45" => NationSpec {
            name: "Portugal",
            code: "POR",
            confederation: "UEFA",
        },
        "Q31" => NationSpec {
            name: "Bélgica",
            code: "BEL",
            confederation: "UEFA",
        },
        "Q39" => NationSpec {
            name: "Suiza",
            code: "SUI",
            confederation: "UEFA",
        },
        "Q40" => NationSpec {
            name: "Austria",
            code: "AUT",
            confederation: "UEFA",
        },
        "Q34" => NationSpec {
            name: "Suecia",
            code: "SWE",
            confederation: "UEFA",
        },
        "Q35" => NationSpec {
            name: "Dinamarca",
            code: "DEN",
            confederation: "UEFA",
        },
        "Q20" => NationSpec {
            name: "Noruega",
            code: "NOR",
            confederation: "UEFA",
        },
        "Q33" => NationSpec {
            name: "Finlandia",
            code: "FIN",
            confederation: "UEFA",
        },
        "Q36" => NationSpec {
            name: "Polonia",
            code: "POL",
            confederation: "UEFA",
        },
        "Q41" => NationSpec {
            name: "Grecia",
            code: "GRE",
            confederation: "UEFA",
        },
        "Q43" => NationSpec {
            name: "Turquía",
            code: "TUR",
            confederation: "UEFA",
        },
        "Q212" => NationSpec {
            name: "Ucrania",
            code: "UKR",
            confederation: "UEFA",
        },
        "Q159" => NationSpec {
            name: "Rusia",
            code: "RUS",
            confederation: "UEFA",
        },
        "Q414" => NationSpec {
            name: "Argentina",
            code: "ARG",
            confederation: "CONMEBOL",
        },
        "Q155" => NationSpec {
            name: "Brasil",
            code: "BRA",
            confederation: "CONMEBOL",
        },
        "Q77" => NationSpec {
            name: "Uruguay",
            code: "URU",
            confederation: "CONMEBOL",
        },
        "Q739" => NationSpec {
            name: "Colombia",
            code: "COL",
            confederation: "CONMEBOL",
        },
        "Q298" => NationSpec {
            name: "Chile",
            code: "CHI",
            confederation: "CONMEBOL",
        },
        "Q717" => NationSpec {
            name: "Venezuela",
            code: "VEN",
            confederation: "CONMEBOL",
        },
        "Q736" => NationSpec {
            name: "Ecuador",
            code: "ECU",
            confederation: "CONMEBOL",
        },
        "Q733" => NationSpec {
            name: "Paraguay",
            code: "PAR",
            confederation: "CONMEBOL",
        },
        "Q419" => NationSpec {
            name: "Perú",
            code: "PER",
            confederation: "CONMEBOL",
        },
        "Q750" => NationSpec {
            name: "Bolivia",
            code: "BOL",
            confederation: "CONMEBOL",
        },
        _ => return None,
    };

    Some(spec)
}
