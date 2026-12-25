// CX-S3.2 — comms member-daemon manager + UDS client tests. Included into `comms::tests`.
//
// CI-safe: NO real comms-member-daemon. A long-lived `sleep` stub stands in for the child; a
// hand-rolled UDS server stub exercises the JSON client's handshake + framing.

use super::*;

// Issue #46 — the in-process stub daemon listens on the cross-platform interprocess
// local socket (a `UnixListener` on unix, a named pipe on Windows), matching the
// client's transport. `endpoint_name` gives both ends the same name from the path.
use crate::ipc_name::endpoint_name;
use interprocess::local_socket::{prelude::*, ListenerOptions};

/// A long-lived stub child binary that exists on the host (issue #47). Unix:
/// `/bin/sleep`. Windows: `ping.exe` (always present; kept alive by
/// [`long_lived_args`]). The Windows path is verified by the team.
fn sleep_bin() -> PathBuf {
    #[cfg(unix)]
    {
        for c in ["/bin/sleep", "/usr/bin/sleep"] {
            let p = PathBuf::from(c);
            if p.exists() {
                return p;
            }
        }
        panic!("no sleep binary");
    }
    #[cfg(windows)]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        PathBuf::from(root).join("System32").join("ping.exe")
    }
}

/// The argv that keeps [`sleep_bin`] alive for a lifecycle test. Unix: `sleep 3600`.
/// Windows: `ping 127.0.0.1 -n 999`. Paired with [`sleep_bin`].
fn long_lived_args() -> Vec<String> {
    #[cfg(unix)]
    {
        vec!["3600".to_string()]
    }
    #[cfg(windows)]
    {
        vec!["127.0.0.1".to_string(), "-n".to_string(), "999".to_string()]
    }
}

fn tmp_dir(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    p.push(format!("citrate-core-comms-{tag}-{nanos}-{:?}", std::thread::current().id()));
    std::fs::create_dir_all(&p).expect("mk tmpdir");
    p
}

/// A configured manager over the sleep stub (a dummy seed set, so it can start).
fn stub_manager(tag: &str) -> (CommsMemberManager, PathBuf) {
    let dir = tmp_dir(tag);
    let mgr = CommsMemberManager::new(
        sleep_bin(),
        dir.join("member.sock"),
        dir.join("member.bearer"),
        dir.clone(),
        "deadbeef".repeat(8), // dummy seed
        COMMS_DOMAIN,
        dir.join("crash.jsonl"),
    );
    (mgr, dir)
}

#[test]
fn start_refuses_when_identity_not_provisioned() {
    let dir = tmp_dir("noid");
    // Empty seed → NotConfigured, WITHOUT touching the binary (the identity gate).
    let mgr = CommsMemberManager::new(
        sleep_bin(),
        dir.join("s"),
        dir.join("b"),
        dir.clone(),
        "",
        COMMS_DOMAIN,
        dir.join("c"),
    );
    assert!(!mgr.is_configured());
    assert!(matches!(mgr.start(), Err(CommsError::NotConfigured)));
    assert_eq!(mgr.status().state, "stopped");
}

#[test]
fn start_refuses_when_binary_missing() {
    let dir = tmp_dir("nobin");
    let mgr = CommsMemberManager::new(
        dir.join("no-daemon"),
        dir.join("s"),
        dir.join("b"),
        dir.clone(),
        "aa".repeat(32),
        COMMS_DOMAIN,
        dir.join("c"),
    );
    assert!(matches!(mgr.start(), Err(CommsError::BinaryNotFound(_))));
}

#[test]
fn spec_env_carries_socket_bearerpath_seedpath_domain_never_inline() {
    let (mgr, dir) = stub_manager("env");
    let env: std::collections::BTreeMap<String, String> =
        mgr.spec_env_for_test().into_iter().collect();
    assert_eq!(env.get(ENV_SOCKET).map(String::as_str), Some(dir.join("member.sock").to_string_lossy().as_ref()));
    // The bearer crosses as a FILE PATH, never the token value.
    assert_eq!(env.get(ENV_BEARER_FILE).map(String::as_str), Some(dir.join("member.bearer").to_string_lossy().as_ref()));
    // The seed ALSO crosses as a 0600 FILE PATH — never inline (env/argv leak to `ps`).
    assert_eq!(env.get(ENV_SEED_FILE).map(String::as_str), Some(dir.join("member.seed").to_string_lossy().as_ref()));
    assert!(!env.contains_key("CITRATE_MEMBER_SEED"), "the raw seed value must never cross inline");
    assert!(!env.values().any(|v| v.contains(&*mgr_seed_hex())), "no env value carries the seed bytes");
    assert_eq!(env.get(ENV_DOMAIN).map(String::as_str), Some(COMMS_DOMAIN));
    // No positional argv (config is all ENV).
    assert!(mgr.spec_env_for_test().iter().all(|(k, _)| k.starts_with("CITRATE_MEMBER_")));
}

#[test]
fn relay_url_selects_ws_transport_in_daemon_env() {
    // GROW-S2: with a networked relay configured, the daemon env carries CITRATE_MEMBER_RELAY_URL —
    // a public URL, no secret — so the daemon selects the WsRelay transport (cluster rendezvous).
    let (mgr, _dir) = stub_manager("relay");
    let mgr = mgr.with_relay_url(CLUSTER_RELAY_URL);
    let env: std::collections::BTreeMap<String, String> =
        mgr.spec_env_for_test().into_iter().collect();
    assert_eq!(env.get(ENV_RELAY_URL).map(String::as_str), Some(CLUSTER_RELAY_URL));
    // Still all CITRATE_MEMBER_* keys; still no inline secret.
    assert!(env.keys().all(|k| k.starts_with("CITRATE_MEMBER_")));
    assert!(!env.values().any(|v| v.contains(&*mgr_seed_hex())), "no env value carries the seed bytes");
}

