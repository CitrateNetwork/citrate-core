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
//! the proven path, and the log says why.
//!
//! An unknown or misspelled key (`"net.tailscale.localAPI"`), or a file that sets no flag (`{}`),
//! changes nothing (L7-WP06b, lead decision 2026-11-29: the LocalAPI stays on unless the key
//! [`LOCALAPI_FLAG`] is `false`), but is named in a warning, so a typo that turned nothing off
//! shows in the log.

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
/// Most unknown keys named in one warning (the rest are counted).
const MAX_NAMED_KEYS: usize = 8;
/// Longest unknown key named in a warning, in characters (longer ones are cut).
const MAX_KEY_CHARS: usize = 64;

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
/// used as written, a warning in plain words: an unusable file rolls everything back
/// ([`ROLLED_BACK`]); an unknown key or a file that sets no flag changes nothing.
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
    let found = obj.get(LOCALAPI_FLAG).or(nested);
    match found {
        None => {}
        Some(serde_json::Value::Bool(b)) => flags.tailscale_localapi = *b,
        Some(_) => {
            flags.tailscale_localapi = false;
            warn = Some(format!(
                "{FLAGS_DIR}/{FLAGS_FILE}: {LOCALAPI_FLAG} must be true or false; turning the LocalAPI off"
            ))
        }
    }
    // An unknown key, or a file that sets no flag at all (`{}`, `{"net": {}}`), changes nothing
    // but is reported: whoever wrote it meant to change something.
    let unknown = unknown_keys(&obj);
    let extra = if !unknown.is_empty() {
        Some(unknown_warning(&unknown))
    } else if found.is_none() {
        Some(format!(
            "{FLAGS_DIR}/{FLAGS_FILE} sets no flag, so it changes nothing (the flag is \
             {LOCALAPI_FLAG})"
        ))
    } else {
        None
    };
    let warn = match (warn, extra) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    };
    (flags, warn)
}

/// The keys of the flags object that are not a known flag, as dotted paths (`net.warp` for
/// `{"net": {"warp": 1}}`). A nested section that is not an object is named too: it holds no flag.
fn unknown_keys(obj: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in obj {
        if k == LOCALAPI_FLAG {
            continue;
        }
        if k != "net" {
            out.push(k.clone());
            continue;
        }
        let Some(net) = v.as_object() else {
            out.push("net".into());
            continue;
        };
        for (k, v) in net {
            if k != "tailscale" {
                out.push(format!("net.{k}"));
                continue;
            }
            let Some(ts) = v.as_object() else {
                out.push("net.tailscale".into());
                continue;
            };
            out.extend(
                ts.keys()
                    .filter(|k| *k != "localapi")
                    .map(|k| format!("net.tailscale.{k}")),
            );
        }
    }
    out
}

/// The warning naming unknown keys: at most [`MAX_NAMED_KEYS`], each quoted (control characters
/// escaped) and cut to [`MAX_KEY_CHARS`], so a large hand-written file cannot flood the log.
fn unknown_warning(keys: &[String]) -> String {
    let named: Vec<String> = keys
        .iter()
        .take(MAX_NAMED_KEYS)
        .map(|k| {
            let cut: String = k.chars().take(MAX_KEY_CHARS).collect();
            if cut.len() < k.len() {
                format!("{cut:?}...")
            } else {
                format!("{cut:?}")
            }
        })
        .collect();
    let more = keys.len().saturating_sub(MAX_NAMED_KEYS);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!(
        "{FLAGS_DIR}/{FLAGS_FILE}: unknown key{} {}{more} ignored, nothing changed for {} (the \
         flag is {LOCALAPI_FLAG})",
        if keys.len() == 1 { "" } else { "s" },
        named.join(", "),
        if keys.len() == 1 { "it" } else { "them" },
    )
}

#[cfg(test)]
mod tests {
    include!("flags_tests.rs");
}
