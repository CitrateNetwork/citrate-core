//! 0.5.4 WP-H6: the local dataset store. Sealed at rest, hash-chained versions that are never
//! edited, consent per source, and the collector's entry point checked by core.
use super::*;
use crate::custody::CustodyError;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}

impl MemKeyring {
    fn has_key(&self) -> bool {
        self.store.lock().unwrap().contains_key(KEY_ACCOUNT)
    }
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.store
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.store.lock().unwrap().remove(account);
        Ok(())
    }
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fl-ds-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

const SECRET: &str = "the harvest ledger password is plum-orchard-77";

/// A folder with a license, two text files, a JSON Lines file, a hidden file and an image.
fn project(tag: &str) -> PathBuf {
    let d = tmp(tag).join("orchard-notes");
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(
        d.join("LICENSE"),
        "MIT License\n\nCopyright (c) 2026 a member\n",
    )
    .unwrap();
    std::fs::write(d.join("a.txt"), format!("{SECRET}\n")).unwrap();
    std::fs::write(d.join("b.md"), "# Pruning\nCut above the bud.\n").unwrap();
    std::fs::write(
        d.join("sub/rows.jsonl"),
        "{\"q\":\"when\",\"a\":\"march\"}\n{\"q\":\"when\",\"a\":\"march\"}\n",
    )
    .unwrap();
    std::fs::write(
        d.join("sub/tagged.txt"),
        "SPDX-License-Identifier: CC-BY-4.0\nA tagged note.\n",
    )
    .unwrap();
    std::fs::write(d.join(".env"), "TOKEN=1").unwrap();
    std::fs::write(d.join("photo.png"), [0u8, 1, 2]).unwrap();
    d
}

fn req(name: &str) -> CreateRequest {
    CreateRequest {
        name: name.into(),
        data_class: "orchard-notes".into(),
        source: CreateSource::Folder {
            path: String::new(),
        },
        consent_statement: "Use the files in orchard-notes for this dataset.".into(),
    }
}

fn make(s: &DatasetStore<'_>, tag: &str) -> (String, CreateOutcome) {
    let root = project(tag);
    let ingest = ingest_folder(&root, 1_000).unwrap();
    let out = s.create(&req("Orchard notes"), ingest, 1_000).unwrap();
    (out.version.dataset.clone(), out)
}

fn all_bytes(dir: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(b) = std::fs::read(&p) {
                out.extend_from_slice(&b);
            }
        }
    }
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn web_item(url: &str, text: &str) -> CollectedItem {
    CollectedItem {
        kind: SourceKind::Web,
        locator: url.into(),
        fetched_at_ms: 2_000,
        content_sha256: sha256_hex(text.as_bytes()),
        license: LicenseRecord {
            id: Some("CC-BY-4.0".into()),
            basis: LicenseBasis::Found,
            evidence: Some(url.into()),
        },
        robots: RobotsVerdict::Allowed,
        tos_class: TosClass::Allowlisted,
        collector_version: "citrate-collector/1".into(),
        rows: vec![serde_json::json!({ "text": text })],
    }
}

fn new_web_consent() -> ConsentInput {
    ConsentInput::New {
        source_kind: SourceKind::Web,
        scope: "docs.example.org".into(),
        statement: "Collect the pages on the approved plan.".into(),
    }
}

#[test]
fn a_folder_becomes_version_one_with_a_linked_manifest() {
    let d = tmp("v1");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    assert!(s.list().unwrap().datasets.is_empty());
    assert!(!kr.has_key(), "listing nothing mints no key");
    let (id, out) = make(&s, "v1src");
    assert!(valid_dataset_id(&id));
    let v = &out.version;
    assert_eq!(v.version, 1);
    assert_eq!(v.prev, ZERO_HASH);
    assert_eq!(v.privacy_label, PrivacyLabel::Private);
    // a.txt, b.md, sub/rows.jsonl (2 rows), sub/tagged.txt; LICENSE is read as a license, not a row.
    assert_eq!(v.rows, 5, "{out:?}");
    assert_eq!(
        v.unknown_license_sources, 0,
        "the root LICENSE covers every file"
    );
    assert!(
        out.skipped.iter().any(|x| x.starts_with("photo.png")),
        "{:?}",
        out.skipped
    );
    assert!(
        !out.skipped.iter().any(|x| x.contains(".env")),
        "hidden files are never listed or read"
    );
    let l = s.list().unwrap();
    assert_eq!(l.datasets.len(), 1);
    assert!(l.datasets[0].chain_ok, "{:?}", l.datasets[0].chain_problem);
    let m = s.manifest(&id, 1).unwrap();
    assert_eq!(
        m.manifest_hash,
        keccak_hex(m.manifest_json.as_bytes()),
        "manifestHash is keccak256 of the exact bytes"
    );
    assert_eq!(m.manifest_hash, v.manifest_hash);
    assert_eq!(
        serde_json::to_string(&m.manifest).unwrap(),
        m.manifest_json,
        "one canonical form"
    );
    assert_eq!(m.manifest.schema, MANIFEST_SCHEMA);
    let rows: u32 = m.manifest.sources.iter().map(|s| s.rows).sum();
    assert_eq!(rows, m.manifest.rows);
    for src in &m.manifest.sources {
        assert!(
            src.locator.starts_with("orchard-notes/"),
            "relative locator only: {}",
            src.locator
        );
        assert!(
            !src.locator.contains(&*d.to_string_lossy()),
            "no absolute path in a manifest"
        );
        assert_eq!(src.consent_ref, "c-1");
        assert!(is_hash(&src.content_sha256));
        assert_eq!(src.robots, RobotsVerdict::NotApplicable);
    }
    let tagged = m
        .manifest
        .sources
        .iter()
        .find(|s| s.locator.ends_with("tagged.txt"))
        .unwrap();
    assert_eq!(
        tagged.license.id.as_deref(),
        Some("CC-BY-4.0"),
        "a file's own SPDX tag wins"
    );
    let plain = m
        .manifest
        .sources
        .iter()
        .find(|s| s.locator.ends_with("a.txt"))
        .unwrap();
    assert_eq!(plain.license.id.as_deref(), Some("MIT"));
    assert_eq!(plain.license.basis, LicenseBasis::Found);
}

#[test]
fn nothing_is_stored_in_plaintext() {
    let d = tmp("rest");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "restsrc");
    let bytes = all_bytes(&d.join("datasets"));
    assert!(!bytes.is_empty());
    assert!(!contains(&bytes, SECRET.as_bytes()), "rows are sealed");
    assert!(
        !contains(&bytes, b"Orchard notes"),
        "the dataset record is sealed"
    );
    assert!(
        !contains(&bytes, MANIFEST_SCHEMA.as_bytes()),
        "manifests are sealed"
    );
    let sample = s.sample(&id, 1, 10, 0).unwrap();
    assert!(
        sample
            .rows
            .iter()
            .any(|r| r.text.contains("plum-orchard-77")),
        "it opens with the key"
    );
}

#[test]
fn a_file_copied_to_another_name_does_not_open() {
    let d = tmp("aad");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "aadsrc");
    let dir = d.join("datasets").join(&id);
    std::fs::copy(
        dir.join("v1.manifest.sealed"),
        dir.join("v2.manifest.sealed"),
    )
    .unwrap();
    std::fs::copy(dir.join("v1.rows.sealed"), dir.join("v2.rows.sealed")).unwrap();
    let l = s.list().unwrap();
    assert!(!l.datasets[0].chain_ok, "a copied version is refused");
    assert_eq!(
        l.datasets[0].versions.len(),
        1,
        "only the real version is shown"
    );
    assert!(s.manifest(&id, 2).is_err());
}

#[test]
fn a_changed_byte_is_refused() {
    let d = tmp("tamper");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "tampersrc");
    let p = d.join("datasets").join(&id).join("v1.rows.sealed");
    let mut b = std::fs::read(&p).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    std::fs::write(&p, b).unwrap();
    assert!(s.sample(&id, 1, 3, 0).is_err(), "changed rows do not open");
    assert!(s.rows_of(&id, 1).is_err());
    // A changed manifest breaks the listed chain.
    let m = d.join("datasets").join(&id).join("v1.manifest.sealed");
    let mut b = std::fs::read(&m).unwrap();
    b[40] ^= 1;
    std::fs::write(&m, b).unwrap();
    let l = s.list().unwrap();
    assert!(!l.datasets[0].chain_ok);
    assert!(
        l.datasets[0].versions.is_empty(),
        "a version that does not open is never shown"
    );
}

#[test]
fn clean_previews_then_writes_a_new_version_and_keeps_the_old() {
    let d = tmp("clean");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, out) = make(&s, "cleansrc");
    let ops = vec![CleanOp::Dedupe, CleanOp::RedactSecrets];
    let p = s.clean_preview(&id, 1, &ops).unwrap();
    assert_eq!(p.removed, 1, "one duplicate JSON Lines row");
    assert_eq!(p.kept, out.version.rows - 1);
    assert!(p.diff.iter().any(|r| r.kind == "removed"));
    assert_eq!(
        s.list().unwrap().datasets[0].versions.len(),
        1,
        "a preview writes nothing"
    );
    let wrong = s.clean_apply(&id, 1, &ops, ZERO_HASH, 3_000).unwrap_err();
    assert!(
        wrong.contains("differ from the approved preview"),
        "{wrong}"
    );
    let v2 = s
        .clean_apply(&id, 1, &ops, &p.result_content_hash, 3_000)
        .unwrap();
    assert_eq!(v2.version, 2);
    assert_eq!(v2.prev, out.version.manifest_hash, "v2 links to v1");
    assert_eq!(v2.rows, p.kept);
    assert_eq!(v2.content_hash, p.result_content_hash);
    assert_eq!(v2.derived_by[0].detail, "dedupe, redact-secrets");
    // v1 is untouched.
    assert_eq!(
        s.manifest(&id, 1).unwrap().manifest_hash,
        out.version.manifest_hash
    );
    assert_eq!(
        s.sample(&id, 1, 20, 0).unwrap().total_rows,
        out.version.rows
    );
    // An approval for an older base is refused.
    let stale = s
        .clean_apply(&id, 1, &ops, &p.result_content_hash, 4_000)
        .unwrap_err();
    assert!(stale.contains("no longer the latest"), "{stale}");
    let l = s.list().unwrap();
    assert!(l.datasets[0].chain_ok);
    assert_eq!(l.datasets[0].versions.len(), 2);
}

