//! The compiled provider registry (L6-WP05). Public client ids only: an OAuth client id is not a
//! secret (it is in every authorize URL), so it is safe to embed, like `social.rs`'s Discord and
//! X ids. No client secret appears in this file or anywhere in a build.

use super::{ClientMode, ProviderSetup};
use crate::connections::Service;

/// Citrate Core's GitHub OAuth App (owner decision 2026-11-27: an OAuth App, not a GitHub App).
/// Public; its secret lives only in the relay deployment (`GITHUB_CLIENT_SECRET`).
pub const GITHUB_CLIENT_ID: &str = "Ov23liUgI4U92ZzDXwnt";

/// Citrate Core's Notion public integration (lead, 2026-11-28; relay `notion` row configured
/// 2026-11-28T06:55Z). Public; its secret lives only in the relay deployment.
pub const NOTION_CLIENT_ID: &str = "425d872b-594c-8185-b5e8-0037d5c70dc3";

/// Citrate Core's Google Desktop client ("Citrate Core Desktop", docs/CONNECTIONS_RUNBOOK.md
/// section 2.2; `identity.oauth-relay/GOOGLE_CLIENT_ID`). Public; its secret lives only in the
/// relay deployment (relay row `google`, citrate-identity #99, deployed 2026-12-12). Not the
/// identity authority's own `CITRATE_AA_GOOGLE_*` sign-in client.
pub const GOOGLE_CLIENT_ID: &str =
    "939827228833-3rjlmtm2ug6vhmh506llcb2khnmichim.apps.googleusercontent.com";

const HF_NOT_REGISTERED: &str = "no Hugging Face OAuth app is registered for release builds, \
     and the Citrate relay has no Hugging Face row yet (docs/CONNECTIONS_RUNBOOK.md section 2)";

/// The registry row for one service.
pub(crate) fn setup_for(service: Service) -> ProviderSetup {
    match service {
        Service::GitHub => ProviderSetup {
            provider: "github",
            mode: ClientMode::Relay,
            client_id: Some(GITHUB_CLIENT_ID),
            configured: true,
            reason: None,
        },
        Service::Notion => ProviderSetup {
            provider: "notion",
            mode: ClientMode::Relay,
            client_id: Some(NOTION_CLIENT_ID),
            configured: true,
            reason: None,
        },
        Service::GoogleDrive | Service::GoogleSheets | Service::GoogleCalendar => ProviderSetup {
            provider: "google",
            mode: ClientMode::Relay,
            client_id: Some(GOOGLE_CLIENT_ID),
            configured: true,
            reason: None,
        },
        Service::HuggingFace => ProviderSetup {
            provider: "huggingface",
            mode: ClientMode::Relay,
            client_id: None,
            configured: false,
            reason: Some(HF_NOT_REGISTERED),
        },
    }
}

/// The registry row for a service id (`github`, `gdrive`, `notion`, `hf`, `gsheets`, `gcal`).
/// Never reads a credential file or the environment (frozen, lanes/L6 section 3.2).
pub fn provider_setup(provider: &str) -> Option<ProviderSetup> {
    Service::from_id(provider).map(setup_for)
}
