#!/usr/bin/env python3
# created: 2026-11-28 | branch: feat/v60-lq-wp08-bench-ratchet
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08)
# status: active
"""Rule 6 benchmark ratchet: citrate-bench runs in, bench.json + bench.md out, thresholds enforced.

LQ-WP08 (planset 2026-11-07-v060, lanes/LQ_NON_REGRESSION_GUARD.md). The runs come from
scripts/ci/lq/bench-host.sh on the benchmark host (owner decision 2026-11-30 06:45Z: citrate-core-linux-build,
the runs inside `unshare --net`; the 2026-11-28 records came from citrate-core-linux-build-2): one `citrate devnet` node per run, fresh data dir, `tools/citrate-bench
bench` simple transfers at 300 tx/s for 60 s, 64 and 256 signers, 3 interleaved rounds per arm.
Until citrate-bench has `--json` (chain request CR-4) this parses its printed summary.

Thresholds (medians of >= 3 runs per arm and signer count, head against base):
  included tx/s            fail when head < base x 0.95
  avg inclusion latency    fail when head > base x 1.10
  rejected, timeouts       fail when any head run has one and no base run does
  ground truth             fail when any run's on-chain nonce delta != included (either arm)
A record with no head arm is a baseline: it checks the run count and ground truth only.

Usage:
  bench-ratchet.py parse <bench.txt>                      the summary as JSON
  bench-ratchet.py record --runs <dir> --out <dir>        <dir>/meta.json + bench-<arm>-<signers>-r<n>.txt
                                                          -> <out>/bench.json, <out>/bench.md
  bench-ratchet.py check <evidence dir>...                recompute every committed record: the
                                                          medians, the verdict and bench.md must
                                                          match bench.json; the verdict must pass;
                                                          <dir>/runs/ (the raw citrate-bench output
                                                          and the host's progress.txt, sha256.txt,
                                                          toolchain.txt, host_spec.txt, DONE, copied
                                                          there by record) must re-hash and re-parse
                                                          to the record; each run's key-file path
                                                          names its session (base/head revs), arm,
                                                          signers and round; included tx/s is
                                                          included / measured duration; progress.txt
                                                          lists exactly the runs, in order; the host
                                                          is a benchmark host, the method exactly
                                                          Rule 6's; no raw run or session is in two
                                                          records checked together
  bench-ratchet.py preflight --host <h> --signers "<n n>" --rounds <n>
                                                          refuse, before a run starts, a host or
                                                          method check would refuse (bench-host.sh
                                                          calls it before any ssh)
  bench-ratchet.py --self-test
Exit: 0 pass, 1 a threshold or ground-truth failure (or a committed record that does not
recompute), 2 usage or unusable input (fewer than 3 runs per arm, a summary that does not parse).
"""
import argparse
import hashlib
import json
import os
import re
import statistics
import sys
import tempfile

SCHEMA = 1
MIN_RUNS = 3
TPS_FLOOR = 0.95
LATENCY_CEIL = 1.10
THRESHOLDS = {
    "included_tps": f"fail when head median < base median x {TPS_FLOOR}",
    "avg_inclusion_latency_ms": f"fail when head median > base median x {LATENCY_CEIL}",
    "rpc_rejected, inclusion_timeouts, tracker_transport_errors": "fail when the head maximum is above the base maximum",
    "reverted": "fail when any head run has a reverted transfer",
    "ground_truth": "fail when any run has ground_truth_match false or mined_nonce_delta_total != included",
}
INT_FIELDS = ["attempted", "signed_ok", "rpc_accepted", "rpc_rejected", "included", "reverted",
              "inclusion_timeouts", "tracker_transport_errors", "mined_nonce_delta_total",
              "target_tps", "duration_secs"]
FLOAT_FIELDS = ["included_tps", "avg_inclusion_latency_ms", "effective_tps"]
# The Rule 6 method (2026-11-22) as bench-host.sh runs it. check accepts no other (a different method
# needs a reviewed change here, never a free-text deviation in a record).
SPEC_METHOD = {"target_tps": 300, "duration_secs": 60, "signers": {64, 256}, "cooldown_secs": 300,
               "per_signer_max_inflight": 16, "nofile": 65536}
RPC_URL = "http://127.0.0.1:18745"
# What bench-host.sh brings back from the host next to the run files; record copies them into runs/.
RAW_META = ("progress.txt", "sha256.txt", "toolchain.txt", "host_spec.txt", "DONE")
SESSION = re.compile(r"^/root/swarm/(lq-bench-([0-9a-f]{12})(?:-([0-9a-f]{12}))?-\d{8}T\d{6}Z)/keys-(base|head)-(\d+)-r(\d+)\.txt$")
PROGRESS_LINE = re.compile(r"^(base|head)-(\d+)-r(\d+) (?:start load \S+ \S+ \S+ others \d+|exit (\d+))$")
PROGRESS_NAMESPACE = re.compile(r"netns net:\[[0-9]+\] \(unshare --net, loopback only\)")


def method_order(rounds, head):
    """The method.order text bench-host.sh writes (signers 64 then 256)."""
    return f"{rounds} rounds; each round runs 64 then 256 signers" + ("; arm order base, head on even rounds and head, base on odd" if head else "")
# Revs whose record may be a baseline (no head arm): the pin the ratchet started from. Any other
# rev under test needs a compare record against its base.
BASELINE_REVS = {"68434069de70"}
# The benchmark hosts a record may come from: host 2 (owner decision 2026-11-28; the 68434069 and
# 72c8e029 records) and host 1 (owner decision 2026-11-30 06:45Z). A record from any other host is
# refused. Both arms of a record always come from one run on one host.
HOSTS = {"citrate-core-linux-build", "citrate-core-linux-build-2"}
# Where a NEW run goes (owner decision 2026-11-30 06:45Z: build host 1, the runs inside
# `unshare --net`). preflight refuses any other host.
RUN_HOSTS = {"citrate-core-linux-build"}

# The fixed path bench-host-run.sh builds every arm and the harness at (LQ follow-up to #1019), so one
# citrate-chain rev builds to one sha256 on the host. A record that names it (method.build_path) is
# held to that across every record checked together; one without it (older records) is not.
BUILD_PATH = "/root/swarm/lq-bench-build"
HEX40 = re.compile(r"^[0-9a-f]{40}$")
RAW_DIR = "runs"
HEX64 = re.compile(r"^[0-9a-f]{64}$")
RUN_FILE = re.compile(r"^bench-(base|head)-(\d+)-r(\d+)\.txt$")


class Bad(Exception):
    pass


def parse_summary(text):
    """citrate-bench `bench` stdout (tools/citrate-bench/src/runner.rs print_summary) -> dict."""
    kv = {}
    for line in text.splitlines():
        m = re.match(r"^\s*([a-z_]+)\s*=\s*(\S+)\s*$", line)
        if m:
            # citrate-bench prints each key once; a second copy (a forged or stray line) is refused,
            # never resolved first-wins.
            if m.group(1) in kv:
                raise Bad(f"summary key {m.group(1)} appears more than once")
            kv[m.group(1)] = m.group(2)
    out = {}
    try:
        for k in INT_FIELDS:
            out[k] = int(kv[k])
        for k in FLOAT_FIELDS:
            out[k] = float(kv[k])
        gt = kv["ground_truth_match"]
    except (KeyError, ValueError) as e:
        raise Bad(f"citrate-bench summary is missing or has a bad {e}")
    if gt not in ("true", "false"):
        raise Bad(f"ground_truth_match is '{gt}'")
    out["ground_truth_match"] = gt == "true"
    out["signers"] = len(re.findall(r"^\s*signer\[\d+\] signed = \d+$", text, re.M))
    return out


