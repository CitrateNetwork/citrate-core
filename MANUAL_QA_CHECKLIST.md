---
created: 2026-12-26
branch: docs/core-manual-qa-scorecard
author: Codex, directed by Larry Klosowski
status: active
---

# Citrate Core manual QA scorecard

Use one copy per build and platform. Start with P0, then cover each built-in place with the default settings and High Control enabled. Record the exact build when comparing macOS and Windows. Tests labelled preview or conditional apply only when that capability is present in the build.

| Run detail | Record |
| --- | --- |
| Tester, date, build version, commit and installer hash | |
| Platform, OS build, CPU, RAM, free disk, GPU count and drivers | |
| Fresh install or upgrade, previous version, viewport and display scale | |
| Network, two test account labels, node mode and relay type | |
| Flags, model and provider, installed tools, test group and cluster labels | |
| First launch, time to usable shell, memory idle and under load | |

## How to score

Record **Pass**, **Fail**, **Blocked**, **Unavailable in this build**, or **Not run**. Keep functional results separate from the UX scores. Score five dimensions from **1** to **5** for each feature and add one observation from the session.

| Dimension | What to score |
| --- | --- |
| Find | Could you locate the action and tell which settings or prerequisites mattered? |
| Use | Could you finish with a mouse and keyboard, with readable labels, clear controls and an accessible layout? |
| Trust | Did progress, permissions, account, network, data source and outcomes match reality? |
| Recover | Could you cancel, retry, undo, reconnect or understand the next step when something failed? |
| Finish | Did the typography, spacing, hierarchy, icons, colors and feedback make the page feel coherent with the rest of Orchard? |

**1** unusable or misleading. **2** usable only with help or a workaround. **3** task completed with noticeable friction. **4** clear and reliable. **5** obvious, accessible and easy to recover from. Record elapsed time and actions when they explain the score.

| Case ID | Result | Find | Use | Trust | Recover | Finish | Evidence, issue, or one improvement |
| --- | --- | --- | --- | --- | --- | --- | --- |
| | | | | | | | |

**P0** covers release and data integrity. Escalate cross-account content, a wrong account or network, an unapproved action, lost or duplicate data, an updater failure, or missing cancellation immediately. **P1** covers primary daily flows. **P2** covers secondary and optional surfaces. Exercise exits and denied actions with disposable test accounts and files. Use a designated test network for approved transaction, deployment, mint and bond tests. Keep credentials, recovery phrases, full account addresses and private chats out of QA evidence.

## P0 · Upgrade, identity and release

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| REL-01 | Install from the previously published macOS and Windows paths. Open, quit, reopen, and reboot a test machine. | Correct Citrate Core product, version, bundle or installer identity, and release channel. No recurring OS credential prompts. |
| REL-02 | Start on 0.6.9 and check the intended updater channel. Exercise a required update when the release candidate actually offers one. | Prompt names the target version, presents release notes and progress, survives download retry, and installs as an in-place upgrade. Check first launch after restart. |
| REL-03 | Before and after upgrade, compare account label, settings, groups, wallet balances, node data, local histories and downloaded models. | Data is available to its owner, with no duplicate install, forced enrollment or silent reset. |
| REL-04 | Try offline startup, interrupted download, insufficient space and an installer or update that fails standard verification in the test environment. | The current install remains usable and the next safe action is clear. The update does not install unverified bytes. |
| REL-05 | Test fresh sign-in, cached sign-in, cancel/back, rejected or expired callback, sign-out and sign-in as the second account. | Every screen shows the actual active account and membership. Returning to the first account restores only its data. |
| REL-06 | Check signed-out menu, membership/KYC status, wallet linking, unlocked/locked states, node enrollment and each available next-step link. | Status copy explains what is complete, what still requires action, and what the application can verify. |
| REL-07 | Tap a deep link cold and warm, while signed out and signed in, and return to the previous page. | Correct app and destination open once. Prompts and external links make the destination clear. |
| REL-08 | Test stale local draft, draft save failure, sign-out, update retry and restart in an isolated profile. | Draft handling follows the current build's behavior and warnings. Sign-out removes access to the previous account’s private material. |
| REL-09 | Test multiple windows, normal quit, OS shutdown, and a restart after a crash. | App and owned processes stop within the expected grace period. The next launch has no duplicate daemon, locks, or repeated keychain prompts. |