#[test]
fn clean_steps_are_checked() {
    let d = tmp("cleanchk");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "cleanchksrc");
    assert!(s.clean_preview(&id, 1, &[]).is_err());
    assert!(s
        .clean_preview(&id, 1, &[CleanOp::DropRows { rows: vec![999] }])
        .unwrap_err()
        .contains("does not exist"));
    assert!(s
        .clean_preview(
            &id,
            1,
            &[CleanOp::DropSource {
                source: "s-99".into()
            }]
        )
        .is_err());
    assert!(s
        .clean_preview(
            &id,
            1,
            &[CleanOp::Redact {
                find: String::new(),
                replace: "x".into()
            }]
        )
        .is_err());
    let nothing = s
        .clean_preview(
            &id,
            1,
            &[CleanOp::Redact {
                find: "zzzz-not-there".into(),
                replace: "x".into(),
            }],
        )
        .unwrap_err();
    assert!(nothing.contains("change nothing"), "{nothing}");
    let r = s
        .clean_preview(
            &id,
            1,
            &[CleanOp::Redact {
                find: "plum-orchard-77".into(),
                replace: "[removed]".into(),
            }],
        )
        .unwrap();
    assert_eq!(r.changed, 1);
    assert!(r.diff[0].after.as_deref().unwrap().contains("[removed]"));
    let drop = s
        .clean_preview(
            &id,
            1,
            &[CleanOp::DropSource {
                source: "s-1".into(),
            }],
        )
        .unwrap();
    assert!(drop.removed >= 1);
}

#[test]
fn samples_are_bounded_and_mask_emails() {
    let d = tmp("sample");
    let root = tmp("samplesrc").join("mail");
    std::fs::create_dir_all(&root).unwrap();
    let long = "x".repeat(MAX_SAMPLE_CHARS + 50);
    std::fs::write(root.join("a.txt"), "write to grower@example.org about it").unwrap();
    std::fs::write(root.join("b.txt"), &long).unwrap();
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let out = s
        .create(&req("Mail"), ingest_folder(&root, 5).unwrap(), 5)
        .unwrap();
    let id = out.version.dataset;
    let sm = s.sample(&id, 1, 500, 0).unwrap();
    assert_eq!(
        sm.rows.len(),
        2,
        "n is capped and offset 0 starts at the first row"
    );
    assert!(
        sm.rows[0].text.starts_with("write to <"),
        "{}",
        sm.rows[0].text
    );
    assert!(!sm.rows[0].text.contains("grower@example.org"));
    assert!(sm.rows[1].truncated);
    assert!(sm.rows[1].text.chars().count() <= MAX_SAMPLE_CHARS);
    assert!(!sm.untrusted, "the member's own files are not untrusted");
    assert_eq!(s.sample(&id, 1, 5, 1).unwrap().rows[0].index, 1);
}

#[test]
fn the_collector_appends_with_provenance_under_consent() {
    let d = tmp("append");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "appendsrc");
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![
                web_item("https://docs.example.org/a", "page a"),
                web_item("https://docs.example.org/b", "page b"),
            ],
            2_000,
        )
        .unwrap();
    assert_eq!(v2.version, 2);
    assert!(v2.untrusted, "web content is untrusted");
    let m = s.manifest(&id, 2).unwrap().manifest;
    let web: Vec<_> = m
        .sources
        .iter()
        .filter(|s| s.kind == SourceKind::Web)
        .collect();
    assert_eq!(web.len(), 2);
    assert!(web.iter().all(|w| w.consent_ref == "c-2"
        && w.untrusted
        && w.rows == 1
        && w.collector_version == "citrate-collector/1"));
    let ids: BTreeSet<_> = m.sources.iter().map(|s| s.id.clone()).collect();
    assert_eq!(
        ids.len(),
        m.sources.len(),
        "source ids stay unique across versions"
    );
    assert_eq!(m.consent, vec!["c-1".to_string(), "c-2".to_string()]);
    assert!(s.sample(&id, 2, 20, 0).unwrap().untrusted);
    // The base must be the latest.
    assert!(s
        .append(
            &id,
            1,
            ConsentInput::Existing { id: "c-2".into() },
            vec![web_item("https://docs.example.org/c", "c")],
            3
        )
        .unwrap_err()
        .contains("not the latest"));
    // An existing consent of another source kind does not cover web pages.
    assert!(s
        .append(
            &id,
            2,
            ConsentInput::Existing { id: "c-1".into() },
            vec![web_item("https://docs.example.org/c", "c")],
            3
        )
        .unwrap_err()
        .contains("does not cover"));
}

#[test]
fn core_refuses_collected_items_without_full_provenance() {
    let d = tmp("prov");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "provsrc");
    type Change = Box<dyn Fn(&mut CollectedItem)>;
    let cases: Vec<(&str, Change)> = vec![
        (
            "robots",
            Box::new(|i| i.robots = RobotsVerdict::NotApplicable),
        ),
        ("terms", Box::new(|i| i.tos_class = TosClass::NotApplicable)),
        (
            "content hash",
            Box::new(|i| i.content_sha256 = "abc".into()),
        ),
        ("fetch time", Box::new(|i| i.fetched_at_ms = 0)),
        (
            "collector version",
            Box::new(|i| i.collector_version = " ".into()),
        ),
        ("URL", Box::new(|i| i.locator = "file:///etc/passwd".into())),
        (
            "not a license",
            Box::new(|i| i.license.id = Some("NOASSERTION".into())),
        ),
        (
            "core's own ingest",
            Box::new(|i| i.kind = SourceKind::Folder),
        ),
        ("no rows", Box::new(|i| i.rows.clear())),
    ];
    for (why, change) in cases {
        let mut it = web_item("https://docs.example.org/x", "x");
        change(&mut it);
        let e = s
            .append(&id, 1, new_web_consent(), vec![it], 2)
            .unwrap_err();
        assert!(e.contains("refused"), "{why}: {e}");
    }
    assert_eq!(
        s.list().unwrap().datasets[0].versions.len(),
        1,
        "nothing was added"
    );
    assert_eq!(
        s.consent_list(&id).unwrap().len(),
        1,
        "a refused append records no consent"
    );
}

#[test]
fn withdrawing_consent_drops_its_sources_from_a_new_version() {
    let d = tmp("withdraw");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, out) = make(&s, "withdrawsrc");
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![web_item("https://docs.example.org/a", "page a")],
            2_000,
        )
        .unwrap();
    let w = s.consent_withdraw(&id, "c-2", 3_000).unwrap();
    assert_eq!(w.consent.withdrawn_at_ms, Some(3_000));
    assert!(w.earlier_versions_kept);
    let v3 = w
        .new_version
        .expect("the latest version had sources under c-2");
    assert_eq!(v3.version, 3);
    assert_eq!(v3.prev, v2.manifest_hash);
    assert_eq!(v3.rows, out.version.rows);
    assert!(!v3.untrusted, "the untrusted web source is gone");
    assert_eq!(v3.derived_by[0].op, "consent-withdrawn");
    assert!(s
        .manifest(&id, 3)
        .unwrap()
        .manifest
        .sources
        .iter()
        .all(|s| s.consent_ref == "c-1"));
    assert!(s
        .consent_withdraw(&id, "c-2", 4)
        .unwrap_err()
        .contains("already withdrawn"));
    let again = s
        .append(
            &id,
            3,
            ConsentInput::Existing { id: "c-2".into() },
            vec![web_item("https://docs.example.org/b", "b")],
            5,
        )
        .unwrap_err();
    assert!(again.contains("withdrawn"), "{again}");
    // Withdrawing a consent with nothing in the latest version writes no version.
    let none = s.consent_withdraw(&id, "c-404", 6);
    assert!(none.is_err());
}

#[test]
fn a_pii_scan_record_binds_to_the_rows_it_scanned() {
    let d = tmp("scan");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, out) = make(&s, "scansrc");
    let mut scan = PiiScanRecord {
        scanner: "citrate-pii/1".into(),
        scanned_at_ms: 9,
        content_hash: ZERO_HASH.into(),
        pass: true,
        counts: BTreeMap::from([("email".to_string(), 0u32)]),
    };
    assert!(s
        .record_pii_scan(&id, 1, &scan)
        .unwrap_err()
        .contains("other rows"));
    scan.content_hash = out.version.content_hash.clone();
    scan.counts.insert("email".into(), 2);
    assert!(s
        .record_pii_scan(&id, 1, &scan)
        .unwrap_err()
        .contains("verdict"));
    scan.pass = false;
    s.record_pii_scan(&id, 1, &scan).unwrap();
    let v = &s.list().unwrap().datasets[0].versions[0];
    assert_eq!(v.pii_scan.as_ref().map(|x| x.pass), Some(false));
    // A clean writes new rows: the old scan does not carry over.
    let ops = vec![CleanOp::Dedupe];
    let p = s.clean_preview(&id, 1, &ops).unwrap();
    let v2 = s
        .clean_apply(&id, 1, &ops, &p.result_content_hash, 10)
        .unwrap();
    assert!(v2.pii_scan.is_none());
}

#[test]
fn deleting_the_last_dataset_removes_the_key() {
    let d = tmp("del");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (a, _) = make(&s, "dela");
    let (b, _) = make(&s, "delb");
    s.delete(&a).unwrap();
    assert!(kr.has_key(), "another dataset still needs it");
    s.delete(&b).unwrap();
    assert!(!kr.has_key());
    assert!(s.list().unwrap().datasets.is_empty());
    assert!(s.delete("ds-0000000000000000").is_err());
    assert!(s
        .delete("../agent")
        .unwrap_err()
        .contains("not a dataset id"));
}

#[test]
fn an_unreachable_keychain_keeps_datasets_closed() {
    let d = tmp("dead");
    let s = DatasetStore::new(d.join("datasets"), &DeadKeyring);
    let root = project("deadsrc");
    let e = s
        .create(&req("x"), ingest_folder(&root, 1).unwrap(), 1)
        .unwrap_err();
    assert!(e.contains("keychain"), "{e}");
    assert!(
        all_bytes(&d.join("datasets")).is_empty(),
        "nothing is written without the key"
    );
}

