---
created: 2026-11-28T00:00:00Z
revision: 4
supersedes: the 2026-08-29 Stage-1 draft (branch feat/cx-redesign-pass1-agent-groups-connections)
branch: feat/v60-l6-wp21-runbook-rev4
author: Larry Klosowski (L6 lane, L6-WP21; Claude Opus 5.5)
status: active, owner action
planset: 2026-11-07-v060 (L6-WP21, AR-E8.4, F-20)
repo: citrate-core
companions:
  - src/surfaces/connectionsRunbookRev4.test.tsx (the lint that keeps this file and the code in step)
  - docs/MCP_MARKETPLACE.md (brand servers, signed subregistry)
  - docs/LINKEDIN_RELAY_SPEC.md (LinkedIn relay routes)
  - citrate-identity docs/OAUTH_RELAY.md (the token relay, its env vars and deploy)
---

# Connections runbook (rev 4): portal registrations for Citrate Core

This is the owner's checklist of every external portal Citrate Core needs: what to register, under
which account, the exact redirect URI, the scopes, where the secret goes, and how far each row has
got. L6 writes it; the owner executes it. Rev 4 replaces the 2026-08-29 draft. It drops that draft's
growth-loop section and its claims that GitHub, Drive and Notion worked: owner finding D8
(2026-11-26) showed they worked only with a developer file, and no agent tool used the tokens.

**Stage words** (used in every Status line, each one only with its evidence):
configured (portal set), vaulted (in 1Password and read back), implemented (code merged), deployed
(running on a server), runtime-proven (a recorded live test). A portal being configured is not a
working sign-in.

**Verified column.** A date appears only when a WP has recorded a runtime proof for that row (a
release build without `oauth.dev.json` signing in, or the equivalent for a non-OAuth row). Until
then the column says `pending:` and why. The WP that proves a row edits this file in its PR.

**Data sources for this revision** (Rule 7), all read on 2026-11-28:

- the code constants below, which `src/surfaces/connectionsRunbookRev4.test.tsx` reads from source;
- the L6-WP07 MCP provider matrix (citrate-federation
  `.agentile/planset/2026-11-07-v060/evidence/L6-WP07_MCP_PROVIDER_MATRIX_2026-11-28.md`), which
  probed each brand server unauthenticated and cites each publisher's docs with the date checked;
- citrate-identity `docs/OAUTH_RELAY.md` (relay providers, env vars, deploy checklist);
- `docs/LINKEDIN_RELAY_SPEC.md`;
- three unauthenticated probes: the CIMD document answered 200 with `application/json`; a
  `POST` to the relay's GitHub token path answered 401 (deployed, signed-in members only); the
  subregistry URL answered 403 (nothing published yet).

Portal facts not covered by those sources are marked "not checked in this revision".

## 1. The values every registration uses

Redirect URIs must match character for character: no trailing slash, and `127.0.0.1` is not
`localhost`.

| Value | Where it comes from | Used by |
|---|---|---|
| `http://127.0.0.1:8975/oauth/callback` | `OAUTH_REDIRECT_URI`, `src-tauri/src/connections.rs` | GitHub, Google, Hugging Face, Discord, X; the CIMD document; DCR registrations |
| `https://auth.citrate.ai/oauth/callback` | `HOSTED_REDIRECT_URI`, same file | providers that refuse an http loopback (Notion, Slack). A stateless bounce on the identity authority that 302s the browser back to the loopback listener |
| `https://auth.citrate.ai/oauth/linkedin/callback` | `docs/LINKEDIN_RELAY_SPEC.md` (citrate-identity route) | LinkedIn only; the LinkedIn token never reaches the desktop |
| `https://auth.citrate.ai/oauth/relay/v1/{provider}/{token,refresh,revoke}` | `RELAY_PATH_PREFIX` and `RelayOp`, `src-tauri/src/oauth_client/relay.rs` | the token relay that adds a confidential client's secret server side |
| `https://citrate.ai/oauth/client/citrate-core.json` | `CIMD_CLIENT_ID`, `src-tauri/src/mcp_auth/mod.rs` | the client id Citrate Core presents to MCP servers that accept a Client ID Metadata Document |