## P0 · Node reliability, Windows Groups, and Grove

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| NODE-01 | Start a node with a current profile, a catching-up profile, and a temporarily unavailable connection. Capture local, peer and RPC heights. | Synced, catching up, unknown and network disagreement reflect actual readings and freshness. A single stale public view has an understandable effect. |
| NODE-02 | On an authorized producer profile, watch first boot, warm boot, restart and pause/recovery. Use an observer to verify at least one locally produced block hash where production is enabled. | UI distinguishes enrollment, arming, live production, pause and reward eligibility. A message saying enrolled is insufficient evidence of production. |
| NODE-03 | Interrupt a test connection, introduce a real lag in the test environment, then recover. | Remaining wait time and last check are useful; the process stays stable during retry and resumes only when conditions permit. Compare peak memory with idle. |
| NODE-04 | Open Node Status, Machines, Services and Advanced. Test start/stop/restart, first/last activity, peer visibility, resource limits, network selection, old network data and the log export. | Changes and errors appear once. Units and service names are consistent, and a stale selection does not mask the active network. |
| WIN-01 | On Windows, open Groups from a cold app, reopen repeatedly, quit normally and relaunch. Repeat after an interrupted app exit. | Native Groups either opens or gives one actionable error. Confirm no repeated “already running” and no missing `member.sock` loop. |
| WIN-02 | Compare model hardware detection against Windows and vendor tooling. Use Kurt's dual GTX 1080 case if available. | Each GPU and its memory are represented accurately. Any backend limit or fallback is explained rather than implied by a single total. |
| GROVE-01 | From Groups, enter Grove, leave and return via persistent navigation. Open the web game on the released build. | The Grove entry is findable after initial setup, works from keyboard and points at the intended game origin. |
| GROVE-02 | Use an eligible and an ineligible account. Open ownership readback, verify state, inspect mint prepare, cancel, retry, and use an explicitly authorized test mint if available. | Correct wallet/network and actual ownership are shown. Approvals are separate from navigation. Pending, included, failed, already owned and no longer eligible are distinguishable where observable. |
| GROVE-03 | On the separate pairing preview with matching QA Core, issue a code, pair, reload or reconnect, revoke in Core, and test an expired code and account switch. | Pairing matches the active account and origin. Old status stops on switch/revoke. No wallet action happens during pairing. |
| GROVE-04 | On a build advertising Grove chat, select a test group in Core. A and B exchange messages, compare both native histories, remove B, and try again. | History is consistent and access disappears on removal, sign-out and revocation. In the current pairing preview, mark this unavailable. |
| GROVE-05 | On a build advertising Grove DMs, exchange messages as A and B, then switch or revoke one account. | Only the two participants can read or send. Switching accounts clears the view. In the current pairing preview, mark this unavailable. |
| GROVE-06 | On a build advertising Grove Companion, start a scoped run, observe progress, press Stop, and attempt to access the run from the other account. | Stop ends the actual run, no unrelated chats or tools appear, and only the owning session can act. In the current pairing preview, mark this unavailable. |