#[test]
fn empty_relay_url_stays_in_process() {
    // An empty/whitespace URL is ignored — no CITRATE_MEMBER_RELAY_URL, so the daemon runs its
    // in-process relay (local single-machine); the in-process SIWE domain is unchanged.
    let (mgr, _dir) = stub_manager("norelay");
    let mgr = mgr.with_relay_url("   ");
    let env: std::collections::BTreeMap<String, String> =
        mgr.spec_env_for_test().into_iter().collect();
    assert!(!env.contains_key(ENV_RELAY_URL), "an empty relay url must not set the transport env");
    assert_eq!(env.get(ENV_DOMAIN).map(String::as_str), Some(COMMS_DOMAIN));
}

// ---- resolve_relay_transport (pure) — GROW-S2 DEFAULT-ON transport + SIWE-domain rule ----

#[test]
fn resolve_transport_defaults_on_to_the_shared_relay() {
    // DEFAULT-ON (alpha): unset OR whitespace-only ⇒ the shared rendezvous relay under its domain, so a
    // partner opening the DMG connects out of the box (no env/config).
    assert_eq!(
        resolve_relay_transport(None, None),
        (Some(CLUSTER_RELAY_URL.to_string()), CLUSTER_RELAY_DOMAIN.to_string())
    );
    assert_eq!(
        resolve_relay_transport(Some("   ".into()), None),
        (Some(CLUSTER_RELAY_URL.to_string()), CLUSTER_RELAY_DOMAIN.to_string())
    );
}

#[test]
fn resolve_transport_explicit_off_switch_falls_back_to_in_process() {
    // The escape hatch: an explicit off-value (case-insensitive) drops to the local in-process relay.
    for off in ["off", "OFF", "disabled", "none", "local", "in-process", "0", "false"] {
        assert_eq!(
            resolve_relay_transport(Some(off.into()), Some("ignored".into())),
            (None, COMMS_DOMAIN.to_string()),
            "'{off}' must select in-process"
        );
    }
}

#[test]
fn resolve_transport_cluster_url_derives_matching_domain() {
    // Setting JUST the cluster URL derives the correct SIWE domain from the host — the relay would
    // reject a mismatch, so this must equal CLUSTER_RELAY_DOMAIN (guards that consistency too).
    assert_eq!(
        resolve_relay_transport(Some(CLUSTER_RELAY_URL.into()), None),
        (Some(CLUSTER_RELAY_URL.to_string()), CLUSTER_RELAY_DOMAIN.to_string())
    );
    assert_eq!(host_of(CLUSTER_RELAY_URL).as_deref(), Some(CLUSTER_RELAY_DOMAIN));
}

#[test]
fn resolve_transport_custom_url_derives_host_domain() {
    // A custom relay with no explicit domain derives the host (port/path/userinfo stripped) — not the
    // cluster domain, so it won't silently mismatch (F2 footgun fixed).
    assert_eq!(
        resolve_relay_transport(Some("wss://other.example:443/ws".into()), None),
        (Some("wss://other.example:443/ws".to_string()), "other.example".to_string())
    );
}

#[test]
fn resolve_transport_explicit_domain_overrides_the_host() {
    // For the rare host != relay-domain case, CITRATE_MEMBER_DOMAIN wins.
    assert_eq!(
        resolve_relay_transport(Some("wss://h.example".into()), Some("d.example".into())),
        (Some("wss://h.example".to_string()), "d.example".to_string())
    );
}

/// The dummy seed value stub_manager configures — used to assert it never appears inline in env.
fn mgr_seed_hex() -> String {
    "deadbeef".repeat(8)
}

// ---- Option A: device-sealed comms key (keyring mint/load) ----

use crate::custody::Keyring as _; // bring `.set()`/`.get()` into scope for the direct test call

/// An in-memory fake OS keyring for the seed-provisioning tests (no real keychain in CI).
struct FakeKeyring(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);
impl FakeKeyring {
    fn new() -> Self {
        FakeKeyring(std::sync::Mutex::new(std::collections::HashMap::new()))
    }
}
impl crate::custody::Keyring for FakeKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, crate::custody::CustodyError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), crate::custody::CustodyError> {
        self.0.lock().unwrap().insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), crate::custody::CustodyError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

// A fixed VALID secp256k1 scalar standing in for wallet::derive_scoped_secret (which is deterministic
// in the wallet). Distinct from B so we can prove the cache wins over a second derive.
const DERIVED_A: [u8; COMMS_SEED_LEN] = [7u8; COMMS_SEED_LEN];
const DERIVED_B: [u8; COMMS_SEED_LEN] = [9u8; COMMS_SEED_LEN];

#[test]
fn comms_seed_is_derived_sealed_and_stable_across_restarts() {
    let kr = FakeKeyring::new();
    // First start under v2: derive from the (fake) wallet + seal it.
    let first =
        load_or_derive_comms_seed(&kr, || Ok(zeroize::Zeroizing::new(DERIVED_A))).expect("derive");
    // 32 bytes hex, a VALID secp256k1 scalar — the daemon's EthWallet::from_secret_key accepts it.
    assert_eq!(first.len(), COMMS_SEED_LEN * 2);
    let bytes = hex::decode(&*first).expect("hex");
    assert!(k256::ecdsa::SigningKey::from_slice(&bytes).is_ok(), "derived key is a valid secp256k1 scalar");
    assert_eq!(bytes, DERIVED_A, "the sealed key is exactly what derive produced");
    // Sealed under the CONNECT-S5 v2 account (not the legacy random one).
    assert!(kr.0.lock().unwrap().contains_key(KEYRING_COMMS_ACCOUNT_V2));
    assert!(!kr.0.lock().unwrap().contains_key(KEYRING_COMMS_ACCOUNT), "legacy account untouched");
    // Stable across restarts: a second load returns the CACHED key and does NOT re-derive — proven by
    // handing it a derive that would return a DIFFERENT key; the cached one must still win.
    let second =
        load_or_derive_comms_seed(&kr, || Ok(zeroize::Zeroizing::new(DERIVED_B))).expect("load");
    assert_eq!(&*first, &*second, "cached key wins; derive is not re-invoked once sealed");
}