How a release build signs in: it holds no provider client secret and does not compile the
`oauth.dev.json` path. The compiled provider registry (`src-tauri/src/oauth_client/providers.rs`)
names, per service, a public client id and the relay, and applies only while the `CONNECTIONS_V2`
flag is on (default off, row in `release/flags.json`). The relay accepts only a signed-in member's
auth.citrate.ai access token (owner decision L6-Q5) and is rate-limited per account.

Accounts and vaults: new provider accounts use the Citrate Inc. support mailbox; X is under the
@CitrateNetwork account; LinkedIn apps belong to the Citrate Network company page. Relay secrets go
in the 1Password item `citrate-infra / identity.oauth-relay` and reach the server only through the
`op inject` step in citrate-identity `docs/OAUTH_RELAY.md`. Never paste a secret into a chat, a
terminal argument or a file on a laptop.

Legal links for every portal form: `https://citrate.ai/legal#privacy` and
`https://citrate.ai/legal#terms`. Those documents are marked draft pending counsel sign-off; do not
describe them as final.

## 2. Portal registrations

| # | Portal | Registration | Redirect URI(s) | Secret goes to | Verified |
|---|---|---|---|---|---|
| 1 | GitHub | OAuth App under CitrateNetwork (owner decision 2026-11-27) | `http://127.0.0.1:8975/oauth/callback` | relay env `GITHUB_CLIENT_SECRET` | pending: no release-build sign-in through the relay recorded (L6-WP05 test plan) |
| 2 | Google Cloud | one project, consent screen External, Desktop client; verification and restricted-scope assessment | `http://127.0.0.1:8975/oauth/callback` (Desktop clients accept any loopback port) | relay env `GOOGLE_CLIENT_SECRET` (relay row `google`, citrate-identity #99) | pending: the relay's Google row is not deployed, the Desktop client's public id is not compiled in, and the release registry reads "not configured" |
| 3 | Notion | public integration, read content (+ insert for drafts) | `https://auth.citrate.ai/oauth/callback` | relay env `NOTION_CLIENT_SECRET` | pending: client id not yet compiled into the release registry; no sign-in recorded |
| 4 | Slack | Slack app A0CM5JALP3R (user scopes only); distribution later | `https://auth.citrate.ai/oauth/callback` | relay env `SLACK_CLIENT_SECRET` | pending: token exchange untested; no sign-in recorded (L6-WP14) |
| 5 | Linear | none: Linear MCP accepts CIMD | `http://127.0.0.1:8975/oauth/callback` (in the CIMD document; nothing to register) | none (public CIMD client) | pending: no recorded MCP sign-in (L6-WP06) |
| 6 | Atlassian | none: Atlassian MCP accepts CIMD | `http://127.0.0.1:8975/oauth/callback` (in the CIMD document; nothing to register) | none (public CIMD client) | pending: no recorded MCP sign-in (L6-WP06) |
| 7 | Hugging Face | MCP: CIMD, DCR fallback; native connector: OAuth app | `http://127.0.0.1:8975/oauth/callback` | relay env once the relay has a Hugging Face row | pending: relay has no Hugging Face row; no sign-in recorded |
| 8 | Discord | existing app, public client flag on | `http://127.0.0.1:8975/oauth/callback` | none (public) | pending: new app id not yet in `social.rs` (no WP assigned); no link recorded |
| 9 | X | native public client (PKCE) | `http://127.0.0.1:8975/oauth/callback` | none (public) | pending: new client id not yet in `social.rs` (no WP assigned); redirect not confirmed on the new app |
| 10 | LinkedIn | app with "Sign In with LinkedIn using OpenID Connect" | `https://auth.citrate.ai/oauth/linkedin/callback` | identity env `LINKEDIN_CLIENT_SECRET` | pending: relay routes deployed, no link recorded (L6-WP16) |
| 11 | OpenAI | none for keys (members bring their own); ChatGPT sign-in is Codex's own client | none | none | pending: nothing to register; dated when a release build records a run on a member's own key (L1) |
| 12 | Anthropic | none for keys; subscription sign-in needs Anthropic's approval (Q1) | none | none | pending: nothing to register; Claude Agent ships with API-key sign-in only (L6-Q1) |
| 13 | Google AI (Gemini) | none for keys; Gemini CLI sign-in uses the CLI's own client | none | none | pending: nothing to register; dated when a release build records a run on a member's own key (L1) |
| 14 | xAI | OAuth client for Grok Build, only if xAI offers third-party clients | `http://127.0.0.1:8975/oauth/callback` if a client is offered | relay env if confidential | pending: whether xAI offers third-party clients is not checked in this revision |
| 15 | Meta | none for keys (`provider_egress.rs` Meta entry) | none | none | pending: nothing to register; dated when a release build records a run on a member's own key (L1) |
| 16 | Cloudflare (L7 detail) | MCP: API server CIMD, product servers DCR; account linking per L7 (AR-E9.3) | `http://127.0.0.1:8975/oauth/callback` (CIMD and DCR) | per L7 | pending: no recorded MCP sign-in; account linking is L7's |
| 17 | Tailscale (L7 detail) | none for 0.6.0: an OAuth client only for the managed tailnet option (AR-E9.2) | none | per L7 | pending: own tailnet only at launch (owner decision); nothing to register |
| 18 | Vercel | none: Vercel MCP accepts CIMD without review | `http://127.0.0.1:8975/oauth/callback` (in the CIMD document; nothing to register) | none (public CIMD client) | pending: no recorded MCP sign-in (L6-WP06) |
| 19 | Stripe | none: Stripe MCP registers a public client by DCR | `http://127.0.0.1:8975/oauth/callback` (sent in the DCR request) | none (public DCR client) | pending: no recorded MCP sign-in (L6-WP06) |
| 20 | Apple | Developer ID Application certificate and notary API key (existing); associated domains for passkeys | none | release signing custody | pending: associated-domains file not checked in this revision |
| 21 | Windows | SSL.com EV code-signing certificate (cloud signing), citrate-core #49 | none | release signing custody | pending: deferred by the owner ("not now") |

### 2.1 GitHub

- **Portal:** https://github.com/organizations/CitrateNetwork/settings/applications (OAuth Apps).
- **Owner account:** a CitrateNetwork organization owner.
- **Registration:** the Citrate Core OAuth App. Its public client id is compiled as
  `GITHUB_CLIENT_ID` in `src-tauri/src/oauth_client/providers.rs`. Not the `CITRATE_AA_GITHUB_*`
  login federation app, and not the Homestead GitHub App (section 6).
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`. Device flow off.
- **Scopes:** requested at sign-in, not set on the portal: `repo`, `read:org`
  (`Service::default_scopes`). The GitHub MCP server (`https://api.githubcopilot.com/mcp/readonly`)
  takes the same OAuth App token; it does not support DCR, so this fixed client serves both.
- **Secret:** `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET` in `citrate-infra / identity.oauth-relay`,
  injected into the identity droplet `.env`.
- **Status:** configured, vaulted, implemented (L6-WP05), deployed on the relay. Not runtime-proven.
  Open: the review of the app's callback setting, and retiring the older Core secrets only after a
  release build has signed in through the relay and the time is recorded.

### 2.2 Google Cloud

- **Portal:** https://console.cloud.google.com/apis/credentials and the Google Auth Platform pages
  (branding, audience, data access) of the same project.
- **Owner account:** the account that administers the `citrate-core-support` project.
- **Registration:** one project; consent screen External; one Desktop client ("Citrate Core
  Desktop"). On the client, tick "Use this client for an AI-powered agent" so Google's Gmail and Drive
  MCP servers accept it, and enable `gmail.googleapis.com`, `gmailmcp.googleapis.com`,
  `drivemcp.googleapis.com`, plus the Drive, Sheets and Calendar APIs. Verification: sensitive scopes
  need Google's app verification; restricted scopes also need the security assessment. Owner
  decision L6-Q2: start the Gmail restricted-scope review now; submit once the final scope list and
  draft-only enforcement (L6-WP15) are merged.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`. A Desktop client accepts any loopback
  port, so there is nothing to type on the portal.
- **Scopes:** `drive.readonly`, `spreadsheets`, `calendar.events` (in the code today);
  `gmail.readonly`, `gmail.compose` (L6-WP15). `drive.readonly`, `gmail.readonly` and `gmail.compose`
  are restricted. `gmail.compose` can send mail: draft-only is enforced by application code, no
  Google scope provides it.
- **Secret:** `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` in the relay item once the relay has a
  Google row (citrate-identity). Google's installed-app rules treat a Desktop client secret as not
  confidential, but Citrate Core still embeds no client secret in a build (L6-WP05); the relay is
  the route, and the Google MCP servers need the secret on the token call.
- **Status:** configured; vaulted (`identity.oauth-relay`, `GOOGLE_CLIENT_ID` and
  `GOOGLE_CLIENT_SECRET`). The relay's `google` row is implemented in citrate-identity #99 (token,
  refresh and revoke; loopback redirect only), not deployed. The Desktop client's public id is not
  compiled into the release registry yet, so it reads "not configured" (`GOOGLE_NOT_REGISTERED`).
  Verification not submitted: until Google verifies the app, only the listed test users can
  connect.

### 2.3 Notion

- **Portal:** https://www.notion.so/profile/integrations.
- **Owner account:** the Citrate Inc. Notion workspace owner.
- **Registration:** a public integration (internal integrations only issue a static token).
  Capabilities: read content, and insert content for drafts. The Notion MCP server itself accepts
  CIMD and needs no registration; this integration serves the native connector.
- **Redirect URI:** `https://auth.citrate.ai/oauth/callback` (Notion refuses an http loopback; the
  bounce returns the browser to the loopback).
- **Scopes:** none on the authorize request; capabilities are set on the integration.
- **Secret:** `NOTION_CLIENT_ID` and `NOTION_CLIENT_SECRET` in the relay item.
- **Status:** configured, vaulted, deployed on the relay (2026-11-28). The release registry still
  has no Notion client id (`NOTION_NOT_REGISTERED`), so Connect reads "not configured" until the id is
  compiled in. Open: the integration's user-profile settings.

### 2.4 Slack

- **Portal:** https://api.slack.com/apps.
- **Owner account:** the Citrate Inc. Slack workspace admin.
- **Registration:** the Citrate Core app, App ID A0CM5JALP3R, token rotation on, MCP on. Slack's MCP
  server needs a registered app with a fixed id and has no DCR. Members outside the Citrate Inc.
  workspace need the app published in the Slack Marketplace, a separate approval for later, and
  each workspace admin can approve or block it.
- **Redirect URI:** `https://auth.citrate.ai/oauth/callback`.
- **Scopes:** user scopes only, `search:read.public`, `channels:read`, `channels:history`,
  `users:read`; no bot scopes (the relay refuses bot tokens). The consent-screen check on
  2026-11-28 found that the `v2_user` authorize endpoint takes these in `scope`; a request that sends
  them in `user_scope` fails. citrate-identity `docs/OAUTH_RELAY.md` still says `user_scope`; L6-WP14
  must send `scope` and that doc needs the same correction.
- **Secret:** `SLACK_CLIENT_ID` and `SLACK_CLIENT_SECRET` in the relay item.
- **Status:** configured, vaulted, deployed on the relay. The token exchange is untested. Open: the
  owner's policy answer on the identity permission once a QA install shows the granted scope string.

### 2.5 Linear

- **Portal:** none needed. Fallback only: https://linear.app/settings/api/applications.
- **Owner account:** the Citrate Inc. Linear workspace admin (fallback only).
- **Registration:** none. The Linear MCP server (`https://mcp.linear.app/mcp`) advertises CIMD and
  public token auth (matrix, checked 2026-11-28).
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, carried in the CIMD document.
- **Scopes:** `read` (the `/mcp/readonly` endpoint) or `read write`. Linear asks for re-auth at 25
  days; the app surfaces "sign in again" instead of retrying.
- **Secret:** none.
- **Status:** implemented as a pinned brand server (L6-WP07). Not runtime-proven.

### 2.6 Atlassian

- **Portal:** none needed. Fallback only: https://developer.atlassian.com/console/myapps/ (OAuth 2.0
  3LO app with redirect `https://auth.citrate.ai/oauth/callback`).
