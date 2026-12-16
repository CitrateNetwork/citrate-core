#!/usr/bin/python3 -I
# created: 2026-12-14 | branch: feat/062-acp-packaged-acceptance | author: Larry Klosowski (Claude Fable 5.2, ACP-SHELL/PROOF lane)
# status: active (test only; never bundled, never shipped)
"""acp-model-stub.py: a deterministic stand-in for the local model server, for packaged ACP acceptance.

linux-native-acceptance.sh (--acp) names a wrapper of this file to the packaged app as its local
model server (the app's existing developer override CITRATE_LLAMA_SERVER_BIN), so the app's own
supervisor starts it with the argv and environment it gives the real server. An agent's turn then runs the packaged
path end to end (app, ACP host, bundled agent, Core's model proxy) and ends here, with a fixed
answer and no network, model file or GPU.

It keeps the parts of the real server's contract the app depends on:
  - `--host`, `--port` and `-m` are read from argv; every other argument is accepted and ignored
  - GET /health answers 200 with no key
  - with LLAMA_API_KEY set, every POST must carry `Authorization: Bearer <that key>`; anything else
    is a 401, as the real server answers
  - POST /v1/chat/completions answers the OpenAI chat wire, as JSON or as server-sent events

The script (what it answers) is decided by the request alone:
  - a tool result is in the messages             -> the fixed text (the turn ends)
  - the newest user text holds PERMISSION_MARKER -> one call of the request's shell tool that would
                                                    create the file --k1l-side-effect names
  - otherwise                                    -> the fixed text
Every request is appended to the --k1l-log file as one JSON line (path, model, stream, what was
answered, whether the key was presented). The key itself and the message text are never written.

Usage: acp-model-stub.py [--k1l-log FILE] [--k1l-side-effect FILE] -m MODEL --host 127.0.0.1 --port N
                         [ignored llama-server arguments]
       acp-model-stub.py --self-test
"""
import hmac
import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

FIXED_TEXT = "K1L-ACP-STUB-OK: the packaged turn reached the stand-in model."
PERMISSION_MARKER = "K1L-ACP-PERMISSION"
CHAT_PATH = "/v1/chat/completions"
# Tool names the bundled agents give their shell tool, in the order they are looked for.
SHELL_TOOLS = ("developer__shell", "shell", "bash", "execute_command")
MAX_BODY = 32 * 1024 * 1024


def text_of(content):
    """The text of an OpenAI message content (a string, or a list of typed parts)."""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "".join(p.get("text", "") for p in content if isinstance(p, dict) and isinstance(p.get("text"), str))
    return ""


def shell_tool(tools):
    """The request's shell tool name, or None."""
    names = [t.get("function", {}).get("name") for t in tools or [] if isinstance(t, dict)]
    for want in SHELL_TOOLS:
        if want in names:
            return want
    return None


def decide(body, side_effect):
    """What to answer: ("text", FIXED_TEXT) or ("tool", name, arguments-json)."""
    messages = body.get("messages") or []
    if any(isinstance(m, dict) and m.get("role") == "tool" for m in messages):
        return ("text", FIXED_TEXT)
    users = [m for m in messages if isinstance(m, dict) and m.get("role") == "user"]
    newest = text_of(users[-1].get("content")) if users else ""
    tool = shell_tool(body.get("tools"))
    if PERMISSION_MARKER in newest and tool and side_effect:
        return ("tool", tool, json.dumps({"command": f"touch {side_effect}"}))
    return ("text", FIXED_TEXT)


