#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""Owner-only: make the signed-in profile the signed-in screens need.

Started by run-local.sh --sign-in. Opens the real app on a fresh profile, presses "Join the network"
and "Continue in your browser", and reads the sign-in address the app asked the system to open (the
xdg-open shim writes it to a file; no browser runs on the build host). It prints that address and
the ssh tunnel that carries the sign-in's loopback redirect back to the app, then waits for the
owner to finish the sign-in with the QA account in their own browser. When the app reaches the
shell (or its first-run step) the app is quit and its HOME is saved to --save (mode 0700).

This script never sees a password or a token: the sign-in happens in the owner's browser, and the
app keeps its session in its own keyring inside the saved HOME.
"""
import argparse
import os
import shutil
import sys
import time
from urllib.parse import parse_qs, urlparse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from capture import PROBE, WebDriver, run_step, wait_for  # noqa: E402
import profile_path  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--driver", required=True)
    ap.add_argument("--app", required=True)
    ap.add_argument("--opened", required=True)
    ap.add_argument("--home", required=True)
    ap.add_argument("--save", required=True)
    ap.add_argument("--keyring-pass-file", required=True)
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
        state = wait_for(lambda: (lambda st: st if st not in ("blank", "other") else None)(wd.js(PROBE)), 90)
        if state == "welcome":
            run_step(wd, {"click_text": "Join the network"})
        run_step(wd, {"click_text": "Continue in your browser", "timeout": 30})
        url = wait_for(lambda: open(a.opened).read().strip().splitlines()[-1] if os.path.exists(a.opened) else None, 30)
        if not url:
            print("FAIL: the app did not ask to open a sign-in address")
            return 1
        q = parse_qs(urlparse(url).query)
        redirect = (q.get("redirect_uri") or [""])[0]
        port = urlparse(redirect).port if redirect else None
        host = os.uname().nodename
        print("\n=== Sign in with the QA account (not your main account) ===")
        if port:
            print(f"1. On your own computer:  ssh -N -L {port}:127.0.0.1:{port} <this host>   (this host: {host})")
        print(f"2. Open in your browser:   {url}")
        print(f"3. Finish the sign-in. Waiting up to {a.wait / 60:.0f} minutes ...\n", flush=True)
        done = wait_for(lambda: wd.js(PROBE) in ("shell", "hic-step"), a.wait, every=2)
        if not done:
            print("FAIL: the sign-in did not finish in time; nothing was saved")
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