def raw_facts(text):
    """What a run file says about where it ran: the session workdir and the arm/signers/round of its
    key file, the loaded signer count and indexes, the measured duration, the cooldown, the RPC URL."""
    m = re.search(r"^loading signers from plaintext private-keys file: (\S+)$", text, re.M)
    s = SESSION.match(m.group(1)) if m else None
    if not s:
        raise Bad("the key-file path line (the bench-host.sh session and run) is missing or not a bench-host.sh path")
    loaded = re.search(r"^loaded (\d+) signer\(s\)$", text, re.M)
    dur = re.search(r"^duration\s*=\s*([0-9.]+)s$", text, re.M)
    cool = re.search(r"^mode\s*=\s*Broadcast \{ rpc_url: \"([^\"]+)\", concurrency_cap: \d+, cooldown_secs: (\d+) \}$", text, re.M)
    if not (loaded and dur and cool):
        raise Bad("the loaded-signers, measured duration or mode line is missing")
    idx = [int(x) for x in re.findall(r"^\s*signer\[(\d+)\] signed = \d+$", text, re.M)]
    addrs = re.findall(r"^\s*(0x[0-9a-fA-F]{40})\s+balance=\d+ wei\s+starting_nonce=\d+$", text, re.M)
    sample_lines = re.findall(r"^\s*sample\[.*$", text, re.M)
    samples = [h.lower() for h in re.findall(r"^\s*sample\[\d+\] nonce=\d+ hash=(0x[0-9a-fA-F]{64}) \(len=\d+ bytes\)$", text, re.M)]
    if len(samples) != len(sample_lines):
        raise Bad("a sample[...] line is not citrate-bench's (nonce, 0x + 64 hex hash, length)")
    return {"addresses": [a.lower() for a in addrs], "samples": samples, "session": s.group(1), "base12": s.group(2), "head12": s.group(3), "arm": s.group(4), "signers": int(s.group(5)),
            "round": int(s.group(6)), "loaded": int(loaded.group(1)), "indexes": idx, "duration_s": float(dur.group(1)),
            "rpc_url": cool.group(1), "cooldown_secs": int(cool.group(2))}


def median(xs):
    return statistics.median(xs)


def summarize(runs):
    """{arm: {signers: medians}} from the run list."""
    groups = {}
    for r in runs:
        groups.setdefault(r["arm"], {}).setdefault(str(r["signers"]), []).append(r)
    med = {}
    for arm, by_s in sorted(groups.items()):
        for s, rs in sorted(by_s.items(), key=lambda kv: int(kv[0])):
            if len(rs) < MIN_RUNS:
                raise Bad(f"{arm} at {s} signers has {len(rs)} runs; the ratchet needs at least {MIN_RUNS} per arm")
            med.setdefault(arm, {})[s] = {
                "runs": len(rs),
                "included_tps": round(median([r["included_tps"] for r in rs]), 2),
                "avg_inclusion_latency_ms": round(median([r["avg_inclusion_latency_ms"] for r in rs]), 2),
                "rpc_rejected_max": max(r["rpc_rejected"] for r in rs),
                "inclusion_timeouts_max": max(r["inclusion_timeouts"] for r in rs),
                "tracker_transport_errors_max": max(r["tracker_transport_errors"] for r in rs),
            }
    if "base" not in med:
        raise Bad("no base arm runs")
    for arm, by_s in med.items():
        for s_, x in by_s.items():
            if x["included_tps"] <= 0 or x["avg_inclusion_latency_ms"] <= 0:
                raise Bad(f"{arm} at {s_} signers: median included tx/s or latency is not positive (nothing was included)")
    if "head" in med and set(med["head"]) != set(med["base"]):
        raise Bad(f"base and head ran different signer counts ({sorted(med['base'])} vs {sorted(med['head'])})")
    return med


def verdict(runs, med):
    failures = []
    for r in runs:
        if not r["ground_truth_match"] or r["mined_nonce_delta_total"] != r["included"]:
            failures.append(f"ground truth mismatch: {r['arm']} {r['signers']} signers round {r['round']} "
                            f"(mined_nonce_delta_total {r['mined_nonce_delta_total']}, included {r['included']})")
    for s, h in sorted(med.get("head", {}).items(), key=lambda kv: int(kv[0])):
        b = med["base"][s]
        d_tps = h["included_tps"] / b["included_tps"] - 1
        d_lat = h["avg_inclusion_latency_ms"] / b["avg_inclusion_latency_ms"] - 1
        if h["included_tps"] < b["included_tps"] * TPS_FLOOR:
            failures.append(f"{s} signers: {d_tps * 100:+.1f}% included tx/s (limit -5%)")
        if h["avg_inclusion_latency_ms"] > b["avg_inclusion_latency_ms"] * LATENCY_CEIL:
            failures.append(f"{s} signers: {d_lat * 100:+.1f}% avg inclusion latency (limit +10%)")
        for k, name in (("rpc_rejected_max", "rejected"), ("inclusion_timeouts_max", "timeouts"), ("tracker_transport_errors_max", "transport errors")):
            if h[k] > b[k]:
                failures.append(f"{s} signers: head has {name} up to {h[k]} where base has at most {b[k]}")
    for r in runs:
        if r["arm"] == "head" and r["reverted"] > 0:
            failures.append(f"{r['signers']} signers round {r['round']}: head has {r['reverted']} reverted simple transfers")
    return {"kind": "compare" if "head" in med else "baseline", "pass": not failures, "failures": failures}


PROGRESS_START = re.compile(r"^(base|head)-(\d+)-r(\d+) start load (\S+ \S+ \S+) others (\d+)$")


def start_loads(run_dir):
    """{(arm, signers, round): (loadavg, other cargo/rustc processes)} from bench-host-run.sh's progress.txt."""
    out = {}
    p = os.path.join(run_dir, "progress.txt")
    if os.path.exists(p):
        for line in open(p, encoding="utf-8", errors="replace"):
            m = PROGRESS_START.match(line.strip())
            if m:
                out.setdefault((m.group(1), int(m.group(2)), int(m.group(3))), (m.group(4), int(m.group(5))))
    return out


def load_runs(run_dir):
    runs = []
    loads = start_loads(run_dir)
    for name in sorted(os.listdir(run_dir)):
        m = RUN_FILE.match(name)
        if not m:
            continue
        raw = open(os.path.join(run_dir, name), "rb").read()
        try:
            s = parse_summary(raw.decode("utf-8", "replace"))
        except Bad as e:
            raise Bad(f"{name}: {e}")
        if s["signers"] != int(m.group(2)):
            raise Bad(f"{name}: the summary lists {s['signers']} signers, the file name says {m.group(2)}")
        run = {"arm": m.group(1), "round": int(m.group(3)), "file": name,
               "file_sha256": hashlib.sha256(raw).hexdigest(), **s}
        ld = loads.get((m.group(1), int(m.group(2)), int(m.group(3))))
        if ld:
            run["start_load"], run["start_others"] = ld
        runs.append(run)
    methods = {(r["target_tps"], r["duration_secs"]) for r in runs}
    if len(methods) > 1:
        raise Bad(f"runs used different target_tps/duration_secs: {sorted(methods)}")
    return sorted(runs, key=lambda r: (r["arm"], r["signers"], r["round"]))


META_KEYS = ["created", "host", "host_spec", "base", "head", "toolchain", "method"]


def build_record(meta, runs):
    for k in META_KEYS:
        if k not in meta:
            raise Bad(f"meta.json has no '{k}'")
    if (meta["head"] is None) != (not any(r["arm"] == "head" for r in runs)):
        raise Bad("meta.json head and the head runs disagree")
    med = summarize(runs)
    return {"version": SCHEMA, **{k: meta[k] for k in META_KEYS}, "thresholds": THRESHOLDS,
            "runs": runs, "medians": med, "verdict": verdict(runs, med)}


def fmt(x):
    return f"{x:,.2f}" if isinstance(x, float) else f"{x:,}"


def host_note(runs):
    """What the record can say about other load on the host, from each run's start sample."""
    known = [r for r in runs if "start_others" in r]
    busy = [r for r in known if r["start_others"] > 0]
    if not known:
        return "Runs were sequential and interleaved; the host load at each run's start was not recorded."
    if not busy:
        return "Runs were sequential and interleaved, with no other cargo/rustc process at the start of any run."
    worst = max(busy, key=lambda r: r["start_others"])
    return (f"Runs were sequential and interleaved. The host is shared: there were other cargo/rustc processes "
            f"at the start of {len(busy)} of {len(known)} runs (up to {worst['start_others']}, load {worst['start_load']}); "
            f"see the Start load column. Contention lowers the run it lands on, so contention on base runs can hide a "
            f"head regression and contention on head runs can fake one; the median of interleaved rounds limits this, "
            f"and a result near a threshold on a busy host is re-run before it is believed.")


