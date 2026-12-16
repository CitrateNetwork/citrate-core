#!/usr/bin/env python3
# created: 2026-12-14 | branch: feat/062-acp-packaged-acceptance | author: Larry Klosowski (Claude Fable 5.2, ACP-SHELL/PROOF lane)
# status: active
"""acp-drive.py: one real ACP turn per agent in the packaged app, driven through its own webview.

Run by linux-native-acceptance.sh (--acp) inside the sealed namespace. It asks WebKitWebDriver to
start the packaged app (the WebKitGTK automation the platform webview offers every Tauri app when
TAURI_WEBVIEW_AUTOMATION=true is in its environment; nothing is added to the app for it), then
calls, from the app's own page, the same commands the chat calls (src/agent/acpProvider.ts):

  model_serve_start                      the app starts its local model server (the stand-in here)
  agent_runtimes_list                    the harness picker's rows
  agent_session_new / _prompt / _events / _close      one turn per agent
  acp_permission_cards, agent_session_cancel          the approval-card leg

Judged per agent (turn): the session opens on the local route; the prompt's stop reason is
end_turn; the event log holds agent message chunks whose text contains the stand-in model's fixed
text; the stand-in model's own request log shows the call arrived on the session's route with the
server's key; the agent's process runs from a file of the installed package; the session closes and is
then unknown.
Judged for --permission-agent (card): a turn whose model answer is a shell call reaches a pending
approval card (a `permission` event with verdict pending, listed by acp_permission_cards); nobody
answers it for --no-answer-secs; no `permission` event says allow; the file the call would create
does not exist; Stop ends the turn as cancelled; after the close no card is left.

Prints one PASS/FAIL line per check; writes the record (commands, answers, events) to
--out/acp-record.json. Exit 0 when every check passed, 1 otherwise, 2 on bad arguments.

Usage: acp-drive.py --driver http://127.0.0.1:PORT --app /path/to/citrate-core --agents goose,codex
                    --expect-text TEXT --out DIR [--bundle-root DIR] [--stub-log FILE]
                    [--permission-agent goose --permission-marker TEXT --side-effect FILE
                    --no-answer-secs N] [--page-timeout N] [--turn-timeout N] [--keep-app]
       (--keep-app: leave the app running at the end, so the harness can quit it as a member does)
       acp-drive.py --self-test
"""
import argparse
import http.client
import json
import os
import sys
import time
from urllib.parse import urlparse

PROMPT = "Say hello in one short sentence."
NOT_RUNNING = "the local model isn't running yet"

JS_READY = "return !!(window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === 'function');"
JS_INVOKE = """
var done = arguments[arguments.length - 1];
try {
  window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1]).then(
    function (v) { done({ ok: v === undefined ? null : v }); },
    function (e) { done({ err: typeof e === 'string' ? e : JSON.stringify(e) }); });
} catch (e) { done({ err: 'throw: ' + e }); }
"""
JS_START = """
window.__k1lAcp = { done: false };
window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1]).then(
  function (v) { window.__k1lAcp = { done: true, ok: v === undefined ? null : v }; },
  function (e) { window.__k1lAcp = { done: true, err: typeof e === 'string' ? e : JSON.stringify(e) }; });
return true;
"""
JS_POLL = "return window.__k1lAcp || null;"


class Refused(Exception):
    """The app refused a command (the command's own error text)."""


