use std::fs;
use std::path::PathBuf;

use gaffer_server::transport::stdio::handle_line;
use serde_json::Value;

const CASES: &[&str] = &["ping", "echo", "unknown", "bad-version"];

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/fixtures")
}

#[test]
fn fixtures_match_the_server() {
    for case in CASES {
        let request_text =
            fs::read_to_string(fixture_dir().join(format!("{case}.request.json"))).unwrap();
        let expected: Value = serde_json::from_str(
            &fs::read_to_string(fixture_dir().join(format!("{case}.response.json"))).unwrap(),
        )
        .unwrap();
        let request: Value = serde_json::from_str(&request_text).unwrap();
        let actual = serde_json::to_value(handle_line(&request_text)).unwrap();

        assert_eq!(actual["protocol"], 0, "case {case}");
        assert_eq!(actual["type"], "response", "case {case}");
        assert_eq!(
            actual["body"]["reply_to"], request["id"],
            "case {case}: reply_to must match the request id"
        );
        assert_eq!(
            actual["body"]["ok"], expected["body"]["ok"],
            "case {case}: ok must match"
        );

        if expected["body"]["ok"] == true {
            assert_eq!(
                actual["body"]["result"], expected["body"]["result"],
                "case {case}: result must match"
            );
        } else {
            assert_eq!(
                actual["body"]["error"]["code"], expected["body"]["error"]["code"],
                "case {case}: error code must match"
            );
        }
    }
}
