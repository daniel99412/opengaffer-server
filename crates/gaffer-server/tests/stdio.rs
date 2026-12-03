use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn ping_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gaffer-server"))
        .arg("--transport=stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("server must start");

    let request = serde_json::json!({
        "protocol": 0,
        "id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AB",
        "type": "request",
        "body": { "name": "system.ping", "args": {} }
    })
    .to_string();

    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(request.as_bytes()).unwrap();
    stdin.write_all(b"\n").unwrap();
    drop(stdin);

    let stdout = child.stdout.take().expect("stdout");
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();

    let response: serde_json::Value = serde_json::from_str(&line).expect("valid JSON response");

    assert_eq!(response["protocol"], 0);
    assert_eq!(response["type"], "response");
    assert_eq!(response["body"]["reply_to"], "01JB7Y6Q3M8ZC4R5T9V2K1X0AB");
    assert_eq!(response["body"]["ok"], true);
    assert_eq!(response["body"]["result"]["pong"], true);

    assert!(child.wait().unwrap().success());
}