def render_md(rec):
    """bench.md, a pure function of bench.json (check recomputes and compares it byte for byte)."""
    v = rec["verdict"]
    base, head = rec["base"], rec["head"]
    title = (f"Rule 6 baseline: citrate-chain {base['rev'][:12]}" if head is None
             else f"Rule 6 ratchet: citrate-chain {base['rev'][:12]} (base) vs {head['rev'][:12]} (head)")
    status = ("recorded (baseline; local devnet, not a testnet or release claim)" if head is None else
              f"recorded ({'pass' if v['pass'] else 'FAIL'}; local devnet, not a testnet or release claim)")
    m = rec["method"]
    L = ["---", f"created: {rec['created']}", "branch: feat/v60-lq-wp08-bench-ratchet", "author: Larry Klosowski",
         f"status: {status}", "---", "", f"# {title}", "",
         "Generated by `scripts/ci/lq/bench-ratchet.py record` from the runs in `bench.json`; "
         "`bench-ratchet.py check` recomputes this file from it. Do not edit by hand.", "",
         "## Host and binaries", "",
         f"- **Host:** `{rec['host']}` ({rec['host_spec']}). {host_note(rec['runs'])}",
         f"- **Toolchain:** {rec['toolchain']}."]
    for arm, b in (("Base", base), ("Head", head)):
        if b:
            L.append(f"- **{arm}:** citrate-chain `{b['rev']}`, `citrate` release build `--locked`, sha256 `{b['sha256']}`.")
    L.append(f"- **Harness:** `tools/citrate-bench` from citrate-chain `{m['bench_rev']}`, sha256 `{m['bench_sha256']}`.")
    L += ["", "## Method", "",
          f"- One `citrate devnet` node per run (chain 1337), loopback only, fresh data directory per run.",
          f"- `citrate-bench bench`, simple transfers, offered {m['target_tps']} tx/s for {m['duration_secs']} s, "
          f"at most {m['per_signer_max_inflight']} in flight per signer, {m['cooldown_secs']} s cooldown.",
          f"- Signers: throwaway keys funded from the devnet's prefunded dev account; the key file is shredded after each run.",
          f"- Open-file limit: soft and hard {m['nofile']}.",
          f"- Order: {m['order']}."] + ([f"- **Deviation from the Rule 6 method:** {m['deviation']}."] if m.get("deviation") else []) + ["", "## Runs", "",
          "| Arm | Signers | Round | Attempted / included | Rejected | Timeouts | Included tx/s | Avg inclusion latency | Ground truth | Start load (others) |",
          "|---|---:|---:|---:|---:|---:|---:|---:|---|---|"]
    for r in rec["runs"]:
        ld = f"{r['start_load']} ({r['start_others']})" if "start_others" in r else "not recorded"
        L.append(f"| {r['arm']} | {r['signers']} | {r['round']} | {fmt(r['attempted'])} / {fmt(r['included'])} | "
                 f"{r['rpc_rejected']} | {r['inclusion_timeouts']} | {fmt(r['included_tps'])} | "
                 f"{fmt(r['avg_inclusion_latency_ms'])} ms | {'match' if r['ground_truth_match'] else 'MISMATCH'} | {ld} |")
    L += ["", "## Medians", "", "| Arm | Signers | Runs | Included tx/s | Avg inclusion latency |", "|---|---:|---:|---:|---:|"]
    for arm, by_s in rec["medians"].items():
        for s, x in by_s.items():
            L.append(f"| {arm} | {s} | {x['runs']} | {fmt(x['included_tps'])} | {fmt(x['avg_inclusion_latency_ms'])} ms |")
    L += ["", "## Verdict", ""]
    if v["kind"] == "baseline":
        L.append("Baseline only (no head arm): run count and ground truth checked"
                 + (", both hold." if v["pass"] else ", FAILED:"))
    else:
        L.append("Head against base, thresholds below: " + ("pass." if v["pass"] else "FAIL:"))
    L += [f"- {f}" for f in v["failures"]]
    L += ["", "Thresholds:", ""] + [f"- {k}: {t}" for k, t in rec["thresholds"].items()]
    L += ["", "The offered rate is the limit on a devnet, so these numbers are a regression floor for this "
          "host and method, not a capacity claim. Storage random reads (the threshold for a class B storage "
          "change) are not part of this record.", ""]
    return "\n".join(L)


def write_record(rec, out, runs_dir=None):
    """bench.json and bench.md, and (from runs_dir) the raw run files and progress.txt in <out>/runs/,
    which check re-hashes and re-parses."""
    os.makedirs(out, exist_ok=True)
    if runs_dir is not None:
        rd = os.path.join(out, RAW_DIR)
        os.makedirs(rd, exist_ok=True)
        for name in [r["file"] for r in rec["runs"]] + [f for f in RAW_META if os.path.exists(os.path.join(runs_dir, f))]:
            with open(os.path.join(runs_dir, name), "rb") as src, open(os.path.join(rd, name), "wb") as dst:
                dst.write(src.read())
    with open(os.path.join(out, "bench.json"), "w") as f:
        f.write(json.dumps(rec, indent=2) + "\n")
    with open(os.path.join(out, "bench.md"), "w") as f:
        f.write(render_md(rec))


def record_shape_errors(rec):
    """A record that agrees with itself can still not be a real Rule 6 run; refuse the known shapes."""
    errs, seen, shas = [], set(), set()
    for r in rec["runs"]:
        gone = [k for k in INT_FIELDS + FLOAT_FIELDS + ["ground_truth_match", "signers"] if k not in r]
        if gone:
            errs.append(f"run {r.get('file')}: missing {', '.join(gone)}")
            continue
        k = (r["arm"], r["signers"], r["round"])
        if k in seen:
            errs.append(f"run {k[0]} {k[1]} signers round {k[2]} is listed more than once")
        seen.add(k)
        if not HEX64.match(str(r.get("file_sha256", ""))):
            errs.append(f"run {r.get('file')}: file_sha256 is not 64 hex")
        elif r["file_sha256"] in shas:
            errs.append(f"run {r.get('file')}: the same file sha256 as another run (a copied run)")
        shas.add(r.get("file_sha256"))
    for arm in ("base", "head"):
        b = rec.get(arm)
        if b is not None and not HEX64.match(str(b.get("sha256", ""))):
            errs.append(f"{arm} binary sha256 is not 64 hex")
    if not HEX64.match(str(rec.get("method", {}).get("bench_sha256", ""))):
        errs.append("harness sha256 is not 64 hex")
    if (rec.get("head") is None) != (not any(r["arm"] == "head" for r in rec["runs"])):
        errs.append("head and the head runs disagree")
    m = rec.get("method", {})
    signers = {r["signers"] for r in rec["runs"]}
    methods = {(r["target_tps"], r["duration_secs"]) for r in rec["runs"]}
    off = (methods != {(SPEC_METHOD["target_tps"], SPEC_METHOD["duration_secs"])} or signers != SPEC_METHOD["signers"]
           or any(m.get(k) != SPEC_METHOD[k] for k in ("target_tps", "duration_secs", "cooldown_secs", "per_signer_max_inflight", "nofile"))
           or "deviation" in m)
    rounds = len({r["round"] for r in rec["runs"]})
    if off:
        errs.append(f"method is not the Rule 6 method (300 tx/s for 60 s, 64 and 256 signers, cooldown 300 s, 16 in flight, "
                    f"nofile 65536, no deviation): runs {sorted(methods)}, signers {sorted(signers)}")
    if "build_path" in m and m["build_path"] != BUILD_PATH:
        errs.append(f"method build_path '{m.get('build_path')}' is not bench-host-run.sh's fixed BUILD_PATH {BUILD_PATH}")
    if m.get("order") != method_order(rounds, rec.get("head") is not None):
        errs.append(f"method order '{m.get('order')}' is not bench-host.sh's for {rounds} rounds")
    for r in rec["runs"]:
        if r.get("arm") not in ("base", "head"):
            errs.append(f"run {r.get('file')}: arm '{r.get('arm')}' is not base or head")
    return errs


