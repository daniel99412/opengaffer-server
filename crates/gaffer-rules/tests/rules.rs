//! Integration tests for the pure competition-rules engine.

use std::collections::{HashMap, HashSet};

use gaffer_rules::{
    Aggregate, AggregateDecision, AggregateRules, BracketSide, CompetitionDefinition,
    CompetitionId, DecidedBy, EntrantSource, GroupOutcome, Legs, MatchResult, PhaseDefinition,
    PhaseFormat, PhaseId, PhaseKind, PhaseOutcome, Points, QualificationRule, QualificationSource,
    RankRange, RuleError, Seeding, Table, TableRow, TeamId, Tiebreaker, TraceDecision,
    group_qualifiers, group_stage, knockout_bracket, rank_table, resolve_aggregate,
    resolve_entrants, resolve_qualification, round_robin,
};

fn team(name: &str) -> TeamId {
    TeamId::new(name)
}

fn team_list(count: usize) -> Vec<TeamId> {
    (1..=count)
        .map(|index| TeamId::new(format!("t{index:02}")))
        .collect()
}

fn result(home: &str, away: &str, home_goals: u8, away_goals: u8) -> MatchResult {
    MatchResult {
        home: team(home),
        away: team(away),
        home_goals,
        away_goals,
        decided_by: DecidedBy::Normal,
        penalties: None,
    }
}

fn row(name: &str, points: u32, goals_for: u32, goals_against: u32) -> TableRow {
    TableRow {
        team: team(name),
        played: 3,
        won: 0,
        drawn: 0,
        lost: 0,
        goals_for,
        goals_against,
        points,
        fair_play: 0,
        position: 0,
    }
}

fn order(table: &Table) -> Vec<&str> {
    table.rows.iter().map(|row| row.team.as_str()).collect()
}

fn seed_of(side: &BracketSide) -> usize {
    match side {
        BracketSide::Seed { seed, .. } => *seed,
        other => panic!("expected a seeded side, got {other:?}"),
    }
}

fn valid_competition() -> CompetitionDefinition {
    CompetitionDefinition {
        id: CompetitionId::from("liga"),
        name: "Liga".to_owned(),
        version: 1,
        phases: vec![
            PhaseDefinition {
                id: PhaseId::from("regular"),
                name: "Regular season".to_owned(),
                kind: PhaseKind::League,
                entrants: EntrantSource::AllTeams,
                format: PhaseFormat::League {
                    legs: Legs::Single,
                    points: Points::default(),
                    tiebreakers: vec![
                        Tiebreaker::GoalDifference,
                        Tiebreaker::GoalsFor,
                        Tiebreaker::HeadToHead,
                    ],
                },
                qualification: vec![QualificationRule {
                    to: PhaseId::from("final"),
                    source: QualificationSource::PhaseRanks {
                        phase: PhaseId::from("regular"),
                        ranks: RankRange::new(1, 4),
                    },
                }],
            },
            PhaseDefinition {
                id: PhaseId::from("final"),
                name: "Final".to_owned(),
                kind: PhaseKind::Knockout,
                entrants: EntrantSource::FromPhase {
                    phase: PhaseId::from("regular"),
                    ranks: RankRange::new(1, 4),
                },
                format: PhaseFormat::Knockout {
                    legs: Legs::Single,
                    aggregate: Aggregate::None,
                    away_goals: false,
                    extra_time: true,
                    penalties: true,
                    seeding: Seeding::Standard,
                },
                qualification: vec![],
            },
        ],
    }
}

