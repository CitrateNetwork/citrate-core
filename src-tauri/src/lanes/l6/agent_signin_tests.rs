//! L6-WP18 red tests: the vendor agent sign-in records (lanes/L6 WP18).
//!
//! Every test runs over a temp app data folder: the records file, the agents' homes (L1's
//! `AgentHomes`) and a key-presence answer standing in for the keychain. The keychain itself is
//! never opened here, and neither is any vendor sign-in file.

use super::agent_signin::*;
use crate::hermes::agent_auth::AgentHomes;
use crate::model_provider::Vendor;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

/// A fake vendor sign-in file body: key-shaped, so a test can prove it never reaches a view. The
/// key-shaped parts are joined at run time, so no credential-shaped literal sits in the source
/// (the secret scan reads every commit of the PR range).
fn fake_login() -> String {
    let key = format!("{}-{}-{}", "sk", "proj", "A".repeat(40));
    let jwt = format!("{}.{}.{}", "eyJhbGci", "e30", "c2ln");
    format!(r#"{{"vendor_key":"{key}","tokens":{{"access":"{jwt}"}}}}"#)
}

struct Fx {
    root: PathBuf,
    keys: RefCell<Vec<Vendor>>,
    proxy_running: std::cell::Cell<bool>,
    /// Agents whose routed launch the runtime refuses (L1 `check_route_served`), for this test.
    unserved: RefCell<Vec<&'static str>>,
}

impl Fx {
    fn new() -> Fx {
        let root = std::env::temp_dir().join(format!(
            "core-l6-signin-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("hermes")).expect("temp app data");
        Fx {
            root: root.canonicalize().expect("canonical temp dir"),
            keys: RefCell::new(Vec::new()),
            proxy_running: std::cell::Cell::new(true),
            unserved: RefCell::new(Vec::new()),
        }
    }
    fn homes(&self) -> AgentHomes {
        AgentHomes::new(&self.root)
    }
    fn records(&self) -> PathBuf {
        self.root.join("hermes").join(RECORDS_FILE)
    }
    fn with_key(&self, v: Vendor) {
        self.keys.borrow_mut().push(v);
    }
    fn present(&self, v: Vendor) -> bool {
        self.keys.borrow().contains(&v)
    }
    fn served(&self, id: &str) -> Result<(), String> {
        if self.unserved.borrow().contains(&id) {
            Err(format!("{id} has no proxy wiring yet"))
        } else {
            Ok(())
        }
    }
    fn list(&self) -> Vec<AgentSignInView> {
        let homes = self.homes();
        let present = |v: Vendor| self.present(v);
        let served = |id: &str| self.served(id);
        list(&Ctx {
            records: &self.records(),
            homes: &homes,
            key_present: &present,
            proxy_running: self.proxy_running.get(),
            route_served: &served,
        })
        .expect("list")
    }
    fn start(&self, id: &str, method: &str) -> Result<AgentSignInView, String> {
        let homes = self.homes();
        let present = |v: Vendor| self.present(v);
        let served = |id: &str| self.served(id);
        start(
            &Ctx {
                records: &self.records(),
                homes: &homes,
                key_present: &present,
                proxy_running: self.proxy_running.get(),
                route_served: &served,
            },
            id,
            method,
        )
    }
    fn remove(&self, id: &str) -> Result<AgentSignInView, String> {
        let homes = self.homes();
        let present = |v: Vendor| self.present(v);
        let served = |id: &str| self.served(id);
        remove(
            &Ctx {
                records: &self.records(),
                homes: &homes,
                key_present: &present,
                proxy_running: self.proxy_running.get(),
                route_served: &served,
            },
            None,
            id,
        )
    }
    /// Write the vendor's own sign-in file into the agent's home, as the agent would.
    fn vendor_login_file(&self, id: &str, rel: &str) -> PathBuf {
        let p = self.root.join("agents").join(id).join("home").join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("vendor dir");
        std::fs::write(&p, fake_login()).expect("vendor file");
        p
    }
    fn view(&self, id: &str) -> AgentSignInView {
        self.list()
            .into_iter()
            .find(|v| v.agent_id == id)
            .unwrap_or_else(|| panic!("{id} missing from the list"))
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn no_view_contains_a_key_or_token() {
    let fx = Fx::new();
    for v in Vendor::ALL {
        fx.with_key(v);
    }
    fx.start("codex", "vendor_login")
        .expect("codex vendor login");
    fx.vendor_login_file("codex", ".codex/auth.json");
    fx.start("gemini", "vendor_login")
        .expect("gemini vendor login");
    fx.vendor_login_file("gemini", ".gemini/oauth_creds.json");
    fx.start("claude", "node_proxy_key").expect("claude key");
    fx.start("goose", "node_proxy_key").expect("goose key");

    let views = fx.list();
    let json = serde_json::to_string(&views).expect("json");
    assert!(
        !crate::telemetry::has_key_shape(&json),
        "a view carries a key-shaped value: {json}"
    );
    for needle in [
        "sk-proj-",
        "eyJhbGci",
        "vendor_key",
        "cmp_",
        "AAAAAAAAAAAAAAAA",
    ] {
        assert!(!json.contains(needle), "{needle} reached a view: {json}");
    }
    // No field of a view is a credential slot.
    let v: serde_json::Value = serde_json::from_str(&json).expect("parse");
    for row in v.as_array().expect("array") {
        for k in row.as_object().expect("object").keys() {
            let k = k.to_ascii_lowercase();
            assert!(
                !k.contains("key") && !k.contains("token") && !k.contains("secret"),
                "field {k} looks like a credential slot"
            );
        }
    }
    // The records file holds the method and a time, never a credential.
    let rec = std::fs::read_to_string(fx.records()).expect("records");
    assert!(!crate::telemetry::has_key_shape(&rec), "{rec}");
    assert!(
        !rec.contains("sk-proj-") && !rec.contains("eyJhbGci"),
        "{rec}"
    );
}

#[test]
fn proxy_key_method_requires_provider_key_present() {
    let fx = Fx::new();
    let err = fx
        .start("claude", "node_proxy_key")
        .expect_err("no Anthropic key: refused");
    assert!(err.contains("Settings › Models"), "{err}");
    assert!(!fx.records().exists(), "a refused start writes no record");

    fx.with_key(Vendor::Anthropic);
    let v = fx.start("claude", "node_proxy_key").expect("with the key");
    assert_eq!(v.active, Some(Method::NodeProxyKey));
    assert_eq!(v.credential_location, CredentialLocation::OsKeychain);
    assert_eq!(v.status, Status::SignedIn);

    // A key for another vendor does not satisfy Codex's proxy method.
    let err = fx
        .start("codex", "node_proxy_key")
        .expect_err("no OpenAI key: refused");
    assert!(err.contains("OpenAI"), "{err}");

    // goose takes any configured vendor key.
    assert!(fx.start("goose", "node_proxy_key").is_ok());

    // The key leaves Settings › Models later: the record stays, and says so.
    fx.keys.borrow_mut().clear();
    let v = fx.view("claude");
    assert_eq!(v.active, Some(Method::NodeProxyKey));
    assert_eq!(v.status, Status::NeedsReview);
    assert!(
        v.note
            .as_deref()
            .is_some_and(|n| n.contains("Settings › Models")),
        "{:?}",
        v.note
    );
}

#[test]
fn vendor_login_location_reported() {
    let fx = Fx::new();
    let v = fx
        .start("codex", "vendor_login")
        .expect("codex vendor login");
    assert_eq!(v.active, Some(Method::VendorLogin));
    assert_eq!(v.credential_location, CredentialLocation::AppDataVendorFile);
    assert_eq!(v.status, Status::SignedOut, "no sign-in file yet");
    // The agent's home exists so the agent's own login has a place to write.
    assert!(fx.root.join("agents/codex/home").is_dir());

    fx.vendor_login_file("codex", ".codex/auth.json");
    let v = fx.view("codex");
    assert_eq!(v.status, Status::SignedIn);
    assert_eq!(v.credential_location, CredentialLocation::AppDataVendorFile);
    let note = v.note.expect("a vendor login says where it is kept");
    assert!(note.contains("Core's app data"), "{note}");
    assert!(note.contains("ChatGPT"), "{note}");

    // An agent with no record reports no location.
    let g = fx.view("gemini");
    assert_eq!(g.active, None);
    assert_eq!(g.credential_location, CredentialLocation::None);
    assert_eq!(g.status, Status::SignedOut);
}

#[test]
fn unsupported_method_is_unsupported_not_hidden() {
    let fx = Fx::new();
    let ids: Vec<String> = fx.list().into_iter().map(|v| v.agent_id).collect();
    for id in ["codex", "claude", "gemini", "goose", "grok", "muse"] {
        assert!(ids.iter().any(|i| i == id), "{id} hidden from {ids:?}");
    }

    // Claude Agent: API key only (owner L6-Q1); the subscription login is listed as unsupported,
    // and the member is pointed at the key instead.
    let c = fx.view("claude");
    assert_eq!(c.methods, vec![Method::NodeProxyKey]);
    let why = c
        .unsupported
        .iter()
        .find(|u| u.method == Method::VendorLogin)
        .expect("vendor login shown as unsupported");
    assert!(why.reason.contains("Settings › Models"), "{}", why.reason);
    fx.with_key(Vendor::Anthropic);
    let err = fx
        .start("claude", "vendor_login")
        .expect_err("refused, not ignored");
    assert!(err.starts_with("unsupported"), "{err}");

    // Grok Build and Muse Code are outside the 0.6.0 agent set: listed, unsupported, with the reason.
    for id in ["grok", "muse"] {
        let v = fx.view(id);
        assert_eq!(v.status, Status::Unsupported, "{id}");
        assert!(v.methods.is_empty(), "{id}");
        assert!(!v.unsupported.is_empty(), "{id}: its methods stay visible");
        assert!(v.note.is_some(), "{id}");
        for v in Vendor::ALL {
            fx.with_key(v);
        }
        let err = fx.start(id, "node_proxy_key").expect_err("refused");
        assert!(err.starts_with("unsupported"), "{err}");
    }

    // An unknown method name or agent is refused by name.
    assert!(fx.start("codex", "magic").is_err());
    assert!(fx.start("hermes", "node_proxy_key").is_err());
    assert!(fx.start("../codex", "vendor_login").is_err());
}

#[test]
fn remove_clears_vendor_home_credentials_only_for_that_agent() {
    let fx = Fx::new();
    fx.with_key(Vendor::Anthropic);
    fx.start("codex", "vendor_login").expect("codex");
    let codex_file = fx.vendor_login_file("codex", ".codex/auth.json");
    fx.start("gemini", "vendor_login").expect("gemini");
    let gemini_file = fx.vendor_login_file("gemini", ".gemini/oauth_creds.json");
    fx.start("claude", "node_proxy_key").expect("claude");

    let v = fx.remove("codex").expect("remove codex");
    assert_eq!(v.active, None);
    assert_eq!(v.status, Status::SignedOut);
    assert!(!codex_file.exists(), "codex sign-in file removed");

    assert!(gemini_file.exists(), "another agent's sign-in untouched");
    assert_eq!(fx.view("gemini").status, Status::SignedIn);
    assert_eq!(fx.view("claude").active, Some(Method::NodeProxyKey));
    // The member's provider key belongs to Settings › Models; removal never touches it.
    assert!(fx.present(Vendor::Anthropic));
    assert_eq!(fx.view("claude").status, Status::SignedIn);

    // Removing an agent that has no record is a no-op answer, not an error.
    assert_eq!(fx.remove("goose").expect("goose").active, None);
}

#[cfg(unix)]
#[test]
fn records_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    fx.start("codex", "vendor_login").expect("codex");
    let mode = std::fs::metadata(fx.records())
        .expect("records")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
}

#[test]
fn a_records_file_with_an_extra_field_is_refused() {
    let fx = Fx::new();
    std::fs::write(
        fx.records(),
        r#"{"version":1,"agents":{"codex":{"active":"vendor_login","setAtMs":1,"apiKey":"x"}}}"#,
    )
    .expect("write");
    let homes = fx.homes();
    let present = |_: Vendor| false;
    let err = list(&Ctx {
        records: &fx.records(),
        homes: &homes,
        key_present: &present,
        proxy_running: true,
        route_served: &|_: &str| Ok(()),
    })
    .expect_err("an unknown field never loads");
    assert!(err.contains("sign-in records"), "{err}");
}

/// Member copy never carries internal governance: no question ids, owner decisions, dates or
/// release rosters. Provenance stays in code comments.
fn assert_member_copy(text: &str) {
    let lower = text.to_ascii_lowercase();
    for bad in [
        "owner", "l6-", "l1-", "decision", "0.6.0", "2026", "terms", "wp1", "planset",
    ] {
        assert!(
            !lower.contains(bad),
            "internal detail {bad:?} in member copy: {text}"
        );
    }
}

fn assert_view_copy(v: &AgentSignInView) {
    for u in &v.unsupported {
        assert_member_copy(&u.reason);
    }
    if let Some(n) = &v.note {
        assert_member_copy(n);
    }
}

#[test]
fn member_copy_has_no_internal_references() {
    let fx = Fx::new();
    // Every row with no record, then every row in each state the table can reach.
    for v in fx.list() {
        assert_view_copy(&v);
    }
    for row in AGENTS {
        for (_, reason) in row.not_offered {
            assert_member_copy(reason);
        }
        if let Some(r) = row.unsupported {
            assert_member_copy(r);
        }
        for m in ["vendor_login", "node_proxy_key", "oauth"] {
            if let Err(e) = fx.start(row.id, m) {
                assert_member_copy(&e);
            }
        }
    }
    for v in Vendor::ALL {
        fx.with_key(v);
    }
    for row in AGENTS {
        for m in ["vendor_login", "node_proxy_key", "oauth"] {
            match fx.start(row.id, m) {
                Ok(v) => assert_view_copy(&v),
                Err(e) => assert_member_copy(&e),
            }
        }
    }
    fx.vendor_login_file("codex", ".codex/auth.json");
    for v in fx.list() {
        assert_view_copy(&v);
    }
    fx.keys.borrow_mut().clear();
    for v in fx.list() {
        assert_view_copy(&v);
    }
}

#[test]
fn switch_to_proxy_key_with_vendor_login_left_needs_review() {
    let fx = Fx::new();
    fx.with_key(Vendor::OpenAi);
    fx.start("codex", "vendor_login")
        .expect("codex vendor login");
    fx.vendor_login_file("codex", ".codex/auth.json");
    assert_eq!(fx.view("codex").status, Status::SignedIn);

    // The member switches to the key, but the ChatGPT sign-in file is still in the home: the agent
    // may sign in with it, so the record alone cannot say signed in with the key.
    let v = fx.start("codex", "node_proxy_key").expect("switch to key");
    assert_eq!(v.active, Some(Method::NodeProxyKey));
    assert_eq!(v.credential_location, CredentialLocation::OsKeychain);
    assert_eq!(v.status, Status::NeedsReview);
    let note = v.note.expect("says why");
    assert!(note.contains("ChatGPT"), "{note}");

    // Once the vendor sign-in is gone, the key alone signs it in.
    fx.remove("codex").expect("remove");
    let v = fx.start("codex", "node_proxy_key").expect("key again");
    assert_eq!(v.status, Status::SignedIn);
}

#[test]
fn remove_with_unreadable_records_changes_nothing() {
    let fx = Fx::new();
    fx.start("codex", "vendor_login").expect("codex");
    let codex_file = fx.vendor_login_file("codex", ".codex/auth.json");
    std::fs::write(fx.records(), "{not json").expect("corrupt the records");

    let err = fx.remove("codex").expect_err("records do not load");
    assert!(err.contains("sign-in records"), "{err}");
    assert!(
        codex_file.exists(),
        "the agent is not signed out when its record cannot be dropped"
    );
    // The error says how to get out of it.
    assert!(err.contains("remove the file"), "{err}");
}

#[test]
fn a_records_parse_error_does_not_echo_file_values() {
    let fx = Fx::new();
    // A tampered file: a wrong-typed value an invalid-type error would quote back.
    std::fs::write(
        fx.records(),
        r#"{"version":1,"agents":{"codex":{"active":"vendor_login","setAtMs":"tampered-marker-value"}}}"#,
    )
    .expect("write");
    let homes = fx.homes();
    let present = |_: Vendor| false;
    let err = list(&Ctx {
        records: &fx.records(),
        homes: &homes,
        key_present: &present,
        proxy_running: true,
        route_served: &|_: &str| Ok(()),
    })
    .expect_err("a wrong type never loads");
    assert!(err.contains("sign-in records"), "{err}");
    assert!(!err.contains("tampered-marker-value"), "{err}");
}

#[test]
fn proxy_not_running_is_said_not_read_as_missing_key() {
    let fx = Fx::new();
    fx.with_key(Vendor::Anthropic);
    fx.start("claude", "node_proxy_key").expect("claude key");

    // The proxy is down: key presence is unknown, and the note says that, not "no key".
    fx.proxy_running.set(false);
    let v = fx.view("claude");
    assert_eq!(v.status, Status::NeedsReview);
    let note = v.note.expect("a note");
    assert!(note.contains("model proxy is not running"), "{note}");
    assert!(!note.contains("No Anthropic key"), "{note}");
    assert_member_copy(&note);

    // A start that needs the key is refused with the same reason.
    let err = fx
        .start("claude", "node_proxy_key")
        .expect_err("refused while the proxy is down");
    assert!(err.contains("model proxy is not running"), "{err}");

    // A vendor login does not need the proxy.
    assert!(fx.start("codex", "vendor_login").is_ok());

    fx.proxy_running.set(true);
    assert_eq!(fx.view("claude").status, Status::SignedIn);
}

#[test]
fn a_proxy_key_sign_in_waits_for_a_routed_launch() {
    // Codex review on #990: with the key present, a proxy-key agent whose routed launch the runtime
    // refuses (Claude: `/v1/messages` not served yet; Gemini and goose: no proxy wiring) is not
    // signed in.
    let fx = Fx::new();
    fx.with_key(Vendor::Anthropic);
    fx.start("claude", "node_proxy_key")
        .expect("served in this fixture");
    assert_eq!(fx.view("claude").status, Status::SignedIn);
    fx.unserved.borrow_mut().push("claude");
    let v = fx.view("claude");
    assert_eq!(
        v.status,
        Status::NeedsReview,
        "a recorded method that cannot run"
    );
    assert_view_copy(&v);
    let note = v.note.expect("a note");
    assert!(note.contains("cannot run"), "{note}");
    let err = fx.start("claude", "node_proxy_key").unwrap_err();
    assert!(err.contains("cannot run"), "{err}");
    assert_member_copy(&err);
    // A served agent is unaffected.
    fx.with_key(Vendor::OpenAi);
    assert_eq!(
        fx.start("codex", "node_proxy_key").expect("codex").status,
        Status::SignedIn
    );
}

#[cfg(unix)]
#[test]
fn remove_with_a_linked_home_is_refused_not_reported_signed_out() {
    // Codex review on #990: a home that is a symlink (or not a folder) is not an absent home.
    let fx = Fx::new();
    fx.start("codex", "vendor_login").expect("codex");
    let home = fx.root.join("agents").join("codex").join("home");
    std::fs::remove_dir_all(&home).expect("drop the real home");
    let elsewhere = fx.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("target");
    std::fs::write(elsewhere.join("keep.txt"), "x").expect("file");
    std::os::unix::fs::symlink(&elsewhere, &home).expect("link");
    assert!(
        fx.remove("codex").is_err(),
        "an unsafe home fails the removal"
    );
    assert!(
        elsewhere.join("keep.txt").exists(),
        "nothing outside the agent folder goes"
    );
    assert_eq!(
        fx.view("codex").status,
        Status::NeedsReview,
        "the record stays, marked as a removal that did not finish"
    );
}

#[test]
fn an_unfinished_removal_is_reported_and_a_retry_finishes_it() {
    // Codex review on #990: the removal is recorded before any cleanup, so a removal cut short
    // after cleanup is listed as unfinished, never as signed in.
    let fx = Fx::new();
    fx.with_key(Vendor::OpenAi);
    fx.start("codex", "node_proxy_key").expect("codex");
    let text = std::fs::read_to_string(fx.records()).expect("records");
    let mut j: serde_json::Value = serde_json::from_str(&text).expect("json");
    j["agents"]["codex"]["removing"] = true.into();
    std::fs::write(fx.records(), j.to_string()).expect("write");
    let v = fx.view("codex");
    assert_eq!(v.status, Status::NeedsReview);
    assert_view_copy(&v);
    assert!(v.note.expect("note").contains("remove it again"));
    let v = fx.remove("codex").expect("retry");
    assert_eq!(v.status, Status::SignedOut);
    assert_eq!(v.active, None);
    let text = std::fs::read_to_string(fx.records()).expect("records");
    assert!(!text.contains("codex"), "{text}");
}