#[test]
fn datasets_without_their_key_are_never_reminted_over() {
    let d = tmp("nokey");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    make(&s, "nokeysrc");
    kr.delete(KEY_ACCOUNT).unwrap();
    let e = s.list().unwrap_err();
    assert!(e.contains("key is not in the keychain"), "{e}");
    let root = project("nokeysrc2");
    assert!(s
        .create(&req("y"), ingest_folder(&root, 1).unwrap(), 1)
        .is_err());
    assert!(
        !kr.has_key(),
        "no new key is minted over datasets it cannot open"
    );
}

#[test]
fn create_checks_its_inputs() {
    let d = tmp("inputs");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let root = project("inputssrc");
    let mut r = req("ok");
    r.data_class = "Has Spaces".into();
    assert!(s.create(&r, ingest_folder(&root, 1).unwrap(), 1).is_err());
    let mut r = req("ok");
    r.consent_statement = "  ".into();
    assert!(s.create(&r, ingest_folder(&root, 1).unwrap(), 1).is_err());
    let empty = tmp("inputsempty").join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(s
        .create(&req("e"), ingest_folder(&empty, 1).unwrap(), 1)
        .unwrap_err()
        .contains("no readable rows"));
    assert!(!kr.has_key(), "a refused create mints nothing");
    assert!(valid_data_class("support-tickets"));
    assert!(!valid_data_class("-x") && !valid_data_class("") && !valid_data_class(&"a".repeat(49)));
}

#[cfg(unix)]
#[test]
fn folder_ingest_never_follows_links() {
    let root = tmp("links").join("linked");
    std::fs::create_dir_all(&root).unwrap();
    let outside = tmp("links-outside");
    std::fs::write(outside.join("secret.txt"), SECRET).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("in.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("dir")).unwrap();
    std::fs::write(root.join("real.txt"), "real").unwrap();
    let ing = ingest_folder(&root, 1).unwrap();
    assert_eq!(ing.rows.len(), 1);
    assert!(
        ing.skipped.iter().filter(|s| s.contains("a link")).count() == 2,
        "{:?}",
        ing.skipped
    );
    assert!(!ing.rows.iter().any(|r| r.data.to_string().contains("plum")));
}

#[test]
fn an_unknown_license_is_recorded_as_unknown() {
    let root = tmp("nolicense").join("plain");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "hello").unwrap();
    let ing = ingest_folder(&root, 1).unwrap();
    assert_eq!(ing.sources[0].license, LicenseRecord::unknown());
    let d = tmp("nolicense-store");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let out = s.create(&req("p"), ing, 1).unwrap();
    assert_eq!(out.version.unknown_license_sources, 1);
}

#[test]
fn the_registry_license_rule_matches_the_contract() {
    for ok in [
        "MIT",
        "Apache-2.0",
        "CC-BY-4.0 OR MIT",
        "LicenseRef-orchard-1",
    ] {
        assert!(registry_license_ok(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        " MIT",
        "MIT ",
        "unknown",
        "UNKNOWN",
        "NoAssertion",
        "NOASSERTION",
        "MIT\n",
    ] {
        assert!(registry_license_ok(bad).is_err(), "{bad:?}");
    }
    assert!(registry_license_ok(&"a".repeat(257)).is_err());
    assert_eq!(
        spdx_tag("// SPDX-License-Identifier: Apache-2.0\nfn main(){}").as_deref(),
        Some("Apache-2.0")
    );
    assert_eq!(
        spdx_tag("<!-- SPDX-License-Identifier: MIT -->").as_deref(),
        Some("MIT")
    );
    assert_eq!(spdx_tag("SPDX-License-Identifier: NOASSERTION"), None);
}

#[test]
fn the_dataset_store_is_inside_the_agents_default_deny_list() {
    // Production roots: <app data>/datasets with the Tauri identifier ai.citrate.core.
    #[allow(unused_mut)]
    let mut roots = vec![
        "/Users/m/Library/Application Support/ai.citrate.core/datasets",
        "/home/m/.local/share/ai.citrate.core/datasets",
    ];
    #[cfg(windows)]
    roots.push("C:\\Users\\m\\AppData\\Roaming\\ai.citrate.core\\datasets");
    for p in roots {
        assert!(dataset_root_is_agent_denied(Path::new(p)), "{p}");
    }
    assert!(!dataset_root_is_agent_denied(Path::new(
        "/home/m/projects/datasets"
    )));
    // The identifier the app ships with is the one the agent's PREFIX_RULES deny.
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(conf["identifier"], "ai.citrate.core");
    // And core refuses to grant any folder on or under its own data folder, so no grant can
    // reach the store.
    let data = tmp("deny-appdata").join("ai.citrate.core");
    std::fs::create_dir_all(data.join(DATASETS_DIR)).unwrap();
    let home = data.parent().unwrap().to_path_buf();
    let grants =
        crate::agent_grants::GrantStore::new(data.join("agent"), home).protecting(data.clone());
    assert!(grants
        .add_folder(&data.join(DATASETS_DIR), true, true, 1)
        .is_err());
}

#[test]
fn only_an_active_folder_read_grant_lets_a_folder_in() {
    use crate::agent_grants::{Access, Grant, GrantKind, GrantState};
    let g = |id: &str,
             kind: GrantKind,
             access: Access,
             root: &str,
             expires: Option<u64>,
             revoked: Option<u64>| Grant {
        id: id.into(),
        kind,
        root: root.into(),
        access,
        scope: "subtree".into(),
        granted_at: 10,
        expires_at: expires,
        granted_by: "member".into(),
        reason: "test".into(),
        revoked_at: revoked,
    };
    let st = |grants: Vec<Grant>| GrantState {
        version: 1,
        next_id: 9,
        grants,
    };
    let p = Path::new("/home/m/notes/orchard");
    assert!(folder_read_granted(
        &st(vec![g(
            "g-1",
            GrantKind::Folder,
            Access::Read,
            "/home/m/notes",
            None,
            None
        )]),
        p,
        20
    ));
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::Folder,
                Access::Write,
                "/home/m/notes",
                None,
                None
            )]),
            p,
            20
        ),
        "write is not read"
    );
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::Folder,
                Access::Read,
                "/home/m/notes",
                None,
                Some(15)
            )]),
            p,
            20
        ),
        "revoked"
    );
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::Folder,
                Access::Read,
                "/home/m/notes",
                Some(20),
                None
            )]),
            p,
            20
        ),
        "expired"
    );
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::Folder,
                Access::Read,
                "/home/m/notes",
                None,
                None
            )]),
            p,
            5
        ),
        "not yet active"
    );
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::FullAccess,
                Access::Read,
                "/home/m",
                Some(100),
                None
            )]),
            p,
            20
        ),
        "full access is not a folder grant"
    );
    assert!(!folder_read_granted(
        &st(vec![g(
            "g-1",
            GrantKind::Folder,
            Access::Read,
            "/home/m/other",
            None,
            None
        )]),
        p,
        20
    ));
    assert!(
        !folder_read_granted(
            &st(vec![g(
                "g-1",
                GrantKind::Folder,
                Access::Read,
                "/home/m/not",
                None,
                None
            )]),
            p,
            20
        ),
        "a prefix of a name is not a parent"
    );
}

#[test]
fn conversations_need_the_training_switch() {
    let hermes = tmp("conv");
    let e = ingest_conversations(&hermes, 10, 1).unwrap_err();
    assert!(e.contains("off"), "{e}");
}

#[test]
fn conversations_become_rows_when_the_switch_is_on() {
    let hermes = tmp("conv-on");
    crate::fl_trajectories::save(
        &hermes,
        &crate::fl_trajectories::TrajectorySettings {
            enabled: true,
            changed_at_ms: Some(1),
        },
    )
    .unwrap();
    let dir = hermes.join(crate::fl_trajectories::TRAJECTORIES_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let line = serde_json::json!({
        "messages": [{"role": "user", "content": "prune when"}, {"role": "assistant", "content": "march"}],
        "metadata": {"verifiers": ["tool_succeeded x"]}
    })
    .to_string();
    std::fs::write(dir.join("s1-100.jsonl"), format!("{line}\nnot json\n")).unwrap();
    let ing = ingest_conversations(&hermes, 10, 7).unwrap();
    assert_eq!(ing.rows.len(), 1);
    assert_eq!(ing.sources[0].kind, SourceKind::Conversations);
    assert_eq!(ing.sources[0].locator, "conversations");
    assert!(ing.skipped.iter().any(|s| s.contains("not verified")));
}

#[test]
fn version_files_are_never_overwritten() {
    let d = tmp("noover");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "nooversrc");
    let keys = s.need_keys().unwrap();
    let e = s.write_file(&keys, &id, "v1.rows", b"x", true).unwrap_err();
    assert!(e.contains("never overwritten"), "{e}");
}

// ------------------------------------------------------------------ publish (IPFS)

/// Records what was added; fails when told to.
#[derive(Default)]
struct MemSink {
    added: StdMutex<Vec<(String, Vec<u8>)>>,
    fail: bool,
}

impl PublishSink for MemSink {
    fn add_and_pin(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        if self.fail {
            return Err("kubo transport error: connection refused".into());
        }
        let mut a = self.added.lock().unwrap();
        a.push((name.to_string(), bytes.to_vec()));
        Ok(format!("bafkreitest{}", a.len()))
    }
}

fn passing_scan(content_hash: &str) -> PiiScanRecord {
    PiiScanRecord {
        scanner: "citrate-pii/1".into(),
        scanned_at_ms: 5,
        content_hash: content_hash.into(),
        pass: true,
        counts: BTreeMap::new(),
    }
}

/// A dataset whose every source has a license (the root LICENSE), scanned clean.
fn publishable(s: &DatasetStore<'_>, tag: &str) -> (String, VersionView) {
    let (id, out) = make(s, tag);
    s.record_pii_scan(&id, 1, &passing_scan(&out.version.content_hash))
        .unwrap();
    (id, out.version)
}

