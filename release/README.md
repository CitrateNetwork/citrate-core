---
created: 2026-10-01
branch: hup/n3-release-gates (updated on hup/n6-size-licence and hup/n7-size-licence-release-prep, 2026-10-04; feat/v60-l0-wp21h-lq-wp16-macos-budget, 2026-11-30)
author: Larry Klosowski + Claude Opus 5.5
status: active
---

# Release gates: installer size budget

Work package **HUP-S11.0** (planset `.agentile/planset/2026-09-30-hermes-upskill/`, 05 row S11.0,
gate `g5-size`: "Core installer within the size budget on every OS").

## What is checked

`scripts/size-budget.mjs` reads a Tauri bundle dir (default `target/release/bundle`) and compares
what it finds with [`budgets.json`](budgets.json):

| Row kind | Id | Measured from |
|---|---|---|
| Installer / updater | `<os>-<arch>/dmg`, `app.tar.gz`, `appimage`, `appimage.tar.gz`, `deb`, `rpm`, `msi`, `nsis` | the file in `dmg/`, `macos/`, `appimage/`, `deb/`, `rpm/`, `msi/`, `nsis/` |
| Binary in the app | `<os>-<arch>/bin/<name>` | `Contents/MacOS/` (macOS), `usr/bin/` in the AppDir or deb payload (Linux) |
| Bundled resource | `<os>-<arch>/resources/<name>` | each top-level entry of `Contents/Resources/` (macOS) or `usr/lib/<product>/` (Linux): `llama`, `models`, `docs-corpus`, `capsules`, ... |
| Whole payload | `<os>-<arch>/app` | the `.app/Contents` or `usr/` tree |

Signatures (`.sig`) and build helpers (`bundle_dmg.sh`) are not artifacts. Symlinks count 0 bytes.
The `dup` column is the bytes held by byte-identical copies inside one component.

Exit codes: `0` within budget, `1` over budget (or a measured row with no budget under `--strict`),
`2` usage error, unreadable budgets file, no installer artifact in the bundle dir, or no artifact
name that carries the arch (pass `--arch`; the check does not guess, since an unknown arch would
match no budget row and pass). Same-size files are hashed in 8 MiB chunks to find duplicates, so a
bundled file over 2 GiB is measured like any other.

```sh
node scripts/size-budget.mjs                                  # target/release/bundle vs release/budgets.json
node scripts/size-budget.mjs --bundle-dir <dir> --arch x86_64 # another build; --arch when names carry none
node scripts/size-budget.mjs --markdown size.md --json size.json   # reports for a PR or release note
node scripts/size-budget.mjs --strict                         # also fail on unbudgeted rows
```

Windows installers are measured as artifacts only (the bundle dir has no unpacked payload).
Linux payload discovery (AppDir / deb `data/usr`) is covered by fixture tests; it has not yet run
against a real Linux build.

## Shipped 0.5.9 measurement and two raised rows (2026-11-30, LQ-WP16, pending owner sign-off)

Every `release.yml` dry run on the 0.6.0 line failed its macOS size gate (runs 46335598442 and
46339567053), so the dry-run DMG never reached acceptance. The cause is not new in 0.6.0: the
**shipped 0.5.9 app** was already over two rows. Measured from the feed's 0.5.9 darwin-aarch64
updater asset (`Citrate-Core.app.tar.gz`, 626,028,993 bytes, sha256 `2e326933...0cfbc2`), unpacked
on a build host and checked with `node scripts/size-budget.mjs --arch aarch64`. Every macOS row now
records its 0.5.9 size as `release059Bytes`.

| Id | Old budget | 0.5.9 shipped | 0.6.0 dry run 46339567053 | New budget | 0.6.0 use |
|---|---:|---:|---:|---:|---:|
| `macos-aarch64/bin/citrate` | 59,000,000 | 59,208,304 (100.4%) | 59.0 MB (rebuilt on the runner) | 66,000,000 | 89% |
| `macos-aarch64/bin/citrate-core` | 40,000,000 | 48,888,816 (122.2%) | 51.9 MB | 54,000,000 | 96% |
| `macos-aarch64/resources/_up_` | none (unbudgeted) | 83,798 | 83.8 kB | 1,000,000 | 8% |

