//! 0.6.3 (AUTONOMY-IMPL AI-2): runtime permission profiles, the store and the sign-off (spec 4.6
//! and the 4.8 scenarios "Signing stores a versioned profile and an audit entry first", "Widening
//! the profile needs a new sign-off", "A damaged profile file never widens anything", "A runtime
//! outside the verified set gets only ask each time").

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::hic_records::HicEvent;
use crate::lanes::l2::hic::envelope::GrantedRoot;
use crate::lanes::l2::hic::store::ChangeRecorder;
use crate::provider_fixtures_tests::MemKeyring;

const NOW: u64 = 1_800_000_000_000;
const WORK: &str = "/home/m/Work";
const READ_ONLY: &str = "/home/m/Reading";

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "core-runtime-profile-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn grants() -> Vec<GrantedRoot> {
    vec![
        GrantedRoot {
            root: PathBuf::from(WORK),
            write: true,
        },
        GrantedRoot {
            root: PathBuf::from(READ_ONLY),
            write: false,
        },
    ]
}

fn who() -> Signer {
    Signer {
        member: "0x00000000000000000000000000000000000000aa".into(),
        device: "dev_0123456789".into(),
    }
}

/// Keeps what it was given after checking it against the outbox's own rules, or refuses.
#[derive(Default)]
struct Rec {
    events: Mutex<Vec<HicEvent>>,
    fail: bool,
    /// Read at record time: the profile in force while the record is written.
    seen_in_force: Mutex<Vec<ProfileRead>>,
    store: Mutex<Option<ProfileStore>>,
}

impl Rec {
    fn watching(store: &ProfileStore) -> Rec {
        let r = Rec::default();
        *r.store.lock().unwrap() = Some(store.clone());
        r
    }
    fn events(&self) -> Vec<HicEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _: u64) -> Result<(), String> {
        crate::hic_records::validate(&ev)?;
        if let Some(s) = self.store.lock().unwrap().as_ref() {
            // The write lock is held by sign(); read the file the way a second process would.
            let rt = ev
                .subject
                .split_whitespace()
                .nth(2)
                .unwrap_or("")
                .to_string();
            self.seen_in_force
                .lock()
                .unwrap()
                .push(current_unlocked(s, &rt));
        }
        if self.fail {
            return Err("the outbox is full".into());
        }
        self.events.lock().unwrap().push(ev);
        Ok(())
    }
}

/// `current` without the process lock (the recorder runs while `sign` holds it).
fn current_unlocked(s: &ProfileStore, rt: &str) -> ProfileRead {
    match s.load() {
        Err(e) => ProfileRead::Unreadable(e),
        Ok(doc) => match super::live(&doc, rt) {
            Some(v) => ProfileRead::Signed(Box::new(v.clone())),
            None => ProfileRead::None,
        },
    }
}

fn store(tag: &str) -> (ProfileStore, Arc<MemKeyring>) {
    let k = Arc::new(MemKeyring::default());
    (ProfileStore::open(tmp(tag), k.clone()), k)
}

fn goose_terms() -> ProfileTerms {
    default_terms("goose", &[WORK.to_string()])
}

#[test]
fn every_default_profile_validates_and_keeps_push_asking() {
    for (rt, roots) in [
        ("codex", vec![]),
        ("goose", vec![WORK.to_string()]),
        ("hermes", vec![WORK.to_string()]),
    ] {
        let t = default_terms(rt, &roots);
        assert_eq!(t.mode, ProfileMode::AutoSafe, "{rt}");
        assert_eq!(t.git_remote, GitRemote::Ask, "{rt}: D12");
        validate(&t, &grants()).unwrap_or_else(|e| panic!("{rt}: {e}"));
    }
}

// D11: Codex reaches the registries and GitHub download hosts, never github.com itself.
#[test]
fn codex_default_network_is_the_registries_not_github_com() {
    let t = default_terms("codex", &[]);
    assert_eq!(t.network.kind, NetworkKind::Allowlist);
    assert!(
        !t.network.hosts.iter().any(|h| h == "github.com"),
        "{:?}",
        t.network.hosts
    );
    for h in [
        "registry.npmjs.org",
        "crates.io",
        "pypi.org",
        "codeload.github.com",
    ] {
        assert!(t.network.hosts.iter().any(|x| x == h), "{h}");
    }
    assert_eq!(t.folders.kind, FolderKind::SessionWorktree);
    assert_eq!(t.installs, Installs::AllowlistedRegistries);
    assert_eq!(t.turn_limit, TurnLimit::Long);
}

