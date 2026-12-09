//! L9-WP07 (AR-E15.3, E15.6; profile P-TLS): Core's HTTPS clients offer hybrid post-quantum key
//! exchange (X25519MLKEM768) first, speak TLS 1.3 only, and still reach a classical-only server.
//!
//! The handshake tests run a real TLS 1.3 server on loopback (rustls, aws-lc-rs, a throwaway
//! self-signed certificate minted per test with rcgen) and connect with the clients Core ships:
//! a ureq 3 agent and a reqwest 0.13 client, each built the way Core builds them (no provider set
//! on the client, so the process default from `tls_provider::install` is what they use). The
//! negotiated group is read on the server side of each connection.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use rustls::crypto::{aws_lc_rs, CryptoProvider, SupportedKxGroup};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{CipherSuite, NamedGroup, ProtocolVersion, ServerConfig, ServerConnection};

use super::tls_provider::{self, Installed};

const HYBRID: NamedGroup = NamedGroup::X25519MLKEM768;
static TLS13_ONLY: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];
static TLS12_ONLY: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS12];

fn cert() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let c = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("cert");
    (
        c.cert.der().clone(),
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(c.key_pair.serialize_der())),
    )
}

/// What the server saw on its one connection.
#[derive(Debug)]
struct Seen {
    completed: bool,
    group: Option<NamedGroup>,
    version: Option<ProtocolVersion>,
}

/// A one-connection HTTPS server on loopback that offers only `groups` and `versions`. Answers
/// any request with `200 ok`. Returns the port, the certificate to trust, and what it saw (sent
/// once the handshake ends, whether it succeeded or not).
fn serve_once(
    groups: Vec<&'static dyn SupportedKxGroup>,
    versions: &'static [&'static rustls::SupportedProtocolVersion],
) -> (u16, CertificateDer<'static>, mpsc::Receiver<Seen>) {
    let (c, k) = cert();
    let provider = CryptoProvider {
        kx_groups: groups,
        ..aws_lc_rs::default_provider()
    };
    let cfg = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(versions)
        .expect("server versions")
        .with_no_client_auth()
        .with_single_cert(vec![c.clone()], k)
        .expect("server cert");
    let cfg = Arc::new(cfg);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut tcp, _)) = listener.accept() else {
            return;
        };
        let mut conn = ServerConnection::new(cfg).expect("server conn");
        let mut ok = true;
        while conn.is_handshaking() {
            if conn.complete_io(&mut tcp).is_err() {
                ok = false;
                break;
            }
        }
        let _ = tx.send(Seen {
            completed: ok,
            group: conn.negotiated_key_exchange_group().map(|g| g.name()),
            version: conn.protocol_version(),
        });
        if !ok {
            return;
        }
        let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
        let mut buf = [0u8; 4096];
        let mut req = Vec::new();
        while !req.windows(4).any(|w| w == b"\r\n\r\n") {
            match tls.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => req.extend_from_slice(&buf[..n]),
            }
        }
        let _ =
            tls.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok");
        let _ = tls.flush();
        conn.send_close_notify();
        let _ = conn.complete_io(&mut tcp);
    });
    (port, c, rx)
}

/// A ureq agent as Core builds one (no provider on the agent), trusting only `cert`.
fn ureq_get(port: u16, cert: &CertificateDer<'static>) -> Result<String, String> {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::new_with_certs(&[
            ureq::tls::Certificate::from_der(cert.as_ref()).to_owned(),
        ]))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();
    let mut resp = agent
        .get(&format!("https://localhost:{port}/"))
        .call()
        .map_err(|e| e.to_string())?;
    resp.body_mut().read_to_string().map_err(|e| e.to_string())
}

/// A reqwest client as the updater builds one (no provider on the client), trusting only `cert`.
fn reqwest_get(port: u16, cert: &CertificateDer<'static>) -> Result<String, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .tls_certs_only([
                reqwest::Certificate::from_der(cert.as_ref()).map_err(|e| e.to_string())?
            ])
            .build()
            .map_err(|e| e.to_string())?;
        client
            .get(format!("https://localhost:{port}/"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())
    })
}

// ---- characterization (what Core did before WP07) ----

/// Before WP07 no default provider was installed, so ureq fell back to `ring` and the updater
/// installed `ring`: classical key exchange only. Kept as the record of that behavior.
#[test]
fn characterize_ring_fallback_is_classical() {
    let ring = rustls::crypto::ring::default_provider();
    assert!(!ring.kx_groups.is_empty());
    assert!(
        ring.kx_groups
            .iter()
            .all(|g| !tls_provider::is_post_quantum(g.name())),
        "ring offers no post-quantum group"
    );
}

// ---- the provider ----

