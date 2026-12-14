#!/usr/bin/env python3
"""Fill and check src-tauri/network/profiles.json, the one network profile file (K6).

Three commands, all fail closed: nothing is written unless every check passes.

fill <profile> --genesis-hash 0x<64 hex> --address-book <file> --min-chain-rev <40 hex>
     [--replace] [--activate]

    Records the values a reroll produces, and only those: `genesisHash`, `addressBookSha256`
    (sha256 of the frozen canonical address book, the citrate-chain
    `contracts/addresses/<chainId>.json` exported at the reroll) and `minChainRev` (the
    citrate-chain rev the bundled node must contain). Their `pending` reasons are removed.
    Every other byte of the file is kept.

    Checks first: the profile exists and every other value of it is already set; the genesis
    hash is 0x + 64 hex, not zero and not another profile's; the chain rev is 40 hex and not zero; the address book is
    the canonical book (its required keys, every section a map of 0x + 40 hex addresses, its
    chainId equal to the profile's, every pin the app needs present: scripts/sync-addresses.py
    --check); a value already set is replaced only with --replace. After the fill the profile
    must be ready (the same rule as network_profile.rs `ready()`).

    --activate also makes the profile the one this build targets. A build is then releasable
    only after the embedded book is regenerated for that genesis (scripts/sync-addresses.py) and
    MIN_CHAIN_REV in scripts/build-sidecar.sh is re-pinned; `check --release` says what is left.

check [--release] [--require-active <profile>] [--canonical-book <file>]

    Every profile parses and its values are well formed where set, `pending` names exactly
    the unset values, and a set genesis is the block 0 the profile's genesisProfile builds
    (nodeGenesisProfiles: the genesis profiles the bundled node builds). With --release (the RC
    build gate G0): the active profile has NO unset value, the embedded address book has its chain
    id and genesis, the canonical book kept next to it (`<book>.canonical.json`, written by
    sync-addresses.py) has the profile's addressBookSha256 (recomputed) and the embedded book is
    exactly what sync-addresses.py generates from it, and build-sidecar.sh pins its minChainRev. --require-active fails unless the active profile is the one named.
    --canonical-book checks the active profile's addressBookSha256 against that file.

sections <profile> --book <final root book> --bundler-url <https> --sponsor-url <https>
         --fl-url <https> --fl-operator <name> --fl-operator-address 0x<40 hex> --fl-keygen <file>
         [--payouts-open true|false] [--rpc <url>] [--replace] [--check]

    CUTOVER B-10 (TOK1B soak, go-day F2 step d): writes the profile sections the genesis cut needs
    and nothing else:
      pqAccounts       entryPoint / factory / implementation / paymaster from the book's
                       EntryPoint, PQAccountFactory, PQAccount and its ONE *Paymaster* entry, plus
                       the bundler and sponsor URLs (network_profile.rs PqAccounts);
      starkMembership  the 0x0131 verifier, the AIR and parameter set this build proves for, the
                       book's MemberSBTv2 and AttestorRegistry, credScope 1 (MemberSBTv2.SCOPE) and
                       registryFromBlock 0 (block-0 contracts);
      flCoordinator    url, operator, operatorAddress (the address of the coordinator's secp256k1
                       catalogue key, never its PQAccount) and operatorMldsaPub, read from the
                       output of `citrate-training-coordinator pq-keygen` on the FL host: exactly
                       its two lines, the key taken only when its keccak256 equals the printed one;
      payoutsOpen      only with --payouts-open.
    Checks first: the profile exists and its chainId is set (run the network cut first) and equals
    the book's; every address is 0x + 40 hex, not zero, and no two sections share one; the URLs
    are plain https; a section already set is replaced only with --replace. With --rpc (https, or
    http to 127.0.0.1 for tests) the live chain must agree: eth_chainId, block 0 = the profile's
    genesisHash when set, code at every address, MemberSBTv2.membershipMode() = 1 (STARK),
    MemberSBTv2.registry() = AttestorRegistry, MemberSBTv2.SCOPE() = credScope, the paymaster's and
    the PQAccount implementation's entryPoint() = EntryPoint, the factory's implementation() =
    PQAccount, and no code at the operator address (an EIP-191 key, not an account). --check runs
    every check and writes nothing. Every other byte of the file is kept.

Paths default to this repo; --profiles, --app-book-dir and --sidecar exist for tests.
"""
import argparse
import hashlib
import json
import os
import re
import urllib.parse
import urllib.request
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PROFILES = REPO / "src-tauri" / "network" / "profiles.json"
APP_BOOK_DIR = REPO / "src-tauri"
SIDECAR = REPO / "scripts" / "build-sidecar.sh"
SYNC = REPO / "scripts" / "sync-addresses.py"

# The order network_profile.rs `missing()` and profile.ts `FIELDS` use.
FIELDS = [
    "chainId",
    "genesisHash",
    "genesisProfile",
    "nodeNetwork",
    "rpcUrl",
    "explorerUrl",
    "faucetUrl",
    "bootnodes",
    "addressBook",
    "addressBookSha256",
    "minChainRev",
]
# Optional keys (absent = not set): `memberPruneRetain` (CORE-N5, blocks a member keeps, at least
# MIN_MEMBER_PRUNE_RETAIN), `retired` (CORE-N2, why the network is retired; refused like unset) and
# `nodeCheckpoint` (the [checkpoint] interval, committeeSize and voteDepth the node config repeats,
# for a genesis that compiles them; written by scripts/network-cut.py apply from the cut's
# chainParams; absent = the template's [checkpoint] section).
# G-SEC PAY-14 / PAY-11: `payoutsOpen` (a bool, absent = false) and `flCodePins` (each FL contract
# by its address-book name: an address and keccak256 of its runtime code from the root book, or
# both null with a `pending` reason), the same rule as network_profile.rs ready().
# L0-WP01t: `flCoordinator` (the network's FL coordinator; absent or null = not published), the
# same rule as network_profile.rs fl_coordinator().
# CUTOVER B-10: `pqAccounts` (network_profile.rs PqAccounts, read through aa_client
# AaStack::from_profile) and `starkMembership` (network_profile.rs StarkMembership on the network-cut
# branch L0-WP09r, read through membership_stark::gate); `sections` writes both.
OPTIONAL = ["memberPruneRetain", "retired", "nodeCheckpoint", "payoutsOpen", "flCodePins", "flCoordinator",
            "pqAccounts", "starkMembership"]
