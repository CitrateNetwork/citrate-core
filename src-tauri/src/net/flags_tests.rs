// L7-WP06 rollback flag tests. Written red-first, then brought green.

use super::*;

use std::cell::Cell;

use crate::fleet::net::tailscale_local::LocalApiError;
use crate::fleet_tailscale::{TailscaleReport, TailscaleVia, TsState};

struct Dir(std::path::PathBuf);

impl Dir {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    let mut r = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut r);
    let d = std::env::temp_dir().join(format!("l7-net-flags-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).expect("mkdir");
    Dir(d)
}

fn rep(state: TsState) -> TailscaleReport {
    TailscaleReport {
        state,
        version: None,
        self_host: None,
        self_ips: Vec::new(),
        peers: Vec::new(),
    }
}

fn write_flags(root: &Path, body: &str) {
    let d = root.join(FLAGS_DIR);
    std::fs::create_dir_all(&d).expect("mkdir net");
    std::fs::write(d.join(FLAGS_FILE), body).expect("write flags");
}

#[test]
fn with_no_flags_file_the_localapi_is_used() {
    let d = dir();
    let (flags, warn) = load_flags(d.path());
    assert!(flags.tailscale_localapi);
    assert!(warn.is_none(), "a missing file is the normal case, not a warning");
}

#[test]
fn the_rollback_flag_turns_the_localapi_off() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localapi": false}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    assert!(warn.is_none());
}

#[test]
fn the_flag_set_true_keeps_the_localapi_on() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localapi": true}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(flags.tailscale_localapi);
    assert!(warn.is_none(), "{warn:?}");
}

// L7-WP06b (lead decision 2026-11-29): an unknown or misspelled key, or an empty object, is named
// in a warning and changes nothing. The LocalAPI stays on unless `net.tailscale.localapi` is false.

#[test]
fn an_unknown_key_is_named_in_a_warning_and_changes_nothing() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localapi": true, "net.other": 1}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(flags.tailscale_localapi);
    let w = warn.expect("an unknown key is reported");
    assert!(w.contains("\"net.other\""), "names the key: {w}");
    assert!(w.contains(LOCALAPI_FLAG), "names the known flag: {w}");
}

#[test]
fn a_misspelled_flag_is_named_and_the_localapi_stays_on() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localAPI": false}"#);
    let (flags, warn) = load_flags(d.path());
    assert_eq!(flags, NetFlags::default(), "a misspelling turns nothing off");
    let w = warn.expect("a misspelled key is reported");
    assert!(w.contains("\"net.tailscale.localAPI\""), "{w}");
}

#[test]
fn an_unknown_key_beside_the_real_flag_still_lets_it_roll_back() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localapi": false, "net.tailscale.locaapi": true}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    assert!(warn.expect("reported").contains("\"net.tailscale.locaapi\""));
}

#[test]
fn unknown_keys_in_the_nested_form_are_named_by_their_dotted_path() {
    let d = dir();
    write_flags(
        d.path(),
        r#"{"net": {"tailscale": {"localapi": false, "LocalApi": true}, "warp": 1}, "x": 2}"#,
    );
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    let w = warn.expect("reported");
    for k in ["\"net.tailscale.LocalApi\"", "\"net.warp\"", "\"x\""] {
        assert!(w.contains(k), "names {k}: {w}");
    }
}