## P1 · Orchard shell and newcomer path

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| UI-01 | Start from an empty profile. Follow the welcome and setup path as a newcomer, without instructions from a teammate. | The next useful action remains obvious and back, skip and resume do what they say. Note unexplained terms. |
| UI-02 | Visit Agent, Groups, Node, Marketplace and Settings from every common entry point. Use Back, external links and any shown keyboard shortcuts. | Location and selected tab stay coherent. Record clicks to Chat, Join group, Models, Grove and Node Status. |
| UI-03 | Collapse and reopen all displayed sidebars, inspectors and navigation rails. Resize to the supported minimum and a large window; check high display scale. | Layout remains readable, chat input and primary actions stay reachable, and saved layout behaves predictably. |
| UI-04 | Use dark and light appearance where offered. Tab across the shell, forms and dialogs. Test Escape, focus restoration, scrolling, reduced-motion settings and screen reader labels. | Visible focus, contrast, sensible reading order and accessible names. No clipped dialogs or focus traps. |
| UI-05 | Compare default and High Control navigation, with ALF enabled and disabled where applicable. | Hidden surfaces appear only in relevant modes. Returning to the default mode keeps the user on a reachable page. |
| UI-06 | Try all displayed identity and personalization options, including custom image upload and fallbacks where offered. | Allowed PNG/JPEG/SVG formats and invalid or oversize files behave as described. Flag unavailable options honestly. |

## P1 · Agent, models, Gallery and tool controls

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| AG-01 | Agent → Chat. Send, stream, stop, retry, copy and switch conversations. Reopen after restart and return to the latest response. | Responses and control states match the running model. Stop ends work. Drafts, scroll position and history recover predictably. |
| AG-02 | Exercise local and authorized hosted models, provider selection, model-not-running, timeout, cancellation and a long prompt. | App names the provider and the local/remote boundary accurately; no hidden provider fallback or confusing progress. |
| AG-03 | Start and stop a real Hermes turn and inspect Events, Approvals, Records and notifications from another window. | Requested changes are explained, approval/deny works, stopped/failed/completed states follow the actual job. |
| AG-04 | Open Agents, compare Hermes and any available Codex, Goose or agent-node entries. Test a Codex/Gemma session and an incompatible combination. | Runtime, model, setup requirements and unavailable actions are legible. Document metadata errors, OS limits and restart state. |
| AG-05 | Agent → Work, Setup, Journal and Learn. Create and reopen a test work item, inspect a plan, try a tool call, edit an entry, export a dated journal, and review learned state. | Labels and recent records map to the actual action, session or files. Unavailable journal, skill or learning data has a clear empty state. |
| AG-06 | Install, download, verify, activate, stop and remove a disposable model. Run a local prompt after restart. Exercise low disk and incomplete download. | Actual progress, disk needs, checksum and local readiness are clear. Partial files are not reported as ready. |
| AG-07 | Generate an image from a supported local path in chat. Try an unsupported model/backend and a missing dependency. | The chosen model runs when its engine is present. Missing engine or backend identifies the missing component and next action. |
| AG-08 | Open Gallery on empty, populated and returning visits. Inspect a generated image, use available image actions, switch accounts, and retry a failed image. | Only real outputs of the correct account appear with predictable ordering, loading and errors. Verify metadata and file persistence where displayed. |
| AG-09 | Exercise voice input/output, speech, microphones and model controls where exposed. Deny the OS prompt and then restore it. | Actual device and permission state matches the UI. Keyboard-only flow stays usable. |
| AG-10 | Settings → Agent → Switches, Details, Records. Walk through Models, Providers, Escalation, MCP, Web, Terminal, Budgets and Personas. | Every toggle explains its effect. Deny/allow boundaries, remembered settings and audit records agree. |
| AG-11 | Test skill discovery, marketplace trust indicators, activation, revoke, and any visible research, export or registry action. | Provenance and permissions are understandable. Unavailable installation, signing or registration does not look successful. |
| AG-12 | Try Web/Search, a local SearXNG configuration if available, and a denied or disconnected search. | The active tool and source are visible; cancellation, timeout, citations and privacy behavior match the request. |

