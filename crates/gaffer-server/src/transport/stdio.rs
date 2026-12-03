//! Newline-delimited JSON over stdin/stdout.

use std::io::{self, BufRead, Write};

use gaffer_core::protocol::{Envelope, ErrorBody, Message, ProtocolError, ResponseBody};
use serde_json::{Value, json};
use ulid::Ulid;

/// Runs the stdio transport until stdin closes.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let response = handle_line(&line);
        serde_json::to_writer(&mut stdout, &response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }

    Ok(())
}

/// Parses one JSON line and returns the response envelope.
pub fn handle_line(line: &str) -> Envelope {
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

    dispatch(&request)
}

fn dispatch(request: &Envelope) -> Envelope {
    match &request.message {
        Message::Request { body } => match body.name.as_str() {
            "system.ping" => success_response(request.id, json!({ "pong": true })),
            "system.echo" => success_response(request.id, body.args.clone()),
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
    Envelope::response(
        Ulid::new(),
        ResponseBody::failure(reply_to, ErrorBody::new(code, message)),
    )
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
}