PQ_ACCOUNTS_KEYS = {"entryPoint", "factory", "implementation", "paymaster", "bundlerUrl", "sponsorUrl"}
STARK_KEYS = {"verifierPrecompile", "airId", "paramSet", "mintContract", "attestorRegistry", "credScope",
              "registryFromBlock"}
# What this build proves for (membership_stark.rs VERIFIER_PRECOMPILE; citrate-stark AirId::MembershipV2 and
# PARAMS_B_PROVEN.name at the chain rev the prover pins). membership_stark::gate refuses any other value.
STARK_PRECOMPILE = "0x0000000000000000000000000000000000000131"
STARK_AIR_ID = 2
STARK_PARAM_SET = "KB8-K384-SHA3_384-R8-Q140-QP20-BP10-A2-IB"
STARK_CRED_SCOPE = 1  # MemberSBTv2.SCOPE (AttestorRegistry.SCOPE_KYC_INDIVIDUAL)
FL_COORDINATOR_KEYS = {"url", "operator", "operatorAddress"}
# L0-WP02k: the coordinator's pinned ML-DSA-65 catalogue key (0x + 1952 bytes hex), optional.
FL_COORDINATOR_OPTIONAL = {"operatorMldsaPub"}
MLDSA65_PUB = re.compile(r"0x[0-9a-fA-F]{3904}")
HIDDEN = re.compile("[\u0000-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]")
FL_PIN_CONTRACTS = {"WorkMarket", "FLRoundVerifier", "FederatedRoundLedger", "DatasetRegistry", "PatronageLedger", "LoRAFactory"}
NODE_CHECKPOINT_KEYS = {"interval", "committeeSize", "voteDepth"}
KNOWN = set(FIELDS) | {"label", "pending"} | set(OPTIONAL)
# The undo window (ADR CV-7a): network_profile.rs MIN_MEMBER_PRUNE_RETAIN.
MIN_MEMBER_PRUNE_RETAIN = 10_000
# The r1007 cut file (CORE-N1): when its profile is the active one, a release also needs the cut
# complete and applied (scripts/network-cut.py check --release).
CUT = REPO / "release" / "network-cut.json"
CUT_PY = REPO / "scripts" / "network-cut.py"
# What a reroll produces; the only values `fill` writes.
FILLED = ["genesisHash", "addressBookSha256", "minChainRev"]

# Always used with .fullmatch: Python's `$` also matches before a final "\n", and .match anchors
# only the start, so a partial match would let "value\n" through (the Rust and TS rules refuse it).
HASH = re.compile(r"0x[0-9a-fA-F]{64}")
SHA256 = re.compile(r"[0-9a-f]{64}")
REV = re.compile(r"[0-9a-f]{40}")
ADDR = re.compile(r"0x[0-9a-fA-F]{40}")
NETWORK = re.compile(r"[A-Za-z0-9_-]+")
GENESIS_PROFILE = re.compile(r"[a-z0-9_]+")
NODE_GENESIS_KEYS = {"genesisHash", "nodeDefault", "compiledActivations"}
BOOTNODE = re.compile(r"noise_[0-9a-fA-F]{64}@[A-Za-z0-9.-]+:([0-9]+)")
# The canonical book's required keys (citrate-chain contracts/addresses/schema.json).
BOOK_REQUIRED = ["chainId", "chainName", "deployer", "contracts", "aaStack", "genesis"]
# CUTOVER B-13: the TOK1B block-0 book (DeployTok1bGenesis.s.sol, X22 shape) has no aaStack section;
# its other rules (TOK1B pins, one paymaster, no r1007 contract) are sync-addresses.py's, run below.
TOK1B_REGENERATOR = "contracts/script/DeployTok1bGenesis.s.sol"
TOK1B_BOOK_REQUIRED = [k for k in BOOK_REQUIRED if k != "aaStack"]
BOOK_SECTIONS = ["contracts", "aaStack", "genesis", "planned"]


class Refused(Exception):
    pass


def die(cmd: str, msg: str) -> None:
    print(f"network-profile {cmd}: REFUSED: {msg}", file=sys.stderr)
    sys.exit(1)


def load(path: Path) -> dict:
    try:
        data = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        raise Refused(f"{path} cannot be read: {e}")
    if not isinstance(data, dict) or not isinstance(data.get("profiles"), dict):
        raise Refused(f"{path} has no profiles")
    if not isinstance(data.get("active"), str):
        raise Refused(f"{path} has no active profile")
    node = data.get("nodeGenesisProfiles")
    if not isinstance(node, dict) or not node:
        raise Refused(f"{path} has no nodeGenesisProfiles (the genesis profiles the bundled node builds)")
    for name, g in node.items():
        if not GENESIS_PROFILE.fullmatch(name):
            raise Refused(f"nodeGenesisProfiles: {name!r} is not a genesis profile name")
        if not isinstance(g, dict) or set(g) != NODE_GENESIS_KEYS:
            raise Refused(f"nodeGenesisProfiles.{name} must have exactly {sorted(NODE_GENESIS_KEYS)}")
        h = g["genesisHash"]
        if not (isinstance(h, str) and HASH.fullmatch(h)) or set(h[2:]) == {"0"}:
            raise Refused(f"nodeGenesisProfiles.{name}.genesisHash {h!r} is not a block hash")
        if not all(isinstance(g[k], bool) for k in ("nodeDefault", "compiledActivations")):
            raise Refused(f"nodeGenesisProfiles.{name}: nodeDefault and compiledActivations are true or false")
    for pid, p in data["profiles"].items():
        if not isinstance(p, dict):
            raise Refused(f"profile {pid} is not an object")
        unknown = sorted(set(p) - KNOWN)
        if unknown:
            raise Refused(f"profile {pid} has unknown keys {unknown}")
        absent = [f for f in FIELDS + ["label"] if f not in p]
        if absent:
            raise Refused(f"profile {pid} lacks {absent} (an unset value is null, not absent)")
    return data


