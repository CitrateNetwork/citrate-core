//! L7-WP08 part f (L7 section 3.2 `LinkChecklist`, WP08 step 4): the one next step to link a
//! second machine, for L3's "Link a machine" checklist card (E4.5). Pure: the caller reads the
//! sources.
//!
//! Data source (Rule 7): the member's link choice (`<app data>/net/link.json`, `net_choose_link`,
//! L7-WP08a), the Tailscale state (`fleet_tailscale::detect_tailscale_via`: LocalAPI, else the
//! CLI, read-only), whether WARP is up on this machine (`net_status.warp.present`, L7-WP17) and
//! "Your machines" (`net_machines`, L7-WP08c).
//!
//! Until `net_choose_link` (#1164) is on main, `net_status.link` is the best private link this
//! machine has (L7 section 3.2, amended 2026-11-29); after it, the member's choice.
//!
//! The text says what to do next in plain words and claims nothing about how the link is
//! protected (that is `LinkSecurityBadge`'s job, from `LinkSecurity`).

use serde::Serialize;

use super::link_security::LinkKind;
use super::machines::{MachineView, Standing};
use crate::fleet_tailscale::TsState;

/// Where the member is (the TS `LinkChecklist.step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ChecklistStep {
    ChooseLink,
    InstallTailscale,
    SignIn,
    Pair,
    Link,
    Done,
}

/// The TS `LinkChecklist` (src/bridge/lanes/l7.ts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkChecklist {
    pub done: bool,
    pub step: ChecklistStep,
    pub text: String,
}

fn at(step: ChecklistStep, text: &str) -> LinkChecklist {
    LinkChecklist {
        done: step == ChecklistStep::Done,
        step,
        text: text.to_string(),
    }
}

/// The text for a Tailscale state that is not yet usable, or `None` when it is running.
fn tailscale_step(ts: TsState) -> Option<LinkChecklist> {
    let (step, text) = match ts {
        TsState::Running => return None,
        TsState::NotInstalled => (
            ChecklistStep::InstallTailscale,
            "Install Tailscale on this machine.",
        ),
        TsState::NotRunning => (ChecklistStep::SignIn, "Start Tailscale on this machine."),
        TsState::NeedsLogin => (
            ChecklistStep::SignIn,
            "Sign in to Tailscale on this machine.",
        ),
        TsState::Stopped => (ChecklistStep::SignIn, "Turn Tailscale on."),
        TsState::Starting => (
            ChecklistStep::SignIn,
            "Tailscale is starting. Check again in a moment.",
        ),
        TsState::Unknown => (
            ChecklistStep::SignIn,
            "Tailscale did not answer. Open it, then check again.",
        ),
    };
    Some(at(step, text))
}

/// The next step. `chosen` is the member's link choice (`None` before one is made).
pub(crate) fn link_checklist(
    chosen: Option<LinkKind>,
    ts: TsState,
    warp_present: bool,
    machines: &[MachineView],
) -> LinkChecklist {
    match chosen {
        None | Some(LinkKind::None) => {
            return at(
                ChecklistStep::ChooseLink,
                "Choose how your machines reach each other.",
            )
        }
        Some(LinkKind::TailnetManaged) => {
            return at(
                ChecklistStep::ChooseLink,
                "The Citrate-managed network is not available. Choose your own Tailscale, \
                 Cloudflare WARP or the same local network.",
            )
        }
        Some(LinkKind::TailnetOwn) => {
            if let Some(s) = tailscale_step(ts) {
                return s;
            }
        }
        Some(LinkKind::Warp) if !warp_present => {
            return at(
                ChecklistStep::SignIn,
                "Turn on Cloudflare WARP on this machine.",
            )
        }
        Some(LinkKind::Warp) | Some(LinkKind::Lan) => {}
    }
    let others: Vec<&MachineView> = machines
        .iter()
        .filter(|m| !m.this_machine && m.linked != Standing::Revoked)
        .collect();
    if others.is_empty() {
        return at(
            ChecklistStep::Pair,
            "Make a pairing link here and open it on your other machine.",
        );
    }
    if !others.iter().any(|m| m.linked == Standing::LinkedUnderYou) {
        return at(
            ChecklistStep::Link,
            "Paired. Now link that machine under you, from Citrate Core on that machine.",
        );
    }
    at(ChecklistStep::Done, "Your machines are linked under you.")
}

/// **Command: net_link_checklist** (L7 section 3.1). The one next step to link a second machine,
/// for L3's "Link a machine" card. Read-only.
/// Data source: `net_status` (the link, the Tailscale state, whether WARP is up) and
/// `net_machines` (`fleet.json`, `device-links.json`, the Tailscale report, the mesh switch).
#[tauri::command]
pub async fn net_link_checklist(app: tauri::AppHandle) -> Result<LinkChecklist, String> {
    use tauri::Manager;
    crate::blocking::off_main(move || {
        let dir = app.path().app_data_dir().ok();
        let s = super::status::read_now(dir.as_deref());
        let machines = super::machines::machines_now(&app)?;
        Ok(link_checklist(
            Some(s.link),
            s.tailscale.state,
            s.warp.present,
            &machines,
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("checklist_tests.rs");
}
