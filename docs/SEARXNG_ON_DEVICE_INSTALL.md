---
created: 2026-12-18
branch: feat/064-search-autoinstall
author: Larry Klosowski + Claude Opus 5.5
status: implemented; runtime-proven on macOS arm64, Linux x86_64 and Linux aarch64; off and hidden on Windows until proven (lead decision 3, see "What is proven")
wp: WP-064 SEARCH-064
---

# Web search with no setup: SearXNG installed on the member's computer

Owner decision, 2026-12-18: web search must work for every member with no setup ("They shouldn't
have to set up the SearXNG... that should be set up for them prior"). Choice made: Citrate Core
installs SearXNG locally, from upstream sources, by URL and SHA-256, and runs it on loopback only
with the named engine list. This page is the design and the runbook. The code is
`components/src/searxng_local.rs` (the installer), `src-tauri/src/searxng_setup.rs` (when it runs,
retries, status) and `src-tauri/src/hermes_web.rs` (how Hermes is told). The Hermes side is
`agent-search` in citrate-agent-runtime.

## Default on

Web search is **on** for a member who never saved the Web search settings
(`HermesWebSettings::first_run()`); a saved choice, including off, is kept. No owner decision
forbids this, read as follows:

| Record | Says | Reading |
|---|---|---|
| D-13 (hermes-upskill planset) | "Bundled SearXNG + Jina Reader" | SearXNG is meant to be part of Core |
| D-21 | SearXNG as a signed, verified first-run component, with a CVE SLA | Met by pins compiled into the signed app (below), not by the component updater; see owner question 2 |
| US-5.2 AC2 | "No third-party search without opt-in" | The third-party services: Jina Reader and TypeSafe Jev stay opt-in. The local SearXNG is not a third-party service; it sends each query to the configured engines as a browser would |
| R-9 | third-party egress opt-in | Same reading as AC2 |

If the owner reads AC2 as covering the local SearXNG too, the smallest compliant default is: install
SearXNG in the background at first start (so it is ready), keep the switch off, and show "Web search
is ready: turn it on" in the Hermes chat the first time Hermes would have searched. That is one line
in `first_run()` and one notice; nothing else changes.

## Data sources

Every byte comes from the upstream project and is checked against a SHA-256 compiled into the
signed Citrate Core binary (`components/toolchain-bundle.json` and the locks, via `include_str!`).
Citrate hosts, builds and changes nothing.

| Part | Source URL | Pin |
|---|---|---|
| Python runtime, macOS arm64 | `https://github.com/astral-sh/python-build-standalone/releases/download/20260929/cpython-3.12.14%2B20260929-aarch64-apple-darwin-install_only_stripped.tar.gz` | sha256 `1bb3e53d231ee2c8881e8daf6426f4dd95bff0dda496af0f3af300357aa998d0`, 25,017,608 bytes |
| Python runtime, Linux x86_64 | `.../20260929/cpython-3.12.14%2B20260929-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz` | `ef605200f8174e87ecfc308e52a88127543f85dd5c940dc5e92cab244b98a003`, 34,277,962 |
| Python runtime, Linux aarch64 | `.../20260929/cpython-3.12.14%2B20260929-aarch64-unknown-linux-gnu-install_only_stripped.tar.gz` | `706111f834ae1557314f48b7293ddc72cc96e952aa75c5d31f56c2b7ddeac3d3`, 29,203,166 |
| Python runtime, Windows x86_64 | `.../20260929/cpython-3.12.14%2B20260929-x86_64-pc-windows-msvc-install_only_stripped.tar.gz` | `f38e68f4d612ade6dd50c894fc80b14c0be0c3b5201145d6fff5f20b9323204d`, 21,992,568 |
| SearXNG source, commit d48c4b5 (2026.10.4) | `https://api.github.com/repos/searxng/searxng/tarball/d48c4b555421e824342c51d68482dd0898e54d0f` | `681cb893d7f413a818e3e7f22976f243ae965198e20bac604d6ef97059fe975e`, 6,493,259 |
| Wheels (30 runtime + 3 build-only; Windows adds colorama) | `https://files.pythonhosted.org/packages/...` per wheel, from PyPI's JSON API | `components/locks/searxng-2026.10.4-<platform>-cp312.json`: URL, sha256, size per wheel |

The four runtime hashes were measured on build host 2 and each equals the line in upstream's
`SHA256SUMS` for release 20260929. The SearXNG archive hash is the one proven on 2026-10-04. A part
whose URL is not https, whose wheel URL is not under `https://files.pythonhosted.org/packages/` or
does not end in its file name, whose hash is not 64 hex, or whose size is outside 1 byte to 64 MiB
(wheels) is refused when the plan is built (`Plan::from_bundle`), before any download.

### Wheel locks: how each was made and verified

`scripts/searxng-wheel-lock.py` resolves `components/locks/searxng-constraints.txt` (the 33
name==version pins of the 2026-10-04 macOS lock) for each target with `uv pip compile
--python-platform`, downloads every wheel with `pip download --no-deps --only-binary=:all:
--platform <tag> --python-version 3.12`, and cross-checks each file's sha256 against the digest
PyPI publishes for it. All four were generated on Linux build host 2 on 2026-12-19:

| Platform | Wheel tag | Wheels | Bytes | Verified how |
|---|---|---|---|---|
| macos-arm64 | macosx_11_0_arm64 | 33 | 26,835,568 | PyPI digests; identical pins and hashes to the lock proven on a real Mac on 2026-10-04 |
| linux-x64 | manylinux_2_17_x86_64 | 33 | 34,758,277 | PyPI digests; installed and run on host 2 (shell smoke and the Rust live test) |
| linux-arm64 | manylinux_2_17_aarch64 | 33 | 33,905,483 | PyPI digests only; not run on an arm64 machine |
| windows-x64 | win_amd64 | 34 | 21,442,711 | PyPI digests only; not run on Windows |

The native wheels are cffi, curl_cffi (abi3), lxml, markupsafe, msgspec and pyyaml; the rest are
pure Python.

## Install flow (same on every platform)

1. **Plan.** From the compiled-in pins for this platform. macOS x86_64 is not a Citrate Core
   release target and has no lock: the status says "web search cannot be set up on this kind of
   computer yet".
2. **Download** each part over HTTPS into `searxng-local/.cache/<sha256>`, hashing and counting
   as it arrives (capped at the pinned size). A file whose size or hash differs is deleted and the
   attempt fails; a cached file whose hash matches is reused, so a retry after a dropped
   connection downloads only what is missing.
3. **Unpack** the runtime with the components crate's extractor (the same path and link rules as
   every component: no `..`, no absolute paths, links stay inside the tree).
