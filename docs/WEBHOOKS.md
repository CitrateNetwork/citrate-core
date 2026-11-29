---
created: 2026-11-29T03:10:00Z
branch: feat/v60-l6-wp17a-webhook-store
author: Larry Klosowski + Claude Opus 5.5
status: active (endpoints saved with keychain secrets; delivery not built yet, WP17b)
wp: L6-WP17a
---

# Webhooks (0.6.0 lane L6)

This page belongs to lane L6 (Connections and Marketplace) of the 0.6.0 planset
(`.agentile/planset/2026-11-07-v060/lanes/L6_CONNECTIONS_MARKETPLACE.md` in citrate-federation, WP17).
It is the one place that names where webhook data comes from (Rule 7).

## What is built

| Part | WP | State |
|---|---|---|
| Saved endpoints and signing secrets | 17a | implemented and wired (`webhooks_list`, `webhook_add`, `webhook_remove`) |
| Signed delivery, retries, delivery log, `webhook_test`, `webhook_deliveries` | 17b | not built; nothing is posted |

## Data sources

| Data | Source |
|---|---|
| Endpoint list | `<app local data>/webhooks/endpoints.json`: `{ version: 1, endpoints: [{ id, url, events, createdAt }] }`, mode 0600, rewritten atomically, no secrets |
| Signing secret | OS keychain, service `ai.citrate.core`, account `webhook-secret:<id>`; 32 random bytes as hex with a `whsec_` prefix |

`webhook_add` returns the secret once (`secretOnce`). No command returns it again; a member who
loses it removes the endpoint and adds it again.

## URL rules (checked on save)

- `https://` only; no user name or password in the URL; at most 2048 characters.
- Refused: `localhost` and `*.localhost`, loopback and unspecified addresses (127.0.0.0/8, 0.0.0.0/8,
  `::1`, `::`), link-local (169.254.0.0/16, fe80::/10), cloud metadata addresses and names
  (169.254.169.254, 100.100.100.200, 168.63.129.16, fd00:ec2::254, `metadata.google.internal`,
  `metadata.goog`, `metadata`, `instance-data`, `instance-data.ec2.internal`), multicast and broadcast.
  IPv4 addresses written inside IPv6 (`::ffff:a.b.c.d`, `::a.b.c.d`, `64:ff9b::/96`) are checked as IPv4.
- Private LAN ranges (10/8, 172.16/12, 192.168/16) and tailnet addresses are allowed: a member's own
  ops server often lives there.
- At most 16 endpoints; the same URL is saved once.

WP17b repeats these checks at delivery time against the address the name resolves to, and does not
follow redirects.

## Events

An endpoint picks one or more of `ceremony_outcome`, `node_state`, `cluster_health`. WP17b names
each event's source on the notification bus and the exact fields its payload carries here, before
any delivery code.