- **Owner account:** the Citrate Inc. Atlassian organization admin.
- **Registration:** none. The Atlassian MCP server v2 (`https://mcp.atlassian.com/v2/mcp`) accepts
  CIMD. An organization admin's domain allowlist can still block it per tenant.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, carried in the CIMD document.
- **Scopes:** the read and search `*:agent-interface` scopes plus `offline_access`; writes stay behind
  review. The Homestead 3LO scopes (`read:jira-work`) are a different family and are not MCP tokens.
- **Secret:** none.
- **Status:** implemented as a pinned brand server (L6-WP07). Not runtime-proven.

### 2.7 Hugging Face

- **Portal:** https://huggingface.co/settings/applications.
- **Owner account:** the Citrate Inc. Hugging Face organization admin.
- **Registration:** for the MCP server (`https://huggingface.co/mcp`) none: CIMD, falling back to DCR
  because its token endpoint lists only secret-based client auth (matrix quirk 5). For the native
  connector, the OAuth app already created.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`.
- **Scopes:** `read-repos` (`Service::default_scopes`).
- **Secret:** the client id and secret in the relay item once the relay has a Hugging Face row; the
  env names follow the relay's `{PROVIDER}_CLIENT_ID` and `{PROVIDER}_CLIENT_SECRET` rule and are fixed
  by the WP that adds the row.
- **Status:** configured, vaulted. The release registry reads "not configured" (`HF_NOT_REGISTERED`).
  Open: organization access.

### 2.8 Discord

- **Portal:** https://discord.com/developers/applications.
- **Owner account:** the Citrate Inc. Discord developer team.
- **Registration:** the app's OAuth2 public client flag must be on, so the PKCE exchange needs no
  secret (`social.rs`). A new app id (1575996666333499603) was issued on 2026-11-27; `social.rs` still
  has the old id 1543454988540444742. Replacing it is an L6 change to `social.rs` lines 1-340 with no WP assigned yet; L6-WP16 (LinkedIn) leaves the X and Discord paths unchanged.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`.