#[test]
fn publish_is_refused_until_every_gate_passes() {
    let d = tmp("pubgates");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, out) = make(&s, "pubgatessrc");
    let v1 = out.version;
    let c = s
        .publish_preview(&id, 1, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c.refusals
            .iter()
            .any(|r| r.contains("has not been scanned")),
        "{:?}",
        c.refusals
    );
    let mut found = passing_scan(&v1.content_hash);
    found.pass = false;
    found.counts.insert("email".into(), 3);
    s.record_pii_scan(&id, 1, &found).unwrap();
    let c = s
        .publish_preview(&id, 1, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c.refusals.iter().any(|r| r.contains("scan found 3 email")),
        "{:?}",
        c.refusals
    );
    s.record_pii_scan(&id, 1, &passing_scan(&v1.content_hash))
        .unwrap();
    assert!(s
        .publish_preview(&id, 1, "MIT", PrivacyLabel::Public)
        .unwrap()
        .refusals
        .is_empty());
    for (lic, why) in [
        ("unknown", "not a license"),
        ("NOASSERTION", "not a license"),
        ("", "empty"),
        ("LicenseRef-orchard-1", "not on the list"),
    ] {
        let c = s
            .publish_preview(&id, 1, lic, PrivacyLabel::Public)
            .unwrap();
        assert!(
            c.refusals.iter().any(|r| r.contains(why)),
            "{lic}: {:?}",
            c.refusals
        );
    }
    for p in [
        PrivacyLabel::Members,
        PrivacyLabel::Group,
        PrivacyLabel::IndexOnly,
        PrivacyLabel::Private,
    ] {
        assert!(
            !s.publish_preview(&id, 1, "MIT", p)
                .unwrap()
                .refusals
                .is_empty(),
            "{p:?}"
        );
    }
    let sink = MemSink::default();
    let e = s
        .publish(
            &id,
            1,
            "unknown",
            PrivacyLabel::Public,
            &v1.content_hash,
            &sink,
            9,
        )
        .unwrap_err();
    assert!(e.starts_with("not published"), "{e}");
    assert!(
        sink.added.lock().unwrap().is_empty(),
        "nothing reached IPFS"
    );
    assert_eq!(
        s.list().unwrap().datasets[0].versions.len(),
        1,
        "a refused publish writes no version"
    );
}

#[test]
fn an_unknown_collected_license_blocks_publishing_but_the_members_own_files_do_not() {
    // The member's own folder with no license file: theirs to license at publish (WP-H7).
    let root = tmp("public-nolic").join("plain");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "hello").unwrap();
    let d = tmp("public-nolic-store");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let v = s
        .create(&req("p"), ingest_folder(&root, 1).unwrap(), 1)
        .unwrap()
        .version;
    s.record_pii_scan(&v.dataset, 1, &passing_scan(&v.content_hash))
        .unwrap();
    let c = s
        .publish_preview(&v.dataset, 1, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(c.refusals.is_empty(), "{:?}", c.refusals);
    // A connected agent's output with no license is not the member's to license.
    let mut it = web_item("mcp://agent/notes", "agent text");
    it.kind = SourceKind::ConnectedAgent;
    it.license = LicenseRecord::unknown();
    let consent = ConsentInput::New {
        source_kind: SourceKind::ConnectedAgent,
        scope: "agent".into(),
        statement: "Add the agent's notes.".into(),
    };
    let v2 = s.append(&v.dataset, 1, consent, vec![it], 2).unwrap();
    s.record_pii_scan(&v.dataset, 2, &passing_scan(&v2.content_hash))
        .unwrap();
    let c = s
        .publish_preview(&v.dataset, 2, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c.refusals.iter().any(|r| r.contains("no license is known")),
        "{:?}",
        c.refusals
    );
}

/// Review of #732 (P1): publish goes through WP-H7's gate, so a ShareAlike source can never reach
/// IPFS under another license (a CID cannot be recalled).
#[test]
fn a_share_alike_source_refuses_publishing_under_another_license() {
    let d = tmp("pubsa");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "pubsasrc");
    let mut it = web_item("https://docs.example.org/sa", "shared alike");
    it.license.id = Some("CC-BY-SA-4.0".into());
    let v2 = s.append(&id, 1, new_web_consent(), vec![it], 2).unwrap();
    s.record_pii_scan(&id, 2, &passing_scan(&v2.content_hash))
        .unwrap();
    let c = s
        .publish_preview(&id, 2, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c.refusals
            .iter()
            .any(|r| r.contains("must be published under CC-BY-SA-4.0")),
        "{:?}",
        c.refusals
    );
    let sink = MemSink::default();
    let e = s
        .publish(
            &id,
            2,
            "MIT",
            PrivacyLabel::Public,
            &v2.content_hash,
            &sink,
            3,
        )
        .unwrap_err();
    assert!(e.contains("must be published under CC-BY-SA-4.0"), "{e}");
    assert!(
        sink.added.lock().unwrap().is_empty(),
        "nothing reached IPFS"
    );
    assert_eq!(
        s.list().unwrap().datasets[0].versions.len(),
        2,
        "no publish version"
    );
    // Under the same ShareAlike license it publishes.
    let p = s
        .publish(
            &id,
            2,
            "CC-BY-SA-4.0",
            PrivacyLabel::Public,
            &v2.content_hash,
            &sink,
            4,
        )
        .unwrap();
    assert_eq!(p.publication.license, "CC-BY-SA-4.0");
}

#[test]
fn a_personal_data_scan_or_label_never_publishes_public() {
    let d = tmp("pubpd");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1) = publishable(&s, "pubpdsrc");
    let mut found = passing_scan(&v1.content_hash);
    found.pass = false;
    found.counts.insert("street-address".into(), 2);
    s.record_pii_scan(&id, 1, &found).unwrap();
    let sink = MemSink::default();
    let e = s
        .publish(
            &id,
            1,
            "MIT",
            PrivacyLabel::Public,
            &v1.content_hash,
            &sink,
            5,
        )
        .unwrap_err();
    assert!(e.contains("2 street-address"), "{e}");
    assert!(sink.added.lock().unwrap().is_empty());
}

#[test]
fn publish_writes_a_publish_version_and_a_verifiable_bundle() {
    let d = tmp("pub");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1) = publishable(&s, "pubsrc");
    let sink = MemSink::default();
    let p = s
        .publish(
            &id,
            1,
            "MIT",
            PrivacyLabel::Public,
            &v1.content_hash,
            &sink,
            10,
        )
        .unwrap();
    assert_eq!(p.version.version, 2);
    assert_eq!(p.version.prev, v1.manifest_hash);
    assert_eq!(
        p.version.content_hash, v1.content_hash,
        "a publish version keeps the rows"
    );
    assert_eq!(p.version.license.as_deref(), Some("MIT"));
    assert_eq!(p.version.privacy_label, PrivacyLabel::Public);
    assert_eq!(
        p.publication.registry_prev, ZERO_HASH,
        "the first publication's registry prev is zero"
    );
    assert_eq!(p.publication.cid, "bafkreitest1");
    let m = s.manifest(&id, 2).unwrap();
    assert_eq!(m.manifest.published_prev.as_deref(), Some(ZERO_HASH));
    assert!(
        m.manifest.pii_scan.as_ref().is_some_and(|x| x.pass),
        "the scan is in the manifest manifestHash covers"
    );
    // The bundle: line 1 is the manifest (keccak = manifestHash), the rest is the rows (sha256 = contentHash).
    let added = sink.added.lock().unwrap();
    let bundle = &added[0].1;
    let nl = bundle.iter().position(|b| *b == b'\n').unwrap();
    assert_eq!(keccak_hex(&bundle[..nl]), p.publication.manifest_hash);
    assert_eq!(sha256_hex(&bundle[nl + 1..]), p.publication.content_hash);
    drop(added);
    assert_eq!(s.published(&id).unwrap(), vec![p.publication.clone()]);
    // A second publication names the first as its registry prev.
    let ops = vec![CleanOp::Redact {
        find: "plum-orchard-77".into(),
        replace: "[removed]".into(),
    }];
    let pre = s.clean_preview(&id, 2, &ops).unwrap();
    let v3 = s
        .clean_apply(&id, 2, &ops, &pre.result_content_hash, 11)
        .unwrap();
    s.record_pii_scan(&id, 3, &passing_scan(&v3.content_hash))
        .unwrap();
    let p2 = s
        .publish(
            &id,
            3,
            "MIT",
            PrivacyLabel::Public,
            &v3.content_hash,
            &sink,
            12,
        )
        .unwrap();
    assert_eq!(p2.publication.registry_prev, p.publication.manifest_hash);
    assert_eq!(p2.version.version, 4);
    assert!(s.list().unwrap().datasets[0].chain_ok);
}

#[test]
fn publish_is_bound_to_the_approved_rows_and_the_latest_version() {
    let d = tmp("pubbind");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1) = publishable(&s, "pubbindsrc");
    let sink = MemSink::default();
    assert!(s
        .publish(&id, 1, "MIT", PrivacyLabel::Public, ZERO_HASH, &sink, 1)
        .unwrap_err()
        .contains("differ"));
    let ops = vec![CleanOp::Dedupe];
    let pre = s.clean_preview(&id, 1, &ops).unwrap();
    s.clean_apply(&id, 1, &ops, &pre.result_content_hash, 2)
        .unwrap();
    assert!(s
        .publish(
            &id,
            1,
            "MIT",
            PrivacyLabel::Public,
            &v1.content_hash,
            &sink,
            3
        )
        .unwrap_err()
        .contains("no longer the latest"));
    assert!(sink.added.lock().unwrap().is_empty());
}

#[test]
fn an_ipfs_failure_publishes_nothing_and_the_retry_reuses_the_publish_version() {
    let d = tmp("pubretry");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1) = publishable(&s, "pubretrysrc");
    let down = MemSink {
        fail: true,
        ..Default::default()
    };
    let e = s
        .publish(
            &id,
            1,
            "MIT",
            PrivacyLabel::Public,
            &v1.content_hash,
            &down,
            1,
        )
        .unwrap_err();
    assert!(e.contains("Nothing is recorded as published"), "{e}");
    assert!(
        !e.contains("nothing left this device"),
        "an add can succeed before the pin fails"
    );
    assert!(s.published(&id).unwrap().is_empty());
    let l = s.list().unwrap();
    assert_eq!(l.datasets[0].versions.len(), 2, "the publish version waits");
    let up = MemSink::default();
    let p = s
        .publish(
            &id,
            2,
            "MIT",
            PrivacyLabel::Public,
            &v1.content_hash,
            &up,
            2,
        )
        .unwrap();
    assert_eq!(
        p.version.version, 2,
        "the waiting publish version is published as it is"
    );
    assert_eq!(s.list().unwrap().datasets[0].versions.len(), 2);
}
// ------------------------------------------------------------------ review of #715 (Codex)

