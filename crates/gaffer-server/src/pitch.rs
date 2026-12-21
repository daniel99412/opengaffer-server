//! Deterministic 2D pitch snapshot for interactive matches.
//!
//! The client renders a simple top-down pitch from this snapshot. Everything
//! here is pure: the same match state (teams, seed, minute, formations,
//! lineups, score and recent events) always produces the exact same snapshot
//! for both managers of the fixture.

use gaffer_sim::{Formation, MatchEvent, PlayerSnapshot, Position};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Salt separating the possession stream from the pitch fingerprint.
const POSSESSION_SALT: u64 = 0x9E37_79B9_7F4A_7C15;
/// Salt separating the ball x drift from other streams.
const BALL_X_SALT: u64 = 0xD1B5_4A32_D192_ED03;
/// Salt separating the ball y drift from other streams.
const BALL_Y_SALT: u64 = 0x94D0_49BB_1331_11EB;
/// Salt separating home player drift from other streams.
const HOME_SIDE_SALT: u64 = 0xA076_1D64_78BD_642F;
/// Salt separating away player drift from other streams.
const AWAY_SIDE_SALT: u64 = 0xE703_7ED1_A0B4_28DB;
/// Salt separating x drift from y drift.
const DRIFT_X_SALT: u64 = 0x8EBC_6AF0_9C88_C6E3;
/// Salt separating y drift from x drift.
const DRIFT_Y_SALT: u64 = 0x5899_65CC_7537_4CC3;

/// Inputs needed to build a deterministic pitch snapshot.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PitchContext<'a> {
    /// Owning world.
    pub world_id: &'a str,
    /// Fixture being played.
    pub fixture_id: &'a str,
    /// Deterministic match seed.
    pub seed: u64,
    /// Current match minute (`0..=90`).
    pub minute: u8,
    /// Home formation.
    pub home_formation: Formation,
    /// Away formation.
    pub away_formation: Formation,
    /// Home lineup as persisted in the live state.
    pub home_players: &'a [PlayerSnapshot],
    /// Away lineup as persisted in the live state.
    pub away_players: &'a [PlayerSnapshot],
    /// Home goals so far.
    pub home_goals: u8,
    /// Away goals so far.
    pub away_goals: u8,
    /// Sent-off player ids.
    pub sent_off: &'a [String],
    /// Injured player ids.
    pub injured: &'a [String],
    /// Events already played in the match.
    pub events: &'a [MatchEvent],
}

/// One formation slot before any player is assigned to it.
#[derive(Debug, Clone, Copy)]
struct Slot {
    /// Line role this slot prefers when assigning players.
    role: Position,
    /// Home x coordinate (home attacks toward `x = 100`).
    x: f64,
    /// Across-the-pitch y coordinate.
    y: f64,
}