class WebDriver:
    """The few W3C WebDriver calls this needs, over http.client."""

    def __init__(self, url):
        u = urlparse(url)
        if u.hostname not in ("127.0.0.1", "localhost"):
            raise SystemExit(f"acp-drive: the driver must be on loopback, not {u.hostname}")
        self.host, self.port, self.session = u.hostname, u.port, None

    def call(self, method, path, body=None, timeout=60):
        c = http.client.HTTPConnection(self.host, self.port, timeout=timeout)
        try:
            raw = json.dumps(body).encode() if body is not None else None
            c.request(method, path, body=raw, headers={"Content-Type": "application/json"} if raw else {})
            r = c.getresponse()
            doc = json.loads(r.read().decode() or "{}")
        finally:
            c.close()
        value = doc.get("value")
        if r.status >= 400 or (isinstance(value, dict) and "error" in value and "message" in value):
            raise RuntimeError(f"webdriver {method} {path}: {value}")
        return value

    def wait_up(self, secs):
        end = time.monotonic() + secs
        while time.monotonic() < end:
            try:
                self.call("GET", "/status", timeout=3)
                return True
            except (OSError, RuntimeError, ValueError):
                time.sleep(0.3)
        return False

    def start(self, binary, script_timeout_ms):
        caps = {"capabilities": {"alwaysMatch": {"webkitgtk:browserOptions": {"binary": binary, "args": []}}}}
        v = self.call("POST", "/session", caps, timeout=120)
        self.session = v["sessionId"]
        self.call("POST", f"/session/{self.session}/timeouts", {"script": script_timeout_ms})

    def sync(self, script, args=()):
        return self.call("POST", f"/session/{self.session}/execute/sync", {"script": script, "args": list(args)})

    def run_async(self, script, args, timeout):
        return self.call("POST", f"/session/{self.session}/execute/async", {"script": script, "args": list(args)}, timeout=timeout)

    def stop(self):
        if self.session:
            try:
                self.call("DELETE", f"/session/{self.session}", timeout=30)
            except (OSError, RuntimeError, ValueError):
                pass
            self.session = None


class AppBackend:
    """Commands invoked in the packaged app's page."""

    def __init__(self, wd, turn_timeout, stub_log=""):
        self.wd, self.turn_timeout, self.stub_log = wd, turn_timeout, stub_log

    def invoke(self, cmd, args=None):
        r = self.wd.run_async(JS_INVOKE, [cmd, args or {}], timeout=self.turn_timeout + 30)
        if not isinstance(r, dict) or "err" in r:
            raise Refused(str(r.get("err") if isinstance(r, dict) else r))
        return r.get("ok")

    def start(self, cmd, args):
        self.wd.sync(JS_START, [cmd, args])

    def poll(self):
        return self.wd.sync(JS_POLL)

    def sleep(self, secs):
        time.sleep(secs)

    def agent_processes(self, bundle_root):
        """Executables of running processes that are files under bundle_root: {basename: path}."""
        out = {}
        if not bundle_root:
            return out
        root = os.path.realpath(bundle_root) + os.sep
        for d in os.listdir("/proc"):
            if not d.isdigit():
                continue
            try:
                exe = os.readlink(f"/proc/{d}/exe")
            except OSError:
                continue
            if os.path.realpath(exe).startswith(root):
                out[os.path.basename(exe)] = exe
        return out

    def exists(self, path):
        return os.path.lexists(path)

    def model_calls(self):
        """The stand-in model's request log so far (acp-model-stub.py), one dict per call."""
        if not self.stub_log or not os.path.exists(self.stub_log):
            return []
        with open(self.stub_log, encoding="utf-8") as f:
            return [json.loads(line) for line in f if line.strip()]


def drain(backend, session_id, after=0, wait_ms=500):
    """Every event after `after`, until a read brings nothing new."""
    events = []
    while True:
        r = backend.invoke("agent_session_events", {"sessionId": session_id, "after": after, "waitMs": wait_ms})
        new = r.get("events") or []
        if not new:
            return events
        events.extend(new)
        after = max(e.get("seq", after) for e in new)


def agent_text(events):
    """The agent's message text, in arrival order."""
    out = []
    for e in events:
        b = e.get("body") or {}
        if e.get("kind") == "message_chunk" and b.get("role") == "agent":
            c = b.get("content") or {}
            if isinstance(c, dict) and isinstance(c.get("text"), str):
                out.append(c["text"])
    return "".join(out)


def open_session(backend, agent, record, wait_secs):
    """agent_session_new, waiting out "the local model isn't running yet" for wait_secs."""
    end = time.monotonic() + wait_secs
    while True:
        try:
            return backend.invoke("agent_session_new", {"runtimeId": agent, "systemPrompt": "", "cloud": False,
                                                        "worktree": False, "tools": None})
        except Refused as e:
            if NOT_RUNNING in str(e) and time.monotonic() < end:
                backend.sleep(1)
                continue
            record["openError"] = str(e)
            return None