def optional_problems(p: dict) -> list:
    """The optional keys, where present and set: the same rule as network_profile.rs ready()."""
    out = []
    n = p.get("memberPruneRetain")
    if n is not None and (not isinstance(n, int) or isinstance(n, bool) or n < MIN_MEMBER_PRUNE_RETAIN):
        out.append(f"memberPruneRetain {n!r} is below the {MIN_MEMBER_PRUNE_RETAIN}-block undo window (ADR CV-7a)")
    r = p.get("retired")
    if r is not None and not (isinstance(r, str) and r.strip()):
        out.append("retired is not a reason")
    c = p.get("nodeCheckpoint")
    if c is not None and not (isinstance(c, dict) and set(c) == NODE_CHECKPOINT_KEYS and all(
            isinstance(v, int) and not isinstance(v, bool) and v > 0 for v in c.values())):
        out.append("nodeCheckpoint is not {interval, committeeSize, voteDepth} of positive integers")
    if "payoutsOpen" in p and not isinstance(p["payoutsOpen"], bool):
        out.append("payoutsOpen is not true or false")
    pins = p.get("flCodePins")
    if pins is not None:
        if not isinstance(pins, dict) or set(pins) != FL_PIN_CONTRACTS:
            out.append(f"flCodePins must name exactly {sorted(FL_PIN_CONTRACTS)}")
        else:
            for name, pin in sorted(pins.items()):
                out += [f"flCodePins.{name}: {e}" for e in fl_pin_problems(pin)]
    co = p.get("flCoordinator")
    if co is not None:
        out += [f"flCoordinator.{e}" for e in fl_coordinator_problems(co)]
    pa = p.get("pqAccounts")
    if pa is not None:
        out += [f"pqAccounts.{e}" for e in pq_accounts_problems(pa)]
    sm = p.get("starkMembership")
    if sm is not None:
        out += [f"starkMembership.{e}" for e in stark_membership_problems(sm)]
    return out


def is_address(a) -> bool:
    return isinstance(a, str) and bool(ADDR.fullmatch(a)) and set(a[2:].lower()) != {"0"}


def plain_https(url) -> bool:
    """https://<host>[:port][/path], ASCII, no credentials, query or fragment (the release rule; the
    Rust reader also takes http to a loopback devnet, which a release profile never names)."""
    if not (isinstance(url, str) and url.isascii() and not HIDDEN.search(url)
            and not any(ch.isspace() or ch in "\\@?#" for ch in url)):
        return False
    u = urllib.parse.urlsplit(url)
    try:
        u.port
    except ValueError:
        return False
    return u.scheme == "https" and bool(u.hostname)


def pq_accounts_problems(pa) -> list:
    """network_profile.rs PqAccounts (deny_unknown_fields) + aa_client AaStack::from_profile."""
    if not isinstance(pa, dict) or set(pa) != PQ_ACCOUNTS_KEYS:
        return [f"must be exactly {sorted(PQ_ACCOUNTS_KEYS)}"]
    out = [f"{k} is not an address" for k in ("entryPoint", "factory", "implementation", "paymaster")
           if not is_address(pa[k])]
    out += [f"{k} is not a plain https URL" for k in ("bundlerUrl", "sponsorUrl") if not plain_https(pa[k])]
    return out


def stark_membership_problems(sm) -> list:
    """network_profile.rs StarkMembership (deny_unknown_fields; u32 / u8 / u64)."""
    if not isinstance(sm, dict) or set(sm) != STARK_KEYS:
        return [f"must be exactly {sorted(STARK_KEYS)}"]
    out = []
    uint = lambda v, bits: isinstance(v, int) and not isinstance(v, bool) and 0 <= v < (1 << bits)
    if not (isinstance(sm["verifierPrecompile"], str) and ADDR.fullmatch(sm["verifierPrecompile"])):
        out.append("verifierPrecompile is not an address")
    for k in ("mintContract", "attestorRegistry"):
        if not is_address(sm[k]):
            out.append(f"{k} is not an address")
    if not uint(sm["airId"], 32):
        out.append("airId is not a u32")
    if not (isinstance(sm["paramSet"], str) and sm["paramSet"].strip() and not HIDDEN.search(sm["paramSet"])):
        out.append("paramSet is not a parameter set name")
    if not uint(sm["credScope"], 8):
        out.append("credScope is not a u8")
    if not uint(sm["registryFromBlock"], 64):
        out.append("registryFromBlock is not a u64")
    return out


def fl_coordinator_problems(co) -> list:
    if not isinstance(co, dict) or not FL_COORDINATOR_KEYS <= set(co) <= FL_COORDINATOR_KEYS | FL_COORDINATOR_OPTIONAL:
        return [f"must be exactly {sorted(FL_COORDINATOR_KEYS)} (+ optional {sorted(FL_COORDINATOR_OPTIONAL)})"]
    out = []
    url = co["url"]
    ok = isinstance(url, str) and url.isascii() and not HIDDEN.search(url) and not any(
        ch.isspace() or ch in "\\@" for ch in url)
    if ok:
        u = urllib.parse.urlsplit(url)
        try:
            u.port
        except ValueError:
            ok = False
        ok = ok and u.scheme == "https" and bool(u.hostname) and not u.query and not u.fragment \
            and "?" not in url and "#" not in url
    if not ok:
        out.append("url is not a plain https URL (a host, no user, query or fragment)")
    op = co["operator"]
    if not (isinstance(op, str) and op.strip() and len(op.strip().encode()) <= 120 and not HIDDEN.search(op)):
        out.append("operator is missing, too long or holds hidden characters")
    a = co["operatorAddress"]
    if not (isinstance(a, str) and ADDR.fullmatch(a)) or set(a[2:].lower()) == {"0"}:
        out.append("operatorAddress is not an address")
    k = co.get("operatorMldsaPub")
    if k is not None:  # absent or null = not pinned yet (the app then refuses every catalogue)
        if not (isinstance(k, str) and MLDSA65_PUB.fullmatch(k)):
            out.append("operatorMldsaPub is not an ML-DSA-65 public key (0x + 1952 bytes hex)")
    return out


def fl_pin_problems(pin) -> list:
    if not isinstance(pin, dict) or not set(pin) <= {"address", "codeHash", "pending"} or not {"address", "codeHash"} <= set(pin):
        return ["is not {address, codeHash, pending?}"]
    a, h = pin["address"], pin["codeHash"]
    if a is None and h is None:
        why = pin.get("pending")
        return [] if isinstance(why, str) and why.strip() else ["is not pinned and names no pending reason"]
    out = []
    if not (isinstance(a, str) and ADDR.fullmatch(a)) or set(a[2:]) == {"0"}:
        out.append(f"address {a!r} is not an address")
    if not (isinstance(h, str) and HASH.fullmatch(h)) or set(h[2:]) == {"0"}:
        out.append(f"codeHash {h!r} is not a code hash")
    return out


def unset(p: dict) -> list:
    return [f for f in FIELDS if p.get(f) is None]


