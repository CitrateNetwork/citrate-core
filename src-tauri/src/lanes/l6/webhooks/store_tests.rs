//! L6-WP17a red tests: webhook endpoints persisted, secrets in the keychain (lanes/L6 WP17).
//!
//! Every test runs over its own temp folder standing in for `<app local data>/webhooks` and an
//! in-memory keychain double (`mcp_servers::MemSecrets`); the OS keychain is never opened here.

use super::store::*;
use crate::mcp_servers::MemSecrets;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

static N: AtomicUsize = AtomicUsize::new(0);

const NOW: u64 = 1_764_300_000;

fn tmp_dir() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "core-l6-webhooks-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn fixture() -> (PathBuf, Arc<MemSecrets>, WebhookStore) {
    let dir = tmp_dir();
    let secrets = Arc::new(MemSecrets::default());
    let store = WebhookStore::new(dir.clone(), secrets.clone());
    (dir, secrets, store)
}

fn node() -> Vec<WebhookEvent> {
    vec![WebhookEvent::NodeState]
}

#[test]
fn https_only() {
    let (_dir, secrets, store) = fixture();
    for bad in [
        "http://ops.example.com/citrate",
        "ftp://ops.example.com/citrate",
        "ops.example.com/citrate",
        "https://user:pass@ops.example.com/citrate",
        "",
    ] {
        let err = store
            .add(bad, &node(), NOW)
            .expect_err(&format!("{bad:?} must be refused"));
        assert!(!err.is_empty(), "{bad:?} is refused with a reason");
    }
    let long = format!("https://ops.example.com/{}", "a".repeat(MAX_URL));
    assert!(
        store.add(&long, &node(), NOW).is_err(),
        "an over-long URL is refused"
    );
    assert!(
        store
            .add("https://ops.example.com/citrate", &[], NOW)
            .is_err(),
        "an endpoint with no event is refused"
    );
    assert!(store.list().expect("list").is_empty(), "nothing was saved");
    assert!(
        secrets.items().is_empty(),
        "no secret was written for a refused URL"
    );

    let ok = store
        .add("https://ops.example.com/citrate", &node(), NOW)
        .expect("an https URL to a public host is accepted");
    assert_eq!(ok.endpoint.url, "https://ops.example.com/citrate");
    assert_eq!(ok.endpoint.events, node());
    assert_eq!(ok.endpoint.created_at, NOW);
    assert!(
        store
            .add("https://OPS.example.com/citrate", &node(), NOW)
            .is_err(),
        "the same endpoint (host case differs) is refused as a duplicate"
    );
}

#[test]
fn refuses_loopback_link_local_and_metadata_ips() {
    let (_dir, secrets, store) = fixture();
    for bad in [
        "https://localhost/",
        "https://LOCALHOST./hook",
        "https://api.localhost/hook",
        "https://127.0.0.1/",
        "https://127.8.9.10:8443/hook",
        "https://2130706433/",
        "https://0x7f.0.0.1/",
        "https://0.0.0.0/",
        "https://169.254.169.254/",
        "https://169.254.10.20/latest",
        "https://100.100.100.200/",
        "https://168.63.129.16/",
        "https://metadata.google.internal/computeMetadata/v1/",
        "https://instance-data/",
        "https://[::1]/",
        "https://[::]/",
        "https://[::ffff:127.0.0.1]/",
        "https://[::ffff:169.254.169.254]/",
        "https://[::7f00:1]/",
        "https://[64:ff9b::7f00:1]/",
        "https://[fe80::1]/",
        "https://[fd00:ec2::254]/",
        "https://224.0.0.1/",
        "https://[ff02::1]/",
        "https://255.255.255.255/",
    ] {
        let err = store
            .add(bad, &node(), NOW)
            .expect_err(&format!("{bad:?} must be refused"));
        assert!(
            err.contains("this computer")
                || err.contains("link-local")
                || err.contains("metadata")
                || err.contains("multicast")
                || err.contains("broadcast"),
            "{bad:?} is refused with the reason, got {err:?}"
        );
    }
    assert!(store.list().expect("list").is_empty());
    assert!(secrets.items().is_empty());
    // A public address literal is an ordinary endpoint.
    store
        .add("https://93.184.215.14/hook", &node(), NOW)
        .expect("a public IPv4 literal is accepted");
    store
        .add(
            "https://[2606:2800:21f:cb07:6820:80da:af6b:8b2c]/hook",
            &node(),
            NOW,
        )
        .expect("a public IPv6 literal is accepted");
}

