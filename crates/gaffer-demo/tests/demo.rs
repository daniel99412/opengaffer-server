//! End-to-end tests for the deterministic season demo.

use std::collections::HashSet;

use gaffer_demo::{DemoConfig, SeasonReport, run_demo};

fn config(seed: u64, clubs: usize) -> DemoConfig {
    DemoConfig {
        seed,
        clubs,
        seasons: 1,
    }
}

fn run(seed: u64) -> SeasonReport {
    run_demo(config(seed, 18)).expect("demo runs")
}

#[test]
fn same_seed_produces_same_season() {
    let first = run(42);
    let second = run(42);
    assert_eq!(first.digest, second.digest);
    assert_eq!(first.champion, second.champion);
    assert_eq!(first.table, second.table);
    assert_eq!(first.transfers, second.transfers);
}

#[test]
fn different_seeds_produce_different_digests() {
    let digests: Vec<String> = (1..=5).map(|seed| run(seed).digest).collect();
    let unique: HashSet<&String> = digests.iter().collect();
    assert_eq!(unique.len(), digests.len(), "collision in {digests:?}");
}

#[test]
fn season_contains_every_expected_match() {
    let report = run(42);
    assert_eq!(report.league_matches, 153);
    assert_eq!(report.cup_matches, 14);
    assert_eq!(report.table.len(), 18);
    assert_eq!(report.league_matches + report.cup_matches, 167);
}

#[test]
fn transfers_happen_and_keep_squad_minimums() {
    let report = run(42);
    assert!(
        !report.transfers.is_empty(),
        "expected at least one transfer"
    );

    let mut moved: HashSet<&str> = HashSet::new();
    for transfer in &report.transfers {
        assert!(
            moved.insert(transfer.player.as_str()),
            "{} moved twice in one window",
            transfer.player
        );
    }

    assert_eq!(report.club_summaries.len(), 18);
    for club in &report.club_summaries {
        assert!(
            club.players >= 16,
            "{} kept only {} players",
            club.club,
            club.players
        );
        assert!(
            club.goalkeepers >= 2,
            "{} kept only {} goalkeepers",
            club.club,
            club.goalkeepers
        );
    }
}

#[test]
fn champion_comes_from_the_top_eight() {
    let report = run(42);
    let champion = report.champion.clone().expect("a champion is crowned");
    let top_eight: Vec<&String> = report.table.iter().take(8).map(|row| &row.club).collect();
    assert!(
        top_eight.contains(&&champion),
        "champion {champion} is not in {top_eight:?}"
    );
}

#[test]
fn short_run_with_eight_clubs_does_not_panic() {
    let report = run_demo(config(7, 8)).expect("eight-club demo runs");
    assert_eq!(report.league_matches, 28);
    assert_eq!(report.cup_matches, 14);
    assert_eq!(report.table.len(), 8);
    assert!(report.champion.is_some());
}

#[test]
fn penalty_shootouts_are_used_and_resolved() {
    // Several early seeds produce level aggregates; the shoot-out branch must
    // crown one of the two teams.
    let mut shootouts = 0usize;
    for seed in 1..=5 {
        let report = run(seed);
        for tie in &report.cup.ties {
            if let Some((host, visitor)) = tie.penalties {
                shootouts += 1;
                assert_ne!(host, visitor, "a shoot-out cannot end level");
                assert!(
                    tie.winner == tie.home || tie.winner == tie.away,
                    "shoot-out winner {} is not in the tie",
                    tie.winner
                );
            }
        }
    }
    assert!(shootouts > 0, "expected at least one penalty shoot-out");
}

#[test]
fn too_few_clubs_is_a_clean_error() {
    let error = run_demo(config(1, 4)).expect_err("must reject 4 clubs");
    assert_eq!(
        error.to_string(),
        "invalid configuration: at least 8 clubs are required for a top-eight Liguilla"
    );
}
