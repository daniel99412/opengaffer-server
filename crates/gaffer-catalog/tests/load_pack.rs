//! Loader tests against the real `catalog/seed/` pack and round trips.

use std::fs;
use std::path::PathBuf;

use gaffer_catalog::{AgeGroup, CatalogError, build_demo_pack, load_data_pack, write_demo_pack};
use gaffer_rules::PhaseFormat;

/// Path to the committed data pack, resolved from the crate root.
fn real_pack_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog/seed")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("gaffer-catalog-load-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn loads_the_real_catalog_seed() {
    let pack = load_data_pack(real_pack_dir()).expect("the committed pack loads");

    assert_eq!(pack.manifest.counts.clubs, pack.clubs.len());
    assert_eq!(pack.manifest.counts.people, pack.people.len());
    assert_eq!(pack.manifest.checksum, pack.compute_checksum());

    let liga = pack
        .competitions
        .iter()
        .find(|competition| competition.slug == "liga_mx")
        .expect("the pack ships Liga MX");
    liga.definition
        .validate()
        .expect("the Liga MX rules are valid");

    let tier_one: Vec<&gaffer_catalog::Club> =
        pack.clubs.iter().filter(|club| club.tier == 1).collect();
    assert_eq!(tier_one.len(), 18, "the pack has 18 tier-1 clubs");

    let senior_teams: Vec<&gaffer_catalog::Team> = pack
        .teams
        .iter()
        .filter(|team| {
            team.age_group == AgeGroup::Senior && team.competition_ids.contains(&liga.id)
        })
        .collect();
    assert_eq!(senior_teams.len(), 18, "one Liga MX senior team per club");

    for team in &senior_teams {
        let squad = pack
            .contracts
            .iter()
            .filter(|contract| contract.team_id == team.id)
            .count();
        assert_eq!(squad, 20, "senior squads are 20 deep");
    }

    let regular = liga
        .definition
        .phases
        .iter()
        .find(|phase| phase.id.as_str() == "regular")
        .expect("Liga MX has a regular phase");
    assert!(
        matches!(regular.format, PhaseFormat::League { .. }),
        "the regular phase is a league"
    );
}

#[test]
fn written_pack_round_trips_through_the_loader() {
    let pack = build_demo_pack(42);
    let dir = temp_dir("round-trip");

    write_demo_pack(&pack, &dir).expect("writes the pack");
    let loaded = load_data_pack(&dir).expect("loads the written pack");

    assert_eq!(loaded, pack);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_directory_is_catalog_missing() {
    let dir = temp_dir("missing");
    let error = load_data_pack(&dir).expect_err("a missing directory cannot load");
    assert!(matches!(error, CatalogError::MissingFile { .. }));
}

#[test]
fn malformed_manifest_is_catalog_invalid() {
    let dir = temp_dir("malformed");
    fs::create_dir_all(&dir).expect("creates the temp directory");
    fs::write(dir.join("manifest.json"), "{ not json").expect("writes the bad manifest");

    let error = load_data_pack(&dir).expect_err("bad JSON cannot load");
    assert!(matches!(error, CatalogError::InvalidPack { .. }));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn edited_pack_is_catalog_invalid() {
    let pack = build_demo_pack(42);
    let dir = temp_dir("checksum");

    write_demo_pack(&pack, &dir).expect("writes the pack");

    // Keep the row count but change the content, so only the checksum detects it.
    let path = dir.join("clubs.json");
    let mut clubs: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(&path).expect("reads clubs"))
            .expect("parses clubs");
    clubs[0]["name"] = serde_json::json!("Club editado a mano");
    fs::write(
        &path,
        serde_json::to_string(&clubs).expect("serialises clubs"),
    )
    .expect("writes clubs");

    let error = load_data_pack(&dir).expect_err("an edited pack cannot load");
    match error {
        CatalogError::InvalidPack { reason } => {
            assert!(reason.contains("checksum"), "unexpected reason: {reason}");
        }
        other => panic!("expected InvalidPack, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}
