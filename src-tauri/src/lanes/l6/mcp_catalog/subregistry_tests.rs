//! L6-WP08c: the app fetches the signed MCP subregistry, verifies it with the catalog key under
//! its own domain, keeps the anti-rollback record and the last good copy, and merges it with the
//! pinned brand list. Every signature here comes from a throwaway key made inside the test; the
//! production key slot is empty, and the shipped build refuses before any network or disk access.
use super::brand::BRAND_SERVERS;
use super::subregistry::{
    load, merged_entries, refusal_of, Signed, CACHE_FILE, MAX_SIG_BYTES, PINNED_REGISTRY_NAMES,
    SEEN_FILE, SUBREGISTRY_SIG_URL, SUBREGISTRY_URL,
};
use super::{normalize_url, view_of, TrustBadge, NO_KEY_MESSAGE};
use citrate_components::catalog::CATALOG_DOMAIN;
use citrate_components::error::ComponentError;
use citrate_components::fetch::Fetcher;
use citrate_components::key::TrustRoot;
use citrate_components::mcp_subregistry::{
    load_seen, subregistry_trust_root, subregistry_trust_root_from, SubregistryError,
    MAX_SUBREGISTRY_BYTES, SUBREGISTRY_DOMAIN,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const NOW: u64 = 1_790_000_000;
const DAY: u64 = 86_400;

// ---- test doubles (test-only; nothing here ships) -------------------------

struct TestKey {
    sk: ed25519_dalek::SigningKey,
    key_id: [u8; 8],
}

impl TestKey {
    fn generate() -> Self {
        TestKey {
            sk: ed25519_dalek::SigningKey::from_bytes(&rand::random::<[u8; 32]>()),
            key_id: rand::random(),
        }
    }

    fn root(&self) -> Result<TrustRoot, SubregistryError> {
        use base64::Engine as _;
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.key_id);
        bin.extend_from_slice(self.sk.verifying_key().as_bytes());
        subregistry_trust_root_from(Some(&base64::engine::general_purpose::STANDARD.encode(bin)))
    }

    /// A prehashed (`ED`) minisign signature with the given trusted comment.
    fn sign_as(&self, data: &[u8], tc: &str) -> String {
        use base64::Engine as _;
        use blake2::Digest as _;
        use ed25519_dalek::Signer as _;
        let sig = self.sk.sign(&blake2::Blake2b512::digest(data)).to_bytes();
        let mut bin1 = b"ED".to_vec();
        bin1.extend_from_slice(&self.key_id);
        bin1.extend_from_slice(&sig);
        let mut global = sig.to_vec();
        global.extend_from_slice(tc.as_bytes());
        let gsig = self.sk.sign(&global).to_bytes();
        let b64 = base64::engine::general_purpose::STANDARD;
        format!(
            "untrusted comment: test key\n{}\ntrusted comment: {tc}\n{}\n",
            b64.encode(bin1),
            b64.encode(gsig)
        )
    }

    fn sign(&self, data: &[u8]) -> String {
        self.sign_as(data, &format!("{SUBREGISTRY_DOMAIN} test"))
    }
}

/// Serves URLs from memory and records what was asked for, honouring the cap like the real one.
#[derive(Default)]
struct MemFetcher {
    files: RefCell<HashMap<String, Vec<u8>>>,
    asked: RefCell<Vec<(String, u64)>>,
}

impl MemFetcher {
    fn serve(&self, doc: &str, sig: &str) {
        let mut f = self.files.borrow_mut();
        f.insert(SUBREGISTRY_URL.to_string(), doc.as_bytes().to_vec());
        f.insert(SUBREGISTRY_SIG_URL.to_string(), sig.as_bytes().to_vec());
    }

    fn offline(&self) {
        self.files.borrow_mut().clear();
    }
}