#[test]
fn single_round_robin_18_teams() {
    let teams = team_list(18);
    let fixtures = round_robin(&teams, Legs::Single).unwrap();

    assert_eq!(fixtures.len(), 153);

    let rounds: HashSet<u32> = fixtures.iter().map(|fixture| fixture.round).collect();
    assert_eq!(rounds.len(), 17);
    for round in &rounds {
        assert_eq!(
            fixtures
                .iter()
                .filter(|fixture| fixture.round == *round)
                .count(),
            9
        );
    }

    let mut played: HashMap<TeamId, u32> = teams.iter().map(|t| (t.clone(), 0)).collect();
    let mut home: HashMap<TeamId, u32> = teams.iter().map(|t| (t.clone(), 0)).collect();
    let mut away: HashMap<TeamId, u32> = teams.iter().map(|t| (t.clone(), 0)).collect();
    let mut pairs: HashSet<(TeamId, TeamId)> = HashSet::new();

    for fixture in &fixtures {
        assert_ne!(fixture.home, fixture.away);
        assert_eq!(fixture.leg, 1);

        *played.get_mut(&fixture.home).unwrap() += 1;
        *played.get_mut(&fixture.away).unwrap() += 1;
        *home.get_mut(&fixture.home).unwrap() += 1;
        *away.get_mut(&fixture.away).unwrap() += 1;

        let pair = if fixture.home < fixture.away {
            (fixture.home.clone(), fixture.away.clone())
        } else {
            (fixture.away.clone(), fixture.home.clone())
        };
        assert!(pairs.insert(pair), "a pair was scheduled more than once");
    }

    assert_eq!(pairs.len(), 153);

    let mut nine_home_teams = 0;
    for team in &teams {
        assert_eq!(played[team], 17);
        let home_games = home[team];
        let away_games = away[team];
        assert!((8..=9).contains(&home_games), "home count {home_games}");
        assert!((8..=9).contains(&away_games), "away count {away_games}");
        assert_eq!(home_games + away_games, 17);
        if home_games == 9 {
            nine_home_teams += 1;
        }
    }
    assert_eq!(nine_home_teams, 9);
}

#[test]
fn double_round_robin_18_teams() {
    let teams = team_list(18);
    let fixtures = round_robin(&teams, Legs::Double).unwrap();

    assert_eq!(fixtures.len(), 306);
    assert_eq!(
        fixtures
            .iter()
            .map(|fixture| fixture.round)
            .collect::<HashSet<_>>()
            .len(),
        34
    );

    let mut pair_counts: HashMap<(TeamId, TeamId), u32> = HashMap::new();
    let mut home: HashMap<TeamId, u32> = teams.iter().map(|t| (t.clone(), 0)).collect();

    for fixture in &fixtures {
        let pair = if fixture.home < fixture.away {
            (fixture.home.clone(), fixture.away.clone())
        } else {
            (fixture.away.clone(), fixture.home.clone())
        };
        *pair_counts.entry(pair).or_insert(0) += 1;
        *home.get_mut(&fixture.home).unwrap() += 1;
    }

    assert_eq!(pair_counts.len(), 153);
    assert!(pair_counts.values().all(|count| *count == 2));
    for team in &teams {
        assert_eq!(home[team], 17);
    }

    for second_leg in fixtures.iter().filter(|fixture| fixture.leg == 2) {
        assert!(fixtures.iter().any(|first_leg| {
            first_leg.leg == 1
                && first_leg.home == second_leg.away
                && first_leg.away == second_leg.home
                && first_leg.round + 17 == second_leg.round
        }));
    }
}

#[test]
fn four_groups_of_four() {
    let teams = team_list(16);
    let stage = group_stage(&teams, 4, 4, Legs::Single).unwrap();

    assert_eq!(stage.groups.len(), 4);
    assert_eq!(stage.fixture_count(), 24);

    let mut assigned: HashSet<TeamId> = HashSet::new();
    for group in &stage.groups {
        assert_eq!(group.teams.len(), 4);
        assert_eq!(group.fixtures.len(), 6);
        for team in &group.teams {
            assert!(assigned.insert(team.clone()));
        }
    }
    assert_eq!(assigned.len(), 16);

    let group_rankings: Vec<GroupOutcome> = stage
        .groups
        .iter()
        .map(|group| GroupOutcome {
            group: group.index,
            ranking: group.teams.clone(),
        })
        .collect();

    let qualifiers = group_qualifiers(&group_rankings, 2).unwrap();
    assert_eq!(qualifiers.len(), 8);
    assert_eq!(qualifiers.len(), 2 * stage.groups.len());
}