#[test]
fn provider_offers_hybrid_first_then_classical_fallback() {
    let p = tls_provider::provider_for(false);
    let groups: Vec<NamedGroup> = p.kx_groups.iter().map(|g| g.name()).collect();
    assert_eq!(
        groups,
        vec![
            HYBRID,
            NamedGroup::X25519,
            NamedGroup::secp256r1,
            NamedGroup::secp384r1
        ]
    );
}

#[test]
fn provider_is_tls13_only_with_aes_gcm() {
    let p = tls_provider::provider_for(false);
    let suites: Vec<CipherSuite> = p.cipher_suites.iter().map(|s| s.suite()).collect();
    assert_eq!(
        suites,
        vec![
            CipherSuite::TLS13_AES_256_GCM_SHA384,
            CipherSuite::TLS13_AES_128_GCM_SHA256
        ]
    );
    assert!(p
        .cipher_suites
        .iter()
        .all(|s| s.version() == &rustls::version::TLS13));
}

#[test]
fn classical_only_switch_is_exact_and_drops_only_pq_groups() {
    assert!(tls_provider::classical_only_from(Some("1")));
    assert!(tls_provider::classical_only_from(Some(" 1 ")));
    for v in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("yes"),
        Some("11"),
    ] {
        assert!(!tls_provider::classical_only_from(v), "{v:?}");
    }
    let p = tls_provider::provider_for(true);
    let groups: Vec<NamedGroup> = p.kx_groups.iter().map(|g| g.name()).collect();
    assert_eq!(
        groups,
        vec![
            NamedGroup::X25519,
            NamedGroup::secp256r1,
            NamedGroup::secp384r1
        ]
    );
    // The switch never re-enables TLS 1.2.
    assert!(p
        .cipher_suites
        .iter()
        .all(|s| s.version() == &rustls::version::TLS13));
}

#[test]
fn provider_installed_once_before_first_client() {
    assert_eq!(tls_provider::install(), Installed::Ours);
    assert_eq!(tls_provider::install(), Installed::Ours, "idempotent");
    let d = CryptoProvider::get_default().expect("a process default after install");
    assert_eq!(d.kx_groups[0].name(), HYBRID);
}

#[test]
fn foreign_process_provider_fails_closed() {
    const CHILD: &str = "CITRATE_TEST_FOREIGN_TLS_PROVIDER";
    if std::env::var_os(CHILD).is_some() {
        rustls::crypto::ring::default_provider()
            .install_default()
            .expect("isolated child has no provider yet");
        tls_provider::install();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .arg("--exact")
        .arg("lanes::l9::tls_provider_tests::foreign_process_provider_fails_closed")
        .arg("--nocapture")
        .env(CHILD, "1")
        .output()
        .expect("spawn isolated test process");
    assert!(
        !output.status.success(),
        "foreign TLS provider must abort startup"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("foreign TLS provider"),
        "failure must identify the security gate"
    );
}

/// run() and svc_main() install the provider before anything else can build a client: before
/// the Tauri builder (so before every plugin, the updater included) and before the service runs.
#[test]
fn run_and_svc_install_the_provider_first() {
    let src = include_str!("../../lib.rs");
    let body = |sig: &str| -> &str {
        let at = src.find(sig).unwrap_or_else(|| panic!("{sig} in lib.rs"));
        &src[at..]
    };
    let run = body("pub fn run() {");
    let install = run
        .find("lanes::l9::tls_provider::install()")
        .expect("run() installs the TLS provider");
    let builder = run.find("tauri::Builder::default()").expect("builder");
    assert!(install < builder, "install before the builder");

    let svc = body("pub fn svc_main() -> i32 {");
    let install = svc
        .find("lanes::l9::tls_provider::install()")
        .expect("svc_main() installs the TLS provider");
    let svc_run = svc.find("svc_run::svc_main()").expect("svc_run");
    assert!(install < svc_run, "install before the service runs");
}

// ---- real handshakes ----

#[test]
fn ureq_agent_negotiates_x25519mlkem768() {
    tls_provider::install();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519MLKEM768], TLS13_ONLY);
    let body = ureq_get(port, &c).expect("a PQ-only server accepts Core's ureq agent");
    assert_eq!(body, "ok");
    let s = seen.recv().expect("server report");
    assert!(s.completed);
    assert_eq!(s.group, Some(HYBRID));
    assert_eq!(s.version, Some(ProtocolVersion::TLSv1_3));
}

#[test]
fn ureq_prefers_hybrid_when_the_server_offers_both() {
    tls_provider::install();
    // The server lists classical first; Core's first key share is the hybrid one, so the
    // server selects it without a HelloRetryRequest.
    let (port, c, seen) = serve_once(
        vec![
            aws_lc_rs::kx_group::X25519,
            aws_lc_rs::kx_group::X25519MLKEM768,
        ],
        TLS13_ONLY,
    );
    ureq_get(port, &c).expect("handshake");
    assert_eq!(seen.recv().expect("server report").group, Some(HYBRID));
}