/// P1: a protected file inside a granted folder (PSReadLine's history, a .netrc-like file) is
/// never read, even though the folder itself is not a deny location.
#[test]
fn a_protected_file_inside_a_granted_folder_is_never_read() {
    let root = tmp("denyfile").join("PSReadLine");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("ConsoleHost_history.txt"), SECRET).unwrap();
    std::fs::write(root.join("notes.txt"), "a real note").unwrap();
    let ing = ingest_folder(&root, 1).unwrap();
    assert_eq!(ing.rows.len(), 1, "{:?}", ing.skipped);
    assert!(
        ing.skipped
            .iter()
            .any(|s| s.starts_with("ConsoleHost_history.txt: a protected location")),
        "{:?}",
        ing.skipped
    );
    assert!(!ing
        .rows
        .iter()
        .any(|r| r.data.to_string().contains("plum-orchard")));
}

/// P1: a withdrawal whose replacement version cannot be written leaves the consent in force, so
/// the retry works and the sources never stay behind a "withdrawn" record.
#[test]
fn a_failed_withdrawal_keeps_the_consent_in_force_and_retries() {
    let d = tmp("wdatomic");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "wdatomicsrc");
    s.append(
        &id,
        1,
        new_web_consent(),
        vec![web_item("https://docs.example.org/a", "page a")],
        2,
    )
    .unwrap();
    // Block version 3: a directory where its manifest goes makes the write fail.
    let blocker = d.join("datasets").join(&id).join("v3.manifest.sealed");
    std::fs::create_dir_all(&blocker).unwrap();
    assert!(s.consent_withdraw(&id, "c-2", 3).is_err());
    let c2 = s
        .consent_list(&id)
        .unwrap()
        .into_iter()
        .find(|c| c.id == "c-2")
        .unwrap();
    assert_eq!(
        c2.withdrawn_at_ms, None,
        "the failed withdrawal recorded nothing"
    );
    std::fs::remove_dir_all(&blocker).unwrap();
    let w = s.consent_withdraw(&id, "c-2", 4).unwrap();
    assert_eq!(
        w.new_version.as_ref().map(|v| v.version),
        Some(3),
        "the retry works"
    );
    assert_eq!(w.consent.withdrawn_at_ms, Some(4));
    assert!(s
        .manifest(&id, 3)
        .unwrap()
        .manifest
        .sources
        .iter()
        .all(|x| x.consent_ref == "c-1"));
}

/// A withdrawal an earlier build recorded without its version is finished, not refused.
#[test]
fn a_withdrawal_recorded_without_its_version_is_finished() {
    let d = tmp("wdfinish");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "wdfinishsrc");
    s.append(
        &id,
        1,
        new_web_consent(),
        vec![web_item("https://docs.example.org/a", "page a")],
        2,
    )
    .unwrap();
    let keys = s.need_keys().unwrap();
    let mut doc = s.consent_doc(&keys, &id).unwrap();
    doc.records
        .iter_mut()
        .find(|c| c.id == "c-2")
        .unwrap()
        .withdrawn_at_ms = Some(3);
    s.save_consent(&keys, &id, &doc).unwrap();
    let w = s.consent_withdraw(&id, "c-2", 9).unwrap();
    assert_eq!(w.new_version.map(|v| v.version), Some(3));
    assert_eq!(
        w.consent.withdrawn_at_ms,
        Some(3),
        "the first withdrawal time is kept"
    );
    assert!(s
        .consent_withdraw(&id, "c-2", 10)
        .unwrap_err()
        .contains("already withdrawn"));
}

/// P2: a rows file left without its manifest does not block the next version.
#[test]
fn an_orphan_rows_file_does_not_block_the_next_version() {
    let d = tmp("orphan");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "orphansrc");
    let dir = d.join("datasets").join(&id);
    std::fs::copy(dir.join("v1.rows.sealed"), dir.join("v2.rows.sealed")).unwrap();
    let ops = vec![CleanOp::Dedupe];
    let p = s.clean_preview(&id, 1, &ops).unwrap();
    let v2 = s
        .clean_apply(&id, 1, &ops, &p.result_content_hash, 5)
        .unwrap();
    assert_eq!(v2.version, 2);
    assert_eq!(s.sample(&id, 2, 20, 0).unwrap().total_rows, p.kept);
    assert!(s.list().unwrap().datasets[0].chain_ok);
}

/// Codex review of #732 (P1): the public bundle carries the manifest, so the manifest's text (the
/// dataset name, folder and file names in locators, license evidence) is scanned too. A clean
/// note in a folder named after its owner's email never goes public.
#[test]
fn private_information_in_the_manifest_blocks_publishing() {
    let root = tmp("publoc").join("alice@example.org");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("LICENSE"), "MIT License\n").unwrap();
    std::fs::write(root.join("note.txt"), "Prune in late winter.").unwrap();
    let d = tmp("publoc-store");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let v = s
        .create(&req("Notes"), ingest_folder(&root, 1).unwrap(), 1)
        .unwrap()
        .version;
    s.record_pii_scan(&v.dataset, 1, &passing_scan(&v.content_hash))
        .unwrap();
    let c = s
        .publish_preview(&v.dataset, 1, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c.refusals
            .iter()
            .any(|r| r.contains("manifest") && r.contains("email")),
        "{:?}",
        c.refusals
    );
    let sink = MemSink::default();
    assert!(s
        .publish(
            &v.dataset,
            1,
            "MIT",
            PrivacyLabel::Public,
            &v.content_hash,
            &sink,
            2
        )
        .is_err());
    assert!(
        sink.added.lock().unwrap().is_empty(),
        "nothing reached IPFS"
    );
    // A dataset name is scanned too.
    let root2 = tmp("publoc2").join("plain");
    std::fs::create_dir_all(&root2).unwrap();
    std::fs::write(root2.join("note.txt"), "Prune in late winter.").unwrap();
    let v2 = s
        .create(
            &req("call 202-555-0143"),
            ingest_folder(&root2, 1).unwrap(),
            1,
        )
        .unwrap()
        .version;
    s.record_pii_scan(&v2.dataset, 1, &passing_scan(&v2.content_hash))
        .unwrap();
    let c2 = s
        .publish_preview(&v2.dataset, 1, "MIT", PrivacyLabel::Public)
        .unwrap();
    assert!(
        c2.refusals.iter().any(|r| r.contains("manifest")),
        "{:?}",
        c2.refusals
    );
}

/// Review of #732 (P2): ids are skipped by field, never by prefix, so a folder or a dataset name
/// that merely starts like an id is still scanned.
#[test]
fn a_name_that_starts_like_an_id_is_still_scanned() {
    let root = tmp("pubidlike").join("s-ana@example.org");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("LICENSE"), "MIT License\n").unwrap();
    std::fs::write(root.join("note.txt"), "Prune in late winter.").unwrap();
    let d = tmp("pubidlike-store");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let v = s
        .create(
            &req("c-call 202-555-0143"),
            ingest_folder(&root, 1).unwrap(),
            1,
        )
        .unwrap()
        .version;
    let m = s.manifest(&v.dataset, 1).unwrap().manifest;
    let found = manifest_findings(&m, "MIT");
    assert!(found.get("email").copied().unwrap_or(0) >= 1, "{found:?}");
    assert!(found.get("phone").copied().unwrap_or(0) >= 1, "{found:?}");
    // The real ids and hashes are not findings.
    let root2 = tmp("pubidlike2").join("plain");
    std::fs::create_dir_all(&root2).unwrap();
    std::fs::write(root2.join("note.txt"), "Prune in late winter.").unwrap();
    let v2 = s
        .create(&req("Notes"), ingest_folder(&root2, 1).unwrap(), 1)
        .unwrap()
        .version;
    let m2 = s.manifest(&v2.dataset, 1).unwrap().manifest;
    assert!(
        manifest_findings(&m2, "MIT").is_empty(),
        "{:?}",
        manifest_findings(&m2, "MIT")
    );
}