- **Scopes:** `identify`.
- **Secret:** none (public client).
- **Status:** configured. The Discord MCP endpoint is undocumented, so it is not a brand server.

### 2.9 X

- **Portal:** https://developer.x.com/en/portal/dashboard.
- **Owner account:** @CitrateNetwork.
- **Registration:** a Native App (public client, PKCE only). A new app (33685817) and OAuth client
  id were issued on 2026-11-27; `social.rs` still has the old client id. Replacing it is the same unassigned `social.rs` change as Discord's.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, which must be added to the app.
- **Scopes:** `users.read`, `tweet.read`.
- **Secret:** none (public client).
- **Status:** configured. Open: the redirect on the new app.

### 2.10 LinkedIn

- **Portal:** https://www.linkedin.com/developers/apps.
- **Owner account:** the Citrate Network company page admin.
- **Registration:** an app with the "Sign In with LinkedIn using OpenID Connect" product.
- **Redirect URI:** `https://auth.citrate.ai/oauth/linkedin/callback` (the relay's own callback,
  not the desktop loopback; `docs/LINKEDIN_RELAY_SPEC.md`).
- **Scopes:** `openid`, `profile`.
- **Secret:** identity env `LINKEDIN_CLIENT_ID` and `LINKEDIN_CLIENT_SECRET`.
- **Status:** configured, vaulted, deployed (identity LinkedIn routes). LinkedIn has no MCP server.

