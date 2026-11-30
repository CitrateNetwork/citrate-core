//! A round's published terms, checked against their pin before Train together links them
//! (L8-WP11a follow-up; the public-round runbook, citrate-compute-pool `deploy/coordinator`,
//! stage 2: "Core then shows the terms link, after checking the document against its hash").
//!
//! **Data sources** (Rule 7): the round's `terms` in the verified catalogue (`fl_catalog`: an
//! `https` URL checked with `url::Url`, and a SHA-256 pin), and the document itself over HTTPS, no
//! redirects, a short timeout, capped at [`MAX_TERMS_BYTES`] + 1 bytes.
//!
//! **States** ([`TermsCheck`]): not published (no `terms` on the round), the document matches its
//! pin (the only state in which the view links it), it does not match, or it could not be read.
//! A mismatch or an unread document is never linked. Nothing here reads or writes a payout, a
//! wallet or a key; the terms state is not the payouts gate (`fl_payouts_status`).

use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::lanes::l8::fl_catalog::RoundTerms;

/// The largest terms document read.
pub const MAX_TERMS_BYTES: usize = 4 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// What Train together may show for a round's terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TermsCheck {
    NotPublished,
    #[serde(rename_all = "camelCase")]
    Matches {
        url: String,
        sha256: String,
    },
    #[serde(rename_all = "camelCase")]
    Mismatch {
        url: String,
        expected: String,
        got: String,
    },
    #[serde(rename_all = "camelCase")]
    Unreadable {
        url: String,
        reason: String,
    },
}

/// The one HTTP read. A trait so the decision is testable without a network.
pub trait TermsHttp {
    /// `GET url`, the body of a 2xx reply, at most `MAX_TERMS_BYTES + 1` bytes.
    fn get_terms(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// Production client: blocking ureq, https only, no redirects, a short timeout, a capped body.
pub struct UreqTermsHttp;

impl TermsHttp for UreqTermsHttp {
    fn get_terms(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut resp = ureq::get(url)
            .config()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(FETCH_TIMEOUT))
            .build()
            .call()
            .map_err(|e| format!("could not reach the terms document ({e})"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "the terms document answered HTTP {}",
                resp.status().as_u16()
            ));
        }
        resp.body_mut()
            .with_config()
            .limit(MAX_TERMS_BYTES as u64 + 1)
            .read_to_vec()
            .map_err(|e| format!("could not read the terms document ({e})"))
    }
}

fn norm_hash(h: &str) -> String {
    let t = h.trim().to_ascii_lowercase();
    t.strip_prefix("0x").map(str::to_string).unwrap_or(t)
}

/// Check `terms` against its pin.
pub fn check_terms(terms: Option<&RoundTerms>, http: &dyn TermsHttp) -> TermsCheck {
    let Some(t) = terms else {
        return TermsCheck::NotPublished;
    };
    let url = t.url.clone();
    let pin = norm_hash(&t.sha256);
    if pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
        return TermsCheck::Unreadable {
            url,
            reason: "the round's terms pin is not a SHA-256".into(),
        };
    }
    if !url.starts_with("https://") {
        return TermsCheck::Unreadable {
            url,
            reason: "the terms document is not on an https address".into(),
        };
    }
    let body = match http.get_terms(&url) {
        Ok(b) => b,
        Err(reason) => return TermsCheck::Unreadable { url, reason },
    };
    if body.len() > MAX_TERMS_BYTES {
        return TermsCheck::Unreadable {
            url,
            reason: format!(
                "the terms document is larger than {} MiB",
                MAX_TERMS_BYTES / (1024 * 1024)
            ),
        };
    }
    let got = hex::encode(Sha256::digest(&body));
    if got == pin {
        TermsCheck::Matches {
            url,
            sha256: format!("0x{pin}"),
        }
    } else {
        TermsCheck::Mismatch {
            url,
            expected: format!("0x{pin}"),
            got: format!("0x{got}"),
        }
    }
}

/// **fl_together_terms**: whether round `round_id`'s published terms match their pin. Data
/// source: a fresh read of the network coordinator's signed round list (`fl_together`), then the
/// terms document over HTTPS.
#[tauri::command]
pub async fn fl_together_terms(
    app: tauri::AppHandle,
    round_id: String,
) -> Result<TermsCheck, String> {
    let rounds = crate::lanes::l8::fl_together::fl_together_rounds(app).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let crate::lanes::l8::fl_together::TogetherRounds::Listed { rounds, .. } = rounds else {
            return Err("this network's round list could not be read and checked".to_string());
        };
        let e = rounds
            .iter()
            .find(|e| e.round_id.eq_ignore_ascii_case(round_id.trim()))
            .ok_or_else(|| "that round is not in this network's round list".to_string())?;
        Ok(check_terms(e.terms.as_ref(), &UreqTermsHttp))
    })
    .await
    .map_err(|_| "the terms check stopped unexpectedly".to_string())?
}

#[cfg(test)]
mod tests {
    include!("fl_together_terms_tests.rs");
}