/// L0-WP10a: serde_json's preserve_order is linked (through the ACP SDK), so a parsed row keeps
/// its source key order. Dedupe still treats rows that differ only in key order as one row, as it
/// did when every object serialized key-sorted (a row stored by an older version against the same
/// row collected again).
#[test]
fn dedupe_ignores_the_key_order_of_a_row() {
    let row = |text: &str| Row {
        source: "sub/rows.jsonl".into(),
        data: serde_json::from_str(text).expect("json"),
    };
    let rows = vec![
        row(r#"{"q":"when","a":"march","n":{"y":1,"x":2}}"#),
        row(r#"{"a":"march","n":{"x":2,"y":1},"q":"when"}"#),
        row(r#"{"q":"when","a":"april"}"#),
    ];
    let (kept, removed, _, _) = DatasetStore::run_clean(&rows, &[CleanOp::Dedupe]).unwrap();
    assert_eq!(removed, 1, "the reordered copy is a duplicate");
    assert_eq!(kept, vec![rows[0].clone(), rows[2].clone()]);
}

/// L0-WP10a (review finding): the rows file is hashed into `contentHash`, so a row's bytes must not
/// depend on the key order of the line it was read from. The envelope keeps its field order
/// (`source`, then `data`) and `data` is key-sorted at every depth, the bytes every build wrote
/// before preserve_order was linked. Expected digest computed outside Rust (Python hashlib.sha256).
#[test]
fn row_bytes_and_content_hash_ignore_the_key_order_of_the_source_line() {
    let row = |text: &str| Row {
        source: "sub/rows.jsonl".into(),
        data: serde_json::from_str(text).expect("json"),
    };
    let first = r#"{"q":"when","n":{"y":[{"d":1,"c":2}],"x":2},"a":"march"}"#;
    let second = r#"{"a":"march","q":"when","n":{"x":2,"y":[{"c":2,"d":1}]}}"#;
    let a = rows_bytes(&[row(first)]).expect("bytes");
    let b = rows_bytes(&[row(second)]).expect("bytes");
    let want = "{\"source\":\"sub/rows.jsonl\",\"data\":{\"a\":\"march\",\"n\":{\"x\":2,\"y\":[{\"c\":2,\"d\":1}]},\"q\":\"when\"}}\n";
    assert_eq!(String::from_utf8(a.clone()).expect("utf8"), want);
    assert_eq!(a, b, "reordered source keys give the same row bytes");
    assert_eq!(
        sha256_hex(&a),
        "0x8cd283f30c87f4158bf2c4d3b0a3b3bbc64ddfcb8cdf24c61d8b97bf6845bfff",
        "the contentHash an earlier build gave these rows"
    );
}

// ------------------------------------------------------------------------------ L8-WP07
// Dataset export to the worker mount: one chosen version, plaintext only inside core's own data
// folder, under a per-round dataset consent, deleted when the round ends or consent is withdrawn.

const ROUND: &str = "0x00000000000000000000000000000000000000000000000000000000000000a1";
const ROUND_B: &str = "0x00000000000000000000000000000000000000000000000000000000000000b2";
const ROUND_WORDS: &str = "Train round Orchard builders on this dataset, on this computer only.";

/// The worker mount inside a stand-in for core's data folder (`<app data>/fl-worker/mount`).
fn mount_in(tag: &str) -> PathBuf {
    tmp(tag).join("ai.citrate.core").join(WORKER_MOUNT)
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .expect("mount")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

/// v1 from the folder, v2 adds a web page under c-2.
fn two_versions(s: &DatasetStore<'_>, tag: &str) -> (String, VersionView, VersionView) {
    let (id, out) = make(s, tag);
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![web_item("https://docs.example.org/a", "page a of the docs")],
            2_000,
        )
        .unwrap();
    (id, out.version, v2)
}

#[test]
fn export_is_exactly_one_version() {
    let d = tmp("exp-one");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1, v2) = two_versions(&s, "exp-one-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-one-mount");
    let rec = s
        .export_for_round(&id, 1, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    assert_eq!(rec.version, 1);
    assert_eq!(rec.round, ROUND);
    assert_eq!(rec.rows, v1.rows);
    // Exactly the worker's manifest-v1 layout, nothing else.
    assert_eq!(
        names_in(&mount),
        vec![
            EXPORT_MANIFEST_FILE.to_string(),
            EXPORT_ROWS_FILE.to_string()
        ]
    );
    // The manifest is v1's exact bytes; the rows are v1's rows only.
    let m = std::fs::read(mount.join(EXPORT_MANIFEST_FILE)).unwrap();
    assert_eq!(m, s.manifest(&id, 1).unwrap().manifest_json.into_bytes());
    let rows = std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap();
    let parsed = parse_rows(&rows).expect("rows");
    assert_eq!(parsed.len() as u32, v1.rows);
    let (_, want) = s.rows_of(&id, 1).unwrap();
    assert_eq!(parsed, want);
    assert!(
        !contains(&rows, b"page a of the docs"),
        "v2's web page is not in a v1 export"
    );
    assert!(v2.rows > v1.rows);
    // One export per mount: a second export into a full mount is refused and changes nothing.
    s.round_consent_grant(&id, ROUND_B, ROUND_WORDS, 3_200)
        .unwrap();
    let e = s
        .export_for_round(&id, 2, ROUND_B, &mount, 3_300, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("already holds"), "{e}");
    assert_eq!(std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap(), rows);
    // A version that does not exist is refused.
    s.export_end(&id, ROUND, 3_400).unwrap();
    let e = s
        .export_for_round(&id, 9, ROUND_B, &mount, 3_500, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("no version 9"), "{e}");
    assert!(std::fs::symlink_metadata(&mount).is_err());
    // The stored versions are unchanged by any of this.
    assert_eq!(s.list().unwrap().datasets[0].versions.len(), 2);
    assert!(s.list().unwrap().datasets[0].chain_ok);
}

#[test]
fn export_hash_equals_content_hash() {
    let d = tmp("exp-hash");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _, v2) = two_versions(&s, "exp-hash-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-hash-mount");
    let rec = s
        .export_for_round(&id, 2, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    let rows = std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap();
    let manifest = std::fs::read(mount.join(EXPORT_MANIFEST_FILE)).unwrap();
    assert_eq!(sha256_hex(&rows), v2.content_hash);
    assert_eq!(keccak_hex(&manifest), v2.manifest_hash);
    assert_eq!(rec.content_hash, v2.content_hash);
    assert_eq!(rec.manifest_hash, v2.manifest_hash);
    // The manifest in the mount parses strictly and names the rows file's hash.
    let m: Manifest = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(m.content_hash, sha256_hex(&rows));
    assert_eq!(m.rows as usize, parse_rows(&rows).unwrap().len());
    // The export is recorded in the dataset's consent record for that round.
    let rc = s.round_consents(&id).unwrap();
    assert_eq!(rc.len(), 1);
    assert_eq!(rc[0].round, ROUND);
    assert_eq!(rc[0].exports, vec![rec]);
}

/// The worker (citrate-compute-pool `training-worker/src/fl/manifest_v1.rs`) and core share one
/// manifest-v1 vector, byte for byte: core must accept it as its own canonical form and compute
/// the same hashes, so a schema change on either side fails a test on both.
#[test]
fn the_worker_shared_manifest_vector_is_cores_canonical_form() {
    let manifest = include_bytes!("lanes/l8/fixtures/manifest-v1/manifest.json");
    let rows = include_bytes!("lanes/l8/fixtures/manifest-v1/rows.jsonl");
    let vector: serde_json::Value =
        serde_json::from_slice(include_bytes!("lanes/l8/fixtures/manifest-v1/vector.json"))
            .unwrap();
    let m: Manifest = serde_json::from_slice(manifest).unwrap();
    assert_eq!(serde_json::to_vec(&m).unwrap(), manifest.to_vec());
    assert_eq!(m.schema, MANIFEST_SCHEMA);
    assert_eq!(vector["dataset"], m.dataset.as_str());
    assert_eq!(vector["version"], m.version);
    assert_eq!(vector["dataClass"], m.data_class.as_str());
    assert_eq!(vector["contentHash"], sha256_hex(rows).as_str());
    assert_eq!(vector["manifestHash"], keccak_hex(manifest).as_str());
    let parsed = parse_rows(rows).expect("core parses the vector's rows");
    assert_eq!(vector["rows"], parsed.len() as u64);
    assert_eq!(
        rows_bytes(&parsed).unwrap(),
        rows.to_vec(),
        "core writes these rows byte for byte"
    );
}

#[test]
fn export_refused_without_dataset_consent() {
    let d = tmp("exp-noconsent");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _, _) = two_versions(&s, "exp-noconsent-src");
    let mount = mount_in("exp-noconsent-mount");
    let e = s
        .export_for_round(&id, 1, ROUND, &mount, 3_000, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("consent"), "{e}");
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "nothing written"
    );
    // Consent for another round does not cover this one (D-29: consent stays per round).
    s.round_consent_grant(&id, ROUND_B, ROUND_WORDS, 3_100)
        .unwrap();
    let e = s
        .export_for_round(&id, 1, ROUND, &mount, 3_200, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("consent"), "{e}");
    assert!(std::fs::symlink_metadata(&mount).is_err());
    // A withdrawn round consent is no consent.
    s.round_consent_withdraw(&id, ROUND_B, 3_300).unwrap();
    let e = s
        .export_for_round(&id, 1, ROUND_B, &mount, 3_400, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("consent"), "{e}");
    assert!(std::fs::symlink_metadata(&mount).is_err());
    // Granting needs a round id and the member's words.
    assert!(s
        .round_consent_grant(&id, "round-1", ROUND_WORDS, 1)
        .is_err());
    assert!(s.round_consent_grant(&id, ROUND, "  ", 1).is_err());
    // A round consent in force is not granted twice.
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_500)
        .unwrap();
    assert!(s
        .round_consent_grant(&id, ROUND, ROUND_WORDS, 3_600)
        .unwrap_err()
        .contains("already"));
    // Upper-case round ids name the same round.
    let upper = ROUND.to_ascii_uppercase().replacen("0X", "0x", 1);
    s.export_for_round(&id, 1, &upper, &mount, 3_700, RoundAudience::Published)
        .unwrap();
}

#[test]
fn export_refused_for_withdrawn_consent_sources() {
    let d = tmp("exp-withdrawn");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, v1, _) = two_versions(&s, "exp-withdrawn-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let w = s.consent_withdraw(&id, "c-2", 3_100).unwrap();
    let v3 = w.new_version.expect("v3 without the web page");
    let mount = mount_in("exp-withdrawn-mount");
    // v2 is kept on disk, but it holds rows under the withdrawn c-2: never exported.
    let e = s
        .export_for_round(&id, 2, ROUND, &mount, 3_200, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("withdrawn"), "{e}");
    assert!(e.contains("c-2"), "{e}");
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "nothing written"
    );
    // v3 (and v1) are under c-1 only and export.
    let rec = s
        .export_for_round(&id, 3, ROUND, &mount, 3_300, RoundAudience::Published)
        .unwrap();
    assert_eq!(rec.content_hash, v3.content_hash);
    assert_eq!(rec.rows, v1.rows);
}

#[test]
fn export_dir_is_0700_and_outside_agent_reach() {
    let d = tmp("exp-perm");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _, _) = two_versions(&s, "exp-perm-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    // A mount outside core's own data folder (where the agent's file tools reach) is refused.
    let outside = tmp("exp-perm-outside").join("fl-worker").join("mount");
    let e = s
        .export_for_round(&id, 1, ROUND, &outside, 3_100, RoundAudience::Published)
        .unwrap_err();
    assert!(e.contains("protected"), "{e}");
    assert!(std::fs::symlink_metadata(&outside).is_err());
    // A relative mount is refused.
    let rel = Path::new("ai.citrate.core/fl-worker/mount");
    assert!(s
        .export_for_round(&id, 1, ROUND, rel, 3_100, RoundAudience::Published)
        .is_err());
    // The production mounts are inside the default-deny list (extends
    // the_dataset_store_is_inside_the_agents_default_deny_list).
    #[allow(unused_mut)]
    let mut roots = vec![
        "/Users/m/Library/Application Support/ai.citrate.core/fl-worker/mount",
        "/home/m/.local/share/ai.citrate.core/fl-worker/mount",
    ];
    #[cfg(windows)]
    roots.push("C:\\Users\\m\\AppData\\Roaming\\ai.citrate.core\\fl-worker\\mount");
    for p in roots {
        assert!(dataset_root_is_agent_denied(Path::new(p)), "{p}");
    }
    let mount = mount_in("exp-perm-mount");
    s.export_for_round(&id, 1, ROUND, &mount, 3_200, RoundAudience::Published)
        .unwrap();
    assert!(dataset_root_is_agent_denied(&mount));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&mount), 0o700, "the mount is owner-only");
        assert_eq!(mode(mount.parent().unwrap()), 0o700);
        for f in [EXPORT_MANIFEST_FILE, EXPORT_ROWS_FILE] {
            assert_eq!(mode(&mount.join(f)), 0o400, "{f} is owner read-only");
        }
    }
    #[cfg(not(unix))]
    for f in [EXPORT_MANIFEST_FILE, EXPORT_ROWS_FILE] {
        assert!(std::fs::metadata(mount.join(f))
            .unwrap()
            .permissions()
            .readonly());
    }
    // No staging folder is left beside the mount.
    assert_eq!(names_in(mount.parent().unwrap()), vec!["mount".to_string()]);
    // A mount that is a link is never followed.
    #[cfg(unix)]
    {
        s.export_end(&id, ROUND, 3_300).unwrap();
        s.round_consent_grant(&id, ROUND_B, ROUND_WORDS, 3_400)
            .unwrap();
        let target = tmp("exp-perm-target");
        let linked = mount_in("exp-perm-link");
        std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        let e = s
            .export_for_round(&id, 1, ROUND_B, &linked, 3_500, RoundAudience::Published)
            .unwrap_err();
        assert!(e.contains("link"), "{e}");
        assert!(
            names_in(&target).is_empty(),
            "nothing written through the link"
        );
    }
}

