---
created: 2026-10-01
branch: hup/n5-fleet-rest
author: Larry Klosowski + Claude Opus 5.5
status: ready for a person at each machine; not yet run across machines (the 0.6.0 pairing check included)
updated: 2026-10-04 (hup/n7-cluster-mesh-prereqs, multi-group daemon + group links); 2026-11-30 (feat/v60-l7-wp21a-pairing-evidence: the 0.6.0 pairing and restart check, L7-WP21 part a)
wp: HUP-S8.1, HUP-S8.2, HUP-S8.3 (US-8.1), S8.4 prep
companions:
  - docs/FLEET_WIZARD_RUNBOOK.md (what each wizard step does)
  - docs/CLUSTER_CROSSMACHINE_SOAK_RUNBOOK.md (env knobs, firewall, network prerequisites)
  - citrate-cluster scripts/soak/DEVICELINK_MULTI_MACHINE.md (the same proofs without the app, no sign-in)
supersedes: docs/CLUSTER_DEVICELINK_TWO_MACHINE_TEST.md for builds that include hup/n5-fleet-rest
---

# Fleet: the two- and three-machine test with the app

## 0.6.0: pairing over a private link, through a restart, with no env vars (L7-WP21 part a)

The L7 lane exit (item 1) says pairing uses a key that is kept in the keychain, a single-use ledger
that is persisted, and fixed port TCP 4210 on private addresses only, and that it survives a
restart. Those parts are implemented and unit-tested on main. L7-WP02 (`fleet_pairing.rs`,
`fleet_pairing_tests.rs`) and L7-WP03 (`fleet.rs` `PAIRING_PORT`, `net/private_links.rs`) say they
are runtime-proven only by this check. This section is that check for two real machines. The full
WP21 (the mesh, ten machines, the 24 h soak, the PQ packet capture) comes later, as each of WP05,
WP07, WP08, WP11 and WP12 lands. This section does not cover it.

**No `CITRATE_CLUSTER_*` variable, no `--print-identity`, no terminal on either machine except where
a step says "record".** Pairing never needed the cluster env. The cross-machine mesh still does,
until the CL-S4 sign-off (L7-WP11), so this check does not touch the mesh. Leave it off.

### What you need

* Two machines with the same 0.6.0 build of Citrate Core, signed in as the same member.
  Any pair of macOS, Linux and Windows works. Write down which pair you used.
* One private link between them, either of:
  * **Tailscale** (the recommended path): both machines on the member's own tailnet,
    Tailscale running. They can be on two different home networks.
  * **The same local network** (Wi-Fi or wired). Expect the firewall prompt on the issuing machine
    the first time it listens. Allow it, or see `docs/FLEET_WIZARD_RUNBOOK.md` (troubleshooting).
* A clock with seconds. Pairing links expire after 10 minutes, so finish steps 2 to 6 within L1's
  10 minutes (after that a used link reads as expired or unknown, not "already used").

Port: the issuing machine listens on **TCP 4210**, on its private addresses only, while a link is
open. If 4210 is taken on an address, that address uses a port the OS picks, and the link carries
the real port in its hint. The screen then says "Port 4210 (TCP) is taken on this machine, ..."
(`portFallback`). Record it if you see it; it is not a failure.

### Steps

Call the machines **A** (issues the link) and **B** (opens it).

1. **A.** Cluster screen, Connect my machines, through to the pairing step, then
   Create pairing link.
   *Expect:* the line "Pairing uses port 4210 (TCP), on your private networks only. ..." and
   neither of these warnings: "This machine could not use its keychain, so this link stops working
   if Citrate Core restarts before it is used." (`ephemeralKey`) or "This machine could not save
   the link, ..." (`ledgerUnsaved`). Either warning means the keychain or the app data directory
   failed on A. Record which one, and stop: the rest of this check assumes both work. Record the
   "Reachable at:" addresses too.
2. **A.** Copy this link (call it L1) and send it to B: paste it into a note you own, or scan the
   QR from B. Then **quit Citrate Core on A and start it again.** Do not make a new link yet.
3. **B.** Cluster screen, Connect my machines, pairing step. Paste L1, Check link, then
   Pair with this machine. The Add a machine sheet's "Join with a link" also works; it shows the
   port line but not the two warnings.
   *Expect today (known gap, record it):* B cannot reach A. On main, A's pairing listener only
   starts when A creates a link (`fleet_pair_create`). Nothing starts it at launch for links
   carried over in the ledger. Record the message B shows.
4. **A.** Create a new link (L2). This starts the listener; the issuer reloaded from the ledger
   still holds L1. **B.** Pair with **L1** again.
   *Expect:* B pairs with A. L1 was issued before A restarted and is accepted once. Both screens
   show the same six-digit code. Both rosters list the other machine.
5. **B.** While L2 is still open on A, paste **L1** again and try to pair.
   *Expect:* refused with "That pairing link was already used; create a new one." If B instead
   stops before dialing because A is already on its roster, record that message; the refusal that
   counts here is A's.
6. **Restart both** machines' Citrate Core. **A.** Create a new link (L3), so A listens again.
   **B.** Paste L1 a third time and try to pair.
   *Expect:* the same "already used" refusal. The single-use ledger survived the restart.
7. **B.** Let L3 expire unused (10 minutes), then paste it and Check link.
   *Expect:* "The pairing link has expired; create a new one."
