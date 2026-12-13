---
created: 2026-11-27T19:45:00Z
branch: feat/v60-l6-wp02-characterization
author: Larry Klosowski + Claude Opus 5.5
status: active (pinned brand servers, subregistry verifier, mirror builder, app client and registry search implemented; Marketplace UI not built yet)
wp: L6-WP02
---

# MCP Marketplace (0.6.0 lane L6)

This page belongs to lane L6 (Connections and Marketplace) of the 0.6.0 planset
(`.agentile/planset/2026-11-07-v060/lanes/L6_CONNECTIONS_MARKETPLACE.md` in citrate-federation).
It holds the pinned verified brand servers (L6-WP07), the lane's characterization suite and the
signed subregistry verifier (L6-WP08a). Search, install and the dashboard are added by the work
packages that build them (L6-WP09 to WP12). Until then, user-added servers are described in
[MCP_USER_SERVERS.md](MCP_USER_SERVERS.md) and the Store in [STORE_CATALOG.md](STORE_CATALOG.md).

## Verified brand servers (L6-WP07: implemented, IPC wired, UI in L6-WP11)

`src-tauri/src/lanes/l6/mcp_catalog/brand.rs` holds the brand servers compiled into the app.
They are listed with the "Verified brand" badge whether or not the catalog key exists, so the
Marketplace works before the key ceremony. `mcp_catalog_list` returns them with `signed: false`
and the refusal `no_key`, "Signed catalog not available yet: signing key not issued", for as long
as the catalog key slot is empty. A filled slot alone does not change `signed`: only a verified
signed subregistry can (L6-WP08c).

`installed` on an entry says whether a saved user server points at the same endpoint (an `https`
URL compared on parsed parts: host lowercased, default port 443 and one trailing `/` dropped, path
and query kept). The saved servers are read from `mcp-servers.json` without changing anything: the
view never migrates legacy values to the keychain, rewrites the file or removes the old allowlist
(that stays with `McpStore::load`). If the file cannot be read, the pinned list and the key status
are still returned, every `installed` is `null`, and `installedUnavailable` says why.

Verification procedure for a row (the evidence is the provider matrix, citrate-federation
`.agentile/planset/2026-11-07-v060/evidence/L6-WP07_MCP_PROVIDER_MATRIX_2026-11-28.md`):

1. Domain match: the endpoint host is on the brand's own domain, and the source is the
   publisher's own page.
2. Probe: an unauthenticated `initialize` answers 401 with a `resource_metadata` challenge (or
   200 for a server without sign-in), and the protected-resource and authorization-server
   metadata are read.
3. Registration: CIMD or DCR is advertised, so the app can sign in without a registration the
   owner has not made yet.
4. Date: the day a person checked the row goes in `checked`.

Only rows with status `supported` are pinned: 13 today (Notion, Linear read-only, Vercel,
Atlassian v2, Hugging Face, Stripe, Cloudflare API, Cloudflare Workers Bindings, Cloudflare
Observability, Cloudflare Docs, Sentry, Supabase, Neon), all checked 2026-11-28. L7-WP16 adds five Cloudflare rows from Cloudflare's published server list, each probed unauthenticated on 2026-11-29 (Containers, Browser Run, Digital Experience Monitoring and One CASB sign in through DCR with PKCE; Agents SDK Docs needs no sign-in), for 18 pinned rows; Cloudflare servers the list marks deprecated are left out. Left out until
their blocker clears: Slack, Gmail, Drive and Figma (publisher approval or owner
registration), GitHub (citrate-core GitHub App, L6-WP13) and X (redirect registration), PayPal and
Discord (unverified), LinkedIn (no server) and Microsoft Work IQ (deferred). The lane file's floor
of 20 entries is not met: an entry that cannot be verified is left out, never guessed. Write tools
are off by default on every row. Asana and HubSpot offer no CIMD or DCR; their owner
registrations are done, so they are pinned with `Client::Relay` (registration `relay`): the
pre-registered Citrate Core app, a fixed row in `src-tauri/src/mcp_auth/registration.rs`, its
secret in the auth.citrate.ai relay, the app's public client id compiled in. Checked 2026-12-12. Tests: `cargo test -p citrate-core --lib
mcp_catalog`.

## Search all (L6-WP09: implemented, IPC wired, UI in L6-WP11)

`mcp_registry_search { q, cursor? }` lists one page of the official MCP Registry
(`src-tauri/src/lanes/l6/mcp_catalog/search.rs`).

| Data | Source |
|---|---|
| Results | live `GET https://registry.modelcontextprotocol.io/v0.1/servers?search=<q>&limit=20&cursor=<c>`, through the hardened MCP client (`mcp_auth/http.rs`: https only, no redirect, public addresses only, 10 s, 64 KiB) |
| Badges | the `mcp_catalog_list` view: same endpoint URL as a pinned or signed row, or the same registry name and exact package pins as a signed row; otherwise `registry_unreviewed` ("Unreviewed · official MCP Registry") |
| Installed flag | the saved MCP servers (`mcp-servers.json`), by endpoint URL |