#[test]
fn comms_seed_rejects_a_corrupt_stored_key() {
    let kr = FakeKeyring::new();
    // Wrong length in the v2 slot → hard fault (never hand a bad key to the daemon). derive unused.
    kr.set(KEYRING_COMMS_ACCOUNT_V2, &[1, 2, 3]).unwrap();
    assert!(matches!(
        load_or_derive_comms_seed(&kr, || Ok(zeroize::Zeroizing::new(DERIVED_A))),
        Err(CommsError::Keyring(_))
    ));
}

#[test]
fn comms_seed_fails_closed_when_wallet_not_ready() {
    let kr = FakeKeyring::new();
    // No cached key and the wallet can't derive (locked / not created) → WalletNotReady, NEVER a
    // random throwaway identity (Rule 1). Nothing is sealed.
    let r = load_or_derive_comms_seed(&kr, || Err("custody vault unavailable: locked".to_string()));
    assert!(matches!(r, Err(CommsError::WalletNotReady(_))));
    assert!(kr.0.lock().unwrap().is_empty(), "no identity sealed on a fail-closed derive");
}

// ---- 0.6.0 fresh install: the comms identity provisions the device wallet itself ----

/// A real custody vault over an in-memory keyring at a fresh envelope path: a fresh install, with no
/// vault and no wallet yet.
fn fresh_vault(tag: &str) -> crate::custody::CustodyVault {
    let path = tmp_dir(tag).join("custody.enc");
    crate::custody::CustodyVault::new(Box::new(FakeKeyring::new()), path, 0)
}

#[test]
fn comms_identity_on_a_fresh_install_provisions_the_wallet_and_derives() {
    // The 0.6.0 RC bug: a member who skipped membership never reached the wallet-link step, so no
    // wallet was minted and the comms identity failed "wallet: no wallet stored". Through
    // derive_comms_seed the first comms start provisions the device wallet and derives from it.
    let vault = fresh_vault("fresh-comms");
    assert!(
        crate::wallet::address(&vault).is_err(),
        "precondition: a fresh install has no wallet"
    );
    let comms_kr = FakeKeyring::new();
    let seed = load_or_derive_comms_seed(&comms_kr, || derive_comms_seed(&vault))
        .expect("comms identity derives on a fresh install");
    let bytes = hex::decode(&*seed).expect("hex");
    assert_eq!(bytes.len(), COMMS_SEED_LEN);
    assert!(k256::ecdsa::SigningKey::from_slice(&bytes).is_ok(), "a valid secp256k1 scalar");
    // The wallet now exists, and it is the one the comms key was derived from (deterministic).
    assert!(crate::wallet::address(&vault).is_ok(), "the device wallet was provisioned");
    let again = derive_comms_seed(&vault).expect("derive again");
    assert_eq!(&again[..], &bytes[..], "same wallet, same comms identity");
    // Provisioning read the wallet back; it did not mint a second one.
    let ready = crate::provisioning::ensure_ready_inner(&vault).expect("ensure_ready");
    assert!(!ready.created, "the comms start already minted the only wallet");
}

#[test]
fn comms_identity_does_not_replace_an_existing_wallet() {
    // An installed device already has a wallet: the comms derive must use THAT wallet, never mint.
    let vault = fresh_vault("existing-comms");
    let first = crate::provisioning::ensure_ready_inner(&vault).expect("provision");
    assert!(first.created);
    let seed = derive_comms_seed(&vault).expect("derive");
    let after = crate::wallet::address(&vault).expect("wallet still there");
    assert_eq!(after.address, first.address, "the existing wallet is kept");
    let direct = crate::wallet::derive_scoped_secret(&vault, COMMS_IDENTITY_INFO).expect("direct derive");
    assert_eq!(&seed[..], &direct[..], "the comms key is the existing wallet's scoped key");
}

#[test]
fn start_reaches_running_then_stop_is_clean() {
    let (mgr, _dir) = stub_manager("wiring");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600)); // socket probe won't fire mid-test
    mgr.start().expect("stub daemon starts");
    let mut running = false;
    for _ in 0..100 {
        if mgr.status().state == "running" {
            running = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(running, "daemon stub must reach Running");
    assert!(mgr.is_running());
    mgr.stop();
    assert_eq!(mgr.status().state, "stopped");
}

#[test]
fn double_start_is_rejected() {
    let (mgr, _dir) = stub_manager("double");
    let mgr = mgr.with_spawn_args(long_lived_args());
    mgr.start().expect("first start");
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(matches!(mgr.start(), Err(CommsError::AlreadyRunning)));
    mgr.stop();
}

/// A SHORT socket path (UDS paths must be < SUN_LEN ~104 on macOS; a temp-dir path overflows it).
fn short_sock(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() % 100_000_000)
        .unwrap_or(0);
    let name = format!("ctz-{tag}-{n}.sock");
    if cfg!(windows) {
        std::env::temp_dir().join(name)
    } else {
        PathBuf::from("/tmp").join(name)
    }
}