def problems(p: dict, node: dict) -> list:
    """Why a profile is not ready: every unset value, else every malformed one.

    The same rule as network_profile.rs `NetworkProfile::ready` and profile.ts `profileProblems`;
    scripts/fill-network-profile.test.mjs checks the three agree. `node` is nodeGenesisProfiles.
    """
    missing = unset(p)
    if missing:
        return [f"{f} not set" for f in missing]
    out = []
    cid = p["chainId"]
    if not isinstance(cid, int) or isinstance(cid, bool) or cid <= 0:
        out.append("chainId is not a chain id")
    g = p["genesisHash"]
    if not (isinstance(g, str) and HASH.fullmatch(g)) or set(g[2:]) == {"0"}:
        out.append("genesisHash is not a block hash")
    gp = p["genesisProfile"]
    if not (isinstance(gp, str) and GENESIS_PROFILE.fullmatch(gp) and gp in node):
        out.append("genesisProfile is not a genesis profile the bundled node builds")
    n = p["nodeNetwork"]
    if not (isinstance(n, str) and NETWORK.fullmatch(n)):
        out.append("nodeNetwork is malformed")
    for f in ("rpcUrl", "explorerUrl", "faucetUrl"):
        v = p[f]
        if not (isinstance(v, str) and v.startswith("https://") and len(v) > 8 and not re.search(r"\s", v)):
            out.append(f"{f} is not an https URL")
    b = p["bootnodes"]
    if not isinstance(b, list) or not b:
        out.append("bootnodes is empty")
    elif not all(isinstance(x, str) and (m := BOOTNODE.fullmatch(x)) and 0 < int(m.group(1)) <= 65535 for x in b):
        out.append("bootnodes has a malformed entry")
    if not (isinstance(p["addressBook"], str) and p["addressBook"]):
        out.append("addressBook is empty")
    d = p["addressBookSha256"]
    if not (isinstance(d, str) and SHA256.fullmatch(d)) or set(d) == {"0"}:
        out.append("addressBookSha256 is not a sha256 digest")
    r = p["minChainRev"]
    if not (isinstance(r, str) and REV.fullmatch(r)) or set(r) == {"0"}:
        out.append("minChainRev is not a commit")
    return out


def pending_problems(pid: str, p: dict) -> list:
    pending = p.get("pending") or {}
    if not isinstance(pending, dict):
        return [f"profile {pid}: pending is not an object"]
    out = []
    for f in unset(p):
        why = pending.get(f)
        if not isinstance(why, str) or not why.strip():
            out.append(f"profile {pid}: {f} is unset with no reason in pending")
    for f in pending:
        if p.get(f) is not None:
            out.append(f"profile {pid}: pending has a reason for {f}, which is set")
    return out


def genesis_binding(p: dict, node: dict) -> list:
    """A set genesis must be the block 0 the profile's genesis profile builds (RC52): the node is
    told the genesis profile, so any other genesis is one this build's node never syncs."""
    g, gp = p.get("genesisHash"), p.get("genesisProfile")
    if not isinstance(g, str) or not isinstance(gp, str) or gp not in node:
        return []
    want = node[gp]["genesisHash"].lower()
    if g.lower() != want:
        return [f"genesisHash {g} is not the block 0 the bundled node builds for genesis profile {gp} ({want})"]
    return []


def set_problems(p: dict, node: dict) -> list:
    """Malformed values among those that ARE set (an unset profile may still be shipped inactive)."""
    probe = dict(p)
    # Stand-ins only for the unset values, so problems() checks the set ones.
    stand_in = {
        "chainId": 1,
        "genesisHash": "0x" + "1" * 64,
        "genesisProfile": next(iter(node)),
        "nodeNetwork": "n",
        "rpcUrl": "https://x",
        "explorerUrl": "https://x",
        "faucetUrl": "https://x",
        "bootnodes": ["noise_" + "1" * 64 + "@h:1"],
        "addressBook": "x",
        "addressBookSha256": "1" * 64,
        "minChainRev": "1" * 40,
    }
    for f in unset(p):
        probe[f] = stand_in[f]
    return problems(probe, node)


def check_book(path: Path, chain_id: int, genesis: str) -> bytes:
    try:
        raw = path.read_bytes()
        book = json.loads(raw)
    except (OSError, ValueError) as e:
        raise Refused(f"address book {path} cannot be read: {e}")
    if not isinstance(book, dict):
        raise Refused(f"address book {path} is not an object")
    shape = TOK1B_BOOK_REQUIRED if book.get("regenerator") == TOK1B_REGENERATOR else BOOK_REQUIRED
    absent = [k for k in shape if k not in book]
    if absent:
        raise Refused(f"address book {path} is not a canonical book: it lacks {absent}")
    bid = book["chainId"]
    if not isinstance(bid, int) or isinstance(bid, bool):
        raise Refused(f"address book chainId {bid!r} is not an integer")
    if bid != chain_id:
        raise Refused(f"address book is for chain {bid}, the profile is chain {chain_id}")
    if not (isinstance(book["deployer"], str) and ADDR.fullmatch(book["deployer"])):
        raise Refused(f"address book deployer {book['deployer']!r} is not an address")
    for s in BOOK_SECTIONS:
        if s not in book:
            continue
        sec = book[s]
        if not isinstance(sec, dict):
            raise Refused(f"address book section {s} is not a map")
        bad = [f"{s}.{k} = {v!r}" for k, v in sec.items() if not (isinstance(v, str) and ADDR.fullmatch(v))]
        if bad:
            raise Refused("not an address in the book: " + ", ".join(bad))
    if not book["contracts"]:
        raise Refused("address book has no contracts")
    if "genesisHash" in book and str(book["genesisHash"]).lower() != genesis:
        raise Refused(f"address book genesisHash {book['genesisHash']} != --genesis-hash {genesis}")
    # The pins the app needs, with its own duplicate and shape checks (no network: no --rpc).
    r = subprocess.run(
        [sys.executable, "-I", str(SYNC), "--book", str(path), "--genesis", genesis, "--check"],
        capture_output=True,
        text=True,
    )
    if r.returncode != 0:
        raise Refused("address book fails scripts/sync-addresses.py --check: " + (r.stderr or r.stdout).strip())
    return raw