#[test]
fn a_runtime_outside_the_verified_set_is_offered_only_ask_each_time() {
    for rt in ["gemini", "claude", "grok", "muse", "some-new-agent"] {
        assert!(!offers_auto(rt), "{rt}");
        let t = default_terms(rt, &[WORK.to_string()]);
        assert_eq!(t, ask_each_time(rt), "{rt}");
        validate(&t, &grants()).unwrap();
        // Even with every field filled in by hand, auto is refused.
        let mut wide = default_terms("goose", &[WORK.to_string()]);
        wide.runtime_id = rt.to_string();
        let e = validate(&wide, &grants()).unwrap_err();
        assert!(e.contains("only \"Ask each time\""), "{rt}: {e}");
    }
}

#[test]
fn ask_each_time_carries_no_freedom() {
    let mut t = ask_each_time("codex");
    validate(&t, &grants()).unwrap();
    t.commands = Commands::AnyInFolder;
    assert!(validate(&t, &grants()).is_err());
    let mut t = ask_each_time("codex");
    t.profile_id = "coding-in-a-repo".into();
    assert!(
        validate(&t, &grants()).is_err(),
        "an ask profile under the auto id"
    );
}

#[test]
fn folders_must_sit_inside_a_write_grant() {
    for (root, why) in [
        (READ_ONLY, "a read grant"),
        ("/home/m", "above the grant"),
        ("/etc", "no grant"),
        ("relative/path", "relative"),
        ("/home/m/Work/../Reading", "dot-dot"),
    ] {
        let t = default_terms("goose", &[root.to_string()]);
        assert!(validate(&t, &grants()).is_err(), "{why}: {root}");
    }
    validate(
        &default_terms("goose", &[format!("{WORK}/report")]),
        &grants(),
    )
    .unwrap();
    let none = default_terms("goose", &[]);
    assert!(validate(&none, &grants()).unwrap_err().contains("folder"));
    let mut codex = default_terms("codex", &[]);
    codex.folders = Folders {
        kind: FolderKind::Granted,
        roots: vec![WORK.into()],
    };
    assert!(validate(&codex, &grants())
        .unwrap_err()
        .contains("copy of the repo"));
}

#[test]
fn network_and_install_fields_must_agree() {
    let mut t = goose_terms();
    t.network = Network {
        kind: NetworkKind::Open,
        hosts: vec!["pypi.org".into()],
    };
    assert!(
        validate(&t, &grants()).is_err(),
        "hosts only with an allowlist"
    );
    t.network = Network {
        kind: NetworkKind::Allowlist,
        hosts: vec![],
    };
    assert!(validate(&t, &grants()).is_err(), "an empty allowlist");
    for bad in [
        "*.npmjs.org",
        "localhost",
        "evil.com/path",
        "a..b.com",
        ".x.com",
        "x y.com",
    ] {
        t.network = Network {
            kind: NetworkKind::Allowlist,
            hosts: vec![bad.into()],
        };
        assert!(validate(&t.normalized(), &grants()).is_err(), "{bad}");
    }
    let mut t = goose_terms();
    t.installs = Installs::AllowlistedRegistries;
    assert!(
        validate(&t, &grants()).is_err(),
        "installs need the listed sites"
    );
    let mut t = goose_terms();
    t.still_asks = vec!["KeyOp".into()];
    assert!(
        validate(&t, &grants()).is_err(),
        "the fixed list is not a member addition"
    );
}

// Never in a profile: a value the harness would read as its own full-access mode, or a push that
// does not ask. The wire shape refuses them before any check runs.
#[test]
fn the_wire_shape_has_no_full_access_or_push_value() {
    let base = serde_json::to_value(default_terms("codex", &[])).unwrap();
    for (field, value) in [
        ("mode", serde_json::json!("full_autonomy")),
        ("mode", serde_json::json!("agent-full-access")),
        ("gitRemote", serde_json::json!("push_agent_branches")),
        ("commands", serde_json::json!("anything")),
    ] {
        let mut v = base.clone();
        v[field] = value.clone();
        assert!(
            serde_json::from_value::<ProfileTerms>(v).is_err(),
            "{field}={value}"
        );
    }
    let mut v = base;
    v["approvalPolicy"] = serde_json::json!("never");
    assert!(
        serde_json::from_value::<ProfileTerms>(v).is_err(),
        "unknown fields are refused"
    );
}

