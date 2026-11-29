---
created: 2026-11-28
branch: feat/v60-lq-wp08-bench-ratchet
author: Larry Klosowski
status: active (Rule 6 section; other LQ sections are added by their WPs)
---

# 0.6.0 release readiness (LQ non-regression guard)

Planset 2026-11-07-v060, `lanes/LQ_NON_REGRESSION_GUARD.md`. Evidence per citrate-chain rev lives in
`release/evidence/chain/<rev12>/`.

## Rule 6 benchmark ratchet (LQ-WP08)

Every chain-touch change (a node re-pin, a class A or B delta) carries a Rule 6 record: base against
head on the same host, same method, interleaved, committed as `bench.json` and `bench.md`.

### Host

`citrate-core-linux-build-2` (owner decision 2026-11-28, guard spec open question 5): 16 dedicated
vCPU, 32 GB, Ubuntu 24.04. This is the host of the 2026-11-22 run (`citrate-cnv-build-2`). The
operator script refuses to start while `/root/DISK_LOW` exists or while any cargo, rustc or citrate
process runs there (`--wait-idle <minutes>` waits), and each run records the host load and the
number of other cargo/rustc processes at its start in `progress.txt`; the record carries both per run
(the Start load column) and `bench.md` says plainly when the shared host was busy during a run. The
idle check holds only at the start: another lane can start a build mid-run.

There is no CI workflow that drives the host: the planset adds none, and CI holds no SSH key to a
fleet host. CI checks the committed records instead (below).

### Method (the 2026-11-22 method)

- Node: `citrate` release build `--locked` per arm, from a `git archive` of the rev (no checkout
  state, no local edits). One `citrate devnet` node per run (chain 1337), loopback only, fresh data
  directory, open-file limit 65536.
- Harness: `tools/citrate-bench bench` built `--locked` from the base tree. Simple transfers offered
  at 300 tx/s for 60 s, at most 16 in flight per signer, 300 s cooldown. 64 and 256 signers.
- Signers: fresh throwaway keys per run, funded from the devnet's prefunded public development
  account by `scripts/ci/lq/bench-fund.py` (refuses any chain but 1337 and any RPC but loopback). The
  keys file is 0600 and shredded after the run.
- Rounds: at least 3 per arm and signer count, interleaved; the arm order alternates by round.

### Run it

```
scripts/ci/lq/bench-host.sh --chain <citrate-chain checkout> --base <rev> [--head <rev>] [--wait-idle 120]
```

It ships the trees, builds, runs, fetches the run files, writes `meta.json`, then calls
`python3 -I scripts/ci/lq/bench-ratchet.py record`, which writes
`release/evidence/chain/<rev under test, 12>/bench.json` and `bench.md`. Commit both. The raw
citrate-bench outputs stay with the operator; `bench.json` holds every parsed field and each file's
sha256. Without `--head` the record is a baseline (run count and ground truth only).

### Thresholds (medians, head against base)

| Metric | Fail when |
|---|---|
| Included tx/s | head < base x 0.95 |
| Avg inclusion latency | head > base x 1.10 |
| Rejected, timeouts, tracker transport errors | the head maximum is above the base maximum |
| Reverted (simple transfers) | any head run has one |
| Ground truth (on-chain nonce deltas) | any run's `mined_nonce_delta_total` differs from `included`, or `ground_truth_match` is false |
| Storage random reads (class B storage change) | head < base x 0.95; a separate measurement, not part of this record yet |

### CI

`scripts/ci/lq/bench-ratchet.test.mjs` (vitest, the `node` job) runs `bench-ratchet.py --self-test`
and `bench-ratchet.py check` on every committed `bench.json`: the medians and the verdict must
recompute from the runs, `bench.md` must be the rendering of `bench.json` byte for byte, the
directory must name the rev under test, and the verdict must pass. It also refuses a run listed
twice or two runs with the same file sha256, a binary or harness sha256 that is not 64 hex, head runs
under a null head, a method other than 300 tx/s for 60 s at 64 and 256 signers unless `method.deviation`
says why, and a baseline under any rev but 68434069de70 (every later rev needs a compare record).
Limit: the raw run files are not committed, so `check` cannot re-parse them; their sha256 is recorded.

### Limits

- citrate-bench prints no percentiles and no JSON yet; the ratchet parses its summary (chain request
  CR-4 adds `--json`).
- A devnet's offered rate is the limit, so a record is a regression floor for this host and
  method, not a capacity claim.
- A copy of each record is offered to the chain lane for `citrate-chain/benchmarks/` (their commit).