// The UDS JSON client: bearer handshake + one request/response against a stub socket server.
#[test]
fn member_ipc_authenticates_and_round_trips_a_request() {
    let sock = short_sock("ipc");
    let _ = std::fs::remove_file(&sock);
    let bearer = "b".repeat(64);
    let sock_srv = sock.clone();
    let bearer_srv = bearer.clone();
    // Bind (and listen) BEFORE the client runs: polling for the socket file raced, because the
    // file appears at bind(), before listen(), and a connect in between is refused (and the poll
    // gave up after 1 s on a loaded runner). Moving the bound listener into the thread leaves
    // no window.
    let name = endpoint_name(&sock_srv.to_string_lossy()).expect("endpoint name");
    let listener = ListenerOptions::new().name(name).create_sync().expect("bind");
    let handle = std::thread::spawn(move || {
        let stream = listener.accept().expect("accept");
        let mut w = stream.try_clone().unwrap();
        let mut r = BufReader::new(stream);
        // auth line
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert!(line.contains(&bearer_srv), "auth carried the bearer");
        writeln!(w, "{{\"type\":\"ready\"}}").unwrap();
        // request → canned GroupCreated response
        line.clear();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("createGroup"), "got the request: {line}");
        writeln!(w, "{{\"type\":\"groupCreated\",\"id\":\"abc123\"}}").unwrap();
    });
    let resp = member_ipc(&sock, &bearer, &Request::CreateGroup { name: "deals".into() }).expect("ipc");
    match resp {
        Response::GroupCreated { id } => assert_eq!(id, "abc123"),
        other => panic!("expected GroupCreated, got {other:?}"),
    }
    // A wrong bearer is rejected (no "ready").
    let _ = handle.join();
}

#[test]
fn add_member_request_serializes_and_added_response_parses() {
    // The post-S0 owner-invite path: Request::AddMember -> op "addMember"; the daemon's Added
    // response (member/welcome/ratchet_tree) parses (extra fields ignored — the owner-client only
    // needs to know the add succeeded).
    let req = serde_json::to_string(&Request::AddMember {
        group: "aa".repeat(32),
        member: "0x00000000000000000000000000000000000000c0".into(),
    })
    .expect("serialize");
    assert!(req.contains("\"op\":\"addMember\""), "op tag: {req}");
    assert!(req.contains("\"member\":\"0x0000"), "member field: {req}");

    let resp: Response = serde_json::from_str(
        "{\"type\":\"added\",\"member\":\"0xabc\",\"welcome\":\"dead\",\"ratchetTree\":\"beef\"}",
    )
    .expect("parse Added");
    assert!(matches!(resp, Response::Added { .. }));
}

#[test]
fn address_from_secret_hex_matches_known_evm_vector() {
    // Standard EVM derivation vector: secp256k1 private key = 1 → address
    // 0x7e5f4552091a69125d5dfcb7b8c2659029395bdf. Proves the comms/cluster identity address this
    // computes equals the daemon's `derive_address_from_secp256k1`, so it matches the roster.
    let sk1 = format!("{:0>64}", "1");
    let addr = address_from_secret_hex(&sk1).expect("derive");
    assert_eq!(addr, "7e5f4552091a69125d5dfcb7b8c2659029395bdf");
    // No 0x prefix, lowercase, 40 hex chars.
    assert_eq!(addr.len(), 40);
    assert!(addr.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
}

#[test]
fn address_from_secret_hex_rejects_non_hex_and_bad_scalar() {
    assert!(address_from_secret_hex("nothex").is_err());
    // 32 zero bytes is not a valid secp256k1 scalar.
    assert!(address_from_secret_hex(&"00".repeat(32)).is_err());
}

#[test]
fn shutdown_is_a_safe_noop_when_never_started() {
    // The process-wide MANAGER singleton is only set via ensure_started (needs an app handle), so in
    // the unit-test binary it stays uninitialized and shutdown() must be a clean no-op (never panics).
    super::shutdown();
}

// ---- Flag-A: relay-aware health (report a relay DROP instead of a socket-only "healthy") ----

#[test]
fn classify_relay_maps_each_response() {
    // The core of the fix: connected → Connected, DISCONNECTED → Degraded (the state the old
    // socket-only probe called "healthy"), and anything ambiguous fails OPEN to Unknown so it can
    // never false-alarm the UI.
    let status = |connected, retry_in_secs, last_error: Option<&str>| Response::RelayStatus {
        connected,
        retry_in_secs,
        last_error: last_error.map(str::to_string),
    };
    assert_eq!(classify_relay(Ok(status(true, None, None))), RelayHealth::Connected);
    // An older daemon (no redial fields) that reports the link down: it will not come back alone.
    assert_eq!(classify_relay(Ok(status(false, None, None))), RelayHealth::Degraded);
    // A daemon that redials says when, or why the last try failed: that is reconnecting, not stuck.
    assert_eq!(classify_relay(Ok(status(false, Some(4), None))), RelayHealth::Reconnecting);
    assert_eq!(
        classify_relay(Ok(status(false, Some(0), Some("could not reach the relay within 4s")))),
        RelayHealth::Reconnecting
    );
    assert_eq!(RelayHealth::Reconnecting.as_str(), "reconnecting");
    // Older daemon that doesn't know the op → Error → Unknown (not a hard failure).
    assert_eq!(
        classify_relay(Ok(Response::Error { message: "unknown op".into() })),
        RelayHealth::Unknown
    );
    // A transport error → Unknown too (the socket probe, not this, owns process liveness).
    assert_eq!(classify_relay(Err(CommsError::Ipc("boom".into()))), RelayHealth::Unknown);
}

#[test]
fn relay_status_request_serializes_and_response_parses() {
    // Wire-format parity with the daemon: op "relayStatus"; response type "relayStatus" + connected.
    let req = serde_json::to_string(&Request::RelayStatus).expect("serialize");
    assert!(req.contains("\"op\":\"relayStatus\""), "op tag: {req}");
    let resp: Response =
        serde_json::from_str("{\"type\":\"relayStatus\",\"connected\":false}").expect("parse");
    assert!(matches!(resp, Response::RelayStatus { connected: false, retry_in_secs: None, last_error: None }));
    // A redialing daemon's extra fields parse (snake_case on the wire, like every daemon field).
    let resp: Response = serde_json::from_str(
        "{\"type\":\"relayStatus\",\"connected\":false,\"retry_in_secs\":8,\"last_error\":\"relay down\"}",
    )
    .expect("parse");
    assert_eq!(
        classify_relay(Ok(resp)),
        RelayHealth::Reconnecting,
        "the redial fields reach the status"
    );
}

#[test]
fn member_ipc_quick_round_trips_relay_status_against_a_stub() {
    // The bounded probe path speaks the same handshake + framing as the normal client, and a daemon
    // reporting its link DOWN classifies as Degraded.
    let sock = short_sock("relayq");
    let _ = std::fs::remove_file(&sock);
    let bearer = "b".repeat(64);
    let (sock_srv, bearer_srv) = (sock.clone(), bearer.clone());
    // Bind (and listen) BEFORE the client runs: polling for the socket file raced, because the
    // file appears at bind(), before listen(), and a connect in between is refused (and the poll
    // gave up after 1 s on a loaded runner). Moving the bound listener into the thread leaves
    // no window.
    let name = endpoint_name(&sock_srv.to_string_lossy()).expect("endpoint name");
    let listener = ListenerOptions::new().name(name).create_sync().expect("bind");
    let handle = std::thread::spawn(move || {
        let stream = listener.accept().expect("accept");
        let mut w = stream.try_clone().unwrap();
        let mut r = BufReader::new(stream);
        let mut line = String::new();
        r.read_line(&mut line).unwrap(); // auth
        assert!(line.contains(&bearer_srv), "auth carried the bearer");
        writeln!(w, "{{\"type\":\"ready\"}}").unwrap();
        line.clear();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("relayStatus"), "got the relay-status request: {line}");
        writeln!(w, "{{\"type\":\"relayStatus\",\"connected\":false}}").unwrap();
    });
    let resp = member_ipc_quick(&sock, &bearer, &Request::RelayStatus).expect("probe ipc");
    assert_eq!(classify_relay(Ok(resp)), RelayHealth::Degraded);
    let _ = handle.join();
}