#[test]
fn the_terms_hash_is_canonical() {
    let a = default_terms("codex", &[]);
    let mut b = a.clone();
    b.network.hosts.reverse();
    b.network.hosts.push("PyPI.org".into());
    assert_eq!(
        a.hash().unwrap(),
        b.hash().unwrap(),
        "order, case and repeats do not count"
    );
    let mut c = a.clone();
    c.turn_limit = TurnLimit::Standard;
    assert_ne!(a.hash().unwrap(), c.hash().unwrap());
    let h = a.hash().unwrap();
    assert!(h.starts_with("0x") && h.len() == 66, "{h}");
}

// Spec 4.8: "Signing stores a versioned profile and an audit entry first".
#[test]
fn signing_records_first_then_stores_version_one() {
    let (s, _k) = store("sign");
    let rec = Rec::watching(&s);
    assert_eq!(s.current("goose"), ProfileRead::None);
    let v = s
        .sign_off(&goose_terms(), None, &grants(), &who(), NOW, &rec)
        .unwrap();
    assert_eq!(v.version, 1);
    assert_eq!(v.terms_hash, goose_terms().hash().unwrap());
    assert_eq!(v.signed_by, who().member);
    assert_eq!(v.device_id, who().device);
    assert_eq!(v.supersedes, None);
    assert_eq!(s.current("goose"), ProfileRead::Signed(Box::new(v.clone())));
    let seen = rec.seen_in_force.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![ProfileRead::None],
        "not in force while its record is written"
    );
    let ev = rec.events();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, "hic.level_changed");
    assert_eq!(ev[0].decision, "approved");
    assert_eq!(ev[0].evidence[0].kind, "runtime_profile.signed");
    assert_eq!(
        ev[0].evidence[0].digest.as_deref(),
        Some(v.terms_hash.as_str())
    );
    assert!(ev[0].reason.contains(&who().member) && ev[0].reason.contains(&who().device));
}

#[test]
fn a_sign_off_whose_record_fails_does_not_take_effect() {
    let (s, _k) = store("recfail");
    let rec = Rec {
        fail: true,
        ..Rec::default()
    };
    let e = s
        .sign_off(&goose_terms(), None, &grants(), &who(), NOW, &rec)
        .unwrap_err();
    assert!(e.contains("could not be recorded"), "{e}");
    assert_eq!(s.current("goose"), ProfileRead::None);
    assert!(s.history("goose").unwrap().is_empty());
}

// Spec 4.8: "Widening the profile needs a new sign-off" (the record links to the old hash).
#[test]
fn a_new_version_links_to_the_one_it_replaces() {
    let (s, _k) = store("version2");
    let rec = Rec::default();
    // v1 keeps goose off the internet; v2 is goose's default (any website), which is wider and
    // still inside what this build offers goose.
    let mut narrow = goose_terms();
    narrow.network = Network {
        kind: NetworkKind::Off,
        hosts: vec![],
    };
    let v1 = s
        .sign_off(&narrow, None, &grants(), &who(), NOW, &rec)
        .unwrap();
    let wider = goose_terms();
    // A sign-off prepared before v1 (base None) is refused: the member did not see v1.
    let e = s
        .sign_off(&wider, None, &grants(), &who(), NOW + 1, &rec)
        .unwrap_err();
    assert!(e.contains("changed since"), "{e}");
    let v2 = s
        .sign_off(
            &wider,
            Some(&v1.terms_hash),
            &grants(),
            &who(),
            NOW + 2,
            &rec,
        )
        .unwrap();
    assert_eq!(v2.version, 2);
    assert_eq!(v2.supersedes.as_deref(), Some(v1.terms_hash.as_str()));
    let ev = rec.events();
    assert_eq!(ev[1].evidence[0].kind, "runtime_profile.changed");
    assert!(ev[1].reason.contains(&v1.terms_hash), "{}", ev[1].reason);
    assert_eq!(s.history("goose").unwrap().len(), 2);
    assert_eq!(s.current("goose").signed().map(|v| v.version), Some(2));
}