def embedded_book_problems(book_path: Path, p: dict) -> list:
    """The embedded book is bound to the canonical book the profile pins: the canonical copy kept
    next to it has the profile's addressBookSha256 (recomputed here), and regenerating from that
    copy gives the embedded book byte for byte. An edited, stale or hand-made embedded book fails."""
    canon = book_path.with_name(book_path.stem + ".canonical.json")
    try:
        raw = canon.read_bytes()
    except OSError as e:
        return [f"canonical book {canon} cannot be read ({e}); regenerate the embedded book with scripts/sync-addresses.py"]
    digest = hashlib.sha256(raw).hexdigest()
    if digest != p["addressBookSha256"]:
        return [f"canonical book {canon} sha256 {digest} != profile addressBookSha256 {p['addressBookSha256']} "
                "(the embedded book was generated from another book; regenerate it from the pinned one)"]
    try:
        embedded = book_path.read_bytes()
        router = "InferenceRouter" in (json.loads(embedded).get("addresses") or {})
    except (OSError, ValueError) as e:
        return [f"embedded book {book_path} cannot be read: {e}"]
    with tempfile.TemporaryDirectory(prefix="network-profile-") as tmp:
        out = Path(tmp) / book_path.name
        cmd = [sys.executable, "-I", str(SYNC), "--book", str(canon), "--genesis", str(p["genesisHash"]).lower(),
               "--out", str(out)] + (["--with-inference-router"] if router else [])
        r = subprocess.run(cmd, capture_output=True, text=True)
        if r.returncode != 0:
            return [f"the canonical book {canon} does not generate a book: " + (r.stderr or r.stdout).strip()]
        if out.read_bytes() != embedded:
            return [f"embedded book {book_path} is not the book scripts/sync-addresses.py generates from the canonical "
                    f"book (sha256 {digest}); regenerate it, never edit it"]
    return []


def cut_profile():
    """The profile the cut file (release/network-cut.json) targets, or None without one."""
    try:
        return json.loads(CUT.read_text()).get("profile")
    except (OSError, ValueError, AttributeError):
        return None


def write_atomic(path: Path, data: dict) -> None:
    text = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
    mode = path.stat().st_mode & 0o777
    fd, tmp = tempfile.mkstemp(dir=str(path.parent), prefix=".profiles.", suffix=".tmp")
    try:
        # mkstemp creates 0600; keep the mode of the file being replaced.
        os.fchmod(fd, mode)
        with os.fdopen(fd, "w") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def cmd_fill(a) -> None:
    path = Path(a.profiles)
    data = load(path)
    pid = a.profile
    if pid not in data["profiles"]:
        raise Refused(f"no profile {pid!r} in {path} (known: {', '.join(sorted(data['profiles']))})")
    p = data["profiles"][pid]

    if not isinstance(a.genesis_hash, str) or not HASH.fullmatch(a.genesis_hash):
        raise Refused(f"--genesis-hash must be 0x + 64 hex, got {a.genesis_hash!r}")
    genesis = a.genesis_hash.lower()
    if set(genesis[2:]) == {"0"}:
        raise Refused("--genesis-hash is zero")
    for oid, o in data["profiles"].items():
        if oid != pid and isinstance(o.get("genesisHash"), str) and o["genesisHash"].lower() == genesis:
            raise Refused(f"--genesis-hash {genesis} is already the genesis of profile {oid}; a reroll has a new one")
    rev = a.min_chain_rev
    if not isinstance(rev, str) or not REV.fullmatch(rev.lower()):
        raise Refused(f"--min-chain-rev must be a full 40-hex commit, got {rev!r}")
    rev = rev.lower()
    if set(rev) == {"0"}:
        raise Refused("--min-chain-rev is zero")

    others = [f for f in unset(p) if f not in FILLED]
    if others:
        raise Refused(
            f"profile {pid} also has {others} unset; this fills only the reroll values {FILLED}"
        )
    chain_id = p["chainId"]
    raw = check_book(Path(a.address_book), chain_id, genesis)
    digest = hashlib.sha256(raw).hexdigest()

    new = {"genesisHash": genesis, "addressBookSha256": digest, "minChainRev": rev}
    already = [f for f in FILLED if p[f] is not None and p[f] != new[f]]
    if already and not a.replace:
        raise Refused(f"profile {pid} already has {already} set; pass --replace to overwrite")

    filled = dict(p)
    filled.update(new)
    filled["pending"] = {k: v for k, v in (p.get("pending") or {}).items() if k not in FILLED}
    left = problems(filled, data["nodeGenesisProfiles"]) + pending_problems(pid, filled)
    if left:
        raise Refused(f"profile {pid} would not be ready after the fill: {left}")

    # Rewrite only the reroll values (key order and every other value are kept).
    for f in FILLED:
        p[f] = new[f]
    p["pending"] = filled["pending"]
    if a.activate:
        data["active"] = pid
    write_atomic(path, data)
    print(f"network-profile fill: {pid}: genesisHash={genesis}")
    print(f"network-profile fill: {pid}: addressBookSha256={digest} ({a.address_book})")
    print(f"network-profile fill: {pid}: minChainRev={rev}")
    if a.activate:
        print(f"network-profile fill: {pid} is now the active profile.")
        print("  Next: scripts/sync-addresses.py --book <that book> --genesis " + genesis + " --rpc <rpc>")
        print("        set MIN_CHAIN_REV in scripts/build-sidecar.sh to " + rev)
        print("        scripts/check-network-profile.sh --release --require-active " + pid)