Rule: the component rule of this file, measured + 10%, rounded up to the next MB, from the
**shipped** release (the larger and the real one). `baselineBytes` is unchanged on every row; the
change is recorded in each row's `raised` field. No other row moved. All other 0.6.0 dry-run rows
are within their budgets (largest: `resources/models` 90.8%, `bin/ipfs` 90.1%, `bin/mem-mcp` 90.0%).

Why the two rows grew: `bin/citrate-core` went from 38.8 MB (2026-10-04) to 48.9 MB in 0.5.9 (the
0.5.x features) and 51.9 MB on the 0.6.0 line, so 0.6.0 is at 96% of the new budget and the next
large feature on the app binary needs a reviewed raise again. `bin/citrate` is the pinned node; it
was 0.4% over in 0.5.9.

**Linux is gated from 0.6.0.** The four Linux rows are set from the shipped 0.5.9 packages (the
feed's `latest.json`, `downloads/updater/v0.5.9/`), + 5%, rounded up to the next 5 MB (the
artifact rule). `release059Sha256` records the measured bytes.

| Id | 0.5.9 shipped | sha256 | Budget |
|---|---:|---|---:|
| `linux-x86_64/appimage` | 716,204,536 | `c90a228d...` | 755,000,000 |
| `linux-x86_64/deb` | 648,739,340 | `9b0fc89f...` | 685,000,000 |
| `linux-aarch64/appimage` | 694,397,448 | `8d7e5bb3...` | 730,000,000 |
| `linux-aarch64/deb` | 630,852,828 | `b0927956...` | 665,000,000 |

`release.yml`'s Linux aarch64 job does not run `size-budget.mjs` yet (an L0 follow-up); x86_64
is built on the Linux host, so step 5 of `docs/RELEASE.md` checks it there.

Owner sign-off: these raises and new rows are a reviewed PR that keeps `baselineBytes` on every
existing row and needs the owner's OK (LQ-WP16 budget rule).

## 0.5.0-line measurement and re-set budgets (2026-10-04, pending owner sign-off)

A local bundle-lite build on Apple Silicon (`npx tauri build --config` the lite overlay with
`createUpdaterArtifacts: false`; Developer ID signed, not notarised) of core `hup/m2-core` @ 77e3bdf
plus this branch, with what 0.5.0 adds staged: the full knowledge corpus (digest `9709668…`, 99.7 MB
with BGE vectors), the 240 reviewed skills (8.7 MB), the M2 Hermes sidecar (runtime `hup/m2-runtime`
@ d10f0ee, release profile) and the licence texts (`resources/licenses`, 142 kB).

Against the 2026-10-01 budgets it **failed**: DMG 431.7 MB (104.0% of 415 MB), updater 435.1 MB
(113.0%), payload 852.4 MB (107.0%), `bin/hermes` 29.4 MB (122.7%), `bin/citrate-core` 35.9 MB
(123.6%). Those five rows (and the new `resources/licenses` row) were re-set from this build by the
same rules as before; the result is a strict PASS:

| Id | Measured | Budget | Use |
|---|---:|---:|---:|
| `macos-aarch64/dmg` | 431,684,435 | 455,000,000 | 94.9% |
| `macos-aarch64/app.tar.gz` | 435,081,567 | 460,000,000 | 94.6% |
| `macos-aarch64/app` | 852,410,676 | 938,000,000 | 90.9% |
| `macos-aarch64/bin/hermes` | 29,442,128 | 33,000,000 | 89.2% |
| `macos-aarch64/bin/citrate-core` | 35,851,840 | 40,000,000 | 89.6% |
| `macos-aarch64/resources/licenses` | 142,493 | 1,000,000 | 14.2% |

