//! L1-WP26b: the member's consent to connector reads on the gateway.
//!
//! Two rules, both in front of the HIC decision ([`super::connector_tools::ReadGate`]):
//!
//! 1. **The "agents may read" switch, per connector.** A connection that already existed when
//!    this build first ran starts with the switch off: the member made it before agents could
//!    read through it. A connection made afterwards starts with it on (the Connections row says
//!    that agents can read it). The member changes a switch with `gateway_connector_read_set`.
//!    Until the first-run record is written, and whenever the file cannot be read, every switch
//!    is off.
//! 2. **A first read asks once.** A harness other than the built-in agent asks on a card before
//!    its first read of a connector in a session. What was allowed is kept in memory only, so a
//!    new run of the app asks again.
//!
//! Data source: `<app local data>/agent/connector-reads.json`, written only by this module.
//!
//! **Who can change the file.** On macOS and Linux it is created with mode 0600 and replaced by
//! rename, and a file that its group or anyone else could write is not believed (every switch
//! reads as off until the member sets one). On Windows the file has no ACL of its own: it takes
//! the ACL of the app's local data folder under the member's profile, which Windows gives to that
//! user, SYSTEM and Administrators only. Either way a program running as the member can still
//! write it, as it can every other settings file of the app; closing that needs the sealed store
//! and is not done here.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// The switches file, in the app's `agent` folder.
pub(crate) const FILE: &str = "connector-reads.json";
const VERSION: u32 = 1;
/// A file larger than this is not ours.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// How many (session, connector) first reads are remembered; past it the set starts again, so
/// the next first read asks again.
const MAX_REMEMBERED: usize = 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Doc {
    v: u32,
    /// The switch of a connector that has no entry: on after a first-run record, off in a file
    /// that replaced one that could not be read.
    unlisted_on: bool,
    reads: BTreeMap<String, bool>,
}

/// What is on disk.
#[derive(Debug, PartialEq, Eq)]
enum Stored {
    /// No file: the first-run record has not been written.
    Absent,
    Doc(Doc),
    /// A file that is not a valid record.
    Unreadable,
}

/// Whether only the file's owner can write it. On unix: no group or other write bit. Elsewhere
/// the file's protection is its folder's (see the module note), so this is always true.
#[cfg(unix)]
fn owner_only_writable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn owner_only_writable(_: &std::fs::Metadata) -> bool {
    true
}

