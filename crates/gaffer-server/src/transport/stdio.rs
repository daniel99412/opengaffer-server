//! Newline-delimited JSON over stdin/stdout.

use std::io::{self, BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use gaffer_core::protocol::{Envelope, ErrorBody, EventBody, Message, ProtocolError, ResponseBody};
use gaffer_db::{Database, EVENT_CHANNEL};
use serde_json::Value;
use ulid::Ulid;

use crate::service;

/// Runs the stdio transport until stdin closes.
///
/// The server connects to `DATABASE_URL` once at startup and applies the
/// embedded migrations before serving requests. When the connection or the
/// migrations fail it logs the reason to stderr and keeps serving
/// `system.ping` / `system.echo` without a database.
///
/// One writer thread owns stdout. The request loop and a PostgreSQL listener on
/// [`EVENT_CHANNEL`] both send [`Envelope`]s to it, so response and event lines
/// are serialized and never interleave. The listener is best effort: if it
/// cannot start, requests keep being served normally.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Runtime::new()?;
    let database = match runtime.block_on(async {
        let database = Database::connect_from_env().await?;
        let applied = database.migrate_and_count().await?;
        Ok::<_, gaffer_db::DbError>((database, applied))
    }) {
        Ok((database, applied)) => {
            eprintln!("gaffer-server: database ready, applied {applied} new migration(s)");
            Some(database)
        }
        Err(error) => {
            eprintln!("gaffer-server: running without database: {error}");
            None
        }
    };

    let (sender, receiver) = mpsc::channel::<Envelope>();
    let writer = thread::Builder::new()
        .name("gaffer-stdout".to_owned())
        .spawn(move || write_loop(receiver))?;

    if let Some(database) = database.as_ref() {
        spawn_listener(&runtime, database, sender.clone());
    }

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let response = runtime.block_on(handle_line_async(&line, database.as_ref()));
        if sender.send(response).is_err() {
            break;
        }
    }

    // Closing the input drops every sender in this thread; dropping the runtime
    // aborts the listener task and drops its sender clone. The writer then ends
    // after flushing the last line.
    drop(sender);
    drop(runtime);
    let _ = writer.join();

    Ok(())
}

fn write_loop(receiver: Receiver<Envelope>) {
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for envelope in receiver {
        if serde_json::to_writer(&mut out, &envelope).is_err() {
            continue;
        }
        if out.write_all(b"\n").is_err() {
            break;
        }
        let _ = out.flush();
    }
}

fn spawn_listener(
    runtime: &tokio::runtime::Runtime,
    database: &Database,
    sender: Sender<Envelope>,
) {
    let pool = database.pool().clone();

    runtime.spawn(async move {
        let mut listener = match sqlx::postgres::PgListener::connect_with(&pool).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("gaffer-server: event listener unavailable: {error}");
                return;
            }
        };

        if let Err(error) = listener.listen(EVENT_CHANNEL).await {
            eprintln!("gaffer-server: cannot listen on {EVENT_CHANNEL}: {error}");
            return;
        }

        loop {
            match listener.recv().await {
                Ok(notification) => {
                    if let Some(envelope) = event_envelope(notification.payload())
                        && sender.send(envelope).is_err()
                    {
                        break;
                    }
                }
                Err(error) => {
                    eprintln!("gaffer-server: event listener stopped: {error}");
                    break;
                }
            }
        }
    });
}

/// Turns a `pg_notify` payload into an `event` envelope.
///
/// Malformed payloads are dropped: a notification is never allowed to break the
/// request loop.
fn event_envelope(payload: &str) -> Option<Envelope> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let name = value.get("name")?.as_str()?.to_owned();
    let seq = value.get("seq")?.as_u64()?;
    let world_id = Ulid::from_string(value.get("world_id")?.as_str()?).ok()?;
    let data = value
        .get("data")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let id = value
        .get("event_id")
        .and_then(Value::as_str)
        .and_then(|raw| Ulid::from_string(raw).ok())
        .unwrap_or_default();

    Some(Envelope::event(
        id,
        EventBody {
            name,
            seq,
            world_id,
            data,
        },
    ))
}

/// Parses one JSON line without a database and returns the response envelope.
///
/// This is the synchronous entry point used by fixture tests. Database-backed
/// requests fail with `database_unavailable`.
pub fn handle_line(line: &str) -> Envelope {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a current-thread runtime must be available");

    runtime.block_on(handle_line_async(line, None))
}

/// Parses one JSON line and returns the response envelope.
///
/// Prefer this entry point in async tests and in the transport: it can answer
/// database-backed requests when `database` is `Some`.
pub async fn handle_line_async(line: &str, database: Option<&Database>) -> Envelope {
    let request = match serde_json::from_str::<Envelope>(line) {
        Ok(request) => request,
        Err(error) => {
            return error_response(
                Ulid::nil(),
                "invalid_json",
                format!("invalid JSON: {error}"),
            );
        }
    };

    if let Err(error) = request.validate() {
        return protocol_error_response(&request, error);
    }

    dispatch(&request, database).await
}

