// L7-WP08 part a: the member's link choice in `<app data>/net/link.json`: what is saved is read
// back, the managed tailnet is refused, and a file that is not understood is no choice.

use super::*;

struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    let mut r = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut r);
    let d = std::env::temp_dir().join(format!("l7-link-choice-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).expect("mkdir");
    Dir(d)
}

#[test]
fn link_choice_round_trips() {
    let d = dir();
    assert_eq!(load_choice(&d.0), None, "no file: no choice");
    for k in [LinkKind::TailnetOwn, LinkKind::Warp, LinkKind::Lan] {
        save_choice(&d.0, k).expect("save");
        assert_eq!(load_choice(&d.0), Some(k));
    }
    let text = std::fs::read_to_string(d.0.join("net").join("link.json")).expect("file");
    let v: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(v, serde_json::json!({"v": 1, "link": "lan"}));
}

#[test]
fn choosing_none_clears_the_choice() {
    let d = dir();
    save_choice(&d.0, LinkKind::Warp).expect("save");
    save_choice(&d.0, LinkKind::None).expect("save");
    assert_eq!(load_choice(&d.0), None);
}

/// The owner's acceptance record `MANAGED_TAILNET_ACCEPTED = true` needs, repo-relative.
const MANAGED_TAILNET_RECORD: &str = "release/signoffs/L7-WP19.json";

#[test]
fn the_managed_tailnet_flag_needs_the_owners_record() {
    let record = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(MANAGED_TAILNET_RECORD);
    if MANAGED_TAILNET_ACCEPTED {
        assert!(
            record.is_file(),
            "MANAGED_TAILNET_ACCEPTED is true but {MANAGED_TAILNET_RECORD} is missing"
        );
    }
}

#[test]
fn the_managed_tailnet_cannot_be_chosen_until_accepted() {
    if MANAGED_TAILNET_ACCEPTED {
        // An accepted build may choose it; the record test above guards that state.
        return;
    }
    let d = dir();
    let e = save_choice(&d.0, LinkKind::TailnetManaged).expect_err("refused");
    assert!(e.contains("not available"), "{e}");
    assert_eq!(load_choice(&d.0), None);
    // A hand-written file naming it is not honoured either.
    std::fs::create_dir_all(d.0.join("net")).expect("mkdir");
    std::fs::write(d.0.join("net").join("link.json"), r#"{"v":1,"link":"tailnet-managed"}"#)
        .expect("write");
    assert_eq!(load_choice(&d.0), None);
}

#[test]
fn a_file_that_is_not_understood_is_no_choice() {
    let d = dir();
    std::fs::create_dir_all(d.0.join("net")).expect("mkdir");
    for bad in ["", "not json", r#"{"v":2,"link":"lan"}"#, r#"{"v":1,"link":"moon"}"#, r#"[1]"#] {
        std::fs::write(d.0.join("net").join("link.json"), bad).expect("write");
        assert_eq!(load_choice(&d.0), None, "{bad}");
    }
    // Oversized.
    std::fs::write(d.0.join("net").join("link.json"), vec![b' '; MAX_CHOICE_BYTES + 1]).expect("write");
    assert_eq!(load_choice(&d.0), None);
}

#[test]
fn choosing_a_link_never_runs_tailscale_commands() {
    // This module reads and writes one JSON file; it starts no program and opens no socket.
    let src = include_str!("link_choice.rs");
    for marker in ["Command::new", "TcpStream", "UnixStream", "tailscale_local::", "detect_tailscale"] {
        assert!(!src.contains(marker), "{marker}");
    }
}