### 2.11 OpenAI

- **Portal:** https://platform.openai.com (Citrate's own QA keys only).
- **Owner account:** the Citrate Inc. OpenAI organization owner.
- **Registration:** none for members, who bring their own keys. ChatGPT sign-in inside Codex uses
  Codex's own client.
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** none in Citrate's infrastructure; a member's key stays in that member's keychain.
- **Status:** nothing to register. Citrate's two OpenAI projects have an enforced hard spend limit.

### 2.12 Anthropic

- **Portal:** https://console.anthropic.com (Citrate's own QA keys only).
- **Owner account:** the Citrate Inc. Claude Console organization owner.
- **Registration:** none for keys. Subscription sign-in for a third-party client needs Anthropic's
  approval (Q1); owner decision L6-Q1: Claude Agent ships with API-key sign-in only.
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** none in Citrate's infrastructure.
- **Status:** nothing to register. Open: Claude Console spend notifications.

### 2.13 Google AI (Gemini)

- **Portal:** https://aistudio.google.com (Citrate's own QA keys only).
- **Owner account:** the Citrate Inc. Google account that holds the QA key.
- **Registration:** none for keys. Gemini CLI sign-in uses the CLI's own client.
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** none in Citrate's infrastructure.
- **Status:** nothing to register.

### 2.14 xAI

