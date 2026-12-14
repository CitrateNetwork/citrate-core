// L1-WP23a (planset v060, lanes/L1_AGENT_RUNTIME.md WP23): the properties the host's
// untrusted-input parsers keep, for any bytes an agent can send. Shared by the cargo-fuzz targets
// (fuzz/fuzz_targets/*.rs) and tests/fuzz_seeds_tests.rs through `include!`, so one definition
// runs in both. Each check returns quietly or panics (a panic is the finding).

/// `session/request_permission`: reading the request never panics, and the answer is either
/// `cancelled` (the agent offered no option of the needed kind, or offered one option id under
/// more than one entry, which `permission::outcome` refuses as ambiguous) or an option the agent
/// offered with the needed kind: `allow_once` for an allow, `reject_once` or `reject_always` for a
/// deny.
pub fn check_permission_request(data: &[u8]) {
    use citrate_acp_host::permission::{outcome, PermissionAsk, Verdict};
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else {
        return;
    };
    let ask = PermissionAsk::from_request(&v);
    let cases: [(Verdict, &[&str]); 2] = [
        (Verdict::Allow("fuzz".into()), &["allow_once"]),
        (
            Verdict::Deny("fuzz".into()),
            &["reject_once", "reject_always"],
        ),
    ];
    let ambiguous = ask
        .options
        .iter()
        .enumerate()
        .any(|(i, (id, _))| ask.options[..i].iter().any(|(other, _)| other == id));
    for (verdict, needed) in cases {
        let out = outcome(&verdict, &ask.options);
        let offered_needed = |id: &str| {
            ask.options
                .iter()
                .any(|(i, k)| i == id && needed.contains(&k.as_str()))
        };
        match out["outcome"].as_str() {
            Some("cancelled") => assert!(
                ambiguous
                    || !ask
                        .options
                        .iter()
                        .any(|(_, k)| needed.contains(&k.as_str())),
                "cancelled although a {needed:?} option was offered: {out}"
            ),
            Some("selected") => {
                let id = out["optionId"].as_str().unwrap_or_default();
                assert!(
                    offered_needed(id),
                    "selected {id:?} is not an offered {needed:?} option"
                );
            }
            _ => panic!("the outcome is selected or cancelled: {out}"),
        }
    }
}

/// `session/update`: any JSON value becomes exactly one event of a known kind, with the next seq.
/// A message chunk's role is the host's, from its tag (`agent` or `user`), whatever `role` the
/// agent sent with it; on every other update the host adds no role and passes the agent's own
/// field through unchanged.
pub fn check_session_update(data: &[u8]) {
    use citrate_acp_host::events::EventLog;
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else {
        return;
    };
    let log = EventLog::default();
    let pushes = 1 + data.len() % 4;
    for i in 1..=pushes {
        assert_eq!(log.push_update(v.clone()), i as u64);
    }
    let (evs, last) = log.after(0, std::time::Duration::ZERO);
    assert_eq!(last, pushes as u64);
    assert_eq!(evs.len(), pushes);
    const KINDS: &[&str] = &[
        "message_chunk",
        "thought_chunk",
        "tool_call",
        "tool_call_update",
        "plan",
        "mode",
        "commands",
        "update",
    ];
    // The role the host must set: only on a message chunk (an object, tagged by sessionUpdate).
    let chunk_role = match v.get("sessionUpdate").and_then(|t| t.as_str()) {
        Some("agent_message_chunk") => Some("agent"),
        Some("user_message_chunk") => Some("user"),
        _ => None,
    };
    for e in &evs {
        assert!(KINDS.contains(&e.kind.as_str()), "unknown kind {}", e.kind);
        match chunk_role {
            Some(role) => {
                assert_eq!(e.kind, "message_chunk");
                assert_eq!(
                    e.body.get("role").and_then(|r| r.as_str()),
                    Some(role),
                    "a message chunk's role is the host's, from its tag"
                );
            }
            None => assert_eq!(
                e.body.get("role"),
                v.get("role"),
                "role only on message chunks: elsewhere the host adds none"
            ),
        }
    }
}

/// A JSON-RPC frame: parsing its params as the two notifications/requests the host acts on never
/// panics, and whatever the SDK's types accept the host's own readers accept too.
pub fn check_jsonrpc_frame(data: &[u8]) {
    use agent_client_protocol::v1::schema::{RequestPermissionRequest, SessionNotification};
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else {
        return;
    };
    let params = v.get("params").cloned().unwrap_or(serde_json::Value::Null);
    if let Ok(n) = serde_json::from_value::<SessionNotification>(params.clone()) {
        let update = serde_json::to_value(&n.update).expect("a parsed update serializes");
        check_session_update(update.to_string().as_bytes());
    }
    if let Ok(r) = serde_json::from_value::<RequestPermissionRequest>(params) {
        let rv = serde_json::to_value(&r).expect("a parsed request serializes");
        let ask = citrate_acp_host::permission::PermissionAsk::from_request(&rv);
        assert_eq!(ask.session_id, r.session_id.to_string());
        check_permission_request(rv.to_string().as_bytes());
    }
}
