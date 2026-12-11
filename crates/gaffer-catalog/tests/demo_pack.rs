//! End-to-end tests for the deterministic demo data pack.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use gaffer_catalog::{AgeGroup, DataPack, Manifest, build_demo_pack, write_demo_pack};
use gaffer_rules::{CompetitionDefinition, Legs, PhaseFormat};
use serde::Serialize;
use serde::de::DeserializeOwned;

const SEED: u64 = 42;

fn liga(pack: &DataPack) -> &gaffer_catalog::Competition {
    pack.competitions
        .iter()
        .find(|competition| competition.slug == "liga_mx")
        .expect("the pack ships Liga MX")
}

fn copa(pack: &DataPack) -> &gaffer_catalog::Competition {
    pack.competitions
        .iter()
        .find(|competition| competition.slug == "copa_mx")
        .expect("the pack ships Copa MX")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gaffer-catalog-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn round_trip<T>(value: &[T])
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).expect("serialises");
    let decoded: Vec<T> = serde_json::from_str(&json).expect("deserialises");
    assert_eq!(value, decoded.as_slice());
}

#[test]
fn same_seed_is_deterministic() {
    let first = build_demo_pack(SEED);
    let second = build_demo_pack(SEED);

    assert_eq!(first, second);
    assert_eq!(first.manifest.checksum, second.manifest.checksum);
    assert_eq!(
        serde_json::to_string(&first.manifest).expect("serialises"),
        serde_json::to_string(&second.manifest).expect("serialises"),
    );
}

#[test]
fn different_seed_changes_data() {
    let a = build_demo_pack(SEED);
    let b = build_demo_pack(SEED + 1);

    assert_ne!(a.manifest.checksum, b.manifest.checksum);
    assert_ne!(a.people, b.people);
    assert_ne!(
        a.people
            .iter()
            .map(|person| person.ability)
            .collect::<Vec<_>>(),
        b.people
            .iter()
            .map(|person| person.ability)
            .collect::<Vec<_>>(),
    );
}

#[test]
fn counts_match_the_design() {
    let pack = build_demo_pack(SEED);
    let liga = liga(&pack);
    let copa = copa(&pack);
    let counts = pack.manifest.counts;

    assert_eq!(counts.nations, 1);
    assert_eq!(counts.competitions, 2);
    assert_eq!(counts.clubs, 32);
    assert_eq!(counts.teams, 68);
    assert_eq!(counts.people, 1_288);
    assert_eq!(counts.contracts, 1_288);
    assert_eq!(counts.ratings, 1_288);

    assert_eq!(pack.nations[0].code, "MEX");

    let liga_senior_clubs: HashSet<&str> = pack
        .teams
        .iter()
        .filter(|team| {
            team.age_group == AgeGroup::Senior && team.competition_ids.contains(&liga.id)
        })
        .map(|team| team.club_id.as_str())
        .collect();
    assert_eq!(liga_senior_clubs.len(), 18, "Liga MX runs 18 clubs");

    let copa_senior_teams = pack
        .teams
        .iter()
        .filter(|team| {
            team.age_group == AgeGroup::Senior && team.competition_ids.contains(&copa.id)
        })
        .count();
    assert_eq!(copa_senior_teams, 32, "Copa MX fields 32 clubs");

    let u21_teams = pack
        .teams
        .iter()
        .filter(|team| team.age_group == AgeGroup::U21 && team.competition_ids.contains(&liga.id))
        .count();
    let u19_teams = pack
        .teams
        .iter()
        .filter(|team| team.age_group == AgeGroup::U19 && team.competition_ids.contains(&liga.id))
        .count();
    assert_eq!(u21_teams, 18, "one Sub-21 mirror per Liga MX club");
    assert_eq!(u19_teams, 18, "one Sub-19 mirror per Liga MX club");

    for team in &pack.teams {
        let squad = pack
            .contracts
            .iter()
            .filter(|contract| contract.team_id == team.id)
            .count();
        let expected = match team.age_group {
            AgeGroup::Senior => 20,
            AgeGroup::U21 | AgeGroup::U19 => 18,
        };
        assert_eq!(
            squad, expected,
            "team `{}` has the wrong squad size",
            team.name
        );
    }
}

#[test]
fn wage_budgets_cover_the_senior_squads() {
    let pack = build_demo_pack(SEED);
    let senior_teams: HashMap<&str, &str> = pack
        .teams
        .iter()
        .filter(|team| team.age_group == AgeGroup::Senior)
        .map(|team| (team.id.as_str(), team.club_id.as_str()))
        .collect();

    let mut bills: HashMap<&str, u64> = HashMap::new();
    for contract in &pack.contracts {
        if let Some(club_id) = senior_teams.get(contract.team_id.as_str()) {
            *bills.entry(club_id).or_default() += contract.wage;
        }
    }

    assert_eq!(
        bills.len(),
        pack.clubs.len(),
        "every club has a senior squad"
    );
    for club in &pack.clubs {
        let bill = bills.get(club.id.as_str()).copied().unwrap_or(0);
        assert!(bill > 0, "club `{}` ships no senior wages", club.id);
        assert!(
            club.wage_budget * 100 >= bill * 120,
            "club `{}` ceiling {} does not cover 1.2x the senior bill {bill}",
            club.id,
            club.wage_budget
        );
        assert_eq!(
            club.wage_budget,
            bill * 125 / 100,
            "club `{}` ceiling is not derived from its senior bill",
            club.id
        );
    }
}

