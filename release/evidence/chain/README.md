---
created: 2026-11-28
branch: feat/v60-lq-wp06-source-fingerprint
author: Larry Klosowski
status: active
---

# Chain evidence per citrate-chain rev

One directory per citrate-chain rev Core ships or considers, named by its first 12 hex characters
(planset 2026-11-07-v060, `lanes/LQ_NON_REGRESSION_GUARD.md` section 3.1, layout frozen):

| File | Written by | What it proves |
|---|---|---|
| `source-fingerprint.json` | LQ-WP06, `scripts/ci/lq/consensus-source-fingerprint.py` | which consensus source (class A) and node source (class A plus B) the rev is, independent of git_sha |
| `agreement-<arch>.json` | LQ-WP07, `lq / chain-agreement` | a node built from the rev agrees with r1007 block hashes to a stated height |
| `bench.md`, `bench.json` | LQ-WP08, the Rule 6 benchmark ratchet | throughput and latency against the base rev, within the thresholds |

Every file is a record of a run. A value is never typed in by hand; each JSON names the command
that recomputes it.

## Source fingerprint (LQ-WP06)

```
python3 -I scripts/ci/lq/consensus-source-fingerprint.py --chain <citrate-chain checkout> --rev <sha> [--base <sha>] [--require rules|node] [--json]
```

- `rules_fp`: sha256 over `citrate-rules-src-v1`, then `<mode> <blob> <path>` for every class A
  file of `release/chain-touch.json` (sorted by path bytes), then the rust-toolchain channel, then
  `lock_fp`.
- `node_fp`: the same over class A plus class B (`citrate-node-src-v1`).
- Class A includes `**/.cargo/config` and `**/.cargo/config.toml` (the chain root has
  `.cargo/config.toml`): Cargo configuration chooses build flags and dependency sources. Class A also holds `node/Cargo.toml`, `node/build.rs`, `rust-toolchain` and
  `scripts/genesis/` (class A code `include_str!`s the r1007 genesis inputs), and the `Cargo.toml` of
  every path package in the node's lock closure is hashed as class A even in a class B crate (its
  features pick consensus code; Cargo.lock does not record features). A closure path package with no
  manifest in the tree, or a `--chain` directory that is not the top of its own checkout, exits 1. A path
  with a newline is refused (the pre-image is one line per entry), and a checkout git cannot read
  exits 1, never the skip code 3.
- `included`: files that class A code reads at compile time (`include_str!`, `include_bytes!`,
  `include!`, a `#[path]` module, a symlink inside class A or standing where a class A directory
  would be), followed transitively and hashed as class A. Includes from a crate's `tests/`,
  `benches/` and `examples/` are not followed (not linked into the node). An include outside the
  checkout, an absolute path, a symlink out of the checkout, or an argument that is not a literal
  (other than `concat!(env!("CARGO_MANIFEST_DIR"), "...")`, and `OUT_DIR` when the crate's build.rs
  is class A) exits 1. `include_missing`: targets not in the tree (a build of that code would fail).
  Today `node/src/cold_resync.rs` (class A) includes `node/src/main.rs` in a test, which includes
  `node/config/testnet-beta.toml`, so both are hashed as rules; `core/genesis/genesis_model.rs`
  (a standalone reference file) names `assets/genesis_model.onnx`, which is not in the tree.
- `promoted`: directories of workspace crates in the node's Cargo.lock closure that are in neither
  class (today `core/security/`, `crates/citrate-commd-fold/`, `crates/citrate-commd-verify/`, which
  execution and wallet-core link). They are hashed as class A, so code the node links is never
  outside both fingerprints. They belong in class A of `release/chain-touch.json` (LQ-WP04 follow-up).
- `lock_fp`: sha256 over the Cargo.lock packages reachable from `citrate-node`. Cargo.lock is
  represented only by this value, so a lockfile move outside the node's closure changes nothing.
- git_sha is not an input: identical trees give identical values. The binary's compiled-in
  inputs are still checked by `scripts/ci/consensus-fingerprint.py` (the git_sha recompute).
- Requested of L0 (seam, `scripts/component-pins.mjs` is L0's file): read class A for
  `NODE_CONSENSUS_PATHS` (the build-sidecar guard) and refuse a node target rev whose `rules_fp`
  differs from the base's when the sibling chain checkout has both revs (exit 3 = rev not there).

Recorded 2026-11-28, recomputed after the review rounds widened class A, and again on 2026-11-29 when the include lint brought `node/src/main.rs` and `node/config/testnet-beta.toml` into the rules (rules_fp `0x6762ef82...`, still equal on all three revs; node_fp unchanged) (Cargo configuration, node manifest and build script, genesis inputs, linked crate manifests) (base: the network cut's `chainRev` 68434069):

| Rev | Tree | rules_fp | node_fp vs 68434069 |
|---|---|---|---|
| 68434069de70 | c7089dd0 | `0x36f3f779...b728faf` | (base) |
| 72c8e029b958 | dd550759 | equal | differs: `core/storage/src/db/rocks_db.rs`, `core/storage/src/fd_limit.rs` (class B) |
| 98c513ec47d8 | dd550759 | equal | same as 72c8e029 (identical tree) |
