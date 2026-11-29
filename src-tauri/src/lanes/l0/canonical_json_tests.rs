// L0-WP10a: canonical JSON for hashed bytes. These hold whether or not serde_json's
// preserve_order is linked, which is the point: the expected strings and digests below were
// computed outside Rust (Python json.dumps(sort_keys=True, separators=(",", ":"),
// ensure_ascii=False) and hashlib.sha256), the form every earlier build wrote.

use super::to_string;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[test]
fn key_order_in_the_source_does_not_change_the_text() {
    let a = json!({"b": 1, "a": 2, "c": {"y": true, "x": null}});
    let b = json!({"c": {"x": null, "y": true}, "a": 2, "b": 1});
    assert_eq!(to_string(&a), r#"{"a":2,"b":1,"c":{"x":null,"y":true}}"#);
    assert_eq!(to_string(&a), to_string(&b));
}

#[test]
fn parsed_text_comes_out_sorted_at_every_depth_and_arrays_keep_their_order() {
    let v: Value = serde_json::from_str(r#"{"z":{"y":1,"x":[{"d":1,"c":2},3,"é\u0001"]},"a":"s"}"#)
        .expect("valid json");
    assert_eq!(
        to_string(&v),
        "{\"a\":\"s\",\"z\":{\"x\":[{\"c\":2,\"d\":1},3,\"é\\u0001\"],\"y\":1}}"
    );
}

#[test]
fn keys_sort_by_bytes_like_a_btreemap() {
    let v = json!({"a": 1, "_": 2, "B": 3, "aa": 4, "é": 5});
    assert_eq!(to_string(&v), r#"{"B":3,"_":2,"a":1,"aa":4,"é":5}"#);
    // The same order a BTreeMap<String, _> serializes in, with or without preserve_order.
    let m: BTreeMap<String, Value> = serde_json::from_value(v.clone()).expect("object");
    assert_eq!(to_string(&v), serde_json::to_string(&m).expect("serialize"));
}

#[test]
fn scalars_are_serde_jsons_compact_form() {
    for v in [
        json!(null),
        json!(true),
        json!(-7),
        json!(1.5),
        json!("q\"\n"),
        json!([]),
    ] {
        assert_eq!(to_string(&v), v.to_string());
    }
}

/// The MCP server review fingerprint (mcp_servers::fingerprint) is stored on disk as `reviewed`
/// and recomputed on every load; a change of its bytes would drop every reviewed server back to
/// unreviewed after an update. Pinned to the digest of the sorted-key text.
#[test]
fn the_mcp_server_fingerprint_is_the_sorted_key_digest_stored_by_earlier_versions() {
    let s: crate::mcp_servers::StoredServer = serde_json::from_value(json!({
        "name": "fs",
        "transport": "stdio",
        "command": "npx",
        "args": ["-y", "@mcp/fs"],
        "env_refs": {"TOKEN": "ref-1"},
    }))
    .expect("stored server");
    // {"allow_write_tools":false,"args":["-y","@mcp/fs"],"command":"npx","cwd":null,
    //  "env_refs":{"TOKEN":"ref-1"},"name":"fs","transport":"stdio","url":null}
    assert_eq!(
        crate::mcp_servers::fingerprint(&s),
        "ae6a9a93cfe9904d6fbd584f934b0816087148a0eb8587e0918a489b18329b5d"
    );
}
