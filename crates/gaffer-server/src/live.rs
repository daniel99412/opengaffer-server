//! Interactive "Match Day" requests: `match.start` and `match.resume`.
//!
//! A human manager starts a fixture at kick-off, then advances it in segments
//! of at most 15 minutes. At any pause the manager may substitute (up to three
//! players), change mentality and change formation; the changes apply to the
//! next segment. A segment pauses early on a goal, red card or injury so the
//! manager can react immediately, unless `pause_on_events` is `false` (Play
//! mode), in which case it runs the full requested minutes. Every response
//! carries a deterministic `pitch` snapshot for the client's 2D view.
//!
//! The complete resumable state lives in `world.live_matches.state_json`, so a
//! crash between segments never loses the interactive match. Finishing is
//! atomic: the merged result insert and the live-row delete share one
//! transaction. Standings, discipline and finances are deliberately left to
//! `world.advance`, exactly like an AI fixture.

use std::collections::HashSet;

use chrono::Utc;
use gaffer_db::{Database, Fixture, NewMatchResult, Player};
use gaffer_sim::{
    Formation, MatchEvent, MatchInput, MatchState, MatchTactics, Mentality, PlayerSnapshot,
    SegmentInput, SegmentReport, SideTactics, SimError, TeamSnapshot, merge_segments,
    simulate_segment,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["match.start", "match.resume"];

/// Maximum substitutions a manager may make during a match.
const MAX_SUBS: usize = 3;

/// Longest segment the client may request in one resume.
const MAX_SEGMENT_MINUTES: u8 = 15;

/// Default segment length when `minutes` is omitted.
const DEFAULT_SEGMENT_MINUTES: u8 = 5;

/// Returns whether `name` is an interactive match request.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers an interactive match request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "match.start" => match_start(db, args).await,
        "match.resume" => match_resume(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// The complete state persisted between segments.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LiveState {
    /// Season the fixture belongs to.
    season_id: String,
    /// Deterministic match seed.
    seed: u64,
    /// Match minute reached so far (`0` at kick-off).
    minute: u8,
    /// Home current eleven.
    home: TeamSnapshot,
    /// Away current eleven.
    away: TeamSnapshot,
    /// Home players left on the bench.
    home_bench: Vec<PlayerSnapshot>,
    /// Away players left on the bench.
    away_bench: Vec<PlayerSnapshot>,
    /// Home tactics for the next segment.
    home_tactics: SideTactics,
    /// Away tactics for the next segment.
    away_tactics: SideTactics,
    /// Club whose bench the manager controls.
    controlled_club_id: String,
    /// Cumulative score and discipline.
    state: MatchState,
    /// Simulated segments so far.
    segments: Vec<SegmentReport>,
    /// Substitutions already used.
    subs_used: u8,
}

/// Seats and lease owned by one session.
struct Auth {
    /// Whether the session owns an unexpired host lease.
    leased: bool,
    /// Clubs whose human seat the session owns.
    seats: Vec<String>,
}

async fn match_start(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let fixture_id = required_str(args, "fixture_id")?;
    let (session, _account) = crate::session::authenticate(db, token_arg(args)?).await?;

    crate::market::ensure_world(db, world_id).await?;

    let fixture = db
        .load_fixture(world_id, fixture_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("fixture not found: {fixture_id}")))?;

    let auth = auth_snapshot(db, world_id, &session.id).await?;
    let controlled_club_id = controlled_club(&auth, &fixture)?;

    let home_club = db
        .load_club(world_id, &fixture.home_club_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("club not found: {}", fixture.home_club_id))
        })?;
    let away_club = db
        .load_club(world_id, &fixture.away_club_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("club not found: {}", fixture.away_club_id))
        })?;

    // Starting twice is idempotent: return the persisted current state.
    if let Some(live) = db.load_live_match(world_id, fixture_id).await? {
        let state = decode_state(&live.state_json)?;
        return Ok(in_play_response(
            world_id,
            &fixture,
            &state,
            &home_club.name,
            &away_club.name,
            &[],
        ));
    }

    if db.load_match_result(world_id, fixture_id).await?.is_some() {
        return Err(RequestError::conflict(
            "fixture has already been played",
            json!({ "fixture_id": fixture_id }),
        ));
    }

    let season = db
        .load_season(world_id, &fixture.season_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("season not found: {}", fixture.season_id))
        })?;

    let (home_xi, home_bench, home_formation) =
        build_match_side(db, world_id, &fixture.season_id, &home_club).await?;
    let (away_xi, away_bench, away_formation) =
        build_match_side(db, world_id, &fixture.season_id, &away_club).await?;

    let state = LiveState {
        season_id: fixture.season_id.clone(),
        seed: crate::advance::match_seed(world_id, &fixture.season_id, season.seed, &fixture),
        minute: 0,
        home: TeamSnapshot {
            id: home_club.id.clone(),
            name: home_club.name.clone(),
            players: home_xi,
        },
        away: TeamSnapshot {
            id: away_club.id.clone(),
            name: away_club.name.clone(),
            players: away_xi,
        },
        home_bench,
        away_bench,
        home_tactics: SideTactics::new(Mentality::Balanced, home_formation),
        away_tactics: SideTactics::new(Mentality::Balanced, away_formation),
        controlled_club_id,
        state: MatchState::default(),
        segments: Vec::new(),
        subs_used: 0,
    };

    let state_json = serde_json::to_value(&state).map_err(|error| {
        RequestError::Internal(format!("cannot serialise live match state: {error}"))
    })?;
    db.save_live_match(world_id, fixture_id, &state_json)
        .await?;

    Ok(in_play_response(
        world_id,
        &fixture,
        &state,
        &home_club.name,
        &away_club.name,
        &[],
    ))
}

