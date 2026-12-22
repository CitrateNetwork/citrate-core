#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""Drive the real Citrate Core app through WebKitWebDriver and capture the docs screens.

Run by run-local.sh, never by hand on a desktop. WebKitWebDriver starts the app binary itself (the
webview offers automation to a Tauri app started with TAURI_WEBVIEW_AUTOMATION=true). Nothing is
added to the app and no app state is written by this script: it only navigates (the hash router),
clicks, scrolls, reads the page text and takes screenshots.

Every shot is checked for secrets first (see SECRET_SCAN): emails and long hex strings or tokens in
the page are blurred in place before the shot and listed in the manifest; a page that shows anything
that looks like a recovery phrase is refused, never captured.

Usage: capture.py --driver http://127.0.0.1:PORT --app /path/to/citrate-core --screens screens.json
                  --out DIR [--only id,id] [--phase fresh|signed-in|all]
Exit: 0 when every screen that was asked for is captured or skipped with a reason; 1 on a refusal
(a secret the scan could not blur) or a driver failure.
"""
import argparse
import base64
import hashlib
import http.client
import json
import os
import struct
import sys
import time
from urllib.parse import urlparse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import xshot  # noqa: E402

# Page-side state probe: which part of the app is showing.
PROBE = r"""
const q = (s) => document.querySelector(s);
const txt = (document.body && document.body.innerText) || "";
if (q('[data-testid="first-run-hic"]')) return "hic-step";
if (q('[data-testid="access-pass-store-error"]')) return "access-error";
if (/Continue in your browser|Waiting for your browser/.test(txt)) return "sign-in";
if (/Join the network/.test(txt)) return "welcome";
if (q('main[data-register]') && q('nav, aside')) return "shell";
if (/Sign in with your Citrate identity|Sign in to continue/.test(txt)) return "sign-in";
return txt.trim() ? "other" : "blank";
"""

# Secret scan and redaction, run in the page before every shot. Returns what it found.
#   email, hex64 (a 32-byte hex value: a key or a hash, cannot tell which), jwt, token (vendor
#   token prefixes, "Bearer ") are blurred on their element; the element is listed.
#   phrase: 12 or more plain lowercase words in a row on a page that talks about a recovery or
#   seed phrase. Never blurred and shot; the screen is refused.
SECRET_SCAN = r"""
const kinds = {
  email: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+/,
  hex64: /(0x)?[0-9a-fA-F]{64}/,
  jwt: /eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/,
  token: /(Bearer\s+[A-Za-z0-9._-]{12,}|\b(sk|pk|rk)-[A-Za-z0-9_-]{16,}|\bghp_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bxox[abp]-[A-Za-z0-9-]{10,}|\bAKIA[0-9A-Z]{16})/,
};
const found = [];
const blur = (el, kind) => {
  if (!el || el.dataset.shotsRedacted) return;
  el.dataset.shotsRedacted = kind;
  el.style.setProperty("filter", "blur(7px)", "important");
  found.push({ kind, tag: el.tagName.toLowerCase(), testid: el.closest("[data-testid]")?.dataset.testid || null });
};
const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
let n;
while ((n = walker.nextNode())) {
  const t = n.nodeValue || "";
  for (const [k, re] of Object.entries(kinds)) if (re.test(t)) blur(n.parentElement, k);
}
for (const el of document.querySelectorAll("input, textarea")) {
  const v = el.value || "";
  for (const [k, re] of Object.entries(kinds)) if (re.test(v)) blur(el, k);
}
const all = (document.body.innerText || "") + "\n" + [...document.querySelectorAll("input, textarea")].map((e) => e.value || "").join("\n");
const phraseTalk = /(recovery|seed|secret)\s+(phrase|words)|mnemonic/i.test(all);
const run = /(?:\b[a-z]{3,8}\b[\s\n]+(?:\d{1,2}[.)]?\s+)?){12,}/.test(all);
const phrase = phraseTalk && run;
return { found, phrase };
"""


class WebDriver:
    """The W3C WebDriver calls this needs, over http.client (no third-party client)."""

    def __init__(self, url):
        u = urlparse(url)
        self.host, self.port, self.session = u.hostname, u.port, None

    def call(self, method, path, body=None, timeout=60):
        c = http.client.HTTPConnection(self.host, self.port, timeout=timeout)
        try:
            c.request(method, path, json.dumps(body) if body is not None else None, {"Content-Type": "application/json"})
            r = c.getresponse()
            data = json.loads(r.read() or b"{}")
        finally:
            c.close()
        value = data.get("value")
        if isinstance(value, dict) and value.get("error"):
            raise RuntimeError(f"webdriver {method} {path}: {value.get('error')}: {str(value.get('message'))[:300]}")
        return value

    def s(self, method, path, body=None, timeout=60):
        return self.call(method, f"/session/{self.session}{path}", body, timeout)

    def start(self, binary):
        caps = {"capabilities": {"alwaysMatch": {"webkitgtk:browserOptions": {"binary": binary, "args": []}}}}
        v = self.call("POST", "/session", caps, timeout=180)
        self.session = v["sessionId"]
        self.s("POST", "/timeouts", {"script": 30000})

    def js(self, script, *args):
        return self.s("POST", "/execute/sync", {"script": script, "args": list(args)})

    def screenshot(self):
        return base64.b64decode(self.s("GET", "/screenshot", timeout=300))

    def quit(self):
        if self.session:
            try:
                self.call("DELETE", f"/session/{self.session}", timeout=60)
            except Exception:
                pass
            self.session = None


def shoot(wd, W, H):
    """The app window's pixels from the run's X display (xshot.py).

    WebKitWebDriver's own snapshot stops answering once the app's node and sidecars are up (seen
    on WebKitGTK 2.50 with compositing off), so the display is read instead: the same pixels a
    person sees, native dialogs included. The window has no frame (no window manager runs), so
    its rectangle is the page area.
    """
    r = wd.s("GET", "/window/rect")
    return xshot.grab(int(r.get("x", 0)), int(r.get("y", 0)), W, H)


def png_size(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return (0, 0)
    w, h = struct.unpack(">II", data[16:24])
    return (w, h)


def wait_for(fn, timeout, every=0.5):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = fn()
            if last:
                return last
        except RuntimeError as e:
            last = str(e)
        except OSError as e:
            # WebKitWebDriver is started in the background by run-local.sh and may not listen yet
            # (connection refused); keep waiting until the timeout instead of ending the run.
            last = str(e)
        time.sleep(every)
    return None


class Skip(Exception):
    pass


def run_step(wd, step):
    t = float(step.get("timeout", 15))
    if "sleep" in step:
        time.sleep(float(step["sleep"]))
    elif "hash" in step:
        wd.js("window.location.hash = '#/' + arguments[0];", step["hash"])
        time.sleep(1.0)
    elif "wait_text" in step:
        ok = wait_for(lambda: wd.js("return (document.body.innerText || '').includes(arguments[0]);", step["wait_text"]), t)
        if not ok:
            raise Skip(f"the text '{step['wait_text']}' did not appear within {t:.0f} s")
    elif "wait_testid" in step:
        ok = wait_for(lambda: wd.js("return !!document.querySelector('[data-testid=\"' + arguments[0] + '\"]');", step["wait_testid"]), t)
        if not ok:
            raise Skip(f"[data-testid={step['wait_testid']}] did not appear within {t:.0f} s")
    elif "wait_css" in step:
        ok = wait_for(lambda: wd.js("return !!document.querySelector(arguments[0]);", step["wait_css"]), t)
        if not ok:
            raise Skip(f"nothing matches '{step['wait_css']}' within {t:.0f} s")
    elif "scroll_testid" in step:
        wd.js("const e = document.querySelector('[data-testid=\"' + arguments[0] + '\"]'); if (e) e.scrollIntoView({block: 'start'});", step["scroll_testid"])
        time.sleep(0.6)
    elif "click_text" in step:
        ok = wait_for(lambda: wd.js(
            "const b = [...document.querySelectorAll('button, a, [role=button]')].find(e => (e.innerText || '').trim() === arguments[0]);"
            " if (!b) return false; b.click(); return true;", step["click_text"]), t)
        if not ok:
            raise Skip(f"no button '{step['click_text']}' to click")
        time.sleep(1.0)
    elif "click_css" in step:
        ok = wait_for(lambda: wd.js("const e = document.querySelector(arguments[0]); if (!e) return false; e.click(); return true;", step["click_css"]), t)
        if not ok:
            raise Skip(f"nothing matches '{step['click_css']}' to click")
        time.sleep(1.0)
    else:
        raise Skip(f"unknown step {step}")


def settle(wd):
    try:
        wd.js("return document.fonts ? document.fonts.status : 'loaded';")
    except RuntimeError:
        pass
    time.sleep(1.2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--driver", required=True)
    ap.add_argument("--app", required=True)
    ap.add_argument("--screens", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--only", default="")
    ap.add_argument("--phase", default="all", choices=["fresh", "signed-in", "all"])
    ap.add_argument("--boot-timeout", type=float, default=90)
    a = ap.parse_args()

    spec = json.load(open(a.screens))
    W, H = spec["size"]["width"], spec["size"]["height"]
    only = {x for x in a.only.split(",") if x}
    os.makedirs(a.out, exist_ok=True)
    manifest_path = os.path.join(a.out, "manifest.json")
    manifest = json.load(open(manifest_path)) if os.path.exists(manifest_path) else {"screens": {}}
    manifest.update({"size": spec["size"], "app": os.path.basename(a.app)})
    rc = 0

    wd = WebDriver(a.driver)
    if not wait_for(lambda: wd.call("GET", "/status", timeout=5) is not None, 30):
        print(f"FAIL: WebKitWebDriver did not answer on {a.driver}")
        return 1
    wd.start(a.app)
    try:
        # Size the window so the page area is the docs size. The first set gives the outer size;
        # correct by the measured difference once.
        wd.s("POST", "/window/rect", {"x": 0, "y": 0, "width": W, "height": H})
        time.sleep(1.0)
        iw, ih = wd.js("return [window.innerWidth, window.innerHeight];")
        if (iw, ih) != (W, H):
            wd.s("POST", "/window/rect", {"width": W + (W - iw), "height": H + (H - ih)})
            time.sleep(1.0)
        state = wait_for(lambda: (lambda st: st if st not in ("blank", "other") else None)(wd.js(PROBE)), a.boot_timeout)
        print(f"app state at start: {state or wd.js(PROBE)}")
        manifest["start_state"] = state

        for sc in spec["screens"]:
            sid = sc["id"]
            if only and sid not in only:
                continue
            if a.phase != "all" and sc["needs"] != a.phase:
                continue
            entry = {"title": sc["title"], "docs": sc["docs"], "needs": sc["needs"]}
            now = wd.js(PROBE)
            if sc["needs"] == "signed-in" and now not in ("shell", "hic-step"):
                entry.update(status="skipped", reason=f"needs a signed-in profile; the app shows '{now}'")
            elif sc["needs"] == "fresh" and now not in ("welcome", "sign-in"):
                entry.update(status="skipped", reason=f"needs a fresh profile; the app shows '{now}'")
            elif sid != "first-run-control-level" and sc["needs"] == "signed-in" and now == "hic-step":
                entry.update(status="skipped", reason="the first-run control-level step is still open (answer it once in the profile)")
            else:
                try:
                    for st in sc["steps"]:
                        run_step(wd, st)
                    settle(wd)
                    scan = wd.js(SECRET_SCAN)
                    if scan["phrase"]:
                        entry.update(status="refused", reason="the page shows what looks like a recovery phrase")
                        rc = 1
                    else:
                        png = shoot(wd, W, H)
                        fn = f"{sid}.png"
                        open(os.path.join(a.out, fn), "wb").write(png)
                        w, h = png_size(png)
                        entry.update(status="captured", file=fn, width=w, height=h,
                                     sha256=hashlib.sha256(png).hexdigest(), redacted=scan["found"],
                                     at=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
                        if (w, h) != (W, H):
                            entry["size_note"] = f"captured {w}x{h}, docs size {W}x{H}"
                except Skip as e:
                    entry.update(status="skipped", reason=str(e))
            manifest["screens"][sid] = entry
            extra = entry.get("reason") or f"{entry.get('width')}x{entry.get('height')} redacted={len(entry.get('redacted', []))}"
            print(f"{entry['status'].upper():9} {sid}: {extra}")
    finally:
        wd.quit()
        json.dump(manifest, open(manifest_path, "w"), indent=2, sort_keys=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
