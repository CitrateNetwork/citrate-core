---
created: 2026-10-01
branch: hup/n4-search-decide (updated on hup/n7-components-unpack-searxng, 2026-10-04; on feat/064-search-autoinstall, 2026-12-18)
author: Larry Klosowski + Claude Opus 5.5
status: active
---

# Hermes web search, page reading and decide() (HUP-S5.2, S5.3)

The tools run in the Hermes sidecar (citrate-agent-runtime, branch `hup/n4-search-decide`):
`agent-search` (`web_search`, `read_url`, the SearXNG supervisor), `agent-loop::decide` (the
System-1 slot) and the sidecar routes `POST /decide`, `GET /decide/stats`, `POST /decide/outcomes`,
`GET /search/status`. The runtime docs are `agent-search/README.md` and `agent-loop/DECIDE.md`.
This page covers what citrate-core owns: the member's choices and how they reach the sidecar.

## Settings › Web search & decisions

| Choice | Default | Effect when on | Leaves the machine |
|---|---|---|---|
| Let Hermes search the web and read pages | **on** for a member who never saved these settings (0.6.4; off and hidden on Windows until proven); a saved choice is kept | sessions get `web_search` and `read_url` (untrusted output: the session is tainted after a call) | the page fetch; SearXNG forwards queries to its engines |
| SearXNG program | the one Core installs on this computer (0.6.4, docs/SEARXNG_ON_DEVICE_INSTALL.md); a path the member sets wins | the supervisor starts it on loopback on first search | (as above), plus the one-time install downloads from GitHub and PyPI |
| How pages are read | on this machine | Jina Reader: the URL goes to r.jina.ai | with Jina, every URL read |
| Use TypeSafe Jev on listed sites | off | `decide()` may use Jev for those https origins, never with a session cookie or in attach mode | the question, options and page snapshot for those sites |
| Also for non-website choices | off | Jev may answer routing and ranking choices too | the question and options |

Core stores the choices in `<app data>/hermes/web-settings.json` (`hermes_web.rs`,
commands `hermes_web_settings_get` / `hermes_web_settings_set`, main window only) and passes them as
`CITRATE_HERMES_*` variables when it next starts Hermes. With a first-run default Core passes
`CITRATE_HERMES_SEARCH=1`, the path the on-device SearXNG will have (`CITRATE_HERMES_SEARXNG`) and,
until it is installed, its setup status file (`CITRATE_HERMES_SEARXNG_SETUP`), so a search during
setup says "Setting up web search on this computer, about a minute" instead of "not installed". Only the variables on `SIDECAR_ENV_KEYS` can pass, so these settings can
never override the control bind, the bearer file or the capsule folder.

Keys are files the member chooses (core passes the path and never reads or returns the key).
Keeping them in the custody vault is pending owner sign-off.

## Pending owner sign-off

Conservative placeholders; the defaults change nothing for members:

- Key custody (above): member-chosen key files today, the custody vault later.
- The Jev endpoint and model come from the `system1-agents` adapter; confirm the vendor and its
  terms before any member opts in.
- The decision metering log `<app data>/hermes/decisions.jsonl` (on only with search or Jev, no
  content): retention and rotation.
- The `read_url` and SearXNG limits listed in `agent-search/README.md`.

## Not done here

- 0.6.4: Core installs SearXNG on the member's computer from pinned upstream parts when Hermes
  starts with search on, or when the member turns search on (docs/SEARXNG_ON_DEVICE_INSTALL.md).
  Runtime-proven on macOS arm64, Linux x86_64 and Linux aarch64 (`searxng-on-device`, 2026-12-19).
  On Windows the workflow failed, so web search is off and hidden there until it passes (lead
  decision 3); a SearXNG path the member sets still works.
- US-5.2 AC2: SearXNG loads only a named list of engines (`agent-search/README.md` in the
  runtime: five general web engines by default, pending owner sign-off), never its own default
  list. AC2's "no third-party search without opt-in" is read as the third-party services (Jina
  Reader, Jev), which stay opt-in; the local SearXNG is on by default per the owner's 2026-12-18
  decision (docs/SEARXNG_ON_DEVICE_INSTALL.md, section "Default on").
- The managed browser (HUP-S5.1) does not call `decide()` yet, and the activity monitor does not
  render the decide metering yet.
- The Jev adapter has been exercised only against a loopback stand-in; no TypeSafe key is held.