#[test]
fn knockout_32_teams() {
    let teams = team_list(32);
    let bracket = knockout_bracket(&teams, Legs::Single, 0, Seeding::Standard).unwrap();

    assert_eq!(bracket.slots, 32);
    assert_eq!(bracket.tie_count(), 31);
    assert_eq!(bracket.fixture_count(), 31);
    assert!(bracket.byes.is_empty());

    let round_sizes: Vec<usize> = bracket
        .rounds
        .iter()
        .map(|round| round.ties.len())
        .collect();
    assert_eq!(round_sizes, [16, 8, 4, 2, 1]);

    let matchups: Vec<(usize, usize)> = bracket.rounds[0]
        .ties
        .iter()
        .map(|tie| (seed_of(&tie.home), seed_of(&tie.away)))
        .collect();
    assert_eq!(matchups[0], (1, 32));
    assert_eq!(matchups[1], (16, 17));
    assert_eq!(matchups[2], (8, 25));
    assert_eq!(matchups[15], (11, 22));

    let second_round = &bracket.rounds[1];
    assert!(matches!(
        second_round.ties[0].home,
        BracketSide::WinnerOf { tie: 0 }
    ));
    assert!(matches!(
        second_round.ties[0].away,
        BracketSide::WinnerOf { tie: 1 }
    ));

    assert_eq!(bracket.final_tie().unwrap().index, 30);
}

#[test]
fn knockout_with_byes_leaves_the_best_seeds_idle() {
    let teams = team_list(24);
    let bracket = knockout_bracket(&teams, Legs::Single, 8, Seeding::Standard).unwrap();

    assert_eq!(bracket.slots, 32);
    assert_eq!(bracket.byes.len(), 8);
    assert_eq!(bracket.tie_count(), 31);
    assert_eq!(bracket.fixture_count(), 23);

    let bye_teams: HashSet<&str> = bracket.byes.iter().map(|t| t.as_str()).collect();
    let expected: HashSet<&str> = teams[..8].iter().map(|t| t.as_str()).collect();
    assert_eq!(bye_teams, expected);

    for tie in &bracket.rounds[0].ties {
        let has_bye = tie.home.is_bye() || tie.away.is_bye();
        assert_eq!(tie.is_playable(), !has_bye);
    }
}

#[test]
fn eight_team_two_leg_playoff() {
    let teams = team_list(8);
    let bracket = knockout_bracket(&teams, Legs::Double, 0, Seeding::Standard).unwrap();

    assert_eq!(bracket.tie_count(), 7);
    assert_eq!(bracket.fixture_count(), 14);

    let first_leg = MatchResult {
        home: teams[0].clone(),
        away: teams[7].clone(),
        home_goals: 2,
        away_goals: 0,
        decided_by: DecidedBy::Normal,
        penalties: None,
    };
    let second_leg = MatchResult {
        home: teams[7].clone(),
        away: teams[0].clone(),
        home_goals: 1,
        away_goals: 1,
        decided_by: DecidedBy::Normal,
        penalties: None,
    };

    let outcome = resolve_aggregate(
        &first_leg,
        &second_leg,
        AggregateRules {
            away_goals: false,
            extra_time: false,
            penalties: false,
        },
    )
    .unwrap();

    assert_eq!(outcome.home_aggregate, 3);
    assert_eq!(outcome.away_aggregate, 1);
    assert_eq!(outcome.winner, teams[0]);
    assert_eq!(outcome.decided_by, AggregateDecision::Aggregate);

    assert!(matches!(
        bracket.rounds[1].ties[0].home,
        BracketSide::WinnerOf { tie: 0 }
    ));
    assert!(matches!(
        bracket.rounds[1].ties[0].away,
        BracketSide::WinnerOf { tie: 1 }
    ));
}

#[test]
fn tiebreakers_apply_in_order() {
    let rows = vec![row("a", 7, 10, 5), row("b", 7, 12, 7), row("c", 7, 9, 3)];
    let table = rank_table(
        &[Tiebreaker::GoalDifference, Tiebreaker::GoalsFor],
        rows,
        &[],
        0,
    )
    .unwrap();

    assert_eq!(order(&table), ["c", "b", "a"]);
    assert_eq!(table.rows[0].position, 1);
    assert_eq!(
        table.trace.deciding(&team("c")).unwrap().decision,
        TraceDecision::Tiebreaker {
            rule: Tiebreaker::GoalDifference
        }
    );
    assert_eq!(
        table.trace.deciding(&team("b")).unwrap().decision,
        TraceDecision::Tiebreaker {
            rule: Tiebreaker::GoalsFor
        }
    );

    let rows = vec![row("a", 7, 10, 5), row("b", 7, 12, 7), row("c", 7, 9, 3)];
    let table = rank_table(
        &[Tiebreaker::GoalsFor, Tiebreaker::GoalDifference],
        rows,
        &[],
        0,
    )
    .unwrap();
    assert_eq!(order(&table), ["b", "a", "c"]);
}