def completion(model, answer):
    """The non-streamed chat completion for `answer`."""
    if answer[0] == "tool":
        message = {"role": "assistant", "content": None, "tool_calls": [
            {"id": "call_k1l_acp_1", "type": "function", "function": {"name": answer[1], "arguments": answer[2]}}]}
        finish = "tool_calls"
    else:
        message = {"role": "assistant", "content": answer[1]}
        finish = "stop"
    return {"id": "chatcmpl-k1l-acp", "object": "chat.completion", "created": 0, "model": model,
            "choices": [{"index": 0, "message": message, "finish_reason": finish}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}


def chunks(model, answer, with_usage):
    """The streamed form of `answer`: the JSON of each server-sent event, in order."""
    def ev(delta, finish=None):
        return {"id": "chatcmpl-k1l-acp", "object": "chat.completion.chunk", "created": 0, "model": model,
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
    out = [ev({"role": "assistant", "content": ""})]
    if answer[0] == "tool":
        out.append(ev({"tool_calls": [{"index": 0, "id": "call_k1l_acp_1", "type": "function",
                                       "function": {"name": answer[1], "arguments": answer[2]}}]}))
        out.append(ev({}, "tool_calls"))
    else:
        half = len(answer[1]) // 2
        out.append(ev({"content": answer[1][:half]}))
        out.append(ev({"content": answer[1][half:]}))
        out.append(ev({}, "stop"))
    if with_usage:
        out.append({"id": "chatcmpl-k1l-acp", "object": "chat.completion.chunk", "created": 0, "model": model,
                    "choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
    return out


class Stub(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    api_key = ""
    log_path = ""
    side_effect = ""
    lock = threading.Lock()

    def log_message(self, *_):  # the request log below is the record
        pass

    def record(self, **row):
        if not self.log_path:
            return
        with self.lock, open(self.log_path, "a", encoding="utf-8") as f:
            f.write(json.dumps(row, sort_keys=True) + "\n")

    def send(self, status, doc):
        raw = json.dumps(doc).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(raw)
        self.close_connection = True

    def key_state(self):
        if not self.api_key:
            return "not-required"
        got = self.headers.get("Authorization", "")
        if not got:
            return "missing"
        return "ok" if hmac.compare_digest(got.encode(), f"Bearer {self.api_key}".encode()) else "wrong"

    def do_GET(self):  # noqa: N802 (http.server's name)
        if self.path in ("/health", "/v1/health"):
            return self.send(200, {"status": "ok"})
        self.send(404, {"error": {"message": "not found", "type": "not_found_error", "code": 404}})

    def do_POST(self):  # noqa: N802
        key = self.key_state()
        try:
            n = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            n = -1
        if n < 0 or n > MAX_BODY:
            self.record(path=self.path, key=key, answered="400")
            return self.send(400, {"error": {"message": "bad length", "type": "invalid_request_error", "code": 400}})
        raw = self.rfile.read(n)
        if key in ("missing", "wrong"):
            self.record(path=self.path, key=key, answered="401")
            return self.send(401, {"error": {"message": "Invalid API Key", "type": "authentication_error", "code": 401}})
        if self.path != CHAT_PATH:
            self.record(path=self.path, key=key, answered="404")
            return self.send(404, {"error": {"message": "not found", "type": "not_found_error", "code": 404}})
        try:
            body = json.loads(raw)
            assert isinstance(body, dict)
        except (ValueError, AssertionError):
            self.record(path=self.path, key=key, answered="400")
            return self.send(400, {"error": {"message": "the body is not a JSON object", "type": "invalid_request_error", "code": 400}})
        model = body.get("model") if isinstance(body.get("model"), str) else ""
        stream = body.get("stream") is True
        answer = decide(body, self.side_effect)
        self.record(path=self.path, key=key, model=model, stream=stream, answered=answer[0],
                    tool=answer[1] if answer[0] == "tool" else None,
                    messages=len(body.get("messages") or []), tools=len(body.get("tools") or []))
        if not stream:
            return self.send(200, completion(model, answer))
        with_usage = isinstance(body.get("stream_options"), dict) and body["stream_options"].get("include_usage") is True
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        for c in chunks(model, answer, with_usage):
            self.wfile.write(b"data: " + json.dumps(c).encode() + b"\n\n")
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()
        self.close_connection = True


def parse_argv(argv):
    """host, port, model, request log and side-effect file from a llama-server argv (the last two
    are this stub's own, put first by the harness's wrapper); unknown arguments are ignored."""
    got = {"--host": "127.0.0.1", "--port": None, "-m": "", "--k1l-log": "", "--k1l-side-effect": ""}
    i = 0
    while i < len(argv):
        a = "-m" if argv[i] == "--model" else argv[i]
        if a in got and i + 1 < len(argv):
            got[a] = int(argv[i + 1]) if a == "--port" else argv[i + 1]
            i += 2
            continue
        i += 1
    return got["--host"], got["--port"], got["-m"], got["--k1l-log"], got["--k1l-side-effect"]


def serve(host, port, api_key, log_path, side_effect):
    if host not in ("127.0.0.1", "localhost"):
        sys.exit(f"acp-model-stub: refusing to listen on {host} (loopback only)")
    handler = type("BoundStub", (Stub,), {"api_key": api_key, "log_path": log_path, "side_effect": side_effect})
    return ThreadingHTTPServer(("127.0.0.1", port), handler)


def self_test():
    import http.client
    import tempfile

    fails, total = [], 0

    def check(ok, what):
        nonlocal total
        total += 1
        print(("ok   " if ok else "FAIL ") + what)
        if not ok:
            fails.append(what)

    tmp = tempfile.mkdtemp(prefix="acp-stub-")
    log = os.path.join(tmp, "requests.jsonl")
    side = os.path.join(tmp, "side-effect")
    srv = serve("127.0.0.1", 0, "k" * 64, log, side)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()

    def call(method, path, body=None, key="k" * 64):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        headers = {"Content-Type": "application/json"}
        if key is not None:
            headers["Authorization"] = f"Bearer {key}"
        c.request(method, path, body=json.dumps(body) if body is not None else None, headers=headers)
        r = c.getresponse()
        raw = r.read().decode()
        c.close()
        return r.status, r.getheader("Content-Type", ""), raw

    tools = [{"type": "function", "function": {"name": "developer__shell", "parameters": {}}}]
    user = [{"role": "user", "content": "hello"}]
    asks = [{"role": "user", "content": [{"type": "text", "text": f"please {PERMISSION_MARKER}"}]}]

    s, _, raw = call("GET", "/health", key=None)
    check(s == 200 and json.loads(raw) == {"status": "ok"}, "health answers 200 with no key")
    s, _, raw = call("POST", CHAT_PATH, {"model": "m", "messages": user}, key=None)
    check(s == 401 and json.loads(raw)["error"]["type"] == "authentication_error", "a chat call with no key is a 401")
    s, _, _ = call("POST", CHAT_PATH, {"model": "m", "messages": user}, key="x" * 64)
    check(s == 401, "a chat call with another key is a 401")
    s, _, _ = call("POST", "/v1/responses", {"model": "m", "input": "hello"})
    check(s == 404, "another path is a 404")
    s, _, raw = call("POST", CHAT_PATH, {"model": "m.gguf", "messages": user})
    doc = json.loads(raw)
    check(s == 200 and doc["choices"][0]["message"]["content"] == FIXED_TEXT and doc["choices"][0]["finish_reason"] == "stop"
          and doc["model"] == "m.gguf", "a plain turn answers the fixed text and repeats the model")
    s, ctype, raw = call("POST", CHAT_PATH, {"model": "m", "messages": user, "stream": True, "stream_options": {"include_usage": True}})
    events = [json.loads(line[6:]) for line in raw.split("\n") if line.startswith("data: ") and line != "data: [DONE]"]
    text = "".join(e["choices"][0]["delta"].get("content") or "" for e in events if e["choices"])
    check(s == 200 and ctype == "text/event-stream" and text == FIXED_TEXT and raw.rstrip().endswith("data: [DONE]")
          and events[-1]["choices"] == [] and "usage" in events[-1]
          and [e["choices"][0]["finish_reason"] for e in events if e["choices"]][-1] == "stop",
          "a streamed turn carries the fixed text in order, a stop, the usage chunk and [DONE]")
    s, _, raw = call("POST", CHAT_PATH, {"model": "m", "messages": asks, "tools": tools})
    call_ = json.loads(raw)["choices"][0]
    check(s == 200 and call_["finish_reason"] == "tool_calls" and call_["message"]["tool_calls"][0]["function"]["name"] == "developer__shell"
          and json.loads(call_["message"]["tool_calls"][0]["function"]["arguments"]) == {"command": f"touch {side}"},
          "the permission marker with a shell tool answers one shell call that would create the side-effect file")
    s, _, raw = call("POST", CHAT_PATH, {"model": "m", "messages": asks, "tools": tools, "stream": True})
    events = [json.loads(line[6:]) for line in raw.split("\n") if line.startswith("data: ") and line != "data: [DONE]"]
    names = [e["choices"][0]["delta"]["tool_calls"][0]["function"]["name"] for e in events if e["choices"] and e["choices"][0]["delta"].get("tool_calls")]
    check(names == ["developer__shell"] and events[-1]["choices"][0]["finish_reason"] == "tool_calls", "the same call when streamed")
    s, _, raw = call("POST", CHAT_PATH, {"model": "m", "messages": asks})
    check(json.loads(raw)["choices"][0]["message"]["content"] == FIXED_TEXT, "the marker with no shell tool answers the fixed text")
    done = asks + [{"role": "assistant", "content": None, "tool_calls": []}, {"role": "tool", "tool_call_id": "call_k1l_acp_1", "content": "denied"}]
    s, _, raw = call("POST", CHAT_PATH, {"model": "m", "messages": done, "tools": tools})
    check(json.loads(raw)["choices"][0]["message"]["content"] == FIXED_TEXT, "after a tool result the fixed text ends the turn")
    s, _, _ = call("POST", CHAT_PATH, None)
    check(s == 400, "a body that is not JSON is a 400")
    check(not os.path.exists(side), "the stub itself never creates the side-effect file")
    with open(log, encoding="utf-8") as f:
        rows = [json.loads(line) for line in f]
        f.seek(0)
        whole = f.read()
    check(len(rows) == 10 and [r["answered"] for r in rows].count("401") == 2 and rows[0]["key"] == "missing"
          and rows[1]["key"] == "wrong", "every POST is in the request log with its key state")
    check("k" * 64 not in whole and "x" * 64 not in whole and "hello" not in whole, "the log holds no key and no message text")
    check(parse_argv(["-m", "/x/model.gguf", "--host", "127.0.0.1", "--port", "18080", "--ctx-size", "4096", "--jinja",
                      "--reasoning-format", "deepseek", "--no-webui", "--no-slots", "-ngl", "99"]) == ("127.0.0.1", 18080, "/x/model.gguf", "", ""),
          "host, port and model are read from a llama-server argv")
    check(parse_argv(["--k1l-log", "/l", "--k1l-side-effect", "/s", "--model", "m", "--port", "1"]) == ("127.0.0.1", 1, "m", "/l", "/s"),
          "the wrapper's own two arguments are read")
    try:
        serve("0.0.0.0", 0, "", "", "")
        check(False, "a host other than loopback is refused")
    except SystemExit:
        check(True, "a host other than loopback is refused")
    srv.shutdown()
    for name in os.listdir(tmp):
        os.unlink(os.path.join(tmp, name))
    os.rmdir(tmp)
    print(f"acp-model-stub self-test: {total - len(fails)} of {total} passed")
    return 1 if fails else 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    host, port, _model, log_path, side_effect = parse_argv(sys.argv[1:])
    if port is None:
        sys.exit("usage: acp-model-stub.py [--k1l-log FILE] [--k1l-side-effect FILE] -m MODEL --host 127.0.0.1 --port N | --self-test")
    srv = serve(host, port, os.environ.get("LLAMA_API_KEY", ""), log_path, side_effect)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