#[test]
fn a_nested_section_that_is_not_an_object_is_named() {
    let d = dir();
    write_flags(d.path(), r#"{"net": {"tailscale": false}}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(flags.tailscale_localapi, "nothing is turned off");
    assert!(warn.expect("reported").contains("\"net.tailscale\""));
}

#[test]
fn an_empty_flags_file_object_is_reported_and_changes_nothing() {
    let d = dir();
    write_flags(d.path(), "{}");
    let (flags, warn) = load_flags(d.path());
    assert_eq!(flags, NetFlags::default());
    let w = warn.expect("an empty object is reported");
    assert!(w.contains(FLAGS_FILE) && w.contains(LOCALAPI_FLAG), "{w}");
}

#[test]
fn an_empty_nested_section_is_reported_and_changes_nothing() {
    let (flags, warn) = parse_flags(br#"{"net": {"tailscale": {}}}"#);
    assert_eq!(flags, NetFlags::default());
    assert!(warn.expect("reported").contains(LOCALAPI_FLAG));
}

#[test]
fn the_unknown_key_warning_is_bounded() {
    let mut body = String::from("{");
    for i in 0..50 {
        body.push_str(&format!("\"k{i}{}\": 1,", "y".repeat(200)));
    }
    body.push_str(r#""net.tailscale.localapi": true}"#);
    let (flags, warn) = parse_flags(body.as_bytes());
    assert!(flags.tailscale_localapi);
    let w = warn.expect("reported");
    assert!(w.len() < 1200, "warning is capped: {} bytes", w.len());
    assert!(w.contains("more"), "says how many were left out: {w}");
}

#[test]
fn a_flags_file_that_is_not_json_is_reported_and_rolls_back() {
    let d = dir();
    write_flags(d.path(), "net.tailscale.localapi=false");
    let (flags, warn) = load_flags(d.path());
    assert_eq!(flags, ROLLED_BACK);
    assert!(!flags.tailscale_localapi);
    let w = warn.expect("a broken flags file is reported");
    assert!(w.contains(FLAGS_FILE), "names the file: {w}");
}

#[test]
fn a_flag_that_is_not_a_boolean_is_reported_and_turns_the_localapi_off() {
    let d = dir();
    write_flags(d.path(), r#"{"net.tailscale.localapi": "false"}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    let w = warn.expect("a wrong-typed flag is reported");
    assert!(w.contains(LOCALAPI_FLAG), "names the flag: {w}");
}

#[test]
fn a_wrong_typed_flag_and_an_unknown_key_are_both_reported() {
    let (flags, warn) = parse_flags(br#"{"net.tailscale.localapi": 0, "nett": 1}"#);
    assert!(!flags.tailscale_localapi);
    let w = warn.expect("reported");
    assert!(w.contains("true or false") && w.contains("\"nett\""), "{w}");
}

#[test]
fn an_oversized_flags_file_is_refused() {
    let d = dir();
    let big = format!(
        r#"{{"net.tailscale.localapi": false, "pad": "{}"}}"#,
        "x".repeat(MAX_FLAGS_BYTES)
    );
    write_flags(d.path(), &big);
    let (flags, warn) = load_flags(d.path());
    assert_eq!(flags, ROLLED_BACK);
    assert!(warn.is_some());
}

#[test]
fn the_nested_form_is_read_the_same_way() {
    let d = dir();
    write_flags(d.path(), r#"{"net": {"tailscale": {"localapi": false}}}"#);
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    assert!(warn.is_none());
}

#[test]
fn a_byte_order_mark_is_skipped() {
    let d = dir();
    write_flags(d.path(), "\u{feff}{\"net.tailscale.localapi\": false}");
    let (flags, warn) = load_flags(d.path());
    assert!(!flags.tailscale_localapi);
    assert!(warn.is_none(), "{warn:?}");
}

#[test]
fn something_other_than_a_file_at_the_path_is_reported_and_rolls_back() {
    let d = dir();
    std::fs::create_dir_all(d.path().join(FLAGS_DIR).join(FLAGS_FILE)).expect("mkdir");
    let (flags, warn) = load_flags(d.path());
    assert_eq!(flags, ROLLED_BACK);
    assert!(warn.expect("reported").contains("not a regular file"));
}

#[test]
fn with_the_flag_off_the_localapi_is_never_asked_and_the_cli_answers() {
    let asked = Cell::new(false);
    let (r, via) = crate::fleet_tailscale::pick_with(
        NetFlags {
            tailscale_localapi: false,
        },
        || {
            asked.set(true);
            Ok(rep(TsState::Running))
        },
        || rep(TsState::Stopped),
    );
    assert!(!asked.get(), "the LocalAPI must not be contacted");
    assert_eq!(via, TailscaleVia::Cli);
    assert_eq!(r.state, TsState::Stopped);
}

#[test]
fn with_the_flag_on_the_localapi_is_asked_first() {
    let cli_ran = Cell::new(false);
    let (r, via) = crate::fleet_tailscale::pick_with(
        NetFlags::default(),
        || Ok(rep(TsState::Running)),
        || {
            cli_ran.set(true);
            rep(TsState::Stopped)
        },
    );
    assert!(!cli_ran.get());
    assert_eq!(via, TailscaleVia::Localapi);
    assert_eq!(r.state, TsState::Running);
}

#[test]
fn with_the_flag_off_and_no_cli_the_source_is_none() {
    let (_, via) = crate::fleet_tailscale::pick_with(
        NetFlags {
            tailscale_localapi: false,
        },
        || Err(LocalApiError::NotFound),
        TailscaleReport::not_installed,
    );
    assert_eq!(via, TailscaleVia::None);
}