async fn match_resume(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let fixture_id = required_str(args, "fixture_id")?;
    let (session, _account) = crate::session::authenticate(db, token_arg(args)?).await?;
    let minutes = minutes_arg(args)?;
    let pause_on_events = pause_on_events_arg(args)?;

    crate::market::ensure_world(db, world_id).await?;

    let fixture = db
        .load_fixture(world_id, fixture_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("fixture not found: {fixture_id}")))?;

    let Some(live) = db.load_live_match(world_id, fixture_id).await? else {
        if db.load_match_result(world_id, fixture_id).await?.is_some() {
            return Err(RequestError::conflict(
                "fixture has already been played",
                json!({ "fixture_id": fixture_id }),
            ));
        }
        return Err(RequestError::not_found(format!(
            "no live match for fixture: {fixture_id}"
        )));
    };

    let mut state = decode_state(&live.state_json)?;

    let auth = auth_snapshot(db, world_id, &session.id).await?;
    if !(auth.leased || auth.seats.contains(&state.controlled_club_id)) {
        return Err(RequestError::not_your_club(
            "session does not control this live match",
        ));
    }

    let substitutions = parse_substitutions(args)?;
    let formation = parse_formation(args)?.unwrap_or_else(|| {
        controlled_tactics(&state, &fixture)
            .map(|tactics| tactics.formation)
            .unwrap_or_default()
    });
    let mentality = parse_mentality(args)?.unwrap_or_else(|| {
        controlled_tactics(&state, &fixture)
            .map(|tactics| tactics.mentality)
            .unwrap_or_default()
    });

    let total_subs = usize::from(state.subs_used) + substitutions.len();
    if total_subs > MAX_SUBS {
        return Err(RequestError::invalid_args(format!(
            "at most {MAX_SUBS} substitutions are allowed"
        )));
    }

    apply_substitutions(&mut state, &fixture, &substitutions)?;
    state.subs_used = u8::try_from(total_subs).unwrap_or(u8::try_from(MAX_SUBS).unwrap_or(3));

    // A dismissed or injured player who was not substituted leaves the pitch
    // before the next segment. Players hurt inside the coming segment are
    // flagged in `state` and can be substituted on the following resume.
    prune_unavailable(&mut state.home.players, &state.state);
    prune_unavailable(&mut state.away.players, &state.state);
    if state.home.players.len() < 7 || state.away.players.len() < 7 {
        return Err(RequestError::invalid_args(
            "a side has fewer than seven available players",
        ));
    }

    let new_tactics = SideTactics::new(mentality, formation);
    let controlled_home = state.controlled_club_id == fixture.home_club_id;
    if controlled_home {
        state.home_tactics = new_tactics;
    } else {
        state.away_tactics = new_tactics;
    }

    let start_minute = state.minute;
    let end_minute = start_minute.saturating_add(minutes).min(90);
    let segment = simulate_segment(&SegmentInput {
        input: MatchInput {
            home: state.home.clone(),
            away: state.away.clone(),
            seed: state.seed,
        },
        state: state.state.clone(),
        tactics: MatchTactics {
            home: state.home_tactics,
            away: state.away_tactics,
        },
        start_minute,
        end_minute,
        pause_on_key_event: pause_on_events,
    })
    .map_err(sim_error)?;

    state.state = segment.state.clone();
    state.minute = segment.end_minute;
    state.segments.push(segment.clone());

    let home_name = state.home.name.clone();
    let away_name = state.away.name.clone();

    if state.minute >= 90 {
        let input = MatchInput {
            home: state.home.clone(),
            away: state.away.clone(),
            seed: state.seed,
        };
        let report = merge_segments(&state.segments, &input)
            .map_err(|error| RequestError::Internal(format!("match merge failed: {error}")))?;
        let report_json = serde_json::to_value(&report).map_err(|error| {
            RequestError::Internal(format!("cannot serialise match report: {error}"))
        })?;

        db.finish_live_match(
            world_id,
            fixture_id,
            &NewMatchResult {
                fixture_id: fixture.id.clone(),
                home_goals: i16::from(report.home_goals),
                away_goals: i16::from(report.away_goals),
                report_json,
                digest: report.trace_hash.clone(),
            },
        )
        .await?;

        return Ok(finished_response(
            world_id,
            &fixture,
            &state,
            &report,
            &segment.events,
            &home_name,
            &away_name,
        ));
    }

    let state_json = serde_json::to_value(&state).map_err(|error| {
        RequestError::Internal(format!("cannot serialise live match state: {error}"))
    })?;
    db.save_live_match(world_id, fixture_id, &state_json)
        .await?;

    Ok(in_play_response(
        world_id,
        &fixture,
        &state,
        &home_name,
        &away_name,
        &segment.events,
    ))
}

