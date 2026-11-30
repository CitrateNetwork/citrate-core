// L1-WP17 part b (planset v060, lanes/L1_AGENT_RUNTIME.md WP17): the local server's serving
// window, read by the webview to choose the compact Hermes prompt. Included as
// `crate::lanes::l1::serving_window::tests`.

use super::*;

#[test]
fn a_running_server_reports_its_planned_window() {
    let w = serving_window(true, 8192);
    assert!(w.running);
    assert_eq!(w.ctx_tokens, Some(8192));
}

#[test]
fn a_stopped_server_reports_no_window() {
    let w = serving_window(false, 8192);
    assert!(!w.running);
    assert_eq!(
        w.ctx_tokens, None,
        "a window is reported only while the server runs"
    );
}

#[test]
fn the_wire_shape_is_camel_case_with_null_when_stopped() {
    let v = serde_json::to_value(serving_window(true, 16_384)).unwrap();
    assert_eq!(
        v,
        serde_json::json!({ "running": true, "ctxTokens": 16384 })
    );
    let v = serde_json::to_value(serving_window(false, 16_384)).unwrap();
    assert_eq!(
        v,
        serde_json::json!({ "running": false, "ctxTokens": null })
    );
}
