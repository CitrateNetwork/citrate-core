---
created: 2026-12-18
branch: feat/063-docs-screenshots-e2e
author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
status: active
---

# Docs screenshots of the real app

`e2e/screenshots/` captures the documentation screenshots from the **real Citrate Core app**: the
released Linux package's sidecars (node, agents, model server), the app executable built from the
ref you name, a real node syncing the live network, driven through WebKitWebDriver on a private
Xvfb display. One command regenerates them for each release.

The older `screenshots/` harness drives the React frontend in sim mode, where `src/bridge/sim/*`
fabricates the data. Its images are previews, not the app; this harness replaces them as screens
become capturable here.

## Run it (one command)

From a checkout on any workstation (never run the app on the workstation itself):

```sh
e2e/screenshots/shoot.sh --host citrate-core-linux-build --ref origin/main
```

It ships the ref to the host as a git bundle, makes a new folder there
(`mktemp -d /root/citrate-shots-XXXXXX`, removed on exit even when a step fails), downloads the Linux x86_64 `.deb` the live updater feed serves
and checks its signature against the updater key `src-tauri/tauri.conf.json` pins
(`scripts/ci/linux-native-acceptance/fetch-feed-release.sh`), builds the app executable of the ref
(`npm ci`, `tauri build --no-bundle`), runs the capture, copies `out/` back to
`e2e/screenshots/out/` and deletes the host folder.

Options: `--release X.Y.Z` (sidecars from that release instead of the live one), `--release-only`
(shoot the release's own app executable, no build), `--profile DIR` (a signed-in profile on the
host, below), `--phase fresh|signed-in|all`, `--keep` (leave the host folder), `--local` (you are on
the Linux host already).

Then copy the images into a citrate-docs checkout:

```sh
node e2e/screenshots/sync-docs.mjs --docs ../citrate-docs            # copy + check references
node e2e/screenshots/sync-docs.mjs --docs ../citrate-docs --dry-run  # report only
```

`sync-docs.mjs` copies each captured screen to `public/core/<docs name>` (served at
`/core/<docs name>`), after checking its sha256 against the manifest. A docs name that already
exists is replaced in place, so the pages that show it need no edit. `--rewrite-refs` also rewrites
references to a screen's `replaces` name; without it no content file is touched. It fails if a page
references a `/core/*.png` that does not exist.