#[test]
fn head_to_head_breaks_a_two_team_tie() {
    let teams = vec![team("a"), team("b"), team("c"), team("d")];
    let results = vec![
        result("a", "b", 1, 0),
        result("c", "a", 2, 0),
        result("a", "d", 2, 0),
        result("b", "c", 2, 1),
        result("b", "d", 1, 0),
        result("d", "c", 1, 0),
    ];

    let base = Table::from_results(&teams, &results, Points::default());
    assert_eq!(base.row(&team("a")).unwrap().points, 6);
    assert_eq!(base.row(&team("b")).unwrap().points, 6);
    assert_eq!(base.row(&team("a")).unwrap().goal_difference(), 1);
    assert_eq!(base.row(&team("b")).unwrap().goal_difference(), 1);
    assert_eq!(base.row(&team("a")).unwrap().goals_for, 3);
    assert_eq!(base.row(&team("b")).unwrap().goals_for, 3);

    let table = rank_table(
        &[
            Tiebreaker::GoalDifference,
            Tiebreaker::GoalsFor,
            Tiebreaker::HeadToHead,
        ],
        base.rows,
        &results,
        0,
    )
    .unwrap();

    assert_eq!(order(&table), ["a", "b", "c", "d"]);
    assert_eq!(
        table.trace.deciding(&team("a")).unwrap().decision,
        TraceDecision::Tiebreaker {
            rule: Tiebreaker::HeadToHead
        }
    );
}

#[test]
fn seeded_draw_is_deterministic() {
    let rows = vec![
        row("a", 5, 0, 0),
        row("b", 5, 0, 0),
        row("c", 5, 0, 0),
        row("d", 5, 0, 0),
    ];

    let first = rank_table(&[Tiebreaker::SeededDraw], rows.clone(), &[], 42).unwrap();
    let second = rank_table(&[Tiebreaker::SeededDraw], rows.clone(), &[], 42).unwrap();
    assert_eq!(first, second);
    assert_eq!(order(&first).len(), 4);

    let other = rank_table(&[Tiebreaker::SeededDraw], rows, &[], 7).unwrap();
    assert_ne!(order(&first), order(&other));
}

#[test]
fn away_goals_rule_can_be_disabled_or_enabled() {
    // Aggregate is 2-2; the first-leg visitor scored one away goal.
    let first_leg = result("t01", "t08", 2, 1);
    let second_leg = result("t08", "t01", 1, 0);

    let disabled = resolve_aggregate(
        &first_leg,
        &second_leg,
        AggregateRules {
            away_goals: false,
            extra_time: false,
            penalties: false,
        },
    );
    assert!(matches!(disabled, Err(RuleError::UnresolvedTie { .. })));

    let enabled = resolve_aggregate(
        &first_leg,
        &second_leg,
        AggregateRules {
            away_goals: true,
            extra_time: false,
            penalties: false,
        },
    )
    .unwrap();

    assert_eq!(enabled.home_aggregate, 2);
    assert_eq!(enabled.away_aggregate, 2);
    assert_eq!(enabled.winner, team("t08"));
    assert_eq!(enabled.decided_by, AggregateDecision::AwayGoals);
}

#[test]
fn extra_time_can_decide_a_two_leg_tie() {
    let first_leg = result("t01", "t08", 2, 0);
    let second_leg = MatchResult {
        home: team("t08"),
        away: team("t01"),
        home_goals: 2,
        away_goals: 1,
        decided_by: DecidedBy::ExtraTime,
        penalties: None,
    };

    let outcome = resolve_aggregate(
        &first_leg,
        &second_leg,
        AggregateRules {
            away_goals: false,
            extra_time: true,
            penalties: true,
        },
    )
    .unwrap();

    assert_eq!(outcome.home_aggregate, 3);
    assert_eq!(outcome.away_aggregate, 2);
    assert_eq!(outcome.winner, team("t01"));
    assert_eq!(outcome.decided_by, AggregateDecision::ExtraTime);
}