/// Builds the `pitch` object returned by `match.start` and `match.resume`.
pub(crate) fn pitch_snapshot(context: &PitchContext<'_>) -> Value {
    let home_players: Vec<&PlayerSnapshot> = context
        .home_players
        .iter()
        .filter(|player| is_available(player, context))
        .collect();
    let away_players: Vec<&PlayerSnapshot> = context
        .away_players
        .iter()
        .filter(|player| is_available(player, context))
        .collect();

    let base = state_fingerprint(context, &home_players, &away_players);
    let minute = u64::from(context.minute);

    let possession_home = home_has_possession(context, &home_players, &away_players, base);

    let mut players = Vec::with_capacity(home_players.len() + away_players.len());
    let mut seen: Vec<&str> = Vec::with_capacity(players.capacity());

    let home_slots = formation_slots(context.home_formation);
    append_team(
        &mut players,
        &mut seen,
        "home",
        &home_players,
        &home_slots,
        base,
        minute,
        true,
    );
    let away_slots = formation_slots(context.away_formation);
    append_team(
        &mut players,
        &mut seen,
        "away",
        &away_players,
        &away_slots,
        base,
        minute,
        false,
    );

    let frame = splitmix64(base ^ minute.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let ball_x_base = if possession_home { 62.0 } else { 38.0 };
    let ball_x = clamp_coord(ball_x_base + unit(splitmix64(frame ^ BALL_X_SALT)) * 10.0);
    let ball_y = clamp_coord(50.0 + unit(splitmix64(frame ^ BALL_Y_SALT)) * 25.0);

    json!({
        "minute": context.minute,
        "ball": { "x": ball_x, "y": ball_y },
        "possession": if possession_home { "home" } else { "away" },
        "players": players,
    })
}

/// Appends one team's assigned players to the snapshot.
#[allow(clippy::too_many_arguments)]
fn append_team<'a>(
    out: &mut Vec<Value>,
    seen: &mut Vec<&'a str>,
    team: &str,
    players: &[&'a PlayerSnapshot],
    slots: &[Slot],
    base: u64,
    minute: u64,
    home: bool,
) {
    let mut used = vec![false; players.len()];
    let side_salt = if home { HOME_SIDE_SALT } else { AWAY_SIDE_SALT };

    for (slot_index, slot) in slots.iter().enumerate() {
        let preferred = players
            .iter()
            .enumerate()
            .position(|(index, player)| !used[index] && player.position == slot.role);
        let fallback = players
            .iter()
            .enumerate()
            .position(|(index, _)| !used[index]);
        let Some(index) = preferred.or(fallback) else {
            break;
        };
        used[index] = true;

        let player = players[index];
        if seen.contains(&player.id.as_str()) {
            continue;
        }
        seen.push(player.id.as_str());

        let (amplitude_x, amplitude_y) = match slot.role {
            Position::Goalkeeper => (1.2, 2.5),
            Position::Defender => (3.5, 5.0),
            Position::Midfielder => (4.5, 6.5),
            Position::Forward => (4.5, 5.5),
        };

        let drift_seed = splitmix64(
            base ^ fnv1a(player.id.as_bytes()).rotate_left(17)
                ^ minute.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ side_salt
                ^ (slot_index as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93),
        );
        let dx = unit(splitmix64(drift_seed ^ DRIFT_X_SALT)) * amplitude_x;
        let dy = unit(splitmix64(drift_seed ^ DRIFT_Y_SALT)) * amplitude_y;

        let base_x = if home { slot.x } else { 100.0 - slot.x };
        let x = clamp_coord(base_x + dx);
        let y = clamp_coord(slot.y + dy);

        out.push(json!({
            "player_id": &player.id,
            "team": team,
            "x": x,
            "y": y,
            "role": role_label(player.position),
        }));
    }
}

/// Returns whether a player is currently able to be on the pitch.
fn is_available(player: &PlayerSnapshot, context: &PitchContext<'_>) -> bool {
    !context.sent_off.iter().any(|id| id == &player.id)
        && !context.injured.iter().any(|id| id == &player.id)
}

/// Returns the protocol role label for a player position.
fn role_label(position: Position) -> &'static str {
    match position {
        Position::Goalkeeper => "gk",
        Position::Defender => "def",
        Position::Midfielder => "mid",
        Position::Forward => "fwd",
    }
}