All other macOS rows stayed within their 2026-10-01 budgets. The bundle output was deleted after
measuring (disk).

Caveats, honestly:

- **Updater row is an estimate.** The build ran without the updater signing key, so the
  `app.tar.gz` row is `tar -czf` of the signed `.app` (gzip level 6, as Tauri uses), not Tauri's
  own artifact. Re-check it on the release build.
- **Four sidecars are the v0.4.2 builds** (`citrate`, `cluster-daemon`, `comms-member-daemon`,
  `node-agent`), and `mem-mcp` is the 2026-10-01 build with `import-corpus`, because the bundled
  sidecars have not been rebuilt from the merged mains yet (A45). Their rows may move when they are.
- **Linux and Windows** stay `null` until the DGX team measures the first builds.
- **Two savings found:** `strip -x` on the Hermes sidecar and the llama dylib triplication noted
  below. Both are now applied; see the re-measurement that follows.

Owner sign-off: accept these budgets, or ask for the savings first and keep the 0.4.2 budgets.

## Re-measured after the savings (2026-10-04, L14 release prep, pending owner sign-off)

Two changes, both in the release path:

- `scripts/prune-llama-runtime.mjs` keeps only llama-server's dependency closure in the staged
  llama runtime (walked with `otool -L` from `llama-server`; it refuses if a needed library is
  missing). It removed 25 files, 34,122,336 bytes: the unversioned and full-version copies of
  every dylib and seven llama.cpp tool libraries. The 11 Mach-O files it keeps are exactly the ones the
  runtime's own `llama-server.sha256` lists. The pruned runtime lists the Metal and BLAS devices
  and completes a prompt on CPU with the bundled Gemma model. release.yml runs it after
  extracting the runtime tarball.
- `scripts/build-hermes.sh` installs the sidecar with `strip -x`: 30,072,976 to 25,956,680 bytes
  for runtime `hup/n6-everyday-monitor` @ 45fceda; the stripped binary starts normally.

A bundle-lite build of this branch (same method as above: lite overlay, `createUpdaterArtifacts:
false`, Developer ID signed, not notarised; the updater row again a `tar -czf` estimate) with the
same staged corpus, skills, sidecars (`mem-mcp` the 2026-10-01 `import-corpus` build) and the new
third-party notices, measured with `node scripts/size-budget.mjs --bundle-dir <copy> --arch aarch64`:
PASS, 0 over budget.

| Id | Before (2026-10-04) | After | Budget | Use |
|---|---:|---:|---:|---:|
| `macos-aarch64/dmg` | 431,684,435 | 420,878,903 | 455,000,000 | 92.5% |
| `macos-aarch64/app.tar.gz` | 435,081,567 | 424,350,415 | 460,000,000 | 92.3% |
| `macos-aarch64/app` | 852,410,676 | 818,552,274 | 938,000,000 | 87.3% |
| `macos-aarch64/resources/llama` | 59,637,533 | 25,515,197 | 66,000,000 | 38.7% |
| `macos-aarch64/bin/hermes` | 29,442,128 | 25,974,928 | 33,000,000 | 78.7% |
| `macos-aarch64/bin/citrate-core` | 35,851,840 | 38,834,896 | 40,000,000 | 97.1% |
| `macos-aarch64/resources/licenses` | 142,493 | 798,515 | 1,000,000 | 79.9% |

Recorded in `budgets.json` as `measuredBytes`; no `maxBytes` changed. Notes:

- The DMG and updater fall by about 10.8 MB, less than the 34 MB the payload loses, because the
  duplicate dylibs compressed well.
- `bin/citrate-core` grew 3 MB with the forward merge of main's 0.4.3 line and is at 97.1% of its
  budget; the next feature on the app binary may need that row raised (owner call).
