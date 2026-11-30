//! 0.6.0 L4-WP18d: media intake reads only a path the member picked or dropped. Red first: written
//! before `media_paths.rs`.
use super::*;

fn tmp_file(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "citrate-media-paths-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("photo.png");
    std::fs::write(&f, b"x").unwrap();
    f
}

const NOW: u64 = 1_796_000_000_000;

#[test]
fn a_path_never_offered_is_refused() {
    let o = OfferedPaths::default();
    assert!(!o.take(&tmp_file("never"), NOW));
}

#[test]
fn an_offered_path_is_taken_once() {
    let o = OfferedPaths::default();
    let f = tmp_file("once");
    o.offer([f.clone()], NOW);
    assert!(o.take(&f, NOW + 1));
    assert!(!o.take(&f, NOW + 2), "one use");
}

#[test]
fn an_offer_expires_after_the_window() {
    let o = OfferedPaths::default();
    let f = tmp_file("expire");
    o.offer([f.clone()], NOW);
    assert!(!o.take(&f, NOW + OFFER_TTL_MS + 1));
    let g = tmp_file("edge");
    o.offer([g.clone()], NOW);
    assert!(o.take(&g, NOW + OFFER_TTL_MS));
}

#[test]
fn the_same_file_by_another_spelling_matches_and_a_neighbour_does_not() {
    let o = OfferedPaths::default();
    let f = tmp_file("spell");
    let dir = f.parent().unwrap().to_path_buf();
    std::fs::write(dir.join("other.png"), b"y").unwrap();
    o.offer([f.clone()], NOW);
    assert!(
        !o.take(&dir.join("other.png"), NOW),
        "a sibling was not offered"
    );
    assert!(!o.take(&dir, NOW), "the folder was not offered");
    let dotted = dir.join(".").join("photo.png");
    assert!(
        o.take(&dotted, NOW),
        "the same file through ./ is the same offer"
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_swapped_in_after_the_offer_does_not_match() {
    let o = OfferedPaths::default();
    let f = tmp_file("swap");
    let dir = f.parent().unwrap().to_path_buf();
    let secret = dir.join("secret.txt");
    std::fs::write(&secret, b"s").unwrap();
    let link = dir.join("link.png");
    std::os::unix::fs::symlink(&f, &link).unwrap();
    o.offer([link.clone()], NOW);
    // The offer is the file the link named then; pointing the link elsewhere does not move it.
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    assert!(!o.take(&link, NOW));
}

#[test]
fn a_missing_path_is_never_offered() {
    let o = OfferedPaths::default();
    let ghost = std::env::temp_dir().join("citrate-media-paths-ghost-does-not-exist.png");
    o.offer([ghost.clone()], NOW);
    assert_eq!(o.len(), 0);
    assert!(!o.take(&ghost, NOW));
}

#[test]
fn offers_are_bounded() {
    let o = OfferedPaths::default();
    let f = tmp_file("bound");
    for i in 0..(MAX_OFFERED as u64 + 20) {
        o.offer([f.clone()], NOW + i);
    }
    assert!(o.len() <= MAX_OFFERED);
}

#[test]
fn the_put_command_checks_the_offer_before_reading() {
    let src = include_str!("media_intake.rs");
    let start = src
        .find("pub async fn media_intake_put(")
        .expect("put command");
    let body = &src[start..start + src[start..].find("\n}\n").expect("end")];
    // Whitespace-free, so rustfmt's line breaks inside the call chain do not matter.
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let check = compact
        .find("media_paths::offered().take(")
        .expect("put checks the offer");
    let read = compact.find("s.put(").expect("put reads");
    assert!(check < read, "{body}");
}