/// Returns the deterministic formation slot layout for the home side.
fn formation_slots(formation: Formation) -> Vec<Slot> {
    let lines: &[(Position, usize, f64)] = match formation {
        Formation::F442 => &[
            (Position::Goalkeeper, 1, 6.0),
            (Position::Defender, 4, 23.0),
            (Position::Midfielder, 4, 47.0),
            (Position::Forward, 2, 69.0),
        ],
        Formation::F433 => &[
            (Position::Goalkeeper, 1, 6.0),
            (Position::Defender, 4, 24.0),
            (Position::Midfielder, 3, 48.0),
            (Position::Forward, 3, 69.0),
        ],
        Formation::F352 => &[
            (Position::Goalkeeper, 1, 6.0),
            (Position::Defender, 3, 23.0),
            (Position::Midfielder, 5, 47.0),
            (Position::Forward, 2, 69.0),
        ],
        Formation::F4231 => &[
            (Position::Goalkeeper, 1, 6.0),
            (Position::Defender, 4, 23.0),
            (Position::Midfielder, 2, 40.0),
            (Position::Midfielder, 3, 57.0),
            (Position::Forward, 1, 72.0),
        ],
        Formation::F532 => &[
            (Position::Goalkeeper, 1, 6.0),
            (Position::Defender, 5, 20.0),
            (Position::Midfielder, 3, 45.0),
            (Position::Forward, 2, 67.0),
        ],
    };

    let mut slots = Vec::with_capacity(11);
    for &(role, count, x) in lines {
        let ys = line_y_positions(count);
        for y in ys {
            slots.push(Slot { role, x, y });
        }
    }
    slots
}

/// Evenly spreads `count` slots across the pitch width.
fn line_y_positions(count: usize) -> Vec<f64> {
    match count {
        0 => Vec::new(),
        1 => vec![50.0],
        2 => vec![36.0, 64.0],
        n => {
            let margin = if n >= 5 { 14.0 } else { 20.0 };
            let span = 100.0 - 2.0 * margin;
            let step = span / (n as f64 - 1.0);
            (0..n).map(|index| margin + step * index as f64).collect()
        }
    }
}

/// Decides which side has possession from a stable state fingerprint.
fn home_has_possession(
    context: &PitchContext<'_>,
    home_players: &[&PlayerSnapshot],
    away_players: &[&PlayerSnapshot],
    base: u64,
) -> bool {
    let home_rating = team_rating(home_players, context.home_formation);
    let away_rating = team_rating(away_players, context.away_formation);
    let edge = (home_rating - away_rating) / (home_rating + away_rating).max(1.0);
    let jitter = unit(splitmix64(base ^ POSSESSION_SALT)) * 0.06;
    let home_share = 0.5 + edge.clamp(-1.0, 1.0) * 0.30 + 0.02 + jitter;
    home_share >= 0.5
}

/// Rough on-pitch rating used only to pick possession.
fn team_rating(players: &[&PlayerSnapshot], formation: Formation) -> f64 {
    let raw: f64 = players
        .iter()
        .map(|player| {
            let weight = match player.position {
                Position::Goalkeeper => 0.4,
                Position::Defender => 0.9,
                Position::Midfielder => 1.1,
                Position::Forward => 1.2,
            };
            f64::from(player.ability) * weight
        })
        .sum();
    let (attack, _) = formation.modifiers();
    raw * attack
}

