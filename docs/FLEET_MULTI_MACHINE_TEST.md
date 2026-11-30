---
created: 2026-10-01
branch: hup/n5-fleet-rest
author: Larry Klosowski + Claude Opus 5.5
status: ready for the DGX team and a person at each machine; not yet run across machines (0.6.0 runtime checks added 2026-11-30, not yet run)
updated: 2026-10-04 (hup/n7-cluster-mesh-prereqs, multi-group daemon + group links)
wp: HUP-S8.1, HUP-S8.2, HUP-S8.3 (US-8.1), S8.4 prep; L7-WP21 part a (0.6.0 runtime checks)
updated_0_6_0: 2026-11-30 (feat/v60-l7-wp21a-runtime-checks)
companions:
  - docs/FLEET_WIZARD_RUNBOOK.md (what each wizard step does)
  - docs/CLUSTER_CROSSMACHINE_SOAK_RUNBOOK.md (env knobs, firewall, network prerequisites)
  - citrate-cluster scripts/soak/DEVICELINK_MULTI_MACHINE.md (the same proofs without the app, no sign-in)
supersedes: docs/CLUSTER_DEVICELINK_TWO_MACHINE_TEST.md for builds that include hup/n5-fleet-rest
---

# Fleet: the two- and three-machine test with the app

## 0.6.0: L7 runtime checks, pairing over a private link (macOS, Linux, Windows)

These are the L7 checks only a person at real machines can run. Unit tests and CI cover the logic;
nothing here is proven until a row below has a result, a date and who ran it. Each check names the
code it exercises, so a failure points at one place.

Run them with a signed 0.6.0 build that includes the PRs named in each check. Checks marked
**pending** need a PR that is not on main yet; skip them until it is.

### Setup

- Two machines, A and B, signed in as the same member. Run each check on these pairs where you can:
  Mac and Linux, Mac and Windows, Linux and Windows.
- For the tailnet checks, both machines run Tailscale signed in to your own tailnet, and B is on a
  different network from A (for example a phone hotspot).
- Never set `CITRATE_CLUSTER_*` variables for these checks. Pairing does not use the mesh.
- To see which addresses Citrate Core listens on for pairing (port 4210):
  - macOS: `lsof -nP -iTCP:4210 -sTCP:LISTEN`
  - Linux: `ss -ltnp 'sport = :4210'`
  - Windows (PowerShell): `Get-NetTCPConnection -LocalPort 4210 -State Listen`

### Checks on what is on main

