//! L2-WP17: faucet gas inside the HIC-2 envelope (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP17).
//!
//! An envelope whose confirmed terms say `faucet: true` turns the faucet budget on as part of the
//! member's one HIC-1 confirmation, so the member does not also visit Settings > Budgets: one
//! decision, two records (`faucet.budget_granted` from [`crate::faucet::grant_until`], then
//! `hic.envelope_granted`).
//!
//! Lifetime: a budget an envelope turned on carries the envelope's end (`FaucetBudget::until_ms`),
//! and the faucet gate is off from then on, whether or not anything revokes it. Revoking the
//! envelope turns that budget off at once. Revoking only adds control, so when the envelope store
//! cannot be read the faucet budget is turned off anyway (fail closed), whichever grant it came
//! from. A budget the member turned on in Settings has no end and is the member's own decision:
//! an envelope neither grants it twice nor ends it. Any revoked envelope that had the faucet
//! ends an envelope-bound budget, even when another envelope with the faucet is still live (the
//! safe direction; the member confirms the faucet again with the next envelope). A later
//! envelope does not extend a live envelope-bound budget: it ends at the first envelope's end.
//!
//! Every faucet rule stays where it is: the agent's `faucet_request` still runs
//! [`crate::faucet::request`] (own wallet only, a READY gate for the init code, balance short,
//! one drip per 24 h, no retry loop), and the engine still allows `FaucetRequest` inside an
//! envelope only when its `faucet` switch is on and the window has a request left
//! (`Envelope::covers`).
//!
//! Order: the faucet budget first, then the envelope. If the envelope is then not granted, the
//! faucet is put back: off if this call turned it on, untouched if it was already on for this
//! wallet (the member's Settings grant, or a live one from an earlier envelope). A budget whose
//! envelope has ended counts as off and is granted again. A budget left for a different (older)
//! wallet is replaced by the grant and, if the envelope then fails, ends off rather than
//! restored: the faucet refuses it anyway (`Gate::WalletChanged`).
//!
//! Status: implemented and unit-tested; the HIC-2 setup and envelope IPC (L2-WP05 wiring) call
//! these instead of `EnvelopeStore::grant` / `revoke` when they land. The faucet ADR's open
//! O-1..O-4 (drip size, window, CAPTCHA path, operations key; lane Q-8) are the faucet's own
//! terms and do not change here. Rule 3: nothing here signs or holds a key.
#![cfg_attr(not(test), allow(dead_code))]

use crate::faucet::{self, DecisionSink, FaucetStore};
use crate::lanes::l2::hic::envelope::{EnvelopeTerms, GrantedRoot, TaintRule};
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
    grant_envelope_with_taint(
        envelopes,
        terms,
        TaintRule::Strict,
        session,
        grants,
        model_daily_cap_micros,
        now_ms,
        rec,
        faucet,
    )
}

/// [`grant_envelope`] with the untrusted-content rule Core's mode code compiled (#1889).
#[allow(clippy::too_many_arguments)]
pub(crate) fn grant_envelope_with_taint(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    taint: TaintRule,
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
            .is_some_and(|b| b.wallet == wallet && faucet::budget_live(&b, now_ms));
        if !already {
            faucet::grant_until(
                link.store,
                link.decisions,
                &wallet,
                now_ms,
                terms.expires_at_ms,
            )?;
            turned_on = Some(link);
        }
    }
    let id = crate::lanes::l2::hic::envelope_store::new_envelope_id();
    match envelopes.grant_with_taint(
        &id,
        terms,
        taint,
        session,
        grants,
        model_daily_cap_micros,
        now_ms,
        rec,
    ) {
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

/// Revoke an envelope at once; a faucet budget it turned on goes with it. Neither is ever
/// refused for a record (they only add control): a record error comes back as the note.
///
/// The faucet budget is turned off when the envelope (looked up among every envelope still on
/// file, expired ones too) had the faucet and the budget is envelope-bound; when the budget is
/// envelope-bound and has already ended; and, failing closed, when the envelope store cannot be
/// read. If the envelope itself cannot be revoked, the faucet is still turned off first and the
/// error comes back.
pub(crate) fn revoke_envelope(
    envelopes: &EnvelopeStore,
    envelope_id: &str,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
    faucet: Option<FaucetLink<'_>>,
) -> Result<(Vec<StoredEnvelope>, Option<String>), String> {
    // `list(0)` keeps every committed envelope still in the file, including expired ones.
    let had_faucet = envelopes
        .list(0)
        .map(|l| l.iter().any(|e| e.id == envelope_id && e.faucet))
        .ok();
    let off = faucet.as_ref().map(|link| match had_faucet {
        None => true,
        Some(had) => match link.store.load() {
            Err(_) => true,
            Ok(book) => book
                .budget
                .is_some_and(|b| b.until_ms.is_some() && (had || !faucet::budget_live(&b, now_ms))),
        },
    });
    let faucet_note = match (faucet, off) {
        (Some(link), Some(true)) => Some(faucet::revoke(link.store, link.decisions)),
        _ => None,
    };
    let (left, mut note) = match envelopes.revoke(envelope_id, now_ms, rec) {
        Ok(r) => r,
        Err(e) => {
            return Err(match faucet_note {
                Some(Ok(())) => format!("{e}; the faucet budget was turned off"),
                Some(Err(u)) => format!("{e}; the faucet budget could not be turned off ({u})"),
                None => e,
            })
        }
    };
    if let Some(Err(e)) = faucet_note {
        note = Some(match note {
            Some(n) => format!("{n}; {e}"),
            None => e,
        });
    }
    Ok((left, note))
}