def plausibility_errors(rec):
    """Counters no real run of citrate-bench can produce."""
    errs = []
    for r in rec["runs"]:
        tag = f"run {r.get('arm')} {r.get('signers')} signers round {r.get('round')}"
        if not (r["included"] <= r["rpc_accepted"] and r["rpc_accepted"] + r["rpc_rejected"] <= r["signed_ok"] <= r["attempted"]):
            errs.append(f"{tag}: counters out of order (included {r['included']} <= rpc_accepted {r['rpc_accepted']}, "
                        f"accepted + rejected <= signed_ok {r['signed_ok']} <= attempted {r['attempted']})")
        if r["included_tps"] > r["target_tps"] * 1.05:
            errs.append(f"{tag}: included tx/s {r['included_tps']} is above the offered {r['target_tps']} (+5%)")
        if r["included_tps"] * r["duration_secs"] > r["included"] * 1.01:
            errs.append(f"{tag}: included tx/s {r['included_tps']} is above included / duration ({r['included']} / {r['duration_secs']} s)")
        offered = r["target_tps"] * r["duration_secs"]
        if abs(r["attempted"] - offered) > 0.05 * offered:
            errs.append(f"{tag}: attempted {r['attempted']} is not the offered rate x duration ({offered}, +-5%)")
    return errs


def provenance_errors(rec):
    """Where the record says it came from: the benchmark host, full revs, two different revs."""
    errs = []
    if rec.get("host") not in HOSTS:
        errs.append(f"host '{rec.get('host')}' is not a benchmark host ({', '.join(sorted(HOSTS))})")
    for arm in ("base", "head"):
        b = rec.get(arm)
        if b is not None and not HEX40.match(str(b.get("rev", ""))):
            errs.append(f"{arm} rev is not a full 40-hex rev")
    if rec.get("head") is not None and rec["head"].get("rev") == (rec.get("base") or {}).get("rev"):
        errs.append("base and head are the same rev: a compare record needs two")
    if rec.get("head") is not None and rec["head"].get("sha256") == (rec.get("base") or {}).get("sha256"):
        errs.append("base and head are the same binary (sha256): a compare record needs two builds")
    if rec.get("method", {}).get("bench_rev") != (rec.get("base") or {}).get("rev"):
        errs.append("method.bench_rev is not the base rev (bench-host.sh builds the harness from the base tree)")
    return errs


def raw_errors(d, rec):
    """The committed raw output in <d>/runs/ (regular files only): every listed run is there with its
    sha256, parses to the record's counters, and names in its key-file path the session for this
    record's revs and its own arm, signers and round; the host's progress.txt, sha256.txt,
    toolchain.txt, host_spec.txt and DONE agree with the record."""
    rd = os.path.join(d, RAW_DIR)
    if os.path.islink(rd) or not os.path.isdir(rd):
        return [f"{RAW_DIR}/ (the raw citrate-bench output, committed with the record) is missing"]
    errs = []
    for n in os.listdir(rd):
        if not os.path.isfile(os.path.join(rd, n)) or os.path.islink(os.path.join(rd, n)):
            errs.append(f"{RAW_DIR}/{n} is not a regular file")
    if errs:
        return errs
    listed = {r["file"] for r in rec["runs"]}
    extra = sorted(n for n in os.listdir(rd) if n not in listed and n not in RAW_META)
    if extra:
        errs.append(f"{RAW_DIR}/ has files the record does not list: {', '.join(extra)}")
    missing = [f for f in RAW_META if not os.path.isfile(os.path.join(rd, f))]
    if missing:
        return errs + [f"{RAW_DIR}/{f} (from the host) is missing" for f in missing]
    read = lambda f: open(os.path.join(rd, f), encoding="utf-8", errors="replace").read()  # noqa: E731
    base12 = str((rec.get("base") or {}).get("rev", ""))[:12]
    head12 = str((rec.get("head") or {}).get("rev", ""))[:12] or None
    sessions, fingerprints = set(), {}
    loads = start_loads(rd)
    m = rec.get("method", {})
    for r in rec["runs"]:
        name = r["file"]
        if name != f"bench-{r['arm']}-{r['signers']}-r{r['round']}.txt":
            errs.append(f"run {name}: the file name is not bench-<arm>-<signers>-r<round>.txt for this run")
            continue
        p = os.path.join(rd, name)
        if not os.path.isfile(p):
            errs.append(f"{RAW_DIR}/{name} is missing")
            continue
        raw = open(p, "rb").read()
        if hashlib.sha256(raw).hexdigest() != r["file_sha256"]:
            errs.append(f"the sha256 of {RAW_DIR}/{name} is not the record's file_sha256")
            continue
        text = raw.decode("utf-8", "replace")
        try:
            parsed, facts = parse_summary(text), raw_facts(text)
        except Bad as e:
            errs.append(f"{RAW_DIR}/{name}: {e}")
            continue
        diff = sorted(k for k, v in parsed.items() if r.get(k) != v)
        if diff:
            errs.append(f"run {name} differs from its raw file in {', '.join(diff)}")
        sessions.add(facts["session"])
        # Each run funds fresh throwaway signers and prints sample tx hashes: no two runs share one.
        if len(facts["addresses"]) != r["signers"] or len(set(facts["addresses"])) != r["signers"]:
            errs.append(f"run {name}: {len(set(facts['addresses']))} distinct signer addresses listed, {r['signers']} signers")
        if len(facts["samples"]) != 3 or len(set(facts["samples"])) != 3:
            errs.append(f"run {name}: {len(set(facts['samples']))} distinct sample transaction hashes, citrate-bench prints 3")
        for a in set(facts["addresses"]) | set(facts["samples"]):
            if a in fingerprints and fingerprints[a] != name:
                errs.append(f"run {name} shares signer address or transaction {a[:14]}... with {fingerprints[a]} (a copied run)")
                break
            fingerprints[a] = name
        if (facts["base12"], facts["head12"]) != (base12, head12):
            errs.append(f"run {name}: its key file is in session {facts['session']}, not one for base {base12}" + (f" and head {head12}" if head12 else " alone"))
        if (facts["arm"], facts["signers"], facts["round"]) != (r["arm"], r["signers"], r["round"]):
            errs.append(f"run {name}: its key file is for {facts['arm']} {facts['signers']} signers round {facts['round']}")
        if not (facts["loaded"] == r["signers"] == len(facts["indexes"]) and sorted(facts["indexes"]) == list(range(r["signers"]))):
            errs.append(f"run {name}: loaded {facts['loaded']} signers, {len(facts['indexes'])} signer lines, {r['signers']} in the record")
        if facts["duration_s"] < r["duration_secs"] or abs(r["included_tps"] - r["included"] / facts["duration_s"]) > 0.02:
            errs.append(f"run {name}: included tx/s {r['included_tps']} is not included / measured duration ({r['included']} / {facts['duration_s']} s)")
        if not 0 < r["avg_inclusion_latency_ms"] <= (facts["duration_s"] + 60) * 1000:
            errs.append(f"run {name}: avg inclusion latency {r['avg_inclusion_latency_ms']} ms is outside the run")
        if facts["rpc_url"] != RPC_URL or facts["cooldown_secs"] != m.get("cooldown_secs"):
            errs.append(f"run {name}: ran against {facts['rpc_url']} with cooldown {facts['cooldown_secs']} s, not {RPC_URL} and the method's")
        ld = loads.get((r["arm"], r["signers"], r["round"]))
        got = (r["start_load"], r["start_others"]) if "start_load" in r or "start_others" in r else None
        if got != ld:
            errs.append(f"run {name}: start load {got} is not {RAW_DIR}/progress.txt's {ld}")
    if len(sessions) > 1:
        errs.append(f"the runs come from more than one session: {', '.join(sorted(sessions))}")
    errs += progress_errors(read("progress.txt"), rec)
    sums = {}
    for line in read("sha256.txt").splitlines():
        parts = line.split()
        if len(parts) == 2:
            sums[parts[1]] = parts[0]
    want = {"citrate-base": (rec.get("base") or {}).get("sha256"), "citrate-bench": m.get("bench_sha256")}
    if rec.get("head") is not None:
        want["citrate-head"] = rec["head"].get("sha256")
    if sums != want:
        errs.append(f"the binary sha256s are not {RAW_DIR}/sha256.txt's (the host's build record)")
    if read("toolchain.txt").strip() != rec.get("toolchain"):
        errs.append(f"toolchain is not {RAW_DIR}/toolchain.txt's")
    if read("host_spec.txt").strip() != rec.get("host_spec"):
        errs.append(f"host_spec is not {RAW_DIR}/host_spec.txt's")
    if read("DONE").strip()[:10] != rec.get("created"):
        errs.append(f"created is not the date in {RAW_DIR}/DONE")
    return errs


