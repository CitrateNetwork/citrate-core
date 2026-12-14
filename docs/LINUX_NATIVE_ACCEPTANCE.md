---
created: 2026-10-22
branch: ci/k1l-linux-native-acceptance
author: Larry Klosowski + Claude Opus 5.5 (DGX lane)
status: active
wp: K1-L (SCL-S14.6)
---

# Packaged Linux acceptance (SCL-S14.6)

`scripts/ci/linux-native-acceptance.sh` runs the **packaged** Linux build of Citrate Core, the
published `.deb` and AppImage, through the S14.6 scenarios on a real Linux machine, and fails if
any Citrate-started process or listening socket is left behind. The plan, the criteria and what
is not covered are in
[`.agentile/sprints/active/sprint-scl-s14-native/S14.6_LINUX_PLAN.md`](../.agentile/sprints/active/sprint-scl-s14-native/S14.6_LINUX_PLAN.md);
the recorded runs are in `EVIDENCE.md` next to it.

The supervisor fault suite (unit level, no packaged app) is the separate K1-F lane:
[`LIFECYCLE_FAULTS_LINUX.md`](LIFECYCLE_FAULTS_LINUX.md). Both lanes share the stray-process
scan in `scripts/ci/lib/pidns.sh`.

## Why this does not endanger a desktop session

Starting Citrate Core in the DGX's desktop session has ended that session before (core#318: every
`systemd --user` unit was killed shortly after the app exited). The harness never starts the app
in the caller's session. It re-runs itself as PID 1 of new user, PID, mount, network, IPC and UTS
namespaces (`unshare --user --map-root-user --pid --fork --mount-proc --net --ipc --uts setsid`,
the same entry as K1-F plus `--net --ipc --uts`), and then, inside them:

