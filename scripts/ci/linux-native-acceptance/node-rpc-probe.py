#!/usr/bin/env python3
# created: 2026-11-30 | branch: feat/v60-l0-wp21e-acceptance-node-rpc | author: Larry Klosowski (Claude Opus 5.5, RUNTIME-PROOF lane)
# status: active
"""node-rpc-probe.py: does the packaged app's own node answer, on the network it ships for?

Run by linux-native-acceptance.sh (K1L_RPC_PROBE=1) inside the sealed namespace, right after a
launch passed: polls citrate_nodeIdentity on the node's local RPC (127.0.0.1:8545, the member
node.toml [rpc]) until it answers or the deadline passes, then requires, as the Windows smoke does
(scripts/ci/windows-smoke.ps1 step 3):
  - chainId 0x9d0c (40204), and eth_chainId says the same
  - genesisHash == release/network-cut.json genesisHash (passed in by the harness)
  - consensusFingerprint is 0x + 32 hex; when the node's gitSha is the cut's chainRev it must equal
    the cut's consensusFingerprint (a node at another rev is reported, not judged here)
The namespace has loopback only, so the node has no peers; only its own answers are judged.
Prints one PASS/FAIL line per check; exit 0 when all pass, 1 otherwise, 2 on bad arguments.

Usage: node-rpc-probe.py --url URL --chain-id 0x9d0c --genesis 0x... --fingerprint 0x...
                         --chain-rev SHA [--timeout SECS]
       node-rpc-probe.py --self-test
"""
import argparse
import json
import re
import sys
import threading
import time
import urllib.request


def rpc(url, method, params=None, timeout=5):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params or []}).encode()
    req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:  # noqa: S310 (loopback URL from the harness)
        doc = json.loads(r.read().decode())
    if doc.get("error"):
        raise RuntimeError(f"{method}: {doc['error']}")
    return doc.get("result")


def probe(a, out=print):
    deadline = time.monotonic() + a.timeout
    ident, last, t0 = None, "", time.monotonic()
    while time.monotonic() < deadline:
        try:
            ident = rpc(a.url, "citrate_nodeIdentity")
            break
        except Exception as e:  # connection refused while the node opens its RPC
            last = str(e)
            time.sleep(1)
    if not isinstance(ident, dict):
        out(f"FAIL rpc: citrate_nodeIdentity did not answer on {a.url} within {a.timeout}s ({last})")
        return 1
    bad = 0

    def check(ok, what):
        nonlocal bad
        out(("PASS " if ok else "FAIL ") + what)
        bad |= 0 if ok else 1

    out(f"PASS rpc: citrate_nodeIdentity answered after {int(time.monotonic() - t0)}s")
    cid = str(ident.get("chainId", "")).lower()
    check(cid == a.chain_id.lower(), f"rpc chain id: {cid} (want {a.chain_id})")
    try:
        ecid = str(rpc(a.url, "eth_chainId")).lower()
    except Exception as e:
        ecid = f"error {e}"
    check(ecid == a.chain_id.lower(), f"rpc eth_chainId: {ecid}")
    gen = str(ident.get("genesisHash", "")).lower()
    check(gen == a.genesis.lower(), f"rpc genesis: {gen} (want {a.genesis.lower()}, release/network-cut.json)")
    fp = str(ident.get("consensusFingerprint", "")).lower()
    git = str(ident.get("gitSha", ""))
    if git and a.chain_rev.startswith(git[:12]) and len(git) >= 8:
        check(fp == a.fingerprint.lower(), f"rpc consensus fingerprint: {fp} (node at the cut's chainRev {git[:12]}; want {a.fingerprint})")
    else:
        check(bool(re.fullmatch(r"0x[0-9a-f]{32}", fp)), f"rpc consensus fingerprint: {fp} (node at {git[:12] or '?'}, not the cut's chainRev; format only)")
    return bad


def self_test():
    from http.server import BaseHTTPRequestHandler, HTTPServer

    want = dict(chain_id="0x9d0c", genesis="0x" + "ab" * 32, fingerprint="0x" + "cd" * 16, chain_rev="1234567890ab" + "0" * 28)

    def serve(ident):
        class H(BaseHTTPRequestHandler):
            def do_POST(self):
                m = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["method"]
                res = ident if m == "citrate_nodeIdentity" else ident.get("chainId")
                b = json.dumps({"jsonrpc": "2.0", "id": 1, "result": res}).encode()
                self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)

            def log_message(self, *_):
                pass
        s = HTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=s.serve_forever, daemon=True).start()
        return s

    good = {"chainId": "0x9d0c", "genesisHash": want["genesis"], "consensusFingerprint": want["fingerprint"], "gitSha": "1234567890ab"}
    cases = [
        ("good", good, 0),
        ("wrong-genesis", {**good, "genesisHash": "0x" + "00" * 32}, 1),
        ("wrong-chain", {**good, "chainId": "0x1"}, 1),
        ("fingerprint-at-cut-rev-differs", {**good, "consensusFingerprint": "0x" + "ee" * 16}, 1),
        ("other-rev-format-only", {**good, "gitSha": "ffffffffffff", "consensusFingerprint": "0x" + "ee" * 16}, 0),
        ("no-server", None, 1),
    ]
    fails = 0
    for name, ident, rc_want in cases:
        if ident is None:
            s = HTTPServer(("127.0.0.1", 0), BaseHTTPRequestHandler); port = s.server_address[1]; s.server_close()
            url, srv = f"http://127.0.0.1:{port}", None
        else:
            srv = serve(ident); url = f"http://127.0.0.1:{srv.server_address[1]}"
        a = argparse.Namespace(url=url, timeout=2, **want)
        lines = []
        rc = probe(a, out=lines.append)
        if srv:
            srv.shutdown()
        ok = rc == rc_want
        print(f"self-test {name}: rc={rc} want {rc_want} -> {'ok' if ok else 'WRONG'}")
        if not ok:
            fails += 1
            print("    " + "\n    ".join(lines))
    print("SELF-TEST: PASS" if fails == 0 else f"SELF-TEST: FAIL ({fails})")
    return 0 if fails == 0 else 1


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    p = argparse.ArgumentParser()
    p.add_argument("--url", default="http://127.0.0.1:8545")
    p.add_argument("--chain-id", required=True)
    p.add_argument("--genesis", required=True)
    p.add_argument("--fingerprint", required=True)
    p.add_argument("--chain-rev", required=True)
    p.add_argument("--timeout", type=int, default=120)
    a = p.parse_args()
    return probe(a)


if __name__ == "__main__":
    sys.exit(main())