def progress_errors(text, rec):
    """progress.txt lists exactly the record's runs, each once started and once exited 0, in
    bench-host-run.sh's interleaved order. Current runs start with a namespace header."""
    errs, starts, exits = [], [], {}
    for i, raw_line in enumerate(text.splitlines()):
        line = raw_line.strip()
        if not line:
            continue
        if i == 0 and PROGRESS_NAMESPACE.fullmatch(line):
            continue
        m = PROGRESS_LINE.match(line)
        if not m:
            errs.append(f"progress.txt line '{line[:60]}' is not bench-host-run.sh's")
            continue
        tag = (m.group(1), int(m.group(2)), int(m.group(3)))
        if m.group(4) is None:
            starts.append(tag)
        else:
            exits.setdefault(tag, []).append(int(m.group(4)))
    runs = {(r["arm"], r["signers"], r["round"]) for r in rec["runs"]}
    if sorted(starts) != sorted(runs) or set(exits) != runs or any(v != [0] for v in exits.values()):
        errs.append("progress.txt does not list exactly the record's runs, each started once and exited 0 once")
    arms = ["base", "head"] if rec.get("head") is not None else ["base"]
    rounds = sorted({r["round"] for r in rec["runs"]})
    signers = sorted({r["signers"] for r in rec["runs"]})
    order = [(a, n, i) for i in rounds for n in signers for a in (arms if i % 2 == 0 else arms[::-1])]
    if starts != order:
        errs.append("progress.txt runs are not in the interleaved order (each round: 64 then 256 signers; arms base, head on even rounds, head, base on odd)")
    return errs


def fixed_build_errors(recs):
    """Across [(dir, record)] built at BUILD_PATH: one node sha256 per citrate-chain rev and one harness
    sha256 per bench rev. Records without method.build_path are not compared."""
    errs, node, harness = [], {}, {}
    for d, rec in recs:
        m = rec.get("method") or {}
        if m.get("build_path") != BUILD_PATH:
            continue
        for arm in ("base", "head"):
            b = rec.get(arm)
            if not b:
                continue
            rev, sha = str(b.get("rev")), b.get("sha256")
            if rev in node and node[rev][0] != sha:
                errs.append(f"{d}: citrate-chain {rev[:12]} has two node hashes across fixed-path records ({str(node[rev][0])[:12]} in {node[rev][1]}, {str(sha)[:12]} here): the fixed-path build must reproduce")
            node.setdefault(rev, (sha, d))
        rev, sha = str(m.get("bench_rev")), m.get("bench_sha256")
        if rev in harness and harness[rev][0] != sha:
            errs.append(f"{d}: the harness at citrate-chain {rev[:12]} has two hashes across fixed-path records ({str(harness[rev][0])[:12]} in {harness[rev][1]}, {str(sha)[:12]} here)")
        harness.setdefault(rev, (sha, d))
    return errs


def check_dirs(dirs):
    """check_dir for each, and across them: no raw run file or session in two records, and one hash
    per rev across fixed-path records."""
    errs = [e for d in dirs for e in check_dir(d)]
    recs = []
    for d in dirs:
        try:
            recs.append((d, json.load(open(os.path.join(d, "bench.json")))))
        except (OSError, ValueError):
            pass
    errs += fixed_build_errors(recs)
    seen_sha, seen_session, seen_fp = {}, {}, {}
    for d in dirs:
        try:
            rec = json.load(open(os.path.join(d, "bench.json")))
        except (OSError, ValueError):
            continue
        for r in rec.get("runs", []):
            sha = r.get("file_sha256")
            if sha in seen_sha and seen_sha[sha] != d:
                errs.append(f"{d}: run {r.get('file')} is the same raw file as one in another record ({seen_sha[sha]})")
            seen_sha.setdefault(sha, d)
            try:
                facts = raw_facts(open(os.path.join(d, RAW_DIR, r.get("file", "")), encoding="utf-8", errors="replace").read())
            except (OSError, Bad):
                continue
            sess = facts["session"]
            if sess in seen_session and seen_session[sess] != d:
                errs.append(f"{d}: session {sess} is also another record's ({seen_session[sess]})")
            seen_session.setdefault(sess, d)
            for a in set(facts["addresses"]) | set(facts["samples"]):
                if a in seen_fp and seen_fp[a] != d:
                    errs.append(f"{d}: run {r.get('file')} shares signer address or transaction {a[:14]}... with another record ({seen_fp[a]})")
                    break
                seen_fp.setdefault(a, d)
    return errs


def check_dir(d):
    """Errors for one committed evidence dir (empty when it recomputes and passes)."""
    try:
        rec = json.load(open(os.path.join(d, "bench.json")))
        md = open(os.path.join(d, "bench.md")).read()
    except (OSError, ValueError) as e:
        return [f"{d}: {e}"]
    errs = []
    if rec.get("version") != SCHEMA:
        return [f"{d}: bench.json version must be {SCHEMA}"]
    shape = record_shape_errors(rec)
    if any("missing" in e for e in shape):
        return [f"{d}: {e}" for e in shape]
    try:
        med = summarize(rec["runs"])
        ver = verdict(rec["runs"], med)
    except (Bad, KeyError, TypeError, ZeroDivisionError) as e:
        return [f"{d}: {e}"] + [f"{d}: {x}" for x in shape]
    if med != rec["medians"]:
        errs.append(f"{d}: medians do not recompute from the runs")
    if ver != rec["verdict"]:
        errs.append(f"{d}: verdict does not recompute from the runs")
    if rec.get("thresholds") != THRESHOLDS:
        errs.append(f"{d}: thresholds are not the ratchet's")
    errs += [f"{d}: {e}" for e in shape]
    errs += [f"{d}: {e}" for e in provenance_errors(rec) + plausibility_errors(rec) + raw_errors(d, rec)]
    rev12 = os.path.basename(os.path.normpath(d))
    want = (rec.get("head") or rec.get("base") or {}).get("rev", "")
    if not want.startswith(rev12):
        errs.append(f"{d}: the directory names {rev12} but the record's rev under test is {want[:12]}")
    if rec.get("head") is None and rev12 not in BASELINE_REVS:
        errs.append(f"{d}: a baseline (no head arm) is accepted only for {', '.join(sorted(BASELINE_REVS))}; {rev12} needs a compare record against its base")
    if md != render_md(rec):
        errs.append(f"{d}: bench.md is not the rendering of bench.json (regenerate with bench-ratchet.py record)")
    if not ver["pass"]:
        errs += [f"{d}: {f}" for f in ver["failures"]]
    return errs


# The signer counts in the order bench-host-run.sh runs them each round (method_order says 64 then 256).
SIGNER_ORDER = sorted(SPEC_METHOD["signers"])


def preflight_errors(host, signers, rounds):
    """Why check would refuse a record from this host, signer list and round count ([] = none)."""
    errs = []
    if host not in RUN_HOSTS:
        errs.append(f"--host {host} is not a benchmark host for new runs ({', '.join(sorted(RUN_HOSTS))}, owner decision 2026-11-30)")
    if signers.split(" ") != [str(n) for n in SIGNER_ORDER]:
        errs.append(f'--signers must be "{" ".join(map(str, SIGNER_ORDER))}" (the Rule 6 method; check refuses any other)')
    if not re.fullmatch(r"[1-9][0-9]*", rounds) or int(rounds) < MIN_RUNS:
        errs.append(f"--rounds must be >= {MIN_RUNS} (the ratchet's minimum)")
    return errs


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--self-test", action="store_true")
    sub = ap.add_subparsers(dest="cmd")
    p = sub.add_parser("parse")
    p.add_argument("file")
    r = sub.add_parser("record")
    r.add_argument("--runs", required=True)
    r.add_argument("--out", required=True)
    c = sub.add_parser("check")
    c.add_argument("dirs", nargs="+")
    f = sub.add_parser("preflight")
    f.add_argument("--host", required=True)
    f.add_argument("--signers", required=True)
    f.add_argument("--rounds", required=True)
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    try:
        if a.cmd == "parse":
            print(json.dumps(parse_summary(open(a.file, encoding="utf-8", errors="replace").read()), indent=2))
            return 0
        if a.cmd == "record":
            meta = json.load(open(os.path.join(a.runs, "meta.json")))
            rec = build_record(meta, load_runs(a.runs))
            write_record(rec, a.out, a.runs)
            print(f"bench-ratchet: {rec['verdict']['kind']} {'pass' if rec['verdict']['pass'] else 'FAIL'}; wrote {a.out}/bench.json, bench.md")
            for f in rec["verdict"]["failures"]:
                print(f"bench-ratchet: {f}", file=sys.stderr)
            return 0 if rec["verdict"]["pass"] else 1
        if a.cmd == "preflight":
            errs = preflight_errors(a.host, a.signers, a.rounds)
            for e in errs:
                print(f"bench-host: {e}", file=sys.stderr)
            return 2 if errs else 0
        if a.cmd == "check":
            errs = check_dirs(a.dirs)
            for e in errs:
                print(f"bench-ratchet: {e}", file=sys.stderr)
            print(f"bench-ratchet check: {len(a.dirs)} record(s), {'ok' if not errs else f'{len(errs)} error(s)'}")
            return 1 if errs else 0
    except (Bad, OSError, ValueError) as e:
        print(f"bench-ratchet: {e}", file=sys.stderr)
        return 2
    ap.print_usage(sys.stderr)
    return 2


