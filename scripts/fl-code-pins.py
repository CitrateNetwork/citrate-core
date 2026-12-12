#!/usr/bin/env python3
"""Fill a network profile's FL code pins from the network's root book and the live chain.

TOK1B X12 (the FL coordinator re-pin) and G-SEC PAY-11: `flCodePins` in
src-tauri/network/profiles.json pins, for each FL contract (WorkMarket, FLRoundVerifier,
FederatedRoundLedger, DatasetRegistry, PatronageLedger, LoRAFactory), its address and the
keccak256 of its runtime code. The app reads the FL ledger and market only at those addresses and
checks the live code against the hash before payouts open (kit/src/payouts_gate.rs). At a reroll
every pin moves to the new genesis, so this command writes them from the new network's canonical
root book (citrate-chain `contracts/addresses/40204.json`, the X22 shape for TOK1B) and the code
the live chain serves, never by hand and never carried over from the previous network.

fill <profile> --book <canonical book> --rpc <url> [--replace] [--check] [--profiles <file>]

    Checks first, writes nothing unless every check passes:
      * the profile exists and has its chainId and genesisHash set (the network cut writes the
        genesis before the pins); its flCodePins, when present, names exactly the six FL contracts
        (a profile with no flCodePins yet, as the network cut leaves genesis-2026-12, gets all six);
      * --rpc is https (plain http only to 127.0.0.1, for tests) with no user or password in it
        (refused before anything else, without echoing the URL), answers eth_chainId with the
        profile's chain id and block 0 with its genesisHash; a failure never prints the URL (it
        can carry a credential) and server text is cut short and stripped of control bytes;
      * a book that carries a genesisHash names that same block 0 (the r1007 book is chain 40204
        too, so the chain id alone does not tell the books apart);
      * the book's chainId is the profile's; a book entry for an FL name that is not 0x + 40 hex
        refuses (never read as "not deployed"); one FL name at two different addresses across the
        book's sections refuses; no two FL contracts share an address;
      * every address the book carries has code on the chain; its pin is keccak256(code);
      * a pin that is already set is replaced only with --replace.
    A contract the book does not carry stays unpinned (address and codeHash null) with the reason
    "not in the <profile> root book", so the app keeps it unavailable. `payoutsOpen` and every
    other key of the file are left as they are. --check runs every check and writes nothing.

keccak <0xhex>...

    Prints keccak256 of each input (the Ethereum Keccak-256, not SHA3-256), one per line.

The file is frozen for lane branches (src-tauri/network/profiles.json): run this in the reroll's
owner-gated network PR, after `scripts/network-cut.py fill --apply`.
"""
import argparse
import json
import os
import re
import sys
import tempfile
import urllib.parse
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PROFILES = REPO / "src-tauri" / "network" / "profiles.json"
# network_profile.rs RawFlCodePins / network-profile.py FL_PIN_CONTRACTS, in that order.
FL_NAMES = ["WorkMarket", "FLRoundVerifier", "FederatedRoundLedger", "DatasetRegistry", "PatronageLedger", "LoRAFactory"]
SECTIONS = ("contracts", "aaStack", "planned")
ADDR = re.compile(r"0x[0-9a-fA-F]{40}")
HASH = re.compile(r"0x[0-9a-fA-F]{64}")
HEX = re.compile(r"0x([0-9a-fA-F]{2})*")
CONTROL = re.compile("[\u0000-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]")
SHOWN = 160  # at most this many characters of anything the RPC said


class Refused(Exception):
    pass


# ---------------------------------------------------------------------------------------------
# Keccak-256 (FIPS 202 Keccak-f[1600] with the original Keccak padding 0x01, rate 136 bytes).
# hashlib's sha3_256 pads with 0x06 and gives other digests, so it is not usable here.
# ---------------------------------------------------------------------------------------------
_RC = [
    0x0000000000000001, 0x0000000000008082, 0x800000000000808A, 0x8000000080008000,
    0x000000000000808B, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
    0x000000000000008A, 0x0000000000000088, 0x0000000080008009, 0x000000008000000A,
    0x000000008000808B, 0x800000000000008B, 0x8000000000008089, 0x8000000000008003,
    0x8000000000008002, 0x8000000000000080, 0x000000000000800A, 0x800000008000000A,
    0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
]
_ROT = [
    [0, 36, 3, 41, 18], [1, 44, 10, 45, 2], [62, 6, 43, 15, 61], [28, 55, 25, 21, 56], [27, 20, 39, 8, 14],
]
_M = (1 << 64) - 1


def _rol(x: int, n: int) -> int:
    return ((x << n) | (x >> (64 - n))) & _M if n else x


