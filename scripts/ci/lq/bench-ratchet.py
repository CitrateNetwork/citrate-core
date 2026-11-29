#!/usr/bin/env python3
# created: 2026-11-28 | branch: feat/v60-lq-wp08-bench-ratchet
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08)
# status: active
"""Rule 6 benchmark ratchet: citrate-bench runs in, bench.json + bench.md out, thresholds enforced.

LQ-WP08 (planset 2026-11-07-v060, lanes/LQ_NON_REGRESSION_GUARD.md). The runs come from
scripts/ci/lq/bench-host.sh on the benchmark host (owner decision 2026-11-28: citrate-core-linux-build-2,
16 dedicated vCPU, 32 GB): one `citrate devnet` node per run, fresh data dir, `tools/citrate-bench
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
                                                          <dir>/runs/ (the raw citrate-bench output,
                                                          copied there by record) must re-hash and
                                                          re-parse to the runs; the host must be a
                                                          benchmark host, base and head two full
                                                          revs, and every run's counters plausible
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
# The Rule 6 method (2026-11-22): check refuses another one unless the record declares a deviation.
SPEC_METHOD = {"target_tps": 300, "duration_secs": 60, "signers": {64, 256}}
# Revs whose record may be a baseline (no head arm): the pin the ratchet started from. Any other
# rev under test needs a compare record against its base.
BASELINE_REVS = {"68434069de70"}
# The benchmark host (owner decision 2026-11-28). A record from any other host is refused.
HOSTS = {"citrate-core-linux-build-2"}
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
            kv.setdefault(m.group(1), m.group(2))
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
        for name in [r["file"] for r in rec["runs"]] + (["progress.txt"] if os.path.exists(os.path.join(runs_dir, "progress.txt")) else []):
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
           or m.get("target_tps") != SPEC_METHOD["target_tps"] or m.get("duration_secs") != SPEC_METHOD["duration_secs"])
    if off and not str(m.get("deviation", "")).strip():
        errs.append(f"method is not the Rule 6 method (300 tx/s for 60 s, 64 and 256 signers): runs {sorted(methods)}, "
                    f"signers {sorted(signers)}; declare method.deviation to record another")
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
    return errs


def raw_errors(d, rec):
    """The committed raw citrate-bench output in <d>/runs/: every listed run is there with its sha256,
    parses to the record's counters, and the start loads are progress.txt's."""
    rd = os.path.join(d, RAW_DIR)
    if not os.path.isdir(rd):
        return [f"{RAW_DIR}/ (the raw citrate-bench output, committed with the record) is missing"]
    errs = []
    listed = {r["file"] for r in rec["runs"]}
    extra = sorted(n for n in os.listdir(rd) if RUN_FILE.match(n) and n not in listed)
    if extra:
        errs.append(f"{RAW_DIR}/ has run files the record does not list: {', '.join(extra)}")
    loads = start_loads(rd)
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
        try:
            parsed = parse_summary(raw.decode("utf-8", "replace"))
        except Bad as e:
            errs.append(f"{RAW_DIR}/{name}: {e}")
            continue
        diff = sorted(k for k, v in parsed.items() if r.get(k) != v)
        if diff:
            errs.append(f"run {name} differs from its raw file in {', '.join(diff)}")
        ld = loads.get((r["arm"], r["signers"], r["round"]))
        got = (r["start_load"], r["start_others"]) if "start_load" in r or "start_others" in r else None
        if got != ld:
            errs.append(f"run {name}: start load {got} is not {RAW_DIR}/progress.txt's {ld}")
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
        return [f"{d}: {e}"]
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
        if a.cmd == "check":
            errs = [e for d in a.dirs for e in check_dir(d)]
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

def summary_text(signers=4, tps=282.0, lat=3861.0, rejected=0, timeouts=0, gt=True, delta=None, included=18001):
    delta = included if delta is None else delta
    sig = "".join(f"  signer[{i}] signed = 10\n" for i in range(signers))
    return (f"starting bench\n  target_tps            = 300\n  duration_secs         = 60\n\n"
            f"mode               = Broadcast\nduration           = 60.001s\nattempted          = {included}\n"
            f"signed_ok          = {included}\npool_saturated     = 0\nsigning_errors     = 0\neffective_tps      = 300.00\n"
            f"{sig}-- broadcast --\n  rpc_accepted             = {included - rejected}\n  rpc_rejected             = {rejected}\n"
            f"  included                 = {included}\n  reverted                 = 0\n  inclusion_timeouts       = {timeouts}\n"
            f"  tracker_transport_errors = 0\n  avg_inclusion_latency_ms = {lat:.2f}\n  mined_nonce_delta_total  = {delta}\n"
            f"  ground_truth_match       = {'true' if gt else 'false'}\n  included_tps             = {tps:.2f}\n")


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

    # record -> check round trip, and check catches a hand edit.
    with tempfile.TemporaryDirectory(prefix="lq-bench-") as d:
        runs_dir, out = os.path.join(d, "runs"), os.path.join(d, "ev", "68434069de70")
        os.makedirs(runs_dir)
        for i in range(3):
            for n in (4, 8):
                open(os.path.join(runs_dir, f"bench-base-{n}-r{i}.txt"), "w").write(summary_text(signers=n, tps=280.0 + i))
        meta = {"created": "2026-11-28", "host": "citrate-core-linux-build-2", "host_spec": "16 vCPU", "toolchain": "rustc 1.96.0",
                "base": {"rev": "68434069de707e8454a1313a1f2e20ba449300f5", "sha256": "a" * 64}, "head": None,
                "method": {"target_tps": 300, "duration_secs": 60, "per_signer_max_inflight": 16, "cooldown_secs": 300,
                           "nofile": 65536, "order": "r0..r2, signers 4 then 8", "bench_rev": "x", "bench_sha256": "b" * 64,
                           "deviation": "self-test fixture: 4 and 8 signers"}}
        json.dump(meta, open(os.path.join(runs_dir, "meta.json"), "w"))
        rec = build_record(meta, load_runs(runs_dir))
        write_record(rec, out, runs_dir)
        expect("record then check passes", check_dir(out) == [])
        expect("record copies the raw runs next to the record", sorted(os.listdir(os.path.join(out, "runs"))) == sorted(r["file"] for r in rec["runs"]))
        # Independent review (P1): check proves the record against its raw citrate-bench output and
        # refuses records no real run of the method on the benchmark host could produce.
        def raw_case(name, edit, want):
            t = os.path.join(d, "raw", name, "68434069de70")
            write_record(rec, t, runs_dir)
            edit(t)
            errs = check_dir(t)
            expect(name, any(want in e for e in errs))
        raw_case("check refuses a record without its raw runs", lambda t: __import__("shutil").rmtree(os.path.join(t, "runs")), "raw citrate-bench output")
        raw_case("check refuses a run whose raw file was edited",
                 lambda t: open(os.path.join(t, "runs", "bench-base-4-r0.txt"), "a").write("x\n"), "sha256 of runs/bench-base-4-r0.txt")
        raw_case("check refuses a raw run file the record does not list",
                 lambda t: open(os.path.join(t, "runs", "bench-base-4-r9.txt"), "w").write(summary_text(signers=4)), "does not list")

        def json_edit(fn):
            def go(t):
                j = json.load(open(os.path.join(t, "bench.json")))
                fn(j)
                j["medians"] = summarize(j["runs"])
                j["verdict"] = verdict(j["runs"], j["medians"])
                json.dump(j, open(os.path.join(t, "bench.json"), "w"))
                open(os.path.join(t, "bench.md"), "w").write(render_md(j))
            return go
        raw_case("check refuses a run whose fields differ from its raw file",
                 json_edit(lambda j: j["runs"][0].update(included_tps=j["runs"][0]["included_tps"] + 5)), "differs from its raw file")
        raw_case("check refuses a host outside the benchmark host list", json_edit(lambda j: j.update(host="anything-at-all")), "host")
        raw_case("check refuses a start load that is not the raw progress.txt",
                 json_edit(lambda j: j["runs"][0].update(start_load="0.00 0.00 0.00", start_others=0)), "start load")

        def plaus(**kw):
            r0 = run("base", 0)
            r0.update(kw)
            return plausibility_errors({"runs": [r0]})
        expect("plausible: a real run's counters pass", plausibility_errors({"runs": [run("base", 0, tps=282.0)]}) == [])
        expect("implausible: included above attempted", any("included" in e for e in plaus(included=18002, mined_nonce_delta_total=18002)))
        expect("implausible: included tx/s above the offered rate", any("offered" in e for e in plaus(included_tps=320.0)))
        expect("implausible: included tx/s above included / duration", any("included / duration" in e for e in plaus(included=9000, rpc_accepted=9000, mined_nonce_delta_total=9000, included_tps=282.0)))
        expect("implausible: attempted far from the offered rate x duration", any("attempted" in e for e in plaus(attempted=1000, signed_ok=1000, rpc_accepted=1000, included=1000, mined_nonce_delta_total=1000, included_tps=10.0)))
        cmp = dict(rec, head={"rev": rec["base"]["rev"], "sha256": "c" * 64})
        expect("check refuses a compare record whose base and head are the same rev", any("same rev" in e for e in provenance_errors(cmp)))
        expect("bench.md has Rule-5 frontmatter", open(os.path.join(out, "bench.md")).read().startswith(
            "---\ncreated: 2026-11-28\nbranch: feat/v60-lq-wp08-bench-ratchet\nauthor: Larry Klosowski\nstatus: "))
        md = open(os.path.join(out, "bench.md")).read()
        open(os.path.join(out, "bench.md"), "w").write(md.replace("280.00", "290.00", 1))
        expect("check refuses a hand-edited bench.md", any("bench.md is not the rendering" in e for e in check_dir(out)))
        write_record(rec, out)
        j = json.load(open(os.path.join(out, "bench.json")))
        j["medians"]["base"]["4"]["included_tps"] = 999.0
        json.dump(j, open(os.path.join(out, "bench.json"), "w"))
        expect("check refuses medians that do not recompute", any("medians do not recompute" in e for e in check_dir(out)))
        # Independent review (P2-1, P2-3, P3-1): check refuses records that agree with themselves but
        # are not a real Rule 6 run of the method.
        def tampered(edit, rev12="68434069de70"):
            t = os.path.join(d, "tamper", rev12)
            write_record(rec, t)
            j = json.load(open(os.path.join(t, "bench.json")))
            edit(j)
            j["medians"] = summarize(j["runs"])
            j["verdict"] = verdict(j["runs"], j["medians"])
            json.dump(j, open(os.path.join(t, "bench.json"), "w"))
            open(os.path.join(t, "bench.md"), "w").write(render_md(j))
            return check_dir(t)

        def dup_round(j):
            r0 = next(r for r in j["runs"] if r["signers"] == 4 and r["round"] == 0)
            j["runs"] = [r for r in j["runs"] if not (r["signers"] == 4 and r["round"] != 0)] + [dict(r0), dict(r0)]
        expect("check refuses a run counted twice (same arm, signers, round)", any("more than once" in e for e in tampered(dup_round)))

        def dup_sha(j):
            for r in j["runs"]:
                r["file_sha256"] = "c" * 64
        expect("check refuses two runs with the same file sha256", any("same file sha256" in e for e in tampered(dup_sha)))

        def no_deviation(j):
            j["method"].pop("deviation", None)
        expect("check refuses an off-spec method without a declared deviation", any("method" in e for e in tampered(no_deviation)))

        def short_sha(j):
            j["base"]["sha256"] = ""
        expect("check refuses a binary sha256 that is not 64 hex", any("sha256" in e for e in tampered(short_sha)))

        def head_mismatch(j):
            j["runs"] += [dict(r, arm="head", file=r["file"].replace("base", "head"), file_sha256=f"{i:064x}") for i, r in enumerate(j["runs"])]
        expect("check refuses head runs in a record whose head is null", any("head" in e for e in tampered(head_mismatch)))
        expect("check refuses a baseline filed under a rev that is not a listed baseline",
               any("baseline" in e for e in tampered(lambda j: j["base"].update(rev="72c8e029b958" + "0" * 28), rev12="72c8e029b958")))

        def drop_reverted(j):
            for r in j["runs"]:
                r.pop("reverted", None)
        expect("check refuses a run without every parsed counter", any("missing" in e for e in tampered(drop_reverted)))
        tx = [run("base", i) for i in range(3)] + [run("head", i) for i in range(3)]
        tx[4]["tracker_transport_errors"] = 99
        expect("head transport errors above the base maximum fail", any("transport errors" in f for f in verdict(tx, summarize(tx))["failures"]))
        rv = [run("base", i) for i in range(3)] + [run("head", i) for i in range(3)]
        rv[3]["reverted"] = 1
        expect("a reverted transfer on the head fails", any("reverted" in f for f in verdict(rv, summarize(rv))["failures"]))
        rt = [run("base", 0, timeouts=1), run("base", 1), run("base", 2), run("head", 0, timeouts=1000), run("head", 1), run("head", 2)]
        expect("head timeouts above the base maximum fail even when a base run had one", any("timeouts" in f for f in verdict(rt, summarize(rt))["failures"]))

        bad = os.path.join(d, "ev", "72c8e029b958")
        write_record(rec, bad)
        expect("check refuses a record filed under another rev", any("directory names 72c8e029b958" in e for e in check_dir(bad)))
        # Honesty: the host's load at each run's start (progress.txt) is in the record, and bench.md
        # claims "nothing else running" only when no run started with another cargo/rustc process.
        open(os.path.join(runs_dir, "progress.txt"), "w").write(
            "".join(f"base-{n}-r{i} start load 1.00 1.00 1.00 others {3 if (n, i) == (8, 1) else 0}\nbase-{n}-r{i} exit 0\n" for i in range(3) for n in (4, 8)))
        rec2 = build_record(meta, load_runs(runs_dir))
        r81 = next(r for r in rec2["runs"] if r["signers"] == 8 and r["round"] == 1)
        expect("each run records its start load and other build processes", r81.get("start_others") == 3 and r81.get("start_load") == "1.00 1.00 1.00")
        md2 = render_md(rec2)
        expect("bench.md does not claim an idle host when a run started next to other builds",
               "nothing else running" not in md2 and "other cargo/rustc processes at the start of 1 of 6 runs" in md2)
        write_record(rec2, out, runs_dir)
        expect("a record with start loads still recomputes", check_dir(out) == [])
        os.remove(os.path.join(runs_dir, "progress.txt"))
        os.remove(os.path.join(runs_dir, "bench-base-8-r2.txt"))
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