#[test]
fn secret_only_in_keychain_never_in_file() {
    let (dir, secrets, store) = fixture();
    let added = store
        .add("https://ops.example.com/citrate", &node(), NOW)
        .expect("add");
    let secret = added.secret_once.to_string();
    assert!(secret.len() >= 64, "the secret carries at least 256 bits");

    let account = secret_account(&added.endpoint.id);
    assert_eq!(account, format!("webhook-secret:{}", added.endpoint.id));
    assert_eq!(
        secrets.items().get(&account).map(String::as_str),
        Some(secret.as_str()),
        "the secret is the keychain item webhook-secret:<id>"
    );

    let file = std::fs::read_to_string(dir.join(ENDPOINTS_FILE)).expect("endpoints.json written");
    assert!(
        !file.contains(&secret),
        "the endpoints file never holds the secret"
    );
    assert!(
        !file.to_ascii_lowercase().contains("secret"),
        "the file has no secret field"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(ENDPOINTS_FILE))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "endpoints.json is 0600");
    }

    // The keychain is down: nothing is saved, neither the file entry nor an item.
    let (dir2, secrets2, store2) = fixture();
    secrets2.unavailable.store(true, Ordering::SeqCst);
    assert!(store2
        .add("https://ops.example.com/citrate", &node(), NOW)
        .is_err());
    secrets2.unavailable.store(false, Ordering::SeqCst);
    assert!(store2.list().expect("list").is_empty());
    assert!(!dir2.join(ENDPOINTS_FILE).exists());

    // Removing the endpoint removes its keychain item.
    store.remove(&added.endpoint.id).expect("remove");
    assert!(
        !secrets.items().contains_key(&account),
        "remove deletes the keychain item"
    );
    assert!(store.list().expect("list").is_empty());
}

#[test]
fn secret_returned_once() {
    let (_dir, _secrets, store) = fixture();
    let added = store
        .add("https://ops.example.com/citrate", &node(), NOW)
        .expect("add");
    let secret = added.secret_once.to_string();
    let added_json = serde_json::to_string(&added).expect("serialize");
    assert!(
        added_json.contains("\"secretOnce\""),
        "the add result carries secretOnce"
    );
    assert!(added_json.contains(&secret));

    let list = store.list().expect("list");
    assert_eq!(list.len(), 1);
    let list_json = serde_json::to_string(&list).expect("serialize");
    assert!(
        !list_json.contains(&secret),
        "the list never carries the secret"
    );
    assert!(
        !list_json.to_ascii_lowercase().contains("secret"),
        "no view has a secret field"
    );

    // A second endpoint gets its own secret.
    let other = store
        .add("https://ops.example.com/other", &node(), NOW)
        .expect("add");
    assert_ne!(other.secret_once.to_string(), secret);
    assert_ne!(other.endpoint.id, added.endpoint.id);
    assert!(
        !format!("{added:?}").contains(&secret),
        "Debug output never prints the secret"
    );
}

#[test]
fn persisted_across_reload() {
    let (dir, secrets, store) = fixture();
    let a = store
        .add(
            "https://ops.example.com/citrate",
            &[
                WebhookEvent::ClusterHealth,
                WebhookEvent::NodeState,
                WebhookEvent::NodeState,
            ],
            NOW,
        )
        .expect("add a");
    let b = store
        .add(
            "https://hooks.example.org/x?team=1",
            &[WebhookEvent::CeremonyOutcome],
            NOW + 1,
        )
        .expect("add b");
    assert_eq!(
        a.endpoint.events,
        vec![WebhookEvent::NodeState, WebhookEvent::ClusterHealth],
        "events are de-duplicated and kept in one order"
    );

    let reloaded = WebhookStore::new(dir.clone(), secrets.clone());
    let list = reloaded.list().expect("list after reload");
    assert_eq!(list, vec![a.endpoint.clone(), b.endpoint.clone()]);

    assert!(reloaded.remove(&a.endpoint.id).expect("remove a"));
    assert!(
        !reloaded.remove(&a.endpoint.id).expect("remove again"),
        "a second remove is a no-op"
    );
    assert!(
        reloaded.remove("../../etc/passwd").is_err(),
        "a malformed id is refused"
    );
    let again = WebhookStore::new(dir.clone(), secrets.clone());
    assert_eq!(again.list().expect("list"), vec![b.endpoint.clone()]);

    // A file that does not parse is reported, never overwritten.
    std::fs::write(dir.join(ENDPOINTS_FILE), b"{not json").expect("corrupt");
    assert!(again.list().is_err());
    assert!(again
        .add("https://ops.example.com/new", &node(), NOW)
        .is_err());
    assert_eq!(
        std::fs::read(dir.join(ENDPOINTS_FILE)).expect("read"),
        b"{not json".to_vec(),
        "a corrupt file is left as found"
    );
}

#[test]
fn max_16_endpoints() {
    let (_dir, secrets, store) = fixture();
    assert_eq!(MAX_ENDPOINTS, 16);
    for i in 0..MAX_ENDPOINTS {
        store
            .add(&format!("https://ops.example.com/hook/{i}"), &node(), NOW)
            .expect("within the limit");
    }
    let err = store
        .add("https://ops.example.com/hook/16", &node(), NOW)
        .expect_err("the 17th endpoint is refused");
    assert!(
        err.contains("16"),
        "the refusal names the limit, got {err:?}"
    );
    assert_eq!(store.list().expect("list").len(), MAX_ENDPOINTS);
    assert_eq!(
        secrets.items().len(),
        MAX_ENDPOINTS,
        "no secret for the refused endpoint"
    );
}
