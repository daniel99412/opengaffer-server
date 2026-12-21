//! Behavioural tests for segmented, minute-by-minute interactive simulation.

use std::collections::HashSet;

use gaffer_sim::{
    EventKind, Formation, MatchInput, MatchState, MatchTactics, Mentality, PlayerSnapshot,
    Position, SegmentInput, SegmentReport, SideTactics, TeamSide, TeamSnapshot, merge_segments,
    simulate_segment,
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

fn match_input(seed: u64, home_ability: u8, away_ability: u8) -> MatchInput {
    MatchInput {
        home: build_team("home", "Home FC", home_ability),
        away: build_team("away", "Away FC", away_ability),
        seed,
    }
}

fn balanced() -> MatchTactics {
    MatchTactics::symmetric(Mentality::Balanced, Formation::F442)
}

fn segment(seed: u64, start: u8, end: u8, state: MatchState) -> SegmentReport {
    simulate_segment(&SegmentInput {
        input: match_input(seed, 72, 68),
        state,
        tactics: balanced(),
        start_minute: start,
        end_minute: end,
        pause_on_key_event: false,
    })
    .expect("valid segment")
}

fn key_kind(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Goal
            | EventKind::Penalty
            | EventKind::OwnGoal
            | EventKind::RedCard
            | EventKind::Injury
    )
}

#[test]
fn segment_events_stay_inside_their_minute_range() {
    for seed in 0..200 {
        let report = segment(seed, 0, 5, MatchState::default());
        for event in &report.events {
            assert!(
                (1..=5).contains(&event.minute),
                "event at minute {} outside 1..=5 (seed {seed})",
                event.minute
            );
        }

        let report = segment(seed, 30, 44, MatchState::default());
        for event in &report.events {
            assert!(
                (31..=44).contains(&event.minute),
                "event at minute {} outside 31..=44 (seed {seed})",
                event.minute
            );
        }
    }
}

#[test]
fn a_segment_that_crosses_half_time_emits_one_marker() {
    for seed in 0..100 {
        let report = segment(seed, 40, 50, MatchState::default());
        assert_eq!(
            report
                .events
                .iter()
                .filter(|event| event.kind == EventKind::HalfTime)
                .count(),
            1,
            "seed {seed}"
        );
        assert!(
            report
                .events
                .iter()
                .all(|event| event.kind != EventKind::FullTime),
            "seed {seed}"
        );
    }
}

#[test]
fn score_and_state_accumulate_across_segments() {
    for seed in 0..150 {
        let mut state = MatchState::default();
        let mut segments = Vec::new();
        let mut goals = 0u8;
        let mut last_minute = 0;

        for end in [5, 12, 30, 45, 60, 75, 90] {
            let report = segment(seed, last_minute, end, state.clone());
            assert_eq!(report.start_minute, last_minute, "seed {seed}");
            assert_eq!(report.end_minute, end, "seed {seed}");
            goals = goals.saturating_add(report.home_goals + report.away_goals);
            state = report.state.clone();
            segments.push(report);
            last_minute = end;
        }

        assert_eq!(state.home_goals + state.away_goals, goals, "seed {seed}");

        let merged = merge_segments(&segments, &match_input(seed, 72, 68)).expect("merge");
        assert_eq!(merged.home_goals, state.home_goals, "seed {seed}");
        assert_eq!(merged.away_goals, state.away_goals, "seed {seed}");
        assert_eq!(
            merged.events.last().map(|event| event.kind),
            Some(EventKind::FullTime),
            "seed {seed}"
        );
    }
}

#[test]
fn segment_simulation_is_deterministic() {
    let input = SegmentInput {
        input: match_input(123, 70, 70),
        state: MatchState::default(),
        tactics: MatchTactics::symmetric(Mentality::Attacking, Formation::F433),
        start_minute: 10,
        end_minute: 25,
        pause_on_key_event: false,
    };

    let first = simulate_segment(&input).expect("valid");
    let second = simulate_segment(&input).expect("valid");

    assert_eq!(first, second);
    assert_eq!(
        serde_json::to_vec(&first).expect("serialisable"),
        serde_json::to_vec(&second).expect("serialisable")
    );
}

#[test]
fn a_second_yellow_removes_the_player() {
    let mut found = false;

    for seed in 0..500 {
        let state = MatchState {
            booked: (0..11).map(|index| format!("home-{index}")).collect(),
            ..MatchState::default()
        };

        let report = segment(seed, 46, 60, state);
        for event in &report.events {
            if event.kind == EventKind::RedCard
                && event.detail.contains("second yellow")
                && event.team == TeamSide::Home
            {
                found = true;
                let player = event.player.as_deref().expect("player");
                assert!(
                    report.state.sent_off.iter().any(|id| id == player),
                    "seed {seed}"
                );
                assert!(
                    report
                        .cards
                        .iter()
                        .any(|card| card.player_id == player
                            && card.kind == gaffer_sim::CardKind::Red),
                    "seed {seed}"
                );
            }
        }
    }

    assert!(found, "expected at least one second-yellow dismissal");
}