// Spec 4.8: "A damaged profile file never widens anything".
#[test]
fn a_damaged_or_replayed_file_holds_no_profile() {
    let (s, _k) = store("damaged");
    let rec = Rec::default();
    let v1 = s
        .sign_off(&goose_terms(), None, &grants(), &who(), NOW, &rec)
        .unwrap();
    let old = std::fs::read(s.file()).unwrap();
    // Edited outside the app: the seal does not verify.
    let text = String::from_utf8(old.clone())
        .unwrap()
        .replace("long-tasks", "long-taskz");
    std::fs::write(s.file(), text).unwrap();
    assert!(matches!(s.current("goose"), ProfileRead::Unreadable(_)));
    // An older sealed file put back after a newer save (a revoke) does not verify either.
    std::fs::write(s.file(), &old).unwrap();
    assert!(s.current("goose").signed().is_some());
    s.revoke("goose", &who(), NOW + 1, &rec).unwrap();
    assert_eq!(s.current("goose"), ProfileRead::None);
    std::fs::write(s.file(), &old).unwrap();
    let r = s.current("goose");
    assert!(
        matches!(&r, ProfileRead::Unreadable(e) if e.contains("not the latest")),
        "{r:?}"
    );
    // Signing over a damaged file sets it aside and starts again from nothing.
    let again = s
        .sign_off(&goose_terms(), None, &grants(), &who(), NOW + 2, &rec)
        .unwrap();
    assert_eq!(again.version, 1);
    assert_ne!(again.signed_at_ms, v1.signed_at_ms);
    let aside = std::fs::read_dir(s.file().parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().contains(".corrupt-"));
    assert!(aside, "the damaged file is kept aside");
}

#[test]
fn without_the_keyring_nothing_is_in_force_and_nothing_is_signed() {
    let dir = tmp("nokeyring");
    let good = Arc::new(MemKeyring::default());
    let s = ProfileStore::open(dir.clone(), good);
    s.sign_off(
        &goose_terms(),
        None,
        &grants(),
        &who(),
        NOW,
        &Rec::default(),
    )
    .unwrap();
    let s2 = ProfileStore::open(dir, Arc::new(MemKeyring::failing()));
    assert!(matches!(s2.current("goose"), ProfileRead::Unreadable(_)));
    let e = s2
        .sign_off(
            &goose_terms(),
            None,
            &grants(),
            &who(),
            NOW,
            &Rec::default(),
        )
        .unwrap_err();
    assert!(e.contains("keyring"), "{e}");
    assert!(
        s2.file().exists(),
        "a file that only lacks its key is left in place"
    );
}

#[test]
fn a_disk_that_refuses_the_write_signs_nothing() {
    let (s, _k) = store("diskfail");
    let s = s.with_write(|_, _| Err(std::io::Error::other("disk full")));
    assert!(s
        .sign_off(
            &goose_terms(),
            None,
            &grants(),
            &who(),
            NOW,
            &Rec::default()
        )
        .is_err());
    assert_eq!(s.current("goose"), ProfileRead::None);
}

#[test]
fn revoke_is_immediate_and_never_refused_for_its_record() {
    let (s, _k) = store("revoke");
    s.sign_off(
        &goose_terms(),
        None,
        &grants(),
        &who(),
        NOW,
        &Rec::default(),
    )
    .unwrap();
    let failing = Rec {
        fail: true,
        ..Rec::default()
    };
    let note = s.revoke("goose", &who(), NOW + 1, &failing).unwrap();
    assert!(note.is_some(), "the record failure is reported");
    assert_eq!(s.current("goose"), ProfileRead::None);
    assert_eq!(
        s.revoke("goose", &who(), NOW + 2, &failing).unwrap(),
        None,
        "twice is a no-op"
    );
}

#[test]
fn prepare_and_confirm_are_one_shot_and_expire() {
    let (s, _k) = store("confirm");
    let rec = Rec::default();
    let c = prepare(&s, &goose_terms(), &grants(), NOW).unwrap();
    assert_eq!(c.version, 1);
    assert!(c.widens, "a first sign-off above ask each time widens");
    assert_eq!(c.expires_at_ms, NOW + CONFIRM_WINDOW_MS);
    let v = confirm(&s, &c.id, &grants(), &who(), NOW + 1, &rec).unwrap();
    assert_eq!(v.terms_hash, c.terms_hash);
    let e = confirm(&s, &c.id, &grants(), &who(), NOW + 2, &rec).unwrap_err();
    assert!(e.contains("no sign-off with this id"), "{e}");
    // Expired.
    let mut t = goose_terms();
    t.turn_limit = TurnLimit::Standard;
    let c = prepare(&s, &t, &grants(), NOW).unwrap();
    let e = confirm(&s, &c.id, &grants(), &who(), NOW + CONFIRM_WINDOW_MS, &rec).unwrap_err();
    assert!(e.contains("expired"), "{e}");
    assert_eq!(s.current("goose").signed().map(|v| v.version), Some(1));
    // Discarded ("Ask me each time instead"): nothing is stored.
    let c = prepare(&s, &t, &grants(), NOW).unwrap();
    discard(&c.id);
    assert!(confirm(&s, &c.id, &grants(), &who(), NOW + 1, &rec).is_err());
    // The same settings again are not a new version.
    assert!(prepare(&s, &goose_terms(), &grants(), NOW)
        .unwrap_err()
        .contains("already"));
}