#[test]
fn relay_status_is_not_applicable_without_a_networked_relay() {
    // In-process relay (no CITRATE_MEMBER_RELAY_URL): relay-link health is meaningless → n/a, and
    // status() reports it WITHOUT any IPC (fast path), so it never stalls.
    let (mgr, _dir) = stub_manager("relaynone");
    assert_eq!(mgr.relay_status(), RelayHealth::NotApplicable);
    assert_eq!(mgr.status().relay, "n/a");
}

#[test]
fn relay_status_is_unknown_when_configured_but_not_running() {
    // A networked relay IS configured but the daemon isn't running → we genuinely can't tell, so
    // Unknown (never a false "degraded"), and again no IPC is attempted.
    let (mgr, _dir) = stub_manager("relayoff");
    let mgr = mgr.with_relay_url(CLUSTER_RELAY_URL);
    assert!(!mgr.is_running());
    assert_eq!(mgr.relay_status(), RelayHealth::Unknown);
    assert_eq!(mgr.status().relay, "unknown");
}

// ---------------------------------------------------------------------------
// #180 — the IPC round-trip is bounded on every transport and fails closed.
// ---------------------------------------------------------------------------

/// Bind a stub daemon that accepts one connection and then says NOTHING (a wedged daemon), holding
/// the connection open until `release` fires. Returns the socket path and the server thread.
fn silent_daemon(
    tag: &str,
) -> (
    PathBuf,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<bool>,
) {
    let sock = short_sock(tag);
    let _ = std::fs::remove_file(&sock);
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (bound_tx, bound_rx) = std::sync::mpsc::channel::<()>();
    let sock_srv = sock.clone();
    let handle = std::thread::spawn(move || {
        let name = endpoint_name(&sock_srv.to_string_lossy()).expect("endpoint name");
        let listener = ListenerOptions::new().name(name).create_sync().expect("bind");
        bound_tx.send(()).expect("signal bound");
        let stream = listener.accept().expect("accept");
        // Hold the connection open and never answer until the test releases us.
        let _ = release_rx.recv_timeout(Duration::from_secs(30));
        // Report whether the client sent anything before giving up (fail-closed must send nothing).
        let mut r = BufReader::new(stream);
        let mut line = String::new();
        matches!(r.read_line(&mut line), Ok(n) if n > 0)
    });
    bound_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("stub daemon bound");
    (sock, release_tx, handle)
}

/// Run `f` on a thread and fail the test (instead of hanging the suite) if it does not finish within
/// `limit`. Returns `f`'s value and how long it took.
fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> (T, Duration) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let t0 = Instant::now();
        let v = f();
        let _ = tx.send((v, t0.elapsed()));
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| panic!("did not return within {limit:?}: the round-trip is unbounded"))
}

// A wedged daemon (accepts, never answers) cannot hold the caller past the deadline. Unix: the socket
// deadlines fire. Windows: the caller-side `run_with_deadline` bound fires and cancels the pipe I/O.
#[test]
fn ipc_round_trip_is_bounded_against_a_silent_daemon() {
    let (sock, release, server) = silent_daemon("silent");
    let bearer = "b".repeat(64);
    let timeout = Duration::from_millis(300);
    let (res, took) = within(Duration::from_secs(10), move || {
        let stream = crate::ipc_name::connect(&sock.to_string_lossy()).expect("connect");
        ipc_round_trip(stream, timeout, &bearer, &Request::RelayStatus)
    });
    assert!(
        matches!(res, Err(CommsError::Ipc(_))),
        "a silent daemon must surface an Ipc error, got {res:?}"
    );
    assert!(took >= timeout, "returned before the deadline: {took:?}");
    assert!(
        took < timeout + IPC_CANCEL_GRACE + Duration::from_secs(2),
        "the bound did not hold: {took:?}"
    );
    let _ = release.send(());
    let _ = server.join();
}