def _keccak_f(a: list) -> None:
    for rc in _RC:
        c = [a[x][0] ^ a[x][1] ^ a[x][2] ^ a[x][3] ^ a[x][4] for x in range(5)]
        d = [c[(x - 1) % 5] ^ _rol(c[(x + 1) % 5], 1) for x in range(5)]
        for x in range(5):
            for y in range(5):
                a[x][y] ^= d[x]
        b = [[0] * 5 for _ in range(5)]
        for x in range(5):
            for y in range(5):
                b[y][(2 * x + 3 * y) % 5] = _rol(a[x][y], _ROT[x][y])
        for x in range(5):
            for y in range(5):
                a[x][y] = b[x][y] ^ ((~b[(x + 1) % 5][y]) & b[(x + 2) % 5][y])
        a[0][0] ^= rc


def keccak256(data: bytes) -> bytes:
    rate = 136
    msg = bytearray(data) + b"\x01"
    msg += b"\x00" * (-len(msg) % rate)
    msg[-1] |= 0x80
    a = [[0] * 5 for _ in range(5)]
    for off in range(0, len(msg), rate):
        block = msg[off:off + rate]
        for i in range(rate // 8):
            a[i % 5][i // 5] ^= int.from_bytes(block[8 * i:8 * i + 8], "little")
        _keccak_f(a)
    out = b"".join(a[i % 5][i // 5].to_bytes(8, "little") for i in range(4))
    return out


# ---------------------------------------------------------------------------------------------


def shown(x, url: str = "") -> str:
    """What the RPC said, safe to print: never the URL, no control bytes, at most SHOWN characters."""
    t = x if isinstance(x, str) else repr(x)
    if url:
        t = t.replace(url, "<rpc>")
    t = CONTROL.sub("?", t)
    return t if len(t) <= SHOWN else t[:SHOWN] + "...(cut)"


def check_rpc_url(url: str) -> None:
    """Refuses before any parsing or request that could echo the URL; no message names it."""
    if not isinstance(url, str) or not url.isascii() or CONTROL.search(url) or any(c.isspace() for c in url):
        raise Refused("--rpc is not a plain URL (non-ASCII, space or control characters)")
    if "@" in url:
        # userinfo (user, password or both): urllib passes it to http.client, which parses
        # "PASS@host" as a port and puts it in its error. Credentials never go in --rpc.
        raise Refused("--rpc carries a user or password (an @ in the URL); give the RPC URL without credentials")
    try:
        u = urllib.parse.urlsplit(url)
        host, _port = u.hostname, u.port
    except ValueError:
        raise Refused("--rpc is not a valid URL") from None
    if u.username is not None or u.password is not None:
        raise Refused("--rpc carries a user or password; give the RPC URL without credentials")
    if not host or not (u.scheme == "https" or (u.scheme == "http" and host == "127.0.0.1")):
        raise Refused("--rpc must be https (plain http only to 127.0.0.1)")


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise Refused(f"--rpc redirected ({code}); give the RPC's own URL")


def rpc(url: str, method: str, params: list):
    req = urllib.request.Request(
        url,
        data=json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(),
        headers={"content-type": "application/json"},
    )
    try:
        with urllib.request.build_opener(_NoRedirect).open(req, timeout=20) as r:
            body = json.loads(r.read(1 << 24))
    except Refused:
        raise
    except Exception as e:  # noqa: BLE001 - any failure to ask the chain refuses
        raise Refused(f"--rpc {method} failed: {shown(str(e), url)}")
    if not isinstance(body, dict) or body.get("error") is not None or "result" not in body:
        why = body.get("error") if isinstance(body, dict) else body
        raise Refused(f"--rpc {method} answered no result: {shown(why, url)}")
    return body["result"]


def book_pins(book: dict) -> dict:
    """FL name -> lowercased address for every FL name the book carries; refuses a malformed one."""
    found, where, bad, clash = {}, {}, [], []
    for section in SECTIONS:
        for name, a in (book.get(section) or {}).items():
            if name not in FL_NAMES:
                continue
            if not (isinstance(a, str) and ADDR.fullmatch(a)) or int(a, 16) == 0:
                bad.append(f"{section}.{name} = {shown(a)}")
            elif name in found and found[name] != a.lower():
                clash.append(f"{name} is {found[name]} in {where[name]} but {a.lower()} in {section}")
            elif name not in found:
                found[name], where[name] = a.lower(), section
    if bad:
        raise Refused("not an address in the book: " + ", ".join(bad))
    if clash:
        raise Refused("the book names one FL contract at two addresses: " + "; ".join(clash))
    seen = {}
    for name, a in found.items():
        if a in seen:
            raise Refused(f"{name} and {seen[a]} share address {a}")
        seen[a] = name
    return found


def plan(profiles: dict, pid: str, book: dict, rpc_url: str, replace: bool) -> dict:
    p = (profiles.get("profiles") or {}).get(pid)
    if not isinstance(p, dict):
        raise Refused(f"profile {pid!r} is not in the profiles file")
    pins = p.get("flCodePins")
    if pins is None:
        # The network cut leaves a new profile (genesis-2026-12) without the key; this fills it.
        pins = {name: None for name in FL_NAMES}
    if not isinstance(pins, dict) or sorted(pins) != sorted(FL_NAMES):
        raise Refused(f"profile {pid}: flCodePins must name exactly {FL_NAMES}")
    cid = p.get("chainId")
    if not isinstance(cid, int) or isinstance(cid, bool) or cid <= 0:
        raise Refused(f"profile {pid}: chainId is not set (the network cut sets it first)")
    g = p.get("genesisHash")
    if not (isinstance(g, str) and HASH.fullmatch(g)):
        raise Refused(f"profile {pid}: genesisHash is not set (run scripts/network-cut.py fill --apply first)")
    if book.get("chainId") != cid:
        raise Refused(f"book chainId {shown(book.get('chainId'))} is not the profile's {cid}")
    bg = book.get("genesisHash")
    if bg is not None:
        if not (isinstance(bg, str) and HASH.fullmatch(bg)):
            raise Refused(f"book genesisHash {shown(bg)} is not a block hash")
        if bg.lower() != g.lower():
            raise Refused(f"book genesisHash {bg} is not the profile's {g}: this is another network's book")
    found = book_pins(book)

    check_rpc_url(rpc_url)
    raw = rpc(rpc_url, "eth_chainId", [])
    if not (isinstance(raw, str) and re.fullmatch(r"0x[0-9a-fA-F]{1,16}", raw)):
        raise Refused(f"--rpc answered eth_chainId with {shown(raw, rpc_url)}")
    live = int(raw, 16)
    if live != cid:
        raise Refused(f"--rpc is chain {live}, not {cid}")
    blk = rpc(rpc_url, "eth_getBlockByNumber", ["0x0", False])
    b0 = blk.get("hash", "") if isinstance(blk, dict) else ""
    if not isinstance(b0, str) or b0.lower() != g.lower():
        raise Refused(f"--rpc serves block 0 {shown(b0, rpc_url)}, not the profile's {g}")

    new = {}
    for name in FL_NAMES:
        old = pins[name] if isinstance(pins[name], dict) else {}
        if name not in found:
            if old.get("address") is not None and not replace:
                raise Refused(f"{name} is pinned to {old.get('address')} but not in the book; pass --replace to unpin it")
            new[name] = {"address": None, "codeHash": None, "pending": f"not in the {pid} root book; pinned when it is deployed there"}
            continue
        a = found[name]
        code = rpc(rpc_url, "eth_getCode", [a, "latest"])
        if not (isinstance(code, str) and HEX.fullmatch(code)) or code in ("0x", "0x0"):
            raise Refused(f"no code on the --rpc chain at {name} {a}")
        h = "0x" + keccak256(bytes.fromhex(code[2:])).hex()
        pin = {"address": a, "codeHash": h}
        if old.get("address") is not None and (old.get("address"), old.get("codeHash")) != (a, h) and not replace:
            raise Refused(f"{name} is already pinned to {old.get('address')}; pass --replace to move it")
        new[name] = pin
    out = json.loads(json.dumps(profiles))
    out["profiles"][pid]["flCodePins"] = new
    return out


def write_atomic(path: Path, data: dict) -> None:
    text = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
    mode = path.stat().st_mode & 0o777
    fd, tmp = tempfile.mkstemp(dir=str(path.parent), prefix=".profiles.", suffix=".tmp")
    try:
        os.fchmod(fd, mode)
        with os.fdopen(fd, "w") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def cmd_fill(a) -> None:
    check_rpc_url(a.rpc)
    path = Path(a.profiles)
    try:
        profiles = json.loads(path.read_text())
        book = json.loads(Path(a.book).read_text())
    except (OSError, ValueError) as e:
        raise Refused(f"cannot read: {e}")
    out = plan(profiles, a.profile, book, a.rpc, a.replace)
    pinned = [n for n in FL_NAMES if out["profiles"][a.profile]["flCodePins"][n]["address"]]
    summary = f"pinned {len(pinned)}: {', '.join(pinned) or '(none)'}"
    if a.check:
        print(f"fl-code-pins: OK ({a.profile}, {summary}, verified live; --check, nothing written)")
        return
    write_atomic(path, out)
    print(f"fl-code-pins: wrote {a.profile} flCodePins ({summary}, verified live)")


def cmd_keccak(a) -> None:
    for x in a.hex:
        if not HEX.fullmatch(x):
            raise Refused(f"{x!r} is not 0x-prefixed hex")
        print("0x" + keccak256(bytes.fromhex(x[2:])).hex())


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fill")
    f.add_argument("profile")
    f.add_argument("--book", required=True, help="the network's canonical root book")
    f.add_argument("--rpc", required=True, help="the network's live RPC")
    f.add_argument("--replace", action="store_true", help="move a pin that is already set")
    f.add_argument("--check", action="store_true", help="verify only; write nothing")
    f.add_argument("--profiles", default=str(PROFILES))
    k = sub.add_parser("keccak")
    k.add_argument("hex", nargs="+")
    a = ap.parse_args()
    try:
        {"fill": cmd_fill, "keccak": cmd_keccak}[a.cmd](a)
    except Refused as e:
        print(f"fl-code-pins {a.cmd}: REFUSED: {e}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
