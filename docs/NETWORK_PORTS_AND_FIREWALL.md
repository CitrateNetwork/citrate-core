---
created: 2026-11-29
branch: feat/v60-l7-wp04b-firewall-windows-linux
author: Larry Klosowski
status: active (L7-WP04; runtime check on macOS, Windows and Linux is L7-WP21)
---

# Network ports and the firewall

Which programs in Citrate Core accept connections from your other machines, on which ports, and
what to allow in your firewall. Citrate Core never changes your firewall. Its `net_firewall_hints`
command reads the firewall and returns this table with a state per program (allowed, blocked or
unknown). The app shows it on Node > Machines under "Firewall" (L7-WP04d): press "Check the
firewall" and each row says Allowed, Blocked or Not read, with the steps below where something is
blocked or could not be read. Nothing is read until you press the button.

Source of truth for the table: `src-tauri/src/net/firewall.rs` (`PORTS`), lanes/L7_NETWORKING.md
section 3.7.

## Ports other machines connect to

| Port | Protocol | Program (Windows name) | Why | Allow on |
|---|---|---|---|---|
| 30303 | TCP | `citrate` (`citrate.exe`) | Chain sync with other nodes | Private networks |
| 4001 | TCP and UDP | `ipfs` (`ipfs.exe`) | Sharing files with other machines | Private networks |
| 4210 | TCP | Citrate Core | Pairing your other machines with this one (while a pairing link is open) | Private networks |
| 4211 to 5234 | TCP | `cluster-daemon` (`cluster-daemon.exe`) | The cross-machine mesh between your machines, when it is on | Private networks |

Pairing listens only on private addresses (your local network, your tailnet), never on a public
one. If 4210 is taken, a link uses a port the system picks and the sheet says so. The mesh port
for a group is 4211 plus a number from 0 to 1023 derived from the group.

These listen on this machine only and need no firewall rule: node MCP 47204, node RPC 8545.

## macOS

When Citrate Core or one of its programs first accepts a connection, macOS asks whether it may
accept incoming network connections. Choose Allow. If you chose Deny before: System Settings >
Network > Firewall > Options, and set the program to Allow incoming connections.

What Citrate Core reads (no change is made): `socketfilterfw --getglobalstate`, `--getblockall`,
`--listapps`. With the firewall off, nothing is blocked. With "Block all incoming connections" on,
everything is. Otherwise a program counts as allowed or blocked only by its own entry; a program
with no entry shows as unknown (macOS will ask).

## Windows

Windows Defender Firewall asks once per program. Tick **Private networks** only and choose Allow.
Leave Public networks unticked: your machines reach each other over your home or office network or
your tailnet. You may be asked for `citrate.exe` (30303), `ipfs.exe` (4001), Citrate Core (4210)
and `cluster-daemon.exe` (the mesh).

What Citrate Core reads: `netsh advfirewall firewall show rule name=all dir=in verbose`. A program
counts as blocked if an enabled inbound rule for it blocks, allowed if an enabled inbound rule for
it allows, and unknown otherwise (no rule yet, or the output is not in English).

## Linux

Most desktops run no firewall by default. With `ufw`, allow each port on one interface only: your
local network interface from your own subnet, and the Tailscale interface. For example, with the
local network on `eth0` as `192.168.1.0/24` (`ip -br addr` shows yours):

```
sudo ufw allow in on eth0 from 192.168.1.0/24 to any port 4210 proto tcp
sudo ufw allow in on eth0 from 192.168.1.0/24 to any port 4211:5234 proto tcp
sudo ufw allow in on tailscale0 to any port 4210 proto tcp
sudo ufw allow in on tailscale0 to any port 4211:5234 proto tcp
```

Do not allow a whole private range such as `192.168.0.0/16` or `100.64.0.0/10` on every interface:
that also admits other routed networks, and shared-address (CGNAT) traffic that did not come
through Tailscale. What Citrate Core reads: `ufw status verbose`, which
usually needs root, so the state is often unknown; that is expected.