#[test]
fn pause_on_key_event_stops_at_the_first_key_incident() {
    let mut found = false;

    for seed in 0..200 {
        let full = segment(seed, 0, 20, MatchState::default());
        let Some(key) = full.events.iter().find(|event| key_kind(event.kind)) else {
            continue;
        };
        found = true;

        let paused = simulate_segment(&SegmentInput {
            input: match_input(seed, 72, 68),
            state: MatchState::default(),
            tactics: balanced(),
            start_minute: 0,
            end_minute: 20,
            pause_on_key_event: true,
        })
        .expect("valid segment");

        assert_eq!(paused.end_minute, key.minute, "seed {seed}");
        assert!(
            paused.events.iter().all(|event| event.minute <= key.minute),
            "seed {seed}"
        );
        assert_eq!(
            paused
                .events
                .iter()
                .filter(|event| key_kind(event.kind))
                .count(),
            1,
            "seed {seed}"
        );
    }

    assert!(found, "expected a key event in an early segment");
}

#[test]
fn attacking_mentality_creates_more_goals_than_defensive() {
    let mut attacking_goals = 0u32;
    let mut defensive_goals = 0u32;

    for seed in 0..400 {
        let sim = |mentality| {
            simulate_segment(&SegmentInput {
                input: match_input(seed, 70, 70),
                state: MatchState::default(),
                tactics: MatchTactics {
                    home: SideTactics::new(mentality, Formation::F442),
                    away: SideTactics::new(Mentality::Balanced, Formation::F442),
                },
                start_minute: 0,
                end_minute: 20,
                pause_on_key_event: false,
            })
            .expect("valid segment")
        };

        attacking_goals += u32::from(sim(Mentality::Attacking).home_goals);
        defensive_goals += u32::from(sim(Mentality::Defensive).home_goals);
    }

    assert!(
        attacking_goals >= defensive_goals,
        "attacking {attacking_goals} must not score less than defensive {defensive_goals}"
    );
}

#[test]
fn attacking_formation_creates_more_goals_than_defensive() {
    let mut attacking_goals = 0u32;
    let mut defensive_goals = 0u32;

    for seed in 0..400 {
        let sim = |formation| {
            simulate_segment(&SegmentInput {
                input: match_input(seed, 70, 70),
                state: MatchState::default(),
                tactics: MatchTactics {
                    home: SideTactics::new(Mentality::Balanced, formation),
                    away: SideTactics::new(Mentality::Balanced, Formation::F442),
                },
                start_minute: 0,
                end_minute: 20,
                pause_on_key_event: false,
            })
            .expect("valid segment")
        };

        attacking_goals += u32::from(sim(Formation::F433).home_goals);
        defensive_goals += u32::from(sim(Formation::F532).home_goals);
    }

    assert!(
        attacking_goals >= defensive_goals,
        "attacking {attacking_goals} must not score less than defensive {defensive_goals}"
    );
}

#[test]
fn the_supplied_eleven_is_used_verbatim() {
    let unusual = TeamSnapshot {
        id: "home".to_owned(),
        name: "Home FC".to_owned(),
        players: (0..11)
            .map(|index| PlayerSnapshot {
                id: format!("home-{index}"),
                name: format!("Home Player {index}"),
                position: if index < 6 {
                    Position::Defender
                } else {
                    Position::Forward
                },
                ability: 40 + u8::try_from(index).unwrap(),
            })
            .collect(),
    };
    let away = build_team("away", "Away FC", 60);
    let home_ids: HashSet<&str> = unusual.players.iter().map(|p| p.id.as_str()).collect();
    let away_ids: HashSet<&str> = away.players.iter().map(|p| p.id.as_str()).collect();

    let mut saw_home_event = false;
    for seed in 0..200 {
        let report = simulate_segment(&SegmentInput {
            input: MatchInput {
                home: unusual.clone(),
                away: away.clone(),
                seed,
            },
            state: MatchState::default(),
            tactics: balanced(),
            start_minute: 0,
            end_minute: 30,
            pause_on_key_event: false,
        })
        .expect("valid segment");

        for event in &report.events {
            let Some(player) = event.player.as_deref() else {
                continue;
            };
            let player_side = if event.kind == EventKind::OwnGoal {
                event.team.other()
            } else {
                event.team
            };
            match player_side {
                TeamSide::Home => {
                    saw_home_event = true;
                    assert!(home_ids.contains(player), "unexpected home player {player}");
                }
                TeamSide::Away => {
                    assert!(away_ids.contains(player), "unexpected away player {player}")
                }
                TeamSide::Neutral => {}
            }
        }
    }

    assert!(
        saw_home_event,
        "expected the supplied eleven to feature in events"
    );
}

#[test]
fn a_reduced_side_of_seven_is_accepted() {
    let mut home = build_team("home", "Home FC", 70);
    home.players.truncate(7);
    let away = build_team("away", "Away FC", 70);

    simulate_segment(&SegmentInput {
        input: MatchInput {
            home,
            away,
            seed: 1,
        },
        state: MatchState::default(),
        tactics: balanced(),
        start_minute: 0,
        end_minute: 10,
        pause_on_key_event: false,
    })
    .expect("a side of seven can finish a segment");
}

#[test]
fn invalid_segment_ranges_are_rejected() {
    let base = SegmentInput {
        input: match_input(1, 70, 70),
        state: MatchState::default(),
        tactics: balanced(),
        start_minute: 10,
        end_minute: 10,
        pause_on_key_event: false,
    };
    assert!(simulate_segment(&base).is_err());

    let base = SegmentInput {
        start_minute: 90,
        end_minute: 91,
        ..base
    };
    assert!(simulate_segment(&base).is_err());

    let mut short = base.clone();
    short.start_minute = 0;
    short.end_minute = 90;
    short.input.home.players.truncate(6);
    assert!(simulate_segment(&short).is_err());
}

#[test]
fn merging_an_empty_segment_list_is_rejected() {
    assert!(merge_segments(&[], &match_input(1, 70, 70)).is_err());
}