async fn dispatch(request: &Envelope, database: Option<&Database>) -> Envelope {
    match &request.message {
        Message::Request { body } => match body.name.as_str() {
            "system.ping" => success_response(request.id, serde_json::json!({ "pong": true })),
            "system.echo" => success_response(request.id, body.args.clone()),
            name if service::is_method(name) => {
                match service::handle(database, name, &body.args).await {
                    Ok(result) => success_response(request.id, result),
                    Err(error) => error_response_with_details(
                        request.id,
                        error.code(),
                        error.message().to_owned(),
                        error.details().cloned(),
                    ),
                }
            }
            _ => error_response(
                request.id,
                "unknown_name",
                format!("unknown request: {}", body.name),
            ),
        },
        Message::Command { body } => error_response(
            request.id,
            "not_implemented",
            format!("command not implemented: {}", body.name),
        ),
        Message::Response { .. } => error_response(
            request.id,
            "invalid_direction",
            "clients must not send responses",
        ),
        Message::Event { .. } => error_response(
            request.id,
            "invalid_direction",
            "clients must not send events",
        ),
    }
}

fn success_response(reply_to: Ulid, result: Value) -> Envelope {
    Envelope::response(Ulid::new(), ResponseBody::success(reply_to, result))
}

fn error_response(reply_to: Ulid, code: &str, message: impl Into<String>) -> Envelope {
    error_response_with_details(reply_to, code, message, None)
}

fn error_response_with_details(
    reply_to: Ulid,
    code: &str,
    message: impl Into<String>,
    details: Option<Value>,
) -> Envelope {
    let mut error = ErrorBody::new(code, message);
    error.details = details;

    Envelope::response(Ulid::new(), ResponseBody::failure(reply_to, error))
}

fn protocol_error_response(request: &Envelope, error: ProtocolError) -> Envelope {
    let message = error.to_string();
    let code = match error {
        ProtocolError::UnsupportedVersion { .. } => "unsupported_protocol",
        ProtocolError::InvalidResponse { .. } => "invalid_message",
    };

    error_response(request.id, code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";

    fn response(line: &str) -> ResponseBody {
        let envelope = handle_line(line);
        envelope.validate().expect("response must be valid");

        match envelope.message {
            Message::Response { body } => body,
            other => panic!("expected response, got {other:?}"),
        }
    }

    #[test]
    fn ping_returns_pong() {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": "system.ping", "args": {} }
        })
        .to_string();

        let body = response(&line);

        assert!(body.ok);
        assert_eq!(body.result, Some(json!({ "pong": true })));
        assert_eq!(body.reply_to.to_string(), ID);
    }

    #[test]
    fn echo_returns_the_same_args() {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": "system.echo", "args": { "message": "hola" } }
        })
        .to_string();

        let body = response(&line);

        assert!(body.ok);
        assert_eq!(body.result, Some(json!({ "message": "hola" })));
    }

    #[test]
    fn unknown_request_returns_unknown_name() {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": "system.nope", "args": {} }
        })
        .to_string();

        let body = response(&line);

        assert!(!body.ok);
        assert_eq!(body.error.unwrap().code, "unknown_name");
    }

    #[test]
    fn unsupported_protocol_returns_an_error() {
        let line = json!({
            "protocol": 1,
            "id": ID,
            "type": "request",
            "body": { "name": "system.ping", "args": {} }
        })
        .to_string();

        let body = response(&line);

        assert!(!body.ok);
        assert_eq!(body.error.unwrap().code, "unsupported_protocol");
        assert_eq!(body.reply_to.to_string(), ID);
    }

    #[test]
    fn command_returns_not_implemented() {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "command",
            "body": {
                "name": "clubs.claim",
                "session_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AC",
                "user_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AD",
                "command_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AE",
                "expected_version": 42,
                "args": { "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AF" }
            }
        })
        .to_string();

        let body = response(&line);

        assert!(!body.ok);
        assert_eq!(body.error.unwrap().code, "not_implemented");
    }

    #[test]
    fn invalid_json_returns_invalid_json() {
        let body = response("{not json");

        assert!(!body.ok);
        assert_eq!(body.reply_to, Ulid::nil());
        assert_eq!(body.error.unwrap().code, "invalid_json");
    }

    #[test]
    fn database_requests_without_a_database_return_database_unavailable() {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": "world.list", "args": {} }
        })
        .to_string();

        let body = response(&line);

        assert!(!body.ok);
        assert_eq!(body.error.unwrap().code, "database_unavailable");
    }

    #[test]
    fn a_notification_payload_becomes_an_event_envelope() {
        let payload = json!({
            "world_id": ID,
            "seq": 3,
            "event_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AJ",
            "name": "round.played",
            "data": { "round": 1 },
            "created_at": "2026-12-11T00:00:00Z"
        })
        .to_string();

        let envelope = event_envelope(&payload).expect("payload must parse");
        envelope.validate().expect("event must be valid");

        let encoded = serde_json::to_value(&envelope).unwrap();
        assert_eq!(encoded["type"], "event");
        assert_eq!(encoded["id"], "01JB7Y6Q3M8ZC4R5T9V2K1X0AJ");
        assert_eq!(encoded["body"]["name"], "round.played");
        assert_eq!(encoded["body"]["seq"], 3);
        assert_eq!(encoded["body"]["world_id"], ID);
        assert_eq!(encoded["body"]["data"]["round"], 1);

        assert!(event_envelope("not json").is_none());
        assert!(event_envelope(&json!({ "seq": 1 }).to_string()).is_none());
    }
}