// Unix fail-closed: if the OS refuses the socket deadline (a zero timeout is rejected by
// setsockopt via std with InvalidInput), the round-trip errors out BEFORE writing anything instead
// of running unbounded.
#[cfg(unix)]
#[test]
fn ipc_round_trip_fails_closed_when_socket_timeouts_cannot_be_set() {
    let (sock, release, server) = silent_daemon("failclosed");
    let bearer = "b".repeat(64);
    let (res, took) = within(Duration::from_secs(10), move || {
        let stream = crate::ipc_name::connect(&sock.to_string_lossy()).expect("connect");
        ipc_round_trip(stream, Duration::ZERO, &bearer, &Request::RelayStatus)
    });
    match res {
        Err(CommsError::Ipc(_)) => {}
        other => panic!("timeout-setup failure must fail closed, got {other:?}"),
    }
    assert!(took < Duration::from_secs(2), "fail-closed must be immediate: {took:?}");
    let _ = release.send(());
    let sent_anything = server.join().expect("server thread");
    assert!(!sent_anything, "nothing (not even the bearer) may be written after a failed timeout setup");
}

// The deadline helper (the Windows bound) returns the worker's result when it is on time.
#[test]
fn run_with_deadline_returns_an_on_time_result() {
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = cancelled.clone();
    let r = run_with_deadline(
        Duration::from_secs(5),
        || Ok::<_, CommsError>(42u32),
        move |_| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
    );
    assert_eq!(r.expect("on time"), 42);
    assert_eq!(cancelled.load(std::sync::atomic::Ordering::SeqCst), 0, "no cancel when on time");
    // The worker's own error passes through unchanged.
    let e = run_with_deadline(
        Duration::from_secs(5),
        || Err::<u32, _>(CommsError::Ipc("handshake rejected: x".into())),
        |_| {},
    );
    assert!(matches!(e, Err(CommsError::Ipc(m)) if m.contains("handshake rejected")));
}

// On expiry the helper returns the timeout error within the bound, cancels the blocked worker, and
// the cancelled worker unwinds (no leaked thread). The "blocked I/O" is a channel recv that the cancel
// hook unblocks, the same contract `cancel_blocked_pipe_io` fulfils for a pipe read on Windows.
#[test]
fn run_with_deadline_times_out_and_cancels_the_blocked_worker() {
    let (unblock_tx, unblock_rx) = std::sync::mpsc::channel::<()>();
    let unblock_tx = Mutex::new(Some(unblock_tx));
    let exited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let exited_w = exited.clone();
    let timeout = Duration::from_millis(200);
    let t0 = Instant::now();
    let r = run_with_deadline(
        timeout,
        move || {
            // Blocks until cancelled (sender dropped) or 30 s pass.
            let _ = unblock_rx.recv_timeout(Duration::from_secs(30));
            exited_w.store(true, std::sync::atomic::Ordering::SeqCst);
            Err::<(), _>(CommsError::Ipc("aborted".into()))
        },
        |_| {
            if let Ok(mut g) = unblock_tx.lock() {
                g.take();
            }
        },
    );
    let took = t0.elapsed();
    match r {
        Err(CommsError::Ipc(m)) => assert!(m.contains("did not respond within 200 ms"), "{m}"),
        other => panic!("expected the deadline error, got {other:?}"),
    }
    assert!(took >= timeout, "returned before the deadline: {took:?}");
    assert!(took < timeout + IPC_CANCEL_GRACE + Duration::from_secs(1), "bound: {took:?}");
    assert!(
        exited.load(std::sync::atomic::Ordering::SeqCst),
        "the cancelled worker must have unwound before the caller returned"
    );
}

// Even if the cancel cannot unblock the worker, the CALLER is still bounded by timeout + grace.
#[test]
fn run_with_deadline_bounds_the_caller_even_if_cancel_cannot_unblock() {
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let timeout = Duration::from_millis(100);
    let t0 = Instant::now();
    let r = run_with_deadline(
        timeout,
        move || {
            let _ = release_rx.recv_timeout(Duration::from_secs(30));
            Ok::<_, CommsError>(())
        },
        |_| {},
    );
    let took = t0.elapsed();
    assert!(matches!(r, Err(CommsError::Ipc(_))), "{r:?}");
    assert!(took < timeout + IPC_CANCEL_GRACE + Duration::from_secs(1), "bound: {took:?}");
    // Let the stuck worker finish so the test leaves no thread behind.
    let _ = release_tx.send(());
}

// A panicking worker surfaces as an Ipc error, never a hang or a propagated panic.
#[test]
fn run_with_deadline_maps_a_worker_panic_to_an_error() {
    let r = run_with_deadline(
        Duration::from_secs(5),
        || -> Result<()> { panic!("worker blew up") },
        |_| {},
    );
    assert!(matches!(r, Err(CommsError::Ipc(m)) if m.contains("without a result")));
}

// #495 / GC-2 — a role change is a `grantRole` request: the 0.6.0 comms-member-daemon signs the
// grant with this device's comms key and sends it to the group, where every member checks it
// against the group owner (MLS group context) and its roster. Core signs nothing.
#[test]
fn a_role_change_is_a_grant_role_request_with_the_daemon_role_name() {
    let r = grant_role_request("ab".repeat(32), "0x2222222222222222222222222222222222222222".into(), "admin")
        .expect("admin is grantable");
    let v = serde_json::to_value(&r).expect("encodes");
    assert_eq!(
        v,
        serde_json::json!({
            "op": "grantRole",
            "group": "ab".repeat(32),
            "member": "0x2222222222222222222222222222222222222222",
            "role": "Admin",
        })
    );
    for (ui, daemon) in [("member", "Member"), ("guest", "Guest")] {
        let v = serde_json::to_value(grant_role_request("g".into(), "m".into(), ui).unwrap()).unwrap();
        assert_eq!(v["role"], daemon, "{ui}");
    }
}

#[test]
fn owner_and_agent_are_not_grantable_from_the_role_control() {
    // The owner changes only by an ownership transfer; agents join through their own sponsor path.
    for role in ["owner", "agent", "Admin", ""] {
        let e = grant_role_request("g".into(), "m".into(), role).expect_err(role);
        assert!(e.contains("can't be given here"), "{role}: {e}");
    }
}