/// A new file at `path` (which must not exist). On unix it is created with mode 0600.
fn new_owner_only(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// A connector id as the bearer seam spells it (`native:<service>`, `mcp:<id>`).
pub(crate) fn valid_connector(id: &str) -> bool {
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_');
    match id.split_once(':') {
        Some(("native" | "mcp", rest)) => {
            !rest.is_empty() && rest.len() <= 64 && rest.bytes().all(ok)
        }
        _ => false,
    }
}

pub(crate) struct ReadSwitches {
    path: PathBuf,
    /// One writer at a time.
    write: Mutex<()>,
    allowed: Mutex<HashSet<(String, String)>>,
}

impl ReadSwitches {
    /// The switches kept in `dir` (the app's `<app local data>/agent`).
    pub(crate) fn new(dir: impl Into<PathBuf>) -> Self {
        ReadSwitches {
            path: dir.into().join(FILE),
            write: Mutex::new(()),
            allowed: Mutex::new(HashSet::new()),
        }
    }

    fn stored(&self) -> Stored {
        let meta = match std::fs::metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Absent,
            Err(_) => return Stored::Unreadable,
        };
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES || !owner_only_writable(&meta) {
            return Stored::Unreadable;
        }
        let Ok(bytes) = std::fs::read(&self.path) else {
            return Stored::Unreadable;
        };
        match serde_json::from_slice::<Doc>(&bytes) {
            Ok(d) if d.v == VERSION && d.reads.keys().all(|k| valid_connector(k)) => Stored::Doc(d),
            _ => Stored::Unreadable,
        }
    }

    fn save(&self, doc: &Doc) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?;
        let failed = |e: std::io::Error| format!("the switches could not be saved: {e}");
        let tmp = self.path.with_extension("json.tmp");
        // A leftover from an interrupted save is not written through (it may be another file's
        // name by now): it is removed and a new file is made, owner-only from its first byte.
        let _ = std::fs::remove_file(&tmp);
        let mut file = new_owner_only(&tmp).map_err(failed)?;
        std::io::Write::write_all(&mut file, &bytes).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        drop(file);
        std::fs::rename(&tmp, &self.path).map_err(failed)
    }

    fn lock_write(&self) -> std::sync::MutexGuard<'_, ()> {
        self.write.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the first-run record exists (readable or not).
    pub(crate) fn recorded(&self) -> bool {
        self.stored() != Stored::Absent
    }

    /// Write the first-run record: every connector in `connected` starts with its switch off.
    /// Does nothing when a record already exists.
    pub(crate) fn record_first_run(&self, connected: &[String]) -> Result<(), String> {
        let _w = self.lock_write();
        if self.stored() != Stored::Absent {
            return Ok(());
        }
        self.save(&Doc {
            v: VERSION,
            unlisted_on: true,
            reads: connected
                .iter()
                .filter(|c| valid_connector(c))
                .map(|c| (c.clone(), false))
                .collect(),
        })
    }

    /// The switch for `connector`. Off until the first-run record exists, and off when the file
    /// cannot be read.
    pub(crate) fn reads_on(&self, connector: &str) -> bool {
        match self.stored() {
            Stored::Doc(d) => d.reads.get(connector).copied().unwrap_or(d.unlisted_on),
            Stored::Absent | Stored::Unreadable => false,
        }
    }

    /// The member sets the switch for `connector`. Refused until the first-run record exists
    /// (so setting one switch can never stand in for it). A file that could not be read is
    /// replaced by one where every other connector is off.
    pub(crate) fn set(&self, connector: &str, on: bool) -> Result<(), String> {
        if !valid_connector(connector) {
            return Err("unknown connector".into());
        }
        let _w = self.lock_write();
        let mut doc = match self.stored() {
            Stored::Doc(d) => d,
            Stored::Absent => {
                return Err("Core is still starting; try again in a moment".into());
            }
            Stored::Unreadable => Doc {
                v: VERSION,
                unlisted_on: false,
                reads: BTreeMap::new(),
            },
        };
        doc.reads.insert(connector.to_string(), on);
        self.save(&doc)
    }

    fn lock_allowed(&self) -> std::sync::MutexGuard<'_, HashSet<(String, String)>> {
        self.allowed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the member already allowed `session` a read of `connector` in this run.
    pub(crate) fn allowed_before(&self, session: &str, connector: &str) -> bool {
        self.lock_allowed()
            .contains(&(session.to_string(), connector.to_string()))
    }

    /// `session` ended: everything it was allowed is dropped.
    pub(crate) fn forget_session(&self, session: &str) {
        self.lock_allowed().retain(|(s, _)| s != session);
    }

    /// The member allowed `session` its first read of `connector`.
    pub(crate) fn remember(&self, session: &str, connector: &str) {
        let mut set = self.lock_allowed();
        if set.len() >= MAX_REMEMBERED {
            set.clear();
        }
        set.insert((session.to_string(), connector.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "citrate-connector-reads-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    #[test]
    fn until_the_first_run_record_exists_every_switch_is_off_and_none_can_be_set() {
        let d = dir("absent");
        let s = ReadSwitches::new(&d);
        assert!(!s.recorded());
        assert!(!s.reads_on("native:github"));
        assert!(s.set("native:github", true).is_err());
        assert!(!d.join(FILE).exists());
        assert!(!s.reads_on("native:github"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_connection_that_existed_at_first_run_starts_off_and_a_later_one_starts_on() {
        let d = dir("first-run");
        let s = ReadSwitches::new(&d);
        s.record_first_run(&["native:github".into(), "native:notion".into()])
            .expect("record");
        assert!(s.recorded());
        assert!(!s.reads_on("native:github"));
        assert!(!s.reads_on("native:notion"));
        // Connected after the update: nothing recorded for it, so agents may read it.
        assert!(s.reads_on("native:gcal"));
        // The member turns one on; the other stays off. A second store on the same folder (a
        // new run) reads the same answers.
        s.set("native:github", true).expect("set");
        let again = ReadSwitches::new(&d);
        assert!(again.reads_on("native:github"));
        assert!(!again.reads_on("native:notion"));
        // And off again.
        again.set("native:gcal", false).expect("set");
        assert!(!s.reads_on("native:gcal"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_first_run_record_is_written_once() {
        let d = dir("once");
        let s = ReadSwitches::new(&d);
        s.record_first_run(&["native:github".into()])
            .expect("record");
        s.set("native:github", true).expect("set");
        // A later call (the next run, with more connections) changes nothing.
        s.record_first_run(&["native:github".into(), "native:gcal".into()])
            .expect("record");
        assert!(s.reads_on("native:github"));
        assert!(s.reads_on("native:gcal"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_cannot_be_read_means_every_switch_is_off_until_the_member_sets_one() {
        for bad in [
            "not json".to_string(),
            r#"{"v":2,"unlisted_on":true,"reads":{}}"#.to_string(),
            r#"{"v":1,"unlisted_on":true,"reads":{"../x":true}}"#.to_string(),
            r#"{"v":1,"unlisted_on":true,"reads":{},"extra":1}"#.to_string(),
            "x".repeat(70 * 1024),
        ] {
            let d = dir("bad");
            std::fs::write(d.join(FILE), &bad).expect("write");
            let s = ReadSwitches::new(&d);
            assert!(s.recorded());
            assert!(!s.reads_on("native:github"));
            assert!(!s.reads_on("native:gcal"));
            // The first-run record is not written over it.
            s.record_first_run(&[]).expect("no-op");
            assert!(!s.reads_on("native:gcal"));
            // The member's own choice replaces it; everything they did not choose stays off.
            s.set("native:github", true).expect("set");
            assert!(s.reads_on("native:github"));
            assert!(!s.reads_on("native:gcal"));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn only_a_well_formed_connector_id_has_a_switch() {
        for ok in ["native:github", "mcp:linear-1", "native:g_cal2"] {
            assert!(valid_connector(ok), "{ok}");
        }
        for bad in [
            "",
            "github",
            "native:",
            "other:x",
            "native:GitHub",
            "mcp:a/b",
            "mcp:a b",
        ] {
            assert!(!valid_connector(bad), "{bad}");
        }
        assert!(!valid_connector(&format!("mcp:{}", "a".repeat(65))));
        let d = dir("ids");
        let s = ReadSwitches::new(&d);
        s.record_first_run(&["native:github".into(), "../../etc".into()])
            .expect("record");
        assert!(s.set("../../etc", true).is_err());
        assert!(s.set("native:github", true).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_sessions_end_drops_what_it_was_allowed_and_nothing_else() {
        let d = dir("end");
        let s = ReadSwitches::new(&d);
        s.remember("goose:1", "native:github");
        s.remember("goose:1", "native:notion");
        s.remember("goose:11", "native:github");
        s.forget_session("goose:1");
        assert!(!s.allowed_before("goose:1", "native:github"));
        assert!(!s.allowed_before("goose:1", "native:notion"));
        assert!(s.allowed_before("goose:11", "native:github"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn the_switches_file_is_readable_and_writable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("mode");
        let s = ReadSwitches::new(&d);
        s.record_first_run(&["native:github".into()])
            .expect("record");
        let mode =
            |p: &std::path::Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&d.join(FILE)), 0o600);
        // A set keeps it so, also when the file was widened meanwhile by its owner.
        std::fs::set_permissions(d.join(FILE), std::fs::Permissions::from_mode(0o644))
            .expect("chmod");
        s.set("native:github", true).expect("set");
        assert_eq!(mode(&d.join(FILE)), 0o600);
        assert!(s.reads_on("native:github"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_switches_file_others_can_write_is_not_believed() {
        use std::os::unix::fs::PermissionsExt;
        for open_mode in [0o620, 0o602, 0o666] {
            let d = dir("writable");
            let s = ReadSwitches::new(&d);
            s.record_first_run(&[]).expect("record");
            assert!(s.reads_on("native:github"));
            std::fs::set_permissions(d.join(FILE), std::fs::Permissions::from_mode(open_mode))
                .expect("chmod");
            // Every switch reads as off until the member sets one, which writes it owner-only.
            assert!(!s.reads_on("native:github"), "{open_mode:o}");
            s.set("native:notion", true).expect("set");
            assert!(s.reads_on("native:notion"));
            assert!(!s.reads_on("native:github"));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_first_read_is_remembered_per_session_and_connector_in_memory_only() {
        let d = dir("remember");
        let s = ReadSwitches::new(&d);
        assert!(!s.allowed_before("goose:1", "native:github"));
        s.remember("goose:1", "native:github");
        assert!(s.allowed_before("goose:1", "native:github"));
        assert!(!s.allowed_before("goose:2", "native:github"));
        assert!(!s.allowed_before("goose:1", "native:notion"));
        // A new run starts with nothing remembered, and nothing was written for it.
        assert!(!ReadSwitches::new(&d).allowed_before("goose:1", "native:github"));
        assert!(!d.join(FILE).exists());
        // The set is bounded: past the bound it starts again, so the next first read asks.
        for i in 0..MAX_REMEMBERED {
            s.remember(&format!("goose:{i}"), "native:gcal");
        }
        assert!(!s.allowed_before("goose:1", "native:github"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