8. **Address check (record).** While a link from A is open (step 1, 4 or 6), record which addresses A
   listens on:
   * macOS / Linux: `lsof -nP -iTCP:4210 -sTCP:LISTEN` (Linux also: `ss -ltnp 'sport = :4210'`)
   * Windows (PowerShell): `Get-NetTCPConnection -LocalPort 4210 -State Listen`

   *Expect:* only private addresses: the tailnet `100.x` address, a LAN `10.x`, `172.16-31.x` or
   `192.168.x` address, IPv6 ULA `fd..`, or link-local. Never `0.0.0.0`, `::`, `127.0.0.1` or a
   public address. When the last link is used or expires, the listener closes (run the command
   again: no rows).

### What to record (one block per run, appended below)

```
run: <UTC date and time>, by <who>
build: <Citrate Core version and commit>; A = <OS + version>, B = <OS + version>
link: tailscale | lan; two home networks: yes | no
step 1: ephemeralKey shown: no | yes; ledgerUnsaved shown: no | yes; portFallback: no | yes (port)
step 3: B reached A with no new link after A restarted: no (message) | yes
step 4: L1 accepted once after A restarted: yes | no (message); six-digit codes matched: yes | no
step 5: second use of L1 refused "already used": yes | no (message)
step 6: L1 refused after both restarted: yes | no (message)
step 7: expired L3 refused: yes | no (message)
step 8: A listened on: <addresses:port>; closed after the last link: yes | no
notes: <anything else, including firewall prompts>
```

A failed expectation is a finding, not a reason to change this section. File it for L7 with the block
above, and leave the record here as it happened (Rule 3: evidence is not edited afterwards).

### Where this sits

* Step 3 is a known gap, not a pass. L7-WP02's scenario says A accepts the link after a restart
  with nothing else done, but on main A only listens after it creates a new link. Fixing that (start
  the listener at launch while the ledger holds an outstanding link) is follow-up work for L7
  (WP02/WP03 code). When it lands, step 3's expectation flips to "pairs", and step 4 becomes a
  plain re-check.
* It proves the L7 lane exit item 1 (pairing) and the `g8-e9-pairing` gate text, except its
  "reconnect after both restart" clause. That clause is L7-WP05 (core #1187 and its part b) and
  gets its own steps here once part b is on main.
* It does not prove the mesh (`g8-e9-mesh-private`), the tailnet auto-fill (`g8-e9-tailnet`,
  L7-WP07/WP08) or post-quantum links (`g8-e9-pq-links`, L7-WP12). The pairing exchange is
  classical today (signed links plus a six-digit code over TCP). Until L7-WP12 seals it inside the
  L9 hybrid session, no surface may call it post-quantum, and this check does not test for that.

### Runs (pairing and restart)

None yet.

## Before 0.6.0, and the 0.6.0 mesh until L7-WP11: the env-based mesh tests

The tests below still need the `CITRATE_CLUSTER_*` env, because the cross-machine mesh is off by
default until the CL-S4 sign-off. L7-WP21 rewrites them without env once WP07, WP08 and WP11 land.

This is the US-8.1 run with real people at real machines: the wizard pairs the machines, the
DeviceLinks travel with the pairing (and between members over the group relay), each machine meshes
under its own key, and removing one evicts it. It closes the `g4-fleet` evidence apart from the CL-S4
sign-off.

If nobody can sign in on the Linux box, run the daemon-level version first (citrate-cluster
`scripts/soak/DEVICELINK_MULTI_MACHINE.md`): same proofs, test keys, no app.

## Builds (every machine)

* citrate-cluster `hup/n5-fleet-rest`: `cargo build --release -p cluster-daemon`.
* Citrate Core from `release/0.5.0-hermes-upskill` with `hup/n5-fleet-rest` merged (or that branch),
  packaged for the OS. Set `CITRATE_CLUSTER_BIN=<path to the cluster-daemon above>` if the package
  does not bundle it yet.
* Open TCP 4001 inbound (Linux: `sudo ufw allow 4001/tcp`; macOS: allow the firewall prompt).

## Environment (set before launching the app; the cross-machine mesh is off by default)

| Variable | Value |
|---|---|
| `CITRATE_CLUSTER_LISTEN` | `/ip4/0.0.0.0/tcp/4001` |
| `CITRATE_CLUSTER_GROUP` | the group id from step 1 (Groups shows it). With a daemon built from citrate-cluster `hup/n7-cluster-mesh-prereqs` or later, leave it unset to have one daemon serve every group (each group then listens on its own port near 4001; see below) |
| `CITRATE_CLUSTER_BOOTSTRAP` | machines after the first: `/ip4/<A ip>/tcp/4001/p2p/<A peerId>`, comma-separated for more |

To read a machine's PeerId once it is linked and has opened the Cluster screen:
`CITRATE_CLUSTER_SEED_FILE="<app data>/cluster/cluster.seed" cluster-daemon --print-identity`
(macOS app data: `~/Library/Application Support/ai.citrate.core`). The `address` printed must be the
machine's DEVICE address shown under "Your devices", not the member address.

## Test 1: two machines, one member (Mac A, Linux box B)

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

## Test 2: two machines, two members (A with wallet 1, C with wallet 2)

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

## Test 3: three machines (A and B for member 1, C for member 2)

Run Test 1 on A and B, then add C as in Test 2 with `CITRATE_CLUSTER_BOOTSTRAP` listing A and B.
Expect a full mesh: on each machine the other two devices are `online`, three distinct PeerIds.
Remove B on A, then select the group on A and on C. Expect B evicted from both, A and C still meshed.

## Expected limits (not failures)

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