The query is at most 128 characters with no control characters; only active, latest records are
listed, only https remotes; names and summaries are cut to 300 characters. Search never saves,
installs or runs anything: install is L6-WP10, through the existing review step. When the
registry cannot be reached, the error says so; the registry's own text is never shown.

## Install (L6-WP10: implemented, IPC wired behind `MARKETPLACE_INSTALL`, off; UI in L6-WP11)

`mcp_install_stage { entryId }` returns the install sheet for one Marketplace entry under a
single-use stage id that expires after the Store's `STAGE_TTL_SECS`; it saves and runs nothing.
`mcp_install_approve { stageId }` re-reads the catalog, refuses an entry that changed
(`changed`), and saves the remote server turned off through the same save path as a hand-added
server (`src-tauri/src/lanes/l6/mcp_catalog/install.rs`).

| Data | Source |
|---|---|
| Entry | the `mcp_catalog_list` view (pinned brand rows and the signed subregistry) |
| Saved servers | `mcp-servers.json`, under the same lock as every MCP server command |
| Sign-in reference | `auth: { connectorId, resource }` on the saved entry, naming the vault slot `connection-mcp-<connectorId>` and the canonical server URL it was made for; no token is stored in the registry. The gateway gets a connection only through `mcp_servers::sign_in_for`, which refuses when the entry's URL is not `resource`; an edited URL drops the reference. A brand row's connection id is its brand id; any other row's is its name plus 8 hex digits of SHA-256 over its URL (L6-WP10c) |

What still holds after an install: name rules, URL rules and `MAX_SERVERS`; the review and enable
gate; every tool is untrusted, a verified brand's included; write tools are off. The sign-in
reference is part of the fingerprint only when present, so every entry saved before WP10 hashes
as before. A server that signs in stays "needs review" until L1's agent gateway can probe it with
the sign-in: no enable without a probe. A package server (npm, PyPI, OCI) is refused at stage with
`use_editor` and is added by hand in Settings > MCP servers; the installer never runs it. With the
flag off, both commands refuse with `disabled` before reading anything; a debug build can set
`CITRATE_MARKETPLACE_INSTALL=1`.

## Characterization suite

The suite pins what Connections, user-added MCP servers and the Store guarantee at citrate-core
`a826e441`, before any L6 work package changes the code around them. It is green on main. A test
goes red only when a later change regresses the guarantee it names; a work package that changes a
pinned behavior on purpose names the test it supersedes and replaces the assertion only with a
stricter one, in a commit that says why.

Run it alone:

```sh
cargo test -p citrate-core --lib l6_char
```

The registry [`ci/characterization.d/l6.json`](../ci/characterization.d/l6.json) names each suite,
its cargo filter and its tests. Nothing in citrate-core reads `ci/characterization.d/` yet; LQ wires
the registries into the merge-queue run, and until then the suite runs as part of the ordinary
`cargo test` job. The registry, this list and the suite files must name the same tests, and each
filter must select the module test block that includes the suite file
(`char_suite_is_listed_for_lq` checks both).

### L6-CH-1 Connections (`src-tauri/src/lanes/l6/characterization/connections_char_tests.rs`)

