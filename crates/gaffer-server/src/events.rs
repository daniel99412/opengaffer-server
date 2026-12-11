//! Durable world event log: the read API and best-effort emission.
//!
//! Successful writes append to `world.events` through
//! [`gaffer_db::Database::append_event`]. Emission is best effort: a failure to
//! log an event never turns a committed world change into an error response, it
//! only prints a line to stderr.

use gaffer_db::{Database, WorldEvent};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.events"];

/// Returns whether `name` is an event-log request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers an event-log request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.events" => world_events(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// Appends an event after a committed state change, ignoring write failures.
pub async fn emit(db: &Database, world_id: &str, name: &str, data: Value) {
    if let Err(error) = db.append_event(world_id, name, data).await {
        eprintln!("gaffer-server: cannot append event {name} for world {world_id}: {error}");
    }
}

async fn world_events(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let after_seq = optional_seq(args, "after_seq")?;

    let found: Option<String> = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(&world_id)
        .fetch_optional(db.pool())
        .await?;
    if found.is_none() {
        return Err(RequestError::not_found(format!(
            "world not found: {world_id}"
        )));
    }

    let latest_seq = db.latest_event_seq(&world_id).await?;
    let events = db.list_events(&world_id, after_seq).await?;

    Ok(json!({
        "world_id": world_id,
        "latest_seq": latest_seq,
        "events": events.iter().map(event_value).collect::<Vec<_>>(),
    }))
}

fn event_value(event: &WorldEvent) -> Value {
    json!({
        "seq": event.seq,
        "event_id": &event.event_id,
        "name": &event.name,
        "data": &event.data,
        "created_at": event.created_at,
    })
}

fn required_str(args: &Value, key: &str) -> Result<String, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn optional_seq(args: &Value, key: &str) -> Result<i64, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(value) => {
            let seq = value.as_i64().ok_or_else(|| {
                RequestError::invalid_args(format!("`{key}` must be a non-negative integer"))
            })?;
            if seq < 0 {
                return Err(RequestError::invalid_args(format!(
                    "`{key}` must be a non-negative integer"
                )));
            }
            Ok(seq)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gaffer_core::protocol::{Envelope, EventBody, Message};
    use serde_json::json;
    use ulid::Ulid;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AK";

    #[test]
    fn event_envelope_round_trips_through_json() {
        let envelope = Envelope::event(
            Ulid::new(),
            EventBody {
                name: "club.claimed".to_owned(),
                seq: 7,
                world_id: Ulid::from_string(WORLD).unwrap(),
                data: json!({ "club_id": "C1" }),
            },
        );

        let encoded = serde_json::to_value(&envelope).unwrap();

        assert_eq!(encoded["protocol"], 0);
        assert_eq!(encoded["type"], "event");
        assert_eq!(encoded["body"]["name"], "club.claimed");
        assert_eq!(encoded["body"]["seq"], 7);
        assert_eq!(encoded["body"]["world_id"], WORLD);
        assert_eq!(encoded["body"]["data"]["club_id"], "C1");

        let decoded: Envelope = serde_json::from_value(encoded).unwrap();
        assert!(decoded.validate().is_ok());
        assert_eq!(decoded, envelope);
        assert!(matches!(decoded.message, Message::Event { .. }));
    }

    #[test]
    fn optional_seq_defaults_to_zero_and_rejects_negatives() {
        assert_eq!(optional_seq(&json!({}), "after_seq").unwrap(), 0);
        assert_eq!(
            optional_seq(&json!({ "after_seq": 12 }), "after_seq").unwrap(),
            12
        );
        assert!(optional_seq(&json!({ "after_seq": -1 }), "after_seq").is_err());
        assert!(optional_seq(&json!({ "after_seq": "x" }), "after_seq").is_err());
    }
}
