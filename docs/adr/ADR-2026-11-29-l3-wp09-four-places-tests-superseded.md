---
created: 2026-11-29
branch: feat/v60-l0-wp08a-four-places-lift
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md L3-WP09; lanes/L0_INTEGRATION_SEAMS.md L0-WP08)
---

# ADR 2026-11-29: six-place route tests superseded by the four-place table (L3-WP09)

## Context

L3-WP09 (reference diff #1035, lifted by L0-WP08a #1047) replaces the six-place navigation (Hermes,
Groups, Wallet, Node, Store, Settings) with four places (Agent, Groups, Node, Marketplace) and the
Settings gear. Hermes › Controls becomes Settings › Agent, Groups › Rounds becomes Groups › Train
together, Wallet becomes the Node tab Node › Wallet, Cluster becomes Node › Machines, and Store
becomes Marketplace. Nothing is deleted: every string the 0.5.9 router accepted still resolves
(`every_0_5_9_routable_string_resolves` in `src/shell/places.v060.test.ts`).

Twenty-three tests were named after the six-place table. Their assertions moved to the new table in
the same test, so their names now state something false and were renamed. The `lq / ratchet` rule
counts a rename as a removal of the old name.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: every removed name is replaced one for one in the same file, and the PR
adds tests on top (`places.v060.test.ts` +8, `placeView.render.test.tsx` +1 `Setup is the setup
checklist page`, `runUserSkill.store.test.ts` +2).

Removed tests, and what replaces each (same file unless named):

`src/fl/flFoundation.test.tsx` (L8):
- `navigation keeps five places plus Settings` is replaced by `navigation keeps four places plus Settings`.

`src/shell/actions/l3/characterization/places.characterization.test.ts` (L3-NAV characterization; `ci/characterization.d/l3.json` updated with it):
- `six_places_in_order` is replaced by `four_places_plus_settings_in_order`.
- `unknown_route_falls_back_to_hermes_chat` is replaced by `unknown_route_falls_back_to_agent_chat`.

`src/shell/placeView.controlsWeb.test.tsx`:
- `with search on and no SearXNG program, the hint points to Web search in Hermes › Controls, not Settings` is replaced by `with search on and no SearXNG program, the hint points to Web search in Settings › Agent, not account Settings`.

`src/shell/placeView.render.test.tsx`:
- `shows Chat, Journal, Work, Learn, Controls with Chat selected on the old dashboard route` is replaced by `shows Chat, Work, Setup with Chat selected on the old dashboard route; Journal and Learn in high-control mode`.
- `Controls has three depths as sub-tabs, Switches selected on hermes/controls` is replaced by `Settings › Agent (the old Controls) has three depths as sub-tabs, Switches selected on hermes/controls`.
- `shows Chat, Rounds, Members, Cluster, with Groups and Alerts under Chat` is replaced by `shows Chat, Members, Train together, with Groups and Alerts under Chat`.
- `is the Wallet surface with no tab strip` is replaced by `is the Wallet surface, now a Node tab`.
- `shows Status, Services, Storage, Rewards, Advanced with Status selected on the old node route` is replaced by `shows Status, Machines, Storage, Wallet with Status selected on the old node route; Services, Rewards, Advanced in high-control mode`.
- `shows Apps and Models; the old commissary and models routes open them` is replaced by `shows Models and Apps; the old commissary and models routes open them`.
- `lists the five places then Settings, and nothing else` is replaced by `lists the four places then the Settings gear, and nothing else`.

`src/shell/places.test.ts`:
- `are Hermes, Groups, Wallet, Node, Store, then Settings` is replaced by `are Agent, Groups, Node, Marketplace, then Settings`.
- `Hermes has Chat, Journal, Work, Learn, Controls` is replaced by `Agent has Chat, Work, Setup, Journal, Learn (Journal and Learn in high-control mode)`.
- `Groups has Chat, Rounds, Members, Cluster for everyone, and ALF only for ALF members` is replaced by `Groups has Chat, Members, Train together for everyone, and ALF only for ALF members`.
- `Node has Status, Services, Storage, Rewards, Advanced, and Storage holds Files, Memory, Pins` is replaced by `Node has Status, Machines, Storage, Wallet, Services, Rewards, Advanced, and Storage holds Files, Memory, Pins`.
- `Store holds Apps (the Commissary) and Models` is replaced by `Marketplace holds Models and Apps (the Commissary)`.
- `AI providers, Escalation and spend, MCP servers, Web search, Terminal, Budgets and Personas land on Hermes › Controls › Details` is replaced by `AI providers, Escalation and spend, MCP servers, Web search, Terminal, Budgets and Personas land on Settings › Agent › Details`.
- `the Controls panel section (settings/hermes) lands on Hermes › Controls` is replaced by `the Controls panel section (settings/hermes) lands on Settings › Agent`.
- `Switches, Details and Records are sub-tabs of Controls, Switches first` is replaced by `Switches, Details and Records are sub-tabs of Agent, Switches first`.
- `each depth is a canonical route on Hermes › Controls` is replaced by `each depth is a canonical route on Settings › Agent, and its 0.5.x route opens it` (stricter: it also checks the 0.5.x route).
- `an unknown route is not routable and shows Hermes › Chat` is replaced by `an unknown route is not routable and shows Agent › Chat`.

`src/shell/sidebarIa.test.tsx`:
- `leads with Hermes (the home: chat + widgets)` is replaced by `leads with Agent (the home: chat + widgets)`.
- `has five places plus Settings (was 11 top-level items)` is replaced by `has four places plus the Settings gear (was 11 top-level items)`.

The old names describe the navigation being replaced, so the names change rather than the old names
being kept with the new assertions. The compatibility guarantee the old tests implied (every old
route still opens its surface) is now pinned directly by `every_0_5_9_routable_string_resolves`,
`no_route_resolves_to_deleted_surface` and `moved_routes_keep_their_surface_and_its_0_5_x_route`.

## Consequences

On #1047, `lq / ratchet` needs the `ratchet-adr` label and this file's path,
`docs/adr/ADR-2026-11-29-l3-wp09-four-places-tests-superseded.md`, in the PR body. No ratcheted
count goes down, and no tripwire in `.agentile/coverage/tripwires.json` names a removed test.