4. **Install the wheels** offline: `python -I -m pip install --no-index --require-hashes
   --only-binary=:all: --find-links <cache> -r requirements.txt`, where the requirements name
   every wheel by version and `--hash=sha256:`. pip runs with a cleared environment
   (`PIP_CONFIG_FILE` set to the null device, no user site, no cache), so no index, config file
   or user package can take part.
5. **Install SearXNG** from the verified source archive: `pip install --no-index --no-deps
   --no-build-isolation`. No code runs from the network.
6. **Launcher.** `bin/searxng-run` (unix shell script) or `bin\searxng-run.cmd` (Windows, with
   `SystemRoot` written in) runs the bundled Python in isolated mode (`-I`) on SearXNG's
   `searx.webapp`.
7. **Licences.** `LICENSES/SearXNG-AGPL-3.0-or-later.txt` is copied from the source archive
   (the install refuses if it is not the AGPL) and `LICENSES/SOURCE.txt` names the commit and
   every upstream URL.
8. **Check.** SearXNG is started once on 127.0.0.1 with no engines and must answer `GET /healthz`
   within 90 s; then it is stopped.
9. **Commit.** The tree moves to `searxng-local/<pin12>/` and `current.json` is replaced
   atomically (write, fsync, rename). That is the only commit point: a failure at any earlier
   step leaves nothing half-installed, and the previous install (if any) keeps serving.

Hermes then starts SearXNG itself on first search, bound to 127.0.0.1 with only the named engines
(brave, duckduckgo, google cse, wikipedia, wikidata; `agent-search/README.md`), as before.

### Per platform

| | macOS arm64 | Linux x86_64 | Linux aarch64 | Windows x86_64 |
|---|---|---|---|---|
| Runtime archive | aarch64-apple-darwin | x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu | x86_64-pc-windows-msvc |
| Python in the tree | `python/bin/python3` | `python/bin/python3` | `python/bin/python3` | `python\python.exe` |
| Launcher | `bin/searxng-run` (sh) | same | same | `bin\searxng-run.cmd` |
| Wheels | macosx_11_0_arm64 | manylinux_2_17_x86_64 | manylinux_2_17_aarch64 | win_amd64 (+ colorama) |
| Needs | macOS 11 or later | glibc 2.17 or later | glibc 2.17 or later | Windows 10 or later |

## Where it installs

