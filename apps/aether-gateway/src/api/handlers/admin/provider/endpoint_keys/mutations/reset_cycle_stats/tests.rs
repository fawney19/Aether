use super::reset_codex_cycle_usage_windows;
use serde_json::json;

#[test]
fn reset_cycle_usage_marks_codex_windows_and_removes_stale_usage() {
    let mut snapshot = json!({
        "quota": {
            "windows": [
                {
                    "code": "5h",
                    "usage": {
                        "request_count": 9,
                        "total_tokens": 100,
                        "total_cost_usd": "1.00000000"
                    }
                },
                {
                    "code": "weekly",
                    "usage": {
                        "request_count": 10,
                        "total_tokens": 200,
                        "total_cost_usd": "2.00000000"
                    }
                },
                {
                    "code": "monthly",
                    "usage": {
                        "request_count": 11
                    }
                }
            ]
        }
    });

    assert_eq!(reset_codex_cycle_usage_windows(&mut snapshot, 1_234), 3);
    let windows = snapshot["quota"]["windows"].as_array().expect("windows");
    assert_eq!(windows[0]["usage_reset_at"], json!(1_234));
    assert_eq!(windows[0]["usage"]["request_count"], json!(0));
    assert_eq!(windows[0]["usage"]["total_tokens"], json!(0));
    assert_eq!(windows[0]["usage"]["total_cost_usd"], json!("0.00000000"));
    assert_eq!(windows[1]["usage_reset_at"], json!(1_234));
    assert_eq!(windows[1]["usage"]["request_count"], json!(0));
    assert_eq!(windows[1]["usage"]["total_tokens"], json!(0));
    assert_eq!(windows[1]["usage"]["total_cost_usd"], json!("0.00000000"));
    assert_eq!(windows[2]["usage_reset_at"], json!(1_234));
    assert_eq!(windows[2]["usage"]["request_count"], json!(0));
}