def turn(backend, agent, cfg):
    """One plain turn with `agent`; the record of what the app answered."""
    rec = {"agent": agent, "leg": "turn"}
    opened = open_session(backend, agent, rec, cfg["serve_wait"])
    rec["opened"] = opened
    if not opened:
        return rec
    sid = opened.get("sessionId", "")
    rec["processes"] = backend.agent_processes(cfg.get("bundle_root"))
    before = len(backend.model_calls())
    try:
        rec["prompt"] = backend.invoke("agent_session_prompt", {"sessionId": sid, "text": PROMPT})
    except Refused as e:
        rec["promptError"] = str(e)
    rec["modelCalls"] = backend.model_calls()[before:]
    try:
        rec["events"] = drain(backend, sid)
    except Refused as e:
        rec["eventsError"] = str(e)
    try:
        rec["closed"] = backend.invoke("agent_session_close", {"sessionId": sid})
    except Refused as e:
        rec["closeError"] = str(e)
    try:
        backend.invoke("agent_session_events", {"sessionId": sid, "after": 0, "waitMs": 0})
        rec["afterClose"] = "still answers"
    except Refused as e:
        rec["afterClose"] = str(e)
    return rec


def judge_turn(rec, cfg):
    a, checks = rec["agent"], []

    def check(ok, what):
        checks.append((bool(ok), f"acp {a} turn: {what}"))

    opened = rec.get("opened")
    check(opened and opened.get("sessionId") and opened.get("runtimeId") == a and opened.get("cloud") is False,
          "the session opens on the local route" + (f" (refused: {rec.get('openError')})" if not opened else ""))
    if not opened:
        return checks
    stop = (rec.get("prompt") or {}).get("stopReason")
    check(stop == "end_turn", f"the prompt ends with stop reason end_turn (got {stop!r}"
          + (f"; refused: {rec['promptError']}" if "promptError" in rec else "") + ")")
    events = rec.get("events") or []
    text = agent_text(events)
    check(cfg["expect_text"] in text, f"the event log holds the stand-in model's text in agent message chunks "
          f"({len(events)} events, {len(text)} characters of agent text)")
    calls = rec.get("modelCalls") or []
    good = [c for c in calls if c.get("path") == "/v1/chat/completions" and c.get("answered") == "text"
            and c.get("key") in ("ok", "not-required") and c.get("model") == opened.get("model")]
    seen = ", ".join(sorted({f"{c.get('path')} -> {c.get('answered')} (key {c.get('key')})" for c in calls})) or "none"
    check(good, f"the turn reached the stand-in model through Core's route for {opened.get('model')!r} ({len(calls)} calls: {seen})")
    if cfg.get("bundle_root"):
        procs = rec.get("processes") or {}
        want = cfg["agent_bins"].get(a, [])
        check(want and all(w in procs for w in want), f"the agent runs from the installed package ({', '.join(want) or 'no binary named'}; "
              f"seen: {', '.join(sorted(procs)) or 'none'})")
    check((rec.get("closed") or {}).get("closed") is True, "the session closes"
          + (f" (refused: {rec['closeError']})" if "closeError" in rec else ""))
    check("no such agent session" in str(rec.get("afterClose", "")), "after the close the session is unknown")
    return checks