/// Hashes the complete match state that fixes the snapshot.
fn state_fingerprint(
    context: &PitchContext<'_>,
    home_players: &[&PlayerSnapshot],
    away_players: &[&PlayerSnapshot],
) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(b"opengaffer.pitch.v1\0");
    hasher.update(context.world_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(context.fixture_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(context.seed.to_le_bytes());
    hasher.update(context.home_formation.label().as_bytes());
    hasher.update(b"\0");
    hasher.update(context.away_formation.label().as_bytes());
    hasher.update(b"\0");

    for side in [home_players, away_players] {
        for player in side {
            hasher.update(player.id.as_bytes());
            hasher.update(b"\0");
            hasher.update(role_label(player.position).as_bytes());
            hasher.update(b"\0");
            hasher.update([player.ability]);
            hasher.update(b"\0");
        }
        hasher.update(b"|");
    }

    hasher.update([context.home_goals, context.away_goals]);
    for event in context.events.iter().rev().take(8).rev() {
        hasher.update([event.minute]);
        if let Ok(serialised) = serde_json::to_vec(event) {
            hasher.update(serialised);
        }
        hasher.update(b";");
    }

    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(bytes)
}

/// Clamps to the pitch and rounds to one decimal, rejecting non-finite values.
fn clamp_coord(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value.clamp(0.0, 100.0) * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// FNV-1a 64-bit hash for short strings and ids.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// SplitMix64 finalizer.
fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// Maps a hash to `[-1.0, 1.0)`.
fn unit(value: u64) -> f64 {
    ((value >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(id: &str, position: Position, ability: u8) -> PlayerSnapshot {
        PlayerSnapshot {
            id: id.to_owned(),
            name: id.to_owned(),
            position,
            ability,
        }
    }

    fn lineup(prefix: &str) -> Vec<PlayerSnapshot> {
        let positions = [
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
        positions
            .iter()
            .enumerate()
            .map(|(index, position)| player(&format!("{prefix}-{index}"), *position, 70))
            .collect()
    }

    fn assert_in_range(value: &Value) {
        let number = value.as_f64().expect("coordinate must be a number");
        assert!(number.is_finite(), "coordinate must be finite");
        assert!(
            (0.0..=100.0).contains(&number),
            "coordinate {number} out of range"
        );
    }

    fn snapshot(
        minute: u8,
        home_formation: Formation,
        away_formation: Formation,
        home: &[PlayerSnapshot],
        away: &[PlayerSnapshot],
        sent_off: &[String],
        injured: &[String],
    ) -> Value {
        let context = PitchContext {
            world_id: "WORLD",
            fixture_id: "FIXTURE",
            seed: 7,
            minute,
            home_formation,
            away_formation,
            home_players: home,
            away_players: away,
            home_goals: 0,
            away_goals: 0,
            sent_off,
            injured,
            events: &[],
        };
        pitch_snapshot(&context)
    }

    #[test]
    fn formation_slots_always_sum_to_eleven() {
        for formation in [
            Formation::F442,
            Formation::F433,
            Formation::F352,
            Formation::F4231,
            Formation::F532,
        ] {
            let slots = formation_slots(formation);
            assert_eq!(slots.len(), 11, "{formation:?} must have eleven slots");
            assert!(
                slots
                    .first()
                    .is_some_and(|slot| slot.role == Position::Goalkeeper),
                "the first slot must be the goalkeeper"
            );
        }
    }

    #[test]
    fn pitch_has_eleven_players_per_side_in_range_roles_and_unique_ids() {
        let home = lineup("home");
        let away = lineup("away");
        let pitch = snapshot(10, Formation::F442, Formation::F433, &home, &away, &[], &[]);

        assert_eq!(pitch["minute"], 10);
        let players = pitch["players"].as_array().expect("players array");
        assert_eq!(players.len(), 22);

        let home_count = players
            .iter()
            .filter(|entry| entry["team"] == "home")
            .count();
        let away_count = players
            .iter()
            .filter(|entry| entry["team"] == "away")
            .count();
        assert_eq!(home_count, 11);
        assert_eq!(away_count, 11);

        let mut ids: Vec<&str> = players
            .iter()
            .map(|entry| entry["player_id"].as_str().expect("player id"))
            .collect();
        let unique = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), unique, "player ids must be unique");

        for entry in players {
            assert_in_range(&entry["x"]);
            assert_in_range(&entry["y"]);
            let role = entry["role"].as_str().expect("role");
            assert!(matches!(role, "gk" | "def" | "mid" | "fwd"));
        }

        assert!(matches!(
            pitch["possession"].as_str(),
            Some("home" | "away")
        ));
        assert_in_range(&pitch["ball"]["x"]);
        assert_in_range(&pitch["ball"]["y"]);

        let ball_x = pitch["ball"]["x"].as_f64().unwrap();
        if pitch["possession"] == "home" {
            assert!(ball_x > 50.0, "home possession should be in the away half");
        } else {
            assert!(ball_x < 50.0, "away possession should be in the home half");
        }

        let goalkeeper = players
            .iter()
            .find(|entry| entry["team"] == "home" && entry["role"] == "gk")
            .expect("home goalkeeper");
        let gk_x = goalkeeper["x"].as_f64().unwrap();
        assert!(gk_x < 15.0, "home goalkeeper must stand near x = 0");
        let away_gk = players
            .iter()
            .find(|entry| entry["team"] == "away" && entry["role"] == "gk")
            .expect("away goalkeeper");
        assert!(
            away_gk["x"].as_f64().unwrap() > 85.0,
            "away goalkeeper must stand near x = 100"
        );
    }

    #[test]
    fn pitch_is_deterministic_for_the_same_state() {
        let home = lineup("home");
        let away = lineup("away");
        let first = snapshot(
            23,
            Formation::F4231,
            Formation::F532,
            &home,
            &away,
            &[],
            &[],
        );
        let second = snapshot(
            23,
            Formation::F4231,
            Formation::F532,
            &home,
            &away,
            &[],
            &[],
        );
        assert_eq!(first, second);
    }

    #[test]
    fn pitch_moves_between_minutes() {
        let home = lineup("home");
        let away = lineup("away");
        let kickoff = snapshot(0, Formation::F442, Formation::F442, &home, &away, &[], &[]);
        let later = snapshot(5, Formation::F442, Formation::F442, &home, &away, &[], &[]);
        assert_ne!(
            kickoff, later,
            "the pitch should move as the minute advances"
        );

        let moved_players = kickoff["players"]
            .as_array()
            .unwrap()
            .iter()
            .zip(later["players"].as_array().unwrap().iter())
            .filter(|(before, after)| before["x"] != after["x"] || before["y"] != after["y"])
            .count();
        assert!(moved_players > 0, "at least one player must move");
    }

    #[test]
    fn pitch_differs_by_formation() {
        let home = lineup("home");
        let away = lineup("away");
        let flat = snapshot(0, Formation::F442, Formation::F442, &home, &away, &[], &[]);
        let attacking = snapshot(0, Formation::F433, Formation::F442, &home, &away, &[], &[]);
        assert_ne!(flat["players"], attacking["players"]);

        // The lone striker of 4-2-3-1 sits higher than either 4-4-2 striker.
        let lone = snapshot(0, Formation::F4231, Formation::F442, &home, &away, &[], &[]);
        assert_ne!(flat["players"], lone["players"]);
    }

    #[test]
    fn pitch_excludes_sent_off_and_injured_players() {
        let home = lineup("home");
        let away = lineup("away");
        let sent_off = vec!["home-3".to_owned()];
        let injured = vec!["away-9".to_owned()];
        let pitch = snapshot(
            40,
            Formation::F442,
            Formation::F442,
            &home,
            &away,
            &sent_off,
            &injured,
        );
        let players = pitch["players"].as_array().unwrap();
        assert_eq!(players.len(), 20);
        assert!(!players.iter().any(|entry| entry["player_id"] == "home-3"));
        assert!(!players.iter().any(|entry| entry["player_id"] == "away-9"));
    }

    #[test]
    fn pitch_reports_roles_from_player_positions() {
        let home = lineup("home");
        let away = lineup("away");
        let pitch = snapshot(0, Formation::F442, Formation::F442, &home, &away, &[], &[]);
        let players = pitch["players"].as_array().unwrap();
        for entry in players {
            let id = entry["player_id"].as_str().unwrap();
            let role = entry["role"].as_str().unwrap();
            let prefix = if id.starts_with("home-") {
                "home"
            } else {
                "away"
            };
            let index: usize = id
                .strip_prefix(&format!("{prefix}-"))
                .unwrap()
                .parse()
                .unwrap();
            let expected = match index {
                0 => "gk",
                1..=4 => "def",
                5..=8 => "mid",
                _ => "fwd",
            };
            assert_eq!(role, expected);
        }
    }
}
