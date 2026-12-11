//! Newline-delimited JSON over stdin/stdout.

use std::io::{self, BufRead, Write};

use gaffer_core::protocol::{Envelope, ErrorBody, Message, ProtocolError, ResponseBody};
use gaffer_db::Database;
use serde_json::Value;
use ulid::Ulid;

use crate::service;

/// Runs the stdio transport until stdin closes.
///
/// The server connects to `DATABASE_URL` once at startup and applies the
/// embedded migrations before serving requests. When the connection or the
/// migrations fail it logs the reason to stderr and keeps serving
/// `system.ping` / `system.echo` without a database.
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

    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let response = runtime.block_on(handle_line_async(&line, database.as_ref()));
        serde_json::to_writer(&mut stdout, &response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }

    Ok(())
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
}
