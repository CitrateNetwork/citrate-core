//! L7-WP06 rollback flags: `<app data>/net/flags.json`, an L7-owned file the member or support
//! writes by hand to turn an L7 code path off without a new release.
//!
//! The file is one JSON object with flat, dotted keys. Today it has one flag:
//!
//! ```json
//! { "net.tailscale.localapi": false }
//! ```
//!
//! `net.tailscale.localapi` (default `true`): when `false`, Citrate Core never contacts the
//! Tailscale LocalAPI and reads the tailnet through `tailscale status --json` only (the path
//! before L7-WP06). Today the only LocalAPI reader is `fleet_tailscale::detect_tailscale_via`
//! (through `fleet_tailscale::pick_with`); a later reader (the `whois` auto-fill, L7-WP07) must
//! check this flag too.
//!
//! The nested form `{"net": {"tailscale": {"localapi": false}}}` is read the same way, and a UTF-8
//! byte order mark is skipped.
//!
//! No file is the normal case (every flag at its default). A file that is not a regular file,
//! cannot be read, is not a JSON object, is larger than [`MAX_FLAGS_BYTES`], or holds a flag of the
//! wrong type rolls everything back to the older paths ([`ROLLED_BACK`]) and returns a warning
//! naming the problem: whoever wrote the file meant to turn something off, so a typo fails toward
//! the proven path, and the log says why. Unknown keys are ignored.

use std::io::Read;
use std::path::Path;

/// Directory under the app data dir that holds L7's networking files.
pub(crate) const FLAGS_DIR: &str = "net";
/// The flags file inside [`FLAGS_DIR`].
pub(crate) const FLAGS_FILE: &str = "flags.json";
/// The LocalAPI rollback flag.
pub(crate) const LOCALAPI_FLAG: &str = "net.tailscale.localapi";
/// Largest flags file read. The file is hand-written and a few bytes long.
pub(crate) const MAX_FLAGS_BYTES: usize = 64 * 1024;

/// The L7 rollback flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NetFlags {
    /// Ask the Tailscale LocalAPI before the CLI ([`LOCALAPI_FLAG`]).
    pub tailscale_localapi: bool,
}

impl Default for NetFlags {
    fn default() -> Self {
        Self {
            tailscale_localapi: true,
        }
    }
}

/// The flags used when the file exists but cannot be used as written: every L7 path rolled back
/// to its older one. The file's only job is rolling a path back, so a member or support person who
/// wrote one meant to turn something off; the older path is the proven one.
pub(crate) const ROLLED_BACK: NetFlags = NetFlags {
    tailscale_localapi: false,
};

/// Read `<app_data>/net/flags.json`. Returns the flags and, when the file exists but could not be
/// used as written, a warning in plain words (everything is then rolled back, [`ROLLED_BACK`]).
pub(crate) fn load_flags(app_data: &Path) -> (NetFlags, Option<String>) {
    let path = app_data.join(FLAGS_DIR).join(FLAGS_FILE);
    let unusable = |why: String| {
        (
            ROLLED_BACK,
            Some(format!(
                "{FLAGS_DIR}/{FLAGS_FILE} {why}; using the older paths (LocalAPI off)"
            )),
        )
    };
    // Only a regular file is opened (a named pipe at this path would block the open).
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return unusable("is not a regular file".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (NetFlags::default(), None),
        Err(e) => return unusable(format!("could not be read ({})", e.kind())),
    }
    let mut buf = Vec::new();
    let read = std::fs::File::open(&path)
        .and_then(|f| f.take(MAX_FLAGS_BYTES as u64 + 1).read_to_end(&mut buf));
    if let Err(e) = read {
        return unusable(format!("could not be read ({})", e.kind()));
    }
    if buf.len() > MAX_FLAGS_BYTES {
        return unusable(format!("is larger than {MAX_FLAGS_BYTES} bytes"));
    }
    parse_flags(&buf)
}

/// Parse the flags file's bytes (see the module docs for the format). A UTF-8 byte order mark
/// (Windows Notepad) is skipped.
pub(crate) fn parse_flags(bytes: &[u8]) -> (NetFlags, Option<String>) {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let obj = match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => {
            return (
                ROLLED_BACK,
                Some(format!(
                    "{FLAGS_DIR}/{FLAGS_FILE} is not a JSON object like {{\"{LOCALAPI_FLAG}\": false}}; \
                     using the older paths (LocalAPI off)"
                )),
            )
        }
    };
    // The flat dotted key, or the same path written as nested objects.
    let nested = obj
        .get("net")
        .and_then(|v| v.get("tailscale"))
        .and_then(|v| v.get("localapi"));
    let mut flags = NetFlags::default();
    let mut warn = None;
    match obj.get(LOCALAPI_FLAG).or(nested) {
        None => {}
        Some(serde_json::Value::Bool(b)) => flags.tailscale_localapi = *b,
        Some(_) => {
            flags.tailscale_localapi = false;
            warn = Some(format!(
                "{FLAGS_DIR}/{FLAGS_FILE}: {LOCALAPI_FLAG} must be true or false; turning the LocalAPI off"
            ))
        }
    }
    (flags, warn)
}

#[cfg(test)]
mod tests {
    include!("flags_tests.rs");
}
