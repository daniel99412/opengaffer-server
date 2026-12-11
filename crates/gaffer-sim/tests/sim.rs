//! Behavioural tests for the deterministic match engine.

use std::collections::HashSet;

use gaffer_sim::{
    CardKind, EventKind, MatchInput, MatchReport, PlayerSnapshot, Position, SimError, TeamSide,
    TeamSnapshot, simulate,
};

const XI: [Position; 11] = [
    Position::Goalkeeper,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Defender,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Midfielder,
    Position::Forward,
    Position::Forward,
];

fn build_team(id: &str, name: &str, ability: u8) -> TeamSnapshot {
    let players = XI
        .iter()
        .enumerate()
        .map(|(index, position)| PlayerSnapshot {
            id: format!("{id}-{index}"),
            name: format!("{name} Player {index}"),
            position: *position,
            ability,
        })
        .collect();

    TeamSnapshot {
        id: id.to_owned(),
        name: name.to_owned(),
        players,
    }
}

fn input(seed: u64, home_ability: u8, away_ability: u8) -> MatchInput {
    MatchInput {
        home: build_team("home", "Home FC", home_ability),
        away: build_team("away", "Away FC", away_ability),
        seed,
    }
}

fn report(seed: u64, home_ability: u8, away_ability: u8) -> MatchReport {
    simulate(&input(seed, home_ability, away_ability)).expect("valid input")
}

#[test]
fn same_input_and_seed_is_byte_identical() {
    let match_input = input(42, 72, 68);

    let first = simulate(&match_input).expect("valid input");
    let second = simulate(&match_input).expect("valid input");

    assert_eq!(first, second);
    assert_eq!(first.trace_hash, second.trace_hash);
    assert_eq!(
        serde_json::to_vec(&first).expect("serialisable"),
        serde_json::to_vec(&second).expect("serialisable"),
    );
}

