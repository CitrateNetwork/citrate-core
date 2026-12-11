//! L3-WP08 part a: the start-up sweep of stale partial downloads and old rotated logs. Every test
//! works in its own scratch folder named after the bundle id, and moves `now` forward instead of
//! back-dating files.

use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// `<tmp>/<test>-<nanos>/<bundle id>`: an app-owned root, as the Tauri path API gives it.
fn owned_root(test: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir()
        .join(format!("l3-wp08-{test}-{nanos}"))
        .join(crate::local_data::BUNDLE_ID);
    std::fs::create_dir_all(&p).expect("scratch root");
    p
}

fn write(p: &Path, body: &str) {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(p, body).expect("write");
}

fn roots(test: &str) -> HygieneRoots {
    let base = owned_root(test);
    let logs = base
        .parent()
        .expect("parent")
        .join("logs")
        .join(crate::local_data::BUNDLE_ID);
    std::fs::create_dir_all(&logs).expect("logs root");
    HygieneRoots {
        data_dir: base,
        log_dir: logs,
    }
}

fn later(by: Duration) -> SystemTime {
    SystemTime::now() + by
}

#[test]
fn part_files_older_than_retention_removed() {
    let r = roots("part-old");
    let models = r.data_dir.join(MODELS_DIR);
    let part = models.join("qwen.gguf.part");
    let meta = models.join("qwen.gguf.part.json");
    let done = models.join("other.gguf");
    write(&part, "partial bytes");
    write(&meta, "{}");
    write(&done, "a finished model");

    let rep = sweep(&r, later(PART_RETENTION + DAY));

    assert!(
        !part.exists(),
        "a partial download past retention is removed"
    );
    assert!(!meta.exists(), "its resume record goes with it");
    assert!(done.exists(), "a finished model is never touched");
    assert!(rep.removed.contains(&part));
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
}

#[test]
fn part_files_within_retention_kept() {
    let r = roots("part-new");
    let part = r.data_dir.join(MODELS_DIR).join("qwen.gguf.part");
    write(&part, "partial bytes");

    let rep = sweep(&r, later(PART_RETENTION - DAY));

    assert!(part.exists(), "a recent partial download can still resume");
    assert!(rep.removed.is_empty());
}

#[test]
fn part_file_held_by_a_download_is_kept() {
    let r = roots("part-busy");
    let part = r.data_dir.join(MODELS_DIR).join("held.gguf.part");
    write(&part, "partial bytes");
    let _held = crate::model::DownloadGuard::acquire(&part).expect("lock");

    let rep = sweep(&r, later(PART_RETENTION + DAY));

    assert!(part.exists(), "a download in flight keeps its partial file");
    assert!(rep.kept_busy.contains(&part));
}

#[test]
fn logs_rotated_and_redacted() {
    // The writer (kit sidecar_log) rotates at a size and redacts each line on the way in
    // (sidecar_logs.rs, model_log.rs). The sweep removes what the writer leaves behind: rotated
    // files past the count it keeps (an older version kept more) and rotated files past retention.
    let r = roots("logs");
    let side = r.log_dir.join(crate::sidecar_logs::LOGS_SUBDIR);
    let live = side.join("hermes.log");
    let keep = side.join(format!("hermes.log.{}", crate::sidecar_logs::KEEP_ROTATED));
    let extra = side.join(format!(
        "hermes.log.{}",
        crate::sidecar_logs::KEEP_ROTATED + 1
    ));
    let model_extra = r.log_dir.join(format!("{}.7", crate::model_log::LOG_FILE));
    let unrelated = side.join("notes.txt");
    for p in [&live, &keep, &extra, &model_extra, &unrelated] {
        write(p, "line");
    }

    let rep = sweep(&r, later(DAY));
    assert!(
        live.exists(),
        "the live log is the writer's, never the sweep's"
    );
    assert!(
        keep.exists(),
        "rotated files inside the kept count stay while recent"
    );
    assert!(
        !extra.exists(),
        "a rotated file past the kept count is removed"
    );
    assert!(!model_extra.exists());
    assert!(
        unrelated.exists(),
        "only files the writer names are considered"
    );
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);

    let rep = sweep(&r, later(LOG_RETENTION + DAY));
    assert!(!keep.exists(), "a rotated file past retention is removed");
    assert!(live.exists(), "even an old live log stays");
    assert!(rep.removed.contains(&keep));

    // Redaction itself: what the writer lets through for a content-bearing sidecar.
    let line = "token=sk-live-abcdefghijklmnopqrstuvwx sent";
    let out = crate::sidecar_logs::disk_filter(line, crate::sidecar_logs::LogPolicy::Full)
        .unwrap_or_default();
    assert!(!out.contains("abcdefghijklmnopqrstuvwx"), "{out}");
}