#[test]
fn export_deleted_on_withdraw_and_round_end() {
    let d = tmp("exp-delete");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _, _) = two_versions(&s, "exp-delete-src");
    let mount = mount_in("exp-delete-mount");

    // 1. The round ends: the mount is deleted and the record says when and why.
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    s.export_for_round(&id, 1, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    let ended = s
        .export_end(&id, ROUND, 3_200)
        .unwrap()
        .expect("a live export");
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "deleted at round end"
    );
    assert_eq!(ended.deleted_at_ms, Some(3_200));
    assert_eq!(ended.deleted_because.as_deref(), Some("round-ended"));
    assert_eq!(
        s.export_end(&id, ROUND, 3_250).unwrap(),
        None,
        "nothing live"
    );

    // 2. The round consent is withdrawn: the mount is deleted at once and the consent is final.
    s.export_for_round(&id, 2, ROUND, &mount, 3_300, RoundAudience::Published)
        .unwrap();
    let rc = s.round_consent_withdraw(&id, ROUND, 3_400).unwrap();
    assert_eq!(rc.withdrawn_at_ms, Some(3_400));
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "deleted on withdraw"
    );
    let last = rc.exports.last().unwrap();
    assert_eq!(last.deleted_at_ms, Some(3_400));
    assert_eq!(last.deleted_because.as_deref(), Some("consent-withdrawn"));
    assert!(s
        .export_for_round(&id, 2, ROUND, &mount, 3_500, RoundAudience::Published)
        .is_err());

    // 3. A source consent the exported version uses is withdrawn: the mount is deleted too.
    s.round_consent_grant(&id, ROUND_B, ROUND_WORDS, 3_600)
        .unwrap();
    s.export_for_round(&id, 2, ROUND_B, &mount, 3_700, RoundAudience::Published)
        .unwrap();
    s.consent_withdraw(&id, "c-2", 3_800).unwrap();
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "deleted on source withdraw"
    );
    let rc = s.round_consents(&id).unwrap();
    let b = rc.iter().find(|r| r.round == ROUND_B).unwrap();
    assert_eq!(
        b.exports.last().unwrap().deleted_because.as_deref(),
        Some("consent-withdrawn")
    );

    // 4. Deleting the dataset deletes its live export.
    s.export_for_round(&id, 3, ROUND_B, &mount, 3_900, RoundAudience::Published)
        .unwrap();
    s.delete(&id).unwrap();
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "deleted with the dataset"
    );

    // 5. Conversations: the existing builder writes the trajectory layout; turning training on
    //    conversations off deletes it, and a manifest export is never mistaken for it.
    let hermes = tmp("exp-delete-hermes");
    let cmount = mount_in("exp-delete-conv");
    let e = export_conversations_for_round(&hermes, &cmount, 10).unwrap_err();
    assert!(e.contains("off"), "{e}");
    assert!(std::fs::symlink_metadata(&cmount).is_err());
    crate::fl_trajectories::save(
        &hermes,
        &crate::fl_trajectories::TrajectorySettings {
            enabled: true,
            changed_at_ms: Some(1),
        },
    )
    .unwrap();
    let dir = hermes.join(crate::fl_trajectories::TRAJECTORIES_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let line = serde_json::json!({
        "messages": [{"role": "user", "content": "prune when"}, {"role": "assistant", "content": "march"}],
        "metadata": {"verifiers": ["tool_succeeded x"]}
    })
    .to_string();
    std::fs::write(dir.join("s1-100.jsonl"), format!("{line}\n")).unwrap();
    let c = export_conversations_for_round(&hermes, &cmount, 10).unwrap();
    assert_eq!(c.examples, 1);
    assert_eq!(
        names_in(&cmount),
        vec![EXPORT_TRAJECTORIES_FILE.to_string()]
    );
    let body = std::fs::read(cmount.join(EXPORT_TRAJECTORIES_FILE)).unwrap();
    assert_eq!(sha256_hex(&body), c.sha256);
    assert_eq!(
        body,
        format!("{line}\n").into_bytes(),
        "the builder's bytes"
    );
    assert!(delete_conversation_export(&cmount).unwrap());
    assert!(std::fs::symlink_metadata(&cmount).is_err());
    assert!(
        !delete_conversation_export(&cmount).unwrap(),
        "nothing left"
    );
    // A dataset export in the mount is not a conversation export and stays.
    let s2 = DatasetStore::new(d.join("datasets2"), &kr);
    let (id2, _) = make(&s2, "exp-delete-src2");
    s2.round_consent_grant(&id2, ROUND, ROUND_WORDS, 4_000)
        .unwrap();
    s2.export_for_round(&id2, 1, ROUND, &cmount, 4_100, RoundAudience::Published)
        .unwrap();
    assert!(!delete_conversation_export(&cmount).unwrap());
    assert_eq!(names_in(&cmount).len(), 2);
}

/// Sealed at rest is unchanged: an export leaves no plaintext in the store, and the consent
/// record (with its exports) stays sealed.
#[test]
fn an_export_leaves_the_store_sealed() {
    let d = tmp("exp-sealed");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-sealed-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-sealed-mount");
    s.export_for_round(&id, 1, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    let store = all_bytes(&d.join("datasets"));
    assert!(!contains(&store, SECRET.as_bytes()));
    assert!(!contains(&store, ROUND_WORDS.as_bytes()));
    assert!(!contains(&store, ROUND.as_bytes()));
    assert!(contains(
        &std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap(),
        b"plum-orchard-77"
    ));
}

/// Overwrite a sealed file of a dataset (tests only, the file is owner read-only).
fn damage(path: &Path) {
    let _ = std::fs::remove_file(path);
    std::fs::write(path, b"not a sealed file").unwrap();
}

/// Review of #987, B1: while the keychain cannot be reached, a delete deletes nothing, so the
/// record of where an export's plaintext is is never lost.
#[test]
fn delete_is_refused_while_the_keychain_cannot_be_reached() {
    let d = tmp("exp-deldead");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-deldead-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-deldead-mount");
    s.export_for_round(&id, 1, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    let ds_dir = d.join("datasets").join(&id);
    let dead = DatasetStore::new(d.join("datasets"), &DeadKeyring).with_worker_mount(mount.clone());
    let e = dead.delete(&id).unwrap_err();
    assert!(e.contains("keychain"), "{e}");
    assert!(e.contains("nothing was deleted"), "{e}");
    assert!(ds_dir.is_dir(), "the dataset stays");
    assert!(
        mount.join(EXPORT_ROWS_FILE).is_file(),
        "the export stays, still recorded"
    );
    // A dataset that does not exist is still named as such.
    assert!(dead
        .delete("ds-0000000000000000")
        .unwrap_err()
        .contains("no dataset"));
    // Once the keychain answers, the export goes first and then the dataset.
    s.delete(&id).unwrap();
    assert!(std::fs::symlink_metadata(&mount).is_err());
    assert!(!ds_dir.exists());
}

/// Review of #987, B1: when the export records cannot be read (consent.sealed damaged, or the
/// key gone), the worker mount is deleted when its manifest names this dataset, anything else
/// there is left, and without a known mount the delete is refused. With readable records, an
/// export a crash left unrecorded is found in the mount too.
#[test]
fn delete_with_unreadable_export_records_checks_the_worker_mount() {
    let d = tmp("exp-delrec");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-delrec-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-delrec-mount");
    s.export_for_round(&id, 1, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();
    let ds_dir = d.join("datasets").join(&id);
    damage(&ds_dir.join("consent.sealed"));

    // 1. The mount is not known: refused, both stay.
    let e = s.delete(&id).unwrap_err();
    assert!(e.contains("cannot be ruled out"), "{e}");
    assert!(ds_dir.is_dir());
    assert!(mount.join(EXPORT_ROWS_FILE).is_file());

    // 2. A mount whose manifest does not parse cannot be told apart from this export: refused.
    let odd = mount_in("exp-delrec-odd");
    std::fs::create_dir_all(&odd).unwrap();
    std::fs::write(odd.join(EXPORT_MANIFEST_FILE), b"{ not json").unwrap();
    let e = DatasetStore::new(d.join("datasets"), &kr)
        .with_worker_mount(odd.clone())
        .delete(&id)
        .unwrap_err();
    assert!(e.contains("does not parse"), "{e}");
    assert!(ds_dir.is_dir());

    // 3. The mount known and naming this dataset: the export goes first, then the dataset.
    let known = DatasetStore::new(d.join("datasets"), &kr).with_worker_mount(mount.clone());
    known.delete(&id).unwrap();
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "the export went first"
    );
    assert!(!ds_dir.exists(), "then the dataset");

    // 4. A mount naming another dataset is left by a delete whose records cannot be read.
    let (other, _) = make(&s, "exp-delrec-other");
    s.round_consent_grant(&other, ROUND, ROUND_WORDS, 3_200)
        .unwrap();
    s.export_for_round(&other, 1, ROUND, &mount, 3_300, RoundAudience::Published)
        .unwrap();
    let (plain, _) = make(&s, "exp-delrec-plain");
    damage(&d.join("datasets").join(&plain).join("consent.sealed"));
    known.delete(&plain).unwrap();
    assert!(
        mount.join(EXPORT_ROWS_FILE).is_file(),
        "another dataset's export is left"
    );

    // 5. Readable records, but the export's record was never written (a crash between putting
    //    it in place and recording it): the mount naming the dataset is still deleted.
    let keys = s.need_keys().unwrap();
    let mut doc = s.consent_doc(&keys, &other).unwrap();
    doc.rounds.clear();
    s.save_consent(&keys, &other, &doc).unwrap();
    known.delete(&other).unwrap();
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "the orphan export is deleted"
    );

    // 6. The key is gone: the records cannot be read, the known mount naming it is deleted.
    let d3 = tmp("exp-delrec-nokey");
    let kr3 = MemKeyring::default();
    let s3 = DatasetStore::new(d3.join("datasets"), &kr3).with_worker_mount(mount.clone());
    let (id3, _) = make(&s3, "exp-delrec-src3");
    s3.round_consent_grant(&id3, ROUND, ROUND_WORDS, 4_000)
        .unwrap();
    s3.export_for_round(&id3, 1, ROUND, &mount, 4_100, RoundAudience::Published)
        .unwrap();
    kr3.delete(KEY_ACCOUNT).unwrap();
    s3.delete(&id3).unwrap();
    assert!(std::fs::symlink_metadata(&mount).is_err());
    assert!(!d3.join("datasets").join(&id3).exists());
}

/// Review of #987, B2: a source-consent withdrawal deletes the live export before it reads or
/// writes any version, so a damaged latest version or a failed write never leaves the plaintext
/// of the withdrawn rows in the mount. The consent stays in force for the retry.
#[test]
fn a_withdrawal_deletes_the_export_before_any_version_read_or_write() {
    let d = tmp("exp-wdfirst");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _, _) = two_versions(&s, "exp-wdfirst-src");
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-wdfirst-mount");
    s.export_for_round(&id, 2, ROUND, &mount, 3_100, RoundAudience::Published)
        .unwrap();

    // 1. The new version cannot be written (a folder where its manifest goes).
    let blocker = d.join("datasets").join(&id).join("v3.manifest.sealed");
    std::fs::create_dir_all(&blocker).unwrap();
    assert!(s.consent_withdraw(&id, "c-2", 3_200).is_err());
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "the plaintext went before the failing write"
    );
    let rc = s.round_consents(&id).unwrap();
    let last = rc[0].exports.last().unwrap();
    assert_eq!(last.deleted_at_ms, Some(3_200));
    assert_eq!(last.deleted_because.as_deref(), Some("consent-withdrawn"));
    let c2 = |s: &DatasetStore<'_>| {
        s.consent_list(&id)
            .unwrap()
            .into_iter()
            .find(|c| c.id == "c-2")
            .unwrap()
    };
    assert_eq!(c2(&s).withdrawn_at_ms, None, "the consent stays in force");
    std::fs::remove_dir_all(&blocker).unwrap();
    let w = s.consent_withdraw(&id, "c-2", 3_300).unwrap();
    assert_eq!(w.new_version.map(|v| v.version), Some(3), "the retry works");
    assert_eq!(c2(&s).withdrawn_at_ms, Some(3_300));

    // 2. The latest version is damaged: the read fails, the export is already gone.
    let (id2, _, _) = two_versions(&s, "exp-wdfirst-src2");
    s.round_consent_grant(&id2, ROUND, ROUND_WORDS, 4_000)
        .unwrap();
    s.export_for_round(&id2, 2, ROUND, &mount, 4_100, RoundAudience::Published)
        .unwrap();
    damage(&d.join("datasets").join(&id2).join("v2.manifest.sealed"));
    assert!(s.consent_withdraw(&id2, "c-2", 4_200).is_err());
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "a damaged latest version never keeps the plaintext"
    );
    let rc = s.round_consents(&id2).unwrap();
    assert_eq!(rc[0].exports[0].deleted_at_ms, Some(4_200));
}