fn finished_response(
    world_id: &str,
    fixture: &Fixture,
    state: &LiveState,
    report: &gaffer_sim::MatchReport,
    new_events: &[MatchEvent],
    home_name: &str,
    away_name: &str,
) -> Value {
    let tactics = controlled_tactics(state, fixture).unwrap_or_default();
    let controlled_home = state.controlled_club_id == fixture.home_club_id;
    let bench = if controlled_home {
        &state.home_bench
    } else {
        &state.away_bench
    };

    json!({
        "world_id": world_id,
        "fixture_id": &fixture.id,
        "status": "finished",
        "minute": 90,
        "home_club_id": &fixture.home_club_id,
        "home_club_name": home_name,
        "away_club_id": &fixture.away_club_id,
        "away_club_name": away_name,
        "home_goals": report.home_goals,
        "away_goals": report.away_goals,
        "events": &report.events,
        "new_events": new_events,
        "home_lineup": lineup_value(&state.home.players),
        "away_lineup": lineup_value(&state.away.players),
        "bench": lineup_value(bench),
        "subs_left": usize::from(u8::try_from(MAX_SUBS).unwrap_or(3)).saturating_sub(usize::from(state.subs_used)),
        "subs_used": state.subs_used,
        "booked": &state.state.booked,
        "sent_off": &state.state.sent_off,
        "injured": &state.state.injured,
        "formation": tactics.formation.label(),
        "mentality": tactics.mentality.label(),
        "pitch": pitch_value(world_id, fixture, state),
        "report": report,
    })
}

fn in_play_response(
    world_id: &str,
    fixture: &Fixture,
    state: &LiveState,
    home_name: &str,
    away_name: &str,
    new_events: &[MatchEvent],
) -> Value {
    let tactics = controlled_tactics(state, fixture).unwrap_or_default();
    let controlled_home = state.controlled_club_id == fixture.home_club_id;
    let bench = if controlled_home {
        &state.home_bench
    } else {
        &state.away_bench
    };

    json!({
        "world_id": world_id,
        "fixture_id": &fixture.id,
        "status": "in_play",
        "minute": state.minute,
        "home_club_id": &fixture.home_club_id,
        "home_club_name": home_name,
        "away_club_id": &fixture.away_club_id,
        "away_club_name": away_name,
        "home_goals": state.state.home_goals,
        "away_goals": state.state.away_goals,
        "events": all_events(state),
        "new_events": new_events,
        "home_lineup": lineup_value(&state.home.players),
        "away_lineup": lineup_value(&state.away.players),
        "bench": lineup_value(bench),
        "subs_left": usize::from(u8::try_from(MAX_SUBS).unwrap_or(3)).saturating_sub(usize::from(state.subs_used)),
        "subs_used": state.subs_used,
        "booked": &state.state.booked,
        "sent_off": &state.state.sent_off,
        "injured": &state.state.injured,
        "formation": tactics.formation.label(),
        "mentality": tactics.mentality.label(),
        "pitch": pitch_value(world_id, fixture, state),
    })
}

