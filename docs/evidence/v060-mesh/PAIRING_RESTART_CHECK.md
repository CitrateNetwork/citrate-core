---
created: 2026-11-30
branch: feat/v60-l7-wp21a-pairing-evidence
author: Larry Klosowski
status: ready to run on a 0.6.0 build; not run yet (no evidence recorded below)
wp: AR-L7-WP21 part a (pairing parts), proves L7-WP02 and L7-WP03 at runtime
planset: citrate-federation .agentile/planset/2026-11-07-v060/lanes/L7_NETWORKING.md, L7-WP21
---

# Two machines: pairing over a private link, through a restart, with no env vars

The L7 lane exit (item 1) says pairing uses a key that is kept in the keychain, a single-use ledger
that is persisted, and fixed port TCP 4210 on private addresses only, and that it survives a
restart. Those parts are implemented and unit-tested on main. L7-WP02 (`fleet_pairing.rs`,
`fleet_pairing_tests.rs`) and L7-WP03 (`fleet.rs` `PAIRING_PORT`, `net/private_links.rs`) say they
are runtime-proven only by this check. This page is that check for two real machines. The full
WP21 (the mesh, ten machines, the 24 h soak, the PQ packet capture) comes later, as each of WP05,
WP07, WP08, WP11 and WP12 lands. This page does not cover it.

**No `CITRATE_CLUSTER_*` variable, no `--print-identity`, no terminal on either machine except where
a step says "record".** Pairing never needed the cluster env. The cross-machine mesh still does,
until the CL-S4 sign-off (L7-WP11), so this check does not touch the mesh. Leave it off.

## What you need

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

## Steps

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

## What to record (one block per run, appended below)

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

A failed expectation is a finding, not a reason to change this page. File it for L7 with the block
above, and leave the record here as it happened (Rule 3: evidence is not edited afterwards).

## Where this sits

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

## Runs

None yet.