#[test]
fn reqwest_client_negotiates_x25519mlkem768() {
    tls_provider::install();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519MLKEM768], TLS13_ONLY);
    let body = reqwest_get(port, &c).expect("a PQ-only server accepts the updater's client");
    assert_eq!(body, "ok");
    assert_eq!(seen.recv().expect("server report").group, Some(HYBRID));
}

#[test]
fn classical_fallback_still_works() {
    tls_provider::install();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519], TLS13_ONLY);
    ureq_get(port, &c).expect("a classical-only server still works during the transition");
    assert_eq!(
        seen.recv().expect("server report").group,
        Some(NamedGroup::X25519)
    );
}

#[test]
fn tls12_refused() {
    tls_provider::install();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519], TLS12_ONLY);
    assert!(
        ureq_get(port, &c).is_err(),
        "a TLS 1.2-only server is refused"
    );
    let s = seen.recv().expect("server report");
    assert!(!s.completed, "no TLS 1.2 session was established");

    let (port, c, _seen) = serve_once(vec![aws_lc_rs::kx_group::X25519], TLS12_ONLY);
    assert!(
        reqwest_get(port, &c).is_err(),
        "the updater's client refuses TLS 1.2 too"
    );
}

// ---- tls_group (WP07 step 3): which group each client key exchange used ----
// Tests share the process-wide counters and run in parallel, so each asserts that its own
// handshake moved the right counter by at least one, never an exact total.

#[test]
fn tls_group_records_the_hybrid_group_for_a_pq_server() {
    tls_provider::install();
    let before = tls_provider::tls_group();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519MLKEM768], TLS13_ONLY);
    ureq_get(port, &c).expect("handshake");
    assert_eq!(seen.recv().expect("server report").group, Some(HYBRID));
    let after = tls_provider::tls_group();
    assert!(
        after.post_quantum > before.post_quantum,
        "a hybrid key exchange is counted as post-quantum: {before:?} -> {after:?}"
    );
    assert!(after.last.is_some());
}

#[test]
fn tls_group_records_classical_when_the_server_takes_the_x25519_half() {
    // The server supports only X25519, so it picks the X25519 share that rustls reuses from the
    // hybrid share (complete_hybrid_component); that path must be counted as classical.
    tls_provider::install();
    let before = tls_provider::tls_group();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::X25519], TLS13_ONLY);
    ureq_get(port, &c).expect("handshake");
    assert_eq!(
        seen.recv().expect("server report").group,
        Some(NamedGroup::X25519)
    );
    let after = tls_provider::tls_group();
    assert!(
        after.classical > before.classical,
        "a classical key exchange is counted as classical: {before:?} -> {after:?}"
    );
}

#[test]
fn tls_group_records_the_group_after_a_hello_retry() {
    // P-256 only: Core's first flight carries no P-256 share, so the server asks again
    // (HelloRetryRequest) and the client starts a fresh P-256 exchange.
    tls_provider::install();
    let before = tls_provider::tls_group();
    let (port, c, seen) = serve_once(vec![aws_lc_rs::kx_group::SECP256R1], TLS13_ONLY);
    reqwest_get(port, &c).expect("handshake after a retry");
    assert_eq!(
        seen.recv().expect("server report").group,
        Some(NamedGroup::secp256r1)
    );
    assert!(tls_provider::tls_group().classical > before.classical);
}

#[test]
fn tls_group_line_names_the_kind() {
    assert_eq!(
        tls_provider::tls_group_line(HYBRID),
        "tls_group=X25519MLKEM768 (post-quantum hybrid)"
    );
    assert_eq!(
        tls_provider::tls_group_line(NamedGroup::X25519),
        "tls_group=X25519 (classical)"
    );
    assert_eq!(
        tls_provider::tls_group_line(NamedGroup::MLKEM1024),
        "tls_group=MLKEM1024 (post-quantum)"
    );
}

#[test]
fn recorded_groups_keep_the_inner_names_fips_and_versions() {
    let ours = tls_provider::provider_for(false);
    let inner = [
        aws_lc_rs::kx_group::X25519MLKEM768,
        aws_lc_rs::kx_group::X25519,
        aws_lc_rs::kx_group::SECP256R1,
        aws_lc_rs::kx_group::SECP384R1,
    ];
    assert_eq!(ours.kx_groups.len(), inner.len());
    for (g, i) in ours.kx_groups.iter().zip(inner) {
        assert_eq!(g.name(), i.name());
        assert_eq!(g.fips(), i.fips(), "{:?}", i.name());
        for v in [ProtocolVersion::TLSv1_2, ProtocolVersion::TLSv1_3] {
            assert_eq!(g.usable_for_version(v), i.usable_for_version(v));
        }
    }
    assert_eq!(
        ours.fips(),
        CryptoProvider {
            kx_groups: inner.to_vec(),
            ..tls_provider::provider_for(false)
        }
        .fips()
    );
}
