//! End-to-end tests for the real-data pipeline and its CLI.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use gaffer_catalog::{
    AgeGroup, CatalogError, Confidence, DataPack, Method, Position, Source, build_real_pack,
    load_data_pack, load_real_sources, write_data_pack,
};

const SEED: u64 = 42;

fn sample_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog/sources/sample")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("gaffer-catalog-real-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn build_pack() -> DataPack {
    let sources = load_real_sources(sample_dir()).expect("the sample sources load");
    build_real_pack(&sources, SEED).expect("the sample sources normalize")
}

fn write_modified_wikidata(dir: &Path, mutate: impl FnOnce(&mut serde_json::Value)) {
    let text = fs::read_to_string(sample_dir().join("wikidata.json")).expect("reads wikidata");
    let mut fixture: serde_json::Value =
        serde_json::from_str(&text).expect("parses the wikidata fixture");
    mutate(&mut fixture);
    fs::write(
        dir.join("wikidata.json"),
        serde_json::to_string(&fixture).expect("serialises wikidata"),
    )
    .expect("writes wikidata");
    fs::copy(
        sample_dir().join("openfootball.json"),
        dir.join("openfootball.json"),
    )
    .expect("copies openfootball");
}

fn entity_mut<'a>(fixture: &'a mut serde_json::Value, qid: &str) -> &'a mut serde_json::Value {
    fixture["entities"]
        .as_array_mut()
        .expect("entities is an array")
        .iter_mut()
        .find(|entity| entity["id"] == qid)
        .expect("the entity exists")
}