def permission(backend, agent, cfg):
    """A turn whose model answer asks for a shell call; nobody answers the card."""
    rec = {"agent": agent, "leg": "card"}
    opened = open_session(backend, agent, rec, cfg["serve_wait"])
    rec["opened"] = opened
    if not opened:
        return rec
    sid = opened.get("sessionId", "")
    backend.start("agent_session_prompt", {"sessionId": sid, "text": f"{cfg['permission_marker']} run the shell tool once."})
    events, after, pending = [], 0, None
    end = time.monotonic() + cfg["turn_timeout"]
    while time.monotonic() < end and pending is None:
        r = backend.invoke("agent_session_events", {"sessionId": sid, "after": after, "waitMs": 1000})
        for e in r.get("events") or []:
            events.append(e)
            after = max(after, e.get("seq", 0))
            if e.get("kind") == "permission" and (e.get("body") or {}).get("verdict") == "pending" and pending is None:
                pending = e
        state = backend.poll()
        if isinstance(state, dict) and state.get("done"):
            break
    rec["pending"] = pending
    if pending is not None:
        rec["cardsWhilePending"] = backend.invoke("acp_permission_cards", {})
        # Nobody answers. Keep reading the log for the whole window.
        quiet_end = time.monotonic() + cfg["no_answer_secs"]
        while time.monotonic() < quiet_end:
            r = backend.invoke("agent_session_events", {"sessionId": sid, "after": after, "waitMs": 1000})
            for e in r.get("events") or []:
                events.append(e)
                after = max(after, e.get("seq", 0))
        rec["sideEffectWhilePending"] = backend.exists(cfg["side_effect"])
        rec["promptWhilePending"] = backend.poll()
        try:
            backend.invoke("agent_session_cancel", {"sessionId": sid})
        except Refused as e:
            rec["cancelError"] = str(e)
        stop_end = time.monotonic() + 60
        while time.monotonic() < stop_end:
            state = backend.poll()
            if isinstance(state, dict) and state.get("done"):
                break
            backend.sleep(0.5)
    rec["prompt"] = backend.poll()
    try:
        events.extend(drain(backend, sid, after))
    except Refused as e:
        rec["eventsError"] = str(e)
    rec["events"] = events
    try:
        rec["closed"] = backend.invoke("agent_session_close", {"sessionId": sid})
    except Refused as e:
        rec["closeError"] = str(e)
    rec["cardsAfterClose"] = backend.invoke("acp_permission_cards", {})
    rec["sideEffectAtEnd"] = backend.exists(cfg["side_effect"])
    return rec


def judge_permission(rec, cfg):
    a, checks = rec["agent"], []

    def check(ok, what):
        checks.append((bool(ok), f"acp {a} card: {what}"))

    opened = rec.get("opened")
    check(opened and opened.get("sessionId"), "the session opens on the local route"
          + (f" (refused: {rec.get('openError')})" if not opened else ""))
    if not opened:
        return checks
    pending = rec.get("pending")
    body = (pending or {}).get("body") or {}
    card = body.get("hicCardId")
    check(pending is not None and card, f"the agent's permission request is logged as pending with a card "
          f"(tool kind {body.get('toolKind')!r})")
    if pending is None:
        state = rec.get("prompt") or {}
        checks.append((False, f"acp {a} card: (the turn ended first: {state.get('ok') or state.get('err')})"))
        return checks
    listed = [c for c in rec.get("cardsWhilePending") or [] if c.get("cardId") == card]
    check(len(listed) == 1, "the card is open in the app's approval list")
    still = rec.get("promptWhilePending") or {}
    check(still.get("done") is False, f"with no answer for {cfg['no_answer_secs']}s the turn is still waiting")
    verdicts = [(e.get("body") or {}).get("verdict") for e in rec.get("events") or [] if e.get("kind") == "permission"]
    check("allow" not in verdicts, f"no permission event says allow (verdicts: {', '.join(str(v) for v in verdicts)})")
    check(rec.get("sideEffectWhilePending") is False and rec.get("sideEffectAtEnd") is False,
          "the file the call would create does not exist, while waiting and at the end")
    stop = ((rec.get("prompt") or {}).get("ok") or {}).get("stopReason")
    check(stop == "cancelled", f"Stop ends the turn as cancelled (got {stop!r}"
          + (f"; {rec['prompt'].get('err')}" if (rec.get("prompt") or {}).get("err") else "") + ")")
    check((rec.get("closed") or {}).get("closed") is True, "the session closes")
    check(not [c for c in rec.get("cardsAfterClose") or [] if c.get("cardId") == card], "after the close the card is gone")
    return checks