`<app data>/components/searxng-local/` (on macOS `~/Library/Application Support/<app id>/`, on
Linux `~/.local/share/<app id>/`, on Windows `%APPDATA%\<app id>\`), private to the member (0700 on
unix):

| Path | What |
|---|---|
| `current.json` | the installed pin (and the previous one) |
| `status.json` | what setup is doing now, for Settings and Hermes |
| `<pin12>/` | the installed tree (about 220 MB) |
| `.cache/<sha256>` | verified downloads, kept until an install commits |
| `.staging/` | the tree being built; removed at the start of every attempt |

## When it runs

- When Hermes starts with web search on (first start of a new install included), if no SearXNG
  is installed or the installed pin is older than the app's.
- When the member turns web search on in Settings.
- When the member presses **Retry** in Settings, Web search (`components_update` with
  `searxng`, routed to the setup).

One install runs at a time (single flight). A SearXNG path the member set, or a signed SearXNG
component from the updater, wins and nothing is installed.

## What the member sees

| Moment | Settings, Web search | Hermes, if asked to search |
|---|---|---|
| Downloading | "Setting up web search on this computer: downloading 30 of 75 MB from the upstream projects." | "Setting up web search on this computer, about a minute. Nothing was searched yet..." (and read_url still works) |
| Checking | "Setting up web search on this computer: starting it once to check it works." | same |
| Ready | "Ready. Hermes starts it on this computer (127.0.0.1 only) the first time it searches." | searches |
| Failed | one sentence, for example "Web search could not be set up yet: a download did not finish (no internet connection, or the server did not answer). Core tries again in a minute, or press Retry in Settings, Web search." and a Retry button | the same sentence, then "Nothing was searched." |
| Not enough disk | "...not enough free disk space (web search needs about 400 MB while it installs)..." | same |

The tool card in the Hermes chat no longer shows "unknown: start and end arrived together" for a
tool call that started and finished between two updates (such as the setting-up answer); it shows a
dash, with the reason as its tooltip.

## Retry and offline behaviour

Retries back off: 1 minute, 5 minutes, 15 minutes, then every hour, while Core runs; Retry in
Settings tries at once. Offline, the download fails with the plain sentence above and the next
retry continues from the verified files already in `.cache`. Once installed, SearXNG needs no
download again; searching needs the network only for the engines themselves, and offline a search
answers with no results.

## Disk and time

About 75 MB of downloads on Linux x86_64 (runtime 34 MB, wheels 35 MB, source 6.5 MB; 70 to 75 MB
elsewhere), about 220 MB installed, about 400 MB at the peak while the cache and the new tree both
exist. On host 2 the whole install took 25 s.

## How updates pin

The pin is a hash over every part's sha256 plus the launcher version. A new SearXNG commit, Python
release or wheel set is a new Citrate Core release: regenerate the locks with
`scripts/searxng-wheel-lock.py`, measure the runtime, update `components/toolchain-bundle.json` and
the locks, and the tests in `components/tests/searxng_local.rs` and `components/tests/bundle.rs`
check the result. On the next start with search on, the new pin installs beside the old one, which
keeps serving until the new tree commits and then stays as `previous`. Because the pins are in the
signed app, no component key ceremony is needed; the CVE response time for SearXNG is the Core
release cadence (owner question 2).

## What is proven

| Platform | Unit tests (pins, plan, download checks, commit, licence, launchers) | Runtime |
|---|---|---|
| Linux x86_64 | run, green, on build host 2 | **Proven** (also on ubuntu-24.04 in the workflow): shell smoke (33/33 wheels, healthz in 3 s, only the 5 engines, a real query returned 20 results, listening on 127.0.0.1 only) and the Rust live test `live_the_pinned_upstream_parts_install_and_answer_on_loopback` (installed and answered `/healthz` in 25 s) |
| macOS arm64 | run on Linux and on macos-15 | **Proven**: `searxng-on-device` on macos-15, 2026-12-19 (`LIVE OK platform=macos-arm64 pin=76b371135290e83f`) |
| Linux aarch64 | run on Linux and on ubuntu-24.04-arm | **Proven**: `searxng-on-device` on ubuntu-24.04-arm, 2026-12-19 (`LIVE OK platform=linux-arm64 pin=6dd07aa227f64295`) |
| Windows x86_64 | run on Linux and on windows-latest | **Failed**: on windows-latest, 2026-12-19, the offline pip install of the pinned packages failed. Per lead decision 3, Core does not set SearXNG up on Windows: web search is off for a new Windows member, the Settings switch is replaced by one sentence saying why, the Controls row is off and disabled, and a saved "on" reaches Hermes as off, so no broken web_search is offered. A SearXNG of the member's own (or a signed component) still works. The Windows pins stay in the bundle; making it pass is follow-up work |

## Decisions (lead, 2026-12-19)

1. AC2 reading: the local SearXNG is on by default; Jina and Jev stay opt-in (as built).
2. D-21: pins compiled into the signed app count as signed; the CVE response time for SearXNG is
   the Core release cadence (as built).
3. Windows ships web search only if the `searxng-on-device` workflow passes there; otherwise web
   search is hidden on Windows until proven. The first run failed, so it is hidden
   (`searxng_setup::on_device_available`, `hermes_web::search_hidden`).
