---
created: 2026-12-13
branch: feat/v60-l0-wp09w-beta-single-signer
author: Larry Klosowski
status: accepted (temporary; reverted by the federation audit)
planset: 2026-11-07-v060 (L0-WP09 sign-off table); ACP-061 sprint (citrate-federation#862)
---

# ADR 2026-12-13: one person may sign both sign-off roles for the beta, until the audit

## Context

`src-tauri/src/signoff.rs` (L0-WP09, #838) gates every flag whose `release/flags.json` row says
`"signoff": "required"`. A flag may be `true` only with a record whose owner and security-lead
EIP-191 signatures recover to the two keys in `release/signoffs/signers.json`. The two roles
had to be different people: different registered keys and different GitHub handles.

Citrate Core 0.6.1 ships `ACP_CHAT` (core#1710) and `HERMES_NODE_WRITE_TOOLS` (core#1711) as a
beta. Both rows need a sign-off. No security lead other than the owner is named today, and the
owner also acts as the security lead for write tools. Under the old rule neither flag could go on.

## Decision

Owner decision, 2026-12-12, relayed by the ACP-061 lead: **relax the two-person sign-off for the
beta. One person may sign both the owner and the security-lead roles until the audit.**

- A record may carry `"beta_single_signer": true`. Only then may both roles have the same
  registered key and/or the same GitHub handle.
- **Only for the allowlisted sign-offs** (owner decision 2026-12-13, on #1735):
  `signoff::BETA_SINGLE_SIGNER_IDS` = `ACP_CHAT`, `HERMES_NODE_WRITE_TOOLS`. Every other sign-off
  (TRANSPORT_SIGNED_OFF, PQC_CLAIMS_ALLOWED, the mesh sign-off CL-S4, and any later one) keeps the
  two-person rule even when its record carries the field.
- Without that field, or with it `false`, the old rule holds unchanged: different keys and
  different people.
- The exception never removes a signature. The record still needs exactly one signature per role,
  each over its own role's message (`role: owner` / `role: security-lead`), each recovering to the
  key registered for that role. It does not change the packet pinning (rev and sha256).
- The verifier logs every record that uses the exception (one signer for both roles), naming the
  sign-off id and the signer's handle. The record field itself is a permanent, reviewable mark in
  the repository.

Tests: `flags_tests::one_person_may_sign_both_roles_only_in_a_beta_single_signer_record` covers
both paths, and `flags_tests::the_beta_single_signer_exception_applies_only_to_the_allowlisted_sign_offs`
covers the allowlist (both allowed ids accept one signer; TRANSPORT_SIGNED_OFF,
PQC_CLAIMS_ALLOWED, CL-S4 and an unlisted id refuse the same record). It checks refusal without the field (same handle; same key with different handles),
acceptance with it (same key and handle; same key only; two people), and that the exception
neither accepts a reused signature, a missing signature nor an unregistered key. It also checks
the logged notice.

## Consequences

- During the beta, one compromised or mistaken signer can turn on a `required` flag alone. That is
  the risk the owner accepted for 0.6.1. The member-side guards (HIC cards, approval ceremonies,
  the ACP mode lock) are unchanged by this decision.
- **The audit reverts this.** The revert removes `Record::beta_single_signer`, `BETA_SINGLE_SIGNER_IDS` and their checks
  in `signoff.rs`, and this ADR is then superseded. Any record still carrying the field
  fails to parse (`deny_unknown_fields`), so each beta sign-off must be re-signed by two people
  before its flag can stay on.
- `signers.json` may register the same address for both roles while the exception is in use. The
  audit's revert requires two different addresses again.