#[test]
fn penalties_decide_a_level_tie() {
    let first_leg = result("t01", "t08", 1, 1);
    let second_leg = MatchResult {
        home: team("t08"),
        away: team("t01"),
        home_goals: 1,
        away_goals: 1,
        decided_by: DecidedBy::Penalties,
        penalties: Some((4, 3)),
    };
    let rules = AggregateRules {
        away_goals: true,
        extra_time: true,
        penalties: true,
    };

    let outcome = resolve_aggregate(&first_leg, &second_leg, rules).unwrap();
    assert_eq!(outcome.home_aggregate, 2);
    assert_eq!(outcome.away_aggregate, 2);
    assert_eq!(outcome.winner, team("t08"));
    assert_eq!(outcome.decided_by, AggregateDecision::Penalties);

    let forbidden = resolve_aggregate(
        &first_leg,
        &second_leg,
        AggregateRules {
            penalties: false,
            ..rules
        },
    );
    assert!(matches!(
        forbidden,
        Err(RuleError::InconsistentResult { .. })
    ));

    // A shoot-out can follow a second leg with a winner: what was level was
    // the aggregate, not the second match.
    let first_leg = result("t01", "t08", 1, 0);
    let second_leg = MatchResult {
        home: team("t08"),
        away: team("t01"),
        home_goals: 1,
        away_goals: 0,
        decided_by: DecidedBy::Penalties,
        penalties: Some((3, 4)),
    };

    let outcome = resolve_aggregate(&first_leg, &second_leg, rules).unwrap();
    assert_eq!(outcome.home_aggregate, 1);
    assert_eq!(outcome.away_aggregate, 1);
    assert_eq!(outcome.winner, team("t01"));
    assert_eq!(outcome.decided_by, AggregateDecision::Penalties);
}

#[test]
fn qualification_sources_move_teams_between_phases() {
    let groups_phase = PhaseId::from("groups");
    let league_phase = PhaseId::from("league");
    let knockout_phase = PhaseId::from("knockout");

    let outcomes = vec![
        PhaseOutcome::from_groups(
            groups_phase.clone(),
            vec![
                GroupOutcome {
                    group: 0,
                    ranking: vec![team("g1"), team("g2"), team("g3")],
                },
                GroupOutcome {
                    group: 1,
                    ranking: vec![team("h1"), team("h2"), team("h3")],
                },
            ],
        ),
        PhaseOutcome::from_ranking(
            league_phase.clone(),
            vec![team("l1"), team("l2"), team("l3")],
        ),
        PhaseOutcome::from_knockout(knockout_phase.clone(), team("kw"), team("kr")),
    ];

    let group_winners = resolve_entrants(
        &EntrantSource::GroupWinners {
            phase: groups_phase.clone(),
        },
        &[],
        &outcomes,
    )
    .unwrap();
    assert_eq!(group_winners, vec![team("g1"), team("h1")]);

    let best = resolve_entrants(
        &EntrantSource::BestRanked {
            phase: league_phase.clone(),
            count: 2,
        },
        &[],
        &outcomes,
    )
    .unwrap();
    assert_eq!(best, vec![team("l1"), team("l2")]);

    let ranks = resolve_entrants(
        &EntrantSource::FromPhase {
            phase: league_phase.clone(),
            ranks: RankRange::new(2, 3),
        },
        &[],
        &outcomes,
    )
    .unwrap();
    assert_eq!(ranks, vec![team("l2"), team("l3")]);

    let all = resolve_entrants(&EntrantSource::AllTeams, &[team("x"), team("y")], &[]).unwrap();
    assert_eq!(all, vec![team("x"), team("y")]);

    let rules = vec![
        QualificationRule {
            to: PhaseId::from("playoffs"),
            source: QualificationSource::GroupWinners {
                phase: groups_phase,
            },
        },
        QualificationRule {
            to: PhaseId::from("playoffs"),
            source: QualificationSource::BestRanked {
                phase: league_phase,
                count: 1,
            },
        },
        QualificationRule {
            to: PhaseId::from("playoffs"),
            source: QualificationSource::Winner {
                phase: knockout_phase,
            },
        },
    ];

    let (qualified, trace) =
        resolve_qualification(&PhaseId::from("mix"), &rules, &outcomes).unwrap();

    assert_eq!(
        qualified
            .iter()
            .map(|entrant| entrant.team.as_str())
            .collect::<Vec<_>>(),
        ["g1", "h1", "l1", "kw"]
    );
    assert_eq!(trace.len(), 4);
    assert!(matches!(
        trace.entries[0].decision,
        TraceDecision::Qualification { .. }
    ));
}