- **Portal:** https://console.x.ai and https://accounts.x.ai.
- **Owner account:** the Citrate Inc. xAI team owner.
- **Registration:** an OAuth client for Grok Build, only if xAI offers third-party clients. Grok is
  not in the 0.6.0 ACP set (Hermes, Codex, Claude Agent, Gemini CLI, goose), so this row is for later.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, if a client is offered.
- **Scopes:** not checked in this revision.
- **Secret:** relay env if the client is confidential.
- **Status:** not checked in this revision.

### 2.15 Meta

- **Portal:** https://dev.meta.ai (the Meta Model API, `provider_egress.rs`).
- **Owner account:** the Citrate Inc. Meta developer account (QA key only).
- **Registration:** none for keys.
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** none in Citrate's infrastructure.
- **Status:** nothing to register.

### 2.16 Cloudflare (L7 detail)

- **Portal:** https://dash.cloudflare.com (account linking, L7).
- **Owner account:** the Citrate Inc. Cloudflare account owner.
- **Registration:** MCP: the API server (`https://mcp.cloudflare.com/mcp`) accepts CIMD; the product
  servers register by DCR. Account linking (OAuth or an API token) is L7's, AR-E9.3.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback` (CIMD and DCR).
- **Scopes:** per server; the API server reaches the whole Cloudflare API, so its review card lists
  that.
- **Secret:** per L7.
- **Status:** implemented as pinned brand servers (L6-WP07). Not runtime-proven.

### 2.17 Tailscale (L7 detail)

- **Portal:** https://login.tailscale.com/admin/settings/oauth (only for the managed tailnet option).
- **Owner account:** the Citrate Inc. tailnet owner.
- **Registration:** none for 0.6.0. Owner decision: members run their own tailnet at launch; an
  OAuth client is needed only if the managed tailnet option (AR-E9.2) is accepted after the
  blast-radius decision.
- **Redirect URI:** none.
- **Scopes:** none for 0.6.0.
- **Secret:** per L7.
- **Status:** nothing to register for 0.6.0.

### 2.18 Vercel

- **Portal:** none needed.
- **Owner account:** none.
- **Registration:** none. Vercel's MCP server (`https://mcp.vercel.com`) documents CIMD as
  review-free. Its rule that `logo_uri` is a PNG or JPEG under 100 KB is met: the CIMD logo is a PNG of
  about 16 KB.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, carried in the CIMD document.
- **Scopes:** `openid` (advertised).
- **Secret:** none.
- **Status:** implemented as a pinned brand server (L6-WP07). Not runtime-proven.

### 2.19 Stripe

- **Portal:** none needed. Team admins can turn MCP off per team in the Stripe Dashboard.
- **Owner account:** none.
- **Registration:** none. Stripe's MCP server registers a public client by DCR, once per issuer
  (sealed in `connection-dcr-<issuer-hash>`). Refresh tokens end 14 days after the first
  authorization. From 2027-01-11 Stripe MCP refuses full-access and non-agent API keys.