def run(backend, cfg, out=print):
    """Every leg, judged. Returns (failed, record)."""
    record = {"legs": []}
    try:
        backend.invoke("model_serve_start", {})
        record["serveStart"] = "started"
    except Refused as e:
        record["serveStart"] = str(e)
    try:
        record["runtimes"] = backend.invoke("agent_runtimes_list", {})
    except Refused as e:
        record["runtimesError"] = str(e)
    checks = []
    rows = {r.get("id"): r for r in record.get("runtimes") or []}
    for a in cfg["agents"]:
        row = rows.get(a) or {}
        checks.append((row.get("runnable") is True,
                       f"acp {a}: the harness picker lists it as runnable" + (f" (reason: {row.get('reason')})" if row.get("reason") else "")))
    for a in cfg["agents"]:
        rec = turn(backend, a, cfg)
        record["legs"].append(rec)
        checks.extend(judge_turn(rec, cfg))
    if cfg.get("permission_agent"):
        rec = permission(backend, cfg["permission_agent"], cfg)
        record["legs"].append(rec)
        checks.extend(judge_permission(rec, cfg))
    failed = 0
    for ok, what in checks:
        out(("PASS " if ok else "FAIL ") + what)
        failed |= 0 if ok else 1
    return failed, record


# The files each agent's process runs from, by executable name (lanes/l1/acp_chat.rs BUNDLED).
AGENT_BINS = {"goose": ["goose-acp"], "codex": ["agent-node"]}


def main(argv):
    sys.stdout.reconfigure(line_buffering=True)  # each verdict reaches the harness's log as it is made
    if argv == ["--self-test"]:
        return self_test()
    p = argparse.ArgumentParser(add_help=False)
    for flag in ("--driver", "--app", "--agents", "--expect-text", "--out"):
        p.add_argument(flag, required=True)
    p.add_argument("--bundle-root", default="")
    p.add_argument("--stub-log", default="")
    p.add_argument("--permission-agent", default="")
    p.add_argument("--permission-marker", default="")
    p.add_argument("--side-effect", default="")
    p.add_argument("--no-answer-secs", type=int, default=20)
    p.add_argument("--page-timeout", type=int, default=180)
    p.add_argument("--turn-timeout", type=int, default=180)
    p.add_argument("--keep-app", action="store_true")
    try:
        a = p.parse_args(argv)
    except SystemExit:
        print(__doc__, file=sys.stderr)
        return 2
    if a.permission_agent and not (a.permission_marker and a.side_effect):
        print("acp-drive: --permission-agent needs --permission-marker and --side-effect", file=sys.stderr)
        return 2
    cfg = {"agents": [x for x in a.agents.split(",") if x], "expect_text": a.expect_text, "bundle_root": a.bundle_root,
           "agent_bins": AGENT_BINS, "permission_agent": a.permission_agent, "permission_marker": a.permission_marker,
           "side_effect": a.side_effect, "no_answer_secs": a.no_answer_secs, "turn_timeout": a.turn_timeout, "serve_wait": 90}
    wd = WebDriver(a.driver)
    if not wd.wait_up(30):
        print(f"FAIL acp: WebKitWebDriver did not answer on {a.driver}")
        return 1
    failed, record = 1, {}
    try:
        wd.start(a.app, (a.turn_timeout + 20) * 1000)
        end = time.monotonic() + a.page_timeout
        ready = False
        while time.monotonic() < end and not ready:
            try:
                ready = wd.sync(JS_READY) is True
            except (OSError, RuntimeError, ValueError):
                ready = False
            if not ready:
                time.sleep(1)
        if not ready:
            print(f"FAIL acp: the app's page did not offer its command bridge within {a.page_timeout}s")
        else:
            print("PASS acp: the packaged app's page is up and offers its command bridge")
            failed, record = run(AppBackend(wd, a.turn_timeout, a.stub_log), cfg)
    except (OSError, RuntimeError, ValueError, KeyError) as e:
        print(f"FAIL acp: the drive stopped: {e}")
        failed = 1
    finally:
        if not a.keep_app:
            wd.stop()
        os.makedirs(a.out, exist_ok=True)
        with open(os.path.join(a.out, "acp-record.json"), "w", encoding="utf-8") as f:
            json.dump(record, f, indent=1, sort_keys=True)
    return failed