/// Builds the deterministic 2D pitch snapshot for the current live state.
fn pitch_value(world_id: &str, fixture: &Fixture, state: &LiveState) -> Value {
    let events = all_events(state);
    crate::pitch::pitch_snapshot(&crate::pitch::PitchContext {
        world_id,
        fixture_id: &fixture.id,
        seed: state.seed,
        minute: state.minute,
        home_formation: state.home_tactics.formation,
        away_formation: state.away_tactics.formation,
        home_players: &state.home.players,
        away_players: &state.away.players,
        home_goals: state.state.home_goals,
        away_goals: state.state.away_goals,
        sent_off: &state.state.sent_off,
        injured: &state.state.injured,
        events: &events,
    })
}

fn all_events(state: &LiveState) -> Vec<MatchEvent> {
    let mut events: Vec<MatchEvent> = state
        .segments
        .iter()
        .flat_map(|segment| segment.events.iter().cloned())
        .collect();
    events.sort_by_key(|event| event.minute);
    events
}

fn lineup_value(players: &[PlayerSnapshot]) -> Vec<Value> {
    players
        .iter()
        .map(|player| {
            json!({
                "player_id": &player.id,
                "player_name": &player.name,
                "position": player.position,
                "ability": player.ability,
            })
        })
        .collect()
}

fn controlled_tactics(state: &LiveState, fixture: &Fixture) -> Option<SideTactics> {
    if state.controlled_club_id == fixture.home_club_id {
        Some(state.home_tactics)
    } else if state.controlled_club_id == fixture.away_club_id {
        Some(state.away_tactics)
    } else {
        None
    }
}

fn decode_state(value: &Value) -> Result<LiveState, RequestError> {
    serde_json::from_value(value.clone())
        .map_err(|error| RequestError::Internal(format!("cannot read live match state: {error}")))
}

fn sim_error(error: SimError) -> RequestError {
    match &error {
        SimError::InvalidLineup { .. } | SimError::InvalidSegmentRange { .. } => {
            RequestError::invalid_args(error.to_string())
        }
        _ => RequestError::Internal(format!("segment simulation failed: {error}")),
    }
}

/// Removes dismissed and injured players from an eleven.
fn prune_unavailable(players: &mut Vec<PlayerSnapshot>, state: &MatchState) {
    players.retain(|player| {
        !state.sent_off.iter().any(|id| id == &player.id)
            && !state.injured.iter().any(|id| id == &player.id)
    });
}

