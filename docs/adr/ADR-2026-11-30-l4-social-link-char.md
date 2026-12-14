---
created: 2026-11-30
branch: feat/v60-l4-wp08b-linked-handles
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L4_CONVERSATIONS.md L4-WP08, AR-E5.3, D12)
---

# ADR 2026-11-30: social face characterization replaced by the link-aware checks

## Context

Suite L4-CH-3 (`src-tauri/src/lanes/l4/characterization/social_char_tests.rs`) pinned on purpose
that `social_ingest_binding_sync` accepts a binding only from its own wallet address and that
`social_resolve_sync` maps no comms address. Group messages come from comms addresses, so no
member ever saw another member's verified handle (D12). The suite names L4-WP08 in `supersededBy`.
L4-WP08a added the verified wallet to group identity link; WP08b lets ingest and resolve use it.

## Decision

Axis: removed tests (the `lq / ratchet` rule). No count axis goes down: 2 removed, 6 added.

- `char_ingest_refuses_sender_not_equal_binding_address` is replaced by
  `ingest_refuses_unless_sender_is_binding_wallet_or_linked_comms` (same file): the sender gate
  still runs before the signature check and before storing, refusals stay `Ok(false)` (two) with
  one `Ok(true)`, and the only lookup is the verified link store.
- `char_resolve_matches_wallet_addresses_only` is replaced by
  `resolve_maps_comms_addresses_only_through_a_verified_link` (same file): verified-only (D3) and
  group-visible-only (D2) still hold; no roster, directory or network read; junk matches nothing.

Added in `src-tauri/src/lanes/l4/social_link_tests.rs`: `ingest_binding_accepts_comms_sender_with_verified_link`,
`ingest_binding_rejects_comms_sender_without_link`, `resolve_by_comms_address_through_link`,
`own_comms_address_resolves_own_binding`.

## Consequences

A handle shows for a comms sender only when both its link and its binding verify; any parse or
recover failure leaves no handle. With `CITRATE_COMMS_LINK` off the behaviour is the old one.