# --- self-test ------------------------------------------------------------------------------------

def summary_text(signers=4, tps=282.0, lat=3861.0, rejected=0, timeouts=0, gt=True, delta=None, included=18001,
                 arm="base", rnd=0, session="lq-bench-68434069de70-20261128T000000Z", cooldown=300):
    """A citrate-bench run's stdout as bench-host-run.sh records it (the shape of the committed runs)."""
    delta = included if delta is None else delta
    sig = "".join(f"  signer[{i}] signed = 10\n" for i in range(signers))
    dur = included / tps if tps > 0 else 60.0
    seed = hashlib.sha256(f"{session}/{arm}/{signers}/{rnd}".encode()).hexdigest()
    addrs = "".join(f"  0x{hashlib.sha256(f'{seed}{i}'.encode()).hexdigest()[:40]}  balance=1 wei  starting_nonce=0\n" for i in range(signers))
    samples = "".join(f"  sample[{i}] nonce=0 hash=0x{hashlib.sha256(f'{seed}s{i}'.encode()).hexdigest()} (len=103 bytes)\n" for i in range(3))
    return (f"preflight ok: chain_id = 1337\nloading signers from plaintext private-keys file: /root/swarm/{session}/keys-{arm}-{signers}-r{rnd}.txt\n"
            f"loaded {signers} signer(s)\n{addrs}workload = simple_transfer\n\nstarting bench\n  rpc_url               = http://127.0.0.1:18745\n"
            f"  target_tps            = 300\n  duration_secs         = 60\n  receipt_timeout_secs  = 60\n\n"
            f"mode               = Broadcast {{ rpc_url: \"http://127.0.0.1:18745\", concurrency_cap: 500, cooldown_secs: {cooldown} }}\n"
            f"duration           = {dur:.3f}s\nattempted          = {included}\n"
            f"signed_ok          = {included}\npool_saturated     = 0\nsigning_errors     = 0\neffective_tps      = {tps:.2f}\n"
            f"{sig}-- broadcast --\n  rpc_accepted             = {included - rejected}\n  rpc_rejected             = {rejected}\n"
            f"  included                 = {included}\n  reverted                 = 0\n  inclusion_timeouts       = {timeouts}\n"
            f"  tracker_transport_errors = 0\n  avg_inclusion_latency_ms = {lat:.2f}\n  mined_nonce_delta_total  = {delta}\n"
            f"  ground_truth_match       = {'true' if gt else 'false'}\n  included_tps             = {tps:.2f}\n{samples}")


def run(arm, rnd, **kw):
    s = parse_summary(summary_text(**kw))
    return {"arm": arm, "round": rnd, "file": f"bench-{arm}-{s['signers']}-r{rnd}.txt", "file_sha256": "0" * 64, **s}


def ratchet(base, head):
    """base/head: [(tps, lat)] per round, 4 signers; returns the verdict."""
    runs = [run("base", i, tps=t, lat=l) for i, (t, l) in enumerate(base)]
    runs += [run("head", i, tps=t, lat=l) for i, (t, l) in enumerate(head)]
    return verdict(runs, summarize(runs))