/// Builds a club's explicit eleven and bench.
///
/// Saved tactics are honoured when the saved eleven still names eleven distinct
/// available players; otherwise the engine's deterministic best XI is used.
/// Injured, suspended and banned players are left out of both the eleven and the
/// bench.
async fn build_match_side(
    db: &Database,
    world_id: &str,
    season_id: &str,
    club: &gaffer_db::Club,
) -> Result<(Vec<PlayerSnapshot>, Vec<PlayerSnapshot>, Formation), RequestError> {
    let players = db.list_players(world_id, &club.id).await?;
    if players.len() < 11 {
        return Err(RequestError::Internal(format!(
            "club {} has only {} contracted players",
            club.id,
            players.len()
        )));
    }

    let injured: HashSet<String> = db
        .list_unavailable_players(world_id, &club.id)
        .await?
        .into_iter()
        .map(|entry| entry.player_id)
        .collect();
    let banned: HashSet<String> = db
        .list_player_bans(world_id, season_id, &club.id)
        .await?
        .into_iter()
        .map(|ban| ban.player_id)
        .collect();
    let unavailable: HashSet<String> = injured.union(&banned).cloned().collect();

    let available: Vec<&Player> = players
        .iter()
        .filter(|player| !unavailable.contains(&player.id))
        .collect();
    if available.len() < 11 {
        return Err(RequestError::Internal(format!(
            "club {} has only {} available players",
            club.id,
            available.len()
        )));
    }

    let tactics = db.load_club_tactics(world_id, &club.id).await?;
    let formation = tactics
        .as_ref()
        .and_then(|tactics| Formation::from_label(&tactics.formation))
        .unwrap_or_default();

    let starters: Vec<PlayerSnapshot> = match tactics.as_ref().and_then(|tactics| {
        crate::advance::select_stored_eleven(&tactics.lineup, &players, &unavailable)
    }) {
        Some(lineup) => lineup
            .into_iter()
            .map(crate::advance::snapshot_player)
            .collect(),
        None => {
            let snapshot = TeamSnapshot {
                id: club.id.clone(),
                name: club.name.clone(),
                players: available
                    .iter()
                    .map(|player| crate::advance::snapshot_player(player))
                    .collect(),
            };
            gaffer_sim::select_best_xi(&snapshot)
        }
    };

    let starter_ids: HashSet<&str> = starters.iter().map(|player| player.id.as_str()).collect();
    let bench = available
        .iter()
        .filter(|player| !starter_ids.contains(player.id.as_str()))
        .map(|player| crate::advance::snapshot_player(player))
        .collect();

    Ok((starters, bench, formation))
}

/// Loads the seats and lease the session currently owns.
async fn auth_snapshot(
    db: &Database,
    world_id: &str,
    session_id: &str,
) -> Result<Auth, RequestError> {
    let seats = db.list_seats(world_id).await?;
    let owned: Vec<String> = seats
        .iter()
        .filter(|seat| {
            seat.status == "human" && seat.manager_session_id.as_deref() == Some(session_id)
        })
        .map(|seat| seat.club_id.clone())
        .collect();

    let now = Utc::now();
    let lease = db.load_lease(world_id).await?;
    let leased = lease
        .as_ref()
        .is_some_and(|lease| lease.owner_session_id == session_id && lease.expires_at > now);

    if leased || !owned.is_empty() {
        Ok(Auth {
            leased,
            seats: owned,
        })
    } else {
        Err(RequestError::lease_required(
            "claim a club seat or acquire the world host lease first",
        ))
    }
}

fn controlled_club(auth: &Auth, fixture: &Fixture) -> Result<String, RequestError> {
    if auth.seats.iter().any(|club| club == &fixture.home_club_id) {
        return Ok(fixture.home_club_id.clone());
    }
    if auth.seats.iter().any(|club| club == &fixture.away_club_id) {
        return Ok(fixture.away_club_id.clone());
    }
    if auth.leased {
        // A host managing an AI fixture operates the home dugout.
        return Ok(fixture.home_club_id.clone());
    }

    Err(RequestError::not_your_club(
        "session does not control either club in this fixture",
    ))
}

/// Applies validated substitutions to the controlled XI.
fn apply_substitutions(
    state: &mut LiveState,
    fixture: &Fixture,
    substitutions: &[(String, String)],
) -> Result<(), RequestError> {
    if substitutions.is_empty() {
        return Ok(());
    }

    let controlled_home = state.controlled_club_id == fixture.home_club_id;
    let (xi, bench) = if controlled_home {
        (&mut state.home.players, &mut state.home_bench)
    } else {
        (&mut state.away.players, &mut state.away_bench)
    };

    let xi_ids: HashSet<&str> = xi.iter().map(|player| player.id.as_str()).collect();
    let bench_ids: HashSet<&str> = bench.iter().map(|player| player.id.as_str()).collect();
    let sent_off = &state.state.sent_off;
    let injured = &state.state.injured;

    let mut seen_out: HashSet<&str> = HashSet::new();
    let mut seen_in: HashSet<&str> = HashSet::new();

    for (out, incoming) in substitutions {
        if out == incoming {
            return Err(RequestError::invalid_args(
                "a substitution cannot bring on the player coming off",
            ));
        }
        if !xi_ids.contains(out.as_str()) {
            return Err(RequestError::invalid_args(format!(
                "substituted player {out} is not in the current eleven"
            )));
        }
        if !bench_ids.contains(incoming.as_str()) {
            return Err(RequestError::invalid_args(format!(
                "incoming player {incoming} is not on the bench"
            )));
        }
        if !seen_out.insert(out.as_str()) || !seen_in.insert(incoming.as_str()) {
            return Err(RequestError::invalid_args(
                "substitutions cannot repeat a player",
            ));
        }
        if sent_off.iter().any(|id| id == out) {
            return Err(RequestError::invalid_args(
                "a sent-off player cannot be substituted",
            ));
        }
        if sent_off.iter().any(|id| id == incoming) || injured.iter().any(|id| id == incoming) {
            return Err(RequestError::invalid_args(
                "an injured or sent-off player cannot come on",
            ));
        }
    }

    for (out, incoming) in substitutions {
        let incoming_player = bench
            .iter()
            .find(|player| &player.id == incoming)
            .cloned()
            .ok_or_else(|| {
                RequestError::invalid_args(format!(
                    "incoming player {incoming} is not on the bench"
                ))
            })?;
        let index = xi
            .iter()
            .position(|player| &player.id == out)
            .ok_or_else(|| {
                RequestError::invalid_args(format!(
                    "substituted player {out} is not in the current eleven"
                ))
            })?;
        xi[index] = incoming_player;
        bench.retain(|player| &player.id != incoming);
    }

    Ok(())
}