#[test]
fn confirm_checks_the_grants_again() {
    let (s, _k) = store("regrant");
    let c = prepare(&s, &goose_terms(), &grants(), NOW).unwrap();
    let e = confirm(&s, &c.id, &[], &who(), NOW + 1, &Rec::default()).unwrap_err();
    assert!(e.contains("granted"), "{e}");
    assert_eq!(s.current("goose"), ProfileRead::None);
}

// Spec 4.8: the change screen shows only what changed, as "Before: ... Now: ...", and widening
// is flagged; narrowing is not.
#[test]
fn the_change_screen_says_before_and_now_and_flags_widening() {
    let mut before = default_terms("codex", &[]);
    before.network = Network {
        kind: NetworkKind::Allowlist,
        hosts: vec!["registry.npmjs.org".into()],
    };
    let mut after = before.clone();
    after.network = Network {
        kind: NetworkKind::Open,
        hosts: vec![],
    };
    after.installs = Installs::Ask;
    let (lines, widens) = changes(Some(&before), &after);
    assert!(widens);
    let net = lines
        .iter()
        .find(|l| l.starts_with("Internet"))
        .expect("internet line");
    assert!(
        net.contains("Before: listed sites only") && net.contains("Now: any website"),
        "{net}"
    );
    assert!(
        !lines.iter().any(|l| l.starts_with("Commands")),
        "unchanged fields are not listed: {lines:?}"
    );
    let (_, narrows) = changes(Some(&after), &before);
    assert!(narrows, "allowlist with installs is wider on installs");
    let mut narrower = after.clone();
    narrower.network.kind = NetworkKind::Off;
    let (_, w) = changes(Some(&after), &narrower);
    assert!(!w, "turning the network off only narrows");
    for l in lines.iter().chain(changes(None, &goose_terms()).0.iter()) {
        assert!(
            !l.contains('\u{2014}') && !l.contains('\u{2013}'),
            "no dashes in copy: {l}"
        );
    }
    let (first, _) = changes(None, &default_terms("hermes", &[WORK.to_string()]));
    assert!(first
        .iter()
        .any(|l| l.contains("signing, spending or sending SALT, your keys")));
}

#[test]
fn a_narrower_folder_is_not_widening_and_a_new_one_is() {
    let a = default_terms("goose", &[WORK.to_string()]);
    let b = default_terms("goose", &[format!("{WORK}/report")]);
    assert!(!changes(Some(&a), &b).1);
    assert!(changes(Some(&b), &a).1);
}

#[test]
fn the_view_offers_the_default_and_reports_an_unreadable_store() {
    let (s, _k) = store("view");
    let v = view(&s, "codex").unwrap();
    assert_eq!(v.state, "none");
    assert!(v.offers_auto);
    assert_eq!(v.offered, default_terms("codex", &[]));
    let g = view(&s, "gemini").unwrap();
    assert!(!g.offers_auto);
    assert_eq!(g.offered, ask_each_time("gemini"));
    std::fs::write(s.file(), b"{}").unwrap();
    let u = view(&s, "codex").unwrap();
    assert_eq!(u.state, "unreadable");
    assert!(u.reason.is_some());
    assert!(view(&s, "Codex!").is_err());
}

/// An edit that turns signed terms into ones this build would not sign.
type Forge = Box<dyn Fn(&mut ProfileTerms)>;