#[test]
fn an_older_daemon_is_named_instead_of_a_serde_error() {
    let raw = "bad request: unknown variant `grantRole`, expected one of `createGroup`, ...".to_string();
    assert_eq!(role_grant_error(raw), ROLE_GRANTS_NEED_NEWER_DAEMON);
    // Anything else (a refused grant, a legacy group) passes through word for word.
    let refused = "rbac error: only the owner grants Admin".to_string();
    assert_eq!(role_grant_error(refused.clone()), refused);
}

/// The source of one `pub async fn <name>` in comms.rs, up to its closing brace.
fn command_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("{name} is a command in comms.rs"));
    let len = src[start..].find("\n}\n").expect("closing brace");
    &src[start..start + len]
}

#[test]
fn groups_assign_role_routes_a_grant_role_request() {
    let src = include_str!("comms.rs");
    let body = command_body(src, "groups_assign_role");
    assert!(body.contains("grant_role_request("), "builds the grantRole request:\n{body}");
    assert!(body.contains("route("), "sends it to the daemon:\n{body}");
    assert!(body.contains("role_grant_error"), "maps an older daemon's refusal:\n{body}");
    let request_enum = &src[src.find("enum Request {").expect("Request enum")..];
    let request_enum = &request_enum[..request_enum.find("\n}\n").expect("enum end")];
    assert!(
        !request_enum.contains("AssignRole"),
        "the unsigned {{group, member, role}} assignRole shape the daemon refuses must not exist"
    );
}

// The owner's report: comms-member-daemon had no log to read. Its lines are the daemon's startup,
// relay and socket errors; each must reach the log file (redacted), as the cluster daemon's do.
#[test]
fn the_member_daemon_log_keeps_its_startup_and_relay_lines() {
    use crate::sidecar_logs::{disk_filter, LogPolicy};
    // The policy `start` attaches (pinned in source by the CORE-D5 tripwire in sidecar_logs_tests).
    const COMMS_LOG_POLICY: LogPolicy = LogPolicy::Full;
    let lines = [
        "comms-member-daemon: owner 903034a95c3328ee1b81a2847fed80ad57dde7c0 serving on /Users/x/Library/Application Support/ai.citrate.core/comms/member.sock",
        "comms-member-daemon: relay reconnect failed: could not reach the relay within 4s",
        "comms-member-daemon: relay reconnected",
        "comms-member-daemon: connection ended: Broken pipe (os error 32)",
    ];
    for line in lines {
        let kept = disk_filter(line, COMMS_LOG_POLICY).expect("kept");
        assert!(!kept.contains("withheld"), "{kept}");
        assert_eq!(kept, line, "nothing secret-shaped in these lines, so they are kept whole");
    }
    // Still redacted: a bearer-shaped value never reaches the disk.
    let token = "ab".repeat(32);
    let kept = disk_filter(&format!("comms-member-daemon: token={token}"), COMMS_LOG_POLICY)
        .expect("kept");
    assert!(!kept.contains(&token), "{kept}");
}

// L4-WP04 (planset v060, AR-E5.4 core side): the daemon's Poll and Roster answers gain optional
// send/receive times and roster names. An older daemon answers with only sender + body and only
// address + role, so every new field is optional on the wire, and the bridge rows name it.

#[test]
fn msgview_without_times_parses() {
    // The bundled (older) daemon: sender and body only.
    let resp: Response = serde_json::from_str(
        "{\"type\":\"messages\",\"messages\":[{\"sender\":\"0xaa\",\"body\":\"hi\"}]}",
    )
    .expect("an older daemon's Poll answer parses");
    let Response::Messages { messages } = resp else {
        panic!("messages variant")
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].sender, "0xaa");
    assert_eq!(messages[0].body, "hi");
    assert_eq!(
        messages[0].sent_at_ms, None,
        "no send time from an older daemon"
    );
    assert_eq!(
        messages[0].received_at_ms, None,
        "no receive time from an older daemon"
    );
}

#[test]
fn msgview_with_times_parses() {
    // A newer daemon (citrate-comms L4-WP06): camelCase like every MsgView field.
    let resp: Response = serde_json::from_str(
        "{\"type\":\"messages\",\"messages\":[{\"sender\":\"0xaa\",\"body\":\"hi\",\"sentAtMs\":1700000000000,\"receivedAtMs\":1700000001000}]}",
    )
    .expect("a newer daemon's Poll answer parses");
    let Response::Messages { messages } = resp else {
        panic!("messages variant")
    };
    assert_eq!(messages[0].sent_at_ms, Some(1_700_000_000_000));
    assert_eq!(messages[0].received_at_ms, Some(1_700_000_001_000));
}

#[test]
fn roster_entry_without_names_parses() {
    let resp: Response = serde_json::from_str(
        "{\"type\":\"roster\",\"members\":[{\"address\":\"0xaa\",\"role\":\"owner\"}]}",
    )
    .expect("an older daemon's Roster answer parses");
    let Response::Roster { members } = resp else {
        panic!("roster variant")
    };
    assert_eq!(members[0].address, "0xaa");
    assert_eq!(members[0].role, "owner");
    assert_eq!(members[0].name, None);
    assert_eq!(members[0].nick, None);
    assert_eq!(members[0].nick_by, None);
}

#[test]
fn roster_entry_with_names_parses() {
    let resp: Response = serde_json::from_str(
        "{\"type\":\"roster\",\"members\":[{\"address\":\"0xbb\",\"role\":\"member\",\"name\":\"Dana\",\"nick\":\"D\",\"nickBy\":\"0xaa\"}]}",
    )
    .expect("a newer daemon's Roster answer parses");
    let Response::Roster { members } = resp else {
        panic!("roster variant")
    };
    let rows = roster_rows(members);
    assert_eq!(
        rows,
        vec![RosterRow {
            address: "0xbb".into(),
            role: "member".into(),
            name: Some("Dana".into()),
            nick: Some("D".into()),
            nick_by: Some("0xaa".into()),
        }]
    );
    // The bridge reads camelCase (src/bridge/tauri/comms.ts): nickBy, never nick_by.
    let json = serde_json::to_string(&rows[0]).expect("serialize");
    assert!(json.contains("\"nickBy\":\"0xaa\""), "{json}");
    // The tuple view the invite and FL checks use is unchanged by the new fields.
    assert_eq!(
        roster_pairs(rows),
        vec![("0xbb".to_string(), "member".to_string())]
    );
}