- **Redirect URI:** `http://127.0.0.1:8975/oauth/callback`, sent in the DCR request.
- **Scopes:** as advertised by the server.
- **Secret:** none.
- **Status:** implemented as a pinned brand server (L6-WP07). Not runtime-proven.

### 2.20 Apple

- **Portal:** https://developer.apple.com/account (Certificates, Identifiers and Profiles) and App
  Store Connect (notary API key).
- **Owner account:** the Citrate Inc. Apple Developer team account holder.
- **Registration:** the existing Developer ID Application certificate and notary API key; associated
  domains for passkeys (`public/.well-known/apple-app-site-association` on the site that serves the
  passkey relying-party domain).
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** release signing custody (docs/RELEASE.md), never the relay.
- **Status:** signing in use for releases; associated domains not checked in this revision.

### 2.21 Windows

- **Portal:** https://www.ssl.com (EV code-signing certificate, cloud signing).
- **Owner account:** the Citrate Inc. SSL.com account.
- **Registration:** an EV code-signing certificate with cloud signing, citrate-core #49. Azure
  Trusted Signing was ruled out on 2026-09-15.
- **Redirect URI:** none.
- **Scopes:** none.
- **Secret:** release signing custody (docs/RELEASE_WINDOWS.md), never the relay.
- **Status:** deferred by the owner ("not now").

## 3. CIMD document checklist (L6-WP03)