/// Review of #1874 (MEDIUM): a profile that verifies under the seal but that this build would never
/// sign is refused at load. It acts as "ask each time" and the refusal is recorded once.
#[test]
fn a_sealed_profile_outside_what_this_build_allows_is_refused_at_load() {
    let forged: Vec<(&str, Forge)> = vec![
        // A runtime this build offers only "ask each time".
        (
            "aider",
            Box::new(|t: &mut ProfileTerms| {
                *t = default_terms("goose", &[WORK.to_string()]);
                t.runtime_id = "aider".into();
            }),
        ),
        // Codex given the open internet (its ceiling is the registry list).
        (
            "codex",
            Box::new(|t: &mut ProfileTerms| {
                *t = default_terms("codex", &[]);
                t.network = Network {
                    kind: NetworkKind::Open,
                    hosts: vec![],
                };
            }),
        ),
        // Hermes given any command (its ceiling is build, test and local git).
        (
            "hermes",
            Box::new(|t: &mut ProfileTerms| {
                *t = default_terms("hermes", &[WORK.to_string()]);
                t.commands = Commands::AnyInFolder;
            }),
        ),
        // A folder that is not a clean absolute path.
        (
            "goose",
            Box::new(|t: &mut ProfileTerms| {
                *t = default_terms("goose", &[WORK.to_string()]);
                t.folders.roots = vec!["/home/m/Work/../..".to_string()];
            }),
        ),
    ];
    for (rt, edit) in forged {
        let (s, _k) = store("forged");
        let rec = Arc::new(Rec::default());
        let s = s.with_rejection_recorder(rec.clone());
        let ok = s
            .sign_off(&goose_terms(), None, &grants(), &who(), NOW, &*rec)
            .unwrap();
        let mut doc = s.load().unwrap();
        let mut v = ok.clone();
        edit(&mut v.terms);
        v.terms_hash = v.terms.hash().unwrap();
        doc.runtimes.insert(rt.to_string(), vec![v]);
        s.save(&doc).unwrap();
        let before = rec.events().len();
        let r = s.current(rt);
        assert!(
            matches!(&r, ProfileRead::Unreadable(e) if e.contains("outside what this version")),
            "{rt}: {r:?}"
        );
        let _ = s.current(rt);
        let ev = rec.events();
        assert_eq!(ev.len(), before + 1, "{rt}: one record per refused profile");
        let last = &ev[before];
        assert_eq!(
            (last.kind.as_str(), last.decision.as_str()),
            ("hic.decision", "denied")
        );
        assert_eq!(last.evidence[0].kind, "runtime_profile.rejected");
        // The goose profile signed the normal way is still in force.
        if rt != "goose" {
            assert!(s.current("goose").signed().is_some(), "{rt}");
        }
    }
}

/// Review of #1874 and #1875: each runtime's closing line says only what holds on this build.
#[test]
fn the_always_asks_line_is_true_for_each_runtime() {
    let goose = changes(None, &goose_terms()).0;
    let last = goose.last().unwrap();
    assert!(last.contains("best effort"), "{last}");
    assert!(
        !last.contains("any change to its own permissions"),
        "{last}"
    );
    let cmd = goose.iter().find(|l| l.starts_with("Commands")).unwrap();
    assert!(cmd.contains("not sandboxed"), "{cmd}");
    for rt in ["codex", "hermes"] {
        let roots = if rt == "codex" {
            vec![]
        } else {
            vec![WORK.to_string()]
        };
        let lines = changes(None, &default_terms(rt, &roots)).0;
        let cmd = lines.iter().find(|l| l.starts_with("Commands")).unwrap();
        assert!(cmd.contains("commit") && cmd.contains("ask"), "{rt}: {cmd}");
        assert!(
            !cmd.contains("makes local commits without asking"),
            "{rt}: {cmd}"
        );
    }
}

// ---- AI-4: the profile as the engine reads it ----

fn version_of(terms: ProfileTerms) -> ProfileVersion {
    let (s, _) = store("env");
    s.sign_off(&terms, None, &grants(), &who(), NOW, &Rec::default())
        .expect("signed")
}

#[test]
fn a_profile_envelope_holds_only_undoable_local_effects() {
    use crate::lanes::l2::hic::action::ActionClass as C;
    use crate::lanes::l2::hic::envelope::TaintRule;
    let wt = PathBuf::from("/home/m/.citrate/wt/s1");
    let codex = version_of(default_terms("codex", &[]));
    let e = session_envelope(&codex, "codex:s1", Some(&wt), &grants(), 0, NOW).expect("codex");
    assert_eq!(e.action_classes, vec![C::FsWrite, C::GitLocal]);
    assert_eq!(e.scope_roots, vec![wt.clone()]);
    assert_eq!(
        e.taint,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false
        }
    );
    assert!(e.id.starts_with(PROFILE_ENVELOPE_PREFIX));
    assert_eq!(
        session_envelope(&codex, "codex:s1", None, &grants(), 0, NOW),
        None,
        "no worktree"
    );

    let goose = version_of(goose_terms());
    let e = session_envelope(&goose, "goose:s1", None, &grants(), 0, NOW).expect("goose");
    assert_eq!(e.action_classes, vec![C::FsWrite, C::ShellExec]);
    assert_eq!(e.scope_roots, vec![PathBuf::from(WORK)]);
    assert_eq!(
        e.taint,
        TaintRule::LocalUndoable {
            shell_unsandboxed: true
        }
    );

    let hermes = version_of(default_terms("hermes", &[WORK.to_string()]));
    let e = session_envelope(&hermes, "hermes:s1", None, &grants(), 0, NOW).expect("hermes");
    assert_eq!(e.action_classes, vec![C::FsWrite, C::GitLocal]);

    for v in [&codex, &goose, &hermes] {
        let e = session_envelope(v, "x:s1", Some(&wt), &grants(), 0, NOW).expect("envelope");
        for c in &e.action_classes {
            assert!(
                matches!(c, C::FsWrite | C::GitLocal | C::ShellExec),
                "{c:?} is never in a profile envelope"
            );
        }
        assert!(!e.faucet && e.model_spend_micro_usd == 0);
        assert_eq!(
            e.expires_at_ms,
            NOW + crate::lanes::l2::hic::envelope::MAX_ENVELOPE_MS
        );
    }
}