/// SEC6-07: the store's export runs the gate before any byte reaches the mount.
#[test]
fn a_round_export_with_private_information_writes_nothing_for_a_published_round() {
    let d = tmp("exp-gate");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-gate-src");
    let mail = ["ed", "@", "example.org"].concat();
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![web_item(
                "https://docs.example.org/m",
                &format!("Mail {mail}"),
            )],
            2_000,
        )
        .unwrap();
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-gate-mount");
    let e = s
        .export_for_round(
            &id,
            v2.version,
            ROUND,
            &mount,
            3_100,
            RoundAudience::Published,
        )
        .unwrap_err();
    assert!(e.contains("cannot train this round"), "{e}");
    assert!(e.contains("Nothing was exported"), "{e}");
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "no mount written"
    );
    // A group round may train on it (the card states the member's confirmation).
    let rec = s
        .export_for_round(&id, v2.version, ROUND, &mount, 3_200, RoundAudience::Group)
        .unwrap();
    assert_eq!(rec.version, v2.version);
}

/// SEC-6 (FL privacy review): a round export refuses a version whose rows hold a key, token or
/// seed phrase. The collector already drops such web rows; a folder can still carry one. The
/// member cleans it (redact-secrets writes a new version) and exports that version instead.
#[test]
fn export_refused_for_a_version_holding_a_key() {
    let d = tmp("exp-secret");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-secret-src");
    // Assembled at run time from parts, so no scanner reads a key in this file.
    let key = ["0x", &"ef".repeat(32)].concat();
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![web_item(
                "https://docs.example.org/k",
                &format!("deploy with private key {key}"),
            )],
            2_000,
        )
        .unwrap();
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-secret-mount");
    let e = s
        .export_for_round(&id, v2.version, ROUND, &mount, 3_100, RoundAudience::Group)
        .unwrap_err();
    assert_eq!(
        e,
        format!(
            "version {} holds a key, token or seed phrase; clean it with redact-secrets (that writes a new version) and choose that version. Nothing was exported.",
            v2.version
        )
    );
    assert!(
        !e.contains(&key),
        "the refusal never quotes the secret: {e}"
    );
    assert!(
        std::fs::symlink_metadata(&mount).is_err(),
        "no mount written"
    );
    assert!(
        s.round_consents(&id).unwrap()[0].exports.is_empty(),
        "no export recorded"
    );
    // The cleaned version exports.
    let ops = [CleanOp::RedactSecrets];
    let p = s.clean_preview(&id, v2.version, &ops).unwrap();
    let v3 = s
        .clean_apply(&id, v2.version, &ops, &p.result_content_hash, 3_200)
        .unwrap();
    let rec = s
        .export_for_round(&id, v3.version, ROUND, &mount, 3_300, RoundAudience::Group)
        .unwrap();
    let rows = std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap();
    assert!(!contains(&rows, key.as_bytes()));
    assert_eq!(rec.version, v3.version);
}

/// SEC-6 (#1438 review P2): a row whose cookie header redact-secrets cleaned exports. The
/// filter reads each decoded row, the same text redact-secrets wrote, so JSON syntax after the
/// marker no longer reads as part of the cookie value.
#[test]
fn export_accepts_a_cookie_row_after_redact_secrets() {
    let d = tmp("exp-cookie");
    let kr = MemKeyring::default();
    let s = DatasetStore::new(d.join("datasets"), &kr);
    let (id, _) = make(&s, "exp-cookie-src");
    // Assembled at run time from parts, so no scanner reads a session value in this file.
    let sid = ["sid=", &"9f".repeat(12)].concat();
    let v2 = s
        .append(
            &id,
            1,
            new_web_consent(),
            vec![web_item(
                "https://docs.example.org/c",
                &format!("send the header Cookie: {sid}"),
            )],
            2_000,
        )
        .unwrap();
    s.round_consent_grant(&id, ROUND, ROUND_WORDS, 3_000)
        .unwrap();
    let mount = mount_in("exp-cookie-mount");
    assert!(s
        .export_for_round(&id, v2.version, ROUND, &mount, 3_100, RoundAudience::Group)
        .is_err());
    let ops = [CleanOp::RedactSecrets];
    let p = s.clean_preview(&id, v2.version, &ops).unwrap();
    let v3 = s
        .clean_apply(&id, v2.version, &ops, &p.result_content_hash, 3_200)
        .unwrap();
    let rec = s
        .export_for_round(&id, v3.version, ROUND, &mount, 3_300, RoundAudience::Group)
        .expect("the cleaned version exports");
    let rows = std::fs::read(mount.join(EXPORT_ROWS_FILE)).unwrap();
    assert!(!contains(&rows, sid.as_bytes()));
    assert_eq!(rec.version, v3.version);
}

/// SEC-6 (#1438 review P3): a verified turn left out for holding a key is reported as that, not
/// as an unverified turn, so the member is not sent to troubleshoot verification.
#[test]
fn conversations_report_a_secret_turn_apart_from_unverified_lines() {
    let hermes = tmp("conv-secret");
    crate::fl_trajectories::save(
        &hermes,
        &crate::fl_trajectories::TrajectorySettings {
            enabled: true,
            changed_at_ms: Some(1),
        },
    )
    .unwrap();
    let dir = hermes.join(crate::fl_trajectories::TRAJECTORIES_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let key = ["0x", &"ab".repeat(32)].concat();
    let turn = |text: &str| {
        serde_json::json!({
            "messages": [{"role": "user", "content": text}, {"role": "assistant", "content": "ok"}],
            "metadata": {"verifiers": ["tool_succeeded x"]}
        })
        .to_string()
    };
    std::fs::write(
        dir.join("s1-100.jsonl"),
        format!(
            "{}\n{}\n",
            turn("prune when"),
            turn(&format!("private key {key}"))
        ),
    )
    .unwrap();
    let ing = ingest_conversations(&hermes, 10, 7).unwrap();
    assert_eq!(ing.rows.len(), 1);
    assert!(
        !ing.skipped.iter().any(|s| s.contains("not verified")),
        "{:?}",
        ing.skipped
    );
    assert!(
        ing.skipped
            .iter()
            .any(|s| s.contains("held a key, token or seed phrase")),
        "{:?}",
        ing.skipped
    );
    assert!(ing.skipped.iter().all(|s| !s.contains(&key)));
}
