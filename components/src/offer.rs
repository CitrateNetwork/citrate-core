//! L2-WP19: the "Install the contract toolchain" offer (lanes/L2_HIC_SANDBOX_DEPLOY.md WP19).
//!
//! On first use of the devnet or the deploy gate, the app offers to install the tools from the
//! signed component store in one step, with the download size shown. The offer is made only when
//! the component key is set (owner key ceremony, L2-WP18) and every tool the step needs is
//! measured for this platform in `toolchain-bundle.json`. Anything less is `Unavailable` with the
//! reasons, and the app falls back to its install guidance (`src/agent/toolchainGuidance.ts`).
//! There is never a partial offer.
//!
//! Until the key ceremony every answer is `Unavailable` (honest: "not installable yet"). Rule 3:
//! nothing here holds a key or signs.

use serde::Serialize;

use crate::bundle::{ArtifactStatus, Bundle};
use crate::platform::Platform;

/// What the local devnet needs: the compiler and Foundry (forge builds, anvil runs the devnet).
pub const DEVNET_TOOLS: &[&str] = &["solc", "foundry"];
/// What the deploy gate needs on top: slither (in its Python), aderyn and medusa.
pub const GATE_TOOLS: &[&str] = &["solc", "foundry", "python", "slither", "aderyn", "medusa"];
/// Where an offered install comes from, as the member reads it.
pub const SOURCE: &str =
    "the Citrate component store (each download signed with the component key)";

/// One tool in an offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferItem {
    pub name: String,
    pub version: String,
    /// The measured download size for this platform.
    pub size_bytes: u64,
}

/// The answer for one step (devnet or gate) on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InstallOffer {
    /// One step installs every tool listed.
    #[serde(rename_all = "camelCase")]
    Offer {
        items: Vec<OfferItem>,
        total_bytes: u64,
        source: String,
    },
    /// Not installable here; the app shows its guidance instead.
    Unavailable { reasons: Vec<String> },
}

fn status_name(s: ArtifactStatus) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

/// The offer for `wanted` tools on `platform`.
pub fn install_offer(
    bundle: &Bundle,
    platform: Option<Platform>,
    key_configured: bool,
    wanted: &[&str],
) -> InstallOffer {
    let mut reasons = Vec::new();
    if !key_configured {
        reasons.push(
            "the component key is not set yet (owner key ceremony), so nothing installs".into(),
        );
    }
    let Some(platform) = platform else {
        reasons.push("the component store has no builds for this platform".into());
        return InstallOffer::Unavailable { reasons };
    };
    let p = platform.as_str();
    let mut items = Vec::new();
    for name in wanted {
        let Some(tool) = bundle.tools.iter().find(|t| t.name == *name) else {
            reasons.push(format!("{name} is not in the toolchain bundle"));
            continue;
        };
        match tool.artifacts.get(p) {
            Some(a) if a.status == ArtifactStatus::Measured => match a.size {
                Some(size) => items.push(OfferItem {
                    name: tool.name.clone(),
                    version: tool.version.clone(),
                    size_bytes: size,
                }),
                None => reasons.push(format!(
                    "{name} {} has no measured size for {p}",
                    tool.version
                )),
            },
            Some(a) => reasons.push(format!(
                "{name} {} is not available for {p} yet ({})",
                tool.version,
                status_name(a.status)
            )),
            None => reasons.push(format!("{name} {} has no entry for {p}", tool.version)),
        }
    }
    if !reasons.is_empty() {
        return InstallOffer::Unavailable { reasons };
    }
    InstallOffer::Offer {
        total_bytes: items.iter().map(|i| i.size_bytes).sum(),
        items,
        source: SOURCE.to_string(),
    }
}