#[test]
fn wage_budgets_cover_the_senior_squads() {
    let pack = build_pack();

    let mut bills: HashMap<&str, u64> = HashMap::new();
    for contract in &pack.contracts {
        *bills.entry(contract.club_id.as_str()).or_default() += contract.wage;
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
fn normalizes_counts_and_references() {
    let pack = build_pack();
    let counts = pack.manifest.counts;

    assert_eq!(counts.nations, 4);
    assert_eq!(counts.competitions, 1);
    assert_eq!(counts.clubs, 6);
    assert_eq!(counts.teams, 6);
    assert_eq!(counts.people, 10);
    assert_eq!(counts.contracts, 10);
    assert_eq!(counts.ratings, 10);

    assert_eq!(pack.manifest.name, "opengaffer-real-liga_mx");
    assert_eq!(pack.manifest.seed, SEED);

    let codes: HashSet<&str> = pack
        .nations
        .iter()
        .map(|nation| nation.code.as_str())
        .collect();
    assert_eq!(codes, HashSet::from(["ARG", "ESP", "FRA", "MEX"]));
    let mexico = pack
        .nations
        .iter()
        .find(|nation| nation.code == "MEX")
        .expect("Mexico is present");
    assert_eq!(mexico.name, "México");
    assert_eq!(mexico.confederation, "CONCACAF");

    let liga = &pack.competitions[0];
    assert_eq!(liga.slug, "liga_mx");
    assert_eq!(liga.tier, 1);
    liga.definition
        .validate()
        .expect("the league rules are valid");

    let club_ids: HashSet<&str> = pack.clubs.iter().map(|club| club.id.as_str()).collect();
    let nation_ids: HashSet<&str> = pack
        .nations
        .iter()
        .map(|nation| nation.id.as_str())
        .collect();
    let competition_ids: HashSet<&str> = pack
        .competitions
        .iter()
        .map(|competition| competition.id.as_str())
        .collect();
    let team_ids: HashSet<&str> = pack.teams.iter().map(|team| team.id.as_str()).collect();
    let people: HashMap<&str, &gaffer_catalog::Person> = pack
        .people
        .iter()
        .map(|person| (person.id.as_str(), person))
        .collect();

    for club in &pack.clubs {
        assert!(nation_ids.contains(club.nation_id.as_str()));
        assert!((50..=90).contains(&club.reputation));
        assert!(!club.city.trim().is_empty());
        assert_eq!(club.source, Source::Open);
    }

    for team in &pack.teams {
        assert!(club_ids.contains(team.club_id.as_str()));
        assert_eq!(team.age_group, AgeGroup::Senior);
        assert_eq!(team.competition_ids, vec![liga.id.clone()]);
    }

    for contract in &pack.contracts {
        assert!(people.contains_key(contract.person_id.as_str()));
        assert!(club_ids.contains(contract.club_id.as_str()));
        assert!(team_ids.contains(contract.team_id.as_str()));
        assert!(contract.end_date > contract.start_date);
    }

    for rating in &pack.ratings {
        let person = people
            .get(rating.person_id.as_str())
            .expect("every rating points at an imported person");
        assert_eq!(rating.ability, person.ability);
        assert_eq!(rating.potential, person.potential);
        assert_eq!(rating.model, gaffer_catalog::REAL_RATING_MODEL);
    }

    assert!(competition_ids.contains(liga.id.as_str()));
}

#[test]
fn normalizes_names_positions_nationalities_and_heights() {
    let pack = build_pack();
    let by_name = |first: &str, last: &str| {
        pack.people
            .iter()
            .find(|person| person.first_name == first && person.last_name == last)
            .unwrap_or_else(|| panic!("missing {first} {last}"))
    };

    let ochoa = by_name("Guillermo", "Ochoa");
    assert_eq!(ochoa.position, Position::Gk);
    assert_eq!(ochoa.birth_date, "1985-07-13");
    assert_eq!(ochoa.height_cm, 183);
    assert_eq!(ochoa.nation_id, nation_id(&pack, "MEX"));

    let gignac = by_name("André-Pierre", "Gignac");
    assert_eq!(gignac.position, Position::St);
    assert_eq!(gignac.birth_date, "1985-12-05");
    assert_eq!(gignac.nation_id, nation_id(&pack, "FRA"));

    let freire = by_name("Nicolás", "Freire");
    assert_eq!(freire.position, Position::Cb);
    assert_eq!(freire.nation_id, nation_id(&pack, "ARG"));

    let gallardo = by_name("Jesús", "Daniel Gallardo Vasconcelos");
    assert_eq!(gallardo.position, Position::Lw);

    // Height is stored in metres on Wikidata for this player.
    let charly = by_name("Charly", "Rodríguez");
    assert_eq!(charly.height_cm, 171);

    for person in &pack.people {
        assert!(person.potential >= person.ability);
        assert!((45..=99).contains(&person.ability));
    }
}

#[test]
fn every_row_keeps_full_provenance() {
    let pack = build_pack();

    let rows: Vec<(&str, Option<&gaffer_catalog::Provenance>)> = pack
        .nations
        .iter()
        .map(|row| ("nation", row.provenance.as_ref()))
        .chain(
            pack.competitions
                .iter()
                .map(|row| ("competition", row.provenance.as_ref())),
        )
        .chain(
            pack.clubs
                .iter()
                .map(|row| ("club", row.provenance.as_ref())),
        )
        .chain(
            pack.teams
                .iter()
                .map(|row| ("team", row.provenance.as_ref())),
        )
        .chain(
            pack.people
                .iter()
                .map(|row| ("person", row.provenance.as_ref())),
        )
        .chain(
            pack.contracts
                .iter()
                .map(|row| ("contract", row.provenance.as_ref())),
        )
        .chain(
            pack.ratings
                .iter()
                .map(|row| ("rating", row.provenance.as_ref())),
        )
        .collect();

    assert!(!rows.is_empty());
    for (kind, provenance) in rows {
        let provenance = provenance.unwrap_or_else(|| panic!("{kind} row lost its provenance"));
        assert!(
            !provenance.source_id.is_empty(),
            "{kind} source id is empty"
        );
        assert!(
            provenance
                .evidence
                .as_deref()
                .is_some_and(|value| !value.is_empty()),
            "{kind} evidence is empty"
        );
    }

    for club in &pack.clubs {
        let provenance = club.provenance.as_ref().expect("club provenance");
        assert_eq!(provenance.source_id, "openfootball+wikidata");
        assert_eq!(provenance.method, Method::Derived);
        assert!(provenance.updated_at.is_some());
    }

    for person in &pack.people {
        let provenance = person.provenance.as_ref().expect("person provenance");
        assert_eq!(provenance.source_id, "wikidata");
        assert!(provenance.updated_at.is_some());
    }

    for rating in &pack.ratings {
        let provenance = rating.provenance.as_ref().expect("rating provenance");
        assert_eq!(provenance.source_id, "opengaffer-catalog");
        assert_eq!(provenance.method, Method::Estimated);
        assert_eq!(provenance.confidence, Confidence::Medium);
    }

    assert_eq!(pack.manifest.sources.len(), 2);
    for source in &pack.manifest.sources {
        assert!(
            source.retrieved_at.is_some(),
            "{} lost its snapshot date",
            source.name
        );
    }
}

#[test]
fn pack_validates_and_checksum_is_stable() {
    let first = build_pack();
    let second = build_pack();

    assert_eq!(first, second);
    assert_eq!(first.manifest.checksum, second.manifest.checksum);
    assert_eq!(first.manifest.checksum, first.compute_checksum());
    assert!(first.manifest.checksum.starts_with("sha256:"));
    first.validate().expect("the real pack validates");

    let sources = load_real_sources(sample_dir()).expect("the sample sources load");
    let other = build_real_pack(&sources, SEED + 1).expect("a different seed builds");
    assert_ne!(other.manifest.checksum, first.manifest.checksum);
    assert_eq!(other.manifest.counts, first.manifest.counts);
}

#[test]
fn written_pack_round_trips_through_the_loader() {
    let pack = build_pack();
    let dir = temp_dir("round-trip");

    write_data_pack(&pack, &dir).expect("writes the pack");
    let loaded = load_data_pack(&dir).expect("loads the written pack");

    assert_eq!(loaded, pack);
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
    ] {
        assert!(dir.join(file).is_file(), "missing `{file}`");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_writes_a_valid_pack() {
    let dir = temp_dir("cli");

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_build-real-pack"))
        .arg("--source")
        .arg(sample_dir())
        .arg("--out")
        .arg(&dir)
        .status()
        .expect("runs the build-real-pack binary");

    assert!(status.success(), "CLI exited with {status}");
    let pack = load_data_pack(&dir).expect("the CLI output loads and validates");
    assert_eq!(pack.manifest.counts.people, 10);
    assert_eq!(pack.manifest.counts.clubs, 6);
    assert!(dir.join("manifest.json").is_file());
    assert!(dir.join("people.json").is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_date_of_birth_is_an_invalid_source() {
    let dir = temp_dir("no-dob");
    fs::create_dir_all(&dir).expect("creates the temp directory");
    write_modified_wikidata(&dir, |fixture| {
        let entity = entity_mut(fixture, "Q215522");
        entity["claims"]
            .as_object_mut()
            .expect("claims is an object")
            .remove("P569");
    });

    let sources = load_real_sources(&dir).expect("the fixture still parses");
    let error = build_real_pack(&sources, SEED).expect_err("a person without DOB cannot build");
    match error {
        CatalogError::InvalidSource {
            adapter, reason, ..
        } => {
            assert_eq!(adapter, "wikidata");
            assert!(
                reason.contains("date of birth"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected InvalidSource, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unsupported_nation_is_an_invalid_source() {
    let dir = temp_dir("unknown-nation");
    fs::create_dir_all(&dir).expect("creates the temp directory");
    write_modified_wikidata(&dir, |fixture| {
        let entity = entity_mut(fixture, "Q215522");
        entity["claims"]["P27"][0]["mainsnak"]["datavalue"]["value"]["id"] =
            serde_json::json!("Q999999");
    });

    let sources = load_real_sources(&dir).expect("the fixture still parses");
    let error = build_real_pack(&sources, SEED).expect_err("an unmapped nation cannot build");
    match error {
        CatalogError::InvalidSource {
            adapter, reason, ..
        } => {
            assert_eq!(adapter, "wikidata");
            assert!(reason.contains("mapping"), "unexpected reason: {reason}");
        }
        other => panic!("expected InvalidSource, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}

fn nation_id(pack: &DataPack, code: &str) -> String {
    pack.nations
        .iter()
        .find(|nation| nation.code == code)
        .unwrap_or_else(|| panic!("missing nation {code}"))
        .id
        .clone()
}
