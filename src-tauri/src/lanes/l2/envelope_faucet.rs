//! L2-WP17: faucet gas inside the HIC-2 envelope (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP17).
//!
//! An envelope whose confirmed terms say `faucet: true` turns the faucet budget on as part of the
//! member's one HIC-1 confirmation, so the member does not also visit Settings > Budgets: one
//! decision, two records (`faucet.budget_granted` from [`crate::faucet::grant`], then
//! `hic.envelope_granted`). Revoking that envelope turns the faucet budget off with it.
//!
//! Every faucet rule stays where it is: the agent's `faucet_request` still runs
//! [`crate::faucet::request`] (own wallet only, a READY gate for the init code, balance short,
//! one drip per 24 h, no retry loop), and the engine still allows `FaucetRequest` inside an
//! envelope only when its `faucet` switch is on and the window has a request left
//! (`Envelope::covers`).
//!
//! Order: the faucet budget first, then the envelope. If the envelope is then not granted, the
//! faucet is put back: off if this call turned it on, untouched if the member had already turned
//! it on in Settings for this wallet. A budget already on for the wallet is never granted twice.
//! A budget left for a different (older) wallet is replaced by the grant and, if the envelope then
//! fails, ends off rather than restored: the faucet refuses it anyway (`Gate::WalletChanged`).
//!
//! Status: implemented and unit-tested; the HIC-2 setup and envelope IPC (L2-WP05 wiring) call
//! these instead of `EnvelopeStore::grant` / `revoke` when they land. The faucet ADR's open
//! O-1..O-4 (drip size, window, CAPTCHA path, operations key; lane Q-8) are the faucet's own
//! terms and do not change here. Rule 3: nothing here signs or holds a key.
#![cfg_attr(not(test), allow(dead_code))]

use crate::faucet::{self, DecisionSink, FaucetStore};
use crate::lanes::l2::hic::envelope::{EnvelopeTerms, GrantedRoot};
use crate::lanes::l2::hic::envelope_store::{EnvelopeStore, StoredEnvelope};
use crate::lanes::l2::hic::store::ChangeRecorder;

/// The faucet book, its decision records and the member's own wallet (from custody, never from
/// the agent).
pub(crate) struct FaucetLink<'a> {
    pub store: &'a FaucetStore,
    pub decisions: &'a dyn DecisionSink,
    pub wallet: &'a str,
}

/// Grant an envelope on terms the member confirmed; with `terms.faucet`, the same confirmation
/// turns the faucet budget on for `faucet.wallet` (once).
#[allow(clippy::too_many_arguments)]
pub(crate) fn grant_envelope(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    session: Option<&str>,
    grants: &[GrantedRoot],
    model_daily_cap_micros: u64,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
    faucet: Option<FaucetLink<'_>>,
) -> Result<StoredEnvelope, String> {
    let mut turned_on = None;
    if terms.faucet {
        let link = faucet.as_ref().ok_or(
            "an envelope with the faucet needs the member's own wallet, which is not available",
        )?;
        let wallet = faucet::normalize_address(link.wallet)?;
        let already = link
            .store
            .load()?
            .budget
            .is_some_and(|b| b.wallet == wallet);
        if !already {
            faucet::grant(link.store, link.decisions, &wallet, now_ms)?;
            turned_on = Some(link);
        }
    }
    match envelopes.grant(terms, session, grants, model_daily_cap_micros, now_ms, rec) {
        Ok(e) => Ok(e),
        Err(e) => {
            let Some(link) = turned_on else {
                return Err(e);
            };
            Err(match faucet::revoke(link.store, link.decisions) {
                Ok(()) => e,
                Err(u) => format!("{e}; the faucet budget it turned on was revoked ({u})"),
            })
        }
    }
}

/// Revoke an envelope at once; if its terms had the faucet, the faucet budget goes with it.
/// Neither is ever refused for a record (they only add control): a record error comes back.
pub(crate) fn revoke_envelope(
    envelopes: &EnvelopeStore,
    envelope_id: &str,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
    faucet: Option<FaucetLink<'_>>,
) -> Result<(Vec<StoredEnvelope>, Option<String>), String> {
    let had_faucet = envelopes
        .list(now_ms)
        .map(|l| l.iter().any(|e| e.id == envelope_id && e.faucet))
        .unwrap_or(false);
    let (left, mut note) = envelopes.revoke(envelope_id, now_ms, rec)?;
    if had_faucet {
        if let Some(link) = faucet {
            if let Err(e) = faucet::revoke(link.store, link.decisions) {
                note = Some(match note {
                    Some(n) => format!("{n}; {e}"),
                    None => e,
                });
            }
        }
    }
    Ok((left, note))
}