#[test]
fn trace_hash_is_stable_hex() {
    let report = report(9, 70, 70);

    assert_eq!(report.trace_hash.len(), 64);
    assert!(report.trace_hash.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn different_seeds_produce_different_reports() {
    let mut hashes = HashSet::new();
    let mut scorelines = HashSet::new();

    for seed in 0..32 {
        let report = report(seed, 70, 70);
        hashes.insert(report.trace_hash.clone());
        scorelines.insert((report.home_goals, report.away_goals));
    }

    assert!(hashes.len() > 1, "all seeds produced the same report");
    assert!(
        scorelines.len() > 1,
        "all seeds produced the same scoreline"
    );
}

#[test]
fn stronger_team_wins_significantly_more_often() {
    let mut strong_wins = 0;
    let mut weak_wins = 0;

    for seed in 0..1_000 {
        // Strong team away, to show strength outweighs the home advantage.
        let report = report(seed, 55, 88);
        if report.away_goals > report.home_goals {
            strong_wins += 1;
        } else if report.home_goals > report.away_goals {
            weak_wins += 1;
        }
    }

    assert!(
        strong_wins > weak_wins * 2,
        "strong wins {strong_wins}, weak wins {weak_wins}"
    );
}

#[test]
fn home_side_has_an_advantage_on_equal_teams() {
    let mut home_wins = 0;
    let mut away_wins = 0;

    for seed in 0..1_000 {
        let report = report(seed, 70, 70);
        if report.home_goals > report.away_goals {
            home_wins += 1;
        } else if report.away_goals > report.home_goals {
            away_wins += 1;
        }
    }

    assert!(
        home_wins > away_wins,
        "home wins {home_wins}, away wins {away_wins}"
    );
}

#[test]
fn goals_stay_in_a_plausible_range() {
    let mut total_goals = 0u32;
    let mut highest = 0u8;

    for seed in 0..1_000 {
        let report = report(seed, 70, 70);
        total_goals += u32::from(report.home_goals) + u32::from(report.away_goals);
        highest = highest.max(report.home_goals).max(report.away_goals);
    }

    let average_per_team = f64::from(total_goals) / 2_000.0;
    assert!(
        (0.5..=4.5).contains(&average_per_team),
        "average goals per team was {average_per_team}"
    );
    assert!(highest <= 8, "one team scored {highest} goals");
}

#[test]
fn events_are_chronological_and_inside_the_match() {
    for seed in 0..200 {
        let report = report(seed, 65, 75);
        let mut previous = 0;

        for event in &report.events {
            assert!(
                (1..=90).contains(&event.minute),
                "event minute {} outside 1..=90",
                event.minute
            );
            assert!(
                event.minute >= previous,
                "events out of order: {} after {previous}",
                event.minute
            );
            previous = event.minute;
        }

        assert_eq!(
            report
                .events
                .iter()
                .filter(|event| event.kind == EventKind::FullTime)
                .count(),
            1,
            "expected exactly one full-time event"
        );
        assert_eq!(
            report.events.last().map(|event| event.kind),
            Some(EventKind::FullTime),
        );
    }
}

#[test]
fn invalid_inputs_are_rejected() {
    let mut short_squad = input(1, 70, 70);
    short_squad.home.players.pop();
    assert!(matches!(
        simulate(&short_squad),
        Err(SimError::NotEnoughPlayers {
            team: TeamSide::Home,
            ..
        })
    ));

    let mut empty_squad = input(1, 70, 70);
    empty_squad.home.players.clear();
    assert!(matches!(
        simulate(&empty_squad),
        Err(SimError::EmptyTeam {
            team: TeamSide::Home,
        })
    ));

    let mut duplicate = input(1, 70, 70);
    duplicate.home.players[4].id = duplicate.home.players[3].id.clone();
    assert!(matches!(
        simulate(&duplicate),
        Err(SimError::DuplicatePlayerId { .. })
    ));

    let mut no_ability = input(1, 70, 70);
    no_ability.home.players[0].ability = 0;
    assert!(matches!(
        simulate(&no_ability),
        Err(SimError::AbilityOutOfRange { ability: 0, .. })
    ));

    let mut too_high = input(1, 70, 70);
    too_high.away.players[0].ability = 101;
    assert!(matches!(
        simulate(&too_high),
        Err(SimError::AbilityOutOfRange { ability: 101, .. })
    ));

    let mut same_team = input(1, 70, 70);
    same_team.away.id = same_team.home.id.clone();
    assert!(matches!(
        simulate(&same_team),
        Err(SimError::DuplicateTeamId(_))
    ));
}

#[test]
fn scorers_and_goals_are_consistent() {
    for seed in 0..200 {
        let match_input = input(seed, 72, 66);
        let report = simulate(&match_input).expect("valid input");

        let home_ids: HashSet<&str> = match_input
            .home
            .players
            .iter()
            .map(|player| player.id.as_str())
            .collect();
        let away_ids: HashSet<&str> = match_input
            .away
            .players
            .iter()
            .map(|player| player.id.as_str())
            .collect();

        for scorer in &report.home_scorers {
            assert!(
                home_ids.contains(scorer.player_id.as_str()),
                "home scorer {} is not a home player",
                scorer.player_id
            );
        }
        for scorer in &report.away_scorers {
            assert!(
                away_ids.contains(scorer.player_id.as_str()),
                "away scorer {} is not an away player",
                scorer.player_id
            );
        }

        let home_own_goals = report
            .events
            .iter()
            .filter(|event| event.kind == EventKind::OwnGoal && event.team == TeamSide::Home)
            .count();
        let away_own_goals = report
            .events
            .iter()
            .filter(|event| event.kind == EventKind::OwnGoal && event.team == TeamSide::Away)
            .count();

        assert_eq!(
            usize::from(report.home_goals),
            report.home_scorers.len() + home_own_goals,
            "home goals do not add up"
        );
        assert_eq!(
            usize::from(report.away_goals),
            report.away_scorers.len() + away_own_goals,
            "away goals do not add up"
        );

        // Every credited goal appears exactly once as a goal event for its side.
        for (side, goals) in [
            (TeamSide::Home, report.home_goals),
            (TeamSide::Away, report.away_goals),
        ] {
            let counted = report
                .events
                .iter()
                .filter(|event| {
                    event.team == side
                        && matches!(
                            event.kind,
                            EventKind::Goal | EventKind::Penalty | EventKind::OwnGoal
                        )
                })
                .count();
            assert_eq!(usize::from(goals), counted, "goal events do not add up");
        }

        // Own goals are credited to the conceding player's opponents.
        for event in &report.events {
            if event.kind != EventKind::OwnGoal {
                continue;
            }
            let Some(player) = event.player.as_deref() else {
                continue;
            };
            let roster = match event.team {
                TeamSide::Home => &away_ids,
                TeamSide::Away => &home_ids,
                TeamSide::Neutral => continue,
            };
            assert!(
                roster.contains(player),
                "own goal player {player} is not on the conceding side"
            );
        }

        // Cards and injuries point at players of the side they are attributed to.
        for card in &report.cards {
            let roster = match card.team {
                TeamSide::Home => &home_ids,
                TeamSide::Away => &away_ids,
                TeamSide::Neutral => continue,
            };
            assert!(roster.contains(card.player_id.as_str()));
            assert!(matches!(card.kind, CardKind::Yellow | CardKind::Red));
        }
        for injury in &report.injuries {
            let roster = match injury.team {
                TeamSide::Home => &home_ids,
                TeamSide::Away => &away_ids,
                TeamSide::Neutral => continue,
            };
            assert!(roster.contains(injury.player_id.as_str()));
        }
    }
}

#[test]
fn report_is_serialisable_with_snake_case_enums() {
    let report = report(3, 64, 71);
    let json = serde_json::to_value(&report).expect("serialisable");

    assert!(json.get("home_goals").is_some());
    assert!(json.get("trace_hash").is_some());

    for event in &report.events {
        let kind = serde_json::to_string(&event.kind).expect("serialisable");
        assert!(!kind.contains(|c: char| c.is_ascii_uppercase()));
    }
}
