---
created: 2026-07-26
last_updated: 2026-11-28
branch: feat/v60-l6-wp21-runbook-rev4
author: Larry Klosowski (L6 lane, L6-WP21; Claude Opus 5.5)
status: superseded, pointer only
---

# OAuth app registration runbook (moved)

This page is now a pointer: every OAuth portal registration for Citrate Core (GitHub, Google, Notion, Slack, LinkedIn and the rest), with the exact redirect URIs, scopes and where each secret goes, is in [`docs/CONNECTIONS_RUNBOOK.md`](CONNECTIONS_RUNBOOK.md) rev 4, and the relay that holds the client secrets is documented in citrate-identity `docs/OAUTH_RELAY.md`; the 2026-07-26 steps that sealed a shared client secret in each member's keychain no longer apply, because a release build holds no client secret.
