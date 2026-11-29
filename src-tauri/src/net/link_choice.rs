//! L7-WP08 part a (AR-E9.1, F-21): the member's link choice, `<app data>/net/link.json`.
//!
//! Data source (Rule 7): that one file, written only by `net_choose_link`. It holds which private
//! link the member picked in "Connect my machines" (`{"v": 1, "link": "tailnet-own"}`). Choosing
//! changes nothing else: no Tailscale or WARP command runs, nothing binds or dials; `net_status`
//! reports the choice as `link` and says plainly when the chosen link is not up on this machine.
//!
//! The Citrate-managed tailnet (E9.2) needs an owner review of what Citrate would hold before it
//! exists ([`MANAGED_TAILNET_ACCEPTED`]), so it can neither be saved nor read back. A missing,
//! unreadable, oversized or unknown file is no choice (`net_status` then reports the best link it
//! finds), never an error the member has to fix.

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::link_security::LinkKind;

/// Owner acceptance of the Citrate-managed tailnet (L7-WP19). `false` until that record exists;
/// a test refuses `true` without [`MANAGED_TAILNET_RECORD`] committed.
pub(crate) const MANAGED_TAILNET_ACCEPTED: bool = false;
/// The owner's acceptance record `true` needs, repo-relative (beside the CL-S4 record).
pub(crate) const MANAGED_TAILNET_RECORD: &str = "release/signoffs/L7-WP19.json";
/// The choice file inside `<app data>/net/`.
pub(crate) const CHOICE_FILE: &str = "link.json";
/// Largest choice file read (it is a few bytes long).
pub(crate) const MAX_CHOICE_BYTES: usize = 4 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct ChoiceFile {
    v: u8,
    link: LinkKind,
}

fn path_in(app_data: &Path) -> std::path::PathBuf {
    app_data.join(super::flags::FLAGS_DIR).join(CHOICE_FILE)
}

fn choosable(k: LinkKind) -> bool {
    match k {
        LinkKind::TailnetOwn | LinkKind::Warp | LinkKind::Lan => true,
        LinkKind::TailnetManaged => MANAGED_TAILNET_ACCEPTED,
        LinkKind::None => false,
    }
}

/// The member's choice, or `None` when there is none (or the file is not understood).
pub(crate) fn load_choice(app_data: &Path) -> Option<LinkKind> {
    let p = path_in(app_data);
    if !std::fs::metadata(&p).ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    std::fs::File::open(&p)
        .ok()?
        .take(MAX_CHOICE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_CHOICE_BYTES {
        return None;
    }
    let f: ChoiceFile = serde_json::from_slice(&buf).ok()?;
    (f.v == 1 && choosable(f.link)).then_some(f.link)
}

/// Save the member's choice; `LinkKind::None` clears it. Refuses a link that cannot be chosen.
pub(crate) fn save_choice(app_data: &Path, link: LinkKind) -> Result<(), String> {
    let p = path_in(app_data);
    if link == LinkKind::None {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("clearing the link choice: {}", e.kind())),
        };
    }
    if !choosable(link) {
        return Err(
            "The Citrate-managed network is not available. It needs an owner review of what \
             Citrate would hold."
                .to_string(),
        );
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("saving the link choice: {}", e.kind()))?;
    }
    let bytes = serde_json::to_vec(&ChoiceFile { v: 1, link }).map_err(|e| e.to_string())?;
    crate::atomic_file::replace(&p, &bytes)
        .map_err(|e| format!("saving the link choice: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    include!("link_choice_tests.rs");
}