fn minutes_arg(args: &Value) -> Result<u8, RequestError> {
    let Some(value) = args.get("minutes") else {
        return Ok(DEFAULT_SEGMENT_MINUTES);
    };
    if value.is_null() {
        return Ok(DEFAULT_SEGMENT_MINUTES);
    }
    let minutes = value.as_u64().ok_or_else(|| {
        RequestError::invalid_args("`minutes` must be an integer between 1 and 15")
    })?;
    if !(1..=u64::from(MAX_SEGMENT_MINUTES)).contains(&minutes) {
        return Err(RequestError::invalid_args(format!(
            "`minutes` must be between 1 and {MAX_SEGMENT_MINUTES}"
        )));
    }
    Ok(u8::try_from(minutes).unwrap_or(MAX_SEGMENT_MINUTES))
}

fn pause_on_events_arg(args: &Value) -> Result<bool, RequestError> {
    match args.get("pause_on_events") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(RequestError::invalid_args(
            "`pause_on_events` must be a boolean when present",
        )),
    }
}

fn parse_substitutions(args: &Value) -> Result<Vec<(String, String)>, RequestError> {
    let Some(value) = args.get("substitutions") else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let Some(items) = value.as_array() else {
        return Err(RequestError::invalid_args(
            "`substitutions` must be an array when present",
        ));
    };
    if items.len() > MAX_SUBS {
        return Err(RequestError::invalid_args(format!(
            "at most {MAX_SUBS} substitutions are allowed"
        )));
    }

    let mut substitutions = Vec::with_capacity(items.len());
    for item in items {
        let out = item
            .get("out_player_id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                RequestError::invalid_args("each substitution needs a non-empty `out_player_id`")
            })?;
        let incoming = item
            .get("in_player_id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                RequestError::invalid_args("each substitution needs a non-empty `in_player_id`")
            })?;
        substitutions.push((out.to_owned(), incoming.to_owned()));
    }

    Ok(substitutions)
}

fn parse_formation(args: &Value) -> Result<Option<Formation>, RequestError> {
    let Some(label) = optional_text(args, "formation")? else {
        return Ok(None);
    };
    if !crate::tactics::FORMATIONS.contains(&label.as_str()) {
        return Err(RequestError::invalid_args(format!(
            "`formation` must be one of {}",
            crate::tactics::FORMATIONS.join(", ")
        )));
    }
    Formation::from_label(&label)
        .map(Some)
        .ok_or_else(|| RequestError::invalid_args(format!("unknown formation `{label}`")))
}

fn parse_mentality(args: &Value) -> Result<Option<Mentality>, RequestError> {
    let Some(label) = optional_text(args, "mentality")? else {
        return Ok(None);
    };
    Mentality::from_label(&label).map(Some).ok_or_else(|| {
        RequestError::invalid_args("`mentality` must be defensive, balanced or attacking")
    })
}

fn optional_text(args: &Value, key: &str) -> Result<Option<String>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim().to_owned())),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string when present"
        ))),
    }
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn token_arg(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