- `char_no_command_returns_a_token`: the connections commands return a status or nothing, and no
  serialized status names or carries a token on any path.
- `char_release_without_creds_reports_not_configured`: with no client credentials, connect is
  `NotConfigured` before the callback port is bound or a browser opened.
- `char_state_mismatch_fails_closed`: drive-by and forged callbacks never burn the sign-in; a
  callback without a code fails closed.
- `char_slot_names_are_connection_prefixed`: vault slots are `connection-<service>` and only the
  backend writes them.
- `char_expired_token_never_sent`: an absent, locked, expired or empty token is never handed out.
- `char_suite_is_listed_for_lq`: the registry, this page and the suite files agree.

### L6-CH-2 User-added MCP servers (`src-tauri/src/lanes/l6/characterization/mcp_servers_char_tests.rs`)

- `char_user_server_saved_disabled_and_needs_probe`: a saved server is disabled until a probe of
  the entry as it stands succeeds; an edit after a successful probe, or turning the server off,
  needs a new probe before it is enabled.
- `char_probe_claiming_trusted_tool_refused`: a probe report that claims a trusted tool is refused.
- `char_env_values_only_in_keychain`: env values live in the OS keychain and never in the saved
  server list (`mcp-servers.json`). They still leave the keychain to run a server, into the
  private probe file during a check and into the spawn-time allowlist at Hermes start (see
  [MCP_USER_SERVERS.md](MCP_USER_SERVERS.md), Files); this test does not pin those.
- `char_max_servers_is_16`: at most 16 servers, the runtime's limit.
- `char_hermes_node_write_tools_follow_the_signed_flag`: Hermes's node entry allows write tools
  exactly as `HERMES_NODE_WRITE_TOOLS` says (on with the owner and security-lead record; each
  write is HIC-gated and approved by the member).

### L6-CH-3 Store (`src-tauri/src/lanes/l6/characterization/store_char_tests.rs`)

- `char_store_no_key_refuses_before_network`: the shipped catalog key slot is empty, and an empty
  slot refuses before any fetch or write.
- `char_store_first_party_only`: a catalog with a third-party listing is refused even with a good
  signature; nothing is shown, kept or stageable from it.

## Signed subregistry (L6-WP08a: verifier implemented, signing key not issued)

The Citrate subregistry is a curated mirror of the official MCP Registry
(`registry.modelcontextprotocol.io`). It is verified by `components/src/mcp_subregistry.rs` and
tested by `components/tests/mcp_subregistry.rs` (`cargo test -p citrate-components --test
mcp_subregistry`).

- **Key.** The document is signed offline with the catalog key, the same key and custody as the
  Store catalog, so the trust root is the `PRODUCTION_CATALOG_PUBKEY` slot. That slot is empty
  until the owner's key ceremony. Until then every document is refused with "Signed catalog not
  available yet: signing key not issued", and the Marketplace lists only the verified brand
  servers compiled into the app (L6-WP07). There is no placeholder key: a test scans the verifier
  source for any minisign public key line.
- **Domain.** The trusted comment must start with `citrate-mcp-subregistry-v1` (followed by
  nothing, a space or a tab). A Store catalog signature (`citrate-store-catalog`) or a component
  manifest signature over the same bytes is refused as the wrong purpose, and a subregistry
  signature never passes as a Store catalog.
- **Order of checks.** Size cap (2 MiB) before the signature and before parsing, then the
  signature (prehashed Ed25519 only), then the JSON and field rules, then freshness (at most 31
  days of validity, 10 minutes of clock skew) and the sequence.
- **Rollback.** A document with a lower sequence than the last one accepted, or the same sequence
  with different bytes, is refused. `verify_and_record` keeps the last accepted sequence and
  SHA-256 in a file; an unreadable record refuses (it is never reset), and a refused document is
  never recorded. The read, the check and the replacement run under an exclusive lock on
  `<record>.lock`, so concurrent writers cannot leave a lower sequence on disk. Each write goes to
  its own temp file, which is synced and renamed over the record, and the rename is synced (the
  parent directory on Unix; the replaced file on Windows) before the acceptance is reported.