#[test]
fn never_deletes_outside_bundle_dirs() {
    // A root that is not named after the bundle id is skipped whole, with a note.
    let base = std::env::temp_dir().join(format!(
        "l3-wp08-foreign-{}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let part = base.join(MODELS_DIR).join("x.gguf.part");
    let rotated = base
        .join(crate::sidecar_logs::LOGS_SUBDIR)
        .join("hermes.log.9");
    write(&part, "not ours");
    write(&rotated, "not ours");
    let r = HygieneRoots {
        data_dir: base.clone(),
        log_dir: base.clone(),
    };

    let rep = sweep(&r, later(LOG_RETENTION + PART_RETENTION));

    assert!(part.exists() && rotated.exists());
    assert!(rep.removed.is_empty());
    assert_eq!(rep.skipped.len(), 2, "{:?}", rep.skipped);
}

#[test]
fn links_removed_as_links_never_followed() {
    #[cfg(unix)]
    {
        let r = roots("links");
        let outside = r.data_dir.parent().expect("p").join("outside.gguf");
        write(&outside, "member's own file");
        let models = r.data_dir.join(MODELS_DIR);
        std::fs::create_dir_all(&models).expect("models");
        let link = models.join("y.gguf.part");
        std::os::unix::fs::symlink(&outside, &link).expect("link");
        // A linked models folder is not walked at all.
        let r2 = roots("linkdir");
        std::fs::create_dir_all(r2.data_dir.parent().expect("p").join("elsewhere")).expect("d");
        let foreign_part = r2
            .data_dir
            .parent()
            .expect("p")
            .join("elsewhere")
            .join("z.gguf.part");
        write(&foreign_part, "x");
        std::os::unix::fs::symlink(
            foreign_part.parent().expect("p"),
            r2.data_dir.join(MODELS_DIR),
        )
        .expect("dir link");

        let rep = sweep(&r, later(PART_RETENTION + DAY));
        let rep2 = sweep(&r2, later(PART_RETENTION + DAY));

        assert!(outside.exists(), "a link's target is never deleted");
        assert!(
            std::fs::symlink_metadata(&link).is_err(),
            "the stale link itself is removed"
        );
        assert!(rep.failed.is_empty(), "{:?}", rep.failed);
        assert!(foreign_part.exists(), "a linked folder is not followed");
        assert!(rep2.removed.is_empty());
    }
}

#[test]
fn wallet_vault_never_touched() {
    let r = roots("wallet");
    let vault = r.data_dir.join("custody.enc");
    let vault_tmp = r.data_dir.join("custody.enc.tmp");
    write(&vault, "sealed");
    write(&vault_tmp, "sealed");
    // Even a name shaped like a partial download inside the models folder that names the vault.
    let odd = r.data_dir.join(MODELS_DIR).join("custody.enc.part");
    write(&odd, "x");

    let _ = sweep(&r, later(LOG_RETENTION + PART_RETENTION));

    assert!(
        vault.exists() && vault_tmp.exists(),
        "the wallet vault is never collected"
    );
    assert!(odd.exists(), "a vault-named file is never collected");
}

#[test]
fn inventory_names_every_item_with_a_rule() {
    // The inventory is the public statement of what is collected and when; every item has a rule
    // and none of them is the wallet vault.
    assert!(INVENTORY.len() >= 8);
    for item in INVENTORY {
        assert!(!item.what.is_empty() && !item.rule.is_empty(), "{item:?}");
        assert!(!item.what.contains("custody"), "{item:?}");
    }
    let ids: std::collections::BTreeSet<_> = INVENTORY.iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), INVENTORY.len(), "ids are unique");
}

