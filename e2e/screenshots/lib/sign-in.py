#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""Owner-only: make the signed-in profile the signed-in screens need.

Started by run-local.sh --sign-in, inside the run's own PID and network namespace (slirp4netns), so
the app's node has 127.0.0.1:8545 and 30303 to itself. Opens the real app on a fresh profile, presses
"Join the network" and "Continue in your browser", and reads the sign-in address the app asked the
system to open (the xdg-open shim writes it to a file; no browser runs on the build host).

It prints that address. The owner opens it in their own browser and signs in with the QA account;
the browser then fails to load http://127.0.0.1:<port>/auth/callback?code=..&state=.. (that port is
inside the run's namespace). The owner copies that final address and pastes it at the prompt here
(read without echo). callback_paste.py checks it against what the app opened (http, 127.0.0.1, the
app's port and path, the same state) and delivers it with one GET from inside the namespace. No ssh
tunnel: a tunnel's warm-up connection used up the app's single-use listener (2026-12-22).

When the app reaches the shell (or its first-run step) the app is quit and its HOME is saved to
--save (mode 0700). If it does not, the app's state, a one-line page summary (redacted) and a
redacted screenshot (out/sign-in-stuck.png) say where it stopped; nothing is saved.

The code in the pasted address is a one-time secret: it is never printed, logged or written to
out/ or the run's logs. This script never sees a password; the app keeps its session in its own
keyring inside the saved HOME.
"""
import argparse
import getpass
import os
import re
import shutil
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from capture import PROBE, SECRET_SCAN, WebDriver, run_step, wait_for  # noqa: E402
import callback_paste  # noqa: E402
import profile_path  # noqa: E402
import xshot  # noqa: E402

W, H = 1280, 720
PASTE_TRIES = 3
# The app's loopback listener gives up 300 s after "Continue in your browser" (kit/src/oidc.rs).
CALLBACK_WINDOW_S = 300

# A short, non-secret line about the page: the heading and the first lines of text, after the
# page's own secret scan has run. Redacted again here before it is printed.
SUMMARY = r"""
const h = document.querySelector("h1, h2, [role=heading]");
const t = (document.body && document.body.innerText) || "";
return ((h ? h.innerText + " | " : "") + t).slice(0, 600);
"""
_REDACT = [
    re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+"),
    re.compile(r"(0x)?[0-9a-fA-F]{32,}"),
    re.compile(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_.-]{8,}"),
    re.compile(r"(code|state|token)=[^\s&]+", re.I),
]


def summary_line(wd):
    try:
        txt = wd.js(SUMMARY) or ""
    except Exception:  # noqa: BLE001
        return "(page text not readable)"
    for r in _REDACT:
        txt = r.sub("[redacted]", txt)
    return " ".join(txt.split())[:160]


def stuck_report(wd, out, why):
    """Where the app stopped: PROBE state, one redacted line, a redacted screenshot in out/."""
    try:
        state = wd.js(PROBE)
    except Exception as e:  # noqa: BLE001
        state = f"unreadable ({type(e).__name__})"
    print(f"FAIL: {why}; the app shows '{state}'")
    try:
        scan = wd.js(SECRET_SCAN)
    except Exception:  # noqa: BLE001
        scan = None
    if scan is None:
        print("  (the secret scan did not run, so no summary and no screenshot)")
        return
    if scan.get("phrase"):
        print("  (the page looks like it shows a recovery phrase: no summary, no screenshot)")
        return
    print(f"  page: {summary_line(wd)}")
    if out:
        try:
            r = wd.s("GET", "/window/rect")
            png = xshot.grab(int(r.get("x", 0)), int(r.get("y", 0)), W, H)
            os.makedirs(out, exist_ok=True)
            with open(os.path.join(out, "sign-in-stuck.png"), "wb") as f:
                f.write(png)
            print(f"  screenshot (redacted: {len(scan.get('found', []))} element(s) blurred): out/sign-in-stuck.png")
        except Exception as e:  # noqa: BLE001
            print(f"  no screenshot ({type(e).__name__})")


def ask_for_callback(port, path, state):
    """The checked request target, or None. Reads the pasted address without echo (getpass)."""
    for i in range(PASTE_TRIES):
        try:
            pasted = getpass.getpass(
                f"Paste the browser's final address (http://127.0.0.1:{port}{path}?code=...), then Enter."
                " It is not shown: ")
        except (EOFError, KeyboardInterrupt):
            print("\nno address was pasted")
            return None
        try:
            return callback_paste.check(pasted, port, path, state)
        except callback_paste.Refused as e:
            left = PASTE_TRIES - i - 1
            print(f"not accepted: {e}." + (f" Try again ({left} left)." if left else ""))
        finally:
            pasted = None  # noqa: F841 (drop the pasted text as soon as it is checked)
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--driver", required=True)
    ap.add_argument("--app", required=True)
    ap.add_argument("--opened", required=True)
    ap.add_argument("--home", required=True)
    ap.add_argument("--save", required=True)
    ap.add_argument("--keyring-pass-file", required=True)
    ap.add_argument("--out", default="")
    ap.add_argument("--wait", type=float, default=900)
    a = ap.parse_args()
    # Refuse a save folder outside /root/citrate-shots-profile* before the app starts (and again
    # before writing, below): nothing is chmod-ed or deleted anywhere else.
    why = profile_path.refuse_reason(a.save, must_exist=False)
    if why:
        print(f"FAIL: --save-profile refused: {why}")
        return 2

    wd = WebDriver(a.driver)
    if not wait_for(lambda: wd.call("GET", "/status", timeout=5) is not None, 30):
        print("FAIL: WebKitWebDriver did not answer")
        return 1
    wd.start(a.app)
    try:
        wd.s("POST", "/window/rect", {"x": 0, "y": 0, "width": W, "height": H})
        state = wait_for(lambda: (lambda st: st if st not in ("blank", "other") else None)(wd.js(PROBE)), 90)
        if state == "welcome":
            run_step(wd, {"click_text": "Join the network"})
        run_step(wd, {"click_text": "Continue in your browser", "timeout": 30})
        url = wait_for(lambda: open(a.opened).read().strip().splitlines()[-1] if os.path.exists(a.opened) else None, 30)
        if not url:
            print("FAIL: the app did not ask to open a sign-in address")
            return 1
        try:
            port, path, state = callback_paste.expected_from_opened(url)
        except callback_paste.Refused as e:
            print(f"FAIL: {e}")
            return 1
        print("\n=== Sign in with the QA account (not your main account) ===")
        print(f"1. Open in your browser:  {url}")
        print("2. Sign in. The browser then fails to load a 127.0.0.1 address: that is expected.")
        print("3. Copy that address from the browser's address bar and paste it below.")
        print(f"   The app waits for it about {CALLBACK_WINDOW_S // 60} minutes from now.\n", flush=True)
        target = ask_for_callback(port, path, state)
        if not target:
            stuck_report(wd, a.out, "no accepted address was pasted; nothing was saved")
            return 1
        ok, note = callback_paste.deliver(port, target)
        target = None
        print(f"callback delivered once: {note}")
        if not ok:
            stuck_report(wd, a.out, "the app did not take the callback; nothing was saved")
            return 1
        # Not done until the shell or its first-run step. Anything else (the sign-in screen while
        # the session is made, the node starting or syncing) is "not yet"; each change is printed.
        print(f"waiting up to {a.wait / 60:.0f} minutes for the app to finish signing in ...", flush=True)
        last = [None]

        def finished():
            st = wd.js(PROBE)
            if st != last[0]:
                print(f"  app state: {st}", flush=True)
                last[0] = st
            return st in ("shell", "hic-step")

        if not wait_for(finished, a.wait, every=2):
            stuck_report(wd, a.out, "the sign-in did not finish in time; nothing was saved")
            return 1
        print("signed in; saving the profile")
        time.sleep(5)
    finally:
        wd.quit()
    time.sleep(3)
    why = profile_path.refuse_reason(a.save, must_exist=False)
    if why:
        print(f"FAIL: --save-profile refused: {why}")
        return 2
    if not os.path.lexists(a.save):
        os.mkdir(a.save, 0o700)
        with open(os.path.join(a.save, profile_path.MARKER), "w") as f:
            f.write("citrate-core e2e/screenshots QA profile (lib/sign-in.py); safe to delete\n")
    os.chmod(a.save, 0o700)
    dst = os.path.join(a.save, "home")
    if os.path.lexists(dst):
        shutil.rmtree(dst)
    # The node's chain data is not part of a profile: it is large and resyncs.
    shutil.copytree(a.home, dst, symlinks=True,
                    ignore=shutil.ignore_patterns("chain", "chaindata", "db", "ipfs", "*.lock", "models"))
    # The keyring in the saved HOME unlocks with this run's random password: kept next to it (0600),
    # on the host only, never in the repository.
    kp = os.path.join(a.save, "keyring-pass")
    fd = os.open(kp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "wb") as f:
        f.write(open(a.keyring_pass_file, "rb").read())
    print(f"profile saved to {a.save} (mode 0700). Keep it on this host; never commit it.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