- `resources/licenses` now carries `THIRD-PARTY-NOTICES.txt` (656,022 bytes; docs/RELEASE.md step 7).
- A new resource row, `resources/_up_` (83,798 bytes, the contract templates Tauri copies from
  `../templates`), has no budget; it reports as `unbudgeted` and only fails under `--strict`.
- The four v0.4.2 sidecars are still the old builds (A45), as before.

With these savings, a lower budget is now possible (for example DMG and updater 445 MB); the
recommended default stays the budgets above, approved as they are, CI gating on bundle-lite, and
Linux and Windows set to the first DGX measurement +5%, rounded up to 5 MB.

## Budgets (proposed 2026-10-01, superseded for the rows above)

`maxBytes: null` means measured and reported, not gated. A row with no entry is reported as
`unbudgeted` and only fails under `--strict`.

| Id | Baseline | Budget | Basis |
|---|---:|---:|---|
| `macos-aarch64/dmg` | 394,782,331 | 415,000,000 | shipped v0.4.2 release asset, about +5% |
| `macos-aarch64/app.tar.gz` | 366,205,330 | 385,000,000 | shipped v0.4.2 updater asset, about +5% |
| `linux-x86_64/appimage`, `deb` | none | null | no Linux release yet |
| `windows-x86_64/msi`, `nsis` | none | null | no Windows release yet |
| components (17 rows) | local v0.4.2 build | baseline +10%, next MB | `target/release/bundle`, built 2026-09-30 |

Run against the local v0.4.2 build on 2026-10-01 (Apple Silicon, `node scripts/size-budget.mjs`):
PASS, 0 over budget, 0 unbudgeted. DMG 362.9 MB (87.5% of budget), updater 363.7 MB (94.5%),
payload 724.5 MB, of which `resources/models` (the bundled BGE embedder) is 438.7 MB and
`resources/llama` is 59.6 MB.

The locally built DMG (362,917,500 bytes) is smaller than the shipped v0.4.2 DMG
(394,782,331 bytes), so the artifact budgets are set from the shipped assets, the larger of the two.

### Observation (acted on 2026-10-04, see "Re-measured after the savings")

`resources/llama` holds each llama.cpp dylib three times (`libggml.dylib`, `libggml.0.dylib`,
`libggml.0.23.0.dylib`, and so on), as regular files of the same size rather than symlinks. They
are not byte-identical (each copy is signed separately), so `dup` reports 0. If the loader only
needs one name per library, restoring the symlinks could save roughly two thirds of that 59.6 MB.
That needs a check of the install names before anyone changes the bundling.

## Where it runs

Locally, after a build, as step 5 of [`docs/RELEASE.md`](../docs/RELEASE.md) "Cutting a release".

In CI it is **manual only**: `.github/workflows/release.yml` has a `size_gate` dispatch input
(boolean, default `false`). A tag push never runs it. A manual run with `size_gate: true` runs
`node scripts/size-budget.mjs --bundle-dir target/aarch64-apple-darwin/release/bundle --arch aarch64`
into the job summary after the build and before the workflow artifact upload; an over-budget build
fails the job and uploads nothing. release.yml publishes nothing either way (no draft, no GitHub
release; docs/release/053-UPDATER.md decision 2). Pinned by `scripts/release-size-gate.test.mjs`.

Before anyone dispatches it: `release.yml` builds the **node** overlay
(`tauri.bundle-node.conf.json`), which also bundles the Gemma 4 E4B GGUF, while the shipped
releases and these budgets are the **lite** build made on the release Mac. A CI run with the gate on
would fail the DMG and payload rows until the owner chooses which flavour CI releases (owner call).

Tests: `scripts/size-budget.test.mjs` (fixture bundle dirs with exact byte sizes for macOS and
Linux layouts, budget validation, row statuses at the boundary, CLI exit codes, and the committed
`budgets.json` against the v0.4.2 and 2026-10-04 numbers) and `scripts/release-size-gate.test.mjs`
(the manual-only wiring in `release.yml`).
