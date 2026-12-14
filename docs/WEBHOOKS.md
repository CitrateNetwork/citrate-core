---
created: 2026-11-29T03:10:00Z
branch: feat/v60-l6-wp17a-webhook-store
author: Larry Klosowski + Claude Opus 5.5
status: active (endpoints, signed test delivery and log built; node_state and cluster_health delivered automatically, WEBHOOKS on since L6-WP17d 2026-12-12; ceremony_outcome has no source)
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
| Signed delivery, retries, delivery log, `webhook_test`, `webhook_deliveries` | 17b part 1 | implemented and wired; the only sender is the member's Test click (`ping`); not runtime-proven |
| Delivery of `node_state` and `cluster_health` | 17b part 2, 17d | implemented and on (`WEBHOOKS = true`, L6-WP17d); unit-tested (signature recomputed, only picked endpoints, documented fields only); not yet runtime-proven in a release build (RC2 QA step below) |
| Delivery of `ceremony_outcome` | later | no source yet; never sent |

## Data sources

| Data | Source |
|---|---|
| Endpoint list | `<app local data>/webhooks/endpoints.json`: `{ version: 1, endpoints: [{ id, url, events, createdAt }] }`, mode 0600, rewritten atomically, no secrets |
| Signing secret | OS keychain, service `ai.citrate.core`, account `webhook-secret:<id>`; 32 random bytes as hex with a `whsec_` prefix |
| Delivery log | `<app local data>/webhooks/deliveries.json`: `{ version: 1, deliveries: [{ id, endpointId, event, at, attempts, ok, status, error }] }`, newest first, at most 50, mode 0600; no body, no secret, no URL |
| `ping` event | the member's Test click on one endpoint (`webhook_test { id }`) |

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

Every delivery repeats the save rules on the saved URL, resolves the name once and refuses the
delivery (no post) if any answer is an address the rules refuse; each attempt connects only to
those addresses. Redirects are not followed: a 3xx fails the delivery.

## Delivery

Each delivery is one `POST` with:

| Header | Value |
|---|---|
| `Content-Type` | `application/json` |
| `User-Agent` | `Citrate-Core-Webhooks/0.6` |
| `X-Citrate-Event` | the event type, e.g. `ping` |
| `X-Citrate-Delivery` | the delivery id (32 hex characters), the same in every retry |
| `X-Citrate-Signature` | `t=<unix seconds>,v1=<hex HMAC-SHA256>` over the bytes `<t>.<body>`, keyed with the whole secret string (`whsec_` prefix included) |

The body is `{ "id": <delivery id>, "type": <event>, "createdAt": <unix seconds>, "data": { ... } }`,
where `data` holds only the fields listed for the event below. A receiver checks the signature with
a constant-time comparison and rejects a `t` older than a few minutes.

Retries: a network error, no answer within 10 s, a 429 or a 5xx is tried again after 1 s, 4 s and
16 s (four posts at most); any other status ends the delivery. The log records the last status and
the reason in member words.

## Events

An endpoint picks one or more of `ceremony_outcome`, `node_state`, `cluster_health`. Part 2 of
WP17b names each of those events' source and the exact fields its payload carries here, before any
delivery code for it.

| Event | Source | `data` fields |
|---|---|---|
| `ping` | the member's Test click (`webhook_test`), sent to that endpoint whatever events it picked | `endpointId` |
| `node_state` | the sidecar alert watch (`sidecars://alert`, `services::spawn_alert_watch`) for the `node` service: one alert when it fails (retry budget spent), one when it is alive again | `service` (`node`), `state` (`failed` or `recovered`), `atUnixMs` |
| `cluster_health` | the same alert watch for the `cluster` daemon | `service` (`cluster`), `state`, `atUnixMs` |
| `ceremony_outcome` | none yet | never sent |

The alert's exit text and label are never sent (the exit text can hold local paths). Alerts wait in
a queue of at most 64 (a full queue drops the event and says so in the app log); one worker sends
them in order to every endpoint that picked the event, each with its own delivery id, and logs
each delivery.

## Turning delivery on (L6-WP17d, RC2)

`WEBHOOKS` is `true` from 0.6.0 RC2 (owner 2026-12-12). Nothing changes for a member with no
endpoint, or whose endpoints picked no event: the worker posts only to endpoints that picked
`node_state` or `cluster_health`. The flag has no `release/flags.json` row yet (#1408 adds it).

RC2 QA step (the runtime proof the lane set before turning it on): in the packaged RC2 build, add
an https endpoint you control that picks node state, stop the node service until its restarts are
used up, then let it come back. The endpoint receives a `node_state` `failed` and a `recovered`
event whose `X-Citrate-Signature` verifies with the saved secret, and both show in the delivery
log. Record the result here.
