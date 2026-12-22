---
created: 2026-12-21T19:30:00Z
branch: feat/v60-l0-wp24n-version-066
author: Larry Klosowski (@SaulBuilds); written by Claude Opus 5.5 (lane VERSION-066)
status: active
---

# Sprint 066: Citrate Core 0.6.6, setup reads the network

Release: 0.6.6 (required update, policy minimum 0.6.6). Base: main ed4fba24 (0.6.5, published
2026-12-21, feed 3cd68d89e351). This file is the truth for the sprint (Rule 4).

## Why

On 0.6.5 the owner's member token and node bond were on the network (memberOf token 1 active,
NodeGrantPool bond active, stakeOf(1) = 200), yet setup still offered a mint, staking showed the
r1007 registry, and the node never enrolled because nothing created its producer key. The setup card
also sat in front of the agent chat, and the local model's tool calls showed as text.

## Work packages

- **WP-066-1** (AR-L0-WP06m, SETUP-BADGE-066), #1990 merged 3fa6e4ca: membership setup as a
  bottom-right badge and card, hidden when complete.
- **WP-066-2** (AR-L0-WP06n, SETUP-BADGE-066), #1991 merged b743095a: model download approval pinned at the top
  of Marketplace > Models.
- **WP-066-3** (L0-WP06h, UI-RECONCILE-066 A), #1992 merged fbe7141d: setup, wallet, staking and Node Status read
  live chain state; unclear mint sends followed on chain.
- **WP-066-4** (AR-L0-WP06o, SETUP-BADGE-066), #1993 merged 0c138c15: faucet off during the soak note.
- **WP-066-5** (L0-WP06i, UI-RECONCILE-066 B), #1994 open, stacked on #1992: Core creates the TOK1B
  producer key; Node bond / Enroll your node cards; "Producing blocks" only with chain evidence.
- **WP-066-6** (L0-WP06p, HERMES-TOOLS-066), #1995 merged 68a2404b: step-did-not-run notice on the
  reply; Allow / Deny agent approvals.
- **WP-066-7** (L0-WP06q, HERMES-TOOLS-066), #1996 open, stacked on #1992: agent stake answer from
  NodeGrantPool.stakeOf.
- **WP-066-8** (HERMES-TOOLS-066), citrate-agent-runtime #173: local-model text tool calls run.
  Ships through core #2000 (AR-L0-WP06b, hermes-sidecar pin db1a0634; runtime-deps uploaded and verified per
  the lead), open at 2026-12-22.
- **WP-066-9** (AR-L0-WP24n, VERSION-066), branch feat/v60-l0-wp24n-version-066: version 0.6.6 in the
  same six places as the 0.6.5 bump (#1985); `docs/releases/v0.6.6.md`; Windows update-in-place CI
  base 0.6.3 -> published 0.6.5 (sha256 ca95bc70...); licences.json and the notices header name
  citrate-chain bcffc385 (Cargo.lock and every Cargo.toml identical to db6981ac); `v0.6.5.md` status
  published. No component pin moves in this PR: node citrate-chain bcffc385 (hermes moves in #2000).
- **WP-066-10** (AR-L0-WP24o, VERSION-066), #1998 merged 910bb094: Linux acceptance pins to=0.6.5 / from=0.6.4
  (CI only; harness self-test was red on every PR head after 0.6.5 went live).

## Release

Kit: `~/citrate-swarm/lead-066/release-066` (the 0.6.5 kit with version 0.6.6, reviewed by VERSION-066).
After the last 0.6.6 PR merges (this one merges main in as the others land, no rebase):
`LABEL=v0.6.6-rc.1` RC at that main commit, then the owner stage, PQ sign (owner runs it via `!`) and
publish. Then the citrate-federation repin of `[repos.citrate-core]` to the release commit (like #1004).