| What the app could otherwise reach | How it is cut off |
|---|---|
| Host processes (signals) | PID namespace; PID 1 is the harness and leads its own session and group, so `kill(-1)` and `kill(0)` stay inside |
| The systemd user manager and the session bus | `/run` is a private tmpfs (no `/run/user/<uid>`, no system bus socket); the network namespace makes the host's abstract sockets (`@…/bus/systemd/bus-api-user`, `@/tmp/.X11-unix/X1`, …) unreachable; the app gets its own `dbus-daemon` and `gnome-keyring-daemon` |
| cgroup kills | `/sys/fs/cgroup` is a private tmpfs |
| The desktop's X server and GPU | `/tmp` is private, the abstract X socket is unreachable, `/dev` is a minimal tmpfs (null, zero, full, random, urandom, tty, own devpts; no `/dev/dri`, no `/dev/nvidia*`); the app draws on a private `Xvfb :77` |
| Your files | Every mount inherited from the host is read-only inside (one recursive `mount_setattr`, other mount flags unchanged; only the namespace's own `/proc` stays writable), so files you own anywhere, such as data directories under `/opt` or `/var/lib`, cannot be changed; `/home`, `/root`, `/tmp`, `/var/tmp`, `/dev/shm` are private tmpfs; the run directory is the only writable host directory, and its staged packages (possibly hard links to your downloads) and the harness copy are read-only binds; HOME and every XDG dir point into the run directory; the harness moves into the run directory before anything runs, so no working directory still points at a mounted-over directory |
| Undoing any of the above | Everything started after the seal (the app, the package's install scripts, the AppImage extraction, Xvfb, the bus, the keyring and the harness's X and bus clients) runs in one nested user and mount namespace made from the finished seal, where every inherited mount is locked (its read-only flag cannot be cleared and the mounts over hidden directories cannot be removed), and `setpriv` drops every capability and sets `no_new_privs` before exec. Such a process has no capability in the seal's namespace, so it can neither change those mounts nor enter that namespace |
| The network (and production RPC) | Loopback only |

Before the first launch the harness checks each of these and records it in `summary.txt`
("probe ok: …"). The abstract-socket check has a positive control (a socket made inside must be
reachable), the stray-process scan and the listening-socket scan each have a negative control (a
leaked `sleep` and a new listener must be seen). Two probes cover paths that are not absolute:
no process may hold a working directory, root or open directory that the seal mounted over, and
from the working directory no `.`, `../` chain, `./src`-style child or symlink (to the checkout,
the caller's working directory, HOME, `/proc/1/cwd`, `/proc/self/cwd`, or any symlink in the run
directory) may resolve to the caller's checkout, working directory or HOME, compared by
device and inode recorded before entry. Their negative controls use handles taken before the
seal (on the host `/tmp` and on the checkout), which both scans must flag. A checkout outside
the hidden directories (for example under `/opt`) stays reachable, so that probe fails and the
harness refuses to run. Three probes cover writes: every inherited mount must be read-only; no
path the caller can write outside the namespace (their own and world-writable files and
directories, found per real filesystem to depth 3 before entry, plus the checkout, working
directory, HOME and package sources) may be writable inside, checked with `access(W_OK)` and, for
files, an open for appending that writes nothing; and the staged packages and the harness copy
must be read-only. Their negative control is a directory and a file in the run directory, which
the scan must flag as writable. One more probe starts a fixture
(`scripts/ci/linux-native-acceptance/unseal-attempt.sh`) through the same launcher as the app and
has it try to undo the seal with mount operations only: remount `/` and the harness copy
read-write (plain and bind), clear the read-only flag with `mount_setattr`, unmount `/home` (plain
and lazy) and the harness bind, and enter PID 1's mount namespace. Every attempt must be refused,
and the fixture must report no effective capability, `no_new_privs` set, and a user and mount
namespace other than PID 1's; the seal probes are then run again. **If any probe fails, the app is not started** and the run exits 2.

Mounts are made in the run's private mount namespace and never propagate to the host. When the
run's PID 1 exits, the kernel ends every process left in the namespace, so nothing outlives a run
even if the harness itself is killed.

## Running it on the DGX (aarch64)

```sh
# packages: "to" = 0.5.9 from the CDN (downloads/updater/v0.5.9/, the files members run; never on a
# GitHub release), verified with minisign against the updater key tauri.conf.json pins and the
# signatures committed in linux-native-acceptance/sigs/v0.5.9/; "from" = 0.4.1 from its GitHub
# release. All sha256-checked against pins.txt (GH_TOKEN set; minisign installed).
scripts/ci/linux-native-acceptance.sh --fetch aarch64 --cache "$PWD/target/k1l-cache" --fetch-only
scripts/ci/linux-native-acceptance.sh --fetch aarch64 --cache "$PWD/target/k1l-cache" \
  --work "$PWD/target/k1l-work" --log-dir "$PWD/target/k1l-logs"
```

or with local builds: `--deb NEW.deb --deb-from OLD.deb --appimage NEW.AppImage --appimage-from OLD.AppImage`
(any subset; at least one of `--deb` / `--appimage`). First run the harness's own check:

```sh
scripts/ci/linux-native-acceptance.sh --self-test
```

It packages a stand-in app (`scripts/ci/linux-native-acceptance/fake-app.sh`, copies of `sleep`
as sidecars) as two real `.deb` versions in five modes and requires: the good mode passes;
"leaks a sidecar on quit" fails `quit` only; "does not restart a killed sidecar" fails `restart`
only; "does not stop an earlier run's orphans" fails `reap` only; "runs two instances of the
restart target and restarts neither" fails `restart` only (an instance that was already running
before the kill does not count as the restart).

Before the five modes, the self-test runs a structural check,
`scripts/ci/linux-native-acceptance/confine-check.py`: every process the harness starts after
the seal (the app, an AppImage or its extraction, install scripts, the display, bus, keyring,
the update-e2e feed server, and every X, bus or Python helper) must be started through the
`CONFINE` prefix. It flags any program run by path or variable; any interpreter, session
program or command that runs other code (`command`, `builtin`, `eval`, `xargs`, `coproc`,
`source`/`.`, `trap`, `time`, `stdbuf`, `perl`, `busybox`, `find -exec`); backticks; `dpkg` with
an install action; `--appimage-extract`; and anything started in the background with `&`,
unless the command starts with `"${CONFINE[@]}"`. The seal itself and the isolation probes are
exempt (they check the seal from PID 1's view, before anything launches), but package code
started from a probe is still flagged, and so is any change to `CONFINE` after its definition.
Its controls remove each `CONFINE` prefix in turn and require that copy to be flagged, and run
a set of synthetic snippets, each of which must be flagged (or, for a few, must not be).

A run takes about 10 minutes per package kind. `K1L_KEEP=1` keeps the run directory (the app's
HOME, logs, the installed tree) for inspection; otherwise only `logs/` is kept.

Requirements: util-linux `unshare`, `nsenter`, `setpriv`, `dpkg`, `Xvfb`, `dbus-daemon`, `python3`, `iproute2`
(`ss`, `ip`), and the package's runtime libraries (`libwebkit2gtk-4.1-0`, `libgtk-3-0`).
`gnome-keyring-daemon` is used when present.

## What it does per package kind

1. `update`: install the old package (`dpkg -i` into a private root for the `.deb`; the AppImage
   file is put in place), launch, quit, install the new package over it with the same HOME,
   relaunch, and check that every running sidecar is byte-identical to the new package's binary.
2. `launch`: the required sidecars (`K1L_REQUIRED`, default `citrate`) run under the app within
   `K1L_LAUNCH_TIMEOUT`; the sidecars the app starts by itself and its window are recorded.
3. `restart`: SIGKILL the node sidecar; a new process of the same binary must appear under the app.
4. `quit`: send `WM_DELETE_WINDOW` to the app's windows (what a window manager's close button
   sends; `scripts/ci/linux-native-acceptance/x11_windows.py`), then require the app to exit and,
   within `K1L_QUIT_TIMEOUT`, no process other than the session's own services and no listening
   TCP, UDP or unix socket of the app's to be left.
