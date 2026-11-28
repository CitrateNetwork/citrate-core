---
created: 2026-11-28
branch: docs/adr-2026-11-28-ch6-proxy-paths
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L1_AGENT_RUNTIME.md WP10, WP12)
---

# ADR 2026-11-28: CH-6 proxy-path rows superseded by L1-WP10 and L1-WP12

## Context

CH-6 (`src-tauri/src/lanes/l1/characterization/proxy_paths_characterize_tests.rs`, L1-WP01)
pinned the loopback model proxy as it was at a826e441: `/v1/chat/completions` was the only path
served, and every other path, `/v1/responses` and `/v1/messages` included, answered 404 before any
bearer check. Its registry row names L1-WP10 and L1-WP12 as the work packages allowed to
supersede it.

L1-WP10 (#874) serves `POST /v1/responses` (Codex). L1-WP12 (#886) serves `POST /v1/messages`
(Claude Agent). Each supersedes its CH-6 rows in its own commit, per the assertion-edit rule.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; each PR adds more tests than it renames.

Removed (renamed) tests, and what replaces each:

- `lq_ch6_the_chat_path_is_the_only_one_served` (removed in #874, commit be38a93f) is renamed
  `lq_ch6_only_the_chat_and_responses_paths_are_served`. Same assertions, with `/v1/responses`
  out of the 404 list. The same commit edits `lq_ch6_an_unknown_path_is_404_before_any_bearer_check`
  (its path list, plus a 401 check); that test keeps its name, so it is not a removal. #874 also adds `lq_ch6_the_responses_path_needs_a_route_bearer` (POST only, 401
  without a route or with the vendor key, no vendor call).
- `lq_ch6_only_the_chat_and_responses_paths_are_served` (removed in #886, commit f7910c11) is
  renamed `lq_ch6_only_the_chat_responses_and_messages_paths_are_served`, with `/v1/messages`
  out of the 404 list. #886 adds `lq_ch6_the_messages_path_needs_a_route_bearer` (route bearer or
  `x-api-key` route token, vendor key refused, no vendor call).

The old names would now state something false (the chat path is no longer the only one served),
so the names change rather than the assertions being kept under a misleading name. Every other
path in CH-6 still answers 404 before any bearer check.

## Consequences

`lq / ratchet` reads two things on #874 and #886, and both are required: the `ratchet-adr` label,
and the path `docs/adr/ADR-2026-11-28-ch6-proxy-paths-superseded.md` written in the PR body. The
label alone does not link this file. The CH-6 guard keeps its purpose: any
path not deliberately served stays 404, and each newly served path is pinned behind the
Origin/Host guards, the POST check and the route bearer.