// L3-WP08 part b, review note 3: the log root pass trims only the model download log's rotations;
// another writer's rotated files there keep that writer's own count.
#[test]
fn root_pass_trims_only_the_model_download_log() {
    let r = roots("rootscope");
    let model_extra = r.log_dir.join(format!(
        "{}.{}",
        crate::model_log::LOG_FILE,
        crate::model_log::KEEP_ROTATED + 1
    ));
    let other_extra = r.log_dir.join(format!(
        "other-writer.log.{}",
        crate::model_log::KEEP_ROTATED + 1
    ));
    for p in [&model_extra, &other_extra] {
        write(p, "line");
    }
    sweep(&r, later(DAY));
    assert!(!model_extra.exists());
    assert!(
        other_extra.exists(),
        "not the model log's file: not trimmed by its count"
    );
}

// ---- L3-WP08 part b: leftover media (LEAD DECISION 2026-12-07, option B) ----------------------

fn mid(n: u8) -> String {
    format!("{:032x}", u128::from(n) + 0xb0)
}

fn run_media(
    blobs: &[(String, SystemTime)],
    refs: Option<&[String]>,
    now: SystemTime,
    fail: Option<&str>,
) -> (MediaSweep, Vec<String>) {
    let deleted = std::cell::RefCell::new(Vec::new());
    let refs: Option<std::collections::BTreeSet<String>> =
        refs.map(|r| r.iter().cloned().collect());
    let rep = sweep_orphan_media(blobs, refs.as_ref(), now, &|id: &str| {
        if fail == Some(id) {
            return Err("disk said no".into());
        }
        deleted.borrow_mut().push(id.to_string());
        Ok(())
    });
    (rep, deleted.into_inner())
}

#[test]
fn orphan_media_past_the_grace_window_is_removed() {
    let t0 = SystemTime::now();
    let blobs = vec![(mid(1), t0), (mid(2), t0)];
    let (rep, del) = run_media(&blobs, Some(&[mid(2)]), t0 + MEDIA_GRACE + DAY, None);
    assert_eq!(del, vec![mid(1)]);
    assert_eq!(rep.removed, 1);
    assert_eq!(rep.kept_referenced, 1);
}

#[test]
fn recent_media_is_kept_while_a_composer_may_hold_it() {
    let t0 = SystemTime::now();
    let (rep, del) = run_media(&[(mid(1), t0)], Some(&[]), t0 + MEDIA_GRACE / 2, None);
    assert!(del.is_empty());
    assert_eq!(rep.kept_recent, 1);
}

#[test]
fn unknown_references_remove_nothing() {
    let t0 = SystemTime::now();
    let (rep, del) = run_media(&[(mid(1), t0)], None, t0 + MEDIA_GRACE * 10, None);
    assert!(
        del.is_empty(),
        "a conversation that does not open may still show it"
    );
    assert!(rep.skipped.is_some());
}

#[test]
fn a_failed_media_delete_is_listed_and_the_rest_go_on() {
    let t0 = SystemTime::now();
    let blobs = vec![(mid(1), t0), (mid(2), t0)];
    let (rep, del) = run_media(&blobs, Some(&[]), t0 + MEDIA_GRACE + DAY, Some(&mid(1)));
    assert_eq!(del, vec![mid(2)]);
    assert_eq!(rep.failed, 1);
}

#[test]
fn the_flag_gates_the_start_up_sweep_and_the_inventory_names_media() {
    // L0 flag table row SENSITIVE_GC (release/flags.json), default on after review.
    const { assert!(SENSITIVE_GC) };
    assert!(INVENTORY.iter().any(|i| i.id == "media-orphans"));
}