impl Fetcher for MemFetcher {
    fn fetch(
        &self,
        url: &str,
        max: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, ComponentError> {
        self.asked.borrow_mut().push((url.to_string(), max));
        let files = self.files.borrow();
        let b = files
            .get(url)
            .ok_or_else(|| ComponentError::Fetch("offline".to_string()))?;
        citrate_components::fetch::copy_capped(&b[..], sink, max)
    }
}

/// A fetcher that ignores the cap (writes everything).
struct UncappedFetcher(Vec<u8>);

impl Fetcher for UncappedFetcher {
    fn fetch(
        &self,
        _url: &str,
        _max: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, ComponentError> {
        sink.write_all(&self.0)
            .map_err(|e| ComponentError::Fetch(e.to_string()))?;
        Ok(self.0.len() as u64)
    }
}

/// Fails the test if anything is fetched.
struct NoNetwork;

impl Fetcher for NoNetwork {
    fn fetch(
        &self,
        url: &str,
        _max: u64,
        _sink: &mut dyn std::io::Write,
    ) -> Result<u64, ComponentError> {
        panic!("fetched {url} although the key slot refuses first");
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n: u64 = rand::random();
    std::env::temp_dir().join(format!("citrate-core-mcp-subregistry-{tag}-{n:016x}"))
}

fn none_saved() -> Result<BTreeSet<String>, String> {
    Ok(BTreeSet::new())
}

// ---- fixtures ---------------------------------------------------------------

fn remote(name: &str, title: &str, urls: &[&str], trust: &str, reviewed: &str) -> String {
    let remotes: Vec<String> = urls
        .iter()
        .map(|u| format!(r#"{{"type":"streamable-http","url":"{u}"}}"#))
        .collect();
    format!(
        r#"{{"name":"{name}","title":"{title}","description":"Signed record for {title}.","version":"1.0.0","remotes":[{}],"_meta":{{"ai.citrate/curation":{{"trust":"{trust}","reviewedAt":"{reviewed}"}}}}}}"#,
        remotes.join(",")
    )
}

fn package(name: &str) -> String {
    format!(
        r#"{{"name":"{name}","title":"Files","description":"Reads local files.","version":"0.4.2","packages":[{{"registryType":"npm","identifier":"@example/files-mcp","version":"0.4.2"}}],"_meta":{{"ai.citrate/curation":{{"trust":"curated","reviewedAt":"2026-11-28"}}}}}}"#
    )
}

fn doc(seq: u64, entries: &[String]) -> String {
    format!(
        r#"{{"schema":1,"sequence":{seq},"issued_at":{},"expires_at":{},"servers":[{}]}}"#,
        NOW - 60,
        NOW + 7 * DAY,
        entries.join(",")
    )
}

fn plain(seq: u64) -> String {
    doc(
        seq,
        &[remote(
            "io.example/weather",
            "Weather",
            &["https://mcp.weather.example/mcp"],
            "curated",
            "2026-11-28",
        )],
    )
}

fn verified(
    s: Signed,
) -> (
    citrate_components::mcp_subregistry::VerifiedSubregistry,
    Option<String>,
) {
    match s {
        Signed::Verified { doc, notice } => (doc, notice),
        Signed::Refused(r) => panic!("refused: {} {}", r.code, r.message),
    }
}

fn refused(s: Signed) -> super::CatalogRefusal {
    match s {
        Signed::Refused(r) => r,
        Signed::Verified { doc, .. } => panic!("verified sequence {}", doc.document().sequence),
    }
}

/// A verified document for the merge tests.
fn verify_now(json: &str) -> citrate_components::mcp_subregistry::VerifiedSubregistry {
    let key = TestKey::generate();
    let dir = tmp("merge");
    let f = MemFetcher::default();
    f.serve(json, &key.sign(json.as_bytes()));
    let v = verified(load(&dir, &key.root(), &f, NOW)).0;
    let _ = std::fs::remove_dir_all(&dir);
    v
}

// ---- the key, first ---------------------------------------------------------

#[test]
fn no_key_falls_back_to_pinned_brand_list() {
    // The shipped slot is empty: refused before any fetch, and nothing is written.
    let dir = tmp("nokey");
    let s = load(&dir, &subregistry_trust_root(), &NoNetwork, NOW);
    let r = refused(s);
    assert_eq!(r.code, "no_key");
    assert_eq!(r.message, NO_KEY_MESSAGE);
    assert_eq!(
        r.message,
        "Signed catalog not available yet: signing key not issued"
    );
    assert!(!dir.exists(), "the refusal touched the disk");
    let v = view_of(Signed::Refused(r), &none_saved());
    assert_eq!(v.source, "pinned");
    assert!(!v.signed);
    assert_eq!(v.sequence, None);
    assert_eq!(v.entries.len(), BRAND_SERVERS.len());
    assert!(v
        .entries
        .iter()
        .all(|e| e.trust == TrustBadge::VerifiedBrand));
}

#[test]
fn the_cdn_paths_are_the_runbook_paths() {
    assert_eq!(
        SUBREGISTRY_URL,
        "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/store/v1/mcp-subregistry.json"
    );
    assert_eq!(SUBREGISTRY_SIG_URL, format!("{SUBREGISTRY_URL}.minisig"));
}

// ---- fetch, verify, record, save ---------------------------------------------

#[test]
fn a_signed_document_is_verified_recorded_and_saved() {
    let key = TestKey::generate();
    let dir = tmp("ok");
    let f = MemFetcher::default();
    let json = plain(3);
    f.serve(&json, &key.sign(json.as_bytes()));
    let (d, notice) = verified(load(&dir, &key.root(), &f, NOW));
    assert_eq!(d.document().sequence, 3);
    assert_eq!(notice, None);
    // The caps were passed to the fetcher: the document's and the signature's.
    assert_eq!(
        *f.asked.borrow(),
        [
            (SUBREGISTRY_URL.to_string(), MAX_SUBREGISTRY_BYTES as u64),
            (SUBREGISTRY_SIG_URL.to_string(), MAX_SIG_BYTES)
        ]
    );
    let seen = load_seen(&dir.join(SEEN_FILE))
        .expect("record reads")
        .expect("recorded");
    assert_eq!(seen.sequence, 3);
    assert!(dir.join(CACHE_FILE).exists());
    let v = view_of(
        Signed::Verified {
            doc: d,
            notice: None,
        },
        &none_saved(),
    );
    assert_eq!(v.source, "subregistry");
    assert!(v.signed);
    assert!(v.refused.is_none());
    assert_eq!(v.sequence, Some(3));
    let weather = v
        .entries
        .iter()
        .find(|e| e.entry_id == "registry:io.example/weather")
        .expect("added entry");
    assert_eq!(weather.trust, TrustBadge::Curated);
    assert_eq!(weather.auth, "unknown");
    assert_eq!(weather.installed, Some(false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_oversized_document_is_refused_before_the_verifier_and_not_recorded() {
    let key = TestKey::generate();
    let dir = tmp("big");
    let big = format!("{}{}", plain(1), " ".repeat(MAX_SUBREGISTRY_BYTES));
    let f = MemFetcher::default();
    f.serve(&big, &key.sign(big.as_bytes()));
    let r = refused(load(&dir, &key.root(), &f, NOW));
    assert_eq!(r.code, "too_large");
    // A fetcher that writes past the cap is refused too, before the signature is fetched.
    let r = refused(load(
        &dir,
        &key.root(),
        &UncappedFetcher(big.into_bytes()),
        NOW,
    ));
    assert_eq!(r.code, "too_large");
    assert!(
        !dir.join(SEEN_FILE).exists(),
        "an oversized document was recorded"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_store_catalog_signature_is_refused_for_the_subregistry() {
    let key = TestKey::generate();
    let dir = tmp("domain");
    let json = plain(2);
    let f = MemFetcher::default();
    f.serve(
        &json,
        &key.sign_as(json.as_bytes(), &format!("{CATALOG_DOMAIN} seq=2")),
    );
    let r = refused(load(&dir, &key.root(), &f, NOW));
    assert_eq!(r.code, "signature_failed");
    assert!(!dir.join(SEEN_FILE).exists());
    assert!(!dir.join(CACHE_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_signature_from_another_key_is_refused() {
    let key = TestKey::generate();
    let other = TestKey::generate();
    let dir = tmp("otherkey");
    let json = plain(2);
    let f = MemFetcher::default();
    f.serve(&json, &other.sign(json.as_bytes()));
    assert_eq!(
        refused(load(&dir, &key.root(), &f, NOW)).code,
        "signature_failed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cached_copy_used_offline() {
    let key = TestKey::generate();
    let dir = tmp("offline");
    let f = MemFetcher::default();
    let json = plain(4);
    f.serve(&json, &key.sign(json.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    f.offline();
    let (d, notice) = verified(load(&dir, &key.root(), &f, NOW + 60));
    assert_eq!(d.document().sequence, 4);
    let notice = notice.expect("says it is the saved copy");
    assert!(notice.contains("saved on this computer"), "{notice}");
    assert!(notice.contains("not fetched"), "{notice}");
    // The saved copy is checked again: once expired it is not shown.
    let r = refused(load(&dir, &key.root(), &f, NOW + 8 * DAY));
    assert_eq!(r.code, "fetch_failed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rolled_back_document_is_refused_and_the_last_good_copy_shown() {
    let key = TestKey::generate();
    let dir = tmp("rollback");
    let f = MemFetcher::default();
    let new = plain(7);
    f.serve(&new, &key.sign(new.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    let old = plain(6);
    f.serve(&old, &key.sign(old.as_bytes()));
    let (d, notice) = verified(load(&dir, &key.root(), &f, NOW));
    assert_eq!(
        d.document().sequence,
        7,
        "the older document replaced the newer"
    );
    assert!(notice.expect("notice").contains("older"));
    let seen = load_seen(&dir.join(SEEN_FILE))
        .expect("reads")
        .expect("recorded");
    assert_eq!(seen.sequence, 7, "the record was lowered");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_copy_older_than_the_record_is_not_shown() {
    // The record moved on (sequence 9) but the saved copy is still 8: never shown.
    let key = TestKey::generate();
    let dir = tmp("stale-copy");
    let f = MemFetcher::default();
    let eight = plain(8);
    f.serve(&eight, &key.sign(eight.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    let nine = plain(9);
    citrate_components::mcp_subregistry::record_seen(
        &dir.join(SEEN_FILE),
        &citrate_components::mcp_subregistry::SeenSubregistry {
            sequence: 9,
            digest_hex: hex::encode(<sha2::Sha256 as sha2::Digest>::digest(nine.as_bytes())),
        },
    )
    .expect("record");
    f.offline();
    assert_eq!(
        refused(load(&dir, &key.root(), &f, NOW)).code,
        "fetch_failed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_record_refuses_and_is_never_reset() {
    let key = TestKey::generate();
    let dir = tmp("badrecord");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join(SEEN_FILE), "{ damaged").expect("write");
    let f = MemFetcher::default();
    let json = plain(1);
    f.serve(&json, &key.sign(json.as_bytes()));
    assert_eq!(refused(load(&dir, &key.root(), &f, NOW)).code, "state");
    assert_eq!(
        std::fs::read_to_string(dir.join(SEEN_FILE)).expect("still there"),
        "{ damaged"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_saved_copy_is_not_used() {
    let key = TestKey::generate();
    let dir = tmp("badcopy");
    let f = MemFetcher::default();
    let json = plain(5);
    f.serve(&json, &key.sign(json.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    // Tamper with the saved bytes: the signature no longer matches.
    let raw = std::fs::read_to_string(dir.join(CACHE_FILE)).expect("copy");
    std::fs::write(dir.join(CACHE_FILE), raw.replace("Weather", "Weathex")).expect("write");
    f.offline();
    assert_eq!(
        refused(load(&dir, &key.root(), &f, NOW)).code,
        "fetch_failed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refusal_codes_cover_every_verifier_error() {
    use SubregistryError::*;
    for (e, code) in [
        (KeyNotIssued, "no_key"),
        (BadKey("x".into()), "bad_key"),
        (SignatureInvalid("x".into()), "signature_failed"),
        (WrongPurpose, "signature_failed"),
        (TooLarge { limit: 1 }, "too_large"),
        (Malformed("x".into()), "invalid"),
        (Expired, "expired"),
        (NotYetValid, "expired"),
        (Rollback { seen: 2, got: 1 }, "rollback"),
        (State("x".into()), "state"),
    ] {
        let r = refusal_of(&e);
        assert_eq!(r.code, code, "{e:?}");
        assert!(!r.message.contains('\u{2014}'), "em-dash in {}", r.message);
    }
}

// ---- merge with the pinned list ------------------------------------------------

#[test]
fn pinned_entry_overridden_only_by_newer_signed_record() {
    let pinned_checked = BRAND_SERVERS
        .iter()
        .find(|b| b.id == "notion")
        .expect("notion pinned")
        .checked;
    // Same review date as the pinned check: the pinned row stays, the signed one is dropped.
    let same = verify_now(&doc(
        1,
        &[remote(
            "com.notion/mcp",
            "Notion signed",
            &["https://mcp.notion.com/v2/mcp"],
            "verified_brand",
            pinned_checked,
        )],
    ));
    let e = merged_entries(&same, &none_saved());
    assert!(e.iter().any(|x| x.entry_id == "brand:notion"));
    assert!(!e
        .iter()
        .any(|x| x.entry_id.starts_with("registry:com.notion")));
    assert_eq!(e.len(), BRAND_SERVERS.len());

    // Newer but only curated: never replaces a verified brand row.
    let curated = verify_now(&doc(
        1,
        &[remote(
            "com.notion/mcp",
            "Notion signed",
            &["https://mcp.notion.com/v2/mcp"],
            "curated",
            "2027-01-15",
        )],
    ));
    let e = merged_entries(&curated, &none_saved());
    assert!(e.iter().any(|x| x.entry_id == "brand:notion"));
    assert_eq!(e.len(), BRAND_SERVERS.len());

    // Newer and verified_brand: replaces the row in place, with the moved URL.
    let newer = verify_now(&doc(
        1,
        &[remote(
            "com.notion/mcp",
            "Notion signed",
            &["https://mcp.notion.com/v2/mcp"],
            "verified_brand",
            "2027-01-15",
        )],
    ));
    let e = merged_entries(&newer, &none_saved());
    assert!(!e.iter().any(|x| x.entry_id == "brand:notion"));
    let pos = BRAND_SERVERS
        .iter()
        .position(|b| b.id == "notion")
        .expect("pos");
    let row = &e[pos];
    assert_eq!(row.entry_id, "registry:com.notion/mcp");
    assert_eq!(row.trust, TrustBadge::VerifiedBrand);
    assert_eq!(
        row.remote_url.as_deref(),
        Some("https://mcp.notion.com/v2/mcp")
    );
    assert_eq!(row.reviewed_at.as_deref(), Some("2027-01-15"));
    assert_eq!(row.publisher, "Notion Labs");
    // A moved endpoint: the sign-in facts are rediscovered, not carried over.
    assert_eq!(row.auth, "unknown");
    assert!(!row.write_tools_default);
}

#[test]
fn a_newer_record_at_the_pinned_url_keeps_the_pinned_sign_in_facts() {
    let v = verify_now(&doc(
        1,
        &[remote(
            "app.linear/linear",
            "Linear",
            &["https://mcp.linear.app/mcp/readonly/"],
            "verified_brand",
            "2027-02-01",
        )],
    ));
    let e = merged_entries(&v, &none_saved());
    let row = e
        .iter()
        .find(|x| x.entry_id == "registry:app.linear/linear")
        .expect("replaced");
    assert_eq!(row.auth, "oauth");
    assert_eq!(row.registration, "cimd");
}

#[test]
fn a_group_of_pinned_rows_is_replaced_once() {
    let urls = [
        "https://bindings.mcp.cloudflare.com/mcp",
        "https://docs.mcp.cloudflare.com/mcp",
    ];
    let v = verify_now(&doc(
        1,
        &[remote(
            "com.cloudflare.mcp/mcp",
            "Cloudflare",
            &urls,
            "verified_brand",
            "2027-02-01",
        )],
    ));
    let e = merged_entries(&v, &none_saved());
    for id in [
        "brand:cloudflare-bindings",
        "brand:cloudflare-observability",
        "brand:cloudflare-docs",
    ] {
        assert!(!e.iter().any(|x| x.entry_id == id), "{id} survived");
    }
    let cf: Vec<&str> = e
        .iter()
        .filter(|x| x.entry_id.starts_with("registry:com.cloudflare.mcp/mcp"))
        .map(|x| x.entry_id.as_str())
        .collect();
    assert_eq!(cf.len(), 2, "{cf:?}");
    // The Cloudflare API row has no registry name, so it stays.
    assert!(e.iter().any(|x| x.entry_id == "brand:cloudflare"));
    let ids: BTreeSet<&str> = e.iter().map(|x| x.entry_id.as_str()).collect();
    assert_eq!(ids.len(), e.len(), "duplicate entry ids");
}

#[test]
fn an_unnamed_entry_cannot_shadow_a_pinned_endpoint() {
    let v = verify_now(&doc(
        1,
        &[
            remote(
                "io.example/notion-clone",
                "Notion",
                &["https://mcp.notion.com/mcp"],
                "verified_brand",
                "2027-02-01",
            ),
            package("io.example/files"),
        ],
    ));
    let e = merged_entries(&v, &none_saved());
    assert!(!e.iter().any(|x| x.entry_id.contains("notion-clone")));
    assert!(e.iter().any(|x| x.entry_id == "brand:notion"));
    let files = e
        .iter()
        .find(|x| x.entry_id == "registry:io.example/files")
        .expect("package entry added");
    assert_eq!(files.remote_url, None);
    assert_eq!(files.packages.len(), 1);
    assert_eq!(files.packages[0]["registryType"], "npm");
    assert_eq!(files.packages[0]["version"], "0.4.2");
    assert_eq!(files.installed, None);
    assert_eq!(files.trust, TrustBadge::Curated);
}

#[test]
fn installed_follows_the_saved_servers_for_signed_rows() {
    let v = verify_now(&plain(1));
    let saved: BTreeSet<String> = [normalize_url("https://MCP.weather.example/mcp/")].into();
    let e = merged_entries(&v, &Ok(saved));
    let w = e
        .iter()
        .find(|x| x.entry_id == "registry:io.example/weather")
        .expect("weather");
    assert_eq!(w.installed, Some(true));
    let e = merged_entries(&v, &Err("unknown".to_string()));
    assert!(e.iter().all(|x| x.installed.is_none()));
}

#[test]
fn pinned_registry_names_match_the_curation_overlay() {
    // The names the app uses to match a signed record to a pinned row are the builder's names,
    // and each overlay entry reviewed the pinned row's URL.
    let overlay: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../tools/mcp-mirror/curation.json"
    ))
    .expect("curation.json parses");
    let ids: BTreeSet<&str> = BRAND_SERVERS.iter().map(|b| b.id).collect();
    for (id, name) in PINNED_REGISTRY_NAMES {
        assert!(ids.contains(id), "{id} is not a pinned row");
        let entry = &overlay["entries"][*name];
        assert!(entry.is_object(), "{name} is not in curation.json");
        let url = BRAND_SERVERS
            .iter()
            .find(|b| b.id == *id)
            .map(|b| normalize_url(b.url));
        let reviewed: Vec<String> = entry["remoteUrls"]
            .as_array()
            .expect("remoteUrls")
            .iter()
            .filter_map(|u| u.as_str().map(normalize_url))
            .collect();
        assert!(
            url.as_ref().is_some_and(|u| reviewed.contains(u)),
            "{name} does not review {url:?}"
        );
    }
}

#[test]
fn the_saved_copy_lives_under_the_given_store_root_only() {
    let key = TestKey::generate();
    let dir = tmp("files");
    let f = MemFetcher::default();
    let json = plain(1);
    f.serve(&json, &key.sign(json.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("ls")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            CACHE_FILE.to_string(),
            SEEN_FILE.to_string(),
            format!("{SEEN_FILE}.lock")
        ]
    );
    let _ = std::fs::remove_dir_all(Path::new(&dir));
}

// ---- review of #961: shadowing, duplicate endpoints, the saved copy without its record ------

#[test]
fn a_named_override_cannot_take_another_brands_endpoint() {
    // A newer verified_brand record for Notion that lists Stripe's pinned endpoint is refused as an
    // override: Notion stays pinned and Stripe has exactly one row.
    let v = verify_now(&doc(
        1,
        &[remote(
            "com.notion/mcp",
            "Notion",
            &["https://mcp.notion.com/v2/mcp", "https://mcp.stripe.com"],
            "verified_brand",
            "2027-02-01",
        )],
    ));
    let e = merged_entries(&v, &none_saved());
    assert!(e.iter().any(|x| x.entry_id == "brand:notion"));
    let stripe: Vec<&str> = e
        .iter()
        .filter(|x| {
            x.remote_url.as_deref().map(normalize_url)
                == Some(normalize_url("https://mcp.stripe.com"))
        })
        .map(|x| x.entry_id.as_str())
        .collect();
    assert_eq!(stripe, ["brand:stripe"]);
    assert_eq!(e.len(), BRAND_SERVERS.len());
}

#[test]
fn an_unnamed_entry_cannot_take_an_overrides_endpoint_or_an_earlier_entrys() {
    let v = verify_now(&doc(
        1,
        &[
            remote(
                "com.notion/mcp",
                "Notion",
                &["https://mcp.notion.com/v2/mcp"],
                "verified_brand",
                "2027-02-01",
            ),
            remote(
                "io.example/moved-notion",
                "Notion",
                &["https://mcp.notion.com/v2/mcp/"],
                "verified_brand",
                "2027-02-01",
            ),
            remote(
                "io.example/a",
                "A",
                &["https://a.example/mcp"],
                "curated",
                "2026-11-28",
            ),
            remote(
                "io.example/b",
                "B",
                &["https://a.example/mcp"],
                "curated",
                "2026-11-28",
            ),
        ],
    ));
    let e = merged_entries(&v, &none_saved());
    assert!(e.iter().any(|x| x.entry_id == "registry:com.notion/mcp"));
    assert!(!e.iter().any(|x| x.entry_id.contains("moved-notion")));
    assert!(e.iter().any(|x| x.entry_id == "registry:io.example/a"));
    assert!(!e.iter().any(|x| x.entry_id == "registry:io.example/b"));
}

#[test]
fn two_spellings_of_one_endpoint_are_one_row() {
    let v = verify_now(&doc(
        1,
        &[remote(
            "io.example/weather",
            "Weather",
            &[
                "https://mcp.weather.example/mcp",
                "https://mcp.weather.example/mcp/",
            ],
            "curated",
            "2026-11-28",
        )],
    ));
    let e = merged_entries(&v, &none_saved());
    let w: Vec<&str> = e
        .iter()
        .filter(|x| x.entry_id.starts_with("registry:io.example/weather"))
        .map(|x| x.entry_id.as_str())
        .collect();
    assert_eq!(w, ["registry:io.example/weather"]);
}

#[test]
fn a_saved_copy_without_its_record_is_not_shown() {
    let key = TestKey::generate();
    let dir = tmp("no-record");
    let f = MemFetcher::default();
    let json = plain(3);
    f.serve(&json, &key.sign(json.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    std::fs::remove_file(dir.join(SEEN_FILE)).expect("remove the record");
    f.offline();
    let r = refused(load(&dir, &key.root(), &f, NOW));
    assert_eq!(r.code, "fetch_failed");
    assert!(r.message.contains("record"), "{}", r.message);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_copy_with_the_records_sequence_but_other_bytes_is_not_shown() {
    let key = TestKey::generate();
    let dir = tmp("same-seq");
    let f = MemFetcher::default();
    let json = plain(4);
    f.serve(&json, &key.sign(json.as_bytes()));
    verified(load(&dir, &key.root(), &f, NOW));
    // A different document under the same sequence, validly signed, put in place of the copy.
    let other = doc(
        4,
        &[remote(
            "io.example/other",
            "Other",
            &["https://other.example/mcp"],
            "curated",
            "2026-11-28",
        )],
    );
    let copy = serde_json::json!({ "document": other, "signature": key.sign(other.as_bytes()) });
    std::fs::write(dir.join(CACHE_FILE), copy.to_string()).expect("write");
    f.offline();
    let r = refused(load(&dir, &key.root(), &f, NOW));
    assert!(r.message.contains("older"), "{}", r.message);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_too_large_download_says_so_plainly() {
    let r = refused(load(
        &tmp("msg"),
        &TestKey::generate().root(),
        &UncappedFetcher(vec![b' '; MAX_SUBREGISTRY_BYTES + 1]),
        NOW,
    ));
    assert_eq!(r.code, "too_large");
    assert!(
        r.message
            .starts_with("Signed catalog not fetched: the document could not be downloaded ("),
        "{}",
        r.message
    );
}

#[test]
fn two_overrides_cannot_move_onto_one_endpoint() {
    let v = verify_now(&doc(
        1,
        &[
            remote(
                "app.linear/linear",
                "Linear",
                &["https://shared.example/mcp"],
                "verified_brand",
                "2027-02-01",
            ),
            remote(
                "com.notion/mcp",
                "Notion",
                &["https://shared.example/mcp"],
                "verified_brand",
                "2027-02-01",
            ),
        ],
    ));
    let e = merged_entries(&v, &none_saved());
    let at: Vec<&str> = e
        .iter()
        .filter(|x| x.remote_url.as_deref() == Some("https://shared.example/mcp"))
        .map(|x| x.entry_id.as_str())
        .collect();
    assert_eq!(at.len(), 1, "{at:?}");
    // The first record in the document (Linear) takes the endpoint; Notion keeps its pinned row.
    assert_eq!(at, ["registry:app.linear/linear"]);
    assert!(e.iter().any(|x| x.entry_id == "brand:notion"));
    assert!(!e.iter().any(|x| x.entry_id == "brand:linear"));
}
