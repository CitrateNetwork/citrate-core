---
created: 2026-12-12
branch: feat/v60-l6-wp17d-webhooks-on-2
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L6_CONNECTIONS_MARKETPLACE.md L6-WP17; owner 2026-12-12, RC2)
---

# ADR 2026-12-12: the "WEBHOOKS is off" test superseded by delivery on

## Context

L6-WP17b part 2 (#1380) built automatic delivery of `node_state` and `cluster_health` behind the
`WEBHOOKS` const, off. The test `the_flag_is_off_by_default`
(src-tauri/src/lanes/l6/webhooks/events_tests.rs) pinned `WEBHOOKS == false`.

The owner turned webhooks on for 0.6.0 RC2 (2026-12-12). Nothing else held the flag: it needs no
sign-off, and no security review or finding is open on it. With `WEBHOOKS = true` the old test's
assertion is the opposite of the rule, so it cannot be kept under its name or its assertion.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes one Rust test and adds three.

Removed test, and what replaces it (same file):

- `the_flag_is_off_by_default` is replaced by:
  - `the_flag_is_on_in_this_build`: `const { assert!(WEBHOOKS) }`, so turning it back off fails
    at compile time, and `webhooks_enabled()` is true whatever the environment;
  - `ceremony_outcome_is_never_sent_while_it_has_no_source`: turning delivery on adds no event;
  - `an_alert_delivery_is_signed_with_the_endpoints_secret`: the signature a receiver checks,
    recomputed with the `hmac` crate, and the event and delivery-id headers.

## Consequences

- A member's endpoint that picked node state or cluster health receives a signed event when that
  service fails after its restarts and when it recovers. Nothing is sent without such an endpoint.
- Not yet runtime-proven in a packaged build: docs/WEBHOOKS.md carries the RC2 QA step.