## P1 · Groups, people, connections and training

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| SOC-01 | Create or join a test group. Compare group list, names, roles, roster, unread counts/search and Alerts on both accounts. | Group visibility and permissions match membership. Empty, offline and disconnected states give a useful next action. |
| SOC-02 | Send, reply, mention, pin, copy, retry and use any emoji controls actually present. Compare ordering, local sender echo, new replies and notification navigation. | Messages arrive once, retain attribution and timestamps, and are accessible after relaunch where retained history is enabled. |
| SOC-03 | Share files using drag-and-drop and the picker where available. Use invalid, oversize and interrupted transfers. | Progress and receipts agree across both peers, and only authorized members see the file. Score the picker separately when present. |
| SOC-04 | Create and accept an invite, test expired and revoked links, offboard a member, and compare permission/status on two devices. | Invite expiry and retry are clear. Group membership and data access change when the authoritative decision lands. |
| SOC-05 | Open Members, profiles, social links, Community and Alerts. Exercise self/other pages, privacy, search and empty lists. | Identity is attributed accurately. Internal and external links have the expected behavior and approved audience. |
| SOC-06 | Node → Machines. Pair, disconnect and relink on same-LAN and approved remote paths. Check cluster topology, data age, device/peer health and roster privacy. | Endpoints and reachability are real, timeouts actionable, and private membership does not appear on unrelated views. |
| SOC-07 | Settings → Connections. Try any available GitHub, Hugging Face, LinkedIn, X, Google, Notion, Slack, Discord, Tailscale and webhook entries. On each available entry, connect, cancel, expire auth, revoke and reconnect. | Presence is verified on the build. Launch, callback, scopes, linked identity and disconnect agree with the provider. Score each connector separately. |
| SOC-08 | Compare relay modes, LAN and cross-account mesh on approved networks. Reconnect after Core or relay restart. | Connection freshness is explicit. Messages resume without duplication and isolated peers are distinguishable. |
| FL-01 | Groups → Train together → Matches, Live round and Open a round. Test owner and worker entry, coordinator status, wait, disconnect and resume. | Participants, inputs, current phase, health and timestamps are understandable without an explanation from the engineer. |
| FL-02 | Visit Datasets, Adapters and Payouts. Select allowed training data, test missing consent, join/leave, assign compute, and check LoRA or adapter results where available. | Source, permission, upload progress, model or adapter identity and payout eligibility match the backend. |
| FL-03 | Open ALF with and without feature access. Test enrollment, dashboard, worker or fleet status and return navigation. | Availability, role, and observed hardware/network status are explained by the UI. |

## P1/P2 · Storage, wallet, Marketplace and settings

| ID | Walkthrough | Expected evidence |
| --- | --- | --- |
| DATA-01 | Node → Storage → Files, Memory, Pins and Backup. Create/import a disposable file, open/download, search, pin/unpin, export and restore a test backup. | File provenance, actual store, limits, and failure handling are clear. Restored data appears under the intended account. |
| DATA-02 | Share a file by CID/cluster where offered. Compare reachability, local space, remote retrieval and absent services. | A local pin is distinguished from network availability. Data protections and confirmation match the action. |
| WAL-01 | Wallet balance, status, address display/copy, receive, activity and explorer links. Compare test data and network. | Units, freshness, addresses shown to the member and success/failure states are correct. |
| WAL-02 | Test send or contract approval on a designated test network. Inspect preview, deny, cancel and approve a permitted test action. | The human ceremony shows account, network, amount, recipient and intent. Results track confirmed outcomes accurately. |
| WAL-03 | Open Node Rewards, membership/bonding, claims and faucet where enabled. Test eligible, ineligible, pending and unavailable states. | UI distinguishes producing blocks, earning, eligibility, queued claims, and paid rewards. No implied accrual or success. |
| MKT-01 | Marketplace → Models, Apps, MCP and Connected. Inspect a catalog entry, provenance, install/remove, install failure and an update where offered. | Available/local/installed/deprecated states refer to real items, and permissions and risks are visible before installation. |
| MKT-02 | Install or connect a permitted MCP tool from the catalog. Verify tool discovery, call, revoke, error and re-enable. | Trust/permissions, tool availability, and revocation match actual configured state. |
| SET-01 | Settings → Account, Connections, API, Keys, Billing, Privacy and App. Check the actual sections shown by the build. | Each item routes to the expected settings, validates inputs and gives useful save/restore feedback. |
| SET-02 | Settings → Work and available mode controls. Set a workspace, test a missing/read-only path and restart. | Scope is legible and applied to the intended operation. Changes persist and failures do not masquerade as success. |
| SET-03 | Use available diagnostics, service logs, privacy/export, update check and reset controls in a test profile. | Redacted export, visible progress, explicit confirmation and a clear recovery path. |
| SET-04 | Exercise app auth, web/terminal/data permissions, auto-approval or spend limits, API tokens and logs with an authorized test account. | Accurately documents scope and records decisions. Revoked or expired credentials lose access. |