5. `reap`: launch, SIGKILL the app process only, record which sidecars survive it, relaunch, and
   require every survivor to be gone within `K1L_QUIT_TIMEOUT`; then quit cleanly again.
6. `final`: after the session services are stopped, nothing may be left in the namespace.

The session's own services are Xvfb, the private bus and keyring, and anything the bus starts on
the app's request (portal, gvfs, at-spi, dconf). The bus runs as a child subreaper so those stay
its descendants; they are listed in the summary as "session services … (not counted)". On a
desktop they belong to the login session, not to Citrate.

7. `update-e2e` (only with `--update-e2e DIR`, RC52 G8): the app's own updater on a test
   AppImage that pins a throwaway key: it installs a signed newer build from a loopback feed and
   restarts into it, and refuses an altered signature, another key, an altered artifact and a feed
   that is not newer. How the inputs are built, the cases and the checklist mapping:
   [UPDATER_E2E.md](UPDATER_E2E.md).

8. `acp` (only with `--acp`; finding F-26, inventory row A-03): one real ACP turn with each bundled
   agent, and one approval card nobody answers, in the installed `.deb`. See
   [Packaged ACP acceptance](#packaged-acp-acceptance).

## Packaged ACP acceptance

`--acp` adds the `acp` scenario for the `.deb` under test (`K1L_ACP_ONLY=1` runs it alone). It
proves the path a member's chat takes when they pick goose or Codex as the harness, in the
packaged app, with no network, model file or GPU:

```text
the app's own page  ->  agent_session_* commands  ->  Core's ACP host  ->  the bundled agent
(goose-acp, or codex-acp on agent-node)  ->  Core's model proxy, the session's local route  ->
the local model server Core's supervisor started (here: the stand-in)
```

Nothing is added to the app for this, and nothing test-only is compiled into it:

- **The driver.** `WebKitWebDriver` (package `webkit2gtk-driver`) starts the installed app. The
  platform webview offers automation to any Tauri app started with `TAURI_WEBVIEW_AUTOMATION=true`
  in its environment. `linux-native-acceptance/acp-drive.py` then calls, from the app's page, the
  commands the chat calls (`src/agent/acpProvider.ts`): `model_serve_start`, `agent_runtimes_list`,
  `agent_session_new`, `agent_session_prompt`, `agent_session_events`, `agent_session_cancel`,
  `agent_session_close` and `acp_permission_cards`. It never calls `acp_permission_decide`.
- **The model.** `linux-native-acceptance/acp-model-stub.py` stands in for the local model server.
  The harness names it to the app through the app's existing developer override
  `CITRATE_LLAMA_SERVER_BIN`, so Core's supervisor starts it with the real server's arguments and
  environment. Like the real server it answers `/health` without a key and refuses a chat call
  that does not carry the server's key (`LLAMA_API_KEY`) with a 401. Its answer is a fixed text,
  or, for the card leg, one call of the agent's shell tool. It logs each call (path, model, key
  presented or not; never the key, never message text).
- **The HOME** is new. The only seeded state is a placeholder file under the default local model's
  name with its `verified` status file, so the app agrees to start its local model server. The
  stand-in never reads it.

What is judged, per agent in `K1L_ACP_AGENTS` (default `goose codex`):

1. the harness picker lists the agent as runnable;
2. the session opens on the local route;
3. the prompt ends with stop reason `end_turn`;
4. the event log holds agent message chunks with the stand-in's fixed text;
5. the stand-in's own log shows the call arrived for the session's model with the server's key;
6. the agent's process runs from a file of the installed package;
7. the session closes, and is unknown afterwards.