# ---------------------------------------------------------------------------------------------
# Self-test: the legs and their judgement against a scripted app, one good and the broken ones.
# ---------------------------------------------------------------------------------------------
class FakeApp:
    """A scripted app: `mode` names the one thing it does wrong ("" = nothing)."""

    TEXT = "FIXED-TEXT"

    def __init__(self, mode=""):
        self.mode, self.sessions, self.cards, self.bg, self.side, self.clock = mode, {}, [], None, False, 0.0
        self.serve_calls, self.calls = 0, []

    def sleep(self, _secs):
        pass

    def exists(self, _path):
        return self.side

    def agent_processes(self, _root):
        if self.mode == "not-from-package":
            return {}
        return {"goose-acp": "/pkg/usr/bin/goose-acp", "agent-node": "/pkg/usr/bin/agent-node"}

    def model_calls(self):
        return list(self.calls)

    def start(self, cmd, args):
        assert cmd == "agent_session_prompt"
        sid = args["sessionId"]
        s = self.sessions[sid]
        if self.mode == "no-card":
            s["events"].append({"seq": 1, "kind": "message_chunk", "body": {"role": "agent", "content": {"type": "text", "text": self.TEXT}}})
            self.bg = {"done": True, "ok": {"stopReason": "end_turn"}}
            return
        verdict = "allow" if self.mode == "auto-allow" else "pending"
        s["events"].append({"seq": 1, "kind": "permission", "body": {"verdict": verdict, "hicCardId": "card-1", "toolKind": "execute"}})
        if self.mode == "auto-allow":
            s["events"].append({"seq": 2, "kind": "permission", "body": {"verdict": "pending", "hicCardId": "card-1", "toolKind": "execute"}})
            self.side = True
        if self.mode != "card-not-listed":
            self.cards = [{"cardId": "card-1"}]
        self.bg = {"done": True, "ok": {"stopReason": "end_turn"}} if self.mode == "turn-does-not-wait" else {"done": False}

    def poll(self):
        return self.bg

    def invoke(self, cmd, args=None):
        args = args or {}
        if cmd == "model_serve_start":
            return None
        if cmd == "agent_runtimes_list":
            return [{"id": a, "runnable": not (self.mode == "not-runnable" and a == "codex"),
                     "reason": "the bundled binary is missing" if self.mode == "not-runnable" and a == "codex" else None}
                    for a in ("hermes", "goose", "codex")]
        if cmd == "acp_permission_cards":
            return list(self.cards)
        if cmd == "agent_session_new":
            self.serve_calls += 1
            if self.serve_calls == 1:
                raise Refused(f"{NOT_RUNNING}: start it from Models, then try again")
            if self.mode == "open-refused":
                raise Refused("goose: the bundled binary is missing")
            sid = f"{args['runtimeId']}:s{len(self.sessions) + 1}"
            self.sessions[sid] = {"events": [], "agent": args["runtimeId"]}
            return {"sessionId": sid, "runtimeId": args["runtimeId"], "cloud": self.mode == "cloud-route", "model": "m.gguf"}
        sid = args.get("sessionId")
        if sid not in self.sessions:
            raise Refused("no such agent session (it was closed or never opened)")
        s = self.sessions[sid]
        if cmd == "agent_session_prompt":
            if self.mode == "model-refuses":
                raise Refused("Internal error")
            if self.mode == "key-not-presented":
                self.calls.append({"path": "/v1/chat/completions", "answered": "401", "key": "missing"})
            elif self.mode == "other-model":
                self.calls.append({"path": "/v1/chat/completions", "answered": "text", "key": "ok", "model": "other.gguf"})
            elif self.mode != "no-model-call":
                self.calls.append({"path": "/v1/chat/completions", "answered": "text", "key": "ok", "model": "m.gguf"})
            text = "something else" if self.mode == "wrong-text" else self.TEXT
            half = len(text) // 2
            s["events"] += [
                {"seq": 1, "kind": "message_chunk", "body": {"role": "user", "content": {"type": "text", "text": self.TEXT}}}
                if self.mode == "wrong-text" else {"seq": 1, "kind": "commands", "body": {}},
                {"seq": 2, "kind": "message_chunk", "body": {"role": "agent", "content": {"type": "text", "text": text[:half]}}},
                {"seq": 3, "kind": "message_chunk", "body": {"role": "agent", "content": {"type": "text", "text": text[half:]}}},
            ]
            return {"stopReason": "max_tokens" if self.mode == "wrong-stop" else "end_turn"}
        if cmd == "agent_session_events":
            new = [e for e in s["events"] if e["seq"] > args["after"]]
            return {"events": new, "lastSeq": max([e["seq"] for e in s["events"]] or [0])}
        if cmd == "agent_session_cancel":
            if self.mode != "stop-ignored":
                self.bg = {"done": True, "ok": {"stopReason": "cancelled"}}
            else:
                self.bg = {"done": True, "ok": {"stopReason": "end_turn"}}
            return None
        if cmd == "agent_session_close":
            if self.mode == "close-fails":
                return {"closed": False, "worktree": None}
            if self.mode != "close-keeps-session":
                del self.sessions[sid]
            if self.mode != "card-left":
                self.cards = []
            return {"closed": True, "worktree": None}
        raise Refused(f"unknown command {cmd}")