#[test]
fn invalid_definitions_are_rejected() {
    let valid = valid_competition().validate();
    assert!(valid.is_ok(), "valid definition rejected: {valid:?}");

    let mut empty = valid_competition();
    empty.phases.clear();
    assert_eq!(empty.validate(), Err(RuleError::NoPhases));

    let mut duplicate = valid_competition();
    duplicate.phases[1].id = duplicate.phases[0].id.clone();
    assert!(matches!(
        duplicate.validate(),
        Err(RuleError::DuplicatePhase(_))
    ));

    let mut no_tiebreakers = valid_competition();
    if let PhaseFormat::League { tiebreakers, .. } = &mut no_tiebreakers.phases[0].format {
        tiebreakers.clear();
    }
    assert!(matches!(
        no_tiebreakers.validate(),
        Err(RuleError::EmptyTiebreakers(_))
    ));

    let mut bad_groups = valid_competition();
    bad_groups.phases.insert(
        1,
        PhaseDefinition {
            id: PhaseId::from("groups"),
            name: "Groups".to_owned(),
            kind: PhaseKind::GroupStage,
            entrants: EntrantSource::FromPhase {
                phase: PhaseId::from("regular"),
                ranks: RankRange::new(1, 8),
            },
            format: PhaseFormat::Groups {
                groups: 2,
                teams_per_group: 4,
                legs: Legs::Single,
                qualifiers_per_group: 5,
                best_thirds: 0,
            },
            qualification: vec![],
        },
    );
    assert!(matches!(
        bad_groups.validate(),
        Err(RuleError::InvalidGroupMath { .. })
    ));

    let mut bad_rank = valid_competition();
    bad_rank.phases[1].entrants = EntrantSource::FromPhase {
        phase: PhaseId::from("regular"),
        ranks: RankRange::new(0, 4),
    };
    assert_eq!(
        bad_rank.validate(),
        Err(RuleError::InvalidRankRange { from: 0, to: 4 })
    );

    let mut unknown_target = valid_competition();
    unknown_target.phases[0].qualification[0].to = PhaseId::from("nope");
    assert!(matches!(
        unknown_target.validate(),
        Err(RuleError::UnknownPhase { .. })
    ));

    let mut kind_mismatch = valid_competition();
    kind_mismatch.phases[0].kind = PhaseKind::Knockout;
    assert!(matches!(
        kind_mismatch.validate(),
        Err(RuleError::PhaseKindMismatch { .. })
    ));

    let mut forward_reference = valid_competition();
    forward_reference.phases[0].entrants = EntrantSource::FromPhase {
        phase: PhaseId::from("final"),
        ranks: RankRange::new(1, 2),
    };
    assert!(matches!(
        forward_reference.validate(),
        Err(RuleError::ForwardReference { .. })
    ));

    let mut bad_knockout = valid_competition();
    bad_knockout.phases[1].format = PhaseFormat::Knockout {
        legs: Legs::Single,
        aggregate: Aggregate::Total,
        away_goals: false,
        extra_time: true,
        penalties: true,
        seeding: Seeding::Standard,
    };
    assert!(matches!(
        bad_knockout.validate(),
        Err(RuleError::InvalidAggregate { .. })
    ));
}

#[test]
fn definitions_round_trip_through_json() {
    let definition = valid_competition();
    let json = serde_json::to_value(&definition).unwrap();

    assert_eq!(json["id"], "liga");
    assert_eq!(json["phases"][0]["format"]["kind"], "league");
    assert_eq!(json["phases"][0]["format"]["legs"], "single");
    assert_eq!(
        json["phases"][0]["format"]["tiebreakers"][0],
        "goal_difference"
    );
    assert_eq!(json["phases"][1]["format"]["kind"], "knockout");
    assert_eq!(json["phases"][1]["entrants"]["kind"], "from_phase");

    let decoded: CompetitionDefinition = serde_json::from_value(json).unwrap();
    assert_eq!(decoded, definition);
}