def cmd_check(a) -> None:
    path = Path(a.profiles)
    data = load(path)
    errors = []
    node = data["nodeGenesisProfiles"]
    for pid, p in data["profiles"].items():
        errors += [f"profile {pid}: {e}" for e in set_problems(p, node)]
        errors += [f"profile {pid}: {e}" for e in optional_problems(p)]
        errors += [f"profile {pid}: {e}" for e in genesis_binding(p, node)]
        errors += pending_problems(pid, p)
    active = data["active"]
    if active not in data["profiles"]:
        errors.append(f"active profile {active!r} does not exist")
    elif data["profiles"][active].get("retired") is not None:
        # CORE-N2: never the target of a build, release or not.
        errors.append(f"active profile {active} is retired ({data['profiles'][active]['retired']}); "
                      "a build may not target a retired network")
    elif a.release:
        p = data["profiles"][active]
        miss = unset(p)
        cut = cut_profile()
        if miss:
            how = (f"the {active} network cut: fill release/network-cut.json, then scripts/network-cut.py apply"
                   if cut == active else "scripts/fill-network-profile.sh")
            errors.append(
                f"active profile {active} has unset values {miss}; a release build must not ship "
                f"a profile that refuses to sign (fill it: {how})"
            )
        else:
            errors += [f"active profile {active}: {e}" for e in problems(p, node)]
            book_path = Path(a.app_book_dir) / p["addressBook"]
            try:
                book = json.loads(book_path.read_text())
                if book.get("chainId") != p["chainId"]:
                    errors.append(f"embedded book {book_path} is chain {book.get('chainId')}, profile is {p['chainId']}")
                if str(book.get("genesisHash", "")).lower() != str(p["genesisHash"]).lower():
                    errors.append(
                        f"embedded book {book_path} genesis {book.get('genesisHash')} != profile {p['genesisHash']} "
                        "(regenerate it: scripts/sync-addresses.py)"
                    )
            except (OSError, ValueError) as e:
                errors.append(f"embedded book {book_path} cannot be read: {e}")
            errors += embedded_book_problems(book_path, p)
            try:
                m = re.search(r'^MIN_CHAIN_REV="([0-9a-f]{40})"', Path(a.sidecar).read_text(), re.M)
                if not m:
                    errors.append(f"{a.sidecar} has no MIN_CHAIN_REV")
                elif m.group(1) != p["minChainRev"]:
                    errors.append(f"{a.sidecar} MIN_CHAIN_REV {m.group(1)} != profile minChainRev {p['minChainRev']}")
            except OSError as e:
                errors.append(f"{a.sidecar} cannot be read: {e}")
            if a.canonical_book:
                try:
                    d = hashlib.sha256(Path(a.canonical_book).read_bytes()).hexdigest()
                except OSError as e:
                    raise Refused(f"{a.canonical_book} cannot be read: {e}")
                if d != p["addressBookSha256"]:
                    errors.append(f"{a.canonical_book} sha256 {d} != profile addressBookSha256 {p['addressBookSha256']}")
        # CORE-N1: the cut file that targets the active profile must be complete and applied.
        if cut == active and Path(a.profiles).resolve() == PROFILES.resolve():
            r = subprocess.run([sys.executable, "-I", str(CUT_PY), "check", "--release", "--cut-only"],
                               capture_output=True, text=True)
            if r.returncode != 0:
                errors += [f"network-cut: {l}" for l in (r.stderr or r.stdout).strip().splitlines()]
    if a.require_active and active != a.require_active:
        errors.append(f"active profile is {active!r}, required {a.require_active!r}")
    if errors:
        for e in errors:
            print(f"network-profile check: FAIL: {e}", file=sys.stderr)
        sys.exit(1)
    inactive = [pid for pid, p in data["profiles"].items() if pid != active and unset(p)]
    note = f"; not set (inactive): {', '.join(inactive)}" if inactive else ""
    print(f"network-profile check: OK (active {active}{', release' if a.release else ''}{note})")


# ---------------------------------------------------------------------------------------------
# CUTOVER B-10: `sections`, the TOK1B soak profile's pqAccounts / starkMembership / flCoordinator.
# ---------------------------------------------------------------------------------------------
# Keccak-256 (the Ethereum hash: Keccak-f[1600], rate 136, padding 0x01). hashlib's sha3_256 pads
# with 0x06 and gives other digests, so it cannot stand in. Used for the pq-keygen key check and
# the function selectors of the --rpc checks.
_KECCAK_RC = [
    0x0000000000000001, 0x0000000000008082, 0x800000000000808A, 0x8000000080008000,
    0x000000000000808B, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
    0x000000000000008A, 0x0000000000000088, 0x0000000080008009, 0x000000008000000A,
    0x000000008000808B, 0x800000000000008B, 0x8000000000008089, 0x8000000000008003,
    0x8000000000008002, 0x8000000000000080, 0x000000000000800A, 0x800000008000000A,
    0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
]
_KECCAK_ROT = [[0, 36, 3, 41, 18], [1, 44, 10, 45, 2], [62, 6, 43, 15, 61], [28, 55, 25, 21, 56], [27, 20, 39, 8, 14]]
_M64 = (1 << 64) - 1