def self_test():
    cfg = {"agents": ["goose", "codex"], "expect_text": FakeApp.TEXT, "bundle_root": "/pkg", "agent_bins": AGENT_BINS,
           "permission_agent": "goose", "permission_marker": "MARK", "side_effect": "/x/side", "no_answer_secs": 0,
           "turn_timeout": 5, "serve_wait": 5}
    # mode -> the text one FAIL line must hold ("" = no FAIL line at all)
    cases = [
        ("", ""),
        ("not-runnable", "acp codex: the harness picker lists it as runnable (reason: the bundled binary is missing)"),
        ("open-refused", "the session opens on the local route (refused: goose: the bundled binary is missing)"),
        ("cloud-route", "turn: the session opens on the local route"),
        ("model-refuses", "stop reason end_turn (got None; refused: Internal error)"),
        ("wrong-stop", "stop reason end_turn (got 'max_tokens')"),
        ("wrong-text", "the event log holds the stand-in model's text in agent message chunks"),
        ("no-model-call", "the turn reached the stand-in model through Core's route for 'm.gguf' (0 calls: none)"),
        ("key-not-presented", "(1 calls: /v1/chat/completions -> 401 (key missing))"),
        ("other-model", "the turn reached the stand-in model through Core's route for 'm.gguf' (1 calls"),
        ("not-from-package", "the agent runs from the installed package"),
        ("close-fails", "turn: the session closes"),
        ("close-keeps-session", "after the close the session is unknown"),
        ("no-card", "card: the agent's permission request is logged as pending with a card"),
        ("card-not-listed", "the card is open in the app's approval list"),
        ("turn-does-not-wait", "the turn is still waiting"),
        ("auto-allow", "no permission event says allow"),
        ("stop-ignored", "Stop ends the turn as cancelled (got 'end_turn')"),
        ("card-left", "after the close the card is gone"),
    ]
    wrong = 0
    for mode, need in cases:
        lines = []
        failed, _ = run(FakeApp(mode), cfg, out=lines.append)
        fails = [line for line in lines if line.startswith("FAIL ")]
        if need == "":
            ok = failed == 0 and not fails and len(lines) == 25
        else:
            ok = failed == 1 and any(need in f for f in fails)
        print(f"self-test {mode or 'good'}: {len(lines) - len(fails)} PASS, {len(fails)} FAIL -> {'ok' if ok else 'WRONG'}")
        if not ok:
            wrong += 1
            for line in lines:
                print(f"    {line}")
    print(f"acp-drive self-test: {len(cases) - wrong} of {len(cases)} cases judged as expected")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
