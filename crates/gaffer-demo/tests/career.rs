//! Multi-season career tests: determinism, contracts, development, youth,
//! finances and board confidence.

use std::collections::HashSet;

use gaffer_demo::{CareerReport, ContractKind, DemoConfig, run_career};

fn career(seed: u64, clubs: usize, seasons: usize) -> CareerReport {
    run_career(DemoConfig {
        seed,
        clubs,
        seasons,
    })
    .expect("career runs")
}

#[test]
fn same_seed_produces_same_career() {
    let first = career(42, 10, 3);
    let second = career(42, 10, 3);

    assert_eq!(first.digest, second.digest);
    assert_eq!(first, second);
}

#[test]
fn different_seeds_produce_different_career_digests() {
    let digests: Vec<String> = (1..=4).map(|seed| career(seed, 10, 2).digest).collect();
    let unique: HashSet<&String> = digests.iter().collect();
    assert_eq!(unique.len(), digests.len(), "collision in {digests:?}");
}

#[test]
fn three_seasons_complete_with_expected_match_counts() {
    let report = career(42, 18, 3);

    assert_eq!(report.seasons.len(), 3);
    assert_eq!(report.total_matches, 3 * 167);
    assert_eq!(report.match_count(), 3 * 167);
    for (index, season) in report.seasons.iter().enumerate() {
        assert_eq!(season.season, index + 1);
        assert_eq!(season.league_matches, 153);
        assert_eq!(season.cup_matches, 14);
        assert_eq!(season.table.len(), 18);
    }
    assert_eq!(
        report
            .seasons
            .iter()
            .map(|season| season.league_matches + season.cup_matches)
            .sum::<usize>(),
        501
    );
}

#[test]
fn transfer_market_runs_every_season() {
    let report = career(42, 12, 3);
    for season in &report.seasons {
        assert!(
            !season.transfers.is_empty(),
            "season {} had no transfers",
            season.season
        );
    }
}

#[test]
fn contracts_expire_with_renewals_and_free_agent_departures() {
    let report = career(42, 12, 3);
    let contracts: Vec<&gaffer_demo::ContractEvent> = report
        .seasons
        .iter()
        .flat_map(|season| season.contracts.iter())
        .collect();

    let renewed = contracts
        .iter()
        .filter(|event| event.kind == ContractKind::Renewed)
        .count();
    let released = contracts
        .iter()
        .filter(|event| event.kind == ContractKind::Released)
        .count();

    assert!(renewed > 0, "expected at least one renewal");
    assert!(released > 0, "expected at least one free-agent departure");
}

#[test]
fn youth_intake_adds_unique_players_each_offseason() {
    let report = career(42, 12, 3);
    let mut names: HashSet<&str> = HashSet::new();

    for season in &report.seasons {
        assert!(
            season.youth.len() >= 2 * 12,
            "season {} promoted only {} players",
            season.season,
            season.youth.len()
        );
        assert!(
            season.youth.len() <= 4 * 12,
            "season {} promoted {} players",
            season.season,
            season.youth.len()
        );
        for signing in &season.youth {
            assert!(
                (16..=18).contains(&signing.age),
                "{} is {} years old",
                signing.player,
                signing.age
            );
            assert!(
                signing.potential > signing.ability,
                "{} has no headroom",
                signing.player
            );
            assert!(
                names.insert(signing.player.as_str()),
                "duplicate youth player {}",
                signing.player
            );
        }
    }
}

#[test]
fn development_changes_players_every_offseason() {
    let report = career(42, 12, 3);
    let mut improved = 0usize;
    let mut declined = 0usize;

    for season in &report.seasons {
        assert!(
            !season.development.is_empty(),
            "season {} had no development",
            season.season
        );
        for change in &season.development {
            assert!((1..=100).contains(&change.from));
            assert!((1..=100).contains(&change.to));
            assert_ne!(change.from, change.to);
            if change.to > change.from {
                improved += 1;
            } else {
                declined += 1;
            }
        }
    }

    assert!(improved > 0, "no player improved");
    assert!(declined > 0, "no veteran declined");
}

#[test]
fn finances_stay_solvent_and_squad_minimums_hold() {
    let report = career(42, 12, 3);

    for season in &report.seasons {
        assert_eq!(season.finances.len(), 12);
        for finance in &season.finances {
            assert!(
                finance.budget >= 0,
                "{} ended with budget {}",
                finance.club,
                finance.budget
            );
            assert!(finance.prize >= 0);
            assert!(finance.wages >= 0);
            assert!(finance.transfers >= 0);
        }

        assert_eq!(season.club_summaries.len(), 12);
        for club in &season.club_summaries {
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
            assert!(club.budget >= 0, "{} has negative budget", club.club);
        }
    }
}

#[test]
fn board_confidence_changes() {
    let report = career(42, 12, 3);
    let mut changed = 0usize;

    for season in &report.seasons {
        assert_eq!(season.board.len(), 12);
        for update in &season.board {
            assert!((0..=100).contains(&update.confidence));
            if update.delta != 0 {
                changed += 1;
            }
        }
    }

    assert!(changed > 0, "board confidence never moved");
}

#[test]
fn short_run_with_eight_clubs_and_two_seasons_works() {
    let report = career(7, 8, 2);

    assert_eq!(report.seasons.len(), 2);
    assert_eq!(report.total_matches, 2 * (28 + 14));
    for season in &report.seasons {
        assert_eq!(season.league_matches, 28);
        assert_eq!(season.cup_matches, 14);
        assert_eq!(season.table.len(), 8);
        assert!(season.champion.is_some());
    }
}

#[test]
fn one_season_career_still_works() {
    let report = career(42, 18, 1);
    assert_eq!(report.seasons.len(), 1);
    assert_eq!(report.seasons[0].league_matches, 153);
    assert_eq!(report.seasons[0].cup_matches, 14);
    assert_eq!(report.total_matches, 167);
}

#[test]
fn season_count_outside_the_range_is_rejected() {
    for seasons in [0, 11] {
        let error = run_career(DemoConfig {
            seed: 1,
            clubs: 10,
            seasons,
        })
        .expect_err("season count must be rejected");
        assert_eq!(
            error.to_string(),
            "invalid configuration: seasons must be between 1 and 10"
        );
    }
}