def _keccak_f(st: list) -> None:
    for rc in _KECCAK_RC:
        c = [st[x] ^ st[x + 5] ^ st[x + 10] ^ st[x + 15] ^ st[x + 20] for x in range(5)]
        d = [c[(x - 1) % 5] ^ (((c[(x + 1) % 5] << 1) | (c[(x + 1) % 5] >> 63)) & _M64) for x in range(5)]
        st[:] = [st[i] ^ d[i % 5] for i in range(25)]
        b = [0] * 25
        for x in range(5):
            for y in range(5):
                r, v = _KECCAK_ROT[x][y], st[x + 5 * y]
                b[y + 5 * ((2 * x + 3 * y) % 5)] = ((v << r) | (v >> (64 - r))) & _M64 if r else v
        st[:] = [b[i] ^ ((~b[(i % 5 + 1) % 5 + 5 * (i // 5)]) & b[(i % 5 + 2) % 5 + 5 * (i // 5)]) for i in range(25)]
        st[0] ^= rc


def keccak256(data: bytes) -> bytes:
    rate = 136
    msg = bytearray(data) + b"\x01" + b"\x00" * ((-len(data) - 1) % rate)
    msg[-1] |= 0x80
    st = [0] * 25
    for off in range(0, len(msg), rate):
        for i in range(rate // 8):
            st[i] ^= int.from_bytes(msg[off + 8 * i:off + 8 * i + 8], "little")
        _keccak_f(st)
    return b"".join(st[i].to_bytes(8, "little") for i in range(4))


KEYGEN_LINE = re.compile(r"(OPERATOR_MLDSA_PUB|OPERATOR_MLDSA_PUB_KECCAK)=(0x[0-9a-fA-F]*)")


def read_keygen(path: Path) -> str:
    """The ML-DSA-65 public key from `citrate-training-coordinator pq-keygen`'s output: exactly its two
    lines, and the key only when its keccak256 equals the one it printed. The seed never leaves the
    FL host; a file that looks like the seed is refused by name."""
    try:
        text = path.read_text()
    except (OSError, UnicodeDecodeError) as e:
        raise Refused(f"--fl-keygen {path} cannot be read: {e}")
    lines = [l.strip() for l in text.splitlines() if l.strip()]
    if len(lines) == 1 and re.fullmatch(r"(0x)?[0-9a-fA-F]{64}", lines[0]):
        raise Refused(f"--fl-keygen {path} looks like the catalogue SEED file; pass the two lines pq-keygen "
                      "PRINTED (OPERATOR_MLDSA_PUB=..., OPERATOR_MLDSA_PUB_KECCAK=...). The seed never leaves the FL host.")
    got = {}
    for l in lines:
        m = KEYGEN_LINE.fullmatch(l)
        if not m or m.group(1) in got:
            raise Refused(f"--fl-keygen {path} is not pq-keygen's output: exactly the lines "
                          "OPERATOR_MLDSA_PUB=0x... and OPERATOR_MLDSA_PUB_KECCAK=0x..., nothing else")
        got[m.group(1)] = m.group(2).lower()
    if set(got) != {"OPERATOR_MLDSA_PUB", "OPERATOR_MLDSA_PUB_KECCAK"}:
        raise Refused(f"--fl-keygen {path} is not pq-keygen's output: it needs both OPERATOR_MLDSA_PUB and OPERATOR_MLDSA_PUB_KECCAK")
    pub = got["OPERATOR_MLDSA_PUB"]
    if not MLDSA65_PUB.fullmatch(pub):
        raise Refused(f"--fl-keygen: OPERATOR_MLDSA_PUB is not an ML-DSA-65 public key (0x + 1952 bytes hex, got {(len(pub) - 2) // 2} bytes)")
    k = "0x" + keccak256(bytes.fromhex(pub[2:])).hex()
    if k != got["OPERATOR_MLDSA_PUB_KECCAK"]:
        raise Refused(f"--fl-keygen: keccak256 of OPERATOR_MLDSA_PUB is {k}, not the printed {got['OPERATOR_MLDSA_PUB_KECCAK']} "
                      "(a truncated or edited copy)")
    return pub


def read_root_book(path: Path, chain_id: int) -> dict:
    """The FINAL root book's addresses for the sections (X22 shape: one `*Paymaster*` entry)."""
    try:
        book = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        raise Refused(f"--book {path} cannot be read: {e}")
    if not isinstance(book, dict) or not isinstance(book.get("contracts"), dict):
        raise Refused(f"--book {path} has no contracts map")
    bid = book.get("chainId")
    if not isinstance(bid, int) or isinstance(bid, bool) or bid != chain_id:
        raise Refused(f"--book is for chain {bid!r}, the profile is chain {chain_id}")
    c = book["contracts"]
    pms = sorted(n for n in c if "paymaster" in n.lower())
    if len(pms) != 1:
        raise Refused(f"--book must carry exactly one block-0 paymaster (a *Paymaster* entry); found {pms or 'none'}")
    want = {"EntryPoint": "EntryPoint", "PQAccountFactory": "PQAccountFactory", "PQAccount": "PQAccount",
            "Paymaster": pms[0], "MemberSBTv2": "MemberSBTv2", "AttestorRegistry": "AttestorRegistry"}
    out, bad = {}, []
    for k, name in want.items():
        a = c.get(name)
        if not is_address(a):
            bad.append(f"{name} = {a!r}")
        else:
            out[k] = a.lower()
    if bad:
        raise Refused("--book: not a non-zero address: " + ", ".join(bad))
    if len(set(out.values())) != len(out):
        raise Refused("--book: two of " + ", ".join(want.values()) + " share an address")
    out["_all"] = {str(v).lower() for v in c.values() if isinstance(v, str)}
    return out


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise Refused(f"--rpc redirected ({code}); give the RPC's own URL")


def rpc(url: str, method: str, params: list):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(url, data=body, headers={"content-type": "application/json"})
    try:
        with urllib.request.build_opener(_NoRedirect).open(req, timeout=20) as r:
            resp = json.loads(r.read(1 << 20))
    except Refused:
        raise
    except Exception as e:  # noqa: BLE001 - any failure to ask the chain refuses
        raise Refused(f"--rpc {method} failed: {e}")
    if not isinstance(resp, dict) or resp.get("error") or "result" not in resp:
        raise Refused(f"--rpc {method} answered no result: {resp.get('error') if isinstance(resp, dict) else resp!r}")
    return resp["result"]


def _selector(sig: str) -> str:
    return "0x" + keccak256(sig.encode()).hex()[:8]


def _call_word(url: str, to: str, sig: str) -> str:
    r = rpc(url, "eth_call", [{"to": to, "data": _selector(sig)}, "latest"])
    if not (isinstance(r, str) and re.fullmatch(r"0x[0-9a-fA-F]{64}", r)):
        raise Refused(f"--rpc {to}.{sig} returned {r!r}, not one word")
    return r[2:].lower()


def live_problems(url: str, p: dict, b: dict, operator: str | None) -> list:
    out = []
    cid = rpc(url, "eth_chainId", [])
    if not (isinstance(cid, str) and re.fullmatch(r"0x[0-9a-fA-F]+", cid)) or int(cid, 16) != p["chainId"]:
        out.append(f"the RPC's chain is {cid!r}, the profile is chain {p['chainId']}")
        return out
    if p.get("genesisHash"):
        blk = rpc(url, "eth_getBlockByNumber", ["0x0", False])
        h = blk.get("hash") if isinstance(blk, dict) else None
        if not isinstance(h, str) or h.lower() != p["genesisHash"].lower():
            out.append(f"the RPC's block 0 is {h!r}, the profile's genesis is {p['genesisHash']}")
            return out
    names = {"EntryPoint": b["EntryPoint"], "PQAccountFactory": b["PQAccountFactory"], "PQAccount": b["PQAccount"],
             "Paymaster": b["Paymaster"], "MemberSBTv2": b["MemberSBTv2"], "AttestorRegistry": b["AttestorRegistry"]}
    for n, a in names.items():
        code = rpc(url, "eth_getCode", [a, "latest"])
        if not (isinstance(code, str) and len(code) > 2):
            out.append(f"{n} {a} has no code on the chain")
    if out:
        return out
    word_addr = lambda w: "0x" + w[24:]
    if int(_call_word(url, b["MemberSBTv2"], "membershipMode()"), 16) != 1:
        out.append("MemberSBTv2.membershipMode() is not 1: the chain is not in STARK membership mode")
    if word_addr(_call_word(url, b["MemberSBTv2"], "registry()")) != b["AttestorRegistry"]:
        out.append("MemberSBTv2.registry() is not the book's AttestorRegistry")
    if int(_call_word(url, b["MemberSBTv2"], "SCOPE()"), 16) != STARK_CRED_SCOPE:
        out.append(f"MemberSBTv2.SCOPE() is not credScope {STARK_CRED_SCOPE}")
    if word_addr(_call_word(url, b["Paymaster"], "entryPoint()")) != b["EntryPoint"]:
        out.append("the paymaster's entryPoint() is not the book's EntryPoint")
    if word_addr(_call_word(url, b["PQAccount"], "entryPoint()")) != b["EntryPoint"]:
        out.append("the PQAccount implementation's entryPoint() is not the book's EntryPoint")
    if word_addr(_call_word(url, b["PQAccountFactory"], "implementation()")) != b["PQAccount"]:
        out.append("PQAccountFactory.implementation() is not the book's PQAccount")
    if operator:
        code = rpc(url, "eth_getCode", [operator, "latest"])
        if isinstance(code, str) and len(code) > 2:
            out.append(f"flCoordinator operator address {operator} has code: it must be the catalogue's EIP-191 key, "
                       "not an account (CUT-187)")
    return out


def cmd_sections(a) -> None:
    path = Path(a.profiles)
    data = load(path)
    pid = a.profile
    if pid not in data["profiles"]:
        raise Refused(f"no profile {pid!r} in {path} (known: {', '.join(sorted(data['profiles']))})")
    p = data["profiles"][pid]
    if p.get("retired") is not None:
        raise Refused(f"profile {pid} is retired")
    cid = p.get("chainId")
    if not isinstance(cid, int) or isinstance(cid, bool) or cid <= 0:
        raise Refused(f"profile {pid} has no chainId yet; run the network cut (scripts/network-cut.py fill --apply) first")
    b = read_root_book(Path(a.book), cid)

    new = {}
    new["pqAccounts"] = {
        "entryPoint": b["EntryPoint"], "factory": b["PQAccountFactory"], "implementation": b["PQAccount"],
        "paymaster": b["Paymaster"], "bundlerUrl": a.bundler_url, "sponsorUrl": a.sponsor_url,
    }
    new["starkMembership"] = {
        "verifierPrecompile": STARK_PRECOMPILE, "airId": STARK_AIR_ID, "paramSet": STARK_PARAM_SET,
        "mintContract": b["MemberSBTv2"], "attestorRegistry": b["AttestorRegistry"],
        "credScope": STARK_CRED_SCOPE, "registryFromBlock": 0,
    }
    op = (a.fl_operator_address or "").lower()
    if not is_address(op):
        raise Refused(f"--fl-operator-address {a.fl_operator_address!r} is not a non-zero address")
    if op in b["_all"]:
        raise Refused(f"--fl-operator-address {op} is a contract in the book; the flCoordinator operator is the "
                      "address of the coordinator's secp256k1 catalogue key (CUT-187), never an account")
    new["flCoordinator"] = {
        "url": a.fl_url, "operator": a.fl_operator, "operatorAddress": op,
        "operatorMldsaPub": read_keygen(Path(a.fl_keygen)),
    }
    if a.payouts_open is not None:
        new["payoutsOpen"] = a.payouts_open == "true"

    errs = pq_accounts_problems(new["pqAccounts"])
    errs = [f"--bundler-url / --sponsor-url: pqAccounts.{e}" for e in errs]
    errs += [f"starkMembership.{e}" for e in stark_membership_problems(new["starkMembership"])]
    errs += [f"--fl-url / --fl-operator: flCoordinator.{e}" for e in fl_coordinator_problems(new["flCoordinator"])]
    if errs:
        raise Refused("; ".join(errs))
    taken = {}
    for k, v in [("pqAccounts." + x, new["pqAccounts"][x]) for x in ("entryPoint", "factory", "implementation", "paymaster")] + \
            [("starkMembership." + x, new["starkMembership"][x]) for x in ("mintContract", "attestorRegistry")] + \
            [("flCoordinator.operatorAddress", op)]:
        if v in taken:
            raise Refused(f"{k} and {taken[v]} share the address {v}")
        taken[v] = k

    already = [k for k, v in new.items() if k in p and p[k] is not None and p[k] != v]
    if already and not a.replace:
        raise Refused(f"profile {pid} already has {already} set to other values; pass --replace to overwrite")
    if a.rpc:
        u = urllib.parse.urlsplit(a.rpc)
        if not (u.scheme == "https" or (u.scheme == "http" and u.hostname == "127.0.0.1")):
            raise Refused("--rpc must be https (http only to 127.0.0.1)")
        live = live_problems(a.rpc, p, b, op)
        if live:
            raise Refused("the live chain does not match: " + "; ".join(live))

    after = dict(p)
    after.update(new)
    left = optional_problems(after)
    if left:
        raise Refused(f"profile {pid} would not pass check after the write: {left}")
    if a.check:
        print(f"network-profile sections: {pid}: every check passed (--check: nothing written)")
        return
    p.update(new)
    write_atomic(path, data)
    for k in new:
        print(f"network-profile sections: {pid}: {k} written")
    print(f"network-profile sections: {pid}: operatorMldsaPub keccak256 0x{keccak256(bytes.fromhex(new['flCoordinator']['operatorMldsaPub'][2:])).hex()}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fill")
    f.add_argument("--profiles", default=str(PROFILES), help=argparse.SUPPRESS)
    f.add_argument("profile")
    f.add_argument("--genesis-hash", required=True)
    f.add_argument("--address-book", required=True)
    f.add_argument("--min-chain-rev", required=True)
    f.add_argument("--replace", action="store_true")
    f.add_argument("--activate", action="store_true")
    c = sub.add_parser("check")
    c.add_argument("--profiles", default=str(PROFILES), help=argparse.SUPPRESS)
    c.add_argument("--release", action="store_true")
    c.add_argument("--require-active")
    c.add_argument("--canonical-book")
    c.add_argument("--app-book-dir", default=str(APP_BOOK_DIR), help=argparse.SUPPRESS)
    c.add_argument("--sidecar", default=str(SIDECAR), help=argparse.SUPPRESS)
    sc = sub.add_parser("sections")
    sc.add_argument("--profiles", default=str(PROFILES), help=argparse.SUPPRESS)
    sc.add_argument("profile")
    sc.add_argument("--book", required=True)
    sc.add_argument("--bundler-url", required=True)
    sc.add_argument("--sponsor-url", required=True)
    sc.add_argument("--fl-url", required=True)
    sc.add_argument("--fl-operator", required=True)
    sc.add_argument("--fl-operator-address", required=True)
    sc.add_argument("--fl-keygen", required=True)
    sc.add_argument("--payouts-open", choices=["true", "false"])
    sc.add_argument("--rpc")
    sc.add_argument("--replace", action="store_true")
    sc.add_argument("--check", action="store_true")
    a = ap.parse_args()
    try:
        {"fill": cmd_fill, "check": cmd_check, "sections": cmd_sections}[a.cmd](a)
    except Refused as e:
        die(a.cmd, str(e))


if __name__ == "__main__":
    main()
