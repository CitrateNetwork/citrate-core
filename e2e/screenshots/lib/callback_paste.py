#!/usr/bin/env python3
# created: 2026-12-22 | branch: feat/v60-l0-wp37b-signin-netns | author: Larry Klosowski (Claude Opus 5.5, SHOTS-066 lane)
# status: active
"""The pasted sign-in callback: checked strictly, then delivered once to the app's loopback listener.

sign-in.py runs inside the run's own network namespace (run-local.sh, slirp4netns), so the app's
single-use listener on 127.0.0.1:<port> (kit/src/oidc.rs: one accept, `code` + `state` off the
request line, 300 s) is reachable only from there. The person who signed in pastes the browser's
final address; this module

- checks it against what the app itself opened: scheme http, host 127.0.0.1, the redirect_uri's
  port and path, no user, password or fragment, exactly one non-empty `code`, and exactly one
  `state` equal to the state in the sign-in address the app opened;
- builds the request target from the checked values only (path + `code` + `state`; nothing else of
  the pasted text is sent);
- sends one GET with urllib, no proxy, no redirects followed, no shell.

The code is a one-time secret. Nothing here prints, logs or returns it: refusals name the check
that failed, never the value, and delivery errors name the error class or HTTP status only.
"""
import hmac
import string
import urllib.error
import urllib.request
from urllib.parse import parse_qs, urlencode, urlsplit

MAX_LEN = 4096
_PRINTABLE = set(string.ascii_letters + string.digits + string.punctuation)


class Refused(ValueError):
    """The pasted address failed a check. The message never contains the pasted text."""


def expected_from_opened(opened_url):
    """(port, path, state) the callback must carry, read from the sign-in address the app opened."""
    q = parse_qs(urlsplit(opened_url).query, keep_blank_values=True)
    redirect = q.get("redirect_uri") or []
    state = q.get("state") or []
    if len(redirect) != 1 or len(state) != 1 or not state[0]:
        raise Refused("the sign-in address the app opened has no single redirect_uri and state")
    r = urlsplit(redirect[0])
    if r.scheme != "http" or r.hostname != "127.0.0.1" or not r.port or not r.path:
        raise Refused("the app's redirect_uri is not http://127.0.0.1:<port>/<path>")
    return r.port, r.path, state[0]


def check(pasted, port, path, state):
    """The request target to deliver (path?code=..&state=..), or Refused. Never echoes `pasted`."""
    s = (pasted or "").strip()
    if not s:
        raise Refused("nothing was pasted")
    if len(s) > MAX_LEN:
        raise Refused(f"the pasted address is longer than {MAX_LEN} characters")
    if any(c not in _PRINTABLE for c in s):
        raise Refused("the pasted address holds spaces or characters an address cannot have")
    try:
        u = urlsplit(s)
        got_port = u.port
    except ValueError:
        raise Refused("the pasted text is not an address") from None
    if u.scheme != "http":
        raise Refused("the address must start with http://")
    if u.username is not None or u.password is not None:
        raise Refused("the address must not carry a user or password")
    if u.hostname != "127.0.0.1":
        raise Refused("the address must be on 127.0.0.1")
    if got_port != port:
        raise Refused(f"the address must be on port {port}, the port the app is listening on")
    if u.path != path:
        raise Refused(f"the address path must be {path}")
    if u.fragment:
        raise Refused("the address must not carry a #fragment")
    q = parse_qs(u.query, keep_blank_values=True)
    if "error" in q:
        raise Refused("the sign-in returned an error instead of a code; start the sign-in again")
    codes, states = q.get("code") or [], q.get("state") or []
    if len(codes) != 1 or not codes[0]:
        raise Refused("the address must carry exactly one code")
    if len(states) != 1 or not states[0]:
        raise Refused("the address must carry exactly one state")
    if not hmac.compare_digest(states[0].encode(), state.encode()):
        raise Refused("the state does not match this sign-in (an address from another sign-in?)")
    return f"{path}?{urlencode({'code': codes[0], 'state': states[0]})}"


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


def deliver(port, target, timeout=30):
    """One GET of http://127.0.0.1:<port><target>. Returns (ok, note); the note holds no secret."""
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect())
    try:
        with opener.open(f"http://127.0.0.1:{port}{target}", timeout=timeout) as r:
            return True, f"the app answered HTTP {r.status}"
    except urllib.error.HTTPError as e:
        return e.code < 400, f"the app answered HTTP {e.code}"
    except Exception as e:  # noqa: BLE001 (any failure; only its class is shown, never the address)
        return False, f"could not reach the app's listener ({type(e).__name__})"