## P2 · Installed tools inventory

Run `tools/list` and save the observed names with the build. The rows below are the built-in Node MCP and gated Hermes tools declared by the reference source. For each tool, try a representative input, invalid input, a denied/read-only invocation where appropriate, and check the observed result against the documented source. Enumerate marketplace-installed tools and external agent tools separately because their names and availability depend on the host. Use standard known-good vectors only for functional verification of signing or proof features.

| Tool area | Built-in tools to score individually | Manual verification |
| --- | --- | --- |
| Node and chain | `node_status`, `chain_head`, `dag_stats`, `get_balance`, `chain_call`, `estimate_gas`, `get_logs` | Compare against the intended network, document fresh/stale data, and test no-node and invalid parameters. |
| Read-only helpers | `precompile_table`, `precompile_call`, `ed25519_verify`, `agent_precompile_encode`, `agent_precompile_decode` | Compare returned shape and output to documented benign examples and established correctness vectors. |
| Wallet, memory and device | `wallet_info`, `address_book`, `memory_search`, `devices_list`, `pins_list` | Confirm the intended account and tenant, test missing data, and compare with the native UI. |
| Collaboration reads | `groups_list`, `cluster_status`, `cluster_peers`, `cluster_devices`, `invites_list`, `request_status` | Compare scoped members, reachability, invitations and approval state with the corresponding Core surfaces. |
| Collaboration actions | `cluster_join`, `cluster_share`, `invite_create`, `invite_revoke`, `pin_add` | Inspect the approval, approve or deny a disposable operation, and verify the actual outcome and audit record. |
| Approval and funds | `tx_propose`, `deploy_propose`, `anchor_propose`, `faucet_request` | Check scope and approval, deny first, and use a test network for any authorized side effect. |
| Hermes sessions, when enabled | `hermes_session_list`, `hermes_session_events`, `hermes_session_send`, `hermes_session_stop` | Verify session scope, pagination, approval for writes, terminal event after Stop and unavailable-sidecar errors. |
| Grove QA native connection | Pair, status and unpair; actions on the separate native Grove tools only where advertised | Match the intended origin and account, check one-time codes and revoke unused approvals. |
| External and marketplace runtimes | Enumerate from the live Agents and marketplace catalogs and each connected server | Record runtime, version, permissions, setup, tool description, approval controls, normal output, stop/cancel, uninstall or revoke. |

## Wrap-up

| Item | Record |
| --- | --- |
| Cases passed, failed, blocked, unavailable and untested | |
| Top three failures or room-for-improvement items | |
| Fastest and slowest primary tasks, with steps and elapsed time | |
| Release-blocking issues, reproductions and expected fixes | |
| macOS versus Windows differences worth follow-up | |
| Retest owner, build or commit, and due date | |

Source inventory: `src/shell/places.ts`, `src/shell/routes/`, `src/surfaces/`, `src-tauri/src/node_mcp_tools.rs`, `src-tauri/src/node_mcp_hermes.rs`. Baseline for route and tool coverage: Core GitHub main `2c5d2051ee50`. Reference acceptance procedures: [macOS](docs/MACOS_ACCEPTANCE.md), [Linux](docs/LINUX_NATIVE_ACCEPTANCE.md), [Windows build](docs/release/WINDOWS_BUILD.md), [updater](docs/UPDATER_E2E.md), [Connections](docs/CONNECTIONS_RUNBOOK.md) and [Node MCP](docs/NODE_MCP_SERVER.md).
