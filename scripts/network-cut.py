#!/usr/bin/env python3
"""Check and apply the network cut file, release/network-cut.json (0.5.3 CORE-N1/N2).

The cut file is the one place the values of a new genesis are written: block 0, the genesis
profile the node compiles, the chain parameters it compiles for that block 0, the public RPC,
the bootnode keys, the canonical address book digest, the chain rev the node and the app's chain
crates are built from, the node's consensus fingerprint, and the node bytes for macOS arm64,
Linux x86_64 and Linux aarch64. Every other file that pins one of
them is written from it, so cutting the release is a fill of this file plus `apply`.

check [--release] [--root <dir>] [--cut-only]

    The file is well formed: known keys only; every value null or well formed; the bootnodes are
    exactly boot1-3.citrate.ai and rpc.citrate.ai on 30303 with distinct keys; the macOS and
    Linux aarch64 node assets are named after the chain rev; `pending` names exactly the null values, each with a
    reason; the chain parameters are exactly the node's named set of positive integers, with an
    undo window and pruning depth the target profile's member retention covers; the RPC is https on
    a host in `rpcHosts`; the target and retired profiles exist in profiles.json.
    With --release: nothing is pending; the RPC itself answers eth_chainId with the target profile's
    chain id and eth_getBlockByNumber 0x0 with the cut's genesisHash (no redirects; an RPC that
    cannot be asked fails the check); and the cut is applied: profiles.json, build-sidecar.sh,
    components.json, runtime-deps.sha256, the two Cargo.toml files and Cargo.lock all carry its
    values. Unless --cut-only, it then runs scripts/check-network-profile.sh --release
    --require-active <profile> as well (the embedded address book and the rest of the K6 gate).

fill --values <file.json> [--chain-params-log <node.log>] [--apply] [--root <dir>]

    The one-command cut (0.5.3): write the genesis outputs, a JSON object of cut values (and
    `node.<target>` pins), into the cut file and clear them from `pending`. Refuses, writing
    nothing, on an unknown key, a null, a malformed value or a value already in the cut (the
    cut is written once). With --apply it then applies the cut, all or nothing: if the filled
    cut is incomplete or would not apply cleanly, neither the cut nor any pin is written.
    --chain-params-log takes chainParams from the node build of chainRev itself: the
    "Genesis chain parameters: name=value,..." line it logs at start-up (citrate-chain
    GenesisChainParams::render), parsed as exact integers (the TOK1B genesis compiles u64::MAX).
    Every such line in the log must be the same; a values file may repeat them exactly, never
    differ.

apply [--root <dir>]

    Refuses unless the file is complete (nothing pending, every value well formed) and the target
    profile has every other value set. Then writes, and writes nothing else:
      src-tauri/network/profiles.json   the target profile's values (`rpcUrl`, and `nodeCheckpoint`:
                                        the [checkpoint] interval, committee size and vote depth
                                        the node requires, from chainParams), `pending` emptied,
                                        `active`, its nodeGenesisProfiles entry, `retired` on each
                                        retired
      scripts/build-sidecar.sh          MIN_CHAIN_REV
      release/components.json           citrate-node source.rev, federation, the three artifacts
      src-tauri/runtime-deps.sha256     the macOS and Linux aarch64 node pin lines, and a pin for
                                        each node build's PROVENANCE record (a runtime-deps asset
                                        next to its bytes)
      src-tauri/Cargo.toml, kit/Cargo.toml   the citrate-chain crate revs
    Cargo.lock is cargo's: the command to regenerate it is printed, and `check --release` fails
    until it is run. So is the embedded address book (scripts/sync-addresses.py).

Every path is relative to --root (default: this repo), so the tests run on a copy.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

CUT = "release/network-cut.json"
PROFILES = "src-tauri/network/profiles.json"
COMPONENTS = "release/components.json"
RUNTIME_DEPS = "src-tauri/runtime-deps.sha256"
SIDECAR = "scripts/build-sidecar.sh"
CARGO_TOMLS = ["src-tauri/Cargo.toml", "kit/Cargo.toml"]
CARGO_LOCK = "Cargo.lock"

VALUES = [
    "genesisHash",
    "genesisProfile",
    "compiledActivations",
    "chainParams",
    "rpcUrl",
    "bootnodes",
    "addressBookSha256",
    "chainRev",
    "consensusFingerprint",
]
TARGETS = ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
MAC = "aarch64-apple-darwin"
# The targets whose node bytes release.yml stages from runtime-deps (its macOS job and, since
# 2026-11-08, its Linux aarch64 job on ubuntu-24.04-arm): their pin is a runtime_deps_asset named
# after the rev plus its line in runtime-deps.sha256. Linux x86_64 stays an inline sha256.
STAGED = (MAC, "aarch64-unknown-linux-gnu")
KEYS = {"_comment", "profile", "retire", "node", "pending", "rpcHosts"} | set(VALUES)
# Optional: `notBuilt` maps a node target this release does not build to why (owner 2026-11-12:
# 0.5.3 ships no Linux aarch64). Its node pin stays null and is not pending; apply pins nothing for
# it and marks it pending, with that reason, on citrate-node in components.json. The macOS node is
# always built (the release Mac).
OPTIONAL_KEYS = {"notBuilt"}
# The r1007 fleet's P2P entry points (owner decision: boot1-3 + rpc.citrate.ai).
BOOT_HOSTS = ["boot1.citrate.ai:30303", "boot2.citrate.ai:30303", "boot3.citrate.ai:30303", "rpc.citrate.ai:30303"]

# The chain parameters the node compiles for the genesis (citrate-chain core/consensus
# genesis_params.rs `GenesisChainParams`, in its field order; the node logs them at start-up as
# "Genesis chain parameters: name=value,..."). The node refuses to start when its [checkpoint]
# interval, committee_size or vote_depth differ from three of them, so the cut writes those into
# the profile (`nodeCheckpoint`), which the app renders into node.toml.
CHAIN_PARAMS = [
    "slot_duration_secs",
    "max_future_drift_secs",
    "pruning_depth",
    "undo_window",
    "ghostdag_k",
    "max_parents",
    "merge_depth",
    "checkpoint_interval",
    "committee_size",
    "checkpoint_vote_depth",
    "include_gas_limit",
    "accept_gas_limit",
    "validator_activation_height",
]
# Every chain parameter is a u64 on the node (usize ones on a 64-bit build): at most this.
U64_MAX = (1 << 64) - 1
# The node's start-up line (citrate-chain node/src/main.rs, GenesisChainParams::render).
CHAIN_PARAMS_LINE = "Genesis chain parameters: "
# profiles.json nodeCheckpoint key -> chain parameter.
NODE_CHECKPOINT = {"interval": "checkpoint_interval", "committeeSize": "committee_size",
                   "voteDepth": "checkpoint_vote_depth"}

HASH = re.compile(r"0x[0-9a-f]{64}")
HTTPS = re.compile(r"https://[A-Za-z0-9.-]+(:[0-9]+)?(/[^\s]*)?")
# An rpcHosts entry: a lowercase DNS host name (no scheme, port or path).
HOSTNAME = re.compile(r"[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+")
# core#611 item 2: `check --release` asks the cut's rpcUrl for its chain and block 0. The tests send
# that request to a stand-in through this variable, which takes only a loopback http endpoint.
PROBE_ENV = "NETWORK_CUT_RPC_PROBE"
LOOPBACK_PROBE = re.compile(r"http://127\.0\.0\.1:[0-9]{1,5}")
PROBE_TIMEOUT_SECS = 15
SHA256 = re.compile(r"[0-9a-f]{64}")
REV = re.compile(r"[0-9a-f]{40}")
FINGERPRINT = re.compile(r"0x[0-9a-f]{32}")
GENESIS_PROFILE = re.compile(r"[a-z0-9_]+")
BOOTNODE = re.compile(r"noise_([0-9a-f]{64})@([a-z0-9.-]+:[0-9]+)")
CHAIN_DEP = re.compile(r'(citrate-chain\.git", rev = ")([0-9a-f]{40})(")')
LOCK_SRC = re.compile(r'source = "git\+https://github\.com/CitrateNetwork/citrate-chain\.git\?rev=([0-9a-f]{40})#([0-9a-f]{40})"')
MIN_REV_LINE = re.compile(r'^MIN_CHAIN_REV="([0-9a-f]{40})"$', re.M)


class Refused(Exception):
    pass


def nonzero(s: str) -> bool:
    return any(c not in "0x" for c in s)


def read_json(root: Path, rel: str) -> dict:
    try:
        return json.loads((root / rel).read_text())
    except (OSError, ValueError) as e:
        raise Refused(f"{rel} cannot be read: {e}")


def node_asset(target: str, rev: str) -> str:
    return f"citrate-{target}-{rev[:12]}"


def provenance_asset(target: str, rev: str) -> str:
    """The PROVENANCE record of a node build: a runtime-deps release asset next to the node bytes
    (`citrate-<target>-<rev 12>`), named after them, as the 0.5.2 PROVENANCE files record the
    runtime-deps node assets (lead decision on #605)."""
    return f"citrate-{target}-{rev[:12]}.PROVENANCE.txt"


def value_problems(cut: dict, profiles: dict) -> list:
    """Malformed values among those that are set (null = pending, checked separately)."""
    out = []
    pid = cut.get("profile")
    others = {k: p for k, p in profiles.get("profiles", {}).items() if k != pid}
    node_table = profiles.get("nodeGenesisProfiles", {})
    g = cut.get("genesisHash")
    if g is not None:
        if not (isinstance(g, str) and HASH.fullmatch(g) and nonzero(g[2:])):
            out.append(f"genesisHash {g!r} is not a block hash (0x + 64 lowercase hex, not zero)")
        else:
            for oid, o in others.items():
                if isinstance(o.get("genesisHash"), str) and o["genesisHash"].lower() == g:
                    out.append(f"genesisHash {g} is already the genesis of profile {oid}")
    gp = cut.get("genesisProfile")
    if gp is not None:
        if not (isinstance(gp, str) and GENESIS_PROFILE.fullmatch(gp)):
            out.append(f"genesisProfile {gp!r} is not a genesis profile name")
        elif gp in node_table and isinstance(g, str) and node_table[gp].get("genesisHash") != g:
            out.append(f"genesisProfile {gp} is already in nodeGenesisProfiles with another block 0")
    ca = cut.get("compiledActivations")
    if ca is not None and not isinstance(ca, bool):
        out.append("compiledActivations is true or false")
    cp = cut.get("chainParams")
    if cp is not None:
        if not isinstance(cp, dict):
            out.append(f"chainParams must map each of {CHAIN_PARAMS} to its value")
        else:
            missing = [k for k in CHAIN_PARAMS if k not in cp]
            unknown = sorted(set(cp) - set(CHAIN_PARAMS))
            if missing or unknown:
                out.append(f"chainParams must have exactly the node's parameters: missing {missing}, unknown {unknown}")
            for k in CHAIN_PARAMS:
                v = cp.get(k)
                if k in cp and not (isinstance(v, int) and not isinstance(v, bool) and v > 0):
                    out.append(f"chainParams.{k} {v!r} is not a positive integer")
                elif k in cp and v > U64_MAX:
                    out.append(f"chainParams.{k} {v} is above u64::MAX ({U64_MAX}); the node holds it in a u64")
            keep = profiles.get("profiles", {}).get(pid, {}).get("memberPruneRetain")
            uw = cp.get("undo_window")
            if isinstance(uw, int) and isinstance(keep, int) and uw > keep:
                out.append(f"chainParams.undo_window {uw} is above the {pid} profile's memberPruneRetain {keep}: "
                           "a member would prune blocks it may have to undo (ADR CV-7a)")
            pd = cp.get("pruning_depth")
            if isinstance(pd, int) and isinstance(keep, int) and pd > keep:
                out.append(f"chainParams.pruning_depth {pd} is above the {pid} profile's memberPruneRetain {keep}: "
                           "a pruning member must keep at least the pruning depth (CORE-N5, ADR CV-7a)")
    hosts = cut.get("rpcHosts")
    hosts_ok = (isinstance(hosts, list) and hosts and len(set(map(str, hosts))) == len(hosts)
                and all(isinstance(h, str) and HOSTNAME.fullmatch(h) for h in hosts))
    if not hosts_ok:
        out.append("rpcHosts must be a non-empty list of distinct lowercase host names (no scheme, port "
                   "or path): the hosts the release RPC may be on (core#611)")
    url = cut.get("rpcUrl")
    if url is not None and not (isinstance(url, str) and HTTPS.fullmatch(url)):
        out.append(f"rpcUrl {url!r} is not an https URL")
    elif url is not None and hosts_ok:
        host = urllib.parse.urlsplit(url).hostname
        if host not in hosts:
            out.append(f"rpcUrl {url!r} is not on a host in rpcHosts {hosts}")
    b = cut.get("bootnodes")
    if b is not None:
        ms = [BOOTNODE.fullmatch(x) if isinstance(x, str) else None for x in b] if isinstance(b, list) else [None]
        if not all(ms):
            out.append("bootnodes has a malformed entry (noise_<64 lowercase hex>@<host>:<port>)")
        else:
            hosts = sorted(m.group(2) for m in ms)
            if hosts != sorted(BOOT_HOSTS):
                out.append(f"bootnodes must be exactly {BOOT_HOSTS}, got {hosts}")
            if len({m.group(1) for m in ms}) != len(ms):
                out.append("bootnodes repeats a Noise key")
    d = cut.get("addressBookSha256")
    if d is not None and not (isinstance(d, str) and SHA256.fullmatch(d) and nonzero(d)):
        out.append("addressBookSha256 is not a sha256 digest (64 lowercase hex)")
    rev = cut.get("chainRev")
    if rev is not None and not (isinstance(rev, str) and REV.fullmatch(rev) and nonzero(rev)):
        out.append(f"chainRev {rev!r} is not a full commit (40 lowercase hex)")
        rev = None
    fp = cut.get("consensusFingerprint")
    if fp is not None and not (isinstance(fp, str) and FINGERPRINT.fullmatch(fp) and nonzero(fp[2:])):
        out.append(f"consensusFingerprint {fp!r} is not a consensus fingerprint (0x + 32 lowercase hex)")
    node = cut.get("node")
    if not isinstance(node, dict) or sorted(node) != sorted(TARGETS):
        out.append(f"node must have exactly the targets {TARGETS}")
        return out
    for t in TARGETS:
        a = node[t]
        if a is None:
            continue
        want = ({"runtime_deps_asset", "sha256", "evidence", "provenance"} if t in STAGED
                else {"sha256", "evidence", "provenance"})
        if not isinstance(a, dict) or set(a) != want:
            out.append(f"node.{t} must have exactly {sorted(want)} (provenance: the build's PROVENANCE "
                       "record, a runtime-deps asset next to the node bytes)")
            continue
        pv = a["provenance"]
        if not isinstance(pv, dict) or set(pv) != {"asset", "sha256"}:
            out.append(f"node.{t}.provenance must be {{asset, sha256}}")
        else:
            if not (isinstance(pv["sha256"], str) and SHA256.fullmatch(pv["sha256"]) and nonzero(pv["sha256"])):
                out.append(f"node.{t}.provenance.sha256 is not a sha256 digest")
            if rev is not None and pv["asset"] != provenance_asset(t, rev):
                out.append(f"node.{t}.provenance.asset {pv['asset']!r} is not the PROVENANCE record of the node "
                           f"bytes (expected {provenance_asset(t, rev)})")
        if not (isinstance(a["sha256"], str) and SHA256.fullmatch(a["sha256"]) and nonzero(a["sha256"])):
            out.append(f"node.{t}.sha256 is not a sha256 digest")
        if not (isinstance(a["evidence"], str) and a["evidence"].strip()):
            out.append(f"node.{t}.evidence is empty (where and how these bytes were built)")
        if t in STAGED and rev is not None and a["runtime_deps_asset"] != node_asset(t, rev):
            out.append(f"node.{t}.runtime_deps_asset {a['runtime_deps_asset']!r} is not the build of chainRev "
                       f"(expected {node_asset(t, rev)})")
    return out


def not_built(cut: dict) -> dict:
    """The well-formed `notBuilt` entries: {target: reason} (shape_problems reports the rest)."""
    nb = cut.get("notBuilt")
    if not isinstance(nb, dict):
        return {}
    return {t: r for t, r in nb.items() if t in TARGETS and t != MAC and isinstance(r, str) and r.strip()}


def built_targets(cut: dict) -> list:
    nb = not_built(cut)
    return [t for t in TARGETS if t not in nb]


def null_keys(cut: dict) -> list:
    keys = [k for k in VALUES if cut.get(k) is None]
    node = cut.get("node") if isinstance(cut.get("node"), dict) else {}
    return keys + [f"node.{t}" for t in built_targets(cut) if node.get(t) is None]


def shape_problems(cut: dict, profiles: dict) -> list:
    out = []
    unknown = sorted(set(cut) - KEYS - OPTIONAL_KEYS)
    absent = sorted(KEYS - {"_comment"} - set(cut))
    if unknown:
        out.append(f"unknown keys {unknown}")
    if absent:
        out.append(f"missing keys {absent} (a value not known yet is null, not absent)")
    pid = cut.get("profile")
    known = profiles.get("profiles", {})
    if pid not in known:
        out.append(f"profile {pid!r} is not in {PROFILES}")
    retire = cut.get("retire")
    if not isinstance(retire, dict):
        out.append("retire must map a profile to why it is retired")
    else:
        for r, why in retire.items():
            if r not in known or r == pid:
                out.append(f"retire names {r!r}, which is not another profile in {PROFILES}")
            if not (isinstance(why, str) and why.strip()):
                out.append(f"retire.{r} needs a reason")
    if "notBuilt" in cut:
        nb = cut["notBuilt"]
        node = cut.get("node") if isinstance(cut.get("node"), dict) else {}
        if not isinstance(nb, dict) or not nb:
            out.append("notBuilt must map a node target this release does not build to why")
        else:
            for t, why in nb.items():
                if t == MAC:
                    out.append(f"notBuilt names {t}: the macOS node is always built (the release Mac)")
                elif t not in TARGETS:
                    out.append(f"notBuilt names {t!r}, which is not a node target ({TARGETS})")
                elif node.get(t) is not None:
                    out.append(f"notBuilt names {t}, which is also pinned in node")
                if not (isinstance(why, str) and why.strip()):
                    out.append(f"notBuilt.{t} needs a reason")
    pending = cut.get("pending")
    if not isinstance(pending, dict):
        return out + ["pending must map a value to what sets it"]
    nulls = null_keys(cut)
    for k in nulls:
        why = pending.get(k)
        if not (isinstance(why, str) and why.strip()):
            out.append(f"{k} is null with no reason in pending")
    for k in pending:
        if k not in nulls:
            out.append(f"pending has a reason for {k}, which is set")
    return out + value_problems(cut, profiles)


def load(root: Path):
    cut = read_json(root, CUT)
    if not isinstance(cut, dict):
        raise Refused(f"{CUT} is not an object")
    return cut, read_json(root, PROFILES)


# ---------------------------------------------------------------------------------------------
# what the cut writes
# ---------------------------------------------------------------------------------------------

def node_checkpoint(cut: dict) -> dict:
    """The profile's nodeCheckpoint: the [checkpoint] values the node requires on this genesis."""
    return {k: cut["chainParams"][param] for k, param in NODE_CHECKPOINT.items()}


def applied_profiles(cut: dict, profiles: dict) -> dict:
    d = json.loads(json.dumps(profiles))
    pid = cut["profile"]
    p = d["profiles"][pid]
    p["genesisHash"] = cut["genesisHash"]
    p["genesisProfile"] = cut["genesisProfile"]
    p["bootnodes"] = list(cut["bootnodes"])
    p["addressBookSha256"] = cut["addressBookSha256"]
    p["minChainRev"] = cut["chainRev"]
    p["rpcUrl"] = cut["rpcUrl"]
    p["nodeCheckpoint"] = node_checkpoint(cut)
    filled = {"genesisHash", "genesisProfile", "bootnodes", "addressBookSha256", "minChainRev", "rpcUrl"}
    p["pending"] = {k: v for k, v in (p.get("pending") or {}).items() if k not in filled}
    d["nodeGenesisProfiles"][cut["genesisProfile"]] = {
        "genesisHash": cut["genesisHash"],
        "nodeDefault": False,
        "compiledActivations": cut["compiledActivations"],
    }
    for r, why in cut["retire"].items():
        d["profiles"][r]["retired"] = why
    d["active"] = pid
    return d


def node_component(components: dict) -> dict:
    found = [c for c in components.get("components", []) if c.get("id") == "citrate-node"]
    if len(found) != 1:
        raise Refused(f"{COMPONENTS} has no single citrate-node component")
    return found[0]


def applied_components(cut: dict, components: dict) -> dict:
    d = json.loads(json.dumps(components))
    c = node_component(d)
    rev = cut["chainRev"]
    c["source"]["rev"] = rev
    c["federation"] = {
        "rev": rev,
        "status": "match",
        # The chain rev is the node's build rev, not necessarily the genesis commit (0.5.4: b2e91167
        # and later are main commits on top of the r1007 genesis commit), so the note names the
        # network by its block 0 and never calls the rev the genesis commit (core#682 review P2).
        "note": f"Set by scripts/network-cut.py apply from {CUT} (citrate-chain {rev[:12]}, the node rev "
                f"for the {cut['profile']} network, genesis {cut['genesisHash'][:12]}). The same cut moves citrate-federation manifest.toml [repos.citrate-chain] and the "
                "citrate-core [[drift]] rows to this rev (Rule 12; docs/release/053-NETWORK.md).",
    }
    arts = {}
    for t in built_targets(cut):
        a = cut["node"][t]
        arts[t] = ({"runtime_deps_asset": a["runtime_deps_asset"], "evidence": a["evidence"]} if t in STAGED
                   else {"sha256": a["sha256"], "evidence": a["evidence"]})
    c["artifacts"] = arts
    c.pop("pending", None)
    if not_built(cut):
        c["pending"] = {t: f"not built for this release ({CUT} notBuilt): {why}" for t, why in not_built(cut).items()}
    return d


def runtime_deps_lines(cut: dict) -> list:
    """The runtime-deps pins the cut adds: the staged node bytes (macOS, Linux aarch64), then each
    node build's PROVENANCE."""
    built = built_targets(cut)
    lines = [(cut["node"][t]["runtime_deps_asset"], cut["node"][t]["sha256"]) for t in STAGED if t in built]
    lines += [(cut["node"][t]["provenance"]["asset"], cut["node"][t]["provenance"]["sha256"]) for t in built]
    return lines


def applied_runtime_deps(cut: dict, text: str) -> str:
    have = text.split("\n")
    new = []
    for asset, digest in runtime_deps_lines(cut):
        line = f"{digest}  {asset}"
        if line in have:
            continue
        if re.search(rf"^[0-9a-f]{{64}}  {re.escape(asset)}$", text, re.M):
            raise Refused(f"{RUNTIME_DEPS} already pins {asset} with another digest")
        new.append(line)
    if not new:
        return text
    head = text if text.endswith("\n") else text + "\n"
    return head + (f"# {cut['profile']} network cut (scripts/network-cut.py): citrate is citrate-chain "
                   f"{cut['chainRev'][:12]} (MIN_CHAIN_REV, the node rev for the {cut['profile']} network); each node "
                   "build's PROVENANCE record ships next to its bytes.\n" + "\n".join(new) + "\n")


def applied_sidecar(cut: dict, text: str) -> str:
    if len(MIN_REV_LINE.findall(text)) != 1:
        raise Refused(f"{SIDECAR} must have exactly one MIN_CHAIN_REV line")
    return MIN_REV_LINE.sub(f'MIN_CHAIN_REV="{cut["chainRev"]}"', text)


def applied_cargo(cut: dict, rel: str, text: str) -> str:
    if not CHAIN_DEP.search(text):
        raise Refused(f"{rel} has no citrate-chain git dependency")
    return CHAIN_DEP.sub(lambda m: m.group(1) + cut["chainRev"] + m.group(3), text)


def dump(d: dict) -> str:
    return json.dumps(d, indent=2, ensure_ascii=False) + "\n"


def plan(root: Path, cut: dict, profiles: dict) -> dict:
    """Every file the cut writes, as rel path -> new text. Raises Refused on any problem."""
    out = {PROFILES: dump(applied_profiles(cut, profiles))}
    out[COMPONENTS] = dump(applied_components(cut, read_json(root, COMPONENTS)))
    out[RUNTIME_DEPS] = applied_runtime_deps(cut, (root / RUNTIME_DEPS).read_text())
    out[SIDECAR] = applied_sidecar(cut, (root / SIDECAR).read_text())
    for rel in CARGO_TOMLS:
        out[rel] = applied_cargo(cut, rel, (root / rel).read_text())
    return out


def write_atomic(path: Path, text: str) -> None:
    mode = path.stat().st_mode & 0o777
    fd, tmp = tempfile.mkstemp(dir=str(path.parent), prefix=f".{path.name}.", suffix=".tmp")
    try:
        os.fchmod(fd, mode)
        with os.fdopen(fd, "w") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def complete_problems(cut: dict, profiles: dict) -> list:
    out = shape_problems(cut, profiles)
    for k in null_keys(cut):
        out.append(f"{k} is pending: {(cut.get('pending') or {}).get(k, 'no reason')}")
    if isinstance(cut.get("pending"), dict) and cut["pending"]:
        out.append(f"pending is not empty: {sorted(cut['pending'])}")
    return out


def filled_cut(cut: dict, values: dict, profiles: dict) -> dict:
    """`cut` with `values` written in and cleared from `pending`. Raises Refused, writing nothing."""
    if not isinstance(values, dict):
        raise Refused("the values file must be one JSON object")
    unknown = sorted(set(values) - set(VALUES) - {"node"})
    if unknown:
        raise Refused(f"unknown keys {unknown}; a values file names cut values only ({VALUES + ['node']})")
    out = json.loads(json.dumps(cut))
    pending = dict(out.get("pending") or {})
    items = [(k, v) for k, v in values.items() if k != "node"]
    node = values.get("node", {})
    if not isinstance(node, dict):
        raise Refused("node must map a target to its pin")
    bad_targets = sorted(set(node) - set(TARGETS))
    if bad_targets:
        raise Refused(f"node has unknown targets {bad_targets} (known: {TARGETS})")
    skipped = sorted(set(node) & set(not_built(cut)))
    if skipped:
        raise Refused(f"node pins {skipped}, which {CUT} marks not built (notBuilt)")
    for k, v in items + [(f"node.{t}", v) for t, v in node.items()]:
        if v is None:
            raise Refused(f"{k} is null; leave a value out to keep it pending")
        if k.startswith("node."):
            t = k[len("node."):]
            have = out["node"].get(t)
            slot = lambda val: out["node"].__setitem__(t, val)
        else:
            have = out.get(k)
            slot = lambda val, k=k: out.__setitem__(k, val)
        if have is not None and have != v:
            raise Refused(f"{k} is already set in {CUT}; the cut is written once (edit it by hand to change it)")
        slot(v)
        pending.pop(k, None)
    out["pending"] = pending
    problems = shape_problems(out, profiles)
    if problems:
        raise Refused("the filled cut is not well formed; nothing was written:\n  " + "\n  ".join(problems))
    return out


def chain_params_from_log(text: str) -> dict:
    """chainParams from the node's "Genesis chain parameters: name=value,..." start-up line(s).
    Exact integers (Python ints); refuses a log without the line, lines that differ, a missing,
    unknown or repeated name, or a value that is not a decimal u64."""
    ansi = re.compile(r"\x1b\[[0-9;]*m")
    seen = []
    for line in text.splitlines():
        line = ansi.sub("", line)
        i = line.find(CHAIN_PARAMS_LINE)
        if i >= 0:
            seen.append(line[i + len(CHAIN_PARAMS_LINE):].strip())
    if not seen:
        raise Refused(f"the node log has no '{CHAIN_PARAMS_LINE.strip()}' line; start the node build of "
                      "chainRev on the cut's genesis and pass its log")
    if len(set(seen)) != 1:
        raise Refused(f"the node log's '{CHAIN_PARAMS_LINE.strip()}' lines differ ({len(set(seen))} "
                      "different); pass the log of one node build")
    out = {}
    for pair in seen[0].split(","):
        name, eq, val = pair.partition("=")
        if not eq or not name:
            raise Refused(f"'{pair}' in the node's chain parameters is not name=value")
        if name in out:
            raise Refused(f"the node's chain parameters name {name} twice")
        if not re.fullmatch(r"[0-9]+", val) or int(val) > U64_MAX:
            raise Refused(f"the node's chain parameter {name}={val} is not a decimal u64")
        out[name] = int(val)
    missing = [k for k in CHAIN_PARAMS if k not in out]
    unknown = sorted(set(out) - set(CHAIN_PARAMS))
    if missing or unknown:
        raise Refused(f"the node's chain parameters are not this cut's set: missing {missing}, unknown {unknown}")
    return {k: out[k] for k in CHAIN_PARAMS}


def cmd_fill(a) -> None:
    root = Path(a.root)
    cut, profiles = load(root)
    try:
        values = json.loads(Path(a.values).read_text())
    except (OSError, ValueError) as e:
        raise Refused(f"the values file cannot be read as JSON: {e}")
    if a.chain_params_log:
        try:
            log = Path(a.chain_params_log).read_text(errors="replace")
        except OSError as e:
            raise Refused(f"the node log cannot be read: {e}")
        logged = chain_params_from_log(log)
        if isinstance(values, dict) and "chainParams" in values and values["chainParams"] != logged:
            raise Refused("the values file's chainParams differ from the node log's line; the node's own "
                          "line is the source, so drop chainParams from the values file or fix it")
        if isinstance(values, dict):
            values["chainParams"] = logged
    new = filled_cut(cut, values, profiles)
    if a.apply:
        errors = complete_problems(new, profiles)
        if errors:
            raise Refused("the cut is not complete; nothing was written:\n  " + "\n  ".join(errors))
        # Plan the apply against the filled cut before writing anything (all or nothing).
        writes = apply_plan(root, new, profiles)
        write_atomic(root / CUT, dump(new))
        print(f"network-cut fill: wrote {CUT}")
        write_apply(root, new, writes)
        return
    write_atomic(root / CUT, dump(new))
    left = null_keys(new)
    print(f"network-cut fill: wrote {CUT} ({len(left)} value(s) still pending{': ' + ', '.join(left) if left else ''})")


def apply_plan(root: Path, cut: dict, profiles: dict) -> dict:
    """What `apply` writes for `cut`, checked. Raises Refused, writing nothing."""
    p = profiles["profiles"][cut["profile"]]
    # rpcUrl is not a prerequisite: it is a cut value, and `apply` writes it (core#611).
    other = [f for f in ("chainId", "nodeNetwork", "explorerUrl", "faucetUrl", "addressBook")
             if p.get(f) is None]
    if other:
        raise Refused(f"profile {cut['profile']} also has {other} unset; set them in {PROFILES} first")
    writes = plan(root, cut, profiles)
    left = applied_problems(root, cut, overrides=writes, lock=False)
    if left:
        raise Refused("the cut would not apply cleanly; nothing was written:\n  " + "\n  ".join(left))
    return writes


def write_apply(root: Path, cut: dict, writes: dict) -> None:
    for rel, text in writes.items():
        if (root / rel).read_text() != text:
            write_atomic(root / rel, text)
            print(f"network-cut apply: wrote {rel}")
    print(f"network-cut apply: {cut['profile']} is now the active profile (chain rev {cut['chainRev']}).")
    print("  Next (each is checked by `scripts/network-cut.py check --release`):")
    print("    cargo update -p citrate-wallet-core -p citrate-commd   # Cargo.lock to the new chain rev")
    print(f"    scripts/sync-addresses.py --book <the canonical book> --genesis {cut['genesisHash']} --rpc <rpc>")
    print(f"    scripts/check-network-profile.sh --release --require-active {cut['profile']}")


def cmd_apply(a) -> None:
    root = Path(a.root)
    cut, profiles = load(root)
    errors = complete_problems(cut, profiles)
    if errors:
        raise Refused("the cut is not complete; nothing was written:\n  " + "\n  ".join(errors))
    write_apply(root, cut, apply_plan(root, cut, profiles))


def applied_problems(root: Path, cut: dict, overrides=None, lock=True) -> list:
    """Where the files under `root` (or `overrides`, rel -> text) do not carry the cut's values."""
    overrides = overrides or {}

    def text(rel):
        return overrides[rel] if rel in overrides else (root / rel).read_text()

    out = []
    pid, rev = cut["profile"], cut["chainRev"]
    try:
        prof = json.loads(text(PROFILES))
        if prof.get("active") != pid:
            out.append(f"{PROFILES}: active is {prof.get('active')!r}, the cut targets {pid!r}")
        p = prof["profiles"][pid]
        for k, want in (("genesisHash", cut["genesisHash"]), ("genesisProfile", cut["genesisProfile"]),
                        ("bootnodes", cut["bootnodes"]), ("addressBookSha256", cut["addressBookSha256"]),
                        ("minChainRev", rev), ("rpcUrl", cut["rpcUrl"]),
                        ("nodeCheckpoint", node_checkpoint(cut))):
            if p.get(k) != want:
                out.append(f"{PROFILES}: {pid}.{k} is {p.get(k)!r}, the cut has {want!r}")
        if p.get("pending"):
            out.append(f"{PROFILES}: {pid} still has pending values {sorted(p['pending'])}")
        want_g = {"genesisHash": cut["genesisHash"], "nodeDefault": False,
                  "compiledActivations": cut["compiledActivations"]}
        if prof["nodeGenesisProfiles"].get(cut["genesisProfile"]) != want_g:
            out.append(f"{PROFILES}: nodeGenesisProfiles.{cut['genesisProfile']} is not {want_g}")
        for r in cut["retire"]:
            if not prof["profiles"].get(r, {}).get("retired"):
                out.append(f"{PROFILES}: {r} is not retired")
    except (KeyError, ValueError, TypeError, OSError) as e:
        out.append(f"{PROFILES} cannot be read: {e}")
    m = MIN_REV_LINE.findall(text(SIDECAR))
    if m != [rev]:
        out.append(f"{SIDECAR}: MIN_CHAIN_REV is {m}, the cut has {rev}")
    try:
        c = node_component(json.loads(text(COMPONENTS)))
        if c["source"]["rev"] != rev or c["federation"]["rev"] != rev:
            out.append(f"{COMPONENTS}: citrate-node rev {c['source']['rev']} / federation {c['federation']['rev']}, "
                       f"the cut has {rev}")
        for t in built_targets(cut):
            a, have = cut["node"][t], c.get("artifacts", {}).get(t, {})
            key = "runtime_deps_asset" if t in STAGED else "sha256"
            if have.get(key) != a[key] or have.get("evidence") != a["evidence"]:
                out.append(f"{COMPONENTS}: citrate-node {t} is not the cut's pin")
        for t in not_built(cut):
            if t in c.get("artifacts", {}):
                out.append(f"{COMPONENTS}: citrate-node pins {t}, which the cut does not build")
        if sorted(c.get("pending") or {}) != sorted(not_built(cut)):
            out.append(f"{COMPONENTS}: citrate-node pending targets {sorted(c.get('pending') or {})}, "
                       f"the cut does not build {sorted(not_built(cut))}")
    except (KeyError, ValueError, TypeError, Refused) as e:
        out.append(f"{COMPONENTS} cannot be read: {e}")
    deps = text(RUNTIME_DEPS).split("\n")
    for asset, digest in runtime_deps_lines(cut):
        if f"{digest}  {asset}" not in deps:
            out.append(f"{RUNTIME_DEPS}: no pin line for {asset}")
    for rel in CARGO_TOMLS:
        revs = sorted({m.group(2) for m in CHAIN_DEP.finditer(text(rel))})
        if revs != [rev]:
            out.append(f"{rel}: citrate-chain crate revs {revs}, the cut has {rev}")
    if lock:
        lock_revs = sorted({x for m in LOCK_SRC.finditer(text(CARGO_LOCK)) for x in m.groups()})
        if lock_revs != [rev]:
            out.append(f"{CARGO_LOCK}: citrate-chain sources at {lock_revs}, the cut has {rev} "
                       "(run: cargo update -p citrate-wallet-core -p citrate-commd)")
    return out


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect could move the probe to a host that is not allowlisted: refuse it."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(req.full_url, code, f"redirect to {newurl} refused", headers, fp)


def rpc_call(url: str, method: str, params: list):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(url, data=body, method="POST",
                                 headers={"content-type": "application/json"})
    opener = urllib.request.build_opener(_NoRedirect)
    with opener.open(req, timeout=PROBE_TIMEOUT_SECS) as r:
        data = json.loads(r.read(1 << 20))
    if not isinstance(data, dict):
        raise ValueError("the answer is not a JSON-RPC object")
    if data.get("error") is not None:
        raise ValueError(f"{method} answered an error: {data['error']}")
    return data.get("result")


def live_rpc_problems(cut: dict, profiles: dict) -> list:
    """core#611 item 2: the cut's rpcUrl serves the target profile's chain id and the cut's block 0.
    Fails closed: an RPC that cannot be asked is a failure, never a pass."""
    url = cut["rpcUrl"]
    target = url
    probe = os.environ.get(PROBE_ENV)
    if probe is not None:
        if not LOOPBACK_PROBE.fullmatch(probe):
            return [f"{PROBE_ENV} is set to {probe!r}; it takes only a loopback test endpoint "
                    "(http://127.0.0.1:<port>), and a release check runs without it"]
        print(f"network-cut check: the rpcUrl probe goes to the test endpoint {probe}, not {url}",
              file=sys.stderr)
        target = probe
    chain = profiles.get("profiles", {}).get(cut["profile"], {}).get("chainId")
    try:
        cid = rpc_call(target, "eth_chainId", [])
        block0 = rpc_call(target, "eth_getBlockByNumber", ["0x0", False])
    except (urllib.error.URLError, OSError, ValueError) as e:
        return [f"rpcUrl {url} could not be checked live (a release check fails closed): {e}"]
    out = []
    try:
        cid_n = int(cid, 16) if isinstance(cid, str) and cid.lower().startswith("0x") else None
    except ValueError:
        cid_n = None
    if cid_n is None or cid_n != chain:
        out.append(f"rpcUrl {url} serves chain {cid!r}, not {cut['profile']}'s chain {chain}")
    h = block0.get("hash") if isinstance(block0, dict) else None
    if not (isinstance(h, str) and h.lower() == cut["genesisHash"]):
        out.append(f"rpcUrl {url} serves block 0 {h!r}, not the cut's genesisHash {cut['genesisHash']}")
    return out


def cmd_check(a) -> None:
    root = Path(a.root)
    cut, profiles = load(root)
    errors = shape_problems(cut, profiles)
    nulls = null_keys(cut)
    if a.release:
        errors += [f"{k} is pending: {(cut.get('pending') or {}).get(k, 'no reason')}" for k in nulls]
        if not errors:
            errors += live_rpc_problems(cut, profiles)
            errors += applied_problems(root, cut)
            if not a.cut_only:
                r = subprocess.run(["bash", str(root / "scripts" / "check-network-profile.sh"), "--release",
                                    "--require-active", cut["profile"]], capture_output=True, text=True)
                if r.returncode != 0:
                    errors += (r.stderr or r.stdout).strip().splitlines()
    if errors:
        for e in errors:
            print(f"network-cut check: FAIL: {e}", file=sys.stderr)
        sys.exit(1)
    state = f"{len(nulls)} value(s) pending: {', '.join(nulls)}" if nulls else "complete"
    print(f"network-cut check: OK ({cut['profile']}, {state}{', release' if a.release else ''})")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check")
    c.add_argument("--release", action="store_true")
    c.add_argument("--cut-only", action="store_true", help="skip the delegated check-network-profile.sh")
    c.add_argument("--root", default=str(REPO))
    p = sub.add_parser("apply")
    p.add_argument("--root", default=str(REPO))
    f = sub.add_parser("fill", help="write the genesis outputs (a JSON values file) into the cut")
    f.add_argument("--values", required=True, help="JSON object: cut values (and node.<target> pins)")
    f.add_argument("--chain-params-log", help="a log of the node build of chainRev starting on the cut's "
                   "genesis: chainParams are read from its 'Genesis chain parameters:' line")
    f.add_argument("--apply", action="store_true", help="then apply the cut, all or nothing")
    f.add_argument("--root", default=str(REPO))
    a = ap.parse_args()
    try:
        {"check": cmd_check, "apply": cmd_apply, "fill": cmd_fill}[a.cmd](a)
    except Refused as e:
        print(f"network-cut {a.cmd}: REFUSED: {e}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
