//! 0.6.0 L4-WP08e: after sign-out, nothing teaches this device a link again, and a sign-out erase
//! that fails is never silent (lead decisions 2026-11-30, run 4). Red first: written before
//! `ingest_in_session`, `erase_signed_out_with` and the erase-failure record in `comms_link.rs`.
use super::tests::{key, sign, tmp_dir as tmp};
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The tests' clock: this machine's time, read once per test process, so every test in the file
/// sees one "now" and no fixed value is written into a nonce. Every check below is relative to it.
fn now() -> u64 {
    static T: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .expect("the clock is after 1970")
    })
}

fn payload(wallet_seed: u8, comms: &str, at: u64, unlink: bool) -> CommsLinkPayload {
    let (sk, wallet) = key(wallet_seed);
    // The production constructor: the issue time and fresh random bytes.
    let nonce = fresh_nonce(at);
    let stmt = if unlink {
        unlink_statement(&wallet, comms, CHAIN_ID, &nonce)
    } else {
        link_statement(&wallet, comms, CHAIN_ID, &nonce)
    };
    CommsLinkPayload {
        wallet: format!("0x{wallet}"),
        comms: format!("0x{comms}"),
        chain_id: CHAIN_ID,
        nonce,
        issued_at_ms: at,
        signature: sign(&sk, &stmt),
    }
}

fn real_remove(p: &Path) -> std::io::Result<()> {
    std::fs::remove_file(p)
}

// (a) A group message still held in the thread after sign-out must not put a link back.
#[test]
fn a_held_message_cannot_reteach_a_link_after_sign_out() {
    let dir = tmp("held");
    let store = LinkStore::new(&dir);
    let pending = PendingLinks::default();
    let (_, comms) = key(2);
    let held = payload(1, &comms, now(), false);
    let held_unlink = payload(1, &comms, now() + 1, true);

    assert_eq!(
        store.ingest_in_session(|| true, &comms, &held, now()),
        Ok(true)
    );
    store.erase_signed_out(&pending).unwrap();
    assert_eq!(store.wallet_for(&comms), None);

    // Signed out: the same held message, and a held unlink, are refused and write nothing.
    assert_eq!(
        store.ingest_in_session(|| false, &comms, &held, now()),
        Ok(false)
    );
    assert_eq!(
        store.ingest_unlink_in_session(|| false, &comms, &held_unlink, now() + 1),
        Ok(false)
    );
    assert_eq!(store.wallet_for(&comms), None);
    assert!(
        !dir.join(PEERS_FILE).exists(),
        "no seen wallet is written while signed out"
    );
    assert!(!dir.join(UNLINKED_FILE).exists());

    // Signed in again, the member's own group history teaches it again (a fresh, verified link).
    assert_eq!(
        store.ingest_in_session(|| true, &comms, &held, now()),
        Ok(true)
    );
    assert!(store.wallet_for(&comms).is_some());
}

// (a) The session is read after the files lock is taken, so an ingest that was waiting while
// sign-out ran never writes once the session has ended.
#[test]
fn the_session_is_read_under_the_files_lock() {
    let dir = tmp("race");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    let held = payload(1, &comms, now(), false);
    let signed_in = AtomicBool::new(true);
    let reads = AtomicUsize::new(0);
    let session = || {
        reads.fetch_add(1, Ordering::SeqCst);
        signed_in.load(Ordering::SeqCst)
    };
    let got = std::thread::scope(|s| {
        let lock = files_lock();
        let t = s.spawn(|| store.ingest_in_session(session, &comms, &held, now()));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(
            reads.load(Ordering::SeqCst),
            0,
            "the session is not read before the lock"
        );
        signed_in.store(false, Ordering::SeqCst);
        drop(lock);
        t.join().unwrap()
    });
    assert_eq!(got, Ok(false));
    assert!(!dir.join(PEERS_FILE).exists());
}

// (b) A failed erase is retried once before it counts as failed.
#[test]
fn a_failed_erase_is_retried_once() {
    let dir = tmp("retry");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest_in_session(|| true, &comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    let calls = AtomicUsize::new(0);
    let mut flaky = |p: &Path| {
        if p.ends_with(PEERS_FILE) && calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        real_remove(p)
    };
    store
        .erase_signed_out_with(&PendingLinks::default(), &mut flaky)
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2, "one retry");
    assert!(!dir.join(PEERS_FILE).exists());
}

// (b) Failed twice: one local error log line, and a notice for the next sign-in, shown once. The
// log line names no address.
#[test]
fn an_erase_that_fails_twice_is_logged_and_noticed_at_the_next_sign_in() {
    let root = tmp("notice");
    let log = root.join("logs").join(ERASE_LOG_FILE);
    let (_, comms) = key(2);
    let store = LinkStore::new(root.join(DIR));
    assert_eq!(
        store.ingest_in_session(|| true, &comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    let calls = AtomicUsize::new(0);
    let mut stuck = |p: &Path| {
        if p.ends_with(PEERS_FILE) {
            calls.fetch_add(1, Ordering::SeqCst);
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        real_remove(p)
    };
    let r = erase_at_sign_out(
        &root,
        Some(&log),
        &PendingLinks::default(),
        now(),
        &mut stuck,
    );
    assert!(r.is_err(), "the caller still hears it failed");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "tried, then retried once");

    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 1, "one log line: {text}");
    assert!(text.contains("could not be erased"), "{text}");
    assert!(
        !text.to_lowercase().contains(&comms),
        "the log names no address"
    );

    assert_eq!(
        take_erase_notice(&root),
        Some(ERASE_FAILED_NOTICE.to_string())
    );
    assert_eq!(take_erase_notice(&root), None, "shown once");
    assert!(
        ERASE_FAILED_NOTICE.chars().count() <= 180,
        "fits an inbox detail"
    );
}

// (b) A later sign-out whose erase works clears a notice that was waiting.
#[test]
fn a_later_erase_that_works_clears_the_notice() {
    let root = tmp("cleared");
    let mut stuck = |p: &Path| {
        if p.ends_with(PEERS_FILE) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        real_remove(p)
    };
    let store = LinkStore::new(root.join(DIR));
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest_in_session(|| true, &comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    assert!(erase_at_sign_out(&root, None, &PendingLinks::default(), now(), &mut stuck).is_err());
    let mut ok = real_remove;
    erase_at_sign_out(&root, None, &PendingLinks::default(), now() + 1, &mut ok).unwrap();
    assert_eq!(take_erase_notice(&root), None);
}