The manual workflow `.github/workflows/docs-screenshots.yml` (workflow_dispatch only; its own L0 PR, see #1893) runs the same
capture on a hosted ubuntu-22.04 runner and uploads `out/` as an artifact. A hosted runner holds no
signed-in profile, so it captures the first-run screens only.

## What is captured

The list, the order, the steps and the docs file names are in [`screens.json`](screens.json).

| Screen | Needs | Docs file (`public/core/`) |
|---|---|---|
| First run: welcome | fresh profile | `onboarding-s0-welcome.png` (replaces the sim image) |
| First run: sign in | fresh profile | `onboarding-s1-sign-in.png` (replaces the sim image) |
| First run after sign-in: control level | signed in, first time | `first-run-control-level-066.png` |
| Node status and sync | signed in | `app-node.png` |
| Wallet, Overview | signed in | `app-wallet.png` |
| Wallet, Staking: node bond (0.6.6) | signed in | `wallet-staking-066.png` |
| Wallet, Identity: membership mint card | signed in | `wallet-membership-mint.png` |
| Wallet, Identity (0.6.6) | signed in | `wallet-identity-066.png` |
| Wallet, Identity: Recovery guardians card | signed in | `recovery-guardians-066.png` |
| Models: download approval at the top (0.6.6, #1991) | signed in, an approval open | `models-approval-066.png` |
| Agent place: chat | signed in | `agent-chat.png` |
| Agent: session switcher, a session waiting | signed in, a session waiting on you | `agents-sessions-066.png` |
| Agent action card: Allow / Deny (0.6.6, #1995) | signed in, a run waiting on an approval | `approvals-agent-card-066.png` |
| Full autonomy banner | signed in, full autonomy on | `full-autonomy-banner-066.png` |
| Agent place: Hermes, Codex and goose | signed in | `agent-harnesses.png` |
| Runtime profile sign-off (#1875) | signed in, first Codex session | `permissions-signoff-codex-066.png` |
| Settings, Agent, 1 · Switches | signed in | `settings-agent-switches-066.png` |
| Modes panel, How your agent asks (#1885) | signed in | `permissions-modes-066.png` |
| Done without asking (#1885) | signed in | `agent-done-without-asking.png` |
| Inbox (#1882) | signed in | `approvals-inbox-066.png` |
| Settings | signed in | `app-settings.png` |
| Setup badge, closed (0.6.6, #1990) | signed in, a setup step open | `setup-badge-066.png` |
| Setup badge, card open | signed in, a setup step open | `setup-badge-open-066.png` |
| Setup checklist, last steps | signed in, a setup step open | `setup-checklist-066.png` |

The app has one look per surface (the light "charter" register for onboarding and membership, the
dark "instrument" register for the working surfaces), not a user light/dark switch, and the docs
show one image per screen, so each screen is captured once. Size: 1280 x 720, the size the docs
images use.

`out/manifest.json` records, per screen: captured (file, size, sha256, time, what was blurred),
skipped (and why), or refused. A screen that cannot be reached is skipped with its reason; the
harness never fakes a state.

## The signed-in screens: a QA profile, made once by the owner

Every screen past sign-in needs a signed-in session, and the sign-in happens in a browser at
auth.citrate.ai (the app never shows credential fields). The harness does not create accounts. The
owner makes a profile once, with a QA account (never the main account):

```sh
e2e/screenshots/shoot.sh --host citrate-core-linux-build --sign-in --save-profile /root/citrate-shots-profile
```

Run it from a terminal (shoot.sh passes `ssh -t`, so the prompt below reaches you). It starts the
app on the host in the run's own PID and network namespace (slirp4netns, as every phase: the app's
node has 127.0.0.1:8545 and 30303 to itself even when the host runs a node there), presses "Join the
network" and "Continue in your browser", and prints the sign-in address.

1. Open that address in your own browser and sign in with the QA account.
2. The browser then fails to load `http://127.0.0.1:<port>/auth/callback?code=...&state=...`; that is
   expected, the port is inside the run's namespace.
3. Copy that final address and paste it at the prompt (it is read without echo), within about 5
   minutes of the sign-in address being printed: the app's listener takes one callback and gives up
   after 300 s.

`lib/callback_paste.py` accepts it only if it is `http`, on `127.0.0.1`, on the app's port and
path, with one `code` and the same `state` as the address the app opened; it then sends one GET to
the app from inside the namespace (urllib, no shell, no proxy) with only `code` and `state`. The
code is never printed, logged, or written to `out/` (tests: `lib/test_callback_paste.py`). There is
no ssh tunnel: a tunnel's warm-up connection used up the app's single-use listener.

While the app finishes, each state change is printed (sign-in, the node starting, ...). When the
app reaches the shell or its first-run step it is quit and its HOME (session in its own throwaway
keyring, no chain data) is saved to the folder, mode 0700. If it does not, the run prints the app's
state, one redacted line of the page, and saves a redacted screenshot to `out/sign-in-stuck.png`;
nothing is saved. Keep the profile on the host; never copy it into a repository.

The profile folder must be `/root/citrate-shots-profile*`: a new folder, or one an earlier
`--sign-in` made (it holds a `.citrate-shots-profile` marker). Anything else, a symlink included, is
refused before the app starts (`lib/profile_path.py`, tests in `lib/test_profile_path.py`). The
saved keyring unlocks with a random password made for that run and kept next to it in the folder
(`keyring-pass`, 0600); so the QA session's refresh token is protected by the folder's 0700 mode on
the host, which is acceptable only because the account is a throwaway QA account. Then:

```sh
e2e/screenshots/shoot.sh --host citrate-core-linux-build --ref origin/main --profile /root/citrate-shots-profile
```

Some screens need more than a session, and are skipped with that reason until the profile has it:
the inbox shows Hermes cards only while a Hermes run waits on an approval; the runtime profile
sign-off appears on the first Codex or goose session of a profile (a profile that already signed it
off shows the chat instead); the membership mint card shows the profile's real membership state; the agent's Allow / Deny card
shows only while an agent waits on a tool approval; the setup badge shows only while a setup step is
open (it disappears once every step is done); the session switcher's badge, the full autonomy banner and
the Models approval show only in those states. The setup badge screens are shot last, because its card
stays open over the page once clicked. The harness never creates these states (no download, no agent
run, no mode change); a profile without them skips those screens with the reason.

## No secrets in a screenshot

- Each run starts from a fresh profile, or from the QA profile: never a member's or the owner's.
- Before every shot `capture.py` scans the page text and every field: emails, 64-hex values (a key
  or a hash; it cannot tell which), JWTs and vendor tokens are blurred on their element and listed
  in the manifest; a page that shows what looks like a recovery phrase is refused, never shot.
- No screen in `screens.json` opens the recovery kit, a key export or a seed view.
- The scan reads the page (DOM), but the pixels come from the X display, which also shows native
  windows (a file dialog, a system prompt). Those are not scanned: check every image by eye.
- Look at every image before you commit it. `sync-docs.mjs` copies only what the manifest lists.

## How it runs, and why it is safe on a shared build host

`lib/run-local.sh` unpacks the `.deb` into the run folder, puts the branch build in place of its app
executable, and starts everything in a new PID namespace (`unshare --pid --fork --kill-child
--mount-proc`) with a private `/tmp`, its own Xvfb display, session bus and throwaway keyring, and a
HOME inside the run folder. When the run ends the kernel ends every process left in it. The network
is its own namespace through `slirp4netns` (user-mode NAT), so the app's node binds its own
127.0.0.1:8545 even when the host runs another node there, and syncs the live network read-only: a
fresh profile holds no validator key and produces no blocks.

`WebKitWebDriver` starts the app (the webview offers automation to an app started with
`TAURI_WEBVIEW_AUTOMATION=true`; nothing is compiled into the app for this). `lib/capture.py` only
navigates the hash router, clicks, scrolls and reads the page. The pixels come from the X display
(`lib/xshot.py`), because WebKitWebDriver's own snapshot stops answering once the node and sidecars
are up (seen on WebKitGTK 2.50).

Host requirements: `unshare` (util-linux), `Xvfb`, `dbus-daemon`, `WebKitWebDriver`
(`webkit2gtk-driver`), `gnome-keyring`, `slirp4netns`, `python3` with `cryptography` (only when
`minisign` is missing: `lib/minisign-verify.py` stands in for it), the app's runtime libraries
(`libwebkit2gtk-4.1-0`), and for a build `cargo` + `node`. Run as root on the build hosts.

## Files

| File | What it does |
|---|---|
| `shoot.sh` | the one entry: ship, fetch, build, capture, bring back, clean up |
| `screens.json` | the screens, their steps and docs names |
| `lib/run-local.sh` | the isolated run on the Linux host |
| `lib/capture.py` | WebDriver steps, secret scan, shots, manifest |
| `lib/xshot.py` | X display to PNG (standard library + libX11) |
| `lib/sign-in.py` | owner-only: make the signed-in QA profile |
| `lib/callback_paste.py` | `--sign-in`: checks the pasted callback address and delivers it once; `lib/test_callback_paste.py` tests it |
| `lib/profile_path.py` | the guard on profile folders (`/root/citrate-shots-profile*` only); `lib/test_profile_path.py` tests it |
| `lib/minisign-verify.py` | signature check where `minisign` is not packaged (Ubuntu 22.04) |
| `sync-docs.mjs` | copy into citrate-docs and check references |