#[test]
fn ask_each_time_a_revoked_profile_or_no_folder_gives_no_envelope() {
    let wt = PathBuf::from("/home/m/.citrate/wt/s1");
    let ask = version_of(ask_each_time("goose"));
    assert_eq!(
        session_envelope(&ask, "goose:s1", Some(&wt), &grants(), 0, NOW),
        None
    );
    let mut revoked = version_of(goose_terms());
    revoked.revoked_at_ms = Some(NOW);
    assert_eq!(
        session_envelope(&revoked, "goose:s1", Some(&wt), &grants(), 0, NOW),
        None
    );
    let mut relative = version_of(goose_terms());
    relative.terms.folders.roots = vec!["Work".into()];
    assert_eq!(
        session_envelope(&relative, "goose:s1", None, &grants(), 0, NOW),
        None
    );
}

#[test]
fn still_asks_classes_leave_the_profile_envelope() {
    use crate::lanes::l2::hic::action::ActionClass as C;
    let mut t = goose_terms();
    t.still_asks = vec!["ShellExec".into()];
    let v = version_of(t);
    let e = session_envelope(&v, "goose:s1", None, &grants(), 0, NOW).expect("goose");
    assert_eq!(e.action_classes, vec![C::FsWrite]);
    let mut t = goose_terms();
    t.still_asks = vec!["ShellExec".into(), "FsWrite".into()];
    let v = version_of(t);
    assert_eq!(
        session_envelope(&v, "goose:s1", None, &grants(), 0, NOW),
        None,
        "nothing left"
    );
}

#[test]
fn a_profile_envelope_is_one_per_session_and_counts_its_uses() {
    let goose = version_of(goose_terms());
    let a = session_envelope(&goose, "goose:s1", None, &grants(), 7, NOW).expect("a");
    let b = session_envelope(&goose, "goose:s2", None, &grants(), 0, NOW).expect("b");
    assert_ne!(a.id, b.id);
    assert_eq!(a.ops_used, 7);
    let full = session_envelope(&goose, "goose:s1", None, &grants(), u32::MAX, NOW).expect("full");
    assert_eq!(full.ops_used, SESSION_MAX_OPS);
}

#[test]
fn a_profile_envelope_stops_at_its_operation_limit() {
    use crate::lanes::l2::hic::action::{
        ActionClass, ActionCost, ActionRequest, ActionScope, Harness,
    };
    use crate::lanes::l2::hic::engine::PolicySource;
    use crate::lanes::l2::hic::envelope::SpendCaps;
    use crate::lanes::l2::hic::store::LevelStore;
    let levels = LevelStore::new(tmp("ops-levels"));
    let (profiles, _) = store("ops");
    let p2 = profiles.clone();
    let src = ProfileSource::new(Box::new(levels.clone()), levels, move || p2.clone());
    let mut req = ActionRequest {
        session_id: "goose:s1".into(),
        agent_id: "goose".into(),
        harness: Harness::Goose,
        class: ActionClass::FsWrite,
        scope: ActionScope::default(),
        cost: ActionCost::default(),
        tainted: true,
        in_sandbox: false,
        command_checked: false,
        summary: "write".into(),
    };
    let id = "profile-goose-v1-000000000000";
    req.cost.ops = SESSION_MAX_OPS - 1;
    assert_eq!(
        src.consume_envelope(&req, id, &SpendCaps::default(), NOW),
        Ok(1)
    );
    req.cost.ops = 0;
    assert_eq!(
        src.consume_envelope(&req, id, &SpendCaps::default(), NOW),
        Ok(0),
        "a use counts as one at least"
    );
    assert!(src
        .consume_envelope(&req, id, &SpendCaps::default(), NOW)
        .is_err());
    assert!(
        src.consume_envelope(
            &req,
            "profile-goose-v1-111111111111",
            &SpendCaps::default(),
            NOW
        )
        .is_ok(),
        "another session's envelope counts on its own"
    );
    assert!(
        src.consume_envelope(&req, "env-1", &SpendCaps::default(), NOW)
            .is_err(),
        "an envelope Core did not compile from a profile goes to the inner store"
    );
}

