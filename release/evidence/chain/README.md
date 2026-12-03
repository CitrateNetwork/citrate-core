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
| `windows-smoke.json` | the Windows smoke of `release-windows.yml` for this rev (LQ-WP21 addition to the layout) | `{rev, genesisHash, run}`: the Windows node built from this rev saw the r1007 genesis; `run` is the Actions run. `agreement-macos-aarch64.json` is the macOS hosted leg of `agreement-<arch>.json` (LQ-WP07 part 2) |
| `bench.md`, `bench.json`, `runs/` | LQ-WP08, the Rule 6 benchmark ratchet | throughput and latency against the base rev, within the thresholds; `runs/` is the raw citrate-bench output plus the host's `progress.txt`, `sha256.txt`, `toolchain.txt`, `host_spec.txt` and `DONE`, which `bench-ratchet.py check` re-hashes and re-parses into the record (session, arm, signers and round from each key-file path; fresh signer addresses and sample transactions unique across records) |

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
- `included`: files that class A code reads at compile time, hashed as class A and followed
  transitively. That covers `include_str!`, `include_bytes!` and `include!` with any delimiter, a
  `#[path]` or `cfg_attr(..., path = ...)` module (inline `mod` blocks included), a plain `mod x;`,
  and a symlink inside class A or standing where a class A directory would be. Symlinks are followed
  before `..` is applied.
  - Not followed: a `#[cfg(test)]` module (`mod name { ... }` or `mod name;`) at item level; a
    cfg(test) on any other item, field or variant, or inside a macro call's arguments (a macro can
    strip it), skips nothing, and nothing is skipped at all when any Rust file in the tree names
    `rustc-cfg` (a build script, whatever its name) or any Cargo configuration mentions `--cfg` or
    `rustflags` (none does on these revs), a crate's root `tests/`, `benches/` and
    `examples/` (unless a target or the build script in its parsed Cargo.toml points there), and
    `.rs` files in no package.
  - Refused (exit 1): a target outside the checkout, missing, differing only in letter case, or in a
    submodule; an absolute path or absolute symlink; an argument that is not a literal (other than
    `concat!(env!("CARGO_MANIFEST_DIR"), "...")`, resolved from the compiling crate, and `OUT_DIR`
    when the crate's build script, `package.build` or build.rs, is class A). In any crate the node
    links (class B too): an include macro re-exported or wrapped in a `macro_rules` body (see below).
  - Not seen (documented limits):
    - Build scripts are arbitrary programs: what one reads or emits at build time, including a
      `rustc-cfg` line assembled so its text never appears (class A holds `node/build.rs` and the
      build scripts of class A crates, so adding or changing one is visible in review).
    - Proc macros in general, including identifier builders like `paste`.
    - File reads inside `macro_rules` macros of registry crates (Cargo.lock pins their versions and
      checksums, not the files a macro names).
    - Environment rustflags (`RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`), owned by the binary recompute.
  - Refused: a Cargo configuration that sets `rustc`, `rustc-wrapper`, `rustc-workspace-wrapper`,
    `linker` or `runner` (a program Cargo runs during the build is not hashed; the chain sets none).
  - In every crate the node links, a `macro_rules` body may not contain an include macro, call a
    metavariable as a macro (`$m!`, `$($m)::+!`), contain any `mod`, or carry a path attribute:
    rustc resolves those where the macro is invoked. Token rules back this up, since macro_rules
    cannot build a name from pieces: an `include*` name outside an `include*!(literal)` call, a
    `mod` that is not `mod name;` or `mod name {`, and `path = "..."` outside an attribute are
    refused, and so is `paste`, in code or as a dependency of a linked or class A crate (or the workspace root) under any name
    (it builds identifiers from pieces; no workspace crate uses it, registry crates in the lock do).
    Proc macros and environment rustflags are among the limits listed above.
  - On 68434069, 72c8e029 and 98c513ec nothing is included beyond class A.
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

Recorded 2026-11-28, recomputed after the review rounds widened class A (the 2026-11-29 include lint adds nothing on these revs; the records gain an empty `included` list) (Cargo configuration, node manifest and build script, genesis inputs, linked crate manifests) (base: the network cut's `chainRev` 68434069):

| Rev | Tree | rules_fp | node_fp vs 68434069 |
|---|---|---|---|
| 68434069de70 | c7089dd0 | `0x36f3f779...b728faf` | (base) |
| 72c8e029b958 | dd550759 | equal | differs: `core/storage/src/db/rocks_db.rs`, `core/storage/src/fd_limit.rs` (class B) |
| 98c513ec47d8 | dd550759 | equal | same as 72c8e029 (identical tree) |

## What a Rule 6 record proves

`bench-ratchet.py check` ties every number in `bench.json` to the raw output in `runs/`. It also
refuses a run reused under another rev or arm, any number edited without its raw line, and any
method other than Rule 6's. But `runs/` is text the operator copies back from the host: a record is
evidence of an honest run on `citrate-core-linux-build-2`. It does not prove a run against an
operator who rewrites the raw output consistently, fresh signer addresses included. Closing that
needs the host to sign each run's manifest with a key that never leaves it, which is open for the
owner.

## Contract source citation (LQ-WP11)

`contracts-source.json` is not a per-rev directory: it names the citrate-chain commits the contract
files Core ships came from (`release/chain-touch.json` `contract_evidence`). A PR that changes
`src-tauri/addresses/40204.json`, `src-tauri/addresses/40204.canonical.json`,
`src-tauri/abis/40204.system-abis.json`, `src-tauri/abis/signatures.json` or the network cut's
`addressBookSha256` changes this file in the same PR (policy 5 of `scripts/ci/lq/chain-touch.mjs`, check `lq / chain-touch`).

| Section | `chain_commit` | `ref` | What the check recomputes |
|---|---|---|---|
| `book` | the chain commit of `contracts/addresses/40204.json` | `v060-contracts-freeze` (the V60-GEN freeze tag must peel to the commit) or `r1007-book` (in `contract_evidence.r1007_commits.book`) | sha256 of the chain book at that commit = `release/network-cut.json` `addressBookSha256` = sha256 of `40204.canonical.json` |
| `abis` | the chain commit the system ABIs were compiled at | `v060-contracts-freeze`, or `r1007-book` (in `contract_evidence.r1007_commits.abis`) | the `chainRev` of `40204.system-abis.json` and of `signatures.json` is exactly the full 40-hex commit (an abbreviated or prefix rev fails); ABI contents that change at the same commit as the base's fail (a hand edit) |

Recorded 2026-11-28: `book` 02aa3f89 (citrate-chain #466, the r1007 root book, sha256
`1b908e56...ca96`), `abis` a53bac64 (tag `r1007-genesis`). The chain book is read from the public
chain repo at the commit (raw file, no token) and the tag with `git ls-remote`; anything that cannot
be read fails closed. Deleting a contract file fails. Known limit: the check does not recompile the
ABIs, so it trusts the generator's recorded `chainRev` once that rev moves to a cited commit.

The ABI files committed before this rule carry the short rev `a53bac64`. The ABIs are judged when a
PR changes an ABI file or the citation's `abis` section (a book-only update leaves them as they are);
such a PR regenerates them with `scripts/gen-system-abis.mjs --chain-rev <full commit>`; when
only the rev (and the generated comment that repeats it) changes, the check accepts it as the same
commit. The embedded `src-tauri/addresses/40204.json` is bound to the canonical copy by the `ci`
job's `network profile` step (`scripts/check-network-profile.sh --release` regenerates it from
`40204.canonical.json` and fails on any difference); both scripts are class C.

## One node rev on every OS (LQ-WP21)

```
node scripts/ci/lq/reconverge.mjs pins --components release/components.json --package package.json
node scripts/ci/lq/reconverge.mjs evidence --dir release/evidence/chain --head <node rev> --base <cut rev>
```

- `pins`: every `source.target_revs` entry is TRACKED before 0.6.0 and fails from 0.6.0 (pre-releases
  included). `scripts/ci/lq/reconverge.test.mjs` runs it on the committed files, so the version bump
  turns CI red while a per-target rev is left.
- `evidence`: the head rev's dir must hold `source-fingerprint.json` (rules fingerprint equal to the
  cut's, taken against that cut), `agreement-x86_64.json`, `agreement-aarch64.json`,
  `agreement-macos-aarch64.json`, `windows-smoke.json` and a passing `bench.json` (cut vs head). Each
  missing or wrong record is named.
- State on 2026-11-30 for 72c8e029 (tree-identical to the Windows 98c513ec) vs the cut 68434069:
  source fingerprint and bench present and passing; the three agreement legs and the Windows smoke
  are missing.