The document is published by citrate-landing at `https://citrate.ai/oauth/client/citrate-core.json`
(landing #269). On 2026-11-28 it answered 200, `application/json`, with:

- [x] `client_id` equal to its own URL (the `CIMD_CLIENT_ID` constant);
- [x] `redirect_uris` exactly `["http://127.0.0.1:8975/oauth/callback"]` (`OAUTH_REDIRECT_URI`);
- [x] `token_endpoint_auth_method` `none`, `application_type` `native`, grants
      `authorization_code` and `refresh_token`;
- [x] `logo_uri` a PNG under 100 KB (Vercel's rule);
- [x] no redirect on the URL (the apex redirect was removed in Vercel).

Rules for any change: the redirect list and `OAUTH_REDIRECT_URI` change in the same release, or
every CIMD server refuses the sign-in; never add a non-loopback http redirect; the document holds
no secret.

## 4. Relay env vars and rotation (L6-WP04)

The relay, its provider table and its deploy checklist are documented once, in citrate-identity
`docs/OAUTH_RELAY.md` (Rule 9). The env vars the owner fills:

| Var | Row |
|---|---|
| `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` | 2.1 |
| `NOTION_CLIENT_ID`, `NOTION_CLIENT_SECRET` | 2.3 |
| `SLACK_CLIENT_ID`, `SLACK_CLIENT_SECRET` | 2.4 |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | 2.2 (the Desktop client; not the identity sign-in client `CITRATE_AA_GOOGLE_*`) |
| `ASANA_CLIENT_ID`, `ASANA_CLIENT_SECRET`, `HUBSPOT_CLIENT_ID`, `HUBSPOT_CLIENT_SECRET` | 7 |
| `LINKEDIN_CLIENT_ID`, `LINKEDIN_CLIENT_SECRET` | 2.10 (LinkedIn routes, not the relay endpoints) |
| `OAUTH_RELAY` | `0` turns every relay route off (rollback) |

Hugging Face gets a row when the relay adds one. A missing pair makes the relay answer
503 `not_configured` without calling the provider.

Rotating a client secret:

1. Generate a new secret on the provider portal; keep the old one active if the portal allows two.
2. Replace the value in `citrate-infra / identity.oauth-relay` and read it back in 1Password.
3. Run the `op inject` step and recreate the identity service, exactly as in `docs/OAUTH_RELAY.md`.
4. Verify without printing a value: the presence check exits 0 and an unauthenticated `POST` to the
   provider's relay token path still answers 401.
5. Record a sign-in from a release build, then revoke the old secret on the portal and note the date
   on the row.

## 5. Catalog-key signing for the MCP subregistry (L6-WP08)

The procedure and the verifier's rules are in `docs/MCP_MARKETPLACE.md`. The owner's step:

1. Build the unsigned document: `node tools/mcp-mirror/build.mjs --sequence N --out DIR`, with N
   higher than the last published sequence. Review its diff in a PR.
2. Sign it offline with the catalog key (the Store catalog key and custody) using minisign, with a
   trusted comment that starts with `citrate-mcp-subregistry-v1`. The verifier accepts prehashed
   Ed25519 signatures only.
3. Publish the document and its `.minisig` side by side at
   `https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/store/v1/mcp-subregistry.json`
   (`SUBREGISTRY_URL`).

State on 2026-11-28: the catalog key slot is empty (the W0 key ceremony, owner decision D-2), so the
Marketplace shows "Signed catalog not available yet: signing key not issued" with the pinned brand
list, and the URL answers 403 because nothing is published.

## 6. Homestead is a separate registration

Citrate Homestead's connector broker has its own runbook, citrate-homestead
`.agentile/planset/2026-09-10-HOME-CONNECT/RUNBOOK.md`. Homestead uses a different broker host and port:
- Homestead web callback: `https://connect.citrate.ai/oauth/callback`
- Homestead desktop callback: `http://127.0.0.1:8717/oauth/callback`

Those are Homestead registrations (for example the Homestead GitHub App and its Atlassian 3LO and
HubSpot CRM apps), never Citrate Core's. A Homestead app is not evidence for a Core row, and a Core
redirect is never added to a Homestead app.

## 7. Brand servers that need a registration outside the 21 rows

From the L6-WP07 matrix; each needs an owner action before it can be a Core brand server:

- **Asana:** v2 moved to pre-registered MCP apps. The "Citrate Core" MCP app is registered with
  redirect `https://auth.citrate.ai/oauth/callback`, vaulted in `identity.oauth-relay`, and the
  relay's `asana` row is deployed (citrate-identity #59). Core pins it as a brand server with
  `Client::Relay` and a fixed row (`mcp_auth/registration.rs`); the app's public client id is not
  compiled in yet, so sign-in reports that reason. Not runtime-proven.
- **HubSpot:** a user-level MCP auth app (PKCE); the HubSpot account admin connects first.
  Registered with redirect `https://auth.citrate.ai/oauth/callback`, vaulted, relay row `hubspot`
  deployed (no revocation endpoint; single-use refresh tokens). Core state as for Asana. Not
  runtime-proven. This is not Homestead's HubSpot CRM app (section 6).
- **Figma:** join the MCP client catalog waitlist; nothing to register until Figma approves.

## 8. Keeping this runbook current

A WP that changes a redirect URI, a registration or a relay row edits this file in the same PR; the
lint fails if a redirect here no longer matches the code. The WP that proves a row at runtime writes
the date and its evidence (PR, run or recording) in the Verified column.

## 9. Engineering rules carried over from the 2026-08-29 draft

Rev 4 is a portal runbook; these rules from the earlier draft still bind the code and move to their
own docs as the WPs land:

- A provider token never enters the webview or app state; only connect facts (`connected`, scope,
  time) cross the bridge, and tokens live in the custody vault slot `connection-<id>`.
- A connection grants reach, not autonomy: every write (post, create, send) a connected tool
  proposes stops at the member's approval. Google Sheets appends use `valueInputOption=RAW`, so no
  formula runs.
- Webhooks (until `docs/WEBHOOKS.md`, L6-WP17, owns this): https endpoints only; each post signed
  with HMAC-SHA256 over the body under a per-endpoint secret shown once and sealed in the keychain,
  sent as `X-Citrate-Signature` with a timestamp and a replay window.
- Social identity binding follows `docs/adr/ADR-2026-08-30-social-identity-privacy-model.md`; a
  self-asserted handle is never shown as verified.