- **Schema v1.** `{ schema, sequence, issued_at, expires_at, servers[] }`. Each server follows the
  official `server.json` (`name` as `<reverse-dns>/<server>`, `title`, `description`, `version`,
  `remotes[]` of `{ type: "streamable-http" | "sse", url }`, `packages[]` of `{ registryType:
  "npm" | "pypi" | "oci", identifier, version }`) plus `_meta["ai.citrate/curation"] = { trust:
  "verified_brand" | "curated", reviewedAt: "YYYY-MM-DD", toolSnapshotSha256? }`. Third-party
  servers are allowed, unlike the Store catalog, but only with that curation record. Every remote
  must be `https://` with a parsed DNS host (no credentials, no IP literal including the hex and
  octal forms a URL parser reads as IPv4, no `localhost`, an explicit port only in 1 to 65535).
  Every package must name exactly one artifact under its registry's rules: npm an exact SemVer
  release (`1.2.3`, `1.0.0-rc.1`), PyPI an exact PEP 440 release (`1.0`, `1.0rc1`), OCI an image
  digest (`sha256:<64 hex>`). Ranges, wildcards (`1.x`) and dist-tags (`latest`, `next`) are
  refused because they resolve to different releases over time. The identifier follows its
  registry's name rules too, so no selector rides in it (`foo@latest`, `npm:other`,
  `github:org/repo`, `pkg@https://...`, an OCI `:tag` or `@digest`). Titles and descriptions
  refuse control characters and invisible format characters (bidi overrides, zero-width
  characters); `reviewedAt` must be a real month and day; names refuse `.` and `..` segments. Unknown fields or trust values, and any entry that breaks a rule, refuse the
  whole document.

What waits on the ceremony: the production key in the slot, the first signed document on the CDN,
and with them every runtime proof of the signed path.

## Subregistry client (L6-WP08c: wired, runtime proof waits on the first signed document)

`src-tauri/src/lanes/l6/mcp_catalog/subregistry.rs`, reached by `mcp_catalog_list`, tested by
`subregistry_tests.rs` in the same folder.

- **Data source (Rule 7).** `https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/store/v1/mcp-subregistry.json`
  and its `.minisig`, verified by the components verifier above, plus two files under the Store
  root (`<app data>/store`): `mcp-subregistry.seen.json` (the anti-rollback record, with its
  `.lock`) and `mcp-subregistry.cache.json` (the last good copy: the signed bytes and the signature
  in one file, so they never mismatch).
- **Order.** The key slot first: while it is empty the view is the pinned brand list with "Signed
  catalog not available yet: signing key not issued", and nothing is fetched or written. With a
  key: the document is fetched with the 2 MiB cap (the fetch stops one byte past it, and nothing
  reaches the verifier), the signature with a 4 KiB cap, then `verify_and_record` checks and
  records it, then the copy is saved.
- **Offline or refused.** When the fetch or the check fails, the saved copy is verified again from
  disk (signature, fields, expiry, and the record, so a copy older than the record, or a copy whose
  record is missing, is never shown)
  and shown with a notice that names the reason. With no good copy the view is the pinned list and
  the refusal (`fetch_failed`, `too_large`, `signature_failed`, `invalid`, `expired`, `rollback`,
  `state` or `bad_key`).
- **Merge with the pinned list.** A pinned row is replaced only by a signed `verified_brand` record
  for the same official registry name (the table `PINNED_REGISTRY_NAMES`, checked against
  `tools/mcp-mirror/curation.json` by a test) whose `reviewedAt` is newer than the row's check
  date, and that names no endpoint of another pinned row. A record that is not newer, or only
  `curated`, is dropped. A signed entry with no pinned name that points at an endpoint the list
  already names (a pinned row, an override or an earlier entry) is dropped too, so nothing shadows
  a pinned row. Two spellings of one endpoint in an entry are one row. Other
  entries are added with their badge (`verified_brand` or `curated`). A signed row at an endpoint no
  pinned row names says `unknown` for sign-in and registration (the record does not carry them;
  L6-WP06 discovers them). Write tools stay off by default on every row.