And for `K1L_ACP_PERMISSION_AGENT` (default `goose`), the approval card:

1. a turn whose model answer is a shell call produces a `permission` event with verdict `pending`
   and a card id, and `acp_permission_cards` lists that card;
2. nobody answers for `K1L_ACP_NO_ANSWER_SECS` (default 20; the card itself stays open 15
   minutes): the turn is still waiting, no `permission` event says `allow`, and the file the shell
   call would create does not exist;
3. Stop (`agent_session_cancel`) ends the turn as `cancelled`; after the close the card is gone
   and the file still does not exist.

Then the app is quit as in the other legs (window close), and no process or listener may be left.

The record is `logs/acp-deb/acp-record.json` (every command's answer and the event logs) and
`logs/acp-deb-model-calls.jsonl` (the stand-in's calls).

`--self-test` also runs both helpers' own self-tests: the stand-in against its contract (17
checks), and the drive's judgement against a scripted app that is right once and wrong in 18
named ways (each must produce its FAIL line).

### Status on the live release (2026-12-14, Citrate Core 0.6.1)

Against the published 0.6.1 x86_64 `.deb` (sha256 `f1565dc6...`) the harness drives the packaged
app end to end, both agents start from the package and their sessions open and close, and the app
quits clean. The run is **red** (14 PASS, 7 FAIL on build host 3), for two reasons in the app, not
in the harness:

- **goose:** the turn ends with "Authentication required". The call on the session's local route
  reaches the local model server without that server's key and is answered 401.
- **Codex:** the turn ends with the agent reporting a 404. Codex speaks the Responses wire; the
  local route serves chat completions only.

So in 0.6.1 neither agent completes a turn on the local model.

### Status with the 0.6.2 route change (2026-12-14, not released)

The change that makes Core's local route present its own server's key and answer the Responses
wire ([ACP_HOST.md](ACP_HOST.md), "The model route of a session") was judged the same way before
any release carries it: `linux-native-acceptance/swap-app-binary.sh` wrote a copy of the 0.6.1
x86_64 `.deb` whose app executable is a build of that change (every sidecar and agent the
release's own bytes), and `--acp` ran on the copy twice on build host 3. Both runs were **green**:
28 PASS, 0 FAIL each. goose's turn and Codex's turn end `end_turn` with the stand-in's text, the
stand-in records their calls on `/v1/chat/completions` with the key accepted, and the unanswered
card leg holds. The committed stand-in keeps its key check, as the real server does.

What that does not show: a release build (the package was assembled by hand from a release and a
branch build, x86_64 only), and a turn against a real local model. No workflow job runs `acp` yet
(see CI below); once a release carries the change it should run on every change and on each
release build.

To repeat it on a Linux host:

```
npm ci && node_modules/.bin/tauri build --no-bundle -- --locked
scripts/ci/linux-native-acceptance/swap-app-binary.sh to.deb target/release/citrate-core test.deb
K1L_ACP_ONLY=1 scripts/ci/linux-native-acceptance.sh --deb test.deb --acp
```

Run the harness as an ordinary user, from a checkout under that user's home. On build host 3
(Ubuntu 24.04) a run as root, and a run from a checkout under `/opt`, each stopped at the
isolation probes before the app was launched: root can write host paths the seal leaves in place,
and a checkout outside `/home`, `/root` and the temporary directories stays reachable inside.

Not covered by `acp`: the AppImage and macOS (the driver is WebKitGTK's), the cloud route (it
needs a member's vendor key and the vendor's host), a session with a worktree, Hermes over ACP
(refused in this build), and the approval card as the member sees it drawn in the chat.

## Limits

- **AppImage runs extracted.** Inside an unprivileged user namespace the setuid `fusermount`
  cannot mount the AppImage, so the AppImage runs with `APPIMAGE_EXTRACT_AND_RUN=1`. The FUSE
  mount path a member gets by default is not exercised here.
- **No sign-in.** The app stops at "Sign in" (interactive OIDC). Only what starts without a
  signed-in member is covered: the node, IPFS and the memory daemon. Hermes, llama-server
  (needs a downloaded model) and the comms/cluster daemons are not started. (The `acp` scenario
  starts a stand-in for llama-server and the bundled agents; it does not sign in either.)
- **Offline.** Loopback only, so the node never peers or syncs.
- **Root inside the namespace, without capabilities.** The app runs as root of the nested namespace
  (your uid outside) with no capability and `no_new_privs` set.

## CI

`.github/workflows/linux-native-acceptance.yml` runs the self-test on `ubuntu-24.04`, then the
packaged scenarios on `ubuntu-24.04` (x86_64) and `ubuntu-24.04-arm` (aarch64), fetching the
packages pinned in `scripts/ci/linux-native-acceptance/pins.txt`. A pin is a GitHub release asset
(its digest checked before the download) or, for a release that is on the CDN only (0.5.9), the
file under `downloads/updater/v<ver>/` whose release updater signature is committed in
`linux-native-acceptance/sigs/v<ver>/`; those bytes must verify against the updater key in
`src-tauri/tauri.conf.json`. `--check-pins` also refuses a "to" pin that is not the release the
live updater feed serves, so the pinned jobs test what members run. The `update-e2e` job builds its own two
test AppImages first ([UPDATER_E2E.md](UPDATER_E2E.md)). As with K1-F, the job lifts
`kernel.apparmor_restrict_unprivileged_userns` only on the throwaway runner and only if the
`unshare` probe fails. Never change that sysctl on a desktop.

No workflow job runs the `acp` scenario yet: `--acp` is run by hand, on a build host or a runner.
The helpers' self-tests do run in the `self-test` job. A job for it (both arches, the pinned "to"
`.deb`, and the release build's own `.deb` in `branch-build`) is a workflow change, which needs an
LQ or L0 lane branch; it was run once from that change's branch (run 49323442354, on request) and
is left for that lane, to switch on when the live release can pass: the first release that
carries the 0.6.2 route change (see the two status sections above).

### The branch's own build (LQ-WP15)

The pinned-package jobs test a published release, not the commit in front of them. The
`branch-build` job tests the packages a `release.yml` run built from its own commit:

- `release.yml` calls `linux-native-acceptance.yml` (as a reusable workflow) in job
  `acceptance-linux-aarch64`, after `release-linux-aarch64`, with that job's artifact
  `citrate-core-linux-aarch64-<tag>`. A dry run (`dry_run: true`, `dry_run_stage: pinned`) on a
  `release/**` branch is therefore the packaged acceptance of that branch's own build, before
  anything is signed. Only Linux aarch64 is built on GitHub today; x86_64 is built on its host.
- A manual run of `linux-native-acceptance.yml` with `packages_artifact` and `packages_run_id`
  accepts an earlier `release.yml` run's artifact (kept 2 days).
- The job first checks the packages against the build's `SHA256SUMS-linux-aarch64` and the
  `.deb` version against `src-tauri/tauri.conf.json`. Then the negative control:
  `linux-native-acceptance/break-package.sh` writes a copy of the `.deb` whose `citrate` node is a
  stub that exits at once, and the harness must report `FAIL deb launch` on it (exit 1). Only then
  does it run launch, restart, quit and reap on the real `.deb` and AppImage (fresh install).
- After the real run (its run dir kept), `linux-native-acceptance/first-launch-records.sh` checks
  what the app wrote: the node's chain database under `~/.local/share/ai.citrate.core/node`, and no
  `[deploy-gate]` persistence failure in the app logs (L2-WP12). It uploads the first-launch HOME
  listing (names and sizes only).
- Last, the update scenario: `linux-native-acceptance/fetch-feed-release.sh` downloads the release
  the live feed serves today (0.5.9 at the time of writing; it follows the feed, where the pinned
  jobs follow `pins.txt`, whose "to" `--check-pins` holds equal to the feed's release). Each package must verify with `minisign` against the updater public
  key pinned in `src-tauri/tauri.conf.json`, with the signed trusted comment naming that file. The
  harness then installs and runs that release, and installs this build over it with the same HOME.
- In both branch-build runs `K1L_RPC_PROBE=1`: after each launch passes, the harness asks the
  build's own node, inside the namespace, for `citrate_nodeIdentity` on `127.0.0.1:8545`
  (`linux-native-acceptance/node-rpc-probe.py`): chain `0x9d0c` (40204, also via `eth_chainId`),
  the genesis hash of `release/network-cut.json`, and, when the node is at the cut's `chainRev`,
  its consensus fingerprint. The namespace has loopback only, so the node has no peers.
- Not yet covered: macOS (`macos-acceptance.yml` on the dry-run DMG, which release.yml does not
  upload yet) and Linux x86_64.