| # | Check | How | Expect | Code |
|---|---|---|---|---|
| C1 | Pair on one local network | A: Cluster, Add a machine. B: Cluster, Join with a link, paste A's link (or scan the QR), Pair with this machine. | Both screens show the same six-digit code. B shows "Paired with A". A lists B within about 3 seconds without touching anything. | `fleet.rs` pairing listener and client, `fleet_pairing.rs` (L7-WP02, WP03) |
| C2 | Pair over your own tailnet across two networks | As C1, with B on the other network. | The link's addresses include A's tailnet address (100.x.y.z). Pairing succeeds as in C1. | `fleet::candidate_ips` with Tailscale LocalAPI or CLI (L7-WP03, WP06) |
| C3 | Pairing listens on private addresses only | While A shows a link, run the listener command above on A. | Port 4210 (TCP) on A's LAN and tailnet addresses only. Never `0.0.0.0`, `*`, `::` or a public address. | `net::private_links`, `fleet::bind_pairing_listeners` (L7-WP03) |
| C4 | A taken port is said plainly | On A, hold 4210 on A's LAN address first: `python3 -c "import socket,time; s=socket.socket(); s.bind(('<A LAN address>', 4210)); s.listen(); time.sleep(600)"`, then Add a machine. | The sheet says port 4210 is taken and the link uses another port; pairing still works on one network. | `pairingPortNote`, `fleet.rs` fallback bind (L7-WP03) |
| C5 | A link works once, also after a restart | Pair B with a link. On A, Remove B, then paste the same link on B again. Quit and relaunch A, open Add a machine on A (this starts the pairing listener), and paste the old link on B once more. | Never paired again: B says the other machine refused the pairing (or, if A's listener already stopped, that it could not reach A). | `fleet_pairing.rs` single-use ledger on disk (L7-WP02) |
| C6 | The firewall prompt | First Add a machine on a fresh install. macOS: the "accept incoming network connections" prompt for Citrate Core. Windows: Defender Firewall prompt. | Allow (Windows: Private networks only) and C1 works. If denied, B's join says it could not reach A at any address. | OS firewall, `clusterBoard.joinOutcome` |
| C7 | Codes catch the wrong machine | Pair B, then on A compare the code shown with B's. | Codes match. If they ever differ, A offers Remove (the "different machine used the link" text). | `fleet_pairing::confirmation_code`, `clusterBoard.CODE_MISMATCH` |

### Checks that wait on a PR (pending)

| # | Check | Waits on | Expect |
|---|---|---|---|
| P1 | A network that comes up while a link is shown | core #1058 (WP03c), #1183 (WP03d) | Turn Tailscale on while A shows a link: A shows a new link that includes the tailnet address and says the network changed. Turning on a network that adds no address makes no new link. |
| P2 | Firewall reading | core #1074 (WP04a), #1080 (WP04b) | The firewall hint names this OS's firewall state for ports 4210 and 4211-5234 truthfully, or says it is unknown. It never reports allowed when the firewall blocks all incoming connections. |
| P3 | WARP as the link | core #1162 (WP17a) | With Cloudflare WARP on and Tailscale off, `net_status` reports `warp` with the WARP address. With both on, Tailscale's own addresses are never reported as WARP. |
| P4 | The link choice | core #1164 (WP08a), #1213 (WP08b) | "Connect my machines" shows the four choices, own Tailscale preselected and the Citrate-managed network disabled with its reason. Choosing runs no Tailscale command. |
| P5 | Machines find each other without an address | core #1098, #1187, #1205 (WP07b/c, WP05a), then the AddPeers wiring and the cluster-daemon pin (WP07d, WP22) | Two linked machines on one tailnet mesh with no `CITRATE_CLUSTER_BOOTSTRAP` set. |
| P6 | Post-quantum links | L7-WP12 (needs core #1087 and L9-WP16 part 2) | A packet capture shows the hybrid handshake before any group data. Until then every screen says "not post-quantum yet" and never claims post-quantum. |

### Results

| Check | Pair (A / B) | Build | Result | Date | Who | Notes |
|---|---|---|---|---|---|---|
| C1 | | | | | | |
| C2 | | | | | | |
| C3 | | | | | | |
| C4 | | | | | | |
| C5 | | | | | | |
| C6 | | | | | | |
| C7 | | | | | | |

## 0.5.x: the mesh test with CITRATE_CLUSTER_* (until L7-WP21 part b)

This is the US-8.1 run with real people at real machines: the wizard pairs the machines, the
DeviceLinks travel with the pairing (and between members over the group relay), each machine meshes
under its own key, and removing one evicts it. It closes the `g4-fleet` evidence apart from the CL-S4
sign-off.

If nobody can sign in on the Linux box, run the daemon-level version first (citrate-cluster
`scripts/soak/DEVICELINK_MULTI_MACHINE.md`): same proofs, test keys, no app.

### Builds (every machine)

* citrate-cluster `hup/n5-fleet-rest`: `cargo build --release -p cluster-daemon`.
* Citrate Core from `release/0.5.0-hermes-upskill` with `hup/n5-fleet-rest` merged (or that branch),
  packaged for the OS. Set `CITRATE_CLUSTER_BIN=<path to the cluster-daemon above>` if the package
  does not bundle it yet.
* Allow the programs and ports in [NETWORK_PORTS_AND_FIREWALL.md](NETWORK_PORTS_AND_FIREWALL.md)
  (macOS and Windows: allow the prompt, Private networks only on Windows; Linux with ufw: the
  commands there). For this test's operator listen address also allow TCP 4001 inbound.

### Environment (set before launching the app; the cross-machine mesh is off by default)

| Variable | Value |
|---|---|
| `CITRATE_CLUSTER_LISTEN` | `/ip4/0.0.0.0/tcp/4001` |
| `CITRATE_CLUSTER_GROUP` | the group id from step 1 (Groups shows it). With a daemon built from citrate-cluster `hup/n7-cluster-mesh-prereqs` or later, leave it unset to have one daemon serve every group (each group then listens on its own port near 4001; see below) |
| `CITRATE_CLUSTER_BOOTSTRAP` | machines after the first: `/ip4/<A ip>/tcp/4001/p2p/<A peerId>`, comma-separated for more |

To read a machine's PeerId once it is linked and has opened the Cluster screen:
`CITRATE_CLUSTER_SEED_FILE="<app data>/cluster/cluster.seed" cluster-daemon --print-identity`
(macOS app data: `~/Library/Application Support/ai.citrate.core`). The `address` printed must be the
machine's DEVICE address shown under "Your devices", not the member address.

### Test 1: two machines, one member (Mac A, Linux box B)

1. **A.** Launch with LISTEN and GROUP (create the group first if needed, then relaunch with its id).
   Cluster screen, "Connect my machines", Start, Pair. "Link this machine", approve the review card
   (the wallet signs a short text; no funds move). Select the group on the Cluster screen once (the
   daemon restarts under the device key; no app restart). Read A's PeerId.
2. **B.** Import the same wallet (same member) and be in the group on B too (the Cluster screen needs
   the group's roster from the relay; if the relay will not let a second machine of the same member
   in, record that and run the daemon-level version for the mesh part). Launch with LISTEN, GROUP and
   BOOTSTRAP pointing at A. Cluster screen, wizard, Start, Pair, "Link this machine", approve.
3. **A.** "Create pairing link". **B.** paste it, "Check link", "Pair with this machine".
   Expect on B: A listed as "linked under you". Expect on A within 3 s, without touching anything: B
   listed as "linked under you". No link code was copied by hand.
4. **Both.** Select the group. Expect: the peers list shows the other machine's device address
   `online`, labelled "<name> of <member>"; "Your devices" lists both; the two PeerIds differ.
5. **Revoke.** On A, "Remove" B, confirm. Select the group again. Expect: A no longer lists B; B's
   Cluster screen shows `0` online within about 10 s; leave it 2 minutes: B keeps re-dialing and
   never gets back in. Pasting B's old link code on A is refused.

Record: both PeerIds, pairing to "linked under you" time on A, Remove to drop time, and any
`[cluster] daemon refused device links:` lines in either app's log.

### Test 2: two machines, two members (A with wallet 1, C with wallet 2)

Proves other members' links travel over the group relay.

1. **A** creates the group and invites wallet 2 (Groups, invite). **C** joins.
2. Each machine links itself (wizard "Link this machine", or "Your devices").
3. Launch both with LISTEN, GROUP and (on C) BOOTSTRAP to A. On each, open the Cluster screen and
   select the group: this shares the machine's links with the group (a hidden message on the
   encrypted relay) and picks up the other member's. Do it once more on the machine that went first.
4. Expect: each machine lists the other member's device `online` under that member. Neither chat
   shows the hidden messages.
5. **C** removes its own device ("Your devices", Remove, confirm), then opens the Cluster screen
   (shares the revocation). **A** selects the group. Expect: A drops C's device within one roster
   update, and C's re-dials stay refused.

### Test 3: three machines (A and B for member 1, C for member 2)

Run Test 1 on A and B, then add C as in Test 2 with `CITRATE_CLUSTER_BOOTSTRAP` listing A and B.
Expect a full mesh: on each machine the other two devices are `online`, three distinct PeerIds.
Remove B on A, then select the group on A and on C. Expect B evicted from both, A and C still meshed.

### Expected limits (not failures)

* The mesh is off unless `CITRATE_CLUSTER_LISTEN` is set. It turns on by default only after the CL-S4
  transport sign-off and a daemon that serves every group (`cluster_mesh.rs`); the Cluster screen
  says which applies.
* With `CITRATE_CLUSTER_GROUP` set, the daemon serves only that group, as before. Unset (needs a
  daemon from citrate-cluster `hup/n7-cluster-mesh-prereqs` or later), one daemon serves every group,
  each on port `4001 + keccak(group) mod 1024`; open that range, or read the ports from a group link.
  Instead of `CITRATE_CLUSTER_BOOTSTRAP`, machines can find each other from a group link:
  `cluster_group_seed` on one machine, `cluster_add_seed` on the other (bridge
  `cluster.groupSeed` / `cluster.addGroupSeed`; no screen yet). `CITRATE_CLUSTER_MDNS=1` adds LAN
  discovery only with a daemon built with `--features mdns`; a default daemon refuses it.
* Members' links are picked up when the group is opened (Cluster screen or the chat). An app older
  than this build shows the hidden share message as text.
* A machine that still holds the wallet can link itself again after being removed; only a new wallet
  locks it out. The "Your devices" text says so.