def self_test():
    fails = []

    def expect(name, cond):
        if not cond:
            fails.append(name)

    expect("preflight passes the Rule 6 host and method", preflight_errors("citrate-core-linux-build", "64 256", "3") == [])
    expect("preflight refuses another host, signer order or too few rounds",
           all(preflight_errors(*a) for a in [("citrate-core-linux-build-2", "64 256", "3"), ("citrate-core-linux-build", "256 64", "3"),
                                              ("citrate-core-linux-build", "64 256 ", "3"), ("citrate-core-linux-build", "64 256", "2")]))
    s = parse_summary(summary_text(signers=64, tps=275.84, lat=3856.0))
    expect("parses citrate-bench summary", s["included_tps"] == 275.84 and s["avg_inclusion_latency_ms"] == 3856.0
           and s["signers"] == 64 and s["included"] == 18001 and s["ground_truth_match"] is True and s["target_tps"] == 300)
    try:
        parse_summary("attempted = 1\n")
        expect("a truncated summary is refused", False)
    except Bad:
        pass
    m = summarize([run("base", i, tps=t, lat=l) for i, (t, l) in enumerate([(280.0, 3900.0), (290.0, 3800.0), (100.0, 9000.0)])])
    expect("median of 3", m["base"]["4"]["included_tps"] == 280.0 and m["base"]["4"]["avg_inclusion_latency_ms"] == 3900.0)
    B = [(282.0, 3861.0)] * 3
    v = ratchet(B, [(260.0, 3861.0)] * 3)
    expect("Gherkin: 282 -> 260 fails with -7.8% included tx/s (limit -5%)",
           v["failures"] == ["4 signers: -7.8% included tx/s (limit -5%)"])
    expect("fails at -5.1%", not ratchet([(1000.0, 1000.0)] * 3, [(949.0, 1000.0)] * 3)["pass"])
    expect("passes at -4.9%", ratchet([(1000.0, 1000.0)] * 3, [(951.0, 1000.0)] * 3)["pass"])
    expect("latency +10.1% fails", not ratchet([(1000.0, 1000.0)] * 3, [(1000.0, 1101.0)] * 3)["pass"])
    expect("latency +9.9% passes", ratchet([(1000.0, 1000.0)] * 3, [(1000.0, 1099.0)] * 3)["pass"])
    runs = [run("base", i) for i in range(3)] + [run("head", 0, delta=17999, gt=False), run("head", 1), run("head", 2)]
    expect("nonce mismatch fails", any("ground truth mismatch: head 4 signers round 0" in f for f in verdict(runs, summarize(runs))["failures"]))
    runs = [run("base", i) for i in range(3)] + [run("head", 0, delta=17999), run("head", 1), run("head", 2)]
    expect("a nonce delta that differs from included fails even when the harness says match", not verdict(runs, summarize(runs))["pass"])
    runs = [run("base", i) for i in range(3)] + [run("head", 0, timeouts=2), run("head", 1), run("head", 2)]
    expect("head timeouts where base has none fail", any("timeouts up to 2" in f for f in verdict(runs, summarize(runs))["failures"]))
    runs = [run("base", 0, rejected=1), run("base", 1), run("base", 2)] + [run("head", i, rejected=1) for i in range(3)]
    expect("rejected on both arms is not a new failure", verdict(runs, summarize(runs))["pass"])
    try:
        summarize([run("base", 0), run("base", 1), run("head", 0), run("head", 1), run("head", 2)])
        expect("refuses fewer than 3 runs per arm", False)
    except Bad:
        pass
    try:
        summarize([run("base", i, tps=0.0) for i in range(3)])
        expect("a record where nothing was included is refused", False)
    except Bad:
        pass
    v = verdict([run("base", i) for i in range(3)], summarize([run("base", i) for i in range(3)]))
    expect("a base-only record is a passing baseline", v == {"kind": "baseline", "pass": True, "failures": []})

    # record -> check round trip on a fixture shaped like a real bench-host.sh session, and check
    # catches every edit that is cheaper than writing a believable raw run from scratch.
    BASE40, HEAD40 = "68434069de707e8454a1313a1f2e20ba449300f5", "72c8e029b958b284b6300256f4dfb2e06761276e"
    SHAS = {"citrate-base": "a" * 64, "citrate-head": "c" * 64, "citrate-bench": "b" * 64}

    def session(d, head, session_id, tps_of=lambda arm, n, i: 280.0 + i, others=lambda arm, n, i: 0):
        arms = ["base", "head"] if head else ["base"]
        os.makedirs(d)
        prog = []
        for i in range(3):
            for n in (64, 256):
                for arm in (arms if i % 2 == 0 else arms[::-1]):
                    open(os.path.join(d, f"bench-{arm}-{n}-r{i}.txt"), "w").write(
                        summary_text(signers=n, tps=tps_of(arm, n, i), arm=arm, rnd=i, session=session_id))
                    prog += [f"{arm}-{n}-r{i} start load 1.00 1.00 1.00 others {others(arm, n, i)}", f"{arm}-{n}-r{i} exit 0"]
        open(os.path.join(d, "progress.txt"), "w").write("\n".join(prog) + "\n")
        open(os.path.join(d, "sha256.txt"), "w").write("".join(f"{v}  {k}\n" for k, v in SHAS.items() if head or k != "citrate-head"))
        open(os.path.join(d, "toolchain.txt"), "w").write("rustc 1.96.0 (ac68faa20 2026-05-25)\n")
        open(os.path.join(d, "host_spec.txt"), "w").write("16 vCPU, 31 GB, Ubuntu 24.04.5 LTS\n")
        open(os.path.join(d, "DONE"), "w").write("2026-11-28T21:35:32Z\n")
        meta = {"created": "2026-11-28", "host": "citrate-core-linux-build-2", "host_spec": "16 vCPU, 31 GB, Ubuntu 24.04.5 LTS",
                "toolchain": "rustc 1.96.0 (ac68faa20 2026-05-25)", "base": {"rev": BASE40, "sha256": SHAS["citrate-base"]},
                "head": {"rev": HEAD40, "sha256": SHAS["citrate-head"]} if head else None,
                "method": {"target_tps": 300, "duration_secs": 60, "per_signer_max_inflight": 16, "cooldown_secs": 300,
                           "nofile": 65536, "order": method_order(3, head), "bench_rev": BASE40, "bench_sha256": SHAS["citrate-bench"]}}
        json.dump(meta, open(os.path.join(d, "meta.json"), "w"))
        return meta

    with tempfile.TemporaryDirectory(prefix="lq-bench-") as d:
        runs_dir, out = os.path.join(d, "runs"), os.path.join(d, "ev", "68434069de70")
        meta = session(runs_dir, False, "lq-bench-68434069de70-20261128T184210Z", others=lambda a, n, i: 3 if (n, i) == (256, 1) else 0)
        rec = build_record(meta, load_runs(runs_dir))
        write_record(rec, out, runs_dir)
        expect("record then check passes", check_dir(out) == [])
        expect("record copies the raw runs and the host's files next to the record",
               sorted(os.listdir(os.path.join(out, "runs"))) == sorted([r["file"] for r in rec["runs"]] + list(RAW_META)))
        r81 = next(r for r in rec["runs"] if r["signers"] == 256 and r["round"] == 1)
        expect("each run records its start load and other build processes", r81.get("start_others") == 3 and r81.get("start_load") == "1.00 1.00 1.00")
        md = render_md(rec)
        expect("bench.md does not claim an idle host when a run started next to other builds",
               "nothing else running" not in md and "other cargo/rustc processes at the start of 1 of 6 runs" in md)
        expect("bench.md has Rule-5 frontmatter", md.startswith(
            "---\ncreated: 2026-11-28\nbranch: feat/v60-lq-wp08-bench-ratchet\nauthor: Larry Klosowski\nstatus: "))

        cmp_dir, cmp_out = os.path.join(d, "runs-cmp"), os.path.join(d, "ev", "72c8e029b958")
        cmeta = session(cmp_dir, True, "lq-bench-68434069de70-72c8e029b958-20261128T201037Z", tps_of=lambda arm, n, i: 282.0 - i)
        crec = build_record(cmeta, load_runs(cmp_dir))
        write_record(crec, cmp_out, cmp_dir)
        expect("a compare record round-trips", check_dir(cmp_out) == [])
        with open(os.path.join(cmp_dir, "progress.txt")) as f:
            progress = f.read()
        namespace = "netns net:[4026532377] (unshare --net, loopback only)\n"
        expect("progress accepts the runner's leading namespace header",
               progress_errors(namespace + progress, crec) == [])
        expect("progress rejects duplicate, misplaced and malformed namespace headers", all(
            progress_errors(text, crec) for text in (
                namespace + namespace + progress, progress + namespace,
                namespace.replace("loopback only", "other network") + progress)))

        n = [0]

        def case(name, edit, want, src=(crec, cmp_dir), rev12="72c8e029b958", regen=False):
            n[0] += 1
            t = os.path.join(d, "case", str(n[0]), rev12)
            write_record(src[0], t, src[1])
            edit(t)
            if regen:  # recompute bench.json from its (edited) runs, as a forger would
                j = json.load(open(os.path.join(t, "bench.json")))
                regen(j, t)
                j["medians"] = summarize(j["runs"])
                j["verdict"] = verdict(j["runs"], j["medians"])
                json.dump(j, open(os.path.join(t, "bench.json"), "w"))
                open(os.path.join(t, "bench.md"), "w").write(render_md(j))
            errs = check_dir(t)
            expect(name, any(want in e for e in errs))
            return errs

        def js(fn):
            def go(t):
                j = json.load(open(os.path.join(t, "bench.json")))
                fn(j)
                j["medians"] = summarize(j["runs"])
                j["verdict"] = verdict(j["runs"], j["medians"])
                json.dump(j, open(os.path.join(t, "bench.json"), "w"))
                open(os.path.join(t, "bench.md"), "w").write(render_md(j))
            return go

        def raw_edit(name, old, new):
            def go(t):
                p = os.path.join(t, "runs", name)
                body = open(p).read()
                open(p, "w").write(body.replace(old, new, 1))
            return go

        def rehash(j, t):
            for r in j["runs"]:
                raw = open(os.path.join(t, "runs", r["file"]), "rb").read()
                r["file_sha256"] = hashlib.sha256(raw).hexdigest()
                try:
                    r.update(parse_summary(raw.decode()))
                except Bad:
                    pass  # the edit made the summary unparsable; check reports it

        # Independent review of #992 round 1 (P1/P2/P3).
        case("check refuses a record without its raw runs", lambda t: __import__("shutil").rmtree(os.path.join(t, "runs")), "raw citrate-bench output")
        case("check refuses a run whose raw file was edited", raw_edit("bench-base-64-r0.txt", "included_tps             = 282.00", "included_tps             = 281.00"), "sha256 of runs/bench-base-64-r0.txt")
        case("check refuses a raw run file the record does not list",
             lambda t: open(os.path.join(t, "runs", "bench-head-64-r9.txt"), "w").write("x\n"), "does not list")
        case("check refuses a run whose fields differ from its raw file",
             js(lambda j: j["runs"][0].update(included_tps=j["runs"][0]["included_tps"] + 5)), "differs from its raw file")
        case("check refuses a host outside the benchmark host list", js(lambda j: j.update(host="anything-at-all")), "host")
        case("check refuses a start load that is not progress.txt's",
             js(lambda j: j["runs"][0].update(start_load="0.00 0.00 0.00", start_others=0)), "start load")
        case("check refuses runs filed under revs they were not run for (key-file path)", js(lambda j: j["head"].update(rev="deadbeef0001" + "0" * 28)), "session", rev12="deadbeef0001")
        case("check refuses arms swapped between files",
             lambda t: ([os.rename(os.path.join(t, "runs", f), os.path.join(t, "runs", "x-" + f)) for f in os.listdir(os.path.join(t, "runs")) if RUN_FILE.match(f)],
                        [os.rename(os.path.join(t, "runs", f), os.path.join(t, "runs", f[2:].replace("head", "tmp").replace("base", "head").replace("tmp", "base")))
                         for f in os.listdir(os.path.join(t, "runs")) if f.startswith("x-")]), "key file", regen=lambda j, t: [r.update(arm="head" if r["arm"] == "base" else "base", file=r["file"].replace("head", "tmp").replace("base", "head").replace("tmp", "base")) for r in j["runs"]])
        case("check refuses an included tx/s that is not included / measured duration",
             raw_edit("bench-head-64-r0.txt", "included_tps             = 282.00", "included_tps             = 300.00"), "measured duration", regen=rehash)
        case("check refuses a duplicated summary key (first copy would win)",
             raw_edit("bench-head-64-r0.txt", "workload = simple_transfer\n", "workload = simple_transfer\nincluded_tps = 299.99\n"), "more than once", regen=rehash)
        case("check refuses a signer count that is not the loaded count",
             raw_edit("bench-head-64-r0.txt", "loaded 64 signer(s)", "loaded 65 signer(s)"), "loaded", regen=rehash)
        case("check refuses a record without progress.txt", lambda t: os.remove(os.path.join(t, "runs", "progress.txt")), "progress.txt")
        case("check refuses progress.txt with a discarded round", lambda t: open(os.path.join(t, "runs", "progress.txt"), "a").write("head-64-r3 start load 1.00 1.00 1.00 others 0\nhead-64-r3 exit 1\n"), "progress.txt")
        case("check refuses runs out of the interleaved order",
             lambda t: (lambda p, lines: open(p, "w").write("".join(sorted(lines))))(os.path.join(t, "runs", "progress.txt"), open(os.path.join(t, "runs", "progress.txt")).readlines()), "order")
        case("check refuses binary hashes that are not the host's sha256.txt", js(lambda j: j["base"].update(sha256="d" * 64)), "sha256.txt")
        case("check refuses a toolchain that is not the host's", js(lambda j: j.update(toolchain="anything")), "toolchain.txt")
        case("check refuses a host spec that is not the host's", js(lambda j: j.update(host_spec="1 vCPU")), "host_spec.txt")
        case("check refuses a harness rev that is not the base rev", js(lambda j: j["method"].update(bench_rev="x")), "bench_rev")
        case("check refuses any method deviation", js(lambda j: j["method"].update(deviation="x", cooldown_secs=0)), "method")
        case("check refuses a symlink in runs/", lambda t: (os.remove(os.path.join(t, "runs", "bench-base-64-r0.txt")),
             os.symlink(os.path.join(cmp_dir, "bench-base-64-r0.txt"), os.path.join(t, "runs", "bench-base-64-r0.txt"))), "regular file")
        def third_arm(t):
            j = json.load(open(os.path.join(t, "bench.json")))
            j["runs"][0]["arm"] = "third"
            json.dump(j, open(os.path.join(t, "bench.json"), "w"))
        case("check refuses an arm that is not base or head", third_arm, "is not base or head")
        # Review round 2 of #992: content fingerprints (fresh signers, sample tx hashes) per run.
        def head_from_base(t):
            rd = os.path.join(t, "runs")
            for f in os.listdir(rd):
                if f.startswith("bench-head-"):
                    src = open(os.path.join(rd, f.replace("head", "base"))).read()
                    open(os.path.join(rd, f), "w").write(src.replace("/keys-base-", "/keys-head-"))
        case("check refuses head runs copied from base runs (same signers and transactions)", head_from_base, "a copied run", regen=rehash)
        case("check refuses a sample line that is not citrate-bench's (an uppercased hash dropping out of the fingerprints)",
             raw_edit("bench-head-64-r0.txt", "  sample[0] nonce=0 hash=0x", "  sample[0] nonce=0 hash=0X"), "sample", regen=rehash)
        case("check refuses a run with an extra sample line", raw_edit("bench-head-64-r0.txt", "  sample[0]", "  sample[9] nonce=0 hash=0x" + "e" * 64 + " (len=103 bytes)\n  sample[0]"), "sample", regen=rehash)
        expect("check refuses a record whose runs reuse another record's signers under a new session",
               any("another record" in e for e in check_dirs([cmp_out, (lambda t: (write_record(crec, t, cmp_dir),
                   [open(os.path.join(t, "runs", f), "w").write(b.replace("72c8e029b958-20261128T201037Z", "deadbeef0001-20261129T101037Z"))
                    for f, b in [(f, open(os.path.join(t, "runs", f)).read()) for f in os.listdir(os.path.join(t, "runs")) if RUN_FILE.match(f)]], t)[2])(os.path.join(d, "reuse", "deadbeef0001"))])))
        expect("check refuses a compare record whose base and head are the same binary",
               any("same binary" in e for e in provenance_errors(dict(crec, head=dict(crec["head"], sha256=crec["base"]["sha256"])))))
        expect("check refuses the same raw runs in two records", any("another record" in e for e in check_dirs([cmp_out, os.path.join(d, "case", "1", "72c8e029b958")])) if False else
               any("another record" in e for e in check_dirs([cmp_out, (lambda t: (write_record(crec, t, cmp_dir), t)[1])(os.path.join(d, "dup", "72c8e029b958"))])))

        def plaus(**kw):
            r0 = run("base", 0)
            r0.update(kw)
            return plausibility_errors({"runs": [r0]})
        expect("plausible: a real run's counters pass", plausibility_errors({"runs": [run("base", 0, tps=282.0)]}) == [])
        expect("implausible: included above attempted", any("included" in e for e in plaus(included=18002, mined_nonce_delta_total=18002)))
        expect("implausible: included tx/s above the offered rate", any("offered" in e for e in plaus(included_tps=320.0)))
        expect("implausible: attempted far from the offered rate x duration", any("attempted" in e for e in plaus(attempted=1000, signed_ok=1000, rpc_accepted=1000, included=1000, mined_nonce_delta_total=1000, included_tps=10.0)))
        expect("check refuses a compare record whose base and head are the same rev",
               any("same rev" in e for e in provenance_errors(dict(crec, head={"rev": crec["base"]["rev"], "sha256": "c" * 64}))))

        md = open(os.path.join(cmp_out, "bench.md")).read()
        open(os.path.join(cmp_out, "bench.md"), "w").write(md.replace("281.00", "290.00", 1))
        expect("check refuses a hand-edited bench.md", any("bench.md is not the rendering" in e for e in check_dir(cmp_out)))
        write_record(crec, cmp_out, cmp_dir)
        j = json.load(open(os.path.join(cmp_out, "bench.json")))
        j["medians"]["base"]["64"]["included_tps"] = 999.0
        json.dump(j, open(os.path.join(cmp_out, "bench.json"), "w"))
        expect("check refuses medians that do not recompute", any("medians do not recompute" in e for e in check_dir(cmp_out)))

        def dup_round(j):
            r0 = next(r for r in j["runs"] if r["arm"] == "base" and r["signers"] == 64 and r["round"] == 0)
            j["runs"] = [r for r in j["runs"] if not (r["arm"] == "base" and r["signers"] == 64 and r["round"] != 0)] + [dict(r0), dict(r0)]
        case("check refuses a run counted twice (same arm, signers, round)", js(dup_round), "more than once")
        case("check refuses two runs with the same file sha256", js(lambda j: [r.update(file_sha256="c" * 64) for r in j["runs"]]), "same file sha256")
        case("check refuses a binary sha256 that is not 64 hex", js(lambda j: j["base"].update(sha256="")), "sha256")
        case("check refuses a baseline filed under a rev that is not a listed baseline",
             js(lambda j: j["base"].update(rev="72c8e029b958" + "0" * 28)), "baseline", src=(rec, runs_dir), rev12="72c8e029b958")
        case("check refuses a record filed under another rev", lambda t: None, "directory names 72c8e029b958", src=(rec, runs_dir))
        case("check refuses a run without every parsed counter", js(lambda j: [r.pop("reverted", None) for r in j["runs"]]), "missing", src=(rec, runs_dir), rev12="68434069de70")
        tx = [run("base", i) for i in range(3)] + [run("head", i) for i in range(3)]
        tx[4]["tracker_transport_errors"] = 99
        expect("head transport errors above the base maximum fail", any("transport errors" in f for f in verdict(tx, summarize(tx))["failures"]))
        rv = [run("base", i) for i in range(3)] + [run("head", i) for i in range(3)]
        rv[3]["reverted"] = 1
        expect("a reverted transfer on the head fails", any("reverted" in f for f in verdict(rv, summarize(rv))["failures"]))
        rt = [run("base", 0, timeouts=1), run("base", 1), run("base", 2), run("head", 0, timeouts=1000), run("head", 1), run("head", 2)]
        expect("head timeouts above the base maximum fail even when a base run had one", any("timeouts" in f for f in verdict(rt, summarize(rt))["failures"]))
        os.remove(os.path.join(runs_dir, "bench-base-256-r2.txt"))
        try:
            load_runs(runs_dir) and summarize(load_runs(runs_dir))
            expect("record refuses fewer than 3 runs per arm", False)
        except Bad:
            pass

    for f in fails:
        print(f"FAIL {f}", file=sys.stderr)
    print(f"bench-ratchet self-test: {'FAILED' if fails else 'ok'} ({len(fails)} failures)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