#[test]
fn identifiers_are_unique_ulids() {
    let pack = build_demo_pack(SEED);
    let mut seen = HashSet::new();

    let mut insert = |id: &str| {
        assert_eq!(id.len(), 26, "`{id}` is not a 26-character ULID");
        assert!(
            ulid::Ulid::from_string(id).is_ok(),
            "`{id}` is not a valid ULID"
        );
        assert!(seen.insert(id.to_owned()), "duplicate id `{id}`");
    };

    for nation in &pack.nations {
        insert(&nation.id);
    }
    for competition in &pack.competitions {
        insert(&competition.id);
    }
    for club in &pack.clubs {
        insert(&club.id);
    }
    for team in &pack.teams {
        insert(&team.id);
    }
    for person in &pack.people {
        insert(&person.id);
    }
    for contract in &pack.contracts {
        insert(&contract.id);
    }
    for rating in &pack.ratings {
        insert(&rating.id);
    }

    assert_eq!(seen.len(), 1 + 2 + 32 + 68 + 1_288 + 1_288 + 1_288);
}

#[test]
fn players_and_ratings_keep_their_invariants() {
    let pack = build_demo_pack(SEED);
    let nation_id = &pack.nations[0].id;

    for person in &pack.people {
        assert!(
            (45..=90).contains(&person.ability),
            "ability {} outside 45..=90",
            person.ability
        );
        assert!(
            person.potential >= person.ability,
            "potential below ability for {}",
            person.id
        );
        assert!(person.potential <= 99);
        assert_eq!(&person.nation_id, nation_id);
        assert_eq!(person.birth_date.len(), 10, "birth date is not YYYY-MM-DD");
    }

    let people: HashMap<&str, &gaffer_catalog::Person> = pack
        .people
        .iter()
        .map(|person| (person.id.as_str(), person))
        .collect();

    let contracted: HashSet<&str> = pack
        .contracts
        .iter()
        .map(|contract| contract.person_id.as_str())
        .collect();
    assert_eq!(contracted.len(), pack.people.len());

    for rating in &pack.ratings {
        let person = people
            .get(rating.person_id.as_str())
            .expect("every rating points at a seeded person");
        assert_eq!(rating.ability, person.ability);
        assert_eq!(rating.potential, person.potential);
    }
}

#[test]
fn rule_sets_validate_with_gaffer_rules() {
    let pack = build_demo_pack(SEED);
    pack.validate_rules().expect("generated rules are valid");

    assert_eq!(liga(&pack).definition.phases.len(), 2);
    assert!(matches!(
        liga(&pack).definition.phases[0].format,
        PhaseFormat::League { .. }
    ));
    assert!(matches!(
        liga(&pack).definition.phases[1].format,
        PhaseFormat::Knockout {
            legs: Legs::Double,
            ..
        }
    ));

    assert_eq!(copa(&pack).definition.phases.len(), 2);
    match &copa(&pack).definition.phases[0].format {
        PhaseFormat::Groups {
            groups,
            teams_per_group,
            ..
        } => {
            assert_eq!(*groups, 8);
            assert_eq!(*teams_per_group, 4);
        }
        other => panic!("expected a group stage, got {other:?}"),
    }
    assert!(matches!(
        copa(&pack).definition.phases[1].format,
        PhaseFormat::Knockout {
            legs: Legs::Single,
            ..
        }
    ));
}

#[test]
fn checksum_is_stable_and_matches_the_manifest() {
    let pack = build_demo_pack(SEED);
    let checksum = pack.compute_checksum();

    assert_eq!(checksum, pack.manifest.checksum);
    assert!(checksum.starts_with("sha256:"));
    assert_eq!(checksum.len(), "sha256:".len() + 64);
    assert_eq!(checksum, build_demo_pack(SEED).compute_checksum());
    assert_ne!(checksum, build_demo_pack(SEED + 1).compute_checksum());
}

#[test]
fn json_round_trips_for_every_entity() {
    let pack = build_demo_pack(SEED);

    round_trip(&pack.nations);
    round_trip(&pack.competitions);
    round_trip(&pack.clubs);
    round_trip(&pack.teams);
    round_trip(&pack.people);
    round_trip(&pack.contracts);
    round_trip(&pack.ratings);

    let manifest = serde_json::to_string(&pack.manifest).expect("serialises");
    let decoded: Manifest = serde_json::from_str(&manifest).expect("deserialises");
    assert_eq!(decoded, pack.manifest);
}

#[test]
fn writer_emits_the_full_layout() {
    let pack = build_demo_pack(SEED);
    let dir = temp_dir("writer");

    write_demo_pack(&pack, &dir).expect("writes the pack");

    for file in [
        "manifest.json",
        "nations.json",
        "competitions.json",
        "clubs.json",
        "teams.json",
        "people.json",
        "contracts.json",
        "ratings.json",
        "rules/liga_mx.json",
        "rules/copa_mx.json",
    ] {
        assert!(dir.join(file).is_file(), "missing `{file}`");
    }

    let manifest: Manifest = serde_json::from_str(
        &fs::read_to_string(dir.join("manifest.json")).expect("reads manifest"),
    )
    .expect("parses manifest");
    assert_eq!(manifest.counts, pack.manifest.counts);
    assert_eq!(manifest.checksum, pack.manifest.checksum);

    let people: Vec<gaffer_catalog::Person> =
        serde_json::from_str(&fs::read_to_string(dir.join("people.json")).expect("reads people"))
            .expect("parses people");
    assert_eq!(people, pack.people);

    for (file, definition) in [
        ("rules/liga_mx.json", &liga(&pack).definition),
        ("rules/copa_mx.json", &copa(&pack).definition),
    ] {
        let stored: CompetitionDefinition =
            serde_json::from_str(&fs::read_to_string(dir.join(file)).expect("reads rule file"))
                .expect("parses rule file");
        assert_eq!(&stored, definition);
        stored.validate().expect("stored rules are valid");
    }

    let _ = fs::remove_dir_all(&dir);
}