/// Review of #1878 (MEDIUM): a profile never widens a grant. Folders are intersected with the
/// active write grants at every answer, and the loaded terms are checked again.
#[test]
fn a_profile_envelope_holds_only_folders_still_granted() {
    let goose = version_of(goose_terms());
    assert_eq!(
        session_envelope(&goose, "goose:s1", None, &[], 0, NOW),
        None,
        "the grant was revoked"
    );
    let read_only = [GrantedRoot {
        root: PathBuf::from(WORK),
        write: false,
    }];
    assert_eq!(
        session_envelope(&goose, "goose:s1", None, &read_only, 0, NOW),
        None
    );
    let mut two = goose_terms();
    two.folders.roots = vec![WORK.to_string(), "/home/m/Other".to_string()];
    let v = version_of_with(two, &[WORK, "/home/m/Other"]);
    let e = session_envelope(&v, "goose:s1", None, &grants(), 0, NOW).expect("one left");
    assert_eq!(e.scope_roots, vec![PathBuf::from(WORK)]);
    // Terms this build would not sign give nothing, whatever was saved.
    let mut forged = version_of(default_terms("hermes", &[WORK.to_string()]));
    forged.terms.commands = Commands::AnyInFolder;
    assert_eq!(
        session_envelope(&forged, "hermes:s1", None, &grants(), 0, NOW),
        None
    );
}

fn version_of_with(terms: ProfileTerms, roots: &[&str]) -> ProfileVersion {
    let (s, _) = store("env-with");
    let g: Vec<GrantedRoot> = roots
        .iter()
        .map(|r| GrantedRoot {
            root: PathBuf::from(r),
            write: true,
        })
        .collect();
    s.sign_off(&terms, None, &g, &who(), NOW, &Rec::default())
        .expect("signed")
}

/// Review of #1878: the source reads the grants at each answer and pins the 24 h ceiling to the
/// session's first use.
#[test]
fn the_profile_source_reads_grants_each_time_and_pins_the_ceiling() {
    use crate::lanes::l2::hic::engine::PolicySource;
    use crate::lanes::l2::hic::envelope::MAX_ENVELOPE_MS;
    use crate::lanes::l2::hic::store::LevelStore;
    let levels = LevelStore::new(tmp("pin-levels"));
    let (profiles, _) = store("pin");
    profiles
        .sign_off(
            &goose_terms(),
            None,
            &grants(),
            &who(),
            NOW,
            &Rec::default(),
        )
        .expect("signed");
    let granted = Arc::new(Mutex::new(Ok::<_, String>(grants())));
    let g2 = granted.clone();
    let p2 = profiles.clone();
    let src = ProfileSource::new(Box::new(levels.clone()), levels, move || p2.clone())
        .with_grants(move |_| g2.lock().unwrap().clone());
    let first = src.policy("goose:s1", NOW).envelope.expect("envelope");
    assert_eq!(first.expires_at_ms, NOW + MAX_ENVELOPE_MS);
    let later = src
        .policy("goose:s1", NOW + 60_000)
        .envelope
        .expect("envelope");
    assert_eq!(
        later.expires_at_ms,
        NOW + MAX_ENVELOPE_MS,
        "pinned to the first use"
    );
    *granted.lock().unwrap() = Ok(vec![]);
    assert!(
        src.policy("goose:s1", NOW + 1).envelope.is_none(),
        "grant revoked"
    );
    *granted.lock().unwrap() = Err("unreadable".into());
    assert!(
        src.policy("goose:s1", NOW + 2).envelope.is_none(),
        "grants unreadable"
    );
    // With no grant reader at all, a profile with folders gives nothing.
    let p3 = profiles.clone();
    let bare_levels = LevelStore::new(tmp("pin-levels-2"));
    let bare = ProfileSource::new(Box::new(bare_levels.clone()), bare_levels, move || {
        p3.clone()
    });
    assert!(bare.policy("goose:s1", NOW).envelope.is_none());
}
