//! Adapter tests against the committed sample fixtures.

use std::fs;
use std::path::{Path, PathBuf};

use gaffer_catalog::{CatalogError, load_real_sources};

fn sample_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog/sources/sample")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gaffer-catalog-sources-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("creates the temp directory");
    dir
}

fn copy_file(from: &Path, to: &Path) {
    fs::copy(from, to).expect("copies the sample fixture");
}

#[test]
fn parses_the_openfootball_fixture() {
    let sources = load_real_sources(sample_dir()).expect("the sample sources load");
    let openfootball = &sources.openfootball;

    assert_eq!(openfootball.competition.slug, "liga_mx");
    assert_eq!(openfootball.competition.tier, 1);
    assert_eq!(openfootball.clubs.len(), 6);
    assert_eq!(openfootball.matches.len(), 16);
    assert_eq!(
        openfootball.retrieved_at.as_deref(),
        Some("2026-01-01T00:00:00Z")
    );

    let america = openfootball
        .club("CF América")
        .expect("the fixture lists Club América");
    assert_eq!(america.wikidata.as_deref(), Some("Q459090"));

    let (matches, points) = openfootball.points_for("CF América");
    assert!(
        matches >= 3,
        "the sample has enough matches for a reputation"
    );
    assert!(points <= matches * 3);
}

#[test]
fn parses_the_wikidata_fixture() {
    let sources = load_real_sources(sample_dir()).expect("the sample sources load");
    let wikidata = &sources.wikidata;

    assert_eq!(
        wikidata.retrieved_at.as_deref(),
        Some("2026-01-01T00:00:00Z")
    );
    assert_eq!(wikidata.entities.len(), 29);

    let ocha = wikidata
        .entity("Q215522")
        .expect("Guillermo Ochoa is present");
    assert_eq!(ocha.label(), Some("Guillermo Ochoa"));
    assert_eq!(ocha.claim_time("P569").as_deref(), Some("1985-07-13"));
    assert_eq!(ocha.claim_item_ids("P413"), vec!["Q201330"]);
    assert_eq!(ocha.claim_item_ids("P27"), vec!["Q96"]);
    assert_eq!(ocha.claim_item_ids("P54"), vec!["Q459090"]);

    let height = ocha
        .claim_quantities("P2048")
        .first()
        .copied()
        .expect("Ochoa has a height claim");
    assert_eq!(height.amount, 183.0);
    assert_eq!(height.unit, Some("Q174728"));

    let club = wikidata.entity("Q459090").expect("Club América is present");
    assert!(club.is_club());
    assert!(!club.is_person());
    assert_eq!(club.label(), Some("Club de Fútbol América"));
    assert_eq!(club.claim_item_ids("P17"), vec!["Q96"]);

    let person = wikidata
        .entity("Q50820392")
        .expect("César Huerta is present");
    assert!(person.is_person());
    assert_eq!(person.claim_item_ids("P413"), vec!["Q193592"]);
}

#[test]
fn metrical_heights_are_exposed_as_quantities() {
    let sources = load_real_sources(sample_dir()).expect("the sample sources load");
    let player = sources
        .wikidata
        .entity("Q60215828")
        .expect("Carlos Rodríguez is present");
    let height = player
        .claim_quantities("P2048")
        .first()
        .copied()
        .expect("the player has a height claim");

    assert_eq!(height.amount, 1.71);
    assert_eq!(height.unit, Some("Q11573"));
}

#[test]
fn every_fixture_club_links_to_a_wikidata_entity() {
    let sources = load_real_sources(sample_dir()).expect("the sample sources load");

    for club in &sources.openfootball.clubs {
        let qid = club.wikidata.as_deref().expect("sample clubs carry a QID");
        assert!(
            sources.wikidata.entity(qid).is_some(),
            "missing Wikidata row for `{qid}`"
        );
    }
}

#[test]
fn missing_source_directory_is_catalog_missing() {
    let dir = temp_dir("missing");
    let error = load_real_sources(dir.join("nope")).expect_err("a missing directory cannot load");

    assert!(matches!(error, CatalogError::MissingFile { .. }));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn malformed_openfootball_is_invalid_source() {
    let dir = temp_dir("bad-openfootball");
    copy_file(
        &sample_dir().join("wikidata.json"),
        &dir.join("wikidata.json"),
    );
    fs::write(dir.join("openfootball.json"), "{ not json").expect("writes bad JSON");

    let error = load_real_sources(&dir).expect_err("bad JSON cannot load");
    match error {
        CatalogError::InvalidSource { adapter, .. } => assert_eq!(adapter, "openfootball"),
        other => panic!("expected InvalidSource, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn malformed_wikidata_is_invalid_source() {
    let dir = temp_dir("bad-wikidata");
    copy_file(
        &sample_dir().join("openfootball.json"),
        &dir.join("openfootball.json"),
    );
    fs::write(dir.join("wikidata.json"), "{ not json").expect("writes bad JSON");

    let error = load_real_sources(&dir).expect_err("bad JSON cannot load");
    match error {
        CatalogError::InvalidSource { adapter, .. } => assert_eq!(adapter, "wikidata"),
        other => panic!("expected InvalidSource, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn openfootball_rejects_unknown_match_teams() {
    let dir = temp_dir("unknown-team");
    copy_file(
        &sample_dir().join("wikidata.json"),
        &dir.join("wikidata.json"),
    );

    let text =
        fs::read_to_string(sample_dir().join("openfootball.json")).expect("reads the fixture");
    let mut fixture: serde_json::Value = serde_json::from_str(&text).expect("parses the fixture");
    fixture["matches"][0]["team1"] = serde_json::json!("Fantasma FC");
    fs::write(
        dir.join("openfootball.json"),
        serde_json::to_string(&fixture).expect("serialises the fixture"),
    )
    .expect("writes the fixture");

    let error = load_real_sources(&dir).expect_err("an unknown team cannot load");
    match error {
        CatalogError::InvalidSource {
            adapter, reason, ..
        } => {
            assert_eq!(adapter, "openfootball");
            assert!(
                reason.contains("unknown club"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected InvalidSource, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}