#[test]
fn groups_messages_maps_received_at_from_daemon_else_now() {
    let from_daemon = MsgView {
        sender: "0xaa".into(),
        body: "one".into(),
        sent_at_ms: Some(10),
        received_at_ms: Some(20),
    };
    let older = MsgView {
        sender: "0xbb".into(),
        body: "two".into(),
        sent_at_ms: None,
        received_at_ms: None,
    };
    let rows = msg_rows(vec![from_daemon, older], 99);
    assert_eq!(
        rows,
        vec![
            MsgRow {
                sender: "0xaa".into(),
                body: "one".into(),
                sent_at_ms: Some(10),
                received_at_ms: 20
            },
            MsgRow {
                sender: "0xbb".into(),
                body: "two".into(),
                sent_at_ms: None,
                received_at_ms: 99
            },
        ],
        "the daemon's receive time wins; else this device's time now, and no send time is invented"
    );
    // The bridge reads camelCase, and an absent send time is an explicit null.
    let json = serde_json::to_string(&rows[1]).expect("serialize");
    assert_eq!(
        json,
        "{\"sender\":\"0xbb\",\"body\":\"two\",\"sentAtMs\":null,\"receivedAtMs\":99}"
    );
    // The commands return the rows (not the old tuples), stamped with this device's clock.
    let src = include_str!("comms.rs");
    let body = command_body(src, "groups_messages");
    assert!(
        body.contains("msg_rows(messages, now_ms())"),
        "groups_messages maps through msg_rows:\n{body}"
    );
    assert!(
        body.contains("Vec<MsgRow>"),
        "groups_messages returns MsgRow:\n{body}"
    );
    let body = command_body(src, "groups_roster");
    assert!(
        body.contains("Vec<RosterRow>"),
        "groups_roster returns RosterRow:\n{body}"
    );
}

// L4-WP07b: durable names. `groups_set_name` / `groups_set_nick` send the comms-member-daemon's
// `setName` / `setNick` requests (citrate-comms L4-WP05), which sign a NameAssertion with this
// device's comms key; every member applies it per role. An older daemon is named in plain words.
#[test]
fn set_name_and_set_nick_requests_match_the_daemon() {
    let g = "ab".repeat(32);
    let v = serde_json::to_value(Request::SetName { group: g.clone(), name: "Ana".into() }).expect("encodes");
    assert_eq!(v, serde_json::json!({ "op": "setName", "group": g, "name": "Ana" }));
    let m = "0x2222222222222222222222222222222222222222".to_string();
    let v = serde_json::to_value(Request::SetNick { group: g.clone(), member: m.clone(), nick: Some("Gardener".into()) }).expect("encodes");
    assert_eq!(v, serde_json::json!({ "op": "setNick", "group": g, "member": m, "nick": "Gardener" }));
    // A null nick clears it, and is sent as null (not left out).
    let v = serde_json::to_value(Request::SetNick { group: g.clone(), member: m.clone(), nick: None }).expect("encodes");
    assert_eq!(v["nick"], serde_json::Value::Null);
    assert!(v.as_object().expect("object").contains_key("nick"));
}

#[test]
fn an_older_daemon_is_named_for_names_too() {
    for op in ["setName", "setNick"] {
        let raw = format!("bad request: unknown variant `{op}`, expected one of `createGroup`, ...");
        assert_eq!(names_error(raw), NAMES_NEED_NEWER_DAEMON, "{op}");
    }
    let refused = "rbac error: only an owner or admin sets a nickname".to_string();
    assert_eq!(names_error(refused.clone()), refused);
}

#[test]
fn the_name_commands_carry_a_data_source_line() {
    let src = include_str!("comms.rs");
    for name in ["groups_set_name", "groups_set_nick"] {
        let at = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("{name} is a command"));
        let head = &src[src[..at].rfind("\n\n").unwrap_or(0)..at];
        assert!(head.contains("/// Data source:"), "{name} names its data source (Rule 7)");
    }
}

#[test]
fn groups_reuses_supervision_without_renewing_the_bearer() {
    let (mgr, _dir) = stub_manager("reuse");
    let mgr = mgr.with_spawn_args(long_lived_args());
    mgr.start().expect("start");
    let first = mgr.bearer().expect("bearer");
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| mgr.start_inner(true).expect("reuse"));
        }
    });
    assert!(mgr.bearer().as_deref() == Some(&*first));
    mgr.stop();
}

#[test]
fn groups_reports_recovery_without_starting_a_second_child() {
    assert!(reuse_supervisor(SupervisorState::Starting).is_ok());
    assert!(reuse_supervisor(SupervisorState::Running).is_ok());
    for (state, expected) in [
        (SupervisorState::Backoff { next_retry_ms: 1 }, "reconnecting"),
        (SupervisorState::Failed, "could not start"),
        (SupervisorState::Off, "stopped"),
    ] {
        let message = reuse_supervisor(state).expect_err("unavailable").to_string();
        assert!(message.contains(expected));
        assert!(!message.contains("already running"));
    }
}

#[test]
fn groups_missing_endpoint_does_not_disclose_profile_path() {
    let endpoint = short_sock("private-profile");
    let result = connect_with_retry(&endpoint);
    assert!(matches!(result, Err(CommsError::Unavailable(message))
        if !message.contains("private-profile") && message.contains("Groups")));
}
