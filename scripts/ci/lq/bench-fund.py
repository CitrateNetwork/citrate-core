#!/usr/bin/env python3
# created: 2026-11-28 | branch: feat/v60-lq-wp08-bench-ratchet
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08)
# status: active
"""Fund N throwaway signer keys on a local `citrate devnet` node (chain 1337 only).

usage: bench-fund.py <rpc url> <n> <keys file>

The devnet genesis prefunds the standard public development account (the first key of the public
"test test ... junk" development mnemonic, 0xf39F...2266). This script derives it from that published
mnemonic, refuses any chain but 1337 or an RPC that is not loopback, creates N fresh keys, writes
them one per line to <keys file> (mode 0600, read by citrate-bench --private-keys-file) and sends
each a share of the balance. Nothing here holds value; the keys file is shredded after the run.
Needs eth-account (the host venv, pinned in scripts/ci/lq/bench-host.sh).
"""
import json
import os
import sys
import time
import urllib.parse
import urllib.request

from eth_account import Account

DEV_MNEMONIC = "test test test test test test test test test test test junk"  # public, development only
DEV_ADDRESS = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
DEVNET_CHAIN_ID = 1337


def main():
    rpc, n, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    if urllib.parse.urlparse(rpc).hostname not in ("127.0.0.1", "localhost", "::1"):
        sys.exit("bench-fund: the RPC must be a loopback devnet node")

    def call(method, params):
        req = urllib.request.Request(rpc, json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(),
                                     {"Content-Type": "application/json"})
        j = json.load(urllib.request.urlopen(req, timeout=30))
        if "error" in j:
            raise RuntimeError(f"{method}: {j['error']}")
        return j["result"]

    if int(call("eth_chainId", []), 16) != DEVNET_CHAIN_ID:
        sys.exit(f"bench-fund: not the devnet (chain id must be {DEVNET_CHAIN_ID})")
    Account.enable_unaudited_hdwallet_features()
    src = Account.from_mnemonic(DEV_MNEMONIC)
    if src.address != DEV_ADDRESS:
        sys.exit("bench-fund: the development account did not derive as expected")
    gas_price = int(call("eth_gasPrice", []), 16)
    keys = [Account.create() for _ in range(n)]
    fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.write(fd, "".join(k.key.hex() + "\n" for k in keys).encode())
    os.close(fd)
    nonce = int(call("eth_getTransactionCount", [src.address, "latest"]), 16)
    for k in keys:
        while nonce - int(call("eth_getTransactionCount", [src.address, "latest"]), 16) >= 12:
            time.sleep(0.5)
        tx = {"to": k.address, "value": 10**22 // (2 * n), "gas": 21000, "gasPrice": gas_price, "nonce": nonce, "chainId": DEVNET_CHAIN_ID}
        raw = src.sign_transaction(tx).raw_transaction.hex()
        call("eth_sendRawTransaction", ["0x" + raw.removeprefix("0x")])
        nonce += 1
    deadline = time.time() + 300
    while time.time() < deadline:
        if all(int(call("eth_getBalance", [k.address, "latest"]), 16) > 0 for k in keys):
            print(f"funded {n} keys")
            return 0
        time.sleep(2)
    sys.exit("bench-fund: funding timed out")


if __name__ == "__main__":
    sys.exit(main())
